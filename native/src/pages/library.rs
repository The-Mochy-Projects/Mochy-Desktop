// the library tab, your lists behind the phone's tabs with one search field and one sort button for all of them

use super::artwork::CoverChoice;
use super::drawn_cover::Drawn;
use super::library_head::{self, nothing, Head, Top, DEVICES, HISTORY, LIKED, PLAYLISTS};
use super::library_home::{cards, first_line, heading};
use super::library_tiles::{across, grid, waiting, Tile};
use super::shelves::Frame;
use super::song_rows::{self, Pick, Rows};
use super::sorting::{Place, Sorting};
use super::{Covers, Opened};
use crate::i18n::{tr, tr_str};
use crate::ui::{col, id, row, El, Ui};
use crate::widgets::look_button;
use mochy_core::library::{LibrarySnapshot, PlaylistSummary};
use mochy_core::youtube::models::{PlaylistItem, SongItem, YTItem};
use std::collections::HashSet;

// how many of the last played songs the first tab shows
const LATELY: usize = 12;
// rows go in two columns from here on
const TWO_COLUMNS: f32 = 940.0;

// what clicking inside the library asked the shell to do
#[derive(Clone, Debug)]
pub enum LibraryAction {
    None,
    Open(Opened),
    Tab(usize),
    Play(Vec<SongItem>, usize),
    Shuffle(Vec<SongItem>),
    // a right click on a song or a playlist, for its sheet
    Menu(YTItem),
    // the new playlist tile, which opens the playlist sheet
    NewPlaylist,
}

// what the page borrows from the shell while it's built
pub struct Around<'a> {
    pub head: &'a Head,
    pub sorting: Sorting,
    pub playing: Option<&'a str>,
    // how many songs are saved here and the newest two covers
    pub downloads: &'a (usize, Vec<String>),
}

#[derive(Default)]
pub struct LibraryPage {
    snapshot: Option<LibrarySnapshot>,
    // parsed once whenever a snapshot lands so every frame borrows them
    choices: Vec<Option<CoverChoice>>,
    device_choices: Vec<Option<CoverChoice>>,
    pub tab: usize,
    pub query: String,
    // goes up with every snapshot, so the lists below know when to sort again
    edition: u64,
    shown: Shown,
}

// the open tab's songs and playlists, sorted and searched, worked out only when something about them changed
#[derive(Default)]
struct Shown {
    made_for: Option<(u64, usize, String, Sorting)>,
    songs: Vec<SongItem>,
    own: Vec<usize>,
    device: Vec<usize>,
}

impl LibraryPage {
    pub fn new() -> Self {
        Self::default()
    }

    // replaces the shown library when a fresh snapshot arrives from the backend
    pub fn accept(&mut self, snapshot: LibrarySnapshot) {
        self.choices = snapshot.playlists.iter().map(|p| parse_cover_choice(p.cover.as_deref())).collect();
        self.device_choices = snapshot.device_playlists.iter().map(|p| parse_cover_choice(p.cover.as_deref())).collect();
        self.snapshot = Some(snapshot);
        self.edition += 1;
    }

    pub fn snapshot(&self) -> Option<&LibrarySnapshot> {
        self.snapshot.as_ref()
    }

    pub fn edition(&self) -> u64 {
        self.edition
    }

    // the list on the open tab that can be put in an order
    pub fn place(&self) -> Option<Place> {
        match self.tab {
            PLAYLISTS | DEVICES => Some(Place::Playlists),
            LIKED => Some(Place::Liked),
            HISTORY => Some(Place::History),
            _ => None,
        }
    }

