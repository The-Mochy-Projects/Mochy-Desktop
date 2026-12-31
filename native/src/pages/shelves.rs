// home shelves with a title and chevron on top, then videos wide, songs as a three row list, playlists tall and the rest as covers

use super::artwork::{self, Art};
use super::drawn_cover::Drawn;
use super::sections::Look;
use super::{Covers, Opened};
use crate::backend::{CollectionId, LOCAL_LIKED_ID};
use crate::gfx::Color;
use crate::ui::{col, div, icon, id_at, id_pair, image, row, sub, text, text_raw, El, Num, States, Style, Ui};
use mochy_core::library::{LibrarySnapshot, PlaylistSummary};
use mochy_core::youtube::models::{FeedSection, SongItem, YTItem};

// youtube's music video kinds, plain audio tracks are atv and podcasts have their own
const VIDEO_TYPES: [&str; 3] = ["MUSIC_VIDEO_TYPE_OMV", "MUSIC_VIDEO_TYPE_UGC", "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC"];
const GRID_MIN_SONGS: usize = 3;
const GRID_ROWS: usize = 3;

// how much room a chart's place takes beside its cover
const RANK_W: f32 = 34.0;

// the seed song's or artist's cover beside a recommendation row's title, 30dp on the phone
const HEADER_COVER: f32 = 30.0;

// the browse id every genre and mood page opens with, told apart by its params
const GENRE_PAGE: &str = "FEmusic_moods_and_genres_category";

enum Kind<'s> {
    Videos(Vec<&'s SongItem>),
    Tracks(Vec<&'s SongItem>),
    Ranked(Vec<&'s SongItem>),
    Collections,
    Covers,
}

// picks a shelf layout from the row's requested look, or from its items when look is auto
fn resolve_kind(section: &FeedSection, look: Look) -> Kind<'_> {
    match look {
        Look::Auto => kind(section),
        Look::Covers => Kind::Covers,
        Look::Tracks => Kind::Tracks(section.items.iter().filter_map(YTItem::song).collect()),
        Look::Ranked => Kind::Ranked(section.items.iter().filter_map(YTItem::song).collect()),
        Look::Videos => Kind::Videos(section.items.iter().filter_map(YTItem::song).collect()),
    }
}

// how a section is drawn depends on what's in it
fn kind(section: &FeedSection) -> Kind<'_> {
    let songs: Option<Vec<&SongItem>> = section
        .items
        .iter()
        .map(|i| match i {
            YTItem::Song(s) => Some(s),
            _ => None,
        })
        .collect();
    if let Some(songs) = songs.filter(|s| !s.is_empty()) {
        if songs.iter().all(|s| is_video(s)) {
            return Kind::Videos(songs);
        }
        if songs.len() >= GRID_MIN_SONGS {
            return Kind::Tracks(songs);
        }
    }
    if !section.items.is_empty() && section.items.iter().all(|i| matches!(i, YTItem::Playlist(_))) {
        return Kind::Collections;
    }
    Kind::Covers
}

pub(super) fn is_video(song: &SongItem) -> bool {
    song.music_video_type.as_deref().is_some_and(|t| VIDEO_TYPES.contains(&t))
}

// the page's measurements a shelf lines itself up with
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub content_x: f32,
    pub gutter: f32,
    pub width: f32,
    // where words start under whatever floats at the top, and the room left under the last row
    pub top: f32,
    pub bottom: f32,
    // the back button's corner on an open album, playlist or artist
    pub back: (f32, f32),
    // the colour behind the page, which pictures fade out into
    pub paper: Color,
    // how far the page's words still are below their place while the app opens
    pub lift: f32,
}

// the sizes the look gives the shelves, read together so a shelf and the empty room kept for it always agree
#[derive(Clone, Copy)]
pub(super) struct Sizes {
    pub over: f32,
    pub under: f32,
    pub gap: f32,
    pub pad: f32,
    pub art: f32,
    card: f32,
    words: f32,
    pub head: f32,
    label: f32,
    wide: (f32, f32),
    tall: (f32, f32),
    track: f32,
    track_gap: f32,
    column: (f32, f32),
}

