use super::*;
use crate::{
    library::Visualizer,
    media::{Analysis, TRACE},
};
use std::f32::consts::{PI, TAU};

pub(super) struct Motion {
    last: Instant,
    position: Option<f64>,
    output: bool,
    bands: [f32; BANDS],
    trace: [f32; TRACE],
    pulses: [f32; 32],
    delay: f32,
    phase: f32,
    level: f32,
    bass: f32,
    mids: f32,
    treble: f32,
    hit: f32,
    lyric: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            last: Instant::now(),
            position: None,
            output: false,
            bands: [0.; BANDS],
            trace: [0.; TRACE],
            pulses: [0.; 32],
            delay: 0.,
            phase: 0.,
            level: 0.,
            bass: 0.,
            mids: 0.,
            treble: 0.,
            hit: 0.,
            lyric: 0.,
        }
    }
}

fn follow(current: &mut f32, target: f32, dt: f32, release: f32) {
    let speed = if target > *current { 66. } else { release };
    *current += (target - *current) * (1. - (-dt * speed).exp());
}

fn sample(values: &[f32], x: f32) -> f32 {
    let last = values.len() - 1;
    let x = x.clamp(0., last as f32);
    let i = x as usize;
    let blend = 0.5 - 0.5 * (x.fract() * PI).cos();
    values[i] * (1. - blend) + values[(i + 1).min(last)] * blend
}

impl Motion {
    pub(super) fn tick(&mut self, app: &App) {
        let now = Instant::now();
        let pos = app.visual_time();
        let output = app.monitor.is_some();
        if output != self.output
            || (!output && self.position.is_some_and(|p| (pos - p).abs() > 0.35))
        {
            *self = Self::default();
        }
        let dt = now
            .saturating_duration_since(self.last)
            .as_secs_f32()
            .min(0.1);
        self.last = now;
        self.position = Some(pos);
        self.output = output;
        let (frame, gain) = if let Some(monitor) = &app.monitor {
            (monitor.frame(), 1.)
        } else {
            if !app.player.active || app.player.paused {
                return;
            }
            (app.media.frame(pos), app.visual_gain())
        };
        let lyric = if app.player.active && !app.player.paused && app.visual_gain() > 0. {
            app.media
                .lyrics
                .cue(pos)
                .map_or(0., |cue| (-cue.age * 6.5).exp())
        } else {
            0.
        };
        self.advance(frame, gain, lyric, dt);
    }

    fn advance(&mut self, frame: Option<&Analysis>, gain: f32, lyric: f32, dt: f32) {
        // Keep loudness, spectral balance, and new onsets separate. A sustained
        // chord should never produce the same impulse as a fresh kick.
        let response = |f: fn(&Analysis) -> f32, scale: f32| {
            gain * (1. - (-frame.map_or(0., f) * scale).exp())
        };
        follow(&mut self.level, response(|s| s.level, 6.), dt, 15.);
        follow(&mut self.bass, response(|s| s.bass, 9.), dt, 12.);
        follow(&mut self.mids, response(|s| s.mids, 10.), dt, 17.);
        follow(&mut self.treble, response(|s| s.treble, 30.), dt, 22.);
        follow(&mut self.hit, response(|s| s.attack, 16.), dt, 10.);
        self.lyric = lyric * gain;
        for (i, value) in self.trace.iter_mut().enumerate() {
            let sample = frame.map_or(0., |f| f.trace[i]);
            *value += (gain * (sample * 4.5).tanh() - *value) * (1. - (-dt * 22.).exp());
        }
        for (i, value) in self.bands.iter_mut().enumerate() {
            follow(value, frame.map_or(0., |f| f.bands[i]) * gain, dt, 15.);
        }
        self.delay += dt * 60.;
        while self.delay >= 1. {
            self.pulses.rotate_right(1);
            self.pulses[0] = self.hit + 0.36 * self.lyric;
            self.delay -= 1.;
        }
        let spin = 2.4 * self.level + 2.1 * self.bass + 4.8 * self.hit + 1.8 * self.lyric;
        self.phase = (self.phase + dt * spin) % (100. * TAU);
    }

    fn magnitude(&self, x: f32) -> f32 {
        let pos = x.clamp(0., 1.) * (BANDS - 1) as f32;
        let i = pos as usize;
        let next = (i + 1).min(BANDS - 1);
        self.bands[i] + (self.bands[next] - self.bands[i]) * pos.fract()
    }

