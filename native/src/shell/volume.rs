// the full player's volume, a speaker disc that opens into a tall pill slider when it's tapped or dragged, with the level beside it

use super::Shell;
use crate::gfx::Color;
use crate::theme::{bold, ACCENT, SURFACE_HOVER, TEXT, TEXT_SECONDARY};
use crate::ui::{div, icon, id, row, sub, text, Curve, El, Id, Ui};
use crate::widgets::{bounce, hover};

// the folded disc is as wide as the corner buttons under it, and the open pill stands tall above them
const WIDTH: f32 = 36.0;
const OPEN_HEIGHT: f32 = 168.0;

// how long the pill stays open after the last touch before it folds back into the speaker
const FOLD_AFTER: f32 = 2.2;

// a drag on a steered phone's volume goes over this often, so it isn't a request every frame
const SEND_EVERY: f32 = 0.12;
// the dragged level stays on the slider this long after letting go, until the phone's own answer catches up
const HOLD_WANTED: f32 = 1.5;
// the device output page's flat bar
const BAR_HEIGHT: f32 = 22.0;
// one mouse wheel notch (48 scene units) nudges volume by 5%, while trackpads scale smoothly from the same unit
const WHEEL_NOTCH: f32 = 48.0;
const WHEEL_STEP: f32 = 0.05;
const WHEEL_MAX_DELTA: f32 = 0.15;
// how long after the last wheel tick before saving to disk and settling a steered phone
const WHEEL_SAVE_AFTER: f32 = 0.35;

pub(crate) struct VolumeUi {
    open: bool,
    touched_at: f32,
    // which ui frame last drew the pill, so closing and reopening the player folds it back without snapping on idle ticks
    drawn_frame: u64,
    // where the pointer and the volume were when a drag began on the folded speaker, so it nudges from there instead of jumping
    nudge: Option<(f32, f32)>,
    // the volume moved in this drag and gets saved once it's let go
    unsaved: bool,
    // the saved volume has been read once, after that this window's own changes win over late settings replies
    restored: bool,
    // where a steered phone's volume was dragged to, when it last went over, and how long to keep showing it
    wanted: Option<f32>,
    sent_at: f32,
    wanted_until: f32,
    // the device output page's bar moved in this drag, kept apart from the pill so neither settles the other's drag
    bar_unsaved: bool,
    // the bottom bar's horizontal slider drag state and pre-mute memory
    mini_unsaved: bool,
    // when the wheel last moved the volume, so saving and steered-phone settle wait until scrolling stops
    wheel_unsaved_at: Option<f32>,
    prev_volume: f32,
}

impl Default for VolumeUi {
    fn default() -> Self {
        Self {
            open: false,
            touched_at: 0.0,
            drawn_frame: 0,
            nudge: None,
            unsaved: false,
            restored: false,
            wanted: None,
            sent_at: 0.0,
            wanted_until: 0.0,
            bar_unsaved: false,
            mini_unsaved: false,
            wheel_unsaved_at: None,
            prev_volume: 0.7,
        }
    }
}

impl Shell {
    // the level saved last time comes back on the first settings that land
    pub(crate) fn restore_volume(&mut self) {
        if self.volume.restored {
            return;
        }
        self.volume.restored = true;
        self.player.set_volume(self.settings.player_volume as f32);
    }

    // the volume is the app's own, the same for every song, and it's kept with the settings for next launch
    pub(crate) fn save_volume(&mut self) {
        self.settings.player_volume = self.player.volume() as f64;
        self.backend.update_settings(self.settings.clone());
    }

    // the level the slider shows, a steered phone's when it says, otherwise this computer's
    pub(crate) fn shown_volume(&self) -> f32 {
        match self.steered().and_then(|r| r.volume) {
            Some(theirs) => self.volume.wanted.unwrap_or(theirs),
            None => self.player.volume(),
        }
    }

    // moves this computer's volume, or the steered phone's a few times a second while the drag goes on
    fn move_volume(&mut self, level: f32, now: f32) {
        if self.steered().and_then(|r| r.volume).is_none() {
            self.volume.wanted = None;
            self.player.set_volume(level);
            return;
        }
        self.volume.wanted = Some(level);
        self.volume.wanted_until = now + HOLD_WANTED;
        if now - self.volume.sent_at >= SEND_EVERY {
            self.volume.sent_at = now;
            self.backend.link_remote_set("volume", serde_json::json!(level));
        }
    }

