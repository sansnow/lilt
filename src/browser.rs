use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use crate::library::{Library, Sort, clean};
use unicode_normalization::UnicodeNormalization;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mix {
    Artists,
    Albums,
}

impl Mix {
    fn label(self) -> &'static str {
        match self {
            Self::Artists => "Artist mixes",
            Self::Albums => "Album mixes",
        }
    }
}

#[derive(Default)]
struct Location {
    cursor: usize,
    offset: usize,
    query: String,
}

pub struct Row {
    pub mix_count: Option<usize>,
    folder: Option<Mix>,
    pub name: Option<String>,
    pub paths: Vec<PathBuf>,
    pub source: usize,
    pub duration: f64,
}

impl Row {
    pub fn mix_covers<'a>(&self, db: &'a Library) -> Vec<&'a PathBuf> {
        self.folder
            .into_iter()
            .flat_map(|kind| db.mixes(kind).values())
            .filter_map(|tracks| tracks.first())
            .take(4)
            .collect()
    }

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
        let mut count = |path: &PathBuf| {
            let credit = db.credit(path);
            if credit.known_artist {
                *frequency.entry(&credit.artist).or_insert(0) += 1;
            }
        };
        if db.recent.is_empty() {
            db.tracks.keys().for_each(&mut count);
        } else {
            db.recent
                .iter()
                .filter(|path| db.tracks.contains_key(*path))
                .for_each(&mut count);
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
            if db.track(path).is_some() && seen.insert(path) {
                picks.push(path);
                artists.insert(&db.credit(path).artist);
                if picks.len() == 24 {
                    return picks;
                }
            }
        }
        for path in db.tracks.keys() {
            if artists.insert(&db.credit(path).artist) && seen.insert(path) {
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
    parent: Location,
    mixes: Option<(Mix, Location)>,
    pub(crate) lyric_source: Option<PathBuf>,
}

// Keep only navigation state between tabs. Rebuild the rows from the current
// library on return, resolving the highlighted item by identity after a rescan.
pub(crate) struct Bookmark {
    view: Browser,
    name: Option<String>,
    path: Option<PathBuf>,
}

impl Bookmark {
    pub(crate) fn save(mut view: Browser) -> Self {
        let name = view.selected().and_then(|row| row.name.clone());
        let path = view.track().cloned();
        view.rows = Vec::new();
        view.from_home = false;
        Self { view, name, path }
    }

    pub(crate) fn restore(self, db: &Library) -> Browser {
        let mut view = self.view;
        if view.tab == Tab::Playlists
            && view.mixes.is_none()
            && view
                .group
                .as_ref()
                .is_some_and(|name| !db.playlists.contains_key(name))
        {
            view.switch(Tab::Playlists, db);
            return view;
        }
        view.rebuild(db);
        if let Some(name) = self.name {
            if let Some(index) = view
                .rows
                .iter()
                .position(|r| r.name.as_ref() == Some(&name))
            {
                view.cursor = index;
            }
        } else if let Some(path) = self.path
            && view.track() != Some(&path)
        {
            view.focus(&path);
        }
        view
    }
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

    pub fn automatic(&self) -> bool {
        self.mixes.is_some() || self.selected().is_some_and(|row| row.folder.is_some())
    }

    pub fn mix_label(&self) -> Option<&'static str> {
        self.mixes.as_ref().map(|(kind, _)| kind.label())
    }

    pub fn open(&mut self, group: String, db: &Library) {
        let parent = Location {
            query: std::mem::take(&mut self.query),
            cursor: self.cursor,
            offset: self.offset,
        };
        if let Some(kind) = self
            .rows
            .iter()
            .find(|r| r.name.as_ref() == Some(&group))
            .and_then(|r| r.folder)
        {
            self.mixes = Some((kind, parent));
        } else {
            self.parent = parent;
            self.group = Some(group);
        }
        self.cursor = 0;
        self.offset = 0;
        self.rebuild(db);
    }

    pub fn back(&mut self, db: &Library) {
        let location = if !self.query.is_empty() {
            Location::default()
        } else if self.group.take().is_some() {
            std::mem::take(&mut self.parent)
        } else if let Some((_, location)) = self.mixes.take() {
            location
        } else {
            return;
        };
        self.cursor = location.cursor;
        self.offset = location.offset;
        self.query = location.query;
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

    fn add_track(&mut self, path: &Path, source: usize, seconds: f64) {
        self.duration += seconds;
        self.rows.push(Row {
            mix_count: None,
            folder: None,
            name: None,
            paths: vec![path.to_owned()],
            source,
            duration: seconds,
        });
    }

    pub fn rebuild(&mut self, db: &Library) {
        self.rows.clear();
        self.duration = 0.;
        let query = self.query.nfkc().collect::<String>().to_lowercase();
        let terms = query.split_whitespace().collect::<Vec<_>>();
        let matches = |s: &str| {
            if terms.is_empty() {
                return true;
            }
            let lower = s.nfkc().collect::<String>().to_lowercase();
            terms.iter().all(|term| lower.contains(term))
        };
        if matches!(self.tab, Tab::Lyrics | Tab::YouTube) {
            return;
        }
        let ordered = matches!(self.tab, Tab::Queue | Tab::Playlists | Tab::Home);
        let kind = self.mixes.as_ref().map(|(kind, _)| *kind);
        let mut groups: BTreeMap<String, Vec<&PathBuf>> = BTreeMap::new();
        let mut tracks: Vec<&PathBuf> = match self.tab {
            Tab::Home => self.home.tracks(db),
            Tab::Queue => db.queue.iter().collect(),
            Tab::Playlists => {
                let lists = kind.map_or(&db.playlists, |kind| db.mixes(kind));
                if let Some(name) = &self.group {
                    if let Some(list) = lists.get(name) {
                        groups.insert(name.clone(), list.iter().collect());
                    }
                } else {
                    groups = lists
                        .iter()
                        .map(|(k, v)| (k.clone(), v.iter().collect()))
                        .collect();
                }
                vec![]
            }
            Tab::Liked => db.liked.iter().collect(),
            Tab::Library | Tab::Downloads => {
                // Scan the index in one pass. Repeated path lookups and Unicode
                // normalization on every keystroke are expensive on long paths.
                let mut visible = db
                    .indexed_tracks()
                    .filter(|(path, track, credit)| {
                        if terms.is_empty() {
                            return true;
                        }
                        let text = credit.search_text(path, track);
                        terms.iter().all(|term| text.contains(term))
                    })
                    .collect::<Vec<_>>();
                visible.sort_by_key(|(_, track, credit)| credit.sort_key(track, db.sort));
                for (i, (path, track, _)) in visible.into_iter().enumerate() {
                    self.add_track(path, i, track.seconds);
                }
                self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
                return;
            }
            _ => {
                for (p, t) in &db.tracks {
                    let key = match self.tab {
                        Tab::Albums => db
                            .credit(p)
                            .album
                            .clone()
                            .unwrap_or_else(|| "Loose tracks".into()),
                        Tab::Artists => db.credit(p).artist.clone(),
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
                    .filter_map(|p| db.track(p))
                    .map(|t| t.seconds)
                    .sum();
                self.duration += duration;
                self.rows.push(Row {
                    mix_count: None,
                    folder: None,
                    name: Some(name),
                    paths: paths.into_iter().cloned().collect(),
                    source: 0,
                    duration,
                });
            }
            self.rows
                .sort_by_cached_key(|r| r.name.as_ref().unwrap().to_lowercase());
            if self.tab == Tab::Playlists && kind.is_none() {
                // Manual playlists always retain their names and original order.
                for folder in [Mix::Artists, Mix::Albums] {
                    let mut name = folder.label().to_owned();
                    while db.playlists.contains_key(&name) {
                        name.push_str(" (auto)");
                    }
                    if !matches(&name) {
                        continue;
                    }
                    let count = db.mixes(folder).len();
                    if count > 0 {
                        self.rows.push(Row {
                            name: Some(name),
                            mix_count: Some(count),
                            folder: Some(folder),
                            paths: Vec::new(),
                            duration: 0.,
                            source: 0,
                        });
                    }
                }
            }
        } else {
            if let Some(name) = &self.group {
                tracks = groups.remove(name).unwrap_or_default();
            }
            // Avoid sorting rejected tracks. Queue and playlist indices must
            // continue to refer to their source positions even while filtering.
            let accepted = |path: &PathBuf| {
                terms.is_empty()
                    || db.track(path).is_some_and(|track| {
                        let text = db.credit(path).search_text(path, track);
                        terms.iter().all(|term| text.contains(term))
                    })
            };
            if !ordered {
                if !terms.is_empty() {
                    tracks.retain(|p| accepted(p));
                }
                let order = if self.tab == Tab::Albums {
                    Sort::Album
                } else {
                    db.sort
                };
                sort(&mut tracks, db, order);
            }
            for (source, path) in tracks.into_iter().enumerate() {
                let Some(t) = db.track(path) else {
                    continue;
                };
                if ordered && !accepted(path) {
                    continue;
                }
                self.add_track(path, source, t.seconds);
            }
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }
}

fn sort(paths: &mut [&PathBuf], db: &Library, order: Sort) {
    paths.sort_by_cached_key(|path| {
        let t = db.track(path).expect("indexed song");
        let credit = db.credit(path);
        credit.sort_key(t, order)
    });
}

type Mixes = BTreeMap<String, Vec<PathBuf>>;

impl Library {
    fn mixes(&self, kind: Mix) -> &Mixes {
        let target = match kind {
            Mix::Artists => &self.artist_mixes,
            Mix::Albums => &self.album_mixes,
        };
        target.get_or_init(|| {
            let mut groups: BTreeMap<&str, Vec<&PathBuf>> = BTreeMap::new();
            for path in self.tracks.keys() {
                let credit = self.credit(path);
                let name = match kind {
                    Mix::Artists if credit.known_artist => &credit.artist,
                    Mix::Albums => {
                        let Some(album) = &credit.album else { continue };
                        album
                    }
                    _ => continue,
                };
                groups.entry(name).or_default().push(path);
            }
            let mut lists = BTreeMap::new();
            for (name, mut songs) in groups {
                if songs.len() < 2 {
                    continue;
                }
                sort(&mut songs, self, Sort::Album);
                // Reissues and duplicate downloads often share the same precise
                // duration. Deduplicate only in automatic playlists. Keep live
                // versions, alternate cuts and files with unknown durations.
                let mut seen = HashSet::new();
                songs.retain(|p| {
                    let t = &self.tracks[*p];
                    t.seconds <= 0.
                        || seen.insert((
                            &self.credit(p).artist,
                            &self.credit(p).sort_title,
                            (t.seconds * 1000.).round() as u64,
                        ))
                });
                if songs.len() >= 2 {
                    lists.insert(name.to_owned(), songs.into_iter().cloned().collect());
                }
            }
            lists
        })
    }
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

#[cfg(test)]
mod tests;
