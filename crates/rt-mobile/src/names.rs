//! What names tell about files, and how far films were played.
use rt_core::store::Store;
use std::collections::BTreeMap;

pub(crate) type Settings = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Kind {
    Folder,
    Video,
    Audio,
    Picture,
    Subtitles,
    Other,
}

impl Kind {
    pub(crate) fn of(name: &str, is_folder: bool) -> Self {
        if is_folder {
            return Self::Folder;
        }
        let end = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        match end.as_deref().unwrap_or_default() {
            "mp4" | "mkv" | "avi" | "mov" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" | "m2ts"
            | "mts" | "wmv" | "flv" | "3gp" | "ogv" | "vob" => Self::Video,
            "mp3" | "flac" | "m4a" | "ogg" | "opus" | "wav" | "aac" | "wma" | "aiff" | "alac"
            | "ape" | "mka" | "m4b" | "oga" => Self::Audio,
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "heic" | "heif" | "avif" => {
                Self::Picture
            }
            "srt" | "vtt" | "ass" | "ssa" => Self::Subtitles,
            _ => Self::Other,
        }
    }
}

/// `Episode 2` comes before `Episode 10`.
pub(crate) fn order(name: &str) -> Vec<(u64, String)> {
    let mut parts = vec![];
    let (mut number, mut text) = (String::new(), String::new());
    for c in name.to_lowercase().chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        if !number.is_empty() {
            parts.push((0, std::mem::take(&mut text)));
            parts.push((number.parse().unwrap_or(u64::MAX), String::new()));
            number.clear();
        }
        text.push(c);
    }
    parts.push((0, text));
    if !number.is_empty() {
        parts.push((number.parse().unwrap_or(u64::MAX), String::new()));
    }
    parts
}

/// Whether `film.en.srt` goes with `film.mkv`.
pub(crate) fn belongs(subtitles: &str, film: &str) -> bool {
    let stem = film.rsplit_once('.').map_or(film, |(s, _)| s);
    let rest = subtitles.strip_prefix(stem);
    rest.is_some_and(|r| r.starts_with('.'))
}

fn key(place: &str) -> String {
    format!("seen:{place}")
}

/// Forgets films that were hardly begun or are over, so they start from the beginning.
pub(crate) fn remember(store: &Store, place: &str, seen: i64, length: i64) {
    // Songs start from the beginning. Audiobooks don't.
    let song = Kind::of(place, false) == Kind::Audio && length < 20 * 60_000;
    let worth = seen >= 10_000 && (length <= 0 || seen < length / 100 * 95) && !song;
    let text = format!("{seen}/{length}");
    // Losing the position is not worth a message in the middle of a film.
    let _ = store.set_setting(&key(place), worth.then_some(text.as_str()));
}

pub(crate) fn position(store: &Store, place: &str) -> (i64, i64) {
    let saved = store.setting(&key(place)).ok().flatten();
    let read = |t: String| {
        let (seen, length) = t.split_once('/')?;
        Some((seen.parse().ok()?, length.parse().ok()?))
    };
    saved.and_then(read).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_count_as_numbers() {
        let mut all = [
            "E10.mkv", "e2.mkv", "E1.mkv", "2 a", "10 a", "a", "E2 b.mkv",
        ];
        all.sort_by_cached_key(|n| order(n));
        assert_eq!(
            all,
            [
                "2 a", "10 a", "a", "E1.mkv", "E2 b.mkv", "e2.mkv", "E10.mkv"
            ]
        );
    }

    #[test]
    fn subtitles_go_with_their_film() {
        assert!(belongs("Film.srt", "Film.mkv") && belongs("Film.en.srt", "Film.mkv"));
        assert!(!belongs("Film 2.srt", "Film.mkv") && !belongs("Other.srt", "Film.mkv"));
    }
}
