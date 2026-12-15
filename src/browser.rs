use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::library::{Library, Sort, Track, clean};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Tab {
    #[default]
    Library,
    Albums,
    Artists,
    Genres,
    Folders,
    Playlists,
    Liked,
    Queue,
    Lyrics,
    YouTube,
    Downloads,
    Home,
}

pub const TABS: [Tab; 12] = [
    Tab::Library,
    Tab::Albums,
    Tab::Artists,
    Tab::Genres,
    Tab::Folders,
    Tab::Playlists,
    Tab::Liked,
    Tab::Queue,
    Tab::Lyrics,
    Tab::YouTube,
    Tab::Downloads,
    Tab::Home,
];

impl Tab {
    pub fn index(self) -> usize {
        TABS.iter().position(|&tab| tab == self).unwrap()
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Albums => "Albums",
            Self::Artists => "Artists",
            Self::Genres => "Genres",
            Self::Folders => "Folders",
            Self::Playlists => "Playlists",
            Self::Liked => "Liked",
            Self::Queue => "Queue",
            Self::Lyrics => "Lyrics",
            Self::YouTube => "YouTube",
            Self::Home => "Home",
            Self::Downloads => "Downloads",
        }
    }
}

pub struct Row {
    pub name: Option<String>,
    pub paths: Vec<PathBuf>,
    pub source: usize,
    pub duration: f64,
}

impl Row {
    pub fn first(&self) -> Option<&PathBuf> {
        self.paths.first()
    }
}

#[derive(Default)]
pub struct Home {
    pub artists: Vec<(String, usize)>,
    pub focus: Option<(usize, usize)>,
    pub visible: usize,
}

impl Home {
    pub fn lengths(&self, db: &Library) -> [usize; 2] {
        [
            if db.searches.is_empty() {
                3
            } else {
                db.searches.len()
            },
            self.artists.len(),
        ]
    }

    fn tracks<'a>(&mut self, db: &'a Library) -> Vec<&'a PathBuf> {
        let mut frequency = BTreeMap::new();
        if db.recent.is_empty() {
            for track in db.tracks.values() {
                *frequency.entry(&track.artist).or_insert(0) += 1;
            }
        } else {
            for track in db.recent.iter().filter_map(|p| db.tracks.get(p)) {
                *frequency.entry(&track.artist).or_insert(0) += 1;
            }
        }
        self.artists = frequency
            .into_iter()
            .map(|(artist, n)| (artist.clone(), n))
            .collect();
        self.artists.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        self.artists.truncate(8);
        self.focus = self.focus.filter(|&(col, i)| i < self.lengths(db)[col]);

        // Prefer real listening history. Fill a new library with a variety of artists.
        let mut seen = std::collections::HashSet::new();
        let mut artists = std::collections::HashSet::new();
        let mut picks = Vec::new();
        for path in db
            .current_path()
            .into_iter()
            .chain(db.recent.iter().rev())
            .chain(db.liked.iter())
            .chain(db.queue.iter())
        {
            if let Some(track) = db.tracks.get(path)
                && seen.insert(path)
            {
                picks.push(path);
                artists.insert(&track.artist);
                if picks.len() == 24 {
                    return picks;
                }
            }
        }
        for (path, track) in &db.tracks {
            if artists.insert(&track.artist) && seen.insert(path) {
                picks.push(path);
                if picks.len() == 24 {
                    return picks;
                }
            }
        }
        picks.extend(
            db.tracks
                .keys()
                .filter(|p| !seen.contains(*p))
                .take(24 - picks.len()),
        );
        picks
    }
}

#[derive(Default)]
pub struct Browser {
    pub tab: Tab,
    pub home: Home,
    pub from_home: bool,
    pub group: Option<String>,
    pub query: String,
    pub rows: Vec<Row>,
    pub cursor: usize,
    pub offset: usize,
    pub duration: f64,
    pub lyric_scroll: Option<usize>,
    parent_cursor: usize,
    pub(crate) lyric_source: Option<PathBuf>,
}

impl Browser {
    pub fn selected(&self) -> Option<&Row> {
        self.rows.get(self.cursor)
    }
    pub fn track(&self) -> Option<&PathBuf> {
        self.lyric_source
            .as_ref()
            .or_else(|| self.selected()?.first())
    }
    pub fn grouped(&self) -> bool {
        self.group.is_none()
            && matches!(
                self.tab,
                Tab::Albums | Tab::Artists | Tab::Genres | Tab::Folders | Tab::Playlists
            )
    }

    pub fn switch(&mut self, tab: Tab, db: &Library) {
        let lyric_source = if tab == Tab::Lyrics {
            db.current_path()
                .or_else(|| self.track())
                .or_else(|| db.queue.first())
                .cloned()
        } else {
            None
        };
        *self = Self {
            tab,
            lyric_source,
            ..Default::default()
        };
        self.rebuild(db);
        if tab == Tab::Queue {
            self.cursor = db.current.unwrap_or_default();
        }
    }

    pub fn open(&mut self, group: String, db: &Library) {
        self.parent_cursor = self.cursor;
        self.group = Some(group);
        self.query.clear();
        self.cursor = 0;
        self.offset = 0;
        self.rebuild(db);
    }

