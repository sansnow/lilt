//! The lyrics view owns the whole terminal. Graphics terminals use proportional
//! type, while the character layout retains the same playback and seek actions.
mod artwork;
use super::*;
use image::DynamicImage;
use ratatui::widgets::{Paragraph, Wrap};
use ratatui_image::picker::ProtocolType;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Stage {
    art: Option<Arc<DynamicImage>>,
    backdrop: Option<image::RgbImage>,
    renderer: Option<artwork::Renderer>,
    revision: u64,
}

impl Stage {
    pub(super) fn clear(&mut self) {
        self.art = None;
        self.backdrop = None;
        self.revision = self.revision.wrapping_add(1);
    }
    pub(super) fn artwork(&mut self, image: &DynamicImage) {
        self.revision = self.revision.wrapping_add(1);
        self.art = Some(Arc::new(image.clone()));
        self.backdrop = None;
    }
    pub(super) fn loading(&self) -> bool {
        self.renderer
            .as_ref()
            .is_some_and(artwork::Renderer::loading)
    }
}

#[derive(Clone, PartialEq)]
struct Verse {
    lines: Vec<(usize, String)>,
    focus: usize,
    manual: bool,
    synced: bool,
    busy: bool,
    has_song: bool,
}

impl Verse {
    fn new(app: &App) -> Self {
        let lyrics = &app.media.lyrics;
        let manual = if app.fullscreen {
            (!lyrics.synced).then_some(app.caption_line)
        } else {
            app.view.lyric_scroll
        };
        let index = manual
            .or_else(|| lyrics.active(app.visual_time()))
            .unwrap_or(0)
            .min(lyrics.lines.len().saturating_sub(1));
        let from = index.saturating_sub(9);
        let lines = lyrics
            .lines
            .iter()
            .enumerate()
            .skip(from)
            .take(index - from + 10)
            .map(|(i, (_, text))| {
                (
                    i,
                    if text.is_empty() {
                        "•  •  •".into()
                    } else {
                        clip(text, 600)
                    },
                )
            })
            .collect();
        Self {
            lines,
            focus: index - from,
            manual: manual.is_some(),
            synced: lyrics.synced,
            busy: app.fetching_lyrics(),
            has_song: app.featured().is_some(),
        }
    }

    fn action(&self) -> (&'static str, char) {
        if !self.has_song {
            ("Add music", 'a')
        } else if self.busy {
            ("Finding lyrics…", 'd')
        } else if self.lines.is_empty() {
            ("Download lyrics", 'd')
        } else {
            ("Get synced lyrics", 'd')
        }
    }
}

impl Ui {
    pub(super) fn lyric_view(&mut self, f: &mut Frame, app: &mut App, t: Theme) {
        let area = f.area();
        let verse = Verse::new(app);
        let native = self.native_lyrics(f, app, area, &verse);
        if native {
            app.page_size = 5;
        } else {
            self.text_lyrics(f, app, t, &verse);
        }
        if let Some((note, _)) = &app.notice {
            let len = (width(note) + 4).min(area.width);
            let y = area.bottom() - 1;
            let r = Rect::new((area.width - len) / 2, y, len, 1);
            f.render_widget(Clear, r);
            tint(f, r, t.layer);
            center(f, r, y, note, t.fg);
        }
    }

    fn native_lyrics(&mut self, f: &mut Frame, app: &App, target: Rect, verse: &Verse) -> bool {
        if self.mono
            || self.picker.protocol_type() == ProtocolType::Halfblocks
            || hide_art(&self.picker, &app.dialog)
            || (!app.fullscreen && (target.width < 64 || target.height < 18))
            || target.width < 28
            || target.height < 10
        {
            return false;
        }
        let Some(art) = &self.lyrics.art else {
            return false;
        };
        self.lyrics
            .renderer
            .get_or_insert_with(|| artwork::Renderer::new(self.picker.clone()))
            .draw(
                f,
                app,
                (self.lyrics.revision, art),
                target,
                verse,
                &mut self.hits,
            )
    }

