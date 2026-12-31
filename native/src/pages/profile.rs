// your own page, your picture and name in big letters over the month's top cover, how much you've listened, and what it was

use super::artwork::CoverChoice;
use super::library::LibraryAction;
use super::library_home::{first_line, heading};
use super::library_tiles::{across, grid, Tile};
use super::shelves::Frame;
use super::Covers;
use crate::gfx::{Color, ImageId, Rect};
use crate::i18n::{tr, tr_str};
use crate::theme::{bold, font, SURFACE, SURFACE_HOVER, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, id_at, image, paint, row, text, text_raw, El, Painter, Ui};
use crate::widgets::{bounce, hover, look_button};
use mochy_core::library::{LibrarySnapshot, PlaylistSummary};
use mochy_core::youtube::models::{SongItem, YTItem};

const FACE: f32 = 132.0;
// how far down the page the top song's colours reach
const WASH_H: f32 = 520.0;
// the covers beside your name, how far each leans and where it lies from the one on top
const FAN_COVER: f32 = 178.0;
const FAN_W: f32 = 480.0;
const FAN_FROM: f32 = 900.0;
const LEANS: [(f32, f32, f32); 3] = [(0.09, 0.0, 6.0), (-0.07, -118.0, -14.0), (-0.2, -222.0, 18.0)];
const CARD_GAP: f32 = 14.0;
const TOP_ROWS: usize = 5;
const ROW_H: f32 = 68.0;
const ARTIST: f32 = 148.0;
// each part of the page comes up a little after the one above it
const STEP: f32 = 0.055;
const RISE: f32 = 0.55;
const RISE_FROM: f32 = 26.0;

pub enum Action {
    Edit,
    Settings,
    Artist { id: String, name: String },
    Library(LibraryAction),
}

pub struct You<'a> {
    pub name: String,
    pub number: String,
    pub joined: String,
    pub picture: Option<ImageId>,
    pub playing: Option<&'a str>,
}

struct Artist {
    name: String,
    id: Option<String>,
    plays: usize,
    cover: Option<String>,
}

#[derive(Default)]
pub struct ProfilePage {
    // when it was opened, which is what the parts coming up are timed from
    opened_at: Option<f32>,
    made_for: u64,
    artists: Vec<Artist>,
    choices: Vec<Option<CoverChoice>>,
}

impl ProfilePage {
    pub fn arrive(&mut self) {
        self.opened_at = Some(f32::NAN);
    }

    // finds each top artist a picture, the cover of the first song of theirs in the library
    fn read(&mut self, snap: &LibrarySnapshot, edition: u64) {
        if self.made_for == edition {
            return;
        }
        self.made_for = edition;
        self.choices = snap.playlists.iter().map(|p| super::library::parse_cover_choice(p.cover.as_deref())).collect();
        let known = || snap.recap.top_songs.iter().map(|t| &t.song).chain(&snap.recent_songs).chain(&snap.liked_songs);
        self.artists = snap.recap.top_artists.iter().map(|a| Artist {
            name: a.name.clone(),
            id: a.id.clone().or_else(|| known().flat_map(|s| &s.artists).find(|b| b.name == a.name).and_then(|b| b.id.clone())),
            plays: a.plays,
            cover: known().find(|s| s.artists.iter().any(|b| b.name == a.name)).map(|s| s.thumbnail.clone()),
        }).collect();
    }

