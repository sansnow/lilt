use super::*;

impl Ui {
    pub(super) fn sidebar(&mut self, f: &mut Frame, app: &App, r: Rect, t: Theme) {
        tint(f, r, t.layer);
        let brand_y = u16::from(r.height > 19);
        put(f, 2, brand_y, 4, "▂▅▇▃", t.accent);
        put(f, 8, brand_y, 5, "lilt", Style::new().fg(t.fg).bold());
        let tall = r.height >= 37;
        let step = if r.height >= 34 { 2 } else { 1 };
        let headers = r.height >= 23;
        let section_gap = u16::from(tall || (26..34).contains(&r.height));
        let mut y = 2 + brand_y;
        for (heading, entries) in [
            ("", &[("⌂", "Home", 'H')][..]),
            (
                "LIBRARY",
                &[
                    ("♪", "Tracks", '1'),
                    ("◉", "Albums", '2'),
                    ("♬", "Artists", '3'),
                    ("◇", "Genres", '4'),
                    ("▱", "Folders", '5'),
                    ("≡", "Playlists", '6'),
                    ("♡", "Liked", '7'),
                ],
            ),
            (
                "PLAYBACK",
                &[
                    ("☰", "Queue", '8'),
                    ("♫", "Lyrics", '9'),
                    ("⤨", "Random", 'o'),
                ],
            ),
            (
                "DISCOVER",
                &[
                    ("▶", "YouTube", 'y'),
                    ("↓", "Downloads", 'D'),
                    ("+", "Add music", 'a'),
                ],
            ),
        ] {
            if !heading.is_empty() {
                if step == 1 {
                    y += 1;
                }
                if headers {
                    let label = match heading {
                        "LIBRARY" => "Library",
                        "PLAYBACK" => "Playback",
                        _ => "Discover",
                    };
                    let mut palette = t;
                    palette.bg = t.layer;
                    palette.fg = t.accent;
                    let styled = section_gap > 0
                        && r.width >= 20
                        && !hide_art(&self.picker, &app.dialog)
                        && self.lettering(f, Rect::new(2, y, 14, 2), label, None, palette);
                    if !styled {
                        put(f, 2, y, 10, heading, Style::new().fg(t.accent).bold());
                    }
                    if !styled {
                        let x = width(heading) + 4;
                        put(
                            f,
                            x,
                            y,
                            r.width - x - 2,
                            &"─".repeat((r.width - x - 2) as usize),
                            t.border,
                        );
                    }
                    y += 1 + section_gap;
                }
            }
            for &(icon, label, key) in entries {
                let active = tab_key(app.view.tab.index()) == key;
                let row = Rect::new(0, y, r.width, 1);
                if active {
                    highlight(f, row, t);
                }
                let icon_color = if active {
                    t.accent
                } else if key == '7' {
                    t.love
                } else {
                    t.muted
                };
                let style = if active || key == 'H' {
                    Style::new().fg(t.fg).bold()
                } else {
                    Style::new().fg(t.sub)
                };
                put(f, 2, y, 2, icon, Style::new().fg(icon_color).bold());
                let left = if r.width < 18 { 4 } else { 5 };
                let right = r.width - 3;
                put(f, left, y, right - left, label, style);
                if key == 'D' && r.width >= 22 {
                    let n = app
                        .db
                        .jobs
                        .iter()
                        .filter(|j| j.state == State::Queued)
                        .count();
                    if n > 0 {
                        put(f, right - 4, y, 3, &n.to_string(), t.secondary);
                    }
                }
                put(
                    f,
                    right,
                    y,
                    1,
                    &key.to_string(),
                    if active { t.accent } else { t.muted },
                );
                self.hits.push((row, Click::Key(Char(key))));
                y += step;
            }
        }
        if r.bottom() >= y + 2 {
            let y = r.bottom() - 2;
            let name = &app.settings.themes[theme_index(app)].0;
            put(f, 2, y, 1, "●", t.accent);
            put(f, 5, y, r.width - 9, name, t.sub);
            put(f, r.width - 3, y, 1, "t", t.muted);
            self.hits
                .push((Rect::new(0, y, r.width, 1), Click::Key(Char('t'))));
        }
    }

