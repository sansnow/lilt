//! On-demand lyrics lookups. A job stays bound to the original audio path
//! across skips and view changes.
mod better;
mod matching;
mod providers;
#[cfg(test)]
mod test_providers;
use crate::{
    app::App,
    library::{Track, display_artist, display_title},
    media::Lyrics,
};
use anyhow::{Context, Result, ensure};

use serde::Deserialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

pub struct Lookup {
    pub path: PathBuf,
    result: Receiver<Result<Lyrics>>,
}

impl App {
    pub fn fetching_lyrics(&self) -> bool {
        self.lookup
            .as_ref()
            .is_some_and(|job| Some(&job.path) == self.featured())
    }

    pub fn download_lyrics(&mut self) -> Result<()> {
        self.download_lyrics_as("")
    }

    pub fn download_lyrics_as(&mut self, credit: &str) -> Result<()> {
        let path = self.featured().context("Choose a song first")?.clone();
        ensure!(self.lookup.is_none(), "Already looking for lyrics");
        let manual = !credit.trim().is_empty();
        if !manual && self.media.path.as_ref() == Some(&path) && self.media.lyrics.synced {
            self.message("Synced lyrics available · Correct with :lyrics Artist - Title");
            return Ok(());
        }
        let track = self.db.track(&path).context("Track unavailable")?;
        let mut query = Query::new(track, &path);
        if manual {
            let (artist, title) = credit
                .split_once(" - ")
                .context("Use :lyrics Artist - Title")?;
            ensure!(
                !artist.trim().is_empty() && !title.trim().is_empty(),
                "Use :lyrics Artist - Title"
            );
            query.artist = artist.trim().to_owned();
            query.title = title.trim().to_owned();
            query.album.clear();
        }
        let file = path.clone();
        let (tx, result) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(fetch(query, &file, manual));
        });
        self.lookup = Some(Lookup { path, result });
        self.message("Finding lyrics…");
        Ok(())
    }

    pub fn poll_lyrics(&mut self) {
        let Some(job) = &self.lookup else { return };
        let result = match job.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Lyrics lookup stopped")),
            Ok(result) => result,
        };
        let job = self.lookup.take().unwrap();
        match result {
            Ok(lyrics) => {
                let kind = if lyrics.synced { "Synced" } else { "Plain" };
                if self.media.path.as_ref() == Some(&job.path) {
                    self.media.lyrics = lyrics;
                    self.view.lyric_scroll = None;
                    self.caption_line = 0;
                }
                let title = self.db.track(&job.path).map_or("", display_title);
                let status = if crate::online::video_id(&job.path).is_some() {
                    if self.media.path.as_ref() != Some(&job.path) {
                        return;
                    }
                    "loaded"
                } else {
                    "saved"
                };
                self.message(format!("{kind} lyrics {status}  ·  {title}"));
            }
            Err(error) => self.message(error.to_string()),
        }
    }
}

struct Query {
    title: String,
    artist: String,
    album: String,
    seconds: u32,
}

impl Query {
    fn new(track: &Track, path: &Path) -> Self {
        let title = display_title(track).trim();
        let known = |artist: &str| {
            !matches!(
                artist.trim().to_ascii_lowercase().as_str(),
                "" | "unknown" | "unknown artist" | "various artists" | "various" | "va" | "n/a"
            )
        };
        let artist = [display_artist(track), &track.album_artist]
            .into_iter()
            .find(|artist| known(artist))
            .unwrap_or_default()
            .trim();
        // Folder names are a display fallback in the library, not album tags.
        let album = if crate::online::video_id(path).is_some()
            || track.album == "Unknown album"
            || track.album.to_ascii_lowercase().starts_with("mix - ")
            || path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|dir| dir == track.album.as_str())
        {
            String::new()
        } else {
            track.album.clone()
        };
        Self {
            title: title.to_owned(),
            artist: artist.to_owned(),
            album,
            seconds: track.seconds.round() as u32,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(rename = "trackName")]
    title: String,
    #[serde(rename = "artistName")]
    artist: String,
    #[serde(default, rename = "albumName")]
    album: String,
    duration: f64,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    has_word_sync: bool,
    lyricsfile: Option<String>,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

impl Record {
    fn text(&self) -> Option<String> {
        if self.has_word_sync
            && let Some(enhanced) = self.lyricsfile.as_deref().and_then(enhanced_lrc)
        {
            return Some(enhanced);
        }
        self.synced_lyrics
            .as_deref()
            .filter(|s| Lyrics::parse(s).synced)
            .or(self.plain_lyrics.as_deref())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    }
}

fn stamp(ms: u64) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}

// Preserve the provider's word boundaries in Enhanced LRC for offline playback.
// Fall back to the ordinary synced payload for incomplete or unfamiliar YAML.
fn enhanced_lrc(yaml: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Document {
        lines: Vec<Line>,
    }
    #[derive(Deserialize)]
    struct Line {
        text: String,
        start_ms: u64,
        end_ms: Option<u64>,
        words: Option<Vec<Word>>,
    }
    #[derive(Deserialize)]
    struct Word {
        text: String,
        start_ms: u64,
    }
    let document: Document = serde_yaml_ng::from_str(yaml).ok()?;
    let mut output = String::new();
    let mut timed = false;
    for line in document.lines {
        output.push_str(&format!("[{}]", stamp(line.start_ms)));
        if let Some(words) = line.words.filter(|w| !w.is_empty()) {
            let mut cursor = line.text.as_str();
            let mut start = line.start_ms;
            for word in words {
                let token = word.text.trim();
                if token.is_empty() {
                    continue;
                }
                let (before, after) = cursor.split_once(token)?;
                if word.start_ms < start {
                    return None;
                }
                start = word.start_ms;
                output.push_str(&format!("{before}<{}>{token}", stamp(start)));
                cursor = after;
                timed = true;
            }
            output.push_str(cursor);
            if let Some(end) = line.end_ms.filter(|&end| end > start) {
                output.push_str(&format!("<{}>", stamp(end)));
            }
        } else {
            output.push_str(&line.text);
        }
        output.push('\n');
    }
    timed.then_some(output)
}

