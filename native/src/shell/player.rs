// the full player, the cover (or a live animated one) either melting edge to edge into the warped wash or sitting as a square card, roomy lyrics with romanisation, shuffle and repeat, and controls that hide themselves

use super::cover_fade;
use super::frame::Places;
use super::player_flight::Flight;
use super::player_square::{self, Card};
use super::settings_prefs::{animations_enabled, element_blur_enabled, high_bloom_enabled, romanize_enabled, square_player};
use super::soft_cover::SoftCover;
use super::{lyrics, pill, queue, volume, Shell};
use crate::gfx::{Color, Fill, Layer, Rect, Scene, TextSystem};
use crate::pages::artwork::{CoverColumn, PLAYER_EDGE};
use crate::theme::{bold, font, TEXT};
use crate::transport::{play_glyph, skip_glyph};
use crate::ui::{col, div, icon, id, row, sub, text, Curve, El, Id, Ui};
use crate::video::VideoEdgeColors;
use crate::widgets::{bounce, hover};
use std::f32::consts::PI;

// edge colors drift calmly over this duration and ignore tiny frame to frame changes like the phone's video mode
const VIDEO_AMBIENT_FADE_SECS: f32 = 1.4;
const VIDEO_AMBIENT_MIN_CHANGE: f32 = 0.04;
const VIDEO_AMBIENT_DEFAULT: Color = Color::hex(0x141416);

// eased edge colors sampled from the playing youtube video so the player backdrop adapts calmly without moving
pub(super) struct VideoAmbient {
    last_raw: Option<VideoEdgeColors>,
    from_left: Color,
    from_right: Color,
    from_bottom: Color,
    to_left: Color,
    to_right: Color,
    to_bottom: Color,
    start: f32,
}

impl Default for VideoAmbient {
    fn default() -> Self {
        Self {
            last_raw: None,
            from_left: VIDEO_AMBIENT_DEFAULT,
            from_right: VIDEO_AMBIENT_DEFAULT,
            from_bottom: VIDEO_AMBIENT_DEFAULT,
            to_left: VIDEO_AMBIENT_DEFAULT,
            to_right: VIDEO_AMBIENT_DEFAULT,
            to_bottom: VIDEO_AMBIENT_DEFAULT,
            start: 0.0,
        }
    }
}

impl VideoAmbient {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn follow(&mut self, next: VideoEdgeColors, time: f32) {
        if let Some(prev) = self.last_raw {
            if rgb_dist(prev.left, next.left) < VIDEO_AMBIENT_MIN_CHANGE
                && rgb_dist(prev.right, next.right) < VIDEO_AMBIENT_MIN_CHANGE
                && rgb_dist(prev.bottom, next.bottom) < VIDEO_AMBIENT_MIN_CHANGE
            {
                return;
            }
        }
        let (cur_l, cur_r, cur_b) = self.colors(time);
        self.last_raw = Some(next);
        self.from_left = cur_l;
        self.from_right = cur_r;
        self.from_bottom = cur_b;
        self.to_left = tone_edge(next.left, 0.22, 0.86);
        self.to_right = tone_edge(next.right, 0.19, 0.80);
        self.to_bottom = tone_edge(next.bottom, 0.17, 0.82);
        self.start = time;
    }

    pub(super) fn is_fading(&self, time: f32) -> bool {
        self.last_raw.is_some() && VIDEO_AMBIENT_FADE_SECS > 0.0 && (time - self.start) < VIDEO_AMBIENT_FADE_SECS
    }

    pub(super) fn colors(&self, time: f32) -> (Color, Color, Color) {
        let t = if VIDEO_AMBIENT_FADE_SECS <= 0.0 {
            1.0
        } else {
            Curve::FastOutSlowIn.at(((time - self.start) / VIDEO_AMBIENT_FADE_SECS).clamp(0.0, 1.0))
        };
        (
            self.from_left.lerp(self.to_left, t),
            self.from_right.lerp(self.to_right, t),
            self.from_bottom.lerp(self.to_bottom, t),
        )
    }
}

fn rgb_dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max((a[2] - b[2]).abs())
}

// keeps the video edge hue while holding lightness calm so white lyrics and controls always read cleanly
fn tone_edge(rgb: [f32; 3], max_lightness: f32, sat_scale: f32) -> Color {
    let (r, g, b) = (rgb[0].clamp(0.0, 1.0), rgb[1].clamp(0.0, 1.0), rgb[2].clamp(0.0, 1.0));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    let s = if d < 1e-5 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if d < 1e-5 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    let s = (s * sat_scale).clamp(0.0, 0.72);
    let l = l.clamp(0.06, max_lightness);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = match h as u32 / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    Color::rgba(r1 + m, g1 + m, b1 + m, 1.0)
}

