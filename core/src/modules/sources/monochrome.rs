use super::{closest, song_name, song, text, MONOCHROME_SOURCE, MONOCHROME_TRACK_PREFIX};
use crate::modules::{Found, Module, Track};
use crate::youtube::models::SongItem;
use reqwest::{StatusCode, Url};
use serde_json::Value;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const ID: &str = MONOCHROME_SOURCE;

const BASE: &str = "https://conductor.monochrome.st";
const USER_AGENT: &str = "Mochy/2.1.0 (Desktop)";
const SEARCH_LIMIT: &str = "8";
const MAX_PLAY_ATTEMPTS: usize = 3;
const SESSION_RENEW_AHEAD: i64 = 30 * 60;
const SESSION_FALLBACK_LIFETIME: i64 = 40 * 60;
const FLAC_RANGE: &str = "bytes=0-41";

#[derive(Clone)]
struct Session {
    value: String,
    expires: i64,
}

static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();

fn sessions() -> &'static Mutex<Option<Session>> {
    SESSION.get_or_init(|| Mutex::new(None))
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

fn active_session() -> Result<Option<Session>, String> {
    let mut stored = sessions().lock().map_err(|_| "Monochrome's session state is unavailable. Restart Mochy and verify again.")?;
    if stored.as_ref().is_some_and(|session| session.expires > now() + SESSION_RENEW_AHEAD) {
        return Ok(stored.clone());
    }
    *stored = None;
    Ok(None)
}

pub(super) fn has_session() -> bool {
    active_session().is_ok_and(|session| session.is_some())
}

pub(super) fn check() -> Result<String, String> {
    if has_session() {
        Ok("Monochrome is ready.".into())
    } else {
        Err("Complete Monochrome verification with Check the server first.".into())
    }
}

pub(super) async fn authenticate(http: &reqwest::Client, token: &str) -> Result<String, String> {
    let response = http
        .post(format!("{BASE}/session"))
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(15))
        .json(&serde_json::json!({ "token": token }))
        .send()
        .await
        .map_err(|_| "Monochrome didn't answer the verification request. Check your connection and try again.".to_string())?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        return Err("Monochrome is asking Mochy to slow down. Try verification again later.".into());
    }
    if !response.status().is_success() {
        return Err(format!("Monochrome rejected the verification request (HTTP {}).", response.status().as_u16()));
    }
    let answer = response
        .json::<Value>()
        .await
        .map_err(|_| "Monochrome returned an unreadable verification response.".to_string())?;
    let session = session_from_answer(&answer)?;
    *sessions().lock().map_err(|_| "Monochrome's session state is unavailable. Restart Mochy and verify again.")? = Some(session);
    Ok("Monochrome is ready for catalog search and lossless playback.".into())
}

fn session_from_answer(answer: &Value) -> Result<Session, String> {
    let value = answer["session"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or("Monochrome returned a verification response without a valid session.")?
        .to_string();
    let expires = answer["expires"].as_i64().filter(|expires| *expires > now()).unwrap_or_else(|| now() + SESSION_FALLBACK_LIFETIME);
    Ok(Session { value, expires })
}

pub(super) async fn search(http: &reqwest::Client, query: &str) -> Result<Vec<SongItem>, String> {
    let words = query.trim();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let mut address = Url::parse(&format!("{BASE}/catalog/search/tracks")).expect("Monochrome's endpoint is a valid URL");
    {
        let mut pairs = address.query_pairs_mut();
        pairs.append_pair("q", words).append_pair("limit", SEARCH_LIMIT);
        if let Some(session) = active_session()?.filter(|session| !session.value.is_empty()) {
            pairs.append_pair("s", &session.value);
        }
    }
    let response = http
        .get(address)
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .map_err(|_| "Monochrome didn't answer the catalog search.".to_string())?;
    if response.status() == StatusCode::UNAUTHORIZED {
        return Err("Monochrome verification expired. Check the server in the Monochrome module and try again.".into());
    }
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        return Err("Monochrome is asking Mochy to slow down. Try searching again later.".into());
    }
    if !response.status().is_success() {
        return Err(format!("Monochrome catalog search failed (HTTP {}).", response.status().as_u16()));
    }
    let answer = response
        .json::<Value>()
        .await
        .map_err(|_| "Monochrome returned an unreadable catalog response.".to_string())?;
    Ok(songs_in(&answer))
}

