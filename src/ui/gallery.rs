use super::*;
use ratatui_image::{Image, protocol::Protocol};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub(super) enum Source {
    Local(PathBuf),
    YouTube(String),
}

type Key = (Source, u16, u16);
type Decoded = (Key, Option<Asset<Protocol>>);

pub(super) struct Gallery {
    tx: Sender<Decoded>,
    rx: Receiver<Decoded>,
    pending: HashSet<Key>,
    cache: HashMap<Key, (u64, Option<Asset<Protocol>>)>,
    clock: u64,
}

impl Default for Gallery {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            pending: HashSet::new(),
            cache: HashMap::new(),
            clock: 0,
        }
    }
}

impl Gallery {
    pub(super) fn loading(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(super) fn poll(&mut self, picker: &Graphics) {
        self.clock += 1;
        for (key, protocol) in self.rx.try_iter() {
            self.pending.remove(&key);
            self.cache.insert(key, (self.clock, protocol));
        }
        // A cover at preview size can be many times larger than a thumbnail.
        // Cap cached Kitty pixels as well as the number of entries, but never
        // evict the visible page while it is being filled by worker threads.
        let cell = picker.font_size();
        let limit = if picker.protocol_type() == ratatui_image::picker::ProtocolType::Kitty {
            (8 * 1024 * 1024) / (4 * u64::from(cell.width) * u64::from(cell.height)).max(1)
        } else {
            u64::MAX
        };
        let area = |key: &Key| u64::from(key.1) * u64::from(key.2);
        let mut cells = self.cache.keys().map(area).sum::<u64>();
        while self.cache.len() > 48 || cells > limit {
            let Some((oldest, _)) = self
                .cache
                .iter()
                .filter(|(_, (last, _))| self.clock.saturating_sub(*last) > 1)
                .min_by_key(|(_, (last, _))| *last)
            else {
                break;
            };
            cells -= area(oldest);
            self.cache.remove(&oldest.clone());
        }
    }

    pub(super) fn render(
        &mut self,
        f: &mut Frame,
        r: Rect,
        source: Source,
        picker: &Graphics,
        t: Theme,
    ) {
        let key = (source, r.width, r.height);
        if let Some((last, Some(image))) = self.cache.get_mut(&key) {
            *last = self.clock;
            f.render_widget(Image::new(image), r);
            return;
        }
        tint(f, r, t.layer);
        center(f, r, r.y + r.height / 2, "♪", t.muted);
        if self
            .cache
            .get(&key)
            .is_some_and(|(last, _)| self.clock.saturating_sub(*last) < 600)
            || self.pending.len() >= 4
            || !self.pending.insert(key.clone())
        {
            return;
        }
        let tx = self.tx.clone();
        let picker = picker.clone();
        // Decoding and terminal image encoding both happen off the UI thread.
        thread::spawn(move || {
            let cover = match &key.0 {
                Source::Local(path) => Some(media::assets(path).0),
                Source::YouTube(id) => crate::online::thumbnail(id),
            };
            let image = cover.and_then(|cover| {
                picker
                    .encode(
                        cover,
                        r.as_size(),
                        Resize::Scale(Some(FilterType::Triangle)),
                    )
                    .ok()
            });
            let _ = tx.send((key, image));
        });
    }
}

pub(super) struct Grid {
    cols: usize,
    rows: usize,
    w: u16,
    h: u16,
    gap: u16,
    gap_y: u16,
    left: u16,
    top: u16,
}

impl Grid {
    pub(super) fn new(r: Rect, ratio: f32) -> Self {
        let mut gap = if r.width >= 100 { 3 } else { 2 };
        let mut gap_y = if r.height >= 26 { 2 } else { 1 };
        let rows = match r.height {
            0..=20 => 1,
            21..=44 => 2,
            45..=60 => 3,
            _ => 4,
        };
        let room = (r.height + gap_y) / rows - gap_y - 2;
        let target = (room as f32 * ratio).round().clamp(15., 30.) as u16;
        let cols = (((r.width + gap) as f32 / (target + gap) as f32).round() as u16)
            .clamp(1, 10)
            .min((r.width / 14).max(1));
        let w = ((r.width + gap) / cols - gap)
            .min((room as f32 * ratio).ceil() as u16)
            .max(1);
        let h = ((w as f32 / ratio).round() as u16).min(room).max(1);
        if cols > 1 {
            gap = ((r.width - cols * w) / (cols - 1)).min(5);
        }
        if rows > 1 {
            gap_y = ((r.height - rows * (h + 2)) / (rows - 1)).min(3);
        }
        let left = r.x + (r.width + gap - (w + gap) * cols) / 2;
        let top = r.y + ((r.height + gap_y - (h + 2 + gap_y) * rows) / 2).min(2);
        Self {
            cols: cols as usize,
            rows: rows as usize,
            w,
            h,
            gap,
            gap_y,
            left,
            top,
        }
    }
}

// Card and thumbnail modes share the same credits and mix counts.
fn labels<'a>(
    view: &crate::browser::Browser,
    item: &'a crate::browser::Row,
    track: Option<&'a library::Track>,
) -> Option<(&'a str, String)> {
    let Some(name) = &item.name else {
        let song = track?;
        return Some((
            library::display_title(song),
            library::display_artist(song).into(),
        ));
    };
    if let Some(n) = item.mix_count {
        return Some((name, format!("{n} mix{}", if n == 1 { "" } else { "es" })));
    }
    if (view.tab == Tab::Albums || view.mix_label() == Some("Album mixes"))
        && let Some((title, artist)) = name.rsplit_once("  ·  ")
    {
        return Some((title, artist.into()));
    }
    let title = if view.tab == Tab::Folders {
        name.rsplit('/').next().unwrap_or(name)
    } else {
        name
    };
    Some((title, format!("{} tracks", item.paths.len())))
}