pub(super) const OPEN_SECS: f32 = 0.62;
pub(super) const CLOSE_SECS: f32 = 0.48;

// the cover takes this much of the width, and only its outer edge melts away
const COVER_FRAC: f32 = 0.475;

// the phone's backdrop, the soft cover warped over the screen at 1.6x so its edges never show, under a 22% shade
pub(super) const WARP_ZOOM: f32 = 1.6;
pub(super) const WARP_SHADE: f32 = 0.22;

// the lyrics column starts here, with generous right padding inside so 1.06x active scale and blur never clip a glyph
pub(super) const LYRICS_FROM: f32 = 0.545;

// the lyrics side is held 36% darker, more than the phone's 22 since the flipped cover runs behind it, and up to 26% more again when the cover is white
const PANEL_SHADE: f32 = 0.36;
// how close to the top the cover has to be, as a share of its size, before its blurred copy spills out of it
const SPILL_FROM: f32 = 0.07;
// it eases in from this much of the cover's width to this much of the window's, long enough that no one can see where it starts or stops
const PANEL_FROM: f32 = 0.70;
const PANEL_HELD: f32 = 0.66;
const GLARE_SHADE: f32 = 0.26;
const TITLE_GLARE: f32 = 0.30;

// seconds after leaving the player controls area while playing before the buttons tuck away and the seek bar settles down
const CONTROLS_IDLE_SECS: f32 = 1.6;

// the bottom right stack's room, tall enough for the sleep badge, the open volume pill and the three buttons under it
const CORNER_HEIGHT: f32 = 360.0;

// tells the event loop when the player controls should wake up to auto-hide
pub(super) fn controls_hide_in(shell: &Shell, time: f32) -> Option<f32> {
    if !shell.playing()
        || shell.queue_open
        || shell.sheet.is_open()
        || shell.lyrics_menu.is_some()
        || shell.settings_ui.open
        || shell.full_progress.is_some()
        || shell.fp_controls_at <= 0.0
    {
        return None;
    }
    let left = CONTROLS_IDLE_SECS - (time - shell.fp_controls_at);
    (left > 0.0).then_some(left)
}

// what both cover looks read from the top of the frame
#[derive(Clone, Copy)]
pub(super) struct Stage<'a> {
    pub w: f32,
    pub h: f32,
    pub url: &'a str,
    pub song: Id,
    pub anim: bool,
    pub yt_fade: f32,
    pub wash: Wash,
    pub controls_vis: f32,
    pub flight: &'a Flight,
}

// the pill's box growing into the window with the player inside it, and the pill's own words riding along until they're gone
pub(super) fn draw(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, places: &Places, open: f32, time: f32) {
    let (w, h) = (scene.width(), scene.height());
    let flight = Flight::new(shell, open, places.bar, (w, h));
    if flight.landed() {
        content(shell, ui, scene, text_system, w, h, &flight, time);
        return;
    }
    let (sheet, round) = flight.sheet();
    flight.paint_sheet(scene);
    scene.push_clip(sheet, round);
    let rest = if square_player(&shell.settings) { Card::new(w, h).rect() } else { CoverColumn::new(Rect::new(0.0, 0.0, w * COVER_FRAC, h), PLAYER_EDGE).square };
    if flight.carry_pill(scene, rest) {
        pill::draw(shell, ui, scene, text_system, places, false);
        flight.settle(scene);
    }
    content(shell, ui, scene, text_system, w, h, &flight, time);
    scene.pop_clip();
}

// the phone's own way in, its page scaling up out of the mini player
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_phone(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, w: f32, h: f32, open: f32, from: Rect, time: f32) {
    let full = Rect::new(0.0, 0.0, w, h);
    let moving = open < 0.999;
    if moving {
        scene.fill(full, 0.0, Color::BLACK.with_alpha(0.6 * open));
        let lerp = |a: f32, b: f32| a + (b - a) * open;
        let rect = Rect::new(lerp(from.x, 0.0), lerp(from.y, 0.0), lerp(from.w, w), lerp(from.h, h));
        let radius = from.h * 0.5 * (1.0 - open) + 34.0 * (PI * open).sin();
        let scale = (rect.w / w).max(rect.h / h);
        let offset = (rect.x + (rect.w - w * scale) * 0.5, rect.y + (rect.h - h * scale) * 0.5);
        scene.push_clip(rect, radius);
        scene.push_transform(scale, (0.0, 0.0), offset);
        scene.push_opacity((open * 3.0).min(1.0));
    }
    super::phone_player::content(shell, ui, scene, text_system, w, h, time);
    if moving {
        scene.pop_opacity();
        scene.pop_transform();
        scene.pop_clip();
    }
}

