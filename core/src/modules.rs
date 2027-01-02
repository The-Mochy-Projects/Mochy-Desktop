// web and zip-packaged modules (docs/notes/modules.md in the phone repo), services or local archives providing songs, lyrics, metadata or shaders

use crate::link::cloud::zip_entries;
use crate::lyrics::models::{Lyrics, LyricsProvider};
use crate::lyrics::parser::LyricsParser;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub mod built_in;
pub mod dash;
pub mod own_copy;
pub mod pack;
pub mod sources;

const ASK_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_DOWNLOAD: usize = 130 * 1024 * 1024;
const PUBLIC_CATALOG: &str = "https://raw.githubusercontent.com/realidkroo/Mochy-Music/main/modules/catalog.json";

#[derive(Clone, Debug, Deserialize)]
pub struct CatalogEntry {
    pub url: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: Option<String>,
}

pub async fn catalog(http: &reqwest::Client) -> Result<Vec<CatalogEntry>, String> {
    const LIMIT: usize = 256 * 1024;
    let no_connection = "Couldn't load the module catalog. Check your connection and try again.";
    let mut response = http.get(PUBLIC_CATALOG).timeout(ASK_TIMEOUT).send().await.map_err(|_| no_connection)?
        .error_for_status().map_err(|_| no_connection)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| no_connection)? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err("Couldn't read the module catalog.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    parse_catalog(&bytes)
}

fn parse_catalog(bytes: &[u8]) -> Result<Vec<CatalogEntry>, String> {
    let mut seen = std::collections::HashSet::new();
    let json: Value = serde_json::from_slice(bytes).map_err(|_| "Couldn't read the module catalog.")?;
    let entries = json["modules"].as_array().ok_or("Couldn't read the module catalog.")?;
    Ok(entries.iter().filter_map(|entry| {
        let mut item: CatalogEntry = serde_json::from_value(entry.clone()).ok()?;
        let url = reqwest::Url::parse(&item.url).ok()?;
        if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() || !seen.insert(url.clone()) {
            return None;
        }
        if item.name.trim().is_empty() {
            item.name = item.url.clone();
        }
        Some(item)
    }).collect())
}

// a setting a module asks people for, every value goes along as a query parameter on each call
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub key: String,
    pub label: String,
    // select, toggle, color, range, secret or text, and a range keeps its least, most and step in the options
    pub kind: String,
    pub default: String,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Module {
    // web. or zip. plus the manifest's id, so a module can never stand in for a built in one
    pub id: String,
    pub base: String,
    pub name: String,
    pub version: String,
    pub description: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    // what it does, search and stream for songs, lyrics, metadata, shader
    pub resources: Vec<String>,
    #[serde(default)]
    pub settings: Vec<Setting>,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    // optional per-resource endpoint overrides (for zip manifests with explicit URLs per resource)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub endpoints: BTreeMap<String, String>,
    // extracted directory on disk for zip-packaged modules
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    // bundled .agsl shader path inside dir, when the zip supplies one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Value>,
    pub enabled: bool,
    pub added_at: i64,
    // where a new copy of it can be looked for, the link it was added from
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

// the two shelves a module can sit on
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    Sources,
    Looks,
}

impl Module {
    pub fn shelf(&self) -> Shelf {
        if self.is_look() || (self.has_shader() && !self.plays_songs() && !self.has_lyrics()) { Shelf::Looks } else { Shelf::Sources }
    }

    pub fn is_look(&self) -> bool {
        self.theme.is_some()
    }

    pub fn is_built_in(&self) -> bool {
        built_in::is_built_in(&self.id)
    }

    // the name of the stylesheet a look brings, none for the phone's kind of look
    pub fn stylesheet_name(&self) -> Option<&str> {
        self.theme.as_ref()?.pointer("/look/style")?.as_str()
    }

    // the stylesheet itself, whether it came with the app or sits in a folder
    pub fn stylesheet(&self) -> Option<String> {
        let path = self.stylesheet_name()?;
        if self.is_built_in() {
            return built_in::file(&self.id, path).map(str::to_string);
        }
        std::fs::read_to_string(self.theme_asset(path)?).ok()
    }

