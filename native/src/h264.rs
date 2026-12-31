// one h.264 decoder for covers and youtube videos, on the video chip where the app can reach one and in software everywhere else
use crate::video::Sample;
#[cfg(target_os = "macos")]
use crate::video_chip::ChipDecoder;
use rust_h264::decoder::{Frame, OrderedDecoder};
use rust_h264::nal::{parse_avcc, parse_avcc_config};
#[cfg(any(target_os = "macos", test))]
use std::collections::BTreeMap;
use std::collections::VecDeque;

const REORDER_DEPTH: usize = 6;
// a chip can lose its session when the mac sleeps or switches graphics, but one that keeps failing isn't asked again
#[cfg(target_os = "macos")]
const CHIP_CHANCES: u8 = 3;

enum Engine {
    #[cfg(target_os = "macos")]
    Chip(ChipDecoder, ShownOrder),
    Software(Box<OrderedDecoder>),
}

pub(crate) struct H264Decoder {
    avcc: Vec<u8>,
    length_size: usize,
    engine: Engine,
    #[cfg(target_os = "macos")]
    chip_failures: u8,
}

impl H264Decoder {
    pub(crate) fn open(avcc: &[u8]) -> Option<Self> {
        let length_size = parse_avcc_config(avcc).ok()?.length_size;
        #[cfg(target_os = "macos")]
        if let Some(chip) = ChipDecoder::open(avcc) {
            return Some(Self { avcc: avcc.to_vec(), length_size, engine: Engine::Chip(chip, ShownOrder::default()), chip_failures: 0 });
        }
        Self::software(avcc, length_size)
    }

    fn software(avcc: &[u8], length_size: usize) -> Option<Self> {
        let engine = Engine::Software(Box::new(software_engine(avcc)?));
        Some(Self {
            avcc: avcc.to_vec(),
            length_size,
            engine,
            #[cfg(target_os = "macos")]
            chip_failures: CHIP_CHANCES,
        })
    }

    // call before a run of samples counted from zero, like one lap of a clip or one piece of a video
    pub(crate) fn begin_run(&mut self) {
        match &mut self.engine {
            #[cfg(target_os = "macos")]
            Engine::Chip(_, order) => *order = ShownOrder::default(),
            Engine::Software(_) => {}
        }
    }

    // forgets everything decoded so far, for a jump to another part of the video
    pub(crate) fn start_over(&mut self) {
        self.begin_run();
        match &mut self.engine {
            #[cfg(target_os = "macos")]
            Engine::Chip(..) => {}
            Engine::Software(decoder) => {
                if let Some(fresh) = software_engine(&self.avcc) {
                    **decoder = fresh;
                }
            }
        }
    }

    // adds every frame that's ready to be shown, and says false when decoding has to begin again from a keyframe
    #[must_use]
    pub(crate) fn decode(&mut self, sample: &[u8], place: usize, shown: &mut VecDeque<Frame>) -> bool {
        match &mut self.engine {
            #[cfg(target_os = "macos")]
            Engine::Chip(chip, order) => {
                if let Some(frame) = chip.decode(sample) {
                    order.add(place, Some(frame), shown);
                    return true;
                }
                self.replace_chip();
                false
            }
            Engine::Software(decoder) => {
                // it puts frames in order by itself, so where the sample sits doesn't matter here
                let _ = place;
                for nal in &parse_avcc(sample, self.length_size) {
                    if let Ok(frames) = decoder.decode_nal(nal) {
                        shown.extend(frames);
                    }
                }
                true
            }
        }
    }

    // a sample that couldn't be read, so the frames after it don't wait for it
    pub(crate) fn skip(&mut self, place: usize, shown: &mut VecDeque<Frame>) {
        match &mut self.engine {
            #[cfg(target_os = "macos")]
            Engine::Chip(_, order) => order.add(place, None, shown),
            Engine::Software(_) => _ = (place, shown),
        }
    }

    // the last frames of a clip, leaving the decoder ready for its first sample again
    pub(crate) fn finish_lap(&mut self, shown: &mut VecDeque<Frame>) {
        match &mut self.engine {
            #[cfg(target_os = "macos")]
            Engine::Chip(_, order) => shown.extend(std::mem::take(&mut order.waiting).into_values().flatten()),
            Engine::Software(decoder) => shown.extend(decoder.flush()),
        }
        self.start_over();
    }

    #[cfg(target_os = "macos")]
    fn replace_chip(&mut self) {
        self.chip_failures += 1;
        let fresh = if self.chip_failures < CHIP_CHANCES { ChipDecoder::open(&self.avcc) } else { None };
        if let Some(chip) = fresh {
            self.engine = Engine::Chip(chip, ShownOrder::default());
        } else if let Some(software) = software_engine(&self.avcc) {
            crate::diag::log("the video chip gave up on a cover, so it plays in software");
            self.engine = Engine::Software(Box::new(software));
        }
    }
}