    pub fn view<'a>(&'a mut self, ui: &mut Ui, covers: &mut Covers<'_>, frame: &Frame, you: &You<'a>, snap: Option<&'a LibrarySnapshot>, edition: u64) -> (El<'a>, Option<Action>) {
        if self.opened_at.is_some_and(f32::is_nan) {
            self.opened_at = Some(ui.time());
        }
        if let Some(snap) = snap {
            self.read(snap, edition);
        }
        let this: &'a Self = self;
        let since = this.opened_at.map_or(f32::INFINITY, |at| ui.time() - at);
        let mut part = 0;
        let mut rise = |ui: &mut Ui, el: El<'a>| {
            let t = ((since - part as f32 * STEP) / RISE).clamp(0.0, 1.0);
            part += 1;
            if t >= 1.0 {
                return el;
            }
            ui.keep_moving();
            let left = (1.0 - t).powi(3);
            el.opacity(1.0 - left).offset(0.0, RISE_FROM * left)
        };
        let width = frame.width - frame.content_x - frame.gutter;
        let mut action = None;
        let wash = snap.and_then(|s| s.recap.top_songs.first().map(|t| &t.song).or(s.recent_songs.first())).and_then(|song| covers.images.soft(covers.backend, &song.thumbnail));
        let covers_of = |snap: &'a LibrarySnapshot| snap.recap.top_songs.iter().map(|t| &t.song).chain(&snap.recent_songs).map(|s| s.thumbnail.as_str());
        let fan = snap.filter(|_| width > FAN_FROM).map(|snap| fan(ui, covers, covers_of(snap)));
        let head = head(ui, you, width, &mut action).child_opt(fan);
        let mut page = col().scroll_y(id("profile")).w_full().h_full().pad(frame.top + 22.0, frame.gutter, frame.bottom, frame.content_x).child(backdrop(wash)).child(rise(ui, head));
        let Some(snap) = snap else { return (page, action) };
        let totals = listens(ui, snap, width);
        page = page.child(rise(ui, totals));
        if !snap.recap.top_songs.is_empty() {
            let title = heading(ui, "Most played this month", None);
            let list = top_songs(ui, covers, snap, you.playing, width, &mut action);
            page = page.child(rise(ui, col().w_full().child(title).child(list)));
        }
        if !this.artists.is_empty() {
            let title = heading(ui, "Your artists", None);
            let list = artists(ui, covers, &this.artists, width, &mut action);
            page = page.child(rise(ui, col().w_full().child(title).child(list)));
        }
        let mut asked = LibraryAction::None;
        let lists: Vec<Tile<'a>> = std::iter::once(Tile::Liked(&snap.liked_songs)).chain(snap.playlists.iter().zip(&this.choices).map(|(p, c): (&'a PlaylistSummary, _)| Tile::List(p, c.as_ref()))).collect();
        let title = heading(ui, "Your playlists", Some("profile-playlists"));
        if ui.clicked(id("profile-playlists")) {
            asked = LibraryAction::Tab(super::library_head::PLAYLISTS);
        }
        let lists = grid(ui, covers, "profile-list", first_line(lists, width), width, &mut asked);
        page = page.child(rise(ui, col().w_full().child(title).child(lists)));
        if !matches!(asked, LibraryAction::None) {
            action = Some(Action::Library(asked));
        }
        (page, action)
    }
}

// the top song's colours from the very top, melting into the page
fn backdrop<'a>(wash: Option<ImageId>) -> El<'a> {
    paint(move |p: &mut Painter<'_>, r: Rect| {
        if let Some(wash) = wash {
            // squares are kept square and the top of the picture is what shows
            let tall = Rect::new(r.x, r.y - (r.w - r.h).max(0.0) * 0.3, r.w, r.w.max(r.h));
            p.scene.push_clip(r, 0.0);
            p.scene.image_ramped(wash, tall, 0.5, [Some(((r.x, r.bottom()), (r.x, r.y - r.h * 0.2))), None]);
            p.scene.pop_clip();
        }
    })
    .absolute(Some(0.0), Some(0.0), None, Some(0.0))
    .h(WASH_H)
}

// the month's favourite covers fanned out beside your name, spreading a little under the pointer
fn fan<'a>(ui: &mut Ui, covers: &mut Covers<'_>, urls: impl Iterator<Item = &'a str>) -> El<'a> {
    let me = id("profile-fan");
    let lit = ui.anim(me, if ui.pointer_in(me) { 1.0 } else { 0.0 }, 0.5, crate::ui::Curve::Ios);
    let mut seen: Vec<&str> = Vec::new();
    for url in urls {
        if !url.is_empty() && !seen.contains(&url) {
            seen.push(url);
        }
        if seen.len() == LEANS.len() {
            break;
        }
    }
    let pictures: Vec<Option<ImageId>> = seen.iter().map(|url| covers.get(url, FAN_COVER, FAN_COVER)).collect();
    paint(move |p: &mut Painter<'_>, r: Rect| {
        // the favourite goes on last so it lies on top
        for (i, picture) in pictures.iter().enumerate().rev() {
            let Some(picture) = *picture else { continue };
            let (lean, x, y) = LEANS[i];
            let spread = 1.0 + 0.12 * lit;
            let at = Rect::new(r.right() - FAN_COVER - 40.0 + x * spread, r.y + (r.h - FAN_COVER) * 0.5 + y * spread, FAN_COVER, FAN_COVER);
            p.scene.soft(at.translate(0.0, 10.0), 26.0, 22.0, Color::BLACK.with_alpha(0.3));
            p.scene.image_tilted(picture, at, 24.0, lean * spread, 1.0);
        }
    })
    .sensor(me)
    .absolute(Some(0.0), Some(0.0), Some(0.0), None)
    .w(FAN_W)
}

