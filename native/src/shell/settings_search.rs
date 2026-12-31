// finding a setting by any word somebody might use for it, and lighting its row up once you get there

use super::settings_prefs::Category;
use crate::gfx::{Color, Rect, Scene};
use crate::theme::{bold, font, TEXT, TEXT_SECONDARY, TEXT_TERTIARY};
use crate::ui::{col, icon, id, id_at, row, text, text_raw, El, Id, Ui};
use crate::widgets::hover;

// how long a found row stays lit
const GLOW_SECS: f32 = 1.8;

pub(crate) struct SearchEntry {
    pub title: &'static str,
    pub keywords: &'static str,
    pub cat: Category,
    pub sub: Option<&'static str>,
    // the row it leads to, and empty when the page is about nothing else
    pub row: &'static str,
}

const fn entry(title: &'static str, keywords: &'static str, cat: Category, row: &'static str) -> SearchEntry {
    SearchEntry { title, keywords, cat, sub: None, row }
}

const fn page(title: &'static str, keywords: &'static str, cat: Category, sub: &'static str) -> SearchEntry {
    SearchEntry { title, keywords, cat, sub: Some(sub), row: "" }
}

pub(crate) const SEARCH_INDEX: &[SearchEntry] = &[
    page("Equalizer", "eq bands presets preamp bass treble", Category::AudioLab, "eq"),
    entry("Between songs", "crossfade transition gapless fade blend mix audio lab", Category::AudioLab, "sd-between"),
    entry("Even out songs", "normalize loudness volume level", Category::AudioLab, "pb-norm"),
    entry("Skip silence", "trim quiet", Category::AudioLab, "pb-sil"),
    entry("Streaming quality", "audio quality bitrate auto high low stream kbps", Category::Quality, "ql-how"),
    entry("Download quality", "audio quality bitrate offline save files", Category::Quality, "ql-how"),
    entry("Favourite formats", "format priority order flac alac aac opus ogg vorbis mp3 lossless codec", Category::Quality, "ql-formats"),
    entry("Look everywhere for the best format", "compare sources priority lossless flac", Category::Quality, "ql-compare"),
    entry("Data saver", "bandwidth low mobile data", Category::Quality, "bh-saver"),
    entry("Say where songs play from", "source toast provider", Category::Quality, "adv-toast"),
    entry("Autoplay", "endless radio infinite continue", Category::Playback, "pb-autoplay"),
    entry("Keep shuffle on", "persistent shuffle", Category::Playback, "pb-shuf"),
    entry("Pick up where you left off", "save last state remember queue restart", Category::Playback, "pb-rem"),
    entry("Pause when muted", "mute pause", Category::Playback, "pb-mute"),
    entry("Stop on a song that won't play", "auto skip failure error", Category::Playback, "pb-fail"),
    entry("Player style", "square cover edge full player look lyrics fade estilo del reproductor cuadrado de borde a borde", Category::NowPlaying, "np-style"),
    entry("Moving covers", "animated covers apple music tidal motion canvas moving background mirror", Category::NowPlaying, "np-anim-cov"),
    entry("Sharpest moving covers", "sharpest best quality hd high quality animated covers motion canvas", Category::NowPlaying, "np-anim-hq"),
    entry("Music videos as covers", "youtube video background music video cover mv", Category::NowPlaying, "np-yt-vid"),
    entry("Lyrics text size", "scale size font", Category::NowPlaying, "np-ly-size"),
    entry("Lyrics timing", "offset early late sync", Category::NowPlaying, "np-ly-offset"),
    entry("Romanise lyrics", "romaji korean hangul pinyin", Category::NowPlaying, "np-ly-rom"),
    entry("Readings in Hangul (Japanese, Chinese)", "korean hangul pronunciation japanese chinese 한글 발음", Category::NowPlaying, "np-ly-hangul"),
    entry("Blur far away lines", "distance blur lyrics", Category::NowPlaying, "np-ly-blur"),
    entry("Glowing lyrics", "glow high quality bloom lyrics", Category::NowPlaying, "np-ly-bloom"),
    entry("Use my own order", "lyrics source provider order priority custom sort override apple musixmatch lrclib", Category::NowPlaying, "adv-lyrics-order"),
    entry("Cover rounding", "corner radius artwork", Category::Appearance, "ap-rad"),
    entry("Turn the Home covers by themselves", "auto advance hero carousel", Category::Appearance, "ap-hero"),
    entry("Colours behind pages", "animated ambient backdrop background colors", Category::Appearance, "ap-amb"),
    entry("Show scroll bars", "scrollbar bar slider", Category::Appearance, "ap-bars"),
    entry("Blur", "glass frosted", Category::Appearance, "ap-blur"),
    entry("Blur quality", "blur ultra low high gpu smooth blocky", Category::Appearance, "ap-bq"),
    entry("Animations", "motion springs", Category::Appearance, "ap-anim"),
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    entry("Reduce GPU usage", "graphics gpu selector adapter performance battery power intel", Category::Appearance, "bh-efficient"),
    entry("Modules", "addon plugin extension source lyrics look theme", Category::Modules, ""),
    entry("Bring your music", "import spotify apple music tidal csv zip backup playlist transfer", Category::Import, ""),
    entry("Keep in sync with YouTube Music", "youtube account likes playlists sign in", Category::Import, ""),
    entry("Music folders", "local flac mp3 m4a files", Category::Local, ""),
    entry("Pair a phone", "device integration remote sync phone", Category::Devices, ""),
    page("Discord", "rich presence status rpc", Category::Integrations, "discord"),
    page("Last.fm", "scrobble lastfm audioscrobbler", Category::Integrations, "lastfm"),
    page("ListenBrainz", "scrobble listenbrainz", Category::Integrations, "listenbrainz"),
    entry("Profiles", "account people passcode password lock switch picture name", Category::Profiles, ""),
    entry("Language", "language idioma langue sistema korean english spanish french portuguese 한국어 언어 español français português", Category::Behavior, "bh-lang-row"),
    entry("Hide explicit songs", "explicit filter home", Category::Behavior, "bh-exp"),
    entry("Rest in the background", "background restriction ram memory battery sleep light low power", Category::Behavior, "bh-bg-restrict"),
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    entry("Keep playing in tray when closed", "tray close background minimize indicator menu bar", Category::Behavior, "bh-tray"),
    #[cfg(target_os = "macos")]
    entry("Show Mochy in the menu bar", "tray status top bar playback controls", Category::Behavior, "bh-menu-bar"),
    #[cfg(target_os = "linux")]
    entry("Show playback buttons in top bar", "tray panel gnome top bar pill buttons controls", Category::Behavior, "bh-topbar"),
    entry("Updates", "update version github release", Category::Behavior, "upd-check"),
    entry("Storage & backup", "cache export import json space", Category::Storage, ""),
    entry("Put every setting back", "reset default settings", Category::Advanced, "adv-reset"),
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    entry("See the welcome screen again", "reset to onboarding setup restart", Category::Advanced, "adv-onboarding"),
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    entry("Uninstall Mochy", "remove app", Category::Advanced, "adv-uninstall"),
];

