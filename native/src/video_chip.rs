// the mac's own video chip through apple's videotoolbox, which decodes a cover for a sliver of the processor time software takes
use rust_h264::decoder::{ChromaFormat, Frame};
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::Mutex;

type Ref = *const c_void;
type Status = i32;

const NV12_VIDEO_RANGE: u32 = u32::from_be_bytes(*b"420v");
const CF_NUMBER_I32: isize = 3;
const BLOCK_MEMORY_NOW: u32 = 1;
const LOCK_READ_ONLY: u64 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct CmTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

type OnFrame = extern "C" fn(*mut c_void, *mut c_void, Status, u32, Ref, CmTime, CmTime);

#[repr(C)]
struct OutputCallback {
    on_frame: OnFrame,
    caught: *mut c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: Ref;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFRelease(object: Ref);
    fn CFNumberCreate(allocator: Ref, kind: isize, value: *const c_void) -> Ref;
    fn CFDictionaryCreate(allocator: Ref, keys: *const Ref, values: *const Ref, count: isize, key_calls: *const c_void, value_calls: *const c_void) -> Ref;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: Ref;
    fn CVPixelBufferLockBaseAddress(image: Ref, flags: u64) -> Status;
    fn CVPixelBufferUnlockBaseAddress(image: Ref, flags: u64) -> Status;
    fn CVPixelBufferGetPixelFormatType(image: Ref) -> u32;
    fn CVPixelBufferGetWidth(image: Ref) -> usize;
    fn CVPixelBufferGetHeight(image: Ref) -> usize;
    fn CVPixelBufferGetBaseAddressOfPlane(image: Ref, plane: usize) -> *const u8;
    fn CVPixelBufferGetBytesPerRowOfPlane(image: Ref, plane: usize) -> usize;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: Ref, count: usize, sets: *const *const u8, sizes: *const usize, length_size: c_int, out: *mut Ref) -> Status;
    fn CMBlockBufferCreateWithMemoryBlock(allocator: Ref, memory: *mut c_void, length: usize, block_allocator: Ref, source: *const c_void, offset: usize, data_length: usize, flags: u32, out: *mut Ref) -> Status;
    fn CMBlockBufferReplaceDataBytes(source: *const c_void, block: Ref, offset: usize, length: usize) -> Status;
    fn CMSampleBufferCreateReady(allocator: Ref, block: Ref, format: Ref, samples: isize, timings: isize, timing: *const c_void, sizes: isize, size: *const usize, out: *mut Ref) -> Status;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    static kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder: Ref;
    fn VTDecompressionSessionCreate(allocator: Ref, format: Ref, decoder: Ref, image: Ref, callback: *const OutputCallback, out: *mut Ref) -> Status;
    fn VTDecompressionSessionDecodeFrame(session: Ref, sample: Ref, flags: u32, frame: *mut c_void, info: *mut u32) -> Status;
    fn VTDecompressionSessionWaitForAsynchronousFrames(session: Ref) -> Status;
    fn VTDecompressionSessionInvalidate(session: Ref);
}

// one apple object that lets go of itself
struct Owned(Ref);

impl Owned {
    // wrapped only when there is something, since letting go of nothing takes the whole app down
    fn held(object: Ref) -> Option<Self> {
        (!object.is_null()).then(|| Self(object))
    }

    // apple's create calls fill in the object and answer zero when it worked
    fn make(create: impl FnOnce(*mut Ref) -> Status) -> Option<Self> {
        let mut object = null();
        let status = create(&mut object);
        Self::held(object).filter(|_| status == 0)
    }

