// making a playlist or changing one, the cover on the left as it will look, its name and every cover it could wear on the right

use super::sheet::{panel, scrim};
use super::Shell;
use crate::backend::{CoverPick, PlaylistEdit};
use crate::gfx::{Color, Rect, Scene, TextSystem};
use crate::pages::artwork::{self, Art, CoverChoice, Shape};
use crate::pages::drawn_cover::{shown, CoverStyle, Drawn, GREY};
use crate::pages::library::parse_cover_choice;
use crate::pages::Covers;
use crate::theme::{bold, font, MENU_TILE, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, id_at, row, text, El, Ui};
use crate::widgets::{self, bounce, hover, text_field, TextFieldOpts};
use mochy_core::youtube::models::SongItem;
use std::path::PathBuf;

const PAD: f32 = 24.0;
const HEAD_H: f32 = 36.0;
const LABEL_H: f32 = 16.0;
const FIELD_H: f32 = 46.0;
const BUTTON_H: f32 = 48.0;
const TILE: f32 = 62.0;
const TILE_GAP: f32 = 10.0;
const ACROSS: usize = 7;
const SWATCH: f32 = 28.0;
const SIDE: f32 = TILE * ACROSS as f32 + TILE_GAP * (ACROSS as f32 - 1.0);
const FACE: f32 = 272.0;
const BETWEEN: f32 = 28.0;
const WIDTH: f32 = PAD * 2.0 + FACE + BETWEEN + SIDE;
// a narrow window gets one column with the cover on top and the choices in rows that slide
const NARROW: f32 = 408.0;
const NARROW_FACE: f32 = 168.0;
const LINES: usize = CHOICES.div_ceil(ACROSS);
const CHOICES: usize = CoverStyle::ALL.len() + 2;
const FIELDS_H: f32 = (LABEL_H + 7.0 + FIELD_H + 16.0) * 2.0;
const HEIGHT: f32 = PAD * 2.0 + HEAD_H + 16.0 + FIELDS_H + LABEL_H + 9.0 + LINES as f32 * TILE + (LINES - 1) as f32 * TILE_GAP + 16.0 + LABEL_H + 9.0 + SWATCH;
const NARROW_H: f32 = PAD * 2.0 + HEAD_H + 14.0 + NARROW_FACE + 18.0 + FIELDS_H + LABEL_H + 9.0 + TILE + 16.0 + LABEL_H + 9.0 + SWATCH + 20.0 + BUTTON_H;

// how long the big cover takes to settle after another one is picked
const POP: f32 = 0.42;

// round the wheel, and then no colour at all
const HUES: [u16; 11] = [0, 22, 45, 95, 150, 180, 210, 245, 280, 325, GREY];

// the phone's name for a playlist that hasn't got one yet, drawn on the style covers
const UNTITLED: &str = "My playlist";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pick {
    // a picture from this computer
    Picture,
    // the first four songs' covers, which is what a playlist shows when nothing was ever picked
    #[default]
    Songs,
    Style(CoverStyle),
}

impl Pick {
    // the order the tiles sit in, your own picture first and then everything that's drawn
    fn at(i: usize) -> Self {
        match i {
            0 => Pick::Picture,
            1 => Pick::Songs,
            _ => Pick::Style(CoverStyle::ALL[(i - 2).min(CoverStyle::ALL.len() - 1)]),
        }
    }
}

#[derive(Default)]
pub(crate) struct PlaylistForm {
    open: bool,
    // the playlist being changed, or none while a new one is made
    editing: bool,
    // the playlist's id, picked up front for a new one so its drawn cover looks the same once it's saved
    id: String,
    // the songs a new playlist is made for
    songs: Vec<SongItem>,
    // its first songs' covers, and the drawn styles take their colours from the top one
    covers: Vec<String>,
    name: String,
    description: String,
    pick: Pick,
    // the colour picked for a drawn cover, none takes the top song's
    hue: Option<u16>,
    picture: Option<PathBuf>,
    // the picture an edited playlist already has, shown until another is picked
    existing_picture: Option<String>,
    // an edit keeps the cover it has until something is picked, so saving never swaps it by accident
    touched: bool,
    picked_at: f32,
}

impl PlaylistForm {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    // the picture the file picker came back with
    pub fn picked(&mut self, path: PathBuf) {
        if self.open {
            self.picture = Some(path);
            self.pick = Pick::Picture;
            self.touched = true;
        }
    }

