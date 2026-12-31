// which page setup is on, what turns it, and how one slides away while the next comes in

use super::accounts_page::AccountsPage;
use super::greetings::Greetings;
use super::girl::STAYS;
use super::header::{Header, Look};
use super::import_page::{self, Choice as Import};
use super::install::Trouble;
use super::install_page::{Choice, InstallPage};
use super::intro::Intro;
use super::motion::{arriving, leaving, rising, smooth, Slide, LEAVING};
use super::phone::{Phone, Stage};
use super::profile_page::ProfilePage;
use super::remove_page::{self, Answer, RemovePage};
use super::sync_page::SyncPage;
use super::{corner, done, panel, welcome, HEIGHT, WIDTH};
use crate::backend::{Reply, Wake};
use crate::gfx::{Gpu, Rect, Renderer, Scene, TextSystem};
use crate::images::Images;
use crate::imports::{Ask, State};
use crate::ui::{id, El, Ui};
use std::path::{Path, PathBuf};

// the title card turns by itself after this long
const TITLE_STAYS: f32 = 2.4;
// a click this soon was meant for the page before
const TOO_SOON: f32 = 0.35;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Page {
    Welcome,
    Install,
    SyncTitle,
    Sync,
    Import,
    Accounts,
    Profile,
    Done,
    Remove,
    Removed,
}

// what the header calls the steps, in the order they come
const STEPS: [&str; 4] = ["Install path", "Mochy Sync", "Import catalogue", "Create profile"];

// where a setup window begins
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Start {
    // the whole opening, on a new computer or with --setup
    Opening,
    // Replay the welcome flow without offering another Windows installation.
    Onboarding,
    // the installed copy going on where the setup file stopped, at the same spot on the screen
    Installed { at: (i32, i32) },
    // windows settings asked to remove mochy
    Removal,
}

impl Page {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "welcome" => Some(Self::Welcome),
            "install" => Some(Self::Install),
            "title" => Some(Self::SyncTitle),
            "sync" => Some(Self::Sync),
            "import" => Some(Self::Import),
            "accounts" => Some(Self::Accounts),
            "profile" => Some(Self::Profile),
            "done" => Some(Self::Done),
            "remove" => Some(Self::Remove),
            "removed" => Some(Self::Removed),
            _ => None,
        }
    }

    // the last of the header's steps it shows, where the pages with big words of their own have none
    fn step(self) -> Option<usize> {
        match self {
            Self::Install => Some(0),
            Self::SyncTitle | Self::Sync => Some(1),
            Self::Import | Self::Accounts => Some(2),
            Self::Profile => Some(3),
            _ => None,
        }
    }
}

pub(super) struct Screens {
    intro: Intro,
    // gone once the welcome page is
    greetings: Option<Greetings>,
    header: Header,
    // only when mochy still has to be put in place, which windows leaves to us
    pub(super) install: Option<InstallPage>,
    // the installed program, once there is one
    program: Option<PathBuf>,
    // mochy is put in place by us, so that's one of the steps
    installs: bool,
    sync: SyncPage,
    pub(super) accounts: AccountsPage,
    pub(super) profile: ProfilePage,
    // how importing is going, looked up once a frame
    pub(super) state: State,
    covers: Images,
    removal: RemovePage,
    pub(super) phone: Phone,
    wake: Wake,
    page: Page,
    // when this page started coming in, none while the opening still plays
    since: Option<f32>,
    // the page being pushed out
    before: Option<Page>,
    // when the welcome came in and when it was left, which the header and the big words follow
    welcomed: f32,
    left_welcome: Option<f32>,
    // the app couldn't be opened from here, so the last page asks the person to do it
    stuck: bool,
    // nothing is left to do here, so the window can go
    pub(super) finished: bool,
}

