// how songs sound while they play and how they're saved, with your favourite formats in the order you'd like them

use super::settings_modules::Page;
use super::settings_parts::{about, group, head, line, moved, pref_switch, ranks, segments, Rank};
use super::settings_prefs::{download_wish, set_pref, stream_wish, Category};
use super::settings::{pane_id, section_title};
use super::{module_parts, Shell};
use crate::gfx::Color;
use crate::theme::{bold, font, SETTINGS_CARD, TEXT, TEXT_SECONDARY};
use crate::ui::{col, div, icon, id, id_at, row, text, text_raw, El, Ui};
use crate::widgets::{bounce, hover, picked};
use mochy_core::modules::{built_in::YOUTUBE_MUSIC, Module, Shelf};
use mochy_core::youtube::wish::Format;
use serde_json::json;

#[derive(Clone, Copy, PartialEq)]
enum When {
    Playing,
    Saving,
}

impl When {
    fn formats(self) -> [&'static str; 2] {
        ["audio", if self == When::Playing { "streamFormats" } else { "downloadFormats" }]
    }

    fn compares(self) -> [&'static str; 2] {
        ["audio", if self == When::Playing { "streamCompares" } else { "downloadCompares" }]
    }
}

pub(super) fn render<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let view = id("ql-view");
    let on = *ui.memory::<usize>(view);
    let (tabs, clicked) = segments(ui, "ql-tab", &["While playing", "Downloads"], on);
    if let Some(clicked) = clicked {
        *ui.memory::<usize>(view) = clicked;
    }
    let when = if on == 0 { When::Playing } else { When::Saving };
    let how = how_good(shell, ui, dirty, when);
    let formats = formats(shell, ui, dirty, when);
    let more = match when {
        When::Playing => while_playing(shell, ui, dirty),
        When::Saving => saved(shell, ui),
    };
    col().w_full().child(head(Category::Quality)).child(tabs).child(how).child(formats).child(sources(shell, ui)).child(more)
}

// full sound or small files, two cards that say what each one costs
fn how_good<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool, when: When) -> El<'a> {
    let is_high = match when {
        When::Playing => shell.settings.audio_quality != "low" && shell.settings.high_quality_audio,
        When::Saving => download_wish(&shell.settings).is_high,
    };
    let choices = match when {
        When::Playing => [("Best", "The fullest sound each source has"), ("Light", "Less data, for a slow connection")],
        When::Saving => [("Best", "The fullest sound each source has"), ("Small files", "Fits about three times as many songs")],
    };
    let mut cards = row().id(id("ql-how")).w_full().gap(10.0).margin(12.0, 0.0, 0.0, 0.0);
    for (i, (name, note)) in choices.into_iter().enumerate() {
        let me = id_at("ql-choice", i);
        let wants_high = i == 0;
        if ui.clicked(me) && wants_high != is_high {
            match when {
                When::Playing => {
                    shell.settings.audio_quality = if wants_high { "high" } else { "low" }.into();
                    shell.settings.high_quality_audio = wants_high;
                }
                When::Saving => set_pref(&mut shell.settings, &["audio", "downloadQuality"], json!(if wants_high { "high" } else { "low" })),
            }
            *dirty = true;
        }
        let lit = picked(ui, me, wants_high == is_high);
        let glow = (0.05 * hover(ui, me)).max(0.13 * lit);
        // taller bars for fuller sound, so the two tell themselves apart before anyone reads
        let bars = row().h(26.0).gap(4.0).align_end().children([0.45, 0.8, 1.0, 0.62, 0.9].map(|tall: f32| {
            let tall = if wants_high { tall } else { tall * 0.42 };
            div().w(5.0).h(26.0 * tall).radius(2.5).bg(Color::WHITE.with_alpha(0.35 + 0.6 * lit))
        }));
        cards = cards.child(
            col()
                .id(me)
                .grow(1.0)
                .min_w(0.0)
                .p(16.0)
                .gap(12.0)
                .radius(24.0)
                .bg(SETTINGS_CARD.lerp(Color::WHITE, glow))
                .scale(bounce(ui, me, 1.0, 0.98))
                .child(row().w_full().justify_between().child(bars).child_if(wants_high == is_high, || icon("check", 15.0, *TEXT)))
                .child(col().gap(3.0).child(text(name, bold(15.0, *TEXT))).child(text(note, font(12.5, *TEXT_SECONDARY).line_height(1.3)).wrap())),
        );
    }
    cards
}

fn told(format: Format) -> &'static str {
    match format {
        Format::Flac => "Nothing lost, the biggest files",
        Format::Alac => "Nothing lost, from Apple",
        Format::Aac => "What YouTube Music usually plays",
        Format::Opus => "Small and clear, YouTube has it too",
        Format::Vorbis => "An open one some servers use",
        Format::Mp3 => "Plays on everything",
    }
}

