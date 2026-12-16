use super::{
    Entry, Results,
    process::{Process, command},
    valid_id,
};
use crate::library::{self, Library};
use anyhow::{Context, Result, bail};
use lofty::{mpeg::MpegFile, prelude::*};
#[cfg(unix)]
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum State {
    Queued,
    Paused,
    Failed(String),
    Cancelled,
    Installed(PathBuf),
    Playlist(String, usize),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub entry: Entry,
    pub state: State,
    // A single file can belong to multiple collections. Indices reflect source order.
    lists: Vec<(String, usize)>,
    #[serde(skip)]
    pub progress: String,
}

impl Job {
    fn new(entry: Entry) -> Self {
        Self {
            entry,
            state: State::Queued,
            lists: vec![],
            progress: String::new(),
        }
    }
    pub fn label(&self) -> String {
        match &self.state {
            State::Queued if !self.progress.is_empty() => self.progress.clone(),
            State::Queued => "Queued".into(),
            State::Paused => "Paused".into(),
            State::Failed(_) => "Failed".into(),
            State::Cancelled => "Cancelled".into(),
            State::Installed(_) => "Installed".into(),
            State::Playlist(_, n) => format!("{n} tracks"),
        }
    }
    pub fn path(&self) -> Option<&PathBuf> {
        if let State::Installed(path) = &self.state {
            Some(path)
        } else {
            None
        }
    }

    pub fn update_playlist(&mut self, old: &str, new: Option<&str>) {
        if let State::Playlist(name, _) = &mut self.state
            && name == old
        {
            if let Some(new) = new {
                *name = new.into();
            } else {
                self.state = State::Cancelled;
            }
        }
        self.lists.retain_mut(|(name, _)| {
            if name != old {
                return true;
            }
            if let Some(new) = new {
                *name = new.into();
            }
            new.is_some()
        });
    }

    pub fn installed_count(&self, jobs: &[Job]) -> usize {
        let State::Playlist(name, _) = &self.state else {
            return 0;
        };
        jobs.iter()
            .filter(|j| j.path().is_some() && j.lists.iter().any(|(n, _)| n == name))
            .count()
    }
}

pub fn enqueue(db: &mut Library, entry: Entry) -> usize {
    if let Some(i) = db
        .jobs
        .iter()
        .position(|j| j.entry.id == entry.id && j.entry.playlist == entry.playlist)
    {
        let job = &mut db.jobs[i];
        if matches!(
            job.state,
            State::Failed(_) | State::Paused | State::Cancelled
        ) || job
            .path()
            .is_some_and(|p| !p.is_file() || !db.tracks.contains_key(p))
        {
            job.state = State::Queued;
            job.progress.clear();
        }
        return i;
    }
    db.jobs.push(Job::new(entry));
    db.jobs.len() - 1
}

pub fn enqueue_playlist(db: &mut Library, entry: Entry, items: Vec<Entry>) -> usize {
    let index = enqueue(db, entry);
    if let State::Playlist(name, _) = db.jobs[index].state.clone() {
        for job in &mut db.jobs {
            if job.lists.iter().any(|(n, _)| n == &name)
                && job.state != State::Queued
                && !job
                    .path()
                    .is_some_and(|p| p.is_file() && db.tracks.contains_key(p))
            {
                job.state = State::Queued;
                job.progress.clear();
            }
        }
    } else if !items.is_empty() && db.jobs[index].progress.is_empty() {
        expand(db, index, items);
    }
    index
}

fn expand(db: &mut Library, index: usize, items: Vec<Entry>) {
    if db.jobs[index].entry.cover_video.is_none() {
        db.jobs[index].entry.cover_video = items.first().map(|item| item.id.clone());
    }
    let title = db.jobs[index].entry.title.clone();
    let mut name = title.clone();
    for i in 2.. {
        if !db.playlists.contains_key(&name) {
            break;
        }
        name = format!("{title} ({i})");
    }
    let mut list = Vec::new();
    let mut seen = HashSet::new();
    let mut existing: HashMap<String, usize> = db
        .jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| !j.entry.playlist)
        .map(|(i, j)| (j.entry.id.clone(), i))
        .collect();
    for (pos, item) in items.into_iter().enumerate() {
        if item.playlist || !seen.insert(item.id.clone()) {
            continue;
        }
        let i = *existing.entry(item.id.clone()).or_insert_with(|| {
            db.jobs.push(Job::new(item));
            db.jobs.len() - 1
        });
        let job = &mut db.jobs[i];
        job.lists.push((name.clone(), pos + 1));
        if let Some(p) = job.path()
            && db.tracks.contains_key(p)
            && p.is_file()
        {
            list.push(p.clone());
        } else if !matches!(job.state, State::Queued | State::Paused) {
            job.state = State::Queued;
            job.progress.clear();
        }
    }
    db.playlists.insert(name.clone(), list);
    db.jobs[index].state = State::Playlist(name, seen.len());
}

