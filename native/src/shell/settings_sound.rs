// how songs sound and what happens between them, the equalizer, even loudness and the way one song meets the next

use super::settings::{back_button, card_group, choice_card, page_title, row_divider, section_title, slider_row, toggle_row_note};
use super::settings_parts::{chip, flag_switch, group, head, line, pref_switch, switch};
use super::settings_prefs::{build_eq_settings, eq_gains, pref_bool, pref_f32, pref_str, set_eq_gains, set_pref, Category, EQ_FREQS, EQ_LABELS, EQ_PRESETS};
use super::{settings::action_pill, transition_picture, Shell};
use crate::audio::eq::curve_db;
use crate::gfx::{Color, Rect};
use crate::theme::{bold, font, SETTINGS_CARD, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, id_at, paint, row, text, El, Painter, Ui};
use crate::widgets::{hover, slider};
use serde_json::json;

const LIVE: Color = Color::hex(0x4ade80);

pub(super) fn render<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    if ui.clicked(id("alab-back")) {
        shell.settings_ui.audio_lab_sub = None;
    }
    if ui.clicked(id("alab-open-eq")) {
        shell.settings_ui.audio_lab_sub = Some("eq");
    }
    if shell.settings_ui.audio_lab_sub == Some("eq") {
        return equalizer(shell, ui, dirty);
    }
    let even = line("pb-norm", "volume", "Even out songs", "Quiet songs and loud ones play at about the same volume.");
    let silence = line("pb-sil", "next", "Skip silence", "Jumps over the quiet at the start and end of songs.");
    let even = flag_switch(&mut shell.settings.normalize_volume, ui, dirty, &even);
    let (silence, _) = pref_switch(&mut shell.settings, ui, dirty, &silence, &["playback", "skipSilence"], false);
    let card = eq_card(shell, ui);
    let between = transition_section(shell, ui, dirty);
    col()
        .w_full()
        .child(head(Category::AudioLab))
        .child(card)
        .child(section_title("Between songs"))
        .child(between.id(id("sd-between")))
        .child(section_title("Loudness"))
        .child(group(vec![even, silence]))
}

// the equalizer with its own curve, wide enough to see what it does before opening it
fn eq_card<'a>(shell: &Shell, ui: &mut Ui) -> El<'a> {
    let me = id("alab-open-eq");
    let eq = build_eq_settings(&shell.settings);
    let is_on = eq.enabled;
    let preset = pref_str(&shell.settings, &["audioLab", "eq", "presetId"], "flat");
    let name = EQ_PRESETS.iter().find(|p| p.id == preset).map_or("Your own", |p| p.name);
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(row().gap(7.0).align_center().child(text("Equalizer", bold(16.0, *TEXT))).child_if(is_on, || div().size(7.0, 7.0).radius(3.5).bg(LIVE)))
        .child(text(if is_on { name } else { "Off, songs play as they were made" }, font(12.5, *TEXT_SECONDARY).lines(1)));
    let curve = paint(move |p: &mut Painter<'_>, r: Rect| draw_eq_curve(p, r, &eq, false)).w(150.0).h(44.0).no_shrink();
    row()
        .id(me)
        .w_full()
        .pad(18.0, 20.0, 18.0, 20.0)
        .gap(16.0)
        .align_center()
        .radius(26.0)
        .bg(SETTINGS_CARD.lerp(Color::WHITE, 0.04 * hover(ui, me)))
        .child(words)
        .child(curve)
        .child(icon("chevron", 15.0, *TEXT_SECONDARY))
}

pub(super) fn playback<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let s = &mut shell.settings;
    let autoplay = line("pb-autoplay", "radio", "Autoplay", "Keeps going with similar songs once your queue runs out.");
    let shuffle = line("pb-shuf", "shuffle", "Keep shuffle on", "Shuffle stays on when you start something new.");
    let remember = line("pb-rem", "clock", "Pick up where you left off", "Your song and queue are waiting the next time you open Mochy.");
    let mute = line("pb-mute", "mute", "Pause when muted", "Turning the sound all the way down pauses the song.");
    let is_autoplay = super::settings_prefs::autoplay_enabled(s);
    let (autoplay, flipped) = switch(ui, &autoplay, is_autoplay);
    if flipped {
        set_pref(s, &["playback", "autoplay"], json!(!is_autoplay));
        *dirty = true;
    }
    let (shuffle, _) = pref_switch(s, ui, dirty, &shuffle, &["playback", "persistentShuffle"], false);
    let (remember, _) = pref_switch(s, ui, dirty, &remember, &["playback", "rememberState"], true);
    let (mute, _) = pref_switch(s, ui, dirty, &mute, &["playback", "pauseOnMute"], false);

    let stay = line("pb-fail", "pause", "Stop on a song that won't play", "Off moves on to the next song by itself.");
    let is_staying = pref_bool(s, &["playback", "disableAutoSkip"], false);
    let (stay, _) = pref_switch(s, ui, dirty, &stay, &["playback", "disableAutoSkip"], false);
    let mut trouble = vec![stay];
    if !is_staying {
        let wait = pref_f32(s, &["playback", "skipTimeoutSecs"], 12.0);
        let (row, changed) = slider_row(ui, id("pb-timeout"), "Wait before moving on", format!("{}s", wait as i32), wait, 5.0, 30.0, 1.0);
        if let Some(v) = changed {
            set_pref(s, &["playback", "skipTimeoutSecs"], json!(v));
            *dirty = true;
        }
        trouble.push(row);
    }
    col()
        .w_full()
        .child(head(Category::Playback))
        .child(group(vec![autoplay, shuffle, remember, mute]))
        .child(section_title("When a song won't play"))
        .child(group(trouble))
}