#[allow(clippy::too_many_arguments)]
fn content(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, w: f32, h: f32, flight: &Flight, time: f32) {
    let s = scene.scale();
    let full = Rect::new(0.0, 0.0, w, h);
    let url = shell.current.as_ref().map(|song| shell.backend.downloads.song_cover(song)).unwrap_or_default();
    let anim = animations_enabled(&shell.settings);

    // auto-hide transport buttons until hovered over the bottom-left player area (or paused/menu open), gliding the title & seek bar down cleanly when hidden
    let cw = w * COVER_FRAC;
    let square = square_player(&shell.settings);
    let card = Card::new(w, h);
    let pointer = ui.input.pointer;
    shell.fp_last_pointer = pointer;
    let hovering_player = pointer.is_some_and(|(x, y)| if square { card.near_info(x, y) } else { x < cw && y > h * 0.62 });
    let hovering_corners = pointer.is_some_and(|(x, y)| {
        (x > w - 220.0 && y > h - 240.0)
            || (x > w - 160.0 && y < 100.0)
            || (x < 148.0 && y < 100.0)
    });
    let keep_shown = hovering_player
        || ui.input.down
        || !shell.playing()
        || shell.queue_open
        || shell.sheet.is_open()
        || shell.lyrics_menu.is_some()
        || shell.settings_ui.open
        || shell.full_progress.is_some();
    if keep_shown || shell.fp_controls_at <= 0.0 {
        shell.fp_controls_at = time;
    }
    let controls_wanted = keep_shown || (time - shell.fp_controls_at) < CONTROLS_IDLE_SECS;
    let controls_vis = ui.anim(
        id("fp-controls-vis"),
        if controls_wanted { 1.0 } else { 0.0 },
        if !anim { 0.0 } else if controls_wanted { 0.30 } else { 0.48 },
        if controls_wanted { Curve::Ios } else { Curve::FastOutSlowIn },
    );
    let corner_wanted = controls_wanted || hovering_corners || volume::is_open(shell);
    let corner_vis = ui.anim(
        id("fp-corners-vis"),
        if corner_wanted { 1.0 } else { 0.0 },
        if !anim { 0.0 } else if corner_wanted { 0.24 } else { 0.45 },
        if corner_wanted { Curve::Ios } else { Curve::FastOutSlowIn },
    );

    let song = id(shell.current.as_ref().map(|s| s.id.as_str()).unwrap_or(""));
    let yt_active = shell.yt_video_image.is_some() && shell.live_background().is_none();
    let yt_fade = ui.flag(sub(id("fp-yt-bg-fade"), song), yt_active, if anim { 0.55 } else { 0.0 });
    let (edge_left, edge_right, edge_bottom) = shell.yt_ambient.colors(time);

    // the background comes up inside the growing sheet, already where it will rest
    flight.rise(scene, 0.06, 0.45, 0.0);
    // the video's edge colours stand in when live backgrounds are switched off
    let wash = if yt_fade < 0.999 {
        let wash = wash(shell, ui, scene, w, h, time, &url, anim);
        scene.fill(full, 0.0, Color::BLACK.with_alpha(WARP_SHADE));
        wash
    } else {
        Wash::default()
    };
    if yt_fade > 0.001 {
        scene.fill(
            full,
            0.0,
            Fill::Linear {
                from: (0.0, 0.0),
                to: (w, 0.0),
                start: edge_left.with_alpha(yt_fade),
                end: edge_right.with_alpha(yt_fade),
            },
        );
        scene.fill(
            Rect::new(0.0, h * 0.42, w, h * 0.58),
            0.0,
            Fill::Linear {
                from: (0.0, h * 0.42),
                to: (0.0, h),
                start: Color::TRANSPARENT,
                end: edge_bottom.with_alpha(0.65 * yt_fade),
            },
        );
    }

    super::module_theme::player(shell, scene, full, &url, time);
    flight.settle(scene);
    let stage = Stage { w, h, url: &url, song, anim, yt_fade, wash, controls_vis, flight };
    if square {
        player_square::draw(shell, ui, scene, text_system, &stage, &card);
    } else {
        dissolve_column(shell, ui, scene, text_system, &stage);
    }
    super::module_theme::decorations(shell, scene, full, anim);

    flight.rise(scene, 0.4, 0.92, 46.0);
    // the right side, big airy lyrics with romanisation, or the queue when it's toggled
    let swap = ui.flag(id("fp-queue-open"), shell.queue_open, if anim { 0.3 } else { 0.0 });
    let lyric_x = w * LYRICS_FROM;
    let column = shell.theme.placement(2).apply(Rect::new(lyric_x, 0.0, (w - lyric_x - 20.0).max(200.0), h), w, h);
    if swap < 0.999 {
        super::module_theme::lyrics_background(shell, scene, column, &url, time, anim);
        let scale_pref = (shell.settings.lyrics_size as f32).clamp(0.8, 1.35);
        // bigger editorial default size and generous line spacing toward the bottom, with wide right pad so 1.06x active scale + blur never clips
        let size = ((w * 0.032).clamp(32.0, 56.0) * scale_pref).clamp(24.0, 68.0);
        let pad_right = (size * 1.45).max(58.0);
        let look = lyrics::LyricsLook {
            view: id("fp-lyrics"),
            size,
            gap: size * 0.78,
            pad: (h * 0.20, pad_right, h * 0.54, 12.0),
            follow_at: if square { 0.42 } else { 0.34 },
            blur_step: size * 0.095,
            blur_enabled: shell.settings.lyrics_blur && element_blur_enabled(&shell.settings),
            high_bloom: high_bloom_enabled(&shell.settings),
            romanize: romanize_enabled(&shell.settings),
            animations: anim && shell.theme.lyric_animations(),
            bloom_shader: shell.lyrics_bloom.clone(),
            edge_fade: square,
            };
        if let Some(t) = lyrics::clicked_time(ui, &look, shell.shown_lyrics()) {
            shell.seek_to_lyric(t);
        }
        let now = shell.lyrics_clock();
        let sung = lyrics::sung_line(shell.shown_lyrics(), now);
        lyrics::follow(ui, &look, shell.shown_lyrics(), sung);
        let pose = shell.theme.lyrics_motion(anim);
        let words = col().w_full().h_full().opacity((1.0 - swap) * pose.opacity)
            .offset(pose.x, pose.y - 16.0 * swap).scale(pose.scale).child(lyrics::view(ui, shell.shown_lyrics(), sung, &look, now));
        let theme_effect = shell.theme.lyrics_effect(if anim { time } else { 0.0 });
        if let Some(effect) = &theme_effect {
            scene.push_layer(Layer::new(column).shader(super::module_theme::size(effect.clone(), scene, column)));
        }
        ui.render(scene, text_system, words, column);
        if theme_effect.is_some() {
            scene.pop_layer();
        }
    }
    if swap > 0.001 {
        let list = queue::view(shell, ui, s, h * 0.14, 150.0);
        ui.render(scene, text_system, col().w_full().h_full().opacity(swap).offset(0.0, 16.0 * (1.0 - swap)).child(list), column);
    }

    // close and real os fullscreen buttons softly dim until hovered, sitting top-left over the cover on windows and linux so top-right stays clear for window controls
    let corner_alpha = 0.28 + 0.72 * corner_vis;
    let close = top_disc(ui, id("fp-close"), "close", false);
    let can_fullscreen = !crate::system::MOBILE;
    if shell.mac {
        let top_bar = row()
            .gap(10.0)
            .opacity(corner_alpha)
            .child(top_disc(ui, id("fp-fullscreen"), "expand", shell.fullscreen))
            .child(close);
        ui.render(scene, text_system, top_bar, Rect::new(w - 82.0 - 24.0, 24.0, 82.0, 36.0));
    } else if can_fullscreen {
        let top_bar = row()
            .gap(10.0)
            .opacity(corner_alpha)
            .child(close)
            .child(top_disc(ui, id("fp-fullscreen"), "expand", shell.fullscreen));
        ui.render(scene, text_system, top_bar, Rect::new(24.0, 24.0, 82.0, 36.0));
    } else {
        ui.render(scene, text_system, close.opacity(corner_alpha), Rect::new(24.0, 24.0, 36.0, 36.0));
    }
    // while a phone is steered the speaker moves the phone's volume, and hides for an older phone that doesn't say its volume
    let speaker = shell.steered().is_none_or(|r| r.volume.is_some()).then(|| volume::control(shell, ui, anim));
    let corner = corner_buttons(shell, ui, speaker).opacity(corner_alpha);
    ui.render(scene, text_system, corner, Rect::new(w - 220.0, h - 24.0 - CORNER_HEIGHT, 196.0, CORNER_HEIGHT));
    video_note(shell, ui, scene, text_system, w);
    flight.settle(scene);
}

