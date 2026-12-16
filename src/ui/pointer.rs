//! Each dot in the visualizer has a spring anchored to its original position.
//! Simulate the patch under the mouse and its wake, even between the strands.
//! That lets a new wave crest enter an existing pocket of displaced particles.
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Color,
};
use std::time::Instant;

// Braille bit order, in rows from top to bottom.
const MASKS: [u8; 8] = [1, 8, 2, 16, 4, 32, 64, 128];
const SETTLE: f32 = 1.6;

#[derive(Default)]
pub(super) struct Pointer {
    area: Rect,
    visible: bool,
    target: Option<Position>,
    previous: Option<Position>,
    changed: Option<Instant>,
    last: Option<Instant>,
    occupied: Vec<bool>,
    patches: Vec<Patch>,
    ink: Vec<Dot>,
}

struct Patch {
    at: Position,
    dots: [Spring; 8],
}

#[derive(Default, Clone, Copy)]
struct Spring {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
}

// A short segment in physical dot coordinates. Terminals report only
// whole cells and can coalesce several movements into one event.
#[derive(Clone, Copy)]
struct Sweep {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    inv_length_sq: f32,
}

struct Dot {
    at: Position,
    mask: u8,
    color: Color,
    faint: bool,
}

impl Pointer {
    pub fn begin_frame(&mut self) {
        if !self.visible {
            *self = Self::default();
        }
        self.visible = false;
    }

    pub fn active(&self) -> bool {
        self.visible
            && self
                .changed
                .is_some_and(|t| t.elapsed().as_secs_f32() < SETTLE)
    }

    pub fn movement(&mut self, point: Position) {
        let target = (self.visible && self.area.contains(point)).then_some(point);
        if self.target != target {
            self.target = target;
            self.changed = Some(Instant::now());
        }
    }

    pub fn scatter(&mut self, buffer: &mut Buffer, area: Rect, ratio: f32) {
        self.scatter_at(buffer, area, ratio, Instant::now());
    }

    fn scatter_at(&mut self, buffer: &mut Buffer, area: Rect, ratio: f32, now: Instant) {
        if self.area != area {
            *self = Self {
                area,
                ..Default::default()
            };
        }
        self.visible = true;
        let Some(changed) = self.changed else { return };
        let age = now.saturating_duration_since(changed).as_secs_f32();
        if age >= SETTLE && self.target.is_none() {
            *self = Self {
                area,
                visible: true,
                ..Default::default()
            };
            return;
        }

        // One terminal cell is two dots wide and four tall. Correct for the
        // font so the clearing around the cursor is round even in a wide pane.
        let sx = 2. / ratio.clamp(1.3, 2.7);
        let side = (area.width as f32 * 2. * sx).min(area.height as f32 * 4.);
        let radius = (1.5 + side * 0.17).clamp(4., 26.);
        if age < SETTLE {
            self.advance(now, sx, radius);
        } else {
            // Hold the clearing while hovered. On the next move start with
            // one tick, regardless of how long the cursor was parked.
            self.last = None;
        }

        // Read all source dots before depositing any displaced ones. A dot
        // must never be picked up a second time by a later cell in this pass.
        self.ink.clear();
        for patch in &self.patches {
            patch.lift(buffer, area, sx, &mut self.ink);
        }
        for dot in &self.ink {
            let cell = &mut buffer[dot.at];
            let old = match cell.symbol().chars().next() {
                Some(' ') => 0,
                Some(ch @ '\u{2800}'..='\u{28ff}') => ch as u8,
                _ => continue,
            };
            cell.set_char(char::from_u32(0x2800 + u32::from(old | dot.mask)).unwrap());
            if old == 0 || !dot.faint {
                cell.set_fg(dot.color);
            }
        }
    }

    fn advance(&mut self, now: Instant, sx: f32, radius: f32) {
        let area = self.area;
        // dt is in 60 Hz frames. Subdivide slow frames and long pointer
        // sweeps, so a fast motion still parts the dots along its path.
        let dt = self.last.replace(now).map_or(1., |last| {
            (now.saturating_duration_since(last).as_secs_f32() * 60.).min(4.)
        });
        let (dx, dy) = self
            .previous
            .zip(self.target)
            .map_or((0., 0.), |(from, to)| {
                (
                    (to.x as f32 - from.x as f32) * 2. * sx,
                    (to.y as f32 - from.y as f32) * 4.,
                )
            });
        let steps = (dt * 2.).max(dx.hypot(dy) / radius).ceil().clamp(1., 12.) as usize;
        let h = dt / steps as f32;
        let damping = (-0.115 * h).exp();
        let dx = dx / steps as f32;
        let dy = dy / steps as f32;
        for i in (0..steps).rev() {
            let cursor = self.target.map(|to| {
                let x = to.x as f32 * 2. * sx - dx * i as f32;
                let y = to.y as f32 * 4. - dy * i as f32;
                self.activate(x / (2. * sx), y / 4., sx, radius);
                Sweep {
                    x,
                    y,
                    dx,
                    dy,
                    inv_length_sq: 1. / (dx * dx + dy * dy).max(0.001),
                }
            });
            self.patches.retain_mut(|patch| {
                if patch.step(cursor, sx, radius, h, damping) {
                    true
                } else {
                    self.occupied[index(area, patch.at)] = false;
                    false
                }
            });
        }
        self.previous = self.target;
    }

