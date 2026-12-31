// the settings modal, a rounded card over a dim scrim with a category sidebar and live search on the left and card groups on the right, and on a phone a full screen page under the tabs

use super::devices;
use super::settings_integrations::{self, IntegrationsUi};
use super::settings_prefs::{animations_enabled, profile_name, Category};
use super::settings_search::{self, search_matches, Found};
use super::{settings_app, settings_local, settings_look, settings_player, settings_quality, settings_sound, Shell};
use crate::gfx::{Color, Rect, Scene, TextSystem};
use crate::i18n::tr;
use crate::importer::{Around, ImporterUi, COVER};
use crate::theme::{bold, font, SETTINGS, SETTINGS_CARD, TEXT, TEXT_SECONDARY, TEXT_TERTIARY};
use crate::ui::{col, div, icon, id, id_at, image, row, text, text_raw, El, Id, Ui};
use crate::widgets::{bounce, hover, picked, slider, text_field, toggle_switch, TextFieldOpts};
use std::borrow::Cow;

const BADGE_BG: Color = Color::hex(0xe8e8ea);
const BADGE_INK: Color = Color::hex(0x111111);
const CLOSE_BG: Color = Color::hex(0x4e4e4e);
const DANGER: Color = Color::hex(0xff8a80);

const SIDEBAR_GROUPS: &[(&str, &[Category])] = &[
    ("Playing music", &[Category::AudioLab, Category::Quality, Category::Playback]),
    ("Look", &[Category::NowPlaying, Category::Appearance, Category::Modules]),
    ("Your music", &[Category::Import, Category::Local, Category::Devices, Category::Integrations]),
    ("App", &[Category::Behavior, Category::Storage, Category::Advanced]),
];

pub(crate) struct SettingsUi {
    pub open: bool,
    pub category: Category,
    pub search: String,
    pub audio_lab_sub: Option<&'static str>,
    pub devices: devices::DevicesUi,
    pub integrations: IntegrationsUi,
    pub importer: ImporterUi,
    // how tall the window is and its scale, for pages that load covers and skip rows past its end
    pub(super) window: (f32, f32),
    // the room around a page, for one that paints out to the pane's edges
    pub(super) pane_pad: (f32, f32, f32, f32),
    // typing saves a moment after the last key, so each letter isn't a write to disk
    pub(super) save_at: Option<f32>,
    pub(super) removal: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    // the row a search led to, lit until it has been seen
    pub(super) found: Option<Found>,
    // on a phone the list of categories shows first and a tap opens one, and once settings cover the screen the page under them rests
    pub phone_page: bool,
    pub phone_covers: bool,
}

impl Default for SettingsUi {
    fn default() -> Self {
        Self {
            open: false,
            category: Category::AudioLab,
            search: String::new(),
            audio_lab_sub: None,
            devices: devices::DevicesUi::default(),
            integrations: IntegrationsUi::default(),
            importer: ImporterUi::default(),
            window: (0.0, 1.0),
            pane_pad: (0.0, 0.0, 0.0, 0.0),
            save_at: None,
            removal: None,
            found: None,
            phone_page: false,
            phone_covers: false,
        }
    }
}

impl SettingsUi {
    pub(crate) fn open_at(&mut self, cat: Category, backend: &crate::backend::Backend) {
        self.open = true;
        self.category = cat;
        self.phone_page = true;
        self.audio_lab_sub = None;
        self.found = None;
        self.devices.reset_sub();
        self.integrations.reset();
        self.importer.reset();
        backend.storage_stats();
        backend.link_state();
    }

    pub(crate) fn close(&mut self, backend: &crate::backend::Backend) {
        if self.devices.is_pairing() {
            backend.link_close_pairing();
        }
        self.open = false;
        self.devices.reset_sub();
        self.integrations.reset();
        self.importer.reset();
    }
}