    // a finished drag, the last spot goes to the phone, and this computer's own level is saved
    fn settle_volume(&mut self, now: f32) {
        self.volume.wheel_unsaved_at = None;
        match self.volume.wanted.filter(|_| self.steered().and_then(|r| r.volume).is_some()) {
            Some(level) => {
                self.volume.sent_at = now;
                self.volume.wanted_until = now + HOLD_WANTED;
                self.backend.link_remote_set("volume", serde_json::json!(level));
            }
            None => self.save_volume(),
        }
    }

    // nudges the volume when the wheel turns over a volume control, up for louder, down for quieter
    fn apply_wheel_volume(&mut self, scroll_y: f32, now: f32) {
        if scroll_y == 0.0 {
            return;
        }
        if now > self.volume.wanted_until {
            self.volume.wanted = None;
        }
        let cur = self.shown_volume();
        let next = wheel_volume(cur, scroll_y);
        if (next - cur).abs() > 1e-4 {
            self.move_volume(next, now);
            self.volume.wheel_unsaved_at = Some(now);
        }
    }
}

// maps vertical scroll delta (negative = wheel up) onto a clamped volume level
fn wheel_volume(current: f32, scroll_y: f32) -> f32 {
    let delta = (-scroll_y / WHEEL_NOTCH * WHEEL_STEP).clamp(-WHEEL_MAX_DELTA, WHEEL_MAX_DELTA);
    (current + delta).clamp(0.0, 1.0)
}

// saves a wheel-adjusted volume once scrolling pauses, even if the user already closed the sheet or full player
pub(super) fn flush_pending(shell: &mut Shell, now: f32) {
    if shell.volume.unsaved || shell.volume.bar_unsaved || shell.volume.mini_unsaved {
        return;
    }
    if let Some(at) = shell.volume.wheel_unsaved_at {
        if now - at >= WHEEL_SAVE_AFTER {
            shell.settle_volume(now);
        }
    } else if now > shell.volume.wanted_until {
        shell.volume.wanted = None;
    }
}

pub(super) fn has_pending_save(shell: &Shell) -> bool {
    shell.volume.wheel_unsaved_at.is_some()
}

// seconds until a debounced wheel volume change should save, so the event loop wakes once to persist it
pub(super) fn save_in(shell: &Shell, time: f32) -> Option<f32> {
    shell.volume.wheel_unsaved_at.map(|at| (WHEEL_SAVE_AFTER - (time - at)).max(0.05))
}

// the speaker or the open pill, plus the level as a percentage beside it while it's open
pub(super) fn control<'a>(shell: &mut Shell, ui: &mut Ui, animate: bool) -> El<'a> {
    let me = id("fp-volume");
    let now = ui.time();
    let pointer_y = ui.input.pointer.map(|p| p.1);
    let dragging = ui.dragging(me);
    let frame = ui.frame();
    let reopened = shell.volume.drawn_frame.wrapping_add(1) != frame;
    shell.volume.drawn_frame = frame;
    if reopened {
        shell.volume.open = false;
    }
    if ui.input.pressed && ui.hovered(me) {
        shell.volume.nudge = if shell.volume.open { None } else { pointer_y.map(|y| (y, shell.shown_volume())) };
        shell.volume.open = true;
    }
    if dragging {
        shell.volume.wheel_unsaved_at = None;
        if let Some(level) = dragged_level(ui, me, shell.volume.nudge, pointer_y) {
            if (level - shell.shown_volume()).abs() > 0.001 {
                shell.move_volume(level, now);
                shell.volume.unsaved = true;
            }
        }
    } else if shell.volume.unsaved {
        shell.volume.unsaved = false;
        shell.settle_volume(now);
    } else if ui.hovered(me) && ui.input.raw_scroll_y() != 0.0 {
        let scroll_y = ui.input.raw_scroll_y();
        shell.apply_wheel_volume(scroll_y, now);
        shell.volume.open = true;
        shell.volume.touched_at = now;
    } else if now > shell.volume.wanted_until {
        shell.volume.wanted = None;
    }
    if dragging || (shell.volume.open && ui.pointer_in(me)) {
        shell.volume.touched_at = now;
    }
    if shell.volume.open && !dragging && now - shell.volume.touched_at > FOLD_AFTER {
        shell.volume.open = false;
    }

    let level = shell.shown_volume();
    let t = ui.anim(sub(me, 20), if shell.volume.open { 1.0 } else { 0.0 }, if animate && !reopened { 0.34 } else { 0.0 }, Curve::Ios);
    let held = ui.anim(sub(me, 21), if dragging { 1.0 } else { 0.0 }, 0.2, Curve::Ease);
    let lit = hover(ui, me);
    let press = bounce(ui, me, 1.06, 0.92);
    let height = WIDTH + (OPEN_HEIGHT - WIDTH) * t;
    let speaker = if level <= 0.001 { "mute" } else { "volume" };

    let pill = div()
        .id(me)
        .capture_wheel()
        .size(WIDTH, height)
        .radius(WIDTH * 0.5)
        .no_shrink()
        .clip()
        .bg(Color::WHITE.with_alpha(0.18 + 0.1 * lit))
        .scale(press + (1.0 - press) * t)
        .child(div().absolute(None, Some(0.0), Some(0.0), Some(0.0)).h(height * level).bg(Color::WHITE.with_alpha((0.3 + 0.2 * held) * t)))
        .child_if(t < 0.99, || row().absolute(None, Some(0.0), Some(0.0), Some(0.0)).h(WIDTH).center().child(icon(speaker, 15.0, Color::WHITE.with_alpha(1.0 - t))));
    let percent = format!("{}%", (level * 100.0).round() as i32);
    row()
        .gap(10.0)
        .align_center()
        .child_if(t > 0.01, || text(percent, bold(15.0, Color::WHITE.with_alpha(0.7 * t))))
        .child(pill)
}

