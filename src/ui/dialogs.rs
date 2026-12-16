use super::*;
use crate::input::Remove;

// Keep the hardware cursor hidden, including inside prompts. Preserve the
// character under the caret when a path completion is drawn inline.
fn caret(f: &mut Frame, x: u16, y: u16, t: Theme) {
    f.buffer_mut()[(x, y)].set_fg(t.bg).set_bg(t.accent);
}

fn popup(f: &mut Frame, w: u16, h: u16, label: &str, hint: &str, t: Theme) -> Rect {
    let bounds = f.area();
    let w = w.min(bounds.width - 2);
    let h = h.min(bounds.height - 2);
    let r = Rect::new((bounds.width - w) / 2, (bounds.height - h) / 2, w, h);
    graphics::anchor_after_popup(f.buffer_mut(), r);
    f.render_widget(Clear, r);
    tint(f, r, t.layer);
    panel(f, r, label, "", t);
    let inner = r.inner(Margin::new(2, 1));
    if !hint.is_empty() {
        center(f, inner, r.bottom() - 2, hint, t.sub);
    }
    inner
}

pub(super) const HELP: &[(&str, &str)] = &[
    (": Ctrl+K", "Find an action or command"),
    ("H", "Home · recent music & search"),
    ("f  F11", "Full screen / back"),
    ("c", "Full screen · lyrics / cover"),
    ("PgUp/Dn", "Move between lyric lines"),
    ("w", "Wave / Sphere / Cube / Bars"),
    (":sphere", "Open Sphere directly"),
    ("W", "Expand visualizer"),
    ("M", "Song / desktop output"),
    ("d", "Get lyrics in f or 9"),
    (":lyrics", "Retry with Artist - Title"),
    ("Y", "Find current song online"),
    ("h/l j/k", "Full screen seek / volume"),
    ("C", "Toggle Discord sharing"),
    (":discord", "Check sharing status"),
    ("1–9  Tab", "Switch view"),
    ("h j k l", "Move / open / back"),
    ("Enter", "Open group / play song"),
    ("Esc", "Clear filter / back"),
    ("/   F", "Filter / global search"),
    ("gg G", "First / last"),
    ("gt gT", "Next / previous view"),
    ("0 $", "Grid row start / end"),
    ("^d ^u", "Half page down / up"),
    ("^f ^b", "Page down / up"),
    (":theme", "Select theme by name"),
    ("Space", "Play / pause"),
    ("p n", "Previous / next"),
    ("Ctrl+← →", "Previous / next"),
    ("Ctrl+L 9", "Lyrics / back"),
    ("Q 8", "Queue"),
    ("Shift+O", "Mix upcoming tracks"),
    ("Ctrl+R o", "Random mix from history"),
    ("← →", "Move across grid"),
    ("[ ]", "Seek 5 seconds"),
    ("+ − m", "Volume / mute"),
    ("s r", "Shuffle / repeat"),
    ("a R", "Add music / rescan"),
    ("a / Tab", "Type and complete a path"),
    ("L", "Toggle liked"),
    ("e E", "Queue last / next"),
    ("J K", "Move in queue / playlist"),
    ("d", "Remove selection"),
    ("c", "Clear queue"),
    ("Ctrl+P P", "Playlist · song / queue"),
    ("N w", "New / rename playlist"),
    ("x", "Export view to M3U"),
    ("S", "Cycle sort order"),
    ("i", "Track details"),
    ("V", "Grid / list"),
    ("T", "Toggle thumbnails"),
    ("v t", "Visualizer / themes"),
    ("y D", "YouTube / downloads"),
    ("Enter", "Stream YouTube song"),
    ("d A", "Download song / playlist"),
    ("P x", "Downloads · pause / cancel"),
    ("Enter", "Open, play or retry transfer"),
    (":clearsearches", "Clear recent searches"),
    ("← →", "Switch online panels"),
    ("q", "Quit and save"),
    ("A", "Play selected group"),
    ("X", "Stop playback"),
    ("z", "Toggle album cover"),
];

