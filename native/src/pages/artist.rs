// an artist's page under its banner, the songs people play most beside the newest release and the bio, then the phone's sections

use super::sections::Look;
use super::shelves::{self, Frame};
use super::song_rows::{self, Pick, Rows};
use super::Covers;
use crate::backend::ArtistData;
use crate::canvas::{apple_art, ArtistEditorial};
use crate::gfx::{ImageId, Rect};
use crate::theme::{bold, font, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, image, row, sub, text, text_raw, El, Id, Num, States, Ui};
use crate::widgets::look_button;
use mochy_core::youtube::models::{ArtistPage, FeedSection, SongItem, YTItem};

// artist shelves keep their scroll ids apart from home's
const SHELF_BASE: usize = 700;

// the songs and the cards sit side by side once the page has this much room
const SIDE_BY_SIDE: f32 = 840.0;
const SONGS_SHARE: f32 = 0.58;
const BETWEEN: f32 = 36.0;
const SONGS_SHOWN: usize = 5;
// how far the rows' own padding reaches past the margin
const ROW_INSET: f32 = 8.0;

const RELEASE_H: f32 = 112.0;
const ABOUT_H: f32 = 168.0;
const CARD_GAP: f32 = 14.0;
const BIO_LINE: f32 = 1.42;
// the room a shelf's title keeps above itself
const HEAD_PAD: f32 = 5.0;

pub struct ArtistView {
    pub id: String,
    pub name: String,
    pub loaded: Option<Result<ArtistData, String>>,
    // stored apart from loaded so apple music's logo, banner and bio never get dropped if they land before youtube
    pub apple: Option<ArtistEditorial>,
    // the most played songs shown as rows, copied out once when the page lands
    top: Vec<SongItem>,
}

pub enum ArtistAction {
    None,
    Back,
    Retry,
    // the songs, which one goes first, and whether they're shuffled
    Play(Vec<SongItem>, usize, bool),
    TogglePlay,
    Radio,
    Open(YTItem),
}

impl ArtistView {
    pub fn new(id: String, name: String) -> Self {
        Self { id, name, loaded: None, apple: None, top: Vec::new() }
    }

    pub fn accept(&mut self, result: Result<ArtistData, String>) {
        if let Ok(data) = &result {
            self.name = data.page.artist.title.clone();
            self.top = data.page.sections.iter().find(|s| is_top_songs(s)).map_or_else(Vec::new, |s| s.items.iter().filter_map(YTItem::song).take(SONGS_SHOWN).cloned().collect());
        }
        self.loaded = Some(result);
    }

    pub fn editorial(&self) -> Option<&ArtistEditorial> {
        self.apple.as_ref().or_else(|| self.loaded.as_ref()?.as_ref().ok()?.apple.as_ref())
    }

    // the songs the play and shuffle buttons start
    pub fn songs(&self) -> Vec<SongItem> {
        let Some(Ok(data)) = &self.loaded else { return Vec::new() };
        artist_songs(&data.page)
    }

    // the link to the moving banner, if apple music or its fallback has one
    pub fn video(&self) -> Option<&str> {
        self.editorial()?.preferred_video()
    }

    pub fn hero_height(ui: &mut Ui) -> f32 {
        ui.part_as("hero", "artist", None, States::NONE).num(Num::Height, 480.0)
    }