// how long the note about a missing music video stays, and how long it takes to come and go
const NOTE_HOLD: f32 = 5.0;
const NOTE_FADE: f32 = 0.6;

// a small note at the top when the cover stays up because there's no music video, or none that sounds like
// the song, so a still cover doesn't look like something broke. it shows for a few seconds and goes
fn video_note(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, w: f32) {
    let Some((note, age)) = shell.video_note() else { return };
    let alpha = (age / NOTE_FADE).min(1.0).min(((NOTE_HOLD + NOTE_FADE) - age) / NOTE_FADE).clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    // keep drawing frames while it fades
    ui.keep_moving();
    let words = match note {
        super::VideoNote::NoVideo => "No music video for this song",
        super::VideoNote::CouldntLoad => "Couldn't load the music video right now",
        super::VideoNote::DoesntMatch => "No music video that matches this song",
        super::VideoNote::Hidden => "This video won't show for this song again",
    };
    let pill = row()
        .px(14.0)
        .py(7.0)
        .gap(7.0)
        .align_center()
        .radius(16.0)
        .bg(Color::BLACK.with_alpha(0.42))
        .stroke(0.75, Color::WHITE.with_alpha(0.12))
        .opacity(alpha)
        .child(icon("info", 12.0, Color::WHITE.with_alpha(0.8)))
        .child(text(words, font(12.5, Color::WHITE.with_alpha(0.85))));
    let width = 320.0;
    ui.render(scene, text_system, row().w_full().center().child(pill), Rect::new((w - width) * 0.5, 30.0, width, 32.0));
}

