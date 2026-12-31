// the app itself, its language, the tray, updates, what it keeps on disk, and starting over

use super::settings::{action_pill, card_group, row_divider, section_title, toggle_row_note};
use super::settings_parts::{chip, flag_switch, group, head, line, pref_switch};
use super::settings_prefs::{set_pref, Category};
use super::Shell;
use crate::backend::format_bytes;
#[cfg(target_os = "linux")]
use crate::gfx::Color;
use crate::theme::{bold, font, SETTINGS_CARD, TEXT, TEXT_SECONDARY};
use crate::ui::{col, id, id_at, row, text, El, Ui};
use serde_json::json;

#[cfg(target_os = "linux")]
const GREEN: Color = Color::hex(0x4ade80);

pub(super) fn general<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let explicit = line("bh-exp", "close", "Hide explicit songs on Home", "They still show up in search and your library.");
    let rest = line("bh-bg-restrict", "clock", "Rest in the background", "Uses less memory and battery while Mochy is out of sight. Music keeps playing.");
    let language = language_row(shell, ui, dirty);
    let explicit = flag_switch(&mut shell.settings.hide_explicit, ui, dirty, &explicit);
    let (rest, _) = pref_switch(&mut shell.settings, ui, dirty, &rest, &["behavior", "backgroundRestriction"], true);
    let page = col().w_full().child(head(Category::Behavior)).child(card_group().child(language)).child(group(vec![explicit, rest]).margin(12.0, 0.0, 0.0, 0.0));
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    let page = page.child(section_title("When the window is closed")).child(tray_rows(shell, ui, dirty));
    page.child(super::update::section(shell, ui, dirty))
}

// the computer's own language, or one of ours whatever the computer uses
fn language_row<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let opts = [
        ("system", "System"),
        ("en", "English"),
        ("ko", "한국어"),
        ("es", "Español"),
        ("fr", "Français"),
        ("pt-BR", "Português (BR)"),
    ];
    let current = super::settings_prefs::language(&shell.settings).to_string();

    let mut chips = row().w_full().wrap().gap(8.0);
    for (idx, (value, label)) in opts.into_iter().enumerate() {
        let me = id_at("bh-lang", idx);
        let on = value == current;
        if ui.clicked(me) && !on {
            set_pref(&mut shell.settings, &["behavior", "language"], json!(value));
            crate::i18n::set_choice(value);
            // korean lyrics drop their romanised line in korean, so the song playing now loads its lyrics again
            if let (Some(song), super::LyricsState::Found(_)) = (shell.current.clone(), &shell.lyrics) {
                let pick = shell.lyrics_source.map_or(crate::backend::LyricsPick::Usual, crate::backend::LyricsPick::Provider);
                shell.backend.lyrics(song, pick);
            }
            *dirty = true;
        }
        chips = chips.child(chip(ui, me, label, on));
    }

    col().id(id("bh-lang-row")).w_full().pad(12.0, 14.0, 14.0, 14.0).gap(12.0).child(text("Language", bold(14.0, *TEXT))).child(chips)
}

// keep playing in the tray, and the gnome top bar buttons when gnome is the desktop
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn tray_rows<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let group = card_group();
    #[cfg(target_os = "macos")]
    let group = {
        let enabled = super::settings_prefs::menu_bar_enabled(&shell.settings);
        let (menu, clicked) = toggle_row_note(ui, id("bh-menu-bar"), Some("play"), "Show Mochy in the menu bar", ("The song and its buttons, up next to the clock.", *TEXT_SECONDARY), enabled);
        if clicked {
            set_pref(&mut shell.settings, &["behavior", "menuBar"], json!(!enabled));
            *dirty = true;
        }
        let group = group.child(menu);
        if !enabled {
            return group;
        }
        group.child(row_divider())
    };
    let close_to_tray = crate::shell::settings_prefs::close_to_tray_enabled(&shell.settings);
    let (r_tray, f_tray) = toggle_row_note(ui, id("bh-tray"), Some("winMin"), "Keep playing in tray when closed", ("Closing the window leaves the music on.", *TEXT_SECONDARY), close_to_tray);
    if f_tray {
        set_pref(&mut shell.settings, &["behavior", "closeToTray"], json!(!close_to_tray));
        *dirty = true;
    }
    let group = group.child(r_tray);
    #[cfg(not(target_os = "linux"))]
    {
        return group;
    }
    #[cfg(target_os = "linux")]
    {
    if !crate::gnome_panel::is_gnome_session() {
        return group;
    }
    let top_bar = crate::shell::settings_prefs::top_bar_controls_enabled(&shell.settings);
    let note = if top_bar && shell.top_bar_extension_active() {
        ("Active in your GNOME top bar", GREEN)
    } else if top_bar {
        ("Installed. Log out and back in once so GNOME can load it.", Color::hex(0xfbbf24))
    } else {
        ("Shows Mochy, Previous, Play/Pause and Next in the top bar", *TEXT_SECONDARY)
    };
    let (r_bar, f_bar) = toggle_row_note(ui, id("bh-topbar"), Some("play"), "Show playback buttons in top bar (GNOME)", note, top_bar);
    if f_bar {
        let next = !top_bar;
        set_pref(&mut shell.settings, &["behavior", "topBarControls"], json!(next));
        shell.set_top_bar_controls(next);
        *dirty = true;
    }
    group.child(row_divider()).child(r_bar)
    }
}

