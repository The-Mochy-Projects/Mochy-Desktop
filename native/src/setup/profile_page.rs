// the page that asks for a name and a photo, only for someone whose phone or backup didn't bring them along

use super::panel::{Panel, PHOTO};
use super::welcome::round_button;
use super::{at, page};
use crate::backend::Wake;
use crate::gfx::{Color, Gpu, ImageId, Renderer, Scene, TextSystem};
use crate::imports::Imports;
use crate::theme::{bold, font};
use crate::ui::{div, id, text, El, Ui};
use crate::widgets::{text_field, TextFieldOpts};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

const NEXT: &str = "setup-profile-next";
const NAME: &str = "setup-name";
const LONGEST_NAME: usize = 32;
// a field with the keyboard in it is drawn a bit lighter, which lands on the gray of the panel
const FIELD: Color = Color::hex(0x1b1b1b);
const LEFT: f32 = 94.0;
const FIELD_WIDTH: f32 = 674.0;
const FIELD_HEIGHT: f32 = 80.0;
// big enough for the circle here and for every place the app shows it
const PHOTO_SIDE: u32 = 512;

// the picked photo as it's kept, and its pixels until the graphics card has them
struct Photo {
    file: Vec<u8>,
    pixels: Vec<u8>,
}

pub(super) struct ProfilePage {
    panel: Panel,
    name: String,
    coming: Option<mpsc::Receiver<Option<Photo>>>,
    picture: Option<ImageId>,
    file: Option<Vec<u8>>,
    is_unreadable: bool,
    // the name field takes the keyboard once when the page opens
    greeted: bool,
}

impl ProfilePage {
    pub(super) fn new(gpu: &Gpu, renderer: &mut Renderer, unit: f32) -> Result<Self, String> {
        let panel = Panel::new(gpu, renderer, unit)?;
        Ok(Self { panel, name: String::new(), coming: None, picture: None, file: None, is_unreadable: false, greeted: false })
    }

    // true once the words around the photo are ready
    pub(super) fn pump(&mut self, gpu: &Gpu, renderer: &mut Renderer) -> bool {
        match self.coming.as_ref().map(mpsc::Receiver::try_recv) {
            Some(Ok(photo)) => {
                self.coming = None;
                self.is_unreadable = photo.is_none();
                if let Some(photo) = photo {
                    if let Some(old) = self.picture.replace(renderer.upload_image_premul(gpu, PHOTO_SIDE, PHOTO_SIDE, &photo.pixels)) {
                        renderer.remove_image(old);
                    }
                    self.file = Some(photo.file);
                }
            }
            // the picker was closed without picking anything
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.coming = None,
            _ => {}
        }
        self.panel.pump(gpu, renderer)
    }

    // reads what's typed and picked, true when the person is done here
    pub(super) fn update(&mut self, ui: &mut Ui, ready: bool, wake: &Wake) -> bool {
        if !std::mem::replace(&mut self.greeted, true) {
            ui.focus(id(NAME));
        }
        if ready && ui.clicked(id(PHOTO)) && self.coming.is_none() {
            self.load(wake, || crate::system::pick_file_now("Choose a photo", "Pictures", &["png", "jpg", "jpeg", "webp"]));
        }
        ready && (ui.clicked(id(NEXT)) || ui.input.enter)
    }

    // a picture that was dropped on the window
    pub(super) fn drop_file(&mut self, path: PathBuf, wake: &Wake) {
        self.load(wake, move || Some(path));
    }

    // the picker and the decoding both take their time, so they get a thread
    fn load(&mut self, wake: &Wake, pick: impl FnOnce() -> Option<PathBuf> + Send + 'static) {
        let (tell, coming) = mpsc::channel();
        self.coming = Some(coming);
        let wake = wake.clone();
        std::thread::spawn(move || {
            if let Some(path) = pick() {
                let _ = tell.send(open(&path));
            }
            drop(tell);
            wake();
        });
    }