pub(super) fn draw(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, w: f32, h: f32) {
    // handle scrim / close clicks from previous frame before computing open animation
    if shell.settings_ui.open && (ui.clicked(id("sp-close")) || ui.clicked(id("sp-scrim"))) {
        shell.settings_ui.close(&shell.backend);
        ui.blur();
    }

    if ui.clicked(id("sp-phone-back")) {
        shell.settings_ui.phone_page = false;
    }
    save_if_due(shell, ui);

    let anim = animations_enabled(&shell.settings);
    let dur = if !anim {
        0.0
    } else if shell.settings_ui.open {
        0.48
    } else {
        0.32
    };
    let open = ui.flag(id("settings-modal"), shell.settings_ui.open, dur);
    if open <= 0.001 {
        shell.settings_ui.phone_covers = false;
        return;
    }
    nav_clicks(shell, ui);
    shell.settings_ui.window = (h, scene.scale());
    if shell.phone {
        draw_phone(shell, ui, scene, text_system, w, h, open);
        return;
    }

    let full = Rect::new(0.0, 0.0, w, h);
    scene.fill(full, 0.0, Color::BLACK.with_alpha(0.60 * open));
    // scrim captures pointer clicks outside the card
    ui.render(scene, text_system, div().id(id("sp-scrim")).w_full().h_full(), full);

    let card_w = (w - 48.0).min(1060.0).max(580.0);
    let card_h = (h - 48.0).min(780.0).max(460.0);
    let card_rect = Rect::new((w - card_w) * 0.5, (h - card_h) * 0.5, card_w, card_h);

    let mut dirty_settings = false;
    let sidebar_w = (card_w * 0.32).clamp(250.0, 336.0);
    let sidebar = build_sidebar(shell, ui, sidebar_w, (36.0, 18.0, 0.0, 22.0));
    let right = build_right_pane(shell, ui, &mut dirty_settings, (52.0, 44.0, 48.0, 40.0), None);
    apply_changes(shell, ui, dirty_settings);

    let close_id = id("sp-close");
    let ch = hover(ui, close_id);
    let cs = bounce(ui, close_id, 1.06, 0.90);
    let close_btn = row()
        .id(close_id)
        .size(42.0, 42.0)
        .radius(21.0)
        .center()
        .bg(CLOSE_BG.lerp(Color::WHITE, 0.12 * ch))
        .scale(cs)
        .child(icon("close", 15.0, *TEXT))
        .absolute(Some(22.0), Some(24.0), None, None);

    // the card takes its own clicks, so a press on its background never reaches the dim behind it and closes everything
    let card = row()
        .id(id("sp-card"))
        .w_full()
        .h_full()
        .radius(44.0)
        .bg(*SETTINGS)
        .shadow(28.0, 90.0, Color::BLACK.with_alpha(0.55 * open))
        .clip()
        .opacity(open)
        .scale(0.96 + 0.04 * open)
        .offset(0.0, 18.0 * (1.0 - open))
        .child(sidebar)
        .child(right)
        .child(close_btn);

    ui.render(scene, text_system, card, card_rect);
    let pane = pane_id(shell);
    let beside = Rect::new(card_rect.x + sidebar_w, card_rect.y, card_w - sidebar_w, card_h);
    settings_search::glow(&mut shell.settings_ui.found, ui, scene, pane, beside);
}

// a change still waiting to be saved goes to disk once its moment has passed or the settings close, before anything can return early
fn save_if_due(shell: &mut Shell, ui: &mut Ui) {
    let now = ui.time();
    if shell.settings_ui.save_at.is_some_and(|at| now >= at || !shell.settings_ui.open) {
        shell.settings_ui.save_at = None;
        shell.backend.update_settings(shell.settings.clone());
    }
}

// a category or a search result picked in the sidebar, which on a phone also opens its page
fn nav_clicks(shell: &mut Shell, ui: &mut Ui) {
    if !shell.settings_ui.open {
        return;
    }
    if let Some(cat) = Category::ALL.into_iter().find(|cat| ui.clicked(id_at("sp-cat", *cat as usize))) {
        show(shell, cat, None);
    }
    // a search result opens its page and lights its row up, and enter takes the first one
    let hits = search_matches(&shell.settings_ui.search);
    let entered = ui.memory::<bool>(id("sp-enter"));
    let first = std::mem::take(entered).then_some(0);
    let picked = (0..hits.len()).find(|i| ui.clicked(id_at("sp-hit", *i))).or(first);
    if let Some(hit) = picked.and_then(|i| hits.get(i)) {
        show(shell, hit.cat, hit.sub);
        shell.settings_ui.found = Found::new(hit);
        shell.settings_ui.search.clear();
        ui.blur();
    }
}