fn head<'a>(ui: &mut Ui, you: &You<'a>, width: f32, action: &mut Option<Action>) -> El<'a> {
    let (face, edit, settings) = (id("profile-photo"), id("profile-edit"), id("profile-gear"));
    if ui.clicked(edit) || ui.clicked(face) {
        *action = Some(Action::Edit);
    }
    if ui.clicked(settings) {
        *action = Some(Action::Settings);
    }
    let press = bounce(ui, face, 1.03, 0.96);
    let photo = row().id(face).size(FACE, FACE).no_shrink().radius(FACE * 0.5).center().clip().bg(Color::hex(0x4f4f4f)).scale(press);
    let photo = match you.picture {
        Some(picture) => photo.child(image(picture).size(FACE, FACE)),
        None => photo.child(icon("profile", 46.0, TEXT.with_alpha(0.8))),
    };
    // long names come down a size so they stay on one line
    let size = (width * 0.092).clamp(44.0, 84.0) * (14.0 / you.name.chars().count().max(1) as f32).clamp(0.45, 1.0);
    let name = row()
        .w_full()
        .gap(14.0)
        .align_end()
        .child(text_raw(you.name.clone(), bold(size, *TEXT).tracking(-0.055).lines(1)).min_w(0.0))
        .child(text_raw(format!("#{}", you.number), bold(12.0, Color::WHITE.with_alpha(0.62)).tracking(0.02).lines(1)).no_shrink().margin(0.0, 0.0, size * 0.24, 0.0));
    let joined = tr(format!("Here since {}", you.joined).into()).into_owned();
    let buttons = row()
        .gap(10.0)
        .align_center()
        .child(look_button(ui, edit, "", None, "Edit profile"))
        .child(look_button(ui, settings, "round", Some("settings"), ""))
        .child(text_raw(joined, font(13.0, Color::WHITE.with_alpha(0.55)).lines(1)).margin(0.0, 0.0, 0.0, 8.0));
    col().w_full().child(photo).child(name.margin(14.0, 0.0, 16.0, -3.0)).child(buttons)
}

// two cards of big grey figures, this month and everything so far
fn listens<'a>(ui: &mut Ui, snap: &'a LibrarySnapshot, width: f32) -> El<'a> {
    let all: usize = snap.plays.values().map(|n| *n as usize).sum();
    let month = crate::i18n::recap_month(&snap.recap.month_label);
    let totals = [(month, snap.recap.plays, snap.recap.minutes), (tr_str("All time").to_string(), all, snap.listened_minutes.max(0) as usize)];
    let is_narrow = width < 620.0;
    let mut cards = if is_narrow { col() } else { row() }.w_full().gap(CARD_GAP).margin(38.0, 0.0, 0.0, 0.0);
    for (i, (when, plays, minutes)) in totals.into_iter().enumerate() {
        let lit = hover(ui, id_at("profile-total", i));
        let (time, unit) = if minutes < 60 { (minutes, "minutes") } else { (minutes / 60, "hours") };
        let figures = row().w_full().child(figure(ui, i * 2, plays, "songs")).child(figure(ui, i * 2 + 1, time, unit));
        let card = col()
            .id(id_at("profile-total", i))
            .pad(20.0, 18.0, 16.0, 24.0)
            .gap(6.0)
            .radius(26.0)
            .bg(SURFACE.lerp(*SURFACE_HOVER, lit).with_alpha(0.82))
            .child(row().gap(8.0).align_end().child(text("Total listens", bold(17.0, *TEXT).tracking(-0.04))).child(text_raw(when, font(12.0, *TEXT_SECONDARY)).margin(0.0, 0.0, 2.0, 0.0)))
            .child(figures);
        cards = cards.child(if is_narrow { card.w_full() } else { card.w(0.0).grow(1.0).min_w(0.0) });
    }
    cards
}

// a number that counts up to where it belongs, with what it counts beside it
fn figure<'a>(ui: &mut Ui, i: usize, value: usize, unit: &'static str) -> El<'a> {
    let shown = ui.anim(id_at("profile-figure", i), value as f32, 0.9, crate::ui::Curve::Ios).round() as usize;
    let grey = Color::WHITE.with_alpha(0.46);
    row()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .align_end()
        .child(text_raw(shown.to_string(), bold(52.0, grey).tracking(-0.055).lines(1)))
        .child(text(unit, bold(18.0, grey).tracking(-0.03).lines(1)).margin(0.0, 0.0, 9.0, 0.0))
}

