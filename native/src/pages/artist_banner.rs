// the top of an artist's page, apple music's moving picture (or its still, or youtube's) with the round photo, the name and the buttons in one block on the page's left margin

use super::artist::ArtistView;
use super::shelves::Frame;
use super::Covers;
use crate::canvas::{apple_art, apple_art_format};
use crate::gfx::{Color, Fill, ImageId, Rect};
use crate::theme::{SURFACE, TEXT_SECONDARY};
use crate::transport::play_glyph;
use crate::ui::{col, div, icon, id, image, paint, row, sub, text, text_raw, El, Num, Painter, States, Ui};
use crate::widgets::look_button;

// the picture moves at a bit under half the page's speed
const DRIFT: f32 = 0.45;
const CLIP_SHAPE: f32 = 16.0 / 9.0;

impl ArtistView {
    // a still for behind the name, quantized so window resizes reuse the same cached banner
    fn still(&self, w: f32, h: f32) -> Option<String> {
        if let Some(t) = self.editorial().and_then(|a| a.preview_frame.as_deref().or(a.banner.as_deref())) {
            let rw = ((w * 2.0).ceil() as u32).div_ceil(128).saturating_mul(128).clamp(512, 1920);
            let rh = ((h * 2.0).ceil() as u32).div_ceil(128).saturating_mul(128).clamp(384, 1080);
            return Some(apple_art(t, rw, rh));
        }
        let Some(Ok(data)) = &self.loaded else { return None };
        data.page.banner.clone().or_else(|| data.page.artist.thumbnail.clone())
    }

    // apple's transparent artist name wordmark fitted cleanly without cropping, matching the phone's artist header
    fn logo(&self, covers: &mut Covers<'_>) -> Option<(ImageId, f32, f32)> {
        let apple = self.editorial()?;
        let tpl = apple.logo.as_deref()?;
        let hinted = apple.logo_aspect.unwrap_or(3.0).clamp(0.6, 12.0);
        let req_w = 900u32;
        let req_h = (req_w as f32 / hinted).round().max(1.0) as u32;
        let url = apple_art_format(tpl, req_w, req_h, "png");
        let max_w = 360.0f32;
        let max_h = 84.0f32;
        let (img, real_aspect) = covers.get_fit(&url, max_w, max_h)?;
        let aspect = real_aspect.clamp(0.6, 12.0);
        let (w, h) = if max_w / max_h > aspect { (max_h * aspect, max_h) } else { (max_w, max_w / aspect) };
        Some((img, w, h))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn banner<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, frame: &Frame, area: Rect, live: Option<ImageId>, live_fade: f32, sounding: bool) -> El<'a> {
        let height = Self::hero_height(ui);
        let still = self.still(area.w, height).and_then(|url| covers.get(&url, area.w, height));
        let (scroll, paper) = (ui.scroll_offset(id("artist")), frame.paper);
        let picture = paint(move |p: &mut Painter<'_>, r: Rect| paint_picture(p, r, scroll * DRIFT, still, live, live_fade, paper));
        let words = self.words(ui, covers, sounding).absolute(None, Some(frame.gutter), Some(12.0), Some(frame.content_x));
        div().w_full().h(height).no_shrink().child(picture.absolute(Some(0.0), Some(0.0), None, Some(0.0)).h(height)).child(words)
    }

