// the player bar, one strip with the song, the transport and the panes, built from the pieces the look names in the order it names them

use super::frame::{docked, Places};
use super::settings_prefs::animations_enabled;
use super::{cover_fade, rail, volume, PaneTab, Shell};
use crate::gfx::{Color, Scene, TextSystem};
use crate::transport::{play_glyph, skip_glyph};
use crate::ui::{col, div, icon, id, id_at, paint, row, text_raw, El, Id, Num, States, Style, Ui};

// slashes start another group across the bar and commas another row inside a group
const PIECES: &str = "song previous play next line shuffle repeat queue lyrics progress";

// a buffering cover breathes this many turns a second
const BREATH: f32 = 4.0;

// the cover is left out while it's flying into the full player
pub(super) fn draw(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, places: &Places, with_cover: bool) {
    let style = &places.styles.bar;
    if style.hidden() {
        return;
    }
    let docked = docked(style);
    let song = shell.current.as_ref().map(|song| shell.backend.downloads.song_cover(song)).unwrap_or_default();
    let accent = super::module_theme::accent(shell, &song);
    let entrance = shell.theme.entrance(true, animations_enabled(&shell.settings));
    let mut bar = row().id(id("pill-body")).min_w(0.0).styled(style).margin(0.0, 0.0, 0.0, 0.0).h(places.bar.h).clip();
    if docked {
        bar = bar.w_full();
    }
    if entrance.scale != 1.0 || entrance.opacity != 1.0 || entrance.x != 0.0 || entrance.y != 0.0 {
        bar = bar.scale(entrance.scale).opacity(entrance.opacity).offset(entrance.x, entrance.y);
    }
    // on its way into the player it sits on the growing sheet, which has the glass by then
    if !with_cover {
        bar = bar.bare();
    } else {
        match shell.theme.paint_glass(accent, true) {
            Some(glass) => {
                bar = bar.bg(shell.theme.mini_tint(accent, Color::TRANSPARENT)).child(paint(move |p, rect| glass(p.scene, rect)).absolute(Some(0.0), Some(0.0), Some(0.0), Some(0.0)));
            }
            None => {
                if let Some(fill) = style.ink(crate::ui::Ink::Background) {
                    bar = bar.bg(shell.theme.mini_tint(accent, fill));
                }
            }
        }
    }
    let content = match style.word("content") {
        "" => PIECES.to_string(),
        named => named.to_string(),
    };
    let groups: Vec<&str> = content.split('/').collect();
    if let [only] = groups[..] {
        bar = bar.children(line(shell, ui, scene.scale(), style, only, with_cover));
    } else {
        for (at, names) in groups.iter().enumerate() {
            let class = ["first", "middle", "last"][if at == 0 { 0 } else if at + 1 == groups.len() { 2 } else { 1 }];
            bar = bar.child(group(shell, ui, scene.scale(), style, class, names, with_cover));
        }
    }
    let strip = row().w_full().h_full().justify_center().child(bar);
    ui.render(scene, text_system, strip, places.bar);
}

// one group, its rows stacked when it has more than one
fn group<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, bar: &Style, class: &'static str, names: &str, with_cover: bool) -> El<'a> {
    let style = ui.styled(Some(bar), "bar-group", class, None, States::NONE);
    let rows: Vec<&str> = names.split(',').collect();
    if let [only] = rows[..] {
        return row().w(0.0).min_w(0.0).styled(&style).children(line(shell, ui, scale, &style, only, with_cover));
    }
    let mut stack = col().w(0.0).min_w(0.0).align_center().justify_center().styled(&style);
    for names in rows {
        let line_style = ui.styled(Some(&style), "bar-group", "row", None, States::NONE);
        stack = stack.child(row().styled(&line_style).children(line(shell, ui, scale, &style, names, with_cover)));
    }
    stack
}

fn line<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, inside: &Style, names: &str, with_cover: bool) -> Vec<El<'a>> {
    let mut before = "";
    let mut pieces = Vec::new();
    for name in names.split_whitespace() {
        // the line right after the way to the pages can leave together with it
        let name = if name == "line" && before == "nav" { "nav-line" } else { name };
        pieces.extend(piece(shell, ui, scale, inside, name, with_cover));
        before = name;
    }
    pieces
}

