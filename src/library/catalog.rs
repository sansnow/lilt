//! Keep inferred credits separate from the original file and library metadata.
use super::{Library, Sort, Track};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

fn strip_suffix<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let (head, tail) = s.split_at_checked(s.len().checked_sub(suffix.len())?)?;
    (!head.trim().is_empty() && tail.eq_ignore_ascii_case(suffix)).then(|| head.trim_end())
}

fn channel(name: &str) -> &str {
    let name = name.trim();
    strip_suffix(name, " - Topic")
        .or_else(|| strip_suffix(name, "VEVO"))
        .unwrap_or(name)
}

fn promotional(s: &str) -> bool {
    [
        "official video",
        "official music video",
        "official audio",
        "official lyric video",
        "official lyrics video",
        "official visualizer",
        "visualizer",
        "lyric video",
        "lyric",
        "lyrics",
        "audio",
        "official",
    ]
    .iter()
    .any(|suffix| suffix.eq_ignore_ascii_case(s.trim()))
}

// Only discard upload decorations, preserving qualifiers such as live/remix.
fn clean_title(mut text: &str) -> &str {
    loop {
        let mut trimmed = text;
        if let Some(unwrapped) = text.strip_suffix(')').or_else(|| text.strip_suffix(']'))
            && let Some((prefix, tag)) = unwrapped.rsplit_once(['(', '['])
            && promotional(tag)
            && !prefix.trim().is_empty()
        {
            trimmed = prefix.trim_end();
        } else if let Some(prefix) = [
            " - lyrics",
            " | lyrics",
            " official video",
            " official music video",
        ]
        .iter()
        .find_map(|suffix| strip_suffix(text, suffix))
        {
            trimmed = prefix;
        }
        if trimmed == text {
            return text;
        }
        text = trimmed;
    }
}

// Some labels put the title before a video tag and the artist *after* a
// vertical bar. Require both the upload marker and an actual label credit.
fn label_credit<'a>(artist: &str, raw: &'a str) -> Option<(&'a str, &'a str)> {
    if strip_suffix(artist, " records").is_none() && strip_suffix(artist, " music").is_none() {
        return None;
    }
    let mut parts = raw.split(" | ").map(str::trim);
    let (song, credit) = (parts.next()?, parts.next()?);
    let (prefix, tag) = song.strip_suffix([')', ']'])?.rsplit_once(['(', '['])?;
    let quality = tag.split_whitespace().next()?.to_ascii_lowercase();
    let video = matches!(quality.as_str(), "4k" | "8k" | "hd")
        && tag.to_ascii_lowercase().ends_with(" video");
    (!prefix.trim().is_empty() && !credit.is_empty() && (promotional(tag) || video))
        .then_some((credit, prefix.trim()))
}

fn split_credit(text: &str) -> Option<(&str, &str)> {
    let (artist, title) = [" - ", " – ", " — "]
        .iter()
        .find_map(|sep| text.split_once(sep))?;
    let (artist, title) = (artist.trim(), title.trim());
    if artist.is_empty()
        || title.is_empty()
        || artist.parse::<u32>().is_ok()
        || artist.chars().count() > 100
    {
        return None;
    }
    Some((artist, title))
}

