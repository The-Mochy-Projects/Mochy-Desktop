// the songs saved on this computer, under the same top as the library, what's still coming first, then playlists, then every song

use super::artwork::{artwork, playlist_art, Art, Shape};
use super::library::is_match;
use super::library_head::{self, nothing, Head, Top, DOWNLOADS};
use super::library_home::heading;
use super::shelves::Frame;
use super::song_rows::{self, Extra, Pick, Rows};
use super::sorting::{Place, Sorting};
use super::Covers;
use crate::downloads::{offline_song, supported, Download, DownloadPlaylist, Downloads, Status};
use crate::gfx::Color;
use crate::i18n::{current_language, tr, tr_exact, tr_str, Language};
use crate::theme::{bold, font, SURFACE, SURFACE_HOVER, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, id_at, id_pair, image, row, text, text_raw, El, Id, Ui};
use crate::widgets::{bounce, hover, look_button};
use mochy_core::youtube::models::{SongItem, YTItem};
use std::collections::HashMap;

const COVER: f32 = 54.0;
const LIST_COVER: f32 = 72.0;
const LIST_GAP: f32 = 14.0;
const LIST_IDEAL: f32 = 400.0;

pub(crate) enum Action {
    Play(Vec<SongItem>, usize),
    Shuffle(Vec<SongItem>),
    Menu(YTItem),
    Remove { id: String, cancel: bool },
    Retry(SongItem),
    RetryPlaylist(DownloadPlaylist),
    RetryLyrics,
    SaveCovers,
    Ungroup(String),
}

pub(crate) struct Around<'a> {
    pub head: &'a Head,
    pub sorting: Sorting,
    pub plays: &'a HashMap<String, u32>,
    pub playing: Option<&'a str>,
}

// a downloaded playlist with how much of it is here
struct List {
    playlist: DownloadPlaylist,
    ready: Vec<SongItem>,
    missing: usize,
    line: String,
    // its songs' covers, for when it has none of its own saved
    covers: Vec<String>,
}

#[derive(Default)]
pub(crate) struct DownloadsPage {
    // the language is in here since the lines under the names are written once and kept
    made_for: Option<(u64, String, Sorting, Language)>,
    // still coming, or stopped before they were done
    busy: Vec<Download>,
    songs: Vec<SongItem>,
    extras: Vec<Extra>,
    lists: Vec<List>,
    line: String,
    is_empty: bool,
    lacks_lyrics: bool,
    lacks_covers: bool,
}

impl DownloadsPage {
    fn sort_out(&mut self, store: &Downloads, query: &str, around: &Around<'_>) {
        let wanted = (store.edition(), query.trim().to_lowercase(), around.sorting, current_language());
        if self.made_for.as_ref() == Some(&wanted) {
            return;
        }
        let query = wanted.1.as_str();
        let (rows, playlists) = (store.rows(), store.playlists());
        self.is_empty = rows.is_empty() && playlists.is_empty();
        let tracks: HashMap<&str, &Download> = rows.iter().map(|track| (track.song.id.as_str(), track)).collect();
        self.lists = playlists.iter().filter(|p| query.is_empty() || p.title.to_lowercase().contains(query)).map(|p| List::new(p, &tracks)).collect();
        self.lacks_covers = playlists.iter().any(|p| p.cover_file.is_none());
        let (mut ready, busy): (Vec<Download>, Vec<Download>) = rows.into_iter().partition(|row| matches!(row.status, Status::Ready { .. }));
        self.busy = busy;
        self.lacks_lyrics = ready.iter().any(|row| !row.has_lyrics);
        self.lacks_covers |= ready.iter().any(|row| row.cover_file.is_none());
        let bytes: u64 = ready.iter().map(|row| if let Status::Ready { bytes } = row.status { bytes } else { 0 }).sum();
        self.line = match ready.len() {
            0 => tr_str("Songs you can play without internet").into(),
            n => format!("{} · {}", super::library::song_count(n), size(bytes)),
        };
        ready.retain(|row| is_match(&row.song, query));
        ready.sort_by_key(|row| std::cmp::Reverse(row.added));
        let songs: Vec<SongItem> = ready.iter().filter_map(offline_song).collect();
        let order = around.sorting.songs(&songs, around.plays);
        self.songs = order.iter().map(|&i| songs[i].clone()).collect();
        self.extras = order.iter().map(|&i| Extra { cover: ready[i].cover_file.clone(), note: note(&ready[i]) }).collect();
        self.made_for = Some(wanted);
    }