impl Sizes {
    pub fn of(ui: &mut Ui) -> Self {
        let shelf = ui.part("shelf", None, States::NONE);
        let mut inside = |tag| ui.style(Some(&shelf), tag, None, States::NONE);
        let (head, title, text) = (inside("shelf-head"), inside("shelf-title"), inside("shelf-text"));
        let (card, wide, tall, track) = (inside("card"), inside("wide-card"), inside("tall-card"), inside("track"));
        let (name, by) = (ui.style(Some(&card), "card-title", None, States::NONE), ui.style(Some(&card), "card-text", None, States::NONE));
        let size = |style: &Style, w, h| (style.num(Num::Width, w), style.num(Num::Height, h));
        let (width, pad) = (card.num(Num::Width, 152.0), card.num(Num::PadLeft, 7.0));
        Self {
            over: shelf.num(Num::PadTop, 14.0),
            under: shelf.num(Num::PadBottom, 20.0),
            gap: shelf.num(Num::Gap, 16.0),
            pad,
            art: width - pad * 2.0,
            card: width,
            words: name.num(Num::MarginTop, 8.0) + line(&name) + by.num(Num::MarginTop, 2.0) + line(&by),
            head: head.num(Num::PadTop, 5.0) + head.num(Num::PadBottom, 5.0) + head.num(Num::MarginBottom, 10.0) + line(&title),
            label: line(&text),
            wide: size(&wide, 304.0, 239.0),
            tall: size(&tall, 208.0, 260.0),
            track: track.num(Num::Height, 54.0),
            track_gap: track.num(Num::Gap, 8.0),
            column: (track.num(Num::MinWidth, 270.0), track.num(Num::MaxWidth, 360.0)),
        }
    }
}

// one line of a part's words, as tall as the text layout makes it
fn line(style: &Style) -> f32 {
    let words = style.text();
    (words.size * words.line_height).ceil()
}

// exact vertical height of a shelf, used to skip building shelves far outside the viewport with zero scroll jump
pub fn shelf_height(ui: &mut Ui, section: &FeedSection, look: Look) -> f32 {
    let sizes = Sizes::of(ui);
    let has_label = section.label.as_deref().is_some_and(|l| !l.is_empty());
    let header_h = sizes.head + if has_label { sizes.label } else { 0.0 };
    let body_h = match resolve_kind(section, look) {
        Kind::Videos(_) => 8.0 + sizes.wide.1,
        Kind::Collections => 8.0 + sizes.tall.1,
        Kind::Covers => 8.0 + sizes.art + sizes.pad * 2.0 + sizes.words,
        Kind::Tracks(songs) | Kind::Ranked(songs) => {
            let rows = songs.len().clamp(1, GRID_ROWS) as f32;
            10.0 + rows * sizes.track + (rows - 1.0) * sizes.track_gap
        }
    };
    sizes.over + sizes.under + header_h + body_h
}

// visible slice of fixed-width items in a horizontal shelf plus exact left/right spacers so offscreen cards cost nothing
fn visible_window(scroll: f32, viewport: f32, lead: f32, item: f32, gap: f32, count: usize) -> (usize, usize, f32, f32) {
    if count == 0 {
        return (0, 0, 0.0, 0.0);
    }
    let stride = item + gap;
    let start = (((scroll - lead) / stride).floor() as isize - 1).clamp(0, count as isize) as usize;
    let end = (((scroll - lead + viewport) / stride).ceil() as isize + 1).clamp(start as isize, count as isize) as usize;
    let left = if start > 0 { (start as f32 * stride - gap).max(0.0) } else { 0.0 };
    let right = if end < count { ((count - end) as f32 * stride - gap).max(0.0) } else { 0.0 };
    (start, end, left, right)
}

