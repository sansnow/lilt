//! The file decoder and the optional output monitor feed identical 24 kHz PCM.
//! Each half-overlapping FFT window is centered on its playback timestamp.
use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::{f32::consts::TAU, sync::Arc};

pub const BANDS: usize = 40;
pub const TRACE: usize = 32;
pub(super) const RATE: usize = 24000;
pub(super) const HOP: usize = 512;
const SIZE: usize = 2 * HOP;
pub(super) type Samples = [u8; HOP * 4];

#[derive(Clone, Copy)]
pub struct Analysis {
    pub bands: [f32; BANDS],
    pub level: f32,
    pub bass: f32,
    pub mids: f32,
    pub treble: f32,
    pub attack: f32,
    pub pitch_hz: f32,
    pub bpm: f32,
    pub onset: f32,
    pub reference: f32,
    pub trace: [f32; TRACE],
}

// Keep a running autocorrelation of onset strength over a few seconds.
// The lag range covers 64–201 BPM with one extra tap on each side for
// sub-frame interpolation. A second beat helps reject syncopated off-beats.
const TAPS: usize = 90;
struct Rhythm {
    history: [f32; TAPS],
    dot: [f32; TAPS],
    norm: [f32; TAPS],
    frames: usize,
    bpm: f32,
}

impl Rhythm {
    fn push(&mut self, onset: f32) -> f32 {
        self.history.copy_within(..TAPS - 1, 1);
        self.history[0] = onset;
        self.frames += 1;
        for lag in 13..TAPS {
            let prev = self.history[lag];
            self.dot[lag] = 0.993 * self.dot[lag] + 2. * prev * onset;
            self.norm[lag] = 0.993 * self.norm[lag] + prev * prev + onset * onset;
        }
        if self.frames < 48 || !self.frames.is_multiple_of(8) {
            return self.bpm;
        }
        let score = |lag: usize| self.dot[lag] / (self.norm[lag] + 1e-4);
        let frames_per_minute = 60. * RATE as f32 / HOP as f32;
        let mut best = 0;
        let mut strongest = 0.24;
        for lag in 14..=44 {
            if self.frames <= 2 * lag {
                break;
            }
            let pulse = score(lag) + 0.33 * score(lag * 2);
            let locked = (frames_per_minute / lag as f32 - self.bpm).abs() < 8.;
            let weighted = if locked { pulse * 1.24 } else { pulse };
            if weighted > strongest {
                best = lag;
                strongest = weighted;
            }
        }
        if best == 0 || self.history[..48].iter().all(|&hit| hit < 0.04) {
            self.bpm = 0.;
        } else {
            let offset = peak_offset([score(best - 1), score(best), score(best + 1)]);
            let candidate = frames_per_minute / (best as f32 + offset);
            self.bpm = if self.bpm == 0. {
                candidate
            } else {
                self.bpm + 0.25 * (candidate - self.bpm)
            };
        }
        self.bpm
    }
}

fn peak_offset([lo, mid, hi]: [f32; 3]) -> f32 {
    ((hi - lo) / (2. * (2. * mid - lo - hi)).max(1e-6)).clamp(-0.5, 0.5)
}

// Interpolate the dominant tonal peak between FFT bins. No pitch is assigned
// to silence, percussive noise, or material outside the useful melodic range.
fn pitch(power: &[f32; SIZE / 2]) -> f32 {
    let mut bin = 3;
    let mut total = 0.;
    for i in 3..80 {
        total += power[i];
        if power[i] > power[bin] {
            bin = i;
        }
    }
    if power[bin] < 0.001
        || power[bin] < total * 0.07
        || power[bin] < power[bin - 1]
        || power[bin] < power[bin + 1]
    {
        return 0.;
    }
    let offset = peak_offset([bin - 1, bin, bin + 1].map(|i| power[i].max(1e-10).ln()));
    (bin as f32 + offset) * RATE as f32 / SIZE as f32
}

