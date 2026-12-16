//! Queue recommendations. Compare local recordings to one starting track,
//! or re-rank YouTube's related videos using the listener's local history.
use crate::{
    app::App,
    browser::Tab,
    library::{Library, Repeat, Track, display_title},
    media,
    online::{self, Results},
};
use anyhow::{Context, Result};
use rand::seq::IteratorRandom;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

const HISTORY: usize = 80;
const QUEUE: usize = 20;

// A compact, gain-normalized description of a short excerpt. This is cached
// on the track, so changing a file also invalidates its analysis.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Sound {
    bass: f32,
    brightness: f32,
    energy: f32,
    dynamics: f32,
    rhythm: f32,
}

impl Sound {
    fn measure(path: &Path, duration: f64) -> Option<Self> {
        let mut bass = 0.;
        let mut high = 0.;
        let mut level = 0.;
        let mut power = 0.;
        let mut attack = 0.;
        let mut frames = 0.;
        media::analyze_clip(path, (duration * 0.28).min(45.), 14., |f| {
            if f.level > 0.001 {
                bass += f.bass;
                high += f.treble;
                level += f.level;
                power += f.level * f.level;
                attack += f.attack;
                frames += 1.;
            }
            true
        });
        if frames < 12. {
            return None;
        }
        let mean = level / frames;
        Some(Self {
            bass: bass / level,
            brightness: (3. * high / level).min(1.),
            energy: (1. + 0.28 * mean.log10()).clamp(0., 1.),
            dynamics: ((power / frames - mean * mean).max(0.).sqrt() / mean).min(1.),
            rhythm: (4. * attack / level).min(1.),
        })
    }

    fn distance(self, other: Self) -> f32 {
        (0.28 * (self.bass - other.bass).powi(2)
            + 0.20 * (self.brightness - other.brightness).powi(2)
            + 0.18 * (self.energy - other.energy).powi(2)
            + 0.14 * (self.dynamics - other.dynamics).powi(2)
            + 0.20 * (self.rhythm - other.rhythm).powi(2))
        .sqrt()
    }
}

struct Candidate {
    path: PathBuf,
    sound: Option<Sound>,
    seconds: f64,
    score: f32,
    strong: bool,
}

impl Candidate {
    fn new(path: &Path, track: &Track) -> Self {
        Self {
            path: path.to_owned(),
            sound: track.sound,
            seconds: track.seconds,
            score: 0.,
            strong: false,
        }
    }
}

fn candidates(db: &Library, anchor: &Path, after: Option<usize>) -> Vec<Candidate> {
    let seed = &db.tracks[anchor];
    let peers: HashSet<_> = db
        .playlists
        .values()
        .filter(|songs| songs.iter().any(|p| p == anchor))
        .flatten()
        .collect();
    let is_genre = !matches!(
        seed.genre.to_lowercase().as_str(),
        "" | "unclassified" | "music" | "unknown" | "people & blogs" | "entertainment"
    );
    let recent: HashSet<_> = db.recent.iter().rev().take(5).collect();
    // A repeated pairing can link different artists even without genre tags.
    let mut neighbors = HashMap::new();
    for pair in db.recent.windows(2) {
        if let Some(i) = pair.iter().position(|p| p == anchor) {
            *neighbors.entry(&pair[1 - i]).or_insert(0) += 1;
        }
    }
    let seed_credit = db.credit(anchor);
    let mut favorites = HashMap::<&str, f32>::new();
    let mut played = HashSet::new();
    if let Some(index) = after {
        played.extend(&db.queue[..=index]);
        for (i, path) in db.recent.iter().rev().take(24).enumerate() {
            let credit = db.credit(path);
            if credit.known_artist && path != anchor {
                *favorites.entry(&credit.artist).or_default() += 1. / (1. + i as f32 * 0.18);
            }
        }
    }
    let mut known = HashSet::new();
    let mut pool = vec![];
    for (path, track, credit) in db.indexed_tracks() {
        if path == anchor
            || played.contains(path)
            || Some(path) == db.current_path()
            || (seed.seconds > 80. && (1.0..35.).contains(&track.seconds))
        {
            continue;
        }
        let same_artist = seed_credit.known_artist && seed_credit.artist == credit.artist;
        let same_album = seed_credit.album.is_some() && seed_credit.album == credit.album;
        let genre = is_genre && seed.genre.eq_ignore_ascii_case(&track.genre);
        let playlist = peers.contains(path);
        let paired = neighbors.get(path).is_some_and(|n| *n >= 2);
        let untagged = seed_credit.artist == "Unknown artist"
            && credit.artist == "Unknown artist"
            && anchor.parent() == path.parent();
        let affinity = favorites
            .get(credit.artist.as_str())
            .copied()
            .unwrap_or(0.)
            .min(2.);
        if !(same_artist || same_album || genre || playlist || paired || untagged || affinity > 0.)
        {
            continue;
        }
        if (same_artist && credit.sort_title == seed_credit.sort_title)
            || !known.insert((&credit.artist, &credit.sort_title))
        {
            continue;
        }
        let mut c = Candidate::new(path, track);
        c.strong = same_artist || same_album;
        c.score = 0.42 * f32::from(same_artist)
            + 0.32 * f32::from(same_album)
            + 0.28 * affinity
            + 0.23 * f32::from(genre)
            + 0.19 * f32::from(playlist)
            + 0.27 * f32::from(paired)
            + 0.16 * f32::from(db.liked.contains(path))
            + 0.11 * f32::from(db.recent.contains(path))
            - 1.25 * f32::from(recent.contains(path))
            + rand::random::<f32>() * 0.64;
        pool.push(c);
    }
    pool.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    pool.truncate(QUEUE + 8);
    pool
}

