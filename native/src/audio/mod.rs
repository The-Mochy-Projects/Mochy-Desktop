// playback, the song downloads into memory, a decoder thread turns it into samples and the speaker plays them from a ring

mod decode;
pub mod eq;
mod output;
pub mod stream;

pub use output::{devices as output_devices, OutputChoice};

use decode::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stream::StreamBuffer;

pub(crate) fn verify_download(path: std::path::PathBuf) -> Result<(), String> {
    let buffer = StreamBuffer::from_file(path).ok_or("Couldn't open the downloaded audio.")?;
    decode::verify(buffer)
}

// half a second of sound queued ahead of the speaker
const RING_SECONDS: f32 = 0.5;

// how often the default output is checked, so plugging in headphones moves the sound over before anyone notices
const DEVICE_CHECK: Duration = Duration::from_millis(400);
// how often a picked speaker that's unplugged is looked for again, listing every speaker is slow on some systems
const PICKED_CHECK: Duration = Duration::from_secs(10);

// a speaker the system hasn't asked for sound in this long is treated as gone and opened again
// (the system asks every ~10 ms while running, so this is a long gap)
const SPEAKER_SILENT: Duration = Duration::from_millis(1500);
// shorter than that, just enough to tell a speaker that stopped asking from one that's asking with nothing to give
const SPEAKER_IDLE: Duration = Duration::from_millis(500);

// a new output that isn't ready yet (bluetooth headphones the system made default a moment early) is tried again this often
const OUTPUT_RETRY: Duration = Duration::from_millis(250);
// and given up on after this long, with an error the player can show
const OUTPUT_GIVE_UP: Duration = Duration::from_secs(20);
// consecutive silent callbacks required before corking so at least one full silent period is written to the backend buffer
const SILENT_CALLBACKS_BEFORE_CORK: u64 = 2;
// if a paused or stopped speaker never reports silence (e.g. an output that already stopped asking), suspend anyway
const SUSPEND_WAIT: Duration = Duration::from_millis(250);
// grace period after stop() before corking so manual track skips keep DAC/HDMI/Bluetooth streams warm
const STOP_SUSPEND_DELAY: Duration = Duration::from_secs(2);
// consecutive stream.pause() failures before falling back to closing the output until playback resumes
const PAUSE_FAIL_LIMIT: u8 = 3;

// a song whose speaker went away and couldn't be opened again yet, kept at the second it was on
struct Stalled {
    at: f64,
    since: Instant,
    tried: Instant,
}

// what the symphonia decoder opened, written once per track for the stream info sheet
#[derive(Clone, Debug, Default)]
pub struct DecodedMeta {
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<usize>,
    pub bit_depth: Option<u32>,
    pub resampled_from: Option<u32>,
    pub resampled_to: Option<u32>,
}

// snapshot of the active decoder, resampler, dsp and speaker output for stream info
#[derive(Clone, Debug)]
pub struct AudioStats {
    pub decoded: DecodedMeta,
    pub output_device: Option<String>,
    pub output_rate: u32,
    pub output_channels: usize,
    pub volume: f32,
    pub eq_bands: Option<usize>,
    pub crossfade_secs: f32,
}

// what the decoder, the speaker and the ui share, all without locks except the rare error
pub(crate) struct Shared {
    pub paused: AtomicBool,
    // consecutive silent output callbacks after fading out or draining, reset to 0 on any audible output
    pub silent_callbacks: AtomicU64,
    // true while the underlying cpal stream is corked or being corked, so ALSA writei() EBADFD races aren't treated as lost devices
    pub stream_paused: AtomicBool,
    // the volume as f32 bits, while each song's own loudness evening is applied by the decoder
    pub gain: AtomicU32,
    pub playback_rate: AtomicU32,
    pub measure_theme_audio: AtomicBool,
    pub theme_audio: AtomicU32,
    // frames the speaker has played since the position was last set
    pub played: AtomicU64,
    pub load_generation: AtomicU64,
    pub loaded_generation: AtomicU64,
    // incremented for each queued seek and matched by the decoder once seek + flush finish, so pre-seek audio never leaks
    pub seek_generation: AtomicU64,
    pub seeked_generation: AtomicU64,
    // number of handoff load/seek commands awaiting channel confirmation; never cork the stream while non-zero
    pub confirming: AtomicU32,
    // where in the song that counting started, in milliseconds
    pub base_ms: AtomicU64,
    // set by the decoder after a seek or a new song, and the speaker drops everything queued and clears it
    pub flush: AtomicBool,
    pub decoded_all: AtomicBool,
    pub ended: AtomicBool,
    // the output frame where the next song begins (none is the u64 max) and the speaker's word that it got there
    pub switch_at: AtomicU64,
    pub switched: AtomicBool,
    pub crossfade_ms: AtomicU32,
    // the sound output went away (unplugged, switched off), so the player opens it again
    pub lost: AtomicBool,
    // counts the speaker's calls for sound, a count that stops moving means the system quietly stopped playing us
    pub beats: AtomicU64,
    pub error: Mutex<Option<String>>,
    pub decoded: Mutex<DecodedMeta>,
    pub eq: eq::EqControl,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(false),
            silent_callbacks: AtomicU64::new(0),
            stream_paused: AtomicBool::new(false),
            gain: AtomicU32::new(1.0f32.to_bits()),
            playback_rate: AtomicU32::new(1.0f32.to_bits()),
            measure_theme_audio: AtomicBool::new(false),
            theme_audio: AtomicU32::new(0),
            played: AtomicU64::new(0),
            load_generation: AtomicU64::new(0),
            loaded_generation: AtomicU64::new(0),
            seek_generation: AtomicU64::new(0),
            seeked_generation: AtomicU64::new(0),
            confirming: AtomicU32::new(0),
            base_ms: AtomicU64::new(0),
            flush: AtomicBool::new(false),
            decoded_all: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            switch_at: AtomicU64::new(u64::MAX),
            switched: AtomicBool::new(false),
            crossfade_ms: AtomicU32::new(0),
            lost: AtomicBool::new(false),
            beats: AtomicU64::new(0),
            error: Mutex::new(None),
            decoded: Mutex::new(DecodedMeta::default()),
            eq: eq::EqControl::default(),
        }
    }
}

impl Shared {
    pub fn fail(&self, message: String) {
        if let Ok(mut e) = self.error.lock() {
            *e = Some(message);
        }
    }
}