// the edge to edge look, the cover filling its side and melting into the wash with a reflection under it and the song over its foot
fn dissolve_column(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, stage: &Stage) {
    let Stage { w, h, url, song, anim, yt_fade, wash, controls_vis, flight } = *stage;
    let (s, cw) = (scene.scale(), w * COVER_FRAC);
    let column = CoverColumn::new(Rect::new(0.0, 0.0, cw, h), PLAYER_EDGE);
    let side = column.square.w;
    let (square, round, melt) = flight.cover(column.square, 0.0);
    let rest = column;
    let column = rest.on_the_way(square, melt);
    let flying = !flight.landed();
    let glare = shell.images.glare(url);
    let still = cover_fade::cover(ui, id("fp-cover"), url, anim, |u| shell.images.get(&shell.backend, u, side, side, s));
    let live = shell.yt_video_image.or(shell.canvas_image);
    let canvas_fade = ui.flag(sub(id("fp-canvas-fade"), song), live.is_some(), if anim { 0.45 } else { 0.0 });
    let art = shell.theme.placement(0);
    scene.push_transform(art.scale, (side * 0.5, side * 0.5), (art.dx * w, art.dy * h));
    if live.is_some() || !still.is_empty() {
        let stills = [wash.still.under, wash.still.over].map(|s| s.map(|(image, alpha)| (SoftCover::square(image), alpha)));
        // it only spills past the cover as that docks at the top, or its own top edge would cross the player as a line
        let spill = melt * (1.0 - (square.y - rest.square.y) / (side * SPILL_FROM)).clamp(0.0, 1.0).powi(2);
        for (soft, alpha) in stills.into_iter().chain([wash.moving]).flatten().filter(|_| spill > 0.0) {
            column.soft(scene, soft.image, soft.cut(), alpha * spill, false);
            soft.past_edge(scene, &column, w, alpha * spill);
        }
        // the edges only start to melt near the end, so in the air it's a plain rounded cover with a shadow
        if flying {
            flight.cover_shadow(scene, square, round);
            scene.push_clip(square, round);
        }
        if live.is_none() || canvas_fade < 0.999 {
            for (image, alpha) in [still.under, still.over].into_iter().flatten() {
                column.sharp(scene, image, alpha);
            }
        }
        if let Some(image) = live.filter(|_| canvas_fade > 0.001) {
            column.sharp(scene, image, canvas_fade);
        }
        if flying {
            scene.pop_clip();
        }
        rest.shade(scene, melt * if live.is_some() { 0.76 } else { 0.66 + TITLE_GLARE * glare });
    }
    scene.pop_transform();
    // the panel shade and the glare guard as one long easing, a very tall ellipse being the straight fade with soft ends
    let cover_panel = 1.0 - (1.0 - PANEL_SHADE) * (1.0 - GLARE_SHADE * glare);
    let panel = cover_panel * (1.0 - yt_fade) + 0.12 * yt_fade;
    let (from, held) = (side * PANEL_FROM, (w * PANEL_HELD).round());
    let dark = Color::BLACK.with_alpha(panel * melt);
    scene.fill(Rect::new(from, 0.0, held - from, h), 0.0, Fill::Radial { center: (held, h * 0.5), radius: (held - from, h * 1000.0), inner: dark, outer: Color::TRANSPARENT, eased: true });
    scene.fill(Rect::new(held, 0.0, w - held, h), 0.0, dark);

    let info = info_block(shell, ui, cw, h, controls_vis);
    flight.rise(scene, 0.45, 0.95, 40.0);
    ui.render(scene, text_system, info, shell.theme.placement(1).apply(Rect::new(0.0, 0.0, cw, h), w, h));
    flight.settle(scene);
}