// opens a page at its start, and a phone waiting to be paired is let go when you leave that one
fn show(shell: &mut Shell, cat: Category, sub: Option<&'static str>) {
    if cat != Category::Devices && shell.settings_ui.devices.is_pairing() {
        shell.backend.link_close_pairing();
    }
    let ui = &mut shell.settings_ui;
    ui.category = cat;
    ui.phone_page = true;
    ui.found = None;
    ui.audio_lab_sub = sub.filter(|_| cat == Category::AudioLab);
    ui.devices.reset_sub();
    ui.integrations.reset();
    ui.integrations.sub = sub.filter(|_| cat == Category::Integrations);
    ui.importer.reset();
    shell.modules.go(super::settings_modules::Page::Hub);
    match cat {
        Category::Storage => shell.backend.storage_stats(),
        Category::Devices => shell.backend.link_state(),
        _ => {}
    }
}

// changes apply at once and reach the disk a moment after the last one
fn apply_changes(shell: &mut Shell, ui: &Ui, dirty: bool) {
    if dirty {
        shell.apply_settings();
        shell.settings_ui.save_at = Some(ui.time() + 0.6);
    }
}

// on a phone settings fill the screen under the tabs, the categories first and a category's page after a tap
fn draw_phone(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, w: f32, h: f32, open: f32) {
    let mut dirty = false;
    let top = shell.insets.top + 10.0;
    let body = if shell.settings_ui.phone_page {
        let back = back_button(ui, id("sp-phone-back"), "Settings");
        build_right_pane(shell, ui, &mut dirty, (top, 18.0, 40.0, 18.0), Some(back))
    } else {
        build_sidebar(shell, ui, w, (top + 6.0, 18.0, 0.0, 18.0))
    };
    apply_changes(shell, ui, dirty);
    let page = col().id(id("sp-card")).w_full().h_full().bg(Color::BLACK).opacity(open).offset(0.0, 24.0 * (1.0 - open)).child(body);
    ui.render(scene, text_system, page, Rect::new(0.0, 0.0, w, h));
    shell.settings_ui.phone_covers = open >= 0.999;
}

fn build_sidebar<'a>(shell: &mut Shell, ui: &mut Ui, width: f32, pad: (f32, f32, f32, f32)) -> El<'a> {
    let (field, _, entered) = text_field(
        ui,
        id("sp-search"),
        &mut shell.settings_ui.search,
        TextFieldOpts {
            placeholder: "Search settings",
            max_len: 48,
            icon: Some("search"),
            clearable: true,
            height: 48.0,
            radius: 24.0,
            font_size: 15.0,
            ..TextFieldOpts::default()
        },
    );
    *ui.memory::<bool>(id("sp-enter")) = entered;

    let query = shell.settings_ui.search.trim().to_string();
    let list = col().scroll_y(id("sp-list-scroll")).grow(1.0).min_h(0.0).gap(2.0).pad(14.0, 14.0, 22.0, 0.0).margin(0.0, -14.0, 0.0, 0.0);
    let list = if query.is_empty() { list.child(you(shell, ui)).children(pages(shell, ui)) } else { list.children(settings_search::results(ui, &query)) };
    col()
        .w(width)
        .h_full()
        .no_shrink()
        .pad(pad.0, pad.1, pad.2, pad.3)
        .child(text("Settings", bold(34.0, *TEXT).tracking(-0.03)).no_shrink().margin(0.0, 0.0, 16.0, 6.0))
        // it keeps its height, the long list under it used to squash it
        .child(field.no_shrink())
        .child(list)
}

