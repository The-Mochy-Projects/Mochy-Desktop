// the full player and its lyrics, how it looks, what moves in it and where the words come from

use super::settings::{choice_card, pane_id, section_title, slider_row};
use super::settings_parts::{about, flag_switch, group, head, line, moved, pref_switch, ranks, switch, Rank};
use super::settings_prefs::{animated_covers_enabled, canvas_high_quality, hangul_readings, high_bloom_enabled, pref_bool, romanize_enabled, set_pref, square_player, yt_video_enabled, Category};
use super::Shell;
use crate::gfx::{Color, Fill, ImageId, Rect};
use crate::theme::{bold, SETTINGS_CARD, TEXT};
use crate::ui::{col, id, id_at, paint, row, text, El, Painter, Ui};
use crate::widgets::toggle_switch;
use serde_json::json;

pub(super) fn render<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let style = player_style_section(shell, ui, dirty);
    let covers = covers(shell, ui, dirty);
    let lyrics = lyrics(shell, ui, dirty);
    let origin = lyrics_sources(shell, ui, dirty);
    col()
        .w_full()
        .child(head(Category::NowPlaying))
        .child(style.id(id("np-style")))
        .child(section_title("Cover"))
        .child(covers)
        .child(section_title("Lyrics"))
        .child(lyrics)
        .child(section_title("Where lyrics come from"))
        .child(origin)
}

// what moves in the cover's place, and the song on now shows a change at once
fn covers<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let s = &mut shell.settings;
    let moving = line("np-anim-cov", "album", "Moving covers", "Covers that move, for songs that have one on Apple Music or Tidal.");
    let sharp = line("np-anim-hq", "expand", "Sharpest moving covers", "Looks best on a big window and uses more data.");
    let video = line("np-yt-vid", "play", "Music videos as covers", "Plays the song's video in the cover's place when it has one.");
    let behind = line("np-canvas-bg", "sparkles", "Show it behind the player too", "The moving cover also fills the background, blurred.");
    // the switch shows what was picked, and data saver can still keep covers still without flipping it
    let is_moving = pref_bool(s, &["nowPlaying", "animatedCovers"], true);
    let is_video = pref_bool(s, &["nowPlaying", "ytVideoBackground"], false);
    let (moving, f_cov) = pref_switch(s, ui, dirty, &moving, &["nowPlaying", "animatedCovers"], true);
    let (sharp, f_hq) = pref_switch(s, ui, dirty, &sharp, &["nowPlaying", "canvasBestQuality"], true);
    let (video, f_yt) = pref_switch(s, ui, dirty, &video, &["nowPlaying", "ytVideoBackground"], false);
    let (behind, _) = pref_switch(s, ui, dirty, &behind, &["nowPlaying", "canvasBackground"], true);
    if (f_cov || f_hq) && animated_covers_enabled(&shell.settings) {
        let hq = canvas_high_quality(&shell.settings);
        if let Some(song) = shell.current.clone() {
            shell.backend.canvas(song, hq);
        }
        if let Some((aid, url)) = shell.artist.as_ref().and_then(|a| Some((a.id.clone(), a.video()?.to_string()))) {
            shell.backend.artist_clip(&aid, &url, hq);
        }
        if let Some(page) = shell.route.as_ref() {
            if let Some(Ok(col_data)) = &page.loaded {
                let key = format!("{:?}", page.opened.id);
                let is_album = matches!(page.opened.id, crate::backend::CollectionId::Album(_));
                shell.backend.collection_canvas(key, col_data.title.clone(), col_data.subtitle.clone(), is_album, col_data.songs.first().cloned(), hq);
            }
        }
    }
    if (f_yt || f_hq) && yt_video_enabled(&shell.settings) {
        if let Some(song) = shell.current.clone() {
            shell.backend.video_stream(song, canvas_high_quality(&shell.settings));
        }
    }

    let mut rows = vec![moving];
    if is_moving {
        rows.push(sharp);
    }
    rows.push(video);
    if is_moving || is_video {
        rows.push(behind);
    }
    group(rows)
}

