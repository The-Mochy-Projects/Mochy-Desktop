// lines a music video up with the album audio. the video's own sound and the song are decoded,
// turned into onset envelopes (how much the sound rises from one moment
// to the next) and slid past each other; where they agree best is how far the video runs ahead,
// such as a spoken intro before the song starts. a weak or ambiguous match gives no offset, so the
// video is never moved further out of step than it would be without this

use mochy_core::youtube::innertube::InnerTube;
use mochy_core::youtube::wish::Wish;
use realfft::RealFftPlanner;
use crate::audio::stream::StreamBuffer;
use std::io::Cursor;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;

// envelope samples per second
const ENV_HZ: usize = 100;
// fft size for the spectral flux, about 21 ms at 48 kHz
const FFT_SIZE: usize = 2048;
// frequency bands the onsets are tracked in, and the range they cover
const BANDS: usize = 12;
const BAND_LOW_HZ: f32 = 80.0;
const BAND_HIGH_HZ: f32 = 10_000.0;
// how far back, in envelope samples, a band's level is compared against
const CONTRAST_FRAMES: usize = ENV_HZ;
// how much of the song's start is matched for the opening offset
const SONG_SECS: f64 = 50.0;
// the first, quick try: a short stretch of each, reaching intros up to about 25 s, and the longer
// stretch of the video tried when that finds nothing
const QUICK_SONG_SECS: f64 = 24.0;
const QUICK_VIDEO_SECS: f64 = 50.0;
const LONG_VIDEO_SECS: f64 = 110.0;
// ranges are fetched in pieces this big, this many at once
const PIECE_BYTES: u64 = 256 * 1024;
const PIECES_AT_ONCE: usize = 6;
// the furthest the video may run behind or ahead of the song
const MAX_BEHIND_SECS: f64 = 15.0;
const MAX_AHEAD_SECS: f64 = 60.0;
// at least this much of the song must overlap the video at a lag for it to count
const MIN_OVERLAP_SECS: f64 = 20.0;
// the best match must correlate at least this well, and beat the best one
// elsewhere by this much, before the video is moved
const MIN_SCORE: f32 = 0.3;
const MIN_LEAD: f32 = 0.1;
// bytes fetched per second of audio, generous for the 160 kbps streams youtube serves
const BYTES_PER_SEC: f64 = 24_000.0;
// the whole of both is fetched, so a cut in the middle of the video can be found too
const WHOLE_SECS: f64 = 600.0;
// after the start, the song is matched again in windows this long, this far apart
const WINDOW_SECS: f64 = 12.0;
const STEP_SECS: f64 = 4.0;
// how far a window's match may move from the offset so far: back a little, forward a lot, since a
// scene cut into the video pushes the song later in it
const DRIFT_BACK_SECS: f64 = 15.0;
const DRIFT_AHEAD_SECS: f64 = 60.0;
// a new offset counts once windows in a row agree on it
const AGREE_WINDOWS: usize = 2;

// how lining a music video up with the song came out
pub(crate) enum Sync {
    // (song second, seconds ahead) points, each holding until the next
    Matched(Vec<(f64, f64)>),
    // the video's sound isn't the song, usually a trailer or another video under the same name
    NotTheSong,
    // the sound couldn't be fetched or read, so nothing is known
    Unknown,
}

// a fast first answer from the start of both: the first stretch of the song against the first stretch
// of the video, small enough to fetch in a moment. a long intro that the short stretch can't reach is
// tried once more with longer ones
pub(crate) async fn quick_offset(innertube: &InnerTube, song_id: &str, video_id: &str) -> Sync {
    for (song_secs, video_secs) in [(QUICK_SONG_SECS, QUICK_VIDEO_SECS), (SONG_SECS, LONG_VIDEO_SECS)] {
        let (song, video) = tokio::join!(song_start(innertube, song_id, song_secs), fetch_start(innertube, video_id, video_secs));
        let (Some(song), Some(video)) = (song, video) else {
            return Sync::Unknown;
        };
        let found = tokio::task::spawn_blocking(move || {
            let song = onset_envelope(&decode_mono(&song, song_secs)?);
            let video = onset_envelope(&decode_mono(&video, video_secs)?);
            Some(best_offset(&song, &video))
        })
        .await
        .ok()
        .flatten();
        match found {
            Some(Some(offset)) => return Sync::Matched(vec![(0.0, offset)]),
            Some(None) => continue,
            None => return Sync::Unknown,
        }
    }
    Sync::NotTheSong
}

