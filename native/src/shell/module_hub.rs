// the module manager's first page, the store's card, a tile for each shelf and the box that adds a module

use super::module_parts::{button, card, note, shelf_name, title};
use super::settings_modules::Page;
use super::Shell;
use crate::gfx::Color;
use crate::own_pictures::BOX;
use crate::theme::{bold, font, SETTINGS_CARD, TEXT};
use crate::ui::{col, div, icon, id, id_at, image, row, text, El, Ui};
use crate::widgets::{bounce, hover, text_field, TextFieldOpts};
use mochy_core::modules::Shelf;

const GUIDE: &str = "https://realidkroo.github.io/Mochy-Music/wiki/#modules-types";
const FAINT: Color = Color::hex(0x8a8a8e);
const GOLD: Color = Color::hex(0xf2d14b);
const PICTURE: f32 = 66.0;

pub(super) fn render<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let tiles = [(Shelf::Sources, "plug", Color::WHITE), (Shelf::Looks, "sparkles", GOLD)];
    let tiles = row().w_full().gap(12.0).children(tiles.map(|(shelf, glyph, ink)| tile(shell, ui, shelf, glyph, ink)));
    col()
        .w_full()
        .gap(12.0)
        .child(title("Module Manager").margin(0.0, 0.0, 6.0, 2.0))
        .child(store_card(shell, ui))
        .child(tiles)
        .child(adder(shell, ui))
}

fn store_card<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let me = id("mod-store");
    if ui.clicked(me) {
        shell.modules.go(Page::Store);
    }
    let lit = hover(ui, me);
    let scale = shell.settings_ui.window.1;
    let picture = shell.images.get(&shell.backend, BOX, PICTURE, PICTURE, scale);
    row()
        .id(me)
        .w_full()
        .min_h(90.0)
        .px(18.0)
        .py(10.0)
        .gap(16.0)
        .radius(24.0)
        .align_center()
        .bg(SETTINGS_CARD.lerp(Color::WHITE, 0.05 * lit))
        .scale(bounce(ui, me, 1.0, 0.985))
        .child(div().size(PICTURE, PICTURE).no_shrink().child_opt(picture.map(|picture| image(picture).size(PICTURE, PICTURE))))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text("Module store", bold(21.0, *TEXT).tracking(-0.02).lines(1)))
                .child(text("Sources and looks other people made", font(13.0, FAINT).lines(1))),
        )
        .child(icon("chevron", 14.0, FAINT))
}

fn tile<'a>(shell: &mut Shell, ui: &mut Ui, shelf: Shelf, glyph: &'static str, ink: Color) -> El<'a> {
    let me = id_at("mod-shelf", shelf as usize);
    if ui.clicked(me) {
        shell.modules.go(Page::Shelf(shelf));
    }
    let lit = hover(ui, me);
    let count = shell.modules.list.iter().filter(|module| module.shelf() == shelf).count();
    row()
        .id(me)
        .grow(1.0)
        .min_w(0.0)
        .w_pct(0.5)
        .min_h(82.0)
        .px(18.0)
        .py(14.0)
        .gap(14.0)
        .radius(22.0)
        .align_center()
        .bg(SETTINGS_CARD.lerp(Color::WHITE, 0.05 * lit))
        .scale(bounce(ui, me, 1.0, 0.98))
        .child(icon(glyph, 28.0, ink))
        .child(
            col()
                .min_w(0.0)
                .gap(2.0)
                .child(text(shelf_name(shelf), bold(16.0, *TEXT).lines(1)))
                .child(text(crate::i18n::tr(format!("{count} modules").into()), font(12.0, FAINT).lines(1))),
        )
}

// a link or a file, both go through the same checks before anything lands on a shelf
pub(super) fn adder<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let (add, pick, guide) = (id("mod-add"), id("mod-file"), id("mod-guide"));
    let options = TextFieldOpts { placeholder: "Paste a module link", max_len: 300, icon: Some("link"), height: 38.0, radius: 19.0, ..TextFieldOpts::default() };
    let (field, _, entered) = text_field(ui, id("mod-link"), &mut shell.modules.link, options);
    let busy = shell.modules.adding;
    let ready = !shell.modules.link.trim().is_empty() && !busy;
    if ready && (ui.clicked(add) || entered) {
        shell.modules.adding = true;
        let link = std::mem::take(&mut shell.modules.link);
        shell.backend.module_add(link.trim().to_string());
    }
    if ui.clicked(pick) && !busy {
        shell.modules.adding = true;
        shell.backend.module_pick_file();
    }
    if ui.clicked(guide) {
        crate::system::open_outside(GUIDE);
    }
    let lit = hover(ui, guide);
    card()
        .bg(*SETTINGS_CARD)
        .gap(12.0)
        .child(text("Add modules", bold(16.0, *TEXT)))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .align_center()
                .child(div().grow(1.0).min_w(0.0).child(field))
                .child_if(ready || busy, || button(ui, add, None, if busy { "Adding..." } else { "Add" }, true))
                .child_if(!crate::system::MOBILE, || button(ui, pick, Some("folder"), "Choose a file", false)),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .align_center()
                .justify_between()
                .child(div().min_w(0.0).child(note("Links, .mochypck packs and .zip files all work.")))
                .child_if(!crate::system::MOBILE, || row().id(guide).no_shrink().child(text("Make your own", font(12.5, FAINT.lerp(Color::WHITE, lit)).lines(1)))),
        )
}