    fn art<'s>(&'s self, pick: Pick, title: &'s str, picture: Option<&'s str>) -> Art<'s> {
        let artwork = self.covers.first().map(String::as_str);
        match (pick, picture) {
            (Pick::Picture, Some(path)) => Art::Custom(path),
            (Pick::Picture, None) => Art::Placeholder,
            (Pick::Songs, _) => artwork::playlist_art(None, title, &self.id, &self.covers),
            (Pick::Style(style), _) => Art::Generated { drawn: Drawn { style, hue: self.hue }, title, seed: &self.id, artwork },
        }
    }
}

// a new playlist, made with these songs already in it, opening on the first drawn style like the phone
pub(super) fn open_new(shell: &mut Shell, songs: Vec<SongItem>) {
    shell.sheet.close();
    let covers = songs.iter().map(|s| s.thumbnail.clone()).filter(|t| !t.is_empty()).take(4).collect();
    shell.playlist_form = PlaylistForm { open: true, id: mochy_core::library::new_playlist_id(), songs, covers, pick: Pick::Style(CoverStyle::GradientTop), touched: true, ..PlaylistForm::default() };
}

// one of yours, with its name, description and cover as they are now
pub(super) fn open_edit(shell: &mut Shell, playlist_id: &str) {
    let Some(summary) = shell.library.snapshot().and_then(|s| s.playlists.iter().find(|p| p.id == playlist_id)).cloned() else { return };
    shell.sheet.close();
    let (pick, hue, existing_picture) = match parse_cover_choice(summary.cover.as_deref()) {
        Some(CoverChoice::Generated(drawn)) => (Pick::Style(drawn.style), drawn.hue, None),
        Some(CoverChoice::Picked(path)) => (Pick::Picture, None, Some(path)),
        None => (Pick::Songs, None, None),
    };
    shell.playlist_form = PlaylistForm {
        open: true,
        editing: true,
        id: summary.id,
        covers: summary.covers,
        name: summary.name,
        description: summary.description.unwrap_or_default(),
        pick,
        hue,
        existing_picture,
        ..PlaylistForm::default()
    };
}

// makes or saves the playlist and puts the form away
fn submit(shell: &mut Shell) {
    let form = std::mem::take(&mut shell.playlist_form);
    let name = form.name.trim().to_string();
    if name.is_empty() {
        shell.playlist_form = form;
        return;
    }
    let description = Some(form.description.trim().to_string()).filter(|d| !d.is_empty());
    // the picture tile with nothing picked leaves the cover to the songs, like the phone
    let cover = form.touched.then_some(form.pick).and_then(|pick| match pick {
        Pick::Picture => form.picture.map(CoverPick::Picture),
        Pick::Songs => Some(CoverPick::Songs),
        Pick::Style(style) => Some(CoverPick::Style(Drawn { style, hue: form.hue }.key())),
    });
    let edit = if form.editing {
        PlaylistEdit::Edit { id: form.id, name, description, cover }
    } else {
        PlaylistEdit::Create { id: form.id, name, description, cover, songs: form.songs }
    };
    shell.backend.playlist(edit);
}

fn clicks(shell: &mut Shell, ui: &Ui) {
    if ui.clicked(id("pf-scrim")) || ui.clicked(id("pf-close")) {
        shell.playlist_form.open = false;
    }
    let now = ui.time();
    let form = &mut shell.playlist_form;
    if let Some(pick) = (0..CHOICES).find(|i| ui.clicked(id_at("pf-pick", *i))).map(Pick::at) {
        let has_picture = form.picture.is_some() || form.existing_picture.is_some();
        // the picture tile asks for a picture when it has none, or when it's already the one picked
        if pick == Pick::Picture && (form.pick == pick || !has_picture) {
            shell.backend.pick_picture();
        }
        if pick != Pick::Picture || has_picture {
            form.pick = pick;
            form.touched = true;
            form.picked_at = now;
        }
    }
    let hue = (0..=HUES.len()).find(|i| ui.clicked(id_at("pf-hue", *i)));
    if let Some(i) = hue {
        form.hue = i.checked_sub(1).map(|i| HUES[i]);
        form.touched = true;
        form.picked_at = now;
        // only a drawn cover has a colour, so picking one brings a drawn cover back
        if !matches!(form.pick, Pick::Style(_)) {
            form.pick = Pick::Style(CoverStyle::GradientTop);
        }
    }
}