    fn activate(&mut self, x: f32, y: f32, sx: f32, radius: f32) {
        self.occupied.resize(self.area.area() as usize, false);
        let w = 3. * radius / (2. * sx);
        let h = 3. * radius / 4.;
        for row in self.area.top().max((y - h) as u16)..self.area.bottom().min((y + h + 1.) as u16)
        {
            for col in
                self.area.left().max((x - w) as u16)..self.area.right().min((x + w + 1.) as u16)
            {
                let at = Position::new(col, row);
                let used = &mut self.occupied[index(self.area, at)];
                if !*used {
                    *used = true;
                    self.patches.push(Patch {
                        at,
                        dots: Default::default(),
                    });
                }
            }
        }
    }
}

fn index(area: Rect, p: Position) -> usize {
    usize::from(p.y - area.y) * usize::from(area.width) + usize::from(p.x - area.x)
}

impl Patch {
    fn step(&mut self, cursor: Option<Sweep>, sx: f32, radius: f32, h: f32, damping: f32) -> bool {
        let mut active = false;
        let r2 = radius * radius;
        let mut seed = u32::from(self.at.x) | u32::from(self.at.y) << 16;
        for (i, p) in self.dots.iter_mut().enumerate() {
            // Slightly different responses break up the rim without introducing
            // frame-to-frame randomness or changing the shape at rest.
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let response = 0.65 + (seed >> 24) as f32 * (0.75 / 255.);
            let mut ax = -p.x;
            let mut ay = -p.y;
            if let Some(c) = cursor {
                let mut dx = (self.at.x as f32 * 2. + (i % 2) as f32 - 0.5) * sx + p.x - c.x;
                let mut dy = self.at.y as f32 * 4. + (i / 2) as f32 - 1.5 + p.y - c.y;
                // Apply the force at closest approach. Sampling just the
                // endpoints can miss a strand between two fast mouse events.
                let t = (-(dx * c.dx + dy * c.dy) * c.inv_length_sq).clamp(0., 1.);
                dx += t * c.dx;
                dy += t * c.dy;
                let d2 = dx * dx + dy * dy;
                // Inverse distance repulsion, softened close to the pointer.
                let cutoff = (1. - d2 / (9. * r2)).max(0.);
                let push = response * r2 * cutoff * cutoff / (d2 + 0.012 * r2);
                ax += dx * push;
                ay += dy * push;
            }
            p.vx = (p.vx + ax * 0.018 * h) * damping;
            p.vy = (p.vy + ay * 0.018 * h) * damping;
            p.x += p.vx * h;
            p.y += p.vy * h;
            active |= p.x.abs() + p.y.abs() + p.vx.abs() + p.vy.abs() > 0.007;
        }
        active
    }