impl Ui {
    pub(super) fn grid(&mut self, f: &mut Frame, app: &mut App, r: Rect, t: Theme) {
        let font = self.picker.font_size();
        let ratio = (font.height as f32 / font.width.max(1) as f32).clamp(1.3, 2.7);
        let g = Grid::new(r, ratio);
        let view = &mut app.view;
        app.grid_cols = g.cols;
        app.page_size = g.cols * g.rows;
        let row = view.cursor / g.cols;
        let first = (view.offset / g.cols)
            .min(row)
            .max((row + 1).saturating_sub(g.rows))
            .min(view.rows.len().div_ceil(g.cols).saturating_sub(g.rows));
        view.offset = first * g.cols;
        let overlay = hide_art(&self.picker, &app.dialog);
        for (n, item) in view
            .rows
            .iter()
            .enumerate()
            .skip(view.offset)
            .take(app.page_size)
        {
            let i = n - view.offset;
            let x = g.left + (i % g.cols) as u16 * (g.w + g.gap);
            let y = g.top + (i / g.cols) as u16 * (g.h + 2 + g.gap_y);
            let img = Rect::new(x, y, g.w, g.h);
            let selected = n == view.cursor;
            let path = item.first();
            let track = path.and_then(|p| app.db.track(p));
            let current = !view.grouped() && path.is_some() && path == app.db.current_path();
            if !overlay {
                if let Some(path) = path {
                    self.gallery
                        .render(f, img, Source::Local(path.clone()), &self.picker, t);
                } else if item.mix_count.is_some() {
                    let covers = item.mix_covers(&app.db);
                    if covers.len() == 4 && img.height >= 4 {
                        let (w, h) = (img.width / 2, img.height / 2);
                        for (slot, path) in covers.into_iter().enumerate() {
                            let (dx, dy) = (slot as u16 % 2, slot as u16 / 2);
                            let tile = Rect::new(
                                img.x + dx * w,
                                img.y + dy * h,
                                w + dx * (img.width % 2),
                                h + dy * (img.height % 2),
                            );
                            self.gallery.render(
                                f,
                                tile,
                                Source::Local(path.clone()),
                                &self.picker,
                                t,
                            );
                        }
                    } else if let Some(path) = covers.first() {
                        self.gallery.render(
                            f,
                            img,
                            Source::Local((*path).clone()),
                            &self.picker,
                            t,
                        );
                    }
                } else {
                    tint(f, img, t.layer);
                    center(f, img, y + g.h / 2, "♪", t.muted);
                }
            }
            let Some((title, subtitle)) = labels(view, item, track) else {
                continue;
            };
            let details = Rect::new(x, y + g.h, g.w, 2);
            if selected {
                tint(f, details, selection(t));
                for dy in 0..2 {
                    put(f, x, details.y + dy, 1, "▌", t.accent);
                }
            }
            let offset = if selected { 2 } else { 0 };
            let x0 = x + offset;
            let w = g.w - offset;
            let liked = !view.grouped() && path.is_some_and(|p| app.db.liked.contains(p));
            let mark = if current { "▶ " } else { "" };
            let color = if current {
                t.secondary
            } else if selected {
                t.accent
            } else {
                t.fg
            };
            put(
                f,
                x0,
                details.y,
                w.saturating_sub(if liked { 2 } else { 0 }),
                &format!("{mark}{title}"),
                Style::new().fg(color).bold(),
            );
            if liked {
                put(f, x + g.w - 1, details.y, 1, "♥", t.love);
            }
            let len = if item.name.is_none() && item.duration > 0. && w >= 18 {
                duration(item.duration.round())
            } else {
                String::new()
            };
            put(
                f,
                x0,
                details.y + 1,
                w.saturating_sub(width(&len) + 1),
                &subtitle,
                t.sub,
            );
            put(
                f,
                x + g.w - width(&len),
                details.y + 1,
                width(&len),
                &len,
                t.muted,
            );
            self.hits
                .push((Rect::new(x, y, g.w, g.h + 2), Click::Row(n)));
        }
        scroll(f, r, first, view.rows.len().div_ceil(g.cols), g.rows, t);
    }
}

