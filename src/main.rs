mod app;
mod browser;
mod desktop;
mod discord;
mod input;
mod library;
mod lyrics;
mod media;
mod mix;
mod online;
mod player;
mod runtime;
mod settings;
mod ui;
#[cfg(windows)]
mod windows;

use std::{
    env,
    fs::{self, File},
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use crossterm::{
    QueueableCommand, SynchronizedUpdate,
    cursor::{Hide, MoveTo},
    event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, KeyEventKind,
    },
    execute,
    terminal::EndSynchronizedUpdate,
};
use ratatui_image::picker::{Picker, cap_parser::QueryStdioOptions};

use app::{AfterScan, App};
use library::Library;
use ui::Ui;

const HELP: &str = "Lilt  ·  Terminal music player

  lilt                      Open Home
  lilt <words...>           Play songs matching those words
  lilt <paths...>           Add and play a file, directory or M3U
  lilt --add <paths...>     Import without opening the player
  lilt --help               Show this guide
  lilt --doctor             Check playback and optional tools
  lilt --version            Show version

Press H for Home, 1 for Tracks, a to add, / to search, Enter to play, V for the grid and T for thumbnails.
Press : or Ctrl+K to find an action, Tab to change views and Esc to go back.
In Add music, press / to type a path and Tab to complete it.
Use h/j/k/l to move, t to preview themes or :KuroTheme sumi to apply Sumi.
Press f for Now Playing and C to toggle Discord sharing.
Use p/n for previous/next, s for shuffle, r for repeat and Ctrl+P for playlists.
Press 6 for playlists and automatic artist and album mixes. Use o for Random or Shift+O to mix upcoming songs.
In Now Playing, c swaps the cover for lyrics, w switches visualizers, W expands them and M follows desktop audio.
Move the mouse through a visualizer to scatter its dots. Click to cycle modes in Now Playing.
Press d in Now Playing or Lyrics (9 or Ctrl+L) to fetch lyrics.
Press y to search YouTube, Y to find the playing song, D for downloads or ? for help.
On YouTube, Enter streams a song, e queues it, E plays it next and d downloads it.
Playback requires mpv. YouTube features use yt-dlp, FFmpeg and Deno or Node.js.";

enum Command {
    Open,
    Query(String),
    Paths(Vec<PathBuf>, bool),
}

fn parse(mut args: Vec<String>) -> Result<Command> {
    if args.is_empty() {
        return Ok(Command::Open);
    }
    let add = args[0] == "--add";
    if add || args[0] == "--" {
        args.remove(0);
    } else if args[0].starts_with('-') {
        bail!("Unknown option {}. Try lilt --help", args[0]);
    }
    if args.is_empty() {
        bail!("Provide a file or directory");
    }
    let paths = args.iter().map(|s| library::expand(s)).collect::<Vec<_>>();
    if add || paths.iter().any(|p| p.exists()) || args[0].starts_with(['~', '/', '.']) {
        for p in &paths {
            if !p.exists() {
                bail!("Path does not exist: {}", p.display());
            }
        }
        Ok(Command::Paths(paths, add))
    } else {
        Ok(Command::Query(args.join(" ")))
    }
}

struct TermGuard;
impl Drop for TermGuard {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            EndSynchronizedUpdate,
            DisableFocusChange,
            DisableMouseCapture,
            DisableBracketedPaste
        );
        ratatui::restore();
    }
}

