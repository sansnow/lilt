//! A short-lived impulse in the last painted visualizer's coordinates.
//! Keep pointer motion entirely separate from the audio and transport state.
use ratatui::layout::{Position, Rect};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Pointer {
    area: Rect,
    visible: bool,
    target: (f32, f32),
    moved: Option<Instant>,
    last: Option<Instant>,
    field: Field,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Field {
    pub x: f32,
    pub y: f32,
    pub strength: f32,
    pub age: f32,
}

impl Pointer {
    pub fn begin_frame(&mut self) {
        if !self.visible {
            *self = Self::default();
        }
        self.visible = false;
    }

    pub fn active(&self) -> bool {
        self.visible && self.moved.is_some()
    }

    pub fn movement(&mut self, point: Position) {
        if !self.visible || !self.area.contains(point) {
            return;
        }
        let coord = |offset: u16, size: u16| (2. * offset as f32 + 1.) / size as f32 - 1.;
        self.target = (
            coord(point.x - self.area.x, self.area.width),
            coord(point.y - self.area.y, self.area.height),
        );
        if self.moved.is_none() {
            (self.field.x, self.field.y) = self.target;
            self.last = None;
        }
        self.moved = Some(Instant::now());
    }

    pub fn sample(&mut self, area: Rect) -> Field {
        self.sample_at(area, Instant::now())
    }

    fn sample_at(&mut self, area: Rect, now: Instant) -> Field {
        if area != self.area {
            *self = Self {
                area,
                ..Self::default()
            };
        }
        self.visible = true;
        let Some(moved) = self.moved else {
            return Field::default();
        };
        let age = now.saturating_duration_since(moved).as_secs_f32();
        if age >= 1.2 {
            self.moved = None;
            self.field = Field::default();
            return self.field;
        }
        let dt = self
            .last
            .replace(now)
            .map_or(1. / 60., |t| now.saturating_duration_since(t).as_secs_f32());
        let ease = 1. - (-dt * 19.).exp();
        let field = &mut self.field;
        field.age = age;
        field.x += ease * (self.target.0 - field.x);
        field.y += ease * (self.target.1 - field.y);
        field.strength += ease * ((-5.5 * (age - 0.18).max(0.)).exp() - field.strength);
        *field
    }
}

impl Field {
    pub fn horizontal(self, u: f32) -> f32 {
        if self.strength == 0. {
            return 0.;
        }
        self.strength * (-15. * (2. * u - 1. - self.x).powi(2)).exp()
    }

    pub fn bar(self, u: f32, height: f32) -> f32 {
        let pull = self.horizontal(u);
        height + ((1. - self.y) * 0.5 - height) * pull * 0.87
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_area_gates_motion_and_the_impulse_settles() {
        let r = Rect::new(10, 4, 60, 24);
        let mut p = Pointer::default();
        p.sample(r);
        p.movement(Position::new(9, 15));
        assert!(!p.active());
        p.movement(Position::new(62, 7));
        let time = p.moved.unwrap();
        let effect = p.sample_at(r, time);
        assert!(effect.x > 0.6 && effect.y < -0.6);
        assert!(effect.bar(0.88, 0.1) > 0.2);
        assert!(effect.horizontal(0.1) < 0.001);
        assert_eq!(p.sample_at(r, time + Duration::from_secs(2)).strength, 0.);
        assert!(!p.active());
        p.movement(Position::new(10, 5));
        assert_eq!(p.sample(Rect::default()).strength, 0.);
    }
}
