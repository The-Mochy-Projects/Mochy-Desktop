// Only remove the running installation. Profiles, local music and downloads are independent.
#[cfg(windows)]
pub(crate) fn remove_installed() -> Result<(), String> {
    if !super::windows::is_installed_copy() {
        return Err("This is a portable copy. Close Mochy and remove the downloaded executable.".into());
    }
    super::remove::step_aside().map_err(|e| format!("Could not open the uninstaller ({e})."))
}

#[cfg(any(target_os = "macos", test))]
fn mac_bundle(exe: &std::path::Path) -> Option<&std::path::Path> {
    let bundle = exe.ancestors().nth(3)?;
    (bundle.extension()? == "app" && exe == bundle.join("Contents/MacOS/Mochy")).then_some(bundle)
}

#[cfg(target_os = "macos")]
pub(crate) fn remove_installed() -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = mac_bundle(&exe).and_then(|p| p.to_str()).ok_or("Open the installed Mochy.app to uninstall it. This copy is outside an app bundle.")?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(bundle));
    NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None).map_err(|e| format!("Could not move Mochy to the Trash ({e})."))
}

#[cfg(target_os = "linux")]
pub(crate) fn remove_installed() -> Result<(), String> {
    use std::{path::Path, process::Command};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if exe == Path::new("/usr/bin/mochy") {
        // Check ownership and use dependency-checked removal, without a shell or an autoremove.
        let options: &[(&str, &[&str], &str, &[&str])] = &[
            ("/usr/bin/dpkg-query", &["-S", "/usr/bin/mochy"], "/usr/bin/dpkg", &["--remove", "mochy"]),
            ("/usr/bin/rpm", &["-qf", "--qf", "%{NAME}", "/usr/bin/mochy"], "/usr/bin/rpm", &["-e", "mochy"]),
            ("/usr/bin/pacman", &["-Qqo", "/usr/bin/mochy"], "/usr/bin/pacman", &["-R", "--noconfirm", "mochy"]),
        ];
        let (_, _, tool, args) = options
            .iter()
            .find(|(query, args, _, _)| {
                Command::new(query)
                    .args(*args)
                    .output()
                    .is_ok_and(|o| o.status.success() && matches!(String::from_utf8_lossy(&o.stdout).trim(), "mochy" | "mochy: /usr/bin/mochy"))
            })
            .ok_or("Use your distribution's package manager to remove Mochy.")?;
        if !Command::new("/usr/bin/pkexec").arg(tool).args(*args).status().is_ok_and(|s| s.success()) {
            return Err("Removal was cancelled or failed. You can also remove Mochy with your package manager.".into());
        }
    } else if let Some(home) = home.filter(|h| exe == h.join(".local/bin/mochy")) {
        let mut files = vec![exe.clone()];
        let launcher = home.join(".local/share/applications/mochy.desktop");
        if std::fs::read_to_string(&launcher).is_ok_and(|s| s.lines().any(|line| line == format!("Exec={}", exe.display()))) {
            files.push(launcher);
            let icon = home.join(".local/share/icons/hicolor/512x512/apps/mochy.png");
            if icon.is_file() {
                files.push(icon);
            }
        }
        if !Command::new("gio").arg("trash").args(files).status().is_ok_and(|s| s.success()) {
            return Err("Could not move the local Mochy installation to the Trash.".into());
        }
    } else if exe.file_name().is_some_and(|n| n == "mochy") && exe.parent().is_some_and(|p| p.join("mochy.desktop").is_file() && p.join("mochy.png").is_file())
    {
        if !Command::new("gio").arg("trash").arg(&exe).status().is_ok_and(|s| s.success()) {
            return Err("Could not move the portable executable to the Trash.".into());
        }
    } else {
        return Err("This copy is not a recognized Mochy installation. Remove it through the tool that installed it.".into());
    }
    crate::gnome_panel::disable_after_removal();
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn remove_installed() -> Result<(), String> {
    Err("Use your system's application manager to remove Mochy.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_target_the_running_mochy_bundle() {
        assert_eq!(mac_bundle(Path::new("/Applications/Mochy.app/Contents/MacOS/Mochy")), Some(Path::new("/Applications/Mochy.app")));
        assert_eq!(mac_bundle(Path::new("/src/native/target/debug/mochy-native")), None);
        assert_eq!(mac_bundle(Path::new("/Applications/Other.app/Contents/MacOS/Other")), None);
        assert_eq!(mac_bundle(Path::new("/Users/test/Mochy.app/Mochy")), None);
    }

    #[test]
    fn replay_skips_the_installer() {
        assert_eq!(super::super::start_from(&["--setup".into(), "--onboarding".into()]), super::super::Start::Onboarding);
    }
}