fn formats<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool, when: When) -> El<'a> {
    let wish = if when == When::Playing { stream_wish(&shell.settings) } else { download_wish(&shell.settings) };
    let rows = wish.formats.iter().map(|format| Rank { key: format.key(), title: format.name().into(), note: told(*format), end: None, is_off: false }).collect();
    let (list, dropped) = ranks(ui, pane_id(shell), "ql-format", rows);
    if let Some((from, to)) = dropped {
        let order: Vec<&str> = moved(wish.formats, from, to).into_iter().map(Format::key).collect();
        set_pref(&mut shell.settings, &when.formats(), json!(order.join(",")));
        *dirty = true;
    }
    let everywhere = match when {
        When::Playing => line("ql-compare", "search", "Look everywhere for the best format", "Asks all your sources at once and takes the one highest on this list. Songs can start a little later."),
        When::Saving => line("ql-compare", "search", "Look everywhere for the best format", "Asks all your sources at once and saves the one highest on this list."),
    };
    let (compare, _) = pref_switch(&mut shell.settings, ui, dirty, &everywhere, &when.compares(), when == When::Saving);
    col()
        .id(id("ql-formats"))
        .w_full()
        .child(section_title("Favourite formats"))
        .child(about("Drag the one you like best to the top.").margin(0.0, 0.0, 10.0, 8.0))
        .child(list)
        .child(group(vec![compare]).margin(10.0, 0.0, 0.0, 0.0))
}

// where songs come from, since only a source that has flac can play it
fn sources<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let me = id("ql-sources");
    if ui.clicked(me) {
        shell.settings_ui.category = Category::Modules;
        shell.modules.go(Page::Shelf(Shelf::Sources));
    }
    shell.modules.ask_once(&shell.backend);
    let playing: Vec<Module> = shell.modules.list.iter().filter(|module| module.id == YOUTUBE_MUSIC || module.enabled && module.plays_songs() && module.missing().is_none()).cloned().collect();
    let names = playing.iter().map(|module| module.name.as_str()).collect::<Vec<_>>().join(", ");
    let only_youtube = playing.len() < 2;
    let logos = row().gap(6.0).no_shrink().children(playing.iter().take(4).map(|module| module_parts::logo(shell, module, 34.0, 0.28)).collect::<Vec<_>>());
    let words = col().grow(1.0).min_w(0.0).gap(3.0).child(text("Song sources", bold(14.5, *TEXT))).child(if only_youtube {
        text("YouTube Music has AAC and Opus. Add another source for FLAC and the rest.", font(12.5, *TEXT_SECONDARY).line_height(1.3)).wrap()
    } else {
        text_raw(names, font(12.5, *TEXT_SECONDARY).lines(1))
    });
    let card = row()
        .id(me)
        .w_full()
        .px(18.0)
        .py(14.0)
        .gap(14.0)
        .align_center()
        .radius(26.0)
        .bg(SETTINGS_CARD.lerp(Color::WHITE, 0.04 * hover(ui, me)))
        .child_if(!playing.is_empty(), || logos)
        .child(words)
        .child(icon("chevron", 14.0, *TEXT_SECONDARY));
    col().w_full().child(section_title("Where songs come from")).child(card)
}

fn while_playing<'a>(shell: &mut Shell, ui: &mut Ui, dirty: &mut bool) -> El<'a> {
    let saver = line("bh-saver", "download", "Data saver", "Plays the light version of songs and keeps covers still.");
    let said = line("adv-toast", "info", "Say where songs play from", "Shows the source for a moment when a song starts.");
    let (saver, _) = pref_switch(&mut shell.settings, ui, dirty, &saver, &["behavior", "dataSaver"], false);
    let (said, _) = pref_switch(&mut shell.settings, ui, dirty, &said, &["advanced", "showStreamSourceToast"], false);
    col().w_full().child(section_title("More")).child(group(vec![saver, said]))
}

// how much is saved already, and the way there
fn saved<'a>(shell: &mut Shell, ui: &mut Ui) -> El<'a> {
    let me = id("ql-saved");
    if ui.clicked(me) {
        shell.settings_ui.close(&shell.backend);
        shell.show_downloads();
    }
    let (count, _) = shell.backend.downloads.peek();
    let line = if count == 0 { "Nothing saved yet".to_string() } else { crate::pages::library::song_count(count) };
    let card = row()
        .id(me)
        .w_full()
        .px(18.0)
        .py(14.0)
        .gap(14.0)
        .align_center()
        .radius(26.0)
        .bg(SETTINGS_CARD.lerp(Color::WHITE, 0.04 * hover(ui, me)))
        .child(super::settings::light_badge("download"))
        .child(col().grow(1.0).min_w(0.0).gap(3.0).child(text("Your downloads", bold(14.5, *TEXT))).child(text(line, font(12.5, *TEXT_SECONDARY))))
        .child(icon("chevron", 14.0, *TEXT_SECONDARY));
    col().w_full().child(section_title("Saved on this computer")).child(card)
}