    fn setting(key: Ref, value: Ref) -> Option<Self> {
        let dictionary = unsafe { CFDictionaryCreate(null(), &key, &value, 1, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks) };
        Self::held(dictionary)
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

pub(crate) struct ChipDecoder {
    session: Owned,
    format: Owned,
    // boxed so the address the chip writes to stays put when the decoder moves
    caught: Box<Mutex<Option<Frame>>>,
}

impl ChipDecoder {
    // nothing when this mac can't decode the video in hardware, and the software decoder takes over
    pub(crate) fn open(avcc: &[u8]) -> Option<Self> {
        let (length_size, sets) = parameter_sets(avcc)?;
        let starts: Vec<*const u8> = sets.iter().map(|set| set.as_ptr()).collect();
        let sizes: Vec<usize> = sets.iter().map(|set| set.len()).collect();
        let format = Owned::make(|out| unsafe { CMVideoFormatDescriptionCreateFromH264ParameterSets(null(), sets.len(), starts.as_ptr(), sizes.as_ptr(), length_size, out) })?;
        let hardware_only = Owned::setting(unsafe { kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder }, unsafe { kCFBooleanTrue })?;
        let kind = NV12_VIDEO_RANGE as i32;
        let kind = unsafe { CFNumberCreate(null(), CF_NUMBER_I32, (&raw const kind).cast()) };
        let kind = Owned::held(kind)?;
        let image = Owned::setting(unsafe { kCVPixelBufferPixelFormatTypeKey }, kind.0)?;
        let caught = Box::new(Mutex::new(None));
        let callback = OutputCallback { on_frame: catch_frame, caught: (&raw const *caught).cast_mut().cast() };
        let session = Owned::make(|out| unsafe { VTDecompressionSessionCreate(null(), format.0, hardware_only.0, image.0, &callback, out) })?;
        Some(Self { session, format, caught })
    }

    // one picture in, one picture out, still in the order the file keeps them
    pub(crate) fn decode(&mut self, sample: &[u8]) -> Option<Frame> {
        let size = sample.len();
        let block = Owned::make(|out| unsafe { CMBlockBufferCreateWithMemoryBlock(null(), null_mut(), size, null(), null(), 0, size, BLOCK_MEMORY_NOW, out) })?;
        if unsafe { CMBlockBufferReplaceDataBytes(sample.as_ptr().cast(), block.0, 0, size) } != 0 {
            return None;
        }
        let sample = Owned::make(|out| unsafe { CMSampleBufferCreateReady(null(), block.0, self.format.0, 1, 0, null(), 1, &size, out) })?;
        // with no flags the call only comes back once the picture was handed to catch_frame
        let status = unsafe { VTDecompressionSessionDecodeFrame(self.session.0, sample.0, 0, null_mut(), null_mut()) };
        let frame = self.caught.lock().ok()?.take();
        frame.filter(|_| status == 0)
    }
}

impl Drop for ChipDecoder {
    fn drop(&mut self) {
        // the chip has to be done with the caught frame's memory before that goes away
        unsafe {
            VTDecompressionSessionWaitForAsynchronousFrames(self.session.0);
            VTDecompressionSessionInvalidate(self.session.0);
        }
    }
}

extern "C" fn catch_frame(caught: *mut c_void, _frame: *mut c_void, status: Status, _info: u32, image: Ref, _at: CmTime, _length: CmTime) {
    if status != 0 || image.is_null() {
        return;
    }
    let caught = unsafe { &*caught.cast::<Mutex<Option<Frame>>>() };
    if let Ok(mut slot) = caught.lock() {
        *slot = copy_image(image);
    }
}

// copies the picture out of the chip's memory, with its paired up colours split the way the software decoder gives them
fn copy_image(image: Ref) -> Option<Frame> {
    if unsafe { CVPixelBufferGetPixelFormatType(image) } != NV12_VIDEO_RANGE || unsafe { CVPixelBufferLockBaseAddress(image, LOCK_READ_ONLY) } != 0 {
        return None;
    }
    let (width, height) = unsafe { (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image)) };
    let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
    let frame = plane(image, 0, width, height).zip(plane(image, 1, half_width * 2, half_height)).map(|(luma, colour)| {
        let mut y = Vec::with_capacity(width * height);
        luma.for_each(|row| y.extend_from_slice(row));
        let (mut u, mut v) = (Vec::with_capacity(half_width * half_height), Vec::with_capacity(half_width * half_height));
        for row in colour {
            u.extend(row.iter().step_by(2));
            v.extend(row.iter().skip(1).step_by(2));
        }
        Frame { width: width as u32, height: height as u32, y, u, v, pic_order_cnt: 0, chroma_format: ChromaFormat::Yuv420, bit_depth: 8 }
    });
    unsafe { CVPixelBufferUnlockBaseAddress(image, LOCK_READ_ONLY) };
    frame
}

// the rows of one plane without the padding the chip leaves after each, only good while the image is locked
fn plane<'a>(image: Ref, index: usize, width: usize, height: usize) -> Option<impl Iterator<Item = &'a [u8]>> {
    let (start, stride) = unsafe { (CVPixelBufferGetBaseAddressOfPlane(image, index), CVPixelBufferGetBytesPerRowOfPlane(image, index)) };
    if start.is_null() || stride < width {
        return None;
    }
    Some((0..height).map(move |row| unsafe { std::slice::from_raw_parts(start.add(row * stride), width) }))
}

// the length prefix size and the raw setup units from an mp4's avcc box
fn parameter_sets(avcc: &[u8]) -> Option<(c_int, Vec<&[u8]>)> {
    let length_size = (avcc.get(4)? & 3) + 1;
    let mut sets = Vec::new();
    let mut at = 5;
    for count_bits in [0x1f, 0xff] {
        let count = avcc.get(at)? & count_bits;
        at += 1;
        for _ in 0..count {
            let size = u16::from_be_bytes([*avcc.get(at)?, *avcc.get(at + 1)?]) as usize;
            sets.push(avcc.get(at + 2..at + 2 + size)?);
            at += 2 + size;
        }
    }
    (sets.len() >= 2).then_some((length_size.into(), sets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_setup_units_and_refuses_a_cut_off_box() {
        let avcc = [1, 100, 0, 31, 0xff, 0xe1, 0, 3, 0x67, 1, 2, 1, 0, 2, 0x68, 9];
        let (length_size, sets) = parameter_sets(&avcc).unwrap();
        assert_eq!((length_size, sets), (4, vec![&[0x67, 1, 2][..], &[0x68, 9][..]]));
        assert!(parameter_sets(&avcc[..14]).is_none());
        assert!(ChipDecoder::open(&avcc).is_none());
    }
}