    pub(super) fn draw(
        &self,
        f: &mut Frame,
        r: Rect,
        app: &App,
        t: Theme,
        tone: Color,
        ratio: f32,
    ) {
        if r.width < 2 || r.height < 2 {
            return;
        }
        let playing = self.output || (app.player.active && !app.player.paused);
        let spark = (self.hit * 0.65 + self.lyric * 0.42).min(0.74);
        let a = if playing {
            gradient(t.accent, t.fg, spark)
        } else {
            t.muted
        };
        let b = if playing {
            gradient(t.secondary, tone, 0.4)
        } else {
            t.sub
        };
        if app.db.visualizer == Visualizer::Spectrum {
            self.columns(f, r, a, b);
            return;
        }
        let mut dots = Canvas::new(r);
        match app.db.visualizer {
            Visualizer::Sphere => {
                self.sphere(&mut dots, ratio / 2.);
                // One light source, with the sleeve reflected on the lit side.
                let reflection = gradient(a, tone, if playing { 0.95 } else { 0.45 });
                dots.render(f, t, |x, y| {
                    let u = (x - 0.5) * r.width as f32 / (r.height as f32 * ratio);
                    let v = y - 0.53;
                    let wash = (0.5 + u + 0.85 * v).clamp(0., 1.);
                    gradient(reflection, gradient(a, b, wash), wash)
                });
                return;
            }
            Visualizer::Cube => self.cube(&mut dots, ratio / 2.),
            Visualizer::Wave => self.wave(&mut dots),
            Visualizer::Spectrum => unreachable!(),
        }
        dots.render(f, t, |x, _| gradient(a, b, x));
    }

    // A low-pass version of the PCM trace steers a family of flowing curves.
    // The last half-second of attacks travels from the middle to both edges.
    fn wave(&self, dots: &mut Canvas) {
        let mid = (dots.height / 2) as f32;
        let p = self.phase;
        let strands = (dots.height / 6).clamp(3, 9);
        for x in 0..dots.width {
            let u = x as f32 / (dots.width - 1) as f32;
            let edge = (PI * u).sin().max(0.).sqrt();
            let distance = (2. * u - 1.).abs();
            let delay = distance * (self.pulses.len() - 1) as f32;
            let pulse = sample(&self.pulses, delay);
            let angle = u * TAU;
            let index = u * (TRACE - 1) as f32;
            let trace = (sample(&self.trace, index - 1.)
                + 2. * sample(&self.trace, index)
                + sample(&self.trace, index + 1.))
                * 0.25;
            let lift = 0.38 * self.mids * (1.45 * angle - p * 0.74).sin()
                + 0.18 * self.level * (2.4 * angle + p * 0.63).sin()
                + 0.29 * trace;
            let swell = 0.44 * self.bass + 0.54 * pulse + 0.15 * self.lyric;
            for n in 0..=strands {
                let z = 2. * n as f32 / strands as f32 - 1.;
                let curl = (1.7 * angle - p + 1.5 * z).sin();
                let fold = (3. * angle + p * 0.82 - z).cos();
                let ripple = self.treble * 0.09 * (6. * angle - 1.4 * p + 2. * z).sin();
                let shape = lift
                    + swell * (0.74 * curl + 0.26 * fold)
                    + z * (0.16 * self.level + 0.24 * pulse)
                    + ripple;
                let y = mid + (mid - 1.) * edge * (1.5 * shape).tanh();
                let light = 0.23 + 0.82 * z.abs().powi(3) + 0.30 * pulse;
                dots.strand(n, x, y, light);
            }
        }
    }

    // Spin a latitude mesh in three dimensions, then perspective-project it onto
    // the Braille lattice. Fixed sampling keeps the dots attached as it pulses.
    fn globe(&self, dots: &mut Canvas, aspect: f32, radius: f32, scale: f32) {
        let cx = (dots.width - 1) as f32 * 0.5;
        let cy = (dots.height - 1) as f32 * 0.53;
        let bands = (radius * 1.16).round().clamp(8., 64.) as usize;
        let spin = self.phase * 0.22;
        let (st, ct) = (0.50 + 0.30 * (self.phase * 0.07).sin()).sin_cos();
        let (sr, cr) = (-0.40 + 0.20 * (self.phase * 0.05).cos()).sin_cos();
        for row in 0..=bands {
            let lat = row as f32 / bands as f32;
            let (y, ring) = (PI * (lat - 0.5)).sin_cos();
            // Quantize meridians so they converge at the poles.
            let count = (TAU * radius / 1.84).round().max(8.) as usize;
            let stride = if ring < 0.18 {
                4
            } else if ring < 0.45 {
                2
            } else {
                1
            };
            let pulse = 1. + 0.046 * self.magnitude(lat) + 0.025 * self.lyric;
            for col in (0..count).step_by(stride) {
                let longitude = TAU * col as f32 / count as f32;
                let (s, c) = (spin + longitude + 0.26 * y).sin_cos();
                let (x, z) = (ring * c, ring * s);
                let (v, z) = (y * ct - z * st, y * st + z * ct);
                if z < 0.20 {
                    continue;
                }
                let (x, y) = (x * cr - v * sr, x * sr + v * cr);
                let d = radius * scale * pulse / (1. - z * 0.20);
                let light = (-0.54 * x - 0.60 * y + 0.59 * z).max(0.);
                let glint = (longitude * 5. + y * 3.).cos().max(0.).powi(6);
                let intensity =
                    0.29 + z * 0.38 + light.powi(3) * (0.82 + 0.16 * self.hit) + glint * z * 0.26;
                dots.dot(
                    (cx + x * aspect * d).round() as usize,
                    (cy + y * d).round() as usize,
                    intensity,
                );
            }
        }
    }

