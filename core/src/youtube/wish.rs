// how a song should sound, high or light, and which kinds of audio are liked best when there's a choice

use super::json::Json;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Flac,
    Alac,
    Aac,
    Opus,
    Vorbis,
    Mp3,
}

impl Format {
    // lossless first, then the order youtube's own app goes by
    pub const ALL: [Format; 6] = [Format::Flac, Format::Alac, Format::Aac, Format::Opus, Format::Vorbis, Format::Mp3];

    pub fn key(self) -> &'static str {
        match self {
            Format::Flac => "flac",
            Format::Alac => "alac",
            Format::Aac => "aac",
            Format::Opus => "opus",
            Format::Vorbis => "vorbis",
            Format::Mp3 => "mp3",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Flac => "FLAC",
            Format::Alac => "ALAC",
            Format::Aac => "AAC",
            Format::Opus => "Opus",
            Format::Vorbis => "Ogg Vorbis",
            Format::Mp3 => "MP3",
        }
    }

    // every source has its own words for the same thing
    pub fn of(said: &str) -> Option<Self> {
        let said = said.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
        match () {
            _ if has(&["flac", "lossless", "hi_res", "hires"]) => Some(Format::Flac),
            _ if has(&["alac"]) => Some(Format::Alac),
            _ if has(&["opus"]) => Some(Format::Opus),
            _ if has(&["vorbis", "ogg"]) => Some(Format::Vorbis),
            _ if has(&["mp3", "mpeg"]) => Some(Format::Mp3),
            _ if has(&["aac", "mp4", "m4a", "high", "low"]) => Some(Format::Aac),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wish {
    pub is_high: bool,
    // the best liked first
    pub formats: Vec<Format>,
    // asks every source at once and takes the best liked format, instead of the first source that has the song
    pub compares: bool,
}

impl Default for Wish {
    fn default() -> Self {
        Self { is_high: true, formats: Format::ALL.to_vec(), compares: false }
    }
}

impl Wish {
    // an order as it's saved, and a format it doesn't mention goes to the end
    pub fn order(saved: &str) -> Vec<Format> {
        let mut order: Vec<Format> = Vec::new();
        for format in saved.split(',').filter_map(|key| Format::ALL.into_iter().find(|f| f.key() == key.trim())).chain(Format::ALL) {
            if !order.contains(&format) {
                order.push(format);
            }
        }
        order
    }

    // how far down the list a format is, and one nobody knows is last
    pub fn rank(&self, format: Option<Format>) -> usize {
        format.and_then(|format| self.formats.iter().position(|f| *f == format)).unwrap_or(self.formats.len())
    }

    // the best youtube can do, which only ever has these two
    pub fn youtube_rank(&self) -> usize {
        self.rank(Some(Format::Aac)).min(self.rank(Some(Format::Opus)))
    }

    // tells apart links to the same song in different formats
    pub(super) fn key(&self, video_id: &str) -> String {
        let is_opus = self.rank(Some(Format::Opus)) < self.rank(Some(Format::Aac));
        format!("{video_id}|{}{}", if self.is_high { 'h' } else { 'l' }, if is_opus { 'o' } else { 'a' })
    }

    // the best liked format there is, as sharp or as light as was asked for
    pub(super) fn pick<'j>(&self, offered: &[&'j Json]) -> Option<&'j Json> {
        let rank = |f: &Json| self.rank(Format::of(&f.get("mimeType").string().unwrap_or_default()));
        let bitrate = |f: &Json| f.get("bitrate").int().unwrap_or(0);
        if self.is_high {
            return offered.iter().copied().min_by_key(|f| (rank(f), -bitrate(f)));
        }
        // light is about using less data, so a liked format only wins when it's about as small as the smallest
        let small = offered.iter().map(|f| bitrate(f)).min()? * 5 / 4;
        offered.iter().copied().filter(|f| bitrate(f) <= small).min_by_key(|f| (rank(f), bitrate(f)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn wish(saved: &str, is_high: bool) -> Wish {
        Wish { is_high, formats: Wish::order(saved), compares: false }
    }

    #[test]
    fn a_saved_order_keeps_every_format() {
        assert_eq!(Wish::order(""), Format::ALL);
        let order = Wish::order("opus,flac,something,opus");
        assert_eq!(order[..2], [Format::Opus, Format::Flac]);
        assert_eq!(order.len(), Format::ALL.len());
    }

    #[test]
    fn youtube_gives_the_format_that_comes_first() {
        let all = json!([
            { "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 130_000 },
            { "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 49_000 },
            { "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 160_000 },
            { "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 52_000 },
        ]);
        let all = Json(all);
        let offered: Vec<&Json> = all.array().iter().collect();
        let bitrate = |wish: Wish| wish.pick(&offered).unwrap().get("bitrate").int().unwrap();
        assert_eq!(bitrate(wish("", true)), 130_000);
        assert_eq!(bitrate(wish("", false)), 49_000);
        assert_eq!(bitrate(wish("opus", true)), 160_000);
        // no small aac to be had, so light takes the small opus over the big aac
        let few: Vec<&Json> = vec![offered[0], offered[2], offered[3]];
        assert_eq!(wish("aac", false).pick(&few).unwrap().get("bitrate").int(), Some(52_000));
        assert_eq!(wish("aac", true).pick(&few).unwrap().get("bitrate").int(), Some(130_000));
        assert_eq!(bitrate(wish("flac,opus", false)), 52_000);
    }

    #[test]
    fn every_source_says_its_format_in_its_own_words() {
        assert_eq!(Format::of("FLAC"), Some(Format::Flac));
        assert_eq!(Format::of("LOSSLESS"), Some(Format::Flac));
        assert_eq!(Format::of("audio/webm; codecs=\"opus\""), Some(Format::Opus));
        assert_eq!(Format::of("m4a"), Some(Format::Aac));
        assert_eq!(Format::of("atmos"), None);
    }
}
