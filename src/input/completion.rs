//! Path candidates are read once per directory, away from the playback loop.
//! Only the final component is filtered while typing.
use crate::library;
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

pub struct Candidate {
    pub name: String,
    pub directory: bool,
    folded: String,
}

impl Candidate {
    fn new(name: String, directory: bool) -> Self {
        let name = if directory { format!("{name}/") } else { name };
        Self {
            folded: name.to_lowercase(),
            name,
            directory,
        }
    }
}

fn scan(dir: &Path) -> io::Result<Vec<Candidate>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)?.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.chars().any(char::is_control) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let folder = kind.is_dir() || (kind.is_symlink() && entry.path().is_dir());
        if folder
            || ((kind.is_file() || kind.is_symlink())
                && (library::is_music(Path::new(&name)) || library::is_playlist(Path::new(&name))))
        {
            entries.push(Candidate::new(name, folder));
        }
    }
    entries.sort_unstable_by(|a, b| b.directory.cmp(&a.directory).then(a.folded.cmp(&b.folded)));
    if dir == Path::new(".") {
        entries.insert(0, Candidate::new("~".into(), true));
    }
    Ok(entries)
}

type Listing = (PathBuf, io::Result<Vec<Candidate>>);

pub struct Completion {
    dir: PathBuf,
    tx: Sender<PathBuf>,
    rx: Receiver<Listing>,
    entries: Vec<Candidate>,
    visible: Vec<usize>,
    start: usize,
    pub cursor: usize,
    pub loading: bool,
    pub error: Option<String>,
    moved: bool,
    pending_tab: bool,
}

impl Completion {
    pub fn new() -> Box<Self> {
        let (tx, requests) = mpsc::channel::<PathBuf>();
        let (results, rx) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(mut dir) = requests.recv() {
                for latest in requests.try_iter() {
                    dir = latest;
                }
                let items = scan(&dir);
                if results.send((dir, items)).is_err() {
                    break;
                }
            }
        });
        let mut state = Box::new(Self {
            dir: PathBuf::new(),
            tx,
            rx,
            entries: vec![],
            visible: vec![],
            start: 0,
            cursor: 0,
            loading: false,
            error: None,
            moved: false,
            pending_tab: false,
        });
        state.update("");
        state
    }

    pub fn len(&self) -> usize {
        self.visible.len()
    }
    pub fn get(&self, index: usize) -> Option<&Candidate> {
        self.visible.get(index).map(|i| &self.entries[*i])
    }
    pub fn suffix<'a>(&self, text: &str, candidate: &'a Candidate) -> Option<&'a str> {
        candidate.name.strip_prefix(&text[self.start..])
    }
    pub fn update(&mut self, text: &str) {
        self.start = text.rfind(std::path::is_separator).map_or(0, |i| i + 1);
        let dir = if self.start == 0 {
            PathBuf::from(".")
        } else {
            library::expand(&text[..self.start])
        };
        self.cursor = 0;
        self.moved = false;
        self.pending_tab = false;
        if self.dir != dir {
            self.dir = dir;
            self.entries.clear();
            self.visible.clear();
            self.error = None;
            self.loading = self.tx.send(self.dir.clone()).is_ok();
        } else {
            self.filter(text);
        }
    }
    fn filter(&mut self, text: &str) {
        let prefix = text[self.start..].to_lowercase();
        self.visible.clear();
        self.visible
            .extend(self.entries.iter().enumerate().filter_map(|(i, item)| {
                (item.folded.starts_with(&prefix)
                    && (!item.name.starts_with('.') || prefix.starts_with('.')))
                .then_some(i)
            }));
    }
    pub fn poll(&mut self, text: &mut String) {
        while let Ok((dir, result)) = self.rx.try_recv() {
            if dir != self.dir {
                continue;
            }
            self.loading = false;
            match result {
                Ok(entries) => {
                    self.entries = entries;
                    self.filter(text);
                }
                Err(err) => self.error = Some(err.to_string()),
            }
            if self.pending_tab {
                self.accept(text, self.cursor);
            }
        }
    }
    pub fn accept(&mut self, text: &mut String, index: usize) {
        if self.loading {
            self.pending_tab = true;
            return;
        }
        if let Some(candidate) = self.get(index) {
            text.truncate(self.start);
            text.push_str(&candidate.name);
            self.update(text);
        }
    }
    // Return false to let the standard input editor handle the key.
    pub fn key(&mut self, key: KeyEvent, text: &mut String) -> bool {
        self.poll(text);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.len();
        match key.code {
            Up | Down | BackTab | Char('n' | 'p') if !matches!(key.code, Char(_)) || ctrl => {
                if len > 0 {
                    let previous = matches!(key.code, Up | BackTab | Char('p'));
                    self.cursor = (self.cursor + if previous { len - 1 } else { 1 }) % len;
                    self.moved = true;
                }
            }
            Tab | Right => self.accept(text, self.cursor),
            Char('w') if ctrl => {
                let rest = text.trim_end_matches(std::path::is_separator);
                text.truncate(rest.rfind(std::path::is_separator).map_or(0, |pos| pos + 1));
                self.update(text);
            }
            Enter
                if self.moved
                    || (!text.is_empty()
                        && !self.loading
                        && len > 0
                        && !library::expand(text).exists()) =>
            {
                let folder = self.get(self.cursor).is_some_and(|c| c.directory);
                self.accept(text, self.cursor);
                return folder;
            }
            _ => return false,
        }
        true
    }
}
