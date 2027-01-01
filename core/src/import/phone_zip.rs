// opens what the phone app saves, both its export and the older backup, and reads the library inside

use super::mend::mend;
use crate::library::{Arrival, NewList, RemoteLibrary, RemotePlaylist};
use crate::link::snapshot;
use crate::youtube::models::SongItem;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

// the newest export format this reads
const FORMAT: i64 = 1;
const LIBRARY: &str = "database/library.db";
// what the backups from before the export called it
const OLD_LIBRARY: &str = "mochy.db";
// far more than a real one, so a broken or made up file can't fill the disk
const BIGGEST_LIBRARY: u64 = 1024 * 1024 * 1024;
const BIGGEST_MANIFEST: u64 = 256 * 1024;
const BIGGEST_COVER: u64 = 8 * 1024 * 1024;
const BIGGEST_SETTINGS: u64 = 16 * 1024 * 1024;

const NOT_OURS: &str = "This isn't a Mochy backup. On your phone, open Mochy, go to Settings and export your data, then pick that file.";
const DAMAGED: &str = "This backup is damaged, so its library can't be read. Export it from your phone again.";

pub struct Backup {
    pub arrivals: Vec<Arrival>,
    // songs that are only files on the phone, which nothing here could play
    pub left_behind: usize,
    pub owner: Owner,
}

// who the phone's profile says it belongs to
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owner {
    pub name: Option<String>,
    // the picture itself, since the phone's path to it means nothing here
    pub photo: Option<Vec<u8>>,
}

// folder is where covers from the backup are kept, and the database is unpacked next to it for a moment
pub fn open(path: &Path, covers: &Path) -> Result<Backup, String> {
    let file = File::open(path).map_err(|_| "Couldn't open that file. Check that it's still there and try again.")?;
    let mut zip = ZipArchive::new(file).map_err(|_| NOT_OURS)?;
    check_version(&mut zip)?;
    let name = [LIBRARY, OLD_LIBRARY].into_iter().find(|name| zip.index_for_name(name).is_some()).ok_or(NOT_OURS)?;
    let unpacked = Unpacked::take(&mut zip, name, covers.parent().unwrap_or(covers))?;
    let mut remote = snapshot::read(&unpacked.0, "import", i64::MIN).map_err(|_| DAMAGED)?;
    remote.playlists.retain(|p| !p.song_ids.is_empty());
    let details = details(&unpacked.0);
    let left_behind = leave_files_behind(&mut remote);
    let lists = std::mem::take(&mut remote.playlists);
    let mut arrivals = vec![likes_and_plays(&remote)];
    for list in lists {
        let more = details.get(&list.id).cloned().unwrap_or_default();
        arrivals.push(playlist(&mut zip, &remote, list, more, covers));
    }
    Ok(Backup { arrivals, left_behind, owner: owner(&mut zip) })
}

// the older backups keep their settings in a form this doesn't read, so those come without a profile
fn owner(zip: &mut ZipArchive<File>) -> Owner {
    let Some(settings) = read_entry(zip, "settings/settings.json", BIGGEST_SETTINGS).and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()) else { return Owner::default() };
    let setting = |name: &str| settings.get(name)?.get("v")?.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    let photo = setting("profilePicUri").and_then(|address| Some(format!("files/{}", address.rsplit('/').next().filter(|name| !name.is_empty())?)));
    Owner { name: setting("username"), photo: photo.and_then(|path| read_entry(zip, &path, BIGGEST_COVER)) }
}

fn read_entry(zip: &mut ZipArchive<File>, name: &str, most: u64) -> Option<Vec<u8>> {
    let entry = zip.by_name(name).ok().filter(|entry| entry.size() <= most)?;
    let mut raw = Vec::new();
    if entry.take(most).read_to_end(&mut raw).is_err() {
        return mended(zip, name, most);
    }
    (!raw.is_empty()).then_some(raw)
}