    // playing is the song playing now and whether it's sounding, for the lit row and the play button
    #[allow(clippy::too_many_arguments)]
    pub fn view<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, frame: &Frame, area: Rect, live: Option<ImageId>, live_fade: f32, playing: Option<&'a str>, sounding: bool) -> (El<'a>, ArtistAction) {
        let is_ours = playing.is_some_and(|on| self.top.iter().any(|s| s.id == on));
        let mut action = if ui.clicked(id("artist-back")) {
            ArtistAction::Back
        } else if ui.clicked(id("artist-retry")) {
            ArtistAction::Retry
        } else if ui.clicked(id("artist-play")) {
            if is_ours { ArtistAction::TogglePlay } else { ArtistAction::Play(self.songs(), 0, false) }
        } else if ui.clicked(id("artist-shuffle")) {
            ArtistAction::Play(self.songs(), 0, true)
        } else if ui.clicked(id("artist-radio")) {
            ArtistAction::Radio
        } else {
            ArtistAction::None
        };
        let banner = self.banner(ui, covers, frame, area, live, live_fade, is_ours && sounding);
        let mut page = col().scroll_y(id("artist")).w_full().h_full().child(banner);
        match &self.loaded {
            None => page = page.child(text("Opening...", font(14.0, *TEXT_SECONDARY)).margin(20.0, 0.0, 0.0, frame.content_x)),
            Some(Err(message)) => {
                let retry = look_button(ui, id("artist-retry"), "primary", Some("update"), "Try again");
                page = page.child(col().gap(14.0).pad(20.0, 0.0, 0.0, frame.content_x).child(text(crate::i18n::tr(message.clone().into()), font(14.0, *TEXT_SECONDARY))).child(retry));
            }
            Some(Ok(data)) => {
                let top = data.page.sections.iter().position(is_top_songs).filter(|_| !self.top.is_empty());
                page = page.child(self.first(ui, covers, data, top, frame, playing, &mut action));
                for (i, section) in data.page.sections.iter().enumerate().filter(|(i, s)| Some(*i) != top && !s.items.is_empty()) {
                    page = page.child(shelves::shelf(ui, covers, section, Look::Auto, SHELF_BASE + i, frame, None));
                }
                page = page.child(div().h(frame.bottom.max(24.0)));
            }
        }
        (div().w_full().h_full().child(page), action)
    }

    // the most played songs with the newest release and the bio beside them, both sides ending on the same line, or one under the other when it's narrow
    #[allow(clippy::too_many_arguments)]
    fn first<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, data: &'a ArtistData, top: Option<usize>, frame: &Frame, playing: Option<&'a str>, action: &mut ArtistAction) -> El<'a> {
        let room = frame.width - frame.content_x - frame.gutter;
        let release = self.release(data);
        let bio = self.bio(data);
        let has_release = release.is_some();
        let has_side = has_release || bio.is_some();
        let is_wide = room >= SIDE_BY_SIDE && has_side && top.is_some();
        let left = if is_wide { ((room - BETWEEN) * SONGS_SHARE).round() } else { room };
        let side = if is_wide { room - BETWEEN - left } else { room };

        let songs = top.map(|i| (i, &data.page.sections[i])).map(|(i, section)| self.top_songs(ui, covers, section, SHELF_BASE + i, frame, left, playing, action));
        let tall = SONGS_SHOWN as f32 * song_rows::ROW_H;
        let card = release.map(|release| release_card(ui, covers, release, action));
        // the bio takes whatever height the release leaves, so the two columns end together
        let left_over = if has_release { tall - RELEASE_H - CARD_GAP } else { tall };
        let about = bio.map(|bio| about_card(ui, sub(id("artist-about"), id(&self.id)), bio, side, !is_wide || has_release, if is_wide { left_over } else { ABOUT_H }));
        let cards = col().w(side).no_shrink().gap(CARD_GAP).child_opt(card).child_opt(about);
        let sizes = shelves::Sizes::of(ui);
        let body = col().pad(sizes.over, 0.0, sizes.under, 0.0);
        if !is_wide {
            return body.gap(CARD_GAP).child_opt(songs).child_if(has_side, || cards.margin(0.0, 0.0, 0.0, frame.content_x));
        }
        // the cards start level with the first song, under a title on the same line as the songs' own
        let shelf = ui.part("shelf", None, States::NONE);
        let title = ui.style(Some(&shelf), "shelf-title", None, States::NONE);
        let head = col().h(sizes.head).no_shrink().pad(HEAD_PAD, 0.0, 0.0, 0.0).child(text(if has_release { "Latest release" } else { "About" }, title.text().lines(1)));
        body.child(row().w_full().align_start().child(col().w(frame.content_x + left).no_shrink().child_opt(songs)).child(col().w(side).no_shrink().margin(0.0, 0.0, 0.0, BETWEEN).child(head).child(cards)))
    }

    #[allow(clippy::too_many_arguments)]
    fn top_songs<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, section: &'a FeedSection, index: usize, frame: &Frame, width: f32, playing: Option<&'a str>, action: &mut ArtistAction) -> El<'a> {
        let list = Rows { songs: self.top.as_slice(), key: "artist-song", columns: 1, width: width + ROW_INSET * 2.0, playing, extras: None };
        let (rows, pick) = song_rows::view(ui, covers, &list);
        match pick {
            Some(Pick::Play(i)) if playing == Some(self.top[i].id.as_str()) => *action = ArtistAction::TogglePlay,
            Some(Pick::Play(i)) => *action = ArtistAction::Play(self.top.clone(), i, false),
            Some(Pick::Menu(i)) => covers.menu = Some(YTItem::Song(self.top[i].clone())),
            None => {}
        }
        let head = shelves::header(ui, covers, section, index, frame);
        // the rows light up a little past the margin, so their covers sit right on it
        col().child(head).child(row().margin(0.0, 0.0, 0.0, frame.content_x - ROW_INSET).child(rows))
    }

    // the first paragraph of apple's words about them, or youtube's
    fn bio<'a>(&'a self, data: &'a ArtistData) -> Option<&'a str> {
        let words = self.editorial().and_then(|a| a.bio.as_deref()).or(data.page.description.as_deref())?;
        words.split('\n').map(str::trim).find(|p| !p.is_empty())
    }

    // youtube's newest album or single when it has one since that's what can open, and apple's details fill in the rest
    fn release(&self, data: &ArtistData) -> Option<Release> {
        let apple = self.editorial().and_then(|a| a.latest.as_ref());
        let album = data.page.sections.iter().flat_map(|s| &s.items).find_map(|i| if let YTItem::Album(a) = i { Some(a) } else { None });
        if let Some(album) = album {
            let kind = crate::i18n::tr_str(if apple.is_some_and(|r| r.single) { "Single" } else { "Album" });
            let when = apple.and_then(|r| r.date.clone()).or_else(|| album.year.map(|y| y.to_string()));
            let detail = when.map_or_else(|| kind.to_string(), |when| format!("{kind} · {when}"));
            return Some(Release { name: album.title.clone(), detail, cover: Some(album.thumbnail.clone()), opens: Some(YTItem::Album(album.clone())) });
        }
        let apple = apple?;
        Some(Release { name: apple.name.clone(), detail: apple.date.clone().unwrap_or_default(), cover: apple.artwork.as_deref().map(|t| apple_art(t, 300, 300)), opens: None })
    }
}

