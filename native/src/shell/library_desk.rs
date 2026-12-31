// joins the library and downloads pages to the rest of the app, what they show from it and what their buttons do

use super::{playlist_form, settings_prefs, sheet, steer, Shell, Tab};
use crate::gfx::{Rect, Scene, TextSystem};
use crate::imports::{Ask, Syncing};
use crate::importer::Place as ImportPlace;
use crate::pages::downloads::{self, Action};
use crate::pages::library::{self, LibraryAction};
use crate::pages::library_head::{Head, Sync, DOWNLOADS, TABS};
use crate::pages::shelves::Frame;
use crate::pages::sorting::{Place, Sorting};
use crate::pages::Covers;
use crate::ui::{id, id_at, Ui};
use mochy_core::import::account::Service;
use serde_json::json;
use std::collections::HashMap;

// an album or playlist page keeps its own order for as long as it's open, the other lists remember theirs
pub(super) fn sorting(shell: &Shell, place: Place) -> Sorting {
    if place == Place::Collection {
        return shell.route.as_ref().map_or_else(Sorting::default, |page| page.sorting);
    }
    Sorting::parse(settings_prefs::pref_str(&shell.settings, &["sort", place.key()], "added"))
}

pub(super) fn sort_by(shell: &mut Shell, place: Place, sorting: Sorting) {
    if place == Place::Collection {
        let none = HashMap::new();
        let plays = shell.library.snapshot().map_or(&none, |s| &s.plays);
        if let Some(page) = shell.route.as_mut() {
            page.sort(sorting, plays);
        }
        return;
    }
    settings_prefs::set_pref(&mut shell.settings, &["sort", place.key()], json!(sorting.saved()));
    shell.backend.update_settings(shell.settings.clone());
}

// opens one of the library's tabs, and downloads is a page of its own that wears the same top
pub(super) fn open_tab(shell: &mut Shell, ui: Option<&mut Ui>, tab: usize) {
    if tab == DOWNLOADS {
        return shell.show_downloads();
    }
    shell.tab = Tab::Library;
    shell.close_route();
    shell.close_artist();
    if shell.library.tab != tab {
        shell.library.tab = tab;
        if let Some(ui) = ui {
            ui.scroll_to(id("library"), 0.0);
        }
    }
}

fn head(shell: &Shell) -> Head {
    let state = shell.backend.imports.state();
    let sync = match &state.syncing {
        _ if !state.youtube.is_signed_in => Sync::Off,
        Syncing::Running => Sync::Running,
        Syncing::Failed(message) => Sync::Failed(message.clone()),
        _ => Sync::Rested(crate::importer::last_synced(state.youtube.last)),
    };
    let letter = settings_prefs::profile_name(&shell.settings).trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    Head { avatar: shell.profiles.avatar_tex, letter, sync }
}

// the buttons along the top, which both pages share
fn head_clicks(shell: &mut Shell, ui: &mut Ui) {
    if let Some(tab) = (0..TABS.len()).find(|i| ui.clicked(id_at("lib-chip", *i))) {
        open_tab(shell, Some(ui), tab);
    }
    if ui.clicked(id("lib-browse")) {
        open_tab(shell, Some(ui), 0);
    }
    if ui.clicked(id("lib-pair")) {
        shell.open_settings(Some("devices"), Some("add"));
    }
    if ui.clicked(id("lib-avatar")) {
        sheet::open_plain(shell, sheet::Page::Profile, id("lib-avatar"));
    }
    if ui.clicked(id("lib-sort")) {
        let place = if shell.tab == Tab::Downloads { Some(Place::Downloads) } else { shell.library.place() };
        if let Some(place) = place {
            sheet::open_plain(shell, sheet::Page::Sort(place), id("lib-sort"));
        }
    }
    if ui.clicked(id("lib-sync")) {
        let state = shell.backend.imports.state();
        if state.youtube.is_signed_in {
            shell.backend.imports.ask(Ask::SyncNow);
        } else {
            shell.open_settings(Some("import"), None);
            shell.settings_ui.importer.place = Some(ImportPlace::Service(Service::YouTube));
        }
    }
}