pub(super) fn draw(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, w: f32, h: f32, scale: f32) {
    let showing = shell.playlist_form.open;
    let open = ui.flag(id("playlist-form"), showing, if showing { 0.36 } else { 0.22 });
    if open < 0.001 {
        return;
    }
    clicks(shell, ui);
    let field = |placeholder, max_len| TextFieldOpts { placeholder, max_len, height: FIELD_H, radius: 18.0, font_size: 14.5, px: 16.0, ..TextFieldOpts::default() };
    let (name_field, _, name_done) = text_field(ui, id("pf-name"), &mut shell.playlist_form.name, field("Name your playlist", 60));
    let (about_field, _, about_done) = text_field(ui, id("pf-about"), &mut shell.playlist_form.description, field("What is it about?", 200));
    let ready = !shell.playlist_form.name.trim().is_empty();
    if ready && (name_done || about_done || ui.clicked(id("pf-save"))) {
        submit(shell);
    }
    scrim(ui, scene, text_system, id("pf-scrim"), open, w, h);

    let is_wide = w >= WIDTH + 32.0;
    let (width, height) = if is_wide { (WIDTH, HEIGHT) } else { (NARROW.min(w - 24.0), NARROW_H.min(h - 32.0)) };
    let face = big_cover(shell, ui, scale, if is_wide { FACE } else { NARROW_FACE });
    let fields = col().w_full().no_shrink().child(label("Playlist title")).child(name_field).child(label("Description").margin(16.0, 0.0, 7.0, 4.0)).child(about_field);
    let tiles = tiles(shell, ui, scale, is_wide);
    let swatches = swatches(shell, ui, is_wide);
    let choices = col().w_full().no_shrink().child(label("Cover").margin(16.0, 0.0, 9.0, 4.0)).child(tiles).child(label("Colour").margin(16.0, 0.0, 9.0, 4.0)).child(swatches);
    let button = save_button(shell, ui, ready);
    let body = if is_wide {
        let left = col().w(FACE).no_shrink().h_full().justify_between().child(col().w_full().gap(14.0).child(face).child(what_goes_in(shell))).child(button);
        row().w_full().grow(1.0).min_h(0.0).gap(BETWEEN).margin(16.0, 0.0, 0.0, 0.0).child(left).child(col().grow(1.0).min_w(0.0).child(fields).child(choices))
    } else {
        col().w_full().grow(1.0).min_h(0.0).scroll_y(id("pf-scroll")).pad(14.0, 0.0, 0.0, 0.0).child(row().w_full().no_shrink().justify_center().margin(0.0, 0.0, 18.0, 0.0).child(face)).child(fields).child(choices).child(button.margin(20.0, 0.0, 0.0, 0.0))
    };
    let rect = Rect::new(((w - width) * 0.5).max(12.0), ((h - height) * 0.5).max(16.0), width, height);
    let head = head(ui, shell.playlist_form.editing);
    ui.render(scene, text_system, panel(id("pf-panel"), open, 0.0, width, height, PAD).gap(0.0).child(head).child(body), rect);
}

fn label<'a>(words: &'static str) -> El<'a> {
    text(words, bold(12.5, *TEXT_SECONDARY)).h(LABEL_H).no_shrink().margin(0.0, 0.0, 7.0, 4.0)
}

fn head<'a>(ui: &mut Ui, editing: bool) -> El<'a> {
    let close = id("pf-close");
    let lit = hover(ui, close);
    row()
        .h(HEAD_H)
        .w_full()
        .no_shrink()
        .align_center()
        .justify_between()
        .child(text(if editing { "Edit playlist" } else { "New playlist" }, bold(21.0, *TEXT).tracking(-0.025)))
        .child(row().id(close).size(34.0, 34.0).radius(17.0).center().bg(Color::WHITE.with_alpha(0.08 + 0.08 * lit)).child(icon("close", 13.0, *TEXT)))
}

fn title_of(form: &PlaylistForm) -> String {
    let name = form.name.trim();
    if name.is_empty() { crate::i18n::tr_str(UNTITLED).to_string() } else { name.to_string() }
}

fn picture_of(form: &PlaylistForm) -> Option<String> {
    form.picture.as_ref().map(|p| p.to_string_lossy().into_owned()).or_else(|| form.existing_picture.clone())
}

// the cover as it will look, title and all, which springs a little when another one is picked
fn big_cover<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, size: f32) -> El<'a> {
    let Shell { images, backend, playlist_form: form, .. } = shell;
    let since = (ui.time() - form.picked_at) / POP;
    let settle = if form.picked_at > 0.0 && since < 1.0 {
        ui.keep_moving();
        1.0 - 0.06 * (1.0 - since).powi(2) * (since * 8.0).cos()
    } else {
        1.0
    };
    let (title, picture) = (title_of(form), picture_of(form));
    let mut covers = Covers::new(images, backend, scale);
    let shape = Shape::Rounded(size * 0.09);
    let face = artwork::artwork(&mut covers, form.art(form.pick, &title, picture.as_deref()), shape, size, size);
    div().size(size, size).no_shrink().radius(size * 0.09).shadow(10.0, 34.0, Color::BLACK.with_alpha(0.35)).scale(settle).child(face)
}