pub(crate) fn search_matches(query: &str) -> Vec<&'static SearchEntry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let says = |s: &str| {
        let in_language = crate::i18n::tr_exact(s).is_some_and(|t| t.to_lowercase().contains(&q));
        s.to_lowercase().contains(&q) || in_language || crate::i18n::ko(s).is_some_and(|k| k.contains(&q))
    };
    // a setting called what you typed comes before one that's only about it
    let mut found: Vec<(u8, &SearchEntry)> = SEARCH_INDEX
        .iter()
        .filter_map(|e| match () {
            _ if e.title.to_lowercase() == q => Some((0, e)),
            _ if says(e.title) => Some((1, e)),
            _ if e.keywords.to_lowercase().contains(&q) => Some((2, e)),
            _ if says(e.cat.label()) => Some((3, e)),
            _ => None,
        })
        .collect();
    found.sort_by_key(|(how, _)| *how);
    found.into_iter().map(|(_, e)| e).collect()
}

// what was found, each with the page it lives on
pub(super) fn results<'a>(ui: &mut Ui, query: &str) -> Vec<El<'a>> {
    let hits = search_matches(query);
    if hits.is_empty() {
        return vec![col()
            .w_full()
            .gap(4.0)
            .pad(18.0, 10.0, 0.0, 10.0)
            .child(text("Nothing by that name", bold(14.5, *TEXT)))
            .child(text("Try another word, like blur, lyrics or quality.", font(12.5, *TEXT_SECONDARY).line_height(1.35)).wrap())];
    }
    hits.into_iter()
        .enumerate()
        .map(|(i, hit)| {
            let me = id_at("sp-hit", i);
            let badge = row().size(34.0, 34.0).radius(17.0).center().no_shrink().bg(Color::WHITE.with_alpha(0.09)).child(icon(hit.cat.icon(), 15.0, *TEXT));
            let words = col().grow(1.0).min_w(0.0).gap(2.0).child(text(hit.title, bold(14.0, *TEXT).lines(1))).child(text(hit.cat.label(), font(12.0, *TEXT_SECONDARY).lines(1)));
            // enter opens the first one, so it shows that
            let hint = (i == 0).then(|| text_raw("↵", font(13.0, *TEXT_TERTIARY)));
            let fill = Color::WHITE.with_alpha((0.10 * hover(ui, me)).max(if i == 0 { 0.07 } else { 0.0 }));
            row().id(me).w_full().no_shrink().align_center().px(10.0).py(9.0).gap(12.0).radius(18.0).bg(fill).child(badge).child(words).child_opt(hint)
        })
        .collect()
}

