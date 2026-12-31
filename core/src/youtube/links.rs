// finding a link youtube really serves to the end, asking one client after another
use super::client::YouTubeClient;
use super::innertube::InnerTube;
use super::json::Json;
use serde_json::json;
use std::collections::HashMap;
use std::time::Duration;

// a client that hasn't answered by now is passed over, so the others still get their turn before the song gives up
const CLIENT_PATIENCE: Duration = Duration::from_secs(10);
const REACH_TIMEOUT: Duration = Duration::from_secs(5);
// a cut off link still serves its first megabyte, so without a known size this asks well past that
const PAST_THE_CUT: u64 = 2 * 1024 * 1024;

// where a file lives and what to send along when asking for it
pub(super) struct Link {
    pub url: String,
    pub headers: HashMap<String, String>,
    pub size: Option<u64>,
}

// why a client couldn't give a song, and whether its session is to blame rather than the song
struct Refusal {
    reason: String,
    is_bad_session: bool,
}

impl Refusal {
    fn about_song(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), is_bad_session: false }
    }
}

#[derive(Debug, PartialEq)]
enum Reach {
    Whole,
    CutOff,
    NoAnswer,
}

impl InnerTube {
    // the first link that serves its whole file, or what every client said when none does
    pub(super) async fn playable_link<T>(&self, video_id: &str, pick: impl Fn(&Json, &YouTubeClient) -> Option<(T, Link)>) -> Result<T, String> {
        let mut reasons = Vec::new();
        for client in &YouTubeClient::PLAYERS {
            // about one new session in four is a dud whose links all answer 403, so a bad one is swapped and asked once more
            for tries_left in [1, 0] {
                let session = self.visitor_for(client).await;
                let asked = tokio::time::timeout(CLIENT_PATIENCE, self.ask_client(client, session.as_deref(), video_id, &pick)).await;
                let refusal = match asked {
                    Ok(Ok(found)) => return Ok(found),
                    Ok(Err(refusal)) => refusal,
                    Err(_) => Refusal::about_song("timed out"),
                };
                if refusal.is_bad_session {
                    self.forget_visitor(client, session.as_deref()).await;
                }
                if !refusal.is_bad_session || tries_left == 0 {
                    reasons.push(format!("{}: {}", client.name, refusal.reason));
                    break;
                }
            }
        }
        Err(reasons.join(", "))
    }

    async fn ask_client<T>(&self, client: &YouTubeClient, session: Option<&str>, video_id: &str, pick: &impl Fn(&Json, &YouTubeClient) -> Option<(T, Link)>) -> Result<T, Refusal> {
        let body = json!({ "videoId": video_id, "contentCheckOk": true, "racyCheckOk": true });
        let answer = self.post_inner(&self.play_http(), "player", client, body, &[], session).await.map_err(Refusal::about_song)?;
        if let Some(reason) = refused(&answer) {
            let is_bad_session = is_bot_check(&reason);
            return Err(Refusal { reason, is_bad_session });
        }
        let (found, link) = pick(&answer, client).ok_or_else(|| Refusal::about_song("no playable stream found"))?;
        match self.reach(&link).await {
            Reach::Whole => Ok(found),
            Reach::CutOff => Err(Refusal { reason: "only serves the start of the song".into(), is_bad_session: client.own_visitor_id }),
            Reach::NoAnswer => Err(Refusal::about_song("Network error: the link didn't answer")),
        }
    }

    // asks for the last byte, and asks again when nothing answers since one lost connection says nothing about the link
    async fn reach(&self, link: &Link) -> Reach {
        let byte = link.size.map_or(PAST_THE_CUT, |size| size.saturating_sub(1));
        for _ in 0..2 {
            let mut ask = self.play_http().get(&link.url).header("Range", format!("bytes={byte}-{byte}")).timeout(REACH_TIMEOUT);
            for (name, value) in &link.headers {
                ask = ask.header(name, value);
            }
            if let Ok(answer) = ask.send().await {
                return reach_of(answer.status().as_u16(), link.size.is_some());
            }
        }
        Reach::NoAnswer
    }
}

// a file shorter than the byte asked for answers 416, which is fine when its size wasn't known
fn reach_of(status: u16, is_size_known: bool) -> Reach {
    match status {
        200..=299 => Reach::Whole,
        416 if !is_size_known => Reach::Whole,
        500..=599 => Reach::NoAnswer,
        _ => Reach::CutOff,
    }
}

// youtube's own reason for not playing something, or nothing when it will
fn refused(answer: &Json) -> Option<String> {
    let playability = answer.get("playabilityStatus");
    let status = playability.get("status").string().unwrap_or_else(|| "UNKNOWN".to_string());
    (status != "OK").then(|| playability.get("reason").string().unwrap_or(status))
}

fn is_bot_check(reason: &str) -> bool {
    let lower = reason.to_lowercase();
    lower.contains("not a bot") || lower.contains("login_required")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_off_link_is_told_apart_from_a_server_that_did_not_answer() {
        assert_eq!(reach_of(206, true), Reach::Whole);
        assert_eq!(reach_of(403, true), Reach::CutOff);
        assert_eq!(reach_of(416, false), Reach::Whole);
        assert_eq!(reach_of(416, true), Reach::CutOff);
        assert_eq!(reach_of(503, true), Reach::NoAnswer);
    }

    #[test]
    fn only_a_bot_check_blames_the_session() {
        assert!(is_bot_check("Sign in to confirm you\u{2019}re not a bot"));
        assert!(!is_bot_check("Sign in to confirm your age"));
        assert!(!is_bot_check("This video is not available"));
    }

    // a dozen new sessions, where the bad ones used to fail every song until the app was reopened
    #[tokio::test]
    #[ignore]
    async fn live_songs_play_whichever_session_youtube_hands_out() {
        for _ in 0..12 {
            let tube = InnerTube::new();
            // the last two are songs the first client never plays
            for id in ["J7p4bzqLvCw", "TiebZllW8As", "efVgDANzHFE", "XqZsoesa55w"] {
                tube.stream(id, &crate::youtube::wish::Wish::default()).await.unwrap_or_else(|reason| panic!("{id} {reason}"));
            }
            tube.video_stream("4NRXx6U8ABQ", true).await.expect("a video for the cover");
        }
    }
    #[tokio::test]
    #[ignore]
    async fn live_songs_come_in_the_format_that_is_first() {
        use crate::youtube::wish::Wish;
        let tube = InnerTube::new();
        for (saved, is_high, expected) in [("aac", true, "mp4a"), ("opus", true, "opus"), ("opus", false, "opus")] {
            let wish = Wish { is_high, formats: Wish::order(saved), compares: false };
            let link = tube.stream("J7p4bzqLvCw", &wish).await.unwrap_or_else(|reason| panic!("{saved} {reason}"));
            println!("{saved} high {is_high} gave {} at {:?}", link.codec, link.bitrate);
            assert!(format!("{} {:?}", link.codec, link.mime_type).contains(expected), "{saved} gave {}", link.codec);
        }
        let light = tube.stream("J7p4bzqLvCw", &Wish { is_high: false, ..Wish::default() }).await.expect("a light link");
        println!("light gave {} at {:?}", light.codec, light.bitrate);
        assert!(light.bitrate.is_some_and(|b| b < 100_000));
    }
}