    // Reflect the frequency axis so kicks raise both shoulders.
    fn sphere(&self, dots: &mut Canvas, aspect: f32) {
        let cx = (dots.width - 1) as f32 * 0.5;
        let cy = (dots.height - 1) as f32 * 0.5;
        let radius = 0.89 * cy.min(cx / aspect);
        let p = self.phase;
        let kick = (1.4 * self.hit + 0.44 * self.bass.powi(2)).min(1.);
        let core = 0.60 + 0.07 * self.level + 0.07 * self.bass + 0.055 * kick;
        self.globe(dots, aspect, radius * 0.54, core / 0.66);
        let count = (TAU * radius * aspect.max(1.) * 1.35).ceil() as usize;
        let layers = (radius / 6.).clamp(2., 8.) as usize;
        for i in 0..count {
            let theta = TAU * i as f32 / count as f32;
            let (dx, dy) = theta.sin_cos();
            let angle = theta.min(TAU - theta);
            let band = self.magnitude((angle / PI).powf(1.55));
            let shoulder = (angle - 0.69 - 0.04 * (p * 0.9).sin()) / (0.17 + 0.05 * self.bass);
            let ears = (-shoulder * shoulder).exp() * (0.12 * self.bass + 0.43 * kick);
            let ripple = 0.04 * self.mids * (6. * angle - p).sin()
                + 0.03 * self.treble * (14. * angle + 1.8 * p).sin();
            let crest = 0.058 * self.hit * (9. * angle + 2. * p).sin()
                + 0.035 * self.lyric * (5. * angle - p).cos();
            let rim = core + 0.02 + 0.105 * band + 0.042 * self.level + ripple;
            let center = cy * 1.06;
            let vertical = if dy > 0. { center } else { 2. * cy - center };
            let limit = 0.99 / (dy.abs() * radius / vertical).max(dx.abs() * aspect * radius / cx);
            let extra = (rim + ears + crest - core).max(0.02);
            let room = limit - core;
            let outer = core + extra / (1. + (extra / room).powi(6)).powf(1. / 6.);
            let mut dot = |distance: f32, light: f32| {
                let x = cx + dx * radius * distance * aspect;
                let y = center - dy * radius * distance;
                dots.dot(x.round() as usize, y.round() as usize, light);
            };
            // Keep individual strands visible even on a large, loud frame.
            if radius > 25. {
                dot(core - 1. / radius, 1.08);
            }
            for n in 0..=layers {
                let z = n as f32 / layers as f32;
                let light = if n == 0 {
                    1.15 + 0.26 * kick
                } else if n == layers {
                    0.92 + 0.17 * self.hit
                } else {
                    0.33 + 0.25 * z
                };
                dot(core + z * (outer - core), light);
            }
            if i % 5 == 0 && kick > 0.14 {
                let spray = (0.5 + 0.5 * (37. * theta + 3. * p).sin()) * kick;
                dot((outer + 0.14 * spray).min(limit), 0.65 * spray);
            }
        }
    }

