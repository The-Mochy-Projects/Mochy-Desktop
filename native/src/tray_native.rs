// Windows notification area and macOS status menu, owned by winit's main thread.

#[cfg(target_os = "macos")]
#[path = "mac_menu.rs"]
mod mac_menu;

use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub use crate::tray_types::{TrayCommand, TraySnapshot};

const ID_TOGGLE: &str = "mochy-toggle";
const ID_PLAY: &str = "mochy-play";
const ID_NEXT: &str = "mochy-next";
const ID_PREV: &str = "mochy-prev";
const ID_SETTINGS: &str = "mochy-settings";
const ID_QUIT: &str = "mochy-quit";

pub struct TrayService {
    // none when the icon couldn't be made, which keeps is_online false so closing still quits
    icon: Option<TrayIcon>,
    #[cfg(target_os = "macos")]
    app_menu: Option<mac_menu::AppMenu>,
    visible: std::cell::Cell<bool>,
    cmd_rx: Receiver<TrayCommand>,
}

impl TrayService {
    pub fn start(wake: Arc<dyn Fn() + Send + Sync>, initial: TraySnapshot) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();

        let (tx, wake_click) = (cmd_tx.clone(), wake.clone());
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            let cmd = match event {
                #[cfg(windows)]
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => TrayCommand::ToggleWindow(None),
                TrayIconEvent::Click { button: MouseButton::Middle, button_state: MouseButtonState::Up, .. } => TrayCommand::PlayPause,
                _ => return,
            };
            if tx.send(cmd).is_ok() {
                wake_click();
            }
        }));
        let menu_wake = wake.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let cmd = match event.id.0.as_str() {
                ID_TOGGLE => TrayCommand::ToggleWindow(None),
                ID_PLAY => TrayCommand::PlayPause,
                ID_NEXT => TrayCommand::Next,
                ID_PREV => TrayCommand::Previous,
                ID_SETTINGS => TrayCommand::Settings,
                ID_QUIT => TrayCommand::Quit,
                #[cfg(target_os = "macos")]
                id => match mac_menu::command(id) {
                    Some(command) => command,
                    None => return,
                },
                #[cfg(windows)]
                _ => return,
            };
            if cmd_tx.send(cmd).is_ok() {
                menu_wake();
            }
        })));

        let icon = load_icon().and_then(|icon| {
            #[cfg(target_os = "macos")]
            let builder = TrayIconBuilder::new().with_icon_templated(icon);
            #[cfg(windows)]
            let builder = TrayIconBuilder::new().with_icon(icon);
            builder
                .with_tooltip(format_tooltip(&initial))
                .with_menu(Box::new(build_menu(&initial)))
                .with_menu_on_left_click(cfg!(target_os = "macos"))
                .build()
                .ok()
        });
        let service = Self {
            icon, cmd_rx, visible: std::cell::Cell::new(true),
            #[cfg(target_os = "macos")]
            app_menu: mac_menu::AppMenu::install(&initial).map_err(|e| eprintln!("Mochy menu: {e}")).ok(),
        };
        if initial.hide_icon {
            service.publish(initial);
        }
        service
    }

    pub fn is_online(&self) -> bool {
        self.icon.is_some() && self.visible.get()
    }

    pub fn poll_commands(&mut self) -> impl Iterator<Item = TrayCommand> + '_ {
        std::iter::from_fn(move || self.cmd_rx.try_recv().ok())
    }

    pub fn publish(&self, snapshot: TraySnapshot) {
        #[cfg(target_os = "macos")]
        if let Some(menu) = &self.app_menu {
            menu.update(&snapshot);
        }
        let Some(icon) = &self.icon else { return };
        if snapshot.hide_icon == self.visible.get() && icon.set_visible(!snapshot.hide_icon).is_ok() {
            self.visible.set(!snapshot.hide_icon);
        }
        if !self.visible.get() {
            return;
        }
        icon.set_menu(Some(Box::new(build_menu(&snapshot))));
        let _ = icon.set_tooltip(Some(format_tooltip(&snapshot)));
    }
}

impl Drop for TrayService {
    fn drop(&mut self) {
        TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
        MenuEvent::set_event_handler(None);
    }
}

// The same transparent white mark as the Linux tray. AppKit tints the alpha
// mask automatically, including when the menu bar switches appearance.
fn load_icon() -> Option<Icon> {
    let decoded = crate::own_pictures::drawn(include_bytes!("../assets/icons/mochy.svg"), if cfg!(windows) { 32 } else { 36 })?.into_rgba8();
    let (width, height) = decoded.dimensions();
    Icon::from_rgba(decoded.into_raw(), width, height).ok()
}

fn build_menu(s: &TraySnapshot) -> Menu {
    let menu = Menu::new();
    if s.has_track && !s.track_label.is_empty() {
        let label = escape_menu_label(&truncate_label(&s.track_label, 48));
        let _ = menu.append(&MenuItem::new(label, false, None));
        let _ = menu.append(&PredefinedMenuItem::separator());
    }
    let toggle = if s.window_visible { "Hide Mochy" } else { "Show Mochy" };
    let _ = menu.append(&MenuItem::with_id(ID_TOGGLE, crate::i18n::tr_str(toggle), true, None));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let play = if s.playing { "Pause" } else { "Play" };
    let _ = menu.append(&MenuItem::with_id(ID_PLAY, crate::i18n::tr_str(play), s.can_control && s.has_track, None));
    let _ = menu.append(&MenuItem::with_id(ID_NEXT, crate::i18n::tr_str("Next"), s.can_control && s.can_next, None));
    let _ = menu.append(&MenuItem::with_id(ID_PREV, crate::i18n::tr_str("Previous"), s.can_control && s.can_prev, None));
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::with_id(ID_SETTINGS, crate::i18n::tr_str("Settings"), s.can_control, None));
    let _ = menu.append(&MenuItem::with_id(ID_QUIT, crate::i18n::tr_str("Quit"), true, None));
    menu
}

// win32 menus read & as an underline marker, so a literal one has to be doubled
fn escape_menu_label(label: &str) -> String {
    label.replace('&', "&&")
}

fn truncate_label(label: &str, max_chars: usize) -> String {
    let mut chars = label.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", prefix.trim_end())
    } else {
        prefix
    }
}

// win32 tooltips stop at 127 characters
fn format_tooltip(s: &TraySnapshot) -> String {
    if s.has_track && !s.track_label.is_empty() {
        truncate_label(&s.track_label, 120)
    } else {
        "Mochy Music".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_mark_is_white_on_transparency() {
        let art = crate::own_pictures::drawn(include_bytes!("../assets/icons/mochy.svg"), 36).unwrap().into_rgba8();
        assert_eq!(art.get_pixel(0, 0)[3], 0);
        assert!(art.pixels().any(|p| p.0 == [255; 4]));
        assert!(art.pixels().all(|p| p[3] == 0 || p.0[..3] == [255; 3]));
    }

    #[test]
    fn escape_menu_label_doubles_ampersands() {
        assert_eq!(escape_menu_label("Tom & Jerry"), "Tom && Jerry");
    }

    #[test]
    fn truncate_label_clips_long_titles() {
        assert_eq!(truncate_label("Short title", 20), "Short title");
        assert_eq!(truncate_label("Very long song name here", 9), "Very long…");
    }

    #[test]
    fn tooltip_falls_back_when_stopped() {
        assert_eq!(format_tooltip(&TraySnapshot::default()), "Mochy Music");
        let playing = TraySnapshot { has_track: true, track_label: "Song — Artist".into(), ..Default::default() };
        assert_eq!(format_tooltip(&playing), "Song — Artist");
    }
}
