// what's playing and what's next, picking a song, youtube's radio behind it, endless autoplay, the next song fetched early for gapless and crossfade, and what to do when a song won't play

use super::alert::{Alert, AlertAction};
use super::settings_prefs::{animated_covers_enabled, autoplay_enabled, canvas_high_quality, crossfade_secs, high_quality_stream, pref_bool, pref_f32, yt_video_enabled};
use super::{LyricsState, Shell};
use crate::backend::Playable;
use mochy_core::library::PlayerSession;
use mochy_core::link::RemoteView;
use mochy_core::youtube::models::{NextResult, SongItem, YTItem};
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, TryRecvError};

// pressing previous this far into a song starts it over instead of going back a song
const RESTART_AFTER: f64 = 3.0;

// repeat state: 0=off, 1=repeat one, 2=repeat all
pub(super) const REPEAT_OFF: u8 = 0;
pub(super) const REPEAT_ONE: u8 = 1;
pub(super) const REPEAT_ALL: u8 = 2;

pub(super) fn repeat_label(mode: u8) -> &'static str {
    match mode {
        REPEAT_ONE => "Repeat current song",
        REPEAT_ALL => "Repeat queue",
        _ => "Repeat off",
    }
}

fn next_repeat(mode: u8) -> u8 {
    match mode {
        REPEAT_OFF => REPEAT_ALL,
        REPEAT_ALL => REPEAT_ONE,
        _ => REPEAT_OFF,
    }
}

fn repeat_queue_index(index: usize, count: usize) -> Option<usize> {
    (index < count).then(|| if index + 1 < count { index + 1 } else { 0 })
}

#[cfg(test)]
mod repeat_tests {
    use super::*;

    #[test]
    fn cycles_in_android_order_and_wraps_only_at_the_end() {
        assert_eq!(next_repeat(REPEAT_OFF), REPEAT_ALL);
        assert_eq!(next_repeat(REPEAT_ALL), REPEAT_ONE);
        assert_eq!(next_repeat(REPEAT_ONE), REPEAT_OFF);
        assert_eq!(repeat_queue_index(0, 3), Some(1));
        assert_eq!(repeat_queue_index(1, 3), Some(2));
        assert_eq!(repeat_queue_index(2, 3), Some(0));
        assert_eq!(repeat_queue_index(0, 1), Some(0));
        assert_eq!(repeat_queue_index(0, 0), None);
    }
}

// the next song's stream is asked for this long before the current one ends (plus the crossfade)
const PREFETCH_LEAD: f64 = 30.0;

// autoplay keeps at least this many songs waiting after the one playing
const AUTOPLAY_AHEAD: usize = 3;

// autoplay gives up after this many answers in a row brought nothing new
const AUTOPLAY_MISSES: u8 = 3;

// songs that may fail one after another before playback stops instead of skipping on, the same limit as the phone
const FAILURES_BEFORE_STOP: u8 = 3;

// from this many failures in a row it's likely the speaker or the connection and not the songs, so both start fresh
const FAILURES_BEFORE_FRESH_START: u8 = 2;

// a song still waiting on its link gets at least this long, since the backend gives up by itself a little sooner and says why
const LINK_WAIT_SECS: f32 = 40.0;

// a song that played this far proves the speaker and the connection work again
const PLAYING_AGAIN_SECS: f64 = 2.0;

// a song that stops this far in is picked up from where it was, before that there's nothing worth keeping
const MIDWAY_SECS: f64 = 0.5;

// times in a row a song may be picked up again before it's skipped, so one that always stops doesn't hold up the queue forever
const RESUMES_IN_A_ROW: u8 = 2;

// a song that played on this long after being picked up is fine again, so an hour long mix isn't skipped for a few drops far apart
const STEADY_SECS: f64 = 20.0;

// the wait before picking it up a second time, with no connection at all the first try fails at once and the wi-fi needs a moment to come back
const RESUME_WAIT_SECS: f32 = 10.0;

// how often the queue and the playhead are written down while a song plays, for "Save last state"
const SESSION_SAVE_SECS: f32 = 10.0;

// youtube's radio for a song, and where its next page starts
#[derive(Clone, Default)]
pub(crate) struct Radio {
    pub seed: String,
    pub continuation: Option<String>,
}

// what autoplay and the stream requests are waiting on
#[derive(Default)]
pub(crate) struct PlayQueue {
    // song ids whose stream was asked for, the one to play now and the one fetched early to follow it
    pub want_now: Option<String>,
    pub want_next: Option<String>,
    // the song the player has been handed to follow on by itself
    pub queued_id: Option<String>,
    pub radio: Option<Radio>,
    pub more_pending: bool,
    // the queue ran out while more were on their way, so the first new one plays as soon as it lands
    pub resume_on_more: bool,
    pub misses: u8,
    // where the playhead and the download last moved and when, to notice a song that silently stopped
    pub stall: Option<(f64, u64, f32)>,
    // times in a row the current song was picked up again after its download stopped, the second it was last picked up from, and when the next try is due while it waits for one
    pub resumes: u8,
    pub resumed_at: f64,
    pub resume_due: Option<f32>,
    // songs that failed one after another, back to zero once one really plays
    pub failures: u8,
    // the song restored from last time (or picked up again partway) and the second to start it from once its stream lands
    pub seek_on_load: Option<(String, f64)>,
    pub handoff: Option<String>,
    pub handoff_staged: bool,
    pub handoff_error: Option<String>,
    pub handoff_finished: bool,
    pub handoff_seek: Option<(Receiver<bool>, bool)>,
    // what was last written down for "Save last state": song, index, queue length and paused, and when
    pub saved: Option<(String, usize, usize, bool)>,
    pub saved_at: f32,
}

impl PlayQueue {
    // true when a song that stopped at this second gets another try from there, counting it, and false when it should be given up on
    fn take_resume(&mut self, at: f64, fully_downloaded: bool) -> bool {
        let again = at >= MIDWAY_SECS && !fully_downloaded && self.resumes < RESUMES_IN_A_ROW;
        if again {
            self.resumes += 1;
            self.resumed_at = at;
        }
        again
    }