// gapless or crossfade, each a card with the phone's picture of how the songs meet, and the fade's length under it
fn transition_section<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let mode = pref_str(&shell.settings, &["playback", "transition"], "gapless").to_string();
    let secs = pref_f32(&shell.settings, &["playback", "crossfadeSecs"], 6.0).clamp(1.0, 12.0);
    let modes = [("gapless", "Gapless", 0.04), ("crossfade", "Crossfade", 0.18 + 0.62 * (secs - 1.0) / 11.0)];
    let mut cards = row().w_full().gap(10.0);
    for (i, (key, label, overlap)) in modes.iter().enumerate() {
        let me = id_at("pb-transition", i);
        if ui.clicked(me) && mode != *key {
            set_pref(&mut shell.settings, &["playback", "transition"], json!(key));
            *dirty = true;
        }
        let picked = mode == *key;
        let picture = transition_picture::picture(ui, me, *overlap, picked && *key == "crossfade").w_full().h(64.0);
        cards = cards.child(choice_card(ui, me, label, picked, picture));
    }
    let mut block = col().w_full().gap(10.0).child(cards);
    if mode == "crossfade" {
        let (r_len, len_changed) = slider_row(ui, id("pb-xfade"), "Length", format!("{}s", secs.round() as i32), secs, 1.0, 12.0, 1.0);
        if let Some(v) = len_changed {
            set_pref(&mut shell.settings, &["playback", "crossfadeSecs"], json!(v));
            *dirty = true;
        }
        block = block.child(card_group().child(r_len));
    }
    block
}

