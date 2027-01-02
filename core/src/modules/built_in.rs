// the modules that come with the app, the same folders anyone could make, only packed into the program instead of picked from a file

use super::{sources, Module};
use serde_json::Value;

pub const DEFAULT_LOOK: &str = "look.mochy";
pub const YOUTUBE_MUSIC: &str = "source.youtube-music";

struct BuiltIn {
    id: &'static str,
    enabled: bool,
    files: &'static [(&'static str, &'static str)],
}

macro_rules! files {
    ($folder:literal: $($name:literal),+) => {
        &[$(($name, include_str!(concat!("../../../modules/", $folder, "/", $name)))),+]
    };
}

const BUILT_IN: &[BuiltIn] = &[
    BuiltIn { id: DEFAULT_LOOK, enabled: true, files: files!("looks/mochy": "manifest.json", "look.css") },
    BuiltIn { id: "look.classic", enabled: false, files: files!("looks/classic": "manifest.json", "look.css") },
    BuiltIn { id: "source.jiosaavn", enabled: false, files: files!("sources/jiosaavn": "manifest.json") },
    BuiltIn { id: "monochrome", enabled: false, files: files!("sources/monochrome-native": "manifest.json", "icon.svg") },
    BuiltIn { id: "source.navidrome", enabled: false, files: files!("sources/navidrome": "manifest.json", "icon.svg") },
    BuiltIn { id: YOUTUBE_MUSIC, enabled: true, files: files!("sources/youtube-music": "manifest.json", "icon.svg") },
];

pub fn is_built_in(id: &str) -> bool {
    BUILT_IN.iter().any(|built_in| built_in.id == id)
}

// one of a built in module's files, as text
pub fn file(id: &str, name: &str) -> Option<&'static str> {
    BUILT_IN.iter().find(|built_in| built_in.id == id)?.files.iter().find(|(has, _)| *has == name).map(|(_, text)| *text)
}

// all of them, for a copy someone can change
pub(super) fn files(id: &str) -> &'static [(&'static str, &'static str)] {
    BUILT_IN.iter().find(|built_in| built_in.id == id).map_or(&[], |built_in| built_in.files)
}

// puts the app's own modules in with the saved ones, keeping where they sit, whether they're on and what was picked in them
pub(super) fn refresh(modules: &mut Vec<Module>) {
    // one that an update took out of the app has nothing behind it anymore
    modules.retain(|module| !(module.id.starts_with("look.") || module.id.starts_with("source.")) || is_built_in(&module.id));
    for built_in in BUILT_IN {
        let fresh = built_in.module();
        match modules.iter_mut().find(|module| module.id == built_in.id) {
            Some(kept) => *kept = Module { enabled: kept.enabled, values: std::mem::take(&mut kept.values), added_at: kept.added_at, ..fresh },
            None => {
                // a look you already had on stays on when the app gets a new one of its own
                let taken = fresh.is_look() && modules.iter().any(|module| module.is_look() && module.enabled);
                modules.push(Module { enabled: fresh.enabled && !taken, ..fresh });
            }
        }
    }
}

impl BuiltIn {
    fn module(&self) -> Module {
        let manifest: Value = serde_json::from_str(self.files[0].1).expect("our own manifests are valid");
        let own = std::path::Path::new("");
        let mut module = super::parse_manifest(&manifest, "", Some(own), None).expect("our own manifests are complete");
        module.id = self.id.into();
        module.base = "Comes with Mochy".into();
        module.enabled = self.enabled;
        module.added_at = 0;
        module.icon = manifest["icon"].as_str().map(str::to_string);
        module
    }
}

impl Module {
    // a source that can't do anything until it's filled in, and why
    pub fn missing(&self) -> Option<&'static str> {
        sources::missing(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{settle, Shelf};

    #[test]
    fn every_built_in_module_opens_and_sits_on_its_shelf() {
        let mut modules = Vec::new();
        refresh(&mut modules);
        assert_eq!(modules.len(), BUILT_IN.len());
        for module in &modules {
            let shelf = if module.id.starts_with("look.") { Shelf::Looks } else { Shelf::Sources };
            assert_eq!(module.shelf(), shelf, "{}", module.id);
            assert_eq!(module.stylesheet().is_some(), module.is_look(), "{}", module.id);
        }
    }

    #[test]
    fn a_look_from_before_the_built_in_ones_stays_on() {
        let mut modules = Vec::new();
        refresh(&mut modules);
        let mut own = modules.iter().find(|module| module.id == DEFAULT_LOOK).unwrap().clone();
        own.id = "zip.mine".into();
        let mut modules = vec![own];
        refresh(&mut modules);
        settle(&mut modules);
        let on: Vec<_> = modules.iter().filter(|module| module.is_look() && module.enabled).map(|module| module.id.as_str()).collect();
        assert_eq!(on, ["zip.mine"]);
    }

    #[test]
    fn choices_stay_and_there_is_always_one_look() {
        let mut modules = Vec::new();
        refresh(&mut modules);
        settle(&mut modules);
        for module in modules.iter_mut() {
            module.enabled = module.id == "look.classic";
        }
        modules.iter_mut().find(|m| m.id == "source.jiosaavn").unwrap().values.insert("quality".into(), "96".into());
        refresh(&mut modules);
        settle(&mut modules);
        let on: Vec<&str> = modules.iter().filter(|m| m.enabled && m.is_look()).map(|m| m.id.as_str()).collect();
        assert_eq!(on, ["look.classic"]);
        assert_eq!(modules.iter().find(|m| m.id == "source.jiosaavn").unwrap().values["quality"], "96");
        modules.iter_mut().for_each(|module| module.enabled = false);
        settle(&mut modules);
        assert!(modules.iter().any(|m| m.enabled && m.id == DEFAULT_LOOK));
    }

    #[test]
    fn the_old_monochrome_bridge_becomes_the_native_source() {
        let mut modules = Vec::new();
        refresh(&mut modules);
        let mut old = modules.iter().find(|module| module.id == "source.jiosaavn").unwrap().clone();
        old.id = "monochrome".into();
        old.enabled = true;
        modules = vec![old];

        refresh(&mut modules);

        let native = modules.iter().find(|module| module.id == "monochrome").unwrap();
        assert!(native.enabled);
        assert_eq!(native.base, "Comes with Mochy");
        assert!(native.plays_songs());
    }
}
