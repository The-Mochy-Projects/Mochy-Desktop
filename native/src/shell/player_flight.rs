// the mini player growing into the full one on a spring, its cover flying to where it ends up while the page behind sinks back

use super::Shell;
use crate::gfx::{Backdrop, Color, Rect, Scene};
use crate::ui::{Spring, Ui};
use std::f32::consts::PI;

// opening lands with the smallest bounce, and closing stops dead since a pill that bounces looks loose
const OPEN: (f32, f32) = (132.0, 0.84);
const CLOSE: (f32, f32) = (170.0, 1.0);

// how small, how round and how dark the page gets behind the player
const PAGE_SINK: f32 = 0.09;
const PAGE_ROUND: f32 = 30.0;
const PAGE_DIM: f32 = 0.5;

// the player's own sheet is rounder on its way than at either end
const SHEET_ROUND: f32 = 36.0;
// the cover rounds a little on its way too, and leads downwards so its path bends like something thrown
const COVER_ROUND: f32 = 18.0;
const COVER_BEND: f32 = 0.11;
// the pill's words and buttons are gone by here, before the cover grows over them
const PILL_GONE: f32 = 0.24;

const SHEET: Color = Color::hex(0x121214);
// about as see through as the pill, so the sheet takes over from it unseen
const PILL_TINT: f32 = 0.42;
// from here on the sheet hides whatever is behind it
const SOLID: f32 = 0.16;

// where the pill's pieces sat the last time it was at rest
#[derive(Clone, Copy)]
pub(super) struct Spots {
    pub body: Rect,
    pub cover: Rect,
}

// one frame of the way between the pill at 0 and the full player at 1
#[derive(Clone, Copy)]
pub(super) struct Flight {
    pub t: f32,
    from: Spots,
    size: (f32, f32),
}

// steps the spring for this frame and says how far open the player is
pub(super) fn step(spring: &mut Spring, ui: &mut Ui, open: bool, animate: bool) -> f32 {
    let target = if open { 1.0 } else { 0.0 };
    if !animate {
        *spring = Spring::at(target);
        return target;
    }
    let (stiffness, ratio) = if open { OPEN } else { CLOSE };
    if !spring.settled(target) {
        spring.step(target, stiffness, ratio, ui.dt());
        ui.keep_moving();
    }
    spring.x.max(0.0)
}

// how far inside the sheet the page stops being drawn, so a blur along its edge still finds the page there
const UNDER_SHEET: f32 = 40.0;

// draws the page shrunk back into the window with round corners, or as it is while the player is away, and leaves out what the player hides
pub(super) fn sunk(scene: &mut Scene, t: f32, hidden: Option<Rect>, draw: impl FnOnce(&mut Scene)) {
    if t <= 0.001 {
        return draw(scene);
    }
    let window = Rect::new(0.0, 0.0, scene.width(), scene.height());
    let t = t.min(1.0);
    scene.cover_next(hidden);
    scene.fill(window, 0.0, Color::BLACK);
    scene.push_transform(1.0 - PAGE_SINK * t, (window.w * 0.5, window.h * 0.5), (0.0, 0.0));
    scene.push_clip(window, PAGE_ROUND * (t * 4.0).min(1.0));
    draw(scene);
    scene.fill(window, 0.0, Color::BLACK.with_alpha(PAGE_DIM * t));
    scene.pop_clip();
    scene.pop_transform();
    scene.cover_next(None);
}

impl Flight {
    pub fn new(shell: &Shell, t: f32, bar: Rect, size: (f32, f32)) -> Self {
        let body = shell.pill_rect.unwrap_or(bar);
        let inset = body.h * 0.15;
        let cover = shell.pill_cover.unwrap_or(Rect::new(body.x + inset, body.y + inset, body.h - inset * 2.0, body.h - inset * 2.0));
        Self { t, from: Spots { body, cover }, size }
    }

    pub fn landed(&self) -> bool {
        self.t > 0.999
    }

    // the sheet the player lives in, from the pill's own box to the whole window
    pub fn sheet(&self) -> (Rect, f32) {
        let (t, from) = (self.t.min(1.0), self.from.body);
        let round = from.h * 0.5 * (1.0 - t) + SHEET_ROUND * (PI * t).sin();
        (between(from, Rect::new(0.0, 0.0, self.size.0, self.size.1), t), round)
    }

    // the part of the window nothing behind the sheet can show through, none while it's still see through
    pub fn hides(&self) -> Option<Rect> {
        let (rect, round) = self.sheet();
        let inset = UNDER_SHEET + round * 0.3;
        (self.t >= SOLID && rect.w > inset * 2.0 && rect.h > inset * 2.0).then(|| Rect::new(rect.x + inset, rect.y + inset, rect.w - inset * 2.0, rect.h - inset * 2.0))
    }