// the full answer from the whole of both: follows a scene or a pause cut into the middle of the video,
// so the picture skips the part that isn't the song
pub(crate) async fn full_offsets(innertube: &InnerTube, song_id: &str, video_id: &str) -> Option<Vec<(f64, f64)>> {
    let (song, video) = tokio::join!(song_start(innertube, song_id, WHOLE_SECS), fetch_start(innertube, video_id, WHOLE_SECS));
    let (song, video) = (song?, video?);
    tokio::task::spawn_blocking(move || offset_map(&onset_envelope(&decode_mono(&song, WHOLE_SECS)?), &onset_envelope(&decode_mono(&video, WHOLE_SECS)?)))
    .await
    .ok()
    .flatten()
}

// the songs being played or got ready to play, so lining up compares the video with the very audio that plays
// (a source's lossless copy, a file on this computer) instead of asking youtube for its own again, which it
// may not hand out. weak, so a song that's gone isn't kept in memory for this
static PLAYING: Mutex<Vec<(String, Weak<StreamBuffer>, Option<f64>)>> = Mutex::new(Vec::new());
// how many songs back are remembered, the one playing and the few got ready after it
const REMEMBERED: usize = 6;
// how long the playing audio gets to come in before youtube's copy is asked for instead
const PLAYING_WAIT: Duration = Duration::from_secs(15);
const WHOLE_WAIT: Duration = Duration::from_secs(60);
// a guess at a lossless stream's rate when its size isn't known yet, high so enough of it is waited for
const UNKNOWN_BYTES_PER_SEC: f64 = 200_000.0;

pub(crate) fn remember_audio(song_id: &str, buffer: &Arc<StreamBuffer>, duration: Option<f64>) {
    let Ok(mut playing) = PLAYING.lock() else { return };
    playing.retain(|(id, weak, _)| id != song_id && weak.strong_count() > 0);
    playing.push((song_id.to_string(), Arc::downgrade(buffer), duration));
    let extra = playing.len().saturating_sub(REMEMBERED);
    playing.drain(..extra);
}

fn playing_audio(song_id: &str) -> Option<(Arc<StreamBuffer>, Option<f64>)> {
    let playing = PLAYING.lock().ok()?;
    playing.iter().rev().find(|(id, _, _)| id == song_id).and_then(|(_, weak, duration)| Some((weak.upgrade()?, *duration)))
}

// how long lining up waits for the song's audio to start coming, since finding it at a source can take
// longer than finding the video
const PLAYING_APPEARS: Duration = Duration::from_secs(8);

