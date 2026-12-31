// the shell's side of the desktop tray icon and the optional gnome top bar buttons, so closing the window can keep the music going

use super::{settings_prefs, Shell, WindowRequest};
#[cfg(target_os = "linux")]
use crate::gnome_panel::{GnomePanel, SyncMode};
#[cfg(target_os = "macos")]
use crate::tray_types::MacAction;
use crate::tray::{TrayCommand, TrayService, TraySnapshot};

pub(crate) struct TrayState {
    service: Option<TrayService>,
    #[cfg(target_os = "macos")]
    pending_menu: Vec<MacAction>,
    #[cfg(target_os = "linux")]
    gnome_panel: GnomePanel,
    #[cfg(target_os = "linux")]
    panel_extension_active: bool,
    // the top bar setting is applied once, when the saved settings first arrive
    #[cfg(target_os = "linux")]
    synced_top_bar_pref: bool,
    // the token the tray handed over with a show, so wayland lets the window take focus
    activation_token: Option<String>,
    window_visible: bool,
    last_sent: Option<TraySnapshot>,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            service: None,
            #[cfg(target_os = "macos")]
            pending_menu: Vec::new(),
            #[cfg(target_os = "linux")]
            gnome_panel: GnomePanel::new(),
            #[cfg(target_os = "linux")]
            panel_extension_active: false,
            #[cfg(target_os = "linux")]
            synced_top_bar_pref: false,
            activation_token: None,
            window_visible: false,
            last_sent: None,
        }
    }
}

impl Shell {
    pub fn start_tray(&mut self) {
        self.tray.window_visible = true;
        #[cfg(target_os = "linux")]
        self.tray.gnome_panel.sync(SyncMode::ProbeOnly, self.wake.clone());
        let initial = self.tray_snapshot();
        self.tray.last_sent = Some(initial.clone());
        self.tray.service = Some(TrayService::start(self.wake.clone(), initial));
    }

    // closing only hides the window when the setting is on and a tray icon is actually there to bring it back
    pub fn should_close_to_tray(&self) -> bool {
        let available = self.tray.service.as_ref().is_some_and(TrayService::is_online);
        #[cfg(target_os = "linux")]
        let available = available || self.tray.panel_extension_active;
        settings_prefs::close_to_tray_enabled(&self.settings) && available
    }

