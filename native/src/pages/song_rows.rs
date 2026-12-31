// songs as rows, a cover, the names, the album and how long it runs, with only the rows on screen being built

use super::Covers;
use crate::gfx::Color;
use crate::theme::{bold, font, SURFACE, TEXT, TEXT_SECONDARY, TEXT_TERTIARY};
use crate::ui::{col, div, icon, id, id_at, id_pair, image, row, text, text_raw, El, Ui};
use crate::widgets::hover;
use mochy_core::youtube::models::SongItem;

pub const ROW_H: f32 = 60.0;
const COVER: f32 = 46.0;
const COLUMN_GAP: f32 = 26.0;
// rows kept ready past either end of the window, so a fast scroll never shows a gap
const SPARE: usize = 4;

pub struct Rows<'a> {
    pub songs: &'a [SongItem],
    // tells this list's rows apart from another's
    pub key: &'static str,
    pub columns: usize,
    pub width: f32,
    pub playing: Option<&'a str>,
    // a saved cover and a line that takes the album's place, one for each song, for downloads
    pub extras: Option<&'a [Extra]>,
}

#[derive(Clone, Debug, Default)]
pub struct Extra {
    pub cover: Option<String>,
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Play(usize),
    Menu(usize),
}

// the rows and what was pressed in them
pub fn view<'a>(ui: &mut Ui, covers: &mut Covers<'_>, list: &Rows<'a>) -> (El<'a>, Option<Pick>) {
    let columns = list.columns.max(1);
    let lines = list.songs.len().div_ceil(columns);
    let me = id(list.key);
    // where the list sat last frame says which rows are in the window, and before it has been drawn the first screenful will do
    let top = ui.rect(me).map_or(0.0, |r| r.y);
    let shown = visible(lines, top, ui.css.window().1);
    let width = (list.width - COLUMN_GAP * (columns - 1) as f32) / columns as f32;
    let mut picked = None;
    let mut out = col().sensor(me).w_full().child(div().h(shown.start as f32 * ROW_H).no_shrink());
    for line in shown.clone() {
        let mut across = row().w_full().h(ROW_H).no_shrink().gap(COLUMN_GAP);
        for i in line * columns..((line + 1) * columns).min(list.songs.len()) {
            let (el, pick) = song(ui, covers, list, i, width);
            across = across.child(el);
            picked = pick.or(picked);
        }
        out = out.child(across);
    }
    (out.child(div().h((lines - shown.end) as f32 * ROW_H).no_shrink()), picked)
}

fn song<'a>(ui: &mut Ui, covers: &mut Covers<'_>, list: &Rows<'a>, i: usize, width: f32) -> (El<'a>, Option<Pick>) {
    let song = &list.songs[i];
    let (me, more) = (id_at(list.key, i), id_pair(list.key, i, 1));
    let pick = if ui.clicked(more) || ui.context_clicked(me) {
        Some(Pick::Menu(i))
    } else {
        ui.clicked(me).then_some(Pick::Play(i))
    };
    let on = list.playing == Some(song.id.as_str());
    let lit = ui.flag(crate::ui::sub(me, 4), ui.under_pointer(me), 0.14);
    let more_lit = hover(ui, more);

    let extra = list.extras.and_then(|all| all.get(i));
    let art = extra.and_then(|e| e.cover.as_deref()).unwrap_or(&song.thumbnail);
    let picture = match covers.get(art, COVER, COVER) {
        Some(art) => image(art).size(COVER, COVER),
        None => div().size(COVER, COVER).bg(*SURFACE),
    };
    // the cover dims under a play arrow while the row is lit, and the playing one keeps its bars up
    let glyph = if on { "graphicEq" } else { "play" };
    let veil = if on { 1.0 } else { lit };
    let cover = div().size(COVER, COVER).no_shrink().radius(12.0).clip().child(picture).child_if(veil > 0.01, || {
        row().absolute(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().bg(Color::BLACK.with_alpha(0.46 * veil)).child(icon(glyph, 16.0, Color::WHITE.with_alpha(veil)))
    });
    let names = col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(3.0)
        .child(text_raw(song.title.as_str(), bold(14.5, *TEXT).lines(1)))
        .child(text_raw(song.artist_names(), font(12.5, *TEXT_SECONDARY).lines(1)));
    let album = match extra {
        Some(extra) => extra.note.as_str(),
        None => song.album.as_ref().map(|a| a.name.as_str()).unwrap_or_default(),
    };
    let dots = row().id(more).size(32.0, 32.0).no_shrink().radius(16.0).center().bg(Color::WHITE.with_alpha(0.12 * more_lit)).opacity(lit.max(more_lit)).child(icon("more", 15.0, *TEXT));
    let el = row()
        .id(me)
        .w(width)
        .h(ROW_H - 2.0)
        .no_shrink()
        .gap(14.0)
        .px(8.0)
        .radius(16.0)
        .align_center()
        .bg(Color::WHITE.with_alpha(if on { 0.08 } else { 0.0 } + 0.06 * lit))
        .child(cover)
        .child(names)
        .child_if(width > 760.0, || text_raw(album, font(13.0, *TEXT_TERTIARY).lines(1)).w(width * 0.3).no_shrink())
        .child_if(width > 420.0, || row().w(40.0).no_shrink().justify_end().child(text(song.duration.map(clock).unwrap_or_default(), font(12.5, *TEXT_TERTIARY).lines(1))))
        .child(dots);
    (el, pick)
}

fn clock(secs: i64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

// the rows between the top and the foot of a window this tall when the list starts at top
fn visible(rows: usize, top: f32, window: f32) -> std::ops::Range<usize> {
    let first = ((-top / ROW_H).floor().max(0.0) as usize).saturating_sub(SPARE).min(rows);
    let last = (((window - top) / ROW_H).ceil().max(0.0) as usize + SPARE).min(rows);
    first..last.max(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rows_near_the_window_are_built() {
        assert_eq!(visible(0, 300.0, 800.0), 0..0);
        assert_eq!(visible(5, 300.0, 800.0), 0..5);
        assert_eq!(visible(5000, 300.0, 840.0), 0..13);
        assert_eq!(visible(5000, -6000.0, 840.0), 96..118);
        assert_eq!(visible(10, -60_000.0, 840.0), 10..10);
    }
}