    pub(super) fn inline_lyrics(&mut self, f: &mut Frame, app: &App, r: Rect, t: Theme) {
        if r.is_empty() {
            return;
        }
        self.hits.push((r, Click::CaptionPanel));
        let verse = Verse::new(app);
        if verse.lines.is_empty() {
            let (label, key) = verse.action();
            let y = r.y + r.height / 2;
            let button = if verse.busy {
                label.into()
            } else {
                format!(" {key}  {label} ")
            };
            center(f, r, y, &button, Style::new().fg(t.bg).bg(t.accent).bold());
            if !verse.busy {
                self.hits
                    .push((Rect::new(r.x, y, r.width, 1), Click::Key(Char(key))));
            }
            return;
        }
        if self.native_lyrics(f, app, r, &verse) {
            return;
        }
        self.verse_text(f, app, &verse, r, [t.bg, t.fg, t.sub]);
    }

    fn text_lyrics(&mut self, f: &mut Frame, app: &mut App, t: Theme, verse: &Verse) {
        let area = f.area();
        let (w, h) = (area.width, area.height);
        let bg = if self.mono { t.bg } else { Rgb(17, 18, 23) };
        let white = if self.mono {
            t.accent
        } else {
            Rgb(255, 254, 251)
        };
        let dim = Rgb(163, 161, 168);
        tint(f, area, bg);
        if !self.mono
            && app.db.show_art
            && let Some(art) = &self.lyrics.art
        {
            let colors = self.lyrics.backdrop.get_or_insert_with(|| {
                art.resize_exact(40, 24, FilterType::Triangle)
                    .blur(3.)
                    .into_rgb8()
            });
            for y in 0..h {
                for x in 0..w {
                    let [r, g, b] = colors
                        .get_pixel(
                            u32::from(x) * 40 / u32::from(w),
                            u32::from(y) * 24 / u32::from(h),
                        )
                        .0;
                    let shade = 0.37 - 0.19 * f32::from(y) / f32::from(h);
                    f.buffer_mut()[(x, y)].set_bg(gradient(bg, Rgb(r, g, b), shade));
                }
            }
        }
        put(f, 2, 1, 10, "‹  Lyrics", white);
        self.hits
            .push((Rect::new(1, 0, 11, 3), Click::Key(Char('9'))));
        let song = app.featured().and_then(|p| app.db.track(p));
        let split = w >= 64 && h >= 17;
        let left = if split {
            Rect::new(3, 3, w * 2 / 5 - 5, h - 5)
        } else {
            Rect::new(2, 2, w - 4, 2)
        };
        let top = if split { 2 } else { 5 };
        let words = if split {
            Rect::new(left.right() + 4, top, w - left.right() - 7, h - 4)
        } else {
            Rect::new(3, top, w - 6, h - top - 3)
        };
        let mut line = left.y;
        if split {
            let height = if app.db.show_art {
                (left.width / 2).min(left.height - 7)
            } else {
                0
            };
            line += (left.height - 7 - height) / 2;
            if height > 0 {
                let cover = Rect::new(left.x + left.width / 2 - height, line, height * 2, height);
                if !hide_art(&self.picker, &app.dialog)
                    && let Some(image) = &mut self.cover
                {
                    f.render_stateful_widget(
                        StatefulImage::<StatefulProtocol>::new()
                            .resize(Resize::Scale(Some(FilterType::Triangle))),
                        cover,
                        image,
                    );
                }
                self.hits.push((cover, Click::Key(Char(' '))));
                line += height + 1;
            }
        }
        center(
            f,
            left,
            line,
            song.map_or("Nothing playing", library::display_title),
            Style::new().fg(white).bold(),
        );
        center(
            f,
            left,
            line + 1,
            song.map_or("", library::display_artist),
            dim,
        );
        let y = if split { line + 3 } else { h - 3 };
        let time = duration(app.db.position);
        let seconds = song.map_or(0., |track| track.seconds);
        let end = duration(seconds.round());
        let x = left.x + width(&time) + 1;
        let len = left.width.saturating_sub(width(&time) + width(&end) + 2);
        if len > 0 {
            put(f, left.x, y, width(&time), &time, dim);
            put(f, left.right() - width(&end), y, width(&end), &end, dim);
            shell::meter(
                f,
                x,
                y,
                len,
                (app.db.position / seconds.max(1.)).clamp(0., 1.),
                {
                    let mut palette = t;
                    palette.accent = white;
                    palette.line = Rgb(119, 119, 123);
                    palette
                },
            );
            self.hits.push((Rect::new(x, y, len, 1), Click::Position));
        }
        for (offset, icon, code) in [
            (-6, "▌◀", 'p'),
            (
                0,
                if app.player.active && !app.player.paused {
                    "Ⅱ"
                } else {
                    "▶"
                },
                ' ',
            ),
            (6, "▶▐", 'n'),
        ] {
            let x = (left.x + left.width / 2).saturating_add_signed(offset);
            let row = y + if split { 2 } else { 1 };
            put(f, x - 1, row, 2, icon, white);
            self.hits
                .push((Rect::new(x - 2, row, 4, 1), Click::Key(Char(code))));
        }
        let mid = words.y + words.height / 2;
        if verse.lines.is_empty() {
            center(
                f,
                words,
                mid - 1,
                if verse.has_song {
                    "No lyrics yet"
                } else {
                    "Choose a song"
                },
                Style::new().fg(white).bold(),
            );
            if verse.has_song && words.height >= 6 {
                center(f, words, mid + 2, "Y  Find on YouTube", dim);
                self.hits.push((
                    Rect::new(words.x, mid + 2, words.width, 1),
                    Click::Key(Char('Y')),
                ));
            }
        } else {
            app.page_size = self
                .verse_text(f, app, verse, words, [bg, white, dim])
                .max(1);
        }
        if !verse.synced {
            let (label, key) = verse.action();
            let y = if verse.lines.is_empty() { mid } else { 1 };
            let btn = if verse.busy {
                label.into()
            } else {
                format!(" {key}  {label} ")
            };
            let row = Rect::new(words.x, y, words.width, 1);
            center(f, row, y, &btn, Style::new().fg(bg).bg(white).bold());
            if !verse.busy {
                self.hits.push((row, Click::Key(Char(key))));
            }
        }
    }

