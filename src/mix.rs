//! Local recommendations. Pick one musical context, then compare every
//! candidate to the same anchor so a run of transitions cannot change genres.
use crate::{
    app::App,
    browser::Tab,
    library::{Library, Repeat, Track, display_title},
    media,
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

fn candidates(db: &Library, anchor: &Path) -> Vec<Candidate> {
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
    let mut known = HashSet::new();
    let mut pool = vec![];
    for (path, track, credit) in db.indexed_tracks() {
        if path == anchor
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
        if !(same_artist || same_album || genre || playlist || paired || untagged) {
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

pub struct Pending {
    rx: Receiver<Update>,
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
            rx,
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
            candidates(db, seed),
            source.clone(),
        ));
        self.message(format!(
            "Random  ·  Matching songs like {source}  ·  o  Cancel"
        ));
        Ok(())
    }

    pub fn poll_mix(&mut self) -> Result<()> {
        let Some(job) = &mut self.mix else {
            return Ok(());
        };
        let before = job.done;
        loop {
            match job.rx.try_recv() {
                Ok(Update::Analyzed(new)) => {
                    job.done += 1;
                    if let Some((path, sound)) = new
                        && let Some(track) = self.db.tracks.get_mut(&path)
                    {
                        track.sound = Some(sound);
                        self.dirty = true;
                    }
                }
                Ok(Update::Ready(mut paths)) => {
                    let source = self.mix.take().unwrap().source;
                    paths.retain(|p| self.db.tracks.contains_key(p) && p.is_file());
                    if paths.is_empty() {
                        self.message("Random · No playable matches");
                        break;
                    }
                    let count = paths.len();
                    self.db.shuffle = false;
                    if self.db.repeat == Repeat::One {
                        self.db.repeat = Repeat::Off;
                    }
                    if self.view.tab == Tab::Queue {
                        self.view.switch(Tab::Queue, &self.db);
                    }
                    self.replace_queue(paths, 0)?;
                    let unit = if count == 1 { "track" } else { "tracks" };
                    self.message(format!("Random  ·  {count} {unit}  ·  Based on {source}"));
                    break;
                }
                Err(TryRecvError::Empty) => {
                    if job.done > before {
                        let message = format!(
                            "Random  ·  Matching {} / {}  ·  o  Cancel",
                            job.done, job.total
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
        let pool = candidates(&db, Path::new("one"));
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
        loop {
            match pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
            {
                Update::Ready(queue) => {
                    assert_eq!(queue, [path]);
                    break;
                }
                Update::Analyzed(new) => assert!(new.is_none(), "cached data must be reused"),
            }
        }
    }
}
