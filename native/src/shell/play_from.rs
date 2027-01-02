// the switch provider page in the song menu, every source that can play the song, and the one you pick takes over from the same second

use super::settings_prefs::stream_wish;
use super::sheet::head;
use super::{module_options, module_parts, Shell};
use crate::backend::{Playable, StreamMeta};
use crate::gfx::Color;
use crate::theme::{bold, font, MENU_LIT, MENU_TILE, TEXT};
use crate::ui::{col, id, id_at, row, sub, text, text_raw, El, Id, Ui};
use crate::widgets::{bounce, hover};
use mochy_core::modules::{built_in::YOUTUBE_MUSIC, Module, Setting};

const MUTED: Color = Color::WHITE.with_alpha(0.56);
const ROW_H: f32 = 64.0;
const CHIP_H: f32 = 36.0;
// how much of the song past the playhead has to be here before it takes over, as a share of the whole song
const LEAD: f64 = 0.04;
// the page stays a moment after the switch, so the new source is seen lighting up
const CLOSE_AFTER: f32 = 0.7;
const YOUTUBE_QUALITIES: [(&str, &str); 2] = [("high", "Best"), ("low", "Light")];

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Asking { song: String, place: String },
    // the old source keeps playing until the new one has caught up with it
    Filling { song: String, place: String, found: Playable },
    Missing { song: String, place: String, reason: String },
    Done { at: f32 },
}

#[derive(Default)]
pub(crate) struct PlayFrom {
    state: State,
}

impl PlayFrom {
    fn working_on(&self) -> Option<&str> {
        match &self.state {
            State::Asking { place, .. } | State::Filling { place, .. } => Some(place),
            _ => None,
        }
    }

    fn missing_reason(&self, song: Option<&str>, at: &str) -> Option<&str> {
        match &self.state {
            State::Missing { song: id, place, reason } if Some(id.as_str()) == song && place == at => Some(reason),
            _ => None,
        }
    }

    fn drop_waiting(&mut self) {
        if let State::Filling { found, .. } = std::mem::take(&mut self.state) {
            found.buffer.abandon();
        }
    }
}

impl Shell {
    fn play_from(&mut self, module: &Module) {
        let Some(song) = self.current.clone() else { return };
        self.play_from.drop_waiting();
        self.play_from.state = State::Asking { song: song.id.clone(), place: module.id.clone() };
        self.backend.play_from(song, module.clone(), stream_wish(&self.settings));
    }

    pub(crate) fn accept_play_from(&mut self, song_id: String, from: String, result: Result<Playable, String>) {
        let waiting = matches!(&self.play_from.state, State::Asking { song, place } if *song == song_id && *place == from);
        match result {
            Ok(found) if waiting => self.play_from.state = State::Filling { song: song_id, place: from, found },
            Ok(found) => found.buffer.abandon(),
            Err(reason) if waiting => self.play_from.state = State::Missing { song: song_id, place: from, reason },
            Err(_) => {}
        }
    }

    // moves the song over once the new source has enough of it, so there's no silence in between
    pub(crate) fn tick_play_from(&mut self, now: f32) {
        if let State::Done { at } = self.play_from.state {
            if now - at > CLOSE_AFTER {
                self.play_from.state = State::Idle;
                self.sheet.close_play_from();
            }
            return;
        }
        let State::Filling { song, found, .. } = &self.play_from.state else { return };
        if self.current.as_ref().is_none_or(|current| current.id != *song) || self.steer.is_some() {
            return self.play_from.drop_waiting();
        }
        let (at, length) = (self.position(), self.duration());
        let needed = if length > 0.0 { (at / length + LEAD).min(1.0) } else { 0.0 };
        let is_ready = !self.playing() || found.buffer.share() >= needed;
        if !found.buffer.failed() && !is_ready {
            return;
        }
        let State::Filling { song, place, found } = std::mem::take(&mut self.play_from.state) else { return };
        if found.buffer.failed() {
            let reason = found.buffer.failure().unwrap_or_else(|| "The audio transfer failed.".into());
            self.play_from.state = State::Missing { song, place, reason };
            return;
        }
        self.play_from.state = State::Done { at: now };
        self.take_over(&song, found, at);
    }
}

pub(super) fn clicks(shell: &mut Shell, ui: &Ui) {
    if ui.clicked(id("sheet-back")) {
        shell.sheet.step_back();
        return;
    }
    for (i, module) in sources(shell).into_iter().enumerate() {
        let me = id_at("play-from", i);
        let picked = qualities(shell, &module).into_iter().enumerate().find(|(at, _)| ui.clicked(chip_id(me, *at))).map(|(_, quality)| quality);
        if let Some(quality) = picked {
            let module = pick_quality(shell, &module, &quality.value);
            shell.play_from(&module);
        } else if ui.clicked(me) && !is_playing(shell, &module) {
            shell.play_from(&module);
        } else {
            continue;
        }
        return;
    }
}

pub(super) fn build<'a>(shell: &mut Shell, ui: &mut Ui, width: f32) -> (Vec<El<'a>>, f32) {
    let list = sources(shell);
    let mut body = vec![head(ui, "Switch provider"), text("The song carries on from the one you pick.", font(12.5, MUTED)).px(4.0)];
    let mut tall = 88.0;
    for (i, module) in list.iter().enumerate() {
        let options = qualities(shell, module);
        let lines = chip_lines(&options, width - 60.0);
        tall += ROW_H + 8.0 + lines as f32 * CHIP_H;
        body.push(source_row(shell, ui, id_at("play-from", i), module, options));
    }
    if list.len() < 2 {
        body.push(text("Add a source in Settings under Modules and it shows up here.", font(12.5, MUTED)).px(4.0));
        tall += 44.0;
    }
    (body, tall)
}

