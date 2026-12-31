// the rail with the pages, the playlists and the profile, and the corner with mochy's mark, all put together from the pieces the look names

use super::frame::{docked, Places};
use super::{Shell, Tab};
use crate::backend::CollectionId;
use crate::gfx::{Color, Rect, Scene, TextSystem};
use crate::pages::Opened;
use crate::ui::{col, div, icon, id, id_at, image, paint, row, text, text_raw, El, Id, Num, States, Style, Ui};

const NAV_IDS: [&str; 5] = ["nav-home", "nav-library", "nav-local", "nav-downloads", "nav-search"];

// what the rail and the corner hold when a look doesn't say
const RAIL_PIECES: &str = "home library search local downloads / playlists / settings profile";
const CORNER_PIECES: &str = "mark toggle";

pub(super) fn dragged_destination(shell: &Shell, ui: &Ui) -> Option<Id> {
    if !shell.theme.nav_draggable() || shell.settings_ui.open || shell.full_open || !NAV_IDS.iter().any(|name| ui.released_from(id(name))) {
        return None;
    }
    let (x, y) = ui.input.pointer?;
    NAV_IDS.into_iter().map(id).find(|key| ui.rect(*key).is_some_and(|rect| rect.contains(x, y)))
}

fn pieces<'s>(style: &'s Style, otherwise: &'s str) -> &'s str {
    match style.word("content") {
        "" => otherwise,
        "none" => "",
        named => named,
    }
}

// one page the rail leads to, with its glyph filled in while it's the open one
fn page_of(piece: &str) -> Option<(Tab, &'static str, &'static str, [&'static str; 2])> {
    Some(match piece {
        "home" => (Tab::Home, "nav-home", "Home", ["home", "homeFilled"]),
        "library" => (Tab::Library, "nav-library", "Library", ["library", "libraryFilled"]),
        "search" => (Tab::Search, "nav-search", "Search", ["search", "searchFilled"]),
        "local" => (Tab::Local, "nav-local", "Local", ["folder", "folderFilled"]),
        "downloads" => (Tab::Downloads, "nav-downloads", "Downloads", ["download", "download"]),
        _ => return None,
    })
}

// the glyph of the page that's open, for the bar's own way to the pages
pub(super) fn page_glyph(tab: Tab) -> &'static str {
    ["home", "library", "search", "local", "downloads"].iter().filter_map(|piece| page_of(piece)).find(|page| page.0 == tab).map_or("home", |page| page.3[1])
}

pub(super) fn draw(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, places: &Places) {
    let style = &places.styles.rail;
    let docked = docked(style);
    // with no button of its own in the look, the mark is what opens and closes the rail
    shell.mark_toggles = true;
    shell.mark = None;
    // a look can hide its floating rail by fading it out, and then there's nothing to draw or to click
    let shown = !style.hidden() && (docked || (style.num(Num::Opacity, 1.0) > 0.001 && places.rail.w > 1.0));
    if shown {
        if pieces(style, RAIL_PIECES).split_whitespace().any(|s| s == "playlists") {
            let mut lane = places.rail;
            if !docked {
                lane.w -= style.num(Num::PadRight, 0.0);
            }
            ui.scroll_region(id("rail-scroll"), lane);
        }
        let rail = build(shell, ui, scene.scale(), style, places.rail);
        ui.render(scene, text_system, rail, places.rail);
    }
    if !(docked && pieces(style, RAIL_PIECES).contains("mark")) {
        corner(shell, ui, scene, text_system, places);
    }
}

fn build<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, style: &Style, rect: Rect) -> El<'a> {
    let glass = shell.theme.paint_glass(super::module_theme::accent(shell, ""), false);
    let mut rail = col().w_full().h_full().styled(style).w(rect.w).h(rect.h).margin(0.0, 0.0, 0.0, 0.0).clip();
    if let Some(gradient) = style.gradient(shell.page_tint) {
        rail = rail.gradient(gradient);
    }
    if let Some(glass) = glass {
        rail = rail.bg(Color::TRANSPARENT).child(paint(move |p, rect| glass(p.scene, rect)).absolute(Some(0.0), Some(0.0), Some(0.0), Some(0.0)));
    }
    // the open page's item as it was drawn last frame, for looks with a shader of their own behind it
    let selected = NAV_IDS.into_iter().map(id).zip([Tab::Home, Tab::Library, Tab::Local, Tab::Downloads, Tab::Search]).find(|(_, tab)| *tab == shell.tab);
    if let Some(item) = selected.and_then(|(me, _)| ui.rect(me)) {
        rail = rail.child_opt(shell.theme.bar(item.translate(-rect.x, -rect.y)));
    }
    let content = pieces(style, RAIL_PIECES).to_string();
    for (at, group) in content.split('/').enumerate() {
        if at > 0 {
            let line = ui.style(Some(style), "rail-line", None, States::NONE);
            let mut divider = div().no_shrink().styled(&line);
            if rect.h < 620.0 {
                divider = divider.margin(4.0, line.num(Num::MarginRight, 0.0), 4.0, line.num(Num::MarginLeft, 0.0));
            }
            rail = rail.child(divider);
        }
        rail = rail.child(self::group(shell, ui, scale, style, group, rect));
    }
    rail
}

