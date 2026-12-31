// the menu under your picture, you on a dotted card, then settings and anyone else who listens here, and the page it leads to

use super::sheet::{GAP, PAD, ROW_H};
use super::{settings_prefs, Shell, Tab};
use crate::gfx::{Color, Rect, Scene, TextSystem};
use crate::pages::profile::{Action, You};
use crate::pages::shelves::Frame;
use crate::pages::Covers;
use crate::theme::{bold, font, MENU_LIT, MENU_TILE, TEXT};
use crate::ui::{col, div, icon, id, id_at, image, paint, row, text, text_raw, El, Id, Painter, Ui};
use crate::widgets::{bounce, hover};

pub(super) const WIDTH: f32 = 268.0;
const HERO_H: f32 = 206.0;
const FACE: f32 = 78.0;
const DOT_GAP: f32 = 14.0;

pub(super) fn clicks(shell: &mut Shell, ui: &Ui) {
    if ui.clicked(id("profile-page")) || ui.clicked(id("profile-hero")) {
        shell.sheet.close();
        show_page(shell);
    } else if ui.clicked(id("profile-settings")) {
        shell.sheet.close();
        shell.open_settings(None, None);
    } else if ui.clicked(id("profile-add")) {
        shell.sheet.close();
        shell.open_settings(Some("profiles"), None);
    } else if let Some(other) = others(shell).into_iter().enumerate().find(|(i, _)| ui.clicked(id_at("profile-other", *i))).map(|(_, p)| p) {
        shell.sheet.close();
        // the who's listening screen asks for the passcode when that profile has one
        shell.profiles.gate = true;
        shell.choose_profile(other.id);
    }
}

fn show_page(shell: &mut Shell) {
    shell.full_open = false;
    shell.close_route();
    shell.close_artist();
    shell.tab = Tab::Profile;
    shell.profile_page.arrive();
}

// your own page, and what its buttons do
pub(super) fn page(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, main: Rect, frame: Frame, from: Option<Rect>) {
    let you = You {
        name: settings_prefs::profile_name(&shell.settings),
        number: settings_prefs::profile_card_number(&shell.settings),
        joined: crate::i18n::profile_date(&settings_prefs::profile_joined_label(&shell.settings)),
        picture: shell.profiles.avatar_tex,
        playing: shell.current.as_ref().map(|s| s.id.as_str()),
    };
    let mut covers = Covers::new(&mut shell.images, &shell.backend, scene.scale());
    let (view, action) = shell.profile_page.view(ui, &mut covers, &frame, &you, shell.library.snapshot(), shell.library.edition());
    ui.render(scene, text, view, main);
    match action {
        Some(Action::Edit) => shell.open_settings(Some("profiles"), None),
        Some(Action::Settings) => shell.open_settings(None, None),
        Some(Action::Artist { id, name }) => shell.open_artist(id, name, from),
        Some(Action::Library(action)) => super::library_desk::act(shell, ui, action, from),
        None => {}
    }
}

fn others(shell: &Shell) -> Vec<mochy_core::profiles::Profile> {
    let registry = &shell.profiles.registry;
    registry.profiles.iter().filter(|p| p.id != registry.active).cloned().collect()
}

pub(super) fn build<'a>(shell: &Shell, ui: &mut Ui) -> (Vec<El<'a>>, f32) {
    let others = others(shell);
    let mut rows = col().w_full().radius(16.0).bg(*MENU_TILE).clip().child(line(ui, id("profile-settings"), icon("settings", 16.0, TEXT.with_alpha(0.86)), "Settings".into()));
    for (i, p) in others.iter().enumerate() {
        rows = rows.child(line(ui, id_at("profile-other", i), super::profiles::avatar(p, 22.0), p.name.clone()));
    }
    rows = rows.child(line(ui, id("profile-add"), icon("plus", 14.0, TEXT.with_alpha(0.86)), "Add someone".into()));
    (vec![hero(shell, ui), rows], PAD * 2.0 + HERO_H + GAP + (others.len() + 2) as f32 * ROW_H)
}

fn hero<'a>(shell: &Shell, ui: &mut Ui) -> El<'a> {
    let (me, page) = (id("profile-hero"), id("profile-page"));
    let lit = hover(ui, page).max(hover(ui, me));
    let press = bounce(ui, page, 1.03, 0.95);
    let name = settings_prefs::profile_name(&shell.settings);
    let name = if name.is_empty() { crate::i18n::tr_str("You").to_string() } else { name };
    // the picture pops up a beat after the card, the way it does on the phone
    let pop = ui.flag(id("profile-face"), shell.sheet.is_open(), 0.42);
    let face = row().size(FACE, FACE).no_shrink().radius(FACE * 0.5).center().clip().bg(Color::WHITE.with_alpha(0.12)).scale(0.7 + 0.3 * pop);
    let face = match shell.profiles.avatar_tex {
        Some(picture) => face.child(image(picture).size(FACE, FACE)),
        None => face.child(icon("profile", 30.0, TEXT.with_alpha(0.8))),
    };
    col()
        .id(me)
        .w_full()
        .h(HERO_H)
        .no_shrink()
        .radius(18.0)
        .clip()
        .center()
        .bg(MENU_TILE.lerp(Color::BLACK, 0.28))
        .child(dots())
        .child(face)
        .child(text_raw(name, bold(19.0, *TEXT).tracking(-0.04).lines(1)).margin(12.0, 0.0, 12.0, 0.0))
        .child(row().id(page).h(32.0).px(16.0).radius(16.0).center().bg(Color::WHITE.with_alpha(0.14 + 0.1 * lit)).scale(press).child(text("Your page", bold(12.5, *TEXT))))
}

// the phone's dotted paper, faint enough to sit under words
pub(crate) fn dots<'a>() -> El<'a> {
    paint(|p: &mut Painter<'_>, r: Rect| {
        let (across, down) = ((r.w / DOT_GAP) as usize, (r.h / DOT_GAP) as usize);
        for i in 0..across * down {
            let (x, y) = (r.x + ((i % across) as f32 + 0.5) * DOT_GAP, r.y + ((i / across) as f32 + 0.5) * DOT_GAP);
            p.scene.fill(Rect::new(x, y, 2.0, 2.0), 1.0, Color::WHITE.with_alpha(0.08));
        }
    })
    .absolute(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

fn line<'a>(ui: &mut Ui, me: Id, face: El<'a>, label: String) -> El<'a> {
    let lit = hover(ui, me);
    row()
        .id(me)
        .h(ROW_H)
        .px(14.0)
        .gap(12.0)
        .align_center()
        .bg(MENU_LIT.with_alpha(lit))
        .child(div().w(22.0).no_shrink().child(row().center().child(face)))
        .child(text(label, font(13.5, *TEXT).lines(1)).grow(1.0).min_w(0.0))
}