// the month's top songs with their place in big grey figures
fn top_songs<'a>(ui: &mut Ui, covers: &mut Covers<'_>, snap: &'a LibrarySnapshot, playing: Option<&str>, width: f32, action: &mut Option<Action>) -> El<'a> {
    let top = &snap.recap.top_songs;
    let columns = if width > 940.0 { 2 } else { 1 };
    let each = (width - CARD_GAP * (columns - 1) as f32) / columns as f32;
    let count = top.len().min(TOP_ROWS * columns);
    let mut across = row().w_full().gap(CARD_GAP).align_start();
    for start in (0..count).step_by(TOP_ROWS) {
        let mut list = col().w(each).no_shrink().radius(26.0).clip().bg(*SURFACE).py(8.0);
        for (i, entry) in top.iter().enumerate().take(count).skip(start).take(TOP_ROWS) {
            let me = id_at("profile-top", i);
            if ui.clicked(me) {
                let songs: Vec<SongItem> = top.iter().map(|t| t.song.clone()).collect();
                *action = Some(Action::Library(LibraryAction::Play(songs, i)));
            } else if ui.context_clicked(me) {
                *action = Some(Action::Library(LibraryAction::Menu(YTItem::Song(entry.song.clone()))));
            }
            let lit = hover(ui, me);
            let on = playing == Some(entry.song.id.as_str());
            let art = covers.get(&entry.song.thumbnail, 50.0, 50.0);
            let art = div().size(50.0, 50.0).no_shrink().radius(13.0).clip().bg(*SURFACE_HOVER).child_opt(art.map(|art| image(art).size(50.0, 50.0)));
            let plays = match entry.plays {
                1 => tr_str("1 play").to_string(),
                n => tr(format!("{n} plays").into()).into_owned(),
            };
            list = list.child(
                row()
                    .id(me)
                    .w_full()
                    .h(ROW_H)
                    .px(18.0)
                    .gap(14.0)
                    .align_center()
                    .bg(Color::WHITE.with_alpha(0.06 * lit))
                    .child(row().w(36.0).no_shrink().justify_center().child(if on { icon("graphicEq", 20.0, *TEXT) } else { text_raw((i + 1).to_string(), bold(30.0, Color::WHITE.with_alpha(0.32)).tracking(-0.05)) }))
                    .child(art)
                    .child(col().grow(1.0).w(0.0).min_w(0.0).gap(3.0).child(text_raw(entry.song.title.as_str(), bold(14.5, *TEXT).lines(1))).child(text_raw(entry.song.artist_names(), font(12.5, *TEXT_SECONDARY).lines(1))))
                    .child(text_raw(plays, font(12.5, *TEXT_SECONDARY).lines(1)).no_shrink()),
            );
        }
        across = across.child(list);
    }
    across
}

fn artists<'a>(ui: &mut Ui, covers: &mut Covers<'_>, all: &'a [Artist], width: f32, action: &mut Option<Action>) -> El<'a> {
    // they sit under the same columns the playlists do
    let n = across(width);
    let gap = ((width - ARTIST * n as f32) / (n - 1).max(1) as f32).max(12.0);
    let mut line = row().w_full().gap(gap);
    for (i, artist) in all.iter().enumerate().take(n) {
        let me = id_at("profile-artist", i);
        if ui.clicked(me) {
            *action = Some(Action::Artist { id: artist.id.clone().unwrap_or_default(), name: artist.name.clone() });
        }
        let (lit, press) = (hover(ui, me), bounce(ui, me, 1.0, 0.96));
        let art = artist.cover.as_deref().and_then(|url| covers.get(url, ARTIST, ARTIST));
        let face = div().size(ARTIST, ARTIST).no_shrink().radius(ARTIST * 0.5).clip().bg(*SURFACE).scale(1.0 + 0.03 * lit).child_opt(art.map(|art| image(art).size(ARTIST, ARTIST)));
        let plays = tr(format!("{} plays", artist.plays).into()).into_owned();
        line = line.child(
            col()
                .id(me)
                .w(ARTIST)
                .no_shrink()
                .align_center()
                .scale(press)
                .child(face)
                .child(text_raw(artist.name.as_str(), bold(14.5, *TEXT).lines(1).align(crate::gfx::Align::Center)).w_full().margin(12.0, 0.0, 3.0, 0.0))
                .child(text_raw(plays, font(12.5, *TEXT_SECONDARY).lines(1))),
        );
    }
    line
}