    fn sort_out(&mut self, sorting: Sorting) {
        let Some(snap) = &self.snapshot else { return };
        let query = self.query.trim().to_lowercase();
        let wanted = (self.edition, self.tab, query, sorting);
        if self.shown.made_for.as_ref() == Some(&wanted) {
            return;
        }
        let query = wanted.2.as_str();
        let pool: Vec<SongItem> = match self.tab {
            LIKED => found_in(&snap.liked_songs, query),
            HISTORY => found_in(&snap.recent_songs, query),
            // a search on the first tab looks through everything once
            0 if !query.is_empty() => {
                let mut seen = HashSet::new();
                snap.liked_songs.iter().chain(&snap.recent_songs).filter(|s| is_match(s, query) && seen.insert(s.id.as_str())).cloned().collect()
            }
            _ => Vec::new(),
        };
        let order = sorting.songs(&pool, &snap.plays);
        let mut pool: Vec<Option<SongItem>> = pool.into_iter().map(Some).collect();
        self.shown.songs = order.into_iter().filter_map(|i| pool[i].take()).collect();
        let named = |p: &PlaylistSummary| query.is_empty() || p.name.to_lowercase().contains(query);
        self.shown.own = sorting.playlists(&snap.playlists).into_iter().filter(|&i| named(&snap.playlists[i])).collect();
        self.shown.device = sorting.playlists(&snap.device_playlists).into_iter().filter(|&i| named(&snap.device_playlists[i])).collect();
        self.shown.made_for = Some(wanted);
    }

