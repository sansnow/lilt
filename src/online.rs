mod process;
mod stream;
pub use stream::{Resolver, video_id};
mod transfers;

pub use transfers::{Job, State, Transfers, enqueue, enqueue_playlist};

use crate::library::clean;
use anyhow::{Result, bail};
use process::{Process, command};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration: u32,
    pub playlist: bool,
    // A playlist thumbnail usually refers to one of its member videos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_video: Option<String>,
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

impl Entry {
    fn parse(v: &Value) -> Option<Self> {
        let id = v["id"].as_str()?;
        let playlist = v["ie_key"] == "YoutubeTab" && v["url"].as_str()?.contains("/playlist?");
        if !valid_id(id) || (!playlist && id.len() != 11) {
            return None;
        }
        let title = clean(v["title"].as_str()?);
        if title.is_empty() {
            return None;
        }
        let artist = ["artist", "channel", "uploader"]
            .into_iter()
            .find_map(|k| v[k].as_str())
            .unwrap_or("YouTube");
        let cover_video = if playlist {
            v["thumbnails"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|image| image["url"].as_str())
                .chain(v["thumbnail"].as_str())
                .find_map(cover_id)
        } else {
            None
        };
        Some(Self {
            cover_video,
            id: id.into(),
            title,
            artist: clean(artist),
            duration: v["duration"].as_f64().unwrap_or(0.) as u32,
            playlist,
        })
    }

    pub fn thumbnail_id(&self) -> Option<&str> {
        if self.playlist {
            self.cover_video.as_deref()
        } else {
            Some(&self.id)
        }
    }

    pub(crate) fn url(&self) -> Result<String> {
        if !valid_id(&self.id) {
            bail!("Invalid YouTube ID");
        }
        if self.playlist {
            Ok(format!("https://www.youtube.com/playlist?list={}", self.id))
        } else {
            Ok(format!("https://www.youtube.com/watch?v={}", self.id))
        }
    }
}

// Extract an identifier, never pass through a remote URL to the image client.
fn cover_id(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    if !matches!(
        url.host_str()?,
        "i.ytimg.com" | "i1.ytimg.com" | "img.youtube.com"
    ) {
        return None;
    }
    let mut parts = url.path_segments()?;
    if !matches!(parts.next()?, "vi" | "vi_webp") {
        return None;
    }
    let id = parts.next()?;
    (id.len() == 11 && valid_id(id)).then(|| id.into())
}