fn attach(db: &mut Library, index: usize, path: PathBuf) {
    let job = &mut db.jobs[index];
    job.state = State::Installed(path.clone());
    job.progress.clear();
    if let Some(t) = db.tracks.get(&path) {
        job.entry.artist.clone_from(&t.artist);
        job.entry.duration = t.seconds.round() as u32;
    }
    // Two workers may finish in either order. Insert before the next completed
    // member, keeping unrelated edits in the user's playlist intact.
    for (name, pos) in &db.jobs[index].lists {
        let Some(list) = db.playlists.get_mut(name) else {
            continue;
        };
        if list.contains(&path) {
            continue;
        }
        let next = db
            .jobs
            .iter()
            .filter_map(|j| {
                let (_, p) = j.lists.iter().find(|(n, p)| n == name && p > pos)?;
                Some((*p, j.path()?))
            })
            .min_by_key(|(n, _)| *n);
        let at = next
            .and_then(|(_, p)| list.iter().position(|s| s == p))
            .unwrap_or(list.len());
        list.insert(at, path.clone());
    }
}

fn target(job: &Job, folder: &Path) -> PathBuf {
    let name = crate::library::clean(&job.entry.title).replace(['/', '\\'], "-");
    #[cfg(windows)]
    let name = name.replace(['<', '>', ':', '"', '|', '?', '*'], "-");
    let mut trimmed = String::new();
    for ch in name.trim_start_matches('.').chars() {
        if trimmed.len() + ch.len_utf8() > 170 {
            break;
        }
        trimmed.push(ch);
    }
    folder.join(format!("{} [{}].mp3", trimmed.trim(), job.entry.id))
}

#[cfg(unix)]
fn publish_audio(src: &Path, dest: &Path) -> std::io::Result<()> {
    Ok(renameat_with(CWD, src, CWD, dest, RenameFlags::NOREPLACE)?)
}

#[cfg(windows)]
fn publish_audio(src: &Path, dest: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let (src, dest) = (wide(src), wide(dest));
    // SAFETY: both paths are live NUL-terminated buffers. MoveFileW refuses
    // to replace the destination, including when another writer wins a race.
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(src.as_ptr(), dest.as_ptr()) }
        == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn download(job: &Job, work: &Path) -> Result<Process> {
    fs::create_dir_all(work)?;
    // A paused FFmpeg run can leave a truncated output. Keep the resumable
    // source and .part files, but never let yt-dlp accept that MP3 on retry.
    if let Err(err) = fs::remove_file(work.join("source.mp3"))
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return Err(err.into());
    }
    let mut cmd = command();
    cmd.current_dir(work)
        .args(["--no-playlist", "--no-simulate", "--continue"])
        .args(["--retries", "3", "--fragment-retries", "4"])
        .args(["--retry-sleep", "http:exp=1:10", "--concurrent-fragments", "4"])
        .args(["--abort-on-unavailable-fragments", "--match-filter", "!is_live"])
        .args(["-f", "bestaudio/best", "-x", "--audio-format", "mp3", "--audio-quality", "0"])
        .args(["--embed-metadata", "--convert-thumbnails", "jpg", "--embed-thumbnail"])
        .args(["--newline", "--progress", "--progress-delta", "0.3"])
        .args(["--progress-template", "download:PROGRESS %(progress._percent_str)s  %(progress._speed_str)s  %(progress._eta_str)s"])
        .args(["--progress-template", "postprocess:TAGGING"])
        .args(["--print", "after_move:FINISHED %(filepath)j"])
        .args(["--parse-metadata", "%(release_date,release_year,upload_date|)s:(?P<meta_date>.+)"])
        .args(["-o", "source.%(ext)s"]);
    Process::spawn(cmd.arg("--").arg(job.entry.url()?))
}

