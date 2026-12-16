//! The full-terminal player overlays the browser so its cursor and filter survive.
mod typeface;
mod visualizer;

use super::*;
use crate::library::{Visualizer, display_title};
use image::GenericImageView;
use std::time::Instant;
use typeface::Lettering;
use visualizer::Motion;

#[derive(Default)]
pub(super) struct Now {
    lettering: Option<Lettering>,
    button: Option<typeface::PlayButton>,
    motion: Motion,
    color: Option<Color>,
    from: Option<Color>,
    changed: Option<Instant>,
}

impl Now {
    pub(super) fn reset_motion(&mut self) {
        self.motion = Motion::default();
    }

    pub(super) fn artwork(&mut self, img: &image::DynamicImage) {
        // Prefer a distinct color in the jacket over black borders or white text.
        let (w, h) = img.dimensions();
        let mut channels = [0f32; 3];
        let mut total = 0.;
        for y in 0..20 {
            for x in 0..20 {
                let [r, g, b, _] = img.get_pixel((x * 2 + 1) * w / 40, (y * 2 + 1) * h / 40).0;
                let brightest = r.max(g).max(b);
                let chroma = f32::from(brightest - r.min(g).min(b)) / 255.;
                let weight = chroma * chroma * f32::from(brightest);
                for (c, byte) in channels.iter_mut().zip([r, g, b]) {
                    *c += f32::from(byte) * weight;
                }
                total += weight;
            }
        }
        self.from = self.color;
        self.color = if total > 120. {
            let scale = 210. / channels.iter().copied().fold(1., f32::max);
            let [r, g, b] = channels.map(|n| (n * scale).round() as u8);
            Some(Rgb(r, g, b))
        } else {
            None
        };
        self.changed = Some(Instant::now());
    }

    fn tone(&self, t: Theme) -> Color {
        let elapsed = self.changed.map_or(1., |time| time.elapsed().as_secs_f32());
        let k = (elapsed / 0.62).min(1.);
        let color = gradient(
            self.from.unwrap_or(t.accent),
            self.color.unwrap_or(t.accent),
            k * k * (3. - 2. * k),
        );
        gradient(t.accent, color, 0.78)
    }
}

#[derive(Debug, Clone, Copy)]
struct Layout {
    cover: Rect,
    info: Rect,
    rail: Rect,
    controls: u16,
    margin: u16,
}

impl Layout {
    fn new(size: Size, ratio: f32, art: bool) -> Self {
        let (w, h) = (size.width, size.height);
        let margin = (w / 19).clamp(2, 12);
        let controls = h - if h >= 26 { 4 } else { 2 };
        let rail = Rect::new(
            margin,
            controls - if h >= 26 { 4 } else { 2 },
            w - 2 * margin,
            1,
        );
        let top = if h >= 26 {
            5
        } else if h >= 16 {
            3
        } else {
            2
        };
        let body = Rect::new(
            margin,
            top,
            rail.width,
            rail.y - top - if h >= 26 { 2 } else { 1 },
        );
        let mut info = body;
        let mut cover = Rect::default();
        if art && w < 84 && (h >= 35 || (w < 60 && h >= 28)) {
            let height = (body.height - 10).min((body.width as f32 / ratio) as u16);
            let width = (height as f32 * ratio).round() as u16;
            cover = Rect::new(body.x + (body.width - width) / 2, top, width, height);
            info.y += height + 1;
            info.height -= height + 1;
        } else if art && w >= 60 && h >= 15 {
            let gap = (w / 16).clamp(3, 12);
            let max_w = ((u32::from(body.width) * 46 / 100) as u16).min(body.width - gap - 26);
            let height = (body.height.min((max_w as f32 / ratio).round() as u16)).max(1);
            let width = ((height as f32 * ratio).round() as u16).min(max_w);
            cover = Rect::new(body.x, body.y + (body.height - height) / 2, width, height);
            info.x += width + gap;
            info.width -= width + gap;
        } else if info.width > 82 {
            info.x += (info.width - 82) / 2;
            info.width = 82;
        }
        Self {
            cover,
            info,
            rail,
            controls,
            margin,
        }
    }