    // the day it was added, none for one that came with the app
    pub fn added_on(&self) -> Option<String> {
        let day = chrono::DateTime::from_timestamp_millis(self.added_at).filter(|_| self.added_at > 0)?;
        Some(day.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
    }

    // a setting as it stands, the module's own default when nobody picked anything
    pub fn value(&self, setting: &Setting) -> String {
        self.values.get(&setting.key).cloned().unwrap_or_else(|| setting.default.clone())
    }

    pub fn plays_songs(&self) -> bool {
        sources::is_native(&self.id) || (self.has_http_endpoint("search") || self.has_http_endpoint("stream"))
            && self.resources.iter().any(|r| r == "search" || r == "stream")
    }

    pub fn has_lyrics(&self) -> bool {
        self.has_http_endpoint("lyrics") && self.resources.iter().any(|r| r == "lyrics")
    }

    pub fn has_shader(&self) -> bool {
        self.shader.is_some()
    }

    pub fn theme_asset(&self, relative: &str) -> Option<PathBuf> {
        let root = Path::new(self.dir.as_deref()?).canonicalize().ok()?;
        let path = safe_join(&root, relative)?.canonicalize().ok()?;
        (path.starts_with(root) && path.is_file()).then_some(path)
    }

    pub fn theme_shaders(&self) -> std::collections::BTreeSet<&str> {
        fn collect<'a>(value: &'a Value, shaders: &mut std::collections::BTreeSet<&'a str>) {
            match value {
                Value::Object(fields) => {
                    if let Some(path) = fields.get("shader").and_then(Value::as_str) {
                        shaders.insert(path);
                    }
                    for child in fields.values() {
                        collect(child, shaders);
                    }
                }
                Value::Array(children) => {
                    for child in children {
                        collect(child, shaders);
                    }
                }
                _ => {}
            }
        }
        let mut shaders = std::collections::BTreeSet::new();
        if let Some(theme) = &self.theme {
            collect(theme, &mut shaders);
        }
        shaders
    }

    fn has_http_endpoint(&self, resource: &str) -> bool {
        self.endpoints.get(resource).is_some_and(|u| is_http(u)) || is_http(&self.base)
    }

    // every setting's value (or its default), sent with each call
    fn params(&self) -> Vec<(String, String)> {
        self.settings.iter().map(|s| (s.key.clone(), self.values.get(&s.key).cloned().unwrap_or_else(|| s.default.clone()))).collect()
    }

    fn url(&self, resource: &str, path: &str) -> Option<String> {
        if let Some(ep) = self.endpoints.get(resource).filter(|u| is_http(u)) {
            if path == resource || path.is_empty() {
                return Some(ep.trim_end_matches('/').to_string());
            }
            let suffix = path.strip_prefix(&format!("{resource}/")).unwrap_or(path).trim_start_matches('/');
            return Some(format!("{}/{suffix}", ep.trim_end_matches('/')));
        }
        if is_http(&self.base) {
            return Some(format!("{}/{}", self.base.trim_end_matches('/'), path.trim_start_matches('/')));
        }
        None
    }
}

fn is_http(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

// the song mochy wants, as a module is asked about it
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_secs: Option<i64>,
}

// a stream a module found, ready to download and play
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub url: String,
    pub module: String,
    pub format: String,
    pub headers: HashMap<String, String>,
    pub sample_rate: Option<i64>,
    pub seconds: Option<i64>,
    // a song that comes in pieces, with the first one already here
    pub pieces: Option<dash::Pieces>,
    pub start: Vec<u8>,
}

fn store_path(dir: &Path) -> PathBuf {
    dir.join("modules.json")
}

fn modules_dir(dir: &Path) -> PathBuf {
    dir.join("modules")
}