pub(super) async fn find(http: &reqwest::Client, module: &Module, track: &Track) -> Result<Found, String> {
    let artist = crate::import::matcher::split_artists(&track.artist).into_iter().next().unwrap_or_default();
    let query = format!("{artist} {}", song_name(track)).trim().to_string();
    let songs = search(http, &query).await?;
    let best = closest(track, songs).ok_or("Monochrome doesn't have a close match for this song.")?;
    let track_id = best.id.strip_prefix(MONOCHROME_TRACK_PREFIX).ok_or("Monochrome returned an invalid track ID.")?;
    let mut found = play_track(http, module, track_id).await?;
    found.seconds = best.duration;
    Ok(found)
}

pub(super) async fn play_track(http: &reqwest::Client, module: &Module, track_id: &str) -> Result<Found, String> {
    let session = active_session()?.ok_or("Monochrome verification is missing or expiring. Open the Monochrome module and check the server.")?;
    let mut failed_rid: Option<String> = None;
    let mut saw_non_flac = false;
    for _ in 0..MAX_PLAY_ATTEMPTS {
        let mut address = Url::parse(&format!("{BASE}/v2/play/")).expect("Monochrome's endpoint is a valid URL");
        address.path_segments_mut().expect("the endpoint is hierarchical").pop_if_empty().push(track_id);
        {
            let mut pairs = address.query_pairs_mut();
            pairs.append_pair("q", "lossless");
            if let Some(rid) = &failed_rid {
                pairs.append_pair("failed", rid);
            }
            if !session.value.is_empty() {
                pairs.append_pair("s", &session.value);
            }
        }
        let response = http
            .get(address)
            .header("Accept", "application/json")
            .header("User-Agent", USER_AGENT)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|_| "Monochrome didn't return a playback link.".to_string())?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err("Monochrome verification expired. Check the server in the Monochrome module and try again.".into());
        }
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            return Err("Monochrome is asking Mochy to slow down. Try this song again later.".into());
        }
        if response.status() == StatusCode::NOT_FOUND {
            return Err("This track is no longer available from Monochrome.".into());
        }
        if !response.status().is_success() {
            return Err(format!("Monochrome couldn't open this track (HTTP {}).", response.status().as_u16()));
        }
        let answer = response
            .json::<Value>()
            .await
            .map_err(|_| "Monochrome returned an unreadable playback response.".to_string())?;
        let raw_audio = answer["url"].as_str().filter(|url| !url.trim().is_empty()).ok_or("Monochrome didn't include an audio URL.")?;
        let audio_url = Url::parse(raw_audio).or_else(|_| Url::parse(BASE).expect("base URL is valid").join(raw_audio))
            .map_err(|_| "Monochrome returned an invalid audio URL.".to_string())?;
        if !is_secure_audio_url(&audio_url) {
            return Err("Monochrome returned an insecure audio URL.".into());
        }
        let rid = answer["rid"].as_str().filter(|rid| !rid.is_empty()).map(str::to_string);
        let started = std::time::Instant::now();
        let audio = http
            .get(audio_url.as_str())
            .header("User-Agent", USER_AGENT)
            .header("Range", FLAC_RANGE)
            .timeout(Duration::from_secs(15))
            .send()
            .await;
        let mut elapsed_ms = 0;
        let mut sample_rate = None;
        let mut is_flac = false;
        let mut probe_error = None;
        match audio {
            Ok(mut response) if response.status().is_success() => {
                let mut bytes = Vec::with_capacity(42);
                if !is_secure_audio_url(response.url()) {
                    probe_error = Some("Monochrome's audio server redirected to an unexpected host.");
                } else {
                    while bytes.len() < 42 {
                        match response.chunk().await {
                            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
                            Ok(None) => break,
                            Err(_) => {
                                probe_error = Some("Mochy couldn't read Monochrome's audio probe.");
                                break;
                            }
                        }
                    }
                }
                if let Ok(rate) = flac_sample_rate(&bytes) {
                    sample_rate = rate;
                    is_flac = true;
                } else {
                    saw_non_flac = true;
                }
                elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
            }
            Ok(_response) if _response.status() == StatusCode::TOO_MANY_REQUESTS => {
                elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                report_play(http, rid.as_deref(), false, elapsed_ms, false);
                return Err("Monochrome is asking Mochy to slow down. Try this song again later.".into());
            }
            Ok(response) => {
                elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                report_play(http, rid.as_deref(), false, elapsed_ms, false);
                if rid.is_none() {
                    return Err(format!("Monochrome's audio server returned HTTP {}.", response.status().as_u16()));
                }
            }
            Err(_) => {
                elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                report_play(http, rid.as_deref(), false, elapsed_ms, false);
                if rid.is_none() {
                    return Err("Monochrome's audio server didn't answer.".into());
                }
            }
        }
        if is_flac {
            report_play(http, rid.as_deref(), true, elapsed_ms, true);
            return Ok(Found {
                url: audio_url.into(),
                module: module.name.clone(),
                format: "flac".into(),
                headers: [("User-Agent".into(), USER_AGENT.into())].into(),
                sample_rate,
                ..Found::default()
            });
        }
        if let Some(rid) = rid {
            failed_rid = Some(rid);
        } else {
            if let Some(error) = probe_error {
                return Err(error.into());
            }
            break;
        }
    }
    if saw_non_flac {
        Err("Monochrome didn't return a valid FLAC stream for this track.".into())
    } else {
        Err("Monochrome couldn't open this track.".into())
    }
}