pub(super) fn library(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, main: Rect, frame: Frame, from: Option<Rect>) {
    head_clicks(shell, ui);
    let head = head(shell);
    let sorting = shell.library.place().map(|place| sorting(shell, place)).unwrap_or_default();
    let downloads = shell.backend.downloads.peek();
    let playing = shell.current.as_ref().map(|s| s.id.clone());
    let around = library::Around { head: &head, sorting, playing: playing.as_deref(), downloads: &downloads };
    let mut covers = Covers::new(&mut shell.images, &shell.backend, scene.scale());
    let (view, action) = shell.library.view(ui, &mut covers, &frame, &around);
    ui.render(scene, text, view, main);
    let picks = covers.take();
    act(shell, ui, action, from);
    shell.follow(picks, ui, from);
}

// what someone asked for in the library, or among the playlists on their own page
pub(super) fn act(shell: &mut Shell, ui: &mut Ui, action: LibraryAction, from: Option<Rect>) {
    match action {
        LibraryAction::None => {}
        LibraryAction::Open(opened) => shell.open(opened, from),
        LibraryAction::Tab(tab) => open_tab(shell, Some(ui), tab),
        LibraryAction::Play(songs, i) => shell.play_list(songs, i),
        LibraryAction::Shuffle(songs) => {
            shell.play_list(songs, 0);
            shell.set_shuffle(true);
        }
        LibraryAction::Menu(item) => sheet::open_item(shell, item, id("pointer-menu"), ui.input.pointer),
        LibraryAction::NewPlaylist => playlist_form::open_new(shell, Vec::new()),
    }
}

pub(super) fn downloads(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, main: Rect, frame: Frame) {
    head_clicks(shell, ui);
    let head = head(shell);
    let playing = shell.current.as_ref().map(|s| s.id.clone());
    let sorting = sorting(shell, Place::Downloads);
    let none = HashMap::new();
    let Shell { images, backend, library, downloads_page, .. } = shell;
    // the words typed into the field are the library's, so they stay when the tabs are switched
    let mut query = std::mem::take(&mut library.query);
    let around = downloads::Around { head: &head, sorting, plays: library.snapshot().map_or(&none, |s| &s.plays), playing: playing.as_deref() };
    let mut covers = Covers::new(images, backend, scene.scale());
    let (view, action) = downloads_page.view(ui, &mut covers, &backend.downloads, &mut query, &frame, &around);
    ui.render(scene, text, view, main);
    library.query = query;
    let wish = settings_prefs::download_wish(&shell.settings);
    match action {
        Some(Action::Play(songs, index)) => play_here(shell, songs, index),
        Some(Action::Shuffle(songs)) => {
            play_here(shell, songs, 0);
            shell.set_shuffle(true);
        }
        Some(Action::Menu(item)) => sheet::open_item(shell, item, id("pointer-menu"), ui.input.pointer),
        Some(Action::Remove { id, cancel }) => shell.backend.remove_download(id, cancel),
        Some(Action::Retry(song)) => shell.backend.download_song(song, wish),
        Some(Action::RetryPlaylist(playlist)) => shell.backend.download_playlist(playlist, None, wish),
        Some(Action::RetryLyrics) => {
            shell.backend.retry_download_lyrics(None);
            shell.toast("Looking for missing lyrics…".into());
        }
        Some(Action::SaveCovers) => {
            shell.backend.save_download_covers();
            shell.toast("Saving missing covers…".into());
        }
        Some(Action::Ungroup(id)) => shell.backend.ungroup_download(id),
        None => {}
    }
}

// saved songs only play on this computer, so a phone that was being steered is let go first
fn play_here(shell: &mut Shell, songs: Vec<mochy_core::youtube::models::SongItem>, index: usize) {
    if shell.steer.is_some() {
        shell.backend.link_remote_stop();
        if let Some(state) = &mut shell.link_state {
            state.remote = None;
        }
        steer::follow(shell);
    }
    shell.play_list_local(songs, index);
}