// you at the top, with your picture, and everyone who listens here behind it
fn you<'a>(shell: &Shell, ui: &mut Ui) -> El<'a> {
    let me = id_at("sp-cat", Category::Profiles as usize);
    let is_on = !shell.phone && shell.settings_ui.category == Category::Profiles;
    let lit = picked(ui, me, is_on);
    let name = profile_name(&shell.settings);
    let name = if name.is_empty() { crate::i18n::tr_str("You").to_string() } else { name };
    let face = row().size(46.0, 46.0).radius(23.0).center().no_shrink().clip().bg(Color::WHITE.with_alpha(0.14));
    let face = match shell.profiles.avatar_tex {
        Some(picture) => face.child(image(picture).size(46.0, 46.0)),
        None => face.child(text_raw(name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default(), bold(19.0, *TEXT))),
    };
    let others = shell.profiles.registry.profiles.len();
    let note = if others > 1 { crate::i18n::tr(format!("{others} people listen here").into()) } else { crate::i18n::tr("Name, picture and profiles".into()) };
    row()
        .id(me)
        .w_full()
        .no_shrink()
        .align_center()
        .px(12.0)
        .py(11.0)
        .gap(13.0)
        .radius(22.0)
        .bg(SETTINGS_CARD.lerp(Color::WHITE, (0.05 * hover(ui, me)).max(0.12 * lit)))
        .scale(bounce(ui, me, 1.0, 0.985))
        .child(face)
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text_raw(name, bold(15.5, *TEXT).lines(1))).child(text_raw(note.into_owned(), font(12.5, *TEXT_SECONDARY).lines(1))))
        .child(icon("chevron", 12.0, Color::WHITE.with_alpha(0.4)))
}

fn pages<'a>(shell: &Shell, ui: &mut Ui) -> Vec<El<'a>> {
    let mut out = Vec::new();
    for (label, cats) in SIDEBAR_GROUPS {
        out.push(text(*label, bold(12.5, *TEXT_TERTIARY)).no_shrink().margin(16.0, 0.0, 5.0, 12.0));
        // signing in and picking files only work on a computer
        for &cat in cats.iter().filter(|cat| !crate::system::MOBILE || **cat != Category::Import) {
            out.push(page_link(shell, ui, cat));
        }
    }
    out
}

fn page_link<'a>(shell: &Shell, ui: &mut Ui, cat: Category) -> El<'a> {
    let me = id_at("sp-cat", cat as usize);
    // a phone's list only leads somewhere, so nothing in it stays lit
    let is_on = !shell.phone && shell.settings_ui.category == cat;
    let lit = picked(ui, me, is_on);
    let badge = row()
        .size(32.0, 32.0)
        .radius(16.0)
        .center()
        .no_shrink()
        .bg(Color::WHITE.with_alpha(0.08).lerp(BADGE_BG, lit))
        .child(icon(cat.icon(), 15.0, Color::WHITE.with_alpha(0.84).lerp(BADGE_INK, lit)));
    row()
        .id(me)
        .w_full()
        .min_h(48.0)
        .no_shrink()
        .align_center()
        .px(10.0)
        .gap(13.0)
        .radius(18.0)
        .bg(Color::WHITE.with_alpha((0.06 * hover(ui, me)).max(0.12 * lit)))
        .child(badge)
        .child(text(cat.label(), bold(14.5, Color::WHITE.with_alpha(0.86 + 0.14 * lit)).lines(1)).grow(1.0).min_w(0.0))
        .child_if(shell.phone, || icon("chevron", 12.0, Color::WHITE.with_alpha(0.4)))
}

pub(super) fn pane_id(shell: &Shell) -> Id {
    id_at("sp-pane", shell.settings_ui.category as usize)
}

