// playlist covers drawn from the title and a colour instead of stored as pictures, the phone's four and a few more of our own

use super::artwork::{from_hsl, hsl, swatch};
use super::Covers;
use crate::gfx::{Color, Fill, Rect};
use crate::theme::bold;
use crate::ui::{col, div, image, paint, text_raw, El, Painter};

// a drawn cover's title is near black on the light gradients and white on the dark ones
const INK_DARK: Color = Color::hex(0x0b0b0c);

// past the end of the colour wheel, for a cover with no colour
pub(crate) const GREY: u16 = 360;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverStyle {
    GradientTop,
    GradientBottom,
    Bloom,
    Backdrop,
    Aurora,
    Sunset,
    Hills,
    Rings,
    Bars,
    Dots,
    Vinyl,
    Letter,
}

impl CoverStyle {
    pub const ALL: [CoverStyle; 12] = [
        CoverStyle::GradientTop,
        CoverStyle::GradientBottom,
        CoverStyle::Bloom,
        CoverStyle::Backdrop,
        CoverStyle::Aurora,
        CoverStyle::Sunset,
        CoverStyle::Hills,
        CoverStyle::Rings,
        CoverStyle::Bars,
        CoverStyle::Dots,
        CoverStyle::Vinyl,
        CoverStyle::Letter,
    ];

    // the first four are the phone's own keys, and the rest reach it as the nearest of those
    pub fn key(self) -> &'static str {
        match self {
            CoverStyle::GradientTop => "gt",
            CoverStyle::GradientBottom => "gb",
            CoverStyle::Bloom => "bl",
            CoverStyle::Backdrop => "bd",
            CoverStyle::Aurora => "au",
            CoverStyle::Sunset => "sn",
            CoverStyle::Hills => "hl",
            CoverStyle::Rings => "rg",
            CoverStyle::Bars => "br",
            CoverStyle::Dots => "dt",
            CoverStyle::Vinyl => "vl",
            CoverStyle::Letter => "lt",
        }
    }

    fn title_is_on_top(self) -> bool {
        !matches!(self, CoverStyle::GradientBottom | CoverStyle::Bloom | CoverStyle::Backdrop | CoverStyle::Aurora)
    }

    fn ink(self) -> Color {
        match self {
            CoverStyle::Backdrop | CoverStyle::Aurora | CoverStyle::Sunset | CoverStyle::Bars | CoverStyle::Letter => Color::WHITE,
            _ => INK_DARK,
        }
    }
}

// a style and the colour picked for it, or none to take the top song's
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drawn {
    pub style: CoverStyle,
    pub hue: Option<u16>,
}

impl From<CoverStyle> for Drawn {
    fn from(style: CoverStyle) -> Self {
        Self { style, hue: None }
    }
}