impl Ui {
    // Native graphics and block terminals have different cell aspect ratios.
    pub(super) fn thumbnail(
        &mut self,
        f: &mut Frame,
        app: &App,
        row: Rect,
        source: Option<Source>,
        t: Theme,
    ) -> u16 {
        if !app.thumbnails() {
            return 2;
        }
        let font = self.picker.font_size();
        let ratio = (font.height as f32 / font.width.max(1) as f32).clamp(1.3, 2.7);
        let aspect = if matches!(source, Some(Source::YouTube(_))) {
            16. / 9.
        } else {
            1.
        };
        let w = ((row.height as f32 * ratio * aspect).round() as u16).min(13);
        let rect = Rect::new(row.x + 2, row.y, w, row.height);
        if !hide_art(&self.picker, &app.dialog) {
            if let Some(source) = source {
                self.gallery.render(f, rect, source, &self.picker, t);
            } else {
                tint(f, rect, t.layer);
                center(f, rect, row.y + row.height / 2, "♪", t.muted);
            }
        }
        w + 4
    }

    pub(super) fn thumbnail_list(&mut self, f: &mut Frame, app: &mut App, r: Rect, t: Theme) {
        let height = if r.height >= 14 { 3 } else { 2 };
        let stride = height + 1;
        let rows = ((r.height + 1) / stride).max(1) as usize;
        app.page_size = rows;
        let view = &mut app.view;
        view.offset = view
            .offset
            .min(view.cursor)
            .max((view.cursor + 1).saturating_sub(rows))
            .min(view.rows.len().saturating_sub(rows));
        let view = &app.view;
        for (i, item) in view.rows.iter().enumerate().skip(view.offset).take(rows) {
            let y = r.y + (i - view.offset) as u16 * stride;
            let row = Rect::new(r.x, y, r.width, height);
            let selected = i == view.cursor;
            if selected {
                highlight(f, row, t);
            }
            let path = item.first();
            let track = path.and_then(|p| app.db.track(p));
            let cover = path
                .cloned()
                .or_else(|| item.mix_covers(&app.db).first().copied().cloned());
            let x = r.x + self.thumbnail(f, app, row, cover.map(Source::Local), t);
            let current = !view.grouped()
                && if view.tab == Tab::Queue {
                    app.db.current == Some(item.source)
                } else {
                    path.is_some() && path == app.db.current_path()
                };
            let Some((title, subtitle)) = labels(view, item, track) else {
                continue;
            };
            let color = if current {
                t.secondary
            } else if selected {
                t.accent
            } else {
                t.fg
            };
            let mark = if current { "▶ " } else { "" };
            let time = if item.duration > 0. {
                duration(item.duration.round())
            } else {
                String::new()
            };
            let end = r.right() - 2;
            let text_width = (end - x).saturating_sub(width(&time) + 2);
            let title_width = if r.width >= 76 && !view.grouped() {
                text_width * 3 / 5
            } else {
                text_width
            };
            put(
                f,
                x,
                y,
                title_width,
                &format!("{mark}{title}"),
                Style::new().fg(color).bold(),
            );
            put(f, x, y + 1, title_width, &subtitle, t.sub);
            if title_width < text_width
                && let Some(track) = track
                && let Some(path) = path
            {
                put(
                    f,
                    x + title_width + 2,
                    y,
                    text_width - title_width - 2,
                    app.db.credit(path).album_title().unwrap_or(""),
                    t.sub,
                );
                if track.year > 0 {
                    put(
                        f,
                        x + title_width + 2,
                        y + 1,
                        4,
                        &track.year.to_string(),
                        t.muted,
                    );
                }
            }
            put(f, end - width(&time), y, width(&time), &time, t.sub);
            if !view.grouped() && path.is_some_and(|p| app.db.liked.contains(p)) {
                put(f, end - 1, y + 1, 1, "♥", t.love);
            }
            self.hits.push((row, Click::Row(i)));
        }
        scroll(f, r, view.offset, view.rows.len(), rows, t);
    }
}
