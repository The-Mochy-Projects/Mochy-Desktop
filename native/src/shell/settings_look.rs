// how the whole app looks and moves, the look that's on, covers, blur, motion and how hard the gpu works for it

use super::settings::{card_group, light_badge, row_divider, section_title, slider_row, toggle_row_note};
use super::settings_modules::Page;
use super::settings_parts::{chip, flag_switch, group, head, line, pref_switch};
use super::settings_prefs::{blur_quality, pref_f32, set_pref, Category};
use super::Shell;
use crate::gfx::{BlurQuality, Color};
use crate::theme::{bold, font, SETTINGS_CARD, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, id_at, row, text, text_raw, El, Ui};
use crate::widgets::hover;
use mochy_core::modules::Shelf;
use serde_json::json;

pub(super) fn render<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let look = look_card(shell, ui);
    let covers = covers(shell, ui, dirty);
    let s = &mut shell.settings;
    let hero = line("ap-hero", "home", "Turn the Home covers by themselves", "The big cover on Home moves on every few seconds.");
    let backdrop = line("ap-amb", "sparkles", "Colours behind pages", "The playing song's colours drift softly in the background.");
    let bars = line("ap-bars", "list", "Show scroll bars", "A thin bar down the side of pages that scroll.");
    let hero = flag_switch(&mut s.hero_auto_turn, ui, dirty, &hero);
    let backdrop = flag_switch(&mut s.animated_backgrounds, ui, dirty, &backdrop);
    let (bars, _) = pref_switch(s, ui, dirty, &bars, &["appearance", "scrollBars"], false);

    let blur = line("ap-blur", "expand", "Blur", "Frosted glass under the player bar and menus.");
    let soft = line("ap-eb", "lyrics", "Soft edges", "Lyrics and lists melt away at the edges instead of being cut.");
    let motion = line("ap-anim", "play", "Animations", "Pages slide, covers fly and buttons bounce.");
    let (blur, _) = pref_switch(s, ui, dirty, &blur, &["appearance", "blur"], true);
    let (soft, _) = pref_switch(s, ui, dirty, &soft, &["appearance", "elementBlur"], true);
    let (motion, _) = pref_switch(s, ui, dirty, &motion, &["appearance", "animations"], true);
    let quality = blur_quality_row(shell, ui, dirty);
    col()
        .w_full()
        .child(head(Category::Appearance))
        .child(look)
        .child(section_title("Covers"))
        .child(covers)
        .child(section_title("Pages"))
        .child(group(vec![hero, backdrop, bars]))
        .child(section_title("Blur & motion"))
        .child(group(vec![motion, blur, quality, soft]))
        .child_opt((!crate::system::MOBILE).then(|| graphics(shell, ui, dirty)))
}

// the look that's on right now, and the way to the others
fn look_card<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let me = id("ap-looks");
    if ui.clicked(me) {
        shell.settings_ui.category = Category::Modules;
        shell.modules.go(Page::Shelf(Shelf::Looks));
    }
    shell.modules.ask_once(&shell.backend);
    let on = shell.modules.list.iter().find(|module| module.is_look() && module.enabled).cloned();
    let name = on.as_ref().map_or_else(|| "Mochy".to_string(), |module| module.name.clone());
    let logo = on.map(|module| super::module_parts::logo(shell, &module, 46.0, 0.26));
    row()
        .id(me)
        .w_full()
        .pad(16.0, 20.0, 16.0, 18.0)
        .gap(16.0)
        .align_center()
        .radius(26.0)
        .bg(SETTINGS_CARD.lerp(Color::WHITE, 0.04 * hover(ui, me)))
        .child_opt(logo)
        .child(col().grow(1.0).min_w(0.0).gap(3.0).child(text_raw(name, bold(16.0, *TEXT).lines(1))).child(text("The look all of Mochy wears. Click to try another.", font(12.5, *TEXT_SECONDARY).lines(1))))
        .child(icon("chevron", 15.0, *TEXT_SECONDARY))
}