    fn cube(&self, dots: &mut Canvas, aspect: f32) {
        let (cx, cy) = (
            (dots.width - 1) as f32 * 0.5,
            (dots.height - 1) as f32 * 0.5,
        );
        let radius = cy.min(cx / aspect);
        let p = self.phase;
        let scale =
            radius * (0.37 + 0.12 * self.bass + 0.11 * self.hit + 0.04 * self.lyric).min(0.54);
        let (sx, cx_rot) = (0.52 + (p * 0.17).sin() * 0.48).sin_cos();
        let (sy, cy_rot) = (0.66 + p * 0.30).sin_cos();
        let (sz, cz_rot) = (0.32 * (p * 0.13).sin()).sin_cos();
        let project = |index: usize, size: f32| {
            let coord = |bit: usize| if index & bit == 0 { -size } else { size };
            let (x, y, z) = (coord(1), coord(2), coord(4));
            let (x, z) = (cy_rot * x + sy * z, -sy * x + cy_rot * z);
            let (y, z) = (cx_rot * y - sx * z, sx * y + cx_rot * z);
            let (x, y) = (cz_rot * x - sz * y, sz * x + cz_rot * y);
            let depth = scale * 5.5 / (5.5 - z);
            (cx + x * depth * aspect, cy + y * depth, z)
        };

        // Equalizer wings leave a clear silhouette around the rotating solid.
        let wing = cx - radius * aspect - 4.;
        if wing >= 6. {
            for n in (0..wing as usize).step_by(3) {
                let u = n as f32 / wing;
                let h = cy * (1. - 0.8 * u) * self.magnitude(u).powf(1.8) * 0.84;
                let left = wing - n as f32;
                for x in [left, 2. * cx - left] {
                    dots.line((x, cy - h), (x, cy + h), 0.7 - 0.46 * u);
                }
            }
        }
        let inner = 0.30 + 0.27 * self.mids + 0.15 * self.lyric;
        for i in 0..8 {
            let (x, y, z) = project(i, 1.);
            let (ix, iy, _) = project(i, inner);
            if radius >= 14. {
                dots.line((x, y), (ix, iy), 0.25 + 0.09 * z);
            }
            for bit in [1, 2, 4] {
                if i & bit != 0 {
                    continue;
                }
                let (x2, y2, z2) = project(i | bit, 1.);
                dots.line((x, y), (x2, y2), (0.83 + 0.24 * (z + z2)).max(0.38));
                if radius >= 10. {
                    let (x2, y2, _) = project(i | bit, inner);
                    dots.line(
                        (ix, iy),
                        (x2, y2),
                        0.55 + 0.65 * self.hit + 0.25 * self.lyric,
                    );
                }
            }
            if radius > 16. && z > 0. {
                dots.line((x - 1., y), (x + 1., y), 1.4);
                dots.line((x, y - 1.), (x, y + 1.), 1.4);
            }
        }
    }

    fn columns(&self, f: &mut Frame, r: Rect, a: Color, b: Color) {
        const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let n = r.width.div_ceil(2);
        for i in 0..n {
            let u = i as f32 / (n - 1).max(1) as f32;
            let amplitude = self.magnitude(u).powf(1.15);
            let height = (amplitude * f32::from(r.height) * 8.).round().max(1.) as u16;
            for y in 0..height.div_ceil(8).min(r.height) {
                let idx = (height - y * 8).min(8) - 1;
                f.buffer_mut()[(r.x + i * 2, r.bottom() - 1 - y)]
                    .set_char(BLOCKS[idx as usize])
                    .set_fg(gradient(
                        a,
                        b,
                        0.6 * u + 0.4 * f32::from(y) / f32::from(r.height),
                    ));
            }
        }
    }
}

// Braille provides a 2 x 4 dot grid per cell on plain UTF-8 terminals.
struct Canvas {
    area: Rect,
    width: usize,
    height: usize,
    cells: Vec<(u8, f32)>,
    previous: [usize; 10],
}
impl Canvas {
    fn new(area: Rect) -> Self {
        Self {
            area,
            width: area.width as usize * 2,
            height: area.height as usize * 4,
            cells: vec![(0, 0.); area.area() as usize],
            previous: [area.height as usize * 2; 10],
        }
    }

    fn dot(&mut self, x: usize, y: usize, intensity: f32) {
        const DOTS: [[u8; 4]; 2] = [[1, 2, 4, 64], [8, 16, 32, 128]];
        if x < self.width && y < self.height {
            let cell = &mut self.cells[(y / 4) * self.area.width as usize + x / 2];
            cell.0 |= DOTS[x % 2][y % 4];
            cell.1 = cell.1.max(intensity);
        }
    }

    fn strand(&mut self, index: usize, x: usize, y: f32, intensity: f32) {
        let prev = self.previous[index];
        let y = y.round() as usize;
        for j in y.min(prev)..=y.max(prev) {
            self.dot(x, j, intensity);
        }
        self.previous[index] = y;
    }

