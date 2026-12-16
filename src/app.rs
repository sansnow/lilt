mod streams;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use rand::seq::SliceRandom;

use crate::{
    browser::{Bookmark, Browser, TABS, Tab},
    input::Dialog,
    library::{Library, Repeat, Scan, Sort},
    media::Media,
    player::{Event, Player},
};

pub enum AfterScan {
    Refresh,
    Add,
    Play,
    Search(String),
}

struct Scanning {
    results: Receiver<Scan>,
    after: AfterScan,
}

pub struct App {
    pub db: Library,
    pub settings: crate::settings::Settings,
    pub search: crate::online::Search,
    pub resolver: Option<crate::online::Resolver>,
    pub transfers: crate::online::Transfers,
    pub grid_cols: usize,
    pub pending_g: bool,
    pub fullscreen: bool,
    pub expanded_viz: bool,
    pub captions: bool,
    pub caption_line: usize,
    pub monitor: Option<Box<crate::media::Monitor>>,
    position_at: Option<Instant>,
    pub discord_status: crate::discord::Status,
    pub view: Browser,
    pub before_lyrics: Option<(Browser, bool)>,
    places: [Option<Bookmark>; TABS.len()],
    pub player: Player,
    pub media: Media,
    pub lookup: Option<crate::lyrics::Lookup>,
    pub mix: Option<crate::mix::Pending>,
    pub listened: f64,
    pub dialog: Option<Dialog>,
    pub notice: Option<(String, Instant)>,
    pub quit: bool,
    pub dirty: bool,
    pub page_size: usize,
    pub picker_dir: PathBuf,
    scan: Option<Scanning>,
    upcoming: Vec<usize>,
    history: Vec<usize>,
    failed: usize,
}

impl App {
    pub fn new(db: Library) -> Result<Self> {
        let mut view = Browser::default();
        view.rebuild(&db);
        if let Some(p) = db.current_path() {
            view.focus(p);
        }
        let player = Player::new(db.volume)?;
        let picker_dir = crate::library::music_dir().unwrap_or_else(|| crate::library::expand("~"));
        let mut app = Self {
            db,
            settings: Default::default(),
            search: Default::default(),
            resolver: None,
            transfers: Default::default(),
            grid_cols: 1,
            places: std::array::from_fn(|_| None),
            pending_g: false,
            fullscreen: false,
            expanded_viz: false,
            captions: false,
            caption_line: 0,
            monitor: None,
            position_at: None,
            discord_status: Default::default(),
            player,
            view,
            before_lyrics: None,
            media: Media::default(),
            lookup: None,
            mix: None,
            listened: 0.,
            dialog: None,
            notice: None,
            quit: false,
            dirty: false,
            page_size: 10,
            picker_dir,
            scan: None,
            upcoming: vec![],
            history: vec![],
            failed: 0,
        };
        app.reset_order();
        Ok(app)
    }

    pub(crate) fn visit(&mut self, tab: Tab) {
        let mut previous = std::mem::take(&mut self.view);
        if previous.tab == Tab::Lyrics
            && let Some((source, _)) = self.before_lyrics.take()
        {
            previous = source;
        }
        if matches!(
            previous.tab,
            Tab::Library
                | Tab::Albums
                | Tab::Artists
                | Tab::Genres
                | Tab::Folders
                | Tab::Playlists
                | Tab::Liked
        ) {
            let index = previous.tab.index();
            self.places[index] = Some(Bookmark::save(previous));
        }
        if let Some(bookmark) = self.places[tab.index()].take() {
            self.view = bookmark.restore(&self.db);
        } else {
            self.view.switch(tab, &self.db);
        }
    }

