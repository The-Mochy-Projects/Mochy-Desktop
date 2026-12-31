// remembers how a music video lines up with a song, so the same pair played again downloads neither sound.
// lining up takes megabytes of both, and every ask counts towards youtube deciding the app is a bot and
// holding its links back. which video goes with a song isn't kept, so it can still change from play to play

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

// past this many pairs the oldest are let go, so the file stays small
const MOST_PAIRS: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinedUp {
    // none when its sound isn't the song's
    pub offsets: Option<Vec<(f64, f64)>>,
    // whether the whole of both was compared, which also catches a scene cut into the middle
    pub whole: bool,
    at: u64,
}

static MEMORY: Mutex<Option<(PathBuf, HashMap<String, LinedUp>)>> = Mutex::new(None);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn key(song: &str, video: &str) -> String {
    format!("{song} {video}")
}

fn read(path: &Path) -> HashMap<String, LinedUp> {
    let Some(Value::Object(all)) = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()) else {
        return HashMap::new();
    };
    all.into_iter()
        .filter_map(|(key, entry)| {
            let offsets = match entry.get("offsets")? {
                Value::Null => None,
                Value::Array(points) => Some(points.iter().filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect()),
                _ => return None,
            };
            let whole = entry.get("whole").and_then(Value::as_bool).unwrap_or(false);
            let at = entry.get("at").and_then(Value::as_u64).unwrap_or(0);
            Some((key, LinedUp { offsets, whole, at }))
        })
        .collect()
}

fn write(path: &Path, all: &HashMap<String, LinedUp>) {
    let body: serde_json::Map<String, Value> = all
        .iter()
        .map(|(key, line)| {
            let offsets = line.offsets.as_ref().map(|points| points.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>());
            (key.clone(), json!({ "offsets": offsets, "whole": line.whole, "at": line.at }))
        })
        .collect();
    if let Ok(bytes) = serde_json::to_vec(&Value::Object(body)) {
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, bytes).is_ok() {
            let _ = std::fs::rename(&temp, path);
        }
    }
}

fn with<T>(dir: &Path, f: impl FnOnce(&Path, &mut HashMap<String, LinedUp>) -> T) -> Option<T> {
    let mut slot = MEMORY.lock().ok()?;
    if slot.is_none() {
        let path = dir.join("video-memory.json");
        let all = read(&path);
        *slot = Some((path, all));
    }
    slot.as_mut().map(|(path, all)| f(path, all))
}

pub(crate) fn lined_up(dir: &Path, song: &str, video: &str) -> Option<LinedUp> {
    with(dir, |_, all| all.get(&key(song, video)).cloned()).flatten()
}

pub(crate) fn remember_lined_up(dir: &Path, song: &str, video: &str, offsets: Option<Vec<(f64, f64)>>, whole: bool) {
    with(dir, |path, all| {
        all.insert(key(song, video), LinedUp { offsets, whole, at: now() });
        if all.len() > MOST_PAIRS {
            if let Some(oldest) = all.iter().min_by_key(|(_, l)| l.at).map(|(k, _)| k.clone()) {
                all.remove(&oldest);
            }
        }
        write(path, all);
    });
}

// videos the listener said not to show for a song, from the player's menu
static BLOCKED: Mutex<Option<(PathBuf, HashMap<String, Vec<String>>)>> = Mutex::new(None);

fn with_blocked<T>(dir: &Path, f: impl FnOnce(&Path, &mut HashMap<String, Vec<String>>) -> T) -> Option<T> {
    let mut slot = BLOCKED.lock().ok()?;
    if slot.is_none() {
        let path = dir.join("video-blocked.json");
        let all = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<HashMap<String, Vec<String>>>(&bytes).ok())
            .unwrap_or_default();
        *slot = Some((path, all));
    }
    slot.as_mut().map(|(path, all)| f(path, all))
}

pub(crate) fn blocked(dir: &Path, song: &str) -> Vec<String> {
    with_blocked(dir, |_, all| all.get(song).cloned().unwrap_or_default()).unwrap_or_default()
}

pub(crate) fn block(dir: &Path, song: &str, video: &str) {
    with_blocked(dir, |path, all| {
        let videos = all.entry(song.to_string()).or_default();
        if !videos.iter().any(|v| v == video) {
            videos.push(video.to_string());
        }
        write_blocked(path, all);
    });
}

// lets every video put away for the song show again
pub(crate) fn unblock(dir: &Path, song: &str) {
    with_blocked(dir, |path, all| {
        if all.remove(song).is_some() {
            write_blocked(path, all);
        }
    });
}

fn write_blocked(path: &Path, all: &HashMap<String, Vec<String>>) {
    if let Ok(bytes) = serde_json::to_vec(all) {
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, bytes).is_ok() {
            let _ = std::fs::rename(&temp, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_how_videos_line_up_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("mochy-video-memory-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        remember_lined_up(&dir, "song", "mv", Some(vec![(0.0, 9.5), (60.0, 24.5)]), true);
        remember_lined_up(&dir, "song", "trailer", None, true);
        // as if the app started again: read back from the file
        *MEMORY.lock().unwrap() = None;
        let line = lined_up(&dir, "song", "mv").unwrap();
        assert_eq!(line.offsets, Some(vec![(0.0, 9.5), (60.0, 24.5)]));
        assert!(line.whole);
        assert_eq!(lined_up(&dir, "song", "trailer").unwrap().offsets, None);
        assert!(lined_up(&dir, "song", "stage").is_none());
        block(&dir, "song", "cover");
        *BLOCKED.lock().unwrap() = None;
        assert_eq!(blocked(&dir, "song"), vec!["cover".to_string()]);
        assert!(blocked(&dir, "other").is_empty());
        unblock(&dir, "song");
        assert!(blocked(&dir, "song").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
