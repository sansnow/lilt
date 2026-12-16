mod dialogs;
mod gallery;
mod graphics;
use graphics::{Asset, Graphics};
mod home;
mod lyrics;
mod now;
mod online;
mod pointer;
mod shell;
use crate::{online::State, settings::Theme};
use Color::Rgb;
pub const HELP_LEN: usize = dialogs::HELP.len();

use crossterm::event::{
    KeyCode::{self, Char},
    KeyEvent, MouseButton, MouseEvent, MouseEventKind,
};
use image::imageops::FilterType;
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear},
};
use ratatui_image::{Resize, StatefulImage, picker::Picker, protocol::StatefulProtocol};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    app::App,
    browser::{Tab, duration, total},
    input::{Dialog, Prompt},
    library::{self, Repeat, Sort},
    media::{self, BANDS},
};

/// Shared geometry for navigation, inline prompts and playback. Allocate the
/// fixed rows first, so changing a filter never moves the workspace.
struct Workspace {
    sidebar: Rect,
    content: Rect,
    deck: Rect,
    head: u16,
}

impl Workspace {
    fn new(area: Rect) -> Self {
        let (w, h) = (area.width, area.height);
        let side = if w >= 76 && h >= 24 {
            (w / 6).clamp(17, 25)
        } else {
            0
        };
        let deck = if h >= 32 {
            5
        } else if h >= 21 {
            4
        } else {
            2
        };
        let bottom = h - deck - 1;
        let pad = if w > 100 { 3 } else { 2 };
        let top = u16::from(h >= 23);
        Self {
            sidebar: Rect::new(0, 0, side, bottom),
            content: Rect::new(side + pad, top, w - side - 2 * pad, bottom - top),
            deck: Rect::new(0, bottom, w, deck),
            head: 2 + top,
        }
    }
}

fn theme_index(app: &App) -> usize {
    (match app.dialog {
        Some(Dialog::Themes(i)) => i,
        _ => app.db.theme,
    }) % app.settings.themes.len()
}
fn theme(app: &App) -> Theme {
    app.settings.themes[theme_index(app)].1
}
fn tab_key(i: usize) -> char {
    match i {
        9 => 'y',
        10 => 'D',
        11 => 'H',
        _ => (b'1' + i as u8) as char,
    }
}
fn selection(t: Theme) -> Color {
    t.selection
        .unwrap_or_else(|| gradient(t.bg, t.accent, 0.16))
}
fn highlight(f: &mut Frame, r: Rect, t: Theme) {
    tint(f, r, selection(t));
    for y in r.y..r.bottom() {
        put(f, r.x, y, 1, "▌", t.accent);
    }
}
fn hide_art(picker: &Picker, dialog: &Option<Dialog>) -> bool {
    use ratatui_image::picker::ProtocolType;
    !matches!(
        dialog,
        None | Some(Dialog::Input(Prompt::Search(_) | Prompt::YouTube, _))
    ) && !matches!(
        picker.protocol_type(),
        ProtocolType::Halfblocks | ProtocolType::Kitty
    )
}
fn scroll(f: &mut Frame, r: Rect, first: usize, count: usize, visible: usize, t: Theme) {
    let (x, y, h) = (r.right(), r.y, r.height);
    if count <= visible || h == 0 {
        return;
    }
    let len = (visible * h as usize / count).max(1).min(h as usize);
    let pos = (h as usize - len) * first / (count - visible);
    for i in 0..h as usize {
        put(
            f,
            x,
            y + i as u16,
            1,
            "▏",
            if (pos..pos + len).contains(&i) {
                t.accent
            } else {
                t.line
            },
        );
    }
}

pub fn monochrome() -> bool {
    match std::env::var("LILT_COLOR").as_deref() {
        Ok("always") => false,
        Ok("never") => true,
        _ => std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty()),
    }
}

fn gradient(a: Color, b: Color, k: f32) -> Color {
    let interp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k.clamp(0., 1.)) as u8;
    match (a, b) {
        (Rgb(r, g, b), Rgb(x, y, z)) => Rgb(interp(r, x), interp(g, y), interp(b, z)),
        _ => a,
    }
}

fn width(s: &str) -> u16 {
    s.width().min(u16::MAX as usize) as u16
}