fn has_lrc(path: &Path) -> bool {
    path.with_extension("lrc").exists() || path.with_extension("LRC").exists()
}

fn fetch(query: Query, path: &Path, manual: bool) -> Result<Lyrics> {
    if crate::online::video_id(path).is_some() {
        return Ok(Lyrics::parse(&providers::fetch(&query, false)?));
    }
    ensure!(
        !path.with_extension("lilt.lrc").exists(),
        "Existing Lilt lyrics kept"
    );
    let correction = has_lrc(path);
    ensure!(
        !correction || manual,
        "Existing LRC file kept · Try :lyrics Artist - Title"
    );
    let upgrade =
        correction || path.with_extension("txt").exists() || path.with_extension("TXT").exists();
    let text = providers::fetch(&query, upgrade)?;
    save(path, &text, correction)
}

fn save(audio: &Path, text: &str, correction: bool) -> Result<Lyrics> {
    ensure!(audio.is_file(), "Audio file moved · Lyrics not saved");
    let lyrics = Lyrics::parse(text);
    ensure!(
        lyrics.lines.iter().any(|(_, line)| !line.is_empty()),
        "No lyrics found"
    );
    // A manually corrected match may shadow a sidecar, never overwrite it.
    ensure!(
        !audio.with_extension("lilt.lrc").exists(),
        "Existing Lilt lyrics kept"
    );
    ensure!(correction || !has_lrc(audio), "Existing LRC file kept");
    let path = audio.with_extension(match (correction, lyrics.synced) {
        (true, true) => "lilt.lrc",
        (true, false) => anyhow::bail!("No synced match · Existing lyrics kept"),
        (false, true) => "lrc",
        (false, false) => "txt",
    });
    let mut file = tempfile::NamedTempFile::new_in(audio.parent().context("Missing song folder")?)
        .context("Cannot write lyrics to this folder")?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(&path)
        .map_err(|e| e.error)
        .context("Cannot save lyrics · Check for an existing file")?;
    Ok(lyrics)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matched_record_prefers_word_timing_then_synced_then_plain() {
        let query = Query {
            title: "Day-break".into(),
            artist: "Blue".into(),
            album: String::new(),
            seconds: 190,
        };
        let mut hit: Record = serde_json::from_value(serde_json::json!({
            "trackName": "Daybreak", "artistName": "BLUE & Gold", "duration": 191.5,
            "hasWordSync": true,
            "lyricsfile": "lines:
  - text: Blue sky
    start_ms: 1000
    end_ms: 2600
    words:
      - {text: Blue, start_ms: 1000}
      - {text: sky, start_ms: 1590}",
            "syncedLyrics": "[00:01]Blue sky",
            "plainLyrics": "Blue sky"
        }))
        .unwrap();
        assert!(query.matches(&hit));
        let lyrics = Lyrics::parse(&hit.text().unwrap());
        let cue = lyrics.cue(1.7).unwrap();
        assert_eq!(&cue.line[cue.word.unwrap()], "sky");
        assert!(lyrics.cue(2.61).is_none());
        hit.lyricsfile = Some("bad data".into());
        assert_eq!(hit.text(), hit.synced_lyrics);
        hit.synced_lyrics = None;
        assert_eq!(hit.text(), hit.plain_lyrics);
        hit.duration = 231.;
        assert!(!query.matches(&hit));
        hit.duration = 190.;
        hit.artist = "Different artist".into();
        assert!(!query.matches(&hit));
    }

    #[test]
    fn lyrics_reopen_offline_and_preserve_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.mp3");
        assert!(save(&path, "No audio", false).is_err());
        std::fs::write(&path, []).unwrap();
        assert!(!save(&path, "Original", false).unwrap().synced);
        assert!(save(&path, "Replacement", false).is_err());
        assert!(save(&path, "[00:01]Synced", false).unwrap().synced);
        assert!(save(&path, "[00:02]Replacement", false).is_err());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("txt")).unwrap(),
            "Original"
        );
        let (_, lyrics) = crate::media::assets(&path);
        assert_eq!(lyrics.cue(1.5).unwrap().line, "Synced");
        assert!(save(&path, "Plain", true).is_err());
        save(&path, "[00:01]Corrected", true).unwrap();
        assert!(save(&path, "[00:01]Other", true).is_err());
        assert_eq!(
            crate::media::assets(&path).1.cue(1.5).unwrap().line,
            "Corrected"
        );
        assert_eq!(
            std::fs::read_to_string(path.with_extension("lrc")).unwrap(),
            "[00:01]Synced"
        );
    }

    #[test]
    fn finishing_after_a_skip_keeps_the_new_songs_lyrics() {
        let mut app = App::new(crate::library::Library::default()).unwrap();
        app.media.path = Some("second.wav".into());
        app.media.lyrics = Lyrics::parse("Second");
        app.view.lyric_scroll = Some(0);
        let (sender, result) = mpsc::channel();
        app.lookup = Some(Lookup {
            path: "first.wav".into(),
            result,
        });
        sender.send(Ok(Lyrics::parse("First"))).unwrap();
        app.poll_lyrics();
        assert!(app.lookup.is_none());
        assert_eq!(app.media.lyrics.lines[0].1, "Second");
        assert_eq!(app.view.lyric_scroll, Some(0));
    }
}
