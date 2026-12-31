// playlists as covers in a grid that always fills the page's width, with a tile that makes a new one

use super::artwork::{self, CoverChoice, Shape};
use super::library::{playlist_item, song_count, LibraryAction};
use super::{Covers, Opened};
use crate::backend::{CollectionId, LOCAL_LIKED_ID};
use crate::gfx::Color;
use crate::theme::{bold, font, SURFACE, SURFACE_HOVER, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, id_pair, row, sub, text, text_raw, El, Ui};
use crate::widgets::{bounce, hover};
use mochy_core::library::PlaylistSummary;
use mochy_core::youtube::models::SongItem;

// a tile is about this wide, and as many go beside each other as fit
const IDEAL: f32 = 178.0;
const GAP: f32 = 20.0;
const WORDS: f32 = 50.0;
const ROUND: f32 = 22.0;

pub enum Tile<'a> {
    New,
    Liked(&'a [SongItem]),
    // whose it is besides its songs, for a playlist that came from a phone
    List(&'a PlaylistSummary, Option<&'a CoverChoice>),
}

pub fn across(width: f32) -> usize {
    (((width + GAP) / (IDEAL + GAP)).round() as usize).max(2)
}

// key tells one grid's tiles apart from another's on the same page
pub fn grid<'a>(ui: &mut Ui, covers: &mut Covers<'_>, key: &'static str, tiles: Vec<Tile<'a>>, width: f32, action: &mut LibraryAction) -> El<'a> {
    let n = across(width);
    let side = (width - GAP * (n - 1) as f32) / n as f32;
    let window = ui.css.window().1;
    let top = ui.rect(id(key)).map_or(0.0, |r| r.y);
    let tall = side + WORDS + GAP;
    let mut grid = col().sensor(id(key)).w_full().gap(GAP);
    let mut left = tiles.into_iter().enumerate().peekable();
    let mut line = 0;
    while left.peek().is_some() {
        let y = top + line as f32 * tall;
        let is_near = y < window + tall && y + tall > -tall;
        let mut across = row().w_full().h(side + WORDS).no_shrink().gap(GAP);
        for (i, tile) in left.by_ref().take(n) {
            if is_near {
                across = across.child(cell(ui, covers, id_pair(key, i, 0), tile, side, action));
            }
        }
        grid = grid.child(across);
        line += 1;
    }
    grid
}

fn cell<'a>(ui: &mut Ui, covers: &mut Covers<'_>, me: crate::ui::Id, tile: Tile<'a>, side: f32, action: &mut LibraryAction) -> El<'a> {
    let lit = hover(ui, me);
    let press = bounce(ui, me, 1.0, 0.97);
    let pressed = ui.clicked(me);
    let shape = Shape::Rounded(ROUND);
    let (art, name, line): (El<'a>, El<'a>, String) = match tile {
        Tile::New => {
            if pressed {
                *action = LibraryAction::NewPlaylist;
            }
            let plus = row().size(54.0, 54.0).radius(27.0).center().bg(Color::WHITE.with_alpha(0.1 + 0.08 * lit)).child(icon("plus", 20.0, *TEXT));
            let art = row().size(side, side).no_shrink().radius(ROUND).center().bg(SURFACE.lerp(*SURFACE_HOVER, lit)).child(plus);
            (art, text("New playlist", bold(14.5, *TEXT).lines(1)), crate::i18n::tr_str("Pick a cover and a name").to_string())
        }
        Tile::Liked(songs) => {
            if ui.context_clicked(me) {
                *action = LibraryAction::Menu(playlist_item(LOCAL_LIKED_ID, "Liked songs"));
            }
            if pressed {
                *action = LibraryAction::Open(liked(songs));
            }
            (artwork::artwork(covers, artwork::liked_art(songs), shape, side, side), text("Liked songs", bold(14.5, *TEXT).lines(1)), song_count(songs.len()))
        }
        Tile::List(list, choice) => {
            let more = sub(me, 6);
            if ui.context_clicked(me) || ui.clicked(more) {
                *action = LibraryAction::Menu(playlist_item(&list.id, &list.name));
            } else if pressed {
                *action = LibraryAction::Open(opened(list, choice));
            }
            let shown = lit.max(hover(ui, more));
            let dots = row()
                .id(more)
                .absolute(Some(10.0), Some(10.0), None, None)
                .size(34.0, 34.0)
                .radius(17.0)
                .center()
                .bg(Color::BLACK.with_alpha(0.5 + 0.2 * hover(ui, more)))
                .opacity(shown)
                .child(icon("more", 15.0, *TEXT));
            let art = div().size(side, side).no_shrink().child(artwork::artwork(covers, artwork::summary_art(list, choice), shape, side, side)).child(dots);
            let songs = song_count(list.song_ids.len());
            let line = match list.device_name.as_deref() {
                Some(device) => format!("{songs} · {device}"),
                None => songs,
            };
            let name = row().gap(6.0).align_center().child_if(list.is_pinned, || icon("pin", 12.0, *TEXT_SECONDARY)).child(text_raw(list.name.as_str(), bold(14.5, *TEXT).lines(1)).min_w(0.0));
            (art, name, line)
        }
    };
    col()
        .id(me)
        .w(side)
        .no_shrink()
        .scale(press)
        .child(art.scale(1.0 + 0.02 * lit))
        .child(col().min_w(0.0).gap(3.0).margin(11.0, 0.0, 0.0, 2.0).child(name).child(text_raw(line, font(12.5, *TEXT_SECONDARY).lines(1))))
}

pub fn liked(songs: &[SongItem]) -> Opened {
    let cover = songs.first().map(|s| s.thumbnail.clone()).filter(|u| !u.is_empty());
    Opened { id: CollectionId::Playlist(LOCAL_LIKED_ID.to_string()), title: "Liked songs".into(), cover }
}

fn opened(list: &PlaylistSummary, choice: Option<&CoverChoice>) -> Opened {
    let cover = match choice {
        Some(CoverChoice::Picked(path)) => Some(path.clone()),
        _ => list.covers.first().cloned(),
    };
    Opened { id: CollectionId::Playlist(list.id.clone()), title: list.name.clone(), cover }
}

// grey tiles where the covers will be while the library is read
pub fn waiting<'a>(width: f32) -> El<'a> {
    let n = across(width);
    let side = (width - GAP * (n - 1) as f32) / n as f32;
    (0..2).fold(col().w_full().gap(GAP + WORDS), |rows, _| {
        rows.child((0..n).fold(row().gap(GAP), |line, _| line.child(div().size(side, side).no_shrink().radius(ROUND).bg(*SURFACE))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_fills_whatever_room_it_gets() {
        assert_eq!(across(300.0), 2);
        assert_eq!(across(1180.0), 6);
        assert_eq!(across(2200.0), 11);
    }
}
