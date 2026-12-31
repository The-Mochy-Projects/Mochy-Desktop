// the library's first tab, liked songs up front, a card for each of the other lists, what's pinned, and what was played last

use super::artwork::{self, Shape};
use super::library::{own_count, song_count, LibraryAction};
use super::library_head::{DEVICES, DOWNLOADS, HISTORY, LIKED, PLAYLISTS};
use super::library_tiles;
use super::Covers;
use crate::gfx::{Color, Rect};
use crate::theme::{bold, font, SURFACE, SURFACE_HOVER, TEXT, TEXT_SECONDARY};
use crate::ui::{col, icon, id, id_at, paint, row, text, text_raw, El, Painter, Ui};
use crate::widgets::{bounce, hover, look_button};
use mochy_core::library::{LibrarySnapshot, PlaylistSummary};

const TALL: f32 = 212.0;
const GAP: f32 = 14.0;
const ROUND: f32 = 26.0;
// narrower than this and the liked card gets a line to itself
const NARROW: f32 = 820.0;

// two covers leaning on each other in a card's corner, the phone's fan
const FAN_COVER: f32 = 62.0;
const FAN_BACK: f32 = -0.16;
const FAN_FRONT: f32 = 0.12;

pub fn cards<'a>(ui: &mut Ui, covers: &mut Covers<'_>, snap: &'a LibrarySnapshot, downloads: &(usize, Vec<String>), width: f32, action: &mut LibraryAction) -> El<'a> {
    let own = own_count(snap);
    let first_covers = |lists: &'a [PlaylistSummary]| lists.iter().filter_map(|p| p.covers.first().map(String::as_str)).take(2).collect::<Vec<_>>();
    let four: [(&'static str, usize, Vec<&str>, usize); 4] = [
        ("Playlists", own, first_covers(&snap.playlists), PLAYLISTS),
        ("Played lately", snap.recent_songs.len(), snap.recent_songs.iter().take(2).map(|s| s.thumbnail.as_str()).collect(), HISTORY),
        ("Downloads", downloads.0, downloads.1.iter().map(String::as_str).collect(), DOWNLOADS),
        ("From devices", snap.device_playlists.len(), first_covers(&snap.device_playlists), DEVICES),
    ];
    let mut cells = Vec::new();
    for (i, (name, count, peeks, tab)) in four.into_iter().enumerate() {
        if ui.clicked(id_at("lib-card", i)) {
            *action = LibraryAction::Tab(tab);
        }
        cells.push(card(ui, covers, i, name, count, &peeks));
    }
    let mut cells = cells.into_iter();
    let mut pair = || row().w_full().h((TALL - GAP) * 0.5).no_shrink().gap(GAP).children(cells.by_ref().take(2));
    let four = col().gap(GAP).child(pair()).child(pair());
    let liked = liked_card(ui, covers, snap, action);
    if width < NARROW {
        return col().w_full().gap(GAP).child(liked.w_full()).child(four.w_full());
    }
    let half = (width - GAP) * 0.5;
    row().w_full().gap(GAP).child(liked.w(half)).child(four.w(half))
}

// liked songs with their own cover filling one side, and everything you'd do with them right on the card
fn liked_card<'a>(ui: &mut Ui, covers: &mut Covers<'_>, snap: &'a LibrarySnapshot, action: &mut LibraryAction) -> El<'a> {
    let (me, play, shuffle) = (id("lib-liked-card"), id("lib-liked-play"), id("lib-liked-shuffle"));
    let songs = &snap.liked_songs;
    if ui.clicked(play) && !songs.is_empty() {
        *action = LibraryAction::Play(songs.clone(), 0);
    } else if ui.clicked(shuffle) && !songs.is_empty() {
        *action = LibraryAction::Shuffle(songs.clone());
    } else if ui.clicked(me) {
        *action = LibraryAction::Tab(LIKED);
    }
    let lit = ui.flag(crate::ui::sub(me, 4), ui.under_pointer(me), 0.16);
    let press = bounce(ui, me, 1.0, 0.985);
    let latest = songs.first().map(|s| s.title.as_str());
    let art = artwork::artwork(covers, artwork::liked_art(songs), Shape::Rounded(20.0), TALL - 24.0, TALL - 24.0);
    let words = col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .h_full()
        .justify_center()
        .gap(4.0)
        .child(text("Liked songs", bold(26.0, *TEXT).tracking(-0.045).lines(1)))
        .child(text_raw(song_count(songs.len()), font(14.0, *TEXT_SECONDARY).lines(1)))
        .child_opt(latest.map(|title| text_raw(crate::i18n::tr(format!("Latest: {title}").into()), font(13.0, Color::WHITE.with_alpha(0.4)).lines(1))))
        .child_if(!songs.is_empty(), || {
            row().gap(10.0).margin(16.0, 0.0, 0.0, 0.0).child(look_button(ui, play, "primary", Some("play"), "Play")).child(look_button(ui, shuffle, "round", Some("shuffle"), ""))
        });
    row().id(me).h(TALL).no_shrink().p(12.0).gap(22.0).radius(ROUND + 4.0).align_center().bg(SURFACE.lerp(*SURFACE_HOVER, lit * 0.7)).scale(press).child(art).child(words)
}

// a list's name, how much is in it in big grey figures, and its covers fanned out of the corner
fn card<'a>(ui: &mut Ui, covers: &mut Covers<'_>, i: usize, name: &'static str, count: usize, peeks: &[&str]) -> El<'a> {
    let me = id_at("lib-card", i);
    let (lit, press) = (hover(ui, me), bounce(ui, me, 1.01, 0.97));
    let front = peeks.first().and_then(|url| covers.get(url, FAN_COVER, FAN_COVER));
    let back = peeks.get(1).and_then(|url| covers.get(url, FAN_COVER, FAN_COVER));
    let fan = paint(move |p: &mut Painter<'_>, r: Rect| {
        let place = |dx: f32, dy: f32| Rect::new(r.right() - FAN_COVER - dx, r.bottom() - FAN_COVER - dy, FAN_COVER, FAN_COVER);
        // they spread a little further apart under the pointer
        if let Some(back) = back {
            p.scene.image_tilted(back, place(56.0 + 8.0 * lit, -8.0), 13.0, FAN_BACK - 0.05 * lit, 0.6);
        }
        if let Some(front) = front {
            p.scene.image_tilted(front, place(16.0, -10.0 + 6.0 * lit), 13.0, FAN_FRONT + 0.03 * lit, 1.0);
        }
    });
    col()
        .id(me)
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .pad(14.0, 16.0, 10.0, 18.0)
        .justify_between()
        .radius(ROUND)
        .clip()
        .bg(SURFACE.lerp(*SURFACE_HOVER, lit))
        .scale(press)
        .child(fan.absolute(Some(0.0), Some(0.0), Some(0.0), Some(0.0)))
        .child(text(name, bold(15.0, *TEXT).tracking(-0.03).lines(1)))
        .child(text_raw(count.to_string(), bold(34.0, Color::WHITE.with_alpha(0.34)).tracking(-0.05).lines(1)))
}

// a section's name, which leads to the whole list when there's more of it
pub fn heading<'a>(ui: &mut Ui, words: &'static str, leads: Option<&str>) -> El<'a> {
    let style = bold(21.0, *TEXT).tracking(-0.045);
    let line = row().gap(7.0).align_center().self_start().margin(34.0, 0.0, 16.0, 2.0);
    let Some(me) = leads.map(id) else { return line.child(text(words, style)) };
    let lit = hover(ui, me);
    line.id(me).child(text(words, style)).child(icon("chevron", 14.0, Color::WHITE.with_alpha(0.4 + 0.5 * lit)).offset(3.0 * lit, 0.0))
}

// one line of covers, however many the width holds
pub fn first_line<T>(all: Vec<T>, width: f32) -> Vec<T> {
    let n = library_tiles::across(width);
    all.into_iter().take(n).collect()
}
