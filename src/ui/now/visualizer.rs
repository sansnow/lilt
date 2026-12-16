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
    peaks: [f32; BANDS],
    falls: [f32; BANDS],
    string: StringWave,
    pub(super) pointer: pointer::Field,
    pitch: f32,
    tempo: f32,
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
            peaks: [0.; BANDS],
            falls: [0.; BANDS],
            string: StringWave::default(),
            pointer: pointer::Field::default(),
            pitch: 0.45,
            tempo: 0.,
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

// One string with pinned ends. A pluck near the bridge travels in both
// directions, reflects at the ends and slowly dissipates. The tension follows
// the pulse of the recording. Fixed-size storage keeps the simulation
// independent of terminal resolution.
const NODES: usize = 65;
struct StringWave {
    y: [f32; NODES],
    velocity: [f32; NODES],
}

impl Default for StringWave {
    fn default() -> Self {
        Self {
            y: [0.; NODES],
            velocity: [0.; NODES],
        }
    }
}

impl StringWave {
    fn step(&mut self, dt: f32, tempo: f32, pitch: f32, force: f32) {
        let speed = 42. + 14. * tempo;
        // Split late frames so speed * step < 1 (the wave equation's
        // stability limit). Use semi-implicit Euler and viscous damping.
        let steps = (dt * 120.).ceil().max(1.) as usize;
        let h = dt / steps as f32;
        let damp = (-4.5 * h).exp();
        let center = (NODES - 1) as f32 * (0.36 + 0.28 * pitch);
        for _ in 0..steps {
            for i in 1..NODES - 1 {
                let bend = self.y[i - 1] + self.y[i + 1] - 2. * self.y[i];
                let weight = (1. - (i as f32 - center).abs() / 4.).max(0.);
                let acceleration = speed * speed * bend - 34. * self.y[i] + force * weight;
                self.velocity[i] = (self.velocity[i] + acceleration * h) * damp;
            }
            for (node, velocity) in self.y.iter_mut().zip(&self.velocity) {
                *node += velocity * h;
            }
        }
    }
}

impl Motion {
    pub(super) fn tick(&mut self, app: &App) {
        self.tick_at(app, Instant::now());
    }

    fn tick_at(&mut self, app: &App, now: Instant) {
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
        let playing = app.player.active && !app.player.paused;
        let frame = if let Some(monitor) = &app.monitor {
            monitor.frame()
        } else if playing {
            app.analysis(pos)
        } else {
            return;
        };
        let lyric = if playing && !output {
            app.media
                .lyrics
                .cue(pos)
                .map_or(0., |cue| (-cue.age * 6.5).exp())
        } else {
            0.
        };
        self.advance(frame, lyric, dt);
    }