    fn lift(&self, buffer: &mut Buffer, area: Rect, sx: f32, ink: &mut Vec<Dot>) {
        let cell = &mut buffer[self.at];
        // Only convert spectrum blocks whose lit dots actually move.
        let bits = match cell.symbol().chars().next() {
            Some(ch @ '\u{2800}'..='\u{28ff}') => ch as u8,
            Some('▁' | '▂') => 0xc0,
            Some('▃' | '▄') => 0xe4,
            Some('▅' | '▆') => 0xf6,
            Some('▇' | '█') => 0xff,
            Some('▔') => 0x09,
            _ => return,
        };
        if !self
            .dots
            .iter()
            .zip(MASKS)
            .any(|(p, mask)| bits & mask != 0 && (p.x.abs() >= 0.5 * sx || p.y.abs() >= 0.5))
        {
            return;
        }
        cell.set_char(' ');
        for (i, p) in self.dots.iter().enumerate() {
            if bits & MASKS[i] == 0 {
                continue;
            }
            let mut deposit = |scale: f32, faint: bool| {
                let x = self.at.x as i32 * 2 + (i % 2) as i32 + (p.x * scale / sx).round() as i32;
                let y = self.at.y as i32 * 4 + (i / 2) as i32 + (p.y * scale).round() as i32;
                if x < i32::from(area.x) * 2
                    || x >= i32::from(area.right()) * 2
                    || y < i32::from(area.y) * 4
                    || y >= i32::from(area.bottom()) * 4
                {
                    return;
                }
                ink.push(Dot {
                    at: Position::new((x / 2) as u16, (y / 4) as u16),
                    mask: MASKS[(y % 4 * 2 + x % 2) as usize],
                    color: if faint {
                        super::gradient(cell.bg, cell.fg, 0.46)
                    } else {
                        cell.fg
                    },
                    faint,
                });
            };
            if p.x * p.x + p.y * p.y > 9. {
                deposit(0.68, true);
            }
            deposit(1., false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const PANEL: Rect = Rect::new(3, 2, 60, 17);

    // A new frame always starts with the current, undisturbed music.
    fn frame(p: &mut Pointer, src: &Buffer, now: Instant) -> Buffer {
        let mut out = src.clone();
        p.begin_frame();
        p.scatter_at(&mut out, PANEL, 2., now);
        out
    }

    #[test]
    fn particles_part_locally_hold_and_spring_back_after_exit() {
        let mut src = Buffer::empty(Rect::new(0, 0, 72, 22));
        let center = Position::new(33, 10);
        src[center].set_char('⣿').set_fg(Color::Green);
        src[(4, 10)].set_char('⣿').set_fg(Color::Cyan);
        let mut p = Pointer::default();
        frame(&mut p, &src, Instant::now());
        p.movement(Position::new(2, 10));
        assert!(!p.active());
        p.movement(center);
        let t = p.changed.unwrap();
        for i in 0..=36 {
            frame(&mut p, &src, t + Duration::from_millis(i * 17));
        }
        let held = frame(&mut p, &src, t + Duration::from_secs(2));
        assert_eq!(held[center].symbol(), " ");
        assert_eq!(held[(4, 10)], src[(4, 10)]);
        // A single cell splits into individual dots on all four sides.
        for (dx, dy) in [(-1, -1), (-1, 1), (1, -1), (1, 1)] {
            assert!(PANEL.positions().any(|pos| {
                (pos.x as i32 - 33) * dx > 0
                    && (pos.y as i32 - 10) * dy > 0
                    && held[pos].fg == Color::Green
                    && held[pos].symbol() != " "
            }));
        }
        p.movement(Position::new(0, 0));
        let t = p.changed.unwrap();
        let rebound = frame(&mut p, &src, t + Duration::from_millis(17));
        assert!(rebound != src);
        for i in 2..=40 {
            frame(&mut p, &src, t + Duration::from_millis(i * 17));
        }
        assert!(frame(&mut p, &src, t + Duration::from_secs(2)) == src);
        assert!(p.patches.is_empty());
    }

    #[test]
    fn a_fast_sweep_affects_intermediate_dots_and_resize_clears_it() {
        let mut p = Pointer::default();
        let mut src = Buffer::empty(PANEL);
        src[(33, 10)].set_char('⣿');
        frame(&mut p, &src, Instant::now());
        p.movement(Position::new(6, 10));
        let t = p.changed.unwrap();
        assert!(frame(&mut p, &src, t) == src);
        p.movement(Position::new(60, 10));
        for i in 1..=6 {
            frame(&mut p, &src, t + Duration::from_millis(i * 35));
        }
        assert!(frame(&mut p, &src, t + Duration::from_millis(220)) != src);
        p.scatter(&mut src, Rect::new(3, 2, 18, 5), 2.);
        assert!(!p.active() && p.patches.is_empty());
    }

    #[test]
    fn scattered_spectrum_blocks_never_land_in_the_surrounding_controls() {
        let pane = Rect::new(2, 2, 30, 5);
        let mut src = Buffer::empty(Rect::new(0, 0, 36, 9));
        for pt in pane.positions() {
            if pt.x % 2 == 0 {
                src[pt].set_char('█');
            }
        }
        let mut p = Pointer::default();
        p.scatter(&mut src, pane, 1.5);
        p.movement(Position::new(2, 2));
        let t = p.changed.unwrap();
        let mut out = src.clone();
        for i in 0..16 {
            out.clone_from(&src);
            p.scatter_at(&mut out, pane, 1.5, t + Duration::from_millis(17 * i));
        }
        assert!(out != src);
        assert_eq!(out[(30, 4)].symbol(), "█");
        for pt in out.area.positions().filter(|p| !pane.contains(*p)) {
            assert_eq!(out[pt], src[pt]);
        }
    }
}