fn piece<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, inside: &Style, name: &str, with_cover: bool) -> Option<El<'a>> {
    let has_song = shell.current.is_some();
    let pane = |shell: &Shell, tab| States::OPEN.when(shell.pane == Some(tab));
    let on = |on| States::SELECTED.when(on);
    match name {
        "song" => Some(song(shell, ui, scale, inside, with_cover)),
        "nav" => {
            let glyph = rail::page_glyph(shell.tab);
            button(ui, inside, "nav", "pill-nav", glyph, States::OPEN.when(shell.sheet.shows_pages()))
        }
        "like" => {
            let motion = shell.theme.like_motion(true, animations_enabled(&shell.settings));
            let liked = shell.current_liked();
            let states = on(liked).and(States::DISABLED.when(!has_song));
            let heart = button(ui, inside, "like", "pill-like", if liked { "heartFilled" } else { "heart" }, states)?;
            Some(if motion.scale == 1.0 && motion.x == 0.0 && motion.y == 0.0 { heart } else { heart.scale(motion.scale).offset(motion.x, motion.y) })
        }
        "previous" => skip(ui, inside, "previous", "pill-prev", true),
        "next" => skip(ui, inside, "next", "pill-next", false),
        "play" => play(shell, ui, inside),
        "shuffle" => button(ui, inside, "shuffle", "pill-shuffle", "shuffle", on(shell.shuffle)),
        "repeat" => button(ui, inside, "repeat", "pill-repeat", if shell.repeat == 1 { "repeatOne" } else { "repeat" }, on(shell.repeat != 0)),
        "queue" => button(ui, inside, "queue", "pill-queue", "queue", pane(shell, PaneTab::Queue)),
        "lyrics" => button(ui, inside, "lyrics", "pill-lyrics", "lyrics", pane(shell, PaneTab::Lyrics)),
        "expand" => button(ui, inside, "expand", "pill-expand", "expand", States::DISABLED.when(!has_song)),
        "volume" => {
            let style = ui.styled(Some(inside), "bar-button", "volume", None, States::NONE);
            (!style.hidden()).then(|| volume::mini(shell, ui))
        }
        "line" | "nav-line" => {
            let class = if name == "line" { "" } else { "nav" };
            let style = ui.styled(Some(inside), "bar-line", class, Some(id_at("bar-line", class.len())), States::NONE);
            (!style.hidden()).then(|| div().no_shrink().styled(&style))
        }
        "position" => Some(time(ui, inside, shell.position())),
        "duration" => Some(time(ui, inside, shell.duration())),
        "seek" => Some(seek(shell, ui, inside, "inline")),
        "progress" => Some(seek(shell, ui, inside, "edge")),
        _ => None,
    }
}

// a round button, a dot under it while its mode is on
fn button<'a>(ui: &mut Ui, inside: &Style, class: &'static str, me: &str, glyph: &'static str, states: States) -> Option<El<'a>> {
    let me = id(me);
    let style = ui.styled(Some(inside), "bar-button", class, Some(me), states);
    if style.hidden() {
        return None;
    }
    let dot = ui.styled(Some(&style), "bar-dot", class, None, states);
    let button = face(&style, me).child(style.icon(glyph, 14.0));
    if dot.num(Num::Opacity, 1.0) < 0.01 || dot.hidden() {
        return Some(button);
    }
    let (size, across) = (dot.num(Num::Width, 3.5), style.num(Num::Width, 30.0));
    Some(button.child(div().styled(&dot).absolute(None, None, Some(dot.num(Num::Bottom, 2.0)), Some((across - size) * 0.5)).size(size, size)))
}

fn face<'a>(style: &Style, me: Id) -> El<'a> {
    row().id(me).center().no_shrink().styled(style)
}

fn play<'a>(shell: &Shell, ui: &mut Ui, inside: &Style) -> Option<El<'a>> {
    let me = id("pill-play");
    let style = ui.styled(Some(inside), "bar-button", "play", Some(me), States::NONE);
    let size = style.num(Num::IconSize, 16.0);
    let glyph = play_glyph(ui, me, shell.playing(), (size * 0.875, size), style.color());
    (!style.hidden()).then(|| face(&style, me).child(glyph))
}

// the phone's skip, its triangles run one step per press
fn skip<'a>(ui: &mut Ui, inside: &Style, class: &'static str, me: &str, backwards: bool) -> Option<El<'a>> {
    let me = id(me);
    let style = ui.styled(Some(inside), "bar-button", class, Some(me), States::NONE);
    let pressed = ui.clicked(me);
    let size = style.num(Num::IconSize, 17.0);
    let glyph = skip_glyph(ui, me, backwards, pressed, (size, size * 0.7), style.color());
    (!style.hidden()).then(|| face(&style, me).child(glyph))
}