impl Drawn {
    // saved as the style's key, with the colour behind it when there is one
    pub fn key(self) -> String {
        match self.hue {
            Some(hue) => format!("{}:{hue}", self.style.key()),
            None => self.style.key().to_string(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let (style, hue) = key.split_once(':').map_or((key, None), |(style, hue)| (style, hue.parse().ok()));
        let style = CoverStyle::ALL.into_iter().find(|s| s.key() == style)?;
        Some(Self { style, hue: hue.filter(|h| *h <= GREY) })
    }
}

// the colour a swatch shows for a hue somebody can pick
pub(crate) fn shown(hue: u16) -> Color {
    Palette::picked(hue).deep
}

// drawn live from the same recipe the phone saves as pictures, so a rename or a new top song shows straight away
#[allow(clippy::too_many_arguments)]
pub(super) fn cover<'a>(covers: &mut Covers<'_>, tile: El<'a>, drawn: Drawn, title: &str, seed: &str, artwork: Option<&str>, w: f32, h: f32) -> El<'a> {
    let colors = match drawn.hue {
        Some(hue) => Palette::picked(hue),
        None => artwork.and_then(|url| swatch(covers, url)).map(Palette::from_color).unwrap_or_else(|| Palette::seeded(seed)),
    };
    let s = w.min(h);
    let title = title.trim();
    let over = |tile: El<'a>, draw: fn(&mut Painter<'_>, Rect, f32, &Palette)| tile.child(paint(move |p, r| draw(p, r, s, &colors)).absolute(Some(0.0), None, None, Some(0.0)).size(w, h));
    let tile = match drawn.style {
        CoverStyle::GradientTop | CoverStyle::GradientBottom => gradient(tile, colors, w, h),
        CoverStyle::Bloom => gradient(tile, colors, w, h).child(bloom(colors.accent, s, w, h, false)).child(bloom(colors.accent, s, w, h, true)),
        CoverStyle::Backdrop => backdrop(covers, tile, colors, artwork.filter(|_| drawn.hue.is_none()), w, h),
        CoverStyle::Aurora => over(tile, aurora),
        CoverStyle::Sunset => over(tile, sunset),
        CoverStyle::Hills => over(tile, hills),
        CoverStyle::Rings => over(tile, rings),
        CoverStyle::Dots => over(tile, dots),
        CoverStyle::Bars => {
            let tall = bar_heights(seed);
            tile.child(paint(move |p, r| bars(p, r, &colors, &tall)).absolute(Some(0.0), None, None, Some(0.0)).size(w, h))
        }
        CoverStyle::Vinyl => {
            let label = artwork.and_then(|url| covers.get(url, s * 0.3, s * 0.3));
            let tile = over(tile, vinyl);
            tile.child_opt(label.map(|picture| div().absolute(Some(h * 0.62 - s * 0.14), None, None, Some(w * 0.62 - s * 0.14)).size(s * 0.28, s * 0.28).radius(s * 0.14).clip().child(image(picture).size(s * 0.28, s * 0.28))))
        }
        CoverStyle::Letter => letter(gradient_between(tile, colors.mid, colors.accent, w, h), title, colors, s),
    };
    tile.child_if(!title.is_empty(), || cover_title(title, s, drawn.style.title_is_on_top(), drawn.style.ink()))
}

fn disc(p: &mut Painter<'_>, x: f32, y: f32, r: f32, fill: impl Into<Fill>) {
    p.scene.fill(Rect::new(x - r, y - r, r * 2.0, r * 2.0), r, fill);
}

fn down(r: Rect, start: Color, end: Color) -> Fill {
    Fill::Linear { from: (r.x, r.y), to: (r.x, r.bottom()), start, end }
}

// soft lights of nearby colours over near black
fn aurora(p: &mut Painter<'_>, r: Rect, s: f32, c: &Palette) {
    p.scene.fill(r, 0.0, c.dark);
    let (hue, sat, _) = hsl(c.accent);
    let near = |by: f32, l: f32| from_hsl((hue + by).rem_euclid(360.0), sat, l);
    for (x, y, reach, color) in [(0.12, 0.05, 0.95, near(-34.0, 0.5)), (0.95, 0.2, 0.8, near(26.0, 0.46)), (0.55, 0.62, 0.7, near(0.0, 0.58))] {
        let reach = s * reach;
        p.scene.fill(r, 0.0, Fill::Radial { center: (r.x + r.w * x, r.y + r.h * y), radius: (reach, reach * 0.8), inner: color.with_alpha(0.85), outer: color.with_alpha(0.0), eased: true });
    }
}

// a low sun with slits across it, over dark water
fn sunset(p: &mut Painter<'_>, r: Rect, s: f32, c: &Palette) {
    p.scene.fill(r, 0.0, down(r, c.dark.lerp(c.deep, 0.35), c.deep));
    let (x, y, size) = (r.x + r.w * 0.5, r.y + r.h * 0.62, s * 0.3);
    let sun = Rect::new(x - size, y - size, size * 2.0, size * 2.0);
    p.scene.fill(sun, size, down(sun, c.light, c.mid));
    let sky = |at: f32| c.dark.lerp(c.deep, 0.35).lerp(c.deep, ((at - r.y) / r.h).clamp(0.0, 1.0));
    for i in 0..3 {
        let at = y - size * 0.18 + i as f32 * size * 0.22;
        p.scene.fill(Rect::new(sun.x, at, sun.w, size * (0.04 + i as f32 * 0.022)), 0.0, sky(at));
    }
    let sea = Rect::new(r.x, y + size * 0.52, r.w, r.bottom() - y - size * 0.52);
    p.scene.fill(sea, 0.0, down(sea, c.accent.lerp(c.dark, 0.35), c.dark));
}

// three rolling hills, darker the closer they are
fn hills(p: &mut Painter<'_>, r: Rect, s: f32, c: &Palette) {
    p.scene.fill(r, 0.0, down(r, c.light, c.light.lerp(c.mid, 0.7)));
    for (x, top, size, color) in [(0.78, 0.5, 0.75, c.mid.lerp(c.deep, 0.4)), (0.16, 0.6, 0.8, c.deep), (0.86, 0.76, 0.9, c.accent.lerp(c.dark, 0.35))] {
        let size = s * size;
        disc(p, r.x + r.w * x, r.y + r.h * top + size, size, color);
    }
}

// circles inside circles out of the far corner
fn rings(p: &mut Painter<'_>, r: Rect, s: f32, c: &Palette) {
    p.scene.fill(r, 0.0, c.light);
    const STEPS: usize = 6;
    for i in 0..STEPS {
        let along = i as f32 / (STEPS - 1) as f32;
        let color = c.light.lerp(c.deep, 0.18 + 0.82 * along);
        disc(p, r.right(), r.bottom(), s * (1.12 - 0.19 * i as f32), color);
    }
}

// dots that swell toward the foot, like an old print
fn dots(p: &mut Painter<'_>, r: Rect, s: f32, c: &Palette) {
    p.scene.fill(r, 0.0, c.light);
    const ACROSS: usize = 9;
    let step = s / ACROSS as f32;
    for line in 0..(r.h / step).ceil() as usize {
        let along = ((line as f32 + 0.5) * step / r.h - 0.3).max(0.0) / 0.7;
        if along <= 0.0 {
            continue;
        }
        for i in 0..(r.w / step).ceil() as usize {
            disc(p, r.x + (i as f32 + 0.5) * step, r.y + (line as f32 + 0.5) * step, step * 0.48 * along.sqrt(), c.mid.lerp(c.accent, along));
        }
    }
}

const BARS: usize = 9;

// how tall each bar stands, the same for one playlist every time
fn bar_heights(seed: &str) -> [f32; BARS] {
    let mut hash = java_hash(seed) as u32 | 1;
    std::array::from_fn(|_| {
        hash = hash.wrapping_mul(0x9e37_79b1) ^ (hash >> 15);
        0.2 + 0.46 * (hash % 1000) as f32 / 1000.0
    })
}

fn bars(p: &mut Painter<'_>, r: Rect, c: &Palette, tall: &[f32; BARS]) {
    p.scene.fill(r, 0.0, down(r, c.dark, c.dark.lerp(c.accent, 0.45)));
    let step = r.w * 0.82 / BARS as f32;
    for (i, tall) in tall.iter().enumerate() {
        let h = r.h * tall;
        let bar = Rect::new(r.x + r.w * 0.09 + step * (i as f32 + 0.16), r.bottom() - r.h * 0.09 - h, step * 0.68, h);
        p.scene.fill(bar, step * 0.34, down(bar, c.light, c.deep));
    }
}

// a record sliding out of the corner, its label is the top song's cover once that's here
fn vinyl(p: &mut Painter<'_>, r: Rect, s: f32, c: &Palette) {
    p.scene.fill(r, 0.0, Fill::Linear { from: (r.x, r.y), to: (r.right(), r.bottom()), start: c.light, end: c.mid });
    // low enough that two lines of title fit above it
    let (x, y) = (r.x + r.w * 0.7, r.y + r.h * 0.88);
    let black = Color::hex(0x101012);
    disc(p, x, y, s * 0.52, black);
    for i in 0..5 {
        disc(p, x, y, s * (0.48 - 0.062 * i as f32), if i % 2 == 0 { Color::hex(0x1d1d20) } else { black });
    }
    disc(p, x, y, s * 0.15, c.accent);
}

// the first letter nearly as big as the cover and running off its corner, faint enough for the title to read over it
fn letter<'a>(tile: El<'a>, title: &str, colors: Palette, s: f32) -> El<'a> {
    let first: String = title.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "M".into());
    tile.child(col().absolute(None, Some(-s * 0.04), Some(-s * 0.24), None).child(text_raw(first, bold(s, colors.light.with_alpha(0.34)).tracking(-0.05).lines(1))))
}