struct Release {
    name: String,
    detail: String,
    cover: Option<String>,
    // nothing to open when only apple knows about it
    opens: Option<YTItem>,
}

fn release_card<'a>(ui: &mut Ui, covers: &mut Covers<'_>, release: Release, action: &mut ArtistAction) -> El<'a> {
    let me = id("artist-latest");
    if let (true, Some(item)) = (ui.clicked(me), &release.opens) {
        *action = ArtistAction::Open(item.clone());
    }
    let tile = ui.part_as("tile", "artist", Some(me), States::NONE);
    let (words, art_style) = (ui.style(Some(&tile), "tile-text", None, States::NONE), ui.style(Some(&tile), "card-cover", None, States::NONE));
    let size = art_style.num(Num::Width, 84.0);
    let art = match release.cover.as_deref().and_then(|u| covers.get(u, size, size)) {
        Some(img) => image(img).styled(&art_style).size(size, size),
        None => div().styled(&art_style).size(size, size).no_shrink(),
    };
    let names = col().grow(1.0).w(0.0).min_w(0.0).gap(5.0).child(text_raw(release.name, bold(words.num(Num::FontSize, 14.0) + 1.5, *TEXT).lines(2))).child(text_raw(release.detail, words.text().lines(1)));
    let pad = (RELEASE_H - size) * 0.5;
    row().id(me).styled(&tile).w_full().h(RELEASE_H).no_shrink().pad(pad, 22.0, pad, pad).gap(16.0).align_center().child(art).child(names).child_if(release.opens.is_some(), || icon("chevron", 14.0, *TEXT_SECONDARY))
}

// as many lines as fit, and a click opens up the rest
fn about_card<'a>(ui: &mut Ui, me: Id, bio: &'a str, width: f32, has_title: bool, height: f32) -> El<'a> {
    if ui.clicked(me) {
        let is_open = ui.memory::<bool>(me);
        *is_open = !*is_open;
    }
    let is_open = *ui.memory::<bool>(me);
    let tile = ui.part_as("tile", "artist", Some(me), States::NONE);
    let (title, words) = (ui.style(Some(&tile), "tile-title", None, States::NONE), ui.style(Some(&tile), "tile-text", None, States::NONE));
    let pad = tile.num(Num::PadTop, 24.0);
    let title_h = if has_title { title.num(Num::FontSize, 16.0) * 1.25 + 10.0 } else { 0.0 };
    let line = words.num(Num::FontSize, 14.0) * BIO_LINE;
    let fits = ((height - pad * 2.0 - title_h) / line).floor().max(1.0) as usize;
    let words = words.text().line_height(BIO_LINE);
    let shown = if is_open { words } else { words.lines(fits) };
    let card = col().id(me).styled(&tile).w(width).no_shrink().p(pad).gap(10.0).clip();
    let card = card.child_if(has_title, || text("About", title.text().lines(1))).child(text_raw(bio, shown));
    if is_open { card.min_h(height) } else { card.h(height) }
}

// a row of plain songs, as opposed to one of videos, is the artist's most played
fn is_top_songs(section: &FeedSection) -> bool {
    let songs: Vec<&SongItem> = section.items.iter().filter_map(YTItem::song).collect();
    songs.len() >= 3 && songs.len() == section.items.len() && !songs.iter().all(|s| shelves::is_video(s))
}

// an artist's songs for play and shuffle, from the first section that has songs in it
pub fn artist_songs(page: &ArtistPage) -> Vec<SongItem> {
    page.sections
        .iter()
        .find_map(|s| {
            let songs: Vec<SongItem> = s.items.iter().filter_map(|i| if let YTItem::Song(x) = i { Some(x.clone()) } else { None }).collect();
            (!songs.is_empty()).then_some(songs)
        })
        .unwrap_or_default()
}
