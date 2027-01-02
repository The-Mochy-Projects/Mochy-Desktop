// where songs can come from, the sources that came over from the phone each in their own file, and one for modules added by link

mod jiosaavn;
mod monochrome;
mod navidrome;
mod web;

use super::{Found, Module, Track};
use crate::import::matcher::{best_of, clean_title, normal, split_artists};
use crate::youtube::models::{AlbumRef, ArtistRef, SongItem};
use serde_json::Value;
use std::time::Duration;

const ASK_TIMEOUT: Duration = Duration::from_secs(8);
pub const MONOCHROME_SOURCE: &str = "monochrome";
pub const MONOCHROME_TRACK_PREFIX: &str = "monochrome:";

pub fn is_native(id: &str) -> bool {
    matches!(id, jiosaavn::ID | monochrome::ID | navidrome::ID)
}

// the same recording at this source, or why it can't be played from there
pub async fn find(http: &reqwest::Client, module: &Module, track: &Track) -> Result<Found, String> {
    if module.id == monochrome::ID {
        return monochrome::find(http, module, track).await;
    }
    let found = match module.id.as_str() {
        jiosaavn::ID => jiosaavn::find(http, module, track).await,
        navidrome::ID => navidrome::find(http, module, track).await,
        _ => return web::find(http, module, track).await,
    };
    found.ok_or_else(|| "it doesn't have this song, or didn't answer".into())
}

// what a source still needs before it can play anything, in words for its page
pub fn missing(module: &Module) -> Option<&'static str> {
    if module.id == monochrome::ID && !monochrome::has_session() {
        Some("Check the server and complete Monochrome verification first.")
    } else if module.id == navidrome::ID && !navidrome::is_set_up(module) {
        Some("Fill in your server, name and password first.")
    } else {
        None
    }
}

// asks the source once, so its page can say whether it answers
pub async fn check(http: &reqwest::Client, module: &Module) -> Result<String, String> {
    match module.id.as_str() {
        jiosaavn::ID => jiosaavn::check(http).await,
        monochrome::ID => monochrome::check(),
        navidrome::ID => navidrome::check(http, module).await,
        _ => Err("There's nothing to check here.".into()),
    }
}

pub async fn search_tracks(http: &reqwest::Client, module: &Module, query: &str) -> Result<Vec<SongItem>, String> {
    if module.id != monochrome::ID {
        return Err("This source doesn't provide catalog search.".into());
    }
    monochrome::search(http, query).await
}

pub async fn play_track(http: &reqwest::Client, module: &Module, track_id: &str) -> Result<Found, String> {
    if module.id != monochrome::ID {
        return Err("This source doesn't provide direct track playback.".into());
    }
    monochrome::play_track(http, module, track_id).await
}

pub async fn authenticate_monochrome(http: &reqwest::Client, token: &str) -> Result<String, String> {
    monochrome::authenticate(http, token).await
}

fn value(module: &Module, key: &str) -> String {
    module.settings.iter().find(|setting| setting.key == key).map(|setting| module.value(setting)).unwrap_or_default()
}

fn query(track: &Track) -> String {
    let artist = split_artists(&track.artist).into_iter().next().unwrap_or_default();
    format!("{} {artist}", song_name(track)).trim().to_string()
}

// the title by itself, since uploads on youtube often put the artist in front of it and that finds nothing anywhere else
fn song_name(track: &Track) -> String {
    let title = clean_title(&track.title);
    let Some((before, after)) = title.split_once(" - ") else { return title };
    let bare = |name: &str| normal(name).replace(' ', "");
    let named = bare(before);
    let is_artist = named.chars().count() > 1 && split_artists(&track.artist).iter().any(|artist| bare(artist).contains(&named));
    if is_artist && !after.trim().is_empty() { after.trim().to_string() } else { title }
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string).or_else(|| value.is_number().then(|| value.to_string())).filter(|text| !text.is_empty())
}

// one search result, in the shape the matcher compares
fn song(id: String, title: String, artists: Vec<String>, album: Option<String>, seconds: Option<i64>) -> SongItem {
    SongItem {
        id,
        title,
        artists: artists.into_iter().map(|name| ArtistRef { name, id: None }).collect(),
        album: album.map(|name| AlbumRef { name, id: String::new() }),
        duration: seconds,
        thumbnail: String::new(),
        explicit: false,
        music_video_type: None,
        source: None,
    }
}

fn closest(track: &Track, songs: Vec<SongItem>) -> Option<SongItem> {
    let wanted = crate::import::Track {
        title: song_name(track),
        artist: track.artist.clone(),
        album: track.album.clone(),
        duration_ms: track.duration_secs.map(|secs| secs * 1000),
        ..Default::default()
    };
    best_of(&wanted, songs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_artist_in_front_of_the_title_is_left_out() {
        let name = |title: &str, artist: &str| song_name(&Track { title: title.into(), artist: artist.into(), ..Default::default() });
        assert_eq!(name("Raim Laode - Lesung Pipi (Official Music Video)", "Raim Laode"), "Lesung Pipi");
        assert_eq!(name("Coldplay - Yellow", "ColdplayVEVO"), "Yellow");
        assert_eq!(name("Yellow", "Coldplay"), "Yellow");
        assert_eq!(name("Alone - Together", "Someone Else"), "Alone - Together");
    }
}