    // Captions use a reading column rather than a square jacket. Stack on
    // narrow screens, keeping the title and transport visible at minimum size.
    fn with_captions(mut self) -> Self {
        let body = Rect::new(self.margin, self.info.y, self.rail.width, self.info.height);
        if body.width >= 54 && body.height >= 7 {
            let gap = (body.width / 18).clamp(3, 9);
            let column = (body.width - gap) / 2;
            self.cover = Rect::new(body.x, body.y, column, body.height);
            self.info = Rect::new(
                self.cover.right() + gap,
                body.y,
                body.width - column - gap,
                body.height,
            );
        } else {
            let title = (body.height / 3).clamp(2, 9);
            self.info = Rect::new(body.x, body.y, body.width, title);
            self.cover = Rect::new(
                body.x,
                body.y + title + 1,
                body.width,
                body.height.saturating_sub(title + 1),
            );
        }
        self
    }
}

impl Ui {
    pub(super) fn fullscreen(&mut self, f: &mut Frame, app: &App, t: Theme) {
        let area = f.area();
        let font = self.picker.font_size();
        let ratio = (font.height as f32 / font.width.max(1) as f32).clamp(1.3, 2.7);
        let track = app.featured().and_then(|p| app.db.track(p));
        let playing = app.player.active && !app.player.paused;
        let expanded = app.db.spectrum
            && (app.expanded_viz || (app.monitor.is_some() && !playing && !app.captions));
        let captions = app.captions && !expanded && track.is_some();
        let mut layout = Layout::new(
            area.as_size(),
            ratio,
            !captions && !expanded && app.db.show_art && track.is_some(),
        );
        if captions {
            layout = layout.with_captions();
        }
        let tone = self.now.tone(t);
        if !self.mono && layout.cover.width > 0 {
            wash(f, layout, t, tone);
        }
        self.now_header(f, app, layout, t, playing);
        if expanded {
            let mut panel = Rect::new(
                layout.margin,
                layout.info.y,
                layout.rail.width,
                layout.info.height,
            );
            if let Some(song) = track
                && (playing || app.monitor.is_none())
            {
                let caption = format!(
                    "{}   ·   {}",
                    display_title(song),
                    library::display_artist(song)
                );
                center(f, panel, panel.y, &caption, Style::new().fg(t.fg).bold());
                panel.y += 2;
                panel.height -= 2;
            }
            self.visualizer(f, app, panel, t, tone);
        } else if let Some(track) = track {
            let r = layout.cover;
            if captions {
                self.inline_lyrics(f, app, r, t);
            } else if r.width > 0 && !hide_art(&self.picker, &app.dialog) {
                if let Some(cover) = self.cover.as_mut() {
                    f.render_stateful_widget(
                        StatefulImage::<StatefulProtocol>::new()
                            .resize(Resize::Scale(Some(FilterType::Triangle))),
                        r,
                        cover,
                    );
                } else {
                    tint(f, r, t.layer);
                    center(f, r, r.y + r.height / 2, "♪", t.accent);
                }
                self.hits.push((r, Click::Key(Char(' '))));
            }
            self.now_info(f, app, layout.info, track, t, tone);
        } else {
            let mid = area.height / 2 - 1;
            center(
                f,
                area,
                mid - 1,
                "Nothing playing",
                Style::new().fg(t.fg).bold(),
            );
            center(f, area, mid + 1, "1  Library    a  Add music", t.accent);
        }
        self.now_controls(f, app, layout, t, track.map_or(0., |s| s.seconds), playing);
        if !captions
            && app.db.current.is_some()
            && (playing || app.monitor.is_none())
            && let Some(cue) = app.media.lyrics.cue(app.visual_time())
        {
            let y = layout.rail.y - if area.height >= 26 { 2 } else { 1 };
            let lyric = clip(cue.line, layout.rail.width);
            let x = (area.width - width(&lyric)) / 2;
            let color = gradient(t.fg, t.accent, (-cue.age * 4.).exp());
            put(
                f,
                x,
                y,
                layout.rail.width,
                &lyric,
                Style::new().fg(color).bold(),
            );
            if let Some(word) = cue.word
                && lyric == cue.line
            {
                let start = x + width(&cue.line[..word.start]);
                let text = cue.line[word].trim_end();
                put(
                    f,
                    start,
                    y,
                    width(text),
                    text,
                    Style::new().fg(t.accent).bold().underlined(),
                );
            }
            self.hits
                .push((Rect::new(x, y, width(&lyric), 1), Click::Key(Char('9'))));
        }
        if let Some((text, _)) = &app.notice {
            let y = if area.height >= 26 {
                area.bottom() - 1
            } else {
                1 + u16::from(area.height >= 16)
            };
            center(f, area, y, text, t.accent);
        }
    }

