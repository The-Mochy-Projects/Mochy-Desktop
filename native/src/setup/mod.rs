// mochy introducing itself in a window of its own, on the very first start or with --setup

mod accounts_page;
mod done;
mod girl;
mod greetings;
mod header;
mod headless;
mod import_page;
#[cfg_attr(not(windows), allow(dead_code))]
mod install;
mod install_page;
mod intro;
mod motion;
mod management;
pub(crate) use management::remove_installed;
mod panel;
mod phone;
mod profile_page;
#[cfg_attr(not(windows), allow(dead_code))]
mod remove;
mod remove_page;
mod ring;
mod screens;
mod sync_page;
mod welcome;
mod window;
#[cfg(windows)]
mod windows;

use crate::gfx::{Color, GpuPrefs, Scene, TextStyle};
use crate::theme::bold;
use crate::ui::{col, div, El};
use crate::{diag, instance};
pub(crate) use screens::Start;

// passed to the installed copy with the window's spot on the screen, so it goes on right where the setup file stopped
const INSTALLED_FLAG: &str = "--setup-at=";
// what windows settings runs to take mochy off the computer
#[cfg(windows)]
pub(crate) const REMOVE_FLAG: &str = "--uninstall";
// told to the temporary copy that does the removing
#[cfg(windows)]
const STEPPED_ASIDE: &str = "--from-temp";

// the size the screens are designed at, everything inside is placed in these units
const WIDTH: f32 = 1728.0;
const HEIGHT: f32 = 1015.0;

// the window itself, the same shape but small enough for a laptop
const WINDOW_WIDTH: f32 = 1120.0;
const WINDOW_HEIGHT: f32 = 658.0;

// on a computer that's new to mochy, and always for the setup file, which is the app itself under another name
pub(crate) fn is_wanted() -> bool {
    mochy_core::profiles::first_run() || (cfg!(windows) && is_setup_file())
}

fn is_setup_file() -> bool {
    let name = std::env::current_exe().ok().and_then(|exe| Some(exe.file_stem()?.to_string_lossy().to_lowercase()));
    name.is_some_and(|name| name.contains("setup"))
}

// where this start of setup begins, read from what it was started with
pub(crate) fn start_from(args: &[String]) -> Start {
    if args.iter().any(|s| s == "--onboarding") {
        return Start::Onboarding;
    }
    let at = args.iter().find_map(|a| a.strip_prefix(INSTALLED_FLAG)).and_then(|at| at.split_once(','));
    match at.and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
        Some(at) => Start::Installed { at },
        None => Start::Opening,
    }
}

pub(crate) fn run(gpu_prefs: GpuPrefs, instance: Option<instance::Guard>, start: Start) {
    diag::init();
    if let Err(message) = window::run(gpu_prefs, instance, start) {
        diag::fatal(&message);
    }
}

// settings starts the installed program with this, which hands over to a copy that can delete it
#[cfg(windows)]
pub(crate) fn uninstall(args: &[String], gpu_prefs: GpuPrefs) {
    if !args.iter().any(|a| a == STEPPED_ASIDE) {
        if let Err(e) = remove::step_aside() {
            diag::fatal(&format!("Mochy couldn't start removing itself ({e})."));
        }
        return;
    }
    match instance::acquire(&mochy_core::profiles::home_dir(), true) {
        instance::Outcome::Primary(guard) => run(gpu_prefs, Some(guard), Start::Removal),
        instance::Outcome::Secondary => {
            let line = crate::i18n::tr_str("Mochy is still open. Close it, also in the tray, and try again.");
            rfd::MessageDialog::new().set_title("Mochy").set_description(line).show();
        }
    }
    remove::clean_up_after();
}

// keeps the version windows settings shows right after an update
#[cfg(windows)]
pub(crate) fn refresh_version() {
    windows::refresh_version();
}

// draws one moment of setup to a file or times it, without a window or the library
pub(crate) fn run_headless(args: &[String], gpu_prefs: &GpuPrefs) -> Result<(), String> {
    headless::run(args, gpu_prefs)
}

// a page fills the whole design, and what's on it is placed by its top left corner
fn page<'a>() -> El<'a> {
    div().size(WIDTH, HEIGHT)
}

fn at<'a>(x: f32, y: f32, el: El<'a>) -> El<'a> {
    el.absolute(Some(y), None, None, Some(x))
}

// words standing on a spot near the bottom, growing upwards so a longer language still fits
fn low<'a>(x: f32, bottom: f32, width: f32) -> El<'a> {
    col().absolute(None, None, Some(bottom), Some(x)).w(width)
}

// the few big words on a page, set tighter than usual since they're this large
fn title() -> TextStyle {
    bold(98.0, Color::WHITE).tracking(-0.05).line_height(1.19)
}

fn unit_for(width: u32, height: u32) -> f32 {
    (width as f32 / WIDTH).min(height as f32 / HEIGHT).max(0.01)
}

fn begin_scene(scene: &mut Scene, width: u32, height: u32) {
    let unit = unit_for(width, height);
    scene.begin(width as f32 / unit, height as f32 / unit, unit);
}

// a tiling desktop can force another shape, so the design is centred across and sits on the bottom edge where the girl comes from
fn corner(scene: &Scene) -> (f32, f32) {
    (((scene.width() - WIDTH) * 0.5).max(0.0), (scene.height() - HEIGHT).max(0.0))
}