pub(super) struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: [f32; SIZE],
    edges: [usize; BANDS + 1],
    pcm: [f32; SIZE],
    data: [Complex<f32>; SIZE],
    dynamics: Dynamics,
}

pub(crate) struct Dynamics {
    envelope: f32,
    reference: f32,
    previous: [f32; BANDS],
    rhythm: Rhythm,
}

impl Analyzer {
    pub(super) fn new() -> Self {
        let mut edges = [1usize; BANDS + 1];
        for i in 1..=BANDS {
            edges[i] = (edges[i - 1] + 1).max((2. * 240f32.powf(i as f32 / BANDS as f32)) as usize);
        }
        Self {
            fft: FftPlanner::new().plan_fft_forward(SIZE),
            window: std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / SIZE as f32).cos()),
            edges,
            pcm: [0.; SIZE],
            data: [Complex::default(); SIZE],
            dynamics: Dynamics::default(),
        }
    }

    pub(super) fn push(&mut self, samples: &Samples) -> Analysis {
        self.pcm.copy_within(HOP.., 0);
        for (out, bytes) in self.pcm[HOP..].iter_mut().zip(samples.as_chunks::<4>().0) {
            let sample = f32::from_le_bytes(*bytes);
            *out = if sample.is_finite() {
                sample.clamp(-2., 2.)
            } else {
                0.
            };
        }
        for (i, bin) in self.data.iter_mut().enumerate() {
            *bin = Complex::new(self.pcm[i] * self.window[i], 0.);
        }
        self.fft.process(&mut self.data);
        let power: [f32; SIZE / 2] = std::array::from_fn(|i| self.data[i].norm_sqr());
        // Integrate energy in linear space. The log-scaled spectrum is useful
        // for bars but masks most of the dynamic range of drums and voices.
        let rms =
            |bins: &[f32]| (bins.iter().sum::<f32>() / (SIZE * SIZE) as f32 * (16. / 3.)).sqrt();
        let bass = rms(&power[1..8]); // up to 187 Hz
        let mids = rms(&power[8..150]); // through 3.5 kHz
        let treble = rms(&power[150..]);
        let peaks = std::array::from_fn(|i| {
            power[self.edges[i]..self.edges[i + 1]]
                .iter()
                .copied()
                .fold(0., f32::max)
        });
        // A short, downsampled oscilloscope trace, triggered at a rising edge
        // near the middle of the frame to keep steady notes visually coherent.
        let origin = (HOP / 2..HOP)
            .find(|&i| self.pcm[i - 1] <= 0. && self.pcm[i] > 0.)
            .unwrap_or(HOP / 2);
        let step = HOP / TRACE;
        let trace = std::array::from_fn(|i| {
            let start = origin + i * step;
            self.pcm[start..start + step].iter().sum::<f32>() / step as f32
        });
        self.dynamics
            .measure([bass, mids, treble], peaks, pitch(&power), trace)
    }
}

impl Default for Dynamics {
    fn default() -> Self {
        Self {
            envelope: 0.,
            reference: 0.,
            previous: [0.; BANDS],
            rhythm: Rhythm {
                history: [0.; TAPS],
                dot: [0.; TAPS],
                norm: [0.; TAPS],
                frames: 0,
                bpm: 0.,
            },
        }
    }
}

