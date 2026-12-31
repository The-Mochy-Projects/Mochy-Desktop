// the lyrics picker, every source with the line it opens with and how closely it follows the song, and a way to move the words when they're early or late

use super::sheet::{panel, place, scrim, GAP};
use super::{LyricsState, Shell};
use crate::backend::{LyricsOffer, LyricsPick};
use crate::gfx::{Color, Scene, TextSystem};
use crate::theme::{bold, font, MENU_LIT, MENU_TILE, TEXT, TEXT_SECONDARY, TEXT_TERTIARY};
use crate::ui::{col, icon, id, id_at, row, sub, text, text_raw, El, Id, Ui};
use crate::widgets::{bounce, hover, picked};
use mochy_core::lyrics::models::LyricsProvider;

const WIDTH: f32 = 368.0;
const PAD: f32 = 12.0;
const HEAD_H: f32 = 46.0;
const ROW_H: f32 = 58.0;
// the line that names the sources with nothing for the song
const REST_H: f32 = 44.0;
const TIMING_H: f32 = 104.0;
const FOOT_H: f32 = 44.0;

// one step of the timing buttons, and how soon and how fast a held one keeps going
const STEP_MS: i32 = 100;
const HOLD_AFTER: f32 = 0.38;
const HOLD_EVERY: f32 = 0.07;

// opens beside the button it came from and asks every source what it has for this song, once per song
pub(super) fn open(shell: &mut Shell, anchor: Id) {
    let Some(song) = shell.current.clone() else {
        shell.toast("Play a song to pick where its lyrics come from.".into());
        return;
    };
    shell.lyrics_menu = Some(anchor);
    if shell.lyrics_found.as_ref().is_none_or(|(id, _)| *id != song.id) {
        shell.lyrics_found = Some((song.id.clone(), Vec::new()));
        shell.lyrics_scanning = true;
        shell.backend.lyrics_scan(song);
    }
}

pub(super) fn clicks(shell: &mut Shell, ui: &Ui) {
    for me in ["fp-lyrics-src", "pane-lyrics-src"] {
        if ui.clicked(id(me)) {
            if shell.lyrics_menu.is_some() {
                shell.lyrics_menu = None;
            } else {
                open(shell, id(me));
            }
        }
    }
    if shell.lyrics_menu.is_none() {
        return;
    }
    if ui.clicked(id("lm-scrim")) {
        shell.lyrics_menu = None;
        return;
    }
    if ui.clicked(id("lm-translate")) {
        let anchor = shell.lyrics_menu.take().unwrap_or(id("fp-lyrics-src"));
        super::sheet::open_translation(shell, anchor);
        return;
    }
    if ui.clicked(id("lm-order")) {
        shell.lyrics_menu = None;
        shell.open_settings(Some("nowplaying"), None);
        return;
    }
    if ui.clicked(id("lm-reset")) {
        shell.nudge_lyrics(None);
        shell.save_lyrics_offset();
        return;
    }
    // picking leaves the menu open, so one source can be held against another while the song plays
    if ui.clicked(id("lm-auto")) {
        pick(shell, None);
        return;
    }
    let order = shell.settings.ordered_enabled_providers();
    if let Some(provider) = order.iter().enumerate().find(|(i, _)| ui.clicked(id_at("lm-src", *i))).map(|(_, p)| *p) {
        pick(shell, Some(provider));
    }
}

fn pick(shell: &mut Shell, provider: Option<LyricsProvider>) {
    let Some(song) = shell.current.clone() else { return };
    shell.translated_lyrics = None;
    shell.lyrics = LyricsState::Finding;
    shell.lyrics_source = provider;
    shell.backend.lyrics(song, provider.map_or(LyricsPick::Auto, LyricsPick::Provider));
}

