// songs set to play at a clock time, like an alarm: picked from a song's menu, kept while the app
// is open, and played on their own (with youtube's radio behind them) once the time comes

use super::sheet::head;
use super::Shell;
use crate::gfx::Color;
use crate::theme::{bold, font, MENU, MENU_LIT, MENU_TILE, TEXT, TEXT_SECONDARY};
use crate::ui::{col, icon, id, id_at, row, text, El, Ui};
use crate::widgets::{hover, text_field, TextFieldOpts};
use chrono::{DateTime, Duration as Span, Local, NaiveTime, TimeZone};
use mochy_core::youtube::models::SongItem;
use std::time::Duration;

pub(crate) struct PlayAt {
    pending: Vec<(SongItem, DateTime<Local>)>,
    hour: String,
    minute: String,
}

impl Default for PlayAt {
    fn default() -> Self {
        let next = Local::now() + Span::minutes(10);
        Self { pending: Vec::new(), hour: next.format("%H").to_string(), minute: next.format("%M").to_string() }
    }
}

impl PlayAt {
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    // sets song to play at the next time the clock shows hour:minute, today or else tomorrow
    pub fn set(&mut self, song: SongItem, hour: u32, minute: u32) -> Option<DateTime<Local>> {
        let at = next_clock_time(Local::now(), hour, minute)?;
        self.pending.retain(|(s, _)| s.id != song.id);
        self.pending.push((song, at));
        self.pending.sort_by_key(|(_, when)| *when);
        Some(at)
    }

    pub fn cancel(&mut self, index: usize) {
        if index < self.pending.len() {
            self.pending.remove(index);
        }
    }

    // how long until the soonest song is due, for waking the app up in time
    pub fn next_in(&self) -> Option<Duration> {
        let (_, at) = self.pending.first()?;
        Some((*at - Local::now()).to_std().unwrap_or(Duration::ZERO))
    }

    // the song whose time has come, once
    pub fn take_due(&mut self) -> Option<SongItem> {
        take_due_at(&mut self.pending, Local::now())
    }
}

// the next moment at or after now whose clock reads hour:minute
fn next_clock_time(now: DateTime<Local>, hour: u32, minute: u32) -> Option<DateTime<Local>> {
    let time = NaiveTime::from_hms_opt(hour, minute, 0)?;
    let today = Local.from_local_datetime(&now.date_naive().and_time(time)).earliest()?;
    if today > now {
        return Some(today);
    }
    Local.from_local_datetime(&(now.date_naive() + Span::days(1)).and_time(time)).earliest()
}

fn take_due_at(pending: &mut Vec<(SongItem, DateTime<Local>)>, now: DateTime<Local>) -> Option<SongItem> {
    let at = pending.iter().position(|(_, when)| *when <= now)?;
    Some(pending.remove(at).0)
}

pub(super) fn clicks(shell: &mut Shell, ui: &Ui, song: &SongItem) {
    if ui.clicked(id("sheet-back")) {
        shell.sheet.step_back();
        return;
    }
    for i in 0..shell.play_at.pending.len() {
        if ui.clicked(id_at("pa-cancel", i)) {
            shell.play_at.cancel(i);
            return;
        }
    }
    let (h, m) = (shell.play_at.hour.trim().parse::<u32>().ok(), shell.play_at.minute.trim().parse::<u32>().ok());
    if ui.clicked(id("pa-set")) {
        if let (Some(h), Some(m)) = (h.filter(|h| *h < 24), m.filter(|m| *m < 60)) {
            if let Some(at) = shell.play_at.set(song.clone(), h, m) {
                let day = if at.date_naive() == Local::now().date_naive() { "today" } else { "tomorrow" };
                shell.toast(format!("{} will play {day} at {}.", song.title, at.format("%H:%M")));
                shell.sheet.close();
            }
        }
    }
}

