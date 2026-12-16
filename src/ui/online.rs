use super::gallery::Source;
use super::*;
use crate::online::{Entry, Job, Results};

fn source(app: &App, item: &Entry, job: Option<&Job>) -> Option<Source> {
    let local = job.and_then(|job| match &job.state {
        State::Installed(path) => Some(path),
        State::Playlist(name, _) => app.db.playlists.get(name)?.first(),
        _ => None,
    });
    local
        .cloned()
        .map(Source::Local)
        .or_else(|| item.thumbnail_id().map(|id| Source::YouTube(id.into())))
}

fn spacing(height: u16, thumbs: bool) -> (u16, u16) {
    let content = if thumbs && height >= 16 { 3 } else { 2 };
    let stride = content + u16::from(height >= 16);
    (content, stride)
}

impl Ui {
    pub(super) fn youtube(&mut self, f: &mut Frame, app: &mut App, r: Rect, t: Theme) {
        let search = &app.search;
        if search.query.is_empty() || matches!(app.dialog, Some(Dialog::Input(Prompt::YouTube, _)))
        {
            if r.height > 4 {
                center(
                    f,
                    r,
                    r.y + r.height / 2,
                    "Search songs and playlists",
                    Style::new().fg(t.fg).bold(),
                );
                center(
                    f,
                    r,
                    r.y + r.height / 2 + 1,
                    "/  Search by name or paste a YouTube link",
                    t.muted,
                );
            }
            return;
        }
        if let Some((entry, items)) = &search.opened {
            let name = format!("{}  ·  {} tracks", entry.title, items.entries.len());
            self.results(f, app, r, items, &name, None);
        } else if r.width >= 78 {
            let split = r.width * 55 / 100;
            self.results(
                f,
                app,
                Rect::new(r.x, r.y, split - 2, r.height),
                &search.songs,
                "Songs",
                Some(false),
            );
            self.results(
                f,
                app,
                Rect::new(r.x + split + 2, r.y, r.width - split - 2, r.height),
                &search.lists,
                "Playlists",
                Some(true),
            );
            for y in r.y..r.bottom() {
                put(f, r.x + split, y, 1, "│", t.line);
            }
        } else {
            let (panel, label) = if search.in_lists {
                (&search.lists, "Playlists    ← Songs")
            } else {
                (&search.songs, "Songs    → Playlists")
            };
            self.results(f, app, r, panel, label, Some(search.in_lists));
        }
        app.page_size = ((r.height - 2) / spacing(r.height, app.thumbnails()).1).max(1) as usize;
    }

    fn results(
        &mut self,
        f: &mut Frame,
        app: &App,
        r: Rect,
        panel: &Results,
        label: &str,
        lists: Option<bool>,
    ) {
        let t = theme(app);
        let focus = lists.is_none_or(|l| app.search.in_lists == l);
        let title = if panel.loading() {
            format!("{label}  …")
        } else if lists.is_some() {
            format!("{label}   {}", panel.entries.len())
        } else {
            label.to_owned()
        };
        put(
            f,
            r.x,
            r.y,
            r.width,
            &title,
            Style::new().fg(if focus { t.accent } else { t.sub }).bold(),
        );
        if let Some(list) = lists {
            self.hits.push((
                Rect::new(r.x, r.y, r.width, 1),
                Click::Key(if list { KeyCode::Right } else { KeyCode::Left }),
            ));
        }
        if panel.entries.is_empty() {
            let message = panel.error.as_deref().unwrap_or(if panel.loading() {
                "Searching…"
            } else {
                "No results"
            });
            f.render_widget(
                ratatui::widgets::Paragraph::new(message)
                    .fg(if panel.error.is_some() {
                        t.love
                    } else {
                        t.muted
                    })
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                Rect::new(r.x, r.y + 2, r.width, r.height.saturating_sub(2)),
            );
            return;
        }
        let (height, stride) = spacing(r.height, app.thumbnails());
        let rows = ((r.height - 2) / stride).max(1) as usize;
        let start = page(panel.cursor, panel.entries.len(), rows);
        for (i, item) in panel.entries.iter().enumerate().skip(start).take(rows) {
            let y = r.y + 2 + (i - start) as u16 * stride;
            let area = Rect::new(r.x, y, r.width, height);
            let selected = focus && panel.cursor == i;
            if selected {
                highlight(f, area, t);
            }
            let job = app
                .db
                .jobs
                .iter()
                .find(|j| j.entry.id == item.id && j.entry.playlist == item.playlist);
            let offset = self.thumbnail(f, app, area, source(app, item, job), t);
            let status = if !item.playlist && app.resolver.as_ref().is_some_and(|s| s.id == item.id)
            {
                "Opening…"
            } else if !item.playlist
                && app
                    .db
                    .current_path()
                    .and_then(|p| crate::online::video_id(p))
                    == Some(&item.id)
            {
                if app.player.active && !app.player.paused {
                    "▶ Playing"
                } else {
                    "Ⅱ Paused"
                }
            } else {
                job.map(|j| match j.state {
                    State::Playlist(_, n) if j.installed_count(&app.db.jobs) < n => "In Downloads",
                    State::Installed(_) | State::Playlist(..) => "✓ Saved",
                    State::Queued => "Queued",
                    State::Paused => "Paused",
                    State::Failed(_) => "Failed",
                    State::Cancelled => "",
                })
                .unwrap_or("")
            };
            let meta = if !status.is_empty() {
                status.into()
            } else if item.duration > 0 {
                duration(item.duration as f64)
            } else {
                String::new()
            };
            put(
                f,
                r.x + offset,
                y,
                r.width - offset - 1,
                &item.title,
                Style::new()
                    .fg(if selected { t.accent } else { t.fg })
                    .bold(),
            );
            put(
                f,
                r.x + offset,
                y + 1,
                r.width.saturating_sub(offset + 3 + width(&meta)),
                &item.artist,
                t.muted,
            );
            put(
                f,
                r.right() - 1 - width(&meta),
                y + 1,
                width(&meta),
                &meta,
                if status.is_empty() {
                    t.sub
                } else {
                    t.secondary
                },
            );
            self.hits.push((area, Click::Online(lists, i)));
        }
        scroll(
            f,
            Rect::new(r.x, r.y + 2, r.width, r.height - 2),
            start,
            panel.entries.len(),
            rows,
            t,
        );
    }