    pub fn view<'a>(&'a mut self, ui: &mut Ui, covers: &mut Covers<'_>, frame: &Frame, around: &Around<'a>) -> (El<'a>, LibraryAction) {
        let line = self.snapshot.as_ref().map_or_else(|| tr_str("Loading your library…").to_string(), library_summary);
        let sort = self.place().map(|place| (place, place.label(around.sorting.by)));
        let top = library_head::view(ui, frame, &mut self.query, Top { head: around.head, tab: self.tab, line, sort });
        self.sort_out(around.sorting);
        let this: &'a Self = self;
        let mut action = LibraryAction::None;
        let width = frame.width - frame.content_x - frame.gutter;
        let page = col().scroll_y(id("library")).w_full().h_full().pad(frame.top, frame.gutter, frame.bottom, frame.content_x).child(top);
        let Some(snap) = &this.snapshot else { return (page.child(waiting(width)), action) };
        let is_searching = !this.query.trim().is_empty();
        let body = match this.tab {
            0 if is_searching => this.results(ui, covers, snap, around, width, &mut action),
            0 => this.home(ui, covers, snap, around, width, &mut action),
            PLAYLISTS => this.playlists(ui, covers, snap, width, is_searching, &mut action),
            LIKED | HISTORY => this.songs(ui, covers, around, width, is_searching, &mut action),
            _ => this.devices(ui, covers, snap, width, &mut action),
        };
        (page.child(body), action)
    }

    fn home<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, snap: &'a LibrarySnapshot, around: &Around<'a>, width: f32, action: &mut LibraryAction) -> El<'a> {
        let mut page = col().w_full().child(cards(ui, covers, snap, around.downloads, width, action));
        let mut pinned: Vec<Tile<'a>> = snap.playlists.iter().zip(&self.choices).filter(|(p, _)| p.is_pinned).map(|(p, c)| Tile::List(p, c.as_ref())).collect();
        // a few playlists share one line, pinned ones first, and only a fuller library gets a part for each
        let is_small = own_count(snap) < across(width);
        if !pinned.is_empty() && !is_small {
            page = page.child(heading(ui, "Pinned", None)).child(grid(ui, covers, "lib-pinned", std::mem::take(&mut pinned), width, action));
        }
        let rest = snap.playlists.iter().zip(&self.choices).filter(|(p, _)| !p.is_pinned);
        let kept = snap.device_playlists.iter().zip(&self.device_choices).filter(|(p, _)| p.in_my_playlists);
        let mut yours: Vec<Tile<'a>> = pinned.into_iter().chain(rest.chain(kept).map(|(p, c)| Tile::List(p, c.as_ref()))).collect();
        yours.insert(0, Tile::New);
        if ui.clicked(id("lib-all-playlists")) {
            *action = LibraryAction::Tab(PLAYLISTS);
        }
        page = page.child(heading(ui, "Your playlists", Some("lib-all-playlists"))).child(grid(ui, covers, "lib-yours", first_line(yours, width), width, action));
        if snap.recent_songs.is_empty() {
            return page;
        }
        if ui.clicked(id("lib-all-history")) {
            *action = LibraryAction::Tab(HISTORY);
        }
        let songs = &snap.recent_songs;
        let list = Rows { songs: &songs[..songs.len().min(LATELY)], key: "lib-recent", columns: columns(width), width, playing: around.playing, extras: None };
        let (rows, pick) = song_rows::view(ui, covers, &list);
        picked(pick, songs, action);
        page.child(heading(ui, "Played lately", Some("lib-all-history"))).child(rows)
    }

    // everything whose name has the words in it, playlists first
    fn results<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, snap: &'a LibrarySnapshot, around: &Around<'a>, width: f32, action: &mut LibraryAction) -> El<'a> {
        let lists: Vec<Tile<'a>> = self.own_tiles(snap).chain(self.device_tiles(snap, false)).collect();
        if lists.is_empty() && self.shown.songs.is_empty() {
            return nothing(ui, "search", "Nothing by that name", "Try a song, an artist or one of your playlists.", None);
        }
        let mut page = col().w_full();
        if !lists.is_empty() {
            page = page.child(heading(ui, "Playlists", None).margin(0.0, 0.0, 16.0, 2.0)).child(grid(ui, covers, "lib-found", lists, width, action));
        }
        if !self.shown.songs.is_empty() {
            let list = Rows { songs: &self.shown.songs, key: "lib-found-song", columns: 1, width, playing: around.playing, extras: None };
            let (rows, pick) = song_rows::view(ui, covers, &list);
            picked(pick, &self.shown.songs, action);
            page = page.child(heading(ui, "Songs", None)).child(rows);
        }
        page
    }

    fn playlists<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, snap: &'a LibrarySnapshot, width: f32, is_searching: bool, action: &mut LibraryAction) -> El<'a> {
        let mut tiles = if is_searching { Vec::new() } else { vec![Tile::New, Tile::Liked(&snap.liked_songs)] };
        tiles.extend(self.own_tiles(snap));
        // a device's playlists someone chose to keep among their own, still read only
        tiles.extend(self.device_tiles(snap, true));
        if tiles.is_empty() {
            return nothing(ui, "search", "Nothing by that name", "None of your playlists are called that.", None);
        }
        grid(ui, covers, "lib-playlist", tiles, width, action)
    }

    fn songs<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, around: &Around<'a>, width: f32, is_searching: bool, action: &mut LibraryAction) -> El<'a> {
        let songs = &self.shown.songs;
        if songs.is_empty() {
            return match (is_searching, self.tab) {
                (true, _) => nothing(ui, "search", "Nothing by that name", "Try another title or artist.", None),
                (_, LIKED) => nothing(ui, "heart", "No liked songs yet", "Press the heart on a song and it's kept here.", None),
                _ => nothing(ui, "clock", "Nothing played yet", "What you listen to shows up here.", None),
            };
        }
        let key = if self.tab == LIKED { "lib-liked-row" } else { "lib-history" };
        let list = Rows { songs, key, columns: 1, width, playing: around.playing, extras: None };
        let (rows, pick) = song_rows::view(ui, covers, &list);
        picked(pick, songs, action);
        col().w_full().child(play_buttons(ui, songs, action)).child(rows)
    }

    fn devices<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, snap: &'a LibrarySnapshot, width: f32, action: &mut LibraryAction) -> El<'a> {
        if snap.device_playlists.is_empty() {
            return nothing(ui, "phone", "Your phone's playlists go here", "Pair a phone with Mochy on it and its playlists show up on this page.", Some(("lib-pair", "Pair a phone")));
        }
        let tiles: Vec<Tile<'a>> = self.device_tiles(snap, false).collect();
        if tiles.is_empty() {
            return nothing(ui, "search", "Nothing by that name", "None of your phone's playlists are called that.", None);
        }
        grid(ui, covers, "lib-device", tiles, width, action)
    }

    fn own_tiles<'a>(&'a self, snap: &'a LibrarySnapshot) -> impl Iterator<Item = Tile<'a>> {
        self.shown.own.iter().map(|&i| Tile::List(&snap.playlists[i], self.choices[i].as_ref()))
    }

    fn device_tiles<'a>(&'a self, snap: &'a LibrarySnapshot, only_kept: bool) -> impl Iterator<Item = Tile<'a>> {
        self.shown.device.iter().filter(move |&&i| !only_kept || snap.device_playlists[i].in_my_playlists).map(|&i| Tile::List(&snap.device_playlists[i], self.device_choices[i].as_ref()))
    }
}