    fn now_header(&mut self, f: &mut Frame, app: &App, layout: Layout, t: Theme, playing: bool) {
        let w = f.area().width;
        let y = u16::from(f.area().height >= 16) + u16::from(f.area().height >= 34);
        let x = layout.margin;
        let label = if app.monitor.is_some() {
            "Output live"
        } else if playing {
            "Now playing"
        } else if app.db.current.is_some() {
            "Paused"
        } else {
            "Player"
        };
        let symbol = if playing {
            "▶"
        } else if app.db.current.is_some() {
            "Ⅱ"
        } else {
            "♪"
        };
        put(f, x, y, 2, symbol, t.accent);
        put(f, x + 3, y, 12, label, Style::new().fg(t.fg).bold());
        let mut right = w - layout.margin;
        let mut button = |label: &str, key: KeyCode, color: Color| {
            let len = width(label);
            if right < x + len + 17 {
                return;
            }
            right -= len;
            put(f, right, y, len, label, color);
            self.hits
                .push((Rect::new(right, y, len, 1), Click::Key(key)));
            right = right.saturating_sub(4);
        };
        button(
            if w < 55 { "Esc" } else { "Esc  Close" },
            KeyCode::Esc,
            t.sub,
        );
        if w < 80 {
            button(
                if app.captions && !app.expanded_viz {
                    "c  Cover"
                } else {
                    "c  Lyrics"
                },
                Char('c'),
                t.accent,
            );
        }
        if w >= 68 {
            button("8  Queue", Char('8'), t.sub);
        }
        if w >= 105 && app.db.spectrum {
            button(
                if app.expanded_viz {
                    "W  Shrink"
                } else {
                    "W  Expand"
                },
                Char('W'),
                t.sub,
            );
        }
        if w >= 55 {
            let style = if !app.db.spectrum {
                "v  Visualizer"
            } else {
                match app.db.visualizer {
                    Visualizer::Wave => "w  Wave",
                    Visualizer::Sphere => "w  Sphere",
                    Visualizer::Cube => "w  Cube",
                    Visualizer::Spectrum => "w  Spectrum",
                }
            };
            button(style, Char(if app.db.spectrum { 'w' } else { 'v' }), t.sub);
        }
        if app.monitor.is_some() {
            button("M  Output", Char('M'), t.accent);
        }
        if w >= 48 {
            let (label, color) = match app.discord_status {
                crate::discord::Status::Live => ("C  Discord ●", t.secondary),
                crate::discord::Status::Waiting => ("C  Connecting…", t.muted),
                crate::discord::Status::Rejected => ("C  Unavailable", t.love),
                crate::discord::Status::Idle => ("C  Discord on", t.sub),
                crate::discord::Status::Off => ("C  Discord off", t.muted),
            };
            button(label, Char('C'), color);
        }
        if let Some(i) = app.db.current
            && right > x + 28
        {
            put(
                f,
                x + 17,
                y,
                right - x - 17,
                &format!("{} / {}", i + 1, app.db.queue.len()),
                t.muted,
            );
        }
    }

