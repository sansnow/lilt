mod actions;
use actions::ACTIONS;
pub(crate) use actions::explicit_command;
use unicode_segmentation::UnicodeSegmentation;
mod completion;
use completion::Completion;
use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use crossterm::event::{
    KeyCode::{self, *},
    KeyEvent, KeyModifiers, MediaKeyCode,
};

use crate::{
    app::{AfterScan, App},
    browser::{Browser, TABS, Tab as View},
    library::{self, Repeat, Visualizer, clean},
    online::{self, Entry, State},
};

pub struct SearchOrigin {
    query: String,
    cursor: usize,
    offset: usize,
    previous: Option<Browser>,
    fullscreen: bool,
}

pub enum Dialog {
    Help(usize),
    Themes(usize),
    Download(Entry),
    Details(PathBuf),
    Confirm(Remove),
    Input(Prompt, String),
    Files(Files),
    Playlists(Vec<PathBuf>, usize),
}

pub enum Remove {
    Playlist(String),
    Track(PathBuf),
    Queue,
}

pub enum Prompt {
    Command(usize),
    Search(Box<SearchOrigin>),
    YouTube,
    Path(Box<Completion>),
    Create(Vec<PathBuf>),
    Rename(String),
    Export(Vec<PathBuf>),
}

impl Prompt {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Command(_) => "Actions",
            Self::Search(_) => "Filter",
            Self::YouTube => "Search YouTube",
            Self::Path(_) => "Add a folder, audio file or M3U",
            Self::Create(_) => "New playlist",
            Self::Rename(_) => "Rename playlist",
            Self::Export(_) => "Export to a new M3U file",
        }
    }
}

pub struct Files {
    pub dir: PathBuf,
    pub entries: Vec<(String, PathBuf)>,
    pub index: usize,
}

impl Files {
    fn read(dir: &Path) -> Result<Self> {
        let dir = dir.canonicalize()?;
        let mut items = fs::read_dir(&dir)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                !p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .starts_with('.')
                    && (p.is_dir() || library::is_music(p) || library::is_playlist(p))
            })
            .map(|p| {
                let label = clean(&p.file_name().unwrap_or_default().to_string_lossy());
                (
                    if p.is_dir() {
                        format!("›  {label}/")
                    } else {
                        format!("♪  {label}")
                    },
                    p,
                )
            })
            .collect::<Vec<_>>();
        items.sort_by_cached_key(|(s, p)| (!p.is_dir(), s.to_lowercase()));
        let mut entries = vec![("＋ Add this folder".into(), dir.clone())];
        if let Some(parent) = dir.parent() {
            entries.push(("↰  ../".into(), parent.into()));
        }
        entries.extend(items);
        Ok(Self {
            dir,
            entries,
            index: 0,
        })
    }
}

fn step(code: KeyCode, cursor: usize, len: usize, page: usize) -> usize {
    match code {
        Char('j') | Down => cursor.saturating_add(1),
        Char('k') | Up => cursor.saturating_sub(1),
        Char('g') | Home => 0,
        Char('G') | End => len,
        PageDown => cursor.saturating_add(page),
        PageUp => cursor.saturating_sub(page),
        _ => cursor,
    }
    .min(len.saturating_sub(1))
}

impl App {
    pub fn cycle_repeat(&mut self) {
        self.db.repeat = match self.db.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
        self.message(format!("Repeat  ·  {:?}", self.db.repeat));
        self.dirty = true;
    }

    fn lyrics_view(&mut self) {
        self.pending_g = false;
        if self.view.tab == View::Lyrics {
            if self.fullscreen {
                self.fullscreen = false;
            } else if let Some((mut view, fullscreen)) = self.before_lyrics.take() {
                view.rebuild(&self.db);
                self.view = view;
                self.fullscreen = fullscreen;
            } else {
                self.view.switch(View::Library, &self.db);
            }
        } else {
            let mut view = crate::browser::Browser::default();
            view.switch(View::Lyrics, &self.db);
            // Preserve the chosen song even if there is no active queue.
            view.lyric_source = self.featured().cloned();
            self.before_lyrics = Some((std::mem::replace(&mut self.view, view), self.fullscreen));
            self.fullscreen = false;
        }
    }

    fn move_cursor(&mut self, code: KeyCode, page: usize) {
        if self.grid() && self.grid_cols > 1 && matches!(code, Up | Down | Char('j' | 'k')) {
            if matches!(code, Up | Char('k')) {
                self.view.cursor = self.view.cursor.saturating_sub(self.grid_cols);
            } else {
                self.view.cursor =
                    (self.view.cursor + self.grid_cols).min(self.view.rows.len().saturating_sub(1));
            }
        } else if self.view.tab == View::Lyrics {
            let row = self
                .view
                .lyric_scroll
                .or_else(|| self.media.lyrics.active(self.db.position))
                .unwrap_or(0);
            self.view.lyric_scroll = Some(step(code, row, self.media.lyrics.lines.len(), page));
        } else {
            self.view.cursor = step(code, self.view.cursor, self.view.rows.len(), page);
        }
    }