// the soft pictures the background was drawn with, so the cover can melt into the same ones
#[derive(Clone, Copy, Default)]
pub(super) struct Wash {
    still: cover_fade::Faded,
    // a live cover or video, and how far it has faded in over the still one
    moving: Option<(SoftCover, f32)>,
}

// everything behind the player, a live cover or video fading in over the still wash, which stops drawing once it's covered
#[allow(clippy::too_many_arguments)]
pub(super) fn wash(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, w: f32, h: f32, time: f32, url: &str, anim: bool) -> Wash {
    let song = id(shell.current.as_ref().map_or("", |s| s.id.as_str()));
    let moving = shell.live_background();
    let shown = ui.flag(sub(id("fp-moving"), song), moving.is_some(), if anim { 0.55 } else { 0.0 });
    let still = if moving.is_none() || shown < 0.999 { still_wash(shell, ui, scene, w, h, time, url, anim) } else { cover_fade::Faded::default() };
    if let Some(moving) = moving {
        moving.behind(scene, w, h, shown);
    }
    Wash { still, moving: moving.map(|m| (m, shown)) }
}

// the soft cover warped over the whole window, the last song's wash staying underneath while the new one fades in over it
#[allow(clippy::too_many_arguments)]
fn still_wash(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, w: f32, h: f32, time: f32, url: &str, anim: bool) -> cover_fade::Faded {
    let full = Rect::new(0.0, 0.0, w, h);
    let s = scene.scale();
    let soft = cover_fade::cover(ui, id("fp-wash"), url, anim, |u| shell.images.soft(&shell.backend, u));
    let Some(warp_shader) = shell.warp.as_ref() else {
        scene.fill(full, 0.0, Color::hex(0x141414));
        return soft;
    };
    if soft.gap() > 0.001 {
        scene.fill(full, 0.0, Color::hex(0x141414));
    }
    let warp_t = if shell.settings.animated_backgrounds { time } else { 0.0 };
    // the source is just 48px, so the warp stays small on retina and 4k screens too
    let resolution = if super::settings_prefs::efficient_rendering(&shell.settings) {
        (384.0 / (w.max(h) * s)).min(0.25)
    } else {
        0.25
    };
    for (soft, alpha) in [soft.under, soft.over].into_iter().flatten() {
        let warp = warp_shader.effect().float2("resolution", w * s, h * s).float("time", warp_t).float("zoom", WARP_ZOOM).image_stretched("image", soft);
        scene.push_opacity(alpha);
        scene.shader_scaled(full, warp, resolution);
        scene.pop_opacity();
    }
    soft
}

// round button that stays readable over both bright covers and dark washes
fn top_disc<'a>(ui: &mut Ui, me: Id, glyph: &'static str, active: bool) -> El<'a> {
    let lit = hover(ui, me);
    let press = bounce(ui, me, 1.06, 0.92);
    let bg = if active { Color::WHITE.with_alpha(0.92) } else { Color::BLACK.with_alpha(0.32).lerp(Color::WHITE.with_alpha(0.24), lit) };
    let fg = if active { Color::BLACK } else { Color::WHITE.with_alpha(0.88 + 0.12 * lit) };
    row()
        .id(me)
        .size(36.0, 36.0)
        .radius(18.0)
        .center()
        .no_shrink()
        .bg(bg)
        .stroke(0.75, Color::WHITE.with_alpha(if active { 0.0 } else { 0.12 + 0.1 * lit }))
        .scale(press)
        .child(icon(glyph, 15.0, fg))
}