pub(super) fn storage<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    if ui.clicked(id("st-clear")) {
        shell.backend.clear_cache();
    }
    if ui.clicked(id("st-export")) {
        shell.backend.export_user_data();
    }
    if ui.clicked(id("st-import")) {
        shell.backend.import_user_data();
    }
    let st = shell.storage;
    let stat_box = |label: &'static str, value: String| {
        col()
            .grow(1.0)
            .min_w(0.0)
            .p(16.0)
            .radius(22.0)
            .bg(*SETTINGS_CARD)
            .gap(4.0)
            .child(text(label, font(12.0, *TEXT_SECONDARY)))
            .child(text(value, bold(20.0, *TEXT)))
    };

    let stats_row = row()
        .w_full()
        .gap(10.0)
        .child(stat_box("Library", format_bytes(st.library_bytes)))
        .child(stat_box("Music files", format_bytes(st.local_bytes)))
        .child(stat_box("Playlist covers", format_bytes(st.covers_bytes)));

    col()
        .w_full()
        .child(head(Category::Storage))
        .child(stats_row)
        .child(section_title("Make room"))
        .child(act_row(ui, "st-clear", "Clear the cache", "Covers and pages load again the next time you see them.", "Clear"))
        .child(section_title("Backup"))
        .child(
            card_group()
                .child(act_line(ui, "st-export", "Save a backup", "Your library, playlists and settings in one file.", "Save"))
                .child(row_divider())
                .child(act_line(ui, "st-import", "Bring one back", "Picks up a backup file you saved before.", "Open")),
        )
}

// what a button does on the left and the button on the right
fn act_line<'a>(ui: &mut Ui, me: &'static str, title: &'static str, note: &'static str, label: &'static str) -> El<'a> {
    row()
        .w_full()
        .px(14.0)
        .py(11.0)
        .gap(14.0)
        .align_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text(title, bold(14.0, *TEXT))).child(text(note, font(12.0, *TEXT_SECONDARY)).wrap()))
        .child(action_pill(ui, id(me), label, false, false))
}

fn act_row<'a>(ui: &mut Ui, me: &'static str, title: &'static str, note: &'static str, label: &'static str) -> El<'a> {
    card_group().child(act_line(ui, me, title, note, label))
}

pub(super) fn advanced<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    if ui.clicked(id("adv-reset")) {
        use super::alert::{Alert, AlertAction::*};
        shell.alert = Some(Alert::problem("Put every setting back?", "Everything on these pages goes back to how it was at the start. Your name, library, playlists and downloads stay.", vec![Cancel, ResetSettings]));
    }
    let management = (!crate::system::MOBILE).then(|| management(shell, ui));
    col()
        .w_full()
        .child(head(Category::Advanced))
        .child(act_row(ui, "adv-reset", "Put every setting back", "Your library, playlists and downloads stay as they are.", "Reset"))
        .child_opt(management)
}

// every setting as it was on the first day, except who you are
pub(super) fn reset(shell: &mut Shell) {
    #[cfg(target_os = "linux")]
    let was_top_bar = super::settings_prefs::top_bar_controls_enabled(&shell.settings);
    let you = shell.settings.prefs.get("profile").cloned();
    shell.settings = mochy_core::library::AppSettings::default();
    if let Some(you) = you {
        set_pref(&mut shell.settings, &["profile"], you);
    }
    #[cfg(target_os = "linux")]
    if was_top_bar {
        shell.set_top_bar_controls(false);
    }
    shell.apply_settings();
    shell.backend.update_settings(shell.settings.clone());
    shell.toast("Every setting is back to how it started.".into());
}

fn management<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    use super::alert::{Alert, AlertAction::*};
    let onboard = id("adv-onboarding");
    let remove = id("adv-uninstall");
    if shell.settings_ui.removal.is_none() {
        if ui.clicked(onboard) {
            shell.alert = Some(Alert::problem("Return to onboarding?", "Mochy will restart at the welcome screen. Your profiles, settings, library and downloads will stay on this computer.", vec![Cancel, Onboarding]));
        } else if ui.clicked(remove) {
            let note = if cfg!(windows) {
                "Mochy will close and open its uninstaller. Your library and downloads will be kept."
            } else if cfg!(target_os = "macos") {
                "Move this copy of Mochy to the Trash and quit? Your library and downloads will be kept."
            } else {
                "Remove this installation and quit? System packages may require authorization. Your library and downloads will be kept."
            };
            shell.alert = Some(Alert::problem("Uninstall Mochy?", note, vec![Cancel, Uninstall]));
        }
    }
    let buttons = row().w_full().wrap().p(14.0).gap(8.0)
        .child(action_pill(ui, onboard, "See the welcome screen again", false, false))
        .child(action_pill(ui, remove, if shell.settings_ui.removal.is_some() { "Uninstalling…" } else { "Uninstall Mochy" }, true, false));
    col().w_full().child(section_title("Manage Mochy")).child(card_group().child(buttons))
}

// Package authorization can take a while. Keep the player and window responsive.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(super) fn start_removal(shell: &mut Shell) {
    if shell.settings_ui.removal.is_some() { return; }
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = shell.wake.clone();
    match std::thread::Builder::new().name("mochy-remove".into()).spawn(move || {
        let _ = tx.send(crate::setup::remove_installed());
        wake();
    }) {
        Ok(_) => shell.settings_ui.removal = Some(rx),
        Err(e) => shell.toast(format!("Could not start uninstall ({e}).")),
    }
}

pub(super) fn poll_removal(shell: &mut Shell) {
    use super::alert::{Alert, AlertAction};
    let Some(rx) = &shell.settings_ui.removal else { return };
    match rx.try_recv() {
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Ok(Ok(())) => shell.window_request = Some(super::WindowRequest::Quit),
        result => {
            let reason = result.unwrap_or_else(|_| Err("The uninstaller stopped unexpectedly.".into())).unwrap_err();
            shell.alert = Some(Alert::problem("Could not uninstall Mochy", reason, vec![AlertAction::Dismiss]));
        }
    }
    shell.settings_ui.removal = None;
}