    // a song that got well past where it was picked up has all its tries back
    fn played_on_to(&mut self, at: f64) {
        if at - self.resumed_at > STEADY_SECS {
            self.resumes = 0;
        }
    }

    // seconds since the playhead or the download last moved, a song still being fetched up to the second it's picked up from isn't stuck
    fn stuck_for(&mut self, at: f64, downloaded: u64, now: f32) -> f32 {
        match self.stall {
            Some((was, had, since)) if (at - was).abs() < 0.01 && had == downloaded => now - since,
            _ => {
                self.stall = Some((at, downloaded, now));
                0.0
            }
        }
    }
}

#[cfg(test)]
mod resume_tests {
    use super::*;

    #[test]
    fn a_song_cut_partway_gets_a_few_tries_and_then_is_given_up_on() {
        let mut play = PlayQueue::default();
        for _ in 0..RESUMES_IN_A_ROW {
            assert!(play.take_resume(93.0, false));
        }
        assert!(!play.take_resume(93.0, false));
    }

    #[test]
    fn a_long_song_survives_any_number_of_drops_far_apart() {
        let mut play = PlayQueue::default();
        for drop in 1..=10 {
            let at = drop as f64 * 600.0;
            play.played_on_to(at);
            assert!(play.take_resume(at, false));
        }
        play.played_on_to(6001.0);
        assert!(play.take_resume(6001.0, false));
        play.played_on_to(6002.0);
        assert!(!play.take_resume(6002.0, false));
    }

    #[test]
    fn a_song_that_never_started_or_is_all_here_is_not_picked_up() {
        let mut play = PlayQueue::default();
        assert!(!play.take_resume(0.0, false));
        assert!(!play.take_resume(93.0, true));
        assert_eq!(play.resumes, 0);
    }

    #[test]
    fn a_download_still_moving_is_not_stuck() {
        let mut play = PlayQueue::default();
        assert_eq!(play.stuck_for(93.0, 100, 0.0), 0.0);
        assert_eq!(play.stuck_for(93.0, 100, 11.0), 11.0);
        assert_eq!(play.stuck_for(93.0, 200, 12.0), 0.0);
        assert_eq!(play.stuck_for(93.0, 200, 20.0), 8.0);
        assert_eq!(play.stuck_for(93.5, 200, 21.0), 0.0);
    }
}

impl Shell {
    // plays a song on its own (or sends it to the remote device when steering one), and youtube's radio fills the queue behind it once it arrives
    pub fn pick(&mut self, song: SongItem) {
        if let Some(name) = self.steering_remote_name() {
            self.backend.link_remote_play(vec![song], 0, 0.0, "replace", None);
            self.toast(format!("Playing on {name}."));
            return;
        }
        self.backend.next(&song.id);
        self.play.radio = Some(Radio { seed: song.id.clone(), continuation: None });
        self.play.more_pending = true;
        self.play.misses = 0;
        self.unshuffled = None;
        self.queue = vec![song];
        self.play_index(0);
    }

    // the first song on the home page for snapshots and checks that want something playing, false when the feed has none
    pub fn pick_first(&mut self) -> bool {
        let crate::pages::home::Feed::Ready(page) = &self.home.feed else { return false };
        let first = page.sections.iter().flat_map(|s| s.items.iter()).find_map(|i| match i {
            YTItem::Song(s) => Some(s.clone()),
            _ => None,
        });
        match first {
            Some(song) => {
                self.pick(song);
                true
            }
            None => false,
        }
    }

    // plays a whole list from one of its songs (or hands it to the remote device when steering one)
    pub(crate) fn play_list(&mut self, songs: Vec<SongItem>, index: usize) {
        if songs.is_empty() {
            return;
        }
        if let Some(name) = self.steering_remote_name() {
            let idx = index.min(songs.len() - 1);
            self.backend.link_remote_play(songs, idx, 0.0, "replace", None);
            self.toast(format!("Playing on {name}."));
            return;
        }
        self.play_list_local(songs, index);
    }

    // plays a list directly on this computer (used locally and when a paired phone steers this computer)
    pub(crate) fn play_list_local(&mut self, songs: Vec<SongItem>, index: usize) {
        self.play_list_here(songs, index, None);
    }

    pub(crate) fn play_list_here(&mut self, songs: Vec<SongItem>, index: usize, transfer: Option<(String, bool)>) {
        if songs.is_empty() {
            return;
        }
        let keep_shuffle = pref_bool(&self.settings, &["playback", "persistentShuffle"], false);
        self.unshuffled = None;
        if !keep_shuffle {
            self.shuffle = false;
        }
        // a list carries its own order, and autoplay seeds a radio from its last song once it runs low
        self.play.radio = None;
        self.play.more_pending = false;
        self.play.misses = 0;
        self.queue = songs;
        let transferring = transfer.is_some();
        self.start_index_with_handoff(index.min(self.queue.len() - 1), false, transfer);
        if !transferring && keep_shuffle && self.shuffle {
            self.unshuffled = Some(self.queue.clone());
            self.shuffle_rest();
        }
    }

    // the song menu's play next puts the song right after the one playing, in the shuffled order and the original one alike
    pub(crate) fn play_next(&mut self, song: SongItem) {
        // the steered phone's queue is the one on screen, so the song goes there
        if self.steer.is_some() {
            return self.backend.link_remote_play(vec![song], 0, 0.0, "next", None);
        }
        let at = (self.index + 1).min(self.queue.len());
        self.queue.insert(at, song.clone());
        if let Some(original) = self.unshuffled.as_mut() {
            original.push(song);
        }
    }

