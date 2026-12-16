//! Render the cover, transport, neighboring lines and active line separately.
//! A word cue only needs a new strip of pixels across the current line.
use super::*;
use cosmic_text::{
    Align, Attrs, Buffer as Text, Color as Ink, Family, FontSystem, Metrics, Shaping, SwashCache,
    Weight,
};
use image::{Rgb as Pixel, RgbImage, imageops};
use ratatui_image::{Image, protocol::Protocol};
use std::{
    ops::Range,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

#[derive(Clone, PartialEq)]
struct Album {
    revision: u64,
    inline: bool,
    size: Size,
    title: String,
    artist: String,
    show_art: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Playback {
    elapsed: u32,
    duration: u32,
    playing: bool,
}

#[derive(Clone, PartialEq)]
struct Request {
    album: Album,
    playback: Playback,
    verse: Verse,
    word: Option<Range<usize>>,
}

type Job = (Request, Arc<DynamicImage>);
type Hits = Vec<(Rect, Click)>;
type Tile = (Rect, Arc<Asset<Protocol>>);

#[derive(Default, Clone)]
struct Piece {
    tiles: Vec<Tile>,
    hits: Hits,
}

pub(super) struct Renderer {
    tx: Sender<Job>,
    rx: Receiver<(Request, Option<Vec<Piece>>)>,
    requested: Option<Request>,
    ready: Option<(Request, Option<Vec<Piece>>)>,
}

impl Renderer {
    pub(super) fn new(picker: Graphics) -> Self {
        let (tx, jobs) = mpsc::channel::<Job>();
        let (output, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut painter = Painter::new(picker);
            let mut scene: Option<Scene> = None;
            while let Ok(mut job) = jobs.recv() {
                for newer in jobs.try_iter() {
                    job = newer;
                }
                let (req, art) = job;
                if scene.as_ref().is_none_or(|s| s.album != req.album) {
                    scene = Scene::new(&mut painter, &req.album, &art);
                }
                let result = scene.as_mut().and_then(|s| s.render(&mut painter, &req));
                if output.send((req, result)).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            rx,
            requested: None,
            ready: None,
        }
    }

    pub(super) fn loading(&self) -> bool {
        self.requested.as_ref() != self.ready.as_ref().map(|(req, _)| req)
    }

    pub(super) fn draw(
        &mut self,
        f: &mut Frame,
        app: &App,
        (revision, art): (u64, &Arc<DynamicImage>),
        target: Rect,
        verse: &Verse,
        hits: &mut Hits,
    ) -> bool {
        let Some(track) = app.featured().and_then(|p| app.db.track(p)) else {
            return false;
        };
        let req = Request {
            album: Album {
                revision,
                inline: app.fullscreen,
                size: target.as_size(),
                show_art: app.db.show_art,
                title: clip(library::display_title(track), 180),
                artist: clip(library::display_artist(track), 160),
            },
            playback: Playback {
                elapsed: if app.fullscreen {
                    0
                } else {
                    app.visual_time().max(0.) as u32
                },
                duration: track.seconds.round() as u32,
                playing: app.player.active && !app.player.paused,
            },
            verse: verse.clone(),
            word: if verse.manual {
                None
            } else {
                app.media.lyrics.cue(app.visual_time()).and_then(|c| c.word)
            },
        };
        if self.requested.as_ref() != Some(&req) {
            if self.tx.send((req.clone(), art.clone())).is_err() {
                return false;
            }
            self.requested = Some(req);
        }
        for frame in self.rx.try_iter() {
            if self
                .requested
                .as_ref()
                .is_some_and(|r| r.album == frame.0.album)
            {
                self.ready = Some(frame);
            }
        }
        let Some((key, Some(pieces))) = &self.ready else {
            return false;
        };
        if key.album != self.requested.as_ref().unwrap().album {
            return false;
        }
        let place = |r: Rect| {
            Rect::new(target.x + r.x, target.y + r.y, r.width, r.height).intersection(target)
        };
        for piece in pieces {
            for (area, tile) in &piece.tiles {
                f.render_widget(Image::new(tile), place(*area));
            }
            hits.extend(piece.hits.iter().map(|(r, action)| (place(*r), *action)));
        }
        true
    }
}

struct Painter {
    picker: Graphics,
    fonts: FontSystem,
    glyphs: SwashCache,
    cw: u32,
    ch: u32,
}

struct Label {
    text: Text,
    height: f32,
}

const WHITE: [u8; 3] = [255, 255, 255];

fn blend(p: &mut Pixel<u8>, color: [u8; 3], a: f32) {
    let alpha = a.clamp(0., 1.);
    for (dest, src) in p.0.iter_mut().zip(color) {
        *dest = (f32::from(*dest) * (1. - alpha) + f32::from(src) * alpha).round() as u8;
    }
}

impl Painter {
    fn new(picker: Graphics) -> Self {
        let cell = picker.font_size();
        Self {
            picker,
            fonts: FontSystem::new(),
            glyphs: SwashCache::new(),
            cw: cell.width.into(),
            ch: cell.height.into(),
        }
    }

    fn shape(
        &mut self,
        text: &str,
        size: f32,
        width: f32,
        weight: Weight,
        center: bool,
        word: Option<Range<usize>>,
    ) -> Label {
        let height = size * 1.21;
        let mut buffer = Text::new(&mut self.fonts, Metrics::new(size, height));
        buffer.set_size(&mut self.fonts, Some(width.max(1.)), None);
        let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
        let word = word
            .filter(|r| text.get(r.clone()).is_some())
            .unwrap_or(0..0);
        let spans = [
            (&text[..word.start], attrs.clone()),
            (
                &text[word.clone()],
                attrs.clone().color(Ink::rgb(255, 255, 255)),
            ),
            (&text[word.end..], attrs.clone()),
        ];
        buffer.set_rich_text(
            &mut self.fonts,
            spans,
            &attrs,
            Shaping::Advanced,
            center.then_some(Align::Center),
        );
        buffer.shape_until_scroll(&mut self.fonts, false);
        let height = buffer.layout_runs().count() as f32 * height;
        Label {
            text: buffer,
            height,
        }
    }

    fn paint(
        &mut self,
        img: &mut RgbImage,
        label: &Label,
        x: f32,
        y: f32,
        opacity: f32,
        glow: bool,
    ) {
        let (w, h) = img.dimensions();
        let dx = x.round() as i32;
        let dy = y.round() as i32;
        let mut halo = glow.then(|| image::GrayImage::new(w.div_ceil(4), h.div_ceil(4)));
        let mut draw = |pixels: &mut dyn FnMut(u32, u32, Ink)| {
            label.text.draw(
                &mut self.fonts,
                &mut self.glyphs,
                Ink::rgb(246, 246, 246),
                |x, y, _, _, color| {
                    let (x, y) = ((x + dx) as u32, (y + dy) as u32);
                    if x < w && y < h {
                        pixels(x, y, color);
                    }
                },
            );
        };
        if let Some(mask) = &mut halo {
            draw(&mut |x, y, c| {
                let p = &mut mask.get_pixel_mut(x / 4, y / 4).0[0];
                *p = (*p).max(if c.r() == 255 { c.a() } else { c.a() / 3 });
            });
            let blurred = imageops::blur(mask, (label.height * 0.03).clamp(1.5, 4.));
            for (x, y, p) in img.enumerate_pixels_mut() {
                blend(
                    p,
                    WHITE,
                    f32::from(blurred.get_pixel(x / 4, y / 4).0[0]) * 0.0016,
                );
            }
        }
        draw(&mut |x, y, c| {
            let strength = if c.r() == 255 { 1. } else { opacity };
            blend(
                img.get_pixel_mut(x, y),
                WHITE,
                f32::from(c.a()) / 255. * strength,
            );
        });
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let cell = |p: f32, c: u32| (p / c as f32).round() as u16;
        Rect::new(
            cell(x, self.cw),
            cell(y, self.ch),
            cell(w, self.cw).max(1),
            cell(h, self.ch).max(1),
        )
    }

    fn crop(&self, pixels: &RgbImage, area: Rect) -> RgbImage {
        imageops::crop_imm(
            pixels,
            u32::from(area.x) * self.cw,
            u32::from(area.y) * self.ch,
            u32::from(area.width) * self.cw,
            u32::from(area.height) * self.ch,
        )
        .to_image()
    }

    fn tile(&self, area: Rect, img: RgbImage) -> Option<Tile> {
        let protocol = self
            .picker
            .encode(
                DynamicImage::ImageRgb8(img),
                area.as_size(),
                Resize::Scale(None),
            )
            .ok()?;
        Some((area, Arc::new(protocol)))
    }
}

fn backdrop(art: &DynamicImage, w: u32, h: u32, enabled: bool) -> RgbImage {
    if !enabled {
        return RgbImage::from_pixel(w, h, Pixel([22, 22, 26]));
    }
    // Blur at thumbnail resolution so the radius scales with the terminal.
    let photo = art
        .resize_exact(72, 56, FilterType::Triangle)
        .blur(5.5)
        .into_rgb8();
    let mut wash = imageops::resize(&photo, w, h, FilterType::Triangle);
    for (x, y, p) in wash.enumerate_pixels_mut() {
        let u = x as f32 / w as f32;
        let v = y as f32 / h as f32;
        let luma = (f32::from(p[0]) + 2. * f32::from(p[1]) + f32::from(p[2])) * 0.25;
        let light = (0.71 - 0.31 * v - 0.23 * (u - 0.44).powi(2)).min(108. / luma.max(1.));
        for c in &mut p.0 {
            *c = (8. + light * (luma + (f32::from(*c) - luma) * 1.48)).clamp(5., 165.) as u8;
        }
    }
    wash
}

fn jacket(img: &mut RgbImage, art: &DynamicImage, center: f32, top: f32, side: f32) {
    let size = side.round() as u32;
    let cover = art
        .resize_exact(size, size, FilterType::Lanczos3)
        .into_rgb8();
    let left = (center - size as f32 / 2.).round() as i32;
    let top = top.round() as i32;
    let radius = (side * 0.044).max(3.);
    let distance = |x: f32, y: f32| {
        let d = |p: f32| (p - side * 0.5).abs() - side * 0.5 + radius;
        let (a, b) = (d(x), d(y));
        a.max(0.).hypot(b.max(0.)) + a.max(b).min(0.) - radius
    };
    let margin = (side * 0.19) as i32;
    for y in -margin..size as i32 + margin {
        for x in -margin..size as i32 + margin {
            let Some(dest) = img.get_pixel_mut_checked((left + x) as u32, (top + y) as u32) else {
                continue;
            };
            let (u, v) = (x as f32 + 0.5, y as f32 + 0.5);
            let shadow = distance(u, v - side * 0.045).max(0.) / (side * 0.060);
            blend(dest, [0, 0, 0], 0.48 * (-shadow * shadow).exp());
            if let Some(pixel) = cover.get_pixel_checked(x as u32, y as u32) {
                let d = distance(u, v);
                blend(dest, pixel.0, 0.5 - d);
                blend(dest, WHITE, 0.19 * (1. - (d + 0.7).abs()).max(0.));
            }
        }
    }
}

// A bounded, antialiased distance field keeps the controls consistent on
// systems whose installed fonts have different glyphs for the media symbols.
fn icon(
    img: &mut RgbImage,
    center: (f32, f32),
    radius: f32,
    opacity: f32,
    distance: impl Fn(f32, f32) -> f32,
) {
    let (x, y) = center;
    let n = radius.ceil() as i32;
    for j in -n..=n {
        for i in -n..=n {
            let Some(pixel) =
                img.get_pixel_mut_checked((x as i32 + i) as u32, (y as i32 + j) as u32)
            else {
                continue;
            };
            let d = distance(i as f32 / radius, j as f32 / radius);
            blend(pixel, WHITE, opacity * (0.5 - d * radius).clamp(0., 1.));
        }
    }
}

struct Scene {
    album: Album,
    pixels: RgbImage,
    still: Piece,
    rail: Rect,
    lyrics: Rect,
    transport: Option<(Playback, Piece)>,
    stanza: Option<(Verse, Piece, Rect, f32)>,
    focus: Option<(Option<Range<usize>>, Piece)>,
}

impl Scene {
    fn new(p: &mut Painter, album: &Album, art: &DynamicImage) -> Option<Self> {
        let size = album.size;
        let (w, h) = (u32::from(size.width) * p.cw, u32::from(size.height) * p.ch);
        let (min_w, min_h) = if album.inline { (220, 160) } else { (420, 240) };
        if w < min_w || h < min_h || u64::from(w) * u64::from(h) > 10_000_000 {
            return None;
        }
        let mut pixels = backdrop(art, w, h, album.show_art);
        if album.inline {
            return Some(Self {
                album: album.clone(),
                pixels,
                still: Piece::default(),
                rail: Rect::default(),
                lyrics: Rect::new(0, 0, size.width, size.height),
                transport: None,
                stanza: None,
                focus: None,
            });
        }
        let split = size.width * 44 / 100;
        let (w, h) = (w as f32, h as f32);
        let cx = w * 0.241;
        let unit = h.min(w * 0.74);
        let mut still = Piece::default();
        let back = (0.036 * w, 0.057 * h);
        icon(&mut pixels, back, unit * 0.016, 0.86, |x, y| {
            ((y - 0.55 * x.abs() + 0.24).abs() - 0.10).max(x.abs() - 0.73)
        });
        still.hits.push((
            p.rect(
                back.0 - unit * 0.029,
                back.1 - unit * 0.029,
                unit * 0.058,
                unit * 0.058,
            ),
            Click::Key(Char('9')),
        ));
        let side = if album.show_art {
            (w * 0.29).min(0.43 * h)
        } else {
            0.
        };
        let tw = w * 0.36;
        // Bound both credits even for video titles and long lists of collaborators.
        let mut fit = |text: &str, weight, mut font: f32, limit: f32| {
            let mut width = width(text);
            loop {
                let label = p.shape(&clip(text, width), font, tw, weight, true, None);
                if label.height <= limit || width < 8 {
                    break label;
                }
                if font > unit * 0.022 {
                    font *= 0.9;
                } else {
                    width = width * 4 / 5;
                }
            }
        };
        let title = fit(&album.title, Weight::EXTRA_BOLD, unit * 0.044, unit * 0.115);
        let artist = fit(&album.artist, Weight::MEDIUM, unit * 0.025, unit * 0.064);
        let gap = if album.show_art { unit * 0.039 } else { 0. };
        let credits = title.height + artist.height + unit * 0.006;
        let group = side + gap + credits + unit * 0.165;
        let top = ((h - group) * 0.5).max(h * 0.07);
        if album.show_art {
            jacket(&mut pixels, art, cx, top, side);
            still.hits.push((
                p.rect(cx - side * 0.5, top, side, side),
                Click::Key(Char(' ')),
            ));
        }
        let y = top + side + gap;
        p.paint(&mut pixels, &title, cx - tw * 0.5, y, 1., false);
        p.paint(
            &mut pixels,
            &artist,
            cx - tw * 0.5,
            y + title.height + unit * 0.006,
            0.82,
            false,
        );
        let y0 = (((y + credits + 0.012 * unit) / p.ch as f32).ceil() as u16).min(size.height - 4);
        let rows = ((0.148 * unit / p.ch as f32).ceil() as u16)
            .max(4)
            .min(size.height - y0);
        let rail = Rect::new(0, y0, split, rows);
        for rect in [
            Rect::new(0, 0, split, y0),
            Rect::new(0, rail.bottom(), split, size.height - rail.bottom()),
        ] {
            if !rect.is_empty() {
                still.tiles.push(p.tile(rect, p.crop(&pixels, rect))?);
            }
        }
        Some(Self {
            album: album.clone(),
            pixels,
            still,
            rail,
            lyrics: Rect::new(split, 0, size.width - split, size.height),
            transport: None,
            stanza: None,
            focus: None,
        })
    }

    fn render(&mut self, p: &mut Painter, r: &Request) -> Option<Vec<Piece>> {
        if !self.album.inline
            && self
                .transport
                .as_ref()
                .is_none_or(|(key, _)| *key != r.playback)
        {
            self.transport = Some((r.playback, self.playback(p, r.playback)?));
        }
        if self.stanza.as_ref().is_none_or(|(key, ..)| *key != r.verse) {
            self.focus = None;
            let (s, rect, font) = self.surroundings(p, &r.verse)?;
            self.stanza = Some((r.verse.clone(), s, rect, font));
        }
        let (_, neighbors, rect, font) = self.stanza.as_ref()?;
        let mut pieces = Vec::with_capacity(4);
        if let Some((_, transport)) = &self.transport {
            pieces.extend([self.still.clone(), transport.clone()]);
        }
        pieces.push(neighbors.clone());
        if let Some((index, line)) = r.verse.lines.get(r.verse.focus) {
            if self.focus.as_ref().is_none_or(|(key, _)| *key != r.word) {
                let mut active = p.crop(&self.pixels, *rect);
                let w = active.width() as f32;
                let label = p.shape(
                    line,
                    *font,
                    w * 0.807,
                    Weight::EXTRA_BOLD,
                    false,
                    r.word.clone(),
                );
                let top = (active.height() as f32 - label.height) * 0.5;
                p.paint(
                    &mut active,
                    &label,
                    w * 0.062,
                    top,
                    if r.word.is_some() { 0.85 } else { 1. },
                    true,
                );
                self.focus = Some((
                    r.word.clone(),
                    Piece {
                        tiles: vec![p.tile(*rect, active)?],
                        hits: vec![(*rect, Click::Lyric(*index))],
                    },
                ));
            }
            pieces.push(self.focus.as_ref()?.1.clone());
        }
        Some(pieces)
    }

    fn playback(&self, p: &mut Painter, state: Playback) -> Option<Piece> {
        let mut piece = Piece::default();
        let mut img = p.crop(&self.pixels, self.rail);
        let (w, h) = (self.pixels.width() as f32, self.pixels.height() as f32);
        let unit = h.min(w * 0.74);
        let cx = w * 0.241;
        let length = (w * 0.286).min(h * 0.43);
        let start = cx - length / 2.;
        let y = img.height() as f32 * 0.17;
        let time = state.elapsed.min(state.duration);
        let fraction = time as f32 / state.duration.max(1) as f32;
        let line = (unit * 0.0019).max(1.);
        for x in start as u32..(start + length) as u32 {
            for row in (y - line - 1.) as u32..=(y + line + 1.) as u32 {
                let alpha = if x as f32 <= start + fraction * length {
                    0.98
                } else {
                    0.28
                };
                blend(
                    img.get_pixel_mut(x, row),
                    WHITE,
                    alpha * (line + 0.5 - (row as f32 - y).abs()).clamp(0., 1.),
                );
            }
        }
        let offset = f32::from(self.rail.y) * p.ch as f32;
        piece.hits.push((
            p.rect(
                start,
                offset + y - p.ch as f32 * 0.52,
                length,
                p.ch as f32 * 1.35,
            ),
            Click::Position,
        ));
        for (x, sec) in [(start, time), (start + length, state.duration)] {
            let text = duration(f64::from(sec));
            let label = p.shape(
                &text,
                unit * 0.016,
                length * 0.45,
                Weight::MEDIUM,
                false,
                None,
            );
            let width = label.text.layout_runs().next()?.line_w;
            p.paint(
                &mut img,
                &label,
                if x == start { x } else { x - width },
                y + 0.009 * unit,
                0.75,
                false,
            );
        }
        let y = img.height() as f32 * 0.695;
        let gap = (unit * 0.073).min(length * 0.27);
        let radius = unit * 0.023;
        for (dir, key) in [(-1., 'p'), (0., ' '), (1., 'n')] {
            let x = cx + dir * gap;
            let r = if dir == 0. { radius } else { radius * 0.71 };
            icon(&mut img, (x, y), r, 1., |x, y| {
                if dir == 0. {
                    if state.playing {
                        ((x.abs() - 0.34).abs() - 0.18).max(y.abs() - 0.76)
                    } else {
                        (-0.52 - x).max(x + 1.63 * y.abs() - 0.81)
                    }
                } else {
                    let x = x * dir;
                    let triangle = (-0.71 - x).max(x + 1.6 * y.abs() - 0.52);
                    let bar = ((x - 0.62).abs() - 0.12).max(y.abs() - 0.76);
                    triangle.min(bar)
                }
            });
            piece.hits.push((
                p.rect(
                    x - gap * 0.48,
                    y + offset - radius * 1.45,
                    gap * 0.96,
                    radius * 2.9,
                ),
                Click::Key(Char(key)),
            ));
        }
        piece.tiles.push(p.tile(self.rail, img)?);
        Some(piece)
    }

    fn surroundings(&self, p: &mut Painter, v: &Verse) -> Option<(Piece, Rect, f32)> {
        let mut piece = Piece::default();
        let mut img = p.crop(&self.pixels, self.lyrics);
        let (w, h) = (img.width() as f32, img.height() as f32);
        let x = w * 0.062;
        let width = w * 0.807;
        let mut size = if self.album.inline {
            (width / 14.).min(h * 0.085).max(14.)
        } else {
            (width / 16.8).min(h * 0.052)
        };
        let origin = f32::from(self.lyrics.x) * p.cw as f32;
        if !v.synced {
            let y = if v.lines.is_empty() {
                h * 0.475
            } else {
                h * 0.072
            };
            let (action, key) = v.action();
            let font = size * 0.57;
            let label = p.shape(action, font, width, Weight::BOLD, false, None);
            p.paint(&mut img, &label, x, y - label.height / 2., 1., false);
            let hit = p.rect(origin + x, y - size * 0.56, width, size * 1.2);
            if !v.busy {
                piece.hits.push((hit, Click::Key(Char(key))));
            }
            if v.lines.is_empty() {
                if v.has_song {
                    let label = p.shape(
                        "Find song on YouTube",
                        font * 0.84,
                        width,
                        Weight::MEDIUM,
                        false,
                        None,
                    );
                    p.paint(&mut img, &label, x, y + size * 0.84, 0.73, false);
                    piece.hits.push((
                        p.rect(origin + x, y + size * 0.67, width, size),
                        Click::Key(Char('Y')),
                    ));
                }
                piece.tiles.push(p.tile(self.lyrics, img)?);
                return Some((piece, Rect::default(), size));
            }
        }
        let current = &v.lines[v.focus].1;
        let height = loop {
            let label = p.shape(current, size, width, Weight::EXTRA_BOLD, false, None);
            if label.height < h * 0.46 || size <= 12. {
                break label.height.min(h * 0.84);
            }
            size *= 0.90;
        };
        let cell = p.ch as f32;
        let middle = self.lyrics.height / 2;
        let pad = ((height * 0.5 + size * 0.22) / cell).ceil() as u16;
        let pad = pad.clamp(1, middle - 1);
        let band = Rect::new(self.lyrics.x, middle - pad, self.lyrics.width, 2 * pad);
        let gap = (size * 0.73).max(cell * 1.05);
        for dir in [-1isize, 1] {
            let mut edge = f32::from(middle) * cell + dir as f32 * height / 2.;
            for n in 1..=9 {
                let Some(pos) = v.focus.checked_add_signed(dir * n) else {
                    break;
                };
                let Some((index, text)) = v.lines.get(pos) else {
                    break;
                };
                let label = p.shape(text, size * 0.965, width, Weight::BOLD, false, None);
                let y = if dir < 0 {
                    edge - gap - label.height
                } else {
                    edge + gap
                };
                if y >= h || y + label.height <= 0. || (!v.synced && y < h * 0.13) {
                    break;
                }
                edge = if dir < 0 { y } else { y + label.height };
                let distance = ((y + 0.5 * label.height) / h - 0.5).abs();
                let fade = (1. - (distance / 0.45).powi(2)).clamp(0., 1.);
                if fade > 0.05 {
                    p.paint(&mut img, &label, x, y, 0.54 * fade, false);
                    let target = p
                        .rect(origin + x, y.max(0.), width, label.height)
                        .intersection(self.lyrics);
                    piece.hits.push((target, Click::Lyric(*index)));
                }
            }
        }
        for rect in [
            Rect::new(self.lyrics.x, 0, self.lyrics.width, band.y),
            Rect::new(
                self.lyrics.x,
                band.bottom(),
                self.lyrics.width,
                self.lyrics.height - band.bottom(),
            ),
        ] {
            let local = Rect::new(0, rect.y, rect.width, rect.height);
            piece.tiles.push(p.tile(rect, p.crop(&img, local))?);
        }
        Some((piece, band, size))
    }
}