fn mended(zip: &mut ZipArchive<File>, name: &str, most: u64) -> Option<Vec<u8>> {
    let index = zip.index_for_name(name)?;
    let entry = zip.by_index_raw(index).ok()?;
    let (size, checksum) = (usize::try_from(entry.size()).ok()?, entry.crc32());
    let mut packed = Vec::new();
    entry.take(most * 2).read_to_end(&mut packed).ok()?;
    mend(&packed, size, checksum)
}

fn check_version(zip: &mut ZipArchive<File>) -> Result<(), String> {
    let Ok(entry) = zip.by_name("manifest.json") else { return Ok(()) };
    let mut raw = Vec::new();
    entry.take(BIGGEST_MANIFEST).read_to_end(&mut raw).map_err(|_| DAMAGED)?;
    let manifest: Value = serde_json::from_slice(&raw).map_err(|_| NOT_OURS)?;
    let version = manifest.get("version").and_then(Value::as_i64).unwrap_or(FORMAT);
    if version > FORMAT {
        return Err("This backup comes from a newer Mochy than this one. Update Mochy here and try again.".into());
    }
    Ok(())
}

// the database on disk while it's being read, gone again as soon as this is dropped
struct Unpacked(PathBuf);

impl Unpacked {
    fn take(zip: &mut ZipArchive<File>, name: &str, folder: &Path) -> Result<Self, String> {
        let no_room = |_| "Couldn't unpack the backup. Check that there's enough space on this computer.".to_string();
        std::fs::create_dir_all(folder).map_err(no_room)?;
        let unpacked = Self(folder.join(format!("import-{}.db", uuid::Uuid::new_v4())));
        let mut entry = zip.by_name(name).map_err(|_| DAMAGED)?.take(BIGGEST_LIBRARY);
        let mut head = [0u8; 100];
        entry.read_exact(&mut head).map_err(|_| DAMAGED)?;
        if !head.starts_with(b"SQLite format 3\0") {
            return Err(DAMAGED.into());
        }
        // older backups say they have a log file next to them, which never came along, and sqlite would refuse to open one without it
        head[18] = 1;
        head[19] = 1;
        let mut out = File::create(&unpacked.0).map_err(no_room)?;
        out.write_all(&head).map_err(no_room)?;
        std::io::copy(&mut entry, &mut out).map_err(|_| DAMAGED)?;
        if entry.limit() == 0 {
            return Err(DAMAGED.into());
        }
        Ok(unpacked)
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// what the shared reader leaves out, the playlist's twin on youtube and where its picture was on the phone
#[derive(Clone, Default)]
struct Details {
    youtube_id: Option<String>,
    picture: Option<String>,
}

// phones on older versions miss some of these columns, and then their playlists simply have no details
fn details(db: &Path) -> HashMap<String, Details> {
    let read = || -> rusqlite::Result<HashMap<String, Details>> {
        let db = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let mut stmt = db.prepare("SELECT id, browseId, thumbnailUrl FROM playlist")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, Details { youtube_id: r.get(1)?, picture: r.get(2)? })))?;
        Ok(rows.flatten().collect())
    };
    read().unwrap_or_default()
}

// takes out songs that only exist as files on the phone, and says how many there were
fn leave_files_behind(remote: &mut RemoteLibrary) -> usize {
    let before = remote.songs.len();
    remote.songs.retain(|id, song| song.source.is_none() && super::is_video_id(id));
    before - remote.songs.len()
}

fn likes_and_plays(remote: &RemoteLibrary) -> Arrival {
    let mut likes: Vec<(&SongItem, i64)> = remote.liked.iter().filter_map(|(id, at)| Some((remote.songs.get(id)?, *at))).collect();
    likes.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    let played: HashSet<&String> = remote.events.iter().map(|(id, _, _)| id).collect();
    Arrival {
        songs: likes.iter().map(|(song, _)| (*song).clone()).collect(),
        // some old likes have no date, and those stay without one
        liked_at: likes.iter().map(|(_, at)| if *at > 0 { snapshot::phone_to_utc(*at) } else { 0 }).collect(),
        // played songs come along without being liked, since a play only counts for a song that's known here
        known: remote.songs.values().filter(|song| played.contains(&song.id)).cloned().collect(),
        plays: remote.events.clone(),
        ..Arrival::default()
    }
}

