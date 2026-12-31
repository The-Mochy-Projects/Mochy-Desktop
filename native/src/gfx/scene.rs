// one frame's drawing, recorded in order so the renderer can plan every pass before it touches the gpu

use super::geom::{Color, Rect};
use super::renderer::ImageId;
use super::runtime::ShaderEffect;
use super::text::{GlyphSlot, TextStyle, TextSystem};

pub(crate) const KIND_SOLID: f32 = 0.0;
pub(crate) const KIND_LINEAR: f32 = 1.0;
pub(crate) const KIND_RADIAL: f32 = 2.0;
pub(crate) const KIND_RADIAL_EASED: f32 = 3.0;
pub(crate) const KIND_IMAGE: f32 = 4.0;
pub(crate) const KIND_GLYPH: f32 = 5.0;
pub(crate) const KIND_COLOR_GLYPH: f32 = 6.0;
pub(crate) const KIND_GLYPH_SWEEP: f32 = 7.0;
pub(crate) const KIND_IMAGE_RAMP: f32 = 8.0;

// far enough out that no clip never cuts anything, near enough that f32 keeps its precision
const NO_CLIP: [f32; 4] = [-1.0e6, -1.0e6, 1.0e6, 1.0e6];

// one instance for quad.wgsl, everything in physical pixels
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Quad {
    pub rect: [f32; 4],
    pub radii: [f32; 4],
    pub color: [f32; 4],
    pub color2: [f32; 4],
    pub grad: [f32; 4],
    pub uv: [f32; 4],
    pub clip: [f32; 4],
    // kind, border width, clip radius, feather
    pub params: [f32; 4],
    // the whole rounded shape it's clipped to, which stays round where it was round even when clip only leaves part of it
    pub round: [f32; 4],
}