// Keep yt-dlp's ID3 frames, including the artwork. Fill only missing fields.
// Playlist titles are arbitrary text, so keep them out of extractor templates.
fn finish_tags(job: &Job, src: &Path) -> Result<()> {
    let mut file = MpegFile::read_from(&mut fs::File::open(src)?, Default::default())
        .context("Downloaded audio is unreadable")?;
    if file.properties().duration().is_zero() {
        bail!("Empty audio file");
    }
    let tag = file.id3v2_mut().context("Missing MP3 metadata")?;
    let mut changed = false;
    if tag.title().is_none() {
        tag.set_title(job.entry.title.clone());
        changed = true;
    }
    if tag.artist().is_none() {
        tag.set_artist(job.entry.artist.clone());
        changed = true;
    }
    if let Some((album, number)) = job.lists.first() {
        if tag.album().is_none() {
            tag.set_album(album.clone());
            changed = true;
        }
        if tag.track().is_none() {
            tag.set_track(*number as u32);
            changed = true;
        }
    }
    if changed {
        tag.save_to_path(src, Default::default())?;
    }
    Ok(())
}

fn clear_partial(folder: &Path, id: &str) {
    if !valid_id(id) || id.len() != 11 {
        return;
    }
    let partial = folder.join(".lilt-partial");
    let work = partial.join(id);
    if partial.is_symlink() || work.is_symlink() {
        return;
    }
    // Leave unrelated files, other jobs and published music alone.
    if let Ok(files) = fs::read_dir(&work) {
        for file in files.flatten() {
            if file.file_name().to_string_lossy().starts_with("source.")
                && file.file_type().is_ok_and(|ty| ty.is_file())
            {
                let _ = fs::remove_file(file.path());
            }
        }
        let _ = fs::remove_dir(work);
    }
}

enum Worker {
    List(Results),
    Audio {
        process: Process,
        work: PathBuf,
        dest: PathBuf,
        done: bool,
    },
}

#[derive(Default)]
pub struct Transfers {
    // Workers are keyed by row. Compact them together with the queue on removal.
    active: HashMap<usize, Worker>,
    pub cursor: usize,
    pub installed: bool,
}

impl Transfers {
    // Also migrates cancelled entries persisted by older versions of Lilt.
    pub fn purge_cancelled(&mut self, db: &mut Library, folder: Option<&Path>) -> bool {
        if !db.jobs.iter().any(|j| j.state == State::Cancelled) {
            return false;
        }
        let mut counts = HashMap::<String, usize>::new();
        for job in &db.jobs {
            if job.state != State::Cancelled {
                for (name, _) in &job.lists {
                    *counts.entry(name.clone()).or_default() += 1;
                }
            }
        }
        let mut workers = std::mem::take(&mut self.active);
        let cursor = self.cursor;
        for (i, mut job) in std::mem::take(&mut db.jobs).into_iter().enumerate() {
            if let State::Playlist(name, total) = &mut job.state {
                *total = counts.get(name).copied().unwrap_or(0);
                if *total == 0 {
                    if db.playlists.get(name).is_some_and(Vec::is_empty) {
                        db.playlists.remove(name);
                    }
                    job.state = State::Cancelled;
                }
            }
            if i == cursor {
                self.cursor = db.jobs.len();
            }
            if job.state == State::Cancelled {
                // Stop the entire process group before removing its scratch files.
                workers.remove(&i);
                if !job.entry.playlist
                    && let Some(dir) = folder
                {
                    clear_partial(dir, &job.entry.id);
                }
                continue;
            }
            if let Some(worker) = workers.remove(&i) {
                self.active.insert(db.jobs.len(), worker);
            }
            db.jobs.push(job);
        }
        self.cursor = self.cursor.min(db.jobs.len().saturating_sub(1));
        true
    }

    pub fn toggle(&mut self, db: &mut Library, index: usize) -> Result<()> {
        let Some(job) = db.jobs.get(index) else {
            bail!("No transfers selected")
        };
        let running = match &job.state {
            State::Playlist(name, _) => db.jobs.iter().any(|item| {
                item.state == State::Queued && item.lists.iter().any(|(n, _)| n == name)
            }),
            state => *state == State::Queued,
        };
        self.change(
            db,
            index,
            if running {
                State::Paused
            } else {
                State::Queued
            },
        )
    }