pub fn load(dir: &Path) -> Vec<Module> {
    let mut modules = std::fs::read_to_string(store_path(dir)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    built_in::refresh(&mut modules);
    settle(&mut modules);
    modules
}

// there's always exactly one look on, and the app's own one steps in when no other is
pub fn settle(modules: &mut [Module]) {
    let mut found = false;
    for module in modules.iter_mut().rev().filter(|module| module.is_look()) {
        module.enabled &= !found;
        found |= module.enabled;
    }
    if !found {
        if let Some(own) = modules.iter_mut().find(|module| module.id == built_in::DEFAULT_LOOK) {
            own.enabled = true;
        }
    }
    // home, search and the library all come from here, so there'd be nothing left without it
    if let Some(youtube) = modules.iter_mut().find(|module| module.id == built_in::YOUTUBE_MUSIC) {
        youtube.enabled = true;
    }
}

// the sources that are ready to be asked for a song, the ones above youtube music first and then the ones below it, and one picked by hand goes in front of them all
pub fn around_youtube(modules: &[Module], picked: Option<&str>) -> (Vec<Module>, Vec<Module>) {
    let youtube = modules.iter().position(|module| module.id == built_in::YOUTUBE_MUSIC).unwrap_or(modules.len());
    let ready = |some: &[Module]| -> Vec<Module> { some.iter().filter(|module| module.enabled && module.plays_songs() && module.missing().is_none()).cloned().collect() };
    let (mut above, mut below) = (ready(&modules[..youtube]), ready(&modules[youtube..]));
    if picked == Some(built_in::YOUTUBE_MUSIC) {
        above.append(&mut below);
        return (Vec::new(), above);
    }
    if let Some(at) = below.iter().position(|module| Some(module.id.as_str()) == picked) {
        above.insert(0, below.remove(at));
    } else if let Some(at) = above.iter().position(|module| Some(module.id.as_str()) == picked) {
        above[..=at].rotate_right(1);
    }
    (above, below)
}

pub fn save(dir: &Path, modules: &[Module]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(modules).map_err(|_| "Couldn't save the modules.".to_string())?;
    // a source's password can be in there, so nobody else on this computer gets to read it
    crate::storage::private_write(&store_path(dir), json.as_bytes()).map_err(|_| "Couldn't save the modules.".to_string())
}

// puts a module on its shelf, where the copy it replaces was or else in front of youtube music, which has what the others don't
pub fn replace(dir: &Path, modules: &mut Vec<Module>, mut replacement: Module) -> Result<(), String> {
    let mut next = modules.clone();
    let before = next.iter().position(|module| module.id == replacement.id);
    if let Some(at) = before {
        let mut previous = next.remove(at);
        previous.values.retain(|key, _| replacement.settings.iter().any(|setting| setting.key == *key));
        replacement.values.append(&mut previous.values);
    }
    if replacement.enabled && replacement.theme.is_some() {
        for module in next.iter_mut().filter(|module| module.theme.is_some()) {
            module.enabled = false;
        }
    }
    let youtube = next.iter().position(|module| module.id == built_in::YOUTUBE_MUSIC).filter(|_| replacement.shelf() == Shelf::Sources);
    let at = before.or(youtube).unwrap_or(next.len());
    next.insert(at, replacement);
    settle(&mut next);
    let replacement = &next[at];
    if let Err(error) = save(dir, &next) {
        if !modules.iter().any(|module| module.dir == replacement.dir) {
            remove_files(replacement);
        }
        return Err(error);
    }
    for previous in modules.iter().filter(|module| module.id == replacement.id && module.dir != replacement.dir) {
        remove_files(previous);
    }
    *modules = next;
    Ok(())
}

// cleans up extracted zip files when a module is removed or replaced
pub fn remove_files(module: &Module) {
    if let Some(dir) = &module.dir {
        let _ = std::fs::remove_dir_all(dir);
    }
}

// a pasted link (manifest URL, service base, .zip or .mochypck URL) or a local file path, read into modules ready to add
pub async fn fetch(http: &reqwest::Client, data_dir: &Path, link: &str) -> Result<Vec<Module>, String> {
    let mut found = fetch_from(http, data_dir, link).await?;
    let from = Some(link.trim().to_string()).filter(|link| is_http(link));
    found.iter_mut().for_each(|module| module.source = from.clone());
    Ok(found)
}

async fn fetch_from(http: &reqwest::Client, data_dir: &Path, link: &str) -> Result<Vec<Module>, String> {
    let trimmed = link.trim();
    if trimmed.is_empty() {
        return Err("Paste a module link or pick a file.".into());
    }
    let as_path = Path::new(trimmed);
    if !is_http(trimmed) && as_path.is_file() {
        return install_file(data_dir, as_path);
    }
    let link = trimmed.trim_end_matches('/');
    if !is_http(link) {
        return Err("That isn't a link. Paste one that starts with https:// or pick a file.".into());
    }
    let path = link.split('?').next().unwrap_or(link).to_ascii_lowercase();
    if [".zip", ".mochy", ".mochypck"].iter().any(|ending| path.ends_with(ending)) {
        let bytes = download(http, link).await?;
        return install_bytes(data_dir, &bytes, Some(link));
    }
    let (manifest_url, base) = match link.strip_suffix("/manifest.json") {
        Some(base) => (link.to_string(), base.to_string()),
        None => (format!("{link}/manifest.json"), link.to_string()),
    };
    let response = http.get(&manifest_url).timeout(ASK_TIMEOUT).send().await.map_err(|_| "Couldn't reach that module. Check the link and your connection.".to_string())?;
    if !response.status().is_success() {
        return Err("That link doesn't have a module behind it.".into());
    }
    let bytes = response.bytes().await.map_err(|_| "Couldn't read that module.".to_string())?;
    if is_archive(&bytes) {
        return install_bytes(data_dir, &bytes, Some(link));
    }
    let m: Value = serde_json::from_slice(&bytes).map_err(|_| "That link doesn't have a module manifest.".to_string())?;
    parse_manifest(&m, &base, None, None).map(|module| vec![module])
}

async fn download(http: &reqwest::Client, link: &str) -> Result<Vec<u8>, String> {
    let gone = "Couldn't download that module. Check the link and your connection.";
    let mut response = http.get(link).timeout(Duration::from_secs(60)).send().await.map_err(|_| gone)?.error_for_status().map_err(|_| gone)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| gone)? {
        if bytes.len() + chunk.len() > MAX_DOWNLOAD {
            return Err("That module is too big to add.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || pack::is_pack(bytes)
}

// a zip is one module, and a pack can bring several
fn install_bytes(data_dir: &Path, bytes: &[u8], source_label: Option<&str>) -> Result<Vec<Module>, String> {
    if pack::is_pack(bytes) {
        return install_pack(data_dir, bytes);
    }
    install_zip(data_dir, bytes, source_label).map(|module| vec![module])
}

// every module in a pack that a computer can run, the android code in it stays where it is
fn install_pack(data_dir: &Path, bytes: &[u8]) -> Result<Vec<Module>, String> {
    let checked = pack::verify(bytes)?;
    let zips = checked.index.modules.iter().filter_map(|module| checked.files.get(module.zip_path.as_deref()?));
    let mut added = Vec::new();
    for zip in zips {
        match install_zip(data_dir, zip, Some(&checked.index.name)) {
            Ok(module) => added.push(module),
            Err(error) => {
                added.iter().for_each(remove_files);
                return Err(error);
            }
        }
    }
    if added.is_empty() {
        return Err(format!("{} only has parts made for phones, so it can't run on a computer.", checked.index.name));
    }
    Ok(added)
}

// installs from a local .zip, .mochy or .mochypck file, or a standalone manifest.json
pub fn install_file(data_dir: &Path, path: &Path) -> Result<Vec<Module>, String> {
    let bytes = std::fs::read(path).map_err(|_| "Couldn't read that file.".to_string())?;
    let label = path.file_name().and_then(|n| n.to_str());
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if is_archive(&bytes) || ext == "zip" || ext == "mochy" {
        return install_bytes(data_dir, &bytes, label);
    }
    let m: Value = serde_json::from_slice(&bytes).map_err(|_| "That file isn't a valid module archive or manifest.json.".to_string())?;
    let base = manifest_base(&m).unwrap_or_default();
    parse_manifest(&m, &base, None, label).map(|module| vec![module])
}

// Each candidate gets its own directory until the registry commits the replacement.
pub fn install_zip(data_dir: &Path, zip_bytes: &[u8], source_label: Option<&str>) -> Result<Module, String> {
    let raw_entries = zip_entries(zip_bytes).ok_or("That file isn't a valid .zip archive (or it's too large).")?;
    // filter macOS resource forks, normalize slashes, and drop any unsafe zip-slip paths up front
    let mut entries: Vec<(String, Vec<u8>)> = raw_entries
        .into_iter()
        .map(|(name, data)| (name.replace('\\', "/"), data))
        .filter(|(name, _)| {
            !name.starts_with("__MACOSX/")
                && !name.ends_with("/.DS_Store")
                && name != ".DS_Store"
                && safe_join(Path::new("."), name).is_some()
        })
        .collect();
    if entries.is_empty() {
        return Err("That .zip archive is empty.".into());
    }
    // strip a single shared top-level folder (e.g. my-module/manifest.json -> manifest.json)
    if let Some(prefix) = common_root_prefix(&entries) {
        for (name, _) in &mut entries {
            if let Some(rest) = name.strip_prefix(&prefix) {
                *name = rest.to_string();
            }
        }
        entries.retain(|(name, _)| !name.is_empty());
    }
    let manifest_bytes = entries
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("manifest.json"))
        .map(|(_, data)| data.as_slice())
        .ok_or("This .zip archive has no manifest.json.")?;
    let m: Value = serde_json::from_slice(manifest_bytes).map_err(|_| "The manifest.json inside this .zip isn't valid JSON.".to_string())?;
    let raw_id = m
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("This module's manifest.json has no id.")?;
    let safe_id = sanitize_id(raw_id);
    let dest = modules_dir(data_dir).join(format!("{}-{}", safe_id.chars().take(60).collect::<String>(), uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dest).map_err(|_| "Couldn't create the module folder.".to_string())?;

    let result = (|| {
        let mut extracted_files = Vec::new();
        for (rel, data) in &entries {
            let Some(target) = safe_join(&dest, rel) else { continue };
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|_| "Couldn't extract the module files.".to_string())?;
            }
            std::fs::write(&target, data).map_err(|_| "Couldn't extract the module files.".to_string())?;
            extracted_files.push((rel.clone(), target));
        }
        let bundled_shader = find_bundled_shader(&m, &dest, &extracted_files);
        let base = manifest_base(&m).unwrap_or_default();
        let mut module = parse_manifest(&m, &base, Some(&dest), source_label.or(Some("zip")))?;
        if module.theme.is_none() && bundled_shader.is_none() && base.is_empty() && module.endpoints.is_empty() {
            return Err("This zip module's manifest has no supported theme, base URL, endpoints, or shader.".into());
        }
        module.dir = Some(dest.to_string_lossy().into_owned());
        if let Some(shader) = bundled_shader {
            module.shader = Some(shader.to_string_lossy().into_owned());
            if !module.resources.iter().any(|r| r == "shader") {
                module.resources.push("shader".into());
            }
        }
        Ok(module)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dest);
    }
    result
}

fn common_root_prefix(entries: &[(String, Vec<u8>)]) -> Option<String> {
    let first = entries.first()?.0.split_once('/')?.0;
    if first.is_empty() {
        return None;
    }
    let prefix = format!("{first}/");
    entries.iter().all(|(n, _)| n.starts_with(&prefix)).then_some(prefix)
}

fn sanitize_id(id: &str) -> String {
    let clean: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "module".into()
    } else {
        clean
    }
}

fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = base.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part.ends_with(['.', ' ']) || part.contains([':', '\\', '\0']) {
            return None;
        }
        out.push(part);
    }
    (out != base).then_some(out)
}

fn find_bundled_shader(m: &Value, dest: &Path, extracted: &[(String, PathBuf)]) -> Option<PathBuf> {
    let explicit = m
        .get("shader")
        .and_then(Value::as_str)
        .or_else(|| m.pointer("/look/shader").and_then(Value::as_str))
        .or_else(|| m.pointer("/background/shader").and_then(Value::as_str));
    if let Some(rel) = explicit {
        if let Some(p) = safe_join(dest, rel.trim_start_matches('/')) {
            if p.is_file() {
                return Some(p);
            }
        }
    }
    extracted
        .iter()
        .find(|(rel, _)| rel.to_ascii_lowercase().ends_with(".agsl"))
        .map(|(_, path)| path.clone())
}

fn manifest_base(m: &Value) -> Option<String> {
    for key in ["base", "baseUrl", "url", "api", "apiUrl", "endpoint", "server"] {
        if let Some(s) = m.get(key).and_then(Value::as_str).map(str::trim).filter(|s| is_http(s)) {
            return Some(s.trim_end_matches('/').to_string());
        }
    }
    None
}

fn parse_manifest(m: &Value, base: &str, extracted_dir: Option<&Path>, source_label: Option<&str>) -> Result<Module, String> {
    let text = |k: &str| m.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut endpoints = BTreeMap::new();
    if let Some(obj) = m.get("endpoints").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(u) = v.as_str().map(str::trim).filter(|u| is_http(u)) {
                endpoints.insert(k.to_lowercase(), u.to_string());
            }
        }
    }
    let mut resources: Vec<String> = Vec::new();
    for r in m.get("resources").and_then(Value::as_array).into_iter().flatten() {
        if let Some(s) = r.as_str() {
            resources.push(s.to_lowercase());
        } else if let Some(name) = r.get("name").and_then(Value::as_str) {
            let lower = name.to_lowercase();
            if let Some(u) = r.get("url").or_else(|| r.get("endpoint")).and_then(Value::as_str).map(str::trim).filter(|u| is_http(u)) {
                endpoints.insert(lower.clone(), u.to_string());
            }
            resources.push(lower);
        }
    }
    let has_look = m.get("look").is_some_and(|l| l.as_object().is_some_and(|o| !o.is_empty()))
        || m.get("player").is_some()
        || m.get("players").is_some()
        || m.get("shader").is_some();
    let theme_sections = ["look", "appBackground", "glass", "bar", "mini", "player", "players", "pages", "font", "actions", "sheet"];
    let theme = extracted_dir.filter(|_| theme_sections.iter().any(|key| {
        m.get(key).is_some_and(|v| v.as_object().is_some_and(|v| !v.is_empty())
            || v.as_array().is_some_and(|v| !v.is_empty()))
    })).map(|_| Value::Object(theme_sections.into_iter()
        .filter_map(|key| Some((key.to_owned(), m.get(key)?.clone()))).collect()));
    // a website's own install manifest has a name too, but nothing a music app can use
    let pwa = ["start_url", "display", "short_name", "icons"].iter().any(|k| m.get(*k).is_some());
    if pwa && resources.is_empty() && !has_look {
        return Err("That's a website, not a Mochy module.".into());
    }
    if resources.is_empty() && has_look && extracted_dir.is_none() {
        return Err("Import appearance modules as a .zip with their assets.".into());
    }
    let raw_id = text("id").ok_or("This module's manifest has no id.")?;
    let name = text("name").unwrap_or_else(|| raw_id.clone());
    // a manifest that lists nothing is taken as a song source when it has an HTTP base, like the phone does
    if resources.is_empty() && (is_http(base) || !endpoints.is_empty()) && theme.is_none() {
        resources = vec!["search".into(), "stream".into()];
    }
    if !is_http(base) && endpoints.is_empty() && theme.is_none() && extracted_dir.is_none() {
        return Err("This module's manifest has no base URL or endpoints.".into());
    }
    let settings = m
        .get("settings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let key = s.get("key")?.as_str()?.to_string();
            let options: Vec<String> = s
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str().map(str::to_string).or_else(|| o.get("value").and_then(|v| v.as_str().map(str::to_string).or_else(|| Some(v.to_string())))))
                .collect();
            let range = ["min", "max", "step"].iter().filter_map(|key| s.get(*key).and_then(Value::as_f64)).map(|v| v.to_string());
            let options = if options.is_empty() { range.collect() } else { options };
            let default = s.get("default").map(|d| d.as_str().map(str::to_string).unwrap_or_else(|| d.to_string())).or_else(|| options.first().cloned()).unwrap_or_default();
            let kind = match s.get("type").and_then(Value::as_str).map(str::to_lowercase).as_deref() {
                Some("select" | "list" | "choice") => "select",
                Some("toggle" | "switch" | "bool" | "boolean") => "toggle",
                Some("color" | "colour") => "color",
                Some("secret" | "password") => "secret",
                Some("range" | "slider" | "number") => "range",
                Some(_) => "text",
                None if !options.is_empty() => "select",
                None if default == "true" || default == "false" => "toggle",
                None => "text",
            };
            let label = s.get("label").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| key.clone());
            Some(Setting { key, label, kind: kind.into(), default, options })
        })
        .collect();
    let icon = text("icon").and_then(|i| {
        if is_http(&i) {
            Some(i)
        } else if let Some(dir) = extracted_dir {
            safe_join(dir, i.trim_start_matches('/')).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
        } else if is_http(base) {
            Some(format!("{}/{}", base.trim_end_matches('/'), i.trim_start_matches('/')))
        } else {
            None
        }
    });
    let prefix = if extracted_dir.is_some() { "zip" } else { "web" };
    let display_base = if !base.is_empty() {
        base.to_string()
    } else if let Some(label) = source_label {
        label.to_string()
    } else {
        "local archive".into()
    };
    Ok(Module {
        id: format!("{prefix}.{raw_id}"),
        base: display_base,
        name,
        version: text("version").unwrap_or_else(|| "1.0".into()),
        description: text("description").unwrap_or_default(),
        author: text("author"),
        icon,
        resources,
        settings,
        values: BTreeMap::new(),
        endpoints,
        dir: None,
        shader: None,
        theme,
        enabled: true,
        added_at: chrono::Utc::now().timestamp_millis(),
        source: None,
    })
}