    fn now_info(
        &mut self,
        f: &mut Frame,
        app: &App,
        r: Rect,
        track: &library::Track,
        t: Theme,
        tone: Color,
    ) {
        let title = display_title(track);
        let viz = if app.db.spectrum && r.height >= 8 {
            if app.db.visualizer == Visualizer::Sphere {
                (r.height.saturating_sub(9)).max(r.height / 2)
            } else if app.db.visualizer == Visualizer::Cube && r.height >= 17 {
                (r.height - 11).clamp(7, 22)
            } else {
                (r.height * 2 / 5).clamp(3, 15)
            }
        } else {
            0
        };
        let gap = if viz > 0 && r.height >= 15 { 2 } else { 0 };
        let meta = if r.height >= 6 { 2 } else { 0 };
        let title_h = (r.height - viz - gap - meta).clamp(2, 10);
        let y = r.y + (r.height - title_h - viz - gap - meta) / 2;
        let rect = Rect::new(r.x, y, r.width, title_h);
        let native = !self.mono
            && !hide_art(&self.picker, &app.dialog)
            && self.lettering(f, rect, title, Some(library::display_artist(track)), t);
        if !native {
            use ratatui::widgets::{Paragraph, Wrap};
            let paragraph = Paragraph::new(title)
                .fg(t.fg)
                .bold()
                .wrap(Wrap { trim: true });
            let lines = paragraph
                .line_count(r.width)
                .clamp(1, usize::from(title_h - 1)) as u16;
            let start = rect.bottom() - lines - if title_h >= lines + 3 { 2 } else { 1 };
            f.render_widget(paragraph, Rect::new(r.x, start, r.width, lines));
            put(
                f,
                r.x,
                rect.bottom() - 1,
                r.width,
                library::display_artist(track),
                Style::new().fg(t.accent).bold(),
            );
        }
        self.hits.push((rect, Click::Key(Char('i'))));
        if meta > 0
            && let Some(path) = app.featured()
        {
            let album = app.db.credit(path).album_line(track.year);
            put(f, r.x, rect.bottom(), r.width, &album, t.sub);
        }
        if viz > 0 {
            let panel = Rect::new(r.x, rect.bottom() + meta + gap, r.width, viz);
            self.visualizer(f, app, panel, t, tone);
        }
    }

    fn visualizer(&mut self, f: &mut Frame, app: &App, panel: Rect, t: Theme, tone: Color) {
        let font = self.picker.font_size();
        let ratio = (font.height as f32 / font.width.max(1) as f32).clamp(1.3, 2.7);
        self.now.motion.tick(app);
        self.now.motion.pointer = self.pointer.sample(panel);
        self.now.motion.draw(f, panel, app, t, tone, ratio);
        self.hits.push((panel, Click::Key(Char('w'))));
    }

    fn now_controls(
        &mut self,
        f: &mut Frame,
        app: &App,
        layout: Layout,
        t: Theme,
        seconds: f64,
        playing: bool,
    ) {
        let w = f.area().width;
        let rail = layout.rail;
        let time = duration(app.db.position);
        let end = duration(seconds.round());
        let gap = if w >= 80 { 2 } else { 1 };
        let x = rail.x + width(&time) + gap;
        let n = rail
            .width
            .saturating_sub(width(&time) + width(&end) + 2 * gap);
        put(f, rail.x, rail.y, width(&time), &time, t.fg);
        put(
            f,
            rail.right() - width(&end),
            rail.y,
            width(&end),
            &end,
            t.sub,
        );
        let progress = if seconds > 0. {
            (app.db.position / seconds).clamp(0., 1.)
        } else {
            0.
        };
        shell::meter(f, x, rail.y, n, progress, t);
        self.hits
            .push((Rect::new(x, rail.y - 1, n, 3), Click::Position));
        let y = layout.controls;
        let mid = w / 2;
        let large = f.area().height >= 26;
        let spread = if w >= 100 { 10 } else { 6 };
        let mut key = |x: u16, label: &str, c: char, color: Color| {
            put(f, x, y, width(label), label, Style::new().fg(color).bold());
            self.hits.push((
                Rect::new(x - 1, y - 1, width(label) + 2, 3),
                Click::Key(Char(c)),
            ));
        };

        let outer = if w >= 100 { 17 } else { 12 };
        if w >= 60 {
            key(
                mid - outer - 7,
                "Shuffle",
                's',
                if app.db.shuffle { t.accent } else { t.muted },
            );
            key(
                mid + outer,
                repeat_label(app.db.repeat),
                'r',
                if app.db.repeat != Repeat::Off {
                    t.accent
                } else {
                    t.muted
                },
            );
        }
        let liked = app.featured().is_some_and(|p| app.db.liked.contains(p));
        key(
            rail.x,
            if liked { "♥" } else { "♡" },
            'L',
            if liked { t.love } else { t.sub },
        );
        if w >= 80 {
            let active = app.captions && !app.expanded_viz;
            key(
                rail.x + 5,
                if active { "c  Cover" } else { "c  Lyrics" },
                'c',
                if active { t.accent } else { t.fg },
            );
        }
        let volume = if app.player.muted {
            "Mute".into()
        } else {
            format!("{:>3}%", app.db.volume)
        };
        let end = rail.right();
        let room = end.saturating_sub(mid + if w >= 60 { outer + 8 } else { spread + 1 });
        if room >= 15 && !app.player.muted {
            let length = (room - 9).min(18);
            let start = end - length - 7;
            shell::meter(f, start, y, length, f64::from(app.db.volume) / 100., t);
            self.hits
                .push((Rect::new(start, y - 1, length, 3), Click::Volume));
        }
        put(f, end - 4, y, 4, &volume, t.sub);
        self.hits
            .push((Rect::new(end - 4, y, 4, 1), Click::Key(Char('m'))));
        for (x, key) in [(mid - spread, 'p'), (mid + spread, 'n')] {
            self.hits
                .push((Rect::new(x - 2, y - 1, 5, 3), Click::Key(Char(key))));
        }
        let strip = Rect::new(mid - spread - 3, y - 1, 2 * spread + 7, 3);
        let button = Rect::new(mid - 3, y - 1, 7, 3);
        self.hits.push((button, Click::Key(Char(' '))));
        if !self.mono
            && !hide_art(&self.picker, &app.dialog)
            && typeface::PlayButton::draw(&mut self.now, &self.picker, f, strip, playing, t)
        {
            return;
        }
        put(
            f,
            mid - spread - 1,
            y,
            3,
            "▌◀",
            Style::new().fg(t.fg).bold(),
        );
        put(
            f,
            mid + spread - 1,
            y,
            3,
            "▶▐",
            Style::new().fg(t.fg).bold(),
        );
        let icon = if playing { "   Ⅱ   " } else { "   ▶   " };
        put(
            f,
            mid - 3,
            y,
            7,
            icon,
            Style::new().fg(t.bg).bg(t.accent).bold(),
        );
        if large {
            put(f, mid - 3, y - 1, 7, "▗▄▄▄▄▄▖", t.accent);
            put(f, mid - 3, y + 1, 7, "▝▀▀▀▀▀▘", t.accent);
        }
    }
}