    pub(super) fn top(&mut self, f: &mut Frame, app: &App, r: Rect, t: Theme) {
        let tab = app.view.tab;
        let y = r.y;
        let mut edge = r.right();
        let mut button = |label: &str, key: char, active: bool| {
            let len = width(label);
            if edge.saturating_sub(r.x) < len + 19 {
                return;
            }
            edge -= len;
            let style = if active {
                Style::new().fg(t.accent).bold()
            } else {
                Style::new().fg(t.muted)
            };
            put(f, edge, y, len, label, style);
            self.hits
                .push((Rect::new(edge, y, len, 1), Click::Key(Char(key))));
            edge = edge.saturating_sub(3);
        };
        button(
            if r.width >= 56 {
                "T  Thumbnails"
            } else {
                "T  Thumbs"
            },
            'T',
            app.thumbnails(),
        );
        match tab {
            Tab::YouTube => button("/  Search", '/', false),
            Tab::Downloads if app.transfers.installed => button("/  Search", '/', false),
            Tab::Downloads => {}
            _ => {
                button("/  Search", '/', false);
                if tab != Tab::Queue {
                    button(if app.grid() { "V  Grid" } else { "V  List" }, 'V', true);
                }
                if r.width > 80
                    && !app.view.grouped()
                    && !matches!(tab, Tab::Queue | Tab::Playlists | Tab::Albums)
                {
                    button(&format!("S  {:?}", app.db.sort), 'S', false);
                }
            }
        }
        let mut title = if tab == Tab::Library {
            "Tracks".into()
        } else {
            tab.label().to_string()
        };
        if let Some(mixes) = app.view.mix_label() {
            title = mixes.to_string();
        }
        if let Some(name) = &app.view.group {
            title = format!("{title}  /  {name}");
        }
        if !app.view.query.is_empty() {
            title += &format!("  /  {}", app.view.query);
        }
        let count = app.view.rows.len();
        let detail = match tab {
            Tab::YouTube => {
                if app.search.query.is_empty() {
                    String::new()
                } else {
                    app.search.query.clone()
                }
            }
            Tab::Downloads if !app.transfers.installed => {
                let mut active = 0;
                let mut queued = 0;
                for job in &app.db.jobs {
                    if job.state == State::Queued {
                        if job.progress.is_empty() {
                            queued += 1;
                        } else {
                            active += 1;
                        }
                    }
                }
                format!("{active} active  ·  {queued} queued")
            }
            Tab::Lyrics => app
                .featured()
                .and_then(|p| app.db.track(p))
                .map(|s| s.title.clone())
                .unwrap_or_default(),
            _ if !app.view.query.is_empty() => format!("{count} matches"),
            _ if count == 0 => String::new(),
            Tab::Playlists if app.view.grouped() => String::new(),
            _ => format!("{count}  ·  {}", total(app.view.duration)),
        };
        put(
            f,
            r.x,
            y,
            edge.saturating_sub(r.x),
            &title,
            Style::new().fg(t.accent).bold(),
        );
        let dx = r.x.saturating_add(width(&title)).saturating_add(3);
        if dx.saturating_add(4) < edge {
            put(f, dx, y, edge - dx, &detail, t.muted);
        }
        if r.height >= 2 {
            put(
                f,
                r.x,
                y + 1,
                r.width,
                &"─".repeat(r.width as usize),
                t.line,
            );
        }
    }

