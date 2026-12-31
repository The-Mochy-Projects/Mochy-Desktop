// the hero as a short banner, the cover feathered into the right side over its own blurred wash, for looks that pick it

use crate::gfx::{Color, Fill, ImageId, Rect, Scene};
use crate::ui::Painter;

// how much of the banner the cover takes, and how far in it feathers
const ART_SHARE: f32 = 0.48;
const FEATHER: f32 = 0.4;

// one card's cover at its strength in a slide, both cards are painted while one gives way to the other
pub(super) fn paint(p: &mut Painter<'_>, rect: Rect, (sharp, haze): (Option<ImageId>, Option<ImageId>), strength: f32, paper: Color) {
    if strength <= 0.003 {
        return;
    }
    if sharp.is_none() && haze.is_none() {
        p.scene.fill(rect, 0.0, Fill::Linear { from: (rect.x, rect.y), to: (rect.x, rect.bottom()), start: Color::WHITE.with_alpha(0.06 * strength), end: paper.with_alpha(0.0) });
        return;
    }
    let down = Some(((rect.x, rect.bottom()), (rect.x, rect.y + rect.h * 0.3)));
    if let Some(haze) = haze {
        p.scene.image_uv_ramped(haze, rect, [0.1, 0.1, 0.9, 0.7], 0.42 * strength, [down, None]);
    }
    let art = Rect::new(rect.right() - rect.w * ART_SHARE, rect.y, rect.w * ART_SHARE, rect.h);
    let side = Some(((art.x, art.y), (art.x + art.w * FEATHER, art.y)));
    let foot = Some(((art.x, art.bottom()), (art.x, art.bottom() - art.h * 0.4)));
    // the blurred copy keeps its place until the sharp one is all the way in
    if let Some(haze) = haze.filter(|_| sharp.is_none_or(|sharp| p.scene.arrived(sharp) < 1.0)) {
        p.scene.image_uv_ramped(haze, art, crop(art), 0.92 * strength, [side, foot]);
    }
    if let Some(sharp) = sharp {
        p.scene.image_uv_ramped(sharp, art, crop(art), 0.92 * strength, [side, foot]);
    }
}

// darker behind the words and gone into the page at the foot
pub(super) fn shade(scene: &mut Scene, rect: Rect, paper: Color) {
    let across = Fill::Linear { from: (rect.x, rect.y), to: (rect.x + rect.w * 0.72, rect.y), start: paper.with_alpha(0.72), end: paper.with_alpha(0.08) };
    scene.fill(rect, 0.0, across);
    let from = rect.y + rect.h * 0.5;
    scene.fill(Rect::new(rect.x, from, rect.w, rect.bottom() - from), 0.0, Fill::Linear { from: (rect.x, from), to: (rect.x, rect.bottom()), start: paper.with_alpha(0.0), end: paper });
}

// the part of a 16 by 9 cover that fills the room, kept to its upper half so faces stay in
fn crop(room: Rect) -> [f32; 4] {
    let (aspect, want) = (16.0 / 9.0, room.w / room.h.max(1.0));
    if want > aspect {
        let part = aspect / want;
        [0.0, (1.0 - part) * 0.3, 1.0, (1.0 - part) * 0.3 + part]
    } else {
        let part = want / aspect;
        [0.5 - part * 0.5, 0.0, 0.5 + part * 0.5, 1.0]
    }
}