// Soft ambient light behind the jacket. Only the palette transition changes
// between frames, keeping the large background inexpensive over a terminal.
fn wash(f: &mut Frame, layout: Layout, t: Theme, tone: Color) {
    let area = f.area();
    let r = layout.cover;
    let end = if r.right() < layout.info.x {
        layout.info.x
    } else {
        area.width
    };
    let bottom = if r.bottom() <= layout.info.y {
        layout.info.y
    } else {
        area.height
    };
    let cx = f32::from(r.x) + f32::from(r.width) * 0.42;
    let cy = f32::from(r.y) + f32::from(r.height) * 0.45;
    for y in 0..bottom {
        let dy = (f32::from(y) - cy) / f32::from(bottom);
        let hue = gradient(tone, t.accent, (dy + 0.4).clamp(0., 1.) * 0.85);
        for x in 0..end {
            let dx = (f32::from(x) - cx) / f32::from(end);
            let d = (1. - 2.5 * dx * dx - 2.1 * dy * dy).max(0.);
            let edge = if end < area.width {
                f32::from(end - x) / f32::from(end) * 3.7
            } else {
                f32::from(bottom - y) / f32::from(bottom) * 3.7
            };
            let k = d * d * edge.min(1.) * 0.46;
            f.buffer_mut()[(x, y)].set_bg(gradient(t.bg, hue, k));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_title_and_controls_use_separate_space() {
        for width in [42, 59, 60, 70, 80, 83, 84, 110, 150, 200] {
            for height in 12..=65 {
                for ratio in [1.3, 2., 2.7] {
                    for art in [false, true] {
                        let layout = Layout::new(Size::new(width, height), ratio, art);
                        let Layout {
                            cover,
                            info,
                            rail,
                            controls,
                            ..
                        } = layout;
                        assert!(!cover.intersects(info), "{layout:?}");
                        assert!(cover.right() <= rail.right() && info.right() <= rail.right());
                        assert!(cover.bottom() < rail.y && info.bottom() < rail.y);
                        assert!(info.width >= 26 && info.height >= 2);
                        assert!(rail.y < controls && controls < height);
                        if !art {
                            assert!(cover.is_empty());
                            let lyrics = layout.with_captions();
                            assert!(
                                !lyrics.cover.is_empty() && !lyrics.cover.intersects(lyrics.info)
                            );
                            assert!(
                                lyrics.cover.bottom() < rail.y && lyrics.info.bottom() < rail.y
                            );
                            assert!(
                                lyrics.cover.right() <= rail.right()
                                    && lyrics.info.right() <= rail.right()
                            );
                        }
                    }
                }
            }
        }
    }
}