fn playlist(zip: &mut ZipArchive<File>, remote: &RemoteLibrary, list: RemotePlaylist, more: Details, covers: &Path) -> Arrival {
    let songs = list.song_ids.iter().filter_map(|id| remote.songs.get(id).cloned()).collect();
    // a picture that lived on the phone is in the backup under the same file name
    let cover = match list.cover {
        Some(cover) if cover.starts_with("link-playlist-art:") => more.picture.as_deref().and_then(|picture| keep_cover(zip, picture, covers)),
        cover => cover,
    };
    let youtube_id = more.youtube_id.filter(|id| !id.is_empty()).map(|id| id.trim_start_matches("VL").to_string());
    let list = NewList { key: format!("phone:{}", list.id), name: list.name, description: list.description, cover, youtube_id };
    Arrival { list: Some(list), songs, ..Arrival::default() }
}

fn keep_cover(zip: &mut ZipArchive<File>, picture: &str, covers: &Path) -> Option<String> {
    let name = picture.split(['?', '#']).next()?.rsplit('/').next().filter(|name| !name.is_empty())?;
    let is_it = |entry: &str| entry.starts_with("files/") && entry.rsplit('/').next() == Some(name);
    let entry = zip.file_names().flatten().find(|entry| is_it(entry))?.into_owned();
    let bytes = read_entry(zip, &entry, BIGGEST_COVER)?;
    let kind = image::guess_format(&bytes).ok()?.extensions_str().first()?;
    let kept = covers.join(format!("img.import-{}.{kind}", uuid::Uuid::new_v4()));
    crate::storage::atomic_write(&kept, &bytes).ok()?;
    Some(kept.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use zip::write::SimpleFileOptions;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mochy-phone-zip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // a phone's library in miniature, with a like, a song that's only a file, a playlist and two plays
    fn database(dir: &Path) -> Vec<u8> {
        let path = dir.join("phone.db");
        let _ = std::fs::remove_file(&path);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE song (id TEXT, title TEXT, duration INTEGER, thumbnailUrl TEXT, albumId TEXT, albumName TEXT, explicit INTEGER, liked INTEGER, likedDate INTEGER, isLocal INTEGER);
             CREATE TABLE artist (id TEXT, name TEXT);
             CREATE TABLE song_artist_map (songId TEXT, artistId TEXT, position INTEGER);
             CREATE TABLE playlist (id TEXT, name TEXT, browseId TEXT, thumbnailUrl TEXT, description TEXT);
             CREATE TABLE playlist_song_map (playlistId TEXT, songId TEXT, position INTEGER);
             CREATE TABLE event (songId TEXT, timestamp INTEGER, playTime INTEGER);
             INSERT INTO song VALUES ('aaaaaaaaaaa', 'Ditto', 186, 'https://a/1.jpg', NULL, NULL, 0, 1, 1700000000000, 0), ('bbbbbbbbbbb', 'OMG', 212, NULL, NULL, NULL, 0, 0, NULL, 0), ('LOCAL_1', 'Demo', 100, NULL, NULL, NULL, 0, 1, 1700000000000, 1);
             INSERT INTO artist VALUES ('UCabc', 'NewJeans');
             INSERT INTO song_artist_map VALUES ('aaaaaaaaaaa', 'UCabc', 0);
             INSERT INTO playlist VALUES ('LP1', 'Mine', 'VLPLxyz', '/data/user/0/com.mochyy.mochymusic/files/covers/mine.png', 'what I play');
             INSERT INTO playlist_song_map VALUES ('LP1', 'bbbbbbbbbbb', 1), ('LP1', 'aaaaaaaaaaa', 0), ('LP1', 'LOCAL_1', 2);
             INSERT INTO event VALUES ('bbbbbbbbbbb', 1700000000000, 200000), ('LOCAL_1', 1700000000000, 1);",
        )
        .unwrap();
        drop(db);
        let mut bytes = std::fs::read(path).unwrap();
        // the way a database that had a log file next to it says so
        bytes[18] = 2;
        bytes[19] = 2;
        bytes
    }

    fn zip_of(dir: &Path, files: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join("backup.zip");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, bytes) in files {
            zip.start_file(*name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    fn picture() -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    #[tokio::test]
    async fn an_export_brings_likes_playlists_covers_and_plays() {
        let dir = folder("export");
        let library = Library::open(dir.join("here").join("Library.json"));
        let zip = zip_of(&dir, &[("manifest.json", br#"{"version":1}"#), (LIBRARY, &database(&dir)), ("files/covers/mine.png", &picture())]);
        let backup = open(&zip, &library.covers_dir()).unwrap();
        assert_eq!(backup.left_behind, 1);
        let brought = library.bring_in(backup.arrivals).await.unwrap();
        assert_eq!((brought.liked, brought.playlists, brought.in_playlists, brought.plays), (1, 1, 2, 1));
        let (list, songs) = library.own_playlists().await.remove(0);
        assert_eq!((list.name.as_str(), list.description.as_deref(), list.youtube_id()), ("Mine", Some("what I play"), Some("PLxyz")));
        assert_eq!(songs.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert!(Path::new(&list.cover.unwrap()).is_file());
        // nothing of the unpacked database is left lying around
        assert!(!std::fs::read_dir(dir.join("here")).unwrap().flatten().any(|f| f.path().extension().is_some_and(|e| e == "db")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn older_backups_open_too_and_strangers_are_turned_away() {
        let dir = folder("older");
        let covers = dir.join("covers");
        let old = zip_of(&dir, &[("settings.preferences_pb", b"x"), (OLD_LIBRARY, &database(&dir))]);
        assert_eq!(open(&old, &covers).unwrap().arrivals.len(), 2);
        assert!(open(&zip_of(&dir, &[("holiday.txt", b"hello")]), &covers).is_err_and(|e| e == NOT_OURS));
        assert!(open(&zip_of(&dir, &[(LIBRARY, &[7; 200])]), &covers).is_err_and(|e| e == DAMAGED));
        let newer = zip_of(&dir, &[("manifest.json", br#"{"version":2}"#), (LIBRARY, &database(&dir))]);
        assert!(open(&newer, &covers).is_err_and(|e| e.contains("newer Mochy")));
        std::fs::write(dir.join("not.zip"), "hello").unwrap();
        assert!(open(&dir.join("not.zip"), &covers).is_err_and(|e| e == NOT_OURS));
        let _ = std::fs::remove_dir_all(dir);
    }

    // run with MOCHY_BACKUP pointing at a real export to see what comes out of it
    #[tokio::test]
    #[ignore]
    async fn a_real_backup_opens() {
        let dir = folder("real");
        let library = Library::open(dir.join("Library.json"));
        let path = PathBuf::from(std::env::var("MOCHY_BACKUP").expect("a backup to open"));
        let backup = open(&path, &library.covers_dir()).unwrap();
        println!("{} songs stay on the phone", backup.left_behind);
        println!("{:?}", library.bring_in(backup.arrivals).await.unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn brings_the_name_and_photo_from_the_phone() {
        let dir = folder("owner");
        let settings = br#"{"username":{"t":"s","v":" Sam "},"profilePicUri":{"t":"s","v":"file:///data/user/0/com.mochyy.mochymusic/files/profile_pic_1.jpg"}}"#;
        let path = zip_of(&dir, &[(LIBRARY, &database(&dir)), ("settings/settings.json", settings), ("files/profile_pic_1.jpg", b"photo")]);
        let owner = open(&path, &dir.join("covers")).unwrap().owner;
        assert_eq!(owner, Owner { name: Some("Sam".into()), photo: Some(b"photo".to_vec()) });
        let path = zip_of(&dir, &[(OLD_LIBRARY, &database(&dir)), ("settings/settings.json", b"[]")]);
        assert_eq!(open(&path, &dir.join("covers")).unwrap().owner, Owner::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}
