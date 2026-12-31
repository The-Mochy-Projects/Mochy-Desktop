// AppKit's application menus are separate from the optional status item.
// Both deliver commands through the same main-thread event handler.
use super::{TrayCommand, TraySnapshot, ID_NEXT, ID_PLAY, ID_PREV, ID_QUIT, ID_SETTINGS};
use crate::i18n::tr_str;
use crate::tray_types::MacAction;
use tray_icon::menu::{
    accelerator::{Accelerator, Code, Modifiers},
    Menu, MenuItem, PredefinedMenuItem as Native, Submenu,
};

pub(super) fn command(id: &str) -> Option<TrayCommand> {
    use MacAction::*;
    Some(match id {
        "show" => TrayCommand::ShowWindow(None),
        "import" => TrayCommand::Mac(Import),
        "cut" => TrayCommand::Mac(Cut),
        "copy" => TrayCommand::Mac(Copy),
        "paste" => TrayCommand::Mac(Paste),
        "select-all" => TrayCommand::Mac(SelectAll),
        "find" => TrayCommand::Mac(Search),
        "home" => TrayCommand::Mac(Home),
        "local" => TrayCommand::Mac(Local),
        "library" => TrayCommand::Mac(Library),
        "sidebar" => TrayCommand::Mac(Sidebar),
        "player" => TrayCommand::Mac(Player),
        "help" => TrayCommand::Mac(Help),
        "report" => TrayCommand::Mac(Report),
        _ => return None,
    })
}

pub(super) struct AppMenu {
    _menu: Menu,
    settings: MenuItem,
    import: MenuItem,
    player: MenuItem,
    play: MenuItem,
    next: MenuItem,
    previous: MenuItem,
}

impl AppMenu {
    pub(super) fn install(snapshot: &TraySnapshot) -> tray_icon::menu::Result<Self> {
        use Code::*;
        let item = |id: &'static str, label: &'static str, key: Code| {
            MenuItem::with_id(id, tr_str(label), true, Some(Accelerator::new(Modifiers::META, key)))
        };
        let settings = item(ID_SETTINGS, "Settings…", Comma);
        let app = Submenu::with_items("Mochy", true, &[
            &Native::about(Some("About Mochy"), None), &Native::separator(),
            &settings, &Native::separator(), &Native::services(None), &Native::separator(),
            &Native::hide(Some("Hide Mochy")), &Native::hide_others(None), &Native::show_all(None),
            &Native::separator(), &item(ID_QUIT, "Quit Mochy", KeyQ),
        ])?;
        let import = item("import", "Import…", KeyI);
        let file = Submenu::with_items("File", true, &[&import, &Native::separator(), &Native::close_window(None)])?;
        // Text fields are painted in Mochy's canvas, so send editing commands to Ui.
        let edit = Submenu::with_items("Edit", true, &[
            &item("cut", "Cut", KeyX), &item("copy", "Copy", KeyC), &item("paste", "Paste", KeyV),
            &item("select-all", "Select All", KeyA), &Native::separator(), &item("find", "Search", KeyF),
        ])?;
        let player = item("player", "Now Playing", KeyP);
        let sidebar = MenuItem::with_id("sidebar", "Toggle Sidebar", true, Some(Accelerator::new(Modifiers::META | Modifiers::ALT, KeyB)));
        let view = Submenu::with_items("View", true, &[
            &item("home", "Home", Digit1), &item("local", "Local files", Digit2),
            &item("library", "Library", Digit3), &Native::separator(), &sidebar, &player,
            &Native::separator(), &Native::fullscreen(None),
        ])?;
        // Space stays with winit so the shortcut never consumes typed spaces.
        let play = MenuItem::with_id(ID_PLAY, "Play", false, None);
        let next = item(ID_NEXT, "Next", ArrowRight);
        let previous = item(ID_PREV, "Previous", ArrowLeft);
        let playback = Submenu::with_items(tr_str("Playback"), true, &[&play, &next, &previous])?;
        let window = Submenu::with_items("Window", true, &[
            &Native::minimize(None), &Native::zoom(None), &Native::separator(),
            &MenuItem::with_id("show", tr_str("Show Mochy"), true, None), &Native::bring_all_to_front(None),
        ])?;
        let help = Submenu::with_items("Help", true, &[
            &MenuItem::with_id("help", "Mochy Help", true, None),
            &MenuItem::with_id("report", "Report a Problem…", true, None),
        ])?;
        let menu = Menu::with_items(&[&app, &file, &edit, &view, &playback, &window, &help])?;
        menu.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();
        help.set_as_help_menu_for_nsapp();
        let bar = Self { _menu: menu, settings, import, player, play, next, previous };
        bar.update(snapshot);
        Ok(bar)
    }

    pub(super) fn update(&self, s: &TraySnapshot) {
        self.settings.set_enabled(s.can_control);
        self.import.set_enabled(s.can_control);
        self.player.set_enabled(s.can_control && s.has_track);
        self.play.set_text(tr_str(if s.playing { "Pause" } else { "Play" }));
        self.play.set_enabled(s.can_control && s.has_track);
        self.next.set_enabled(s.can_control && s.can_next);
        self.previous.set_enabled(s.can_control && s.can_prev);
    }
}