pub fn shelf<'a>(
    ui: &mut Ui,
    covers: &mut Covers<'_>,
    section: &'a FeedSection,
    look: Look,
    index: usize,
    frame: &Frame,
    library: Option<&'a LibrarySnapshot>,
) -> El<'a> {
    let scroll_x = ui.scroll_offset(id_at("shelf", index));
    let sizes = Sizes::of(ui);
    let body = match resolve_kind(section, look) {
        Kind::Videos(songs) => {
            let (start, end, left, right) = visible_window(scroll_x, frame.width, frame.content_x, sizes.wide.0, sizes.gap, songs.len());
            let cards = songs[start..end].iter().enumerate().map(|(k, s)| video_card(ui, covers, s, index, start + k, sizes.wide));
            shelf_row(index, frame)
                .gap(sizes.gap)
                .child_if(left > 0.0, || div().w(left).h(1.0).no_shrink())
                .children(cards)
                .child_if(right > 0.0, || div().w(right).h(1.0).no_shrink())
        }
        Kind::Tracks(songs) => track_grid(ui, covers, songs, index, frame, false, scroll_x, sizes),
        Kind::Ranked(songs) => track_grid(ui, covers, songs, index, frame, true, scroll_x, sizes),
        Kind::Collections => {
            let (start, end, left, right) = visible_window(scroll_x, frame.width, frame.content_x, sizes.tall.0, sizes.gap, section.items.len());
            let cards = section.items[start..end].iter().enumerate().map(|(k, item)| collection_card(ui, covers, item, index, start + k, sizes.tall));
            shelf_row(index, frame)
                .gap(sizes.gap)
                .child_if(left > 0.0, || div().w(left).h(1.0).no_shrink())
                .children(cards)
                .child_if(right > 0.0, || div().w(right).h(1.0).no_shrink())
        }
        Kind::Covers => {
            let (start, end, left, right) = visible_window(scroll_x, frame.width, frame.content_x, sizes.card, sizes.gap, section.items.len());
            let cards = section.items[start..end].iter().enumerate().map(|(k, item)| cover_card(ui, covers, item, index, start + k, sizes.art, library));
            shelf_row(index, frame)
                .gap(sizes.gap)
                .child_if(left > 0.0, || div().w(left).h(1.0).no_shrink())
                .children(cards)
                .child_if(right > 0.0, || div().w(right).h(1.0).no_shrink())
        }
    };
    col().pad(sizes.over, 0.0, sizes.under, 0.0).child(header(ui, covers, section, index, frame)).child(body)
}

// a row that scrolls sideways, starting at the page's left edge and running off the window's right
fn shelf_row<'a>(index: usize, frame: &Frame) -> El<'a> {
    row().align_start().scroll_x(id_at("shelf", index)).pad(2.0, frame.gutter, 6.0, frame.content_x)
}

// the label and title with a chevron as one pill shaped line that lights up under the pointer when it opens more, and the seed's cover beside them when there is one
pub(super) fn header<'a>(ui: &mut Ui, covers: &mut Covers<'_>, section: &'a FeedSection, index: usize, frame: &Frame) -> El<'a> {
    let me = id_at("shelf head", index);
    let leads_to = section.more_browse_id.as_deref().filter(|b| b.starts_with("UC") || b.starts_with("VL") || *b == GENRE_PAGE);
    let more = leads_to.is_some();
    let shelf = ui.part("shelf", None, States::NONE);
    let style = ui.style(Some(&shelf), "shelf-head", more.then_some(me), States::NONE);
    let title = ui.style(Some(&style), "shelf-title", None, States::HOVER.when(more && ui.hovered(me)));
    let small = ui.style(Some(&style), "shelf-text", None, States::NONE);
    // artist channels show round like everywhere else, songs keep a soft square
    let round = section.more_browse_id.as_deref().is_some_and(|b| b.starts_with("UC"));
    // artist rows open the artist, genre rows the genre and an artist's songs their playlist, the rest have no page yet and so no chevron
    if let (true, Some(browse_id)) = (ui.clicked(me), leads_to.map(str::to_string)) {
        if round {
            covers.artist = Some((browse_id, section.title.clone()));
        } else if let Some(list) = browse_id.strip_prefix("VL") {
            covers.opened = Some(Opened { id: CollectionId::Playlist(list.to_string()), title: section.title.clone(), cover: None });
        } else {
            covers.category = Some((browse_id, section.more_params.clone(), section.title.clone()));
        }
    }
    let seed = section.thumbnail.as_deref().and_then(|url| covers.get(url, HEADER_COVER, HEADER_COVER));
    let mut titles = col().min_w(0.0);
    if let Some(label) = section.label.as_deref().filter(|l| !l.is_empty()) {
        titles = titles.child(text_raw(label, small.text().lines(1)));
    }
    titles = titles.child(text_raw(crate::i18n::tr(section.title.as_str().into()), title.text().lines(1)));
    let inset = style.num(Num::PadLeft, 12.0);
    let mut head = row()
        .self_start()
        .styled(&style)
        .margin(0.0, 0.0, style.num(Num::MarginBottom, 10.0), frame.content_x - inset)
        .max_w((frame.width - frame.content_x - frame.gutter + inset).max(120.0))
        .child_opt(seed.map(|p| image(p).size(HEADER_COVER, HEADER_COVER).radius(if round { HEADER_COVER / 2.0 } else { 6.0 })))
        .child(titles);
    if more {
        head = head.id(me).child(style.icon("chevron", 16.0).margin(0.0, 0.0, 0.0, -3.0));
    }
    head
}