enum Update {
    Analyzed(Option<(PathBuf, Sound)>),
    Ready(Vec<PathBuf>),
}

enum Task {
    Local(Receiver<Update>),
    Radio(Box<Results>),
}

pub struct Pending {
    task: Task,
    after: Option<(usize, PathBuf)>,
    source: String,
    done: usize,
    total: usize,
}

impl Pending {
    fn start(seed: Candidate, pool: Vec<Candidate>, source: String) -> Self {
        let (tx, rx) = mpsc::channel();
        let total = pool.len() + 1;
        thread::spawn(move || {
            let workers = thread::available_parallelism()
                .map_or(2, usize::from)
                .clamp(1, 4);
            let mut all = vec![seed];
            all.extend(pool);
            // Bound the number of simultaneous ffmpeg decoders. Each worker
            // stops after its current excerpt if the user cancels or skips.
            thread::scope(|scope| {
                let batch = all.len().div_ceil(workers);
                for chunk in all.chunks_mut(batch) {
                    let sender = &tx;
                    scope.spawn(move || {
                        for c in chunk {
                            let mut fresh = None;
                            if c.sound.is_none() && c.path.is_file() {
                                c.sound = Sound::measure(&c.path, c.seconds);
                                fresh = c.sound.map(|sound| (c.path.clone(), sound));
                            }
                            if sender.send(Update::Analyzed(fresh)).is_err() {
                                break;
                            }
                        }
                    });
                }
            });
            let mut all = all.into_iter();
            let seed = all.next().unwrap();
            let origin = seed.sound;
            let mut matched = Vec::new();
            for mut c in all {
                if !c.path.is_file() {
                    continue;
                }
                let distance = origin.zip(c.sound).map(|(a, b)| a.distance(b));
                // A playlist can contain several moods. Require a closer
                // acoustic match when there is no artist or album overlap.
                let fits = match distance {
                    Some(d) => d <= if c.strong { 0.32 } else { 0.18 },
                    None => c.strong,
                };
                if fits {
                    c.score -= 3.5 * distance.unwrap_or(0.23);
                    matched.push(c);
                }
            }
            let mut queue = Vec::new();
            let mut previous = origin;
            while !matched.is_empty() && queue.len() < QUEUE {
                let rank = |c: &Candidate| {
                    c.score - 2.4 * previous.zip(c.sound).map_or(0., |(a, b)| a.distance(b))
                };
                let best = (0..matched.len())
                    .max_by(|&a, &b| rank(&matched[a]).total_cmp(&rank(&matched[b])))
                    .unwrap();
                let chosen = matched.swap_remove(best);
                previous = chosen.sound;
                queue.push(chosen.path);
            }
            if queue.is_empty() && seed.path.is_file() {
                queue.push(seed.path);
            }
            let _ = tx.send(Update::Ready(queue));
        });
        Self {
            task: Task::Local(rx),
            after: None,
            source,
            done: 0,
            total,
        }
    }
}

impl App {
    pub fn record_listening(&mut self, position: f64) {
        let delta = position - self.db.position;
        if !self.player.active || self.player.paused || !(0.0..=2.0).contains(&delta) {
            return;
        }
        let Some(path) = self.db.current_path() else {
            return;
        };
        let duration = self.db.track(path).map_or(0., |t| t.seconds);
        let threshold = if duration > 0. {
            (duration * 0.4).clamp(1., 20.)
        } else {
            20.
        };
        let prior = self.listened;
        self.listened += delta;
        if prior < threshold && self.listened >= threshold && self.db.recent.last() != Some(path) {
            self.db.recent.push(path.clone());
            if self.db.recent.len() > HISTORY {
                self.db.recent.remove(0);
            }
            self.dirty = true;
        }
    }

