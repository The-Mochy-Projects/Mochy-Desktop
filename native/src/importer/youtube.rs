// the signed in youtube account, keeping the library in step with it and putting playlists on it

use super::parts::{action_row, counted, line, note, plain_card};
use super::service::signed_in_as;
use super::Around;
use crate::i18n::{tr, tr_str};
use crate::imports::{Ask, Syncing};
use crate::shell::settings::{action_pill, light_badge, section_title, toggle_row};
use crate::ui::{id, id_at, El, Ui};
use mochy_core::import::account::Service;
use mochy_core::library::PlaylistSummary;
use mochy_core::youtube::sync::Moved;

const MINUTE: i64 = 60_000;

pub(super) fn page<'a>(ui: &mut Ui, around: &mut Around<'_>) -> Vec<El<'a>> {
    presses(ui, around);
    let state = around.state;
    let account = &state.youtube;
    let badge = light_badge("youtube");
    let who = line(ui, id("imp-account"), badge, signed_in_as(account.name.as_ref(), Service::YouTube), account.handle.clone(), None);
    let pick = action_row(ui, id("imp-pick"), "playlistAdd", tr_str("Choose playlists to import").into(), None);
    let leave = action_row(ui, id("imp-sign-out"), "close", tr_str("Sign out").into(), Some(tr_str("Everything already in your library stays").into()));

    let (on_launch, _) = toggle_row(ui, id("imp-on-launch"), Some("update"), "Sync when Mochy opens", account.on_launch);
    let now = action_row(ui, id("imp-sync"), "repeat", tr_str("Sync now").into(), Some(sync_line(&state.syncing, account.last)));
    let about = "Songs you like or unlike in one place change in the other too. Playlists you imported from YouTube Music get new songs from both sides, and nobody's playlist is ever deleted there.";

    let mut page = vec![
        plain_card().child(who).child(pick).child(leave),
        section_title("Keep in sync"),
        plain_card().child(on_launch).child(now),
        note(tr_str(about).into()),
    ];
    let only_here: Vec<(usize, &PlaylistSummary)> = around.own.iter().enumerate().filter(|(_, list)| !list.on_youtube && !list.song_ids.is_empty()).collect();
    if !only_here.is_empty() {
        let is_busy = state.syncing == Syncing::Running;
        let rows: Vec<_> = only_here.into_iter().map(|(i, list)| upload_row(ui, i, list, is_busy)).collect();
        page.push(section_title("Put playlists on YouTube Music"));
        page.push(plain_card().children(rows));
        page.push(note(tr_str("Each one gets a private copy on your account. After that, changes go to both.").into()));
    }
    page
}

fn presses(ui: &mut Ui, around: &mut Around<'_>) {
    let asks = [
        ("imp-pick", Ask::ChooseFromYouTube),
        ("imp-sign-out", Ask::SignOut),
        ("imp-on-launch", Ask::SyncOnLaunch(!around.state.youtube.on_launch)),
        ("imp-sync", Ask::SyncNow),
    ];
    around.asks.extend(asks.into_iter().filter(|(me, _)| ui.clicked(id(me))).map(|(_, ask)| ask));
    let put = around.own.iter().enumerate().filter(|(i, _)| ui.clicked(id_at("imp-put", *i))).map(|(_, list)| Ask::PutOnYouTube(list.id.clone()));
    around.asks.extend(put);
}

fn upload_row<'a>(ui: &mut Ui, index: usize, list: &PlaylistSummary, is_busy: bool) -> El<'a> {
    let put = action_pill(ui, id_at("imp-put", index), "Put it there", false, false).opacity(if is_busy { 0.45 } else { 1.0 });
    let songs = counted(list.song_ids.len(), "1 song", "{n} songs");
    line(ui, id_at("imp-own", index), light_badge("queueMusic"), list.name.clone(), Some(songs), Some(put))
}

fn sync_line(syncing: &Syncing, last: i64) -> String {
    match syncing {
        Syncing::Running => tr_str("Syncing…").into(),
        Syncing::Failed(message) => tr(message.clone().into()).into_owned(),
        Syncing::Done(moved) => moved_line(moved),
        Syncing::Idle => last_synced(last),
    }
}

fn moved_line(moved: &Moved) -> String {
    let changes = if moved.to_here + moved.to_youtube == 0 {
        tr_str("Both sides are the same").to_string()
    } else {
        tr(format!("{} changes here, {} on YouTube Music", moved.to_here, moved.to_youtube).into()).into_owned()
    };
    if moved.skipped.is_empty() {
        return changes;
    }
    format!("{changes}\n{}", tr(format!("Couldn't sync {}", moved.skipped.join(", ")).into()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64)
}

// how long ago the last sync was, in words
pub(crate) fn last_synced(last: i64) -> String {
    if last == 0 {
        return tr_str("Not synced yet").into();
    }
    synced_ago(now_ms() - last)
}

fn synced_ago(ago: i64) -> String {
    let minutes = ago / MINUTE;
    match minutes {
        ..=0 => tr_str("Last synced just now").into(),
        1..=59 => counted(minutes as usize, "Last synced 1 minute ago", "Last synced {n} minutes ago"),
        60..=1439 => counted((minutes / 60) as usize, "Last synced 1 hour ago", "Last synced {n} hours ago"),
        _ => counted((minutes / 1440) as usize, "Last synced 1 day ago", "Last synced {n} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_sync_is_told_in_the_biggest_unit() {
        assert_eq!(synced_ago(20_000), "Last synced just now");
        assert_eq!(synced_ago(MINUTE), "Last synced 1 minute ago");
        assert_eq!(synced_ago(150 * MINUTE), "Last synced 2 hours ago");
        assert_eq!(synced_ago(72 * 60 * MINUTE), "Last synced 3 days ago");
    }

    #[test]
    fn a_quiet_sync_says_nothing_changed() {
        assert_eq!(moved_line(&Moved::default()), "Both sides are the same");
        let moved = Moved { to_here: 2, to_youtube: 5, skipped: vec!["Gym".into()] };
        assert_eq!(moved_line(&moved), "2 changes here, 5 on YouTube Music\nCouldn't sync Gym");
    }
}
