// the big outlined welcomes behind the first page, one language after another drifting to the left

use super::{HEIGHT, WIDTH};
use crate::gfx::{Color, Gpu, ImageId, Rect, Renderer, Scene, TextStyle, TextSystem, Weight};
use crate::i18n::Language;
use crate::ui::Curve;
use cosmic_text::Command;
use resvg::tiny_skia::{BlendMode, FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};
use std::sync::mpsc;

// only scripts whose letters stand apart, since each letter is drawn on its own
const WORDS: [&str; 13] = [
    "WELCOME", "환영합니다", "BIENVENIDO", "BIENVENUE", "BEM-VINDO", "HOŞ GELDİN", "ようこそ", "WILLKOMMEN", "欢迎", "BENVENUTO", "ВІТАЄМО", "WELKOM", "SELAMAT DATANG",
];

const SIZE: f32 = 705.0;
const BASELINE: f32 = 1085.0;
const LINE: f32 = 3.0;
const FAINT: f32 = 0.066;
const BETWEEN_WORDS: f32 = 330.0;

// how fast they drift, where the first word comes to rest, and how far off to the right it starts
const SPEED: f32 = 150.0;
const START: f32 = 60.0;
const RUN_UP: f32 = 1500.0;

// letters are drawn this long before they come in, and forgotten this far after they left
const AHEAD: f32 = 900.0;
const BEHIND: f32 = 800.0;

enum Ink {
    None,
    Asked,
    Ready(ImageId),
}

struct Letter {
    place: Rect,
    ink: Ink,
}

enum News {
    // where every letter stands on the tape, and how long the tape is before it starts over
    Tape(Vec<Rect>, f32),
    Drawn { index: usize, width: u32, height: u32, pixels: Vec<u8> },
}

pub(super) struct Greetings {
    letters: Vec<Letter>,
    length: f32,
    news: mpsc::Receiver<News>,
    asks: mpsc::Sender<usize>,
}

impl Greetings {
    // the letters are shaped and drawn on their own thread, a big korean glyph would cost a frame here
    pub(super) fn new(unit: f32) -> Self {
        let (tell, news) = mpsc::channel();
        let (asks, asked) = mpsc::channel();
        let first = own_word(crate::i18n::current_language());
        let _ = std::thread::Builder::new().name("mochy-setup-words".into()).spawn(move || work(unit, first, &asked, &tell));
        Self { letters: Vec::new(), length: 0.0, news, asks }
    }

    // keeps only the letters near the window, age seconds into the welcome, true once those are all drawn
    pub(super) fn pump(&mut self, gpu: &Gpu, renderer: &mut Renderer, age: f32) -> bool {
        match self.news.try_recv() {
            Ok(News::Tape(places, length)) => {
                self.letters = places.into_iter().map(|place| Letter { place, ink: Ink::None }).collect();
                self.length = length;
            }
            Ok(News::Drawn { index, width, height, pixels }) => {
                self.letters[index].ink = Ink::Ready(renderer.upload_image_premul(gpu, width, height, &pixels));
            }
            // without the thread there's nothing to wait for, the page is fine without them
            Err(mpsc::TryRecvError::Disconnected) => return true,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let mut ready = !self.letters.is_empty();
        for (index, letter) in self.letters.iter_mut().enumerate() {
            let near = along(letter.place.x, age, self.length) < WIDTH + AHEAD;
            match letter.ink {
                Ink::None if near => {
                    letter.ink = if self.asks.send(index).is_ok() { Ink::Asked } else { Ink::None };
                    ready = false;
                }
                Ink::Asked => ready = false,
                Ink::Ready(image) if !near => {
                    renderer.remove_image(image);
                    letter.ink = Ink::None;
                }
                _ => {}
            }
        }
        ready
    }

    // gives every letter back once the first page is gone for good, which also ends the thread and frees its fonts
    pub(super) fn dispose(self, renderer: &mut Renderer) {
        for letter in self.letters {
            if let Ink::Ready(image) = letter.ink {
                renderer.remove_image(image);
            }
        }
    }

    // shift moves them along with the page they belong to, a little faster than it so they feel further back
    pub(super) fn draw(&self, scene: &mut Scene, corner: (f32, f32), age: f32, shift: f32, solid: f32) {
        let run_up = RUN_UP * (1.0 - Curve::Ios.at(age / 1.7));
        for letter in &self.letters {
            let Ink::Ready(image) = letter.ink else { continue };
            let rest = along(letter.place.x, age, self.length);
            let x = rest + run_up + shift * 1.5;
            // one that already left stays gone, or the end of the tape would lead the first word in
            if rest + letter.place.w > -corner.0 && x < scene.width() {
                let place = Rect::new(corner.0 + x, corner.1 + letter.place.y, letter.place.w, letter.place.h);
                scene.image(image, place, 0.0, FAINT * solid);
            }
        }
    }
}

// where on screen something at x on the tape is, with the tape joined end to end
fn along(x: f32, age: f32, length: f32) -> f32 {
    (x + START - SPEED * age + BEHIND).rem_euclid(length.max(1.0)) - BEHIND
}

fn own_word(language: Language) -> usize {
    match language {
        Language::Korean => 1,
        Language::Spanish => 2,
        Language::French => 3,
        Language::PortugueseBrazilian => 4,
        Language::Turkish => 5,
        _ => 0,
    }
}

// lays the tape out once, then draws whichever letter is asked for until the first page is gone
fn work(unit: f32, first: usize, asked: &mpsc::Receiver<usize>, tell: &mpsc::Sender<News>) {
    let (letters, length) = tape(unit, first);
    let places = letters.iter().map(|l| Rect::new(l.left as f32 / unit, l.top as f32 / unit, l.width as f32 / unit, l.height as f32 / unit)).collect();
    if tell.send(News::Tape(places, length)).is_err() {
        return;
    }
    while let Ok(index) = asked.recv() {
        let Some(pixels) = letters[index].draw(unit) else { continue };
        let (width, height) = (letters[index].width, letters[index].height);
        if tell.send(News::Drawn { index, width, height, pixels }).is_err() {
            return;
        }
    }
}

// one letter's shape and the box it's drawn in, all in screen pixels from the start of the tape
struct Outline {
    path: Path,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
}

impl Outline {
    // cut off where the window ends, since the bottom of the letters is always below it
    fn new(path: Path, unit: f32) -> Option<Self> {
        let (bounds, room) = (path.bounds(), LINE * unit + 2.0);
        let (left, top) = ((bounds.left() - room).floor(), (bounds.top() - room).floor());
        let (right, bottom) = ((bounds.right() + room).ceil(), (bounds.bottom() + room).ceil().min(HEIGHT * unit));
        if right <= left || bottom <= top {
            return None;
        }
        Some(Self { path, left: left as i32, top: top as i32, width: (right - left) as u32, height: (bottom - top) as u32 })
    }