    pub fn random_mix(&mut self) -> Result<()> {
        if self.mix.take().is_some() {
            self.message("Random cancelled");
            return Ok(());
        }
        let db = &self.db;
        let mut rng = rand::rng();
        let current = db.current_path().filter(|p| p.is_file());
        let seed = current
            .filter(|_| self.listened >= 8.)
            .or_else(|| db.recent.iter().rev().find(|p| p.is_file()))
            .or(current)
            .or_else(|| db.liked.iter().filter(|p| p.is_file()).choose(&mut rng))
            .or_else(|| db.tracks.keys().choose(&mut rng).filter(|p| p.is_file()))
            .or_else(|| db.tracks.keys().find(|p| p.is_file()))
            .context("Add music to start Random")?;
        let track = &db.tracks[seed];
        let source = display_title(track).to_owned();
        self.mix = Some(Pending::start(
            Candidate::new(seed, track),
            candidates(db, seed, None),
            source.clone(),
        ));
        self.message(format!(
            "Random  ·  Matching songs like {source}  ·  o  Cancel"
        ));
        Ok(())
    }

    pub fn mix_next(&mut self) -> Result<()> {
        if self.mix.take().is_some() {
            self.message("Mix cancelled · Queue unchanged");
            return Ok(());
        }
        let db = &self.db;
        let index = db.current.context("Play a song first")?;
        let path = &db.queue[index];
        let track = db.track(path).context("Song unavailable")?;
        let source = display_title(track).to_owned();
        let mut job = if let Some(id) = online::video_id(path) {
            Pending {
                task: Task::Radio(Box::new(Results::radio(id))),
                after: None,
                source: source.clone(),
                done: 0,
                total: 0,
            }
        } else {
            let pool = candidates(db, path, Some(index));
            if pool.is_empty() {
                self.message("No similar tracks · Queue unchanged");
                return Ok(());
            }
            Pending::start(Candidate::new(path, track), pool, source.clone())
        };
        job.after = Some((index, path.clone()));
        self.mix = Some(job);
        self.message(format!("Mix after {source}  ·  O  Cancel"));
        Ok(())
    }

    fn apply_mix(&mut self, mut paths: Vec<PathBuf>, job: Pending) -> Result<()> {
        paths.retain(|p| {
            self.db.streams.contains_key(p) || (self.db.tracks.contains_key(p) && p.is_file())
        });
        if let Some((i, anchor)) = &job.after {
            if self.db.current != Some(*i) || self.db.current_path() != Some(anchor) {
                return Ok(());
            }
            // Random may fall back to replaying the seed. A continuation may not.
            paths.retain(|p| !self.db.queue[..=*i].contains(p));
        }
        if paths.is_empty() {
            self.message("No similar tracks · Queue unchanged");
            return Ok(());
        }
        let count = paths.len();
        self.db.shuffle = false;
        if self.db.repeat == Repeat::One {
            self.db.repeat = Repeat::Off;
        }
        let unit = if count == 1 { "track" } else { "tracks" };
        if let Some((index, _)) = job.after {
            let tail = &self.db.queue[index + 1..];
            if count > 1 && tail.first() == paths.first() {
                paths.swap(0, 1);
            }
            self.db.queue.truncate(index + 1);
            self.db.queue.extend(paths);
            self.reset_order();
            self.dirty = true;
            if self.view.tab == Tab::Queue {
                self.view.rebuild(&self.db);
            }
            self.message(format!("Up next  ·  {count} {unit}  ·  8 Queue"));
        } else {
            if self.view.tab == Tab::Queue {
                self.view.switch(Tab::Queue, &self.db);
            }
            self.replace_queue(paths, 0)?;
            self.message(format!(
                "Random  ·  {count} {unit}  ·  Based on {}",
                job.source
            ));
        }
        Ok(())
    }

    fn radio_order(&self, items: &[online::Entry]) -> Vec<online::Entry> {
        let mut seen: HashSet<_> = self
            .db
            .queue
            .iter()
            .take(self.db.current.unwrap_or_default() + 1)
            .filter_map(|p| online::video_id(p))
            .collect();
        let history: Vec<_> = self
            .db
            .recent
            .iter()
            .rev()
            .take(24)
            .map(|path| (path, self.db.credit(path).artist.to_lowercase()))
            .collect();
        let mut ranked = vec![];
        for (rank, item) in items.iter().enumerate() {
            if item.playlist || !seen.insert(&item.id) || item.duration > 1200 {
                continue;
            }
            let artist = item.artist.trim_end_matches(" - Topic").to_lowercase();
            let repeats = history
                .iter()
                .take(6)
                .any(|(path, _)| online::video_id(path) == Some(&item.id));
            let familiar = history.iter().filter(|(_, a)| *a == artist).count().min(3);
            let score = rank + usize::from(repeats) * 24 + 6 - 2 * familiar;
            ranked.push((score, item));
        }
        ranked.sort_by_key(|(score, _)| *score);
        ranked
            .into_iter()
            .take(QUEUE)
            .map(|(_, e)| e.clone())
            .collect()
    }

