//! On-demand LRCLIB lookups. A job stays bound to the original audio path
//! across skips and view changes. API details at https://lrclib.net/docs
use crate::{
    app::App,
    library::{Track, display_title},
    media::Lyrics,
};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{StatusCode, blocking::Client};
use serde::Deserialize;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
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
        let path = self.featured().context("Choose a song first")?.clone();
        ensure!(self.lookup.is_none(), "Already looking for lyrics");
        if self.media.path.as_ref() == Some(&path) && self.media.lyrics.synced {
            self.message("Synced lyrics already available");
            return Ok(());
        }
        let track = self.db.tracks.get(&path).context("Track unavailable")?;
        let query = Query::new(track, &path);
        let file = path.clone();
        let (tx, result) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(fetch(query, &file));
        });
        self.lookup = Some(Lookup { path, result });
        self.message("Finding lyrics on LRCLIB…");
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
                }
                let title = self.db.tracks.get(&job.path).map_or("", display_title);
                self.message(format!("{kind} lyrics saved  ·  {title}"));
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
        let artist = track.artist.trim_end_matches(" - Topic").trim();
        // Folder names are a display fallback in the library, not album tags.
        let album = if track.album == "Unknown album"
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
            artist: if artist == "Unknown artist" {
                String::new()
            } else {
                artist.to_owned()
            },
            album,
            seconds: track.seconds.round() as u32,
        }
    }

    fn matches(&self, hit: &Record) -> bool {
        let normalized = |s: &str| {
            s.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        };
        let artist = normalized(&self.artist);
        let other = normalized(&hit.artist);
        let same_artist = artist == other
            || (!artist.is_empty()
                && !other.is_empty()
                && [", ", " & ", " feat. "].iter().any(|sep| {
                    self.artist
                        .split_once(sep)
                        .is_some_and(|(lead, _)| normalized(lead) == other)
                        || hit
                            .artist
                            .split_once(sep)
                            .is_some_and(|(lead, _)| normalized(lead) == artist)
                }));
        normalized(&hit.title) == normalized(&self.title)
            && (same_artist || (artist.is_empty() && self.seconds > 0))
            && (self.seconds == 0 || (hit.duration - f64::from(self.seconds)).abs() <= 3.)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(rename = "trackName")]
    title: String,
    #[serde(rename = "artistName")]
    artist: String,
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
    fn stamp(ms: u64) -> String {
        format!("{:02}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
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

fn request(client: &Client, route: &str, query: &[(&str, &str)]) -> Result<Option<Vec<u8>>> {
    let response = client
        .get(format!("https://lrclib.net/api/{route}"))
        .query(query)
        .send()
        .context("Cannot reach LRCLIB · Check your connection")?;
    match response.status() {
        StatusCode::NOT_FOUND => return Ok(None),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
            bail!("LRCLIB is busy · Try again later")
        }
        status if !status.is_success() => bail!("LRCLIB returned {status}"),
        _ => {}
    }
    const LIMIT: u64 = 4 * 1024 * 1024;
    let mut bytes = Vec::new();
    response
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .context("Interrupted lyrics download")?;
    ensure!(bytes.len() as u64 <= LIMIT, "Lyrics response was too large");
    Ok(Some(bytes))
}

fn fetch(query: Query, path: &Path) -> Result<Lyrics> {
    ensure!(
        !path.with_extension("lrc").exists() && !path.with_extension("LRC").exists(),
        "Existing LRC file kept"
    );
    let client = Client::builder()
        .user_agent(concat!(
            "Lilt v",
            env!("CARGO_PKG_VERSION"),
            " (Linux terminal music player)"
        ))
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(10))
        .build()?;
    let mut params = vec![("track_name", query.title.as_str())];
    let mut plain = None;
    let mut instrumental = false;
    if !query.artist.is_empty() {
        params.push(("artist_name", query.artist.as_str()));
        let mut exact = params.clone();
        if !query.album.is_empty() {
            exact.push(("album_name", &query.album));
        }
        let duration = query.seconds.to_string();
        if (1..=3600).contains(&query.seconds) {
            exact.push(("duration", &duration));
        }
        if let Some(bytes) = request(&client, "get", &exact)? {
            let hit: Record = serde_json::from_slice(&bytes).context("Invalid LRCLIB response")?;
            if query.matches(&hit) {
                instrumental = hit.instrumental;
                if let Some(text) = hit.text() {
                    if Lyrics::parse(&text).synced {
                        return save(path, &text);
                    }
                    plain = Some(text);
                }
            }
        }
    }
    let search = request(&client, "search", &params).and_then(|body| {
        body.map(|bytes| serde_json::from_slice::<Vec<Record>>(&bytes))
            .transpose()
            .context("Invalid LRCLIB search response")
    });
    let hits = match search {
        Ok(hits) => hits,
        Err(_) if plain.is_some() => None,
        Err(err) => return Err(err),
    };
    if let Some(hits) = hits {
        let mut hits: Vec<_> = hits.into_iter().filter(|r| query.matches(r)).collect();
        hits.sort_by_key(|r| {
            (
                !r.has_word_sync,
                (r.duration - f64::from(query.seconds)).abs() as u32,
            )
        });
        for hit in hits {
            instrumental |= hit.instrumental;
            if let Some(text) = hit.text() {
                if Lyrics::parse(&text).synced {
                    return save(path, &text);
                }
                plain.get_or_insert(text);
            }
        }
    }
    if let Some(text) = plain {
        return save(path, &text);
    }
    if instrumental {
        bail!("LRCLIB marks this track as instrumental");
    }
    bail!("No matching lyrics on LRCLIB · Check title and artist")
}

fn save(audio: &Path, text: &str) -> Result<Lyrics> {
    ensure!(audio.is_file(), "Audio file moved · Lyrics not saved");
    let lyrics = Lyrics::parse(text);
    ensure!(!lyrics.lines.is_empty(), "No lyrics found");
    let path = audio.with_extension(if lyrics.synced { "lrc" } else { "txt" });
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
        assert!(save(&path, "No audio").is_err());
        std::fs::write(&path, []).unwrap();
        assert!(!save(&path, "Original").unwrap().synced);
        assert!(save(&path, "Replacement").is_err());
        assert!(save(&path, "[00:01]Synced").unwrap().synced);
        assert!(save(&path, "[00:02]Replacement").is_err());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("txt")).unwrap(),
            "Original"
        );
        let (_, lyrics) = crate::media::assets(&path);
        assert_eq!(lyrics.cue(1.5).unwrap().line, "Synced");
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