    pub(super) fn downloads(&mut self, f: &mut Frame, app: &mut App, r: Rect, t: Theme) {
        let installed = app.transfers.installed;
        let x = r.x;
        for (dx, label, active, key) in [
            (0, "Activity", !installed, KeyCode::Left),
            (15, "Installed", installed, KeyCode::Right),
        ] {
            put(
                f,
                x + dx,
                r.y,
                10,
                label,
                if active {
                    Style::new().fg(t.accent).bold().underlined()
                } else {
                    Style::new().fg(t.sub)
                },
            );
            self.hits
                .push((Rect::new(x + dx, r.y, 13, 1), Click::Key(key)));
        }
        if app.settings.parallel == 0 {
            put(
                f,
                x + 27,
                r.y,
                r.width - 27,
                "Paused · Fix config.toml and restart",
                t.love,
            );
        } else if r.width > 48 {
            let dir = library::clean(&app.settings.folder.to_string_lossy());
            let path = tail_clip(&dir, r.width - 34);
            put(
                f,
                r.right() - width(&path),
                r.y,
                width(&path),
                &path,
                t.muted,
            );
        }
        let body = Rect::new(x, r.y + 2, r.width, r.height - 2);
        if installed {
            self.table(f, app, body, t);
            return;
        }
        if app.db.jobs.is_empty() {
            let y = body.y + body.height / 2;
            center(f, body, y, "No downloads yet", t.fg);
            center(f, body, y + 1, "y  Search YouTube", t.accent);
            self.hits.push((body, Click::Key(Char('y'))));
            return;
        }
        let current = app.transfers.cursor.min(app.db.jobs.len() - 1);
        let selected = &app.db.jobs[current];
        let status_w = (body.width / 3).clamp(13, 36);
        let (height, stride) = if app.thumbnails() {
            spacing(body.height, true)
        } else {
            (2, 2)
        };
        let rows = (body.height.saturating_sub(2) / stride).max(1) as usize;
        app.page_size = rows;
        let start = page(current, app.db.jobs.len(), rows);
        for (i, job) in app.db.jobs.iter().enumerate().skip(start).take(rows) {
            let y = body.y + (i - start) as u16 * stride;
            let row = Rect::new(x, y, r.width, height);
            if i == current {
                highlight(f, row, t);
            }
            let offset = self.thumbnail(f, app, row, source(app, &job.entry, Some(job)), t);
            let state = match job.state {
                State::Installed(_) => t.secondary,
                State::Failed(_) => t.love,
                State::Queued => t.accent,
                _ => t.sub,
            };
            put(
                f,
                x + offset,
                y,
                r.width - status_w - offset - 2,
                &job.entry.title,
                Style::new().fg(t.fg).bold(),
            );
            put(
                f,
                x + offset,
                y + 1,
                r.width - status_w - offset - 2,
                if job.entry.playlist {
                    "Playlist"
                } else {
                    &job.entry.artist
                },
                t.muted,
            );
            let label = match job.state {
                State::Playlist(_, n) => {
                    format!("{} / {n} installed", job.installed_count(&app.db.jobs))
                }
                _ => job.label(),
            };
            let label = clip(&label, status_w);
            put(
                f,
                r.right() - width(&label) - 1,
                y,
                width(&label),
                &label,
                state,
            );
            if let Some(percent) = job
                .progress
                .split('%')
                .next()
                .and_then(|s| s.trim().parse::<f64>().ok())
            {
                let n = (percent * status_w as f64 / 100.).clamp(0., status_w as f64) as usize;
                put(
                    f,
                    r.right() - status_w - 1,
                    y + 1,
                    status_w,
                    &"─".repeat(status_w as usize),
                    t.line,
                );
                put(
                    f,
                    r.right() - status_w - 1,
                    y + 1,
                    status_w,
                    &"━".repeat(n),
                    t.accent,
                );
            }
            self.hits.push((row, Click::Job(i)));
        }
        scroll(f, body, start, app.db.jobs.len(), rows, t);
        if body.height >= 4 {
            let text = match &selected.state {
                State::Failed(e) => e.clone(),
                State::Installed(path) => library::clean(&path.to_string_lossy()),
                _ => selected.entry.title.clone(),
            };
            f.render_widget(
                ratatui::widgets::Paragraph::new(text)
                    .fg(if matches!(selected.state, State::Failed(_)) {
                        t.love
                    } else {
                        t.sub
                    })
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                Rect::new(x, body.bottom() - 2, r.width, 2),
            );
        }
    }
}

fn page(index: usize, count: usize, rows: usize) -> usize {
    (index / rows * rows).min(count.saturating_sub(rows))
}
