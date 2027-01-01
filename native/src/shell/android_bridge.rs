// the shell's side of android's media notification: what's playing goes into a file the java service reads, and the buttons on the notification leave commands in a folder that are run here

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::Shell;

// how far the reported position may drift from the clock the notification runs by itself before it's told again
const DRIFT: f64 = 1.5;
// a drifting position is told at most this often, so a stalled song doesn't rewrite the file every tick
const MIN_GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct AndroidMediaState {
    dir: Option<PathBuf>,
    // what the notification's buttons asked for, filled by a thread watching the commands folder
    commands: Arc<Mutex<Vec<String>>>,
    last_sent: Option<Published>,
    // where the position was when it was last told, the moment, and whether it was moving
    anchor: Option<(f64, Instant, bool)>,
    seq: u64,
    // the file a local song lives in, kept so its embedded cover is looked up once per song
    art_for: Option<(String, String)>,
}

// everything the notification shows apart from the moving position, kept so only real changes are written
#[derive(Clone, PartialEq)]
struct Published {
    id: String,
    title: String,
    artist: String,
    album: String,
    art_url: String,
    duration_ms: u64,
    state: &'static str,
    liked: bool,
    // the floating mini player's switch in settings, read from the saved prefs
    mini: bool,
}

impl Shell {
    // starts watching for the notification's commands and tells it what's playing
    pub fn start_android_media(&mut self) {
        let Some(base) = std::env::var_os("MOCHY_DATA_DIR") else { return };
        let dir = PathBuf::from(base).join("media");
        let commands_dir = dir.join("commands");
        if std::fs::create_dir_all(&commands_dir).is_err() {
            return;
        }
        // anything left by a run that was killed is stale
        if let Ok(entries) = std::fs::read_dir(&commands_dir) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let queue = self.android_media.commands.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            let Ok(entries) = std::fs::read_dir(&commands_dir) else { continue };
            let mut files: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|ext| ext == "cmd")).collect();
            if files.is_empty() {
                continue;
            }
            files.sort();
            let mut got = false;
            for path in files {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    let _ = std::fs::remove_file(&path);
                    if let Ok(mut queue) = queue.lock() {
                        queue.push(text.trim().to_string());
                        got = true;
                    }
                }
            }
            if got {
                wake();
            }
        });
        self.android_media.dir = Some(dir);
        self.sync_android_media();
    }

    // runs what the notification's buttons asked for since the last frame
    pub(crate) fn poll_android_media(&mut self) {
        if self.android_media.dir.is_none() {
            return;
        }
        let commands: Vec<String> = match self.android_media.commands.lock() {
            Ok(mut queue) => std::mem::take(&mut *queue),
            Err(_) => return,
        };
        for command in commands {
            if self.profiles.gate {
                continue;
            }
            match command.as_str() {
                "play" => self.resume_or_retry(),
                "pause" => self.pause_playback(),
                "toggle" => self.toggle_play(),
                "stop" => self.stop_playback(),
                "next" => self.next(),
                "previous" => self.previous(),
                "like" => self.toggle_like(),
                other => {
                    if let Some(ms) = other.strip_prefix("seek:").and_then(|ms| ms.parse::<f64>().ok()) {
                        self.seek((ms / 1000.0).max(0.0));
                    }
                }
            }
        }
    }

    // writes what the notification should show, only when something really changed or a seek moved the position
    pub(crate) fn sync_android_media(&mut self) {
        let Some(dir) = self.android_media.dir.clone() else { return };
        let next = self.android_media_snapshot();
        let position = if next.state == "stopped" { 0.0 } else { self.player.position().max(0.0) };
        let playing = next.state == "playing";
        let changed = self.android_media.last_sent.as_ref() != Some(&next);
        if !changed {
            let Some((anchor_position, at, was_playing)) = self.android_media.anchor else { return };
            let expected = if was_playing { anchor_position + at.elapsed().as_secs_f64() } else { anchor_position };
            if (position - expected).abs() <= DRIFT || at.elapsed() < MIN_GAP {
                return;
            }
        }
        let art_file = self.android_art_file(&next.id);
        self.android_media.seq += 1;
        let json = serde_json::json!({
            "seq": self.android_media.seq,
            "state": next.state,
            "id": next.id,
            "title": next.title,
            "artist": next.artist,
            "album": next.album,
            "durationMs": next.duration_ms,
            "positionMs": (position * 1000.0) as u64,
            "liked": next.liked,
            "mini": next.mini,
            "artFile": art_file,
            "artUrl": next.art_url,
        })
        .to_string();
        let tmp = dir.join("state.tmp");
        if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, dir.join("state.json")).is_ok() {
            self.android_media.last_sent = Some(next);
            self.android_media.anchor = Some((position, Instant::now(), playing));
        }
    }

    // the audio file of a song from this phone's own folders, whose cover the notification reads out of the file itself
    fn android_art_file(&mut self, song_id: &str) -> String {
        if song_id.is_empty() {
            return String::new();
        }
        if let Some((id, path)) = &self.android_media.art_for {
            if id == song_id {
                return path.clone();
            }
        }
        let path = self.local.tracks.iter().find(|track| track.id == song_id).map(|track| track.path.clone()).unwrap_or_default();
        self.android_media.art_for = Some((song_id.to_string(), path.clone()));
        path
    }

    fn android_media_snapshot(&self) -> Published {
        let has_track = self.current.is_some();
        let state = if !has_track || (!self.player.has_song() && self.play.want_now.is_none()) {
            "stopped"
        } else if self.playing() {
            "playing"
        } else {
            "paused"
        };
        let (id, title, artist, album, thumbnail, song_duration) = match &self.current {
            Some(song) => (
                song.id.clone(),
                song.title.clone(),
                song.artists.iter().map(|artist| artist.name.trim()).filter(|name| !name.is_empty()).collect::<Vec<_>>().join(", "),
                song.album.as_ref().map(|album| album.name.clone()).unwrap_or_default(),
                song.thumbnail.clone(),
                song.duration.filter(|secs| *secs > 0).map(|secs| secs as f64),
            ),
            None => (String::new(), String::new(), String::new(), String::new(), String::new(), None),
        };
        let player_duration = self.player.duration();
        let duration = if player_duration.is_finite() && player_duration > 0.0 { player_duration } else { song_duration.unwrap_or(0.0) };
        Published {
            liked: self.liked_ids.contains(&id),
            mini: self.settings.prefs.get("nowPlaying").and_then(|group| group.get("floatingMini")).and_then(|value| value.as_bool()).unwrap_or(false),
            id,
            title,
            artist,
            album,
            art_url: if thumbnail.starts_with("http") { thumbnail } else { String::new() },
            duration_ms: (duration.max(0.0) * 1000.0) as u64,
            state,
        }
    }
}