    fn advance(&mut self, frame: Option<&Analysis>, lyric: f32, dt: f32) {
        // Scale relative to the recent peak in the decoded song, before mpv
        // applies replay gain, output volume or mute. Keep pitch independent of
        // energy and retain the last note through a drum or breath.
        let reference = frame.map_or(1., |f| f.reference.max(0.004));
        let response = |f: fn(&Analysis) -> f32, scale: f32| {
            1. - (-frame.map_or(0., f) / reference * scale).exp()
        };
        follow(&mut self.level, response(|s| s.level, 1.6), dt, 12.);
        follow(&mut self.bass, response(|s| s.bass, 2.1), dt, 10.);
        follow(&mut self.mids, response(|s| s.mids, 2.0), dt, 14.);
        follow(&mut self.treble, response(|s| s.treble, 5.), dt, 20.);
        let strike = frame.map_or(0., |f| f.onset.max(1.5 * f.attack / reference).min(1.));
        follow(&mut self.hit, strike, dt, 9.);
        let ease = 1. - (-dt * 8.).exp();
        if let Some(note) = frame.filter(|f| f.pitch_hz > 0.) {
            let pitch = ((note.pitch_hz / 66.).log2() / 4.5).clamp(0., 1.);
            self.pitch += (pitch - self.pitch) * ease;
        }
        let tempo = frame.map_or(0., |f| f.bpm / 60.);
        self.tempo += (tempo - self.tempo) * (1. - (-dt * 3.).exp());
        self.lyric = lyric * self.level;
        for (i, value) in self.trace.iter_mut().enumerate() {
            let sample = frame.map_or(0., |f| f.trace[i] / reference);
            *value += ((sample * 0.75).tanh() - *value) * (1. - (-dt * 16.).exp());
        }
        for (i, value) in self.bands.iter_mut().enumerate() {
            follow(value, frame.map_or(0., |f| f.bands[i]), dt, 13.);
            // Ballistic peak markers fall freely until the column catches up.
            self.falls[i] += 3.8 * dt;
            self.peaks[i] -= self.falls[i] * dt;
            if self.peaks[i] <= *value {
                self.peaks[i] = *value;
                self.falls[i] = 0.;
            }
        }
        let spin =
            (2.3 + self.tempo * 1.1) * self.level + 1.6 * self.bass + 3.2 * self.hit + self.lyric;
        self.phase = (self.phase + dt * spin) % (100. * TAU);
        let force = 132. * self.hit + 70. * self.lyric + 36. * self.bass * self.phase.sin();
        self.string.step(dt, self.tempo, self.pitch, force);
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

    // Perspective ribbons trace the elastic string. Pitch controls the
    // wavelength, attack displaces the string and the decoded waveform bends
    // the front edge. Shallow back strands fade into the stage.
    fn wave(&self, dots: &mut Canvas) {
        let mid = (dots.height / 2) as f32;
        let p = self.phase;
        let strands = (dots.height / 8).clamp(3, 9);
        let cycles = 1.04 + 1.52 * self.pitch;
        for x in 0..dots.width {
            let u = x as f32 / (dots.width - 1) as f32;
            let edge = (PI * u).sin().max(0.).sqrt();
            let theta = (u - 0.5) * TAU;
            let bend = sample(&self.string.y, u * (NODES - 1) as f32);
            let idx = u * (TRACE - 1) as f32;
            let pcm = (sample(&self.trace, idx - 1.)
                + 2. * sample(&self.trace, idx)
                + sample(&self.trace, idx + 1.))
                * 0.25;
            // A moving fingertip plucks the nearest part of the ribbon.
            let distance = (2. * u - 1. - self.pointer.x).abs();
            let wake = self.pointer.horizontal(u)
                * (0.88 * self.pointer.y
                    + 0.26 * (distance * 15. - self.pointer.age * 19. + 1.4).sin());
            let lift = wake
                + 0.33 * self.mids * (theta * cycles - p * 0.8).sin()
                + 0.56 * bend.tanh()
                + 0.19 * pcm;
            let width = 0.38 * self.level + 0.30 * self.bass + 0.15 * self.lyric;
            let twist = theta * (cycles + 0.34) + p * 0.64;
            for i in 0..=strands {
                let z = i as f32 / strands as f32;
                let depth = (z - 0.5) * 2.;
                let shear = depth * (1.18 + 0.65 * self.hit);
                let strand = (twist - shear + bend * 0.37).sin();
                let harmonic = (2. * theta * cycles - p + depth).sin();
                let shape = lift
                    + width * strand
                    + depth * 0.22 * self.level
                    + 0.15 * self.treble * harmonic;
                let y = mid + (mid - 1.) * edge * (1.25 * shape).tanh();
                // The folded surface catches light as the crest turns toward us.
                let glint = (twist - shear).cos().max(0.).powi(6);
                let light = if i == strands {
                    1.1 + glint * 0.24 + self.hit * 0.16
                } else if i == 0 {
                    0.78 + self.lyric * 0.23
                } else {
                    0.24 + 0.43 * z + 0.14 * self.hit + 0.21 * glint
                };
                dots.strand(i, x, y, light);
            }
        }
    }

    // Rotate a wire globe in 3D, clipping back-facing lines before the
    // perspective divide. A tilted light, receding meridians and a restrained
    // standing wave on the surface make the depth legible even without color.
    fn globe(&self, dots: &mut Canvas, aspect: f32, radius: f32) {
        let cx = (dots.width - 1) as f32 * 0.5;
        let cy = (dots.height - 1) as f32 * 0.53;
        let p = self.phase;
        let spin = p * 0.21 - 1.45 * self.pointer.x * self.pointer.strength;
        let (st, ct) = (0.36 + 0.22 * (p * 0.09).sin() + 0.23 * self.pitch
            - 0.89 * self.pointer.y * self.pointer.strength)
            .sin_cos();
        let (sr, cr) = (-0.46 + 0.14 * (p * 0.06).sin()).sin_cos();
        let parallels = ((dots.height / 20).clamp(2, 8)) as i32;
        let mut previous = None;
        let mut project = |lat: f32, longitude: f32, emphasis: f32, start: bool| {
            let (y, ring) = lat.sin_cos();
            let (s, c) = (longitude + spin + 0.23 * y * self.mids).sin_cos();
            let (x, z) = (ring * c, ring * s);
            let (v, z) = (y * ct - z * st, y * st + z * ct);
            if z < 0.18 {
                previous = None;
                return;
            }
            let (x, y) = (x * cr - v * sr, x * sr + v * cr);
            let ripple = 0.035 * self.mids * ring * (3. * longitude + 4. * lat - p).sin()
                + 0.025 * self.hit * (lat * 6. - p).cos();
            let d = radius * (1. + ripple) / (1. - z * 0.18);
            let light = (-0.56 * x - 0.62 * y + 0.56 * z).max(0.);
            let intensity = 0.19 + 0.48 * z + light.powi(2) * 0.74 + emphasis;
            let point = (cx + x * aspect * d, cy + y * d);
            if !start && let Some(from) = previous {
                dots.line(from, point, intensity);
            }
            previous = Some(point);
        };
        // Connect adjacent projected samples instead of oversampling each
        // meridian. The line rasterizer covers gaps through a steep turn.
        let n = ((radius * aspect.max(1.) * 0.6).ceil() as usize).max(6);
        let meridians = parallels * 2 + 4;
        for row in -parallels..=parallels {
            let lat = row as f32 / (parallels + 1) as f32 * PI * 0.5;
            for i in 0..=4 * n {
                project(
                    lat,
                    i as f32 * TAU / (4 * n) as f32,
                    if row == 0 { 0.2 } else { 0. },
                    i == 0,
                );
            }
        }
        for col in 0..meridians {
            let longitude = col as f32 * TAU / meridians as f32;
            for i in 0..=2 * n {
                let lat = (i as f32 / (2 * n) as f32 - 0.5) * PI;
                project(lat, longitude, 0., i == 0);
            }
        }
    }

    fn sphere(&self, dots: &mut Canvas, aspect: f32) {
        let cx = (dots.width - 1) as f32 * 0.5;
        let cy = (dots.height - 1) as f32 * 0.5;
        let center = cy * 1.06;
        let radius = 0.94 * cy.min(cx / aspect);
        let p = self.phase;
        let kick = (1.25 * self.hit + 0.19 * self.bass.powi(2)).min(1.);
        let core = 0.59 + 0.055 * self.level + 0.06 * self.bass + 0.05 * kick;
        self.globe(dots, aspect, radius * core * 0.93);

        // Mirror the spectrum on a single halo. A kick pushes two lobes
        // out of the rim, with the geometry bounded by the viewport.
        let count = (TAU * radius * aspect.max(1.) * 1.2).ceil() as usize;
        let layers = (radius / 14.).clamp(1., 4.) as usize;
        for i in 0..count {
            let theta = TAU * i as f32 / count as f32;
            let (dx, dy) = theta.sin_cos();
            let angle = theta.min(TAU - theta);
            let band = self.magnitude((angle / PI).powf(1.5));
            let shoulder = (angle - 0.62 - 0.18 * self.pitch) / (0.20 + 0.06 * self.bass);
            let flare = (-shoulder * shoulder).exp() * (0.082 * self.bass + 0.44 * kick);
            let ripple = 0.045 * self.mids * (5. * angle - p).sin()
                + 0.028 * self.treble * (11. * angle + 1.8 * p).sin()
                + 0.035 * self.lyric * (4. * angle - p).cos();
            let pull = self.pointer.strength
                * (dx * self.pointer.x - dy * self.pointer.y)
                    .clamp(0., 1.)
                    .powi(6);
            let extra = (0.04 + 0.36 * pull + 0.13 * band.powi(2) + flare + ripple).max(0.025);
            let vertical = if dy > 0. { center } else { 2. * cy - center };
            let limit = 0.98 / (dy.abs() * radius / vertical).max(dx.abs() * aspect * radius / cx);
            let outer = core + extra / (1. + (extra / (limit - core)).powi(6)).powf(1. / 6.);
            let mut dot = |distance: f32, light: f32| {
                let x = cx + dx * radius * distance * aspect;
                let y = center - dy * radius * distance;
                dots.dot(x.round() as usize, y.round() as usize, light);
            };
            dot(core, 0.96 + 0.27 * dy - 0.13 * dx);
            for n in 1..=layers {
                let z = n as f32 / layers as f32;
                let light = if n == layers {
                    0.73 + 0.46 * kick + 0.16 * band + 0.45 * pull
                } else {
                    0.22 + 0.14 * z
                };
                dot(core + z * (outer - core), light);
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
        let (sx, cx_rot) = (0.52 - self.pointer.strength * self.pointer.y * 1.1
            + (p * 0.17).sin() * 0.48)
            .sin_cos();
        let (sy, cy_rot) =
            (0.66 + self.pointer.strength * self.pointer.x * 1.25 + p * 0.30).sin_cos();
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
            let amplitude = self.pointer.bar(u, self.magnitude(u).powf(1.35));
            let height = (amplitude * f32::from(r.height) * 8.).round().max(1.) as u16;
            let peak = sample(&self.peaks, u * (BANDS - 1) as f32).powf(1.35);
            let top = (peak * (r.height - 1) as f32).round() as u16;
            if top > height.div_ceil(8) {
                f.buffer_mut()[(r.x + i * 2, r.bottom() - 1 - top)]
                    .set_char('▔')
                    .set_fg(gradient(a, b, u));
            }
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

    fn chord() -> Analysis {
        Analysis {
            bands: [0.6; BANDS],
            level: 0.28,
            bass: 0.22,
            mids: 0.12,
            treble: 0.025,
            attack: 0.14,
            pitch_hz: 220.,
            bpm: 120.,
            onset: 0.6,
            reference: 0.28,
            trace: std::array::from_fn(|n| (n as f32 * 0.4).sin() * 0.25),
        }
    }

    #[test]
    fn mute_and_volume_do_not_change_the_motion() {
        let mut app = App::new(crate::library::Library::default()).unwrap();
        app.media.frames.push(chord());
        app.player.active = true;
        let render = |app: &App| {
            let mut motion = Motion::default();
            for _ in 0..16 {
                motion.tick_at(app, motion.last + std::time::Duration::from_millis(16));
            }
            assert!(motion.phase > 0.);
            let mut sphere = Canvas::new(Rect::new(0, 0, 80, 22));
            motion.sphere(&mut sphere, 1.);
            (
                draw(&motion, false),
                draw(&motion, true),
                sphere.cells,
                motion.bands,
                motion.peaks,
            )
        };
        let original = render(&app);
        app.db.volume = 0;
        assert_eq!(original, render(&app));
        app.db.volume = 100;
        app.player.muted = true;
        assert_eq!(original, render(&app));
    }

    #[test]
    fn geometry_follows_pitch_tempo_attacks_and_timed_lyrics() {
        let advance = |frame, cue| {
            let mut motion = Motion::default();
            for _ in 0..28 {
                motion.advance(Some(&frame), cue, 1. / 60.);
            }
            motion
        };
        let mut music = advance(chord(), 0.);
        let words = advance(chord(), 1.);
        let note = advance(
            Analysis {
                pitch_hz: 880.,
                ..chord()
            },
            0.,
        );
        let slower = advance(
            Analysis {
                bpm: 80.,
                ..chord()
            },
            0.,
        );
        let steady = advance(
            Analysis {
                attack: 0.,
                onset: 0.,
                ..chord()
            },
            0.,
        );
        assert!(music.phase > slower.phase && music.pitch < note.pitch);
        assert_ne!(draw(&music, false), draw(&note, false));
        for cube in [false, true] {
            assert_ne!(draw(&music, cube), draw(&slower, cube));
            assert_ne!(draw(&music, cube), draw(&words, cube));
            assert_ne!(draw(&music, cube), draw(&steady, cube));
        }
        let before = draw(&music, false);
        for _ in 0..12 {
            music.advance(Some(&chord()), 0., 1. / 60.);
        }
        assert_ne!(before, draw(&music, false));
        music.advance(None, 0., 0.1);
        assert!(music.peaks[0] > music.bands[0]);
        for _ in 0..120 {
            music.advance(None, 0., 1. / 60.);
        }
        assert_eq!(
            draw(&music, false)
                .chunks(96)
                .filter(|row| row.iter().any(|dot| *dot != 0))
                .count(),
            1
        );
    }
}