    pub(crate) fn add_to_queue(&mut self, song: SongItem) {
        if self.steer.is_some() {
            return self.backend.link_remote_play(vec![song], 0, 0.0, "queue", None);
        }
        self.queue.push(song.clone());
        if let Some(original) = self.unshuffled.as_mut() {
            original.push(song);
        }
    }

    // moves a song that's still to come to another spot after the playing one, and turning shuffle off still brings back the order it had
    pub(crate) fn move_in_queue(&mut self, from: usize, to: usize) {
        // the phone has no way to be told a new order, so its queue stays as it is
        if self.steer.is_some() {
            return;
        }
        let after = self.index + 1;
        if from == to || from < after || to < after || from >= self.queue.len() || to >= self.queue.len() {
            return;
        }
        let song = self.queue.remove(from);
        self.queue.insert(to, song);
    }

    // forgets what already played, so the playing song sits at the top
    pub(crate) fn clear_history(&mut self) {
        if self.index == 0 || self.steer.is_some() {
            return;
        }
        let played: Vec<SongItem> = self.queue.drain(..self.index).collect();
        self.index = 0;
        if let Some(original) = self.unshuffled.as_mut() {
            for song in &played {
                if let Some(spot) = original.iter().position(|s| s.id == song.id) {
                    original.remove(spot);
                }
            }
        }
    }

    // takes a song out of what plays, the playing one stays put, and a song already fetched to fade in is dropped by prefetch_next on its own
    pub(crate) fn remove_from_queue(&mut self, at: usize) {
        if let Some(steer) = self.steer.as_ref() {
            if let Some(spot) = steer.spot(at) {
                self.backend.link_remote_queue("remove", spot);
            }
            return;
        }
        if at >= self.queue.len() || at == self.index {
            return;
        }
        let gone = self.queue.remove(at);
        if at < self.index {
            self.index -= 1;
        }
        if let Some(original) = self.unshuffled.as_mut() {
            if let Some(spot) = original.iter().position(|s| s.id == gone.id) {
                original.remove(spot);
            }
        }
    }

    // youtube's radio for the playing song takes over everything after it, and the song itself plays on undisturbed
    pub(crate) fn start_radio(&mut self) {
        let Some(song) = self.current.clone() else { return };
        if self.steer.is_some() {
            return self.pick(song);
        }
        self.backend.next(&song.id);
        self.play.radio = Some(Radio { seed: song.id.clone(), continuation: None });
        self.play.more_pending = true;
        self.play.misses = 0;
        self.unshuffled = None;
        self.queue = vec![song];
        self.index = 0;
    }