// what can show, and the rounded shape its corners follow
#[derive(Clone, Copy)]
struct Clip {
    rect: [f32; 4],
    round: [f32; 4],
    radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum Fill {
    Solid(Color),
    // a straight blend between two points, in scene units
    Linear { from: (f32, f32), to: (f32, f32), start: Color, end: Color },
    // an ellipse fading from inner at its centre to outer at its edge, and eased is the phone's no visible edge falloff
    Radial { center: (f32, f32), radius: (f32, f32), inner: Color, outer: Color, eased: bool },
}

impl From<Color> for Fill {
    fn from(c: Color) -> Self {
        Fill::Solid(c)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuadTex {
    None,
    Image(ImageId),
    GlyphMask,
    GlyphColor,
}

pub(crate) enum Cmd {
    Quads { start: u32, end: u32, tex: QuadTex },
    PushLayer(usize),
    PopLayer,
    Backdrop(usize),
    ShaderFill(usize),
}

// fades whatever it's on from one alpha to another along a line, like dst-in with a gradient on android
#[derive(Clone, Copy, Debug)]
pub struct Mask {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub alpha_from: f32,
    pub alpha_to: f32,
    pub eased: bool,
}

impl Mask {
    pub fn linear(from: (f32, f32), to: (f32, f32), alpha_from: f32, alpha_to: f32) -> Self {
        Self { from, to, alpha_from, alpha_to, eased: false }
    }

    pub fn eased(mut self) -> Self {
        self.eased = true;
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub enum GlowMode {
    // a soft copy in the glow colour underneath, like a text shadow
    Under,
    // the soft copy added on top, light that spills over what's around it
    Add,
    // only what's brighter than the threshold blurs and adds back, for neon text and bright covers
    Bloom { threshold: f32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub radius: f32,
    pub color: Color,
    pub offset: (f32, f32),
    // how hard the glow's alpha is pushed, thin text has little to blur so a gain above one keeps its glow visible
    pub strength: f32,
    pub mode: GlowMode,
}

impl Glow {
    pub fn under(color: Color, radius: f32) -> Self {
        Self { radius, color, offset: (0.0, 0.0), strength: 1.0, mode: GlowMode::Under }
    }

    pub fn add(color: Color, radius: f32) -> Self {
        Self { mode: GlowMode::Add, ..Self::under(color, radius) }
    }

    pub fn bloom(radius: f32, threshold: f32) -> Self {
        Self { mode: GlowMode::Bloom { threshold }, ..Self::under(Color::WHITE, radius) }
    }

    pub fn offset(mut self, dx: f32, dy: f32) -> Self {
        self.offset = (dx, dy);
        self
    }

    pub fn strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }
}

// a group drawn into its own picture first, then put back with effects, like a compose graphics layer
#[derive(Clone)]
pub struct Layer {
    pub bounds: Rect,
    pub opacity: f32,
    pub blur: f32,
    pub shader: Option<ShaderEffect>,
    pub glow: Option<Glow>,
    pub radii: [f32; 4],
    pub mask: Option<Mask>,
    pub scale: f32,
    pub translate: (f32, f32),
    pub saturation: f32,
    pub brightness: f32,
    // active clip rect in physical pixels when this layer opened, so clipped layers only allocate what can show
    pub(crate) clip: [f32; 4],
}

impl Layer {
    pub fn new(bounds: Rect) -> Self {
        Self {
            bounds,
            opacity: 1.0,
            blur: 0.0,
            shader: None,
            glow: None,
            radii: [0.0; 4],
            mask: None,
            scale: 1.0,
            translate: (0.0, 0.0),
            saturation: 1.0,
            brightness: 1.0,
            clip: NO_CLIP,
        }
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn blur(mut self, radius: f32) -> Self {
        self.blur = radius;
        self
    }

    pub fn shader(mut self, effect: ShaderEffect) -> Self {
        self.shader = Some(effect);
        self
    }

    pub fn glow(mut self, glow: Glow) -> Self {
        self.glow = Some(glow);
        self
    }

    pub fn radius(mut self, r: f32) -> Self {
        self.radii = [r; 4];
        self
    }

    pub fn mask(mut self, mask: Mask) -> Self {
        self.mask = Some(mask);
        self
    }

    pub fn scale(mut self, s: f32) -> Self {
        self.scale = s;
        self
    }

    pub fn translate(mut self, dx: f32, dy: f32) -> Self {
        self.translate = (dx, dy);
        self
    }

    pub fn saturation(mut self, s: f32) -> Self {
        self.saturation = s;
        self
    }

    pub fn brightness(mut self, b: f32) -> Self {
        self.brightness = b;
        self
    }
}

// which edge a progressive blur is strongest at
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug)]
pub enum BackdropBlur {
    Gaussian(f32),
    // sharp at one end, growing to radius at the other, full strength ramp of the way along
    Progressive { radius: f32, toward: Edge, ramp: f32 },
}

// glass, whatever is already drawn under rect blurred and adjusted, then clipped to the rounded shape
#[derive(Clone)]
pub struct Backdrop {
    pub rect: Rect,
    pub radii: [f32; 4],
    pub blur: BackdropBlur,
    pub saturation: f32,
    pub brightness: f32,
    pub opacity: f32,
    pub mask: Option<Mask>,
    pub shader: Option<ShaderEffect>,
    // the clip it was recorded under, in physical pixels, so it never shows past what's around it
    pub(crate) clip: [f32; 4],
}

// one glyph of a line for code that draws text a glyph at a time, with its byte in the text, its wrapped line, where it sits and how far it advances
pub struct GlyphAt {
    pub start: usize,
    pub line: usize,
    pub left: f32,
    pub advance: f32,
}

// how that glyph is drawn, its colour or a sweep to another colour across a stretch of x in text units, lifted by dy and grown by scale
#[derive(Clone, Copy)]
pub struct GlyphLook {
    pub color: Color,
    pub sweep: Option<(f32, f32, Color)>,
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
}

impl GlyphLook {
    pub fn plain(color: Color) -> Self {
        Self { color, sweep: None, dx: 0.0, dy: 0.0, scale: 1.0 }
    }
}

// a shader used as paint, with the clip and opacity it was recorded under
pub(crate) struct ShaderFill {
    pub rect: Rect,
    pub effect: ShaderEffect,
    pub resolution: f32,
    pub clip: [f32; 4],
    pub clip_radius: f32,
    pub opacity: f32,
}

impl Backdrop {
    pub fn blur(rect: Rect, radius: f32) -> Self {
        Self {
            rect,
            radii: [0.0; 4],
            blur: BackdropBlur::Gaussian(radius),
            saturation: 1.0,
            brightness: 1.0,
            opacity: 1.0,
            mask: None,
            shader: None,
            clip: NO_CLIP,
        }
    }

    pub fn progressive(rect: Rect, radius: f32, toward: Edge) -> Self {
        Self { blur: BackdropBlur::Progressive { radius, toward, ramp: 1.0 }, ..Self::blur(rect, 0.0) }
    }

    pub fn ramp(mut self, ramp: f32) -> Self {
        if let BackdropBlur::Progressive { ramp: r, .. } = &mut self.blur {
            *r = ramp;
        }
        self
    }

    pub fn radius(mut self, r: f32) -> Self {
        self.radii = [r; 4];
        self
    }

    pub fn saturation(mut self, s: f32) -> Self {
        self.saturation = s;
        self
    }

    pub fn brightness(mut self, b: f32) -> Self {
        self.brightness = b;
        self
    }

    pub fn opacity(mut self, o: f32) -> Self {
        self.opacity = o;
        self
    }

    pub fn mask(mut self, mask: Mask) -> Self {
        self.mask = Some(mask);
        self
    }

    pub fn shader(mut self, effect: ShaderEffect) -> Self {
        self.shader = Some(effect);
        self
    }
}

// a move and uniform scale in physical pixels, p becomes p * s + t
#[derive(Clone, Copy, Debug)]
struct Xf {
    s: f32,
    tx: f32,
    ty: f32,
}

impl Xf {
    const IDENTITY: Xf = Xf { s: 1.0, tx: 0.0, ty: 0.0 };

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.s + self.tx, y * self.s + self.ty)
    }

    fn rect(&self, r: [f32; 4]) -> [f32; 4] {
        let (x, y) = self.point(r[0], r[1]);
        [x, y, r[2] * self.s, r[3] * self.s]
    }
}

pub struct Scene {
    pub background: Color,
    pub(crate) scale: f32,
    pub(crate) quads: Vec<Quad>,
    pub(crate) cmds: Vec<Cmd>,
    pub(crate) layers: Vec<Layer>,
    pub(crate) backdrops: Vec<Backdrop>,
    pub(crate) fills: Vec<ShaderFill>,
    width: f32,
    height: f32,
    clips: Vec<Clip>,
    transforms: Vec<Xf>,
    opacities: Vec<f32>,
    open_layers: usize,
    fades: Vec<(ImageId, f32)>,
    // the box of the window that something solid is about to cover, in physical pixels
    covered: Option<[f32; 4]>,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    pub fn new() -> Self {
        Self {
            background: Color::BLACK,
            scale: 1.0,
            quads: Vec::new(),
            cmds: Vec::new(),
            layers: Vec::new(),
            backdrops: Vec::new(),
            fills: Vec::new(),
            width: 0.0,
            height: 0.0,
            clips: Vec::new(),
            transforms: Vec::new(),
            opacities: Vec::new(),
            open_layers: 0,
            fades: Vec::new(),
            covered: None,
        }
    }