pub(super) fn draw(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, w: f32, h: f32) {
    let open = ui.flag(id("lyrics-menu"), shell.lyrics_menu.is_some(), if shell.lyrics_menu.is_some() { 0.32 } else { 0.22 });
    if open < 0.001 {
        return;
    }
    if let Some(anchor) = shell.lyrics_menu {
        shell.lyrics_menu_shown = anchor;
    }
    scrim(ui, scene, text_system, id("lm-scrim"), open, w, h);

    let offers = offers(shell);
    let rest = if shell.lyrics_scanning { Vec::new() } else { missing(shell, &offers) };
    let rows = if shell.lyrics_scanning { shell.settings.ordered_enabled_providers().len() } else { offers.len() };
    let rest_h = if rest.is_empty() { 0.0 } else { REST_H };
    // the list gives up height first, since everything else has to stay in reach
    let fixed = PAD * 2.0 + HEAD_H + ROW_H + TIMING_H + FOOT_H + GAP * 4.0;
    let list_h = (rows as f32 * ROW_H + rest_h).min((h - 32.0 - fixed).max(ROW_H * 2.0)).min(ROW_H * 5.0);
    let height = fixed + list_h;
    let (rect, rise) = place(ui, shell.lyrics_menu_shown, None, w, h, WIDTH, height);

    let list = sources(shell, ui, &offers, &rest, list_h);
    let panel = panel(id("lm-panel"), open, rise, WIDTH, height, PAD)
        .child(head(shell, &offers))
        .child(automatic(shell, ui))
        .child(list)
        .child(timing(shell, ui))
        .child(row().w_full().gap(GAP).child(foot(ui, id("lm-translate"), "youtube", "Translate")).child(foot(ui, id("lm-order"), "list", "Source order")));
    ui.render(scene, text_system, panel, rect);
}

// what each source has for the song that's playing, the ones that follow it closest first
fn offers(shell: &Shell) -> Vec<LyricsOffer> {
    let song = shell.current.as_ref().map(|s| s.id.as_str());
    let mut offers = shell.lyrics_found.as_ref().filter(|(id, _)| Some(id.as_str()) == song).map(|(_, found)| found.clone()).unwrap_or_default();
    // the ones that tie keep the order from settings
    let order = shell.settings.ordered_enabled_providers();
    offers.sort_by_key(|offer| (std::cmp::Reverse(offer.sync), order.iter().position(|p| *p == offer.provider)));
    offers
}

fn missing(shell: &Shell, offers: &[LyricsOffer]) -> Vec<&'static str> {
    shell.settings.ordered_enabled_providers().iter().filter(|p| offers.iter().all(|offer| offer.provider != **p)).map(LyricsProvider::display_name).collect()
}

// what's on screen right now and how closely it follows the song
fn head<'a>(shell: &Shell, offers: &[LyricsOffer]) -> El<'a> {
    let line = match &shell.lyrics {
        LyricsState::Found(l) => format!("{} · {}", l.provider_name, crate::i18n::tr_str(sync_words(l.sync_raw))),
        LyricsState::Finding => crate::i18n::tr_str("Looking...").into(),
        _ if shell.lyrics_scanning || !offers.is_empty() => crate::i18n::tr_str("Pick a source").into(),
        _ => crate::i18n::tr_str("Nobody has the words to this one yet").into(),
    };
    col().h(HEAD_H).no_shrink().px(8.0).gap(3.0).justify_center().child(text("Lyrics", bold(17.0, *TEXT).lines(1))).child(text_raw(line, font(12.5, *TEXT_SECONDARY).lines(1)))
}

fn sync_words(sync: i32) -> &'static str {
    match sync {
        3 => "Word by word",
        2 => "Line by line",
        _ => "Just the words",
    }
}

fn automatic<'a>(shell: &Shell, ui: &mut Ui) -> El<'a> {
    let on = picked(ui, id("lm-auto"), shell.lyrics_source.is_none());
    let (ink, soft) = inks(on);
    source_row(ui, id("lm-auto"), on)
        .radius(16.0)
        .bg(tile(ui, id("lm-auto"), on))
        .child(icon("sparkles", 17.0, ink))
        .child(col().grow(1.0).w(0.0).min_w(0.0).gap(3.0).child(text("Automatic", bold(14.0, ink).lines(1))).child(text("Whichever follows the song best", font(12.0, soft).lines(1))))
        .child_if(on > 0.5, || icon("check", 15.0, ink))
}

