//! Analyze streams on a separate mpv audio-filter branch. Only eight RMS
//! readings and a timestamp leave the player per hop. No second HTTP stream,
//! PCM files, desktop audio capture, or change to the audible branch.
use crate::media::{Analysis, BANDS, Dynamics, TRACE};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    sync::mpsc::{self, Receiver},
    thread,
};

pub(super) const FILTER: &str = concat!(
    "lavfi=[asplit=2[out][tap];[tap]aformat=channel_layouts=mono,aresample=24000,",
    "asetnsamples=n=512:p=0,acrossover=split=90 180 360 720 1440 2880 5760",
    "[a][b][c][d][e][f][g][h];[a][b][c][d][e][f][g][h]",
    "join=inputs=8:channel_layout=7.1:map=0.0-FL|1.0-FR|2.0-FC|3.0-LFE|4.0-BL|5.0-BR|6.0-SL|7.0-SR,",
    "astats=metadata=1:reset=1:measure_overall=none:measure_perchannel=RMS_level,",
    r"ametadata=mode=print:file='pipe\:1':direct=1,anullsink]",
);

type Levels = (f64, [f32; 8]);
pub(super) struct Meter {
    rx: Receiver<Levels>,
    dynamics: Dynamics,
    buffer: VecDeque<(f64, Analysis)>,
}

impl Meter {
    pub(super) fn new(pipe: impl Read + Send + 'static) -> Self {
        let (tx, rx) = mpsc::sync_channel(128);
        thread::spawn(move || {
            let mut time = None;
            let mut levels = [0.; 8];
            let mut count = 0;
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if let Some((_, pts)) = line.split_once("pts_time:") {
                    time = pts.parse::<f64>().ok().filter(|n| n.is_finite());
                    count = 0;
                } else if let Some((_, level)) = line.split_once(".RMS_level=")
                    && let Some(pts) = time
                    && let Ok(db) = level.parse::<f32>()
                    && !db.is_nan()
                {
                    levels[count] = 10f32.powf(db.min(0.) / 20.);
                    count += 1;
                    if count == levels.len() {
                        // A slow UI must never hold up audio playback.
                        let _ = tx.try_send((pts, levels));
                        time = None;
                    }
                }
            }
        });
        Self {
            rx,
            dynamics: Dynamics::default(),
            buffer: VecDeque::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.buffer.clear();
        self.dynamics = Dynamics::default();
        self.rx.try_iter().for_each(drop);
    }

    pub(super) fn poll(&mut self) {
        for (time, levels) in self.rx.try_iter() {
            if self
                .buffer
                .back()
                .is_some_and(|(last, _)| time < *last || time - last > 0.5)
            {
                self.buffer.clear();
                self.dynamics = Dynamics::default();
            }
            let peaks = std::array::from_fn(|i| {
                let x = i as f32 * 7. / (BANDS - 1) as f32;
                let j = x as usize;
                let v = levels[j] + (levels[(j + 1).min(7)] - levels[j]) * x.fract();
                (v * 256.).powi(2)
            });
            let energy = |slice: &[f32]| slice.iter().map(|x| x * x).sum::<f32>().sqrt();
            let rms = [
                energy(&levels[..2]),
                energy(&levels[2..6]),
                energy(&levels[6..]),
            ];
            // Energy-weighted center of the tonal octaves.
            let sum = levels[..6].iter().sum::<f32>();
            let octave = levels[..6]
                .iter()
                .enumerate()
                .map(|(i, v)| i as f32 * v)
                .sum::<f32>();
            let pitch = if sum > 0.001 {
                64. * 2f32.powf(octave / sum)
            } else {
                0.
            };
            let frame = self.dynamics.measure(rms, peaks, pitch, [0.; TRACE]);
            self.buffer.push_back((time, frame));
            if self.buffer.len() > 128 {
                self.buffer.pop_front();
            }
        }
    }

    pub(super) fn frame(&self, time: f64) -> Option<&Analysis> {
        // mpv decodes ahead of the speakers. Use presentation time, not arrival time.
        self.buffer
            .iter()
            .rev()
            .find(|(pts, _)| *pts <= time + 0.025 && *pts >= time - 0.24)
            .map(|(_, f)| f)
    }
}