fn build_right_pane<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool, pad: (f32, f32, f32, f32), head: Option<El<'a>>) -> El<'a> {
    let scroll_id = pane_id(shell);
    shell.settings_ui.pane_pad = pad;
    let body = match shell.settings_ui.category {
        Category::AudioLab => settings_sound::render(shell, ui, dirty),
        Category::Quality => settings_quality::render(shell, ui, dirty),
        Category::Playback => settings_sound::playback(shell, ui, dirty),
        Category::NowPlaying => settings_player::render(shell, ui, dirty),
        Category::Behavior => settings_app::general(shell, ui, dirty),
        Category::Appearance => settings_look::render(shell, ui, dirty),
        Category::Storage => settings_app::storage(shell, ui),
        Category::Devices => devices::render(shell, ui, dirty),
        Category::Integrations => settings_integrations::render(shell, ui, dirty),
        Category::Modules => super::settings_modules::render(shell, ui),
        Category::Profiles => super::profiles::settings_page(shell, ui),
        Category::Local => settings_local::render(shell, ui),
        Category::Advanced => settings_app::advanced(shell, ui),
        Category::Import => render_import(shell, ui),
    };
    // while a phone is steered, these same settings win on it too, so a line up top says so
    let body = match shell.steering_remote_name().filter(|_| shell.steer.is_some()) {
        Some(phone) => col()
            .w_full()
            .child(text(crate::i18n::tr(format!("While you control {phone}, the settings you change here change there too.").into()), font(13.0, *TEXT_SECONDARY).line_height(1.4)).margin(0.0, 0.0, 14.0, 6.0))
            .child(body),
        None => body,
    };
    let scroll_id = if shell.settings_ui.category == Category::Modules {
        shell.modules.scroll_id(scroll_id)
    } else {
        scroll_id
    };
    // the window's round corners would cut the ends of the scrollbar off
    let clear = if shell.phone { 0.0 } else { 40.0 };
    col().scroll_y(scroll_id).scrollbar_clear(clear, clear).grow(1.0).min_w(0.0).h_full().pad(pad.0, pad.1, pad.2, pad.3).child_opt(head).child(body)
}

// shared helpers for section titles, card groups and rows
pub(crate) fn section_title<'a>(label: &'static str) -> El<'a> {
    text(label, bold(12.5, *TEXT_SECONDARY).tracking(0.01)).margin(18.0, 0.0, 8.0, 8.0)
}

pub(crate) fn page_title<'a>(label: &'static str) -> El<'a> {
    text(label, bold(26.0, *TEXT).tracking(-0.025)).margin(0.0, 0.0, 14.0, 4.0)
}

pub(crate) fn card_group<'a>() -> El<'a> {
    col().w_full().radius(26.0).bg(*SETTINGS_CARD).pad(6.0, 6.0, 6.0, 6.0).gap(2.0)
}

pub(super) fn row_divider<'a>() -> El<'a> {
    div().w_full().h(1.0).px(16.0).child(div().w_full().h(1.0).bg(Color::WHITE.with_alpha(0.05)))
}

pub(crate) fn light_badge<'a>(icon_name: &'static str) -> El<'a> {
    row()
        .size(34.0, 34.0)
        .radius(17.0)
        .center()
        .no_shrink()
        .bg(BADGE_BG)
        .child(icon(icon_name, 16.0, BADGE_INK))
}

pub(crate) fn back_button<'a>(ui: &mut Ui, me: Id, label: &'static str) -> El<'a> {
    let h = hover(ui, me);
    row()
        .id(me)
        .self_start()
        .gap(6.0)
        .px(12.0)
        .py(7.0)
        .radius(999.0)
        .bg(Color::WHITE.with_alpha(0.07 + 0.08 * h))
        .margin(0.0, 0.0, 14.0, 0.0)
        .child(icon("arrowLeft", 14.0, *TEXT))
        .child(text(label, bold(13.0, *TEXT)))
}

pub(crate) fn toggle_row<'a>(
    ui: &mut Ui,
    me: Id,
    icon_name: Option<&'static str>,
    title: impl Into<Cow<'static, str>>,
    on: bool,
) -> (El<'a>, bool) {
    toggle_row_inner(ui, me, icon_name, title, None, on)
}

pub(super) fn toggle_row_note<'a>(
    ui: &mut Ui,
    me: Id,
    icon_name: Option<&'static str>,
    title: &'static str,
    note: (&'static str, Color),
    on: bool,
) -> (El<'a>, bool) {
    toggle_row_inner(ui, me, icon_name, title, Some(note), on)
}