fn report_play(http: &reqwest::Client, rid: Option<&str>, ok: bool, ms: u64, lossless: bool) {
    let Some(rid) = rid else { return };
    let http = http.clone();
    let rid = rid.to_string();
    tokio::spawn(async move {
        let mut address = Url::parse(&format!("{BASE}/v2/report/")).expect("Monochrome's endpoint is a valid URL");
        address.path_segments_mut().expect("the endpoint is hierarchical").pop_if_empty().push(&rid);
        let body = serde_json::json!({ "ok": ok, "ms": ms, "lossless": lossless }).to_string();
        let result = http
            .post(address)
            .header("Content-Type", "text/plain")
            .header("User-Agent", USER_AGENT)
            .timeout(Duration::from_secs(8))
            .body(body)
            .send()
            .await;
        match result {
            Ok(response) if !response.status().is_success() => {
                eprintln!("[Monochrome] Playback report returned HTTP {}.", response.status().as_u16());
            }
            Err(_) => eprintln!("[Monochrome] Playback report request failed."),
            _ => {}
        }
    });
}

fn songs_in(answer: &Value) -> Vec<SongItem> {
    answer["tracks"].as_array().into_iter().flatten().filter_map(|track| {
        if track["playable"].as_bool() == Some(false) {
            return None;
        }
        let id = text(&track["trackId"]).or_else(|| text(&track["id"]))?;
        let artists = track["artistNames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        let artists = if artists.is_empty() {
            track["artists"].as_array().into_iter().flatten().filter_map(|artist| {
                text(&artist["displayName"]).or_else(|| text(&artist["name"])).filter(|name| !name.trim().is_empty())
            }).collect()
        } else {
            artists
        };
        let duration = text(&track["duration"]).and_then(|duration| duration.parse::<i64>().ok()).map(|duration| {
            if duration > 10_000 { duration / 1000 } else { duration }
        });
        let album = text(&track["albumTitle"]).or_else(|| text(&track["releaseTitle"]));
        let mut song = song(
            format!("{MONOCHROME_TRACK_PREFIX}{id}"),
            text(&track["title"])?,
            artists,
            album,
            duration,
        );
        song.thumbnail = text(&track["artwork"]).unwrap_or_default();
        song.explicit = track["explicit"].as_bool().unwrap_or(false);
        song.source = Some(MONOCHROME_SOURCE.to_string());
        Some(song)
    }).collect()
}