fn fields(t: &Track) -> (&str, &str) {
    let artist = channel(&t.artist);
    let raw = t.title.trim();
    if let Some(pair) = label_credit(artist, raw) {
        return pair;
    }
    let mut title = clean_title(raw);
    // e.g. "Artist - Song (Lyrics) ft. Guest". Drop the upload tag
    // even when it precedes a trailing guest credit.
    if title.contains([')', ']']) {
        let main = lead(title);
        let cleaned = clean_title(main);
        if cleaned != main {
            title = cleaned;
        }
    }
    if let Some(song) = title
        .strip_prefix(artist)
        .and_then(|rest| rest.strip_prefix(" \""))
        .and_then(|rest| rest.strip_suffix('"'))
        && !song.is_empty()
        && !artist.is_empty()
    {
        return (artist, song);
    }
    if !artist.is_empty()
        && let Some(song) = title
            .strip_suffix(artist)
            .and_then(|s| s.trim_end().strip_suffix('-'))
        && !song.trim().is_empty()
    {
        return (artist, song.trim());
    }
    if let Some((credit, song)) = split_credit(title) {
        // Preserve a trustworthy tag on ordinary "Song - Live" titles.
        let credited = artist.eq_ignore_ascii_case(credit)
            || artist
                .split_once(", ")
                .is_some_and(|(lead, _)| lead.eq_ignore_ascii_case(credit));
        if credited {
            return (artist, song);
        }
        if multi(credit).is_some_and(|main| main.eq_ignore_ascii_case(artist)) {
            return (credit, song);
        }
        if song.eq_ignore_ascii_case(artist) {
            return (artist, credit);
        }
        let uploader = artist.is_empty()
            || artist.eq_ignore_ascii_case("Unknown artist")
            || strip_suffix(artist, " lyrics").is_some()
            || strip_suffix(artist, " records").is_some()
            || strip_suffix(artist, " official").is_some()
            || artist
                .get(..9)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("official "));
        if (uploader || raw != title) && !credit.contains(['(', '[', '|']) {
            return (credit, song);
        }
    }
    (artist, title)
}

pub fn display_title(t: &Track) -> &str {
    fields(t).1
}
pub fn display_artist(t: &Track) -> &str {
    fields(t).0
}

fn tidy(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .nfkc()
        .collect()
}

// A collaborator list can use the same punctuation as an artist's name.
// Split ambiguous separators only when the leading artist is independently
// credited or has multiple distinct collaborators in this library.
fn lead(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    let cut = [
        " feat. ",
        " ft. ",
        " featuring ",
        " feat ",
        " ft ",
        " (feat. ",
        " (ft. ",
        "; ",
    ]
    .iter()
    .filter_map(|sep| lower.find(sep))
    .min();
    cut.and_then(|i| name.get(..i))
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
        .trim()
}

fn multi(name: &str) -> Option<&str> {
    let cut = [", ", " & ", " x "]
        .into_iter()
        .filter_map(|sep| name.find(sep))
        .min()?;
    name.get(..cut).map(str::trim).filter(|s| !s.is_empty())
}

fn unknown(s: &str) -> bool {
    matches!(
        s,
        "" | "unknown"
            | "unknown artist"
            | "various artists"
            | "various"
            | "va"
            | "n/a"
            | "no artist"
    )
}

fn album_name(path: &Path, t: &Track) -> Option<String> {
    let name = tidy(&t.album);
    let key = name.to_lowercase();
    if matches!(
        key.as_str(),
        "" | "unknown" | "unknown album" | "n/a" | "no album"
    ) || key.starts_with("mix - ")
        || key.ends_with(" playlist")
        || (matches!(key.as_str(), "music" | "downloads" | "lilt" | "audio")
            && path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(&name)))
    {
        return None;
    }
    Some(name)
}

#[derive(Default)]
pub(super) struct Catalog {
    entries: BTreeMap<PathBuf, Credit>,
}

pub(crate) struct Credit {
    pub artist: String,
    pub album: Option<String>,
    pub known_artist: bool,
    sort_artist: String,
    sort_album: String,
    pub sort_title: String,
    search: OnceLock<String>,
}

impl Credit {
    pub fn album_title(&self) -> Option<&str> {
        self.album
            .as_deref()?
            .rsplit_once("  ·  ")
            .map(|(title, _)| title)
    }

    pub fn album_line(&self, year: u16) -> String {
        match (self.album_title(), year) {
            (Some(title), 0) => title.into(),
            (Some(title), _) => format!("{title}  ·  {year}"),
            (None, 0) => String::new(),
            (None, _) => year.to_string(),
        }
    }

    pub fn sort_key(&self, t: &Track, order: Sort) -> (u64, &str, &str, u32, u32, &str) {
        let (title, artist, album) = (
            self.sort_title.as_str(),
            self.sort_artist.as_str(),
            self.sort_album.as_str(),
        );
        let (a, b) = match order {
            Sort::Title | Sort::Duration => (title, artist),
            Sort::Artist => (artist, album),
            Sort::Album => (album, ""),
        };
        let time = if order == Sort::Duration {
            (t.seconds * 1000.) as u64
        } else {
            0
        };
        (time, a, b, t.disc, t.number, title)
    }