    pub(crate) fn view<'a>(&'a mut self, ui: &mut Ui, covers: &mut Covers<'_>, store: &Downloads, query: &mut String, frame: &Frame, around: &Around<'a>) -> (El<'a>, Option<Action>) {
        self.sort_out(store, query, around);
        let this: &'a Self = self;
        let sort = (!this.songs.is_empty()).then(|| (Place::Downloads, Place::Downloads.label(around.sorting.by)));
        let top = library_head::view(ui, frame, query, Top { head: around.head, tab: DOWNLOADS, line: this.line.clone(), sort });
        let width = frame.width - frame.content_x - frame.gutter;
        let mut page = col().scroll_y(id("downloads-scroll")).w_full().h_full().pad(frame.top, frame.gutter, frame.bottom, frame.content_x).child(top);
        let mut action = None;
        if this.is_empty {
            let line = "Right click a song or playlist and pick Download, then it plays here even without internet.";
            return (page.child(nothing(ui, "download", "Nothing downloaded yet", line, Some(("lib-browse", "Browse your library")))), None);
        }
        if this.songs.is_empty() && this.lists.is_empty() && this.busy.is_empty() {
            return (page.child(nothing(ui, "search", "Nothing by that name", "Try another title or artist.", None)), None);
        }
        page = page.child(this.tools(ui, &mut action));
        if !this.busy.is_empty() {
            page = page.child(section(ui, "On the way"));
            for (i, row) in this.busy.iter().enumerate() {
                page = page.child(busy_row(ui, covers, i, row, &mut action));
            }
        }
        if !this.lists.is_empty() {
            page = page.child(section(ui, "Playlists")).child(this.list_cards(ui, covers, width, &mut action));
        }
        if !this.songs.is_empty() {
            let list = Rows { songs: &this.songs, key: "download-song", columns: 1, width, playing: around.playing, extras: Some(&this.extras) };
            let (rows, pick) = song_rows::view(ui, covers, &list);
            action = match pick {
                Some(Pick::Play(i)) => Some(Action::Play(this.songs.clone(), i)),
                Some(Pick::Menu(i)) => Some(Action::Menu(YTItem::Song(this.songs[i].clone()))),
                None => action,
            };
            page = page.child(section(ui, "Songs")).child(rows);
        }
        (page, action)
    }

    // play and shuffle, and mending what a download came without
    fn tools<'a>(&self, ui: &mut Ui, action: &mut Option<Action>) -> El<'a> {
        let (play, shuffle) = (id("downloads-play"), id("downloads-shuffle"));
        if ui.clicked(play) {
            *action = Some(Action::Play(self.songs.clone(), 0));
        }
        if ui.clicked(shuffle) {
            *action = Some(Action::Shuffle(self.songs.clone()));
        }
        if ui.clicked(id("downloads-lyrics")) {
            *action = Some(Action::RetryLyrics);
        }
        if ui.clicked(id("downloads-covers")) {
            *action = Some(Action::SaveCovers);
        }
        let mut tools = row().w_full().wrap().gap(10.0).align_center();
        if !self.songs.is_empty() {
            tools = tools.child(look_button(ui, play, "primary", Some("play"), "Play")).child(look_button(ui, shuffle, "", Some("shuffle"), "Shuffle"));
        }
        tools
            .child(div().grow(1.0))
            .child_if(self.lacks_lyrics, || library_head::pill(ui, "downloads-lyrics", "lyrics", "Find missing lyrics"))
            .child_if(self.lacks_covers, || library_head::pill(ui, "downloads-covers", "album", "Save missing covers"))
    }

    fn list_cards<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, width: f32, action: &mut Option<Action>) -> El<'a> {
        let n = (((width + LIST_GAP) / (LIST_IDEAL + LIST_GAP)).round() as usize).max(1);
        let each = (width - LIST_GAP * (n - 1) as f32) / n as f32;
        let mut cards = row().w_full().wrap().gap(LIST_GAP);
        for (i, list) in self.lists.iter().enumerate() {
            cards = cards.child(list.card(ui, covers, i, each, action));
        }
        cards
    }
}