fn is_secure_audio_url(url: &Url) -> bool {
    // The conductor may return a CDN URL outside monochrome.st; audio must still stay encrypted.
    url.scheme() == "https" && url.host_str().is_some() && url.username().is_empty() && url.password().is_none()
}

fn flac_sample_rate(bytes: &[u8]) -> Result<Option<i64>, &'static str> {
    if bytes.len() < 42 || &bytes[..4] != b"fLaC" || bytes[4] & 0x7f != 0 {
        return Err("not a FLAC stream");
    }
    let block_size = u32::from_be_bytes([0, bytes[5], bytes[6], bytes[7]]);
    if block_size < 34 {
        return Err("incomplete FLAC streaminfo");
    }
    let sample_rate = (i64::from(bytes[18]) << 12) | (i64::from(bytes[19]) << 4) | (i64::from(bytes[20]) >> 4);
    Ok((8_000..=768_000).contains(&sample_rate).then_some(sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_tracks_keep_their_identity_and_metadata() {
        let answer = serde_json::json!({
            "tracks": [
                {
                    "trackId": "x:one",
                    "title": "Eastside",
                    "artistNames": ["benny blanco", "Halsey"],
                    "albumTitle": "FRIENDS KEEP SECRETS",
                    "duration": 170770,
                    "artwork": "https://conductor.monochrome.st/default/proxy/mi/eastside.jpg",
                    "playable": true,
                    "explicit": false
                },
                { "id": "unplayable", "title": "Unavailable", "playable": false }
            ]
        });
        let tracks = songs_in(&answer);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "monochrome:x:one");
        assert_eq!(tracks[0].source.as_deref(), Some("monochrome"));
        assert_eq!(tracks[0].duration, Some(170));
        assert_eq!(tracks[0].artist_names(), "benny blanco, Halsey");
        assert_eq!(tracks[0].album.as_ref().map(|album| album.name.as_str()), Some("FRIENDS KEEP SECRETS"));
        assert_eq!(tracks[0].thumbnail, "https://conductor.monochrome.st/default/proxy/mi/eastside.jpg");
    }

    #[test]
    fn catalog_tracks_can_use_artist_objects_and_seconds() {
        let answer = serde_json::json!({
            "tracks": [{
                "id": "track",
                "title": "Song",
                "artists": [{ "displayName": "Artist" }],
                "releaseTitle": "Album",
                "duration": 180
            }]
        });
        let tracks = songs_in(&answer);
        assert_eq!(tracks[0].artist_names(), "Artist");
        assert_eq!(tracks[0].duration, Some(180));
        assert_eq!(tracks[0].album.as_ref().map(|album| album.name.as_str()), Some("Album"));
    }

    #[test]
    fn flac_probe_requires_streaminfo_and_reads_sample_rate() {
        let mut bytes = vec![0; 42];
        bytes[..4].copy_from_slice(b"fLaC");
        bytes[4] = 0x80;
        bytes[7] = 34;
        let rate = 44_100i64;
        bytes[18] = (rate >> 12) as u8;
        bytes[19] = (rate >> 4) as u8;
        bytes[20] = ((rate & 0x0f) << 4) as u8;
        assert_eq!(flac_sample_rate(&bytes), Ok(Some(rate)));
        bytes[4] = 0x81;
        assert_eq!(flac_sample_rate(&bytes), Err("not a FLAC stream"));
    }

    #[test]
    fn playback_urls_may_use_secure_cdn_hosts() {
        for address in ["https://node.monochrome.st/audio", "https://audio-cdn.example/audio"] {
            assert!(is_secure_audio_url(&Url::parse(address).unwrap()));
        }
        for address in ["http://node.monochrome.st/audio", "https://user:pass@audio-cdn.example/audio"] {
            assert!(!is_secure_audio_url(&Url::parse(address).unwrap()));
        }
    }

    #[test]
    fn verification_requires_a_nonempty_session() {
        for answer in [serde_json::json!({}), serde_json::json!({"session": ""}), serde_json::json!({"session": "  "})] {
            assert!(session_from_answer(&answer).is_err());
        }
        assert!(session_from_answer(&serde_json::json!({"session": "valid"})).is_ok());
    }
}