fn software_engine(avcc: &[u8]) -> Option<OrderedDecoder> {
    let config = parse_avcc_config(avcc).ok()?;
    let mut decoder = OrderedDecoder::with_max_depth(REORDER_DEPTH);
    for nal in config.sps_nals.iter().chain(&config.pps_nals) {
        let _ = decoder.decode_nal(nal);
    }
    Some(decoder)
}

// files keep frames in the order they're decoded, so this says which place each one is shown in
pub(crate) fn shown_places(samples: &[Sample]) -> Vec<usize> {
    let mut decoded_at = 0i64;
    let mut order: Vec<(i64, usize)> = Vec::with_capacity(samples.len());
    for (index, sample) in samples.iter().enumerate() {
        order.push((decoded_at + i64::from(sample.shown_late), index));
        decoded_at += i64::from(sample.duration);
    }
    order.sort_unstable();
    let mut places = vec![0; samples.len()];
    for (place, (_, index)) in order.into_iter().enumerate() {
        places[index] = place;
    }
    places
}

// holds decoded frames back until every frame shown before them is out
#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
struct ShownOrder {
    next: usize,
    waiting: BTreeMap<usize, Option<Frame>>,
}

#[cfg(any(target_os = "macos", test))]
impl ShownOrder {
    fn add(&mut self, place: usize, frame: Option<Frame>, shown: &mut VecDeque<Frame>) {
        self.waiting.insert(place, frame);
        while let Some(frame) = self.waiting.remove(&self.next) {
            self.next += 1;
            shown.extend(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_h264::decoder::ChromaFormat;

    fn frame(tag: i32) -> Option<Frame> {
        Some(Frame { width: 0, height: 0, y: vec![], u: vec![], v: vec![], pic_order_cnt: tag, chroma_format: ChromaFormat::Yuv420, bit_depth: 8 })
    }

    #[test]
    fn frames_come_out_in_the_order_they_are_shown() {
        // a keyframe, then one shown three later with two that lean on it in between
        let late = [1, 3, 0, 0].map(|frames| Sample { offset: 0, size: 1, duration: 10, shown_late: frames * 10 });
        let places = shown_places(&late);
        assert_eq!(places, [0, 3, 1, 2]);
        let (mut order, mut shown) = (ShownOrder::default(), VecDeque::new());
        for (index, &place) in places.iter().enumerate() {
            order.add(place, frame(index as i32), &mut shown);
        }
        assert_eq!(shown.iter().map(|f| f.pic_order_cnt).collect::<Vec<_>>(), [0, 2, 3, 1]);
    }

    // every clip already saved on this mac, decoded both ways, has to give the same pictures in the same order
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn live_the_chip_matches_the_software_decoder() {
        let folder = std::env::var("MOCHY_CLIPS").expect("a folder of saved clips");
        for clip in std::fs::read_dir(folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mp4")) {
            let data = std::fs::read(&clip).unwrap();
            let track = crate::video::Mp4Track::parse(&data).unwrap();
            let run = |mut decoder: H264Decoder| {
                let (mut shown, began) = (VecDeque::new(), std::time::Instant::now());
                decoder.begin_run();
                for (sample, place) in track.samples.iter().zip(shown_places(&track.samples)) {
                    assert!(decoder.decode(&data[sample.offset..sample.offset + sample.size], place, &mut shown));
                }
                decoder.finish_lap(&mut shown);
                (shown, began.elapsed().as_secs_f64() * 1000.0 / track.samples.len() as f64)
            };
            let chip = H264Decoder::open(&track.avcc).unwrap();
            assert!(matches!(chip.engine, Engine::Chip(..)), "no video chip for {clip:?}");
            let (fast, fast_ms) = run(chip);
            let (slow, slow_ms) = run(H264Decoder::software(&track.avcc, 4).unwrap());
            println!("{} {} frames, chip {fast_ms:.2} ms and software {slow_ms:.2} ms each", clip.file_name().unwrap().to_string_lossy(), fast.len());
            assert_eq!(fast.len(), slow.len());
            for (index, (a, b)) in fast.iter().zip(&slow).enumerate() {
                // apple's chip rounds brightness its own way, the same few steps ffmpeg gets from it
                let is_close = |a: &[u8], b: &[u8]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 4);
                assert!((a.width, a.height) == (b.width, b.height) && is_close(&a.y, &b.y) && is_close(&a.u, &b.u) && is_close(&a.v, &b.v), "frame {index} differs");
            }
        }
    }

    #[test]
    fn a_missing_frame_holds_nothing_up() {
        let (mut order, mut shown) = (ShownOrder::default(), VecDeque::new());
        order.add(1, frame(1), &mut shown);
        assert!(shown.is_empty());
        order.add(0, None, &mut shown);
        assert_eq!(shown.len(), 1);
    }
}
