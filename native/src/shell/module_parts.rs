// the pieces the module manager's pages share, a module's icon and status, the pills under its name and the cards on its page

use super::Shell;
use crate::gfx::Color;
use crate::own_pictures;
use crate::theme::{bold, font, TEXT};
use crate::ui::{col, div, icon, image, row, text, text_raw, El, Id, IntoText, Ui};
use crate::widgets::{bounce, hover, toggle_switch};
use mochy_core::modules::{built_in, sources, Module, Shelf};

const ON: Color = Color::hex(0x30d158);
const OFF: Color = Color::hex(0x5c5c63);
const TROUBLE: Color = Color::hex(0xffb340);
const TILE: Color = Color::hex(0x26262a);
pub(super) const SOFT: Color = Color::rgba(1.0, 1.0, 1.0, 0.62);

// what stands behind a letter when a module has no icon, the phone's own soft colours
const LETTERS: [Color; 10] = [
    Color::hex(0xf28ba8), Color::hex(0xf2a46b), Color::hex(0xf2d46b), Color::hex(0x8fd98b), Color::hex(0x6bd9c4),
    Color::hex(0x6bbaf2), Color::hex(0x8c9ef2), Color::hex(0xb98cf2), Color::hex(0xe08cf2), Color::hex(0xf26b6b),
];

// the colour a module without an icon goes by, always the same one
pub(super) fn own_color(module: &Module) -> Color {
    let sum = module.name.bytes().fold(0usize, |sum, byte| sum * 7 % 9973 + usize::from(byte));
    LETTERS[sum % LETTERS.len()]
}

pub(super) fn logo<'a>(shell: &mut Shell, module: &Module, size: f32, corner: f32) -> El<'a> {
    let scale = shell.settings_ui.window.1;
    let tile = row().size(size, size).radius(size * corner).center().no_shrink();
    let Some(url) = own_pictures::module_icon(module) else {
        if module.is_built_in() && module.is_look() {
            return tile.bg(TILE).child(icon("mochy", size * 0.58, Color::WHITE));
        }
        let letter: String = module.name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        return tile.bg(own_color(module)).child(text_raw(letter, bold(size * 0.44, Color::BLACK.with_alpha(0.72))));
    };
    let picture = shell.images.get(&shell.backend, &url, size, size, scale);
    tile.bg(TILE).clip().child_opt(picture.map(|picture| image(picture).size(size, size)))
}

// how a module is doing in a word or two, and the colour of its dot
pub(super) fn status(shell: &Shell, module: &Module) -> (&'static str, Color) {
    if module.missing().is_some() {
        return ("Needs setting up", TROUBLE);
    }
    match shell.modules.check(&module.id) {
        Some(Some(Err(_))) if module.enabled => ("Not answering", TROUBLE),
        _ if module.enabled => (if module.is_look() { "In use" } else { "On" }, ON),
        _ => ("Off", OFF),
    }
}

pub(super) fn dot<'a>(color: Color, size: f32) -> El<'a> {
    div().size(size, size).radius(size * 0.5).no_shrink().bg(color)
}

fn pill<'a>(label: &'static str) -> El<'a> {
    row().px(9.0).py(3.0).radius(999.0).no_shrink().bg(Color::WHITE.with_alpha(0.1)).child(text(label, bold(11.0, Color::WHITE.with_alpha(0.8)).lines(1)))
}

// where it's from and what it brings, as small pills
pub(super) fn flairs<'a>(module: &Module) -> El<'a> {
    let brings = |resource: &str| module.resources.iter().any(|has| has == resource);
    let all = [
        (module.is_built_in(), "Made by Mochy"),
        (module.is_look(), "Look"),
        (module.plays_songs() || brings("stream"), "Songs"),
        (brings("search") || brings("catalog"), "Search"),
        (brings("lyrics"), "Lyrics"),
        (module.has_metadata(), "Song info"),
        (module.has_shader(), "Shader"),
    ];
    row().gap(6.0).wrap().children(all.into_iter().filter(|(has, _)| *has).map(|(_, label)| pill(label)))
}

// some modules can't be switched off, since there'd be nothing in their place
pub(super) fn always_on(module: &Module) -> bool {
    module.id == built_in::YOUTUBE_MUSIC || (module.id == built_in::DEFAULT_LOOK && module.enabled)
}

// the switch, or a word where there's nothing to switch
pub(super) fn power<'a>(shell: &mut Shell, ui: &mut Ui, me: Id, module: &Module) -> El<'a> {
    if always_on(module) {
        return text(if module.is_look() { "In use" } else { "Always on" }, bold(12.5, SOFT).lines(1)).no_shrink();
    }
    if ui.clicked(me) {
        switch(shell, module);
    }
    div().id(me).no_shrink().child(toggle_switch(ui, me, module.enabled))
}

pub(super) fn switch(shell: &mut Shell, module: &Module) {
    if let Some(needs) = module.missing().filter(|_| !module.enabled) {
        shell.toast(crate::i18n::tr(needs.into()).into_owned());
        return;
    }
    shell.backend.module_save(Module { enabled: !module.enabled, ..module.clone() });
}

// a card on a module's page, a lighter wash over whatever colour the page took
pub(super) fn card<'a>() -> El<'a> {
    col().w_full().radius(22.0).pad(16.0, 18.0, 16.0, 18.0).bg(Color::WHITE.with_alpha(0.07))
}

pub(super) fn heading<'a>(label: &'static str) -> El<'a> {
    text(label, bold(20.0, *TEXT).tracking(-0.02)).margin(20.0, 0.0, 10.0, 2.0)
}

pub(super) fn note<'a>(line: impl IntoText<'a>) -> El<'a> {
    text(line, font(12.5, SOFT).line_height(1.42))
}

// a round ended button, white when it's the one thing to do next
pub(super) fn button<'a>(ui: &mut Ui, me: Id, glyph: Option<&'static str>, label: &'static str, filled: bool) -> El<'a> {
    let lit = hover(ui, me);
    let ink = if filled { Color::BLACK } else { Color::WHITE };
    row()
        .id(me)
        .h(38.0)
        .px(16.0)
        .gap(8.0)
        .radius(19.0)
        .center()
        .no_shrink()
        .bg(if filled { Color::WHITE.with_alpha(0.92 + 0.08 * lit) } else { Color::WHITE.with_alpha(0.1 + 0.07 * lit) })
        .scale(bounce(ui, me, 1.0, 0.96))
        .child_opt(glyph.map(|name| icon(name, 14.0, ink)))
        .child(text(label, bold(13.5, ink).lines(1)))
}

// the round arrow on top of every page under the first one
pub(super) fn back<'a>(ui: &mut Ui, me: Id) -> El<'a> {
    let lit = hover(ui, me);
    row()
        .id(me)
        .size(36.0, 36.0)
        .radius(18.0)
        .center()
        .no_shrink()
        .self_start()
        .bg(Color::WHITE.with_alpha(0.1 + 0.08 * lit))
        .scale(bounce(ui, me, 1.0, 0.92))
        .child(icon("arrowLeft", 16.0, *TEXT))
}

pub(super) fn title<'a>(label: impl IntoText<'a>) -> El<'a> {
    text(label, bold(32.0, *TEXT).tracking(-0.03).lines(1))
}

pub(super) fn shelf_name(shelf: Shelf) -> &'static str {
    match shelf {
        Shelf::Sources => "Sources",
        Shelf::Looks => "Looks",
    }
}

// only the sources mochy talks to itself know how to answer a check
pub(super) fn can_check(module: &Module) -> bool {
    sources::is_native(&module.id)
}