// the row a search led to, lit for a moment once it's on screen
pub(crate) struct Found {
    row: Id,
    since: Option<f32>,
}

impl Found {
    pub(super) fn new(hit: &SearchEntry) -> Option<Self> {
        (!hit.row.is_empty()).then(|| Self { row: id(hit.row), since: None })
    }
}

// brings the found row into the middle of the pane and fades its light out, over the page that was just drawn
pub(super) fn glow(found: &mut Option<Found>, ui: &mut Ui, scene: &mut Scene, pane: Id, area: Rect) {
    let Some(one) = found else { return };
    let Some(rect) = ui.rect_now(one.row) else { return };
    let now = ui.time();
    let since = *one.since.get_or_insert_with(|| {
        let from = ui.scroll_offset(pane);
        ui.scroll_to(pane, from + rect.y - (area.y + area.h * 0.36));
        now
    });
    let age = (now - since) / GLOW_SECS;
    if age >= 1.0 {
        *found = None;
        return;
    }
    // it moved to its place after the first frame, so that one stays dark
    if age > 0.0 {
        let strength = (1.0 - age).powi(2) * 0.16;
        scene.push_clip(area, 0.0);
        scene.fill(rect, 20.0, Color::WHITE.with_alpha(strength));
        scene.pop_clip();
    }
    ui.keep_moving();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    fn finds_managing_and_graphics() {
        for query in ["uninstall", "onboarding"] {
            assert!(search_matches(query).iter().any(|e| e.cat == Category::Advanced));
        }
        assert!(search_matches("gpu").iter().any(|e| e.cat == Category::Appearance));
    }

    #[test]
    fn finds_settings_by_the_words_people_use() {
        assert_eq!(search_matches("equalizer")[0].sub, Some("eq"));
        for format in ["flac", "opus", "aac"] {
            assert!(search_matches(format).iter().any(|e| e.cat == Category::Quality), "{format}");
        }
        assert!(search_matches("phone").iter().any(|e| e.cat == Category::Devices));
        assert!(search_matches("bloom").iter().any(|e| e.cat == Category::NowPlaying));
        assert!(search_matches("spotify").iter().any(|e| e.cat == Category::Import));
        assert!(search_matches("scrollbar").iter().any(|e| e.row == "ap-bars"));
        assert!(search_matches("cuadrado").iter().any(|e| e.title == "Player style"));
        assert!(search_matches("idioma").iter().any(|e| e.title == "Language"));
        assert!(search_matches("한글").iter().any(|e| e.cat == Category::NowPlaying));
        assert!(search_matches("descriptions").is_empty());
    }

    #[test]
    fn a_setting_called_that_comes_first() {
        assert_eq!(search_matches("blur")[0].title, "Blur");
        let found = search_matches("lyrics");
        assert!(found[0].title.contains("yrics"));
        assert!(found.iter().any(|e| e.title == "Player style"));
    }
}