// the song's first secs of audio: from what plays when it's here, or else youtube's copy
async fn song_start(innertube: &InnerTube, id: &str, secs: f64) -> Option<Vec<u8>> {
    let looking = std::time::Instant::now();
    let mut playing = playing_audio(id);
    while playing.is_none() && looking.elapsed() < PLAYING_APPEARS {
        tokio::time::sleep(Duration::from_millis(150)).await;
        playing = playing_audio(id);
    }
    if let Some((buffer, duration)) = playing {
        let started = std::time::Instant::now();
        let per_sec = match (buffer.total(), duration) {
            (Some(total), Some(length)) if length > 1.0 => total as f64 / length,
            _ => UNKNOWN_BYTES_PER_SEC,
        };
        // a little past secs, for the file's header and a bitrate that runs higher at the start
        let want = (secs * per_sec * 1.1) as usize + 64 * 1024;
        let wait = if secs >= WHOLE_SECS { WHOLE_WAIT } else { PLAYING_WAIT };
        while started.elapsed() < wait {
            if let Some(bytes) = buffer.prefix(want) {
                return Some(bytes);
            }
            if buffer.failed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    fetch_start(innertube, id, secs).await
}

async fn fetch_start(innertube: &InnerTube, id: &str, secs: f64) -> Option<Vec<u8>> {
    // the same stream the song plays from, so its link is usually already known
    let info = innertube.stream(id, &Wish::default()).await.ok()?;
    if info.is_hls {
        return None;
    }
    let want = (secs * BYTES_PER_SEC) as u64;
    let end = info.content_length.map_or(want, |len| want.min(len.saturating_sub(1)));
    fetch_in_pieces(innertube.play_http(), &info.url, &info.headers, end).await
}

// youtube hands out a big range slowly but many small ones quickly, so the bytes up to end come in
// pieces fetched side by side
async fn fetch_in_pieces(http: reqwest::Client, url: &str, headers: &std::collections::HashMap<String, String>, end: u64) -> Option<Vec<u8>> {
    let mut pieces = tokio::task::JoinSet::new();
    let count = end / PIECE_BYTES + 1;
    let limit = std::sync::Arc::new(tokio::sync::Semaphore::new(PIECES_AT_ONCE));
    for i in 0..count {
        let (from, to) = (i * PIECE_BYTES, ((i + 1) * PIECE_BYTES - 1).min(end));
        let (http, url, headers, limit) = (http.clone(), url.to_string(), headers.clone(), limit.clone());
        pieces.spawn(async move {
            let _turn = limit.acquire_owned().await.ok()?;
            let mut req = http.get(&url).header("Range", format!("bytes={from}-{to}")).timeout(Duration::from_secs(20));
            for (k, v) in &headers {
                req = req.header(k, v);
            }
            let resp = req.send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            Some((i, resp.bytes().await.ok()?.to_vec()))
        });
    }
    let mut got: Vec<(u64, Vec<u8>)> = Vec::with_capacity(count as usize);
    while let Some(done) = pieces.join_next().await {
        got.push(done.ok()??);
    }
    got.sort_by_key(|(i, _)| *i);
    Some(got.into_iter().flat_map(|(_, bytes)| bytes).collect())
}

// decoded mono audio and its sample rate
struct Mono {
    samples: Vec<f32>,
    rate: usize,
}

// decodes up to secs of a partly downloaded m4a or webm file into mono
fn decode_mono(bytes: &[u8], secs: f64) -> Option<Mono> {
    // read front to back only: a file cut off part way can't be seeked to its end, which webm needs
    // when it can seek
    let source = MediaSourceStream::new(Box::new(ReadOnlySource::new(Cursor::new(bytes.to_vec()))), MediaSourceStreamOptions::default());
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), source, FormatOptions::default(), MetadataOptions::default())
        .ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let track_id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio())?.clone();
    let mut decoder = crate::audio::decode::codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).ok()?;
    let rate = params.sample_rate.unwrap_or(48_000) as usize;
    let limit = (secs * rate as f64) as usize;
    let mut samples = Vec::with_capacity(limit);
    let mut scratch = Vec::new();
    while samples.len() < limit {
        let Ok(Some(packet)) = format.next_packet() else { break };
        if packet.track_id != track_id {
            continue;
        }
        let Ok(decoded) = decoder.decode(&packet) else { continue };
        let channels = decoded.spec().channels().count().max(1);
        scratch.clear();
        decoded.copy_to_vec_interleaved::<f32>(&mut scratch);
        samples.extend(scratch.chunks(channels).map(|f| f.iter().sum::<f32>() / channels as f32));
    }
    samples.truncate(limit);
    (samples.len() > rate * 5).then_some(Mono { samples, rate })
}