impl Screens {
    // unit is how many screen pixels one design unit covers
    pub(super) fn new(gpu: &Gpu, renderer: &mut Renderer, unit: f32, wake: Wake, start: Start) -> Result<Self, String> {
        let mut screens = Self {
            intro: Intro::new(gpu, renderer, unit)?,
            greetings: Some(Greetings::new(unit)),
            header: Header::new(gpu, renderer, unit),
            install: None,
            program: None,
            installs: matches!(start, Start::Installed { .. }),
            sync: SyncPage::default(),
            accounts: AccountsPage::default(),
            profile: ProfilePage::new(gpu, renderer, unit)?,
            state: State::default(),
            covers: Images::default(),
            removal: RemovePage::default(),
            phone: Phone::new(),
            wake,
            page: Page::Welcome,
            since: None,
            before: None,
            welcomed: 0.0,
            left_welcome: None,
            stuck: false,
            finished: false,
        };
        #[cfg(windows)]
        if start == Start::Opening && !super::windows::is_installed_copy() {
            screens.install = Some(InstallPage::new(super::windows::usual_places()));
            screens.installs = true;
        }
        if matches!(start, Start::Removal | Start::Installed { .. }) {
            screens.begin_at(if start == Start::Removal { Page::Remove } else { Page::SyncTitle });
        }
        Ok(screens)
    }

    // opens on a later page, without the loading logo and the welcome
    fn begin_at(&mut self, page: Page) {
        self.intro.skip();
        self.page = page;
        self.since = Some(0.0);
        self.left_welcome = Some(-60.0);
        self.welcomed = -60.0;
        if page == Page::SyncTitle {
            self.phone.start(self.wake.clone());
        }
    }

    // takes in whatever finished loading, true once the opening and the big words are ready
    pub(super) fn pump(&mut self, gpu: &Gpu, renderer: &mut Renderer, time: f32) -> bool {
        self.phone.pump(time);
        self.take_replies(gpu, renderer);
        let ready = self.profile.pump(gpu, renderer) & self.intro.pump(gpu, renderer);
        if !self.shows(Page::Welcome) {
            if let Some(greetings) = self.greetings.take() {
                greetings.dispose(renderer);
            }
            return ready;
        }
        let age = self.welcome_age(time);
        self.greetings.as_mut().is_none_or(|g| g.pump(gpu, renderer, age)) && ready
    }

    // how importing is going, and the covers of the playlists to pick from
    fn take_replies(&mut self, gpu: &Gpu, renderer: &mut Renderer) {
        if self.phone.is_closed {
            self.state = import_page::closed();
        }
        let Some(backend) = self.phone.backend() else { return };
        self.state = backend.imports.state();
        for reply in backend.replies() {
            if let Reply::Image { key, pixels } = reply {
                self.covers.accept(gpu, renderer, key, pixels);
            }
        }
        self.covers.end_frame(renderer);
    }

    // when the first page comes in, none while the opening is still loading
    pub(super) fn welcome_at(&self) -> Option<f32> {
        self.intro.welcome_at()
    }

    pub(super) fn go(&mut self, page: Page, time: f32) {
        if self.page == Page::Welcome {
            self.left_welcome = Some(time);
        }
        self.before = Some(self.page);
        self.page = page;
        self.since = Some(time);
    }

    // true once the countdown is over and the app should open
    pub(super) fn is_over(&self, time: f32) -> bool {
        self.page == Page::Done && !self.stuck && done::is_over(self.age(time))
    }

    // the app is about to open the same library, so nothing here may write to it anymore
    pub(super) fn let_go(&self) {
        if let Some(backend) = self.phone.backend() {
            backend.imports.pause();
        }
    }

    // a file dropped on the window goes to whatever the page is asking for
    pub(super) fn drop_file(&mut self, path: PathBuf) {
        match self.page {
            Page::Profile => self.profile.drop_file(path, &self.wake),
            Page::Import | Page::Accounts => {
                if let Some(backend) = self.phone.backend() {
                    backend.imports.drop_file(path);
                }
            }
            _ => {}
        }
    }

    // true where a press belongs to a button of a page that keeps its own pointer
    pub(super) fn has_button_at(&self, x: f32, y: f32) -> bool {
        self.page == Page::Accounts && self.accounts.has_button_at(x, y)
    }

    // the page that's up says so, and on the install page it can be tried again
    pub(super) fn opening_failed(&mut self) {
        self.stuck = self.page == Page::Done;
        if let Some(install) = self.install.as_mut().filter(|i| i.opening) {
            install.opening = false;
            install.trouble = Some(Trouble { about_data: false, message: "Mochy is installed, but it couldn't open by itself. Find it in the Start menu." });
        }
    }

