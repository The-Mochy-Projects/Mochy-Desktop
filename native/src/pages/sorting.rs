// the orders songs and playlists can be put in, the phone's sort menu

use mochy_core::library::PlaylistSummary;
use mochy_core::youtube::models::SongItem;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    // the order a list already has, newest first for likes and by hand for a playlist
    #[default]
    Added,
    Title,
    Artist,
    Album,
    Length,
    Plays,
    // playlists only, the fullest one first
    Songs,
}

impl By {
    const ALL: [By; 7] = [By::Added, By::Title, By::Artist, By::Album, By::Length, By::Plays, By::Songs];

    fn key(self) -> &'static str {
        match self {
            By::Added => "added",
            By::Title => "title",
            By::Artist => "artist",
            By::Album => "album",
            By::Length => "length",
            By::Plays => "plays",
            By::Songs => "songs",
        }
    }
}

// the lists that each remember an order of their own
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Liked,
    History,
    Playlists,
    Downloads,
    Collection,
}

impl Place {
    pub fn key(self) -> &'static str {
        match self {
            Place::Liked => "liked",
            Place::History => "history",
            Place::Playlists => "playlists",
            Place::Downloads => "downloads",
            Place::Collection => "collection",
        }
    }

    pub fn choices(self) -> &'static [By] {
        match self {
            Place::Playlists => &[By::Added, By::Title, By::Songs],
            Place::Liked | Place::Collection => &[By::Added, By::Title, By::Artist, By::Album, By::Length, By::Plays],
            Place::History | Place::Downloads => &[By::Added, By::Title, By::Artist, By::Length, By::Plays],
        }
    }

    pub fn label(self, by: By) -> &'static str {
        match (by, self) {
            (By::Added, Place::Liked) => "Date liked",
            (By::Added, Place::History) => "Last played",
            (By::Added, Place::Playlists) => "Date created",
            (By::Added, Place::Downloads) => "Date downloaded",
            (By::Added, Place::Collection) => "Its own order",
            (By::Title, Place::Playlists) => "Name",
            (By::Title, _) => "Title",
            (By::Artist, _) => "Artist",
            (By::Album, _) => "Album",
            (By::Length, _) => "Length",
            (By::Plays, _) => "Most played",
            (By::Songs, _) => "Number of songs",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sorting {
    pub by: By,
    pub flipped: bool,
}

impl Sorting {
    // read back from the settings, where a flipped order ends in a minus
    pub fn parse(saved: &str) -> Self {
        let (key, flipped) = saved.strip_suffix('-').map_or((saved, false), |key| (key, true));
        Self { by: By::ALL.into_iter().find(|by| by.key() == key).unwrap_or_default(), flipped }
    }

    pub fn saved(self) -> String {
        format!("{}{}", self.by.key(), if self.flipped { "-" } else { "" })
    }

    pub fn is_usual(self) -> bool {
        self == Self::default()
    }

    // where each song goes, as places in the list it was handed
    pub fn songs(self, songs: &[SongItem], plays: &HashMap<String, u32>) -> Vec<usize> {
        let mut order: Vec<usize> = (0..songs.len()).collect();
        let words = |read: fn(&SongItem) -> String| -> Vec<String> { songs.iter().map(|s| read(s).to_lowercase()).collect() };
        match self.by {
            By::Added | By::Songs => {}
            By::Title => sort_words(&mut order, &words(|s| s.title.clone())),
            By::Artist => sort_words(&mut order, &words(SongItem::artist_names)),
            // songs without an album go last instead of piling up at the top
            By::Album => sort_words(&mut order, &words(|s| s.album.as_ref().map_or("\u{10ffff}".into(), |a| a.name.clone()))),
            By::Length => order.sort_by_key(|&i| songs[i].duration.unwrap_or(i64::MAX)),
            By::Plays => order.sort_by_key(|&i| std::cmp::Reverse(plays.get(&songs[i].id).copied().unwrap_or(0))),
        }
        if self.flipped {
            order.reverse();
        }
        order
    }

    pub fn playlists(self, lists: &[PlaylistSummary]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..lists.len()).collect();
        match self.by {
            By::Title => sort_words(&mut order, &lists.iter().map(|p| p.name.to_lowercase()).collect::<Vec<_>>()),
            By::Songs => order.sort_by_key(|&i| std::cmp::Reverse(lists[i].song_ids.len())),
            _ => {}
        }
        if self.flipped {
            order.reverse();
        }
        order
    }
}

fn sort_words(order: &mut [usize], words: &[String]) {
    order.sort_by(|&a, &b| words[a].cmp(&words[b]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochy_core::youtube::models::ArtistRef;

    fn song(id: &str, title: &str, artist: &str, secs: Option<i64>) -> SongItem {
        SongItem { id: id.into(), title: title.into(), artists: vec![ArtistRef { name: artist.into(), id: None }], album: None, duration: secs, thumbnail: String::new(), explicit: false, music_video_type: None, source: None }
    }

    #[test]
    fn songs_sort_by_every_choice_and_back_again() {
        let songs = [song("a", "beta", "Zed", Some(200)), song("b", "Alpha", "yan", None), song("c", "gamma", "Abe", Some(90))];
        let plays = HashMap::from([("c".to_string(), 9), ("a".to_string(), 2)]);
        let sorted = |saved: &str| Sorting::parse(saved).songs(&songs, &plays);
        assert_eq!(sorted("added"), [0, 1, 2]);
        assert_eq!(sorted("added-"), [2, 1, 0]);
        assert_eq!(sorted("title"), [1, 0, 2]);
        assert_eq!(sorted("artist"), [2, 1, 0]);
        assert_eq!(sorted("length"), [2, 0, 1]);
        assert_eq!(sorted("plays"), [2, 0, 1]);
        assert_eq!(sorted("something newer"), [0, 1, 2]);
    }

    #[test]
    fn an_order_reads_back_the_way_it_was_saved() {
        for by in By::ALL {
            for flipped in [false, true] {
                let sorting = Sorting { by, flipped };
                assert_eq!(Sorting::parse(&sorting.saved()), sorting);
            }
        }
    }
}
