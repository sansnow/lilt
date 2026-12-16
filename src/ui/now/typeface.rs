//! Shape titles with system fonts in graphics terminals. The ordinary text
//! layout remains available during font discovery and on block terminals.
use super::*;
use cosmic_text::{
    Attrs, Buffer as TextBuffer, Color as Ink, Family, FontSystem, Metrics, Shaping, SwashCache,
    Weight,
};
use image::{DynamicImage, RgbImage};
use ratatui_image::{Image, picker::ProtocolType, protocol::Protocol};
use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

#[derive(Clone, PartialEq)]
struct Request {
    title: String,
    artist: Option<String>,
    size: Size,
    bg: Color,
    fg: Color,
    accent: Color,
}

fn rgb(c: Color) -> [u8; 3] {
    match c {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => [0; 3],
    }
}

impl Request {
    fn raster(&self, fonts: &mut FontSystem, picker: &Graphics) -> Option<Asset<Protocol>> {
        let cell = picker.font_size();
        let width = u32::from(self.size.width) * u32::from(cell.width);
        let height = u32::from(self.size.height) * u32::from(cell.height);
        if width == 0 || height == 0 || width > 6000 || height > 1600 {
            return None;
        }
        let unit = f32::from(cell.height);
        let mut pixels = RgbImage::from_pixel(width, height, image::Rgb(rgb(self.bg)));
        let mut cache = SwashCache::new();
        let mut shape = |text: &str, weight: Weight, mut size: f32, limit: f32| {
            let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
            loop {
                let line_height = size * 1.17;
                let mut text_box = TextBuffer::new(fonts, Metrics::new(size, line_height));
                text_box.set_size(fonts, Some(width as f32 - 4.), None);
                text_box.set_text(fonts, text, &attrs, Shaping::Advanced);
                text_box.shape_until_scroll(fonts, false);
                let lines = text_box.layout_runs().count();
                let height = lines as f32 * line_height;
                if height <= limit && lines > 0 {
                    return Some((text_box, height));
                }
                size *= 0.92;
                if size < unit * 0.90 {
                    return None;
                }
            }
        };
        let lines = if let Some(artist) = self.artist.as_deref() {
            let gap = 0.35 * unit;
            let (artist, ah) =
                shape(artist, Weight::MEDIUM, unit * 1.36, unit * 2.7).or_else(|| {
                    let short = clip(artist, self.size.width / 2);
                    shape(&short, Weight::MEDIUM, unit * 1.12, unit * 2.7)
                })?;
            let (title, th) = shape(
                &self.title,
                Weight::BOLD,
                unit * 2.75,
                height as f32 - ah - gap,
            )?;
            let top = ((height as f32 - th - ah - gap) * 0.65).round();
            vec![(title, top, self.fg), (artist, top + th + gap, self.accent)]
        } else {
            let (text, h) = shape(&self.title, Weight::BOLD, unit * 1.24, height as f32)?;
            vec![(text, (height as f32 - h) * 0.5, self.fg)]
        };
        for (text, y0, color) in lines {
            let [r, g, b] = rgb(color);
            text.draw(fonts, &mut cache, Ink::rgb(r, g, b), |x, y, _, _, c| {
                let y = y + y0 as i32;
                if x < 0 || x >= width as i32 || y < 0 || y >= height as i32 {
                    return;
                }
                let p = pixels.get_pixel_mut(x as u32, y as u32);
                let alpha = u32::from(c.a());
                for (dest, src) in p.0.iter_mut().zip([c.r(), c.g(), c.b()]) {
                    *dest =
                        ((u32::from(src) * alpha + u32::from(*dest) * (255 - alpha)) / 255) as u8;
                }
            });
        }
        picker
            .encode(
                DynamicImage::ImageRgb8(pixels),
                self.size,
                Resize::Scale(None),
            )
            .ok()
    }
}

pub(super) struct Lettering {
    tx: Sender<Request>,
    rx: Receiver<(Request, Option<Asset<Protocol>>)>,
    pending: Vec<Request>,
    cache: std::collections::VecDeque<(Request, Option<Asset<Protocol>>)>,
}