// song title, progress bar with times, and auto-hiding modern transport ([Shuffle] [Prev] [Play] [Next] [Repeat])
fn info_block<'a>(shell: &mut Shell, ui: &mut Ui, cw: f32, h: f32, controls_vis: f32) -> El<'a> {
    let song = shell.current.clone();
    let (title, from) = match &song {
        Some(s) => {
            let album = s.album.as_ref().map(|a| a.name.clone()).unwrap_or_default();
            let artists = s.artist_names();
            (s.title.clone(), if album.is_empty() { artists } else { format!("{album} - {artists}") })
        }
        None => (crate::i18n::tr_str("Nothing playing").to_string(), crate::i18n::tr_str("Pick a song").to_string()),
    };
    let pad_x = (cw * 0.11).clamp(36.0, 96.0);
    let title_size = (cw * 0.042).clamp(22.0, 34.0);
    let (position, duration) = (shell.position(), shell.duration());
    let progress = if duration > 0.0 { (position / duration) as f32 } else { 0.0 };

    let line = seek_line(shell, ui, progress);
    let times = time_row(position, duration);

    // move both title/seek and transport down in lockstep so the seek bar can never overlap the buttons mid-transition
    let idle_settle = 58.0 * (1.0 - controls_vis);
    let transport_alpha = (controls_vis * controls_vis).clamp(0.0, 1.0);
    let transport = transport_row(shell, ui).margin(8.0, 0.0, 0.0, 0.0).opacity(transport_alpha).offset(0.0, idle_settle + 10.0 * (1.0 - controls_vis));

    let info_id = id("fp-song-info");
    let info_lit = if song.is_some() { hover(ui, info_id) } else { 0.0 };
    let info_press = if song.is_some() { bounce(ui, info_id, 1.0, 0.985) } else { 1.0 };

    col()
        .w_full()
        .h_full()
        .justify_end()
        .pad(0.0, pad_x, h * 0.055, pad_x)
        .child(
            col()
                .w_full()
                .offset(0.0, idle_settle)
                .child(
                    row()
                        .id(info_id)
                        .align_end()
                        .gap(10.0)
                        .min_w(0.0)
                        .pad(4.0, 8.0, 4.0, 8.0)
                        .margin(-4.0, -8.0, -4.0, -8.0)
                        .radius(12.0)
                        .bg(Color::WHITE.with_alpha(0.09 * info_lit))
                        .scale(info_press)
                        .child_opt(super::module_theme::title_effect(shell, ui))
                        .child(text(title, bold(title_size, *TEXT).tracking(-0.045).lines(1)).min_w(0.0))
                        .child(text(from, font(14.0, Color::WHITE.with_alpha(0.65)).lines(1)).min_w(0.0).margin(0.0, 0.0, title_size * 0.14, 0.0)),
                )
                .child(line.margin(14.0, 0.0, 0.0, 0.0))
                .child(times.margin(4.0, 0.0, 0.0, 0.0)),
        )
        .child(transport)
}

// the seek line, thicker under the pointer and clicked anywhere along it to jump there
pub(super) fn seek_line<'a>(shell: &Shell, ui: &mut Ui, progress: f32) -> El<'a> {
    let seek = id("fp-seek");
    let progress = ui.scrub_fraction(seek).unwrap_or(progress);
    let thick = 4.0 + 2.0 * hover(ui, seek);
    let url = shell.current.as_ref().map(|song| shell.backend.downloads.song_cover(song)).unwrap_or_default();
    let accent = super::module_theme::accent(shell, &url);
    let anim = animations_enabled(&shell.settings);
    if let Some(effect) = shell.theme.seek(anim && shell.playing(), if anim { ui.time() } else { 0.0 }, progress, ui.dragging(seek), accent) {
        return div().id(seek).h(16.0).w_full().child(effect);
    }
    div().id(seek).h(16.0).w_full().child(
        div()
            .absolute(None, Some(0.0), Some(6.0), Some(0.0))
            .h(thick)
            .radius(thick * 0.5)
            .bg(Color::WHITE.with_alpha(0.28))
            .clip()
            .child(div().absolute(Some(0.0), None, Some(0.0), Some(0.0)).w_pct(progress.clamp(0.0, 1.0)).bg(accent)),
    )
}

// how far in the song is and how long it runs, at either end of the seek line
pub(super) fn time_row<'a>(position: f64, duration: f64) -> El<'a> {
    row()
        .justify_between()
        .child(text(clock(position), font(12.5, Color::WHITE.with_alpha(0.72))))
        .child(text(clock(duration), font(12.5, Color::WHITE.with_alpha(0.72))))
}

