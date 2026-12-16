//! A search may be broad, but a saved result must identify this recording.
use super::{Query, Record};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

fn key(text: &str) -> String {
    // Ignore Latin accents and punctuation without dropping the vowel marks
    // of Gurmukhi, Devanagari, etc. Case-fold before comparing credits.
    let mut latin = false;
    text.nfkd()
        .flat_map(char::to_lowercase)
        .filter(|&ch| {
            if is_combining_mark(ch) {
                return !latin;
            }
            latin = ch.is_ascii_alphabetic();
            ch.is_alphanumeric()
        })
        .collect()
}

const FEAT: [&str; 5] = ["feat. ", "feat ", "ft. ", "ft ", "featuring "];

fn removable(tag: &str) -> bool {
    let tag = tag.trim().to_ascii_lowercase();
    FEAT.iter().any(|p| tag.starts_with(p))
        || matches!(
            tag.as_str(),
            "official audio"
                | "official video"
                | "official music video"
                | "official lyric video"
                | "audio"
                | "lyrics"
                | "lyric video"
                | "visualizer"
        )
        || (tag.contains("remaster")
            && tag.split_whitespace().all(|w| {
                matches!(w, "remaster" | "remastered" | "digitally" | "version")
                    || w.parse::<u16>().is_ok()
            }))
}

// Strip only tags that don't change the recording. Keep qualifiers like
// "(Live)", "(Radio Edit)", "(Sped Up)", or named remixes intact.
pub(super) fn title(mut value: &str) -> &str {
    value = value.trim();
    loop {
        let suffix = value
            .strip_suffix([')', ']'])
            .and_then(|s| s.rsplit_once(['(', '[']))
            .or_else(|| value.rsplit_once(" - "))
            .or_else(|| value.rsplit_once(" | "));
        let Some((song, tag)) = suffix else {
            break;
        };
        if song.trim().is_empty() || !removable(tag) {
            break;
        }
        value = song.trim_end();
    }
    let lower = value.to_ascii_lowercase();
    if let Some(i) = FEAT
        .iter()
        .filter_map(|p| lower.rfind(&format!(" {p}")))
        .max()
        && !lower[i..].contains(['(', '[', ')', ']'])
        && !lower[i..].contains(" - ")
        && i > 0
    {
        return value[..i].trim_end();
    }
    value
}

pub(super) fn lead(artist: &str) -> &str {
    let lower = artist.to_ascii_lowercase();
    let cut = [
        ", ",
        " & ",
        "; ",
        " x ",
        " / ",
        " feat. ",
        " ft. ",
        " featuring ",
        " ft ",
        " feat ",
        " (feat. ",
        " (ft. ",
    ]
    .into_iter()
    .filter_map(|s| lower.find(s))
    .min();
    cut.filter(|i| *i > 0)
        .map_or(artist, |i| artist[..i].trim_end())
}

impl Query {
    pub(super) fn same_title(&self, track: &str) -> bool {
        let target = key(title(&self.title));
        !target.is_empty() && target == key(title(track))
    }

    pub(super) fn same_artist(&self, name: &str) -> bool {
        let artist = key(&self.artist);
        let other = key(name);
        !artist.is_empty()
            && !other.is_empty()
            && (artist == other || artist == key(lead(name)) || key(lead(&self.artist)) == other)
    }

    pub(super) fn matches(&self, hit: &Record) -> bool {
        if !self.same_title(&hit.title) {
            return false;
        }
        let diff = self.difference(hit);
        if self.artist.is_empty() {
            return self.seconds > 0 && diff <= 2.;
        }
        // An upload can have a short intro. It can still supply plain words,
        // but we never claim its timestamps line up with a different cut.
        self.same_artist(&hit.artist) && diff <= (f64::from(self.seconds) * 0.08).clamp(3., 16.)
    }

    pub(super) fn difference(&self, hit: &Record) -> f64 {
        if self.seconds == 0 {
            0.
        } else {
            (hit.duration - f64::from(self.seconds)).abs()
        }
    }

    pub(super) fn rank(&self, hit: &Record) -> (bool, bool, bool, bool, u32) {
        (
            key(&hit.artist) != key(&self.artist),
            key(&hit.title) != key(&self.title),
            !self.album.is_empty() && key(&hit.album) != key(&self.album),
            !hit.has_word_sync,
            (self.difference(hit) * 100.) as u32,
        )
    }

    pub(super) fn ambiguous(&self, hits: &[Record]) -> bool {
        if !self.artist.is_empty() {
            return false;
        }
        let Some(first) = hits.first() else {
            return false;
        };
        let artist = key(&first.artist);
        artist.is_empty() || hits.iter().any(|hit| key(&hit.artist) != artist)
    }
}