impl Ui {
    pub(super) fn dialog(&mut self, f: &mut Frame, app: &App, t: Theme) {
        let Some(dialog) = &app.dialog else { return };
        match dialog {
            Dialog::Themes(index) => {
                let themes = &app.settings.themes;
                let r = popup(
                    f,
                    53,
                    5 + themes.len().min(32) as u16,
                    &format!("Color theme   {} / {}", index + 1, themes.len()),
                    "j k  Preview    Enter  Apply    Esc  Cancel",
                    t,
                );
                let rows = (r.height - 3) as usize;
                let first = index
                    .saturating_sub(rows / 2)
                    .min(themes.len().saturating_sub(rows));
                for (i, (name, colors)) in themes.iter().enumerate().skip(first).take(rows) {
                    let y = r.y + 1 + (i - first) as u16;
                    let row = Rect::new(r.x, y, r.width, 1);
                    self.hits.push((row, Click::Menu(i)));
                    if *index == i {
                        highlight(f, row, t);
                    }
                    put(
                        f,
                        r.x + 2,
                        y,
                        r.width - 21,
                        match name.as_str() {
                            "Kuro" => "Kuro  黒",
                            "Sumi" => "Sumi  墨",
                            "Moss" => "Moss  苔",
                            "Paper" => "Paper  紙",
                            "Mist" => "Mist  霧",
                            _ => name,
                        },
                        if i == *index {
                            Style::new().fg(t.accent).bold()
                        } else {
                            Style::new().fg(t.fg)
                        },
                    );
                    for (x, c) in colors.swatches().into_iter().enumerate() {
                        put(f, r.right() - 18 + x as u16 * 2, y, 2, "██", c);
                    }
                }
            }
            Dialog::Download(entry) => {
                let r = popup(
                    f,
                    68,
                    9,
                    "Download playlist?",
                    "Enter  Download all    Esc  Cancel",
                    t,
                );
                center(f, r, r.y + 1, &entry.title, Style::new().fg(t.fg).bold());
                center(
                    f,
                    r,
                    r.y + 3,
                    if entry.id.starts_with("RD") {
                        "Radio mix · first 100 tracks"
                    } else {
                        "All available songs will be added to Downloads"
                    },
                    t.sub,
                );
                center(
                    f,
                    r,
                    r.y + 4,
                    &tail_clip(
                        &library::clean(&app.settings.folder.to_string_lossy()),
                        r.width,
                    ),
                    t.muted,
                );
            }
            Dialog::Help(scroll) => {
                let r = popup(
                    f,
                    86,
                    21,
                    "Keyboard shortcuts",
                    "↑↓  Scroll     Esc  Close",
                    t,
                );
                let cols = if r.width >= 68 { 2 } else { 1 };
                let rows = (r.height - 2) as usize;
                let w = r.width / cols;
                let page = rows * cols as usize;
                let first = (*scroll).min(HELP.len().saturating_sub(page));
                for (i, (key, label)) in HELP.iter().skip(first).take(page).enumerate() {
                    let x = r.x + (i / rows) as u16 * w;
                    let y = r.y + (i % rows) as u16;
                    put(f, x, y, 9, key, Style::new().fg(t.accent).bold());
                    put(f, x + 10, y, w - 10, label, t.fg);
                }
            }
            Dialog::Input(prompt, s) => {
                if matches!(prompt, Prompt::YouTube) {
                    let bounds = f.area();
                    let layout = Workspace::new(bounds);
                    let w = layout.content.width;
                    let x = layout.content.x;
                    let y = layout.content.y + layout.head;
                    tint(f, Rect::new(x, y, w, 1), t.layer);
                    put(f, x + 1, y, 2, "/", t.accent);
                    let value = tail_clip(s, w - 5);
                    if value.is_empty() {
                        put(f, x + 3, y, w - 4, "Song, artist or YouTube URL", t.muted);
                    } else {
                        put(f, x + 3, y, w - 4, &value, t.fg);
                    }
                    let hint = app
                        .notice
                        .as_ref()
                        .map_or("Enter  Search    Esc  Cancel", |(s, _)| s.as_str());
                    put(f, x, y + 1, w, hint, t.sub);
                    caret(f, x + 3 + width(&value), y, t);
                } else if let Prompt::Command(index) = prompt {
                    let hint = if f.area().width >= 58 {
                        "↑↓  Select    Tab  Complete    Enter  Run    Esc  Back"
                    } else {
                        "↑↓ Pick   Enter Run   Esc Back"
                    };
                    let r = popup(f, 68, 16, "Actions", hint, t);
                    let y = r.y + 1;
                    tint(f, Rect::new(r.x, y, r.width, 1), t.bg);
                    put(f, r.x + 1, y, 1, ":", t.accent);
                    let text = tail_clip(s, r.width - 5);
                    if text.is_empty() {
                        put(
                            f,
                            r.x + 4,
                            y,
                            r.width - 5,
                            "Find an action or type a command",
                            t.muted,
                        );
                    } else {
                        put(f, r.x + 3, y, r.width - 4, &text, t.fg);
                    }
                    caret(f, r.x + 3 + width(&text), y, t);
                    let actions = app.actions(s);
                    let visible = (r.height - 5) as usize;
                    let first = (*index + 1).saturating_sub(visible);
                    if let Some((error, _)) = &app.notice {
                        put(f, r.x + 1, y + 2, r.width - 2, error, t.love);
                    } else if actions.is_empty() {
                        let message = crate::input::explicit_command(s)
                            .unwrap_or("No matches. Try a shorter name.");
                        put(f, r.x + 1, y + 2, r.width - 2, message, t.sub);
                    } else {
                        for (i, action) in actions.iter().enumerate().skip(first).take(visible) {
                            let y = y + 2 + (i - first) as u16;
                            let row = Rect::new(r.x, y, r.width, 1);
                            self.hits.push((row, Click::Menu(i)));
                            let style = if i == *index {
                                highlight(f, row, t);
                                Style::new().fg(t.fg).bold()
                            } else {
                                Style::new().fg(t.sub)
                            };
                            let label_w = if r.width >= 50 {
                                r.width - 27
                            } else {
                                r.width - 11
                            };
                            put(f, r.x + 2, y, label_w, action.label, style);
                            if r.width >= 50 {
                                put(
                                    f,
                                    r.right() - 23,
                                    y,
                                    14,
                                    &format!(":{}", action.name),
                                    t.muted,
                                );
                            }
                            let size = width(action.key);
                            put(f, r.right() - size - 2, y, size, action.key, t.accent);
                        }
                        scroll(
                            f,
                            Rect::new(r.x, y + 2, r.width, visible as u16),
                            first,
                            actions.len(),
                            visible,
                            t,
                        );
                    }
                } else if matches!(prompt, Prompt::Search(_)) {
                    let w = f.area().width;
                    let y = f.area().bottom() - 1;
                    tint(f, Rect::new(0, y, w, 1), t.layer);
                    put(f, 0, y, w, &" ".repeat(w as usize), t.layer);
                    put(f, 1, y, 2, "/", t.accent);
                    let text = tail_clip(s, w - 27);
                    put(f, 3, y, w - 21, &text, t.fg);
                    let hint = if app.view.rows.is_empty() {
                        "No matches   Esc Back"
                    } else if app.view.grouped() {
                        "↑↓ Pick  Enter Open"
                    } else {
                        "↑↓ Pick  Enter Play"
                    };
                    put(f, w - 22, y, 22, hint, t.sub);
                    caret(f, 3 + width(&text), y, t);
                } else if let Prompt::Path(state) = prompt {
                    let hint = if f.area().width >= 67 {
                        "↑↓  Select    Tab  Complete    Enter  Add    Esc  Cancel"
                    } else {
                        "↑↓ Pick   Tab Fill   Enter Add"
                    };
                    let r = popup(f, 80, 16, prompt.label(), hint, t);
                    let y = r.y + 1;
                    tint(f, Rect::new(r.x, y, r.width, 1), t.bg);
                    let text = tail_clip(s, r.width - 5);
                    put(f, r.x + 1, y, 2, "›", t.accent);
                    put(f, r.x + 3, y, r.width - 4, &text, t.fg);
                    let cursor = r.x + 3 + width(&text);
                    if let Some(candidate) = state.get(state.cursor)
                        && let Some(tail) = state.suffix(s, candidate)
                    {
                        put(
                            f,
                            cursor,
                            y,
                            r.right().saturating_sub(cursor + 1),
                            tail,
                            t.muted,
                        );
                    }
                    caret(f, cursor, y, t);
                    let count = state.len();
                    let status = if state.loading {
                        "Reading folder…".into()
                    } else if let Some(error) = &state.error {
                        error.clone()
                    } else if count == 0 {
                        "No matching folders or music".into()
                    } else {
                        format!("{} / {count}", state.cursor + 1)
                    };
                    let limit = (r.height - 6) as usize;
                    let start = state
                        .cursor
                        .saturating_sub(limit / 2)
                        .min(count.saturating_sub(limit));
                    for i in start..(start + limit).min(count) {
                        let entry = state.get(i).unwrap();
                        let row = Rect::new(r.x, r.y + 3 + (i - start) as u16, r.width, 1);
                        self.hits.push((row, Click::Menu(i)));
                        if i == state.cursor {
                            highlight(f, row, t);
                        }
                        let kind = if entry.directory {
                            "folder"
                        } else if library::is_playlist(std::path::Path::new(&entry.name)) {
                            "playlist"
                        } else {
                            "audio"
                        };
                        put(
                            f,
                            row.x + 1,
                            row.y,
                            2,
                            if entry.directory { "›" } else { "♪" },
                            t.accent,
                        );
                        put(
                            f,
                            row.x + 3,
                            row.y,
                            row.width - 14,
                            &entry.name,
                            if i == state.cursor {
                                Style::new().fg(t.fg).bold()
                            } else {
                                Style::new().fg(t.sub)
                            },
                        );
                        put(
                            f,
                            row.right() - 1 - width(kind),
                            row.y,
                            width(kind),
                            kind,
                            t.muted,
                        );
                    }
                    let info = r.bottom() - 3;
                    if let Some((message, _)) = &app.notice {
                        put(f, r.x + 1, info, r.width - 2, message, t.love);
                    } else {
                        put(
                            f,
                            r.x + 1,
                            info,
                            r.width - 2,
                            &status,
                            if state.error.is_some() {
                                t.love
                            } else {
                                t.muted
                            },
                        );
                        if r.width > 58 && count > 0 {
                            put(
                                f,
                                r.right() - 26,
                                info,
                                26,
                                "Ctrl+W  Up   Ctrl+U  Clear",
                                t.muted,
                            );
                        }
                    }
                } else {
                    let hint = if let Some((error, _)) = &app.notice {
                        error.as_str()
                    } else {
                        "Enter  Save    Ctrl+U  Clear    Esc  Cancel"
                    };
                    let r = popup(f, 66, 7, prompt.label(), hint, t);
                    let input = Rect::new(r.x, r.y + 1, r.width, 1);
                    tint(f, input, t.bg);
                    let text = tail_clip(s, r.width - 3);
                    put(f, r.x + 1, input.y, r.width - 2, &text, t.fg);
                    caret(f, r.x + 1 + width(&text), input.y, t);
                }
            }
            Dialog::Confirm(action) => {
                let (label, item, note) = match action {
                    Remove::Track(path) => (
                        "Remove from library?",
                        library::stem(path),
                        "Removes all list entries. The file stays on disk.",
                    ),
                    Remove::Playlist(name) => (
                        "Delete playlist?",
                        name.clone(),
                        "Songs stay in your library.",
                    ),
                    Remove::Queue => (
                        "Clear queue?",
                        format!("{} tracks", app.db.queue.len()),
                        "Playback will stop.",
                    ),
                };
                let r = popup(f, 64, 8, label, "y  Confirm     Esc  Cancel", t);
                center(f, r, r.y + 1, &item, Style::new().fg(t.fg).bold());
                center(f, r, r.y + 2, note, t.sub);
            }
            Dialog::Details(path) => {
                let Some(song) = app.db.track(path) else {
                    return;
                };
                let r = popup(f, 78, 16, "Track details", "Esc  Close", t);
                let fields = [
                    ("Title", song.title.clone()),
                    ("Artist", song.artist.clone()),
                    ("Album", song.album.clone()),
                    ("Album artist", song.album_artist.clone()),
                    ("Genre", song.genre.clone()),
                    (
                        "Year",
                        if song.year > 0 {
                            song.year.to_string()
                        } else {
                            "—".into()
                        },
                    ),
                    (
                        "Track",
                        if song.number > 0 {
                            song.number.to_string()
                        } else {
                            "—".into()
                        },
                    ),
                    ("Duration", duration(song.seconds.round())),
                    (
                        "Format",
                        if crate::online::video_id(path).is_some() {
                            "YouTube stream".into()
                        } else {
                            format!(
                                "{}  ·  {} Hz  ·  {} kbps",
                                library::extension(path).to_uppercase(),
                                song.hz,
                                song.kbps
                            )
                        },
                    ),
                ];
                for (i, (name, value)) in fields.iter().enumerate().take((r.height - 2) as usize) {
                    let y = r.y + i as u16;
                    put(f, r.x, y, 13, name, t.secondary);
                    put(f, r.x + 14, y, r.width - 14, value, t.fg);
                }
                let file = library::clean(&path.to_string_lossy());
                if r.height > 11 {
                    let mut y = r.y + 10;
                    let mut line = String::new();
                    for ch in file.chars() {
                        if width(&line) >= r.width - 1 {
                            put(f, r.x, y, r.width, &line, t.sub);
                            line.clear();
                            y += 1;
                            if y >= r.bottom() - 2 {
                                break;
                            }
                        }
                        line.push(ch);
                    }
                    if y < r.bottom() - 1 {
                        put(f, r.x, y, r.width, &line, t.sub);
                    }
                }
            }
            Dialog::Files(files) => {
                let hint = if f.area().width < 60 {
                    "Enter Open  Space Add  / Path  Esc"
                } else {
                    "Enter  Open   Space  Add   /  Type path   Esc  Close"
                };
                let r = popup(f, 76, 23, "Add music", hint, t);
                put(
                    f,
                    r.x,
                    r.y,
                    r.width,
                    &tail_clip(&library::clean(&files.dir.to_string_lossy()), r.width),
                    t.secondary,
                );
                self.menu(
                    f,
                    r,
                    files.index,
                    files.entries.iter().map(|e| e.0.clone()),
                    t,
                );
            }
            Dialog::Playlists(paths, selected) => {
                let r = popup(
                    f,
                    58,
                    18,
                    "Add to playlist",
                    "Enter  Choose     Esc  Cancel",
                    t,
                );
                put(
                    f,
                    r.x,
                    r.y,
                    r.width,
                    &format!("{} tracks selected", paths.len()),
                    t.secondary,
                );
                let names = std::iter::once("＋ New playlist".to_owned()).chain(
                    app.db
                        .playlists
                        .iter()
                        .map(|(name, tracks)| format!("{name}  ·  {}", tracks.len())),
                );
                self.menu(f, r, *selected, names.collect::<Vec<_>>().into_iter(), t);
            }
        }
    }

    fn menu(
        &mut self,
        f: &mut Frame,
        r: Rect,
        selected: usize,
        names: impl ExactSizeIterator<Item = String>,
        t: Theme,
    ) {
        let limit = (r.height - 4) as usize;
        let start = selected
            .saturating_sub(limit / 2)
            .min(names.len().saturating_sub(limit));
        for (i, text) in names.enumerate().skip(start).take(limit) {
            let y = r.y + 2 + (i - start) as u16;
            let row = Rect::new(r.x, y, r.width, 1);
            self.hits.push((row, Click::Menu(i)));
            let style = if selected == i {
                tint(f, row, t.accent);
                Style::new().fg(t.bg).bold()
            } else {
                Style::new().fg(t.fg)
            };
            put(f, r.x + 1, y, r.width - 2, &text, style);
        }
    }
}