fn toggle_row_inner<'a>(
    ui: &mut Ui,
    me: Id,
    icon_name: Option<&'static str>,
    title: impl Into<Cow<'static, str>>,
    note: Option<(&'static str, Color)>,
    on: bool,
) -> (El<'a>, bool) {
    let flipped = ui.clicked(me);
    let h = hover(ui, me);
    let title_cow = tr(title.into());
    let copy = match note {
        Some((msg, color)) => col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(text(title_cow.clone(), bold(14.0, *TEXT)))
            .child(text(msg, font(12.0, color).line_height(1.3)).wrap()),
        None => col().grow(1.0).min_w(0.0).child(text(title_cow, bold(14.0, *TEXT))),
    };
    let mut r = row()
        .id(me)
        .w_full()
        .min_h(52.0)
        .px(14.0)
        .py(10.0)
        .gap(13.0)
        .radius(20.0)
        .bg(Color::WHITE.with_alpha(0.05 * h));
    if let Some(ic) = icon_name {
        r = r.child(light_badge(ic));
    }
    r = r.child(copy).child(toggle_switch(ui, me, on));
    (r, flipped)
}

pub(crate) fn action_pill<'a>(ui: &mut Ui, me: Id, label: impl crate::ui::IntoText<'a>, danger: bool, solid: bool) -> El<'a> {
    let h = hover(ui, me);
    let s = bounce(ui, me, 1.02, 0.96);
    let (bg, fg) = if solid {
        (Color::WHITE.with_alpha(0.92 + 0.08 * h), Color::BLACK)
    } else if danger {
        (Color::rgba(1.0, 0.35, 0.35, 0.14 + 0.08 * h), DANGER)
    } else {
        (Color::WHITE.with_alpha(0.09 + 0.08 * h), *TEXT)
    };
    row()
        .id(me)
        .px(16.0)
        .py(10.0)
        .radius(14.0)
        .center()
        .bg(bg)
        .scale(s)
        .child(text(label, bold(13.0, fg)))
}

pub(super) fn slider_row<'a>(
    ui: &mut Ui,
    me: Id,
    title: impl crate::ui::IntoText<'a>,
    val_label: String,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
) -> (El<'a>, Option<f32>) {
    let (sl, changed) = slider(ui, me, value, min, max, step);
    let head = row()
        .w_full()
        .justify_between()
        .align_center()
        .child(text(title, bold(14.0, *TEXT)))
        .child(
            row()
                .px(10.0)
                .py(3.0)
                .radius(999.0)
                .bg(Color::WHITE.with_alpha(0.09))
                .child(text(val_label, bold(12.0, *TEXT))),
        );
    let block = col().w_full().px(14.0).py(10.0).gap(6.0).child(head).child(sl);
    (block, changed)
}

// one of a few looks to pick from, lighter while it's the picked one
pub(super) fn choice_card<'a>(ui: &mut Ui, me: Id, label: &'static str, picked: bool, picture: El<'a>) -> El<'a> {
    let lit = ui.flag(crate::ui::sub(me, 3), picked, 0.3);
    let glow = (0.05 * hover(ui, me)).max(0.13 * lit);
    col()
        .id(me)
        .grow(1.0)
        .min_w(0.0)
        .p(14.0)
        .gap(10.0)
        .radius(24.0)
        .bg(SETTINGS_CARD.lerp(Color::WHITE, glow))
        .child(picture)
        .child(row().justify_between().align_center().child(text(label, bold(14.0, *TEXT))).child_if(picked, || icon("check", 15.0, *TEXT)))
}

// import and sync, the same pages setup shows

fn render_import<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let Shell { images, backend, library, settings_ui, .. } = shell;
    let (tall, scale) = settings_ui.window;
    let own = library.snapshot().map_or(&[][..], |snapshot| &snapshot.playlists);
    let mut cover = |url: &str| images.get(backend, url, COVER, COVER, scale);
    let state = backend.imports.state();
    let mut around = Around { state: &state, asks: Vec::new(), own, cover: &mut cover, tall };
    let page = settings_ui.importer.settings_page(ui, &mut around);
    around.asks.into_iter().for_each(|ask| backend.imports.ask(ask));
    page
}