    pub fn poll_mix(&mut self) -> Result<()> {
        let Some(job) = &mut self.mix else {
            return Ok(());
        };
        let rx = match &mut job.task {
            Task::Local(rx) => rx,
            Task::Radio(results) => {
                results.poll();
                if results.loading() {
                    return Ok(());
                }
                let entries = std::mem::take(&mut results.entries);
                let error = results.error.take();
                let job = self.mix.take().unwrap();
                if entries.is_empty()
                    && let Some(reason) = error
                {
                    self.message(format!("Queue unchanged · {reason}"));
                    return Ok(());
                }
                let paths = self
                    .radio_order(&entries)
                    .iter()
                    .map(|item| self.db.remember_stream(item))
                    .collect::<Result<Vec<_>>>()?;
                return self.apply_mix(paths, job);
            }
        };
        let before = job.done;
        loop {
            match rx.try_recv() {
                Ok(Update::Analyzed(new)) => {
                    job.done += 1;
                    if let Some((path, sound)) = new
                        && let Some(track) = self.db.tracks.get_mut(&path)
                    {
                        track.sound = Some(sound);
                        self.dirty = true;
                    }
                }
                Ok(Update::Ready(paths)) => {
                    let job = self.mix.take().unwrap();
                    return self.apply_mix(paths, job);
                }
                Err(TryRecvError::Empty) => {
                    if job.done > before {
                        let message = format!(
                            "{}  ·  Matching {} / {}  ·  {}  Cancel",
                            if job.after.is_some() {
                                "Up next"
                            } else {
                                "Random"
                            },
                            job.done,
                            job.total,
                            if job.after.is_some() { "O" } else { "o" }
                        );
                        self.message(message);
                    }
                    break;
                }
                Err(TryRecvError::Disconnected) => {
                    self.mix = None;
                    self.message("Could not build a mix");
                    break;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn related_songs_prefer_familiar_artists_and_avoid_replays() {
        let song = |id: &str, artist: &str| online::Entry {
            id: id.into(),
            title: format!("Song {id}"),
            artist: artist.into(),
            duration: 150,
            playlist: false,
            cover_video: None,
        };
        let seed = song("abcdefghijk", "First");
        let familiar = song("abcdefghijl", "Moon - Topic");
        let other = song("abcdefghijm", "River");
        let heard = song("abcdefghijn", "Moon");
        let mut db = Library::default();
        let path = db.remember_stream(&seed).unwrap();
        db.queue.push(path);
        db.current = Some(0);
        let path = db.remember_stream(&heard).unwrap();
        db.recent.push(path);
        let app = App::new(db).unwrap();
        let ordered = app.radio_order(&[seed, heard, other.clone(), familiar, other]);
        assert_eq!(ordered.len(), 3);
        assert_eq!(ordered[0].artist, "Moon - Topic");
        assert_eq!(ordered[1].artist, "River");
        assert_eq!(ordered[2].id, "abcdefghijn");
    }

    #[test]
    fn random_and_artist_mixes_use_the_same_credit() {
        let mut db = Library::default();
        for (path, artist, title) in [
            ("one", "Moon - Topic", "Glow"),
            ("two", "MOON feat. River", "Sun"),
            ("three", "Stars", "Rain"),
        ] {
            let mut t = Track::default();
            t.artist = artist.into();
            t.title = title.into();
            t.album = "Greatest Hits".into();
            db.tracks.insert(path.into(), t);
        }
        let pool = candidates(&db, Path::new("one"), None);
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].path, Path::new("two"));
        assert!(pool[0].strong);
    }

    #[test]
    fn a_shared_playlist_cannot_override_a_bad_sound_match() {
        let temp = tempfile::tempdir().unwrap();
        let song = |name: &str, value: f32| {
            let path = temp.path().join(name);
            std::fs::write(&path, []).unwrap();
            Candidate {
                path,
                sound: Some(Sound {
                    bass: value,
                    brightness: value,
                    energy: value,
                    dynamics: value,
                    rhythm: value,
                }),
                seconds: 183.,
                score: 0.,
                strong: false,
            }
        };
        let close = song("close", 0.25);
        let path = close.path.clone();
        let pending = Pending::start(
            song("seed", 0.2),
            vec![song("distant", 0.9), close],
            "Seed".into(),
        );
        let Task::Local(rx) = pending.task else {
            unreachable!()
        };
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap() {
                Update::Ready(queue) => {
                    assert_eq!(queue, [path]);
                    break;
                }
                Update::Analyzed(new) => assert!(new.is_none(), "cached data must be reused"),
            }
        }
    }
}