// the pieces between two lines, and the one with the playlists scrolls and takes the room that's left
fn group<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, rail: &Style, names: &str, rect: Rect) -> El<'a> {
    let long = names.split_whitespace().any(|name| name == "playlists");
    if names.split_whitespace().any(|name| name == "mark") {
        let style = ui.style(Some(rail), "rail-corner", None, States::NONE);
        return corner_pieces(shell, ui, &style, names);
    }
    let style = ui.style(Some(rail), if long { "rail-list" } else { "rail-nav" }, None, States::NONE);
    let mut group = col().w_full().styled(&style);
    let compact = rect.h < 620.0;
    if long {
        // Use a zero flex basis. The number of playlists must never move the footer.
        group = group.scroll_y(id("rail-scroll")).h(0.0).grow(1.0).min_h(0.0);
        if rect.w - rail.num(Num::PadLeft, 0.0) - rail.num(Num::PadRight, 0.0) < 66.0 {
            group = group.no_scrollbar();
        }
    } else {
        group = group.no_shrink();
        if compact {
            group = group.gap(2.0);
        }
    }
    for name in names.split_whitespace() {
        if name == "playlists" {
            group = group.children(playlists(shell, ui, scale, &style, rect.h));
        } else {
            if let Some(item) = piece(shell, ui, &style, name) {
                group = group.child(if compact && !long { item.max_h(34.0) } else { item });
            }
        }
    }
    group
}

fn piece<'a>(shell: &mut Shell, ui: &mut Ui, inside: &Style, name: &str) -> Option<El<'a>> {
    if let Some((tab, me, label, glyphs)) = page_of(name) {
        let me = id(me);
        let selected = shell.tab == tab;
        let pose = shell.theme.nav_pose(ui, me, selected, super::settings_prefs::animations_enabled(&shell.settings));
        // dragging along the rail lights the item it would let go on
        let target = shell.theme.nav_draggable() && ui.hovered(me) && NAV_IDS.iter().any(|key| ui.dragging(id(key)));
        let style = ui.style(Some(inside), "rail-item", Some(me), States::SELECTED.when(selected || target));
        let glyph = style.icon(glyphs[selected as usize], 17.0).scale(pose.scale).offset(pose.x, pose.y).opacity(pose.opacity);
        return Some(labelled(ui, &style, me, glyph, crate::i18n::tr_str(label).to_string()));
    }
    match name {
        "liked" => Some(liked(ui, inside)),
        "new" => Some(new_playlist(ui, inside)),
        "settings" => {
            let me = id("rail-settings");
            let style = ui.style(Some(inside), "rail-item", Some(me), States::SELECTED.when(shell.settings_ui.open));
            let glyph = style.icon("settings", 16.0);
            Some(labelled(ui, &style, me, glyph, crate::i18n::tr_str("Settings").to_string()))
        }
        "toggle" => {
            shell.mark_toggles = false;
            let me = id("rail-toggle");
            let style = ui.styled(Some(inside), "rail-item", "toggle", Some(me), States::NONE);
            let glyph = style.icon(toggle_glyph(shell), 17.0);
            Some(labelled(ui, &style, me, glyph, crate::i18n::tr_str("Hide menu").to_string()))
        }
        "profile" => Some(profile(shell, ui, inside)),
        _ => None,
    }
}

// an item with its picture in the middle, and its name beside it in looks that show names
fn labelled<'a>(ui: &mut Ui, style: &Style, me: Id, face: El<'a>, name: String) -> El<'a> {
    let words = ui.style(Some(style), "rail-name", Some(crate::ui::sub(me, 0x90)), States::NONE);
    let item = row().id(me).no_shrink().align_center().styled(style);
    if words.hidden() {
        return item.justify_center().child(face);
    }
    item.child(face.no_shrink()).child(text_raw(name, words.text().lines(1)).styled(&words).grow(1.0).min_w(0.0))
}

