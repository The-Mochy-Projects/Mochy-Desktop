// the small blurred copy of the player's cover or video, drawn behind the player and past the cover's edge, always plain quads and never a layer

use crate::gfx::{ImageId, Rect, Scene};
use crate::pages::artwork::CoverColumn;

// a square cover fills the window at this zoom so its own edges never show, and a video needs less since it's already wide
const COVER_ZOOM: f32 = 1.6;
// enough to push a film's black bars out of the window
const VIDEO_ZOOM: f32 = 1.4;

// a video this much wider than it is tall has real picture left past the square cover
const WIDE: f32 = 1.5;

// the flipped cover is gone by this much of the way from the cover's edge to the window's
const FLIP_END: f32 = 0.85;

#[derive(Clone, Copy)]
pub(super) struct SoftCover {
    pub image: ImageId,
    // the picture's width over its height before it was squeezed into the small texture
    pub aspect: f32,
}

impl SoftCover {
    // the part of the picture the cover shows
    pub fn cut(&self) -> [f32; 4] {
        middle_square(self.aspect)
    }

    fn is_wide(&self) -> bool {
        self.aspect >= WIDE
    }

    // fills the whole window, a video the right way round and a cover flipped so it never repeats the sharp one beside it
    pub fn behind(&self, scene: &mut Scene, w: f32, h: f32, alpha: f32) {
        let zoom = if self.is_wide() { VIDEO_ZOOM } else { COVER_ZOOM };
        let tall = (w / self.aspect).max(h) * zoom;
        let (u, v) = (0.5 * w / (tall * self.aspect), 0.5 * h / tall);
        let (left, right) = if self.is_wide() { (0.5 - u, 0.5 + u) } else { (0.5 + u, 0.5 - u) };
        scene.image_uv(self.image, Rect::new(0.0, 0.0, w, h), [left, 0.5 - v, right, 0.5 + v], 0.0, alpha);
    }

    // a cover that's already square
    pub fn square(image: ImageId) -> Self {
        Self { image, aspect: 1.0 }
    }

    // the picture carrying on past the cover's right edge and fading out, the rest of the frame for a video and the cover flipped over for anything else
    pub fn past_edge(&self, scene: &mut Scene, column: &CoverColumn, w: f32, alpha: f32) {
        let r = column.square;
        let [u0, v0, u1, v1] = self.cut();
        let (far, reach) = if self.is_wide() { (1.0, r.w * (1.0 - u1) / (u1 - u0)) } else { (u0, r.w) };
        let end = r.right() + reach.min((w - r.right()) * FLIP_END);
        let fade = [Some(((end, 0.0), (r.right(), 0.0))), None];
        let (foot, share) = column.foot();
        scene.image_uv_ramped(self.image, Rect::new(r.right(), r.y, reach, r.h), [u1, v0, far, v1], alpha, fade);
        scene.image_uv_ramped(self.image, Rect::new(r.right(), foot.y, reach, foot.h), [u1, v1, far, v1 - (v1 - v0) * share], alpha, fade);
    }
}