// the positive spectral flux of the audio at ENV_HZ, normalised to zero mean and unit spread
// onset strength per frequency band, frame after frame: BANDS values per frame. looking at bands
// separately keeps a steady beat from matching itself at every bar, since the instruments on top
// of it only line up at the right place
fn onset_envelope(audio: &Mono) -> Vec<f32> {
    let hop = (audio.rate / ENV_HZ).max(1);
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let window: Vec<f32> = (0..FFT_SIZE).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT_SIZE as f32).cos()).collect();
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let band_of = band_map(audio.rate, spectrum.len());
    let mut levels = Vec::new();
    let mut start = 0;
    while start + FFT_SIZE <= audio.samples.len() {
        for (i, x) in input.iter_mut().enumerate() {
            *x = audio.samples[start + i] * window[i];
        }
        if fft.process(&mut input, &mut spectrum).is_err() {
            break;
        }
        let mut energy = [0.0f32; BANDS];
        for (bin, band) in spectrum.iter().zip(&band_of) {
            if let Some(b) = band {
                energy[*b] += bin.norm_sqr();
            }
        }
        for b in 0..BANDS {
            levels.push((1.0 + 1000.0 * energy[b]).ln());
        }
        start += hop;
    }
    // how each band stands against its own last second: which notes are sounding, rather than
    // only when something starts, so a beat shifted by a bar no longer matches itself
    let frames = levels.len() / BANDS;
    let mut env = vec![0.0f32; frames * BANDS];
    for b in 0..BANDS {
        let mut sum = 0.0f32;
        for t in 0..frames {
            let level = levels[t * BANDS + b];
            sum += level;
            if t >= CONTRAST_FRAMES {
                sum -= levels[(t - CONTRAST_FRAMES) * BANDS + b];
            }
            let mean = sum / (t + 1).min(CONTRAST_FRAMES) as f32;
            let rise = if t > 0 { (level - levels[(t - 1) * BANDS + b]).max(0.0) } else { 0.0 };
            env[t * BANDS + b] = (level - mean) + rise;
        }
    }
    // each band on the same footing, however loud it is
    for b in 0..BANDS {
        let mut band: Vec<f32> = env.iter().skip(b).step_by(BANDS).copied().collect();
        normalise(&mut band);
        for (i, v) in band.into_iter().enumerate() {
            env[i * BANDS + b] = v;
        }
    }
    env
}

// which band each fft bin falls in, spaced evenly in pitch from BAND_LOW_HZ up to BAND_HIGH_HZ
fn band_map(rate: usize, bins: usize) -> Vec<Option<usize>> {
    let (low, high) = (BAND_LOW_HZ.ln(), (BAND_HIGH_HZ.min(rate as f32 / 2.0)).ln());
    (0..bins)
        .map(|i| {
            let hz = i as f32 * rate as f32 / FFT_SIZE as f32;
            if hz < BAND_LOW_HZ || hz.ln() >= high {
                return None;
            }
            Some((((hz.ln() - low) / (high - low)) * BANDS as f32).floor().min(BANDS as f32 - 1.0) as usize)
        })
        .collect()
}

fn normalise(env: &mut [f32]) {
    if env.is_empty() {
        return;
    }
    let mean = env.iter().sum::<f32>() / env.len() as f32;
    let spread = (env.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / env.len() as f32).sqrt();
    for x in env.iter_mut() {
        *x = if spread > 1e-6 { (*x - mean) / spread } else { 0.0 };
    }
}

// the opening offset from the first stretch of the song, then windows along the rest of it, moving to
// a new offset where enough of them agree that the video has jumped
fn offset_map(song: &[f32], video: &[f32]) -> Option<Vec<(f64, f64)>> {
    let head = song.len().min((SONG_SECS * ENV_HZ as f64) as usize * BANDS);
    let first = best_offset(&song[..head], video)?;
    let mut points = vec![(0.0, first)];
    let frames = song.len() / BANDS;
    let (window, step) = ((WINDOW_SECS * ENV_HZ as f64) as usize, (STEP_SECS * ENV_HZ as f64) as usize);
    let mut current = first;
    // a different offset seen in the last windows, and where it was first seen
    let mut pending: Option<(f64, usize, usize)> = None;
    let mut start = step;
    while start + window <= frames {
        let found = window_offset(song, video, start, window, current);
        match found {
            Some(offset) if (offset - current).abs() > 0.3 => {
                let (seen, count, from) = match pending {
                    Some((p, count, from)) if (p - offset).abs() <= 0.3 => (p, count + 1, from),
                    _ => (offset, 1, start),
                };
                if count >= AGREE_WINDOWS {
                    let at = cut_point(song, video, from.saturating_sub(step), from + window, current, seen);
                    points.push((at as f64 / ENV_HZ as f64, seen));
                    current = seen;
                    pending = None;
                } else {
                    pending = Some((seen, count, from));
                }
            }
            Some(_) => pending = None,
            None => {}
        }
        start += step;
    }
    Some(points)
}