// the ones that are on and ready, in the order they're asked
fn sources(shell: &Shell) -> Vec<Module> {
    let is_ready = |module: &&Module| module.id == YOUTUBE_MUSIC || module.enabled && module.plays_songs() && module.missing().is_none();
    shell.modules.list.iter().filter(is_ready).cloned().collect()
}

fn is_playing(shell: &Shell, module: &Module) -> bool {
    let from = shell.stream_meta.as_ref().map(|meta: &StreamMeta| meta.provider.as_str());
    shell.player.has_song() && from == Some(if module.id == YOUTUBE_MUSIC { "YouTube Music" } else { module.name.as_str() })
}

fn source_row<'a>(shell: &mut Shell, ui: &mut Ui, me: Id, module: &Module, options: Vec<Quality>) -> El<'a> {
    let song = shell.current.as_ref().map(|song| song.id.clone());
    let playing = is_playing(shell, module);
    let failure = shell.play_from.missing_reason(song.as_deref(), &module.id).map(str::to_string);
    let detail = if shell.play_from.working_on() == Some(module.id.as_str()) {
        "Fetching the song…"
    } else if failure.is_some() {
        "Couldn't get this song here."
    } else if playing {
        "Playing from here now"
    } else {
        "Tap to play from here"
    };
    let lit = hover(ui, me).max(if playing { 0.6 } else { 0.0 });
    let detail = match failure {
        Some(reason) => text_raw(reason, font(12.0, MUTED).lines(2)),
        None => text(detail, font(12.0, MUTED)),
    };
    let words = col().grow(1.0).min_w(0.0).gap(2.0).child(text_raw(module.name.clone(), bold(14.0, *TEXT).lines(1))).child(detail);
    let top = row().w_full().gap(12.0).align_center().child(module_parts::logo(shell, module, 40.0, 0.3)).child(words);
    let mut card = col().id(me).w_full().pad(12.0, 12.0, 12.0, 12.0).gap(10.0).radius(16.0).bg(MENU_TILE.lerp(*MENU_LIT, lit)).child(top);
    if !options.is_empty() {
        card = card.child(chips(ui, me, options));
    }
    card
}

// one quality a source can be asked for
struct Quality {
    value: String,
    label: String,
    is_picked: bool,
}

fn quality_setting(module: &Module) -> Option<&Setting> {
    module.settings.iter().find(|setting| setting.kind == "select" && setting.key.to_lowercase().contains("quality") && setting.options.len() > 1)
}

fn qualities(shell: &Shell, module: &Module) -> Vec<Quality> {
    if module.id == YOUTUBE_MUSIC {
        let now = if shell.settings.audio_quality == "low" { "low" } else { "high" };
        return YOUTUBE_QUALITIES.iter().map(|(value, label)| Quality { value: value.to_string(), label: crate::i18n::tr_str(label).into(), is_picked: *value == now }).collect();
    }
    let Some(setting) = quality_setting(module) else { return Vec::new() };
    let now = module.value(setting);
    setting.options.iter().map(|option| Quality { value: option.clone(), label: module_options::shown(option), is_picked: *option == now }).collect()
}

// keeps the quality with the source, and hands back the source as it is from now on
fn pick_quality(shell: &mut Shell, module: &Module, value: &str) -> Module {
    if module.id == YOUTUBE_MUSIC {
        shell.settings.audio_quality = value.to_string();
        shell.settings.high_quality_audio = value != "low";
        shell.backend.update_settings(shell.settings.clone());
    } else if let Some(setting) = quality_setting(module) {
        module_options::pick(shell, module, setting, value.to_string());
    }
    shell.modules.find(&module.id).unwrap_or_else(|| module.clone())
}

fn chip_id(me: Id, at: usize) -> Id {
    sub(me, 10 + at as u64)
}

fn chips<'a>(ui: &mut Ui, me: Id, options: Vec<Quality>) -> El<'a> {
    let mut line = row().w_full().gap(6.0).wrap();
    for (at, quality) in options.into_iter().enumerate() {
        let chip = chip_id(me, at);
        let (fill, ink) = if quality.is_picked { (Color::WHITE, Color::BLACK) } else { (Color::WHITE.with_alpha(0.09 + 0.07 * hover(ui, chip)), *TEXT) };
        line = line.child(row().id(chip).px(12.0).py(6.0).radius(999.0).bg(fill).scale(bounce(ui, chip, 1.0, 0.96)).child(text_raw(quality.label, bold(12.0, ink).lines(1))));
    }
    line
}

// about how many lines the qualities wrap onto, so the menu opens tall enough for them
fn chip_lines(options: &[Quality], width: f32) -> usize {
    let mut lines = usize::from(!options.is_empty());
    let mut used = 0.0;
    for quality in options {
        let wide = 30.0 + quality.label.chars().count() as f32 * 7.0;
        if used > 0.0 && used + wide > width {
            lines += 1;
            used = 0.0;
        }
        used += wide;
    }
    lines
}