// the same volume as a flat bar on the device output page, the level goes right under the pointer
pub(super) fn bar<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let wrap_id = id("po-volume-wrap");
    let me = id("po-volume");
    let now = ui.time();
    if ui.dragging(me) {
        shell.volume.wheel_unsaved_at = None;
        let spot = ui.rect(me).zip(ui.input.pointer).map(|(r, (x, _))| ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0));
        if let Some(level) = spot.filter(|l| (l - shell.shown_volume()).abs() > 0.001) {
            shell.move_volume(level, now);
            shell.volume.bar_unsaved = true;
        }
    } else if shell.volume.bar_unsaved {
        shell.volume.bar_unsaved = false;
        shell.settle_volume(now);
    } else if (ui.hovered(me) || ui.hovered(wrap_id)) && ui.input.raw_scroll_y() != 0.0 {
        let scroll_y = ui.input.raw_scroll_y();
        shell.apply_wheel_volume(scroll_y, now);
    } else if now > shell.volume.wanted_until {
        shell.volume.wanted = None;
    }
    let level = shell.shown_volume();
    let lit = hover(ui, me);
    let speaker = if level <= 0.001 { "mute" } else { "volume" };
    row()
        .id(wrap_id)
        .capture_wheel()
        .w_full()
        .gap(10.0)
        .align_center()
        .child(icon(speaker, 14.0, Color::WHITE.with_alpha(0.7)))
        .child(
            div()
                .id(me)
                .grow(1.0)
                .h(BAR_HEIGHT)
                .radius(BAR_HEIGHT * 0.5)
                .clip()
                .bg(Color::WHITE.with_alpha(0.12 + 0.05 * lit))
                .child(div().absolute(Some(0.0), None, Some(0.0), Some(0.0)).w_pct(level).bg(Color::WHITE.with_alpha(0.85))),
        )
        .child(text(format!("{}%", (level * 100.0).round() as i32), bold(12.5, Color::WHITE.with_alpha(0.7))).w(38.0))
}

// true while the pill is open, so the corner buttons stay up around it
pub(super) fn is_open(shell: &Shell) -> bool {
    shell.volume.open
}

