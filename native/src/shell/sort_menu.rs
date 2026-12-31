// the menu under a sort button, what to go by and which way round

use super::sheet::{GAP, PAD, ROW_H};
use super::{library_desk, Shell};
use crate::pages::sorting::{Place, Sorting};
use crate::theme::{bold, font, MENU_LIT, MENU_TILE, TEXT};
use crate::ui::{col, icon, id, id_at, row, text, El, Id, Ui};
use crate::widgets::hover;

pub(super) const WIDTH: f32 = 236.0;

pub(super) fn clicks(shell: &mut Shell, ui: &Ui, place: Place) {
    let now = library_desk::sorting(shell, place);
    if let Some(by) = place.choices().iter().enumerate().find(|(i, _)| ui.clicked(id_at("sort-by", *i))).map(|(_, by)| *by) {
        library_desk::sort_by(shell, place, Sorting { by, flipped: if by == now.by { now.flipped } else { false } });
        shell.sheet.close();
    } else if ui.clicked(id("sort-flip")) {
        library_desk::sort_by(shell, place, Sorting { flipped: !now.flipped, ..now });
    }
}

pub(super) fn build<'a>(shell: &Shell, ui: &mut Ui, place: Place) -> (Vec<El<'a>>, f32) {
    let now = library_desk::sorting(shell, place);
    let choices = place.choices();
    let mut list = col().w_full().radius(16.0).bg(*MENU_TILE).clip();
    for (i, by) in choices.iter().enumerate() {
        list = list.child(line(ui, id_at("sort-by", i), place.label(*by), *by == now.by));
    }
    let flip = col().w_full().radius(16.0).bg(*MENU_TILE).clip().child(line(ui, id("sort-flip"), "Turn it around", now.flipped));
    (vec![list, flip], PAD * 2.0 + GAP + (choices.len() + 1) as f32 * ROW_H)
}

fn line<'a>(ui: &mut Ui, me: Id, label: &'static str, on: bool) -> El<'a> {
    let lit = hover(ui, me);
    let style = if on { bold(13.5, *TEXT) } else { font(13.5, *TEXT) };
    row()
        .id(me)
        .h(ROW_H)
        .px(14.0)
        .gap(12.0)
        .align_center()
        .bg(MENU_LIT.with_alpha(lit))
        .child(text(label, style.lines(1)).grow(1.0).min_w(0.0))
        .child_if(on, || icon("check", 14.0, *TEXT))
}