impl List {
    fn new(playlist: &DownloadPlaylist, tracks: &HashMap<&str, &Download>) -> Self {
        let wanted = || playlist.songs.iter().filter(|song| supported(song));
        let ready: Vec<SongItem> = wanted().filter_map(|song| offline_song(tracks.get(song.id.as_str())?)).collect();
        let active = wanted().filter(|song| tracks.get(song.id.as_str()).is_some_and(|t| matches!(t.status, Status::Downloading { .. }))).count();
        let total = playlist.songs.len();
        let line = if active > 0 {
            tr(format!("{} of {total} songs, {active} on the way", ready.len()).into()).into_owned()
        } else if ready.len() < total {
            tr(format!("{} of {total} songs", ready.len()).into()).into_owned()
        } else {
            super::library::song_count(total)
        };
        let missing = wanted().count().saturating_sub(ready.len() + active);
        let covers = ready.iter().map(|song| song.thumbnail.clone()).take(4).collect();
        Self { playlist: playlist.clone(), ready, missing, line, covers }
    }

    fn card<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, i: usize, width: f32, action: &mut Option<Action>) -> El<'a> {
        let [me, play, retry, ungroup] = [id_at("offline-list", i), id_pair("offline-list", i, 1), id_pair("offline-list", i, 2), id_pair("offline-list", i, 3)];
        if ui.clicked(retry) {
            *action = Some(Action::RetryPlaylist(self.playlist.clone()));
        } else if ui.clicked(ungroup) {
            *action = Some(Action::Ungroup(self.playlist.id.clone()));
        } else if (ui.clicked(play) || ui.clicked(me)) && !self.ready.is_empty() {
            *action = Some(Action::Play(self.ready.clone(), 0));
        }
        let lit = ui.flag(crate::ui::sub(me, 4), ui.under_pointer(me), 0.16);
        let art = match self.playlist.cover_file.as_deref() {
            Some(file) => Art::Picture(file),
            None => playlist_art(None, &self.playlist.title, &self.playlist.id, &self.covers),
        };
        let words = col()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .gap(4.0)
            .child(text_raw(self.playlist.title.as_str(), bold(16.0, *TEXT).lines(1)))
            .child(text_raw(self.line.as_str(), font(13.0, *TEXT_SECONDARY).lines(1)));
        row()
            .id(me)
            .w(width)
            .p(12.0)
            .gap(14.0)
            .no_shrink()
            .radius(24.0)
            .align_center()
            .bg(SURFACE.lerp(*SURFACE_HOVER, lit))
            .child(artwork(covers, art, Shape::Rounded(16.0), LIST_COVER, LIST_COVER))
            .child(words)
            .child(round(ui, ungroup, "close").opacity(lit))
            .child_if(self.missing > 0, || round(ui, retry, "update"))
            .child_if(!self.ready.is_empty(), || round(ui, play, "play"))
    }
}

fn section<'a>(ui: &mut Ui, words: &'static str) -> El<'a> {
    heading(ui, words, None).margin(26.0, 0.0, 14.0, 2.0)
}

