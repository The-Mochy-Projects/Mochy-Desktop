// the top of the library, its name with a search field, the sync button and your picture beside it, then the tabs with their sort button

use super::shelves::Frame;
use super::sorting::Place;
use crate::gfx::{Color, ImageId};
use crate::theme::{bold, SURFACE, SURFACE_HOVER, TEXT, TEXT_SECONDARY};
use crate::ui::{col, icon, id, image, row, text, text_raw, El, Ui};
use crate::widgets::{bounce, hover, look_chips, look_field, page_head, text_field};

// the phone's library tabs, and downloads is one of them even though the menu leads straight to it too
pub const TABS: [&str; 6] = ["All", "Playlists", "Liked", "History", "From devices", "Downloads"];
pub const PLAYLISTS: usize = 1;
pub const LIKED: usize = 2;
pub const HISTORY: usize = 3;
pub const DEVICES: usize = 4;
pub const DOWNLOADS: usize = 5;

const TALL: f32 = 44.0;
const FIELD_W: f32 = 270.0;
// below this the field moves under the title
const NARROW: f32 = 760.0;
// the sync arrows turn this many times a second while songs move
const TURNS: f32 = 0.8;

// how keeping up with youtube music is going
#[derive(Clone, Debug, PartialEq)]
pub enum Sync {
    // nobody's signed in, so the button leads to where that's done
    Off,
    Running,
    Rested(String),
    Failed(String),
}

// what the shell knows and the head shows
pub struct Head {
    pub avatar: Option<ImageId>,
    pub letter: String,
    pub sync: Sync,
}

pub struct Top<'a> {
    pub head: &'a Head,
    pub tab: usize,
    pub line: String,
    // the list whose order the sort button changes, with that order's name, when there's one to sort
    pub sort: Option<(Place, &'static str)>,
}

pub fn view<'a>(ui: &mut Ui, frame: &Frame, query: &mut String, top: Top<'_>) -> El<'a> {
    let width = frame.width - frame.content_x - frame.gutter;
    let narrow = width < NARROW;
    let opts = look_field(ui, "", "Search your library");
    let field = text_field(ui, id("lib-search"), query, opts).0;
    let field = if narrow { row().grow(1.0).min_w(0.0).child(field) } else { row().w(FIELD_W).no_shrink().child(field) };
    let tools = row().gap(10.0).align_center().child(field).child(sync_button(ui, &top.head.sync, narrow)).child(avatar(ui, top.head));
    let title = page_head(ui, if top.tab == DOWNLOADS { "Downloads" } else { "Library" }, Some(top.line), 1.0);
    let first = if narrow {
        col().w_full().gap(16.0).child(title).child(tools)
    } else {
        row().w_full().gap(20.0).align_end().child(title.grow(1.0)).child(tools.no_shrink().margin(0.0, 0.0, 4.0, 0.0))
    };
    let tabs = row()
        .w_full()
        .gap(12.0)
        .align_center()
        .margin(22.0, 0.0, 24.0, 0.0)
        .child(look_chips(ui, "lib-chip", &TABS, top.tab).grow(1.0).min_w(0.0))
        .child_opt(top.sort.map(|(_, name)| pill(ui, "lib-sort", "list", name)));
    col().w_full().no_shrink().child(first).child(tabs)
}

// a quiet pill with an icon and a word, for things done to a whole list
pub fn pill<'a>(ui: &mut Ui, me: &str, glyph: &'static str, label: &'static str) -> El<'a> {
    let me = id(me);
    let (lit, press) = (hover(ui, me), bounce(ui, me, 1.02, 0.95));
    row()
        .id(me)
        .h(40.0)
        .px(16.0)
        .gap(8.0)
        .no_shrink()
        .radius(20.0)
        .align_center()
        .bg(SURFACE.lerp(*SURFACE_HOVER, lit))
        .scale(press)
        .child(icon(glyph, 14.0, *TEXT_SECONDARY))
        .child(text(label, bold(13.5, *TEXT).lines(1)))
}

fn sync_button<'a>(ui: &mut Ui, sync: &Sync, narrow: bool) -> El<'a> {
    let me = id("lib-sync");
    let (lit, press) = (hover(ui, me), bounce(ui, me, 1.02, 0.95));
    let words = match sync {
        Sync::Off => crate::i18n::tr_str("Sync with YouTube Music").to_string(),
        Sync::Running => crate::i18n::tr_str("Syncing…").to_string(),
        Sync::Rested(line) => line.clone(),
        Sync::Failed(_) => crate::i18n::tr_str("Couldn't sync, try again").to_string(),
    };
    let glyph = if *sync == Sync::Off { "youtube" } else { "update" };
    // the arrows breathe rather than spin, since an icon can't turn in place
    let beat = if *sync == Sync::Running {
        ui.keep_moving();
        0.55 + 0.45 * (ui.time() * TURNS * std::f32::consts::TAU).sin().abs()
    } else {
        1.0
    };
    let tint = if matches!(sync, Sync::Failed(_)) { Color::hex(0xff8a80) } else { *TEXT };
    let button = row().id(me).h(TALL).no_shrink().radius(TALL * 0.5).align_center().bg(SURFACE.lerp(*SURFACE_HOVER, lit)).scale(press);
    let button = if narrow { button.w(TALL).justify_center() } else { button.px(16.0).gap(9.0) };
    button.child(icon(glyph, 16.0, tint.with_alpha(beat))).child_if(!narrow, || text_raw(words, bold(13.5, tint).lines(1)))
}

fn avatar<'a>(ui: &mut Ui, head: &Head) -> El<'a> {
    let me = id("lib-avatar");
    let press = bounce(ui, me, 1.05, 0.93);
    let face = row().id(me).size(TALL, TALL).no_shrink().radius(TALL * 0.5).center().clip().bg(*SURFACE_HOVER).scale(press);
    match head.avatar {
        Some(picture) => face.child(image(picture).size(TALL, TALL)),
        None if head.letter.is_empty() => face.child(icon("profile", 18.0, *TEXT_SECONDARY)),
        None => face.child(text_raw(head.letter.clone(), bold(17.0, *TEXT))),
    }
}

// an empty tab says what it's for and offers the way to fill it
pub fn nothing<'a>(ui: &mut Ui, glyph: &'static str, title: &'static str, line: &'static str, button: Option<(&str, &'static str)>) -> El<'a> {
    let press = button.map(|(me, label)| crate::widgets::look_button(ui, id(me), "primary", None, label).margin(10.0, 0.0, 0.0, 0.0));
    col()
        .w_full()
        .min_h(340.0)
        .center()
        .gap(8.0)
        .child(row().size(72.0, 72.0).radius(36.0).center().bg(*SURFACE).child(icon(glyph, 28.0, *TEXT_SECONDARY)))
        .child(text(title, bold(20.0, *TEXT).tracking(-0.03)).margin(10.0, 0.0, 0.0, 0.0))
        .child(text(line, crate::theme::font(14.0, *TEXT_SECONDARY).align(crate::gfx::Align::Center)).max_w(420.0))
        .child_opt(press)
}