    fn set_theme(&mut self, index: usize) {
        self.db.theme = index;
        self.db.theme_name = Some(self.settings.themes[index].0.clone());
        self.dirty = true;
    }

    fn command(&mut self, line: &str) -> Result<()> {
        let line = line.trim_start_matches(':');
        let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
        match cmd.to_ascii_lowercase().as_str() {
            "q" | "quit" => self.quit = true,
            "discord" => self.discord_command(arg)?,
            "random" => self.random_mix()?,
            "clearsearches" => {
                self.db.searches.clear();
                self.view.home.focus = None;
                self.dirty = true;
                self.message("Recent searches cleared");
            }
            "search" if !arg.trim().is_empty() => {
                self.fullscreen = false;
                self.open_search(arg.trim().to_owned());
            }
            "now" | "fullscreen" => self.fullscreen = true,
            name @ ("sphere" | "cube" | "wave" | "spectrum") => {
                self.db.visualizer = match name {
                    "sphere" => Visualizer::Sphere,
                    "cube" => Visualizer::Cube,
                    "wave" => Visualizer::Wave,
                    _ => Visualizer::Spectrum,
                };
                self.fullscreen = true;
                self.db.spectrum = true;
                self.dirty = true;
            }
            "lyrics" if !arg.trim().is_empty() => self.download_lyrics_as(arg)?,
            "lyrics" => self.lyrics_view(),
            "captions" => {
                self.captions = !self.fullscreen || self.expanded_viz || !self.captions;
                self.expanded_viz = false;
                self.fullscreen = true;
            }
            "next" => self.next(false)?,
            "previous" | "prev" | "back" => self.previous()?,
            "play" if !self.player.active || self.player.paused => self.play_pause()?,
            "pause" if self.player.active && !self.player.paused => self.play_pause()?,
            "play" | "pause" => {}
            "playlist" => self.key(KeyEvent::from(Insert))?,
            "repeat" => self.cycle_repeat(),
            "volume" | "vol" => self.volume(
                arg.trim()
                    .trim_end_matches('%')
                    .parse()
                    .context("Use :volume 0–100")?,
            )?,
            "help" => self.dialog = Some(Dialog::Help(0)),
            "theme" | "colorscheme" | "kurotheme" => {
                let arg = arg.trim();
                if arg.is_empty() {
                    self.dialog = Some(Dialog::Themes(self.db.theme));
                } else {
                    let index = self
                        .settings
                        .themes
                        .iter()
                        .position(|(name, _)| name.to_lowercase() == arg.to_lowercase())
                        .context("Unknown theme. Press t to see names")?;
                    self.set_theme(index);
                    self.message(format!("Theme · {}", self.settings.themes[index].0));
                }
            }
            name => {
                let action = ACTIONS
                    .iter()
                    .find(|a| a.name == name)
                    .context("No such action. Try :theme, :help or :q")?;
                let key = action.key.parse::<char>().context("Missing shortcut")?;
                if matches!(key, 'T' | 'V' | 'R' | 'e') {
                    self.fullscreen = false;
                }
                self.key(KeyEvent::from(Char(key)))?;
            }
        }
        Ok(())
    }

    fn submit(&mut self, prompt: &Prompt, value: &str) -> Result<()> {
        let value = value.trim();
        if !matches!(prompt, Prompt::Search(_)) && value.is_empty() {
            bail!("Enter a value first");
        }
        match prompt {
            Prompt::Command(_) => self.command(value)?,
            Prompt::YouTube => {
                self.search.start(value)?;
                self.remember_search(value, true);
            }
            Prompt::Search(_) => {
                if self.view.tab == View::Library {
                    self.remember_search(value, false);
                }
                self.view.filter(value.to_owned(), &self.db);
            }
            Prompt::Path(_) => {
                let path = library::expand(value);
                if !path.exists() {
                    bail!("Path does not exist");
                }
                self.scan(vec![path], AfterScan::Add)?;
            }
            Prompt::Create(paths) => {
                if self.db.playlists.contains_key(value) {
                    bail!("A playlist with this name already exists");
                }
                self.db.playlists.insert(value.into(), paths.clone());
                self.message(format!("Created {value}  ·  {} tracks", paths.len()));
                self.dirty = true;
                self.view.rebuild(&self.db);
            }
            Prompt::Rename(old) => {
                if old == value {
                    return Ok(());
                }
                if self.db.playlists.contains_key(value) {
                    bail!("Name already in use");
                }
                let paths = self
                    .db
                    .playlists
                    .remove(old)
                    .context("Playlist no longer exists")?;
                self.db.playlists.insert(value.into(), paths);
                for job in &mut self.db.jobs {
                    job.update_playlist(old, Some(value));
                }
                if self.view.group.is_some() {
                    self.view.group = Some(value.into());
                }
                self.dirty = true;
                self.view.rebuild(&self.db);
            }
            Prompt::Export(paths) => {
                let mut path = library::expand(value);
                if !library::is_playlist(&path) {
                    path.set_extension("m3u8");
                }
                library::export_m3u(&path, paths)?;
                self.message(format!("Exported {}", path.display()));
            }
        }
        Ok(())
    }

