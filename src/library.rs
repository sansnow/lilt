mod catalog;
pub use catalog::{display_artist, display_title};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        mpsc::{self, Receiver},
    },
    thread,
};

use anyhow::{Context, Result, bail};
use directories::{BaseDirs, UserDirs};
use lofty::{config::ParseOptions, prelude::*, probe::Probe};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: u16,
    pub disc: u32,
    pub number: u32,
    pub seconds: f64,
    pub kbps: u32,
    pub hz: u32,
    pub bits: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<crate::mix::Sound>,
    stamp: (u64, u64),
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Default, Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Artist,
    Title,
    Album,
    Duration,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Visualizer {
    #[default]
    Wave,
    Sphere,
    Cube,
    Spectrum,
}

impl Visualizer {
    pub fn next(self) -> Self {
        match self {
            Self::Wave => Self::Sphere,
            Self::Sphere => Self::Cube,
            Self::Cube => Self::Spectrum,
            Self::Spectrum => Self::Wave,
        }
    }
}

fn load_visualizer<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Visualizer, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Mode(Visualizer),
        Bars(bool),
    }
    Ok(match Saved::deserialize(d)? {
        Saved::Mode(mode) => mode,
        Saved::Bars(true) => Visualizer::Spectrum,
        Saved::Bars(false) => Visualizer::Wave,
    })
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RecentSearch {
    pub query: String,
    pub youtube: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub roots: BTreeSet<PathBuf>,
    pub tracks: BTreeMap<PathBuf, Track>,
    // Public watch links never appear in the local index or Installed.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub streams: BTreeMap<PathBuf, Track>,
    #[serde(skip)]
    stream_catalog: OnceLock<catalog::Catalog>,
    pub liked: BTreeSet<PathBuf>,
    pub playlists: BTreeMap<String, Vec<PathBuf>>,
    pub queue: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub searches: Vec<RecentSearch>,
    pub current: Option<usize>,
    pub position: f64,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub theme: usize,
    pub theme_name: Option<String>,
    pub thumbnails: bool,
    pub grid: bool,
    pub jobs: Vec<crate::online::Job>,
    pub sort: Sort,
    pub spectrum: bool,
    #[serde(alias = "spectrum_bars", deserialize_with = "load_visualizer")]
    pub visualizer: Visualizer,
    // Older libraries may already have a public application ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discord_id: Option<String>,
    pub discord_enabled: bool,
    pub show_art: bool,
    excluded: HashSet<PathBuf>,
    // Derived grouping only. Never persist inferred tags or generated playlists.
    #[serde(skip)]
    catalog: OnceLock<catalog::Catalog>,
    #[serde(skip)]
    pub(crate) artist_mixes: OnceLock<BTreeMap<String, Vec<PathBuf>>>,
    #[serde(skip)]
    pub(crate) album_mixes: OnceLock<BTreeMap<String, Vec<PathBuf>>>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            roots: Default::default(),
            tracks: Default::default(),
            streams: Default::default(),
            stream_catalog: Default::default(),
            liked: Default::default(),
            playlists: Default::default(),
            queue: vec![],
            recent: vec![],
            searches: vec![],
            current: None,
            position: 0.,
            volume: 70,
            shuffle: false,
            repeat: Repeat::Off,
            theme: 0,
            theme_name: None,
            thumbnails: false,
            grid: true,
            jobs: Vec::new(),
            sort: Sort::Artist,
            spectrum: true,
            visualizer: Visualizer::default(),
            discord_id: None,
            discord_enabled: false,
            show_art: true,
            excluded: Default::default(),
            catalog: Default::default(),
            artist_mixes: Default::default(),
            album_mixes: Default::default(),
        }
    }
}

pub fn music_dir() -> Option<PathBuf> {
    let dirs = UserDirs::new()?;
    let dir = dirs
        .audio_dir()
        .filter(|p| *p != dirs.home_dir())
        .map(Path::to_owned)
        .unwrap_or_else(|| dirs.home_dir().join("Music"));
    dir.is_dir().then_some(dir)
}