    pub fn message(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now() + Duration::from_secs(3)));
    }

    pub fn remember_search(&mut self, query: &str, youtube: bool) {
        let query = crate::library::clean(query);
        if !query.is_empty() && query.len() <= 256 && !query.contains("://") {
            let lower = query.to_lowercase();
            self.db
                .searches
                .retain(|s| s.youtube != youtube || s.query.to_lowercase() != lower);
            self.db
                .searches
                .insert(0, crate::library::RecentSearch { query, youtube });
            self.db.searches.truncate(8);
            self.dirty = true;
        }
    }

    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn scan(&mut self, paths: Vec<PathBuf>, after: AfterScan) -> Result<()> {
        if self.scanning() {
            bail!("Still scanning the library");
        }
        let explicit = matches!(after, AfterScan::Add | AfterScan::Play);
        let results = self.db.scan(paths, explicit);
        self.scan = Some(Scanning { results, after });
        Ok(())
    }

    pub fn refresh(&mut self, after: AfterScan) -> Result<()> {
        self.scan(self.db.roots.iter().cloned().collect(), after)
    }

    fn finish_scan(&mut self, scan: Scan, after: AfterScan) -> Result<()> {
        let skipped = scan.skipped;
        let old_count = self.db.tracks.len();
        let explicit = matches!(after, AfterScan::Add | AfterScan::Play);
        let paths = self.db.merge(scan, explicit);
        if matches!(after, AfterScan::Refresh) {
            self.media = Media::default();
        }
        self.dirty = true;
        let count = self.db.tracks.len() - old_count;
        let selected = self.view.track().cloned();
        self.view.rebuild(&self.db);
        if let Some(path) = selected
            && !self.view.grouped()
            && self.view.tab != Tab::Queue
        {
            self.view.focus(&path);
        }
        if explicit && paths.is_empty() {
            bail!("No readable audio files found");
        }
        match after {
            AfterScan::Play => {
                self.view.switch(Tab::Queue, &self.db);
                self.replace_queue(paths, 0)?;
            }
            AfterScan::Search(query) => {
                self.remember_search(&query, false);
                self.view.filter(query, &self.db);
                if self.view.rows.is_empty() {
                    self.message("No matches  ·  Esc to clear search");
                } else {
                    self.play_selection()?;
                }
            }
            AfterScan::Add => {
                self.view.switch(Tab::Library, &self.db);
                if let Some(p) = paths.first() {
                    self.view.focus(p);
                }
                self.message(format!(
                    "{count} new  ·  {} found  ·  {skipped} skipped",
                    paths.len()
                ));
            }
            AfterScan::Refresh if skipped > 0 => {
                self.message(format!("{skipped} paths unavailable  ·  Library kept"))
            }
            AfterScan::Refresh if count > 0 => self.message(format!("Added {count} tracks")),
            _ => {}
        }
        Ok(())
    }

    pub fn purge_cancelled(&mut self) {
        let folder = (self.settings.parallel != 0).then_some(self.settings.folder.as_path());
        self.dirty |= self.transfers.purge_cancelled(&mut self.db, folder);
    }

    pub fn thumbnails(&self) -> bool {
        self.db.thumbnails && self.db.show_art && !self.grid() && self.view.tab != Tab::Lyrics
    }

    pub fn grid(&self) -> bool {
        !self.fullscreen
            && self.db.grid
            && self.db.show_art
            && !matches!(
                self.view.tab,
                Tab::Queue | Tab::Lyrics | Tab::YouTube | Tab::Downloads | Tab::Home
            )
    }

    // mpv's position notifications are slower than a visualizer repaint.
    // Interpolate between them without advancing during loading or long stalls.
    pub fn analysis(&self, position: f64) -> Option<&crate::media::Analysis> {
        if self
            .db
            .current_path()
            .is_some_and(|p| crate::online::video_id(p).is_some())
        {
            self.player.frame(position)
        } else {
            self.media.frame(position)
        }
    }

    pub fn visual_time(&self) -> f64 {
        let offset = if self.player.active && !self.player.paused {
            self.position_at
                .map_or(0., |t| t.elapsed().as_secs_f64().min(0.15))
        } else {
            0.
        };
        self.db.position + offset
    }

    pub fn poll(&mut self) -> Result<()> {
        if let Some(Dialog::Input(crate::input::Prompt::Path(state), text)) = &mut self.dialog {
            state.poll(text);
        }
        self.poll_stream()?;
        self.poll_lyrics();
        self.poll_mix()?;
        if !self.fullscreen || !self.db.spectrum {
            self.monitor = None;
            self.expanded_viz = false;
        } else if let Some(monitor) = &mut self.monitor
            && monitor.poll().is_err()
        {
            self.monitor = None;
            self.message("Output monitor unavailable · Back to song audio");
        }
        self.search.poll();
        let (changed, note) =
            self.transfers
                .poll(&mut self.db, &self.settings.folder, self.settings.parallel);
        if changed {
            let old = self.view.track().cloned();
            self.view.rebuild(&self.db);
            if !self.view.grouped()
                && self.view.tab != Tab::Queue
                && let Some(path) = old
            {
                self.view.focus(&path);
            }
            self.dirty = true;
        }
        if let Some(msg) = note {
            self.message(msg);
        }

        if self
            .notice
            .as_ref()
            .is_some_and(|(_, t)| *t < Instant::now())
        {
            self.notice = None;
        }
        if let Some(scan) = &self.scan {
            match scan.results.try_recv() {
                Ok(results) => {
                    let after = self.scan.take().unwrap().after;
                    if let Err(e) = self.finish_scan(results, after) {
                        self.message(e.to_string());
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.scan = None;
                    self.message("Library scan failed");
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        while let Some(event) = self.player.poll() {
            match event {
                Event::Position(time) => {
                    self.record_listening(time);
                    self.db.position = time;
                    self.position_at = Some(Instant::now());
                    if time > 0. {
                        self.failed = 0;
                    }
                }
                Event::Duration(length) => {
                    if let Some(i) = self.db.current
                        && let Some(t) = self
                            .db
                            .tracks
                            .get_mut(&self.db.queue[i])
                            .or_else(|| self.db.streams.get_mut(&self.db.queue[i]))
                    {
                        t.seconds = length;
                    }
                }
                // A chosen result takes priority over advancing the old queue.
                Event::End | Event::Failed(_) if self.resolver.is_some() => {
                    if let Some(job) = &mut self.resolver {
                        job.advance_on_cancel = true;
                    }
                }
                Event::End => self.next(true)?,
                Event::Failed(reason) => self.playback_failed(reason)?,
                Event::Disconnected => {
                    bail!("mpv exited unexpectedly. Check your mpv installation and audio device")
                }
            }
        }
        Ok(())
    }

    pub fn discord_id(&self) -> Option<&str> {
        self.settings
            .discord_client_id
            .as_deref()
            .or(self.db.discord_id.as_deref())
            .filter(|v| crate::discord::valid_id(v))
    }

    pub fn featured(&self) -> Option<&PathBuf> {
        if self.fullscreen && self.db.current.is_none() && !self.db.queue.is_empty() {
            return self.db.queue.first();
        }
        self.db
            .current_path()
            .or_else(|| self.view.track())
            .or_else(|| self.db.queue.first())
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        if self.fullscreen || self.view.tab == Tab::Lyrics {
            self.featured().cloned().into_iter().collect()
        } else {
            self.view
                .selected()
                .map_or_else(Vec::new, |r| r.paths.clone())
        }
    }

    pub fn play_selection(&mut self) -> Result<()> {
        if self.view.tab == Tab::Lyrics {
            let selected = self
                .featured()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Select music first"))?;
            return self.replace_queue(vec![selected], 0);
        }
        let Some(row) = self.view.selected() else {
            bail!("No tracks selected")
        };
        if row.mix_count.is_some()
            && let Some(name) = row.name.clone()
        {
            self.view.open(name, &self.db);
            return Ok(());
        }
        if row.paths.is_empty() {
            bail!("This playlist is empty. Use Ctrl+P on a song to add it");
        }
        if self.view.tab == Tab::Queue {
            let index = row.source;
            self.start(index, 0., false)?;
            self.reset_order();
            Ok(())
        } else if row.name.is_some() {
            self.replace_queue(row.paths.clone(), 0)
        } else {
            self.replace_queue(self.view.all(), self.view.cursor)
        }
    }

    pub(crate) fn replace_queue(&mut self, paths: Vec<PathBuf>, index: usize) -> Result<()> {
        if paths.is_empty() {
            bail!("No tracks here yet");
        }
        self.failed = 0;
        self.db.queue = paths;
        if self.view.tab == Tab::Queue {
            self.view.rebuild(&self.db);
        }
        self.start(index, 0., false)?;
        self.reset_order();
        Ok(())
    }

    pub fn play_pause(&mut self) -> Result<()> {
        if let Some(job) = &mut self.resolver
            && job.selection.is_none()
        {
            job.paused = !job.paused;
            return Ok(());
        }
        if self.player.active {
            self.position_at = None;
            self.player.set_pause(!self.player.paused)
        } else if let Some(i) = self.db.current {
            self.start(i, self.db.position, false)
        } else if self.view.tab == Tab::Lyrics && self.view.track() != self.db.queue.first() {
            self.play_selection()
        } else if !self.db.queue.is_empty() {
            self.start(0, 0., false)?;
            self.reset_order();
            Ok(())
        } else {
            self.play_selection()
        }
    }

    fn start(&mut self, i: usize, position: f64, paused: bool) -> Result<()> {
        let Some(path) = self.db.queue.get(i) else {
            bail!("Queue is empty")
        };
        self.resolver = None;
        if let Some(id) = crate::online::video_id(path) {
            let job = crate::online::Resolver::new(id, None, paused);
            self.player.stop()?;
            self.set_current(i, position);
            self.resolver = match job {
                Ok(job) => Some(job),
                Err(error) => return self.playback_failed(error.to_string()),
            };
            self.message("Connecting to YouTube…");
        } else {
            self.player.play(path, position, paused)?;
            self.set_current(i, position);
        }
        Ok(())
    }

    fn set_current(&mut self, i: usize, position: f64) {
        self.mix = None;
        self.listened = 0.;
        self.position_at = None;
        self.db.current = Some(i);
        self.db.position = position;
        self.view.lyric_scroll = None;
        self.caption_line = 0;
        self.dirty = true;
        if self.view.tab == Tab::Queue && self.view.query.is_empty() {
            self.view.cursor = i;
        }
    }

    pub(crate) fn reset_order(&mut self) {
        self.mix = None;
        self.history.clear();
        self.upcoming.clear();
        if self.db.shuffle {
            self.upcoming
                .extend((0..self.db.queue.len()).filter(|i| Some(*i) != self.db.current));
            self.upcoming.shuffle(&mut rand::rng());
        }
    }

    pub fn shuffle(&mut self) {
        self.db.shuffle = !self.db.shuffle;
        self.reset_order();
        self.dirty = true;
        self.message(if self.db.shuffle {
            "Shuffle on"
        } else {
            "Shuffle off"
        });
    }

    pub fn next(&mut self, automatic: bool) -> Result<()> {
        let Some(i) = self.db.current else {
            return self.play_pause();
        };
        let repeat = self.db.repeat;
        let next = if automatic && repeat == Repeat::One {
            Some(i)
        } else if self.db.shuffle {
            if self.upcoming.is_empty() && (repeat == Repeat::All || !automatic) {
                self.reset_order();
                if self.db.queue.len() == 1 {
                    self.upcoming.push(i);
                }
            }
            let next = self.upcoming.pop();
            if next.is_some() {
                self.history.push(i);
            }
            next
        } else if i + 1 < self.db.queue.len() {
            Some(i + 1)
        } else if repeat == Repeat::All || !automatic {
            Some(0)
        } else {
            None
        };
        if let Some(n) = next {
            self.start(n, 0., false)?;
        } else {
            self.resolver = None;
            self.db.position = 0.;
            self.db.current = None;
            self.reset_order();
            self.dirty = true;
            self.message("End of queue  ·  Space to replay");
        }
        Ok(())
    }

    pub fn previous(&mut self) -> Result<()> {
        let Some(i) = self.db.current else {
            return self.play_pause();
        };
        let prev = if self.db.shuffle {
            if let Some(last) = self.history.pop() {
                self.upcoming.push(i);
                last
            } else {
                i
            }
        } else if i == 0 {
            self.db.queue.len() - 1
        } else {
            i - 1
        };
        self.start(prev, 0., false)
    }

    pub(crate) fn select_caption(&mut self, index: usize) -> Result<()> {
        if let Some((time, _)) = self.media.lyrics.lines.get(index) {
            if self.media.lyrics.synced {
                return self.seek(*time);
            }
            self.caption_line = index;
        }
        Ok(())
    }

    pub fn seek(&mut self, time: f64) -> Result<()> {
        if self.db.current.is_none() {
            self.play_pause()?;
        }
        let Some(i) = self.db.current else {
            return Ok(());
        };
        let duration = self.db.track(&self.db.queue[i]).map_or(0., |t| t.seconds);
        let mut position = time.max(0.);
        if duration > 0. {
            position = position.min((duration - 0.1).max(0.));
        }
        if self
            .resolver
            .as_ref()
            .is_some_and(|job| job.selection.is_none())
        {
            self.db.position = position;
            return Ok(());
        }
        if !self.player.active {
            return self.start(i, position, true);
        }
        self.player.seek(position)?;
        self.position_at = None;
        self.db.position = position;
        Ok(())
    }

    pub fn volume(&mut self, value: u8) -> Result<()> {
        self.db.volume = value.min(100);
        if self.player.muted {
            self.player.mute()?;
        }
        self.dirty = true;
        self.player.set_volume(self.db.volume)
    }

    pub fn enqueue(&mut self, next: bool) -> Result<()> {
        let paths = if self.view.tab == Tab::YouTube && !self.fullscreen {
            let Some(item) = self.search.current().selected() else {
                bail!("Choose a song first")
            };
            vec![self.db.remember_stream(item)?]
        } else {
            self.selected_paths()
        };
        if paths.is_empty() {
            bail!("Select music first")
        }
        let count = paths.len();
        let index = if next {
            self.db.current.map_or(0, |i| i + 1)
        } else {
            self.db.queue.len()
        };
        self.db.queue.splice(index..index, paths);
        self.reset_order();
        if next && self.db.shuffle {
            self.upcoming
                .retain(|i| !(index..index + count).contains(i));
            self.upcoming.extend((index..index + count).rev());
        }
        self.dirty = true;
        self.view.rebuild(&self.db);
        self.message(format!(
            "Queued {count} {}  ·  8 to view",
            if next { "next" } else { "at end" }
        ));
        Ok(())
    }

    pub fn like(&mut self) -> Result<()> {
        self.toggle_like(self.selected_paths())
    }

    pub fn toggle_like(&mut self, paths: Vec<PathBuf>) -> Result<()> {
        if paths.is_empty() {
            bail!("Select music first");
        }
        let liked = paths.iter().all(|p| self.db.liked.contains(p));
        for p in paths {
            if liked {
                self.db.liked.remove(&p);
            } else {
                self.db.liked.insert(p);
            }
        }
        self.dirty = true;
        if self.view.tab == Tab::Liked {
            self.view.rebuild(&self.db);
        }
        self.message(if liked {
            "Removed from Liked"
        } else {
            "♥  Saved to Liked"
        });
        Ok(())
    }

    pub fn sort(&mut self) -> Result<()> {
        if self.view.grouped()
            || matches!(
                self.view.tab,
                Tab::Queue | Tab::Playlists | Tab::Albums | Tab::Lyrics | Tab::Home
            )
        {
            bail!("Sort in Library, Liked, or an artist, genre or folder")
        }
        self.db.sort = match self.db.sort {
            Sort::Artist => Sort::Title,
            Sort::Title => Sort::Album,
            Sort::Album => Sort::Duration,
            Sort::Duration => Sort::Artist,
        };
        let path = self.view.track().cloned();
        self.view.rebuild(&self.db);
        if let Some(p) = path {
            self.view.focus(&p);
        }
        self.dirty = true;
        self.message(format!("Sorted by {:?}", self.db.sort));
        Ok(())
    }

    pub(crate) fn require_editable(&self) -> Result<()> {
        if self.view.automatic() {
            bail!("Automatic mixes follow the library. Use Ctrl+P on a mix to save a copy")
        }
        Ok(())
    }

    pub fn reorder(&mut self, delta: isize) -> Result<()> {
        self.require_editable()?;
        if !self.view.query.is_empty() {
            bail!("Clear search before reordering")
        }
        let from = self.view.cursor;
        let to = from.saturating_add_signed(delta);
        if to >= self.view.rows.len() {
            return Ok(());
        }
        if self.view.tab == Tab::Queue {
            self.mix = None;
            self.db.queue.swap(from, to);
            let swap = |i: &mut usize| {
                if *i == from {
                    *i = to;
                } else if *i == to {
                    *i = from;
                }
            };
            if let Some(i) = &mut self.db.current {
                swap(i);
            }
            self.history.iter_mut().for_each(swap);
            self.upcoming.iter_mut().for_each(swap);
        } else if self.view.tab == Tab::Playlists
            && let Some(name) = &self.view.group
        {
            let Some(list) = self.db.playlists.get_mut(name) else {
                bail!("This playlist is no longer available");
            };
            list.swap(from, to);
        } else {
            bail!("Reorder tracks in Queue or a playlist");
        }
        self.dirty = true;
        self.view.cursor = to;
        self.view.rebuild(&self.db);
        Ok(())
    }

    pub fn stop(&mut self) -> Result<()> {
        self.resolver = None;
        self.player.stop()?;
        self.listened = 0.;
        self.db.current = None;
        self.db.position = 0.;
        self.reset_order();
        self.dirty = true;
        Ok(())
    }

    pub fn clear_queue(&mut self) -> Result<()> {
        self.db.queue.clear();
        self.stop()?;
        self.view.rebuild(&self.db);
        Ok(())
    }

    pub fn remove_queue(&mut self, target: usize) -> Result<()> {
        self.db.queue.remove(target);
        if self.db.queue.is_empty() {
            return self.clear_queue();
        }
        if let Some(i) = self.db.current {
            if target == i {
                let next = i.min(self.db.queue.len() - 1);
                if self.player.active || self.resolver.is_some() {
                    self.start(next, 0., self.player.paused)?;
                } else {
                    self.db.current = Some(next);
                    self.db.position = 0.;
                }
            } else if target < i {
                self.db.current = Some(i - 1);
            }
        }
        self.reset_order();
        self.dirty = true;
        self.view.rebuild(&self.db);
        Ok(())
    }

    pub fn forget(&mut self, path: &Path) -> Result<()> {
        while let Some(i) = self.db.queue.iter().position(|p| p == path) {
            self.remove_queue(i)?;
        }
        self.db.forget(path);
        self.purge_cancelled();
        self.view.rebuild(&self.db);
        self.dirty = true;
        self.message("Removed from library  ·  File kept on disk");
        Ok(())
    }
}