    // the installed program when there is one, which is what should open in the end
    pub(super) fn program(&self) -> Option<&Path> {
        self.program.as_deref()
    }

    // true once the installed copy should take over this window's place
    pub(super) fn is_handing_over(&self) -> bool {
        self.page == Page::Install && self.install.as_ref().is_some_and(|i| i.opening)
    }

    // true while a frame now and then is enough, which is when only the dots and a slow glow still move
    pub(super) fn settled(&self, time: f32) -> bool {
        let still = matches!(self.page, Page::SyncTitle | Page::Install | Page::Import | Page::Accounts) || (self.page == Page::Sync && !self.phone.is_paired());
        still && self.before.is_none() && self.age(time) > 1.0
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, time: f32) {
        self.advance(ui, time);
        self.intro.draw(scene, time);
        if self.since.is_none() {
            return;
        }
        let age = self.age(time);
        if let Some(greetings) = &self.greetings {
            let slide = if self.page == Page::Welcome { rising(age) } else { leaving(age) };
            greetings.draw(scene, corner(scene), self.welcome_age(time), slide.x, slide.solid);
        }
        if let Some(before) = self.before {
            self.show(ui, scene, text, before, (LEAVING, time), leaving(age));
        }
        // the gray panel goes its own way, in from the right and out to the right again
        if self.page == Page::Profile {
            self.profile.draw_panel(ui, scene, text, panel::coming(age), time);
        } else if self.before == Some(Page::Profile) {
            self.profile.draw_panel(ui, scene, text, panel::going(age), time);
        }
        match self.page {
            Page::Done | Page::Remove => self.intro.draw_goodbye(scene, age - 0.15, STAYS, time),
            // she was already waving on the page before, so she only has to drop away
            Page::Removed => self.intro.draw_goodbye(scene, 10.0 + age, 10.0 + remove_page::WAVES_FOR, time),
            _ => {}
        }
        // only the very first page has nothing to push out, so it comes up from below instead
        let slide = if self.left_welcome.is_none() { rising(age) } else { arriving(age) };
        self.show(ui, scene, text, self.page, (age, time), slide);
        let trails = [self.trail(self.before.unwrap_or(self.page)), self.trail(self.page)];
        // the accounts fill the whole window, so the header makes room for them
        let covered = match (self.before, self.page) {
            (Some(Page::Accounts), _) => 1.0 - smooth(0.1, 0.5, age),
            (_, Page::Accounts) => smooth(0.0, 0.3, age),
            _ => 0.0,
        };
        let look = Look::new(self.welcome_age(time), self.left_welcome.map(|at| time - at), trails, age, 1.0 - covered);
        self.header.draw(ui, scene, text, corner(scene), &look);
    }

    // moves on when a page is finished with, and lets go of the one that slid away
    fn advance(&mut self, ui: &mut Ui, time: f32) {
        if self.since.is_none() {
            let Some(at) = self.intro.welcome_at().filter(|at| time >= *at) else { return };
            self.since = Some(at);
            self.welcomed = at;
        }
        let age = self.age(time);
        if age > LEAVING {
            self.before = None;
        }
        let ready = age > TOO_SOON;
        let enter = ready && ui.input.enter;
        match self.page {
            Page::Welcome if enter || (ready && ui.clicked(id(welcome::NEXT))) => {
                if self.install.is_some() {
                    self.go(Page::Install, time);
                } else {
                    self.go_to_sync(time);
                }
            }
            Page::Install => self.advance_install(ui, ready, time),
            Page::SyncTitle if enter || (ready && ui.input.pressed) || age > TITLE_STAYS => self.go(Page::Sync, time),
            Page::Sync => {
                let skipped = self.sync.update(ui, &mut self.phone);
                if skipped || self.phone.stage == Stage::Synced {
                    ui.blur();
                    self.go(Page::Import, time);
                }
            }
            Page::Import if ready => self.advance_import(ui, time),
            Page::Accounts if ready && self.accounts.leaves() => self.go(Page::Import, time),
            Page::Profile if self.profile.update(ui, ready, &self.wake) => {
                ui.blur();
                self.profile.save(self.phone.backend().map(|backend| &backend.imports));
                self.go(Page::Done, time);
            }
            Page::Remove if ready => match self.removal.update(ui, &self.wake) {
                Some(Answer::Keep) => self.finished = true,
                Some(Answer::Removed) => self.go(Page::Removed, time),
                None => {}
            },
            Page::Removed if remove_page::is_over(age) => self.finished = true,
            _ => {}
        }
    }