    fn line(&mut self, (x, y): (f32, f32), (end_x, end_y): (f32, f32), intensity: f32) {
        let (dx, dy) = (end_x - x, end_y - y);
        let n = dx.abs().max(dy.abs()).ceil().max(1.) as usize;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.dot(
                (x + dx * t).round() as usize,
                (y + dy * t).round() as usize,
                intensity,
            );
        }
    }

    fn render(self, f: &mut Frame, theme: Theme, tint_at: impl Fn(f32, f32) -> Color) {
        let width = self.area.width as usize;
        for (i, (bits, light)) in self.cells.into_iter().enumerate() {
            if bits == 0 {
                continue;
            }
            let (x, y) = (i % width, i / width);
            let tint = tint_at(
                (x as f32 + 0.5) / width as f32,
                (y as f32 + 0.5) / self.area.height as f32,
            );
            let color = if light > 1. {
                gradient(tint, theme.fg, (light - 1.) * 2.)
            } else {
                gradient(theme.bg, tint, light)
            };
            f.buffer_mut()[(self.area.x + x as u16, self.area.y + y as u16)]
                .set_char(char::from_u32(0x2800 + u32::from(bits)).unwrap())
                .set_fg(color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(motion: &Motion, cube: bool) -> Vec<u8> {
        let mut canvas = Canvas::new(Rect::new(0, 0, 96, 22));
        if cube {
            motion.cube(&mut canvas, 1.);
        } else {
            motion.wave(&mut canvas);
        }
        canvas.cells.into_iter().map(|(dots, _)| dots).collect()
    }

    #[test]
    fn sphere_rotates_a_shaded_core_and_flares_at_the_shoulders() {
        let render = |motion: &Motion| {
            let mut dots = Canvas::new(Rect::new(0, 0, 96, 36));
            motion.sphere(&mut dots, 1.);
            let mut shoulder = 0.;
            let mut core = Vec::new();
            let mut lit = (0., 0.);
            let mut shade = (0., 0.);
            for (i, (bits, light)) in dots.cells.iter().enumerate() {
                if *bits != 0 {
                    let x = (i % 96) as f32 * 2. - 95.;
                    let y = (i / 96) as f32 * 4. + 1.5 - 71.5 * 1.06;
                    let radius = x.hypot(y);
                    if radius < 25. {
                        core.push((i, *bits));
                        if x < 0. && y < 0. {
                            lit.0 += light;
                            lit.1 += 1.;
                        } else if x > 0. && y > 0. {
                            shade.0 += light;
                            shade.1 += 1.;
                        }
                    }
                    if y < 0. && x.abs() > 20. {
                        shoulder = f32::max(shoulder, radius);
                    }
                }
            }
            assert!(core.len() > 60);
            assert!(
                lit.0 / lit.1 > shade.0 / shade.1 + 0.18,
                "light must fall from the upper left"
            );
            (shoulder, core)
        };
        let (quiet, core) = render(&Motion::default());
        assert_ne!(
            core,
            render(&Motion {
                phase: 4.,
                ..Motion::default()
            })
            .1
        );
        let mut music = Motion {
            level: 0.5,
            bass: 0.55,
            ..Motion::default()
        };
        let steady = render(&music).0;
        music.hit = 1.;
        assert!(steady > quiet && render(&music).0 > steady * 1.3);
    }

    #[test]
    fn geometry_follows_sound_volume_and_timed_lyrics() {
        let frame = Analysis {
            bands: [0.6; BANDS],
            level: 0.28,
            bass: 0.22,
            mids: 0.12,
            treble: 0.025,
            attack: 0.14,
            trace: std::array::from_fn(|n| (n as f32 * 0.4).sin() * 0.25),
        };
        let advance = |volume, cue| {
            let mut motion = Motion::default();
            for _ in 0..4 {
                motion.advance(Some(&frame), volume, cue, 1. / 60.);
            }
            motion
        };
        let muted = advance(0., 1.);
        let quiet = advance(0.1, 0.);
        let mut loud = advance(1., 0.);
        let words = advance(1., 1.);
        assert_eq!(muted.phase, 0.);
        assert!(loud.phase > quiet.phase && loud.bass > quiet.bass);
        let rows = |motion: &Motion| {
            draw(motion, false)
                .chunks(96)
                .filter(|row| row.iter().any(|dot| *dot != 0))
                .count()
        };
        assert_eq!(rows(&muted), 1);
        assert!(rows(&quiet) < rows(&loud));
        for cube in [false, true] {
            assert_ne!(draw(&loud, cube), draw(&quiet, cube));
            assert_ne!(draw(&loud, cube), draw(&words, cube));
        }
        let cube = draw(&loud, true);
        for _ in 0..12 {
            loud.advance(Some(&frame), 1., 0., 1. / 60.);
        }
        assert_ne!(cube, draw(&loud, true));
        for _ in 0..60 {
            loud.advance(None, 0., 0., 1. / 60.);
        }
        assert_eq!(rows(&loud), 1);
    }
}