// how many songs it starts with, for a list made out of a queue or an album
fn what_goes_in<'a>(shell: &Shell) -> El<'a> {
    let count = shell.playlist_form.songs.len();
    let words = match count {
        0 => return div(),
        1 => "1 song goes in".to_string(),
        n => format!("{n} songs go in"),
    };
    row().w_full().justify_center().child(text(words, font(13.0, *TEXT_SECONDARY)))
}

// every cover it could have, in rows, or one row that slides where there's no room
fn tiles<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, is_wide: bool) -> El<'a> {
    let Shell { images, backend, playlist_form: form, .. } = shell;
    let (title, picture) = (title_of(form), picture_of(form));
    let mut covers = Covers::new(images, backend, scale);
    let mut tiles = Vec::with_capacity(CHOICES);
    for i in 0..CHOICES {
        let (me, pick) = (id_at("pf-pick", i), Pick::at(i));
        let picked = widgets::picked(ui, me, form.pick == pick);
        let face = match (pick, &picture) {
            (Pick::Picture, None) => row().size(TILE, TILE).radius(16.0).center().bg(*MENU_TILE).child(icon("plus", 17.0, *TEXT)),
            _ => artwork::artwork(&mut covers, form.art(pick, &title, picture.as_deref()), Shape::Rounded(16.0), TILE, TILE),
        };
        let tick = row().absolute(None, Some(5.0), Some(5.0), None).size(20.0, 20.0).radius(10.0).center().bg(Color::WHITE).scale(0.4 + 0.6 * picked).opacity(picked).child(icon("check", 10.0, Color::BLACK));
        let size = bounce(ui, me, 1.04, 0.94) * (1.0 - 0.06 * picked);
        tiles.push(div().id(me).size(TILE, TILE).no_shrink().scale(size).child(face).child_if(picked > 0.01, || tick));
    }
    if is_wide {
        return row().w_full().wrap().gap(TILE_GAP).children(tiles);
    }
    row().w_full().no_shrink().h(TILE).gap(TILE_GAP).scroll_x(id("pf-tiles")).children(tiles)
}

// the top song's own colour first, then the wheel, and grey at the end
fn swatches<'a>(shell: &Shell, ui: &mut Ui, is_wide: bool) -> El<'a> {
    let form = &shell.playlist_form;
    let is_drawn = matches!(form.pick, Pick::Style(_));
    let mut dots = Vec::with_capacity(HUES.len() + 1);
    for i in 0..=HUES.len() {
        let me = id_at("pf-hue", i);
        let hue = i.checked_sub(1).map(|i| HUES[i]);
        let picked = widgets::picked(ui, me, is_drawn && form.hue == hue);
        let dot = row().id(me).size(SWATCH, SWATCH).radius(SWATCH * 0.5).center().no_shrink().scale(bounce(ui, me, 1.1, 0.9));
        let ink = if hue.is_none() { *TEXT } else { Color::WHITE };
        let dot = match hue {
            Some(hue) => dot.bg(shown(hue)),
            None => dot.bg(Color::WHITE.with_alpha(0.13)),
        };
        // the first one wears the music note until it's picked, since its colour comes from the song
        let mark = if hue.is_none() && picked < 0.5 { icon("music", 12.0, ink) } else { icon("check", 12.0, ink.with_alpha(picked)).scale(0.4 + 0.6 * picked) };
        dots.push(dot.child(mark));
    }
    let line = row().w_full().h(SWATCH).no_shrink().opacity(if is_drawn { 1.0 } else { 0.55 }).children(dots);
    if is_wide { line.justify_between() } else { line.gap(12.0).scroll_x(id("pf-hues")) }
}

fn save_button<'a>(shell: &Shell, ui: &mut Ui, ready: bool) -> El<'a> {
    let save = id("pf-save");
    let on = widgets::picked(ui, save, ready);
    let lit = if ready { hover(ui, save) } else { 0.0 };
    let words = if shell.playlist_form.editing { "Save" } else { "Create playlist" };
    row()
        .id(save)
        .w_full()
        .h(BUTTON_H)
        .no_shrink()
        .radius(BUTTON_H / 2.0)
        .center()
        .bg(MENU_TILE.lerp(Color::WHITE, on * (0.92 + 0.08 * lit)))
        .scale(bounce(ui, save, 1.0, 0.97))
        .child(text(words, bold(14.5, Color::WHITE.with_alpha(0.4).lerp(Color::BLACK, on))))
}