fn lyrics<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let size = (shell.settings.lyrics_size as f32).clamp(0.8, 1.35);
    let (r_size, size_changed) = slider_row(ui, id("np-ly-size"), "Text size", format!("{}%", (size * 100.0).round() as i32), size, 0.8, 1.35, 0.05);
    if let Some(v) = size_changed {
        shell.settings.lyrics_size = v as f64;
        *dirty = true;
    }
    let offset = (shell.settings.lyrics_offset_ms as f32 / 1000.0).clamp(-5.0, 5.0);
    let label = if shell.settings.lyrics_offset_ms == 0 { crate::i18n::tr_str("On time").to_string() } else { format!("{offset:+.2}s") };
    let (r_offset, offset_changed) = slider_row(ui, id("np-ly-offset"), "Earlier or later", label, offset, -5.0, 5.0, 0.05);
    if let Some(v) = offset_changed {
        shell.settings.lyrics_offset_ms = (v * 1000.0).round() as i32;
        *dirty = true;
    }

    let romanise = line("np-ly-rom", "lyrics", "Romanise lyrics", "Writes how Korean, Japanese and Chinese lines sound under them.");
    let is_romanised = romanize_enabled(&shell.settings);
    let (romanise, _) = pref_switch(&mut shell.settings, ui, dirty, &romanise, &["nowPlaying", "romanizeLyrics"], true);
    let mut rows = vec![r_size, r_offset, romanise];
    if is_romanised {
        rows.push(hangul(shell, ui, dirty));
    }
    let far = line("np-ly-blur", "expand", "Blur far away lines", "Lines go softer the further they are from the one being sung.");
    rows.push(flag_switch(&mut shell.settings.lyrics_blur, ui, dirty, &far));
    let glow = line("np-ly-bloom", "sparkles", "Glowing lyrics", "Held notes light up. Uses a little more of the GPU.");
    let is_glowing = high_bloom_enabled(&shell.settings);
    let (glow, f_glow) = switch(ui, &glow, is_glowing);
    if f_glow {
        set_pref(&mut shell.settings, &["nowPlaying", "lyricsHighBloom"], json!(!is_glowing));
        shell.settings.lyrics_glow = !is_glowing;
        *dirty = true;
    }
    rows.push(glow);
    col().w_full().gap(10.0).child(sample(size)).child(group(rows))
}

// three lines at the size that's picked, so the slider can be judged without opening the player
fn sample<'a>(size: f32) -> El<'a> {
    let line = |words: &'static str, ink: f32| text(words, bold(24.0 * size, TEXT.with_alpha(ink)).tracking(-0.025).lines(1));
    col()
        .w_full()
        .h(172.0)
        .no_shrink()
        .justify_center()
        .gap(8.0 * size)
        .px(22.0)
        .radius(26.0)
        .clip()
        .bg(*SETTINGS_CARD)
        .child(line("This is where the last line was", 0.3))
        .child(line("This is the line being sung", 1.0))
        .child(line("And this one comes next", 0.3))
}

// the readings are worked out as lyrics load, so the song playing now loads its lyrics again to show the change at once
fn hangul<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let about = line("np-ly-hangul", "lyrics", "Readings in Hangul (Japanese, Chinese)", "Writes the sound in Hangul instead of Latin letters.");
    let on = hangul_readings(&shell.settings);
    let (row, flipped) = switch(ui, &about, on);
    if flipped {
        set_pref(&mut shell.settings, &["nowPlaying", "hangulReadings"], json!(!on));
        super::romanize::HANGUL.store(!on, std::sync::atomic::Ordering::Relaxed);
        if let (Some(song), super::LyricsState::Found(_)) = (shell.current.clone(), &shell.lyrics) {
            let pick = shell.lyrics_source.map_or(crate::backend::LyricsPick::Usual, crate::backend::LyricsPick::Provider);
            shell.backend.lyrics(song, pick);
        }
        *dirty = true;
    }
    row
}

// mochy picks the best lyrics by itself, or goes down your own list
fn lyrics_sources<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let own = line("adv-lyrics-order", "list", "Use my own order", "Off picks the lyrics with the most to them, like word by word timing.");
    let is_own = pref_bool(&shell.settings, &["nowPlaying", "lyricsOrderOverride"], false);
    let (own, _) = pref_switch(&mut shell.settings, ui, dirty, &own, &["nowPlaying", "lyricsOrderOverride"], false);
    let mut section = col().w_full().child(group(vec![own]));
    let providers = shell.settings.provider_metas();
    for (_, provider) in providers.iter().enumerate().filter(|(i, _)| ui.clicked(id_at("prov-tog", *i))) {
        if provider.enabled {
            shell.settings.lyrics_providers_disabled.push(provider.id.clone());
        } else {
            shell.settings.lyrics_providers_disabled.retain(|off| *off != provider.id);
        }
        *dirty = true;
    }
    if is_own {
        let rows = providers.iter().enumerate().map(|(i, provider)| {
            let toggle = id_at("prov-tog", i);
            Rank { key: &provider.id, title: provider.display_name.clone(), note: "", end: Some(row().id(toggle).child(toggle_switch(ui, toggle, provider.enabled))), is_off: !provider.enabled }
        }).collect();
        let (list, dropped) = ranks(ui, pane_id(shell), "prov", rows);
        if let Some((from, to)) = dropped {
            shell.settings.lyrics_provider_order = moved(providers.iter().map(|p| p.id.clone()).collect(), from, to);
            *dirty = true;
        }
        section = section.child(about("Drag the one you trust most to the top, and switch off the ones you don't want.").margin(12.0, 0.0, 10.0, 8.0)).child(list);
    }
    section
}