impl Dynamics {
    pub(crate) fn measure(
        &mut self,
        [bass, mids, treble]: [f32; 3],
        peaks: [f32; BANDS],
        pitch_hz: f32,
        trace: [f32; TRACE],
    ) -> Analysis {
        let level = (bass * bass + mids * mids + treble * treble).sqrt();
        let transient = 0.65 * bass + 0.35 * level;
        let attack = (transient - self.envelope).max(0.);
        self.envelope += (transient - self.envelope) * 0.16;

        // Follow the recording's peak with a slow release. Normalize visual
        // contrasts to that reference, without changing the physical RMS
        // values used for music recommendations. No player gain enters here.
        self.reference = (self.reference * 0.994).max(level).max(0.004);
        let peak_power = (256. * self.reference).powi(2);
        let mut flux = 0.;
        let bands = std::array::from_fn(|i| {
            let peak = peaks[i];
            let db = 10. * (peak / peak_power).max(1e-8).log10();
            let band = ((db + 53. + 12. * i as f32 / BANDS as f32) / 55.).clamp(0., 1.);
            flux += (band - self.previous[i]).max(0.).powi(2);
            band
        });
        self.previous = bands;
        let onset = (0.34 * flux.sqrt() + 0.63 * attack / self.reference - 0.12).clamp(0., 1.);

        Analysis {
            bands,
            level,
            bass,
            mids,
            treble,
            attack,
            pitch_hz,
            bpm: self.rhythm.push(onset),
            onset,
            reference: self.reference,
            trace,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(bin: usize, volume: f32) -> Samples {
        let mut audio = [0; HOP * 4];
        for (i, bytes) in audio.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let sample = volume * (TAU * i as f32 * bin as f32 / SIZE as f32).sin();
            bytes.copy_from_slice(&sample.to_le_bytes());
        }
        audio
    }

    #[test]
    fn interpolates_notes_and_ignores_gain_and_silence() {
        for hz in [93.75, 220., 440., 932.] {
            for gain in [0.045, 0.9] {
                let mut analyzer = Analyzer::new();
                let mut frame = None;
                for hop in 0..60 {
                    let mut audio = [0; HOP * 4];
                    for (i, bytes) in audio.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let t = (hop * HOP + i) as f32 / RATE as f32;
                        bytes.copy_from_slice(&(gain * (TAU * t * hz).sin()).to_le_bytes());
                    }
                    frame = Some(analyzer.push(&audio));
                }
                let frame = frame.unwrap();
                assert!((frame.pitch_hz - hz).abs() < 1., "{}", frame.pitch_hz);
                assert_eq!(frame.bpm, 0.);
                assert_eq!(frame.onset, 0.);
            }
        }
    }

    #[test]
    fn picks_up_rhythm_after_repeated_onsets_and_releases_it_in_silence() {
        for bpm in [76., 98., 120., 154.] {
            let mut analyzer = Analyzer::new();
            let mut tempo = 0.;
            for hop in 0..300 {
                let phase = (hop * HOP) as f32 / RATE as f32 * bpm / 60.;
                let frame = analyzer.push(&tone(4, (1. - 5. * phase.fract()).max(0.) * 0.8));
                tempo = frame.bpm;
            }
            assert!((tempo - bpm).abs() < 4., "expected {bpm}, got {tempo}");
            for _ in 0..64 {
                analyzer.push(&[0; HOP * 4]);
            }
            let frame = analyzer.push(&[0; HOP * 4]);
            assert_eq!(frame.bpm, 0.);
            assert_eq!(frame.pitch_hz, 0.);
            assert_eq!(frame.onset, 0.);
        }
    }

    #[test]
    fn separates_bass_midrange_and_treble_and_detects_kicks() {
        let mut analyzer = Analyzer::new();
        let bass = tone(4, 0.5);
        let first = analyzer.push(&bass);
        assert!(first.attack > 0.15);
        for _ in 0..32 {
            analyzer.push(&bass);
        }
        let sustained = analyzer.push(&bass);
        assert!(sustained.bass > 0.3 && sustained.mids < 0.001 && sustained.attack < 0.01);
        assert!(sustained.trace.iter().any(|v| v.abs() > 0.4));
        let mid = tone(42, 0.25);
        analyzer.push(&mid);
        let frame = analyzer.push(&mid);
        assert!(frame.mids > 0.15 && frame.bass < 0.001 && frame.treble < 0.001);
        let high = tone(256, 0.25);
        analyzer.push(&high);
        let frame = analyzer.push(&high);
        assert!(frame.treble > 0.15 && frame.mids < 0.001);
        let silence = [0; HOP * 4];
        analyzer.push(&silence);
        let quiet = analyzer.push(&silence);
        assert_eq!(quiet.level, 0.);
        assert_eq!(quiet.bands, [0.; BANDS]);
    }
}
