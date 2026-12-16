use super::*;

impl Ui {
    pub(super) fn home(&mut self, f: &mut Frame, app: &mut App, r: Rect, t: Theme) {
        let tall = r.height >= 26;
        let pad = u16::from(tall);
        let search = Rect::new(r.x, r.y, r.width - 16, 1 + 2 * pad);
        let mix = Rect::new(search.right() + 2, r.y, 14, search.height);
        tint(f, search, t.layer);
        put(
            f,
            search.x + 2,
            search.y + pad,
            1,
            "/",
            Style::new().fg(t.accent).bold(),
        );
        put(
            f,
            search.x + 5,
            search.y + pad,
            search.width - 6,
            if r.width < 60 {
                "Search music"
            } else {
                "Search tracks, artists or albums"
            },
            t.sub,
        );
        self.hits.push((search, Click::Key(Char('/'))));
        let empty = app.view.rows.is_empty();
        tint(f, mix, t.accent);
        let (label, key) = if empty {
            ("+ Add music", 'a')
        } else if app.mix.is_some() {
            ("Cancel mix", 'o')
        } else {
            ("▶  Random", 'o')
        };
        center(f, mix, mix.y + pad, label, Style::new().fg(t.bg).bold());
        self.hits.push((mix, Click::Key(Char(key))));
        if empty {
            let y = (search.bottom() + r.bottom()) / 2;
            center(
                f,
                r,
                y - 1,
                if app.scanning() {
                    "Finding music…"
                } else {
                    "Your library is empty"
                },
                Style::new().fg(t.fg).bold(),
            );
            for (dy, label, key) in [
                (0, "a  Add a folder or file", 'a'),
                (1, "y  Search YouTube", 'y'),
            ] {
                center(f, r, y + dy, label, t.accent);
                self.hits
                    .push((Rect::new(r.x, y + dy, r.width, 1), Click::Key(Char(key))));
            }
            return;
        }
        let title_y = search.bottom() + 1 + pad;
        let heading = if !app.db.recent.is_empty() || app.db.current.is_some() {
            "Jump back in"
        } else {
            "From your library"
        };
        let style = Style::new().fg(t.fg).bold();
        let large = tall && !hide_art(&self.picker, &app.dialog);
        if !large
            || !self.lettering(
                f,
                Rect::new(r.x, title_y - 1, (r.width - 15).min(32), 2),
                heading,
                None,
                t,
            )
        {
            put(f, r.x, title_y, r.width - 14, heading, style);
        }
        let count = app.view.rows.len();
        let y = title_y + 1 + u16::from(r.height >= 16);
        let available = r.bottom() - y;
        let h_max = if available >= 10 {
            available.saturating_sub(7 + 3 * pad)
        } else {
            available - 2
        };
        let font = self.picker.font_size();
        let ratio = (font.height as f32 / font.width.max(1) as f32).clamp(1.3, 2.7);
        let gap = if r.width >= 90 { 3 } else { 2 };
        let target = (h_max as f32 * ratio).round().clamp(16., 26.) as u16;
        let cols = (((r.width + gap) as f32 / (target + gap) as f32).round() as u16).clamp(2, 8);
        let w = (r.width + gap) / cols - gap;
        let h = if app.db.show_art {
            ((w as f32 / ratio).round() as u16).min(h_max)
        } else {
            0
        };
        app.page_size = usize::from(cols);
        let view = &mut app.view;
        view.offset = view
            .offset
            .min(view.cursor)
            .max((view.cursor + 1).saturating_sub(app.page_size))
            .min(count.saturating_sub(app.page_size));
        if count > app.page_size {
            let page = format!("‹  {} / {}  ›", view.cursor + 1, count);
            let start = r.right() - width(&page);
            put(f, start, title_y, width(&page), &page, t.muted);
            self.hits.push((
                Rect::new(start - 1, title_y, 3, 1),
                Click::HomeStep(KeyCode::Left),
            ));
            self.hits.push((
                Rect::new(r.right() - 2, title_y, 3, 1),
                Click::HomeStep(KeyCode::Right),
            ));
        }
        let caption_y = y + h + pad;
        let links_y = caption_y + 3 + 2 * pad;
        let links_h = r
            .bottom()
            .saturating_sub(links_y + u16::from(r.height >= 17));
        let stride = if links_h >= 9 { 2 } else { 1 };
        let inset = u16::from(links_h >= 5);
        let rows = links_h.saturating_sub(1 + inset).div_ceil(stride) as usize;
        view.home.visible = rows;
        if rows == 0 {
            view.home.focus = None;
        }
        for (n, item) in view
            .rows
            .iter()
            .enumerate()
            .skip(view.offset)
            .take(app.page_size)
        {
            let Some(path) = item.first() else { continue };
            let Some(track) = app.db.track(path) else {
                continue;
            };
            let x = r.x + (n - view.offset) as u16 * (r.width - w) / (cols - 1);
            let card = Rect::new(x, y, w, caption_y + 2 - y);
            let active = view.cursor == n && view.home.focus.is_none();
            let playing = app.db.current_path() == Some(path);
            if h > 0 && !hide_art(&self.picker, &app.dialog) {
                let art_w = ((h as f32 * ratio).round() as u16).min(w);
                self.gallery.render(
                    f,
                    Rect::new(x + (w - art_w) / 2, y, art_w, h),
                    gallery::Source::Local(path.clone()),
                    &self.picker,
                    t,
                );
            }
            let inset = if active { 2 } else { 0 };
            if active {
                let label = Rect::new(x, caption_y, w, 2);
                highlight(f, label, t);
            }
            let title = library::display_title(track);
            put(
                f,
                x + inset,
                caption_y,
                w - inset,
                title,
                style.fg(if active { t.accent } else { t.fg }),
            );
            put(
                f,
                x + inset,
                caption_y + 1,
                w - inset,
                library::display_artist(track),
                if playing { t.secondary } else { t.sub },
            );
            self.hits.push((card, Click::Row(n)));
        }
        if rows == 0 {
            return;
        }
        let gutter = (r.width / 14).clamp(3, 10);
        let col_w = (r.width - gutter) / 2;
        let lengths = view.home.lengths(&app.db);
        let quick = app.db.searches.is_empty();
        let history = !app.db.recent.is_empty();
        for (col, len) in lengths.into_iter().enumerate() {
            let x = r.x + col as u16 * (col_w + gutter);
            let heading = match (col, quick, history) {
                (0, true, _) => "Quick actions",
                (0, false, _) => "Recent searches",
                (_, _, true) => "In rotation",
                _ => "Top artists",
            };
            if !large
                || !self.lettering(
                    f,
                    Rect::new(x, links_y - 1, col_w.min(30), 2),
                    heading,
                    None,
                    t,
                )
            {
                put(f, x, links_y, col_w, heading, style);
            }
            let start = view
                .home
                .focus
                .filter(|(c, _)| *c == col)
                .map_or(0, |(_, i)| (i + 1).saturating_sub(rows));
            for i in start..len.min(start + rows) {
                let y = links_y + inset + 1 + (i - start) as u16 * stride;
                let row = Rect::new(x, y, col_w, 1);
                let selected = view.home.focus == Some((col, i));
                if selected {
                    tint(f, row, selection(t));
                }
                let (prefix, name, suffix) = if col == 1 {
                    let (artist, count) = &view.home.artists[i];
                    let unit = if history { "play" } else { "track" };
                    (
                        format!("{:02}", i + 1),
                        artist.as_str(),
                        format!("{count} {unit}{}", if *count == 1 { "" } else { "s" }),
                    )
                } else if quick {
                    let (k, label) = [
                        ("/", "Search library"),
                        ("a", "Add music"),
                        ("y", "Find on YouTube"),
                    ][i];
                    (k.to_owned(), label, String::new())
                } else {
                    let search = &app.db.searches[i];
                    if search.youtube {
                        ("▶".to_owned(), search.query.as_str(), "YouTube".to_owned())
                    } else {
                        ("↺".to_owned(), search.query.as_str(), String::new())
                    }
                };
                put(
                    f,
                    x,
                    y,
                    3,
                    &prefix,
                    Style::new()
                        .fg(if col == 0 { t.accent } else { t.secondary })
                        .bold(),
                );
                let end = if col_w >= 30 && !suffix.is_empty() {
                    width(&suffix) + 2
                } else {
                    0
                };
                put(
                    f,
                    x + 4,
                    y,
                    col_w - 4 - end,
                    name,
                    if selected {
                        style
                    } else {
                        Style::new().fg(t.sub)
                    },
                );
                if end > 0 {
                    put(
                        f,
                        x + col_w - width(&suffix),
                        y,
                        width(&suffix),
                        &suffix,
                        t.muted,
                    );
                }
                self.hits.push((row, Click::HomeLink(col, i)));
            }
        }
    }
}
