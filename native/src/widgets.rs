// the small pieces every screen shares, like button feel, icon buttons, toggle switches, sliders and text fields

use crate::gfx::Color;
use crate::theme::{font, HOVER, TEXT};
use crate::ui::{col, div, icon, id_at, row, sub, text, text_raw, Curve, El, Id, Num, States, Style, Ui};

// buttons grow a little under the pointer and shrink a little while held
pub fn bounce(ui: &mut Ui, me: Id, hover: f32, press: f32) -> f32 {
    let target = if ui.pressed(me) {
        press
    } else if ui.hovered(me) {
        hover
    } else {
        1.0
    };
    ui.anim(sub(me, 1), target, 0.3, Curve::Ios)
}

// 0 to 1 as the pointer comes onto the box, over a quick hover fade
pub fn hover(ui: &mut Ui, me: Id) -> f32 {
    let on = ui.hovered(me);
    ui.anim(sub(me, 2), if on { 1.0 } else { 0.0 }, HOVER, Curve::Ease)
}

// 0 to 1 as something becomes the picked one, on a clock of its own so a hover or a press never runs into it
pub fn picked(ui: &mut Ui, me: Id, on: bool) -> f32 {
    ui.flag(sub(me, 0x91c), on, 0.26)
}

// a round icon button, dim at rest and white under the pointer with a faint disc behind it
pub fn icon_button<'a>(ui: &mut Ui, me: Id, name: &'static str, glyph: (f32, f32), size: f32, rest: f32) -> El<'a> {
    let h = hover(ui, me);
    let press = bounce(ui, me, 1.0, 0.88);
    row()
        .id(me)
        .size(size, size)
        .radius(size * 0.5)
        .center()
        .no_shrink()
        .bg(Color::WHITE.with_alpha(0.11 * h))
        .scale(press)
        .child(icon(name, glyph.0, Color::WHITE.with_alpha(rest + (1.0 - rest) * h)).size(glyph.0, glyph.1))
}

// a button the look draws, the class says which kind, with a glyph, words or both
pub fn look_button<'a>(ui: &mut Ui, me: Id, class: &'static str, glyph: Option<&'static str>, words: impl Into<std::borrow::Cow<'static, str>>) -> El<'a> {
    let style = ui.part_as("button", class, Some(me), States::NONE);
    styled_button(&style, me, glyph, words)
}

// the same with a style that was looked up inside another part
pub fn styled_button<'a>(style: &Style, me: Id, glyph: Option<&'static str>, words: impl Into<std::borrow::Cow<'static, str>>) -> El<'a> {
    let words = words.into();
    let mut button = row().id(me).center().no_shrink().styled(style);
    if let Some(glyph) = glyph {
        button = button.child(style.icon(glyph, 14.0));
    }
    if words.is_empty() { button } else { button.child(text_raw(crate::i18n::tr(words), style.text().lines(1))) }
}

// an ios style pill switch, 44 by 26, with a thumb that slides between white and dark
pub fn toggle_switch<'a>(ui: &mut Ui, me: Id, on: bool) -> El<'a> {
    let t = ui.flag(sub(me, 10), on, 0.26);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let track = Color::rgba(lerp(58.0 / 255.0, 245.0 / 255.0), lerp(58.0 / 255.0, 245.0 / 255.0), lerp(60.0 / 255.0, 247.0 / 255.0), 1.0);
    let knob = Color::rgba(lerp(1.0, 10.0 / 255.0), lerp(1.0, 10.0 / 255.0), lerp(1.0, 12.0 / 255.0), 1.0);
    let thumb = div()
        .size(20.0, 20.0)
        .radius(10.0)
        .bg(knob)
        .shadow(1.0, 4.0, Color::BLACK.with_alpha(0.28))
        .absolute(Some(3.0), None, None, Some(3.0 + 18.0 * t));
    div().size(44.0, 26.0).radius(13.0).no_shrink().bg(track).child(thumb)
}