fn sources<'a>(shell: &Shell, ui: &mut Ui, offers: &[LyricsOffer], rest: &[&'static str], height: f32) -> El<'a> {
    let order = shell.settings.ordered_enabled_providers();
    let mut list = col().scroll_y(id("lm-list")).h(height).no_shrink().radius(16.0).bg(*MENU_TILE).clip();
    if shell.lyrics_scanning {
        for (i, provider) in order.iter().enumerate() {
            // the names wait in place and breathe one after another, so nothing jumps when the answers come in
            let glow = 0.35 + 0.25 * (ui.time() * 3.2 - i as f32 * 0.5).sin();
            list = list.child(row().h(ROW_H).no_shrink().px(14.0).align_center().opacity(glow).child(text(provider.display_name(), bold(14.0, *TEXT).lines(1))));
        }
        ui.keep_moving();
        return list;
    }
    let playing = match &shell.lyrics {
        LyricsState::Found(l) => Some(l.provider),
        _ => None,
    };
    for offer in offers {
        let Some(i) = order.iter().position(|p| *p == offer.provider) else { continue };
        let me = id_at("lm-src", i);
        let on = picked(ui, me, shell.lyrics_source == Some(offer.provider));
        let (ink, soft) = inks(on);
        let names = col()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .gap(3.0)
            .child(
                row()
                    .gap(7.0)
                    .align_center()
                    .child(text(offer.provider.display_name(), bold(14.0, ink).lines(1)))
                    .child_if(playing == Some(offer.provider), || icon("graphicEq", 13.0, ink)),
            )
            .child(text_raw(offer.first_line.clone(), font(12.0, soft).lines(1)));
        list = list.child(source_row(ui, me, on).bg(tile(ui, me, on)).child(names).child(badge(offer.sync, ink)));
    }
    if rest.is_empty() {
        return list;
    }
    let nothing = format!("{} {}", crate::i18n::tr_str("Nothing from"), rest.join(", "));
    list.child(row().h(REST_H).no_shrink().px(14.0).align_center().child(text_raw(nothing, font(12.0, *TEXT_TERTIARY).lines(2)).grow(1.0).min_w(0.0)))
}

fn source_row<'a>(ui: &mut Ui, me: Id, on: f32) -> El<'a> {
    let press = bounce(ui, me, 1.0, 0.98 + 0.02 * on);
    row().id(me).h(ROW_H).no_shrink().px(14.0).gap(12.0).align_center().scale(press)
}

// the picked one turns white with dark words, like the tabs do
fn tile(ui: &mut Ui, me: Id, on: f32) -> Color {
    let lit = hover(ui, me);
    MENU_TILE.lerp(*MENU_LIT, lit).lerp(Color::WHITE.with_alpha(0.94), on)
}

fn inks(on: f32) -> (Color, Color) {
    (TEXT.lerp(Color::BLACK, on), TEXT_SECONDARY.lerp(Color::BLACK.with_alpha(0.62), on))
}

fn badge<'a>(sync: i32, ink: Color) -> El<'a> {
    let (name, strength) = match sync {
        3 => ("Word", 0.18),
        2 => ("Line", 0.1),
        _ => ("Plain", 0.05),
    };
    row().no_shrink().px(9.0).py(4.0).radius(999.0).bg(ink.with_alpha(strength)).child(text(name, bold(11.0, ink.with_alpha(0.86)).lines(1)))
}

// how far the words were moved for this song, with a button for each way that keeps going while it's held
fn timing<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    for (me, step) in [("lm-later", -STEP_MS), ("lm-sooner", STEP_MS)] {
        let (steps, is_done) = held(ui, id(me));
        if steps {
            shell.nudge_lyrics(Some(step));
        }
        if is_done {
            shell.save_lyrics_offset();
        }
    }
    let moved = shell.song_lyrics_offset_ms();
    let reset = id("lm-reset");
    let lit = hover(ui, reset);
    let line = row()
        .w_full()
        .h(28.0)
        .gap(10.0)
        .align_center()
        .child(text("Timing", bold(13.5, *TEXT).lines(1)))
        .child(text_raw(moved_words(moved), font(12.5, *TEXT_SECONDARY).lines(1)).grow(1.0).min_w(0.0))
        .child_if(moved != 0, || row().id(reset).no_shrink().px(11.0).py(5.0).radius(999.0).bg(Color::WHITE.with_alpha(0.1 + 0.1 * lit)).child(text("Reset", bold(11.5, *TEXT))));
    let buttons = row().w_full().gap(GAP).child(timing_button(ui, id("lm-later"), "Show later")).child(timing_button(ui, id("lm-sooner"), "Show sooner"));
    col().h(TIMING_H).no_shrink().pad(10.0, 12.0, 12.0, 14.0).gap(12.0).radius(16.0).bg(*MENU_TILE).child(line).child(buttons)
}