// the offset one window of the song matches best, near the current one, when it clearly wins
fn window_offset(song: &[f32], video: &[f32], start: usize, len: usize, current: f64) -> Option<f64> {
    let video_frames = video.len() / BANDS;
    let a = &song[start * BANDS..(start + len) * BANDS];
    let centre = (current * ENV_HZ as f64).round() as i64;
    let (low, high) = (centre - (DRIFT_BACK_SECS * ENV_HZ as f64) as i64, centre + (DRIFT_AHEAD_SECS * ENV_HZ as f64) as i64);
    let scores: Vec<(i64, f32)> = (low..=high)
        .filter_map(|lag| {
            let at = start as i64 + lag;
            if at < 0 || at as usize + len > video_frames {
                return None;
            }
            let b = &video[at as usize * BANDS..(at as usize + len) * BANDS];
            Some((lag, a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() / a.len() as f32))
        })
        .collect();
    let &(lag, best) = scores.iter().max_by(|x, y| x.1.total_cmp(&y.1))?;
    let runner_up = scores.iter().filter(|(l, _)| (l - lag).abs() > ENV_HZ as i64 / 2).map(|(_, s)| *s).fold(f32::MIN, f32::max);
    (best >= MIN_SCORE && best - runner_up >= MIN_LEAD).then_some(lag as f64 / ENV_HZ as f64)
}

// where between from and to the song stops matching the video at the old offset and starts matching
// it at the new one, judged in short stretches
fn cut_point(song: &[f32], video: &[f32], from: usize, to: usize, old: f64, new: f64) -> usize {
    let short = ENV_HZ * 2;
    let video_frames = video.len() / BANDS;
    let score = |start: usize, offset: f64| -> f32 {
        let at = start as i64 + (offset * ENV_HZ as f64).round() as i64;
        if at < 0 || at as usize + short > video_frames || start + short > song.len() / BANDS {
            return f32::MIN;
        }
        let a = &song[start * BANDS..(start + short) * BANDS];
        let b = &video[at as usize * BANDS..(at as usize + short) * BANDS];
        a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>()
    };
    let mut t = from;
    while t + short <= to {
        if score(t, new) > score(t, old) {
            return t;
        }
        t += ENV_HZ / 4;
    }
    to.saturating_sub(short)
}

// the offset in force at a second of the song
pub(crate) fn offset_at(points: &[(f64, f64)], seconds: f64) -> f64 {
    points.iter().take_while(|(at, _)| *at <= seconds).last().or(points.first()).map_or(0.0, |(_, offset)| *offset)
}