// a horizontal slider that gives back its element, plus the new value while it's dragged or clicked
pub fn slider<'a>(ui: &mut Ui, me: Id, value: f32, min: f32, max: f32, step: f32) -> (El<'a>, Option<f32>) {
    let mut updated = None;
    let span = (max - min).max(1e-6);
    if ui.dragging(me) || ui.clicked(me) {
        if let (Some(r), Some((px, _))) = (ui.rect(me), ui.input.pointer) {
            let frac = ((px - (r.x + 8.0)) / (r.w - 16.0).max(1.0)).clamp(0.0, 1.0);
            let mut v = min + frac * span;
            if step > 0.0 {
                v = (v / step).round() * step;
            }
            v = v.clamp(min, max);
            if (v - value).abs() > 1e-4 {
                updated = Some(v);
            }
        }
    }
    let shown = updated.unwrap_or(value);
    let frac = ((shown - min) / span).clamp(0.0, 1.0);
    let h = hover(ui, me);
    let active = if ui.dragging(me) { 1.0 } else { h };
    let track = div()
        .absolute(Some(10.0), Some(8.0), None, Some(8.0))
        .h(4.0)
        .radius(2.0)
        .bg(Color::WHITE.with_alpha(0.16))
        .clip()
        .child(div().absolute(Some(0.0), None, Some(0.0), Some(0.0)).w_pct(frac).bg(Color::WHITE));
    // thumb positioned via an invisible spacer so percentage placement matches the track cleanly
    let thumb_size = 16.0 + 2.0 * active;
    let thumb_wrap = div()
        .absolute(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .pad(0.0, 8.0, 0.0, 8.0)
        .child(
            row()
                .w_full()
                .h_full()
                .align_center()
                .child(div().w_pct(frac).h(1.0))
                .child(
                    div()
                        .size(thumb_size, thumb_size)
                        .radius(thumb_size * 0.5)
                        .no_shrink()
                        .offset(-thumb_size * 0.5, 0.0)
                        .bg(Color::WHITE)
                        .shadow(2.0, 6.0, Color::BLACK.with_alpha(0.42)),
                ),
        );
    let el = div().id(me).w_full().h(24.0).child(track).child(thumb_wrap);
    (el, updated)
}

#[derive(Clone, Copy)]
pub struct TextFieldOpts<'a> {
    pub placeholder: &'a str,
    pub max_len: usize,
    pub digits_only: bool,
    pub font_size: f32,
    pub height: f32,
    pub radius: f32,
    pub px: f32,
    pub icon_size: f32,
    // a thin ring while it's typed in, only for a look that asks for one
    pub border: bool,
    pub tracking: f32,
    pub icon: Option<&'static str>,
    pub clearable: bool,
    // shows dots instead of the letters, for passwords
    pub hidden: bool,
    pub bg: Option<Color>,
}

impl<'a> Default for TextFieldOpts<'a> {
    fn default() -> Self {
        Self {
            placeholder: "",
            max_len: 80,
            digits_only: false,
            font_size: 13.5,
            height: 40.0,
            radius: 20.0,
            px: 14.0,
            icon_size: 14.0,
            border: false,
            tracking: -0.02,
            icon: None,
            clearable: false,
            hidden: false,
            bg: None,
        }
    }
}