fn run(app: &mut App, path: &Path) -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    let _guard = TermGuard;
    crossterm::style::force_color_output(!ui::monochrome());
    let picker = if ui::monochrome() || env::var("LILT_ART").as_deref() == Ok("blocks") {
        Picker::halfblocks()
    } else {
        Picker::from_query_stdio_with_options(QueryStdioOptions {
            timeout_ms: 250,
            kitty_compression: true,
            ..Default::default()
        })
        .unwrap_or_else(|_| Picker::halfblocks())
    };
    execute!(
        io::stdout(),
        Hide,
        MoveTo(0, 0),
        EnableFocusChange,
        EnableBracketedPaste
    )?;
    if env::var("LILT_MOUSE").as_deref() != Ok("off") {
        execute!(io::stdout(), EnableMouseCapture)?;
    }
    let mut ui = Ui::new(picker);
    let mut desktop = desktop::Desktop::connect();
    let mut rpc = discord::Discord::new();
    let mut saved = Instant::now();
    while !app.quit {
        let frame_start = Instant::now();
        app.poll()?;
        if let Some(desktop) = &mut desktop {
            desktop.update(app);
        }
        rpc.update(app);
        ui.update(app);
        // Terminal cursor shaders can observe the last cell repainted by the
        // backend. Publish the frame and a fixed, hidden cursor atomically.
        io::stdout().sync_update(|out| -> io::Result<()> {
            terminal.try_draw(|f| {
                ui.draw(f, app);
                ui.release_images(out, false)
            })?;
            out.queue(MoveTo(0, 0))?;
            Ok(())
        })??;
        if (app.dirty && saved.elapsed() >= Duration::from_secs(1))
            || (app.player.active
                && !app.player.paused
                && saved.elapsed() >= Duration::from_secs(15))
        {
            app.db.prune_streams();
            if let Err(e) = app.db.save(path) {
                app.message(format!("Cannot save library  ·  {e}"));
            }
            app.dirty = false;
            saved = Instant::now();
        }
        let wait = if ui.interacting()
            || app.fullscreen
                && app.db.spectrum
                && (app.monitor.is_some() || (app.player.active && !app.player.paused))
        {
            17
        } else if app.player.active && !app.player.paused {
            40
        } else if app.scanning() || ui.loading(app) || app.resolver.is_some() || app.mix.is_some() {
            30
        } else {
            100
        };
        // Mouse reporting can deliver hundreds of moves per second. Keep
        // the latest target per frame, but process clicks and keys immediately.
        let mut budget = Duration::from_millis(wait);
        while event::poll(budget.saturating_sub(frame_start.elapsed()))? {
            let event = event::read()?;
            let moved = matches!(event, Event::Mouse(m) if m.kind == event::MouseEventKind::Moved);
            let result = match event {
                Event::FocusLost | Event::FocusGained => {
                    ui.reset_pointer();
                    execute!(io::stdout(), Hide, MoveTo(0, 0))?;
                    Ok(())
                }
                Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k),
                Event::Mouse(m) => ui.mouse(app, m),
                Event::Paste(text) => {
                    app.paste(&text);
                    Ok(())
                }
                _ => Ok(()),
            };
            if let Err(e) = result {
                app.message(e.to_string());
            }
            if ui.interacting() {
                budget = Duration::from_millis(17);
            }
            if !moved || frame_start.elapsed() >= budget {
                break;
            }
        }
    }
    ui.release_images(&mut io::stdout(), true)?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => {
            println!("{HELP}");
            return Ok(());
        }
        Some("--doctor") => return runtime::doctor(),
        Some("--version" | "-V") => {
            println!("lilt {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let command = parse(args)?;
    let path = library::db_path()?;
    fs::create_dir_all(path.parent().unwrap())?;
    let lock = File::create(path.with_extension("lock"))?;
    lock.try_lock()
        .context("Lilt is already running. Use a in the open player to add music")?;
    let mut db = Library::load(&path)?;
    if let Command::Paths(paths, true) = command {
        let scan = db.scan(paths, true).recv()?;
        let skipped = scan.skipped;
        let before = db.tracks.len();
        let tracks = db.merge(scan, true);
        if tracks.is_empty() {
            bail!("No readable audio files found");
        }
        db.save(&path)?;
        println!(
            "{} found, {} new, {} skipped. {} tracks in library.",
            tracks.len(),
            db.tracks.len() - before,
            skipped,
            db.tracks.len()
        );
        return Ok(());
    }
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        bail!("Run lilt in an interactive terminal or use --add <path>");
    }
    let mut app = App::new(db)?;
    match settings::Settings::load() {
        Ok(settings) => app.settings = settings,
        Err(err) => {
            // A broken config must not silently redirect queued jobs to ~/Music.
            app.settings.parallel = 0;
            app.message(format!(
                "Fix config.toml to resume downloads · {}",
                library::clean(&err.to_string())
            ));
        }
    }
    app.purge_cancelled();
    app.db.theme = app
        .settings
        .restore_theme(app.db.theme, app.db.theme_name.as_deref());
    if app.db.theme_name.is_none() && app.settings.parallel != 0 {
        app.db.theme_name = Some(app.settings.themes[app.db.theme].0.clone());
    }
    match command {
        Command::Open => {
            app.view.switch(browser::Tab::Home, &app.db);
            app.refresh(AfterScan::Refresh)?;
        }
        Command::Query(query) => app.refresh(AfterScan::Search(query))?,
        Command::Paths(paths, _) => app.scan(paths, AfterScan::Play)?,
    }
    let result = run(&mut app, &path);
    app.db.prune_streams();
    app.db.save(&path)?;
    result
}

#[cfg(test)]
mod tests;