pub fn thumbnail(id: &str) -> Option<image::DynamicImage> {
    use reqwest::{blocking::Client, redirect::Policy};
    use std::{io::Read, sync::OnceLock, time::Duration};
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    if id.len() != 11 || !valid_id(id) {
        return None;
    }
    let client = CLIENT
        .get_or_init(|| {
            Client::builder()
                .https_only(true)
                .redirect(Policy::none())
                .timeout(Duration::from_secs(6))
                .build()
                .ok()
        })
        .as_ref()?;
    let response = client
        .get(format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    let mut bytes = Vec::new();
    response.take(512 * 1024 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 512 * 1024 {
        return None;
    }
    crate::media::decode(&bytes)
}

// Only send canonical YouTube URLs or ytsearch terms to the extractor.
fn from_link(s: &str) -> Result<Option<Entry>> {
    let Ok(url) = Url::parse(s) else {
        return Ok(None);
    };
    if !matches!(url.scheme(), "https" | "http") {
        return Ok(None);
    }
    let host = url.host_str().unwrap_or_default();
    if !matches!(
        host,
        "www.youtube.com" | "youtube.com" | "music.youtube.com" | "m.youtube.com" | "youtu.be"
    ) {
        bail!("Use a YouTube link or a song name");
    }
    let param = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    let list = param("list");
    let playlist = list.is_some();
    let id = list
        .or_else(|| param("v"))
        .unwrap_or_else(|| url.path().rsplit('/').next().unwrap_or_default().into());
    if !valid_id(&id) || (!playlist && id.len() != 11) {
        bail!("Invalid YouTube link")
    }
    Ok(Some(Entry {
        cover_video: None,
        title: id.clone(),
        id,
        playlist,
        artist: "YouTube".into(),
        duration: 0,
    }))
}

#[derive(Default)]
pub struct Results {
    pub entries: Vec<Entry>,
    pub cursor: usize,
    pub error: Option<String>,
    pub name: Option<String>,
    process: Option<Process>,
}

impl Results {
    fn start(target: &str, limit: Option<usize>) -> Self {
        let mut cmd = command();
        cmd.args(["--flat-playlist", "--dump-json", "--skip-download"]);
        if let Some(n) = limit {
            cmd.arg("--playlist-end").arg(n.to_string());
        }
        let mut feed = Self::default();
        match Process::spawn(cmd.arg("--").arg(target)) {
            Ok(process) => feed.process = Some(process),
            Err(e) => feed.error = Some(e.to_string()),
        }
        feed
    }
    pub fn playlist(entry: &Entry) -> Result<Self> {
        // Auto-generated radio mixes have no last page.
        Ok(Self::start(
            &entry.url()?,
            entry.id.starts_with("RD").then_some(100),
        ))
    }
    pub fn loading(&self) -> bool {
        self.process.is_some()
    }
    pub fn selected(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }
    pub(crate) fn radio(id: &str) -> Self {
        debug_assert!(valid_id(id) && id.len() == 11);
        Self::start(
            &format!("https://www.youtube.com/watch?v={id}&list=RD{id}"),
            Some(36),
        )
    }

    pub(crate) fn poll(&mut self) {
        let Some(proc) = self.process.as_mut() else {
            return;
        };
        let result = proc.poll(50, |line| {
            if let Ok(v) = serde_json::from_str::<Value>(line)
                && let Some(entry) = Entry::parse(&v)
            {
                if self.name.is_none() {
                    self.name = v["playlist_title"].as_str().map(clean);
                }
                self.entries.push(entry);
            }
        });
        if let Some(result) = result {
            self.error = result.err();
            self.process = None;
        }
    }
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub songs: Results,
    pub lists: Results,
    pub in_lists: bool,
    pub opened: Option<(Entry, Results)>,
}

impl Search {
    pub fn start(&mut self, s: &str) -> Result<()> {
        let link = from_link(s)?;
        *self = Self {
            query: s.into(),
            ..Default::default()
        };
        match link {
            Some(entry) if entry.playlist => {
                self.opened = Some((entry.clone(), Results::playlist(&entry)?));
                self.lists.entries.push(entry);
                self.in_lists = true;
            }
            Some(entry) => self.songs = Results::start(&entry.url()?, Some(1)),
            None => {
                let mut url = Url::parse("https://www.youtube.com/results")?;
                url.query_pairs_mut()
                    .append_pair("search_query", s)
                    .append_pair("sp", "EgIQAw==");
                self.songs = Results::start(&format!("ytsearch24:{s}"), Some(24));
                self.lists = Results::start(url.as_str(), Some(16));
            }
        }
        Ok(())
    }
    pub fn open(&mut self, entry: Entry) -> Result<()> {
        let entries = Results::playlist(&entry)?;
        self.opened = Some((entry, entries));
        Ok(())
    }
    pub fn current(&mut self) -> &mut Results {
        if let Some((_, items)) = &mut self.opened {
            items
        } else if self.in_lists {
            &mut self.lists
        } else {
            &mut self.songs
        }
    }
    pub fn poll(&mut self) {
        self.songs.poll();
        self.lists.poll();
        if let Some((list, items)) = &mut self.opened {
            items.poll();
            if list.cover_video.is_none() {
                list.cover_video = items.entries.first().map(|e| e.id.clone());
            }
            if let Some(title) = items.name.as_ref() {
                list.title.clone_from(title);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_playlist_cover_without_following_arbitrary_urls() {
        let playlist = Entry::parse(&serde_json::json!({
            "id": "PL_test", "title":"P", "ie_key": "YoutubeTab",
            "url":"https://www.youtube.com/playlist?list=PL_test",
            "thumbnails":[{"url":"https://example.com/vi/wrong123456/hi.jpg"},
                          {"url":"https://i.ytimg.com/vi/abcd1234567/hq720.jpg?query=x"}]
        }))
        .unwrap();
        assert_eq!(playlist.thumbnail_id(), Some("abcd1234567"));
        assert!(cover_id("https://i.ytimg.com.example.org/vi/abcd1234567/o.jpg").is_none());
        assert!(thumbnail("../../../").is_none());
    }

    #[test]
    fn links_are_checked_and_canonicalized() {
        assert!(from_link("a song title").unwrap().is_none());
        let song = from_link("https://youtu.be/a-9efghijk_?t=30")
            .unwrap()
            .unwrap();
        assert_eq!(
            song.url().unwrap(),
            "https://www.youtube.com/watch?v=a-9efghijk_"
        );
        let list = from_link("https://music.youtube.com/playlist?list=PL_example&index=2")
            .unwrap()
            .unwrap();
        assert!(list.playlist);
        assert_eq!(
            list.url().unwrap(),
            "https://www.youtube.com/playlist?list=PL_example"
        );
        for url in [
            "https://youtube.com.example.com/watch?v=a-9efghijk_",
            "https://youtube.com/playlist?list=..%2Fhidden",
            "https://youtu.be/bad",
        ] {
            assert!(from_link(url).is_err());
        }
    }

    #[test]
    fn flat_results_distinguish_tracks_and_playlists() {
        let song = Entry::parse(&serde_json::json!({
            "id":"a-9efghijk_", "title":"  Song\nTitle ", "uploader":"Channel", "duration":146.8
        }))
        .unwrap();
        assert_eq!(song.title, "Song Title");
        assert!(!song.playlist);
        assert_eq!(song.duration, 146);
        let list = Entry::parse(&serde_json::json!({
            "id":"PL_example", "ie_key":"YoutubeTab", "url":"https://www.youtube.com/playlist?list=PL_example", "title":"Test"
        })).unwrap();
        assert!(list.playlist);
        assert!(
            Entry::parse(&serde_json::json!({"id":"../../badid", "title":"Invalid"})).is_none()
        );
    }
}