fn profile<'a>(shell: &Shell, ui: &mut Ui, inside: &Style) -> El<'a> {
    let me = id("rail-profile");
    let style = ui.style(Some(inside), "rail-item", Some(me), States::NONE);
    let face = ui.style(Some(&style), "rail-profile", None, States::NONE);
    let size = face.num(Num::Width, 30.0);
    let avatar = match shell.profiles.avatar_tex {
        Some(tex) => div().size(size, size).radius(size * 0.5).clip().child(image(tex).w_full().h_full().radius(size * 0.5)),
        None => row().center().styled(&face).size(size, size).radius(size * 0.5).child(icon("profile", size * 0.5, face.color())),
    };
    let name = super::settings_prefs::profile_name(&shell.settings);
    let name = if name.is_empty() { crate::i18n::tr_str("Profile").to_string() } else { name };
    labelled(ui, &style, me, avatar, name)
}

// liked songs, your playlists with the device playlists you put among them, then a new one
fn playlists<'a>(shell: &mut Shell, ui: &mut Ui, scale: f32, inside: &Style, height: f32) -> Vec<El<'a>> {
    let scroll = id("rail-scroll");
    let offset = ui.scroll_offset(scroll);
    let viewport = ui.rect(scroll).map_or(height, |r| r.h);
    let gap = inside.num(Num::Gap, 0.0);
    let top = inside.num(Num::PadTop, 0.0);
    let tile = ui.styled(Some(inside), "rail-item", "playlist", None, States::NONE);
    let stride = (tile.num(Num::Height, 34.0) + gap).max(1.0);
    let fade = |index: usize| {
        let y = top + index as f32 * stride - offset;
        let h = (stride - gap).max(1.0);
        ((y + h).min(viewport) - y.max(0.0)).clamp(0.0, h) / h
    };
    let mut rows = vec![liked(ui, inside).opacity(fade(0))];
    // Keep the layout extent but don't allocate widgets or request artwork for distant rows.
    let (total, entries) = rail_playlists(shell, offset, viewport, stride);
    let first = entries.start;
    let last = entries.end;
    let spacer = |n: usize| div().h((n as f32 * stride - gap).max(0.0)).no_shrink();
    if first > 0 { rows.push(spacer(first)); }
    let showing = shell.route.as_ref().and_then(|r| match &r.opened.id {
        CollectionId::Playlist(id) => Some(id.clone()),
        _ => None,
    });
    let mut to_open = None;
    for i in entries {
        let Some(entry) = rail_playlist(shell, i) else { continue };
        let me = id_at("rail-playlist", i);
        if ui.clicked(me) {
            to_open = Some(Opened { id: CollectionId::Playlist(entry.id.clone()), title: entry.name.clone(), cover: entry.art.clone() });
        }
        if ui.context_clicked(me) {
            super::sheet::open_item(shell, crate::pages::library::playlist_item(&entry.id, &entry.name), me, None);
        }
        let open = showing.as_deref() == Some(entry.id.as_str());
        let row = ui.styled(Some(inside), "rail-item", "playlist", Some(me), States::SELECTED.when(open));
        let cover = ui.style(Some(&row), "rail-cover", None, States::SELECTED.when(open));
        let size = cover.num(Num::Width, 32.0);
        let face = match entry.art.as_deref().and_then(|u| shell.covers(scale).get(u, size, size)) {
            Some(art) => image(art).styled(&cover),
            None => {
                let letter: String = entry.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
                row_box(&cover).child(text(letter, cover.text()))
            }
        };
        rows.push(labelled(ui, &row, me, face.no_shrink(), entry.name).opacity(fade(i + 1)));
    }
    if last < total { rows.push(spacer(total - last)); }
    rows.push(new_playlist(ui, inside).opacity(fade(total + 1)));
    if let Some(opened) = to_open {
        shell.open(opened, None);
    }
    rows
}

fn row_box<'a>(style: &Style) -> El<'a> {
    row().center().no_shrink().styled(style)
}

fn liked<'a>(ui: &mut Ui, inside: &Style) -> El<'a> {
    badge(ui, inside, "rail-liked", "liked", "heartFilled", "Liked songs")
}

fn new_playlist<'a>(ui: &mut Ui, inside: &Style) -> El<'a> {
    badge(ui, inside, "rail-new", "new", "plus", "New playlist")
}