// asks a lyrics module about a song, timed lyrics come as lrc and plain ones as text
pub async fn lyrics(http: &reqwest::Client, module: &Module, track: &Track) -> Option<Lyrics> {
    let url = module.url("lyrics", "lyrics")?;
    let mut query = vec![("title".to_string(), track.title.clone()), ("artist".to_string(), track.artist.clone())];
    if let Some(a) = &track.album {
        query.push(("album".into(), a.clone()));
    }
    if let Some(d) = track.duration_secs {
        query.push(("duration".into(), d.to_string()));
    }
    query.extend(module.params());
    let response = http.get(url).query(&query).timeout(ASK_TIMEOUT).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.text().await.ok()?;
    let (synced, plain) = match serde_json::from_str::<Value>(&body) {
        Ok(v) => {
            let pick = |keys: &[&str]| keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string));
            (pick(&["syncedLyrics", "lrc"]), pick(&["plainLyrics", "lyrics"]))
        }
        Err(_) => (None, Some(body)),
    };
    let mut found = match (synced, plain) {
        (Some(lrc), _) => LyricsParser::parse(&lrc, LyricsProvider::Module),
        (None, Some(text)) => LyricsParser::parse(&text, LyricsProvider::Module).or_else(|| LyricsParser::plain(&text, LyricsProvider::Module)),
        _ => None,
    }?;
    if found.lines.is_empty() {
        return None;
    }
    found.provider_name = module.name.clone();
    Some(found)
}

