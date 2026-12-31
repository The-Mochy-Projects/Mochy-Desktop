// lines a music video up with the album audio. the video's own sound and the song are decoded
// for their first stretch, turned into onset envelopes (how much the sound rises from one moment
// to the next) and slid past each other; where they agree best is how far the video runs ahead,
// such as a spoken intro before the song starts. a weak or ambiguous match gives no offset, so the
// video is never moved further out of step than it would be without this

use mochy_core::youtube::innertube::InnerTube;
use mochy_core::youtube::wish::Wish;
use realfft::RealFftPlanner;
use std::io::Cursor;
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
// how much of the song and of the video's sound are compared
const SONG_SECS: f64 = 50.0;
const VIDEO_SECS: f64 = 110.0;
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

// how many seconds the video's picture runs ahead of the song (positive when the video has an
// intro), or none when the two can't be matched with confidence
pub(crate) async fn music_video_offset(innertube: &InnerTube, song_id: &str, video_id: &str) -> Option<f64> {
    if song_id == video_id {
        return None;
    }
    let (song, video) = tokio::join!(fetch_start(innertube, song_id, SONG_SECS), fetch_start(innertube, video_id, VIDEO_SECS));
    let (song, video) = (song?, video?);
    tokio::task::spawn_blocking(move || {
        let song = onset_envelope(&decode_mono(&song, SONG_SECS)?);
        let video = onset_envelope(&decode_mono(&video, VIDEO_SECS)?);
        best_offset(&song, &video)
    })
    .await
    .ok()
    .flatten()
}

async fn fetch_start(innertube: &InnerTube, id: &str, secs: f64) -> Option<Vec<u8>> {
    // the low quality stream is enough to line the two up, and starts sooner
    let wish = Wish { is_high: false, ..Wish::default() };
    let info = innertube.stream(id, &wish).await.ok()?;
    if info.is_hls {
        return None;
    }
    let want = (secs * BYTES_PER_SEC) as u64;
    let end = info.content_length.map_or(want, |len| want.min(len.saturating_sub(1)));
    let mut req = innertube.play_http().get(&info.url).header("Range", format!("bytes=0-{end}")).timeout(Duration::from_secs(20));
    for (k, v) in &info.headers {
        req = req.header(k, v);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.bytes().await.ok().map(|b| b.to_vec())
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
    use super::*;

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