// a song handed to the player with its bytes, its length and its loudness evening
#[derive(Clone)]
struct Song {
    source: Arc<StreamBuffer>,
    duration: f64,
    gain: f32,
}

pub struct Player {
    shared: Arc<Shared>,
    commands: Option<Sender<Command>>,
    output: Option<output::Output>,
    current: Option<Song>,
    queued: Option<Song>,
    volume: f32,
    transfer_muted: bool,
    eq: eq::EqSettings,
    device_checked: Instant,
    // the speaker's beat count last seen and when it last moved
    heard: (u64, Instant),
    // the speaker picked on the device output page, none follows the system's default
    preferred: Option<String>,
    picked_checked: Instant,
    // set while the output is being opened again after a switch failed, so the song carries on from the same second
    stalled: Option<Stalled>,
    // when pausing or stopping asked to suspend the speaker, so a quiet output can't wait forever
    suspend_since: Option<Instant>,
    // transient stream.pause() errors before closing the output as a fallback
    pause_failures: u8,
    // a seek requested while the speaker was paused, applied on resume without uncorking the stream
    pending_seek: Option<f64>,
    // target of an in-flight Command::Seek, shown by position() only until the decoder completes it (so a failed seek never corrupts base_ms)
    seek_target: Option<f64>,
    // saved playhead when the speaker was closed while paused (non-pausable backend, unplugged device, or speaker switch)
    released_at: Option<f64>,
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

impl Player {
    pub fn set_playback_rate(&self, rate: f32) {
        let rate = if rate.is_finite() { rate.clamp(0.5, 2.0) } else { 1.0 };
        self.shared.playback_rate.store(rate.to_bits(), Ordering::Relaxed);
    }

    pub fn playback_rate(&self) -> f32 {
        f32::from_bits(self.shared.playback_rate.load(Ordering::Relaxed))
    }

    pub(crate) fn measure_theme_audio(&self, enabled: bool) {
        self.shared.measure_theme_audio.store(enabled, Ordering::Relaxed);
    }

