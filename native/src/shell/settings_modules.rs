// the module manager in settings, what it remembers and which of its pages shows, like the phone's own manager in a desktop window

use super::module_parts::back;
use super::Shell;
use crate::ui::{col, id, sub, El, Id, Ui};
use mochy_core::modules::{CatalogEntry, Module, Shelf};
use std::collections::HashMap;

// how long a page takes to settle in after it opens, and how far under its place it starts
const SETTLE: f32 = 0.26;
const RISE: f32 = 12.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Page {
    #[default]
    Hub,
    Shelf(Shelf),
    Module(String),
    Store,
}

#[derive(Default)]
pub(crate) struct ModulesUi {
    pub list: Vec<Module>,
    asked: bool,
    pub adding: bool,
    pub(super) link: String,
    page: Page,
    opened_at: Option<f32>,
    pub(super) sort: super::module_shelf::Sort,
    // the public list of modules, none until the store was opened once
    pub(super) catalog: Option<Result<Vec<CatalogEntry>, String>>,
    pub(super) catalog_loading: bool,
    // what's in each text field while it's typed, and whether it still has to be saved
    pub(super) drafts: HashMap<(String, String), super::module_options::Draft>,
    pub(super) theme_page: Option<(String, String)>,
    pub(super) editor: Option<super::module_editor::Editor>,
    // how the last check of each source went, and none while it's being asked
    checks: HashMap<String, Option<Result<String, String>>>,
    // the module about to be removed, since that can't be taken back
    pub(super) removing: Option<String>,
}

impl ModulesUi {
    pub fn accept_catalog(&mut self, result: Result<Vec<CatalogEntry>, String>) {
        self.catalog_loading = false;
        self.catalog = Some(result);
    }

    pub fn accept_check(&mut self, id: String, result: Result<String, String>) {
        self.checks.insert(id, Some(result));
    }

    pub(super) fn check(&self, module: &str) -> Option<Option<&Result<String, String>>> {
        self.checks.get(module).map(Option::as_ref)
    }

    pub(super) fn start_check(&mut self, module: &str) {
        self.checks.insert(module.to_string(), None);
    }

    // an answer about the old address or password says nothing about the new one
    pub(super) fn forget_check(&mut self, module: &str) {
        self.checks.remove(module);
    }

    // the list is read the first time a page wants it
    pub(super) fn ask_once(&mut self, backend: &crate::backend::Backend) {
        if !std::mem::replace(&mut self.asked, true) {
            backend.modules();
        }
    }

    pub(crate) fn go(&mut self, page: Page) {
        self.page = page;
        self.opened_at = None;
        self.removing = None;
        self.theme_page = None;
        self.editor = None;
    }

    // a shelf, the store or a module by its id, and anything else is one of the pages the theme that's on brings
    pub(super) fn open_at(&mut self, place: &str, theme: Option<&str>) {
        match place {
            "sources" => self.go(Page::Shelf(Shelf::Sources)),
            "looks" => self.go(Page::Shelf(Shelf::Looks)),
            "store" => self.go(Page::Store),
            module if module.contains('.') => self.go(Page::Module(module.to_string())),
            page => self.theme_page = theme.map(|module| (module.to_string(), page.to_string())),
        }
    }

    pub(super) fn find(&self, id: &str) -> Option<Module> {
        self.list.iter().find(|module| module.id == id).cloned()
    }

    // every page keeps its own place while you go in and out of it
    pub(super) fn scroll_id(&self, base: Id) -> Id {
        if let Some((module, page)) = &self.theme_page {
            return sub(id(module), id(page));
        }
        match &self.page {
            Page::Hub => base,
            Page::Shelf(shelf) => sub(base, 1 + *shelf as u64),
            Page::Store => sub(base, 9),
            Page::Module(module) => sub(base, id(module)),
        }
    }
}

pub(super) fn render<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    shell.modules.ask_once(&shell.backend);
    if let Some(page) = theme_page(shell, ui) {
        return page;
    }
    // a module that's gone takes its page with it, once the list has arrived
    if matches!(&shell.modules.page, Page::Module(id) if !shell.modules.list.is_empty() && shell.modules.find(id).is_none()) {
        shell.modules.go(Page::Hub);
    }
    let page = match shell.modules.page.clone() {
        Page::Hub => super::module_hub::render(shell, ui),
        Page::Shelf(shelf) => super::module_shelf::render(shell, ui, shelf),
        Page::Store => super::module_store_page::render(shell, ui),
        Page::Module(id) => match shell.modules.find(&id) {
            Some(module) => super::module_details::render(shell, ui, &module),
            None => col(),
        },
    };
    settle_in(shell, ui, page)
}

// a page a theme from the phone brings, or the editor that moves the player's parts around
fn theme_page<'a>(shell: &mut Shell, ui: &mut Ui) -> Option<El<'a>> {
    let (module_id, page_id) = shell.modules.theme_page.clone()?;
    let leave = id("module-page-back");
    let module = shell.modules.find(&module_id).filter(|module| module.enabled && !ui.clicked(leave));
    let body = module.and_then(|module| {
        if page_id == super::module_editor::PAGE {
            return Some(super::module_editor::render(shell, ui, &module));
        }
        let page = module.theme.as_ref()?["pages"].as_array()?.iter().find(|page| page["id"] == page_id)?;
        Some(super::module_pages::settings(shell, ui, &module, page))
    });
    if body.is_none() {
        shell.modules.theme_page = None;
        shell.modules.editor = None;
    }
    Some(col().w_full().gap(16.0).child(back(ui, leave)).child(body?))
}

fn settle_in<'a>(shell: &mut Shell, ui: &mut Ui, page: El<'a>) -> El<'a> {
    let opened = *shell.modules.opened_at.get_or_insert(ui.time());
    let on = super::settings_prefs::animations_enabled(&shell.settings);
    let through = if on { ((ui.time() - opened) / SETTLE).clamp(0.0, 1.0) } else { 1.0 };
    if through >= 1.0 {
        return page;
    }
    ui.keep_moving();
    let left = (1.0 - through).powi(3);
    page.opacity(1.0 - left).offset(0.0, RISE * left)
}