// asks a source for the same recording, or says why it can't play it
pub async fn find_stream(http: &reqwest::Client, module: &Module, track: &Track) -> Result<Found, String> {
    sources::find(http, module, track).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_source_picked_by_hand_is_asked_first() {
        let mut own = Vec::new();
        super::built_in::refresh(&mut own);
        let youtube = own.pop().unwrap();
        let source = |id: &str| super::Module { id: id.into(), base: "https://example.org".into(), resources: vec!["search".into(), "stream".into()], enabled: true, ..youtube.clone() };
        let list = [source("web.a"), source("web.b"), youtube.clone(), source("web.c")];
        let order = |picked: Option<&str>| {
            let (above, below) = super::around_youtube(&list, picked);
            [above, below].map(|some| some.iter().map(|module| module.id.trim_start_matches("web.").to_string()).collect::<String>())
        };
        assert_eq!(order(None), ["ab", "c"]);
        assert_eq!(order(Some("web.b")), ["ba", "c"]);
        assert_eq!(order(Some("web.c")), ["cab", ""]);
        assert_eq!(order(Some(super::built_in::YOUTUBE_MUSIC)), ["", "abc"]);
    }

    #[test]
    fn public_catalog_keeps_valid_modules_and_accepts_an_empty_catalog() {
        let entries = super::parse_catalog(br#"{"modules":[
            {"name":"Example","url":"https://example.org/manifest.json","author":"Maintainer"},
            {"url":"https://example.org/manifest.json"},
            {"url":"https://example.org/extra.zip"},
            {"url":"http://example.org/insecure.zip"},
            {"url":"file:///tmp/module.zip"},
            {"url":"https://name@example.org/private.zip"},
            null
        ]}"#).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "Example");
        assert_eq!(entries[1].name, "https://example.org/extra.zip");
        assert!(super::parse_catalog(br#"{"modules":[]}"#).unwrap().is_empty());
        assert!(super::parse_catalog(br#"{"error":"unavailable"}"#).is_err());
    }

    use super::*;

    fn make_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let offset = zip.len() as u32;
            let nb = name.as_bytes();
            zip.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            zip.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes());
            zip.extend_from_slice(nb);
            zip.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(nb);
        }
        let cd_offset = zip.len() as u32;
        let cd_size = central.len() as u32;
        zip.extend_from_slice(&central);
        zip.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        zip.extend_from_slice(&[0, 0, 0, 0]);
        zip.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        zip.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip
    }

    #[test]
    fn manifests_turn_into_modules() {
        let m = serde_json::json!({ "id": "my-flac", "name": "My FLAC", "version": "1.2", "resources": ["search", "stream", "lyrics"], "settings": [{ "key": "quality", "options": ["LOSSLESS", "HIGH"] }] });
        let module = parse_manifest(&m, "https://example.com/api", None, None).unwrap();
        assert_eq!(module.id, "web.my-flac");
        assert!(module.plays_songs() && module.has_lyrics());
        assert_eq!(module.settings[0].kind, "select");
        assert_eq!(module.settings[0].default, "LOSSLESS");
    }

    #[test]
    fn websites_and_looks_are_turned_away() {
        let site = serde_json::json!({ "name": "Some site", "start_url": "/", "display": "standalone" });
        assert!(parse_manifest(&site, "https://x.y", None, None).is_err());
        let look = serde_json::json!({ "id": "pink", "name": "Pink", "look": { "accentColor": "#ff00aa" } });
        assert!(parse_manifest(&look, "https://x.y", None, None).is_err());
    }

    #[test]
    fn installs_zip_module_with_nested_root_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("mochy-mod-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let manifest = serde_json::json!({
            "id": "demo-zip",
            "name": "Demo Zip",
            "version": "2.0",
            "base": "https://example.com/mod",
            "resources": ["search", "stream", "lyrics"],
            "icon": "icon.png"
        });
        let zip = make_stored_zip(&[
            ("demo-zip/manifest.json", manifest.to_string().as_bytes()),
            ("demo-zip/icon.png", b"png"),
            ("demo-zip/glow.agsl", b"half4 main(float2 p) { return half4(1.0); }"),
            ("../escape.txt", b"nope"),
        ]);
        let module = install_zip(&dir, &zip, Some("demo-zip.zip")).unwrap();
        assert_eq!(module.id, "zip.demo-zip");
        assert!(module.plays_songs() && module.has_lyrics() && module.has_shader());
        assert!(module.icon.as_deref().is_some_and(|p| Path::new(p).is_file()));
        assert!(!dir.join("escape.txt").exists());
        remove_files(&module);
        assert!(module.dir.as_deref().is_some_and(|p| !Path::new(p).exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replacing_a_module_keeps_the_old_files_until_the_registry_is_saved() {
        let root = std::env::temp_dir().join(format!("mochy-replace-{}", uuid::Uuid::new_v4()));
        let manifest = br#"{"id":"example","baseUrl":"https://example.com"}"#;
        let valid = make_stored_zip(&[("manifest.json", manifest)]);
        let invalid = make_stored_zip(&[("manifest.json", br#"{"id":"example"}"#)]);
        let mut modules = Vec::new();
        replace(&root, &mut modules, install_zip(&root, &valid, None).unwrap()).unwrap();
        let original = PathBuf::from(modules[0].dir.as_ref().unwrap());
        assert!(install_zip(&root, &invalid, None).is_err());
        assert!(original.join("manifest.json").is_file());

        let registry = store_path(&root);
        let previous = root.join("previous.json");
        std::fs::rename(&registry, &previous).unwrap();
        std::fs::create_dir(&registry).unwrap();
        let candidate = install_zip(&root, &valid, None).unwrap();
        let candidate_dir = PathBuf::from(candidate.dir.as_ref().unwrap());
        assert!(replace(&root, &mut modules, candidate).is_err());
        assert!(!candidate_dir.exists());
        assert!(original.is_dir());
        std::fs::remove_dir(&registry).unwrap();
        std::fs::rename(previous, registry).unwrap();

        replace(&root, &mut modules, install_zip(&root, &valid, None).unwrap()).unwrap();
        assert!(!original.exists());
        assert_eq!(load(&root)[0].dir, modules[0].dir);
    }
}