    // starts a new frame, keeping the allocations from the last one
    pub fn begin(&mut self, width: f32, height: f32, scale: f32) {
        self.width = width;
        self.height = height;
        self.scale = scale;
        self.quads.clear();
        self.cmds.clear();
        self.layers.clear();
        self.backdrops.clear();
        self.fills.clear();
        self.clips.clear();
        self.transforms.clear();
        self.opacities.clear();
        self.open_layers = 0;
        self.covered = None;
    }

    // releases recorded draw buffers while hidden so peak frame capacity returns to the os
    pub fn trim_background(&mut self) {
        self.quads.clear();
        self.quads.shrink_to_fit();
        self.cmds.clear();
        self.cmds.shrink_to_fit();
        self.layers.clear();
        self.layers.shrink_to_fit();
        self.backdrops.clear();
        self.backdrops.shrink_to_fit();
        self.fills.clear();
        self.fills.shrink_to_fit();
        self.clips.clear();
        self.clips.shrink_to_fit();
        self.transforms.clear();
        self.transforms.shrink_to_fit();
        self.opacities.clear();
        self.opacities.shrink_to_fit();
        self.open_layers = 0;
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    // what's drawn next is measured in units this much bigger, sharp at its new size, until it's zoomed back
    pub fn zoom(&mut self, by: f32) {
        self.scale *= by;
        self.width /= by;
        self.height /= by;
    }

    pub fn fill(&mut self, rect: Rect, radius: f32, fill: impl Into<Fill>) {
        self.fill_corners(rect, [radius; 4], fill);
    }

    pub fn fill_corners(&mut self, rect: Rect, radii: [f32; 4], fill: impl Into<Fill>) {
        let quad = self.shape_quad(rect, radii, fill.into(), 0.0, 0.0);
        self.push_quad(quad, QuadTex::None);
    }

    pub fn stroke(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        let quad = self.shape_quad(rect, [radius; 4], Fill::Solid(color), width, 0.0);
        self.push_quad(quad, QuadTex::None);
    }

    // a rounded rect with an edge this soft, a drop shadow that costs one quad instead of a blur pass
    pub fn soft(&mut self, rect: Rect, radius: f32, feather: f32, color: Color) {
        let quad = self.shape_quad(rect, [radius; 4], Fill::Solid(color), 0.0, feather);
        self.push_quad(quad, QuadTex::None);
    }

    pub fn image(&mut self, image: ImageId, rect: Rect, radius: f32, opacity: f32) {
        self.image_uv(image, rect, [0.0, 0.0, 1.0, 1.0], radius, opacity);
    }

    // draws a sub-region of an image (or flips it vertically by passing v0 > v1, for the blurred cover reflection)
    pub fn image_uv(&mut self, image: ImageId, rect: Rect, uv: [f32; 4], radius: f32, opacity: f32) {
        self.picture(image, rect, uv, radius, opacity, 0.0);
    }

    pub fn image_rotated(&mut self, image: ImageId, rect: Rect, rotation: f32, opacity: f32) {
        self.picture(image, rect, [0.0, 0.0, 1.0, 1.0], 0.0, opacity, rotation);
    }

    // a rounded picture leaning over by a few degrees, like covers fanned out on a table
    pub fn image_tilted(&mut self, image: ImageId, rect: Rect, radius: f32, rotation: f32, opacity: f32) {
        self.picture(image, rect, [0.0, 0.0, 1.0, 1.0], radius, opacity, rotation);
    }

    // covers that only just arrived, and how strong each is drawn for now
    pub fn set_fades(&mut self, fades: Vec<(ImageId, f32)>) {
        self.fades = fades;
    }

    // 1 for everything that has been here a while
    pub fn arrived(&self, image: ImageId) -> f32 {
        self.fades.iter().find(|(id, _)| *id == image).map_or(1.0, |(_, along)| *along)
    }

    fn picture(&mut self, image: ImageId, rect: Rect, uv: [f32; 4], radius: f32, opacity: f32, rotation: f32) {
        let opacity = opacity * self.arrived(image);
        let s = self.scale;
        let clip = self.clip();
        let quad = Quad {
            rect: rect.scaled(s).xywh(),
            radii: [radius * s; 4],
            color: [opacity, opacity, opacity, opacity],
            color2: [0.0; 4],
            grad: [rotation, 0.0, 0.0, 0.0],
            uv,
            clip: clip.rect,
            params: [KIND_IMAGE, 0.0, clip.radius, 0.0],
            round: clip.round,
        };
        self.push_quad(quad, QuadTex::Image(image));
    }

    // an image faded in along up to two ramps, each from a point where it's clear to one where it's whole (scene units)
    pub fn image_ramped(&mut self, image: ImageId, rect: Rect, opacity: f32, ramps: [Option<((f32, f32), (f32, f32))>; 2]) {
        self.image_uv_ramped(image, rect, [0.0, 0.0, 1.0, 1.0], opacity, ramps);
    }

    // the same over a sub-region of the image, flipped when u0 > u1 or v0 > v1, like the player's mirrored cover
    pub fn image_uv_ramped(&mut self, image: ImageId, rect: Rect, uv: [f32; 4], opacity: f32, ramps: [Option<((f32, f32), (f32, f32))>; 2]) {
        self.ramped(image, rect, uv, opacity, ramps, false);
    }

    // the same picture, whole wherever either ramp is, so a corner two edges share is drawn once
    pub fn image_uv_joined(&mut self, image: ImageId, rect: Rect, uv: [f32; 4], opacity: f32, ramps: [((f32, f32), (f32, f32)); 2]) {
        self.ramped(image, rect, uv, opacity, ramps.map(Some), true);
    }

    fn ramped(&mut self, image: ImageId, rect: Rect, uv: [f32; 4], opacity: f32, ramps: [Option<((f32, f32), (f32, f32))>; 2], joined: bool) {
        let opacity = opacity * self.arrived(image);
        let s = self.scale;
        let clip = self.clip();
        let points = |r: Option<((f32, f32), (f32, f32))>| r.map_or([0.0; 4], |(a, b)| [a.0 * s, a.1 * s, b.0 * s, b.1 * s]);
        let quad = Quad {
            rect: rect.scaled(s).xywh(),
            radii: [0.0; 4],
            color: [opacity; 4],
            color2: points(ramps[1]),
            grad: points(ramps[0]),
            uv,
            clip: clip.rect,
            params: [KIND_IMAGE_RAMP, f32::from(u8::from(joined)), clip.radius, 0.0],
            round: clip.round,
        };
        self.push_quad(quad, QuadTex::Image(image));
    }

    // lays the text out (cached), draws it with its top-left at x, y, and says how big it came out
    pub fn text(&mut self, text: &mut TextSystem, s: &str, x: f32, y: f32, style: &TextStyle) -> (f32, f32) {
        let scale = self.scale;
        let laid = text.layout(s, style, scale);
        let ox = (x * scale).round() as i32;
        let oy = (y * scale).round() as i32;
        let color = style.color.premul();
        let clip = self.clip();
        let (mask_size, color_size) = (text.mask_size() as f32, text.color_size() as f32);
        for g in &laid.glyphs {
            let Some(slot) = text.glyph(g.key) else { continue };
            // extend 0.5px into the glyph's zeroed atlas border so scaled or subpixel glyphs feather cleanly instead of clipping at the quad edge
            let gx = (ox + g.x + slot.left) as f32 - 0.5;
            let gy = (oy + g.y - slot.top) as f32 - 0.5;
            let (w, h) = (slot.w as f32 + 1.0, slot.h as f32 + 1.0);
            let atlas = if slot.color { color_size } else { mask_size };
            let (u, v) = ((slot.x as f32 - 0.5) / atlas, (slot.y as f32 - 0.5) / atlas);
            let quad = Quad {
                rect: [gx, gy, w, h],
                radii: [0.0; 4],
                color: if slot.color { [style.color.a; 4] } else { color },
                color2: [0.0; 4],
                grad: [0.0; 4],
                uv: [u, v, u + w / atlas, v + h / atlas],
                clip: clip.rect,
                params: [if slot.color { KIND_COLOR_GLYPH } else { KIND_GLYPH }, 0.0, clip.radius, 0.0],
                round: clip.round,
            };
            self.push_quad(quad, if slot.color { QuadTex::GlyphColor } else { QuadTex::GlyphMask });
        }
        (laid.width, laid.height)
    }

    // text drawn a glyph at a time with look deciding each one's colour, sweep, lift and growth, which is the lyrics' karaoke
    pub fn text_glyphs(&mut self, text: &mut TextSystem, s: &str, x: f32, y: f32, style: &TextStyle, mut look: impl FnMut(&GlyphAt) -> GlyphLook) -> (f32, f32) {
        let scale = self.scale;
        let laid = text.layout(s, style, scale);
        let (ox, oy) = ((x * scale).round(), (y * scale).round());
        let clip = self.clip();
        let mask_size = text.mask_size() as f32;
        for g in &laid.glyphs {
            let at = GlyphAt { start: g.start, line: g.line, left: g.left, advance: g.advance };
            let wanted = look(&at);
            // colour glyphs (emoji) can't be tinted or swept, so they keep the plain path's look
            let Some(slot) = text.glyph(g.key).filter(|slot| !slot.color) else { continue };
            let (w, h) = (slot.w as f32 + 1.0, slot.h as f32 + 1.0);
            let (gx, gy) = (ox + (g.x + slot.left) as f32 - 0.5, oy + (g.y - slot.top) as f32 - 0.5);
            // grown about the middle of its advance on the baseline, then moved
            let (px, py) = (ox + (g.left + g.advance * 0.5) * scale, oy + g.y as f32);
            let k = wanted.scale;
            let rect = [px + (gx - px) * k + wanted.dx * scale, py + (gy - py) * k + wanted.dy * scale, w * k, h * k];
            let (u, v) = ((slot.x as f32 - 0.5) / mask_size, (slot.y as f32 - 0.5) / mask_size);
            let (kind, color2, grad) = match wanted.sweep {
                Some((from, to, end)) => (KIND_GLYPH_SWEEP, end.premul(), [ox + from * scale, 0.0, ox + to * scale, 0.0]),
                None => (KIND_GLYPH, [0.0; 4], [0.0; 4]),
            };
            let quad = Quad {
                rect,
                radii: [0.0; 4],
                color: wanted.color.premul(),
                color2,
                grad,
                uv: [u, v, u + w / mask_size, v + h / mask_size],
                clip: clip.rect,
                params: [kind, 0.0, clip.radius, 0.0],
                round: clip.round,
            };
            self.push_quad(quad, QuadTex::GlyphMask);
        }
        (laid.width, laid.height)
    }

    pub fn push_clip(&mut self, rect: Rect, radius: f32) {
        let outer = self.clip().rect;
        let xf = self.xf();
        let r = xf.rect(rect.scaled(self.scale).xywh());
        let rect = [r[0].max(outer[0]), r[1].max(outer[1]), (r[0] + r[2]).min(outer[2]), (r[1] + r[3]).min(outer[3])];
        self.clips.push(Clip { rect, round: [r[0], r[1], r[0] + r[2], r[1] + r[3]], radius: radius * self.scale * xf.s });
    }

    // scales what's drawn next about pivot and moves it by offset (scene units), the way a css transform moves a finished box
    pub fn push_transform(&mut self, scale: f32, pivot: (f32, f32), offset: (f32, f32)) {
        let s = self.scale;
        let local = Xf { s: scale, tx: pivot.0 * s * (1.0 - scale) + offset.0 * s, ty: pivot.1 * s * (1.0 - scale) + offset.1 * s };
        let outer = self.xf();
        self.transforms.push(Xf { s: local.s * outer.s, tx: local.tx * outer.s + outer.tx, ty: local.ty * outer.s + outer.ty });
    }

    pub fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    // leaves out what's drawn next inside a box of the window until it's called with none, for when something solid goes over it right after
    pub fn cover_next(&mut self, rect: Option<Rect>) {
        let s = self.scale;
        self.covered = rect.map(|r| [(r.x * s).ceil(), (r.y * s).ceil(), (r.right() * s).floor(), (r.bottom() * s).floor()]);
    }

    // fades everything drawn next, each shape on its own so overlapping shapes show through each other like css opacity on a plain box
    pub fn push_opacity(&mut self, opacity: f32) {
        let outer = self.opacity();
        self.opacities.push(outer * opacity.clamp(0.0, 1.0));
    }

    pub fn pop_opacity(&mut self) {
        self.opacities.pop();
    }

    // a mask already in the glyph atlas (an icon), its top-left at x, y in physical pixels, tinted with color
    pub(crate) fn mask(&mut self, text: &TextSystem, slot: GlyphSlot, x: f32, y: f32, color: Color) {
        let clip = self.clip();
        let atlas = text.mask_size() as f32;
        let (w, h) = (slot.w as f32 + 1.0, slot.h as f32 + 1.0);
        let (u, v) = ((slot.x as f32 - 0.5) / atlas, (slot.y as f32 - 0.5) / atlas);
        let quad = Quad {
            rect: [x - 0.5, y - 0.5, w, h],
            radii: [0.0; 4],
            color: color.premul(),
            color2: [0.0; 4],
            grad: [0.0; 4],
            uv: [u, v, u + w / atlas, v + h / atlas],
            clip: clip.rect,
            params: [KIND_GLYPH, 0.0, clip.radius, 0.0],
            round: clip.round,
        };
        self.push_quad(quad, QuadTex::GlyphMask);
    }

    pub fn pop_clip(&mut self) {
        self.clips.pop();
    }

    pub fn push_layer(&mut self, mut layer: Layer) {
        layer.bounds = self.place(layer.bounds);
        layer.radii = layer.radii.map(|r| r * self.xf().s);
        layer.clip = self.clip().rect;
        self.layers.push(layer);
        self.cmds.push(Cmd::PushLayer(self.layers.len() - 1));
        self.open_layers += 1;
    }

    pub fn pop_layer(&mut self) {
        if self.open_layers == 0 {
            return;
        }
        self.open_layers -= 1;
        self.cmds.push(Cmd::PopLayer);
    }

    pub fn backdrop(&mut self, mut backdrop: Backdrop) {
        backdrop.rect = self.place(backdrop.rect);
        backdrop.radii = backdrop.radii.map(|r| r * self.xf().s);
        backdrop.opacity *= self.opacity();
        backdrop.clip = self.clip().rect;
        self.backdrops.push(backdrop);
        self.cmds.push(Cmd::Backdrop(self.backdrops.len() - 1));
    }

    // fills rect with an agsl shader used as paint, the way a shader brush works on android
    pub fn shader(&mut self, rect: Rect, effect: ShaderEffect) {
        self.shader_scaled(rect, effect, 1.0);
    }

    // the same at a fraction of the resolution and scaled up, smooth backdrops look identical for a quarter of the work at half
    pub fn shader_scaled(&mut self, rect: Rect, effect: ShaderEffect, resolution: f32) {
        let rect = self.place(rect);
        let clip = self.clip();
        self.fills.push(ShaderFill { rect, effect, resolution: resolution.clamp(0.05, 1.0), clip: clip.rect, clip_radius: clip.radius, opacity: self.opacity() });
        self.cmds.push(Cmd::ShaderFill(self.fills.len() - 1));
    }

    // a layer left open would never be put back, so close any the caller forgot
    pub(crate) fn finish(&mut self) {
        while self.open_layers > 0 {
            self.pop_layer();
        }
    }

    fn clip(&self) -> Clip {
        self.clips.last().copied().unwrap_or(Clip { rect: NO_CLIP, round: NO_CLIP, radius: 0.0 })
    }

    fn xf(&self) -> Xf {
        self.transforms.last().copied().unwrap_or(Xf::IDENTITY)
    }

    fn opacity(&self) -> f32 {
        self.opacities.last().copied().unwrap_or(1.0)
    }

    // a scene-unit rect moved by the current transform, for things the renderer places itself (layers, glass, shader fills)
    fn place(&self, rect: Rect) -> Rect {
        let r = self.xf().rect(rect.scaled(self.scale).xywh());
        Rect::new(r[0], r[1], r[2], r[3]).scaled(1.0 / self.scale)
    }

    fn shape_quad(&self, rect: Rect, radii: [f32; 4], fill: Fill, border: f32, feather: f32) -> Quad {
        let s = self.scale;
        let clip = self.clip();
        let (kind, color, color2, grad) = match fill {
            Fill::Solid(c) => (KIND_SOLID, c.premul(), [0.0; 4], [0.0; 4]),
            Fill::Linear { from, to, start, end } => {
                (KIND_LINEAR, start.premul(), end.premul(), [from.0 * s, from.1 * s, to.0 * s, to.1 * s])
            }
            Fill::Radial { center, radius, inner, outer, eased } => (
                if eased { KIND_RADIAL_EASED } else { KIND_RADIAL },
                inner.premul(),
                outer.premul(),
                [center.0 * s, center.1 * s, radius.0 * s, radius.1 * s],
            ),
        };
        Quad {
            rect: rect.scaled(s).xywh(),
            radii: radii.map(|r| r * s),
            color,
            color2,
            grad,
            uv: [0.0; 4],
            clip: clip.rect,
            params: [kind, border * s, clip.radius, feather * s],
            round: clip.round,
        }
    }

    // quads join the last batch when they can share its texture, and plain shapes read no texture so they always can
    fn push_quad(&mut self, mut quad: Quad, tex: QuadTex) {
        let xf = self.xf();
        if xf.s != 1.0 || xf.tx != 0.0 || xf.ty != 0.0 {
            quad.rect = xf.rect(quad.rect);
            quad.radii = quad.radii.map(|r| r * xf.s);
            quad.params[1] *= xf.s;
            quad.params[3] *= xf.s;
            let kind = quad.params[0];
            if kind == KIND_LINEAR || kind == KIND_GLYPH_SWEEP {
                let (a, b) = (xf.point(quad.grad[0], quad.grad[1]), xf.point(quad.grad[2], quad.grad[3]));
                quad.grad = [a.0, a.1, b.0, b.1];
            } else if kind == KIND_IMAGE_RAMP {
                let (a, b) = (xf.point(quad.grad[0], quad.grad[1]), xf.point(quad.grad[2], quad.grad[3]));
                let (c, d) = (xf.point(quad.color2[0], quad.color2[1]), xf.point(quad.color2[2], quad.color2[3]));
                quad.grad = [a.0, a.1, b.0, b.1];
                quad.color2 = [c.0, c.1, d.0, d.1];
            } else if kind == KIND_RADIAL || kind == KIND_RADIAL_EASED {
                let c = xf.point(quad.grad[0], quad.grad[1]);
                quad.grad = [c.0, c.1, quad.grad[2] * xf.s, quad.grad[3] * xf.s];
            }
        }
        let alpha = self.opacity();
        if alpha <= 0.0005 {
            return;
        }
        if alpha < 1.0 {
            quad.color = quad.color.map(|c| c * alpha);
            // a ramped image keeps its second ramp's points in color2, which aren't a colour to fade
            if quad.params[0] != KIND_IMAGE_RAMP {
                quad.color2 = quad.color2.map(|c| c * alpha);
            }
        }
        // drop invisible or completely clipped quads before they break a texture batch or hit the gpu
        if quad.color[3] <= 0.0005 && quad.color2[3] <= 0.0005 {
            return;
        }
        let pad = 1.0 + quad.params[3];
        let x0 = (quad.rect[0] - pad).max(quad.clip[0]);
        let y0 = (quad.rect[1] - pad).max(quad.clip[1]);
        let x1 = (quad.rect[0] + quad.rect[2] + pad).min(quad.clip[2]);
        let y1 = (quad.rect[1] + quad.rect[3] + pad).min(quad.clip[3]);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // a layer may still move or blur what's in it, so only what lands on the window directly is cut, and a tilted picture reaches past its box
        let tilted = quad.params[0] == KIND_IMAGE && quad.grad[0] != 0.0;
        match self.covered.filter(|_| self.open_layers == 0 && !tilted) {
            Some(covered) => around([x0, y0, x1, y1], covered, quad.clip).into_iter().flatten().for_each(|clip| self.batch(Quad { clip, ..quad }, tex)),
            None => self.batch(quad, tex),
        }
    }

    fn batch(&mut self, quad: Quad, tex: QuadTex) {
        let index = self.quads.len() as u32;
        self.quads.push(quad);
        if let Some(Cmd::Quads { end, tex: batch, .. }) = self.cmds.last_mut() {
            if *batch == tex || tex == QuadTex::None {
                *end = index + 1;
                return;
            }
            if *batch == QuadTex::None {
                *batch = tex;
                *end = index + 1;
                return;
            }
        }
        self.cmds.push(Cmd::Quads { start: index, end: index + 1, tex });
    }
}

// cutting a smaller overlap than this out of a quad costs more than drawing it
const WORTH_CUTTING: f32 = 40_000.0;

// the parts of a quad's box that show around a covered one, its clip as it was when there's nothing worth cutting and nothing at all when it's fully hidden
fn around([x0, y0, x1, y1]: [f32; 4], covered: [f32; 4], clip: [f32; 4]) -> [Option<[f32; 4]>; 4] {
    let [left, top, right, bottom] = [x0.max(covered[0]), y0.max(covered[1]), x1.min(covered[2]), y1.min(covered[3])];
    let (w, h) = (right - left, bottom - top);
    if w <= 0.0 || h <= 0.0 {
        return [Some(clip), None, None, None];
    }
    if [left, top, right, bottom] == [x0, y0, x1, y1] {
        return [None; 4];
    }
    if w * h < WORTH_CUTTING {
        return [Some(clip), None, None, None];
    }
    let strips = [[x0, y0, x1, top], [x0, top, left, bottom], [right, top, x1, bottom], [x0, bottom, x1, y1]];
    strips.map(|s| (s[2] > s[0] && s[3] > s[1]).then_some(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered_scene() -> Scene {
        let mut scene = Scene::new();
        scene.begin(1000.0, 800.0, 2.0);
        scene.cover_next(Some(Rect::new(100.0, 0.0, 700.0, 500.0)));
        scene
    }

    #[test]
    fn a_page_is_only_drawn_around_what_covers_it() {
        let mut scene = covered_scene();
        scene.push_clip(Rect::new(0.0, 0.0, 1000.0, 800.0), 0.0);
        scene.fill(Rect::new(0.0, 0.0, 1000.0, 800.0), 0.0, Color::WHITE);
        let clips: Vec<[f32; 4]> = scene.quads.iter().map(|q| q.clip).collect();
        assert_eq!(clips, [[0.0, 0.0, 200.0, 1000.0], [1600.0, 0.0, 2000.0, 1000.0], [0.0, 1000.0, 2000.0, 1600.0]]);
        assert!(scene.quads.iter().all(|q| q.rect == [0.0, 0.0, 2000.0, 1600.0]));
        assert_eq!(scene.cmds.len(), 1);
    }

    #[test]
    fn hidden_pieces_go_and_small_overlaps_stay_whole() {
        let mut scene = covered_scene();
        scene.fill(Rect::new(300.0, 200.0, 50.0, 50.0), 8.0, Color::WHITE);
        assert!(scene.quads.is_empty());
        scene.fill(Rect::new(790.0, 200.0, 50.0, 50.0), 8.0, Color::WHITE);
        assert_eq!(scene.quads.len(), 1);
        scene.cover_next(None);
        scene.fill(Rect::new(300.0, 200.0, 50.0, 50.0), 8.0, Color::WHITE);
        assert_eq!(scene.quads.len(), 2);
    }
}