// one song that isn't here yet, how far along it is and a way to stop it, or why it stopped and a way to go on
fn busy_row<'a>(ui: &mut Ui, covers: &mut Covers<'_>, i: usize, row_of: &'a Download, action: &mut Option<Action>) -> El<'a> {
    let (retry, stop) = (id_pair("download-busy", i, 1), id_pair("download-busy", i, 2));
    let song = &row_of.song;
    let is_failed = matches!(row_of.status, Status::Failed(_));
    if ui.clicked(retry) {
        *action = Some(Action::Retry(song.clone()));
    }
    if ui.clicked(stop) {
        *action = Some(Action::Remove { id: song.id.clone(), cancel: !is_failed });
    }
    let (line, share) = match &row_of.status {
        Status::Downloading { bytes, total: Some(total) } if *total > 0 && bytes == total => (tr_str("Finishing up…").to_string(), Some(1.0)),
        Status::Downloading { bytes, total: Some(total) } if *total > 0 => (format!("{} / {}", size(*bytes), size(*total)), Some((*bytes as f64 / *total as f64).clamp(0.0, 1.0) as f32)),
        Status::Downloading { bytes: 0, .. } => (tr_str("Starting…").to_string(), Some(0.0)),
        Status::Downloading { bytes, .. } => (size(*bytes), None),
        Status::Failed(message) => (tr_exact(message).unwrap_or(message).to_string(), None),
        Status::Ready { .. } => (String::new(), None),
    };
    let share = share.map(|to| ui.anim(id_pair("download-busy", i, 3), to, 0.4, crate::ui::Curve::Ease));
    let bar = share.map(|share| div().w_full().h(4.0).radius(2.0).clip().margin(6.0, 0.0, 0.0, 0.0).bg(Color::WHITE.with_alpha(0.12)).child(div().w_pct(share).h_full().radius(2.0).bg(*TEXT)));
    let names = col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(3.0)
        .child(text_raw(song.title.as_str(), bold(14.5, *TEXT).lines(1)))
        .child(text(line, font(12.5, *TEXT_SECONDARY).lines(if is_failed { 2 } else { 1 })))
        .child_opt(bar);
    let art = covers.get(row_of.cover_file.as_deref().unwrap_or(&song.thumbnail), COVER, COVER);
    row()
        .w_full()
        .min_h(COVER + 16.0)
        .px(8.0)
        .gap(14.0)
        .align_center()
        .child(framed(art, "music", COVER, 14.0).opacity(if is_failed { 0.5 } else { 1.0 }))
        .child(names)
        .child_if(is_failed, || round(ui, retry, "update"))
        .child(round(ui, stop, "close"))
}

fn round<'a>(ui: &mut Ui, me: Id, glyph: &'static str) -> El<'a> {
    let (lit, press) = (hover(ui, me), bounce(ui, me, 1.05, 0.92));
    row().id(me).size(38.0, 38.0).no_shrink().radius(19.0).center().bg(Color::WHITE.with_alpha(0.1 + 0.1 * lit)).scale(press).child(icon(glyph, 14.0, *TEXT))
}

fn framed<'a>(art: Option<crate::gfx::ImageId>, fallback: &'static str, side: f32, radius: f32) -> El<'a> {
    div().size(side, side).no_shrink().radius(radius).clip().center().bg(*SURFACE_HOVER).child(match art {
        Some(art) => image(art).size(side, side),
        None => icon(fallback, 20.0, *TEXT_SECONDARY),
    })
}

// a saved song's size, and whether its lyrics came along
fn note(row: &Download) -> String {
    let Status::Ready { bytes } = row.status else { return String::new() };
    if row.has_lyrics { format!("{} · {}", size(bytes), tr_str("with lyrics")) } else { size(bytes) }
}

fn size(bytes: u64) -> String {
    match bytes {
        ..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        ..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", bytes as f64 / 1_073_741_824.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_the_unit_that_fits() {
        assert_eq!(size(512 * 1024), "512 KB");
        assert_eq!(size(3_670_016), "3.5 MB");
        assert_eq!(size(2_147_483_648), "2.00 GB");
    }
}