fn gradient_between<'a>(tile: El<'a>, start: Color, end: Color, w: f32, h: f32) -> El<'a> {
    let wash = paint(move |p, r| p.scene.fill(r, 0.0, Fill::Linear { from: (r.x, r.y), to: (r.right(), r.bottom()), start, end }));
    tile.child(wash.absolute(Some(0.0), None, None, Some(0.0)).size(w, h))
}

// light in the top left corner to deep in the bottom right, the phone's middle stop is close enough to halfway that two stops do
fn gradient<'a>(tile: El<'a>, colors: Palette, w: f32, h: f32) -> El<'a> {
    gradient_between(tile, colors.light, colors.deep, w, h)
}

// one of bloom's two big circles, centred on the middle of the left or right edge so they meet in the middle
fn bloom<'a>(accent: Color, s: f32, w: f32, h: f32, right: bool) -> El<'a> {
    let r = s * 0.56;
    let left = if right { w - r } else { -r };
    div()
        .absolute(Some(h * 0.5 - r), None, None, Some(left))
        .size(r * 2.0, r * 2.0)
        .radius(r)
        .bg_vertical(accent.lerp(Color::WHITE, 0.12), accent.lerp(Color::BLACK, 0.18))
}

// the top song's cover blurred and darkened under a fade to near black, or the palette's glows when there's no song yet
fn backdrop<'a>(covers: &mut Covers<'_>, tile: El<'a>, colors: Palette, artwork: Option<&str>, w: f32, h: f32) -> El<'a> {
    let full = |el: El<'a>| el.absolute(Some(0.0), None, None, Some(0.0)).size(w, h);
    let tile = tile.bg(colors.dark);
    let tile = match artwork.and_then(|url| covers.images.soft(covers.backend, url)) {
        // the phone's colour filter takes the picture down to about three fifths, which a black veil does without touching the image
        Some(soft) => tile.child(full(image(soft))).child(full(div().bg(Color::BLACK.with_alpha(0.38)))),
        None => {
            let spots = [(0.2, 0.25, colors.accent), (0.85, 0.4, colors.deep), (0.45, 0.95, colors.mid)];
            tile.child(full(paint(move |p, rect| {
                let reach = rect.w.max(rect.h) * 0.8;
                for (x, y, c) in spots {
                    let center = (rect.x + rect.w * x, rect.y + rect.h * y);
                    p.scene.fill(rect, 0.0, Fill::Radial { center, radius: (reach, reach), inner: c.with_alpha(0.78), outer: c.with_alpha(0.0), eased: false });
                }
            })))
        }
    };
    tile.child(full(div().bg_vertical(Color::BLACK.with_alpha(0.2), colors.dark.with_alpha(0.9))))
}