fn clip(s: &str, w: u16) -> String {
    if width(s) <= w {
        return s.into();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut left = w - 1;
    for ch in s.graphemes(true) {
        let cw = width(ch);
        if cw > left {
            break;
        }
        left -= cw;
        out.push_str(ch);
    }
    out.push('…');
    out
}

fn put(f: &mut Frame, x: u16, y: u16, w: u16, text: &str, style: impl Into<Style>) {
    if x >= f.area().right() || y >= f.area().bottom() || w == 0 {
        return;
    }
    let w = w.min(f.area().right() - x);
    f.buffer_mut()
        .set_stringn(x, y, clip(text, w), w as usize, style);
}

fn center(f: &mut Frame, area: Rect, y: u16, text: &str, style: impl Into<Style>) {
    let x = area.x + area.width.saturating_sub(width(text)) / 2;
    put(f, x, y, area.width, text, style);
}

fn repeat_label(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Off => "Repeat",
        Repeat::All => "Repeat ∞",
        Repeat::One => "Repeat 1",
    }
}

fn tint(f: &mut Frame, area: Rect, color: Color) {
    f.buffer_mut().set_style(area, Style::new().bg(color));
}

fn panel(f: &mut Frame, r: Rect, label: &str, tail: &str, t: Theme) {
    f.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(t.border),
        r,
    );
    let max = r.width.saturating_sub(6);
    let tail_w = width(tail) + 2;
    let show = !tail.is_empty() && tail_w + width(label).min(18) + 3 < max;
    if show {
        put(
            f,
            r.right() - 2 - tail_w,
            r.y,
            tail_w,
            &format!(" {tail} "),
            t.sub,
        );
    }
    put(
        f,
        r.x + 2,
        r.y,
        max.saturating_sub(if show { tail_w + 1 } else { 0 }),
        &format!(" {label} "),
        Style::new().fg(t.accent).bold(),
    );
}

#[derive(Clone, Copy)]
enum Click {
    Key(KeyCode),
    Row(usize),
    Online(Option<bool>, usize),
    Job(usize),
    Volume,
    Lyric(usize),
    CaptionPanel,
    LikeCurrent,
    HomeLink(usize, usize),
    HomeStep(KeyCode),
    Position,
    Menu(usize),
}

pub struct Ui {
    picker: Graphics,
    mono: bool,
    cover: Option<Asset<StatefulProtocol>>,
    deck_cover: Option<Asset<StatefulProtocol>>,
    gallery: gallery::Gallery,
    now: now::Now,
    pointer: pointer::Pointer,
    lyrics: lyrics::Stage,
    hits: Vec<(Rect, Click)>,
}

impl Ui {
    pub fn new(picker: Picker) -> Self {
        Self {
            picker: Graphics::new(picker),
            mono: monochrome(),
            cover: None,
            deck_cover: None,
            gallery: Default::default(),
            now: Default::default(),
            pointer: Default::default(),
            lyrics: Default::default(),
            hits: vec![],
        }
    }

    pub fn release_images(
        &self,
        out: &mut impl std::io::Write,
        exiting: bool,
    ) -> std::io::Result<()> {
        self.picker.flush(out, exiting)
    }

    pub fn loading(&self, app: &App) -> bool {
        self.gallery.loading()
            || ((if app.fullscreen {
                app.captions
            } else {
                app.view.tab == Tab::Lyrics
            }) && self.lyrics.loading())
    }
    pub fn update(&mut self, app: &mut App) {
        self.gallery.poll(&self.picker);
        let path = app.featured().cloned();
        let changed = app.media.path != path;
        app.media.follow(
            path.as_ref(),
            app.db.spectrum && app.db.current.is_some(),
            app.db.position,
        );
        if changed {
            self.cover = None;
            self.lyrics.clear();
            self.deck_cover = None;
            self.now.reset_motion();
            app.view.lyric_scroll = None;
            app.caption_line = 0;
        }
        if let Some(img) = app.media.poll() {
            self.now.artwork(&img);
            self.lyrics.artwork(&img);
            // Kitty placements share an image ID per protocol. Keep the deck
            // thumbnail independent of the large artwork on the same frame.
            self.deck_cover = Some(self.picker.resizable(img.thumbnail(192, 192)));
            self.cover = Some(self.picker.resizable(img));
        }
    }

    pub fn reset_pointer(&mut self) {
        self.pointer = Default::default();
    }

    pub fn interacting(&self) -> bool {
        self.pointer.active()
    }

