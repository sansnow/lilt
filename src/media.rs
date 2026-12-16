use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use image::{DynamicImage, GenericImageView, ImageReader, Rgb, RgbImage, imageops::FilterType};
use lofty::{picture::PictureType, prelude::*};

use crate::library::clean;

mod monitor;
mod signal;
pub use monitor::Monitor;
pub(crate) use signal::Dynamics;
pub use signal::{Analysis, BANDS, TRACE};
use signal::{Analyzer, HOP, RATE, Samples};
const WINDOW: f64 = 1200.;

#[derive(Default)]
pub struct Lyrics {
    pub lines: Vec<(f64, String)>,
    pub synced: bool,
    // Enhanced LRC word timestamps, with UTF-8 byte offsets into each line.
    words: Vec<Vec<(f64, usize)>>,
}

pub struct Cue<'a> {
    pub line: &'a str,
    pub word: Option<std::ops::Range<usize>>,
    pub age: f32,
}

fn timestamp(tag: &str) -> Option<f64> {
    let (minutes, seconds) = tag.split_once(':')?;
    let time = f64::from(minutes.parse::<u32>().ok()?) * 60. + seconds.parse::<f64>().ok()?;
    (time.is_finite() && time >= 0.).then_some(time)
}

fn timed_words(raw: &str) -> (String, Vec<(f64, usize)>) {
    let mut text = String::new();
    let mut words = Vec::new();
    let mut rest = raw;
    while let Some((head, tag)) = rest.split_once('<') {
        text.push_str(head);
        if let Some((stamp, tail)) = tag.split_once('>')
            && let Some(time) = timestamp(stamp)
        {
            words.push((time, text.len()));
            rest = tail;
        } else {
            text.push('<');
            rest = tag;
        }
    }
    text.push_str(rest);
    (text, words)
}

impl Lyrics {
    pub fn parse(raw: &str) -> Self {
        let mut synced = Vec::new();
        let mut plain = Vec::new();
        let mut offset = 0.;
        for line in raw.trim_start_matches('\u{feff}').lines() {
            let mut line = line.trim();
            let mut times = vec![];
            while let Some((tag, rest)) = line.strip_prefix('[').and_then(|s| s.split_once(']')) {
                if let Some(ms) = tag
                    .strip_prefix("offset:")
                    .and_then(|s| s.parse::<f64>().ok())
                {
                    offset = ms / 1000.;
                } else if let Some(time) = timestamp(tag) {
                    times.push(time);
                } else if !tag.contains(':') {
                    break;
                }
                line = rest;
            }
            let (text, words) = timed_words(&clean(line));
            let first = times.first().copied().unwrap_or_default();
            for time in times {
                let cues: Vec<_> = words
                    .iter()
                    .map(|&(t, i)| (t + (time - first), i))
                    .collect();
                synced.push((time, text.clone(), cues));
            }
            if !text.is_empty() {
                plain.push((0., text));
            }
        }
        if synced.is_empty() {
            return Self {
                lines: plain,
                synced: false,
                words: Vec::new(),
            };
        }
        synced.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (lines, words) = synced
            .into_iter()
            .map(|(time, text, mut cues)| {
                for (t, _) in &mut cues {
                    *t = (*t - offset).max(0.);
                }
                (((time - offset).max(0.), text), cues)
            })
            .unzip();
        Self {
            lines,
            words,
            synced: true,
        }
    }

    pub fn active(&self, position: f64) -> Option<usize> {
        self.synced
            .then(|| {
                self.lines
                    .partition_point(|(s, _)| *s <= position)
                    .checked_sub(1)
            })
            .flatten()
    }

    pub fn cue(&self, position: f64) -> Option<Cue<'_>> {
        let index = self.active(position)?;
        let (start, line) = &self.lines[index];
        if line.is_empty() {
            return None;
        }
        let words = &self.words[index];
        let (time, word) = if let Some(i) = words
            .partition_point(|(t, _)| *t <= position)
            .checked_sub(1)
        {
            let (t, start) = words[i];
            let end = words.get(i + 1).map_or(line.len(), |&(_, offset)| offset);
            if start == line.len() {
                return None;
            }
            (t, Some(start..end))
        } else {
            (*start, None)
        };
        Some(Cue {
            line,
            word,
            age: (position - time) as f32,
        })
    }
}

enum Update {
    Art(DynamicImage, Lyrics),
    Frames(Vec<Analysis>),
    Complete,
}