    // the photo, the name, who listens and the buttons, one under the other like on the phone
    fn words<'a>(&'a self, ui: &mut Ui, covers: &mut Covers<'_>, sounding: bool) -> El<'a> {
        let page = self.loaded.as_ref().and_then(|r| r.as_ref().ok()).map(|d| &d.page);
        let face = ui.part_as("collection-cover", "artist", None, States::NONE);
        let size = face.num(Num::Width, 112.0);
        let photo = match page.and_then(|p| p.artist.thumbnail.as_deref()).and_then(|u| covers.get(u, size, size)) {
            Some(img) => image(img).styled(&face).size(size, size),
            None => row().center().styled(&face).size(size, size).child(icon("artist", size * 0.33, *TEXT_SECONDARY)),
        };
        let logo = self.logo(covers);
        let shown = ui.flag(sub(id("artist-logo-fade"), id(&self.id)), logo.is_some(), 0.35);
        let name = match logo {
            Some((img, w, h)) => image(img).size(w, h).no_shrink().opacity(shown),
            None => text_raw(self.name.as_str(), ui.part_as("collection-title", "artist", None, States::NONE).text().lines(2)),
        };
        let stats = page.map(|p| [p.subscribers.as_deref(), p.monthly_listeners.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ")).unwrap_or_default();
        let small = ui.part_as("collection-text", "artist", None, States::NONE);
        col()
            .child(photo.no_shrink())
            .child(name)
            .child_if(!stats.is_empty(), || text(stats, small.text().lines(1)).margin(8.0, 0.0, 0.0, 0.0))
            .child(buttons(ui, sounding).margin(18.0, 0.0, 0.0, 0.0))
    }
}

fn buttons<'a>(ui: &mut Ui, sounding: bool) -> El<'a> {
    let me = id("artist-play");
    let style = ui.part_as("button", "primary big", Some(me), States::NONE);
    let size = style.num(Num::IconSize, 15.0);
    let glyph = play_glyph(ui, me, sounding, (size * 0.86, size), style.color());
    let play = row().id(me).center().no_shrink().styled(&style).child(glyph).child(text(if sounding { "Pause" } else { "Play" }, style.text().lines(1)));
    row()
        .gap(10.0)
        .align_center()
        .child(play)
        .child(look_button(ui, id("artist-shuffle"), "round big", Some("shuffle"), ""))
        .child(look_button(ui, id("artist-radio"), "round big", Some("radio"), ""))
}

// the still with the clip fading in over it, shaded so the words read, and gone into the page at the foot
fn paint_picture(p: &mut Painter<'_>, r: Rect, drift: f32, still: Option<ImageId>, live: Option<ImageId>, live_fade: f32, paper: Color) {
    let picture = Rect::new(r.x, r.y + drift, r.w, r.h);
    p.scene.push_clip(r, 0.0);
    match still.filter(|_| live.is_none() || live_fade < 0.999) {
        Some(still) => p.scene.image(still, picture, 0.0, 1.0),
        None if live.is_none() => p.scene.fill(picture, 0.0, *SURFACE),
        None => {}
    }
    if let Some(clip) = live {
        draw_cover(p, clip, picture, CLIP_SHAPE, live_fade);
    }
    p.scene.fill(r, 0.0, Color::BLACK.with_alpha(0.14));
    let top = Rect::new(r.x, r.y, r.w, r.h * 0.3);
    p.scene.fill(top, 0.0, Fill::Linear { from: (0.0, top.y), to: (0.0, top.bottom()), start: Color::BLACK.with_alpha(0.42), end: Color::TRANSPARENT });
    // two long fades laid over each other bend like an ease, so neither end of the shade can be seen
    for (from, strength) in [(0.24, 0.72), (0.5, 1.0)] {
        let y = r.y + r.h * from;
        p.scene.fill(Rect::new(r.x, y, r.w, r.bottom() - y), 0.0, Fill::Linear { from: (0.0, y), to: (0.0, r.bottom()), start: paper.with_alpha(0.0), end: paper.with_alpha(strength) });
    }
    p.scene.pop_clip();
}

// a video frame cropped from the middle to fill the rect, like css object-fit cover
fn draw_cover(p: &mut Painter<'_>, img: ImageId, r: Rect, aspect: f32, alpha: f32) {
    let want = r.w / r.h.max(1.0);
    let uv = if want > aspect {
        let v = aspect / want;
        [0.0, 0.5 - v * 0.5, 1.0, 0.5 + v * 0.5]
    } else {
        let u = want / aspect;
        [0.5 - u * 0.5, 0.0, 0.5 + u * 0.5, 1.0]
    };
    p.scene.image_uv(img, r, uv, 0.0, alpha);
}