    pub(crate) fn theme_audio(&self) -> [f32; 4] {
        let levels = self.shared.theme_audio.load(Ordering::Relaxed).to_le_bytes();
        levels.map(|level| f32::from(level) / 255.0)
    }

    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared::default()),
            commands: None,
            output: None,
            current: None,
            queued: None,
            volume: 1.0,
            transfer_muted: false,
            eq: eq::EqSettings::default(),
            device_checked: Instant::now(),
            heard: (0, Instant::now()),
            preferred: None,
            picked_checked: Instant::now(),
            stalled: None,
            suspend_since: None,
            pause_failures: 0,
            pending_seek: None,
            seek_target: None,
            released_at: None,
        }
    }

    // plays on this speaker from now on, the song carrying on from where it was, and none goes back to the system's default
    pub fn set_output(&mut self, preferred: Option<String>) {
        if self.preferred == preferred {
            return;
        }
        self.preferred = preferred;
        if self.output.is_some() {
            if self.should_suspend() {
                self.release_output();
            } else {
                self.reopen();
            }
        }
    }

    // the speaker in use right now, the stream info and the device output page say it
    pub fn output_id(&self) -> Option<String> {
        self.output.as_ref().and_then(|o| o.device.as_ref()).map(|d| d.to_string())
    }

    // starts a downloaded (or downloading) song from the top, and loudness_db is youtube's measure used to even songs out
    pub fn load(&mut self, source: Arc<StreamBuffer>, duration: f64, loudness_db: Option<f64>) {
        self.load_at(source, duration, loudness_db, 0.0);
    }

    pub fn load_at(&mut self, source: Arc<StreamBuffer>, duration: f64, loudness_db: Option<f64>, position: f64) {
        let position = if duration > 0.0 { position.clamp(0.0, (duration - 0.05).max(0.0)) } else { position.max(0.0) };
        self.start(Song { source, duration, gain: evening(loudness_db) }, position);
    }

    // starts the song that was queued to follow right now from its top, false when there wasn't one
    pub fn play_queued(&mut self) -> bool {
        match self.queued.take() {
            Some(song) => {
                self.start(song, 0.0);
                true
            }
            None => false,
        }
    }

    fn start(&mut self, song: Song, position: f64) {
        let waiting = self.stalled.take();
        self.pending_seek = None;
        self.seek_target = None;
        self.released_at = None;
        self.suspend_since = None;
        self.pause_failures = 0;
        if self.output.as_ref().is_some_and(output::Output::is_paused) {
            // ensure the speaker is running on the active device before send_load flushes the ring
            self.shared.stream_paused.store(false, Ordering::Release);
            let stale = self.shared.lost.load(Ordering::Acquire) || self.output_moved();
            if stale || self.output.as_mut().is_some_and(|o| o.play().is_err()) {
                self.shared = self.fresh_shared();
                self.commands = None;
                self.output = None;
            } else {
                self.heard = (self.shared.beats.load(Ordering::Relaxed), Instant::now());
                self.device_checked = Instant::now();
            }
        }
        if let Err(e) = self.ensure_output() {
            // an output that's mid-switch (bluetooth the system made default a moment early) gets the same retries as a playing song
            let now = Instant::now();
            let since = waiting.map_or(now, |s| s.since);
            if since.elapsed() >= OUTPUT_GIVE_UP {
                self.shared.fail(e);
                return;
            }
            self.let_go(Some(&song.source));
            self.shared.paused.store(false, Ordering::Release);
            self.current = Some(song);
            self.stalled = Some(Stalled { at: position, since, tried: now });
            return;
        }
        if let Ok(mut e) = self.shared.error.lock() {
            *e = None;
        }
        self.let_go(Some(&song.source));
        self.shared.paused.store(false, Ordering::Release);
        self.shared.silent_callbacks.store(0, Ordering::Release);
        self.shared.switched.store(false, Ordering::Release);
        self.send_load(&song, position, None);
        self.current = Some(song);
    }

    // the song that follows, faded into (or joined with no gap) when this one ends
    pub fn queue_next(&mut self, source: Arc<StreamBuffer>, duration: f64, loudness_db: Option<f64>) {
        let song = Song { source, duration, gain: evening(loudness_db) };
        self.send(Command::Queue { buffer: song.source.clone(), gain: song.gain, duration });
        self.queued = Some(song);
    }

    pub fn unqueue(&mut self) {
        if self.queued.take().is_some() {
            self.send(Command::Unqueue);
        }
    }

    // true once, when the speaker has moved on to the queued song by itself
    pub fn take_switched(&mut self) -> bool {
        if !self.shared.switched.swap(false, Ordering::AcqRel) {
            return false;
        }
        if let Some(next) = self.queued.take() {
            self.current = Some(next);
        }
        true
    }

    pub fn stop(&mut self) {
        self.stalled = None;
        self.pending_seek = None;
        self.seek_target = None;
        self.released_at = None;
        self.let_go(None);
        if self.output.as_ref().is_some_and(output::Output::is_paused) {
            // a paused callback won't drain Command::Stop's flush, so close the idle output straight away
            self.release_output();
            return;
        }
        self.send(Command::Stop);
        if self.output.is_some() {
            self.shared.silent_callbacks.store(0, Ordering::Release);
            self.suspend_since = Some(Instant::now());
            self.pause_failures = 0;
        }
    }

    // drops the playing and queued songs and stops their downloads, so the decoder is never left waiting on a song nobody wants
    fn let_go(&mut self, keep: Option<&Arc<StreamBuffer>>) {
        for song in [self.current.take(), self.queued.take()].into_iter().flatten() {
            if keep.is_none_or(|k| !Arc::ptr_eq(k, &song.source)) {
                song.source.abandon();
            }
        }
    }

    // throws away the speaker and the decoder, and the next song opens new ones the way reopening the app would
    pub fn reset(&mut self) {
        self.stop();
        self.pending_seek = None;
        self.seek_target = None;
        self.released_at = None;
        self.suspend_since = None;
        self.pause_failures = 0;
        self.shared = self.fresh_shared();
        self.commands = None;
        self.output = None;
    }

    pub fn set_paused(&mut self, paused: bool) {
        let was = self.shared.paused.swap(paused, Ordering::AcqRel);
        if paused {
            if !was {
                self.shared.silent_callbacks.store(0, Ordering::Release);
                self.suspend_since = Some(Instant::now());
                self.pause_failures = 0;
            }
            return;
        }
        self.shared.silent_callbacks.store(0, Ordering::Release);
        self.suspend_since = None;
        self.pause_failures = 0;
        self.resume_output();
    }

    pub fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::Acquire)
    }

    // true while an idle or paused speaker is still running only to finish fading out or waiting out the skip grace period before corking
    pub fn suspend_pending(&self) -> bool {
        self.suspend_wakeup().is_some()
    }

    // when the event loop next needs to tick so an idle or paused speaker can cork
    pub fn suspend_wakeup(&self) -> Option<Duration> {
        if !self.should_suspend() || !self.output.as_ref().is_some_and(|o| !o.is_paused()) {
            return None;
        }
        if self.paused() {
            return Some(Duration::from_millis(25));
        }
        let elapsed = self.suspend_since.map_or(Duration::ZERO, |since| since.elapsed());
        Some(STOP_SUSPEND_DELAY.saturating_sub(elapsed).max(Duration::from_millis(25)))
    }

    fn should_suspend(&self) -> bool {
        self.paused() || self.current.is_none()
    }

    pub fn seek(&mut self, seconds: f64) {
        self.request_seek(seconds, None);
    }

    pub fn seek_for_handoff(&mut self, seconds: f64) -> mpsc::Receiver<bool> {
        let (result, receiver) = mpsc::channel();
        self.request_seek(seconds, Some(result));
        receiver
    }

    fn request_seek(&mut self, seconds: f64, result: Option<Sender<bool>>) {
        let seconds = seconds.clamp(0.0, self.duration().max(0.0));
        if let Some(stalled) = &mut self.stalled {
            stalled.at = seconds;
        }
        self.shared.ended.store(false, Ordering::Release);
        if self.released_at.is_some() {
            if result.is_none() {
                self.released_at = Some(seconds);
                return;
            }
            self.released_at = None;
            self.reopen_at(seconds, result);
            return;
        }
        // defer normal seeks whenever paused (even during the short fade-out before corking) so the decoder never blocks on a corking stream
        if result.is_none() && (self.paused() || self.output.as_ref().is_some_and(output::Output::is_paused)) {
            self.pending_seek = Some(seconds);
            return;
        }
        if result.is_some() && self.output.as_ref().is_some_and(output::Output::is_paused) {
            // handoff seeks wait on the decoder to confirm the flush, so wake the paused speaker while the seek runs
            self.pending_seek = None;
            self.shared.silent_callbacks.store(0, Ordering::Release);
            self.suspend_since = Some(Instant::now());
            self.shared.stream_paused.store(false, Ordering::Release);
            if self.output.as_mut().is_some_and(|o| o.play().is_err()) {
                self.reopen_at(seconds, result);
                return;
            }
            self.heard = (self.shared.beats.load(Ordering::Relaxed), Instant::now());
        }
        self.send_seek(seconds, result);
    }

    // the equalizer takes effect within one audio callback, with no gap in the sound
    pub fn set_eq(&mut self, settings: eq::EqSettings) {
        self.eq = settings.clone();
        self.shared.eq.set(settings);
    }

    pub fn set_crossfade(&self, seconds: f32) {
        self.shared.crossfade_ms.store((seconds.clamp(0.0, 12.0) * 1000.0) as u32, Ordering::Release);
    }

    pub fn crossfade(&self) -> f32 {
        self.shared.crossfade_ms.load(Ordering::Acquire) as f32 / 1000.0
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        self.shared.gain.store(self.effective_volume().to_bits(), Ordering::Release);
    }

    pub fn mute_transfer(&mut self, muted: bool) {
        self.transfer_muted = muted;
        self.shared.gain.store(self.effective_volume().to_bits(), Ordering::Release);
    }

    fn effective_volume(&self) -> f32 {
        if self.transfer_muted { 0.0 } else { self.volume }
    }

    // seconds into the song, from what the speaker has actually played
    pub fn position(&self) -> f64 {
        if let Some(stalled) = &self.stalled {
            return stalled.at;
        }
        if self.current.is_none() {
            return 0.0;
        }
        if let Some(at) = self.pending_seek.or(self.released_at) {
            return at;
        }
        let seeking = self.shared.seeked_generation.load(Ordering::Acquire) != self.shared.seek_generation.load(Ordering::Acquire);
        if seeking {
            if let Some(at) = self.seek_target {
                return at;
            }
        }
        let rate = self.output.as_ref().map_or(48_000, |o| o.rate) as f64;
        let base = self.shared.base_ms.load(Ordering::Acquire) as f64 / 1000.0;
        // while a load, flush or seek is still clearing old samples, `played` holds stale pre-flush frames
        let stale_played = seeking
            || self.shared.flush.load(Ordering::Acquire)
            || self.shared.loaded_generation.load(Ordering::Acquire) != self.shared.load_generation.load(Ordering::Acquire);
        let played = if stale_played { 0 } else { self.shared.played.load(Ordering::Acquire) };
        let position = base + played as f64 / rate;
        let duration = self.duration();
        if duration > 0.0 { position.min(duration) } else { position }
    }

    pub fn duration(&self) -> f64 {
        self.current.as_ref().map_or(0.0, |s| s.duration)
    }

    pub fn has_song(&self) -> bool {
        self.current.is_some()
    }

    // waiting for a sound output to come back, so the song isn't stuck, only silent until it does
    pub fn output_stalled(&self) -> bool {
        self.stalled.is_some()
    }

    // the speaker hasn't asked for sound lately (it asks every ~10 ms while running), so a song that isn't moving is the output's fault, not the download's
    pub fn speaker_idle(&self) -> bool {
        self.output.as_ref().is_none_or(output::Output::is_paused) || self.heard.1.elapsed() >= SPEAKER_IDLE
    }

    // active audio path numbers for the stream info sheet
    pub fn stats(&self) -> Option<AudioStats> {
        let out = self.output.as_ref()?;
        let decoded = self.shared.decoded.lock().ok().map(|d| d.clone()).unwrap_or_default();
        Some(AudioStats {
            decoded,
            output_device: out.device_name.clone(),
            output_rate: out.rate,
            output_channels: out.channels,
            volume: self.volume,
            eq_bands: self.eq.enabled.then_some(self.eq.bands.len()),
            crossfade_secs: self.crossfade(),
        })
    }

    // a song is loaded and asked to play, but nothing has reached the speaker yet
    pub fn buffering(&self) -> bool {
        self.current.is_some() && !self.paused() && !self.has_played_samples() && self.error().is_none()
    }

    pub fn has_played_samples(&self) -> bool {
        self.shared.loaded_generation.load(Ordering::Acquire) == self.shared.load_generation.load(Ordering::Acquire)
            && !self.shared.flush.load(Ordering::Acquire)
            && self.shared.played.load(Ordering::Acquire) > 0
    }

    // true once, when the song has played to its end
    pub fn take_ended(&self) -> bool {
        self.shared.ended.swap(false, Ordering::AcqRel)
    }

    pub fn error(&self) -> Option<String> {
        let failed_download = self.current.as_ref().is_some_and(|s| s.source.failed() && s.source.len() == 0);
        let message = self.shared.error.lock().ok().and_then(|e| e.clone());
        message.or_else(|| failed_download.then(|| "Couldn't play this song. Check your connection and try again.".to_string()))
    }

    // opens the sound output again when it went away, went quiet or the system's default output changed, and suspends it once paused or stopped
    pub fn keep_output_alive(&mut self) -> bool {
        if self.should_suspend() {
            if self.output.as_ref().is_some_and(output::Output::is_paused) {
                // drop a dead device quietly without waking another speaker while paused
                if self.shared.lost.load(Ordering::Acquire) {
                    self.release_output();
                }
                return false;
            }
            if self.output.is_some() {
                self.try_suspend_output();
            }
            return false;
        }
        if self.output.is_none() {
            if let Some(at) = self.released_at.take() {
                let at = self.pending_seek.take().unwrap_or(at);
                return self.reopen_at(at, None);
            }
            return self.retry_stalled();
        }
        if self.output.as_ref().is_some_and(output::Output::is_paused) {
            return self.resume_output();
        }
        let lost = self.shared.lost.load(Ordering::Acquire) || self.speaker_went_quiet();
        let moved = !lost && self.device_checked.elapsed() >= DEVICE_CHECK && {
            self.device_checked = Instant::now();
            self.output_moved()
        };
        if !lost && !moved {
            return false;
        }
        self.reopen()
    }

    fn output_moved(&mut self) -> bool {
        self.output.as_ref().is_some_and(output::Output::is_live) && self.should_move()
    }

    // corks the active stream after the pause fade-out or stop grace period finishes, falling back to closing it on backends that can't pause
    fn try_suspend_output(&mut self) {
        if self.output.as_ref().is_none_or(output::Output::is_paused) {
            return;
        }
        if self.shared.lost.load(Ordering::Acquire) {
            self.release_output();
            return;
        }
        // never cork while a seek or handoff confirmation is in flight, or Decoder::flush() will time out on a paused callback
        let seeking = self.shared.seeked_generation.load(Ordering::Acquire) != self.shared.seek_generation.load(Ordering::Acquire);
        let confirming = self.shared.confirming.load(Ordering::Acquire) > 0;
        if seeking || confirming {
            self.suspend_since = Some(Instant::now());
            return;
        }
        let since = *self.suspend_since.get_or_insert_with(Instant::now);
        let grace = if self.paused() { Duration::ZERO } else { STOP_SUSPEND_DELAY };
        if since.elapsed() < grace {
            return;
        }
        let timed_out = since.elapsed() >= grace + SUSPEND_WAIT;
        let flushing = self.shared.flush.load(Ordering::Acquire);
        let loading = self.current.is_some()
            && self.shared.loaded_generation.load(Ordering::Acquire) != self.shared.load_generation.load(Ordering::Acquire)
            && self.error().is_none();
        let silent = self.shared.silent_callbacks.load(Ordering::Acquire) >= SILENT_CALLBACKS_BEFORE_CORK;
        if (flushing || loading || !silent) && !timed_out {
            return;
        }
        self.shared.stream_paused.store(true, Ordering::Release);
        let result = self.output.as_mut().map(output::Output::pause);
        match result {
            Some(Ok(())) => {
                self.suspend_since = None;
                self.pause_failures = 0;
            }
            Some(Err(e)) => {
                self.shared.stream_paused.store(false, Ordering::Release);
                crate::diag::log(&format!("sound output pause failed: {e}"));
                self.pause_failures = self.pause_failures.saturating_add(1);
                if e.kind() == cpal::ErrorKind::UnsupportedOperation || self.pause_failures >= PAUSE_FAIL_LIMIT {
                    self.release_output();
                }
            }
            None => {}
        }
    }

    // wakes a paused speaker or reopens a released/stalled one when playback resumes, true when reopened
    fn resume_output(&mut self) -> bool {
        if self.current.is_none() {
            return false;
        }
        if let Some(stalled) = self.stalled.take() {
            let at = self.pending_seek.take().unwrap_or(stalled.at);
            return self.reopen_at(at, None);
        }
        if let Some(at) = self.released_at.take() {
            let at = self.pending_seek.take().unwrap_or(at);
            return self.reopen_at(at, None);
        }
        let Some(is_paused) = self.output.as_ref().map(output::Output::is_paused) else {
            return false;
        };
        if !is_paused {
            if let Some(at) = self.pending_seek.take() {
                self.send_seek(at, None);
            }
            return false;
        }
        if self.shared.lost.load(Ordering::Acquire) || self.shared.flush.load(Ordering::Acquire) || self.output_moved() {
            return self.reopen();
        }
        let pending_seek = self.pending_seek.take();
        if let Some(at) = pending_seek {
            // queue the seek and bump seek_generation before waking the speaker so no pre-seek audio can leak
            self.send_seek(at, None);
        }
        self.shared.stream_paused.store(false, Ordering::Release);
        let result = self.output.as_mut().map(output::Output::play);
        match result {
            Some(Ok(())) => {
                self.heard = (self.shared.beats.load(Ordering::Relaxed), Instant::now());
                self.device_checked = Instant::now();
                false
            }
            Some(Err(e)) => {
                self.shared.stream_paused.store(true, Ordering::Release);
                crate::diag::log(&format!("sound output resume failed: {e}"));
                if let Some(at) = pending_seek {
                    self.reopen_at(at, None)
                } else {
                    self.reopen()
                }
            }
            None => false,
        }
    }

    // closes the speaker and decoder while paused or stopped so backends without hardware pause still release the audio sink
    fn release_output(&mut self) {
        let at = self.current.is_some().then(|| self.position());
        self.pending_seek = None;
        self.seek_target = None;
        self.suspend_since = None;
        self.pause_failures = 0;
        self.shared = self.fresh_shared();
        self.commands = None;
        self.output = None;
        self.released_at = at;
    }

    // the speaker in use isn't the right one, the picked one is plugged back in, or nothing is picked and the system's default changed
    fn should_move(&mut self) -> bool {
        let current = self.output_id();
        if let Some(picked) = self.preferred.clone() {
            if current.as_deref() == Some(picked.as_str()) {
                return false;
            }
            if self.picked_checked.elapsed() >= PICKED_CHECK {
                self.picked_checked = Instant::now();
                if output::has_device(&picked) {
                    return true;
                }
            }
        }
        let now = output::default_device().map(|d| d.to_string());
        now.is_some() && current != now
    }

    // a switch that left no output open is tried again every second, so the song isn't stuck silent until it's started over
    fn retry_stalled(&mut self) -> bool {
        let Some(stalled) = &self.stalled else { return false };
        if stalled.tried.elapsed() < OUTPUT_RETRY {
            return false;
        }
        if stalled.since.elapsed() >= OUTPUT_GIVE_UP {
            self.stalled = None;
            self.shared.fail("Couldn't open the sound output. Check your speakers or headphones.".to_string());
            return false;
        }
        self.reopen()
    }

    // the speaker opened again from scratch, with the song and the one queued after it carrying on where they were
    fn reopen(&mut self) -> bool {
        let at = self.position();
        self.reopen_at(at, None)
    }

    fn reopen_at(&mut self, at: f64, result: Option<Sender<bool>>) -> bool {
        self.pending_seek = None;
        self.seek_target = None;
        self.released_at = None;
        self.suspend_since = None;
        self.pause_failures = 0;
        self.shared = self.fresh_shared();
        self.shared.base_ms.store((at * 1000.0) as u64, Ordering::Release);
        self.commands = None;
        self.output = None;
        if self.ensure_output().is_err() {
            if let Some(tx) = result {
                let _ = tx.send(false);
            }
            if self.current.is_some() {
                let now = Instant::now();
                let since = self.stalled.as_ref().map_or(now, |s| s.since);
                self.stalled = Some(Stalled { at, since, tried: now });
            }
            return false;
        }
        self.stalled = None;
        if let Some(song) = self.current.clone() {
            self.send_load(&song, at, result);
        } else if let Some(tx) = result {
            let _ = tx.send(false);
        }
        if let Some(next) = self.queued.clone() {
            self.send(Command::Queue { buffer: next.source, gain: next.gain, duration: next.duration });
        }
        true
    }

    // the system stopped asking for sound without any error, which some wakes and output switches do, and every song would then sit at zero
    fn speaker_went_quiet(&mut self) -> bool {
        let beats = self.shared.beats.load(Ordering::Relaxed);
        if beats != self.heard.0 {
            self.heard = (beats, Instant::now());
            return false;
        }
        self.heard.1.elapsed() >= SPEAKER_SILENT
    }

    // a new shared block keeping the volume, pause, crossfade, playback rate and eq, so an old decoder thread winding down can't touch the new one's numbers
    fn fresh_shared(&self) -> Arc<Shared> {
        let fresh = Arc::new(Shared::default());
        fresh.paused.store(self.paused(), Ordering::Release);
        fresh.gain.store(self.effective_volume().to_bits(), Ordering::Release);
        fresh.playback_rate.store(self.shared.playback_rate.load(Ordering::Relaxed), Ordering::Relaxed);
        fresh.measure_theme_audio.store(self.shared.measure_theme_audio.load(Ordering::Relaxed), Ordering::Relaxed);
        fresh.crossfade_ms.store(self.shared.crossfade_ms.load(Ordering::Acquire), Ordering::Release);
        fresh.eq.set(self.eq.clone());
        fresh
    }

    fn send(&self, command: Command) {
        if let Some(c) = &self.commands {
            let _ = c.send(command);
        }
    }

    fn send_load(&self, song: &Song, position: f64, result: Option<Sender<bool>>) {
        let position = if song.duration > 0.0 { position.min((song.duration - 0.05).max(0.0)) } else { position };
        self.shared.base_ms.store((position * 1000.0) as u64, Ordering::Release);
        let Some(c) = &self.commands else {
            if let Some(tx) = result {
                let _ = tx.send(false);
            }
            return;
        };
        let generation = self.shared.load_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let has_result = result.is_some();
        if has_result {
            self.shared.confirming.fetch_add(1, Ordering::AcqRel);
        }
        if let Err(mpsc::SendError(Command::Load { result, .. })) = c.send(Command::Load {
            buffer: song.source.clone(),
            gain: song.gain,
            duration: song.duration,
            position,
            generation,
            result,
        }) {
            if has_result {
                self.shared.confirming.fetch_sub(1, Ordering::AcqRel);
            }
            if let Some(tx) = result {
                let _ = tx.send(false);
            }
        }
    }

    fn send_seek(&mut self, seconds: f64, result: Option<Sender<bool>>) {
        let Some(c) = &self.commands else {
            if let Some(tx) = result {
                let _ = tx.send(false);
            }
            return;
        };
        self.seek_target = Some(seconds);
        let generation = self.shared.seek_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let has_result = result.is_some();
        if has_result {
            self.shared.confirming.fetch_add(1, Ordering::AcqRel);
        }
        if let Err(mpsc::SendError(Command::Seek { result, .. })) = c.send(Command::Seek { seconds, result, generation }) {
            self.seek_target = None;
            self.shared.seeked_generation.store(generation, Ordering::Release);
            if has_result {
                self.shared.confirming.fetch_sub(1, Ordering::AcqRel);
            }
            if let Some(tx) = result {
                let _ = tx.send(false);
            }
        }
    }

    // the speaker and the decoder thread start with the first song, not with the app
    fn ensure_output(&mut self) -> Result<(), String> {
        if self.output.is_some() {
            return Ok(());
        }
        let (send, receive) = mpsc::channel();
        let shared = self.shared.clone();
        let mut producer = None;
        let output = output::open(shared.clone(), self.preferred.as_deref(), |rate, channels| {
            let capacity = ((rate as f32 * RING_SECONDS) as usize * channels).max(4096);
            let (p, c) = rtrb::RingBuffer::new(capacity);
            producer = Some(p);
            c
        })?;
        let producer = producer.ok_or("Couldn't set up playback.")?;
        let (rate, channels) = (output.rate, output.channels);
        std::thread::Builder::new()
            .name("mochy-decoder".into())
            .spawn(move || decode::run(receive, producer, shared, rate, channels))
            .map_err(|_| "Couldn't start playback. Try restarting the app.".to_string())?;
        self.commands = Some(send);
        self.output = Some(output);
        self.device_checked = Instant::now();
        self.heard = (self.shared.beats.load(Ordering::Relaxed), Instant::now());
        Ok(())
    }
}

