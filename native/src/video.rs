// pure rust hls and mp4 video downloader, iso bmff demuxer and h.264 decoder for animated covers, artist banners and youtube music videos on every platform

use crate::backend::Wake;
use crate::canvas::{LiveBackdrop, SoftBlur};
use crate::gfx::{Gpu, ImageId, Renderer, YuvPlanes};
use mochy_core::youtube::models::VideoStreamInfo;
use crate::h264::{shown_places, H264Decoder};
use rust_h264::decoder::{ChromaFormat, Frame};
use rust_h264::nal::parse_avcc_config;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// keeps single clip downloads bounded so a bad playlist can never fill disk or ram
const MAX_CLIP_BYTES: usize = 36 * 1024 * 1024;
const MAX_PLAYLIST_SECS: f64 = 30.0;
const HIBERNATE_AFTER: Duration = Duration::from_secs(2);

// double buffered rgba slot so video threads hand frames to the gpu with zero per frame heap allocations
#[derive(Default)]
pub(crate) struct FrameSlot {
    ready: Option<Vec<u8>>,
    spare: Option<Vec<u8>>,
}

impl FrameSlot {
    pub(crate) fn publish(&mut self, buf: &mut Vec<u8>) {
        let len = buf.len();
        let mut next = self.spare.take().or_else(|| self.ready.take()).unwrap_or_else(|| vec![0u8; len]);
        if next.len() != len {
            next.resize(len, 0);
        }
        std::mem::swap(buf, &mut next);
        self.ready = Some(next);
    }

    pub(crate) fn take_ready(&mut self) -> Option<Vec<u8>> {
        self.ready.take()
    }

    pub(crate) fn recycle(&mut self, buf: Vec<u8>) {
        if self.spare.is_none() {
            self.spare = Some(buf);
        }
    }

    // Keep the decoder lock free while the GPU copies a frame.
    pub(crate) fn upload(slot: &Mutex<Self>, gpu: &Gpu, renderer: &mut Renderer, texture: &mut Option<ImageId>, w: u32, h: u32) -> Option<ImageId> {
        let frame = slot.lock().ok().and_then(|mut s| s.take_ready());
        if let Some(rgba) = frame {
            if let Some(id) = *texture {
                renderer.update_image_premul(gpu, id, w, h, &rgba);
            } else {
                *texture = Some(renderer.upload_image_premul(gpu, w, h, &rgba));
            }
            if let Ok(mut s) = slot.lock() {
                s.recycle(rgba);
            }
        }
        *texture
    }

    // frees both frame buffers when the decoder sleeps so offscreen covers hold no rgba memory
    pub(crate) fn clear(&mut self) {
        self.ready = None;
        self.spare = None;
    }
}

// single shared http client for youtube video streaming so tls cert stores are never duplicated per song
fn yt_http_client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT.get_or_init(|| reqwest::Client::builder().timeout(Duration::from_secs(20)).build().ok()).as_ref()
}

// one video sample inside a cached mp4 or fragmented mp4 file
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub offset: usize,
    pub size: usize,
    pub duration: u32,
    // how long after its turn to decode the frame is shown, since some lean on a frame that comes later
    pub shown_late: i32,
}

// parsed h.264 video track ready for looping decode without copying sample bytes
pub(crate) struct Mp4Track {
    pub avcc: Vec<u8>,
    pub samples: Vec<Sample>,
    pub timescale: u32,
}

impl Mp4Track {
    // parses either a plain mp4 (stbl) or an apple fragmented mp4 (moov plus moof and mdat)
    pub(crate) fn parse(data: &[u8]) -> Option<Self> {
        let mut track_id = 0u32;
        let mut timescale = 0u32;
        let mut avcc: Option<Vec<u8>> = None;
        let mut samples: Vec<Sample> = Vec::new();
        let mut trex_dur = 0u32;
        let mut trex_size = 0u32;

        // first pass reads moov so track id, timescale and codec setup are known before any fragments
        for b in boxes(data) {
            if &b.kind != b"moov" {
                continue;
            }
            for child in boxes(b.payload) {
                if &child.kind == b"trak" {
                    if let Some(found) = parse_video_trak(child.payload) {
                        track_id = found.track_id;
                        timescale = found.timescale;
                        avcc = Some(found.avcc);
                        if !found.samples.is_empty() {
                            samples = found.samples;
                        }
                    }
                }
            }
            if track_id != 0 {
                for child in boxes(b.payload) {
                    if &child.kind == b"mvex" {
                        for mv in boxes(child.payload) {
                            if &mv.kind == b"trex" && mv.payload.len() >= 20 {
                                let tid = u32_be(&mv.payload[4..8]);
                                if tid == track_id {
                                    trex_dur = u32_be(&mv.payload[12..16]);
                                    trex_size = u32_be(&mv.payload[16..20]);
                                }
                            }
                        }
                    }
                }
            }
            break;
        }

        let avcc = avcc?;
        // check the codec config record before trusting the track
        parse_avcc_config(&avcc).ok()?;

        // fragmented mp4s carry their samples in moof and mdat pairs after moov
        if samples.is_empty() {
            let top: Vec<Mp4Box<'_>> = boxes(data).collect();
            for (idx, b) in top.iter().enumerate() {
                if &b.kind != b"moof" {
                    continue;
                }
                let next_mdat_payload = top
                    .get(idx + 1)
                    .filter(|n| &n.kind == b"mdat")
                    .map(|n| n.file_offset + n.header_len);
                parse_moof(b.payload, b.file_offset, next_mdat_payload, track_id, trex_dur, trex_size, data.len(), &mut samples);
            }
        }

        if samples.is_empty() {
            return None;
        }
        Some(Self { avcc, samples, timescale })
    }

    // average seconds per frame from the container, falling back to 24fps when durations are absent
    pub(crate) fn frame_duration(&self, decoder_fps: Option<f64>) -> Duration {
        if self.timescale > 0 {
            let total_ticks: u64 = self.samples.iter().map(|s| s.duration as u64).sum();
            if total_ticks > 0 {
                let secs = (total_ticks as f64 / self.samples.len() as f64) / self.timescale as f64;
                if secs.is_finite() && (0.01..=0.25).contains(&secs) {
                    return Duration::from_secs_f64(secs);
                }
            }
        }
        let fps = decoder_fps.filter(|f| f.is_finite() && *f >= 10.0 && *f <= 60.0).unwrap_or(24.0);
        Duration::from_secs_f64(1.0 / fps)
    }
}

struct ParsedTrak {
    track_id: u32,
    timescale: u32,
    avcc: Vec<u8>,
    samples: Vec<Sample>,
}