// resolves local playlists and liked songs to their real artwork so home cards match the library tab
fn card_art<'a>(item: &'a YTItem, library: Option<&'a LibrarySnapshot>) -> Art<'a> {
    if let (YTItem::Playlist(p), Some(snap)) = (item, library) {
        if p.id == LOCAL_LIKED_ID {
            return artwork::liked_art(&snap.liked_songs);
        }
        if let Some(summary) = snap.playlists.iter().chain(&snap.device_playlists).find(|s| s.id == p.id) {
            return local_playlist_art(summary);
        }
    }
    artwork::item_art(item)
}

fn local_playlist_art(summary: &PlaylistSummary) -> Art<'_> {
    if let Some(raw) = summary.cover.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        return match Drawn::from_key(raw) {
            Some(drawn) => Art::Generated {
                drawn,
                title: &summary.name,
                seed: &summary.id,
                artwork: summary.covers.iter().map(String::as_str).find(|c| !c.is_empty()),
            },
            None => Art::Custom(raw),
        };
    }
    artwork::summary_art(summary, None)
}

// a square cover with two lines under it, artists get a circle and centred words, songs and albums a play button on hover
fn cover_card<'a>(ui: &mut Ui, covers: &mut Covers<'_>, item: &'a YTItem, shelf: usize, index: usize, size: f32, library: Option<&'a LibrarySnapshot>) -> El<'a> {
    let me = id_pair("cover", shelf, index);
    let under = States::HOVER.when(ui.under_pointer(me));
    let shelf = ui.part("shelf", None, States::NONE);
    let style = ui.style(Some(&shelf), "card", Some(me), States::NONE);
    let cover = ui.style(Some(&style), "card-cover", Some(sub(me, 1)), under);
    let (name, by) = (ui.style(Some(&style), "card-title", None, under), ui.style(Some(&style), "card-text", None, under));
    let round = matches!(item, YTItem::Artist(_));
    let playable = matches!(item, YTItem::Song(_) | YTItem::Album(_));
    if ui.clicked(me) {
        covers.activate(item);
    }
    if ui.context_clicked(me) {
        covers.menu = Some(item.clone());
    }
    let shape = artwork::shape(item, cover.num(Num::Radius, 12.0));
    let mut art = artwork::artwork(covers, card_art(item, library), shape, size, size).raised(&cover);
    if playable {
        let play = ui.style(Some(&style), "card-play", Some(sub(me, 2)), under);
        if play.num(Num::Opacity, 1.0) > 0.001 {
            art = art.child(play_button(&play));
        }
    }
    let words = if round { col().align_center() } else { col() };
    col()
        .id(me)
        .no_shrink()
        .styled(&style)
        .child(art)
        .child(
            words
                .margin(name.num(Num::MarginTop, 8.0), 0.0, 0.0, 0.0)
                .min_w(0.0)
                .child(text_raw(item.title(), name.text().lines(1)))
                .child(text(subtitle(item), by.text().lines(1)).margin(by.num(Num::MarginTop, 2.0), 0.0, 0.0, 0.0)),
        )
}

// the round play button that rises into the corner of a cover under the pointer
fn play_button<'a>(style: &Style) -> El<'a> {
    let glyph = style.num(Num::IconSize, 12.0);
    row()
        .center()
        .styled(style)
        .absolute(None, Some(style.num(Num::Right, 8.0)), Some(style.num(Num::Bottom, 8.0)), None)
        .child(icon("play", glyph, style.color()).size(glyph, glyph * 1.17).margin(0.0, 0.0, 0.0, 2.0))
}