    pub(super) fn deck(&mut self, f: &mut Frame, app: &App, r: Rect, t: Theme) {
        let w = r.width;
        let high = r.height >= 4;
        let y = r.y + u16::from(high);
        tint(f, r, t.layer);
        let song = app.featured().and_then(|p| app.db.track(p));
        let playing = app.player.active && !app.player.paused;
        let now = duration(app.db.position);
        let len = song.map_or(0., |s| s.seconds);
        let end = duration(len.round());
        let big = w >= 80;
        let left = if big { w * 32 / 100 } else { w / 2 };
        let right = if big { w * 22 / 100 } else { 0 };
        let mut start = 2;
        if big
            && high
            && app.db.show_art
            && !hide_art(&self.picker, &app.dialog)
            && let Some(image) = &mut self.deck_cover
        {
            let size = (r.height - 1).min(4);
            let img = Rect::new(2, r.y + (r.height - size) / 2, size * 2, size);
            f.render_stateful_widget(
                StatefulImage::<StatefulProtocol>::new()
                    .resize(Resize::Scale(Some(FilterType::Triangle))),
                img,
                image,
            );
            start = img.right() + 2;
        }
        let title = song.map_or("Nothing playing", library::display_title);
        let heart = song.is_some() && left >= start + 16;
        let room = left - start - if heart { 5 } else { 1 };
        put(f, start, y, room, title, Style::new().fg(t.fg).bold());
        if r.height > 1 {
            put(
                f,
                start,
                y + 1,
                left - start - 1,
                song.map_or("Choose a track", library::display_artist),
                t.accent,
            );
        }
        if r.height >= 5
            && let Some(song) = song
            && let Some(path) = app.featured()
        {
            let line = app.db.credit(path).album_line(song.year);
            put(
                f,
                start,
                y + 2,
                left - start - 1,
                &line,
                Style::new().fg(t.muted).italic(),
            );
        }
        self.hits
            .push((Rect::new(1, r.y, left - 1, r.height), Click::Key(Char('f'))));
        if heart {
            let liked = app.featured().is_some_and(|p| app.db.liked.contains(p));
            let x = start + room.min(width(title)) + 2;
            put(
                f,
                x,
                y,
                2,
                if liked { "♥" } else { "♡" },
                if liked { t.love } else { t.sub },
            );
            self.hits
                .push((Rect::new(x - 1, y, 3, 1), Click::LikeCurrent));
        }
        let mid = if big {
            (w + left - right) / 2
        } else {
            left + (w - left) / 2
        };
        let span = w - left - right;
        let mut controls = vec![
            ("▌◀", 'p', t.fg),
            (if playing { " ▍▍ " } else { " ▶  " }, ' ', t.accent),
            ("▶▐", 'n', t.fg),
        ];
        if span >= 31 {
            controls.insert(
                0,
                (
                    "Shuffle",
                    's',
                    if app.db.shuffle { t.accent } else { t.muted },
                ),
            );
            controls.push((
                repeat_label(app.db.repeat),
                'r',
                if app.db.repeat != Repeat::Off {
                    t.accent
                } else {
                    t.muted
                },
            ));
        }
        let total: u16 = controls.iter().map(|(label, _, _)| width(label)).sum();
        let gaps = controls.len() as u16 - 1;
        let gap = (span.saturating_sub(total + 4) / gaps).clamp(1, 5);
        let mut x = mid - (total + gap * gaps) / 2;
        for (label, key, color) in controls {
            let len = width(label);
            put(f, x, y, len, label, Style::new().fg(color).bold());
            self.hits
                .push((Rect::new(x - 1, y, len + 2, 1), Click::Key(Char(key))));
            x += len + gap;
        }
        let timeline = if r.height >= 5 { y + 2 } else { y + 1 };
        let a = left + 1;
        let b = w - right - 1;
        if b - a >= width(&now) + width(&end) + 5 {
            put(f, a, timeline, width(&now), &now, t.sub);
            put(f, b - width(&end), timeline, width(&end), &end, t.sub);
            let x = a + width(&now) + 1;
            let size = b - width(&end) - 1 - x;
            let pct = if len > 0. {
                (app.db.position / len).clamp(0., 1.)
            } else {
                0.
            };
            meter(f, x, timeline, size, pct, t);
            self.hits
                .push((Rect::new(x, timeline, size, 1), Click::Position));
        }
        if !big {
            return;
        }
        let volume = app.db.volume;
        let span = (right - 10).min(22);
        let x = w - 7 - span;
        let mut queue = format!("Queue  {}", app.db.queue.len());
        if width(&queue) + 12 > right {
            queue.truncate(5);
        }
        let links = [("Lyrics", '9'), (queue.as_str(), '8')];
        let mut edge = w - 2;
        for (label, key) in links.into_iter().rev() {
            let len = width(label);
            if edge < w - right + len + 1 {
                break;
            }
            edge -= len;
            put(
                f,
                edge,
                y,
                len,
                label,
                Style::new()
                    .fg(if key == tab_key(app.view.tab.index()) {
                        t.accent
                    } else {
                        t.sub
                    })
                    .bold(),
            );
            self.hits
                .push((Rect::new(edge - 1, y, len + 2, 1), Click::Key(Char(key))));
            edge -= 3;
        }
        if app.player.muted {
            put(f, x, timeline, span + 5, "Muted   m", t.love);
        } else {
            meter(f, x, timeline, span, volume as f64 / 100., t);
            put(f, w - 6, timeline, 5, &format!("{volume:>3}%"), t.sub);
            self.hits
                .push((Rect::new(x, timeline, span, 1), Click::Volume));
        }
        self.hits.push((
            Rect::new(if app.player.muted { x } else { w - 6 }, timeline, 6, 1),
            Click::Key(Char('m')),
        ));
    }