impl Lettering {
    fn start(picker: Graphics) -> Self {
        let (tx, input) = mpsc::channel::<Request>();
        let (output, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut fonts = FontSystem::new();
            while let Ok(key) = input.recv() {
                let image = key.raster(&mut fonts, &picker);
                if output.send((key, image)).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            rx,
            pending: Vec::new(),
            cache: Default::default(),
        }
    }

    fn render(&mut self, f: &mut Frame, rect: Rect, request: Request) -> bool {
        for (req, image) in self.rx.try_iter() {
            self.pending.retain(|k| *k != req);
            self.cache.push_front((req, image));
            self.cache.truncate(12);
        }
        if let Some((_, image)) = self.cache.iter().find(|(key, _)| key == &request) {
            if let Some(image) = image {
                f.render_widget(Image::new(image), rect);
                return true;
            }
        } else if self.pending.len() < 8
            && !self.pending.contains(&request)
            && self.tx.send(request.clone()).is_ok()
        {
            self.pending.push(request);
        }
        false
    }
}

impl Ui {
    pub(in crate::ui) fn lettering(
        &mut self,
        f: &mut Frame,
        rect: Rect,
        title: &str,
        artist: Option<&str>,
        t: Theme,
    ) -> bool {
        if self.mono
            || self.picker.protocol_type() == ProtocolType::Halfblocks
            || rect.height < if artist.is_some() { 5 } else { 2 }
        {
            return false;
        }
        let lettering = self
            .now
            .lettering
            .get_or_insert_with(|| Lettering::start(self.picker.clone()));
        lettering.render(
            f,
            rect,
            Request {
                title: title.to_owned(),
                artist: artist.map(str::to_owned),
                size: rect.as_size(),
                fg: t.fg,
                bg: t.bg,
                accent: t.accent,
            },
        )
    }
}

// A pixel-aligned transport strip on graphics-capable terminals.
pub(super) struct PlayButton {
    key: (bool, Color, Color, Color, u16),
    image: Asset<Protocol>,
}

impl PlayButton {
    pub(super) fn draw(
        stage: &mut Now,
        picker: &Graphics,
        f: &mut Frame,
        r: Rect,
        playing: bool,
        t: Theme,
    ) -> bool {
        if picker.protocol_type() == ProtocolType::Halfblocks {
            return false;
        }
        let key = (playing, t.accent, t.bg, t.fg, r.width);
        if stage.button.as_ref().is_none_or(|button| button.key != key) {
            let cell = picker.font_size();
            let w = u32::from(cell.width) * u32::from(r.width);
            let h = u32::from(cell.height) * u32::from(r.height);
            if w == 0 || h == 0 || w > 2048 || h > 512 {
                return false;
            }
            let radius = (7 * u32::from(cell.width)).min(h) as f32 * 0.48;
            let spacing = (w - 7 * u32::from(cell.width)) as f32 * 0.5 / radius;
            let pixels = RgbImage::from_fn(w, h, |x, y| {
                let u = (x as f32 + 0.5 - w as f32 / 2.) / radius;
                let v = (y as f32 + 0.5 - h as f32 / 2.) / radius;
                if u.abs() > spacing * 0.5 {
                    let x = u.abs() - spacing;
                    // Mirrored solid wedges with a heavy stop bar.
                    let wedge = (-0.53 - x).max(x + 1.66 * v.abs() - 0.36);
                    let bar = ((x - 0.46).abs() - 0.096).max(v.abs() - 0.54);
                    return image::Rgb(rgb(gradient(t.bg, t.fg, 0.5 - wedge.min(bar) * radius)));
                }
                let icon = if playing {
                    ((u.abs() - 0.19).abs() - 0.105).max(v.abs() - 0.40)
                } else {
                    (-0.28 - u).max(u + 1.64 * v.abs() - 0.51)
                };
                let distance = (1. - u.hypot(v)).min(icon);
                image::Rgb(rgb(gradient(t.bg, t.accent, distance * radius + 0.5)))
            });
            let Ok(image) = picker.encode(
                DynamicImage::ImageRgb8(pixels),
                r.as_size(),
                Resize::Scale(None),
            ) else {
                return false;
            };
            stage.button = Some(Self { key, image });
        }
        f.render_widget(Image::new(&stage.button.as_ref().unwrap().image), r);
        true
    }
}