// a wide card with the video's still and its words over a dark top fade
fn video_card<'a>(ui: &mut Ui, covers: &mut Covers<'_>, song: &'a SongItem, shelf: usize, index: usize, (w, h): (f32, f32)) -> El<'a> {
    let me = id_pair("video", shelf, index);
    let shelf = ui.part("shelf", None, States::NONE);
    let style = ui.style(Some(&shelf), "wide-card", Some(me), States::NONE);
    let (name, by) = (ui.style(Some(&style), "card-title", None, States::NONE), ui.style(Some(&style), "card-text", None, States::NONE));
    if ui.clicked(me) {
        covers.picked = Some(song.clone());
    }
    if ui.context_clicked(me) {
        covers.menu = Some(YTItem::Song(song.clone()));
    }
    let still = format!("https://i.ytimg.com/vi/{}/hq720.jpg", song.id);
    let picture = covers.get(&still, w, h);
    div()
        .id(me)
        .no_shrink()
        .styled(&style)
        .size(w, h)
        .clip()
        .child_opt(picture.map(|p| image(p).absolute(Some(0.0), None, None, Some(0.0)).size(w, h)))
        .child(div().absolute(Some(0.0), Some(0.0), None, Some(0.0)).h(h * 0.52).bg_vertical(Color::BLACK.with_alpha(0.62), Color::TRANSPARENT))
        .child(
            col()
                .absolute(Some(16.0), Some(18.0), None, Some(18.0))
                .child(text(video_title(&song.title), name.text().lines(2)))
                .child(text(song.artist_names(), by.text().lines(1)).margin(2.0, 0.0, 0.0, 0.0)),
        )
}