// compact horizontal mute button + slider for the docked bottom player bar
pub(super) fn mini<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let wrap_id = id("pill-volume-wrap");
    let mute_id = id("pill-mute");
    let bar_id = id("pill-volume");
    let now = ui.time();

    if ui.clicked(mute_id) {
        let cur = shell.shown_volume();
        let next = if cur <= 0.001 {
            shell.volume.prev_volume.clamp(0.1, 1.0)
        } else {
            shell.volume.prev_volume = cur;
            0.0
        };
        shell.move_volume(next, now);
        shell.settle_volume(now);
    } else if ui.dragging(bar_id) || ui.clicked(bar_id) {
        shell.volume.wheel_unsaved_at = None;
        if let (Some(r), Some((px, _))) = (ui.rect(bar_id), ui.input.pointer) {
            let level = ((px - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
            if (level - shell.shown_volume()).abs() > 0.001 {
                shell.move_volume(level, now);
                shell.volume.mini_unsaved = true;
            }
        }
    } else if shell.volume.mini_unsaved {
        shell.volume.mini_unsaved = false;
        shell.settle_volume(now);
    } else if (ui.hovered(mute_id) || ui.hovered(bar_id) || ui.hovered(wrap_id)) && ui.input.raw_scroll_y() != 0.0 {
        let scroll_y = ui.input.raw_scroll_y();
        shell.apply_wheel_volume(scroll_y, now);
    } else if now > shell.volume.wanted_until {
        shell.volume.wanted = None;
    }

    let level = shell.shown_volume().clamp(0.0, 1.0);
    let mute_lit = hover(ui, mute_id);
    let bar_lit = hover(ui, bar_id).max(if ui.dragging(bar_id) { 1.0 } else { 0.0 });
    let speaker = if level <= 0.001 { "mute" } else { "volume" };
    let track_h = 3.0 + 2.0 * bar_lit;

    row()
        .id(wrap_id)
        .capture_wheel()
        .gap(4.0)
        .align_center()
        .no_shrink()
        .child(
            row()
                .id(mute_id)
                .size(28.0, 28.0)
                .radius(8.0)
                .center()
                .no_shrink()
                .bg(SURFACE_HOVER.with_alpha(mute_lit))
                .child(icon(speaker, 14.0, TEXT_SECONDARY.lerp(*TEXT, mute_lit))),
        )
        .child(
            div()
                .id(bar_id)
                .w(72.0)
                .h(20.0)
                .no_shrink()
                .child(
                    div()
                        .absolute(Some((20.0 - track_h) * 0.5), Some(0.0), None, Some(0.0))
                        .h(track_h)
                        .radius(track_h * 0.5)
                        .bg(Color::WHITE.with_alpha(0.14))
                        .clip()
                        .child(
                            div()
                                .absolute(Some(0.0), None, Some(0.0), Some(0.0))
                                .w_pct(level)
                                .bg(ACCENT.with_alpha(0.88 + 0.12 * bar_lit)),
                        ),
                ),
        )
}

// seconds until an open pill folds itself away, so the event loop wakes for it
pub(super) fn fold_in(shell: &Shell, time: f32) -> Option<f32> {
    shell.volume.open.then(|| (FOLD_AFTER - (time - shell.volume.touched_at)).max(0.05))
}

// a drag that began on the folded speaker moves the level by how far it travels, one on the open pill puts it right under the pointer
fn dragged_level(ui: &Ui, me: Id, nudge: Option<(f32, f32)>, pointer_y: Option<f32>) -> Option<f32> {
    let y = pointer_y?;
    let level = match nudge {
        Some((from_y, from_level)) => from_level + (from_y - y) / OPEN_HEIGHT,
        None => {
            let r = ui.rect(me)?;
            (r.y + r.h - y) / r.h.max(1.0)
        }
    };
    Some(level.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_up_raises_and_wheel_down_lowers_by_five_percent_per_notch() {
        assert!((wheel_volume(0.5, -WHEEL_NOTCH) - 0.55).abs() < 1e-5);
        assert!((wheel_volume(0.5, WHEEL_NOTCH) - 0.45).abs() < 1e-5);
    }

    #[test]
    fn wheel_volume_scales_trackpads_smoothly_and_clamps_bursts_and_bounds() {
        // quarter-notch trackpad delta moves proportionally without jumping
        assert!((wheel_volume(0.5, -12.0) - 0.5125).abs() < 1e-5);
        // huge scroll burst is capped at WHEEL_MAX_DELTA per frame
        assert!((wheel_volume(0.5, -500.0) - (0.5 + WHEEL_MAX_DELTA)).abs() < 1e-5);
        assert!((wheel_volume(0.5, 500.0) - (0.5 - WHEEL_MAX_DELTA)).abs() < 1e-5);
        // clamped cleanly to [0.0, 1.0]
        assert_eq!(wheel_volume(0.98, -WHEEL_NOTCH), 1.0);
        assert_eq!(wheel_volume(0.02, WHEEL_NOTCH), 0.0);
    }
}