#[derive(Default)]
pub struct Media {
    pub path: Option<PathBuf>,
    pub lyrics: Lyrics,
    pub frames: Vec<Analysis>,
    pub complete: bool,
    enabled: bool,
    start: f64,
    pending: Option<Instant>,
    rx: Option<Receiver<Update>>,
}

impl Media {
    pub fn follow(&mut self, path: Option<&PathBuf>, enabled: bool, position: f64) -> bool {
        // Streams get their analysis directly from mpv. Keep the active
        // thumbnail and in-memory lyrics when toggling the visualizer.
        if self.path.as_ref() == path && path.is_some_and(|p| crate::online::video_id(p).is_some())
        {
            return false;
        }
        if self.path.as_ref() == path
            && self.enabled == enabled
            && (!enabled || (self.start..self.start + WINDOW).contains(&position))
        {
            return false;
        }
        let start = (position / WINDOW).floor() * WINDOW;
        *self = Self {
            path: path.cloned(),
            enabled,
            start,
            pending: path.map(|_| Instant::now() + Duration::from_millis(110)),
            ..Default::default()
        };
        true
    }

    pub fn poll(&mut self) -> Option<DynamicImage> {
        if self.pending.is_some_and(|when| Instant::now() >= when) {
            self.pending = None;
            let path = self.path.clone()?;
            let (tx, rx) = mpsc::channel();
            self.rx = Some(rx);
            let (enabled, start) = (self.enabled, self.start);
            thread::spawn(move || {
                let (art, lyrics) = assets(&path);
                if tx.send(Update::Art(art, lyrics)).is_ok()
                    && enabled
                    && crate::online::video_id(&path).is_none()
                {
                    analyze(&path, start, &tx);
                    let _ = tx.send(Update::Complete);
                }
            });
        }
        let mut image = None;
        if let Some(rx) = &self.rx {
            for event in rx.try_iter() {
                match event {
                    Update::Art(img, lyrics) => {
                        image = Some(img);
                        // An explicit download may finish before an earlier art request.
                        if self.lyrics.lines.is_empty() {
                            self.lyrics = lyrics;
                        }
                    }
                    Update::Frames(batch) => self.frames.extend(batch),
                    Update::Complete => self.complete = true,
                }
            }
        }
        image
    }

    pub fn frame(&self, time: f64) -> Option<&Analysis> {
        self.frames
            .get(((time - self.start) * RATE as f64 / HOP as f64) as usize)
    }
}

pub(crate) fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut source = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    source.limits(limits);
    source.decode().ok()
}

pub(crate) fn assets(path: &Path) -> (DynamicImage, Lyrics) {
    if let Some(id) = crate::online::video_id(path) {
        let cover = crate::online::thumbnail(id)
            .map(|img| fit_art(trim_bars(img)))
            .unwrap_or_else(sleeve);
        return (cover, Lyrics::default());
    }
    let file = lofty::read_from_path(path).ok();
    let mut art = None;
    let mut words = ["lilt.lrc", "lrc", "LRC", "txt", "TXT"]
        .iter()
        .filter_map(|ext| fs::read_to_string(path.with_extension(ext)).ok())
        .find(|text| !text.trim().is_empty());
    if let Some(file) = file {
        for tag in file.tags() {
            if art.is_none()
                && let Some(pic) = tag
                    .get_picture_type(PictureType::CoverFront)
                    .or_else(|| tag.pictures().first())
            {
                art = decode(pic.data());
            }
            if words.is_none() {
                words = tag
                    .get_string(ItemKey::Lyrics)
                    .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
                    .map(str::to_owned);
            }
        }
    }
    if art.is_none()
        && let Some(parent) = path.parent()
    {
        'search: for base in [
            "", "cover", "Cover", "folder", "Folder", "front", "Front", "album",
        ] {
            for ext in ["jpg", "jpeg", "png", "webp", "JPG", "PNG"] {
                let candidate = if base.is_empty() {
                    path.with_extension(ext)
                } else {
                    parent.join(format!("{base}.{ext}"))
                };
                if let Ok(bytes) = fs::read(candidate)
                    && let Some(img) = decode(&bytes)
                {
                    art = Some(img);
                    break 'search;
                }
            }
        }
    }
    let art = art
        .map(|img| fit_art(trim_bars(img)))
        .unwrap_or_else(sleeve);
    (art, Lyrics::parse(words.as_deref().unwrap_or_default()))
}