    pub fn search_text(&self, path: &Path, track: &Track) -> &str {
        self.search.get_or_init(|| {
            format!(
                "{} {} {} {} {} {} {}",
                self.artist,
                self.album.as_deref().unwrap_or(""),
                track.title,
                track.artist,
                track.album,
                track.genre,
                path.file_name().unwrap_or_default().to_string_lossy()
            )
            .nfkc()
            .collect::<String>()
            .to_lowercase()
        })
    }
}

// Prefer names with natural capitalization to uploader variants in all caps.
// Break ties by library path order so rescans do not reshuffle the shelf.
fn spelling(names: &mut HashMap<String, String>, name: String) -> String {
    let key = name.to_lowercase();
    let old = names.entry(key.clone()).or_default();
    let natural = |text: &str| {
        (
            text.chars().any(char::is_lowercase),
            text.chars().any(char::is_uppercase),
        )
    };
    if old.is_empty() || natural(&name) > natural(old) {
        *old = name;
    }
    key
}

impl Catalog {
    fn build(tracks: &BTreeMap<PathBuf, Track>) -> Self {
        let mut artists = HashMap::new();
        let mut leads: HashMap<String, usize> = HashMap::new();
        let mut albums = HashMap::new();
        let mut credits = Vec::with_capacity(tracks.len());
        for t in tracks.values() {
            let name = tidy(lead(display_artist(t)));
            let name = if name.is_empty() {
                "Unknown artist".to_string()
            } else {
                name
            };
            let key = spelling(&mut artists, name);
            credits.push(key);
        }
        for key in artists.keys() {
            if let Some(main) = multi(key) {
                *leads.entry(main.to_owned()).or_default() += 1;
            }
        }
        for name in &mut credits {
            if let Some(main) = multi(&artists[name]).map(str::to_owned) {
                let key = main.to_lowercase();
                if artists.contains_key(&key) || leads.get(&key).copied().unwrap_or(0) >= 2 {
                    *name = spelling(&mut artists, main);
                }
            }
        }
        let mut entries = BTreeMap::new();
        for ((path, t), name) in tracks.iter().zip(credits) {
            let artist = artists[&name].clone();
            let album = album_name(path, t).and_then(|album| {
                let raw = channel(&t.album_artist);
                let album_artist = if raw.is_empty() || raw.eq_ignore_ascii_case(channel(&t.artist))
                {
                    artist.clone()
                } else {
                    tidy(raw)
                };
                let key = album_artist.to_lowercase();
                if unknown(&key) && !matches!(key.as_str(), "various artists" | "va" | "various") {
                    return None;
                }
                Some(spelling(&mut albums, format!("{album}  ·  {album_artist}")))
            });
            entries.insert(
                path.clone(),
                Credit {
                    artist,
                    album: None,
                    known_artist: !unknown(&name),
                    sort_artist: name,
                    sort_album: album.unwrap_or_default(),
                    sort_title: display_title(t).to_lowercase(),
                    search: OnceLock::new(),
                },
            );
        }
        for entry in entries.values_mut() {
            entry.album = albums.get(&entry.sort_album).cloned();
        }
        Self { entries }
    }
}

impl Library {
    fn catalog(&self) -> &Catalog {
        self.catalog.get_or_init(|| Catalog::build(&self.tracks))
    }

    pub(crate) fn credit(&self, path: &Path) -> &Credit {
        if crate::online::video_id(path).is_some() {
            return &self
                .stream_catalog
                .get_or_init(|| Catalog::build(&self.streams))
                .entries[path];
        }
        &self.catalog().entries[path]
    }

    pub(crate) fn indexed_tracks(&self) -> impl Iterator<Item = (&PathBuf, &Track, &Credit)> {
        // Both BTreeMaps are keyed by exactly the same paths until the
        // next insertion/removal invalidates the derived catalog.
        let entries = &self.catalog().entries;
        debug_assert_eq!(self.tracks.len(), entries.len());
        self.tracks
            .iter()
            .zip(entries.values())
            .map(|((path, track), credit)| (path, track, credit))
    }
}