// loudness evening, louder songs come down and quiet ones up a little, within limits
fn evening(loudness_db: Option<f64>) -> f32 {
    loudness_db.map_or(1.0, |db| 10f32.powf(-db as f32 / 20.0).clamp(0.18, 1.4))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct MockCounters {
        pauses: Arc<AtomicUsize>,
        plays: Arc<AtomicUsize>,
        drops: Arc<AtomicUsize>,
    }

    fn player_with_mock(
        duration: f64,
        played_secs: f64,
        on_pause: impl Fn() -> Result<(), cpal::Error> + Send + 'static,
        on_play: impl Fn() -> Result<(), cpal::Error> + Send + 'static,
    ) -> (Player, mpsc::Receiver<Command>, MockCounters) {
        let mut player = Player::new();
        let (tx, rx) = mpsc::channel();
        let pauses = Arc::new(AtomicUsize::new(0));
        let plays = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let p = pauses.clone();
        let pl = plays.clone();
        let d = drops.clone();
        player.commands = Some(tx);
        player.output = Some(output::Output::mock(
            48_000,
            2,
            move || {
                p.fetch_add(1, Ordering::SeqCst);
                on_pause()
            },
            move || {
                pl.fetch_add(1, Ordering::SeqCst);
                on_play()
            },
            move || {
                d.fetch_add(1, Ordering::SeqCst);
            },
        ));
        player.shared.played.store((played_secs * 48_000.0) as u64, Ordering::Release);
        player.current = Some(Song { source: StreamBuffer::new(), duration, gain: 1.0 });
        (player, rx, MockCounters { pauses, plays, drops })
    }

    #[test]
    fn pause_waits_for_two_silent_callbacks_then_corks_and_ignores_silence_watchdog() {
        let (mut player, _rx, c) = player_with_mock(180.0, 12.0, || Ok(()), || Ok(()));

        player.set_paused(true);
        assert!(player.suspend_pending());
        assert_eq!(c.pauses.load(Ordering::SeqCst), 0);

        // still fading out, so the stream stays running
        assert!(!player.keep_output_alive());
        assert_eq!(c.pauses.load(Ordering::SeqCst), 0);

        // a single silent callback isn't enough yet (guarantees at least one silent period was written before corking)
        player.shared.silent_callbacks.store(1, Ordering::Release);
        assert!(!player.keep_output_alive());
        assert_eq!(c.pauses.load(Ordering::SeqCst), 0);
        assert!(player.suspend_pending());

        // once two silent callbacks have passed, keep_output_alive corks the stream
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        assert!(!player.keep_output_alive());
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);
        assert!(!player.suspend_pending());
        assert!(player.shared.stream_paused.load(Ordering::Acquire));
        assert!(player.output.as_ref().is_some_and(output::Output::is_paused));

        // paused streams stop ticking beats, so SPEAKER_SILENT must not trigger a reopen
        player.heard.1 = Instant::now() - SPEAKER_SILENT - Duration::from_secs(5);
        assert!(!player.keep_output_alive());
        assert_eq!(c.drops.load(Ordering::SeqCst), 0);
        assert_eq!(c.plays.load(Ordering::SeqCst), 0);

        // resuming wakes the stream immediately, clears stream_paused, and refreshes the beat timer
        player.set_paused(false);
        assert_eq!(c.plays.load(Ordering::SeqCst), 1);
        assert!(!player.shared.stream_paused.load(Ordering::Acquire));
        assert!(!player.suspend_pending());
        assert!(player.output.as_ref().is_some_and(|o| !o.is_paused()));
        assert!(player.heard.1.elapsed() < SPEAKER_IDLE);
    }

    #[test]
    fn seek_while_paused_preserves_switch_at_guards_pre_seek_audio_and_applies_on_resume() {
        let (mut player, rx, c) = player_with_mock(180.0, 10.0, || Ok(()), || Ok(()));
        // simulate a gapless switch already queued in the ring
        player.shared.switch_at.store(500_000, Ordering::Release);

        player.set_paused(true);
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);

        player.seek(42.5);
        assert_eq!(c.plays.load(Ordering::SeqCst), 0);
        assert!((player.position() - 42.5).abs() < 0.001);
        assert!(rx.try_recv().is_err(), "paused seek must not block decoder waiting on a paused callback");

        player.set_paused(false);
        assert_eq!(c.plays.load(Ordering::SeqCst), 1);
        // switch_at must remain intact for Decoder::obey(Command::Seek) to emit switched = true
        assert_eq!(player.shared.switch_at.load(Ordering::Acquire), 500_000);
        // seek_generation > seeked_generation holds silence in the callback and ignores stale `played` in position()
        assert_eq!(player.shared.seek_generation.load(Ordering::Acquire), 1);
        assert_eq!(player.shared.seeked_generation.load(Ordering::Acquire), 0);
        assert!((player.position() - 42.5).abs() < 0.001);
        match rx.try_recv() {
            Ok(Command::Seek { seconds, result: None, generation: 1 }) => assert!((seconds - 42.5).abs() < 0.001),
            other => panic!("expected Command::Seek(42.5, gen=1), got {}", other.is_ok()),
        }
    }

    #[test]
    fn seek_during_pause_fade_out_defers_and_applies_if_resumed_before_corking() {
        let (mut player, rx, c) = player_with_mock(180.0, 10.0, || Ok(()), || Ok(()));

        // pause, then seek immediately before the stream has corked
        player.set_paused(true);
        player.seek(60.0);
        assert!((player.position() - 60.0).abs() < 0.001);
        assert!(rx.try_recv().is_err(), "seek during pause fade-out should defer instead of racing corking");

        // rapid resume before corking must still dispatch the deferred seek
        player.set_paused(false);
        assert_eq!(c.pauses.load(Ordering::SeqCst), 0);
        match rx.try_recv() {
            Ok(Command::Seek { seconds, result: None, generation: 1 }) => assert!((seconds - 60.0).abs() < 0.001),
            other => panic!("expected deferred Command::Seek(60.0), got {}", other.is_ok()),
        }
    }

    #[test]
    fn handoff_seek_while_corked_blocks_recorking_until_confirmed() {
        let (mut player, rx, c) = player_with_mock(180.0, 10.0, || Ok(()), || Ok(()));
        player.set_paused(true);
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);

        let _confirm = player.seek_for_handoff(30.0);
        assert_eq!(c.plays.load(Ordering::SeqCst), 1);
        assert_eq!(player.shared.confirming.load(Ordering::Acquire), 1);
        assert_eq!(player.shared.seek_generation.load(Ordering::Acquire), 1);

        // even if callbacks report silence and SUSPEND_WAIT elapses, keep_output_alive must NOT re-cork mid-handoff
        player.shared.silent_callbacks.store(10, Ordering::Release);
        player.suspend_since = Some(Instant::now() - SUSPEND_WAIT - Duration::from_secs(1));
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);

        // once the decoder finishes seek + flush and clears confirming/seeked_generation, it re-corks cleanly
        match rx.try_recv() {
            Ok(Command::Seek { seconds, result: Some(tx), generation }) => {
                assert!((seconds - 30.0).abs() < 0.001);
                player.shared.seeked_generation.store(generation, Ordering::Release);
                player.shared.confirming.fetch_sub(1, Ordering::AcqRel);
                let _ = tx.send(true);
            }
            _ => panic!("expected handoff Command::Seek with confirmation channel"),
        }
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 2);
        assert!(!player.suspend_pending());
    }

    #[test]
    fn paused_load_waits_for_loaded_generation_before_corking() {
        let (mut player, _rx, c) = player_with_mock(180.0, 0.0, || Ok(()), || Ok(()));
        player.shared.load_generation.store(1, Ordering::Release);
        player.shared.loaded_generation.store(0, Ordering::Release);

        player.set_paused(true);
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        // load still in flight (within SUSPEND_WAIT): should not cork prematurely
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 0);

        // once load completes, keep_output_alive corks immediately
        player.shared.loaded_generation.store(1, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn flush_flag_and_failed_seek_never_corrupt_position() {
        let (mut player, _rx, _c) = player_with_mock(180.0, 10.0, || Ok(()), || Ok(()));
        player.shared.base_ms.store(60_000, Ordering::Release);
        player.shared.flush.store(true, Ordering::Release);
        assert!((player.position() - 60.0).abs() < 0.001);

        // a seek that fails in the decoder leaves base_ms intact so position falls back to the real playhead
        player.shared.flush.store(false, Ordering::Release);
        player.shared.base_ms.store(0, Ordering::Release);
        player.seek(60.0);
        assert!((player.position() - 60.0).abs() < 0.001);
        player.shared.seeked_generation.store(player.shared.seek_generation.load(Ordering::Acquire), Ordering::Release);
        assert!((player.position() - 10.0).abs() < 0.001);
    }

    #[test]
    fn unsupported_pause_releases_output_and_preserves_position_and_seek() {
        let (mut player, _rx, c) = player_with_mock(
            180.0,
            25.0,
            || Err(cpal::Error::with_message(cpal::ErrorKind::UnsupportedOperation, "no hw pause")),
            || Ok(()),
        );

        player.set_paused(true);
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        player.keep_output_alive();

        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);
        assert_eq!(c.drops.load(Ordering::SeqCst), 1);
        assert!(player.output.is_none());
        assert!(!player.suspend_pending());
        assert!((player.position() - 25.0).abs() < 0.001);

        player.seek(55.0);
        assert!(player.output.is_none());
        assert!((player.position() - 55.0).abs() < 0.001);
    }

    #[test]
    fn stop_while_paused_drops_output_immediately_and_stop_while_playing_respects_skip_grace() {
        let (mut player, rx, c) = player_with_mock(180.0, 15.0, || Ok(()), || Ok(()));
        player.set_paused(true);
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);

        player.stop();
        assert_eq!(c.drops.load(Ordering::SeqCst), 1);
        assert!(player.output.is_none());
        assert!(!player.suspend_pending());
        assert!(rx.try_recv().is_err());

        // stopping while playing keeps the output warm during STOP_SUSPEND_DELAY for track skips
        let (mut player, rx, c) = player_with_mock(180.0, 15.0, || Ok(()), || Ok(()));
        player.stop();
        assert!(matches!(rx.try_recv(), Ok(Command::Stop)));
        assert!(player.suspend_pending());
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 0, "stop() must not cork during skip grace window");

        // once STOP_SUSPEND_DELAY elapses (and flush finishes), it corks cleanly
        player.suspend_since = Some(Instant::now() - STOP_SUSPEND_DELAY - Duration::from_millis(10));
        player.shared.flush.store(true, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 0);

        player.shared.flush.store(false, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);
        assert!(!player.suspend_pending());
    }

    #[test]
    fn lost_device_while_paused_drops_quietly_without_waking_new_output() {
        let (mut player, _rx, c) = player_with_mock(180.0, 20.0, || Ok(()), || Ok(()));
        player.set_paused(true);
        player.shared.silent_callbacks.store(SILENT_CALLBACKS_BEFORE_CORK, Ordering::Release);
        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);

        player.shared.lost.store(true, Ordering::Release);
        assert!(!player.keep_output_alive());
        assert_eq!(c.drops.load(Ordering::SeqCst), 1);
        assert!(player.output.is_none());
        assert!((player.position() - 20.0).abs() < 0.001);
        assert!(!player.suspend_pending());
    }

    #[test]
    fn pause_deadline_corks_even_if_callback_never_signals_silence() {
        let (mut player, _rx, c) = player_with_mock(180.0, 8.0, || Ok(()), || Ok(()));
        player.set_paused(true);
        player.suspend_since = Some(Instant::now() - SUSPEND_WAIT - Duration::from_millis(50));

        player.keep_output_alive();
        assert_eq!(c.pauses.load(Ordering::SeqCst), 1);
        assert!(!player.suspend_pending());
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn live_player_corks_pipewire_stream_on_pause_and_uncorks_on_resume() {
        fn make_wav(seconds: u32) -> Vec<u8> {
            let rate: u32 = 48_000;
            let channels: u16 = 2;
            let frames: u32 = rate * seconds;
            let data_bytes = frames * u32::from(channels) * 2;
            let mut wav = Vec::with_capacity(44 + data_bytes as usize);
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&channels.to_le_bytes());
            wav.extend_from_slice(&rate.to_le_bytes());
            wav.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
            wav.extend_from_slice(&(channels * 2).to_le_bytes());
            wav.extend_from_slice(&16u16.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&data_bytes.to_le_bytes());
            wav.resize(44 + data_bytes as usize, 0);
            wav
        }

        let exe_name = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "mochy_native".into());
        let pid_prop = format!("application.process.id = \"{}\"", std::process::id());
        let corked_state = || -> Option<String> {
            let out = std::process::Command::new("pactl").args(["list", "sink-inputs"]).output().ok()?;
            let text = String::from_utf8_lossy(&out.stdout);
            let mut cur_corked = None;
            let mut matched = false;
            for line in text.lines() {
                if line.starts_with("Sink Input #") {
                    if matched {
                        return cur_corked;
                    }
                    cur_corked = None;
                    matched = false;
                } else if let Some(val) = line.trim().strip_prefix("Corked:") {
                    cur_corked = Some(val.trim().to_string());
                } else if line.contains(&pid_prop) || line.contains(&exe_name) {
                    matched = true;
                }
            }
            matched.then_some(cur_corked).flatten()
        };

        let wav = make_wav(4);
        let buf = StreamBuffer::new();
        buf.set_total(wav.len() as u64);
        buf.push(&wav);
        buf.finish(true);

        let mut player = Player::new();
        player.set_volume(0.0);
        player.load_at(buf, 4.0, None, 0.0);

        let start = Instant::now();
        while !player.has_played_samples() && start.elapsed() < Duration::from_secs(3) {
            player.keep_output_alive();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(player.has_played_samples(), "player never started playing: {:?}", player.error());
        assert_eq!(corked_state().as_deref(), Some("no"), "expected uncorked while playing");

        // 1. Pause corks the PipeWire node cleanly
        player.set_paused(true);
        let pause_start = Instant::now();
        while player.suspend_pending() && pause_start.elapsed() < Duration::from_secs(1) {
            player.keep_output_alive();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!player.suspend_pending());
        assert!(player.output.as_ref().is_some_and(output::Output::is_paused));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(corked_state().as_deref(), Some("yes"), "expected PipeWire stream Corked: yes while paused");

        // 2. Normal seek while paused keeps the stream corked
        player.seek(2.0);
        assert!((player.position() - 2.0).abs() < 0.05);
        assert_eq!(corked_state().as_deref(), Some("yes"), "seek while paused must not uncork stream");

        // 3. Handoff seek while corked under an active tick loop succeeds every time and re-corks
        for iter in 0..5 {
            let target = 1.0 + iter as f64 * 0.25;
            let rx = player.seek_for_handoff(target);
            let deadline = Instant::now() + Duration::from_secs(1);
            let confirmed = loop {
                player.keep_output_alive();
                match rx.try_recv() {
                    Ok(ok) => break ok,
                    Err(mpsc::TryRecvError::Empty) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                    Err(e) => panic!("handoff seek iter {iter} failed: {e:?}"),
                }
            };
            assert!(confirmed, "handoff seek iter {iter} returned false");
            let recork = Instant::now();
            while player.suspend_pending() && recork.elapsed() < Duration::from_secs(1) {
                player.keep_output_alive();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!player.suspend_pending(), "iter {iter} failed to re-cork");
            assert_eq!(corked_state().as_deref(), Some("yes"), "iter {iter} should re-cork");
        }

        // 4. Resuming uncorks and advances smoothly
        player.set_paused(false);
        std::thread::sleep(Duration::from_millis(250));
        player.keep_output_alive();
        assert_eq!(corked_state().as_deref(), Some("no"), "expected uncorked after resume");
        assert!(player.position() > 2.05, "expected playhead to advance after resume, got {}", player.position());
        assert!(player.error().is_none(), "unexpected error: {:?}", player.error());

        // 5. Slow-stream take_over (load_at + immediate set_paused(true) while bytes arrive 60ms later)
        let slow_buf = StreamBuffer::new();
        let writer_buf = slow_buf.clone();
        let slow_wav = make_wav(4);
        let feeder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            writer_buf.set_total(slow_wav.len() as u64);
            writer_buf.push(&slow_wav);
            writer_buf.finish(true);
        });
        player.load_at(slow_buf, 4.0, None, 1.5);
        player.set_paused(true);
        let take_over_start = Instant::now();
        while player.suspend_pending() && take_over_start.elapsed() < Duration::from_secs(1) {
            player.keep_output_alive();
            std::thread::sleep(Duration::from_millis(10));
        }
        feeder.join().unwrap();
        assert!(!player.suspend_pending());
        assert!(!player.shared.flush.load(Ordering::Acquire), "slow take_over must not leave flush stuck");
        assert!((player.position() - 1.5).abs() < 0.05);
        assert_eq!(corked_state().as_deref(), Some("yes"));
    }
}