// drops the official music video tag from a title on a card that already looks like a video
fn video_title(title: &str) -> String {
    const TAGS: [&str; 12] = ["official", "video", "mv", "m/v", "lyric", "lyrics", "audio", "visualizer", "visualiser", "4k", "hd", "uhd"];
    let mut out = String::with_capacity(title.len());
    let mut rest = title;
    while let Some(start) = rest.find(['(', '[']) {
        let close = if rest[start..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[start..].find(close) else { break };
        let group = &rest[start..=start + len];
        out.push_str(&rest[..start]);
        // whole words only, so a feat. credit in brackets stays
        let lower = group.to_lowercase();
        let tagged = lower.split(|c: char| !(c.is_alphanumeric() || c == '/')).any(|w| TAGS.contains(&w));
        if !tagged {
            out.push_str(group);
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// the tall collections card, the cover fills it and the words sit on a dark foot with a chevron
fn collection_card<'a>(ui: &mut Ui, covers: &mut Covers<'_>, item: &'a YTItem, shelf: usize, index: usize, (w, h): (f32, f32)) -> El<'a> {
    let me = id_pair("collection", shelf, index);
    let shelf = ui.part("shelf", None, States::NONE);
    let style = ui.style(Some(&shelf), "tall-card", Some(me), States::NONE);
    let (name, by) = (ui.style(Some(&style), "card-title", None, States::NONE), ui.style(Some(&style), "card-text", None, States::NONE));
    if ui.clicked(me) {
        covers.opened = super::opens(item);
    }
    if ui.context_clicked(me) {
        covers.menu = Some(item.clone());
    }
    let picture = item.thumbnail().and_then(|url| covers.get(url, w, h));
    let foot = row()
        .absolute(None, Some(0.0), Some(0.0), Some(0.0))
        .align_start()
        .gap(8.0)
        .pad(56.0, 14.0, 16.0, 16.0)
        .bg_vertical(Color::TRANSPARENT, Color::BLACK.with_alpha(0.86))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text_raw(item.title(), name.text().lines(2)))
                .child(text(subtitle(item), by.text().lines(1)).margin(2.0, 0.0, 0.0, 0.0)),
        )
        .child(icon("chevron", 16.0, Color::WHITE.with_alpha(0.8)));
    div()
        .id(me)
        .no_shrink()
        .styled(&style)
        .size(w, h)
        .clip()
        .child_opt(picture.map(|p| image(p).absolute(Some(0.0), None, None, Some(0.0)).size(w, h)))
        .child(foot)
}

// the paged song list, columns of three rows each as wide as a third of the window within limits
fn track_grid<'a>(ui: &mut Ui, covers: &mut Covers<'_>, songs: Vec<&'a SongItem>, shelf: usize, frame: &Frame, ranked: bool, scroll_x: f32, sizes: Sizes) -> El<'a> {
    let extra = if ranked { RANK_W } else { 0.0 };
    let column_w = (frame.width * 0.31 + extra).clamp(sizes.column.0 + extra, sizes.column.1.max(sizes.column.0) + extra);
    let cols = songs.len().div_ceil(GRID_ROWS);
    let (start, end, left, right) = visible_window(scroll_x, frame.width, frame.content_x, column_w, 36.0, cols);
    let mut grid = row()
        .align_start()
        .scroll_x(id_at("shelf", shelf))
        .gap(36.0)
        .pad(4.0, frame.gutter, 6.0, frame.content_x)
        .child_if(left > 0.0, || div().w(left).h(1.0).no_shrink());
    for c in start..end {
        let from = c * GRID_ROWS;
        let to = (from + GRID_ROWS).min(songs.len());
        let mut rows = col().w(column_w).no_shrink().gap(sizes.track_gap);
        for (r, song) in songs[from..to].iter().enumerate() {
            let idx = from + r;
            let rank = ranked.then_some(idx + 1);
            rows = rows.child(track_row(ui, covers, song, shelf, idx, rank));
        }
        grid = grid.child(rows);
    }
    grid.child_if(right > 0.0, || div().w(right).h(1.0).no_shrink())
}

fn track_row<'a>(ui: &mut Ui, covers: &mut Covers<'_>, song: &'a SongItem, shelf: usize, index: usize, rank: Option<usize>) -> El<'a> {
    let me = id_pair("track", shelf, index);
    let shelf = ui.part("shelf", None, States::NONE);
    let style = ui.style(Some(&shelf), "track", Some(me), States::NONE);
    let mut inside = |tag| ui.style(Some(&style), tag, None, States::NONE);
    let (cover, name, by, place) = (inside("track-cover"), inside("track-title"), inside("track-text"), inside("track-number"));
    let art = cover.num(Num::Width, 54.0);
    if ui.clicked(me) {
        covers.picked = Some(song.clone());
    }
    if ui.context_clicked(me) {
        covers.menu = Some(YTItem::Song(song.clone()));
    }
    row()
        .id(me)
        .styled(&style)
        .max_w(f32::MAX)
        .min_w(0.0)
        .gap(cover.num(Num::MarginRight, 12.0))
        .child_opt(rank.map(|n| row().w(RANK_W).no_shrink().justify_center().child(text(n.to_string(), place.text().lines(1)))))
        .child(artwork::artwork(covers, artwork::song_art(song), artwork::Shape::Rounded(cover.num(Num::Radius, 12.0)), art, art))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text_raw(song.title.as_str(), name.text().lines(1)))
                .child(text(song.artist_names(), by.text().lines(1)).margin(2.0, 0.0, 0.0, 0.0)),
        )
}

// the line under a card's title, worded for each kind of thing
fn subtitle(item: &YTItem) -> String {
    match item {
        YTItem::Song(s) => s.artist_names(),
        YTItem::Album(a) => {
            let names = a.artists.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ");
            if !names.is_empty() {
                names
            } else {
                a.year.map(|y| y.to_string()).unwrap_or_else(|| "Album".into())
            }
        }
        YTItem::Artist(a) => a.subtitle.clone().unwrap_or_else(|| "Artist".into()),
        YTItem::Playlist(p) => p.author.clone().or_else(|| p.song_count_text.clone()).unwrap_or_else(|| "Playlist".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::video_title;

    #[test]
    fn video_tags_come_off_titles() {
        assert_eq!(video_title("Song (Official Music Video)"), "Song");
        assert_eq!(video_title("Song [Lyric Video] (4K)"), "Song");
        assert_eq!(video_title("Song (feat. Hudson) (Official Video)"), "Song (feat. Hudson)");
        assert_eq!(video_title("夜に駆ける (Official Music Video)"), "夜に駆ける");
    }
}