// edge to edge or square, each card a tiny full player drawn with the playing song's cover
fn player_style_section<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let square = square_player(&shell.settings);
    let url = shell.current.as_ref().map(|s| s.thumbnail.clone()).unwrap_or_default();
    let cover = shell.images.get(&shell.backend, &url, 96.0, 96.0, 2.0);
    let styles = [("edge", "Edge to edge", false), ("square", "Square", true)];
    let mut cards = row().w_full().gap(10.0);
    for (i, (key, label, is_square)) in styles.into_iter().enumerate() {
        let me = id_at("np-style", i);
        if ui.clicked(me) && square != is_square {
            set_pref(&mut shell.settings, &["nowPlaying", "squarePlayer"], json!(is_square));
            set_pref(&mut shell.settings, &["nowPlaying", "playerStyle"], json!(key));
            *dirty = true;
        }
        let picked = square == is_square;
        let picture = paint(move |p: &mut Painter<'_>, r: Rect| style_picture(p, r, is_square, cover)).w_full().h(84.0);
        cards = cards.child(choice_card(ui, me, label, picked, picture));
    }
    cards
}

// the cover on the left either filling its half and fading into the wash or as a small rounded square, and lyric lines on the right
fn style_picture(p: &mut Painter<'_>, r: Rect, square: bool, cover: Option<ImageId>) {
    let wash = Color::hex(0x161616);
    let empty = Color::hex(0x3a3a3a);
    p.scene.fill(r, 12.0, wash);
    let half = r.w * 0.5;
    if square {
        let side = (half * 0.6).min(r.h * 0.6);
        let card = Rect::new(r.x + (half - side) * 0.5, r.y + (r.h - side) * 0.5 - 6.0, side, side);
        match cover {
            Some(c) => p.scene.image(c, card, 4.0, 1.0),
            None => p.scene.fill(card, 4.0, empty),
        }
        p.scene.fill(Rect::new(card.x, card.bottom() + 6.0, side, 2.0), 1.0, Color::WHITE.with_alpha(0.35));
        p.scene.fill(Rect::new(card.x + side * 0.2, card.bottom() + 11.0, side * 0.6, 3.0), 1.5, Color::WHITE.with_alpha(0.6));
    } else {
        let left = Rect::new(r.x, r.y, half, r.h);
        // the middle of the square cover, cropped to the half it fills
        let a = left.w / left.h.max(1.0);
        let uv = if a >= 1.0 { [0.0, 0.5 - 0.5 / a, 1.0, 0.5 + 0.5 / a] } else { [0.5 - 0.5 * a, 0.0, 0.5 + 0.5 * a, 1.0] };
        match cover {
            Some(c) => p.scene.image_uv(c, left, uv, 12.0, 1.0),
            None => p.scene.fill(left, 12.0, empty),
        }
        let from = left.x + half * 0.5;
        p.scene.fill(Rect::new(from, r.y, left.right() - from + 1.0, r.h), 0.0, Fill::Linear { from: (from, 0.0), to: (left.right(), 0.0), start: Color::TRANSPARENT, end: wash });
        p.scene.fill(Rect::new(left.x + 10.0, r.bottom() - 14.0, half * 0.4, 3.0), 1.5, Color::WHITE.with_alpha(0.6));
    }
    // the square look's lyrics fade away down the side, the edge to edge ones rest at one strength
    let alphas = if square { [0.95, 0.45, 0.24, 0.1] } else { [0.95, 0.5, 0.36, 0.36] };
    let widths = [0.8, 0.95, 0.7, 0.85];
    let x = r.x + half + 12.0;
    for (k, alpha) in alphas.into_iter().enumerate() {
        let w = (r.right() - x - 12.0).max(0.0) * widths[k];
        p.scene.fill(Rect::new(x, r.y + r.h * 0.24 + k as f32 * 13.0, w, 5.0), 2.5, Color::WHITE.with_alpha(alpha));
    }
}