fn middle_square(aspect: f32) -> [f32; 4] {
    let (half_u, half_v) = (0.5 * (1.0 / aspect).min(1.0), 0.5 * aspect.min(1.0));
    [0.5 - half_u, 0.5 - half_v, 0.5 + half_u, 0.5 + half_v]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{LiveBackdrop, SoftBlur};
    use crate::gfx::{Color, Gpu, GpuPrefs, Renderer, TextSystem};
    use crate::pages::artwork::PLAYER_EDGE;

    const W: usize = 440;

    // a window with a 200 wide cover at its left, drawn from one frame and read back as pixels
    struct Rig {
        gpu: Gpu,
        text: TextSystem,
        renderer: Renderer,
        scene: Scene,
        source: LiveBackdrop,
        blur: SoftBlur,
        texture: Option<ImageId>,
    }

    impl Rig {
        fn new() -> Option<Self> {
            let gpu = Gpu::open_headless(&GpuPrefs::default()).ok()?;
            let text = TextSystem::new();
            let renderer = Renderer::new(&gpu, &text);
            let source = LiveBackdrop::default();
            source.enable(true);
            Some(Self { gpu, text, renderer, scene: Scene::new(), source, blur: SoftBlur::default(), texture: None })
        }

        fn draw(&mut self, frame: &[u8], fw: u32, fh: u32) -> Vec<u8> {
            self.draw_with(frame, fw, fh, |scene, soft, column| soft.past_edge(scene, column, W as f32, 1.0))
        }

        fn draw_with(&mut self, frame: &[u8], fw: u32, fh: u32, paint: impl FnOnce(&mut Scene, SoftCover, &CoverColumn)) -> Vec<u8> {
            self.blur.publish(&self.source, frame, fw, fh);
            let image = self.source.upload(&self.gpu, &mut self.renderer, &mut self.texture).unwrap();
            let column = CoverColumn::new(Rect::new(0.0, 0.0, 200.0, 300.0), PLAYER_EDGE);
            self.scene.begin(W as f32, 300.0, 1.0);
            self.scene.background = Color::BLACK;
            paint(&mut self.scene, SoftCover { image, aspect: self.source.aspect() }, &column);
            assert!(self.scene.layers.is_empty() && self.scene.backdrops.is_empty());
            self.renderer.render(&self.gpu, &mut self.scene, &mut self.text, W as u32, 300, None);
            self.renderer.read_pixels(&self.gpu).unwrap().2
        }
    }

    // upright stripes, one per colour
    fn stripes(w: usize, h: usize, colors: &[[u8; 3]]) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let [r, g, b] = colors[(i % w) * colors.len() / w];
                [r, g, b, 255]
            })
            .collect()
    }

    fn pixel(pixels: &[u8], x: usize, channel: usize) -> u8 {
        pixels[(100 * W + x) * 4 + channel]
    }

    #[test]
    fn a_cover_flips_at_its_edge_fades_out_and_keeps_its_texture() {
        let Some(mut rig) = Rig::new() else { return };
        let mut kept = None;
        for (channel, right) in [(2, [0, 0, 255]), (1, [0, 255, 0])] {
            let pixels = rig.draw(&stripes(128, 128, &[[255, 0, 0], right]), 128, 128);
            assert!(kept.is_none() || kept == rig.texture);
            kept = rig.texture;
            assert_eq!(pixel(&pixels, 190, channel), 0);
            assert!(pixel(&pixels, 206, channel) > 200);
            assert!(pixel(&pixels, 300, 0) > 20 && pixel(&pixels, 300, 0) < 100);
            assert_eq!(pixel(&pixels, 402, 0), 0);
        }
    }

    #[test]
    fn a_cover_still_fading_in_has_no_darker_corner() {
        let Some(mut rig) = Rig::new() else { return };
        let pixels = rig.draw_with(&stripes(128, 128, &[[255, 255, 255]]), 128, 128, |scene, soft, column| column.soft(scene, soft.image, soft.cut(), 0.5, false));
        let at = |x: usize, y: usize| pixels[(y * W + x) * 4];
        let whole = at(190, 60);
        assert!(whole > 100 && whole < 200);
        // along the bottom of the cover, through the corner and down into the reflection
        for (x, y) in [(40, 198), (160, 198), (167, 190), (169, 190), (190, 198), (190, 204), (100, 230)] {
            assert!(at(x, y).abs_diff(whole) <= 2, "{x} {y} is {} and not {whole}", at(x, y));
        }
        assert_eq!(at(40, 60), 0);
    }

    #[test]
    fn a_wide_video_carries_on_with_the_rest_of_its_frame() {
        let Some(mut rig) = Rig::new() else { return };
        // the cover shows the middle, so blue only ever sits past its right edge
        let pixels = rig.draw(&stripes(256, 144, &[[255, 0, 0], [0, 255, 0], [0, 255, 0], [0, 255, 0], [0, 0, 255]]), 256, 144);
        assert!(pixel(&pixels, 204, 1) > 100);
        assert!(pixel(&pixels, 225, 2) > 60);
        assert!((204..W).all(|x| pixel(&pixels, x, 0) == 0));
    }

    #[test]
    fn the_cut_is_always_the_square_the_cover_shows() {
        for aspect in [0.5625, 1.0, 16.0 / 9.0] {
            let [u0, v0, u1, v1] = middle_square(aspect);
            assert!(((u1 - u0) * aspect - (v1 - v0)).abs() < 1e-5);
            assert!(u0 >= 0.0 && v0 >= 0.0 && u1 <= 1.0 && v1 <= 1.0);
        }
    }
}