    pub fn take_tray_activation_token(&mut self) -> Option<String> {
        self.tray.activation_token.take()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn top_bar_extension_active(&self) -> bool {
        self.tray.panel_extension_active
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn set_top_bar_controls(&mut self, enable: bool) {
        self.tray.synced_top_bar_pref = true;
        self.tray.gnome_panel.sync(SyncMode::SetEnabled(enable), self.wake.clone());
    }

    // turns the top bar buttons back on at startup for someone who had them on, once the saved settings land
    #[cfg(target_os = "linux")]
    pub(crate) fn sync_top_bar_pref_once(&mut self) {
        if self.tray.service.is_none() || self.tray.synced_top_bar_pref {
            return;
        }
        self.tray.synced_top_bar_pref = true;
        if settings_prefs::top_bar_controls_enabled(&self.settings) {
            self.tray.gnome_panel.sync(SyncMode::StartupEnable, self.wake.clone());
        }
    }

    pub fn set_tray_window_visible(&mut self, visible: bool) {
        self.tray.window_visible = visible;
        self.sync_tray();
    }

    // picks up the top bar extension's state and runs what the tray menu asked for
    pub(crate) fn poll_tray(&mut self) {
        #[cfg(target_os = "linux")]
        {
        let updates: Vec<_> = self.tray.gnome_panel.poll_updates().collect();
        let mut panel_changed = false;
        for update in updates {
            if self.tray.panel_extension_active != update.active {
                self.tray.panel_extension_active = update.active;
                panel_changed = true;
            }
            if let Some(msg) = update.toast {
                self.toast(msg);
            }
        }
        if panel_changed {
            self.sync_tray();
        }
        }
        let Some(service) = self.tray.service.as_mut() else { return };
        let cmds: Vec<TrayCommand> = service.poll_commands().collect();
        for cmd in cmds {
            match cmd {
                TrayCommand::ShowWindow(token) => {
                    self.tray.activation_token = token;
                    self.window_request = Some(WindowRequest::Show);
                }
                TrayCommand::HideWindow => self.window_request = Some(WindowRequest::Hide),
                TrayCommand::ToggleWindow(token) => self.window_request = Some(toggle_window_request(&mut self.tray, token)),
                TrayCommand::Quit => self.window_request = Some(WindowRequest::Quit),
                #[cfg(target_os = "macos")]
                TrayCommand::Mac(action) => {
                    self.tray.pending_menu.push(action);
                    if !self.tray.window_visible {
                        self.window_request = Some(WindowRequest::Show);
                    }
                }
                _ if self.profiles.gate => {}
                TrayCommand::Settings => {
                    self.open_settings(None, None);
                    self.window_request = Some(WindowRequest::Show);
                }
                TrayCommand::PlayPause => self.toggle_play(),
                TrayCommand::Next => self.next(),
                TrayCommand::Previous => self.previous(),
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn apply_mac_menu(&mut self, ui: &mut crate::ui::Ui) {
        use MacAction::*;
        for action in std::mem::take(&mut self.tray.pending_menu) {
            match action {
                Cut => ui.input.cut = true,
                Copy => ui.input.copy = true,
                Paste => ui.input.paste = true,
                SelectAll => ui.input.select_all = true,
                Help => crate::system::open_outside("https://github.com/ryukeicii/Mochy-Desktop#readme"),
                Report => crate::system::open_outside("https://github.com/ryukeicii/Mochy-Desktop/issues"),
                _ if self.profiles.gate || self.alert.is_some() || self.playlist_form.is_open() => {}
                Import => self.open_settings(Some("import"), None),
                _ => {
                    ui.blur();
                    self.sheet.close();
                    self.lyrics_menu = None;
                    if self.settings_ui.open {
                        self.settings_ui.close(&self.backend);
                    }
                    if action == Player {
                        self.shortcut("p", true, false);
                        continue;
                    }
                    self.full_open = false;
                    if action == Sidebar {
                        self.sidebar_open = !self.sidebar_open;
                        continue;
                    }
                    self.close_route();
                    self.close_artist();
                    self.tab = match action {
                        Home => super::Tab::Home,
                        Local => super::Tab::Local,
                        Library => super::Tab::Library,
                        Search => {
                            self.focus_search = true;
                            super::Tab::Search
                        }
                        _ => unreachable!(),
                    };
                }
            }
        }
    }

    // sends the tray the player's state whenever what its menu shows changed
    pub(crate) fn sync_tray(&mut self) {
        if self.tray.service.is_none() {
            return;
        }
        let snapshot = self.tray_snapshot();
        if self.tray.last_sent.as_ref() == Some(&snapshot) {
            return;
        }
        self.tray.last_sent = Some(snapshot.clone());
        if let Some(service) = &self.tray.service {
            service.publish(snapshot);
        }
    }

    fn tray_snapshot(&self) -> TraySnapshot {
        let has_track = self.current.is_some();
        let track_label = self
            .current
            .as_ref()
            .map(|s| {
                let artists = s.artist_names();
                if artists.is_empty() { s.title.clone() } else { format!("{} — {artists}", s.title) }
            })
            .unwrap_or_default();
        TraySnapshot {
            window_visible: self.tray.window_visible,
            playing: self.playing(),
            has_track,
            track_label,
            can_next: self.can_go_next(),
            can_prev: has_track,
            can_control: !self.profiles.gate,
            #[cfg(target_os = "linux")]
            hide_icon: self.tray.panel_extension_active,
            #[cfg(windows)]
            hide_icon: false,
            // A hidden window must always have a way back, even if preferences change remotely.
            #[cfg(target_os = "macos")]
            hide_icon: self.tray.window_visible && !settings_prefs::menu_bar_enabled(&self.settings),
        }
    }
}

// a click on the tray icon hides a window that's showing and brings back one that isn't
fn toggle_window_request(tray: &mut TrayState, token: Option<String>) -> WindowRequest {
    if tray.window_visible {
        WindowRequest::Hide
    } else {
        tray.activation_token = token;
        WindowRequest::Show
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_window_hides_whenever_window_is_visible() {
        let mut tray = TrayState { window_visible: true, ..Default::default() };
        assert_eq!(toggle_window_request(&mut tray, Some("tok-1".into())), WindowRequest::Hide);
        assert_eq!(tray.activation_token, None);

        tray.window_visible = false;
        assert_eq!(toggle_window_request(&mut tray, Some("tok-2".into())), WindowRequest::Show);
        assert_eq!(tray.activation_token.as_deref(), Some("tok-2"));
    }
}