fn parse_video_trak(trak: &[u8]) -> Option<ParsedTrak> {
    let mut track_id = 0u32;
    let mut is_video = false;
    let mut timescale = 0u32;
    let mut avcc: Option<Vec<u8>> = None;
    let mut samples = Vec::new();

    for b in boxes(trak) {
        match &b.kind {
            b"tkhd" => {
                if let Some(tid) = parse_tkhd_id(b.payload) {
                    track_id = tid;
                }
            }
            b"mdia" => {
                for mb in boxes(b.payload) {
                    match &mb.kind {
                        b"hdlr" => {
                            if mb.payload.len() >= 12 && &mb.payload[8..12] == b"vide" {
                                is_video = true;
                            }
                        }
                        b"mdhd" => {
                            if let Some(ts) = parse_mdhd_timescale(mb.payload) {
                                timescale = ts;
                            }
                        }
                        b"minf" => {
                            for minf in boxes(mb.payload) {
                                if &minf.kind == b"stbl" {
                                    let (found_avcc, found_samples) = parse_stbl(minf.payload);
                                    if found_avcc.is_some() {
                                        avcc = found_avcc;
                                    }
                                    if !found_samples.is_empty() {
                                        samples = found_samples;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if !is_video {
        return None;
    }
    Some(ParsedTrak { track_id, timescale, avcc: avcc?, samples })
}

fn parse_tkhd_id(payload: &[u8]) -> Option<u32> {
    let ver = *payload.first()?;
    if ver == 0 && payload.len() >= 16 {
        Some(u32_be(&payload[12..16]))
    } else if ver == 1 && payload.len() >= 24 {
        Some(u32_be(&payload[20..24]))
    } else {
        None
    }
}

fn parse_mdhd_timescale(payload: &[u8]) -> Option<u32> {
    let ver = *payload.first()?;
    if ver == 0 && payload.len() >= 16 {
        Some(u32_be(&payload[12..16]))
    } else if ver == 1 && payload.len() >= 24 {
        Some(u32_be(&payload[20..24]))
    } else {
        None
    }
}

fn parse_stbl(stbl: &[u8]) -> (Option<Vec<u8>>, Vec<Sample>) {
    let mut avcc = None;
    let mut stts: Vec<(u32, u32)> = Vec::new();
    let mut ctts: Vec<(u32, i32)> = Vec::new();
    let mut stsc: Vec<(u32, u32)> = Vec::new();
    let mut sizes: Vec<u32> = Vec::new();
    let mut chunk_offsets: Vec<u64> = Vec::new();

    for b in boxes(stbl) {
        match &b.kind {
            b"stsd" => {
                if b.payload.len() >= 8 {
                    for entry in boxes(&b.payload[8..]) {
                        if matches!(&entry.kind, b"avc1" | b"avc3") && entry.payload.len() > 78 {
                            for sub in boxes(&entry.payload[78..]) {
                                if &sub.kind == b"avcC" {
                                    avcc = Some(sub.payload.to_vec());
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            b"stts" if b.payload.len() >= 8 => {
                let count = u32_be(&b.payload[4..8]) as usize;
                let max = (b.payload.len() - 8) / 8;
                for i in 0..count.min(max) {
                    let o = 8 + i * 8;
                    stts.push((u32_be(&b.payload[o..o + 4]), u32_be(&b.payload[o + 4..o + 8])));
                }
            }
            b"ctts" if b.payload.len() >= 8 => {
                let count = u32_be(&b.payload[4..8]) as usize;
                ctts = b.payload[8..].chunks_exact(8).take(count).map(|entry| (u32_be(&entry[..4]), u32_be(&entry[4..]) as i32)).collect();
            }
            b"stsc" if b.payload.len() >= 8 => {
                let count = u32_be(&b.payload[4..8]) as usize;
                let max = (b.payload.len() - 8) / 12;
                for i in 0..count.min(max) {
                    let o = 8 + i * 12;
                    stsc.push((u32_be(&b.payload[o..o + 4]), u32_be(&b.payload[o + 4..o + 8])));
                }
            }
            b"stsz" if b.payload.len() >= 12 => {
                let uniform = u32_be(&b.payload[4..8]);
                let count = u32_be(&b.payload[8..12]) as usize;
                if uniform != 0 {
                    sizes = vec![uniform; count.min(60_000)];
                } else {
                    let max = (b.payload.len() - 12) / 4;
                    sizes.reserve(count.min(max));
                    for i in 0..count.min(max) {
                        let o = 12 + i * 4;
                        sizes.push(u32_be(&b.payload[o..o + 4]));
                    }
                }
            }
            b"stco" if b.payload.len() >= 8 => {
                let count = u32_be(&b.payload[4..8]) as usize;
                let max = (b.payload.len() - 8) / 4;
                for i in 0..count.min(max) {
                    let o = 8 + i * 4;
                    chunk_offsets.push(u32_be(&b.payload[o..o + 4]) as u64);
                }
            }
            b"co64" if b.payload.len() >= 8 => {
                let count = u32_be(&b.payload[4..8]) as usize;
                let max = (b.payload.len() - 8) / 8;
                for i in 0..count.min(max) {
                    let o = 8 + i * 8;
                    chunk_offsets.push(u64_be(&b.payload[o..o + 8]));
                }
            }
            _ => {}
        }
    }

    if sizes.is_empty() || chunk_offsets.is_empty() || stsc.is_empty() {
        return (avcc, Vec::new());
    }

    // expand stts into a duration lookup without allocating huge vectors on malformed counts
    let mut stts_idx = 0usize;
    let mut stts_rem = stts.first().map_or(0, |e| e.0);
    let mut next_dur = || -> u32 {
        while stts_idx < stts.len() && stts_rem == 0 {
            stts_idx += 1;
            stts_rem = stts.get(stts_idx).map_or(0, |e| e.0);
        }
        if stts_rem > 0 {
            stts_rem -= 1;
            stts[stts_idx].1
        } else {
            0
        }
    };

    let mut late = ctts.iter().flat_map(|&(count, late)| std::iter::repeat_n(late, count as usize));
    let mut out = Vec::with_capacity(sizes.len());
    let mut sample_idx = 0usize;
    for (ci, &chunk_off) in chunk_offsets.iter().enumerate() {
        let chunk_num = (ci + 1) as u32;
        let per_chunk = stsc
            .iter()
            .rev()
            .find(|(first, _)| *first <= chunk_num)
            .map_or(0, |(_, n)| *n) as usize;
        let mut cursor = chunk_off as usize;
        for _ in 0..per_chunk {
            let Some(&sz) = sizes.get(sample_idx) else { break };
            let dur = next_dur();
            out.push(Sample { offset: cursor, size: sz as usize, duration: dur, shown_late: late.next().unwrap_or(0) });
            cursor = cursor.saturating_add(sz as usize);
            sample_idx += 1;
        }
    }
    (avcc, out)
}

#[allow(clippy::too_many_arguments)]
fn parse_moof(
    moof: &[u8],
    moof_offset: usize,
    next_mdat_payload: Option<usize>,
    video_track_id: u32,
    trex_dur: u32,
    trex_size: u32,
    file_len: usize,
    out: &mut Vec<Sample>,
) {
    for child in boxes(moof) {
        if &child.kind != b"traf" {
            continue;
        }
        let mut tid = 0u32;
        let mut base_offset = moof_offset as u64;
        let mut has_base = false;
        let mut def_dur = trex_dur;
        let mut def_size = trex_size;
        let mut truns: Vec<&[u8]> = Vec::new();

        for sub in boxes(child.payload) {
            match &sub.kind {
                b"tfhd" if sub.payload.len() >= 8 => {
                    let flags = u32_be(&sub.payload[0..4]) & 0x00ff_ffff;
                    tid = u32_be(&sub.payload[4..8]);
                    let mut p = 8usize;
                    if flags & 0x000001 != 0 && p + 8 <= sub.payload.len() {
                        base_offset = u64_be(&sub.payload[p..p + 8]);
                        has_base = true;
                        p += 8;
                    }
                    if flags & 0x000002 != 0 && p + 4 <= sub.payload.len() {
                        p += 4;
                    }
                    if flags & 0x000008 != 0 && p + 4 <= sub.payload.len() {
                        def_dur = u32_be(&sub.payload[p..p + 4]);
                        p += 4;
                    }
                    if flags & 0x000010 != 0 && p + 4 <= sub.payload.len() {
                        def_size = u32_be(&sub.payload[p..p + 4]);
                    }
                }
                b"trun" => truns.push(sub.payload),
                _ => {}
            }
        }
        if tid != video_track_id {
            continue;
        }
        let mut running_cursor = if has_base { base_offset as usize } else { next_mdat_payload.unwrap_or(moof_offset) };
        for trun in truns {
            if trun.len() < 8 {
                continue;
            }
            let flags = u32_be(&trun[0..4]) & 0x00ff_ffff;
            let count = u32_be(&trun[4..8]) as usize;
            let mut p = 8usize;
            let mut cursor = running_cursor;
            if flags & 0x000001 != 0 {
                if p + 4 > trun.len() {
                    continue;
                }
                let delta = i32::from_be_bytes([trun[p], trun[p + 1], trun[p + 2], trun[p + 3]]) as i64;
                p += 4;
                let anchor = if has_base { base_offset as i64 } else { moof_offset as i64 };
                let at = anchor + delta;
                if at < 0 {
                    continue;
                }
                cursor = at as usize;
            }
            if flags & 0x000004 != 0 {
                p = p.saturating_add(4);
            }
            for _ in 0..count {
                let mut dur = def_dur;
                let mut sz = def_size;
                let mut late = 0;
                if flags & 0x000100 != 0 {
                    if p + 4 > trun.len() {
                        break;
                    }
                    dur = u32_be(&trun[p..p + 4]);
                    p += 4;
                }
                if flags & 0x000200 != 0 {
                    if p + 4 > trun.len() {
                        break;
                    }
                    sz = u32_be(&trun[p..p + 4]);
                    p += 4;
                }
                if flags & 0x000400 != 0 {
                    p = p.saturating_add(4);
                }
                if flags & 0x000800 != 0 {
                    late = trun.get(p..p + 4).map_or(0, |b| u32_be(b) as i32);
                    p = p.saturating_add(4);
                }
                let end = cursor.saturating_add(sz as usize);
                if sz > 0 && end <= file_len {
                    out.push(Sample { offset: cursor, size: sz as usize, duration: dur, shown_late: late });
                }
                cursor = end;
            }
            running_cursor = cursor;
        }
    }
}

struct Mp4Box<'a> {
    kind: [u8; 4],
    file_offset: usize,
    header_len: usize,
    payload: &'a [u8],
}

fn boxes(data: &[u8]) -> impl Iterator<Item = Mp4Box<'_>> {
    let mut off = 0usize;
    std::iter::from_fn(move || {
        if off + 8 > data.len() {
            return None;
        }
        let raw_size = u32_be(&data[off..off + 4]) as u64;
        let kind = [data[off + 4], data[off + 5], data[off + 6], data[off + 7]];
        let (size, header) = if raw_size == 1 {
            if off + 16 > data.len() {
                return None;
            }
            (u64_be(&data[off + 8..off + 16]) as usize, 16usize)
        } else if raw_size == 0 {
            (data.len() - off, 8usize)
        } else {
            (raw_size as usize, 8usize)
        };
        if size < header || off + size > data.len() {
            return None;
        }
        let item = Mp4Box { kind, file_offset: off, header_len: header, payload: &data[off + header..off + size] };
        off += size;
        Some(item)
    })
}

fn u32_be(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn u64_be(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

// downloads an hls playlist (fmp4) or direct mp4 into dest without needing ffmpeg
pub(crate) async fn download_mp4(http: &reqwest::Client, url: &str, dest: &Path, target_side: u32, max_secs: f64) -> Option<bool> {
    let dir = dest.parent()?;
    let _ = std::fs::create_dir_all(dir);
    let tmp = dest.with_extension("tmp.mp4");

    let mut media_url = url.to_string();
    let mut media_list: Option<String> = None;

    if media_url.contains(".m3u8") {
        let text = fetch_text(http, &media_url).await?;
        if text.contains("#EXT-X-STREAM-INF:") {
            // pick an h.264 stream first since our built in decoder decodes avc1 directly on every platform
            let picked = pick_variant(&media_url, &text, target_side)?;
            media_url = picked;
            media_list = Some(fetch_text(http, &media_url).await?);
        } else {
            media_list = Some(text);
        }
    }

    let ok = match media_list {
        Some(playlist) => download_hls_fmp4(http, &media_url, &playlist, &tmp, max_secs.min(MAX_PLAYLIST_SECS)).await,
        None => download_bytes_to_file(http, &media_url, None, &tmp).await,
    };

    if !ok {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }

    let bytes = std::fs::read(&tmp).ok()?;
    if bytes.len() <= 4096 {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    let playable_pure_rust = Mp4Track::parse(&bytes).is_some();
    if std::fs::rename(&tmp, dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(playable_pure_rust)
}

#[derive(Clone, Debug)]
struct Segment {
    url: String,
    range: Option<(u64, u64)>,
}

// turns an hls media playlist of fmp4 segments into one local fragmented mp4 file
async fn download_hls_fmp4(http: &reqwest::Client, base_url: &str, playlist: &str, dest: &Path, max_secs: f64) -> bool {
    let mut init: Option<Segment> = None;
    let mut segments: Vec<Segment> = Vec::new();
    let mut pending_range: Option<(u64, Option<u64>)> = None;
    let mut pending_dur = 0.0f64;
    let mut total_dur = 0.0f64;
    let mut last_end: Option<u64> = None;
    let mut full_playlist = true;

    for raw in playlist.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(attrs) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = hls_attr(attrs, "URI") {
                let range = hls_attr(attrs, "BYTERANGE").and_then(|br| parse_byterange(br, None));
                if let Some((_, end)) = range {
                    last_end = Some(end);
                }
                init = Some(Segment { url: resolve_link(base_url, uri), range });
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pending_dur = rest.split(',').next().and_then(|n| n.trim().parse::<f64>().ok()).unwrap_or(0.0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            pending_range = parse_raw_byterange(rest.trim());
        } else if !line.starts_with('#') {
            if !segments.is_empty() && total_dur >= max_secs {
                full_playlist = false;
                break;
            }
            let seg_url = resolve_link(base_url, line);
            let range = pending_range.take().map(|(len, explicit_off)| {
                let start = explicit_off.or(last_end).unwrap_or(0);
                let end = start + len;
                last_end = Some(end);
                (start, end)
            });
            segments.push(Segment { url: seg_url, range });
            total_dur += pending_dur;
            pending_dur = 0.0;
        }
    }

    if segments.is_empty() {
        return false;
    }
    // plain mpeg-ts playlists carry no mp4 init map and end in .ts, leave those for ffmpeg fallback if present
    if init.is_none() && segments[0].url.split('?').next().is_some_and(|u| u.ends_with(".ts")) {
        return false;
    }

    // apple music packs the init map and every segment contiguously in one mp4 file, so one http request gets the whole clip
    let mut all: Vec<&Segment> = Vec::with_capacity(segments.len() + 1);
    if let Some(ref map) = init {
        all.push(map);
    }
    all.extend(segments.iter());

    let single_file = all.iter().all(|s| s.url == all[0].url);
    if single_file {
        let contiguous = all.iter().try_fold(0u64, |expected, s| {
            let (start, end) = s.range?;
            (start == expected && end > start).then_some(end)
        });
        if let Some(total_end) = contiguous {
            if (total_end as usize) <= MAX_CLIP_BYTES {
                let range = if full_playlist { None } else { Some((0, total_end)) };
                return download_bytes_to_file(http, &all[0].url, range, dest).await;
            }
        }
    }

    let Ok(mut file) = std::fs::File::create(dest) else { return false };
    let mut written = 0usize;
    for seg in all {
        let Some(chunk) = fetch_bytes(http, &seg.url, seg.range).await else { return false };
        if written + chunk.len() > MAX_CLIP_BYTES {
            break;
        }
        if file.write_all(&chunk).is_err() {
            return false;
        }
        written += chunk.len();
    }
    written > 4096
}

fn parse_raw_byterange(spec: &str) -> Option<(u64, Option<u64>)> {
    match spec.split_once('@') {
        Some((len, off)) => Some((len.parse().ok()?, Some(off.parse().ok()?))),
        None => Some((spec.parse().ok()?, None)),
    }
}

fn parse_byterange(spec: &str, prev_end: Option<u64>) -> Option<(u64, u64)> {
    let (len, off) = parse_raw_byterange(spec)?;
    let start = off.or(prev_end).unwrap_or(0);
    Some((start, start + len))
}

async fn fetch_text(http: &reqwest::Client, url: &str) -> Option<String> {
    let resp = http.get(url).timeout(Duration::from_secs(10)).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.text().await.ok()
}

async fn fetch_bytes(http: &reqwest::Client, url: &str, range: Option<(u64, u64)>) -> Option<Vec<u8>> {
    let mut req = http.get(url).timeout(Duration::from_secs(45));
    if let Some((start, end)) = range {
        req = req.header("Range", format!("bytes={start}-{}", end.saturating_sub(1)));
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() > MAX_CLIP_BYTES {
        return None;
    }
    Some(bytes.to_vec())
}

async fn download_bytes_to_file(http: &reqwest::Client, url: &str, range: Option<(u64, u64)>, dest: &Path) -> bool {
    let Some(bytes) = fetch_bytes(http, url, range).await else { return false };
    std::fs::write(dest, &bytes).is_ok()
}

// picks the smallest h.264 stream from a master playlist that still covers side pixels
pub(crate) fn pick_variant(master: &str, list: &str, side: u32) -> Option<String> {
    let mut found: Vec<(bool, bool, u32, u64, String)> = Vec::new();
    let mut lines = list.lines().map(str::trim);
    while let Some(line) = lines.next() {
        let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") else { continue };
        let Some(uri) = lines.by_ref().find(|l| !l.is_empty() && !l.starts_with('#')) else { break };
        let short = hls_attr(attrs, "RESOLUTION")
            .and_then(|r| r.split_once('x'))
            .and_then(|(w, h)| Some(w.parse::<u32>().ok()?.min(h.parse().ok()?)))
            .unwrap_or(0);
        let codecs = hls_attr(attrs, "CODECS").unwrap_or("");
        let avc = codecs.contains("avc1") || codecs.contains("avc3");
        let sdr = hls_attr(attrs, "VIDEO-RANGE").is_none_or(|v| v.eq_ignore_ascii_case("SDR"));
        let rate = hls_attr(attrs, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(u64::MAX);
        found.push((avc, sdr, short, rate, resolve_link(master, uri)));
    }
    // h.264 sdr when there is any, since our built in decoder decodes it everywhere without needing ffmpeg
    let any_avc = found.iter().any(|v| v.0);
    let any_sdr_avc = found.iter().any(|v| v.0 && v.1);
    let pool: Vec<&(bool, bool, u32, u64, String)> = found
        .iter()
        .filter(|v| if any_sdr_avc { v.0 && v.1 } else if any_avc { v.0 } else { true })
        .collect();
    // allow a tiny margin below side so apple's 486px ladder rung serves a 512px cover cleanly at a third of the cost
    let min_side = side * 9 / 10;
    pool.iter()
        .filter(|v| v.2 >= min_side)
        .min_by_key(|v| (v.2, v.3))
        .or_else(|| pool.iter().max_by_key(|v| (v.2, std::cmp::Reverse(v.3))))
        .map(|v| v.4.clone())
}

// one attribute from an hls tag, where quoted values can hold commas
pub(crate) fn hls_attr<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while !rest.is_empty() {
        let (name, after) = rest.split_once('=')?;
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let end = quoted.find('"')?;
                (&quoted[..end], quoted[end + 1..].trim_start_matches(','))
            }
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if name.trim() == key {
            return Some(value);
        }
        rest = next;
    }
    None
}

// a playlist's link made whole against the playlist it came from
pub(crate) fn resolve_link(base: &str, link: &str) -> String {
    if link.starts_with("http://") || link.starts_with("https://") {
        return link.to_string();
    }
    let base = base.split(['?', '#']).next().unwrap_or(base);
    if let Some(path) = link.strip_prefix('/') {
        let origin_end = base.find("://").map_or(0, |i| i + 3);
        let host_end = base[origin_end..].find('/').map_or(base.len(), |i| origin_end + i);
        return format!("{}/{path}", &base[..host_end]);
    }
    match base.rfind('/') {
        Some(i) => format!("{}/{link}", &base[..i]),
        None => link.to_string(),
    }
}

// decodes a cached h.264 mp4 in a loop by reading one sample at a time from disk instead of keeping the whole clip in ram
pub(crate) struct PureH264Loop {
    path: PathBuf,
    file: Option<std::fs::File>,
    file_len: usize,
    sample_buf: Vec<u8>,
    track: Mp4Track,
    places: Vec<usize>,
    decoder: Option<H264Decoder>,
    sample_idx: usize,
    pending: std::collections::VecDeque<Frame>,
    frame_time: Duration,
}

impl PureH264Loop {
    pub(crate) fn open(path: &Path) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        let file_len = data.len();
        let track = Mp4Track::parse(&data)?;
        drop(data);
        let places = shown_places(&track.samples);
        let decoder = Some(H264Decoder::open(&track.avcc)?);
        let frame_time = track.frame_duration(None);
        let file = std::fs::File::open(path).ok();
        Some(Self {
            path: path.to_path_buf(),
            file,
            file_len,
            sample_buf: Vec::new(),
            track,
            places,
            decoder,
            sample_idx: 0,
            pending: std::collections::VecDeque::new(),
            frame_time,
        })
    }

    pub(crate) fn frame_time(&self) -> Duration {
        self.frame_time
    }

    // releases the decoded picture buffer, file handle and sample scratch while the cover or banner is offscreen
    pub(crate) fn hibernate(&mut self) {
        self.decoder = None;
        self.pending.clear();
        self.pending.shrink_to_fit();
        self.file = None;
        self.sample_buf = Vec::new();
        self.sample_idx = 0;
    }

    // decodes the next display order frame, wrapping around to the start when the clip finishes
    pub(crate) fn next_frame(&mut self) -> Option<Frame> {
        if self.decoder.is_none() {
            self.decoder = H264Decoder::open(&self.track.avcc);
        }
        if self.file.is_none() {
            self.file = std::fs::File::open(&self.path).ok();
        }
        // a clip that begins again this many times without a frame to show has nothing to play
        let mut fresh_starts = 0;
        while self.pending.is_empty() && fresh_starts < 4 {
            if self.sample_idx < self.track.samples.len() {
                if !self.decode_sample()? {
                    self.sample_idx = 0;
                    fresh_starts += 1;
                }
            } else {
                self.decoder.as_mut()?.finish_lap(&mut self.pending);
                self.sample_idx = 0;
                fresh_starts += 1;
            }
        }
        self.pending.pop_front()
    }

    // reads and decodes one sample, saying false when the clip has to start over
    fn decode_sample(&mut self) -> Option<bool> {
        let (sample, place) = (self.track.samples[self.sample_idx], self.places[self.sample_idx]);
        let decoder = self.decoder.as_mut()?;
        if self.sample_idx == 0 {
            decoder.begin_run();
        }
        self.sample_idx += 1;
        if self.sample_buf.len() < sample.size && sample.size <= self.file_len {
            self.sample_buf.resize(sample.size, 0);
        }
        let is_inside = sample.size > 0 && sample.offset.saturating_add(sample.size) <= self.file_len;
        let file = self.file.as_mut()?;
        if !is_inside || file.seek(SeekFrom::Start(sample.offset as u64)).is_err() || file.read_exact(&mut self.sample_buf[..sample.size]).is_err() {
            decoder.skip(place, &mut self.pending);
            return Some(true);
        }
        Some(decoder.decode(&self.sample_buf[..sample.size], place, &mut self.pending))
    }
}

// caches source to destination coordinate tables across video frames so color conversion never allocates per frame
#[derive(Default)]
pub(crate) struct YuvScaler {
    key: (usize, usize, usize, usize, bool),
    x_luma: Vec<(usize, usize, i32)>,
    x_chroma: Vec<usize>,
    y_rows: Vec<(usize, usize, i32, usize)>,
}

impl YuvScaler {
    fn prepare(&mut self, sw: usize, sh: usize, dw: usize, dh: usize, cw: usize, ch: usize, yuv422: bool) {
        let key = (sw, sh, dw, dh, yuv422);
        if self.key == key && self.x_luma.len() == dw && self.y_rows.len() == dh {
            return;
        }
        self.key = key;
        self.x_luma.clear();
        self.x_chroma.clear();
        self.y_rows.clear();
        self.x_luma.reserve(dw);
        self.x_chroma.reserve(dw);
        self.y_rows.reserve(dh);

        let src_aspect = sw as f64 / sh as f64;
        let dst_aspect = dw as f64 / dh as f64;
        let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
            let cw_f = sh as f64 * dst_aspect;
            ((sw as f64 - cw_f) * 0.5, 0.0, cw_f, sh as f64)
        } else {
            let ch_f = sw as f64 / dst_aspect;
            (0.0, (sh as f64 - ch_f) * 0.5, sw as f64, ch_f)
        };
        let max_x = sw - 1;
        let max_y = sh - 1;
        let max_cx = cw.saturating_sub(1);
        let max_cy = ch.saturating_sub(1);

        for dx in 0..dw {
            let sx = (crop_x + (dx as f64 + 0.5) * crop_w / dw as f64 - 0.5).clamp(0.0, max_x as f64);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(max_x);
            let fx = ((sx - x0 as f64) * 256.0) as i32;
            self.x_luma.push((x0, x1, fx));
            self.x_chroma.push((x0 >> 1).min(max_cx));
        }
        for dy in 0..dh {
            let sy = (crop_y + (dy as f64 + 0.5) * crop_h / dh as f64 - 0.5).clamp(0.0, max_y as f64);
            let y0 = sy.floor() as usize;
            let y1 = (y0 + 1).min(max_y);
            let fy = ((sy - y0 as f64) * 256.0) as i32;
            let cy = if yuv422 { y0.min(max_cy) } else { (y0 >> 1).min(max_cy) };
            self.y_rows.push((y0 * sw, y1 * sw, fy, cy * cw));
        }
    }

    pub(crate) fn convert(&mut self, frame: &Frame, dst_w: u32, dst_h: u32, out: &mut [u8]) {
        let (sw, sh) = (frame.width as usize, frame.height as usize);
        let (dw, dh) = (dst_w as usize, dst_h as usize);
        if sw == 0 || sh == 0 || dw == 0 || dh == 0 || out.len() < dw * dh * 4 {
            return;
        }
        let cw = frame.chroma_width() as usize;
        let ch = frame.chroma_height() as usize;
        let yuv422 = matches!(frame.chroma_format, ChromaFormat::Yuv422);
        let ten_bit = frame.bit_depth > 8;
        if (sw, sh) == (dw, dh) && !ten_bit {
            return convert_same_size(frame, out);
        }
        self.prepare(sw, sh, dw, dh, cw, ch, yuv422);

        let y_plane = &frame.y;
        let u_plane = &frame.u;
        let v_plane = &frame.v;

        // bt.709 limited range integer matrix scaled by 256 for crisp hd video colors
        for (dy, &(row_y0, row_y1, fy, row_c)) in self.y_rows.iter().enumerate() {
            let dst_row = dy * dw * 4;
            if !ten_bit {
                let ify = 256 - fy;
                for dx in 0..dw {
                    let (x0, x1, fx) = self.x_luma[dx];
                    let ifx = 256 - fx;
                    let p00 = y_plane[row_y0 + x0] as i32;
                    let p10 = y_plane[row_y0 + x1] as i32;
                    let p01 = y_plane[row_y1 + x0] as i32;
                    let p11 = y_plane[row_y1 + x1] as i32;
                    let top = p00 * ifx + p10 * fx;
                    let bot = p01 * ifx + p11 * fx;
                    let luma = ((top * ify + bot * fy + 32768) >> 16) - 16;

                    let ci = row_c + self.x_chroma[dx];
                    let cb = u_plane[ci] as i32 - 128;
                    let cr = v_plane[ci] as i32 - 128;

                    let c = 298 * luma;
                    let r = ((c + 459 * cr + 128) >> 8).clamp(0, 255) as u8;
                    let g = ((c - 55 * cb - 136 * cr + 128) >> 8).clamp(0, 255) as u8;
                    let b = ((c + 541 * cb + 128) >> 8).clamp(0, 255) as u8;

                    let o = dst_row + dx * 4;
                    out[o] = r;
                    out[o + 1] = g;
                    out[o + 2] = b;
                    out[o + 3] = 255;
                }
            } else {
                for dx in 0..dw {
                    let (x0, _, _) = self.x_luma[dx];
                    let luma = (frame.sample(y_plane, row_y0 + x0) >> 2) as i32 - 16;
                    let ci = row_c + self.x_chroma[dx];
                    let cb = (frame.sample(u_plane, ci) >> 2) as i32 - 128;
                    let cr = (frame.sample(v_plane, ci) >> 2) as i32 - 128;

                    let c = 298 * luma;
                    let r = ((c + 459 * cr + 128) >> 8).clamp(0, 255) as u8;
                    let g = ((c - 55 * cb - 136 * cr + 128) >> 8).clamp(0, 255) as u8;
                    let b = ((c + 541 * cb + 128) >> 8).clamp(0, 255) as u8;

                    let o = dst_row + dx * 4;
                    out[o] = r;
                    out[o + 1] = g;
                    out[o + 2] = b;
                    out[o + 3] = 255;
                }
            }
        }
    }
}

// a frame that already has the right size skips the blending between pixels, which is most of the work
fn convert_same_size(frame: &Frame, out: &mut [u8]) {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (cw, ch) = (frame.chroma_width() as usize, frame.chroma_height() as usize);
    let halved_rows = !matches!(frame.chroma_format, ChromaFormat::Yuv422);
    for (y, row) in out.chunks_exact_mut(w * 4).take(h).enumerate() {
        let cy = if halved_rows { y >> 1 } else { y }.min(ch - 1);
        let luma = &frame.y[y * w..(y + 1) * w];
        let (blue, red) = (&frame.u[cy * cw..(cy + 1) * cw], &frame.v[cy * cw..(cy + 1) * cw]);
        for (((pixels, lumas), &u), &v) in row.chunks_mut(8).zip(luma.chunks(2)).zip(blue).zip(red) {
            let (cb, cr) = (u as i32 - 128, v as i32 - 128);
            let (r, g, b) = (459 * cr + 128, -55 * cb - 136 * cr + 128, 541 * cb + 128);
            for (pixel, &l) in pixels.chunks_exact_mut(4).zip(lumas) {
                let c = 298 * (l as i32 - 16);
                pixel[0] = ((c + r) >> 8).clamp(0, 255) as u8;
                pixel[1] = ((c + g) >> 8).clamp(0, 255) as u8;
                pixel[2] = ((c + b) >> 8).clamp(0, 255) as u8;
                pixel[3] = 255;
            }
        }
    }
}

// converts one decoded yuv420 or yuv422 frame into an opaque rgba buffer cropped from the middle
#[cfg(test)]
pub(crate) fn yuv_to_rgba_cover(frame: &Frame, dst_w: u32, dst_h: u32, out: &mut [u8]) {
    YuvScaler::default().convert(frame, dst_w, dst_h, out);
}

// track defaults read from a youtube dash init segment before streaming media fragments
struct MoovInit {
    track_id: u32,
    timescale: u32,
    avcc: Vec<u8>,
    trex_dur: u32,
    trex_size: u32,
}

// one keyframe-aligned media segment from a dash sidx box
#[derive(Clone, Copy, Debug, PartialEq)]
struct SidxSegment {
    byte_start: u64,
    byte_end: u64,
    pts_secs: f64,
    dur_secs: f64,
}

fn parse_moov_init(data: &[u8]) -> Option<MoovInit> {
    for b in boxes(data) {
        if &b.kind != b"moov" {
            continue;
        }
        let mut found: Option<ParsedTrak> = None;
        for child in boxes(b.payload) {
            if &child.kind == b"trak" {
                if let Some(t) = parse_video_trak(child.payload) {
                    found = Some(t);
                    break;
                }
            }
        }
        let trak = found?;
        parse_avcc_config(&trak.avcc).ok()?;
        let mut trex_dur = 0u32;
        let mut trex_size = 0u32;
        for child in boxes(b.payload) {
            if &child.kind == b"mvex" {
                for mv in boxes(child.payload) {
                    if &mv.kind == b"trex" && mv.payload.len() >= 20 && u32_be(&mv.payload[4..8]) == trak.track_id {
                        trex_dur = u32_be(&mv.payload[12..16]);
                        trex_size = u32_be(&mv.payload[16..20]);
                    }
                }
            }
        }
        return Some(MoovInit { track_id: trak.track_id, timescale: trak.timescale, avcc: trak.avcc, trex_dur, trex_size });
    }
    None
}

// parses an iso bmff sidx box so youtube dash segments can be fetched and seeked on demand
fn parse_sidx(data: &[u8], sidx_end_inclusive: u64) -> Option<Vec<SidxSegment>> {
    for b in boxes(data) {
        if &b.kind != b"sidx" || b.payload.len() < 24 {
            continue;
        }
        let ver = b.payload[0];
        let timescale = u32_be(&b.payload[8..12]);
        if timescale == 0 {
            return None;
        }
        let (mut pts, first_offset, mut pos) = if ver == 0 {
            (u32_be(&b.payload[12..16]) as u64, u32_be(&b.payload[16..20]) as u64, 20usize)
        } else if b.payload.len() >= 32 {
            (u64_be(&b.payload[12..20]), u64_be(&b.payload[20..28]), 28usize)
        } else {
            return None;
        };
        if pos + 4 > b.payload.len() {
            return None;
        }
        let count = u16::from_be_bytes([b.payload[pos + 2], b.payload[pos + 3]]) as usize;
        pos += 4;
        let mut offset = sidx_end_inclusive.saturating_add(1).saturating_add(first_offset);
        let mut segments = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            if pos + 12 > b.payload.len() {
                break;
            }
            let word0 = u32_be(&b.payload[pos..pos + 4]);
            let ref_type = word0 >> 31;
            let ref_size = (word0 & 0x7fff_ffff) as u64;
            let dur = u32_be(&b.payload[pos + 4..pos + 8]) as u64;
            pos += 12;
            if ref_type == 0 && ref_size > 0 {
                segments.push(SidxSegment {
                    byte_start: offset,
                    byte_end: offset + ref_size - 1,
                    pts_secs: pts as f64 / timescale as f64,
                    dur_secs: dur as f64 / timescale as f64,
                });
            }
            offset = offset.saturating_add(ref_size);
            pts = pts.saturating_add(dur);
        }
        if !segments.is_empty() {
            return Some(segments);
        }
    }
    None
}

fn parse_fragment_samples(data: &[u8], init: &MoovInit) -> Vec<Sample> {
    let mut samples = Vec::new();
    let top: Vec<Mp4Box<'_>> = boxes(data).collect();
    for (idx, b) in top.iter().enumerate() {
        if &b.kind != b"moof" {
            continue;
        }
        let next_mdat = top
            .get(idx + 1)
            .filter(|n| &n.kind == b"mdat")
            .map(|n| n.file_offset + n.header_len);
        parse_moof(b.payload, b.file_offset, next_mdat, init.track_id, init.trex_dur, init.trex_size, data.len(), &mut samples);
    }
    samples
}

// average rgb colors sampled from a video frame's left, right and bottom edges inside any letterbox bars
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoEdgeColors {
    pub left: [f32; 3],
    pub right: [f32; 3],
    pub bottom: [f32; 3],
}

// how wide a strip at each edge of the video contributes to the ambient color
const EDGE_BAND: f32 = 0.12;
const EDGE_SAMPLE_INTERVAL: Duration = Duration::from_millis(300);

// the blurred background is made from the whole frame shrunk to this along its longer side
const WHOLE_FRAME_SIDE: u32 = 256;

fn whole_frame_size(w: u32, h: u32) -> (u32, u32) {
    let longest = w.max(h).max(1);
    let shrink = |side: u32| (side * WHOLE_FRAME_SIDE / longest).max(1);
    (shrink(w), shrink(h))
}

// samples left, right and bottom edge colors from an rgba frame, skipping symmetric black letterbox or pillarbox bars
pub(crate) fn sample_edge_colors(rgba: &[u8], width: u32, height: u32) -> VideoEdgeColors {
    let fallback = VideoEdgeColors { left: [0.08; 3], right: [0.08; 3], bottom: [0.08; 3] };
    if width < 8 || height < 8 || rgba.len() < (width * height * 4) as usize {
        return fallback;
    }
    let step = (width.max(height) / 96).max(1);
    let max_bar_y = (height as f32 * 0.30) as u32;
    let max_bar_x = (width as f32 * 0.30) as u32;

    let row_is_bar = |y: u32| -> bool {
        let mut sum = 0u64;
        let mut n = 0u64;
        let mut x = 0u32;
        while x < width {
            let i = ((y * width + x) * 4) as usize;
            let luma = (54 * rgba[i] as u64 + 183 * rgba[i + 1] as u64 + 19 * rgba[i + 2] as u64) >> 8;
            sum += luma;
            n += 1;
            x += step;
        }
        n > 0 && (sum / n) <= 18
    };
    let col_is_bar = |x: u32, y0: u32, y1: u32| -> bool {
        let mut sum = 0u64;
        let mut n = 0u64;
        let mut y = y0;
        while y < y1 {
            let i = ((y * width + x) * 4) as usize;
            let luma = (54 * rgba[i] as u64 + 183 * rgba[i + 1] as u64 + 19 * rgba[i + 2] as u64) >> 8;
            sum += luma;
            n += 1;
            y += step;
        }
        n > 0 && (sum / n) <= 18
    };

    // only crop bars when both opposite sides are dark so a naturally dark edge isn't mistaken for letterboxing
    let top_bar = (0..max_bar_y).take_while(|&y| row_is_bar(y)).count() as u32;
    let bot_bar = (0..max_bar_y).take_while(|&d| row_is_bar(height - 1 - d)).count() as u32;
    let inset_y = if top_bar >= 2 && bot_bar >= 2 { top_bar.min(bot_bar) + 1 } else { 0 };
    let y0 = inset_y.min(height / 3);
    let y1 = height.saturating_sub(y0).max(y0 + 2);

    let left_bar = (0..max_bar_x).take_while(|&x| col_is_bar(x, y0, y1)).count() as u32;
    let right_bar = (0..max_bar_x).take_while(|&d| col_is_bar(width - 1 - d, y0, y1)).count() as u32;
    let inset_x = if left_bar >= 2 && right_bar >= 2 { left_bar.min(right_bar) + 1 } else { 0 };
    let x0 = inset_x.min(width / 3);
    let x1 = width.saturating_sub(x0).max(x0 + 2);

    let avg = |ax0: u32, ax1: u32, ay0: u32, ay1: u32| -> [f32; 3] {
        let mut r = 0u64;
        let mut g = 0u64;
        let mut b = 0u64;
        let mut n = 0u64;
        let mut y = ay0;
        while y < ay1 {
            let mut x = ax0;
            while x < ax1 {
                let i = ((y * width + x) * 4) as usize;
                r += rgba[i] as u64;
                g += rgba[i + 1] as u64;
                b += rgba[i + 2] as u64;
                n += 1;
                x += step;
            }
            y += step;
        }
        if n == 0 {
            return [0.08; 3];
        }
        let denom = n as f32 * 255.0;
        [r as f32 / denom, g as f32 / denom, b as f32 / denom]
    };

    let band_x = (((x1 - x0) as f32 * EDGE_BAND).round() as u32).clamp(2, (x1 - x0).max(2));
    let band_y = (((y1 - y0) as f32 * 0.14).round() as u32).clamp(2, (y1 - y0).max(2));
    VideoEdgeColors {
        left: avg(x0, (x0 + band_x).min(x1), y0, y1),
        right: avg(x1.saturating_sub(band_x).max(x0), x1, y0, y1),
        bottom: avg(x0, x1, y1.saturating_sub(band_y).max(y0), y1),
    }
}

// streams and decodes a youtube h.264 music video synced to the audio clock without writing to disk
pub struct YoutubeVideoPlayer {
    song_id: String,
    video_id: String,
    // seconds the video's picture runs ahead of the song, added to the song position
    offsets: Mutex<Vec<(f64, f64)>>,
    // set once the sound has been matched, or found not to match
    lined_up: AtomicU8,
    started: Instant,
    width: u32,
    height: u32,
    stop: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    hibernate_now: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    clock_ms: Arc<AtomicU64>,
    latest: Arc<Mutex<FrameSlot>>,
    // the newest decoded 8-bit picture, converted to rgba on the gpu when it is uploaded
    latest_yuv: Arc<Mutex<Option<Frame>>>,
    latest_edges: Arc<Mutex<Option<VideoEdgeColors>>>,
    background: Arc<LiveBackdrop>,
    bg_texture: Option<ImageId>,
    texture: Option<ImageId>,
    // converts on the cpu instead when the gpu conversion isn't available
    cpu_scaler: YuvScaler,
    cpu_buf: Vec<u8>,
}

impl YoutubeVideoPlayer {
    pub fn start(song_id: String, stream: VideoStreamInfo, high_quality: bool, wake: Wake) -> Self {
        // the picture is cropped to a square as tall as the stream, so a 1080p video keeps its detail on
        // a large or retina window
        let side = if high_quality { VIDEO_SIDE_HQ } else { crate::canvas::FRAME_SIZE_LQ };
        let video_id = stream.video_id.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let visible = Arc::new(AtomicBool::new(false));
        let hibernate_now = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let clock_ms = Arc::new(AtomicU64::new(0));
        let latest = Arc::new(Mutex::new(FrameSlot::default()));
        let latest_yuv: Arc<Mutex<Option<Frame>>> = Arc::new(Mutex::new(None));
        let latest_edges: Arc<Mutex<Option<VideoEdgeColors>>> = Arc::new(Mutex::new(None));
        let background = Arc::new(LiveBackdrop::default());
        let backdrop = background.clone();
        let yuv_bg = latest_yuv.clone();
        let (stop_bg, vis_bg, hib_bg, paused_bg, clk_bg, frames, edges) = (
            stop.clone(),
            visible.clone(),
            hibernate_now.clone(),
            paused.clone(),
            clock_ms.clone(),
            latest.clone(),
            latest_edges.clone(),
        );
        let _ = std::thread::Builder::new().name("mochy-yt-video".into()).spawn(move || {
            let out = VideoOut { frames: &frames, yuv: &yuv_bg, edges: &edges, backdrop: &backdrop };
            run_yt_video(stream, side, side, &stop_bg, &vis_bg, &hib_bg, &paused_bg, &clk_bg, &out, &wake);
        });
        Self {
            song_id,
            video_id,
            offsets: Mutex::new(Vec::new()),
            lined_up: AtomicU8::new(WAITING),
            started: Instant::now(),
            width: side,
            height: side,
            stop,
            visible,
            hibernate_now,
            paused,
            clock_ms,
            latest,
            latest_yuv,
            latest_edges,
            background,
            bg_texture: None,
            texture: None,
            cpu_scaler: YuvScaler::default(),
            cpu_buf: Vec::new(),
        }
    }

    pub fn song_id(&self) -> &str {
        &self.song_id
    }

    pub fn video_id(&self) -> &str {
        &self.video_id
    }

    // moves the picture against the song, by (song second, seconds ahead) points that each hold until
    // the next, and lets it show; none means its sound doesn't match the song, which is usually a
    // trailer or some other video under the same name, so the cover stays up
    pub fn set_offsets(&self, offsets: Option<Vec<(f64, f64)>>) {
        let matched = offsets.is_some();
        if let (Some(points), Ok(mut slot)) = (offsets, self.offsets.lock()) {
            *slot = points;
        }
        self.lined_up.store(if matched { LINED_UP } else { NOT_THE_SONG }, Ordering::Relaxed);
    }

    // its sound turned out not to be the song's, so the cover stays up for the whole song
    pub fn doesnt_match(&self) -> bool {
        self.lined_up.load(Ordering::Relaxed) == NOT_THE_SONG
    }

    // the picture shows once it has been lined up with the song, or after a while if no answer came
    fn ready_to_show(&self) -> bool {
        match self.lined_up.load(Ordering::Relaxed) {
            LINED_UP => true,
            NOT_THE_SONG => false,
            _ => self.started.elapsed() >= SYNC_WAIT_MAX,
        }
    }

    pub fn set_visible(&self, on: bool) {
        if on {
            self.hibernate_now.store(false, Ordering::Relaxed);
        }
        self.visible.store(on, Ordering::Relaxed);
    }

    pub fn sync_clock(&self, seconds: f64, paused: bool) {
        let offset = self.offsets.lock().map_or(0.0, |points| crate::video_sync::offset_at(&points, seconds));
        let video_ms = ((seconds + offset) * 1000.0) as i64;
        self.clock_ms.store(video_ms.max(0) as u64, Ordering::Relaxed);
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn set_background(&self, on: bool) {
        self.background.enable(on);
    }

    pub fn upload(&mut self, gpu: &Gpu, renderer: &mut Renderer) -> Option<ImageId> {
        self.background.upload(gpu, renderer, &mut self.bg_texture);
        let yuv = self.latest_yuv.lock().ok().and_then(|mut s| s.take());
        let frame = self.latest.lock().ok().and_then(|mut s| s.take_ready());
        if yuv.is_none() && frame.is_none() {
            return self.texture.filter(|_| self.ready_to_show());
        }
        let (w, h) = (self.width, self.height);
        let id = *self.texture.get_or_insert_with(|| renderer.upload_video_image(gpu, w, h));
        if let Some(picture) = yuv {
            let planes = YuvPlanes {
                width: picture.width,
                height: picture.height,
                chroma_width: picture.chroma_width(),
                chroma_height: picture.chroma_height(),
                y: &picture.y,
                u: &picture.u,
                v: &picture.v,
            };
            if !renderer.update_image_yuv(gpu, id, &planes) {
                self.cpu_buf.resize((w * h * 4) as usize, 0);
                self.cpu_scaler.convert(&picture, w, h, &mut self.cpu_buf);
                renderer.update_image_premul(gpu, id, w, h, &self.cpu_buf);
            }
        }
        if let Some(rgba) = frame {
            renderer.update_image_premul(gpu, id, w, h, &rgba);
            if let Ok(mut s) = self.latest.lock() {
                s.recycle(rgba);
            }
        }
        self.texture.filter(|_| self.ready_to_show())
    }

    pub fn background_image(&self) -> Option<ImageId> {
        self.bg_texture
    }

    pub fn background_aspect(&self) -> f32 {
        self.background.aspect()
    }

    pub fn take_edges(&self) -> Option<VideoEdgeColors> {
        self.latest_edges.lock().ok().and_then(|mut s| s.take())
    }

    // drops the video texture and cpu frame buffers right away when going to the background
    pub fn release_gpu(&mut self, renderer: &mut Renderer) {
        self.visible.store(false, Ordering::Relaxed);
        self.hibernate_now.store(true, Ordering::Relaxed);
        self.background.enable(false);
        self.background.clear();
        if let Some(id) = self.bg_texture.take() {
            renderer.remove_image(id);
        }
        if let Some(id) = self.texture.take() {
            renderer.remove_image(id);
        }
        if let Ok(mut s) = self.latest.lock() {
            s.clear();
        }
        if let Ok(mut s) = self.latest_yuv.lock() {
            *s = None;
        }
    }

    // stops decoding immediately and returns any texture id so the renderer can destroy it later
    pub fn stop_and_take_textures(&mut self) -> Vec<ImageId> {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut s) = self.latest.lock() {
            s.clear();
        }
        if let Ok(mut s) = self.latest_yuv.lock() {
            *s = None;
        }
        self.background.clear();
        self.texture.take().into_iter().chain(self.bg_texture.take()).collect()
    }

    pub fn dispose(mut self, renderer: &mut Renderer) {
        for id in self.stop_and_take_textures() {
            renderer.remove_image(id);
        }
    }
}

impl Drop for YoutubeVideoPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

// where the video thread hands its pictures and edge colors to the player
struct VideoOut<'a> {
    frames: &'a Mutex<FrameSlot>,
    yuv: &'a Mutex<Option<Frame>>,
    edges: &'a Mutex<Option<VideoEdgeColors>>,
    backdrop: &'a LiveBackdrop,
}

impl VideoOut<'_> {
    fn clear(&self) {
        if let Ok(mut slot) = self.frames.lock() {
            slot.clear();
        }
        if let Ok(mut slot) = self.yuv.lock() {
            *slot = None;
        }
        self.backdrop.clear();
    }
}

// the side of the small rgba copy that 8-bit pictures are sampled from for the ambient edge colors
const EDGE_SAMPLE_SIDE: u32 = 96;

// plays the stream, and when decoding it can't keep up with the audio moves on to the next lower
// resolution the video has, picking up at the same point in the song
#[allow(clippy::too_many_arguments)]
fn run_yt_video(
    stream: VideoStreamInfo,
    width: u32,
    height: u32,
    stop: &AtomicBool,
    visible: &AtomicBool,
    hibernate_now: &AtomicBool,
    paused: &AtomicBool,
    clock_ms: &AtomicU64,
    out: &VideoOut,
    wake: &Wake,
) {
    let mut lower = stream.lower.clone().into_iter();
    let mut current = VideoStreamInfo { lower: Vec::new(), ..stream };
    loop {
        let has_lower = lower.len() > 0;
        let too_slow = play_yt_stream(current, has_lower, width, height, stop, visible, hibernate_now, paused, clock_ms, out, wake);
        match lower.next() {
            Some(next) if too_slow && !stop.load(Ordering::Relaxed) => current = next,
            _ => return,
        }
    }
}

// plays one youtube stream, returning true when it stopped because decoding fell behind and
// has_lower says there is a lower resolution to move on to
#[allow(clippy::too_many_arguments)]
fn play_yt_stream(
    stream: VideoStreamInfo,
    has_lower: bool,
    width: u32,
    height: u32,
    stop: &AtomicBool,
    visible: &AtomicBool,
    hibernate_now: &AtomicBool,
    paused: &AtomicBool,
    clock_ms: &AtomicU64,
    out: &VideoOut,
    wake: &Wake,
) -> bool {
    let (Some(init_r), Some(idx_r)) = (stream.init_range, stream.index_range) else { return false };
    // one worker thread runs the segment downloads, so the next segment arrives while this thread decodes
    let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build() else { return false };
    let Some(http) = yt_http_client() else { return false };
    let stream = Arc::new(stream);

    // the header and the segment index sit next to each other at the start of the file, so one
    // download fetches both instead of waiting on two in a row
    let (init_bytes, idx_bytes) = if idx_r.0 == init_r.1 + 1 {
        let Some(head) = rt.block_on(fetch_yt_head(http, &stream, init_r.0, idx_r.1)) else { return false };
        let split = ((init_r.1 - init_r.0 + 1) as usize).min(head.len());
        (head[..split].to_vec(), head[split..].to_vec())
    } else {
        let Some(init_bytes) = rt.block_on(fetch_yt_head(http, &stream, init_r.0, init_r.1)) else { return false };
        let Some(idx_bytes) = rt.block_on(fetch_yt_head(http, &stream, idx_r.0, idx_r.1)) else { return false };
        (init_bytes, idx_bytes)
    };
    let Some(init) = parse_moov_init(&init_bytes) else { return false };
    let Some(segments) = parse_sidx(&idx_bytes, idx_r.1) else { return false };
    let frame_bytes = (width * height * 4) as usize;
    let mut decoder: Option<H264Decoder> = None;
    let mut pending: VecDeque<Frame> = VecDeque::new();
    let mut scaler = YuvScaler::default();
    let mut edge_scaler = YuvScaler::default();
    let mut edge_buf: Vec<u8> = Vec::new();
    let mut buf: Vec<u8> = Vec::new();
    let mut last_seg: Option<usize> = None;
    let mut last_edge_sample: Option<Instant> = None;
    let mut blur = SoftBlur::default();
    let mut whole_scaler = YuvScaler::default();
    let mut whole: Vec<u8> = Vec::new();
    let mut hidden_since: Option<Instant> = None;
    let mut ahead = SegmentPrefetch::default();
    let mut seen = SegmentCache::default();
    let mut warmed = false;
    let mut budget = DecodeBudget::default();

    while !stop.load(Ordering::Relaxed) {
        if !visible.load(Ordering::Relaxed) {
            let since = *hidden_since.get_or_insert_with(Instant::now);
            if hibernate_now.load(Ordering::Relaxed) || since.elapsed() >= HIBERNATE_AFTER {
                ahead.clear();
                seen = SegmentCache::default();
                decoder = None;
                pending.clear();
                pending.shrink_to_fit();
                last_seg = None;
                if !buf.is_empty() {
                    buf = Vec::new();
                }
                scaler = YuvScaler::default();
                out.clear();
                blur = SoftBlur::default();
            }
            std::thread::sleep(Duration::from_millis(120));
            continue;
        }
        hidden_since = None;
        let now_secs = clock_ms.load(Ordering::Relaxed) as f64 / 1000.0;
        let seg_idx = match last_seg {
            Some(prev) if prev + 1 < segments.len() && (segments[prev + 1].pts_secs - now_secs).abs() < 2.2 => prev + 1,
            _ => find_segment(&segments, now_secs),
        };
        let Some(&seg) = segments.get(seg_idx) else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let jumped = last_seg.is_none_or(|p| seg_idx != p + 1);
        if jumped || decoder.is_none() {
            pending.clear();
            match &mut decoder {
                Some(dec) => dec.start_over(),
                None => decoder = H264Decoder::open(&init.avcc),
            }
            if decoder.is_none() {
                return false;
            }
        }
        // a segment played before comes back at once, so seeking back is instant
        let frag_bytes = match seen.get(seg_idx) {
            Some(bytes) => bytes,
            None => {
                let handle = ahead.take(seg_idx).unwrap_or_else(|| {
                    let stream = stream.clone();
                    rt.spawn(async move { fetch_yt_range(http, &stream, seg.byte_start, seg.byte_end).await })
                });
                match wait_for_segment(&rt, handle, &seg, clock_ms, stop) {
                    Fetched::Ready(bytes) => {
                        let bytes = Arc::new(bytes);
                        seen.keep(seg_idx, bytes.clone());
                        bytes
                    }
                    // the song was moved somewhere else while this downloaded, so go there instead of finishing it
                    Fetched::Moved => {
                        last_seg = None;
                        continue;
                    }
                    Fetched::Failed => {
                        std::thread::sleep(Duration::from_millis(300));
                        continue;
                    }
                }
            }
        };
        last_seg = Some(seg_idx);
        // only one segment ahead until the first one has played, so the song's own audio isn't
        // waiting behind video downloads when it starts
        let depth = if warmed { PREFETCH_SEGMENTS } else { 1 };
        ahead.fill(&rt, http, &stream, &segments, seg_idx, depth);
        warmed = true;
        let samples = parse_fragment_samples(&frag_bytes, &init);
        if samples.is_empty() {
            continue;
        }
        let fallback_dt = (seg.dur_secs / samples.len() as f64).clamp(0.015, 0.1);
        let mut pts = seg.pts_secs;
        let mut seeked_away = false;
        let mut busy = Duration::ZERO;
        let mut decoded_secs = 0.0;
        let places = shown_places(&samples);
        if let Some(dec) = decoder.as_mut() {
            dec.begin_run();
        }

        for (s, place) in samples.into_iter().zip(places) {
            if stop.load(Ordering::Relaxed) {
                return false;
            }
            while !visible.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                let since = *hidden_since.get_or_insert_with(Instant::now);
                if hibernate_now.load(Ordering::Relaxed) || since.elapsed() >= HIBERNATE_AFTER {
                    ahead.clear();
                    seen = SegmentCache::default();
                    decoder = None;
                    pending.clear();
                    pending.shrink_to_fit();
                    last_seg = None;
                    if !buf.is_empty() {
                        buf = Vec::new();
                    }
                    scaler = YuvScaler::default();
                    out.clear();
                    blur = SoftBlur::default();
                    seeked_away = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            if seeked_away {
                break;
            }
            hidden_since = None;
            let dt = if init.timescale > 0 && s.duration > 0 {
                (s.duration as f64 / init.timescale as f64).clamp(0.01, 0.25)
            } else {
                fallback_dt
            };
            let end = s.offset.saturating_add(s.size);
            let work = Instant::now();
            if let Some(dec) = decoder.as_mut() {
                match frag_bytes.get(s.offset..end) {
                    Some(sample) if !dec.decode(sample, place, &mut pending) => {
                        // the piece starts on a keyframe, so it's played again from there
                        last_seg = None;
                        seeked_away = true;
                        break;
                    }
                    Some(_) => {}
                    None => dec.skip(place, &mut pending),
                }
            }
            busy += work.elapsed();
            while let Some(frame) = pending.pop_front() {
                let live_secs = clock_ms.load(Ordering::Relaxed) as f64 / 1000.0;
                if (live_secs - pts).abs() > 2.5 {
                    seeked_away = true;
                    break;
                }
                decoded_secs += dt;
                if pts + 0.12 >= live_secs && frame.bit_depth == 8 {
                    let work = Instant::now();
                    // 8-bit pictures go to the player as they are and are converted on the gpu; the
                    // background and edge colours only need a small copy, made here on the cpu
                    if out.backdrop.is_enabled() {
                        let (ww, wh) = whole_frame_size(frame.width, frame.height);
                        whole.resize((ww * wh * 4) as usize, 0);
                        whole_scaler.convert(&frame, ww, wh, &mut whole);
                        blur.publish(out.backdrop, &whole, ww, wh);
                    } else if last_edge_sample.is_none_or(|t| t.elapsed() >= EDGE_SAMPLE_INTERVAL) {
                        last_edge_sample = Some(Instant::now());
                        edge_buf.resize((EDGE_SAMPLE_SIDE * EDGE_SAMPLE_SIDE * 4) as usize, 0);
                        edge_scaler.convert(&frame, EDGE_SAMPLE_SIDE, EDGE_SAMPLE_SIDE, &mut edge_buf);
                        if let Ok(mut slot) = out.edges.lock() {
                            *slot = Some(sample_edge_colors(&edge_buf, EDGE_SAMPLE_SIDE, EDGE_SAMPLE_SIDE));
                        }
                    }
                    if let Ok(mut slot) = out.yuv.lock() {
                        *slot = Some(frame);
                    }
                    busy += work.elapsed();
                    wake();
                } else if pts + 0.12 >= live_secs {
                    let work = Instant::now();
                    if buf.len() != frame_bytes {
                        buf.resize(frame_bytes, 0);
                    }
                    scaler.convert(&frame, width, height, &mut buf);
                    // the background shows the whole video rather than the square cover, and its edge colours stand in when that's switched off
                    if out.backdrop.is_enabled() {
                        let (ww, wh) = whole_frame_size(frame.width, frame.height);
                        whole.resize((ww * wh * 4) as usize, 0);
                        whole_scaler.convert(&frame, ww, wh, &mut whole);
                        blur.publish(out.backdrop, &whole, ww, wh);
                    } else if last_edge_sample.is_none_or(|t| t.elapsed() >= EDGE_SAMPLE_INTERVAL) {
                        last_edge_sample = Some(Instant::now());
                        if let Ok(mut slot) = out.edges.lock() {
                            *slot = Some(sample_edge_colors(&buf, width, height));
                        }
                    }
                    if let Ok(mut slot) = out.frames.lock() {
                        slot.publish(&mut buf);
                    }
                    busy += work.elapsed();
                    wake();
                }
                while !stop.load(Ordering::Relaxed) && visible.load(Ordering::Relaxed) {
                    let cur = clock_ms.load(Ordering::Relaxed) as f64 / 1000.0;
                    if (cur - pts).abs() > 2.5 {
                        seeked_away = true;
                        break;
                    }
                    if !paused.load(Ordering::Relaxed) && cur >= pts {
                        break;
                    }
                    let wait = if paused.load(Ordering::Relaxed) { 40 } else { ((pts - cur) * 1000.0).clamp(4.0, 25.0) as u64 };
                    std::thread::sleep(Duration::from_millis(wait));
                }
                pts += dt;
                if seeked_away {
                    break;
                }
            }
            if seeked_away {
                last_seg = None;
                break;
            }
        }
        if !seeked_away && budget.record(busy.as_secs_f64(), decoded_secs) && has_lower {
            return true;
        }
        // once the video reaches its last segment, drop the decoder and wait until the song loops or seeks
        if !seeked_away && seg_idx + 1 >= segments.len() {
            decoder = None;
            pending.clear();
            while !stop.load(Ordering::Relaxed) {
                let cur = clock_ms.load(Ordering::Relaxed) as f64 / 1000.0;
                if cur + 2.0 < seg.pts_secs {
                    last_seg = None;
                    break;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }
    false
}

// how many segments past the one being decoded are downloaded ahead of time, so a slow
// stretch of network is covered by what is already buffered
const PREFETCH_SEGMENTS: usize = 3;
// the most bytes the segments buffered ahead may hold together, so a high-bitrate video
// can't take a lot of ram
const PREFETCH_MAX_BYTES: u64 = 16 * 1024 * 1024;

// segment downloads already started for the segments right after the one being decoded
#[derive(Default)]
struct SegmentPrefetch {
    queue: VecDeque<(usize, tokio::task::JoinHandle<Option<Vec<u8>>>)>,
}

// what waiting for a segment's download came to
enum Fetched {
    Ready(Vec<u8>),
    Failed,
    Moved,
}

// waits for a segment's download, giving it up as soon as the song is moved away from that segment,
// so dragging the seek bar doesn't queue up downloads for every place it passed
fn wait_for_segment(rt: &tokio::runtime::Runtime, handle: tokio::task::JoinHandle<Option<Vec<u8>>>, seg: &SidxSegment, clock_ms: &AtomicU64, stop: &AtomicBool) -> Fetched {
    loop {
        if handle.is_finished() {
            return rt.block_on(handle).ok().flatten().map_or(Fetched::Failed, Fetched::Ready);
        }
        let now = clock_ms.load(Ordering::Relaxed) as f64 / 1000.0;
        if stop.load(Ordering::Relaxed) || now < seg.pts_secs - 3.0 || now > seg.pts_secs + seg.dur_secs + 1.0 {
            handle.abort();
            return if stop.load(Ordering::Relaxed) { Fetched::Failed } else { Fetched::Moved };
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

// the segments already downloaded for this video, newest kept, up to SEEN_MAX_BYTES
#[derive(Default)]
struct SegmentCache {
    kept: VecDeque<(usize, Arc<Vec<u8>>)>,
}

impl SegmentCache {
    fn get(&self, idx: usize) -> Option<Arc<Vec<u8>>> {
        self.kept.iter().find(|(i, _)| *i == idx).map(|(_, bytes)| bytes.clone())
    }

    fn keep(&mut self, idx: usize, bytes: Arc<Vec<u8>>) {
        self.kept.retain(|(i, _)| *i != idx);
        self.kept.push_back((idx, bytes));
        while self.kept.iter().map(|(_, b)| b.len()).sum::<usize>() > SEEN_MAX_BYTES && self.kept.len() > 1 {
            self.kept.pop_front();
        }
    }
}

// how much of a video's downloaded segments are kept for seeking back
const SEEN_MAX_BYTES: usize = 48 * 1024 * 1024;

impl SegmentPrefetch {
    // hands over the download for idx when it is the next one queued, and drops the rest after a jump
    fn take(&mut self, idx: usize) -> Option<tokio::task::JoinHandle<Option<Vec<u8>>>> {
        match self.queue.front() {
            Some((front, _)) if *front == idx => self.queue.pop_front().map(|(_, handle)| handle),
            Some(_) => {
                self.clear();
                None
            }
            None => None,
        }
    }

    // starts downloads for the segments after current until depth of them are queued
    // or they would hold more than PREFETCH_MAX_BYTES
    fn fill(&mut self, rt: &tokio::runtime::Runtime, http: &'static reqwest::Client, stream: &Arc<VideoStreamInfo>, segments: &[SidxSegment], current: usize, depth: usize) {
        let queued: Vec<usize> = self.queue.iter().map(|(idx, _)| *idx).collect();
        let sizes: Vec<u64> = segments.iter().map(|s| s.byte_end.saturating_sub(s.byte_start) + 1).collect();
        for idx in segments_to_prefetch(&queued, current, depth, &sizes, PREFETCH_MAX_BYTES) {
            let seg = segments[idx];
            let stream = stream.clone();
            let handle = rt.spawn(async move { fetch_yt_range(http, &stream, seg.byte_start, seg.byte_end).await });
            self.queue.push_back((idx, handle));
        }
    }

    fn clear(&mut self) {
        for (_, handle) in self.queue.drain(..) {
            handle.abort();
        }
    }
}

impl Drop for SegmentPrefetch {
    fn drop(&mut self) {
        self.clear();
    }
}

// the segment indices to start downloading so the ones after current are queued in order,
// up to depth of them and max_bytes of their sizes together, always allowing one
fn segments_to_prefetch(queued: &[usize], current: usize, depth: usize, sizes: &[u64], max_bytes: u64) -> Vec<usize> {
    let first = queued.last().map_or(current + 1, |last| last + 1).max(current + 1);
    let mut held: u64 = queued.iter().filter_map(|&i| sizes.get(i)).sum();
    let mut count = queued.len();
    let mut out = Vec::new();
    for idx in first..sizes.len() {
        if count >= depth || (count > 0 && held + sizes[idx] > max_bytes) {
            break;
        }
        held += sizes[idx];
        count += 1;
        out.push(idx);
    }
    out
}

// the side of the square a music video is shown in at high quality
const VIDEO_SIDE_HQ: u32 = 1080;

// the longest the cover stays up waiting for the video to be lined up with the song
const SYNC_WAIT_MAX: Duration = Duration::from_secs(60);
// where lining the video up with the song stands
const WAITING: u8 = 0;
const LINED_UP: u8 = 1;
const NOT_THE_SONG: u8 = 2;

// share of the video's own time the decoder may spend decoding and converting before it counts as falling behind
const DECODE_BUDGET_SHARE: f64 = 0.85;
// how many segments in a row must go over the share before the video drops to a lower resolution
const DECODE_BUDGET_STRIKES: u32 = 2;

// watches how long each segment takes to decode against how much video it holds
#[derive(Default)]
struct DecodeBudget {
    strikes: u32,
}

impl DecodeBudget {
    // records one segment's decode time and the video seconds it held, and says whether decoding
    // has fallen behind for long enough to move to a lower resolution
    fn record(&mut self, busy_secs: f64, video_secs: f64) -> bool {
        if video_secs < 1.0 {
            return false;
        }
        if busy_secs > video_secs * DECODE_BUDGET_SHARE {
            self.strikes += 1;
        } else {
            self.strikes = 0;
        }
        self.strikes >= DECODE_BUDGET_STRIKES
    }
}

fn find_segment(segments: &[SidxSegment], secs: f64) -> usize {
    segments
        .iter()
        .rposition(|s| s.pts_secs <= secs + 0.05)
        .unwrap_or(0)
}

async fn fetch_yt_range(http: &reqwest::Client, stream: &VideoStreamInfo, start: u64, end: u64) -> Option<Vec<u8>> {
    let mut req = http
        .get(&stream.url)
        .header("Range", format!("bytes={start}-{end}"))
        .timeout(Duration::from_secs(20));
    for (k, v) in &stream.headers {
        req = req.header(k, v);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.bytes().await.ok().map(|b| b.to_vec())
}

// how many times the file's header is asked for before the video gives up for this song
const HEADER_TRIES: u32 = 3;

// the header that everything after it needs, asked for again after a dropped answer or a refusal; a
// single failure here used to leave the cover up for the whole song
async fn fetch_yt_head(http: &reqwest::Client, stream: &VideoStreamInfo, start: u64, end: u64) -> Option<Vec<u8>> {
    for attempt in 1..=HEADER_TRIES {
        if let Some(bytes) = fetch_yt_range(http, stream, start, end).await.filter(|b| !b.is_empty()) {
            return Some(bytes);
        }
        tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefetches_the_segments_right_after_the_current_one() {
        let sizes = [100u64; 10];
        assert_eq!(segments_to_prefetch(&[], 3, 1, &sizes, u64::MAX), vec![4]);
        assert_eq!(segments_to_prefetch(&[4], 3, 1, &sizes, u64::MAX), Vec::<usize>::new());
        assert_eq!(segments_to_prefetch(&[], 3, 3, &sizes, u64::MAX), vec![4, 5, 6]);
        assert_eq!(segments_to_prefetch(&[5], 4, 3, &sizes, u64::MAX), vec![6, 7]);
        assert_eq!(segments_to_prefetch(&[], 8, 3, &sizes, u64::MAX), vec![9]);
        assert_eq!(segments_to_prefetch(&[], 9, 3, &sizes, u64::MAX), Vec::<usize>::new());
    }

    #[test]
    fn drops_resolution_only_after_two_slow_segments_in_a_row() {
        let mut budget = DecodeBudget::default();
        assert!(!budget.record(4.8, 5.0));
        assert!(!budget.record(2.0, 5.0));
        assert!(!budget.record(4.8, 5.0));
        assert!(budget.record(4.6, 5.0));
        let mut short = DecodeBudget::default();
        assert!(!short.record(0.9, 0.5));
        assert!(!short.record(0.9, 0.5));
    }

    #[test]
    fn prefetch_stops_at_the_byte_budget_but_always_takes_one() {
        let sizes = [100u64, 400, 400, 400, 900];
        assert_eq!(segments_to_prefetch(&[], 0, 3, &sizes, 1000), vec![1, 2]);
        assert_eq!(segments_to_prefetch(&[1, 2], 1, 3, &sizes, 1000), Vec::<usize>::new());
        assert_eq!(segments_to_prefetch(&[], 3, 3, &sizes, 500), vec![4]);
    }

    const MASTER: &str = "https://mvod.itunes.apple.com/itunes-assets/x/P123.m3u8";
    const LIST: &str = "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n\
        #EXT-X-STREAM-INF:BANDWIDTH=11000000,CODECS=\"hvc1.2.4.L150.B0\",RESOLUTION=2160x2160,FRAME-RATE=29.970\nP123_2160.m3u8\n\
        #EXT-X-STREAM-INF:BANDWIDTH=4000000,AVERAGE-BANDWIDTH=3500000,CODECS=\"avc1.640028\",RESOLUTION=1080x1080\nP123_1080.m3u8\n\
        #EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=90000,CODECS=\"avc1.640028\",RESOLUTION=1080x1080,URI=\"iframe.m3u8\"\n\
        #EXT-X-STREAM-INF:BANDWIDTH=1500000,CODECS=\"avc1.64001f\",RESOLUTION=720x720\nP123_720.m3u8\n\
        #EXT-X-STREAM-INF:BANDWIDTH=600000,CODECS=\"avc1.64001e\",RESOLUTION=480x480\n/abs/P123_480.m3u8\n";

    #[test]
    fn picks_the_smallest_h264_stream_that_covers_the_cover() {
        assert_eq!(pick_variant(MASTER, LIST, 512).as_deref(), Some("https://mvod.itunes.apple.com/abs/P123_480.m3u8"));
        assert_eq!(pick_variant(MASTER, LIST, 600).as_deref(), Some("https://mvod.itunes.apple.com/itunes-assets/x/P123_720.m3u8"));
        assert_eq!(pick_variant(MASTER, LIST, 3000).as_deref(), Some("https://mvod.itunes.apple.com/itunes-assets/x/P123_1080.m3u8"));
        assert_eq!(pick_variant(MASTER, "not a playlist", 512), None);
    }

    #[test]
    fn reads_hls_attributes_with_commas_in_quotes() {
        let attrs = "BANDWIDTH=4000000,AVERAGE-BANDWIDTH=3500000,CODECS=\"avc1.640028,mp4a.40.2\",RESOLUTION=1080x1080";
        assert_eq!(hls_attr(attrs, "BANDWIDTH"), Some("4000000"));
        assert_eq!(hls_attr(attrs, "CODECS"), Some("avc1.640028,mp4a.40.2"));
        assert_eq!(hls_attr(attrs, "RESOLUTION"), Some("1080x1080"));
        assert_eq!(hls_attr(attrs, "FRAME-RATE"), None);
    }

    #[test]
    fn converts_flat_yuv_frame_to_expected_rgba() {
        let frame = Frame {
            width: 4,
            height: 4,
            y: vec![235; 16],
            u: vec![128; 4],
            v: vec![128; 4],
            pic_order_cnt: 0,
            chroma_format: ChromaFormat::Yuv420,
            bit_depth: 8,
        };
        let mut rgba = vec![0u8; 4 * 4 * 4];
        yuv_to_rgba_cover(&frame, 4, 4, &mut rgba);
        assert!(rgba.chunks_exact(4).all(|p| p == [255, 255, 255, 255]));
    }

    #[test]
    fn same_size_frames_keep_their_exact_colours() {
        let (w, h) = (6usize, 4usize);
        let frame = Frame {
            width: w as u32,
            height: h as u32,
            y: (0..w * h).map(|i| (i * 10) as u8).collect(),
            u: (0..w * h / 4).map(|i| (i * 40) as u8).collect(),
            v: (0..w * h / 4).map(|i| 255 - (i * 40) as u8).collect(),
            pic_order_cnt: 0,
            chroma_format: ChromaFormat::Yuv420,
            bit_depth: 8,
        };
        let mut rgba = vec![0u8; w * h * 4];
        yuv_to_rgba_cover(&frame, w as u32, h as u32, &mut rgba);
        for y in 0..h {
            for x in 0..w {
                let chroma = (y / 2) * (w / 2) + x / 2;
                let (c, cb, cr) = (298 * (frame.y[y * w + x] as i32 - 16), frame.u[chroma] as i32 - 128, frame.v[chroma] as i32 - 128);
                let wanted = [c + 459 * cr, c - 55 * cb - 136 * cr, c + 541 * cb].map(|v| ((v + 128) >> 8).clamp(0, 255) as u8);
                assert_eq!(rgba[(y * w + x) * 4..][..4], [wanted[0], wanted[1], wanted[2], 255]);
            }
        }
    }

    #[test]
    fn parses_dash_sidx_segment_table() {
        let mut box_bytes = Vec::new();
        let payload_len = 24 + 2 * 12;
        box_bytes.extend_from_slice(&((8 + payload_len) as u32).to_be_bytes());
        box_bytes.extend_from_slice(b"sidx");
        box_bytes.extend_from_slice(&0u32.to_be_bytes());
        box_bytes.extend_from_slice(&1u32.to_be_bytes());
        box_bytes.extend_from_slice(&1000u32.to_be_bytes());
        box_bytes.extend_from_slice(&0u32.to_be_bytes());
        box_bytes.extend_from_slice(&0u32.to_be_bytes());
        box_bytes.extend_from_slice(&0u16.to_be_bytes());
        box_bytes.extend_from_slice(&2u16.to_be_bytes());
        // first segment is 500 bytes and 5 seconds
        box_bytes.extend_from_slice(&500u32.to_be_bytes());
        box_bytes.extend_from_slice(&5000u32.to_be_bytes());
        box_bytes.extend_from_slice(&0x8000_0000u32.to_be_bytes());
        // second segment is 700 bytes and 4.5 seconds
        box_bytes.extend_from_slice(&700u32.to_be_bytes());
        box_bytes.extend_from_slice(&4500u32.to_be_bytes());
        box_bytes.extend_from_slice(&0x8000_0000u32.to_be_bytes());

        let segs = parse_sidx(&box_bytes, 999).expect("parsed sidx");
        assert_eq!(segs.len(), 2);
        assert_eq!((segs[0].byte_start, segs[0].byte_end), (1000, 1499));
        assert!((segs[0].pts_secs - 0.0).abs() < 1e-6);
        assert_eq!((segs[1].byte_start, segs[1].byte_end), (1500, 2199));
        assert!((segs[1].pts_secs - 5.0).abs() < 1e-6);
        assert_eq!(find_segment(&segs, 6.2), 1);
    }

    #[test]
    fn samples_video_edge_colors_skipping_letterbox_bars() {
        let (w, h) = (32u32, 32u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                // top and bottom 6 rows are black letterbox bars
                let px = if y < 6 || y >= h - 6 {
                    [0, 0, 0, 255]
                } else if x < w / 2 {
                    [200, 40, 40, 255]
                } else {
                    [40, 80, 220, 255]
                };
                rgba[i..i + 4].copy_from_slice(&px);
            }
        }
        let edges = sample_edge_colors(&rgba, w, h);
        assert!(edges.left[0] > 0.7 && edges.left[2] < 0.25);
        assert!(edges.right[2] > 0.75 && edges.right[0] < 0.25);
        assert!(edges.bottom[0] > 0.3 && edges.bottom[2] > 0.3);
    }

    #[test]
    fn frame_slot_reuses_buffers_without_reallocating() {
        let mut slot = FrameSlot::default();
        let mut work = vec![1u8; 64];
        let ptr_first = work.as_ptr();
        slot.publish(&mut work);
        let ptr_second = work.as_ptr();
        assert_ne!(ptr_first, ptr_second);
        let taken = slot.take_ready().expect("first frame ready");
        assert_eq!(taken.as_ptr(), ptr_first);
        slot.recycle(taken);
        work.fill(2);
        slot.publish(&mut work);
        assert_eq!(work.as_ptr(), ptr_first);
        let taken2 = slot.take_ready().expect("second frame ready");
        assert_eq!(taken2.as_ptr(), ptr_second);
        assert_eq!(taken2[0], 2);
        slot.recycle(taken2);
        slot.clear();
        assert!(slot.take_ready().is_none());
    }
}