fn equalizer<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let enabled = pref_bool(&shell.settings, &["audioLab", "eq", "enabled"], false);
    let auto_preamp = pref_bool(&shell.settings, &["audioLab", "eq", "autoPreamp"], true);
    let preamp = pref_f32(&shell.settings, &["audioLab", "eq", "preamp"], 0.0);
    let preset_id = pref_str(&shell.settings, &["audioLab", "eq", "presetId"], "flat").to_string();
    let mut gains = eq_gains(&shell.settings);

    let (master_row, flip_master) = toggle_row_note(ui, id("eq-master"), Some("volume"), "Equalizer", ("Still new, so tell us when something sounds off.", *TEXT_SECONDARY), enabled);
    if flip_master {
        set_pref(&mut shell.settings, &["audioLab", "eq", "enabled"], json!(!enabled));
        *dirty = true;
    }

    // the presets
    let mut presets_row = row().w_full().wrap().gap(7.0).margin(10.0, 0.0, 12.0, 0.0);
    for (idx, preset) in EQ_PRESETS.iter().enumerate() {
        let me = id_at("eq-preset", idx);
        if ui.clicked(me) {
            gains = preset.gains;
            set_eq_gains(&mut shell.settings, gains, preset.id);
            set_pref(&mut shell.settings, &["audioLab", "eq", "enabled"], json!(true));
            *dirty = true;
        }
        presets_row = presets_row.child(chip(ui, me, preset.name, preset_id == preset.id));
    }

    let eq_preview = build_eq_settings(&shell.settings);
    let graph = div()
        .w_full()
        .h(132.0)
        .radius(22.0)
        .bg(Color::hex(0x111113))
        .p(12.0)
        .child(paint(move |p: &mut Painter<'_>, r: Rect| draw_eq_curve(p, r, &eq_preview, true)).w_full().h_full());

    // one slider for each band
    let mut bands_card = card_group();
    for i in 0..6 {
        let me = id_at("eq-band", i);
        let (sl, changed) = slider(ui, me, gains[i], -12.0, 12.0, 0.5);
        if let Some(v) = changed {
            gains[i] = v;
            set_eq_gains(&mut shell.settings, gains, "custom");
            *dirty = true;
        }
        let db_str = format!("{:+.1} dB", gains[i]);
        bands_card = bands_card.child(
            row()
                .w_full()
                .px(14.0)
                .py(5.0)
                .gap(12.0)
                .align_center()
                .child(text(format!("{} Hz", EQ_LABELS[i]), bold(12.5, *TEXT_SECONDARY)).w(54.0).no_shrink())
                .child(div().grow(1.0).min_w(0.0).child(sl))
                .child(text(db_str, bold(12.0, *TEXT)).w(56.0).no_shrink()),
        );
    }

    let (auto_row, flip_auto) = toggle_row_note(ui, id("eq-auto-pre"), None, "Keep it from crackling", ("Turns everything down a little when a band is boosted.", *TEXT_SECONDARY), auto_preamp);
    if flip_auto {
        set_pref(&mut shell.settings, &["audioLab", "eq", "autoPreamp"], json!(!auto_preamp));
        *dirty = true;
    }
    let (pre_row, pre_changed) = slider_row(
        ui,
        id("eq-preamp"),
        "Overall volume",
        format!("{:+.1} dB", preamp),
        preamp,
        -12.0,
        12.0,
        0.5,
    );
    if let Some(v) = pre_changed {
        set_pref(&mut shell.settings, &["audioLab", "eq", "preamp"], json!(v));
        *dirty = true;
    }
    if ui.clicked(id("eq-reset")) {
        set_eq_gains(&mut shell.settings, [0.0; 6], "flat");
        set_pref(&mut shell.settings, &["audioLab", "eq", "preamp"], json!(0.0));
        *dirty = true;
    }

    col()
        .w_full()
        .child(back_button(ui, id("alab-back"), "Sound"))
        .child(page_title("Equalizer"))
        .child(card_group().child(master_row))
        .child(presets_row)
        .child(graph.margin(0.0, 0.0, 12.0, 0.0))
        .child(bands_card)
        .child(section_title("Loudness"))
        .child(card_group().child(auto_row).child(row_divider()).child(pre_row))
        .child(row().margin(12.0, 0.0, 0.0, 0.0).child(action_pill(ui, id("eq-reset"), "Back to flat", false, false)))
}

fn eq_freq_u(freq: f32) -> f32 {
    ((freq / 20.0).ln() / (1000.0f32).ln()).clamp(0.0, 1.0)
}

fn draw_eq_curve(p: &mut Painter<'_>, r: Rect, eq: &crate::audio::eq::EqSettings, detailed: bool) {
    let mid_y = r.y + r.h * 0.5;
    if detailed {
        for frac in [0.25, 0.75] {
            p.scene.fill(Rect::new(r.x, r.y + r.h * frac, r.w, 1.0), 0.0, Color::WHITE.with_alpha(0.045));
        }
        // a line for each band the sliders move
        for freq in EQ_FREQS {
            let gx = r.x + eq_freq_u(freq) * r.w;
            p.scene.fill(Rect::new(gx, r.y, 1.0, r.h), 0.0, Color::WHITE.with_alpha(0.045));
        }
    }
    p.scene.fill(Rect::new(r.x, mid_y, r.w, 1.0), 0.0, Color::WHITE.with_alpha(if detailed { 0.14 } else { 0.11 }));

    let samples = if detailed { 220 } else { 64 };
    let color = if eq.enabled { Color::WHITE } else { Color::WHITE.with_alpha(0.38) };
    let flat_eq = crate::audio::eq::EqSettings { preamp_db: 0.0, ..eq.clone() };
    let y_at_u = |u: f32| -> (f32, f32) {
        let freq = 20.0 * (1000.0f32).powf(u);
        let db = if eq.enabled { curve_db(&flat_eq, freq, 48_000.0).clamp(-13.0, 13.0) } else { 0.0 };
        let x = r.x + u * r.w;
        let y = mid_y - (db / 14.0) * (r.h * 0.44);
        (x, y)
    };

    let pts: Vec<(f32, f32)> = (0..samples).map(|i| y_at_u(i as f32 / (samples - 1) as f32)).collect();

    // a soft fill between the line and the middle
    if detailed {
        let col_w = (r.w / (samples - 1) as f32) + 0.6;
        for &(x, y) in &pts {
            let dist = (y - mid_y).abs();
            if dist > 0.6 {
                p.scene.fill(Rect::new(x - col_w * 0.5, y.min(mid_y), col_w, dist), 0.0, color.with_alpha(0.08));
            }
        }
    }

    // the line is soft dots close enough to touch, so it stays smooth on steep slopes
    let stroke_r = if detailed { 1.45 } else { 1.05 };
    let feather = if detailed { 0.55 } else { 0.45 };
    let draw_ribbon = |scene: &mut crate::gfx::Scene, radius: f32, blur: f32, col: Color| {
        for pair in pts.windows(2) {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            let dist = ((x1 - x0).hypot(y1 - y0)).max(0.01);
            let sub_steps = ((dist / 1.1).ceil() as usize).clamp(1, 8);
            for s in 0..sub_steps {
                let t = s as f32 / sub_steps as f32;
                let cx = x0 + (x1 - x0) * t;
                let cy = y0 + (y1 - y0) * t;
                scene.soft(Rect::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0), radius, blur, col);
            }
        }
        if let Some(&(lx, ly)) = pts.last() {
            scene.soft(Rect::new(lx - radius, ly - radius, radius * 2.0, radius * 2.0), radius, blur, col);
        }
    };

    if detailed && eq.enabled {
        draw_ribbon(p.scene, stroke_r * 2.4, 3.2, Color::WHITE.with_alpha(0.11));
    }
    draw_ribbon(p.scene, stroke_r, feather, color);

    // a dot on the line where each slider sits
    if detailed {
        for freq in EQ_FREQS {
            let (nx, ny) = y_at_u(eq_freq_u(freq));
            if eq.enabled {
                p.scene.fill(Rect::new(nx - 5.5, ny - 5.5, 11.0, 11.0), 5.5, Color::WHITE.with_alpha(0.16));
                p.scene.fill(Rect::new(nx - 3.2, ny - 3.2, 6.4, 6.4), 3.2, Color::WHITE);
            } else {
                p.scene.fill(Rect::new(nx - 2.4, ny - 2.4, 4.8, 4.8), 2.4, Color::WHITE.with_alpha(0.32));
            }
        }
    }
}