// a glyph on a cover shaped tile, for the two rows that aren't playlists
fn badge<'a>(ui: &mut Ui, inside: &Style, me: &str, class: &'static str, glyph: &'static str, name: &'static str) -> El<'a> {
    let me = id(me);
    let row = ui.styled(Some(inside), "rail-item", class, Some(me), States::NONE);
    let cover = ui.styled(Some(&row), "rail-cover", class, None, States::NONE);
    let face = row_box(&cover).child(cover.icon(glyph, 15.0));
    labelled(ui, &row, me, face, crate::i18n::tr_str(name).to_string())
}

// the mark and the button that shows the rail, which sit over the page wherever the look puts them
fn corner(shell: &mut Shell, ui: &mut Ui, scene: &mut Scene, text_system: &mut TextSystem, places: &Places) {
    let style = ui.part("rail-corner", Some(id("rail-corner")), States::NONE);
    if style.hidden() {
        return;
    }
    let names = pieces(&style, CORNER_PIECES).to_string();
    let corner = corner_pieces(shell, ui, &style, &names);
    let room = Rect::new(style.num(Num::Left, 10.0), style.num(Num::Top, 12.0), style.num(Num::Width, 52.0), (places.main.h - 24.0).max(0.0));
    ui.render(scene, text_system, col().w_full().child(corner), room);
}

fn corner_pieces<'a>(shell: &mut Shell, ui: &mut Ui, style: &Style, names: &str) -> El<'a> {
    let mut corner = col().w_full().no_shrink().styled(style);
    for name in names.split_whitespace() {
        match name {
            "mark" => {
                let me = id("corner-logo");
                let mark = ui.style(Some(style), "rail-mark", Some(me), States::NONE);
                shell.mark = Some(super::launch::Mark { size: mark.num(Num::IconSize, 26.0), color: mark.color() });
                let seen = if shell.mark_is_flying() { 0.0 } else { 1.0 };
                corner = corner.child(row().id(me).center().no_shrink().styled(&mark).child(mark.icon("mochy", 26.0).opacity(seen)));
            }
            "toggle" => {
                let me = id("corner-toggle");
                let toggle = ui.style(Some(style), "rail-toggle", Some(me), States::NONE);
                if toggle.hidden() {
                    continue;
                }
                shell.mark_toggles = false;
                corner = corner.child(row().id(me).center().no_shrink().styled(&toggle).child(toggle.icon(toggle_glyph(shell), 17.0)));
            }
            _ => {}
        }
    }
    corner
}

fn toggle_glyph(shell: &Shell) -> &'static str {
    if shell.sidebar_open { "sidebar" } else { "sidebarExpand" }
}

// one playlist in the rail, its cover or a picked picture, else its first letter
struct RailPlaylist {
    id: String,
    name: String,
    art: Option<String>,
}

fn visible_range(total: usize, offset: f32, viewport: f32, stride: f32) -> std::ops::Range<usize> {
    let first = ((offset / stride) as usize).saturating_sub(3).min(total);
    let end = (((offset + viewport) / stride).ceil() as usize + 2).min(total);
    first..end
}

fn rail_playlists(shell: &Shell, offset: f32, viewport: f32, stride: f32) -> (usize, std::ops::Range<usize>) {
    let total = shell.library.snapshot().map_or(0, |s| s.playlists.len() + s.device_playlists.iter().filter(|p| p.in_my_playlists).count());
    (total, visible_range(total, offset, viewport, stride))
}

fn rail_playlist(shell: &Shell, i: usize) -> Option<RailPlaylist> {
    let snap = shell.library.snapshot()?;
    let p = snap.playlists.get(i).or_else(|| snap.device_playlists.iter().filter(|p| p.in_my_playlists).nth(i - snap.playlists.len()))?;
    let picked = p.cover.as_deref().filter(|c| std::path::Path::new(c).is_absolute() || c.starts_with("https://"));
    Some(RailPlaylist { id: p.id.clone(), name: p.name.clone(), art: picked.map(str::to_string).or_else(|| p.covers.first().cloned()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_playlists_render_only_near_the_viewport() {
        assert_eq!(visible_range(0, 0.0, 200.0, 46.0), 0..0);
        assert_eq!(visible_range(10000, 4600.0, 230.0, 46.0), 97..107);
        assert_eq!(visible_range(10, 460.0, 200.0, 46.0), 7..10);
    }
}
