// the same recording under another id, for a song youtube took down or blocked here
use super::innertube::{split_artists, InnerTube};
use super::models::{SongItem, YTItem};

// two uploads of one recording differ by a second or two at most, a live cut or a remix by far more
const LENGTH_SLACK_SECS: i64 = 3;
const MOST_TRIED: usize = 3;

impl InnerTube {
    // ids worth trying instead, the closest search match first
    pub async fn other_uploads(&self, song: &SongItem) -> Vec<String> {
        let query = format!("{} {}", song.title, song.artist_names());
        let Ok(found) = self.search(&query, "songs").await else { return Vec::new() };
        found.items.iter().filter_map(YTItem::song).filter(|other| is_same_recording(song, other)).take(MOST_TRIED).map(|other| other.id.clone()).collect()
    }
}

// the whole title counts here, brackets too, so a live or sped up version never stands in for the real one
fn is_same_recording(song: &SongItem, other: &SongItem) -> bool {
    let (Some(length), Some(other_length)) = (song.duration, other.duration) else { return false };
    let artists = split_artists(&song.artist_names());
    song.id != other.id
        && song.explicit == other.explicit
        && (length - other_length).abs() <= LENGTH_SLACK_SECS
        && letters(&song.title) == letters(&other.title)
        && split_artists(&other.artist_names()).iter().any(|name| artists.contains(name))
}

fn letters(title: &str) -> String {
    title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::youtube::wish::Wish;

    fn song(id: &str, title: &str, artist: &str, seconds: i64) -> SongItem {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": title, "artists": [{ "name": artist, "id": null }], "duration": seconds, "thumbnail": ""
        })).unwrap()
    }

    #[test]
    fn only_the_same_recording_stands_in() {
        let gone = song("gone", "Blinding Lights", "The Weeknd", 200);
        assert!(is_same_recording(&gone, &song("a", "Blinding lights", "The Weeknd", 202)));
        assert!(!is_same_recording(&gone, &gone));
        assert!(!is_same_recording(&gone, &song("b", "Blinding Lights (Live)", "The Weeknd", 200)));
        assert!(!is_same_recording(&gone, &song("c", "Blinding Lights", "Cover Band", 200)));
        assert!(!is_same_recording(&gone, &song("d", "Blinding Lights", "The Weeknd", 262)));
    }

    #[tokio::test]
    #[ignore]
    async fn live_a_dead_id_finds_the_real_song() {
        let tube = InnerTube::new();
        let gone = song("aaaaaaaaaaa", "Blinding Lights", "The Weeknd", 201);
        println!("refused with {}", tube.stream(&gone.id, &Wish::default()).await.expect_err("a made up id"));
        let others = tube.other_uploads(&gone).await;
        tube.stream(others.first().expect("another upload"), &Wish::default()).await.expect("a link for it");
    }
}