// shuffle, previous, play, next and repeat in one row, the shell answers their clicks by id
pub(super) fn transport_row<'a>(shell: &Shell, ui: &mut Ui) -> El<'a> {
    let shuf_btn = mode_pill_button(ui, id("fp-shuffle"), "shuffle", shell.shuffle);
    let rep_btn = mode_pill_button(ui, id("fp-repeat"),
    if shell.repeat == 1 { "repeatOne" } else { "repeat" },
    shell.repeat != 0);

    let prev_id = id("fp-prev");
    let next_id = id("fp-next");
    let play_id = id("fp-play");
    let (went_back, went_on) = (ui.clicked(prev_id), ui.clicked(next_id));
    let prev_glyph = skip_glyph(ui, prev_id, true, went_back, (24.0, 17.0), Color::WHITE);
    let prev = round_button(ui, prev_id, prev_glyph, 44.0);
    let next_glyph = skip_glyph(ui, next_id, false, went_on, (24.0, 17.0), Color::WHITE);
    let next = round_button(ui, next_id, next_glyph, 44.0);
    let pose = shell.theme.transport_motion(shell.player.theme_audio(), animations_enabled(&shell.settings));
    let play_glyph = play_glyph(ui, play_id, shell.playing(), (20.0, 24.0), Color::WHITE)
        .scale(pose.scale).offset(pose.x, pose.y).opacity(pose.opacity);
    let play = round_button(ui, play_id, play_glyph, 54.0);
    let themed_like = shell.current.is_some() && shell.theme.declares_action("like");
    row().justify_center().align_center().gap(if themed_like { 12.0 } else { 18.0 })
        .child(shuf_btn).child(prev).child(play).child(next).child(rep_btn)
        .child_if(themed_like, || {
            let pose = shell.theme.like_motion(false, animations_enabled(&shell.settings));
            row().offset(pose.x, pose.y).scale(pose.scale).opacity(pose.opacity)
                .child(mode_pill_button(ui, id("theme-fp-like"),
                    if shell.current_liked() { "heartFilled" } else { "heart" }, shell.current_liked()))
        })
}

// shuffle and repeat beside prev and next, no disc at rest, a soft disc on hover and a bright icon with a dot when on
pub(super) fn mode_pill_button<'a>(ui: &mut Ui, me: Id, name: &'static str, on: bool) -> El<'a> {
    let h = hover(ui, me);
    let press = bounce(ui, me, 1.08, 0.88);
    let fg = Color::WHITE.with_alpha(if on { 1.0 } else { 0.56 + 0.42 * h });
    row()
        .id(me)
        .size(38.0, 38.0)
        .radius(19.0)
        .center()
        .no_shrink()
        .bg(Color::WHITE.with_alpha(0.11 * h))
        .scale(press)
        .child(icon(name, 17.0, fg))
        .child_if(on, || div().absolute(None, None, Some(3.0), Some(17.0)).size(4.0, 4.0).radius(2.0).bg(Color::WHITE))
}

// a transport glyph on a disc that lights under the pointer and gives under a press
pub(super) fn round_button<'a>(ui: &mut Ui, me: Id, glyph: El<'a>, size: f32) -> El<'a> {
    let lit = hover(ui, me);
    let press = bounce(ui, me, 1.05, 0.90);
    row().id(me).size(size, size).radius(size * 0.5).center().no_shrink().bg(Color::WHITE.with_alpha(0.13 * lit)).scale(press).child(glyph)
}

// the volume on top, then the lyrics source and more buttons, and the queue button below, in the bottom right corner
fn corner_buttons<'a>(shell: &Shell, ui: &mut Ui, speaker: Option<El<'a>>) -> El<'a> {
    let more = id("fp-more");
    let queue = id("fp-queue");
    let source = id("fp-lyrics-src");
    let disc = |ui: &mut Ui, me, name: &'static str, on: bool| {
        let lit = hover(ui, me);
        let press = bounce(ui, me, 1.06, 0.92);
        row()
            .id(me)
            .size(36.0, 36.0)
            .radius(18.0)
            .center()
            .no_shrink()
            .bg(Color::WHITE.with_alpha(if on { 0.9 } else { 0.18 + 0.1 * lit }))
            .scale(press)
            .child(icon(name, 15.0, if on { Color::BLACK } else { Color::WHITE }))
    };
    let sleep_badge = shell.sleep_timer.badge();
    let sleep_id = id("fp-sleep-badge");
    let sleep_lit = hover(ui, sleep_id);
    let mut buttons = col()
        .w_full()
        .h_full()
        .justify_end()
        .align_end()
        .gap(10.0);
    if let Some(badge) = sleep_badge {
        buttons = buttons.child(
            row()
                .id(sleep_id)
                .h(30.0)
                .px(11.0)
                .gap(6.0)
                .radius(15.0)
                .align_center()
                .bg(Color::WHITE.with_alpha(0.20 + 0.12 * sleep_lit))
                .child(icon("clock", 13.0, Color::WHITE))
                .child(text(badge, bold(12.0, Color::WHITE))),
        );
    }
    if let Some(speaker) = speaker {
        buttons = buttons.child(speaker);
    }
    buttons
        .child(disc(ui, source, "lyrics", shell.lyrics_menu.is_some()))
        .child(disc(ui, more, "more", shell.sheet.is_open()))
        .child(row().gap(10.0).align_center().child(text("Queue", bold(15.0, Color::WHITE.with_alpha(0.7)))).child(disc(ui, queue, "queue", shell.queue_open)))
}

// seconds the way the player shows them, like 3 07
pub(super) fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