    pub fn paste(&mut self, text: &str) {
        if matches!(self.dialog, Some(Dialog::Files(_))) {
            self.dialog = Some(Dialog::Input(
                Prompt::Path(Completion::new()),
                String::new(),
            ));
        }
        if let Some(Dialog::Input(prompt, s)) = self.dialog.as_mut() {
            s.push_str(&clean(text));
            if let Prompt::Command(index) = prompt {
                *index = 0;
                self.notice = None;
            }
            if let Prompt::Path(state) = prompt {
                self.notice = None;
                state.update(s);
            }
            if matches!(prompt, Prompt::Search(_)) {
                self.view.filter(s.clone(), &self.db);
            }
        }
    }

    fn modal_key(&mut self, mut dialog: Dialog, key: KeyEvent) -> Result<()> {
        let code = key.code;
        if code == Esc {
            if let Dialog::Input(Prompt::Search(old), _) = dialog {
                self.fullscreen = old.fullscreen;
                if let Some(mut view) = old.previous {
                    view.rebuild(&self.db);
                    self.view = view;
                } else {
                    self.view.filter(old.query, &self.db);
                    self.view.cursor = old.cursor.min(self.view.rows.len().saturating_sub(1));
                    self.view.offset = old.offset.min(self.view.cursor);
                }
            }
            return Ok(());
        }
        match &mut dialog {
            Dialog::Input(prompt, text) => {
                if let Prompt::Command(index) = prompt
                    && self.action_key(key, text, index)
                {
                    self.dialog = Some(dialog);
                    return Ok(());
                }
                if let Prompt::Path(state) = prompt
                    && state.key(key, text)
                {
                    self.dialog = Some(dialog);
                    return Ok(());
                }
                if matches!(prompt, Prompt::Search(_)) {
                    match code {
                        Left | Right if self.grid() => {
                            self.key(KeyEvent::from(code))?;
                            self.dialog = Some(dialog);
                            return Ok(());
                        }
                        Down | Up | PageUp | PageDown => {
                            self.move_cursor(code, self.page_size);
                            self.dialog = Some(dialog);
                            return Ok(());
                        }
                        Enter if !self.view.rows.is_empty() => {
                            if self.view.tab == View::Library {
                                self.remember_search(text, false);
                            }
                            return self.key(KeyEvent::from(Enter));
                        }
                        Enter => {
                            self.dialog = Some(dialog);
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                match code {
                    Enter => {
                        if let Err(e) = self.submit(prompt, text) {
                            self.dialog = Some(dialog);
                            return Err(e);
                        }
                        return Ok(());
                    }
                    Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
                    Char(c)
                        if !c.is_control() && !key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        text.push(c)
                    }
                    Backspace => {
                        if let Some((i, _)) = text.grapheme_indices(true).next_back() {
                            text.truncate(i);
                        }
                    }
                    _ => {}
                }
                if matches!(prompt, Prompt::Search(_)) {
                    self.view.filter(text.clone(), &self.db);
                }
                if let Prompt::Path(state) = prompt {
                    state.update(text);
                }
            }
            Dialog::Themes(index) => {
                if code == Enter {
                    self.set_theme(*index);
                    return Ok(());
                }
                if code == Char('q') {
                    return Ok(());
                }
                if code == Char('t') {
                    *index = (*index + 1) % self.settings.themes.len();
                } else {
                    *index = step(code, *index, self.settings.themes.len(), self.page_size);
                }
            }
            Dialog::Download(entry) => {
                if matches!(code, Char('y' | 'Y') | Enter) {
                    let items = self
                        .search
                        .opened
                        .as_ref()
                        .filter(|(e, r)| e.id == entry.id && !r.loading() && r.error.is_none())
                        .map_or_else(Vec::new, |(_, r)| r.entries.clone());
                    self.transfers.cursor =
                        online::enqueue_playlist(&mut self.db, entry.clone(), items);
                    self.transfers.installed = false;
                    self.view.switch(View::Downloads, &self.db);
                    self.dirty = true;
                }
                return Ok(());
            }
            Dialog::Confirm(action) => {
                if matches!(code, Char('y' | 'Y')) {
                    match action {
                        Remove::Track(p) => self.forget(p)?,
                        Remove::Queue => self.clear_queue()?,
                        Remove::Playlist(name) => {
                            self.db.playlists.remove(name);
                            for job in &mut self.db.jobs {
                                job.update_playlist(name, None);
                            }
                            self.purge_cancelled();
                            self.view.switch(View::Playlists, &self.db);
                            self.dirty = true;
                        }
                    }
                }
                return Ok(());
            }
            Dialog::Help(scroll) => match code {
                Char('j') | Down | PageDown => {
                    *scroll = scroll.saturating_add(1).min(crate::ui::HELP_LEN - 1)
                }
                Char('k') | Up | PageUp => *scroll = scroll.saturating_sub(1),
                _ => return Ok(()),
            },
            Dialog::Details(_) => return Ok(()),
            Dialog::Files(files) => {
                let path = files.entries[files.index].1.clone();
                match code {
                    Char('q') => return Ok(()),
                    Char('/') => {
                        self.dialog = Some(Dialog::Input(
                            Prompt::Path(Completion::new()),
                            String::new(),
                        ));
                        return Ok(());
                    }
                    Backspace | Left => {
                        if let Some(parent) = files.dir.parent() {
                            *files = Files::read(parent)?;
                        }
                    }
                    Enter | Right if files.index != 0 && path.is_dir() => {
                        *files = Files::read(&path)?
                    }
                    Enter | Char(' ') => {
                        self.scan(vec![path], AfterScan::Add)?;
                        return Ok(());
                    }
                    _ => files.index = step(code, files.index, files.entries.len(), self.page_size),
                }
                self.picker_dir = files.dir.clone();
            }
            Dialog::Playlists(paths, index) => match code {
                Char('q') => return Ok(()),
                Enter if *index > 0 => {
                    let (name, list) = self
                        .db
                        .playlists
                        .iter_mut()
                        .nth(*index - 1)
                        .context("Playlist removed")?;
                    list.extend(paths.iter().cloned());
                    let note = format!("Added {} to {name}", paths.len());
                    self.message(note);
                    self.view.rebuild(&self.db);
                    self.dirty = true;
                    return Ok(());
                }
                Enter | Char('N' | 'n') => {
                    self.dialog = Some(Dialog::Input(
                        Prompt::Create(std::mem::take(paths)),
                        String::new(),
                    ));
                    return Ok(());
                }
                _ => *index = step(code, *index, self.db.playlists.len() + 1, self.page_size),
            },
        }
        self.dialog = Some(dialog);
        Ok(())
    }

    fn remove(&mut self) -> Result<()> {
        self.require_editable()?;
        let row = self
            .view
            .selected()
            .context("Select a track or playlist first")?;
        match self.view.tab {
            View::Queue => self.remove_queue(row.source)?,
            View::Liked => self.like()?,
            View::Playlists => {
                if let Some(name) = &self.view.group {
                    self.db
                        .playlists
                        .get_mut(name)
                        .context("Playlist no longer exists")?
                        .remove(row.source);
                    self.view.rebuild(&self.db);
                    self.dirty = true;
                } else if let Some(name) = &row.name {
                    self.dialog = Some(Dialog::Confirm(Remove::Playlist(name.clone())));
                }
            }
            _ if row.name.is_none() => {
                self.dialog = Some(Dialog::Confirm(Remove::Track(row.paths[0].clone())));
            }
            _ => bail!("Open this group to remove a song"),
        }
        Ok(())
    }

    fn download(&mut self, entry: Entry) -> Result<()> {
        if entry.playlist {
            self.dialog = Some(Dialog::Download(entry));
            return Ok(());
        }
        let index = online::enqueue(&mut self.db, entry);
        self.transfers.cursor = index;
        self.transfers.installed = false;
        self.dirty = true;
        self.message(format!(
            "{}  ·  {}   D  Downloads",
            self.db.jobs[index].label(),
            self.db.jobs[index].entry.title
        ));
        Ok(())
    }

    fn online_key(&mut self, code: KeyCode, page: usize) -> Result<bool> {
        let navigation = matches!(
            code,
            Char('j' | 'k' | 'g' | 'G') | Up | Down | PageUp | PageDown | Home | End
        );
        if self.view.tab == View::YouTube {
            match code {
                Char('/') => self.dialog = Some(Dialog::Input(Prompt::YouTube, String::new())),
                Esc | Backspace if self.search.opened.is_some() => self.search.opened = None,
                Left | Right if self.search.opened.is_none() => {
                    self.search.in_lists = code == Right
                }
                Char('d' | 'A') | Enter => {
                    if code == Char('A')
                        && let Some((list, _)) = &self.search.opened
                    {
                        self.download(list.clone())?;
                    } else if let Some(item) = self.search.current().selected().cloned() {
                        if code == Enter {
                            if item.playlist {
                                self.search.open(item)?;
                            } else {
                                self.stream(item)?;
                            }
                        } else {
                            self.download(item)?;
                        }
                    } else if !self.search.current().loading() {
                        self.dialog = Some(Dialog::Input(Prompt::YouTube, String::new()));
                    }
                }
                _ if navigation => {
                    let panel = self.search.current();
                    panel.cursor = step(code, panel.cursor, panel.entries.len(), page);
                }
                _ => return Ok(false),
            }
            return Ok(true);
        }
        if self.view.tab == View::Downloads {
            if matches!(code, Left | Right) {
                self.transfers.installed = code == Right;
                return Ok(true);
            }
            if self.transfers.installed {
                return Ok(false);
            }
            let i = self.transfers.cursor;
            match code {
                _ if navigation => self.transfers.cursor = step(code, i, self.db.jobs.len(), page),
                Char('P') => {
                    self.transfers.toggle(&mut self.db, i)?;
                    self.dirty = true;
                }
                Char('x') => {
                    self.transfers.change(&mut self.db, i, State::Cancelled)?;
                    self.purge_cancelled();
                    self.dirty = true;
                }
                Enter => {
                    let Some(job) = self.db.jobs.get(i) else {
                        self.view.switch(View::YouTube, &self.db);
                        return Ok(true);
                    };
                    match &job.state {
                        State::Installed(path) => {
                            if !self.db.tracks.contains_key(path) || !path.is_file() {
                                self.transfers.change(&mut self.db, i, State::Queued)?;
                                self.dirty = true;
                                return Ok(true);
                            }
                            self.replace_queue(vec![path.clone()], 0)?;
                        }
                        State::Playlist(name, _) => {
                            let name = name.clone();
                            self.view.switch(View::Playlists, &self.db);
                            self.view.open(name, &self.db);
                        }
                        _ => {
                            self.transfers.toggle(&mut self.db, i)?;
                            self.dirty = true;
                        }
                    }
                }
                Char('/') => {
                    self.transfers.installed = true;
                    return Ok(false);
                }
                Char('d' | 'e' | 'E' | 'L' | 'i' | 'S') | Delete => {
                    self.message("→  Show installed music")
                }
                _ => return Ok(false),
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn open_search(&mut self, query: String) {
        let from_home = self.view.tab == View::Home;
        self.view.switch(View::Library, &self.db);
        self.view.from_home = from_home;
        self.remember_search(&query, false);
        self.view.filter(query, &self.db);
    }

    pub fn open_home_link(&mut self, col: usize, index: usize) -> Result<()> {
        if col == 0 {
            if self.db.searches.is_empty() {
                if let Some(key) = ['/', 'a', 'y'].get(index) {
                    return self.key(KeyEvent::from(Char(*key)));
                }
            } else if let Some(search) = self.db.searches.get(index).cloned() {
                if search.youtube {
                    self.search.start(&search.query)?;
                    self.remember_search(&search.query, true);
                    self.view.switch(View::YouTube, &self.db);
                    self.view.from_home = true;
                } else {
                    self.open_search(search.query);
                }
            }
        } else if let Some((artist, _)) = self.view.home.artists.get(index).cloned() {
            self.view.switch(View::Artists, &self.db);
            self.view.open(artist, &self.db);
            self.view.from_home = true;
        }
        Ok(())
    }

    fn home_key(&mut self, code: KeyCode) -> Result<bool> {
        let home = &mut self.view.home;
        let lengths = home.lengths(&self.db);
        match (home.focus, code) {
            (Some((col, i)), Enter) => self.open_home_link(col, i)?,
            (Some((col, i)), Up | Char('k')) => home.focus = i.checked_sub(1).map(|row| (col, row)),
            (Some((col, i)), Down | Char('j')) => {
                home.focus = Some((col, (i + 1).min(lengths[col].saturating_sub(1))))
            }
            (Some((_, i)), Left | Right) => {
                let col = usize::from(code == Right);
                if lengths[col] > 0 {
                    home.focus = Some((col, i.min(lengths[col] - 1)));
                }
            }
            (Some(_), Esc | Backspace) => home.focus = None,
            (_, Home | End | Char('G') | PageUp | PageDown) => {
                home.focus = None;
                self.view.cursor =
                    step(code, self.view.cursor, self.view.rows.len(), self.page_size);
            }
            (None, Down | Char('j')) if home.visible > 0 => {
                let right =
                    self.view.cursor.saturating_sub(self.view.offset) * 2 + 1 > self.page_size;
                home.focus = Some((usize::from(right && lengths[1] > 0), 0));
            }
            (None, Left | Right | Char('j' | 'k') | Down | Up) => {
                let direction = if matches!(code, Left | Up | Char('k')) {
                    Up
                } else {
                    Down
                };
                self.view.cursor = step(
                    direction,
                    self.view.cursor,
                    self.view.rows.len(),
                    self.page_size,
                );
            }
            (_, Char('V' | 'T')) => {
                self.view.switch(View::Library, &self.db);
                return Ok(false);
            }
            (Some(_), Char('d' | 'e' | 'E' | 'L' | 'i') | Delete | Insert) => {
                self.message("Enter to open · Esc for tracks");
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn key(&mut self, mut key: KeyEvent) -> Result<()> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code == Char('c') && ctrl {
            self.quit = true;
            return Ok(());
        }
        self.notice = None;
        // Text entry always receives literal characters, including h/j/k/l and g.
        if let Some(dialog) = self.dialog.take() {
            if !matches!(dialog, Dialog::Input(..)) {
                key.code = match key.code {
                    Char('h') if matches!(dialog, Dialog::Files(_)) => Left,
                    Char('h') => Esc,
                    Char('l')
                        if matches!(
                            dialog,
                            Dialog::Files(_) | Dialog::Themes(_) | Dialog::Playlists(..)
                        ) =>
                    {
                        Enter
                    }
                    Char('d' | 'f') if ctrl => PageDown,
                    Char('u' | 'b') if ctrl => PageUp,
                    other => other,
                };
            }
            return self.modal_key(dialog, key);
        }
        if key.code == Char(':') || (ctrl && key.code == Char('k')) {
            self.pending_g = false;
            self.dialog = Some(Dialog::Input(Prompt::Command(0), String::new()));
            return Ok(());
        }
        if key.code == Esc
            && self.view.tab == View::YouTube
            && !self.fullscreen
            && self
                .resolver
                .as_ref()
                .is_some_and(|job| job.selection.is_some())
        {
            return self.cancel_selection();
        }
        let was_fullscreen = self.fullscreen;
        // Global shortcuts are handled after text inputs but before view-specific navigation.
        if matches!((ctrl, key.code), (true, Char('l')) | (false, Char('9'))) {
            self.lyrics_view();
            return Ok(());
        }
        if ctrl {
            match key.code {
                Left => return self.previous(),
                Right => return self.next(false),
                Char('p') => return self.key(KeyEvent::from(Insert)),
                Char('r') => return self.random_mix(),
                _ => {}
            }
        } else if key.code == Char('Q') {
            key.code = Char('8');
        }
        if !ctrl && key.code == Char('H') {
            self.pending_g = false;
            self.fullscreen = false;
            self.visit(View::Home);
            return Ok(());
        }
        if !ctrl && !self.pending_g && matches!(key.code, Char('f') | F(11)) {
            self.fullscreen = !self.fullscreen;
            return Ok(());
        }
        if !ctrl && key.code == Char('C') {
            return self.discord_command("toggle");
        }
        if !ctrl
            && (key.code == Char('O')
                || (key.code == Char('o') && key.modifiers.contains(KeyModifiers::SHIFT)))
        {
            self.pending_g = false;
            return self.mix_next();
        }
        if !ctrl && key.code == Char('o') {
            self.pending_g = false;
            return self.random_mix();
        }
        if !ctrl && key.code == Char('d') && (self.fullscreen || self.view.tab == View::Lyrics) {
            return self.download_lyrics();
        }
        if !ctrl && key.code == Char('Y') {
            let track = self
                .featured()
                .and_then(|p| self.db.track(p))
                .context("Choose a song first")?;
            let title = library::display_title(track);
            let artist = library::display_artist(track);
            let query = if artist == "Unknown artist" {
                title.to_owned()
            } else {
                format!("{artist} {title}")
            };
            self.search.start(&query)?;
            self.fullscreen = false;
            self.visit(View::YouTube);
            return Ok(());
        }
        if self.fullscreen && !ctrl {
            if let Char(c @ ('B' | 'N' | 'R' | 'S')) = key.code {
                key.code = Char(c.to_ascii_lowercase());
            }
            match key.code {
                Esc | Backspace => {
                    self.fullscreen = false;
                    return Ok(());
                }
                Char('h') | Left => return self.seek(self.db.position - 5.),
                Char('l') | Right => return self.seek(self.db.position + 5.),
                Char('j') | Down => return self.volume(self.db.volume.saturating_sub(5)),
                Char('k') | Up => return self.volume(self.db.volume + 5),
                Enter => return self.play_pause(),
                Char('r') => {
                    self.cycle_repeat();
                    return Ok(());
                }
                Char('c') => return self.command("captions"),
                PageUp | PageDown if self.captions && !self.expanded_viz => {
                    let lyrics = &self.media.lyrics;
                    let current = if lyrics.synced {
                        lyrics.active(self.visual_time())
                    } else {
                        Some(self.caption_line)
                    };
                    let next = match current {
                        None => 0,
                        Some(i) if key.code == PageUp => i.saturating_sub(1),
                        Some(i) => i + 1,
                    };
                    return self.select_caption(next);
                }
                Char('w') => {
                    self.db.visualizer = self.db.visualizer.next();
                    self.db.spectrum = true;
                    self.dirty = true;
                    return Ok(());
                }
                Char('W') => {
                    self.expanded_viz = !self.expanded_viz;
                    self.db.spectrum = true;
                    self.dirty = true;
                    return Ok(());
                }
                Char('M') => {
                    if self.monitor.take().is_some() {
                        self.message("Visualizer · Song audio");
                    } else {
                        self.monitor = Some(Box::new(
                            crate::media::Monitor::start()
                                .context("Cannot monitor output · Install parec")?,
                        ));
                        self.db.spectrum = true;
                        self.message("Visualizer · Desktop output including games   M  Song only");
                    }
                    return Ok(());
                }
                Char('i') => {
                    let path = self.featured().context("No song selected")?;
                    self.dialog = Some(Dialog::Details(path.clone()));
                    return Ok(());
                }
                Char('1'..='9' | 'y' | 'D' | 'a' | 'F' | '/') | KeyCode::Tab | BackTab => {
                    self.fullscreen = false
                }
                Char(
                    ' ' | ':' | '?' | 't' | 'm' | 'b' | 'n' | 's' | 'X' | 'L' | 'p' | 'v' | 'z'
                    | 'q' | '+' | '-' | '=' | '_' | '[' | ']',
                )
                | F(1)
                | Insert
                | Char('P')
                | Media(_) => {}
                _ => return Ok(()),
            }
        }
        let mut page = self.page_size;
        if std::mem::take(&mut self.pending_g) {
            key.code = match key.code {
                Char('g') => Home,
                Char('t') => KeyCode::Tab,
                Char('T') => BackTab,
                Esc => return Ok(()),
                code => code,
            };
        } else if key.code == Char('g') && !ctrl {
            self.pending_g = true;
            self.message("g  ·  gg First    gt Next view    gT Previous view");
            return Ok(());
        }
        if ctrl {
            if matches!(key.code, Char('u' | 'd')) {
                // Keep vertical grid jumps in the same column.
                let cols = if self.grid() {
                    self.grid_cols.max(1)
                } else {
                    1
                };
                page = (page / cols / 2).max(1) * cols;
            }
            key.code = match key.code {
                Char('u' | 'b') => PageUp,
                Char('d' | 'f') => PageDown,
                _ => return Ok(()),
            };
        }
        if let Char(c @ ('h' | 'l')) = key.code {
            let left = c == 'h';
            key.code = match self.view.tab {
                View::Lyrics => {
                    if left {
                        Left
                    } else {
                        Right
                    }
                }
                View::YouTube if self.search.opened.is_some() => {
                    if !left {
                        return Ok(());
                    }
                    Esc
                }
                _ if matches!(self.view.tab, View::Downloads | View::YouTube | View::Home)
                    || self.grid() =>
                {
                    if left {
                        Left
                    } else {
                        Right
                    }
                }
                _ if left => Esc,
                _ => Enter,
            };
        }
        if !self.fullscreen && self.view.tab == View::Home && self.home_key(key.code)? {
            return Ok(());
        }
        if !self.fullscreen && self.online_key(key.code, page)? {
            return Ok(());
        }
        match key.code {
            Char('T') if self.view.tab != View::Lyrics => {
                self.db.thumbnails = !self.thumbnails();
                if self.grid() {
                    self.db.grid = false;
                }
                if self.db.thumbnails {
                    self.db.show_art = true;
                }
                self.view.offset = 0;
                self.dirty = true;
            }
            Char('0' | '$') if self.grid() => {
                let cols = self.grid_cols.max(1);
                let start = self.view.cursor / cols * cols;
                self.view.cursor = if key.code == Char('0') {
                    start
                } else {
                    (start + cols - 1).min(self.view.rows.len().saturating_sub(1))
                };
            }
            Char('y') => {
                self.visit(View::YouTube);
                if self.search.query.is_empty() {
                    self.dialog = Some(Dialog::Input(Prompt::YouTube, String::new()));
                }
            }
            Char('D') => self.visit(View::Downloads),
            Char('V')
                if !matches!(
                    self.view.tab,
                    View::Queue | View::YouTube | View::Downloads | View::Lyrics
                ) =>
            {
                self.db.grid = !self.grid();
                if self.db.grid {
                    self.db.show_art = true;
                }
                self.view.offset = 0;
                self.dirty = true;
            }
            Char('q') => self.quit = true,
            Char('?') | F(1) => self.dialog = Some(Dialog::Help(0)),
            Char('a') => {
                self.dialog = Some(Dialog::Files(
                    Files::read(&self.picker_dir)
                        .or_else(|_| Files::read(&library::expand("~")))?,
                ));
            }
            Char('R') => self.refresh(AfterScan::Refresh)?,
            Char('1'..='9') => {
                if let Char(c) = key.code {
                    self.visit(TABS[c as usize - '1' as usize]);
                }
            }
            KeyCode::Tab | BackTab => {
                let step = if key.code == BackTab {
                    TABS.len() - 1
                } else {
                    1
                };
                let tab = TABS[(self.view.tab.index() + step) % TABS.len()];
                if tab == View::Lyrics {
                    self.lyrics_view();
                } else {
                    self.visit(tab);
                }
            }
            Char('/' | 'F') => {
                let from_home = self.view.tab == View::Home;
                let global = key.code == Char('F')
                    || self.view.tab == View::Lyrics
                    || (self.view.tab == View::Downloads && !self.transfers.installed)
                    || from_home
                    || was_fullscreen;
                let previous = global.then(|| std::mem::take(&mut self.view));
                if global {
                    self.view.switch(View::Library, &self.db);
                    self.view.from_home = from_home;
                }
                let origin = SearchOrigin {
                    query: self.view.query.clone(),
                    cursor: self.view.cursor,
                    offset: self.view.offset,
                    previous,
                    fullscreen: was_fullscreen,
                };
                self.dialog = Some(Dialog::Input(
                    Prompt::Search(Box::new(origin)),
                    self.view.query.clone(),
                ));
            }
            Esc | Backspace => {
                if self.view.tab == View::Lyrics {
                    if self.view.lyric_scroll.take().is_none() {
                        self.lyrics_view();
                    }
                } else if self.view.from_home
                    && (self.view.group.is_none() || self.view.query.is_empty())
                {
                    self.view.switch(View::Home, &self.db);
                } else {
                    self.view.back(&self.db);
                }
            }
            Enter if self.view.tab == View::Lyrics => {
                if self.featured().is_none() {
                    return self.key(KeyEvent::from(Char('a')));
                }
                if self.media.lyrics.lines.is_empty() {
                    return self.download_lyrics();
                }
                if self.view.lyric_scroll.is_none() {
                    return self.play_pause();
                }
                if let Some(index) = self.view.lyric_scroll
                    && self.media.lyrics.synced
                    && let Some((t, _)) = self.media.lyrics.lines.get(index)
                {
                    self.seek(*t)?;
                }
                self.view.lyric_scroll = None;
            }
            Enter if self.view.grouped() => {
                if let Some(name) = self.view.selected().and_then(|r| r.name.clone()) {
                    self.view.open(name, &self.db);
                }
            }
            Enter if self.db.tracks.is_empty() && self.view.rows.is_empty() => {
                return self.key(KeyEvent::from(Char('a')));
            }
            Enter | Char('A') => self.play_selection()?,
            Char(' ') | Media(MediaKeyCode::PlayPause) => self.play_pause()?,
            Char('n') | Media(MediaKeyCode::TrackNext) => self.next(false)?,
            Char('b' | 'p') | Media(MediaKeyCode::TrackPrevious) => self.previous()?,
            Left | Right if self.grid() => {
                self.view.cursor = step(
                    if key.code == Left { Up } else { Down },
                    self.view.cursor,
                    self.view.rows.len(),
                    self.page_size,
                )
            }
            Left | Char('[') => self.seek(self.db.position - 5.)?,
            Right | Char(']') => self.seek(self.db.position + 5.)?,
            Char('+' | '=') => self.volume(self.db.volume + 5)?,
            Char('-' | '_') => self.volume(self.db.volume.saturating_sub(5))?,
            Char('m') => self.player.mute()?,
            Char('s') => self.shuffle(),
            Char('r') => self.cycle_repeat(),
            Char('e' | 'E') => self.enqueue(key.code == Char('E'))?,
            Char('L') => self.like()?,
            Char('S') => self.sort()?,
            Char('J' | 'K') => self.reorder(if key.code == Char('J') { 1 } else { -1 })?,
            Char('d') | Delete => self.remove()?,
            Char('X') => self.stop()?,
            Char('c') => self.dialog = Some(Dialog::Confirm(Remove::Queue)),
            Char('N') => self.dialog = Some(Dialog::Input(Prompt::Create(vec![]), String::new())),
            Insert | Char('P') => {
                let paths = if key.code == Char('P') {
                    self.db.queue.clone()
                } else {
                    self.selected_paths()
                };
                if paths.is_empty() {
                    bail!("No music to add");
                }
                self.dialog = Some(Dialog::Playlists(paths, 0));
            }
            Char('w') if self.view.tab == View::Playlists => {
                self.require_editable()?;
                let name = self
                    .view
                    .group
                    .clone()
                    .or_else(|| self.view.selected()?.name.clone())
                    .context("Select a playlist")?;
                self.dialog = Some(Dialog::Input(Prompt::Rename(name.clone()), name));
            }
            Char('x') => {
                let paths = if self.view.grouped() {
                    self.selected_paths()
                } else {
                    self.view.all()
                };
                if paths.is_empty() {
                    bail!("No tracks to export");
                }
                self.dialog = Some(Dialog::Input(Prompt::Export(paths), String::new()));
            }
            Char('i') => {
                let path = self
                    .view
                    .track()
                    .or_else(|| self.featured())
                    .context("No track selected")?;
                self.dialog = Some(Dialog::Details(path.clone()));
            }
            Char('z') => {
                self.db.show_art = !self.db.show_art;
                self.dirty = true;
            }
            Char('v') => {
                self.db.spectrum = !self.db.spectrum;
                self.dirty = true;
            }
            Char('t') => {
                self.dialog = Some(Dialog::Themes(self.db.theme % self.settings.themes.len()))
            }
            Char('j' | 'k' | 'g' | 'G') | Up | Down | PageUp | PageDown | Home | End => {
                self.move_cursor(key.code, page)
            }
            _ => {}
        }
        Ok(())
    }
}