    // shuffles what's after the current song so it keeps playing, and turning it off puts the queue back in order
    pub(crate) fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle {
            return;
        }
        // the steered phone shuffles its own queue, and the button shows its answer
        if self.steer.is_some() {
            self.shuffle = on;
            return self.backend.link_remote_set("shuffle", serde_json::json!(on));
        }
        self.shuffle = on;
        if on {
            self.unshuffled = Some(self.queue.clone());
            self.shuffle_rest();
        } else if let Some(original) = self.unshuffled.take() {
            let playing = self.current.as_ref().map(|s| s.id.clone());
            self.index = original.iter().position(|s| Some(&s.id) == playing.as_ref()).unwrap_or(0);
            self.queue = original;
        }
    }

    // the one song over and over or not, here or on the steered phone
    pub(crate) fn toggle_repeat(&mut self) {
        self.set_repeat(next_repeat(self.repeat));
    }

    pub(super) fn set_repeat(&mut self, repeat: u8) {
        self.repeat = repeat;
        if self.steer.is_some() {
            return self.backend.link_remote_set("repeat", serde_json::json!(self.repeat));
        }
        super::settings_prefs::set_pref(&mut self.settings, &["playback", "repeat"], serde_json::json!(repeat));
        self.backend.update_settings(self.settings.clone());
        self.push_player_mirror(true);
        self.toast(repeat_label(repeat).into());
    }

    pub(super) fn shuffle_rest(&mut self) {
        if self.queue.len() <= self.index + 2 {
            return;
        }
        // a small xorshift seeded from the clock, nothing here needs better randomness than a shuffle button
        let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x9e37_79b9, |d| d.as_nanos() as u64) | 1;
        let rest = &mut self.queue[self.index + 1..];
        for i in (1..rest.len()).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            rest.swap(i, (seed % (i as u64 + 1)) as usize);
        }
    }

    pub(crate) fn play_index(&mut self, index: usize) {
        self.start_index(index, false);
    }

    // fresh asks youtube for a new link instead of the one it gave last time, for a retry
    fn start_index(&mut self, index: usize, fresh: bool) {
        self.start_index_with_handoff(index, fresh, None);
    }

    fn start_index_with_handoff(&mut self, index: usize, fresh: bool, transfer: Option<(String, bool)>) {
        let Some(song) = self.queue.get(index).cloned() else { return };
        let tag = transfer.as_ref().map(|(token, _)| token.clone());
        self.play.handoff_staged = transfer.is_some_and(|(_, staged)| staged);
        self.play.handoff_error = None;
        self.play.handoff_finished = false;
        self.play.handoff_seek = None;
        self.player.mute_transfer(self.play.handoff_staged);
        if self.play.seek_on_load.as_ref().is_some_and(|(id, _)| *id != song.id) {
            self.play.seek_on_load = None;
        }
        if self.alert_song.take().is_some() {
            self.alert = None;
        }
        self.index = index;
        self.reported = None;
        self.play.stall = None;
        // a song already handed to the player for the crossfade starts straight from what it has
        let promoted = tag.is_none() && !fresh && self.play.queued_id.as_deref() == Some(song.id.as_str()) && self.player.play_queued();
        if !promoted {
            self.player.stop();
            self.player.clear_error();
            if tag.is_none() && !fresh && self.play.want_next.as_deref() == Some(song.id.as_str()) {
                // its stream is already on the way, so it plays as soon as it lands
                self.play.want_next = None;
            } else {
                self.backend.stream_for_handoff(&song, high_quality_stream(&self.settings), fresh, tag.clone());
            }
            self.play.want_now = Some(song.id.clone());
        }
        self.play.queued_id = None;
        self.begin_song(song);
        self.play.handoff = tag;
    }

    // everything that follows a new song, whether it was picked or the speaker moved on to it by itself
    fn begin_song(&mut self, song: SongItem) {
        self.play.handoff = None;
        self.play.resumes = 0;
        self.play.resume_due = None;
        self.translated_lyrics = None;
        // stop the old song's video decoders right away so background track skips never leave worker threads running
        if let Some(mut old) = self.canvas.take() {
            self.retired_images.extend(old.stop_and_take_textures());
        }
        if let Some(mut old) = self.yt_video.take() {
            self.retired_images.extend(old.stop_and_take_textures());
        }
        self.canvas_image = None;
        self.canvas_bg = None;
        self.yt_video_image = None;
        self.yt_ambient.reset();
        if self.hidden {
            self.lyrics = LyricsState::Nothing;
        } else {
            // an unfocused window can still be visible on another monitor, so fetch lyrics right away
            self.lyrics = LyricsState::Finding;
            self.backend.lyrics(song.clone(), crate::backend::LyricsPick::Usual);
        }
        if self.hidden || self.restricted {
            // defer video fetches until the window comes back so background playback stays tiny
            self.bg_media_pending = true;
        } else {
            self.bg_media_pending = false;
            let hq = canvas_high_quality(&self.settings);
            if animated_covers_enabled(&self.settings) {
                self.backend.canvas(song.clone(), hq);
            }
            if yt_video_enabled(&self.settings) {
                self.backend.video_stream(song.clone(), hq);
            }
        }
        self.lyrics_source = None;
        if let Some((done, started, heard)) = self.integrations.take_listen() {
            self.backend.record_listen(done, started, heard);
        }
        self.integrations.song_started(&song, self.clock_at);
        self.backend.record_play(song.clone(), self.integrations.started_ms());
        self.current = Some(song);
        self.push_player_mirror(true);
    }

    pub fn toggle_play(&mut self) {
        if self.steered().is_some() {
            return self.backend.link_remote_command("toggle", None);
        }
        if self.playing() {
            self.pause_playback();
        } else {
            self.resume_or_retry();
        }
    }

    // starts playback without ever pausing it, for media keys and mpris, here or on the steered phone
    pub fn resume_or_retry(&mut self) {
        if let Some(playing) = self.steered().map(|r| r.playing) {
            if !playing {
                self.backend.link_remote_command("toggle", None);
            }
            return;
        }
        if self.current.is_none() {
            return;
        }
        // after a song failed or stopped nothing is loaded, so play tries it again
        if !self.player.has_song() && self.play.want_now.is_none() {
            self.start_index(self.index, true);
            return;
        }
        if self.player.paused() {
            self.player.set_paused(false);
            self.push_player_mirror(true);
        }
    }

    // pauses without ever starting playback, for media keys and mpris, here or on the steered phone
    pub fn pause_playback(&mut self) {
        if let Some(playing) = self.steered().map(|r| r.playing) {
            if playing {
                self.backend.link_remote_command("toggle", None);
            }
            return;
        }
        if self.current.is_none() || self.player.paused() {
            return;
        }
        self.player.set_paused(true);
        self.push_player_mirror(true);
    }

    // unloads the song but keeps the queue, so play starts it again from the top, and a steered phone only pauses
    pub fn stop_playback(&mut self) {
        if self.steered().is_some() {
            return self.pause_playback();
        }
        if self.current.is_none() && !self.player.has_song() && self.play.want_now.is_none() {
            return;
        }
        self.player.stop();
        self.play.want_now = None;
        self.play.want_next = None;
        self.play.queued_id = None;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.clear_mpris_seek_hold();
        self.push_player_mirror(true);
    }

    // whether next has somewhere to go, a later song in the queue or radio filling in after the last one
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub fn can_go_next(&self) -> bool {
        self.index + 1 < self.queue.len() || self.repeat == REPEAT_ALL || self.autoplay_here()
    }

    fn autoplay_here(&self) -> bool {
        autoplay_enabled(&self.settings)
            && self.current.as_ref().is_some_and(|song| song.source.as_deref() != Some(crate::downloads::SOURCE))
    }

    pub fn next(&mut self) {
        if self.steered().is_some() {
            return self.backend.link_remote_command("next", None);
        }
        if self.index + 1 < self.queue.len() {
            self.play_index(self.index + 1);
        } else if self.repeat == REPEAT_ALL {
            // Wrap to first song in queue
            self.play_index(0);
        } else if self.autoplay_here() {
            self.play.resume_on_more = true;
            self.ask_more();
        }
    }

    pub fn previous(&mut self) {
        if self.steered().is_some() {
            return self.backend.link_remote_command("previous", None);
        }
        if self.player.position() > RESTART_AFTER || self.index == 0 {
            self.seek_here(0.0);
        } else {
            self.play_index(self.index - 1);
        }
    }

    pub fn playing(&self) -> bool {
        if let Some(remote) = self.steered() {
            return remote.playing;
        }
        self.current.is_some() && !self.player.paused() && (self.player.has_song() || self.play.want_now.is_some())
    }

    // a song picked here is still on its way, and never after a stop or while a phone is steered, or the pill would redraw every frame forever
    pub(crate) fn buffering(&self) -> bool {
        if self.current.is_none() || self.steered().is_some() || self.player.error().is_some() {
            return false;
        }
        self.player.buffering() || (!self.player.has_song() && self.play.want_now.is_some())
    }

    // the phone this computer steers, while the player shows it
    pub(crate) fn steered(&self) -> Option<&RemoteView> {
        self.steer.as_ref()?;
        self.link_state.as_ref()?.remote.as_ref()
    }

    // where the song the player shows has got to, this computer's or the steered phone's
    pub(crate) fn position(&self) -> f64 {
        if let Some(at) = self.restored_at() {
            return at;
        }
        self.steered().map_or_else(|| self.player.position(), super::steer::position)
    }

    pub(crate) fn duration(&self) -> f64 {
        if self.restored_at().is_some() {
            return self.current.as_ref().and_then(|s| s.duration).map_or(0.0, |d| d as f64);
        }
        self.steered().map_or_else(|| self.player.duration(), |r| r.duration)
    }

    pub(crate) fn seek(&mut self, to: f64) {
        if self.steered().is_some() {
            return self.backend.link_remote_command("seek", Some(to));
        }
        self.seek_here(to);
    }

    // moves this computer's own player, kept inside the song, and tells mpris so its clock jumps too
    pub(crate) fn seek_here(&mut self, to: f64) {
        // nothing is loaded while a song waits to be picked up, so it starts from the new second once it is
        let waiting = self.restored_at().is_some();
        let dur = if waiting { self.duration() } else { self.player.duration() };
        let target = if dur > 0.0 { to.clamp(0.0, dur) } else { to.max(0.0) };
        if waiting {
            if let Some((_, at)) = &mut self.play.seek_on_load {
                *at = target;
            }
        }
        self.player.seek(target);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.note_mpris_seek(target);
    }

    // a click on a queue row plays that song, here or on the steered phone
    pub(crate) fn play_queued(&mut self, row: usize) {
        match self.steer.as_ref() {
            Some(steer) => {
                if let Some(spot) = steer.spot(row) {
                    self.backend.link_remote_queue("jump", spot);
                }
            }
            None => self.play_index(row),
        }
    }

    pub(crate) fn accept_stream(&mut self, song_id: String, handoff: Option<String>, result: Result<Playable, String>) {
        let expected = self.play.handoff.as_ref().filter(|_| !self.play.handoff_finished);
        if handoff.as_ref() != expected && (handoff.is_some() || self.play.want_now.as_deref() == Some(song_id.as_str())) {
            return;
        }
        let listed = |shell: &Shell| shell.queue.iter().find(|s| s.id == song_id).and_then(|s| s.duration).map(|d| d as f64);
        if self.play.want_now.as_deref() == Some(song_id.as_str()) {
            self.play.want_now = None;
            match result {
                Ok(song) => {
                    let loudness = if self.settings.normalize_volume { song.loudness_db } else { None };
                    let duration = song.duration.or(listed(self)).unwrap_or(0.0);
                    self.stream_meta = Some(song.meta);
                    let at = self.play.seek_on_load.take_if(|(id, _)| *id == song_id).map_or(0.0, |(_, at)| at);
                    // a song paused while it was being picked up again stays paused
                    let paused = self.play.resumes > 0 && self.player.paused();
                    self.player.load_at(song.buffer, duration, loudness, at);
                    if paused {
                        self.player.set_paused(true);
                    }
                    // the stall clock starts over now the song is here, so the wait for its link isn't counted twice
                    self.play.stall = None;
                }
                Err(message) if handoff.is_some() => {
                    self.play.handoff_error = Some(message);
                    self.push_player_mirror(true);
                }
                // no link while picking a song up again is most likely the same connection still being down
                Err(message) => {
                    if self.play.resumes == 0 || !self.resume_song(&message) {
                        self.playback_failed(message);
                    }
                }
            }
            return;
        }
        if self.play.want_next.as_deref() == Some(song_id.as_str()) {
            self.play.want_next = None;
            let still_next = self.queue.get(self.index + 1).is_some_and(|s| s.id == song_id);
            if let (Ok(song), true, true) = (result, still_next, self.repeat == REPEAT_OFF) {
                let loudness = if self.settings.normalize_volume { song.loudness_db } else { None };
                let duration = song.duration.or(listed(self)).unwrap_or(0.0);
                self.queued_stream_meta = Some(song.meta);
                self.player.queue_next(song.buffer, duration, loudness);
                self.play.queued_id = Some(song_id);
            }
        }
    }

    // the same song from another source, loaded at the second the old one had reached
    pub(crate) fn take_over(&mut self, song_id: &str, song: Playable, at: f64) {
        let was_loaded = self.player.has_song() || self.play.want_now.is_some();
        let paused = self.player.has_song() && self.player.paused();
        let loudness = if self.settings.normalize_volume { song.loudness_db } else { None };
        let listed = self.current.as_ref().and_then(|current| current.duration).map(|length| length as f64);
        self.stream_meta = Some(song.meta);
        self.player.load_at(song.buffer, song.duration.or(listed).unwrap_or(0.0), loudness, at);
        self.player.set_paused(paused);
        self.reported = None;
        self.play.stall = None;
        // loading a song lets go of the one queued behind it, so that one gets fetched again
        self.play.queued_id = None;
        self.queued_stream_meta = None;
        self.play.seek_on_load = None;
        if self.play.want_now.as_deref() == Some(song_id) {
            self.play.want_now = None;
        }
        // a song left over from last time hasn't really started yet, so its lyrics and the rest start now
        if let Some(song) = self.current.clone().filter(|_| !was_loaded) {
            self.begin_song(song);
        }
        self.push_player_mirror(true);
    }

    // the radio only replaces a queue that's still just the one song it was asked for
    pub(crate) fn accept_next(&mut self, song_id: String, result: Result<NextResult, String>) {
        self.play.more_pending = false;
        let Ok(next) = result else { return };
        if self.queue.len() != 1 || self.queue[0].id != song_id || next.items.len() < 2 {
            return;
        }
        self.play.radio = Some(Radio { seed: song_id.clone(), continuation: next.continuation.clone() });
        let at = next.items.iter().position(|s| s.id == song_id).or(next.current_index).unwrap_or(0);
        self.index = at.min(next.items.len() - 1);
        self.queue = next.items;
        if self.shuffle {
            self.unshuffled = Some(self.queue.clone());
            self.shuffle_rest();
        }
    }

    // more songs for autoplay, only ones not already in the queue go on the end
    pub(crate) fn accept_more(&mut self, seed: String, result: Result<NextResult, String>) {
        self.play.more_pending = false;
        let resume = std::mem::take(&mut self.play.resume_on_more);
        let next = match result {
            Ok(next) => next,
            Err(_) => {
                self.play.misses += 1;
                if resume {
                    self.player.set_paused(true);
                }
                return;
            }
        };
        let known: HashSet<&str> = self.queue.iter().map(|s| s.id.as_str()).collect();
        let fresh: Vec<SongItem> = next.items.into_iter().filter(|s| !known.contains(s.id.as_str())).collect();
        // a radio page that ran dry makes the next ask start a new radio from the queue's last song
        self.play.radio = next.continuation.map(|c| Radio { seed, continuation: Some(c) });
        if fresh.is_empty() {
            self.play.misses += 1;
            if resume && self.play.misses < AUTOPLAY_MISSES {
                self.play.resume_on_more = true;
                self.ask_more();
            }
            return;
        }
        self.play.misses = 0;
        if let Some(original) = self.unshuffled.as_mut() {
            original.extend(fresh.iter().cloned());
        }
        self.queue.extend(fresh);
        if resume && self.index + 1 < self.queue.len() {
            self.play_index(self.index + 1);
        }
    }

    fn ask_more(&mut self) {
        if self.play.more_pending || self.play.misses >= AUTOPLAY_MISSES {
            return;
        }
        let (seed, continuation) = match &self.play.radio {
            Some(Radio { seed, continuation: Some(c) }) => (seed.clone(), Some(c.clone())),
            // a phone's file or one on this computer has no youtube radio, so the last youtube song in the queue seeds it
            _ => match self.queue.iter().rev().find(|s| s.source.is_none()) {
                Some(last) => (last.id.clone(), None),
                None => return,
            },
        };
        self.play.more_pending = true;
        self.backend.more(&seed, continuation);
    }

    // the audio clock moves in callback sized steps, so this one runs on the frame clock and leans gently toward it and the lyrics' sweep never stutters
    pub(crate) fn tick_clock(&mut self, now: f32) {
        let heard = self.position();
        let guess = if self.playing() { self.clock + (now - self.clock_at).clamp(0.0, 0.1) as f64 } else { heard };
        self.clock = if (guess - heard).abs() > 0.15 { heard } else { guess + (heard - guess) * 0.08 };
        self.clock_at = now;
    }

    // per-song lyrics timing offset in milliseconds, saved beside the song in the library
    pub(crate) fn song_lyrics_offset_ms(&self) -> i32 {
        self.current.as_ref().and_then(|s| self.lyrics_offsets.get(&s.id).copied()).unwrap_or(0)
    }

    // combined global + per-song lyrics timing offset in milliseconds (positive advances lyrics earlier)
    pub(crate) fn lyrics_offset_ms(&self) -> i32 {
        self.settings.lyrics_offset_ms.saturating_add(self.song_lyrics_offset_ms())
    }

    // the playhead the lyrics view highlights at, shifted by the active timing offset
    pub(crate) fn lyrics_clock(&self) -> f64 {
        (self.clock + self.lyrics_offset_ms() as f64 / 1000.0).max(0.0)
    }

    // seeking by tapping a lyric line undoes the offset so the song lands right on that line
    pub(crate) fn seek_to_lyric(&mut self, lyric_time: f64) {
        self.seek((lyric_time - self.lyrics_offset_ms() as f64 / 1000.0).max(0.0));
    }

    // nudges the current song's lyrics offset by delta_ms, or resets it to 0 when none
    pub(crate) fn adjust_lyrics_offset(&mut self, delta_ms: Option<i32>) {
        let Some(song_id) = self.current.as_ref().map(|s| s.id.clone()) else { return };
        let next = match delta_ms {
            Some(delta) => self.song_lyrics_offset_ms().saturating_add(delta).clamp(-15_000, 15_000),
            None => 0,
        };
        if next == 0 {
            self.lyrics_offsets.remove(&song_id);
        } else {
            self.lyrics_offsets.insert(song_id.clone(), next);
        }
        self.backend.set_lyrics_offset(song_id, next);
    }

    // the player's news since the last frame, a song that finished, moved on by itself or couldn't play, and it runs while the window is hidden too
    pub(crate) fn tick_playback(&mut self, now: f32) {
        self.player.keep_output_alive();
        if self.play.handoff.is_some() && !self.play.handoff_finished {
            if let Some((positioned, playing)) = &self.play.handoff_seek {
                match positioned.try_recv() {
                    Ok(true) => {
                        let playing = *playing;
                        self.play.handoff_seek = None;
                        self.play.handoff_staged = false;
                        self.play.handoff_finished = true;
                        self.player.mute_transfer(false);
                        self.player.set_paused(!playing);
                        self.push_player_mirror(true);
                    }
                    Ok(false) | Err(TryRecvError::Disconnected) => {
                        self.play.handoff_seek = None;
                        self.play.handoff_error = Some("Couldn't seek to the transferred position.".into());
                        self.push_player_mirror(true);
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }
            if self.play.handoff_error.is_none() {
                if let Some(error) = self.player.error() {
                    self.play.handoff_error = Some(error);
                    self.push_player_mirror(true);
                }
            }
            return;
        }
        self.keep_session(now);
        self.tick_play_from(now);
        if self.sleep_timer.tick() {
            if self.steered().is_some() {
                self.backend.link_remote_command("pause", None);
            } else {
                self.player.set_paused(true);
                self.push_player_mirror(true);
            }
            self.toast("Sleep timer finished. Playback paused.".into());
        }
        // the steered phone plays and scrobbles for itself, and nothing here is playing meanwhile
        if self.steer.is_some() {
            return;
        }
        self.player.set_crossfade(if self.repeat != REPEAT_OFF || self.sleep_timer.is_end_of_song() { 0.0 } else { crossfade_secs(&self.settings) });
        if let Some(message) = self.player.error() {
            if self.reported.as_deref() != Some(message.as_str()) {
                self.reported = Some(message.clone());
                if !self.resume_song(&message) {
                    self.playback_failed(message);
                }
            }
        }
        if self.player.take_switched() {
            // the crossfade (or a gapless join) carried the sound into the queued song
            let at = self.play.queued_id.take().and_then(|q| self.queue.iter().skip(self.index + 1).position(|s| s.id == q).map(|p| self.index + 1 + p));
            if let Some(at) = at {
                self.index = at;
                self.reported = None;
                self.play.stall = None;
                if let Some(meta) = self.queued_stream_meta.take() {
                    self.stream_meta = Some(meta);
                }
                if let Some(song) = self.queue.get(at).cloned() {
                    self.begin_song(song);
                }
            }
        }
        if self.player.take_ended() {
            if self.sleep_timer.take_end_of_song() {
                self.player.set_paused(true);
                self.push_player_mirror(true);
                self.toast("Sleep timer paused playback.".into());
            } else if self.repeat == REPEAT_ONE {
                // Restart the current song by re-streaming it (seek doesn't work on all streams)
                if let Some(song) = self.current.clone() {
                    self.play.want_now = Some(song.id.clone());
                    self.play.resumes = 0;
                    self.backend.stream(&song, high_quality_stream(&self.settings), false);
                }
            } else if self.repeat == REPEAT_ALL {
                if let Some(index) = repeat_queue_index(self.index, self.queue.len()) {
                    self.play_index(index);
                }
            } else if self.index + 1 < self.queue.len() {
                self.next();
            } else if self.autoplay_here() {
                self.play.resume_on_more = true;
                self.ask_more();
            } else {
                self.player.set_paused(true);
            }
        }
        self.prefetch_next();
        self.keep_queue_full();
        if self.play.resume_due.is_some_and(|due| now >= due) {
            self.play.resume_due = None;
            self.ask_again();
        }
        self.watch_stall(now);
        if self.play.resumes > 0 && self.player.has_played_samples() {
            self.play.played_on_to(self.player.position());
        }
        if self.play.failures > 0 && self.player.has_played_samples() && self.player.position() > PLAYING_AGAIN_SECS {
            self.play.failures = 0;
        }
        let (position, duration, playing) = (self.player.position(), self.player.duration(), self.playing());
        self.integrations.tick(&self.backend, &self.settings, self.current.as_ref(), position, duration, playing, now);
    }

    // the next song's stream is fetched while this one still has a while to go, so it can fade in (or follow with no gap)
    fn prefetch_next(&mut self) {
        let next_song = self.queue.get(self.index + 1).cloned();
        let next = next_song.as_ref().map(|s| s.id.clone());
        if self.play.queued_id.is_some() && (self.repeat != REPEAT_OFF || self.sleep_timer.is_end_of_song() || self.play.queued_id != next) {
            self.player.unqueue();
            self.play.queued_id = None;
            self.queued_stream_meta = None;
        }
        let Some(next) = next else { return };
        if self.repeat != REPEAT_OFF || self.sleep_timer.is_end_of_song() || self.current.is_none() || self.steering_remote_name().is_some() {
            return;
        }
        if self.play.queued_id.is_some() || self.play.want_next.is_some() || self.play.want_now.is_some() || !self.player.has_song() {
            return;
        }
        let (position, duration) = (self.player.position(), self.player.duration());
        if duration <= 0.0 || duration - position > PREFETCH_LEAD + self.player.crossfade() as f64 {
            return;
        }
        self.play.want_next = Some(next.clone());
        if let Some(song) = next_song {
            self.backend.stream(&song, high_quality_stream(&self.settings), false);
        }
    }

    fn keep_queue_full(&mut self) {
        if !self.autoplay_here() || self.steering_remote_name().is_some() {
            return;
        }
        if self.queue.len() > self.index + AUTOPLAY_AHEAD {
            return;
        }
        self.ask_more();
    }

    // a song that's meant to be playing but hasn't moved for the skip timeout counts as failed
    fn watch_stall(&mut self, now: f32) {
        // a song waiting on the sound output after a switch has its own retries, so it isn't skipped as a stuck download
        if !self.playing() || self.player.error().is_some() || self.player.output_stalled() || self.player.speaker_idle() {
            self.play.stall = None;
            return;
        }
        let timeout = pref_f32(&self.settings, &["playback", "skipTimeoutSecs"], 12.0).clamp(5.0, 60.0);
        // without this a slow answer from youtube got the song skipped before the backend could even say why
        let timeout = if self.player.has_song() { timeout } else { timeout.max(LINK_WAIT_SECS) };
        let at = self.position();
        if self.play.stuck_for(at, self.player.downloaded(), now) > timeout {
            self.play.stall = None;
            let message = if at < MIDWAY_SECS { "This song took too long to start." } else { "This song stopped loading partway through." };
            if !self.resume_song(message) {
                self.playback_failed(message.into());
            }
        }
    }

    // a song whose download stopped partway starts again from the same second over a fresh link and new connections, false when it can't or has had its tries
    fn resume_song(&mut self, why: &str) -> bool {
        let Some(song) = self.current.clone() else { return false };
        let (at, downloaded) = (self.position(), self.player.downloaded());
        if !self.play.take_resume(at, self.player.fully_downloaded()) {
            return false;
        }
        let tries = self.play.resumes;
        crate::diag::log(&format!("picking {} up again at {at:.1}s, try {tries} of {RESUMES_IN_A_ROW}, {downloaded} bytes were here: {why}", song.id));
        self.player.stop();
        self.player.clear_error();
        self.fresh_connections();
        self.reported = None;
        self.play.stall = None;
        self.play.seek_on_load = Some((song.id.clone(), at));
        self.play.want_now = Some(song.id);
        if tries > 1 {
            self.play.resume_due = Some(self.clock_at + RESUME_WAIT_SECS);
        } else {
            self.ask_again();
        }
        true
    }

    // asks for the current song's stream once more, unless it was stopped or changed while it waited
    fn ask_again(&mut self) {
        let Some(song) = self.current.clone().filter(|s| self.play.want_now.as_deref() == Some(s.id.as_str())) else { return };
        self.backend.stream(&song, high_quality_stream(&self.settings), true);
    }

    // a song that couldn't play, the popup says so and the next song starts, unless people asked otherwise or the last few failed too
    pub(crate) fn playback_failed(&mut self, message: String) {
        let (title, song_id) = self.current.as_ref().map_or_else(|| (crate::i18n::tr_str("This song").to_string(), String::new()), |s| (s.title.clone(), s.id.clone()));
        crate::diag::log(&format!("couldn't play {song_id}: {message} ({:.1}s of {:.1}s, {} bytes)", self.position(), self.duration(), self.player.downloaded()));
        let left_at = self.position();
        let cut = left_at >= MIDWAY_SECS && !self.player.fully_downloaded();
        self.player.stop();
        self.play.want_now = None;
        self.play.failures = self.play.failures.saturating_add(1);
        if self.play.failures >= FAILURES_BEFORE_FRESH_START {
            self.start_fresh();
        }
        // a run of failures is bigger than any one song, so playback stops here instead of skipping through the whole queue
        let in_a_row = self.play.failures >= FAILURES_BEFORE_STOP;
        // a broken sound output fails every song the same way, so skipping ahead would only fail through the whole queue
        let auto_skip = !in_a_row && !pref_bool(&self.settings, &["playback", "disableAutoSkip"], false) && !is_output_error(&message);
        self.alert_song = Some(self.index);
        if auto_skip && self.index + 1 < self.queue.len() {
            let failed = self.index;
            self.play_index(failed + 1);
            self.alert = Some(Alert::problem(format!("Skipped \u{201c}{title}\u{201d}"), format!("{message} The next song is playing instead."), vec![AlertAction::Retry, AlertAction::Dismiss]));
            self.alert_song = Some(failed);
        } else {
            // it stays the current song, so play carries on from where it was cut
            if cut {
                self.play.seek_on_load = Some((song_id, left_at));
            }
            let message = if in_a_row { format!("{message} The last few songs didn't play either, so playback stopped here instead of skipping on.") } else { message };
            self.alert = Some(Alert::problem(format!("Couldn't play \u{201c}{title}\u{201d}"), message, vec![AlertAction::Skip, AlertAction::Retry]));
        }
    }

    // what reopening the app used to fix, a new speaker and decoder, new connections to youtube and no song fetched early over the old ones
    fn start_fresh(&mut self) {
        self.player.reset();
        self.fresh_connections();
    }

    // new connections to youtube, and no song fetched early over the old ones
    fn fresh_connections(&mut self) {
        self.backend.recover();
        self.play.want_next = None;
        self.play.queued_id = None;
        self.queued_stream_meta = None;
    }

    // what the popup's buttons do for a song that failed
    pub(crate) fn alert_action(&mut self, action: AlertAction) {
        let song = self.alert_song.take();
        self.alert = None;
        match action {
            AlertAction::Retry => {
                if let Some(i) = song.filter(|i| *i < self.queue.len()) {
                    // people reach for this when things feel stuck, so it starts everything fresh like reopening the app did
                    self.start_fresh();
                    self.start_index(i, true);
                }
            }
            AlertAction::Skip => self.next(),
            AlertAction::InstallUpdate => self.install_update(),
            AlertAction::Dismiss | AlertAction::UpdateLater => {}
        }
    }
}

// the player's sound output errors, the ones that mean every song will fail until the speakers or headphones are sorted
impl Shell {
    // the queue from last time comes back paused on the same song and second, and play carries on from there
    pub(crate) fn restore_session(&mut self, session: Option<PlayerSession>) {
        let Some(session) = session else { return };
        if !pref_bool(&self.settings, &["playback", "rememberState"], true) || self.current.is_some() || !self.queue.is_empty() {
            return;
        }
        let Some(song) = session.queue.get(session.index).cloned() else { return };
        let at = session.position.max(0.0);
        self.play.saved = Some((song.id.clone(), session.index, session.queue.len(), true));
        self.play.saved_at = self.clock_at;
        self.play.seek_on_load = (at >= 1.0).then(|| (song.id.clone(), at));
        self.queue = session.queue;
        self.index = session.index;
        self.current = Some(song);
        self.push_player_mirror(true);
    }

    // the second a restored song will start from while nothing is loaded yet, so the player shows where it was left
    fn restored_at(&self) -> Option<f64> {
        if self.player.has_song() || self.steered().is_some() {
            return None;
        }
        let (id, at) = self.play.seek_on_load.as_ref()?;
        self.current.as_ref().is_some_and(|s| s.id == *id).then_some(*at)
    }

    // writes the queue and the playhead down when the song or the queue changes, on pause, and every few seconds while playing
    fn keep_session(&mut self, now: f32) {
        if self.steer.is_some() || !pref_bool(&self.settings, &["playback", "rememberState"], true) {
            return;
        }
        let Some(song) = self.current.as_ref() else { return };
        let key = (song.id.clone(), self.index, self.queue.len(), !self.playing());
        let changed = self.play.saved.as_ref() != Some(&key);
        if !changed && (key.3 || now - self.play.saved_at < SESSION_SAVE_SECS) {
            return;
        }
        let session = PlayerSession { queue: self.queue.clone(), index: self.index, position: self.position(), title: Some(song.title.clone()) };
        self.play.saved = Some(key);
        self.play.saved_at = now;
        self.backend.save_session(session);
    }
}

fn is_output_error(message: &str) -> bool {
    message.contains("sound output") || message.contains("Couldn't set up playback")
}