    pub fn change(&mut self, db: &mut Library, index: usize, state: State) -> Result<()> {
        let Some(job) = db.jobs.get(index) else {
            bail!("No transfers selected")
        };
        if job
            .path()
            .is_some_and(|p| db.tracks.contains_key(p) && p.is_file())
        {
            bail!("Already installed. Enter to play");
        }
        let targets = if let State::Playlist(name, _) = &job.state {
            if state == State::Cancelled {
                let name = name.clone();
                for job in &mut db.jobs {
                    let member = job.lists.iter().any(|(n, _)| n == &name);
                    job.update_playlist(&name, None);
                    if member && job.lists.is_empty() && job.path().is_none() {
                        job.state = State::Cancelled;
                    }
                }
                if db.playlists.get(&name).is_some_and(Vec::is_empty) {
                    db.playlists.remove(&name);
                }
                return Ok(());
            }
            db.jobs
                .iter()
                .enumerate()
                .filter(|(_, j)| j.path().is_none() && j.lists.iter().any(|(n, _)| n == name))
                .map(|(i, _)| i)
                .collect()
        } else {
            vec![index]
        };
        for i in targets {
            let job = &mut db.jobs[i];
            if job.state == state || (state == State::Paused && job.state != State::Queued) {
                continue;
            }
            self.active.remove(&i);
            job.state = state.clone();
            job.progress.clear();
        }
        Ok(())
    }

    fn begin(&mut self, db: &mut Library, i: usize, folder: &Path) -> Result<bool> {
        let job = &mut db.jobs[i];
        if !valid_id(&job.entry.id) {
            bail!("Invalid video ID");
        }
        let worker = if job.entry.playlist {
            job.progress = "Reading playlist".into();
            Worker::List(Results::playlist(&job.entry)?)
        } else {
            fs::create_dir_all(folder)?;
            let folder = folder.canonicalize()?;
            let dest = target(job, &folder);
            if dest.is_file() {
                db.install(&dest)?;
                attach(db, i, dest);
                return Ok(true);
            }
            let work = folder.join(".lilt-partial").join(&job.entry.id);
            job.progress = "Connecting".into();
            Worker::Audio {
                process: download(job, &work)?,
                work,
                dest,
                done: false,
            }
        };
        self.active.insert(i, worker);
        Ok(false)
    }