// the title at the top or the foot, up to three lines, sized with the cover the way the phone's 720 pixel picture is
fn cover_title<'a>(title: &str, s: f32, at_top: bool, ink: Color) -> El<'a> {
    let inset = s * 0.09;
    let (top, bottom) = if at_top { (Some(inset), None) } else { (None, Some(inset)) };
    col().absolute(top, None, bottom, Some(inset)).w(s * 0.78).child(text_raw(title.to_string(), bold(s * 0.108, ink).tracking(-0.045).line_height(1.18).lines(3)))
}

// a drawn cover's colours, all one hue, light to deep is the gradient, accent the bloom and dark the backdrop's base (CoverPalette)
#[derive(Clone, Copy, Debug, PartialEq)]
struct Palette {
    light: Color,
    mid: Color,
    deep: Color,
    accent: Color,
    dark: Color,
}

impl Palette {
    // grey art stays grey, anything else is held between washed out and garish
    fn from_color(color: Color) -> Self {
        let (hue, sat, _) = hsl(color);
        let sat = if sat < 0.12 { sat } else { sat.clamp(0.38, 0.8) };
        let tone = |s: f32, l: f32| from_hsl(hue, s.clamp(0.0, 1.0), l);
        Self { light: tone(sat * 0.55, 0.94), mid: tone(sat * 0.75, 0.76), deep: tone(sat, 0.52), accent: tone(sat, 0.44), dark: tone(sat * 0.55, 0.07) }
    }