pub(super) fn build<'a>(shell: &mut Shell, ui: &mut Ui, song: &SongItem) -> (Vec<El<'a>>, f32) {
    let opts = |placeholder: &'static str| TextFieldOpts {
        placeholder,
        max_len: 2,
        digits_only: true,
        font_size: 16.0,
        height: 36.0,
        radius: 10.0,
        bg: Some(*MENU),
        ..TextFieldOpts::default()
    };
    let (h_field, _, _) = text_field(ui, id("pa-h"), &mut shell.play_at.hour, opts("00"));
    let (m_field, _, _) = text_field(ui, id("pa-m"), &mut shell.play_at.minute, opts("00"));
    let valid = shell.play_at.hour.trim().parse::<u32>().is_ok_and(|h| h < 24) && shell.play_at.minute.trim().parse::<u32>().is_ok_and(|m| m < 60);
    let set_id = id("pa-set");
    let lit = if valid { hover(ui, set_id) } else { 0.0 };
    let label = if valid {
        format!("Play at {:0>2}:{:0>2}", shell.play_at.hour.trim(), shell.play_at.minute.trim())
    } else {
        "Enter a time".into()
    };
    fn time_col<'a>(field: El<'a>, caption: &'static str) -> El<'a> {
        col().grow(1.0).min_w(0.0).gap(3.0).align_center().child(field).child(text(caption, font(10.5, *TEXT_SECONDARY)))
    }
    let card = col()
        .w_full()
        .pad(11.0, 12.0, 11.0, 12.0)
        .gap(8.0)
        .radius(16.0)
        .bg(*MENU_TILE)
        .child(text(song.title.clone(), bold(12.5, *TEXT).lines(1)))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .align_center()
                .child(time_col(h_field, "Hour (0-23)"))
                .child(text(":", bold(16.0, *TEXT_SECONDARY)).margin(0.0, 0.0, 12.0, 0.0))
                .child(time_col(m_field, "Minute")),
        )
        .child(
            row()
                .id(set_id)
                .w_full()
                .h(34.0)
                .radius(12.0)
                .center()
                .bg(if valid { Color::WHITE.with_alpha(0.9 + 0.1 * lit) } else { Color::WHITE.with_alpha(0.08) })
                .child(text(label, bold(12.5, if valid { Color::BLACK } else { *TEXT_SECONDARY }))),
        );
    let mut body = vec![head(ui, "Play at a time"), card];
    let mut est = 20.0 + 40.0 + 130.0;
    if !shell.play_at.pending.is_empty() {
        let mut list = col().w_full().gap(2.0).pad(6.0, 6.0, 6.0, 6.0).radius(16.0).bg(*MENU_TILE).child(text("Set to play", bold(12.0, *TEXT_SECONDARY)).margin(4.0, 6.0, 4.0, 6.0));
        for (i, (s, at)) in shell.play_at.pending.iter().enumerate() {
            let cancel = id_at("pa-cancel", i);
            let cancel_lit = hover(ui, cancel);
            list = list.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .align_center()
                    .pad(6.0, 6.0, 6.0, 8.0)
                    .child(text(at.format("%H:%M").to_string(), bold(13.0, *TEXT)))
                    .child(text(s.title.clone(), font(13.0, *TEXT_SECONDARY).lines(1)).min_w(0.0).grow(1.0))
                    .child(row().id(cancel).p(6.0).radius(8.0).bg(MENU_LIT.with_alpha(cancel_lit)).child(icon("close", 12.0, Color::hex(0xff8a80)))),
            );
            est += 34.0;
        }
        body.push(list);
        est += 30.0;
    }
    (body, est)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> SongItem {
        SongItem { id: id.into(), title: id.into(), artists: vec![], album: None, duration: None, thumbnail: String::new(), explicit: false, music_video_type: None, source: None }
    }

    #[test]
    fn a_time_already_gone_today_means_tomorrow() {
        let now = Local.with_ymd_and_hms(2026, 12, 31, 14, 30, 0).unwrap();
        assert_eq!(next_clock_time(now, 15, 0).unwrap(), Local.with_ymd_and_hms(2026, 12, 31, 15, 0, 0).unwrap());
        assert_eq!(next_clock_time(now, 9, 5).unwrap(), Local.with_ymd_and_hms(2027, 1, 1, 9, 5, 0).unwrap());
        assert_eq!(next_clock_time(now, 14, 30).unwrap(), Local.with_ymd_and_hms(2027, 1, 1, 14, 30, 0).unwrap());
        assert!(next_clock_time(now, 24, 0).is_none());
    }

    #[test]
    fn a_due_song_comes_out_once_and_in_time_order() {
        let now = Local.with_ymd_and_hms(2026, 12, 31, 14, 30, 0).unwrap();
        let mut pending = vec![(song("a"), now - Span::minutes(1)), (song("b"), now + Span::minutes(5))];
        assert_eq!(take_due_at(&mut pending, now).map(|s| s.id), Some("a".into()));
        assert_eq!(take_due_at(&mut pending, now).map(|s| s.id), None);
        assert_eq!(take_due_at(&mut pending, now + Span::minutes(5)).map(|s| s.id), Some("b".into()));
    }
}