fn timing_button<'a>(ui: &mut Ui, me: Id, name: &'static str) -> El<'a> {
    let (lit, press) = (hover(ui, me), bounce(ui, me, 1.0, 0.95));
    row().id(me).grow(1.0).h(38.0).radius(999.0).center().bg(Color::WHITE.with_alpha(0.08 + 0.09 * lit)).scale(press).child(text(name, bold(13.0, *TEXT).lines(1)))
}

fn moved_words(ms: i32) -> String {
    if ms == 0 {
        return crate::i18n::tr_str("In time with the song").into();
    }
    let way = crate::i18n::tr_str(if ms > 0 { "sooner" } else { "later" });
    format!("{:.1} s {way}", ms.abs() as f32 / 1000.0)
}

#[derive(Default)]
struct Hold {
    // when the next step is due, none while the button is up
    next: Option<f32>,
}

// whether a held button takes a step this frame, and whether it was just let go
fn held(ui: &mut Ui, me: Id) -> (bool, bool) {
    let (now, is_down, was_clicked) = (ui.time(), ui.pressed(me), ui.clicked(me));
    let next = ui.memory::<Hold>(sub(me, 0x401)).next;
    let (due, steps, is_done) = hold_step(next, now, is_down, was_clicked);
    ui.memory::<Hold>(sub(me, 0x401)).next = due;
    if is_down {
        ui.keep_moving();
    }
    (steps, is_done)
}

fn hold_step(next: Option<f32>, now: f32, is_down: bool, was_clicked: bool) -> (Option<f32>, bool, bool) {
    match (is_down, next) {
        (true, None) => (Some(now + HOLD_AFTER), true, false),
        (true, Some(at)) if now >= at => (Some(now + HOLD_EVERY), true, false),
        (true, waiting) => (waiting, false, false),
        (false, Some(_)) => (None, false, true),
        // a press and its release can land in the same frame, and that still counts as one step
        (false, None) => (None, was_clicked, was_clicked),
    }
}

fn foot<'a>(ui: &mut Ui, me: Id, glyph: &'static str, name: &'static str) -> El<'a> {
    let (lit, press) = (hover(ui, me), bounce(ui, me, 1.0, 0.96));
    row()
        .id(me)
        .grow(1.0)
        .w(0.0)
        .h(FOOT_H)
        .gap(9.0)
        .center()
        .radius(16.0)
        .bg(MENU_TILE.lerp(*MENU_LIT, lit))
        .scale(press)
        .child(icon(glyph, 14.0, Color::WHITE.with_alpha(0.85)))
        .child(text(name, bold(13.0, *TEXT).lines(1)))
}

// the small source chip shown over the lyrics, with the source's name
pub(super) fn chip<'a>(ui: &mut Ui, me: Id, label: String) -> El<'a> {
    let lit = hover(ui, me);
    let press = bounce(ui, me, 1.03, 0.95);
    row()
        .id(me)
        .gap(6.0)
        .px(10.0)
        .py(5.0)
        .radius(999.0)
        .align_center()
        .bg(Color::WHITE.with_alpha(0.08 + 0.08 * lit))
        .scale(press)
        .child(text(label, bold(12.0, Color::WHITE.with_alpha(0.8 + 0.2 * lit)).lines(1)).max_w(140.0))
        .child(icon("chevron", 10.0, Color::WHITE.with_alpha(0.6)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_button_steps_once_then_keeps_going() {
        let (next, steps, _) = hold_step(None, 1.0, true, false);
        assert!(steps);
        assert_eq!(hold_step(next, 1.1, true, false), (next, false, false));
        assert!(hold_step(next, 1.0 + HOLD_AFTER, true, false).1);
        // letting go saves without taking another step
        assert_eq!(hold_step(next, 1.2, false, true), (None, false, true));
        assert_eq!(hold_step(None, 1.2, false, true), (None, true, true));
        assert_eq!(hold_step(None, 1.2, false, false), (None, false, false));
    }
}
