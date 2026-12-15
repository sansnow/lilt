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
    pub trace: [f32; TRACE],
}

pub(super) struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: [f32; SIZE],
    edges: [usize; BANDS + 1],
    pcm: [f32; SIZE],
    data: [Complex<f32>; SIZE],
    envelope: f32,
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
            envelope: 0.,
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
        let bands = std::array::from_fn(|i| {
            let peak = power[self.edges[i]..self.edges[i + 1]]
                .iter()
                .copied()
                .fold(0., f32::max);
            let db = 10. * (peak.max(1e-8) / 65536.).log10();
            ((db + 68. + 12. * i as f32 / BANDS as f32) / 60.).clamp(0., 1.)
        });

        // Integrate energy in linear space. The log-scaled spectrum is useful
        // for bars but masks most of the dynamic range of drums and voices.
        let rms =
            |bins: &[f32]| (bins.iter().sum::<f32>() / (SIZE * SIZE) as f32 * (16. / 3.)).sqrt();
        let bass = rms(&power[1..8]); // up to 187 Hz
        let mids = rms(&power[8..150]); // through 3.5 kHz
        let treble = rms(&power[150..]);
        let level = (bass * bass + mids * mids + treble * treble).sqrt();
        let transient = 0.65 * bass + 0.35 * level;
        let attack = (transient - self.envelope).max(0.);
        self.envelope += (transient - self.envelope) * 0.16;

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
        Analysis {
            bands,
            level,
            bass,
            mids,
            treble,
            attack,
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