    fn verse_text(
        &mut self,
        f: &mut Frame,
        app: &App,
        verse: &Verse,
        words: Rect,
        [bg, white, dim]: [Color; 3],
    ) -> usize {
        let mid = words.y + words.height / 2;
        let cue = app.media.lyrics.cue(app.visual_time());
        let blocks: Vec<_> = verse
            .lines
            .iter()
            .enumerate()
            .map(|(i, (_, text))| {
                let line = if i == verse.focus
                    && !verse.manual
                    && let Some(word) = cue.as_ref().and_then(|cue| cue.word.clone())
                    && let Some(highlight) = text.get(word.clone())
                {
                    Line::from(vec![
                        Span::raw(&text[..word.start]),
                        Span::styled(highlight, Style::new().fg(bg).bg(white).bold()),
                        Span::raw(&text[word.end..]),
                    ])
                } else {
                    Line::raw(text.as_str())
                };
                let p = Paragraph::new(line).wrap(Wrap { trim: true });
                let height = p.line_count(words.width).min(usize::from(words.height)) as u16;
                (p, height)
            })
            .collect();
        let gap = u16::from(words.height >= 10);
        let above: i32 = blocks[..verse.focus]
            .iter()
            .map(|(_, h)| i32::from(*h + gap))
            .sum();
        let mut y = i32::from(mid - blocks[verse.focus].1 / 2) - above;
        let mut visible = 0;
        for (i, (p, height)) in blocks.into_iter().enumerate() {
            let start = y.max(words.y.into());
            let end = (y + i32::from(height)).min(words.bottom().into());
            if end > start {
                let row = Rect::new(words.x, start as u16, words.width, (end - start) as u16);
                let style = match i.abs_diff(verse.focus) {
                    0 => Style::new().fg(white).bold(),
                    1 => Style::new().fg(dim),
                    _ => Style::new().fg(gradient(bg, dim, 0.68)),
                };
                f.render_widget(p.scroll(((start - y) as u16, 0)).style(style), row);
                self.hits.push((row, Click::Lyric(verse.lines[i].0)));
                visible += 1;
            }
            y += i32::from(height + gap);
        }
        visible
    }
}