pub fn expand(s: &str) -> PathBuf {
    let s = s.trim().trim_matches(['"', '\'']);
    if (s == "~"
        || s.strip_prefix('~')
            .is_some_and(|tail| tail.starts_with(std::path::is_separator)))
        && let Some(dirs) = BaseDirs::new()
    {
        return dirs
            .home_dir()
            .join(s[1..].trim_start_matches(std::path::is_separator));
    }
    PathBuf::from(s)
}

pub fn db_path() -> Result<PathBuf> {
    let base = BaseDirs::new().context("Cannot find your home directory")?;
    Ok(base.data_local_dir().join("lilt/library.json"))
}

impl Library {
    pub fn load(path: &Path) -> Result<Self> {
        let mut db: Self = match fs::read(path) {
            Ok(data) => serde_json::from_slice(&data).with_context(|| {
                format!(
                    "Cannot read {}. Your existing library is untouched",
                    path.display()
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut db = Self::default();
                if let Some(dir) = music_dir() {
                    db.roots.insert(dir);
                }
                db
            }
            Err(e) => return Err(e.into()),
        };
        db.volume = db.volume.min(100);
        db.streams
            .retain(|path, _| crate::online::video_id(path).is_some());
        db.recent
            .retain(|path| db.tracks.contains_key(path) || db.streams.contains_key(path));
        if db
            .queue
            .iter()
            .chain(&db.liked)
            .chain(db.playlists.values().flatten())
            .any(|p| db.track(p).is_none())
        {
            bail!(
                "Missing track data in {}. The library was left untouched",
                path.display()
            );
        }
        db.current = db.current.filter(|&i| i < db.queue.len());
        if db.current.is_none() || db.position < 0. {
            db.position = 0.;
        }
        Ok(db)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context("Invalid database path")?;
        fs::create_dir_all(parent)?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut writer = BufWriter::new(File::create(&tmp)?);
        serde_json::to_writer(&mut writer, self)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn install(&mut self, path: &Path) -> Result<()> {
        let mut scan = Scan::default();
        if !scan.visit(path.to_path_buf(), &HashMap::new()) {
            bail!("Could not index the downloaded file");
        }
        self.merge(scan, true);
        Ok(())
    }

    pub fn track(&self, path: &Path) -> Option<&Track> {
        self.tracks.get(path).or_else(|| self.streams.get(path))
    }

    pub fn remember_stream(&mut self, item: &crate::online::Entry) -> Result<PathBuf> {
        let path = PathBuf::from(item.url()?);
        anyhow::ensure!(
            crate::online::video_id(&path).is_some(),
            "Choose a YouTube song"
        );
        self.stream_catalog.take();
        self.streams.insert(
            path.clone(),
            Track {
                title: item.title.clone(),
                artist: item.artist.clone(),
                album: "YouTube".into(),
                seconds: f64::from(item.duration),
                ..Default::default()
            },
        );
        Ok(path)
    }

    pub fn prune_streams(&mut self) {
        if self.streams.is_empty() {
            return;
        }
        let used: HashSet<_> = self
            .queue
            .iter()
            .chain(&self.recent)
            .chain(&self.liked)
            .chain(self.playlists.values().flatten())
            .collect();
        let before = self.streams.len();
        self.streams.retain(|path, _| used.contains(path));
        if self.streams.len() != before {
            self.stream_catalog.take();
        }
    }

    pub fn current_path(&self) -> Option<&PathBuf> {
        self.current.and_then(|i| self.queue.get(i))
    }

    fn invalidate_groups(&mut self) {
        self.catalog.take();
        self.artist_mixes.take();
        self.album_mixes.take();
    }

    pub fn forget(&mut self, path: &Path) {
        self.invalidate_groups();
        self.tracks.remove(path);
        for job in &mut self.jobs {
            if job.path().is_some_and(|p| p == path) {
                job.state = crate::online::State::Cancelled;
            }
        }
        self.liked.remove(path);
        self.recent.retain(|p| p != path);
        for list in self.playlists.values_mut() {
            list.retain(|p| p != path);
        }
        self.roots.remove(path);
        self.excluded.insert(path.to_owned());
    }

    // Only pass cheap fingerprints to the worker. The library stays usable during a scan.
    pub fn scan(&self, paths: Vec<PathBuf>, explicit: bool) -> Receiver<Scan> {
        let known: HashMap<_, _> = self
            .tracks
            .iter()
            .map(|(p, t)| (p.clone(), t.stamp))
            .collect();
        let excluded = self.excluded.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut scan = Scan::default();
            let mut seen = HashSet::new();
            for root in paths {
                let Ok(root) = root.canonicalize() else {
                    scan.skipped += 1;
                    continue;
                };
                if root.is_file() && is_playlist(&root) {
                    if let Ok(list) = parse_m3u(&root) {
                        let mut valid = vec![];
                        for item in list {
                            if let Ok(p) = item.canonicalize()
                                && p.is_file()
                                && is_music(&p)
                                && (explicit || !excluded.contains(&p))
                            {
                                if seen.contains(&p) {
                                    // Playlist order can intentionally include a song more than once.
                                    scan.found.push(p.clone());
                                } else if scan.visit(p.clone(), &known) {
                                    seen.insert(p.clone());
                                } else {
                                    continue;
                                }
                                valid.push(p);
                            } else {
                                scan.skipped += 1;
                            }
                        }
                        if !valid.is_empty() {
                            scan.playlists.push((stem(&root), valid));
                        }
                    } else {
                        scan.skipped += 1;
                    }
                    continue;
                }
                if explicit && (root.is_dir() || is_music(&root)) {
                    scan.roots.push(root.clone());
                }
                for entry in WalkDir::new(root)
                    .sort_by_file_name()
                    .into_iter()
                    .filter_entry(|e| e.file_name() != ".lilt-partial")
                {
                    let Ok(entry) = entry else {
                        scan.skipped += 1;
                        continue;
                    };
                    let p = entry.into_path();
                    if is_music(&p)
                        && p.is_file()
                        && let Ok(p) = p.canonicalize()
                        && (explicit || !excluded.contains(&p))
                        && !seen.contains(&p)
                        && scan.visit(p.clone(), &known)
                    {
                        seen.insert(p);
                    }
                }
            }
            let _ = tx.send(scan);
        });
        rx
    }

    pub fn merge(&mut self, scan: Scan, explicit: bool) -> Vec<PathBuf> {
        self.roots.extend(scan.roots);
        if !scan.updated.is_empty() {
            self.invalidate_groups();
        }
        self.tracks.extend(scan.updated);
        if explicit {
            for p in &scan.found {
                self.excluded.remove(p);
            }
        } else {
            self.tracks.retain(|p, _| !self.excluded.contains(p));
        }
        for (base, list) in scan.playlists {
            let mut name = base.clone();
            let mut n = 2;
            while let Some(old) = self.playlists.get(&name) {
                if *old == list {
                    break;
                }
                name = format!("{base} ({n})");
                n += 1;
            }
            self.playlists.insert(name, list);
        }
        scan.found
    }
}

#[derive(Default)]
pub struct Scan {
    updated: BTreeMap<PathBuf, Track>,
    roots: Vec<PathBuf>,
    playlists: Vec<(String, Vec<PathBuf>)>,
    found: Vec<PathBuf>,
    pub skipped: usize,
}

impl Scan {
    fn visit(&mut self, path: PathBuf, known: &HashMap<PathBuf, (u64, u64)>) -> bool {
        let Ok(meta) = path.metadata() else {
            self.skipped += 1;
            return false;
        };
        if path.to_str().is_none() || meta.len() == 0 {
            self.skipped += 1;
            return false;
        }
        let stamp = (
            meta.len(),
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64),
        );
        if known.get(&path) != Some(&stamp) {
            self.updated.insert(path.clone(), read_track(&path, stamp));
        }
        self.found.push(path);
        true
    }
}

pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned()
}

pub fn stem(path: &Path) -> String {
    clean(&path.file_stem().unwrap_or_default().to_string_lossy())
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn is_music(p: &Path) -> bool {
    matches!(
        extension(p).as_str(),
        "mp3"
            | "flac"
            | "ogg"
            | "opus"
            | "m4a"
            | "m4b"
            | "wav"
            | "aac"
            | "wma"
            | "aiff"
            | "aif"
            | "ape"
            | "wv"
            | "mp2"
            | "alac"
            | "oga"
            | "webm"
            | "mka"
    )
}

pub fn is_playlist(p: &Path) -> bool {
    matches!(extension(p).as_str(), "m3u" | "m3u8")
}

fn read_track(path: &Path, stamp: (u64, u64)) -> Track {
    let mut track = Track {
        stamp,
        ..Default::default()
    };
    if let Ok(file) =
        Probe::open(path).and_then(|p| p.options(ParseOptions::new().read_cover_art(false)).read())
    {
        let props = file.properties();
        track.seconds = props.duration().as_secs_f64();
        track.kbps = props
            .audio_bitrate()
            .or(props.overall_bitrate())
            .unwrap_or(0);
        track.hz = props.sample_rate().unwrap_or(0);
        track.bits = props.bit_depth().unwrap_or(0);
        if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
            track.title = clean(&tag.title().unwrap_or_default());
            track.artist = clean(&tag.artist().unwrap_or_default());
            track.album = clean(&tag.album().unwrap_or_default());
            track.album_artist = clean(tag.get_string(ItemKey::AlbumArtist).unwrap_or_default());
            track.genre = clean(&tag.genre().unwrap_or_default());
            track.year = tag.date().map_or(0, |d| d.year);
            track.number = tag.track().unwrap_or(0);
            track.disc = tag.disk().unwrap_or(0);
        }
    }
    let name = stem(path);
    if track.title.is_empty() {
        if let Some((artist, title)) = name.split_once(" - ")
            && artist.parse::<u32>().is_err()
        {
            if track.artist.is_empty() {
                track.artist = artist.to_owned();
            }
            track.title = title.to_owned();
        } else {
            track.title = name;
        }
    }
    if track.artist.is_empty() {
        track.artist = "Unknown artist".into();
    }
    if track.album_artist.is_empty() {
        track.album_artist = track.artist.clone();
    }
    if track.album.is_empty() {
        track.album = path
            .parent()
            .and_then(Path::file_name)
            .map(|s| clean(&s.to_string_lossy()))
            .unwrap_or_else(|| "Unknown album".into());
    }
    if track.genre.is_empty() {
        track.genre = "Unclassified".into();
    }
    track
}

fn parse_m3u(path: &Path) -> Result<Vec<PathBuf>> {
    let data = fs::read_to_string(path)?;
    let dir = path.parent().context("Bad playlist path")?;
    Ok(data
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#') && !s.contains("://"))
        .map(|s| dir.join(s))
        .collect())
}

pub fn export_m3u(path: &Path, tracks: &[PathBuf]) -> Result<()> {
    if tracks.is_empty() {
        bail!("No tracks to export");
    }
    if tracks
        .iter()
        .any(|p| p.to_string_lossy().contains(['\n', '\r']))
    {
        bail!("M3U cannot represent a filename containing a newline");
    }
    let mut out = BufWriter::new(File::create_new(path)?);
    writeln!(out, "#EXTM3U")?;
    for p in tracks {
        writeln!(out, "{}", p.display())?;
    }
    out.flush()?;
    Ok(())
}