// the cover and the words, which open the full player
fn song<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, inside: &Style, with_cover: bool) -> El<'a> {
    let me = id("pill-chip");
    let empty = States::EMPTY.when(shell.current.is_none());
    let chip = ui.style(Some(inside), "bar-song", Some(me), empty);
    let cover = ui.style(Some(&chip), "bar-cover", None, empty);
    let words = ui.style(Some(&chip), "bar-words", None, empty);
    let (title_style, artist_style) = (ui.style(Some(&words), "bar-title", None, empty), ui.style(Some(&words), "bar-artist", None, empty));
    let (title, artist) = match &shell.current {
        Some(song) => (song.title.clone(), song.artist_names()),
        None => (crate::i18n::tr_str("Nothing playing").to_string(), crate::i18n::tr_str("Pick a song").to_string()),
    };
    let art = song_cover(shell, ui, scale, &cover).opacity(if with_cover { 1.0 } else { 0.0 });
    let lines = col().min_w(0.0).styled(&words)
        .child(text_raw(title, title_style.text().lines(1)).styled(&title_style))
        .child(text_raw(artist, artist_style.text().lines(1)).styled(&artist_style));
    row().id(me).min_w(0.0).styled(&chip).child(art).child(lines)
}

// while the song is still arriving the cover dims and breathes instead of showing a spinner
fn song_cover<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, style: &Style) -> El<'a> {
    let size = style.num(Num::Width, 30.0);
    let corner = shell.theme.cover_corner(style.num(Num::Radius, 9.0).min(size * 0.5), size * 0.5);
    let url = shell.current.as_ref().map(|song| shell.backend.downloads.song_cover(song)).unwrap_or_default();
    let anim = animations_enabled(&shell.settings);
    let cover = cover_fade::cover(ui, id("pill-cover"), &url, anim, |u| shell.images.get(&shell.backend, u, size, size, scale));
    let empty = row().center().styled(style).radius(corner).child(icon("music", size * 0.5, style.color()));
    let breath = ui.flag(id("pill-buffering"), shell.buffering(), 0.3);
    let pulse = 0.5 + 0.5 * (ui.time() * BREATH).sin();
    let dim = div().absolute(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).bg(Color::BLACK.with_alpha(breath * (0.3 + 0.25 * pulse)));
    div().sensor(id("pill-cover-box")).size(size, size).no_shrink().radius(corner).clip().child(cover.stack(size, size, corner, empty)).child(dim)
}

fn time<'a>(ui: &mut Ui, inside: &Style, seconds: f64) -> El<'a> {
    let style = ui.style(Some(inside), "bar-time", None, States::NONE);
    let seconds = seconds.max(0.0) as u64;
    text_raw(format!("{}:{:02}", seconds / 60, seconds % 60), style.text().lines(1)).no_shrink().styled(&style)
}

// how far the song is, either along the bar's own edge or in line with its times, in a box that's taller than the line so it's easy to hit
fn seek<'a>(shell: &Shell, ui: &mut Ui, inside: &Style, class: &'static str) -> El<'a> {
    let me = id("pill-seek");
    let style = ui.styled(Some(inside), "bar-seek", class, Some(me), States::ACTIVE.when(ui.dragging(me)));
    let fill = ui.styled(Some(&style), "bar-fill", class, None, States::NONE);
    let duration = shell.duration();
    let along = if duration > 0.0 { (shell.position() / duration) as f32 } else { 0.0 };
    let thick = style.num(Num::Height, 2.0);
    let ink = |style: &Style| style.ink(crate::ui::Ink::Background).unwrap_or(Color::WHITE);
    let done = div().absolute(Some(0.0), None, Some(0.0), Some(0.0)).w_pct(along.clamp(0.0, 1.0)).bg(ink(&fill));
    let track = div().h(thick).radius(thick * 0.5).bg(ink(&style)).clip().child(done);
    if class == "edge" {
        let (right, bottom, left) = (style.num(Num::Right, 20.0), style.num(Num::Bottom, 0.0), style.num(Num::Left, 20.0));
        return div().id(me).absolute(None, Some(right), Some(bottom), Some(left)).h(8.0).child(track.absolute(None, Some(0.0), Some(0.0), Some(0.0)));
    }
    div().id(me).grow(1.0).min_w(60.0).h(14.0).child(track.absolute(Some((14.0 - thick) * 0.5), Some(0.0), None, Some(0.0)))
}