// a one line pill shaped text field
pub fn text_field<'a>(ui: &mut Ui, me: Id, value: &mut String, opts: TextFieldOpts<'_>) -> (El<'a>, bool, bool) {
    let clear_id = sub(me, 77);
    let mut cleared = false;
    if opts.clearable && ui.clicked(clear_id) {
        value.clear();
        ui.focus(me);
        cleared = true;
    }
    let (edited, submitted) = ui.edit_text(me, value, opts.max_len, opts.digits_only);
    let focused = ui.is_focused(me);
    let focus_t = ui.flag(sub(me, 11), focused, 0.18);
    let selected = ui.text_is_selected(me);
    let h = hover(ui, me);
    let bg = match opts.bg {
        Some(c) => Color::rgba(
            (c.r + 0.04 * focus_t + 0.02 * h * (1.0 - focus_t)).min(1.0),
            (c.g + 0.04 * focus_t + 0.02 * h * (1.0 - focus_t)).min(1.0),
            (c.b + 0.04 * focus_t + 0.02 * h * (1.0 - focus_t)).min(1.0),
            (c.a + 0.05 * focus_t + 0.025 * h * (1.0 - focus_t)).min(1.0),
        ),
        None => Color::WHITE.with_alpha(0.10 + 0.03 * h * (1.0 - focus_t) + 0.06 * focus_t),
    };
    let caret_on = focused && ((ui.time() * 2.0) as i32 % 2 == 0);
    let content = if value.is_empty() {
        let placeholder = crate::i18n::tr(opts.placeholder.into());
        let label = if caret_on { format!("|{placeholder}") } else { placeholder.into_owned() };
        text(label, font(opts.font_size, Color::WHITE.with_alpha(0.42 + 0.08 * focus_t)).tracking(0.0).lines(1))
    } else {
        let letters = if opts.hidden { "•".repeat(value.chars().count()) } else { value.clone() };
        let shown = if caret_on && !selected { format!("{letters}|") } else { letters };
        let content = text(
            shown,
            font(opts.font_size, *TEXT).tracking(opts.tracking).lines(1),
        );
        if selected {
            content.bg(Color::WHITE.with_alpha(0.24)).radius(2.0)
        } else {
            content
        }
    };
    let mut field = row()
        .id(me)
        .w_full()
        .h(opts.height)
        .radius(opts.radius)
        .px(opts.px)
        .gap(10.0)
        .align_center()
        .bg(bg);
    if opts.border {
        field = field.stroke(1.0, Color::WHITE.with_alpha(0.22 * focus_t));
    }
    if let Some(ic) = opts.icon {
        field = field.child(icon(ic, opts.icon_size, Color::WHITE.with_alpha(0.52 + 0.22 * focus_t)));
    }
    field = field.child(div().grow(1.0).min_w(0.0).child(content));
    if opts.clearable && !value.is_empty() {
        field = field.child(icon_button(ui, clear_id, "close", (11.0, 11.0), 22.0, 0.7));
    }
    (field, edited || cleared, submitted)
}

// a page's big title with the line under it
pub fn page_head<'a>(ui: &mut Ui, title: &'static str, line: Option<String>, dim: f32) -> El<'a> {
    let (big, small) = (ui.part("page-title", None, States::NONE), ui.part("page-text", None, States::NONE));
    let words = |line: String| text_raw(line, small.text()).styled(&small).opacity(dim);
    col().min_w(0.0).child(text(title, big.text()).styled(&big)).child_opt(line.map(words))
}

// the filters along a page's top, one of them on
pub fn look_chips<'a>(ui: &mut Ui, prefix: &'static str, labels: &[&'static str], on: usize) -> El<'a> {
    let strip = ui.part("chips", None, States::NONE);
    let mut row_of = row().self_start().wrap().styled(&strip);
    for (i, label) in labels.iter().enumerate() {
        let me = id_at(prefix, i);
        let chip = ui.style(Some(&strip), "chip", Some(me), States::SELECTED.when(i == on));
        row_of = row_of.child(row().id(me).center().no_shrink().styled(&chip).child(text(*label, chip.text().lines(1))));
    }
    row_of
}

// a search or filter field at the size and in the colours the look gives fields, big is for the one a page is about
pub fn look_field<'a>(ui: &mut Ui, class: &'static str, placeholder: &'a str) -> TextFieldOpts<'a> {
    let style = ui.part_as("field", class, None, States::NONE);
    TextFieldOpts {
        placeholder,
        icon: Some("search"),
        clearable: true,
        font_size: style.num(Num::FontSize, 14.0),
        height: style.num(Num::Height, 42.0),
        radius: style.num(Num::Radius, 21.0),
        px: style.num(Num::PadLeft, 16.0),
        icon_size: style.num(Num::IconSize, 15.0),
        border: style.num(Num::Border, 0.0) > 0.0,
        tracking: -0.01,
        bg: style.ink(crate::ui::Ink::Background),
        ..TextFieldOpts::default()
    }
}