    // an empty page changes nothing
    pub(super) fn save(&mut self, imports: Option<&Imports>) {
        let name = self.name.trim().to_string();
        let file = self.file.take();
        if let Some(imports) = imports.filter(|_| !name.is_empty() || file.is_some()) {
            imports.introduce(name, file);
        }
    }

    pub(super) fn draw<'a>(&mut self, ui: &mut Ui) -> El<'a> {
        let opts = TextFieldOpts { max_len: LONGEST_NAME, font_size: 31.0, height: FIELD_HEIGHT, radius: FIELD_HEIGHT * 0.5, px: 36.0, bg: Some(FIELD), ..TextFieldOpts::default() };
        let (field, _, _) = text_field(ui, id(NAME), &mut self.name, opts);
        let note = self.is_unreadable.then(|| text("Couldn't open that picture. Try a PNG, JPEG, or WebP image.", font(22.0, Color::hex(0xff6b6b))));
        page()
            .child_opt(note.map(|note| at(LEFT, 914.0, note)))
            .child(div().absolute(None, None, Some(224.0), Some(LEFT)).w(820.0).child(text("What can we call you?", bold(32.0, Color::WHITE).tracking(-0.056))))
            .child(at(LEFT, 819.0, div().w(FIELD_WIDTH).child(field)))
            .child(at(LEFT + FIELD_WIDTH + 18.0, 819.0, round_button(ui, id(NEXT), FIELD_HEIGHT)))
    }

    pub(super) fn draw_panel(&self, ui: &mut Ui, scene: &mut Scene, text: &mut TextSystem, away: f32, time: f32) {
        self.panel.draw(ui, scene, text, self.picture, away, time);
    }
}

// the middle of a picture turned the right way up, small enough to send to a phone too
fn open(path: &Path) -> Option<Photo> {
    let mut decoder = ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let turned = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(turned) = turned {
        picture.apply_orientation(turned);
    }
    let square = picture.resize_to_fill(PHOTO_SIDE, PHOTO_SIDE, image::imageops::FilterType::CatmullRom).into_rgba8();
    let file = keep(&square)?;
    let mut pixels = square.into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = (u16::from(*channel) * alpha / 255) as u8;
        }
    }
    Some(Photo { file, pixels })
}

// a jpeg is far smaller, but only a png can keep see-through parts
fn keep(square: &RgbaImage) -> Option<Vec<u8>> {
    let mut file = Vec::new();
    if square.pixels().all(|pixel| pixel.0[3] == 255) {
        JpegEncoder::new_with_quality(&mut file, 92).encode_image(&DynamicImage::ImageRgba8(square.clone()).into_rgb8()).ok()?;
    } else {
        square.write_to(&mut Cursor::new(&mut file), ImageFormat::Png).ok()?;
    }
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn saved(name: &str, picture: &RgbaImage) -> PathBuf {
        let path = std::env::temp_dir().join(format!("mochy-photo-{}-{name}.png", std::process::id()));
        picture.save(&path).unwrap();
        path
    }

    #[test]
    fn a_photo_becomes_a_small_square() {
        let path = saved("wide", &RgbaImage::from_pixel(1200, 700, Rgba([200, 40, 40, 255])));
        let photo = open(&path).unwrap();
        assert_eq!(photo.pixels.len(), (PHOTO_SIDE * PHOTO_SIDE * 4) as usize);
        assert!(photo.file.starts_with(&[0xff, 0xd8]));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_see_through_photo_stays_that_way() {
        let path = saved("clear", &RgbaImage::from_pixel(300, 300, Rgba([255, 255, 255, 0])));
        let photo = open(&path).unwrap();
        assert!(photo.file.starts_with(b"\x89PNG") && photo.pixels.iter().all(|v| *v == 0));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn something_else_is_not_a_photo() {
        let path = std::env::temp_dir().join(format!("mochy-photo-{}.txt", std::process::id()));
        std::fs::write(&path, "hello").unwrap();
        assert!(open(&path).is_none());
        let _ = std::fs::remove_file(path);
    }
}