    // a colour somebody picked, and the last one on the list is no colour at all
    fn picked(hue: u16) -> Self {
        Self::from_color(if hue >= GREY { Color::rgba(0.5, 0.5, 0.5, 1.0) } else { from_hsl(hue as f32, 0.7, 0.5) })
    }

    // no song to take colours from yet, so a steady hue from the playlist's id, the very one the phone picks
    fn seeded(seed: &str) -> Self {
        let hue = (java_hash(seed) & 0x7fff_ffff) % 360;
        Self::from_color(from_hsl(hue as f32, 0.62, 0.5))
    }
}

// java's string hash over utf-16, so a playlist gets the same colour here as on the phone
fn java_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_keys_come_back_as_they_were_saved() {
        for style in CoverStyle::ALL {
            for hue in [None, Some(0), Some(210), Some(GREY)] {
                let drawn = Drawn { style, hue };
                assert_eq!(Drawn::from_key(&drawn.key()), Some(drawn));
            }
        }
        assert_eq!(Drawn::from_key("gt"), Some(CoverStyle::GradientTop.into()));
        assert_eq!(Drawn::from_key("gt:900"), Some(CoverStyle::GradientTop.into()));
        assert_eq!(Drawn::from_key("/covers/gt"), None);
        assert_eq!(Drawn::from_key("C:/covers/one.jpg"), None);
    }

    #[test]
    fn seeded_colours_follow_javas_hash() {
        assert_eq!(java_hash("abc"), 96354);
        assert_eq!(java_hash("polygenelubricants"), i32::MIN);
        let (hue, _, _) = hsl(Palette::seeded("abc").deep);
        assert!((hue - 234.0).abs() < 1.0, "{hue}");
    }

    #[test]
    fn grey_art_makes_a_grey_palette() {
        for p in [Palette::from_color(Color::rgba(0.5, 0.5, 0.5, 1.0)), Palette::picked(GREY)] {
            assert!(hsl(p.deep).1 < 0.12);
        }
        let p = Palette::from_color(Color::rgba(0.9, 0.1, 0.1, 1.0));
        assert!((hsl(p.deep).1 - 0.8).abs() < 0.01 && (hsl(p.light).2 - 0.94).abs() < 0.01);
    }

    #[test]
    fn bars_stay_the_same_for_one_playlist() {
        assert_eq!(bar_heights("a"), bar_heights("a"));
        assert_ne!(bar_heights("a"), bar_heights("b"));
        assert!(bar_heights("a").iter().all(|tall| (0.2..=0.66).contains(tall)));
    }
}