// how many seconds the video envelope runs ahead of the song envelope, when one lag clearly wins
fn best_offset(song: &[f32], video: &[f32]) -> Option<f64> {
    let behind = (MAX_BEHIND_SECS * ENV_HZ as f64) as i64;
    let ahead = (MAX_AHEAD_SECS * ENV_HZ as f64) as i64;
    let min_overlap = (MIN_OVERLAP_SECS * ENV_HZ as f64) as usize;
    let (song_frames, video_frames) = (song.len() / BANDS, video.len() / BANDS);
    let scores: Vec<(i64, f32)> = (-behind..=ahead)
        .filter_map(|lag| {
            // song frame t lines up with video frame t + lag
            let from = (-lag).max(0) as usize;
            let to = song_frames.min((video_frames as i64 - lag).max(0) as usize);
            if to <= from || to - from < min_overlap {
                return None;
            }
            let a = &song[from * BANDS..to * BANDS];
            let at = (from as i64 + lag) as usize * BANDS;
            let b = &video[at..at + a.len()];
            let sum: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            Some((lag, sum / a.len() as f32))
        })
        .collect();
    let (best_at, &(lag, best)) = scores.iter().enumerate().max_by(|a, b| a.1 .1.total_cmp(&b.1 .1))?;
    // the best score at least half a second away, so the peak's own shoulders don't count
    let runner_up = scores.iter().filter(|(l, _)| (l - lag).abs() > ENV_HZ as i64 / 2).map(|(_, s)| *s).fold(f32::MIN, f32::max);
    if best < MIN_SCORE || best - runner_up < MIN_LEAD {
        return None;
    }
    // a parabola through the peak and its neighbours places it between envelope samples
    let mut refined = lag as f64;
    if best_at > 0 && best_at + 1 < scores.len() {
        let (l, c, r) = (scores[best_at - 1].1 as f64, best as f64, scores[best_at + 1].1 as f64);
        let denom = l - 2.0 * c + r;
        if denom.abs() > 1e-9 {
            refined += (0.5 * (l - r) / denom).clamp(-0.5, 0.5);
        }
    }
    Some(refined / ENV_HZ as f64)
}

#[cfg(test)]
mod tests {

    // a song that's playing lines up from its own audio, without asking youtube
    #[tokio::test]
    async fn lines_up_from_the_playing_audio() {
        let buffer = StreamBuffer::new();
        buffer.set_total(1_000_000);
        buffer.push(&vec![7u8; 400_000]);
        remember_audio("playing-song", &buffer, Some(100.0));
        let innertube = InnerTube::new();
        // 24 seconds of a 10 kB a second file, plus room for the header
        let got = song_start(&innertube, "playing-song", 24.0).await.unwrap();
        assert_eq!(got.len(), (24.0 * 10_000.0 * 1.1) as usize + 64 * 1024);
        // the whole song waits for the download to finish, then takes all of it
        buffer.push(&vec![7u8; 600_000]);
        buffer.finish(true);
        assert_eq!(song_start(&innertube, "playing-song", WHOLE_SECS).await.unwrap().len(), 1_000_000);
    }

    use super::*;

    const VIDEO_SECS: f64 = 110.0;

    // a kick on every half second, the same all through, with short tones of changing pitch on top
    fn beat_with_melody(rate: usize, secs: f64, lead_in: f64) -> Mono {
        let mut samples = vec![0.0f32; (secs * rate as f64) as usize];
        let mut add = |at: f64, hz: f32, len: f64, gain: f32| {
            let first = (at * rate as f64) as usize;
            for i in 0..(len * rate as f64) as usize {
                if let Some(s) = samples.get_mut(first + i) {
                    let t = i as f32 / rate as f32;
                    *s += gain * (std::f32::consts::TAU * hz * t).sin() * (-t * 12.0).exp();
                }
            }
        };
        let mut t = 0.0;
        while t + lead_in < secs {
            add(t + lead_in, 60.0, 0.3, 0.8);
            t += 0.5;
        }
        let mut seed = 11u32;
        let mut t = 0.25;
        while t + lead_in < secs {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let hz = 300.0 + (seed >> 16) as f32 % 2500.0;
            add(t + lead_in, hz, 0.2, 0.4);
            t += 0.5;
        }
        Mono { samples, rate }
    }

