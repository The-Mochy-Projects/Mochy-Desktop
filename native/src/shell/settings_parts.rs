// the pieces every settings page is built from, a head that says what the page is for, switches that explain themselves, and lists you drag into order

use super::settings::{card_group, page_title, row_divider, toggle_row_note};
use super::settings_prefs::{pref_bool, set_pref, Category};
use crate::gfx::Color;
use crate::theme::{bold, font, SETTINGS_CARD, TEXT, TEXT_SECONDARY};
use crate::ui::{col, icon, id, id_at, row, sub, text, text_raw, El, Id, Ui};
use crate::widgets::{bounce, hover, picked};
use mochy_core::library::AppSettings;
use serde_json::json;

const RANK_H: f32 = 56.0;
const RANK_GAP: f32 = 4.0;

// one switch, what it's called and what flipping it really does
pub(super) struct Line {
    pub id: &'static str,
    pub icon: &'static str,
    pub title: &'static str,
    pub note: &'static str,
}

pub(super) fn line(id: &'static str, icon: &'static str, title: &'static str, note: &'static str) -> Line {
    Line { id, icon, title, note }
}

pub(super) fn head<'a>(cat: Category) -> El<'a> {
    col().w_full().margin(0.0, 0.0, 8.0, 0.0).child(page_title(cat.label()).margin(0.0, 0.0, 4.0, 4.0)).child(about(cat.about()).margin(0.0, 0.0, 8.0, 4.0))
}

// a quiet sentence under a title or a card
pub(super) fn about<'a>(words: &'static str) -> El<'a> {
    text(words, font(13.0, *TEXT_SECONDARY).line_height(1.4)).wrap()
}

// rows on one card, with a thin line between them
pub(super) fn group<'a>(rows: Vec<El<'a>>) -> El<'a> {
    let mut card = card_group();
    for (i, one) in rows.into_iter().enumerate() {
        card = card.child_if(i > 0, row_divider).child(one);
    }
    card
}

pub(super) fn switch<'a>(ui: &mut Ui, line: &Line, on: bool) -> (El<'a>, bool) {
    toggle_row_note(ui, id(line.id), Some(line.icon), line.title, (line.note, *TEXT_SECONDARY), on)
}

// a switch for something kept in the prefs, and whether it was flipped just now
pub(super) fn pref_switch<'a>(settings: &mut AppSettings, ui: &mut Ui, dirty: &mut bool, line: &Line, path: &[&str], default: bool) -> (El<'a>, bool) {
    let on = pref_bool(settings, path, default);
    let (el, flipped) = switch(ui, line, on);
    if flipped {
        set_pref(settings, path, json!(!on));
        *dirty = true;
    }
    (el, flipped)
}

// a switch for one of the settings that has a field of its own
pub(super) fn flag_switch<'a>(value: &mut bool, ui: &mut Ui, dirty: &mut bool, line: &Line) -> El<'a> {
    let (el, flipped) = switch(ui, line, *value);
    if flipped {
        *value = !*value;
        *dirty = true;
    }
    el
}

// two or three views of one page side by side, the lit one slides to where you click
pub(super) fn segments<'a>(ui: &mut Ui, name: &'static str, labels: &[&'static str], on: usize) -> (El<'a>, Option<usize>) {
    let clicked = (0..labels.len()).find(|i| ui.clicked(id_at(name, *i)));
    let strip = row().w_full().p(4.0).gap(4.0).radius(20.0).bg(*SETTINGS_CARD).children(labels.iter().enumerate().map(|(i, label)| {
        let me = id_at(name, i);
        let lit = picked(ui, me, i == on);
        let fill = Color::WHITE.with_alpha((0.05 * hover(ui, me)).max(0.94 * lit));
        row().id(me).grow(1.0).min_w(0.0).h(40.0).center().radius(16.0).bg(fill).child(text(*label, bold(13.5, TEXT.lerp(Color::BLACK, lit)).lines(1)))
    }).collect::<Vec<_>>());
    (strip, clicked)
}

// one thing in a list where the top comes first
pub(super) struct Rank<'k, 'a> {
    pub key: &'k str,
    pub title: String,
    pub note: &'static str,
    // sits at the end, a switch for one that can be left out
    pub end: Option<El<'a>>,
    pub is_off: bool,
}

// the list itself, and where a row was dropped, counted on the pane's own scroll so it can be carried past the edge
pub(super) fn ranks<'a>(ui: &mut Ui, pane: Id, name: &'static str, rows: Vec<Rank<'_, 'a>>) -> (El<'a>, Option<(usize, usize)>) {
    let pitch = RANK_H + RANK_GAP;
    let drag = ui.reorder(pane, rows.len(), pitch, |i| id_at(name, i));
    let mut list = card_group().gap(RANK_GAP);
    for (i, rank) in rows.into_iter().enumerate() {
        let me = id_at(name, i);
        let shift = ui.reorder_shift(&drag, i, sub(id(name), id(rank.key)), pitch);
        let is_held = drag.lifts(i);
        let lit = hover(ui, me);
        let ink = if rank.is_off { 0.45 } else { 1.0 };
        let place = row().size(30.0, 30.0).radius(15.0).center().no_shrink().bg(Color::WHITE.with_alpha(0.09)).child(text_raw((i + 1).to_string(), bold(13.0, TEXT.with_alpha(ink))));
        let words = col().grow(1.0).min_w(0.0).gap(2.0).child(text_raw(rank.title, bold(14.0, TEXT.with_alpha(ink)).lines(1))).child_if(!rank.note.is_empty(), || text(rank.note, font(12.0, *TEXT_SECONDARY).lines(1)));
        let mut one = row()
            .id(me)
            .w_full()
            .h(RANK_H)
            .no_shrink()
            .px(14.0)
            .gap(13.0)
            .align_center()
            .radius(20.0)
            .bg(if is_held { SETTINGS_CARD.lerp(Color::WHITE, 0.1) } else { Color::WHITE.with_alpha(0.05 * lit) })
            .child(place)
            .child(words)
            .child_opt(rank.end)
            .child(icon("list", 15.0, Color::WHITE.with_alpha(0.3 + 0.4 * lit)));
        if is_held {
            one = one.shadow(10.0, 26.0, Color::BLACK.with_alpha(0.45));
        }
        list = list.child(one.offset(0.0, shift));
    }
    (list, drag.dropped.map(|(from, to, _)| (from, to)))
}

// takes one out and puts it back where it was dropped
pub(super) fn moved<T>(mut list: Vec<T>, from: usize, to: usize) -> Vec<T> {
    let one = list.remove(from);
    list.insert(to.min(list.len()), one);
    list
}

// a small choice next to others, the picked one is white
pub(super) fn chip<'a>(ui: &mut Ui, me: Id, label: impl crate::ui::IntoText<'a>, is_on: bool) -> El<'a> {
    let (fill, ink) = if is_on { (Color::WHITE, Color::BLACK) } else { (Color::WHITE.with_alpha(0.09 + 0.07 * hover(ui, me)), *TEXT) };
    row().id(me).px(14.0).py(8.0).radius(999.0).no_shrink().bg(fill).scale(bounce(ui, me, 1.0, 0.96)).child(text(label, bold(12.5, ink).lines(1)))
}