    pub fn poll(
        &mut self,
        db: &mut Library,
        folder: &Path,
        limit: usize,
    ) -> (bool, Option<String>) {
        let mut changed = false;
        let mut note = None;
        let mut completed = vec![];
        for (&i, worker) in &mut self.active {
            let job = &mut db.jobs[i];
            let result = match worker {
                Worker::List(items) => {
                    items.poll();
                    job.progress = format!("Reading · {} tracks", items.entries.len());
                    if items.loading() {
                        continue;
                    }
                    if let Some(error) = items.error.take() {
                        Err(error)
                    } else if items.entries.is_empty() {
                        Err("Playlist has no available tracks".into())
                    } else {
                        Ok(())
                    }
                }
                Worker::Audio { process, done, .. } => {
                    let res = process.poll(240, |line| {
                        if let Some(progress) = line.strip_prefix("PROGRESS ") {
                            job.progress = library::clean(progress);
                        } else if line.starts_with("TAGGING") {
                            job.progress = "Embedding tags".into();
                        } else if line.starts_with("FINISHED ") {
                            *done = true;
                        }
                    });
                    let Some(result) = res else { continue };
                    result
                }
            };
            completed.push((i, result));
        }
        for (i, res) in completed {
            let worker = self.active.remove(&i).unwrap();
            let result = res.map_err(anyhow::Error::msg).and_then(|_| match worker {
                Worker::List(items) => {
                    if let Some(title) = items.name {
                        db.jobs[i].entry.title = title;
                    }
                    expand(db, i, items.entries);
                    Ok(format!("Queued {}", db.jobs[i].entry.title))
                }
                Worker::Audio {
                    work, dest, done, ..
                } => {
                    if !done {
                        bail!("No finished audio returned. Check video availability");
                    }
                    let src = work.join("source.mp3");
                    finish_tags(&db.jobs[i], &src)?;
                    // Publish only completed, validated audio. Never replace an existing file.
                    publish_audio(&src, &dest)
                        .context("Cannot publish audio in the music folder")?;
                    db.install(&dest)?;
                    let _ = fs::remove_dir(work);
                    attach(db, i, dest);
                    Ok(format!("Installed {}", db.jobs[i].entry.title))
                }
            });
            note = Some(match result {
                Ok(msg) => msg,
                Err(e) => {
                    let error = format!("{e:#}");
                    db.jobs[i].state = State::Failed(error.clone());
                    format!("Download failed · {error}")
                }
            });
            changed = true;
        }
        for i in 0..db.jobs.len() {
            if self.active.len() >= limit {
                break;
            }
            if db.jobs[i].state != State::Queued || self.active.contains_key(&i) {
                continue;
            }
            match self.begin(db, i, folder) {
                Ok(c) => changed |= c,
                Err(e) => {
                    db.jobs[i].state = State::Failed(format!("{e:#}"));
                    note = Some(e.to_string());
                    changed = true;
                    break;
                }
            }
        }
        (changed, note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> Entry {
        Entry {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: "Artist".into(),
            duration: 10,
            playlist: id.starts_with("PL"),
            cover_video: None,
        }
    }

    #[test]
    fn publishing_does_not_overwrite_an_existing_song() {
        let dir = tempfile::tempdir().unwrap();
        let (src, dest) = (dir.path().join("new.mp3"), dir.path().join("song.mp3"));
        fs::write(&src, b"new").unwrap();
        fs::write(&dest, b"old").unwrap();
        assert!(publish_audio(&src, &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        fs::remove_file(&dest).unwrap();
        publish_audio(&src, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert!(!src.exists());
    }

    #[test]
    fn playlist_order_survives_simultaneous_completions_and_rename() {
        let mut db = Library::default();
        let dir = tempfile::tempdir().unwrap();
        let a = entry("aaaaaaaaaaa");
        let b = entry("bbbbbbbbbbb");
        let first = enqueue(&mut db, a.clone());
        let parent = enqueue_playlist(&mut db, entry("PL1"), vec![a.clone(), b.clone(), a.clone()]);
        let second = enqueue(&mut db, b.clone());
        assert_eq!(db.jobs.len(), 3);
        let b_path = dir.path().join("b.mp3");
        fs::write(&b_path, [1]).unwrap();
        db.tracks.insert(b_path.clone(), Default::default());
        attach(&mut db, second, b_path.clone());
        assert_eq!(db.jobs[parent].installed_count(&db.jobs), 1);
        enqueue_playlist(&mut db, entry("PL2"), vec![b, a]);
        assert_eq!(db.jobs.len(), 4);
        let old = db.playlists.remove("PL1").unwrap();
        db.playlists.insert("New name".into(), old);
        for job in &mut db.jobs {
            job.update_playlist("PL1", Some("New name"));
        }
        let a_path = dir.path().join("a.mp3");
        attach(&mut db, first, a_path.clone());
        assert_eq!(db.playlists["New name"], [a_path.clone(), b_path.clone()]);
        assert_eq!(db.playlists["PL2"], [b_path, a_path]);
        assert_eq!(db.jobs[parent].installed_count(&db.jobs), 2);
        for job in &mut db.jobs {
            job.update_playlist("New name", None);
        }
        assert_eq!(db.jobs[parent].state, State::Cancelled);
        assert_eq!(db.jobs[first].lists, [("PL2".into(), 2)]);
    }

    #[test]
    fn restart_retains_queue_and_pause_but_clears_live_progress() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        let mut db = Library::default();
        let mut transfers = Transfers::default();
        let parent = enqueue_playlist(
            &mut db,
            entry("PL1"),
            vec![entry("aaaaaaaaaaa"), entry("bbbbbbbbbbb")],
        );
        transfers.change(&mut db, parent, State::Paused).unwrap();
        assert_eq!(db.jobs[2].state, State::Paused);
        transfers.change(&mut db, 1, State::Queued).unwrap();
        db.jobs[1].progress = "25.2%".into();
        db.save(&path).unwrap();
        let mut db = Library::load(&path).unwrap();
        assert_eq!(db.jobs[1].label(), "Queued");
        assert_eq!(db.jobs[2].state, State::Paused);
        transfers.change(&mut db, parent, State::Cancelled).unwrap();
        transfers.purge_cancelled(&mut db, Some(dir.path()));
        assert!(db.jobs.is_empty());
        assert!(db.playlists.is_empty());
        enqueue_playlist(
            &mut db,
            entry("PL1"),
            vec![entry("aaaaaaaaaaa"), entry("bbbbbbbbbbb")],
        );
        assert_eq!(db.jobs.len(), 3);
        assert!(db.jobs[1..].iter().all(|j| j.state == State::Queued));
        assert_eq!(db.playlists.len(), 1);
    }

    #[test]
    fn old_cancellations_clear_only_their_own_scratch_files() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join(".lilt-partial/aaaaaaaaaaa");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("source.webm.part"), [1]).unwrap();
        fs::write(work.join("source.jpg"), [2]).unwrap();
        fs::write(work.join("keep"), [3]).unwrap();
        let file = dir.path().join("already installed.mp3");
        fs::write(&file, [4]).unwrap();
        let mut db = Library::default();
        enqueue(&mut db, entry("aaaaaaaaaaa"));
        enqueue(&mut db, entry("bbbbbbbbbbb"));
        db.jobs[0].state = State::Cancelled;
        db.jobs[1].state = State::Installed(file.clone());
        let saved = dir.path().join("old.json");
        db.save(&saved).unwrap();
        let mut db = Library::load(&saved).unwrap();
        let mut transfers = Transfers::default();
        assert!(transfers.purge_cancelled(&mut db, Some(dir.path())));
        assert_eq!(db.jobs.len(), 1);
        assert_eq!(db.jobs[0].path(), Some(&file));
        assert!(!work.join("source.webm.part").exists());
        assert!(!work.join("source.jpg").exists());
        assert!(work.join("keep").exists() && file.exists());
        db.save(&saved).unwrap();
        assert_eq!(Library::load(&saved).unwrap().jobs.len(), 1);
    }

    #[test]
    fn cancelling_reindexes_workers_and_preserves_shared_songs() {
        let mut db = Library::default();
        let mut transfers = Transfers::default();
        let shared = entry("aaaaaaaaaaa");
        let a = enqueue_playlist(
            &mut db,
            entry("PL1"),
            vec![shared.clone(), entry("bbbbbbbbbbb")],
        );
        enqueue_playlist(&mut db, entry("PL2"), vec![shared]);
        let busy = enqueue(&mut db, entry("PL3"));
        transfers
            .active
            .insert(busy, Worker::List(Results::default()));
        transfers.cursor = busy;
        transfers.change(&mut db, a, State::Cancelled).unwrap();
        transfers.purge_cancelled(&mut db, None);
        assert_eq!(db.jobs.len(), 3);
        assert_eq!(db.jobs[0].entry.id, "aaaaaaaaaaa");
        assert_eq!(db.jobs[0].lists, [("PL2".to_owned(), 1)]);
        assert_eq!(db.jobs[0].state, State::Queued);
        assert_eq!(transfers.cursor, 2);
        assert!(transfers.active.contains_key(&2));
        assert_eq!(db.jobs[2].entry.id, "PL3");
    }

    #[test]
    fn tags_preserve_embedded_art_and_accept_literal_playlist_titles() {
        use std::process::Command;
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.mp3");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=d=0.25",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=32x32:d=0.1",
                "-map",
                "0:a",
                "-map",
                "1:v",
                "-c:v",
                "mjpeg",
                "-frames:v",
                "1",
                "-disposition:v",
                "attached_pic",
                "-metadata",
                "artist=Original",
                "-metadata",
                "date=2022",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let mut job = Job::new(entry("abcdefghijk"));
        let album = "A: 100% (live) | 楽";
        job.lists.push((album.into(), 7));
        finish_tags(&job, &path).unwrap();
        job.lists[0] = ("Other playlist".into(), 22);
        finish_tags(&job, &path).unwrap();
        let file = lofty::read_from_path(&path).unwrap();
        let tag = file.primary_tag().unwrap();
        assert_eq!(tag.album().as_deref(), Some(album));
        assert_eq!(tag.track(), Some(7));
        assert_eq!(tag.artist().as_deref(), Some("Original"));
        assert_eq!(tag.date().unwrap().year, 2022);
        assert_eq!(tag.pictures().len(), 1);
    }
}