    #[test]
    fn a_scene_cut_into_the_video_moves_the_offset_where_the_song_resumes() {
        // the video has a 7 s intro, then 15 s of something else cut in at 60 s of the song
        let song = beat_with_melody(48_000, 150.0, 0.0);
        let mut video = beat_with_melody(48_000, 7.0, 0.0);
        video.samples.iter_mut().for_each(|s| *s = 0.0);
        let rate = song.rate;
        video.samples.extend_from_slice(&song.samples[..60 * rate]);
        let mut seed = 3u32;
        video.samples.extend((0..15 * rate).map(|_| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            ((seed >> 16) as f32 / 32_768.0 - 1.0) * 0.2
        }));
        video.samples.extend_from_slice(&song.samples[60 * rate..]);
        let points = offset_map(&onset_envelope(&song), &onset_envelope(&video)).expect("a clear match");
        assert!((offset_at(&points, 30.0) - 7.0).abs() < 0.05, "{points:?}");
        assert!((offset_at(&points, 100.0) - 22.0).abs() < 0.05, "{points:?}");
        let cut = points.iter().find(|(_, o)| (o - 22.0).abs() < 0.05).unwrap().0;
        assert!((cut - 60.0).abs() < 1.5, "cut found at {cut}");
    }

    #[test]
    fn a_steady_beat_lines_up_by_what_plays_on_top_of_it() {
        let song = onset_envelope(&beat_with_melody(48_000, SONG_SECS, 0.0));
        let video = onset_envelope(&beat_with_melody(44_100, VIDEO_SECS, 7.0));
        let offset = best_offset(&song, &video).expect("a clear match");
        assert!((offset - 7.0).abs() < 0.05, "found {offset}");
    }

    // a click track with uneven gaps, so only one alignment lines its clicks up
    fn clicks(rate: usize, secs: f64, lead_in: f64) -> Mono {
        let mut samples = vec![0.0f32; (secs * rate as f64) as usize];
        let mut seed = 7u32;
        let mut t = 0.3;
        while t < secs - lead_in {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let at = ((t + lead_in) * rate as f64) as usize;
            for i in 0..(rate / 100) {
                if let Some(s) = samples.get_mut(at + i) {
                    *s = if i % 2 == 0 { 0.8 } else { -0.8 };
                }
            }
            t += 0.25 + (seed >> 16) as f64 / 65_536.0 * 0.5;
        }
        Mono { samples, rate }
    }

    #[test]
    fn finds_how_far_a_video_intro_pushes_the_song_back() {
        let song = onset_envelope(&clicks(48_000, SONG_SECS, 0.0));
        let video = onset_envelope(&clicks(44_100, VIDEO_SECS, 12.37));
        let offset = best_offset(&song, &video).expect("a clear match");
        assert!((offset - 12.37).abs() < 0.05, "offset {offset}");
    }

    #[test]
    fn finds_a_video_that_starts_later_into_the_song() {
        let song = onset_envelope(&clicks(48_000, 70.0, 6.0));
        let song = song[..(SONG_SECS as usize * ENV_HZ * BANDS)].to_vec();
        let video = onset_envelope(&clicks(48_000, VIDEO_SECS, 0.0));
        let offset = best_offset(&song, &video).expect("a clear match");
        assert!((offset + 6.0).abs() < 0.05, "offset {offset}");
    }

    #[test]
    fn unrelated_audio_gives_no_offset() {
        let song = onset_envelope(&clicks(48_000, SONG_SECS, 0.0));
        let mut noise = Mono { samples: vec![0.0; (VIDEO_SECS * 48_000.0) as usize], rate: 48_000 };
        let mut seed = 99u32;
        for s in noise.samples.iter_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *s = (seed >> 8) as f32 / 16_777_216.0 - 0.5;
        }
        assert_eq!(best_offset(&song, &onset_envelope(&noise)), None);
    }
}

// decodes the start of a webm file cut off part way, as a ranged download leaves it. set
// MOCHY_TEST_WEBM to such a file
#[cfg(test)]
mod cut_file_tests {
    #[test]
    #[ignore = "needs MOCHY_TEST_WEBM"]
    fn a_cut_off_webm_still_decodes() {
        let bytes = std::fs::read(std::env::var("MOCHY_TEST_WEBM").unwrap()).unwrap();
        let mono = super::decode_mono(&bytes, super::SONG_SECS).expect("decodes");
        assert!(mono.samples.len() as f64 / mono.rate as f64 > 40.0);
    }
}