    pub(super) fn hints(&mut self, f: &mut Frame, app: &App, t: Theme) {
        let w = f.area().width;
        let y = f.area().bottom() - 1;
        if app.dialog.is_none()
            && let Some((note, _)) = &app.notice
        {
            put(f, 2, y, w - 4, note, t.accent);
            return;
        }
        if app.scanning() {
            put(f, 2, y, w - 4, "Scanning music…", t.accent);
            return;
        }
        let mut hints = vec![];
        let tab = app.view.tab;
        if tab == Tab::Home {
            hints.extend([
                (
                    "Enter",
                    if app.view.home.focus.is_some() {
                        "Open"
                    } else {
                        "Play"
                    },
                    KeyCode::Enter,
                ),
                ("← →", "Browse", KeyCode::Right),
                ("/", "Search", Char('/')),
                ("1", "Tracks", Char('1')),
                ("f", "Now playing", Char('f')),
                (
                    "Space",
                    if app.player.active && !app.player.paused {
                        "Pause"
                    } else {
                        "Play"
                    },
                    Char(' '),
                ),
                ("a", "Add", Char('a')),
                ("y", "YouTube", Char('y')),
            ]);
        } else if tab == Tab::YouTube {
            hints.push(("/", "Search", Char('/')));
            if app.search.opened.is_some() || !app.search.in_lists {
                hints.extend([
                    ("Enter", "Stream", KeyCode::Enter),
                    ("d", "Download", Char('d')),
                    ("e", "Enqueue", Char('e')),
                ]);
            }
            if app.search.opened.is_some() {
                hints.extend([
                    ("A", "Get playlist", Char('A')),
                    ("Esc", "Back", KeyCode::Esc),
                ]);
            } else {
                hints.push((
                    "h l",
                    "Songs / playlists",
                    if app.search.in_lists {
                        KeyCode::Left
                    } else {
                        KeyCode::Right
                    },
                ));
                if app.search.in_lists {
                    hints.push(("Enter", "Browse", KeyCode::Enter));
                    hints.push(("d", "Download", Char('d')));
                }
            }
            hints.push(("D", "Downloads", Char('D')));
        } else if tab == Tab::Downloads && !app.transfers.installed {
            hints.extend([
                ("→", "Installed", KeyCode::Right),
                ("Enter", "Open / play", KeyCode::Enter),
                ("P", "Pause / resume", Char('P')),
                ("x", "Cancel", Char('x')),
                ("y", "YouTube", Char('y')),
            ]);
        } else {
            if Workspace::new(f.area()).sidebar.width == 0 {
                hints.push(("o", "Random", Char('o')));
                hints.push(("Tab", "Views", KeyCode::Tab));
            }
            if app.view.group.is_some()
                || app.view.mix_label().is_some()
                || !app.view.query.is_empty()
            {
                hints.push(("Esc", "Back", KeyCode::Esc));
            }
            if tab == Tab::Downloads {
                hints.push(("←", "Activity", KeyCode::Left));
            }
            let folder = app.view.selected().is_some_and(|r| r.mix_count.is_some());
            if app.view.grouped() {
                hints.push(("Enter", "Open", KeyCode::Enter));
                if !folder {
                    hints.push(("A", "Play", Char('A')));
                }
            } else if !app.view.rows.is_empty() {
                hints.push(("Enter", "Play", KeyCode::Enter));
            }
            if app.db.current.is_some() {
                hints.push(("f", "Now playing", Char('f')));
                hints.push((
                    "Space",
                    if app.player.active && !app.player.paused {
                        "Pause"
                    } else {
                        "Resume"
                    },
                    Char(' '),
                ));
            }
            if tab == Tab::Queue && app.db.current.is_some() {
                hints.push(("O", "Mix next", Char('O')));
            }
            if folder {
                hints.push(("N", "New playlist", Char('N')));
            } else if app.view.automatic() {
                hints.extend([
                    ("Ctrl+P", "Save", KeyCode::Insert),
                    ("e", "Enqueue", Char('e')),
                ]);
            } else if tab == Tab::Queue || (tab == Tab::Playlists && app.view.group.is_some()) {
                hints.extend([("J K", "Move", Char('J')), ("d", "Remove", Char('d'))]);
            } else {
                hints.extend([
                    ("a", "Add", Char('a')),
                    ("e", "Enqueue", Char('e')),
                    ("Ctrl+P", "Playlist", KeyCode::Insert),
                    ("L", "Like", Char('L')),
                ]);
            }
            hints.push(("t", "Theme", Char('t')));
        }
        let mut x = 2;
        for (key, name, code) in hints
            .into_iter()
            .take(5)
            .chain([("?", "Help", Char('?')), ("q", "Quit", Char('q'))])
        {
            if key == "?" {
                x = w - 15;
            } else if key == "q" {
                x = w - 7;
            }
            let n = width(key) + 1 + width(name);
            if x + n > w - 17 && !matches!(key, "?" | "q") {
                continue;
            }
            put(f, x, y, width(key), key, Style::new().fg(t.sub).bold());
            put(f, x + width(key) + 1, y, width(name), name, t.muted);
            self.hits.push((Rect::new(x, y, n, 1), Click::Key(code)));
            x += n + 3;
        }
    }
}

pub(super) fn meter(f: &mut Frame, x: u16, y: u16, w: u16, ratio: f64, t: Theme) {
    let n = (ratio * f64::from(w.saturating_sub(1))).round() as u16;
    for i in 0..w {
        let (ch, color) = if i == n {
            ("●", t.accent)
        } else if i < n {
            ("━", t.accent)
        } else {
            ("─", t.line)
        };
        put(f, x + i, y, 1, ch, color);
    }
}