    // the sheet's own colour, frosted like the pill for the first moments and solid before it gets big enough for a blur to cost anything
    pub fn paint_sheet(&self, scene: &mut Scene) {
        let (rect, round) = self.sheet();
        let solid = ramp(0.0, SOLID, self.t);
        if solid < 1.0 {
            scene.backdrop(Backdrop::blur(rect, 40.0).radius(round).saturation(1.8));
        }
        scene.fill(rect, round, SHEET.with_alpha(PILL_TINT + (1.0 - PILL_TINT) * solid));
    }

    // where the cover is on its way to rest, how round it is, and how far it has melted into the player
    pub fn cover(&self, rest: Rect, rest_round: f32) -> (Rect, f32, f32) {
        if self.landed() && self.t <= 1.0 {
            return (rest, rest_round, 1.0);
        }
        let (t, from) = (self.t, self.from.cover);
        // it swings back in before landing, so a cover that ends at the window's edge never shows a gap there
        let lean = COVER_BEND * (PI * (t / 0.7).clamp(0.0, 1.0)).sin();
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let side = mix(from.w, rest.w, t);
        let x = mix(from.x, rest.x, t);
        let y = mix(from.y, rest.y, t) + lean * rest.h * 0.5;
        let along = t.clamp(0.0, 1.0);
        let round = mix(9.0, rest_round, along) + COVER_ROUND * (PI * along).sin();
        (Rect::new(x, y, side, side), round, ramp(0.22, 0.72, along))
    }

    // the shadow under a cover in the air, gone again once it's down
    pub fn cover_shadow(&self, scene: &mut Scene, rect: Rect, round: f32) {
        let lift = (PI * self.t.clamp(0.0, 1.0)).sin();
        if lift > 0.01 {
            scene.soft(rect.translate(0.0, rect.h * 0.05), round, 40.0, Color::BLACK.with_alpha(0.45 * lift));
        }
    }

    // fades and lifts what's drawn until settle into place, for the parts of the player the pill has nothing to turn into
    pub fn rise(&self, scene: &mut Scene, start: f32, end: f32, from: f32) {
        let shown = ramp(start, end, self.t);
        scene.push_transform(1.0, (0.0, 0.0), (0.0, from * (1.0 - shown)));
        scene.push_opacity(shown);
    }

    pub fn settle(&self, scene: &mut Scene) {
        scene.pop_opacity();
        scene.pop_transform();
    }

    // the pill's own words and buttons riding the sheet for the first moments, so it's the pill that opens and not something over it
    pub fn carry_pill(&self, scene: &mut Scene, rest: Rect) -> bool {
        let shown = 1.0 - ramp(0.0, PILL_GONE, self.t);
        if shown <= 0.0 {
            return false;
        }
        // they stay right beside the cover while it grows
        let (cover, from) = (self.cover(rest, 0.0).0, self.from.cover);
        scene.push_transform(1.0, (0.0, 0.0), (cover.right() - from.right(), (cover.y + cover.h * 0.5) - (from.y + from.h * 0.5)));
        scene.push_opacity(shown);
        true
    }
}

fn between(a: Rect, b: Rect, t: f32) -> Rect {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Rect::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.w, b.w), mix(a.h, b.h))
}

// 0 before from, 1 after to, and soft at both ends
fn ramp(from: f32, to: f32, t: f32) -> f32 {
    let t = ((t - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flight(t: f32) -> Flight {
        let spots = Spots { body: Rect::new(400.0, 24.0, 480.0, 48.0), cover: Rect::new(407.0, 32.0, 32.0, 32.0) };
        Flight { t, from: spots, size: (1300.0, 838.0) }
    }

    #[test]
    fn it_leaves_from_the_pill_and_lands_on_the_window() {
        let rest = Rect::new(0.0, 0.0, 617.0, 617.0);
        assert_eq!(flight(0.0).sheet().0, Rect::new(400.0, 24.0, 480.0, 48.0));
        assert_eq!(flight(0.0).cover(rest, 0.0).0, Rect::new(407.0, 32.0, 32.0, 32.0));
        assert_eq!(flight(1.0).sheet(), (Rect::new(0.0, 0.0, 1300.0, 838.0), SHEET_ROUND * PI.sin()));
        assert_eq!(flight(1.0).cover(rest, 0.0), (rest, 0.0, 1.0));
    }

    #[test]
    fn the_cover_never_leaves_its_sheet_on_the_way() {
        let rest = Rect::new(0.0, 0.0, 617.0, 617.0);
        for step in 0..=100 {
            let flight = flight(step as f32 / 100.0);
            let (sheet, cover) = (flight.sheet().0, flight.cover(rest, 0.0).0);
            assert!(cover.x > sheet.x - 1.0 && cover.y > sheet.y - 1.0 && cover.bottom() < sheet.bottom() + 60.0, "at {step}");
        }
    }
}