// how round covers are, with three of them to see it on
fn covers<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let round = pref_f32(&shell.settings, &["appearance", "coverRadius"], 14.0).clamp(0.0, 24.0);
    let (slider, changed) = slider_row(ui, id("ap-rad"), "Cover rounding", format!("{} px", round.round() as i32), round, 0.0, 24.0, 2.0);
    if let Some(v) = changed {
        set_pref(&mut shell.settings, &["appearance", "coverRadius"], json!(v));
        *dirty = true;
    }
    let scale = shell.settings_ui.window.1;
    let covers: Vec<String> = shell.library.snapshot().map(|snapshot| snapshot.liked_songs.iter().take(3).map(|song| song.thumbnail.clone()).collect()).unwrap_or_default();
    let shown = row().w_full().gap(12.0).px(14.0).pad(14.0, 14.0, 4.0, 14.0).children((0..3).map(|i| {
        let picture = covers.get(i).and_then(|url| shell.images.get(&shell.backend, url, 84.0, 84.0, scale));
        let tile = div().size(84.0, 84.0).no_shrink().radius(round).clip().bg(Color::WHITE.with_alpha(0.08));
        tile.child_opt(picture.map(|picture| crate::ui::image(picture).size(84.0, 84.0)))
    }).collect::<Vec<_>>());
    card_group().child_if(!covers.is_empty(), || shown).child(slider)
}

// three pills for how sharp blurs are, with a line under saying what the picked one costs
fn blur_quality_row<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let opts = [(BlurQuality::UltraLow, "ultraLow", "Ultra low"), (BlurQuality::Low, "low", "Low"), (BlurQuality::High, "high", "High")];
    let current = blur_quality(&shell.settings);
    let mut pills = row().gap(6.0);
    for (idx, (quality, value, label)) in opts.into_iter().enumerate() {
        let me = id_at("ap-bq", idx);
        if ui.clicked(me) && quality != current {
            set_pref(&mut shell.settings, &["appearance", "blurQuality"], json!(value));
            *dirty = true;
        }
        pills = pills.child(chip(ui, me, label, quality == current));
    }
    let note = match current {
        BlurQuality::UltraLow => "Lightest, for older computers",
        BlurQuality::Low => "Balanced look and speed",
        BlurQuality::High => "Smoothest, uses more of the GPU",
    };
    let copy = col().grow(1.0).min_w(0.0).gap(3.0).child(text("Blur quality", bold(14.0, *TEXT))).child(text(note, font(12.5, *TEXT_SECONDARY)));
    row().w_full().min_h(52.0).px(14.0).py(10.0).gap(13.0).child(light_badge("sparkles")).child(copy).child(pills)
}

fn graphics<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let efficient = super::settings_prefs::efficient_rendering(&shell.settings);
    let (toggle, clicked) = toggle_row_note(ui, id("bh-efficient"), Some("sparkles"), "Reduce GPU usage",
        ("Lighter blurs and calmer motion. Scrolling stays just as smooth.", *TEXT_SECONDARY), efficient);
    if clicked {
        set_pref(&mut shell.settings, &["behavior", "efficientRendering"], json!(!efficient));
        *dirty = true;
    }
    let mut choices = row().w_full().wrap().gap(6.0);
    let mut choice = None;
    for (i, (key, name)) in shell.graphics.choices.iter().enumerate() {
        let me = id_at("gpu-choice", i);
        if ui.clicked(me) && *key != shell.graphics.selected {
            choice = Some(key.clone());
        }
        let label = if key.is_empty() { crate::i18n::tr_str("Automatic").to_owned() } else { name.clone() };
        choices = choices.child(chip(ui, me, label, *key == shell.graphics.selected));
    }
    if let Some(key) = choice {
        if let Err(e) = shell.graphics.select(key) {
            shell.toast(format!("Could not save GPU choice ({e})."));
        }
    }
    let selector = col().w_full().p(14.0).gap(8.0)
        .child(text(format!("GPU · {}", shell.graphics.active), bold(14.0, *TEXT)).wrap())
        .child(choices)
        .child(text(shell.graphics.note(), font(12.5, *TEXT_SECONDARY)).wrap());
    col().w_full().child(section_title("Performance")).child(card_group().child(toggle).child(row_divider()).child(selector))
}
