// the import and sync pages, the same ones in settings and in setup, which show where things are and pass on what's pressed

mod choose;
mod files;
mod parts;
pub(crate) mod progress;
mod service;
mod youtube;

pub(crate) use choose::COVER;
pub(crate) use parts::{bar as light_bar, counted};
pub(crate) use youtube::last_synced;

use crate::gfx::ImageId;
use crate::imports::{Ask, State, Step};
use crate::shell::settings::{back_button, page_title, section_title};
use crate::ui::{col, id, id_at, El, Ui};
use mochy_core::import::account::Service;
use mochy_core::library::PlaylistSummary;
use std::collections::HashSet;

// the order the phone lists them in
pub(crate) const SERVICES: [Service; 4] = [Service::Spotify, Service::Apple, Service::YouTube, Service::Tidal];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Files,
    Service(Service),
}

impl Place {
    pub(crate) const ALL: [Self; 5] = [Self::Files, Self::Service(SERVICES[0]), Self::Service(SERVICES[1]), Self::Service(SERVICES[2]), Self::Service(SERVICES[3])];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Files => "From a file",
            Self::Service(service) => service.name(),
        }
    }

    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Files => "folder",
            Self::Service(Service::Spotify) => "spotify",
            Self::Service(Service::Apple) => "appleMusic",
            Self::Service(Service::Tidal) => "tidal",
            Self::Service(Service::YouTube) => "youtube",
        }
    }
}

// what these pages borrow from whoever shows them
pub(crate) struct Around<'a> {
    pub state: &'a State,
    // what was pressed, for whoever shows the page to pass on
    pub asks: Vec<Ask>,
    // the person's own playlists, for putting them on youtube
    pub own: &'a [PlaylistSummary],
    // the texture of a cover once it has loaded
    pub cover: &'a mut dyn FnMut(&str) -> Option<ImageId>,
    // how tall the window is, since rows past its end aren't laid out
    pub tall: f32,
}

#[derive(Default)]
pub(crate) struct ImporterUi {
    pub place: Option<Place>,
    picked: HashSet<String>,
    // which account's playlists the picks belong to
    picked_from: usize,
}

impl ImporterUi {
    // the page in settings, a list of places first and one of them after a click
    pub(crate) fn settings_page<'a>(&mut self, ui: &mut Ui, around: &mut Around<'_>) -> El<'a> {
        if ui.clicked(id("imp-back")) {
            self.place = None;
        }
        match self.place {
            Some(place) => {
                let back = back_button(ui, id("imp-back"), "Import & sync");
                col().w_full().child(back).child(self.place_page(place, ui, around))
            }
            None => self.hub(ui, around),
        }
    }

    pub(crate) fn place_page<'a>(&mut self, place: Place, ui: &mut Ui, around: &mut Around<'_>) -> El<'a> {
        let page = col().w_full().child(page_title(place.name())).children(progress::cards(ui, around));
        match place {
            Place::Files => page.child(files::page(ui, around)),
            Place::Service(service) => page.children(self.service_page(service, ui, around)),
        }
    }

    fn hub<'a>(&mut self, ui: &mut Ui, around: &mut Around<'_>) -> El<'a> {
        for (i, place) in Place::ALL.into_iter().enumerate() {
            if ui.clicked(id_at("imp-open", i)) {
                self.place = Some(place);
            }
        }
        let mut services = parts::plain_card();
        for (i, place) in Place::ALL.into_iter().enumerate().filter(|(_, place)| *place != Place::Files) {
            services = services.child(parts::link_row(ui, id_at("imp-open", i), place.icon(), place.name(), service::hint(place, around.state)));
        }
        col()
            .w_full()
            .child(page_title("Import & sync"))
            .children(progress::cards(ui, around))
            .child(section_title("Sign in and choose"))
            .child(services)
            .child(section_title("From a file"))
            .child(files::page(ui, around))
    }

    // forgets which page was open, the next time starts at the list again
    pub(crate) fn reset(&mut self) {
        self.place = None;
    }

    // everything of the person's own starts out picked, and playlists they only follow don't
    fn keep_picks(&mut self, state: &State) {
        let Step::Choosing { lists, .. } = &state.step else { return };
        let from = std::sync::Arc::as_ptr(lists) as usize;
        if self.picked_from != from {
            self.picked_from = from;
            self.picked = lists.iter().filter(|list| list.is_liked || list.owner.is_none()).map(|list| list.id.clone()).collect();
        }
    }
}