    pub fn back(&mut self, db: &Library) {
        if !self.query.is_empty() {
            self.query.clear();
            self.cursor = 0;
        } else if self.group.take().is_some() {
            self.cursor = self.parent_cursor;
        } else {
            return;
        }
        self.rebuild(db);
    }

    pub fn filter(&mut self, query: String, db: &Library) {
        self.query = query;
        self.cursor = 0;
        self.rebuild(db);
    }

    pub fn all(&self) -> Vec<PathBuf> {
        self.rows
            .iter()
            .flat_map(|r| r.paths.iter().cloned())
            .collect()
    }

    pub fn focus(&mut self, path: &Path) {
        if let Some(i) = self
            .rows
            .iter()
            .position(|r| r.first().is_some_and(|p| p == path))
        {
            self.cursor = i;
        }
    }

    pub fn rebuild(&mut self, db: &Library) {
        self.rows.clear();
        self.duration = 0.;
        let query = self.query.to_lowercase();
        let terms = query.split_whitespace().collect::<Vec<_>>();
        let matches = |s: &str| {
            if terms.is_empty() {
                return true;
            }
            let lower = s.to_lowercase();
            terms.iter().all(|term| lower.contains(term))
        };
        if matches!(self.tab, Tab::Lyrics | Tab::YouTube) {
            return;
        }
        let ordered = matches!(self.tab, Tab::Queue | Tab::Playlists | Tab::Home);
        let mut groups: BTreeMap<String, Vec<&PathBuf>> = BTreeMap::new();
        let mut tracks: Vec<&PathBuf> = match self.tab {
            Tab::Home => self.home.tracks(db),
            Tab::Queue => db.queue.iter().collect(),
            Tab::Playlists => {
                groups = db
                    .playlists
                    .iter()
                    .map(|(k, v)| (k.clone(), v.iter().collect()))
                    .collect();
                vec![]
            }
            Tab::Liked => db.liked.iter().collect(),
            Tab::Library | Tab::Downloads => db.tracks.keys().collect(),
            _ => {
                for (p, t) in &db.tracks {
                    let key = match self.tab {
                        Tab::Albums => format!("{}  ·  {}", t.album, t.album_artist),
                        Tab::Artists => t.artist.clone(),
                        Tab::Genres => t.genre.clone(),
                        Tab::Folders => clean(&p.parent().unwrap_or(p).to_string_lossy()),
                        _ => unreachable!(),
                    };
                    groups.entry(key).or_default().push(p);
                }
                vec![]
            }
        };
        if self.grouped() {
            for (name, mut paths) in groups {
                if !matches(&name) {
                    continue;
                }
                if !ordered {
                    sort(&mut paths, db, Sort::Album);
                }
                let duration = paths
                    .iter()
                    .filter_map(|p| db.tracks.get(*p))
                    .map(|t| t.seconds)
                    .sum();
                self.duration += duration;
                self.rows.push(Row {
                    name: Some(name),
                    paths: paths.into_iter().cloned().collect(),
                    source: 0,
                    duration,
                });
            }
            self.rows
                .sort_by_cached_key(|r| r.name.as_ref().unwrap().to_lowercase());
        } else {
            if let Some(name) = &self.group {
                tracks = groups.remove(name).unwrap_or_default();
            }
            if !ordered {
                let order = if self.tab == Tab::Albums {
                    Sort::Album
                } else {
                    db.sort
                };
                sort(&mut tracks, db, order);
            }
            for (source, path) in tracks.into_iter().enumerate() {
                let Some(t) = db.tracks.get(path) else {
                    continue;
                };
                if !terms.is_empty()
                    && !matches(&format!(
                        "{} {} {} {} {}",
                        t.title,
                        t.artist,
                        t.album,
                        t.genre,
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ))
                {
                    continue;
                }
                self.duration += t.seconds;
                self.rows.push(Row {
                    name: None,
                    paths: vec![path.clone()],
                    source,
                    duration: t.seconds,
                });
            }
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }
}

fn sort(paths: &mut [&PathBuf], db: &Library, order: Sort) {
    paths.sort_by_cached_key(|p| {
        let track = &db.tracks[*p];
        key(track, order)
    });
}

fn key(t: &Track, order: Sort) -> (u64, String, String, u32, u32, String) {
    let (a, b) = match order {
        Sort::Title | Sort::Duration => (&t.title, &t.artist),
        Sort::Artist => (&t.artist, &t.album),
        Sort::Album => (&t.album, &t.album_artist),
    };
    let time = if order == Sort::Duration {
        (t.seconds * 1000.) as u64
    } else {
        0
    };
    (
        time,
        a.to_lowercase(),
        b.to_lowercase(),
        t.disc,
        t.number,
        t.title.to_lowercase(),
    )
}

pub fn duration(seconds: f64) -> String {
    let n = seconds as u64;
    if n >= 3600 {
        format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
    } else {
        format!("{}:{:02}", n / 60, n % 60)
    }
}

pub fn total(seconds: f64) -> String {
    let n = seconds.round() as u64;
    if n >= 3600 {
        format!("{}h {}m", n / 3600, n / 60 % 60)
    } else if n >= 60 {
        format!("{}m {}s", n / 60, n % 60)
    } else {
        format!("{n}s")
    }
}