    // a line around the outside only, so letters built from overlapping strokes don't show their insides
    fn draw(&self, unit: f32) -> Option<Vec<u8>> {
        let mut pixmap = Pixmap::new(self.width, self.height)?;
        let place = Transform::from_translate(-self.left as f32, -self.top as f32);
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        let stroke = Stroke { width: 2.0 * LINE * unit, ..Stroke::default() };
        pixmap.stroke_path(&self.path, &paint, &stroke, place, None);
        paint.blend_mode = BlendMode::DestinationOut;
        pixmap.fill_path(&self.path, &paint, FillRule::Winding, place, None);
        Some(pixmap.take())
    }
}

// every word one after another, starting with the user's own, skipping any this computer has no font for
fn tape(unit: f32, first: usize) -> (Vec<Outline>, f32) {
    let mut text = TextSystem::new();
    let style = TextStyle::new(SIZE, Weight::Bold, Color::WHITE);
    let (mut letters, mut end) = (Vec::new(), 0.0);
    for i in 0..WORDS.len() {
        let word = WORDS[(first + i) % WORDS.len()];
        if let Some(outlines) = trace_word(&mut text, word, &style, unit, end) {
            letters.extend(outlines);
            end += text.measure(word, &style).0 + BETWEEN_WORDS;
        }
    }
    (letters, end)
}

fn trace_word(text: &mut TextSystem, word: &str, style: &TextStyle, unit: f32, start: f32) -> Option<Vec<Outline>> {
    let laid = text.layout(word, style, unit);
    let mut outlines = Vec::with_capacity(laid.glyphs.len());
    for glyph in &laid.glyphs {
        // glyph zero is the empty box a font shows for a letter it doesn't have
        if glyph.key.glyph_id == 0 {
            return None;
        }
        let commands = text.glyph_outline(glyph.key)?;
        if let Some(path) = trace(&commands, start * unit + glyph.x as f32, BASELINE * unit) {
            outlines.extend(Outline::new(path, unit));
        }
    }
    Some(outlines)
}

// a font's outline as a path, turned the right way up with its baseline at y
pub(super) fn trace(commands: &[Command], x: f32, y: f32) -> Option<Path> {
    let mut path = PathBuilder::new();
    for command in commands {
        match *command {
            Command::MoveTo(p) => path.move_to(x + p.x, y - p.y),
            Command::LineTo(p) => path.line_to(x + p.x, y - p.y),
            Command::QuadTo(a, p) => path.quad_to(x + a.x, y - a.y, x + p.x, y - p.y),
            Command::CurveTo(a, b, p) => path.cubic_to(x + a.x, y - a.y, x + b.x, y - b.y, x + p.x, y - p.y),
            Command::Close => path.close(),
        }
    }
    path.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tape_only_moves_left_and_starts_over() {
        let length = 9000.0;
        assert_eq!(along(0.0, 0.0, length), START);
        assert!(along(0.0, 2.0, length) < along(0.0, 1.0, length));
        let round = length / SPEED;
        assert!((along(0.0, round, length) - START).abs() < 0.1);
    }

    #[test]
    fn latin_words_always_have_letters() {
        let (letters, length) = tape(0.25, 0);
        assert!(letters.len() >= WORDS[0].len());
        assert!(length > WIDTH + AHEAD + BEHIND);
        let pixels = letters[0].draw(0.25).unwrap();
        assert!(pixels.iter().any(|v| *v > 200));
    }
}