fn columns(width: f32) -> usize {
    if width > TWO_COLUMNS { 2 } else { 1 }
}

fn picked(pick: Option<Pick>, songs: &[SongItem], action: &mut LibraryAction) {
    match pick {
        Some(Pick::Play(i)) => *action = LibraryAction::Play(songs.to_vec(), i),
        Some(Pick::Menu(i)) => *action = LibraryAction::Menu(YTItem::Song(songs[i].clone())),
        None => {}
    }
}

fn play_buttons<'a>(ui: &mut Ui, songs: &[SongItem], action: &mut LibraryAction) -> El<'a> {
    let (play, shuffle) = (id("lib-list-play"), id("lib-list-shuffle"));
    if ui.clicked(play) {
        *action = LibraryAction::Play(songs.to_vec(), 0);
    }
    if ui.clicked(shuffle) {
        *action = LibraryAction::Shuffle(songs.to_vec());
    }
    row().gap(10.0).margin(0.0, 0.0, 16.0, 0.0).child(look_button(ui, play, "primary", Some("play"), "Play")).child(look_button(ui, shuffle, "", Some("shuffle"), "Shuffle"))
}

fn found_in(songs: &[SongItem], query: &str) -> Vec<SongItem> {
    songs.iter().filter(|s| is_match(s, query)).cloned().collect()
}

// whether a song's title, artists or album have the words in them, which are lowercase already
pub fn is_match(song: &SongItem, query: &str) -> bool {
    query.is_empty()
        || song.title.to_lowercase().contains(query)
        || song.artists.iter().any(|a| a.name.to_lowercase().contains(query))
        || song.album.as_ref().is_some_and(|a| a.name.to_lowercase().contains(query))
}

// turns a stored playlist cover value into a drawn style or a picked file path
pub fn parse_cover_choice(raw: Option<&str>) -> Option<CoverChoice> {
    let value = raw?.trim();
    if value.is_empty() {
        return None;
    }
    match Drawn::from_key(value) {
        Some(drawn) => Some(CoverChoice::Generated(drawn)),
        None => Some(CoverChoice::Picked(value.to_string())),
    }
}

// a playlist of yours as an item, which is all its sheet needs to know
pub(crate) fn playlist_item(id: &str, name: &str) -> YTItem {
    YTItem::Playlist(PlaylistItem { id: id.to_string(), title: name.to_string(), author: None, song_count_text: None, thumbnail: None })
}

pub fn song_count(count: usize) -> String {
    let label: String = match count {
        0 => "No songs yet".into(),
        1 => "1 song".into(),
        n => format!("{n} songs"),
    };
    tr(label.into()).into_owned()
}

// your own playlists and the ones from a device you put among them
pub fn own_count(snap: &LibrarySnapshot) -> usize {
    snap.playlists.len() + snap.device_playlists.iter().filter(|p| p.in_my_playlists).count()
}

fn library_summary(snap: &LibrarySnapshot) -> String {
    let playlists = match own_count(snap) {
        0 => None,
        1 => Some("1 playlist".to_string()),
        n => Some(format!("{n} playlists")),
    };
    let liked = match snap.liked_songs.len() {
        0 => None,
        1 => Some("1 liked song".to_string()),
        n => Some(format!("{n} liked songs")),
    };
    let said: Vec<String> = [playlists, liked].into_iter().flatten().map(|words| tr(words.into()).into_owned()).collect();
    if said.is_empty() { tr_str("Your playlists and liked songs").into() } else { said.join(" · ") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::drawn_cover::CoverStyle;

    #[test]
    fn stored_cover_parses_styles_and_paths() {
        assert_eq!(parse_cover_choice(None), None);
        assert_eq!(parse_cover_choice(Some("   ")), None);
        assert_eq!(parse_cover_choice(Some("gt")), Some(CoverChoice::Generated(CoverStyle::GradientTop.into())));
        assert_eq!(parse_cover_choice(Some("bd")), Some(CoverChoice::Generated(CoverStyle::Backdrop.into())));
        assert_eq!(parse_cover_choice(Some("/covers/img.1.jpg")), Some(CoverChoice::Picked("/covers/img.1.jpg".into())));
    }
}