    // someone who already has a library is done once mochy is in place, everyone else goes on in the installed copy
    fn advance_install(&mut self, ui: &mut Ui, ready: bool, time: f32) {
        let Some(install) = &mut self.install else { return };
        match install.update(ui, ready, &self.wake) {
            Some(Choice::Installed(program)) => {
                self.program = Some(program);
                if mochy_core::profiles::first_run() {
                    install.opening = true;
                } else {
                    self.go(Page::Done, time);
                }
            }
            Some(Choice::WithoutInstalling) => self.go_to_sync(time),
            None => {}
        }
    }

    // the phone and its backup both say whose mochy this is, and without either of them the next page asks
    fn advance_import(&mut self, ui: &Ui, time: f32) {
        match import_page::update(ui, &self.state) {
            Some(Import::Onward) if self.phone.is_paired() || self.state.brought_owner => self.go(Page::Done, time),
            Some(Import::Onward) => self.go(Page::Profile, time),
            Some(Import::Ask(ask)) => self.ask(ask),
            Some(Import::Look(place)) => {
                self.accounts.open(place);
                self.go(Page::Accounts, time);
            }
            None => {}
        }
    }

    fn ask(&self, ask: Ask) {
        if let Some(backend) = self.phone.backend() {
            backend.imports.ask(ask);
        }
    }

    // the search starts under the title, so it has often found the phone by the time the list shows
    fn go_to_sync(&mut self, time: f32) {
        self.phone.start(self.wake.clone());
        self.go(Page::SyncTitle, time);
    }

    fn show(&mut self, ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, page: Page, (age, time): (f32, f32), slide: Slide) {
        if page == Page::Accounts {
            let is_live = self.page == page && age > TOO_SOON;
            return self.show_accounts(ui, scene, text, slide, is_live);
        }
        let built = self.build(ui, page, age, time);
        place(ui, scene, text, built, slide);
    }

    fn show_accounts(&mut self, ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, slide: Slide, is_live: bool) {
        let (covers, backend) = (&mut self.covers, self.phone.backend());
        let mut cover = |url: &str, size: f32, scale: f32| covers.get(backend?, url, size, size, scale);
        let asks = self.accounts.draw(ui, scene, text, &self.state, &mut cover, slide, is_live);
        asks.into_iter().for_each(|ask| self.ask(ask));
    }

    // the steps up to a page, for the header
    fn trail(&self, page: Page) -> &'static [&'static str] {
        let first = usize::from(!self.installs);
        page.step().map_or(&[], |last| &STEPS[first.min(last)..=last])
    }

    fn build<'a>(&mut self, ui: &mut Ui, page: Page, age: f32, time: f32) -> El<'a> {
        match page {
            Page::Welcome => welcome::greeting(ui, self.install.is_some()),
            Page::Install => self.install.as_ref().map_or_else(super::page, |install| install.draw(ui)),
            Page::SyncTitle => welcome::sync_title(),
            Page::Sync => self.sync.draw(ui, &self.phone, time),
            Page::Import => import_page::draw(ui, &self.state),
            Page::Profile => self.profile.draw(ui),
            // drawn by itself, in units of its own
            Page::Accounts => super::page(),
            Page::Done => done::goodbye(age, self.stuck),
            Page::Remove => self.removal.draw(ui),
            Page::Removed => remove_page::removed(),
        }
    }

    fn shows(&self, page: Page) -> bool {
        self.page == page || self.before == Some(page)
    }

    fn age(&self, time: f32) -> f32 {
        self.since.map_or(0.0, |at| time - at)
    }

    fn welcome_age(&self, time: f32) -> f32 {
        if self.since.is_some() { time - self.welcomed } else { 0.0 }
    }
}

fn place(ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, page: El<'_>, slide: Slide) {
    let (x, y) = corner(scene);
    ui.render(scene, text, page.offset(slide.x, slide.y).opacity(slide.solid), Rect::new(x, y, WIDTH, HEIGHT));
}