// Keep the lettering and faces of landscape thumbnails intact. Use a soft
// extension of the cover as the matte for a square terminal tile.
fn fit_art(img: DynamicImage) -> DynamicImage {
    let (w, h) = img.dimensions();
    let side = w.max(h).min(800);
    let pixel = img.get_pixel(0, h / 2);
    let flat_sides = w > h
        && (0..24).all(|i| {
            [0, (w - h) / 3, w - 1 - (w - h) / 3, w - 1]
                .into_iter()
                .all(|x| {
                    let p = img.get_pixel(x, i * h / 24);
                    (0..3).all(|ch| p[ch].abs_diff(pixel[ch]) < 18)
                })
        });
    if flat_sides || w.abs_diff(h) * 10 <= side {
        return img.resize_to_fill(side, side, FilterType::Triangle);
    }
    let mut matte = img
        .resize_to_fill(48, 48, FilterType::Triangle)
        .blur(5.)
        .brighten(-35)
        .resize_exact(side, side, FilterType::Triangle);
    let fit = img.resize(side, side, FilterType::Triangle);
    image::imageops::overlay(
        &mut matte,
        &fit,
        ((side - fit.width()) / 2).into(),
        ((side - fit.height()) / 2).into(),
    );
    matte
}

// Some video thumbnails are padded with black bars before embedding.
// Require matching top and bottom edges to avoid cropping dark square covers.
fn trim_bars(img: DynamicImage) -> DynamicImage {
    let (w, h) = img.dimensions();
    if w < 80 || h < 60 {
        return img;
    }
    let black = |y| (1..32).all(|i| img.get_pixel(i * w / 32, y).0[..3].iter().all(|&v| v < 22));
    let bars = (0..h / 4)
        .take_while(|&i| black(i) && black(h - i - 1))
        .count() as u32;
    if bars >= h / 15 && bars < h / 4 {
        img.crop_imm(0, bars, w, h - 2 * bars)
    } else {
        img
    }
}

// Default sleeve: a grooved vinyl record on a diagonally split two-tone jacket.
pub fn sleeve() -> DynamicImage {
    let img = RgbImage::from_fn(480, 480, |x, y| {
        let (u, v) = (x as f32 / 480., y as f32 / 480.);
        let (dx, dy) = (u - 0.5, v - 0.5);
        let r = dx.hypot(dy);
        let light = (dx.atan2(dy) * 2. + 0.8).cos().max(0.).powi(5);
        let grain = (((x * 71) ^ (y * 103)) % 11) as f32;
        let rgb = if r < 0.018 {
            [18., 20., 32.]
        } else if r < 0.142 {
            if dy + dx * 0.4 < -0.018 {
                [255., 190., 126.]
            } else {
                [249., 110., 105.]
            }
        } else if r < 0.422 {
            let groove = if r < 0.16 || r > 0.404 {
                0.
            } else {
                (r * 680.).cos() * 7.
            };
            let k = groove + light * 52.;
            [15. + k, 20. + k, 36. + k * 1.3]
        } else if v + u * 0.52 > 0.85 {
            [88. + u * 48., 64. + v * 32., 176. + u * 56.]
        } else {
            [61. + v * 78., 210. + v * 29., 197. + u * 46.]
        };
        Rgb(rgb.map(|c| (c + grain - 5.) as u8))
    });
    img.into()
}

// Analyze mono samples independently of the audio output. A seek only changes the
// frame index. Dropping the receiver cancels the old decoder on the next batch.
fn analyze(path: &Path, start: f64, tx: &Sender<Update>) {
    let mut batch = Vec::with_capacity(12);
    analyze_clip(path, start, WINDOW, |frame| {
        batch.push(frame);
        batch.len() < 12 || tx.send(Update::Frames(std::mem::take(&mut batch))).is_ok()
    });
    if !batch.is_empty() {
        let _ = tx.send(Update::Frames(batch));
    }
}

pub fn analyze_clip(path: &Path, start: f64, length: f64, mut emit: impl FnMut(Analysis) -> bool) {
    let Ok(mut child) = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-ss",
            &start.to_string(),
            "-i",
        ])
        .arg(path)
        .args([
            "-t",
            &length.to_string(),
            "-vn",
            "-ac",
            "1",
            "-ar",
            &RATE.to_string(),
            "-f",
            "f32le",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let mut pipe = child.stdout.take().unwrap();
    let mut analyzer = Analyzer::new();
    let mut samples: Samples = [0; HOP * 4];
    while pipe.read_exact(&mut samples).is_ok() {
        if !emit(analyzer.push(&samples)) {
            let _ = child.kill();
            break;
        }
    }
    drop(pipe);
    let _ = child.wait();
}