    pub fn mouse(&mut self, app: &mut App, event: MouseEvent) -> anyhow::Result<()> {
        if app.dialog.is_none()
            && matches!(event.kind, MouseEventKind::Moved | MouseEventKind::Drag(_))
        {
            self.pointer
                .movement(Position::new(event.column, event.row));
        }
        let send = |app: &mut App, k| app.key(KeyEvent::from(k));
        match event.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                if app.dialog.is_some()
                    && !matches!(
                        app.dialog,
                        Some(
                            Dialog::Files(_)
                                | Dialog::Input(
                                    Prompt::Path(_) | Prompt::Command(_) | Prompt::Search(_),
                                    _
                                )
                                | Dialog::Playlists(..)
                                | Dialog::Help(_)
                                | Dialog::Themes(_)
                        )
                    )
                {
                    return Ok(());
                }
                if app.dialog.is_none()
                    && self.hits.iter().any(|(r, action)| {
                        matches!(action, Click::CaptionPanel)
                            && r.contains(Position::new(event.column, event.row))
                    })
                {
                    return send(
                        app,
                        if event.kind == MouseEventKind::ScrollDown {
                            KeyCode::PageDown
                        } else {
                            KeyCode::PageUp
                        },
                    );
                }
                let key = if event.kind == MouseEventKind::ScrollDown {
                    KeyCode::Down
                } else {
                    KeyCode::Up
                };
                for _ in 0..if app.fullscreen
                    || app.view.tab == Tab::Home
                    || app.grid()
                    || app.dialog.is_some()
                {
                    1
                } else {
                    3
                } {
                    send(app, key)?;
                }
            }
            MouseEventKind::Down(MouseButton::Right) => send(app, KeyCode::Esc)?,
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left) => {
                let drag = matches!(event.kind, MouseEventKind::Drag(_));
                for (area, action) in self.hits.iter().rev() {
                    if !area.contains(Position::new(event.column, event.row)) {
                        continue;
                    }
                    let fraction = f64::from(event.column - area.x)
                        / f64::from(area.width.saturating_sub(1).max(1));
                    match *action {
                        Click::Volume => app.volume((100. * fraction).round() as u8)?,
                        Click::Position => {
                            if let Some(track) = app.featured().and_then(|p| app.db.track(p)) {
                                app.seek(track.seconds * fraction)?;
                            }
                        }
                        _ if drag => {}
                        Click::HomeStep(k) => {
                            app.view.home.focus = None;
                            send(app, k)?;
                        }
                        Click::HomeLink(col, index) => app.open_home_link(col, index)?,
                        Click::LikeCurrent => {
                            app.toggle_like(app.featured().cloned().into_iter().collect())?
                        }
                        Click::CaptionPanel => {}
                        Click::Lyric(index) if app.fullscreen => app.select_caption(index)?,
                        Click::Lyric(index) => {
                            app.view.lyric_scroll = Some(index);
                            if app.media.lyrics.synced {
                                send(app, KeyCode::Enter)?;
                            }
                        }
                        Click::Key(k) => send(app, k)?,
                        Click::Row(index) => {
                            app.view.home.focus = None;
                            app.view.cursor = index;
                            send(app, KeyCode::Enter)?;
                        }
                        Click::Online(kind, i) => {
                            if let Some(lists) = kind {
                                app.search.in_lists = lists;
                            }
                            app.search.current().cursor = i;
                            send(app, KeyCode::Enter)?;
                        }
                        Click::Job(i) => {
                            if app.transfers.cursor == i {
                                send(app, KeyCode::Enter)?;
                            } else {
                                app.transfers.cursor = i;
                            }
                        }
                        Click::Menu(i) => {
                            match &mut app.dialog {
                                Some(Dialog::Input(Prompt::Path(state), text)) => {
                                    state.accept(text, i);
                                    return Ok(());
                                }
                                Some(Dialog::Files(files)) => files.index = i,
                                Some(
                                    Dialog::Playlists(_, index)
                                    | Dialog::Themes(index)
                                    | Dialog::Input(Prompt::Command(index), _),
                                ) => *index = i,
                                _ => return Ok(()),
                            }
                            send(app, KeyCode::Enter)?;
                        }
                    }
                    break;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn draw(&mut self, f: &mut Frame, app: &mut App) {
        self.hits.clear();
        self.pointer.begin_frame();
        if app.dialog.is_some()
            || !app.db.spectrum
            || (!app.fullscreen && app.view.tab == Tab::Lyrics)
        {
            self.reset_pointer();
        }
        let t = theme(app);
        let area = f.area();
        tint(f, area, t.bg);
        let (w, h) = (area.width, area.height);
        if w < 42 || h < 12 {
            let msg = if w >= 27 {
                "42 × 12 minimum   ^C Quit"
            } else {
                "42×12  ^C Quit"
            };
            center(f, area, h / 2, msg, t.accent);
            return;
        }
        if app.fullscreen {
            self.fullscreen(f, app, t);
        } else if app.view.tab == Tab::Lyrics {
            self.lyric_view(f, app, t);
        } else {
            let layout = Workspace::new(area);
            if layout.sidebar.width > 0 {
                self.sidebar(f, app, layout.sidebar, t);
            }
            let panel = layout.content;
            let mut body = Rect::new(
                panel.x,
                panel.y + layout.head,
                panel.width,
                panel.height - layout.head,
            );
            app.grid_cols = 1;
            if app.view.tab == Tab::Home {
                self.home(f, app, panel, t);
            } else {
                self.top(
                    f,
                    app,
                    Rect::new(panel.x, panel.y, panel.width, layout.head),
                    t,
                );
                if app.view.tab == Tab::YouTube {
                    self.youtube(f, app, body, t);
                } else if app.view.tab == Tab::Downloads {
                    self.downloads(f, app, body, t);
                } else if app.grid() && !app.view.rows.is_empty() && body.height >= 7 {
                    self.grid(f, app, body, t);
                } else {
                    if !app.thumbnails()
                        && app.db.show_art
                        && body.width >= 78
                        && body.height >= 13
                        && app.featured().is_some()
                        && !app.view.rows.is_empty()
                    {
                        let art_w = (body.width / 3).min(body.height * 2).min(48);
                        let jacket = Rect::new(body.right() - art_w, body.y, art_w, body.height);
                        body.width -= art_w + 3;
                        self.art(f, app, jacket, t);
                    }
                    self.table(f, app, body, t);
                }
            }
            self.deck(f, app, layout.deck, t);
            self.hints(f, app, t);
        }
        if app.dialog.is_some() {
            self.picker.before_overlay(f.buffer_mut());
            if matches!(app.dialog, Some(Dialog::Input(Prompt::Search(_), _))) {
                self.hits
                    .retain(|(_, action)| matches!(action, Click::Row(_)));
            } else {
                self.hits.clear();
            }
            self.dialog(f, app, t);
        }
        if self.mono {
            // Retain selection contrast and convert the cover pixels to luminance.
            for cell in &mut f.buffer_mut().content {
                if cell.bg == t.accent || cell.bg == selection(t) {
                    cell.modifier |= Modifier::REVERSED;
                }
                if matches!(cell.symbol(), "▀" | "▄" | " ")
                    && cell.bg != t.bg
                    && cell.bg != t.accent
                    && cell.bg != t.layer
                    && cell.bg != selection(t)
                    && let (Rgb(a, b, c), Rgb(d, e, g)) = (cell.fg, cell.bg)
                {
                    let value = (u32::from(a)
                        + 2 * u32::from(b)
                        + u32::from(c)
                        + u32::from(d)
                        + 2 * u32::from(e)
                        + u32::from(g))
                        / 8;
                    cell.set_char(
                        [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@']
                            [(value * 10 / 256) as usize],
                    );
                }
                cell.fg = Color::Reset;
                cell.bg = Color::Reset;
            }
        }
    }

    fn art(&mut self, f: &mut Frame, app: &App, r: Rect, t: Theme) {
        let Some(path) = app.featured() else { return };
        let Some(song) = app.db.track(path) else {
            return;
        };
        let h = (r.width / 2).min(r.height - 3);
        let rect = Rect::new(r.x, r.y, r.width, h);
        if !hide_art(&self.picker, &app.dialog)
            && let Some(state) = &mut self.cover
        {
            f.render_stateful_widget(
                StatefulImage::<StatefulProtocol>::new()
                    .resize(Resize::Scale(Some(FilterType::Triangle))),
                rect,
                state,
            );
        }
        self.hits.push((rect, Click::Key(Char('f'))));
        let y = rect.bottom() + 1;
        put(
            f,
            r.x,
            y,
            r.width,
            app.db
                .credit(path)
                .album_title()
                .unwrap_or_else(|| library::display_title(song)),
            Style::new().fg(t.fg).bold(),
        );
        let info = if crate::online::video_id(path).is_some() {
            "YouTube stream".into()
        } else {
            format!(
                "{}   {} kHz   {} kbps",
                library::extension(path).to_uppercase(),
                song.hz as f32 / 1000.,
                song.kbps
            )
        };
        put(f, r.x, y + 1, r.width, &info, t.muted);
        if app.db.spectrum && app.db.current.is_some() && r.bottom() >= y + 6 {
            let graph = Rect::new(r.x, y + 3, r.width, (r.bottom() - y - 3).min(9));
            spectrum(f, graph, app, t);
            let font = self.picker.font_size();
            self.pointer.scatter(
                f.buffer_mut(),
                graph,
                font.height as f32 / font.width.max(1) as f32,
            );
        }
    }
    fn table(&mut self, f: &mut Frame, app: &mut App, list: Rect, t: Theme) {
        if app.thumbnails() && !app.view.rows.is_empty() {
            self.thumbnail_list(f, app, list, t);
            return;
        }
        let scanning = app.scanning();
        let view = &mut app.view;
        let count = view.rows.len();
        if count == 0 {
            let (title, detail) = if scanning {
                ("Scanning your music…", "Reading local tags and artwork")
            } else if !view.query.is_empty() {
                ("No matches", "Edit your search or press Esc")
            } else if app.db.tracks.is_empty() {
                (
                    "Add music to get started",
                    "a  Local files    y  Search YouTube",
                )
            } else {
                match view.tab {
                    Tab::Queue => ("Your queue is empty", "1  Browse tracks    e  Enqueue"),
                    Tab::Liked => ("No liked songs yet", "1  Browse tracks    L  Like"),
                    Tab::Playlists if view.group.is_none() => {
                        ("Create a playlist", "N  New    Ctrl+P  Add a track")
                    }
                    _ => ("No tracks here", "Esc  Go back"),
                }
            };
            let y = list.y + list.height / 2;
            center(f, list, y - 1, title, Style::new().fg(t.fg).bold());
            center(f, list, y + 1, detail, t.secondary);
            if app.db.tracks.is_empty() {
                let half = list.width / 2;
                self.hits
                    .push((Rect::new(list.x, y + 1, half, 1), Click::Key(Char('a'))));
                self.hits.push((
                    Rect::new(list.x + half, y + 1, list.width - half, 1),
                    Click::Key(Char('y')),
                ));
            }
            return;
        }
        let group = view.grouped();
        let x = list.x + 1;
        let wide = list.width >= 52;
        let start = x + if wide { 6 } else { 3 };
        let end = list.right() - 2;
        let time_w = if list.width >= 74 { 8 } else { 5 };
        let available = end - start - time_w - 1;
        let artist_w = if group {
            0
        } else if available >= 27 {
            available * 32 / 100
        } else {
            0
        };
        let album_w = if group {
            10
        } else if available >= 51 {
            available * 28 / 100
        } else {
            0
        };
        let title_w = available - artist_w - album_w;
        let artist = start + title_w;
        let album = artist + artist_w;
        let header = list.y;
        let sort = |order: Sort| {
            if !group && !matches!(view.tab, Tab::Queue | Tab::Playlists) && app.db.sort == order {
                Style::new().fg(t.secondary).bold()
            } else {
                Style::new().fg(t.muted).bold()
            }
        };
        put(f, x + if wide { 2 } else { 0 }, header, 2, "#", t.muted);
        put(
            f,
            start,
            header,
            title_w - 1,
            if group { "Name" } else { "Title" },
            sort(Sort::Title),
        );
        if artist_w > 0 {
            put(
                f,
                artist,
                header,
                artist_w - 1,
                "Artist",
                sort(Sort::Artist),
            );
        }
        if album_w > 0 {
            put(
                f,
                album,
                header,
                album_w - 1,
                if view.tab == Tab::Playlists && view.grouped() && view.mix_label().is_none() {
                    "Contents"
                } else if group {
                    "Tracks"
                } else {
                    "Album"
                },
                sort(Sort::Album),
            );
        }
        put(f, end - 4, header, 4, "Time", sort(Sort::Duration));
        let first = header + if list.height >= 16 { 2 } else { 1 };
        let size = (list.bottom() - first) as usize;
        app.page_size = size;
        view.offset = view
            .offset
            .min(view.cursor)
            .max((view.cursor + 1).saturating_sub(size))
            .min(count.saturating_sub(size));
        for (index, row) in view.rows.iter().enumerate().skip(view.offset).take(size) {
            let y = first + (index - view.offset) as u16;
            let selected = index == view.cursor;
            let current = !group
                && if view.tab == Tab::Queue {
                    Some(row.source) == app.db.current
                } else {
                    app.db.current_path().is_some() && row.first() == app.db.current_path()
                };
            let row_area = Rect::new(list.x, y, list.width - 1, 1);
            self.hits.push((row_area, Click::Row(index)));
            if selected {
                highlight(f, row_area, t);
            }
            let fg = |color| {
                if current {
                    t.secondary
                } else if selected {
                    t.fg
                } else {
                    color
                }
            };
            let title_style = if selected {
                Style::new().fg(t.accent).bold()
            } else if current {
                Style::new().fg(fg(t.fg)).bold()
            } else {
                Style::new().fg(t.fg)
            };
            if current {
                put(
                    f,
                    x + if wide { 2 } else { 0 },
                    y,
                    2,
                    if app.player.paused || !app.player.active {
                        "Ⅱ"
                    } else {
                        "▶"
                    },
                    fg(t.accent),
                );
            } else if wide {
                put(
                    f,
                    x,
                    y,
                    4,
                    &format!("{:>3}", index + 1),
                    if selected { t.accent } else { fg(t.muted) },
                );
            } else if group {
                put(f, x, y, 2, "›", fg(t.secondary));
            }
            if let Some(name) = &row.name {
                let name = if view.tab == Tab::Folders {
                    tail_clip(name, title_w - 1)
                } else {
                    name.clone()
                };
                put(f, start, y, title_w - 1, &name, title_style);
                put(
                    f,
                    album,
                    y,
                    album_w - 1,
                    &row.mix_count.map_or_else(
                        || row.paths.len().to_string(),
                        |n| format!("{n} mix{}", if n == 1 { "" } else { "es" }),
                    ),
                    fg(t.sub),
                );
            } else if let Some(path) = row.first()
                && let Some(s) = app.db.track(path)
            {
                if app.db.liked.contains(path) {
                    put(f, start - 2, y, 1, "♥", fg(t.love));
                }
                put(
                    f,
                    start,
                    y,
                    title_w - 1,
                    library::display_title(s),
                    title_style,
                );
                if artist_w > 0 {
                    put(
                        f,
                        artist,
                        y,
                        artist_w - 1,
                        &app.db.credit(path).artist,
                        fg(t.sub),
                    );
                }
                if album_w > 0
                    && let Some(name) = app.db.credit(path).album_title()
                {
                    put(f, album, y, album_w - 1, name, fg(t.sub));
                }
            }
            let length = if row.mix_count.is_some() {
                "›".into()
            } else if row.duration > 0. {
                duration(row.duration.round())
            } else {
                "–".into()
            };
            put(
                f,
                end - width(&length).min(time_w),
                y,
                time_w,
                &length,
                fg(t.sub),
            );
        }
        scroll(
            f,
            Rect::new(list.x, first, list.width, size as u16),
            view.offset,
            count,
            size,
            t,
        );
    }
}

fn tail_clip(s: &str, w: u16) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut left = w - 1;
    let mut start = s.len();
    for (offset, glyph) in s.grapheme_indices(true).rev() {
        let Some(remaining) = left.checked_sub(width(glyph)) else {
            break;
        };
        start = offset;
        left = remaining;
    }
    format!("…{}", &s[start..])
}

fn spectrum(f: &mut Frame, r: Rect, app: &App, t: Theme) {
    let Some(frame) = app.analysis(app.visual_time()) else {
        return;
    };
    let blocks = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let stride = (r.width / 30).clamp(2, 5);
    let bars = (r.width / stride).min(BANDS as u16);
    let padding = (r.width - bars * stride).div_ceil(2);
    for i in 0..bars {
        let start = padding + i * stride;
        let end = start + stride;
        let a = i as usize * BANDS / bars as usize;
        let b = (i + 1) as usize * BANDS / bars as usize;
        let value = frame.bands[a..b].iter().copied().fold(0., f32::max);
        let height = (value * (r.height as f32 - 0.3) * 8.).round() as u16;
        for row in 0..r.height {
            let index = height.max(1).saturating_sub(row * 8).min(8) as usize;
            if index == 0 {
                break;
            }
            let k = row as f32 / (r.height - 1) as f32;
            let color = gradient(t.accent, t.secondary, k);
            put(
                f,
                r.x + start,
                r.bottom() - row - 1,
                end - start,
                &blocks[index].repeat((end - start - 1) as usize),
                color,
            );
        }
    }
}
