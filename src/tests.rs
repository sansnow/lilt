use crossterm::event::{
    KeyCode::{self, Char, Down, Enter, Esc},
    KeyEvent, KeyModifiers,
};
use ratatui::{Terminal, backend::TestBackend};
use ratatui_image::picker::Picker;
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::{TempDir, tempdir};

use super::{
    app::App,
    browser::{Browser, TABS, Tab},
    input::{Dialog, Prompt},
    library::{Library, Repeat, Visualizer, export_m3u},
    media::Lyrics,
    player::{Event, Player},
    ui::Ui,
};

// Real, short PCM files exercise tags and the actual decoder. Test players always use --ao=null.
fn wav(path: &Path, ms: u32) {
    let n = 16 * ms;
    let mut data = b"RIFF".to_vec();
    data.extend((n + 36).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16u32.to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(8000u32.to_le_bytes());
    data.extend(16000u32.to_le_bytes());
    data.extend(2u16.to_le_bytes());
    data.extend(16u16.to_le_bytes());
    data.extend(b"data");
    data.extend(n.to_le_bytes());
    for i in 0..n / 2 {
        let sample = ((i as f32 * 440. * std::f32::consts::TAU / 8000.).sin() * 12000.) as i16;
        data.extend(sample.to_le_bytes());
    }
    fs::write(path, data).unwrap();
}

fn library() -> (TempDir, Library) {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("An Album");
    fs::create_dir(&dir).unwrap();
    for name in ["Blue - Skylight.wav", "Blue - Dawn.wav", "Red - Sunset.WAV"] {
        wav(&dir.join(name), 2500);
    }
    fs::write(dir.join("cover.jpg"), []).unwrap();
    let mut db = Library::default();
    import(&mut db, temp.path(), true);
    (temp, db)
}

fn import(db: &mut Library, path: &Path, explicit: bool) -> Vec<PathBuf> {
    let scan = db
        .scan(vec![path.to_owned()], explicit)
        .recv_timeout(Duration::from_secs(4))
        .unwrap();
    db.merge(scan, explicit)
}

fn key(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::from(code)).unwrap();
}
fn type_keys(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, Char(c));
    }
}

#[test]
fn path_suggestions_follow_typing_paste_and_folder_completion() {
    fn wait_for_paths(app: &mut App) -> (&str, Vec<&str>) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while matches!(&app.dialog, Some(Dialog::Input(Prompt::Path(state), _)) if state.loading) {
            assert!(Instant::now() < deadline, "directory scan stalled");
            app.poll().unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        let Some(Dialog::Input(Prompt::Path(state), text)) = &app.dialog else {
            panic!("expected a path prompt")
        };
        assert_eq!(state.error, None);
        (
            text,
            (0..state.len())
                .map(|i| state.get(i).unwrap().name.as_str())
                .collect(),
        )
    }
    let (temp, db) = library();
    let folder = temp.path().join("An Album");
    for name in [".hidden.wav", "Playlist.m3u8"] {
        fs::write(folder.join(name), []).unwrap();
    }
    let mut app = App::new(db).unwrap();
    app.picker_dir = temp.path().to_owned();
    type_keys(&mut app, "a/");
    app.paste(&format!("{}/an", temp.path().display()));
    // Tab may arrive before the parent directory has finished loading.
    key(&mut app, KeyCode::Tab);
    let (text, entries) = wait_for_paths(&mut app);
    assert_eq!(text, format!("{}/", folder.display()));
    assert_eq!(
        entries,
        [
            "Blue - Dawn.wav",
            "Blue - Skylight.wav",
            "Playlist.m3u8",
            "Red - Sunset.WAV"
        ]
    );
    type_keys(&mut app, ".");
    assert_eq!(wait_for_paths(&mut app).1, [".hidden.wav"]);
    key(&mut app, KeyCode::Backspace);
    type_keys(&mut app, "Blue - ");
    assert_eq!(wait_for_paths(&mut app).1.len(), 2);
    app.key(KeyEvent::new(Char('n'), KeyModifiers::CONTROL))
        .unwrap();
    key(&mut app, KeyCode::Right);
    assert!(wait_for_paths(&mut app).0.ends_with("/Blue - Skylight.wav"));
    app.key(KeyEvent::new(Char('w'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(wait_for_paths(&mut app).0, format!("{}/", folder.display()));
    key(&mut app, Enter);
    assert!(app.dialog.is_none() && app.scanning());
}

#[test]
fn scan_cache_removal_and_explicit_reimport() {
    let (temp, mut db) = library();
    assert_eq!(db.tracks.len(), 3);
    let p = db.tracks.keys().next().unwrap().clone();
    assert_eq!(db.tracks[&p].artist, "Blue");
    assert_eq!(db.tracks[&p].seconds, 2.5);
    db.forget(&p);
    assert!(p.is_file());
    import(&mut db, temp.path(), false);
    assert_eq!(db.tracks.len(), 2);
    import(&mut db, &p, true);
    assert_eq!(db.tracks.len(), 3);
    wav(&p, 800);
    import(&mut db, temp.path(), false);
    assert_eq!(db.tracks[&p].seconds, 0.8);
}

#[test]
fn library_state_round_trip_and_bad_data_preserved() {
    let (dir, mut db) = library();
    db.queue = db.tracks.keys().cloned().collect();
    db.current = Some(1);
    db.position = 1.25;
    db.volume = 47;
    db.liked.insert(db.queue[2].clone());
    db.playlists.insert("Road".into(), db.queue.clone());
    let path = dir.path().join("state.json");
    db.save(&path).unwrap();
    let saved = Library::load(&path).unwrap();
    assert_eq!(saved.current_path(), Some(&db.queue[1]));
    assert_eq!(saved.position, 1.25);
    assert_eq!(saved.volume, 47);
    assert_eq!(saved.liked, db.liked);
    assert_eq!(saved.playlists, db.playlists);
    fs::write(&path, "invalid").unwrap();
    assert!(Library::load(&path).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "invalid");
}

#[test]
fn m3u_relative_paths_repeats_and_no_overwrite() {
    let (temp, mut db) = library();
    let m3u = temp.path().join("Set.m3u");
    fs::write(&m3u,"\u{feff}#EXTM3U\nAn Album/Red - Sunset.WAV\nAn Album/Blue - Dawn.wav\nAn Album/Red - Sunset.WAV\nhttps://invalid.example\n").unwrap();
    let queue = import(&mut db, &m3u, true);
    assert_eq!(queue, db.playlists["Set"]);
    let tracks = &db.playlists["Set"];
    assert_eq!(tracks.len(), 3);
    assert_eq!(tracks[0], tracks[2]);
    assert_eq!(db.tracks[&tracks[0]].title, "Sunset");
    let dest = temp.path().join("Copy.m3u8");
    export_m3u(&dest, tracks).unwrap();
    assert!(export_m3u(&dest, tracks).is_err());
    import(&mut db, &dest, true);
    assert_eq!(db.playlists["Copy"], db.playlists["Set"]);
}

#[test]
fn browsing_search_and_group_navigation() {
    let (_temp, db) = library();
    let mut view = Browser::default();
    view.switch(Tab::Artists, &db);
    assert_eq!(view.rows.len(), 2);
    view.open("Blue".into(), &db);
    assert_eq!(view.rows.len(), 2);
    view.filter("SKY blue".into(), &db);
    assert_eq!(view.rows.len(), 1);
    assert_eq!(db.tracks[view.track().unwrap()].title, "Skylight");
    view.back(&db);
    assert!(!view.grouped());
    view.back(&db);
    assert!(view.grouped());
    view.switch(Tab::Folders, &db);
    assert_eq!(view.rows[0].paths.len(), 3);
}

#[test]
fn lyrics_are_sorted_synced_and_apply_offset() {
    let lyrics = Lyrics::parse("[ar:Test]\n[offset:100]\n[00:04.20][00:02.5]Chorus\n[00:01]Start");
    assert_eq!(lyrics.lines.len(), 3);
    assert_eq!(lyrics.active(0.0), None);
    assert_eq!(lyrics.active(0.95), Some(0));
    assert_eq!(lyrics.active(2.41), Some(1));
    assert_eq!(lyrics.active(4.2), Some(2));
    assert!(!Lyrics::parse("Hello\n[Verse 1]").synced);
}

#[test]
fn filter_play_edit_queue_and_playlist() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    type_keys(&mut app, "/blue");
    key(&mut app, Down);
    key(&mut app, Enter);
    assert_eq!(app.db.queue.len(), 2);
    assert_eq!(app.db.current, Some(1));
    let song = app.db.current_path().cloned().unwrap();
    type_keys(&mut app, "8K");
    assert_eq!(app.db.current, Some(0));
    assert_eq!(app.db.current_path(), Some(&song));
    type_keys(&mut app, "LP");
    key(&mut app, Enter);
    type_keys(&mut app, "Afternoon");
    key(&mut app, Enter);
    assert!(app.db.liked.contains(&song));
    assert_eq!(app.db.playlists["Afternoon"], app.db.queue);
    type_keys(&mut app, "6");
    key(&mut app, Enter);
    type_keys(&mut app, "Jd");
    assert_eq!(app.db.playlists["Afternoon"].len(), 1);
    assert_eq!(app.db.queue.len(), 2);
    type_keys(&mut app, "8/dawn");
    key(&mut app, Enter);
    assert_eq!(app.db.current, Some(1));
    type_keys(&mut app, "d");
    assert_eq!(app.db.queue, vec![song]);
    key(&mut app, Esc);
    type_keys(&mut app, "cy");
    assert!(app.db.queue.is_empty());
    assert!(!app.player.active);
}

#[test]
fn shuffle_visits_every_track_then_stops_and_repeat_one_restarts() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    key(&mut app, Enter);
    app.shuffle();
    let mut visited = std::collections::HashSet::new();
    for _ in 0..3 {
        assert!(visited.insert(app.db.current.unwrap()));
        app.next(true).unwrap();
    }
    assert_eq!(app.db.current, None);
    app.play_pause().unwrap();
    app.db.repeat = Repeat::One;
    let before = app.db.current;
    app.next(true).unwrap();
    assert_eq!(app.db.current, before);
}

#[test]
fn mpv_advances_pauses_seeks_and_reports_end() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("tone.wav");
    wav(&path, 2100);
    let mut player = Player::new(20).unwrap();
    player.play(&path, 0.4, false).unwrap();
    let mut position = 0.;
    let mut ended = false;
    let mut paused = false;
    let mut sought = false;
    let mut resumed = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline && !ended {
        while let Some(event) = player.poll() {
            match event {
                Event::Position(pos) => {
                    position = pos;
                    if pos > 0.5 && !paused {
                        player.set_pause(true).unwrap();
                        paused = true;
                    } else if pos > 1.3 && sought {
                        player.set_pause(false).unwrap();
                        resumed = true;
                    }
                }
                Event::End => ended = true,
                Event::Failed(e) => panic!("{e}"),
                Event::Disconnected => panic!("mpv quit"),
                Event::Duration(_) => {}
            }
        }
        if paused && !sought {
            thread::sleep(Duration::from_millis(120));
            player.seek(1.55).unwrap();
            sought = true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        ended && resumed && position > 1.3,
        "ended={ended}, resumed={resumed}, position={position}"
    );
}

#[test]
fn terminal_sizes_and_dialogs_render() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    let mut ui = Ui::new(Picker::halfblocks());
    app.picker_dir = _temp.path().to_path_buf();
    app.search.query = "Test".into();
    app.search.songs.entries.push(result(false));
    app.search.lists.entries.push(result(true));
    crate::online::enqueue_playlist(&mut app.db, result(true), vec![result(false)]);
    // Use local art for the rendering matrix. Never contact a service in a test.
    app.db.jobs[1].state =
        crate::online::State::Installed(app.db.tracks.keys().next().unwrap().clone());
    app.db
        .playlists
        .get_mut("Test song · 日本語")
        .unwrap()
        .push(app.db.tracks.keys().next().unwrap().clone());
    app.db.jobs[1].progress = "88.5%  1.0MiB/s  00:03".into();
    for (w, h) in [
        (20, 8),
        (41, 12),
        (42, 11),
        (42, 12),
        (60, 18),
        (48, 17),
        (68, 20),
        (74, 19),
        (80, 24),
        (80, 35),
        (96, 26),
        (100, 28),
        (127, 39),
        (132, 38),
        (140, 40),
        (198, 54),
    ] {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        for (grid, thumbnails, installed) in [
            (false, false, false),
            (true, false, true),
            (false, true, true),
            (false, true, false),
        ] {
            app.db.thumbnails = thumbnails;
            app.db.grid = grid;
            app.transfers.installed = installed;
            for tab in TABS {
                app.view.switch(tab, &app.db);
                term.draw(|f| ui.draw(f, &mut app)).unwrap();
            }
        }
        app.search.query.clear();
        key(&mut app, Char('y'));
        term.draw(|f| ui.draw(f, &mut app)).unwrap();
        key(&mut app, Esc);
        app.search.query = "Test".into();
        app.view.switch(Tab::Library, &app.db);
        key(&mut app, Char('f'));
        app.media.lyrics = Lyrics::parse(
            "[00:00]First line\n[00:03]A much longer line that wraps several times on small screens",
        );
        for c in ['c', 'w', 'W', 'w', 'w', 'w', 'W', 'v', 'v', 'c', 'C'] {
            key(&mut app, Char(c));
            term.draw(|f| ui.draw(f, &mut app)).unwrap();
        }
        key(&mut app, Esc);
        key(&mut app, Esc);
        assert!(!app.fullscreen);
        type_keys(&mut app, "a/");
        term.draw(|f| ui.draw(f, &mut app)).unwrap();
        key(&mut app, Esc);
        for c in ['a', '/', '?', 'i', 'p', 'N', 'd', 't', ':'] {
            key(&mut app, Char(c));
            term.draw(|f| ui.draw(f, &mut app)).unwrap();
            key(&mut app, Esc);
        }
    }
}

#[test]
fn compact_controls_use_icons_in_each_repeat_mode() {
    use ratatui::style::Modifier;
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    let mut ui = Ui::new(Picker::halfblocks());
    let mut term = Terminal::new(TestBackend::new(120, 32)).unwrap();
    for fullscreen in [false, true] {
        app.fullscreen = fullscreen;
        for repeat in [Repeat::Off, Repeat::All, Repeat::One] {
            assert_eq!(app.db.repeat, repeat);
            term.draw(|f| ui.draw(f, &mut app)).unwrap();
            let row = if fullscreen { 28 } else { 27 };
            let line: String = (0..120)
                .map(|x| {
                    let cell = &term.backend().buffer()[(x, row)];
                    assert!(!cell.modifier.contains(Modifier::UNDERLINED));
                    cell.symbol()
                })
                .collect();
            assert!(line.contains("▌◀") && line.contains("▶▐"));
            assert!(!line.contains("Space") && !line.contains("Back") && !line.contains("Next"));
            key(&mut app, Char(if fullscreen { 'R' } else { 'r' }));
        }
    }
}

#[test]
fn discord_is_opt_in_and_never_prompts_for_an_id() {
    let (dir, db) = library();
    let mut app = App::new(db).unwrap();
    app.settings.discord_client_id = None;
    type_keys(&mut app, "C");
    assert!(app.dialog.is_none() && !app.db.discord_enabled);
    assert!(app.discord_command("setup").is_err());
    assert!(app.discord_command("123456789012345678").is_err());
    app.settings.discord_client_id = Some("123456789012345678".into());
    type_keys(&mut app, "C");
    assert!(app.dialog.is_none() && app.db.discord_enabled);
    let path = dir.path().join("state.json");
    app.db.save(&path).unwrap();
    assert!(
        !fs::read_to_string(&path)
            .unwrap()
            .contains("123456789012345678")
    );
    let mut restored = App::new(Library::load(&path).unwrap()).unwrap();
    assert!(restored.db.discord_enabled);
    type_keys(&mut restored, "fC");
    assert!(restored.dialog.is_none() && !restored.db.discord_enabled);
    // Old default-off builds used to persist discord_disabled=false even
    // before the user had chosen to share anything.
    let old: Library = serde_json::from_str(r#"{"discord_disabled":false}"#).unwrap();
    assert!(!old.discord_enabled);
}

#[test]
fn fullscreen_controls_target_playback_and_keep_browser_position() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    key(&mut app, Enter);
    let playing = app.db.current_path().unwrap().clone();
    app.view.filter("Red".into(), &app.db);
    assert_ne!(app.view.track(), Some(&playing));
    let selected = app.view.track().cloned();
    type_keys(&mut app, "fLw");
    assert!(app.fullscreen && app.db.spectrum && app.db.visualizer == Visualizer::Sphere);
    assert!(app.db.liked.contains(&playing));
    let volume = app.db.volume;
    type_keys(&mut app, "j");
    assert_eq!(app.db.volume, volume - 5);
    type_keys(&mut app, "kw");
    assert_eq!(app.db.volume, volume);
    assert_eq!(app.db.visualizer, Visualizer::Cube);
    type_keys(&mut app, "w");
    assert_eq!(app.db.visualizer, Visualizer::Spectrum);
    type_keys(&mut app, "w");
    assert_eq!(app.db.visualizer, Visualizer::Wave);
    key(&mut app, Esc);
    assert!(!app.fullscreen);
    assert_eq!(app.view.query, "Red");
    assert_eq!(app.view.track(), selected.as_ref());
    type_keys(&mut app, "Dfr");
    assert!(app.fullscreen);
    assert_eq!(app.db.repeat, Repeat::All);
    key(&mut app, KeyCode::F(11));
    assert!(!app.fullscreen);
    assert_eq!(app.view.tab, Tab::Downloads);
}

#[test]
fn missing_file_advances_to_playable_song() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    fs::remove_file(app.view.track().unwrap()).unwrap();
    key(&mut app, Enter);
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        app.poll().unwrap();
        if app.db.current == Some(1) && app.db.position > 0.05 {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("playback did not recover from the missing track");
}

#[test]
fn audio_analysis_and_matching_lyrics_follow_selection() {
    let (dir, db) = library();
    let path = db.tracks.keys().next().unwrap().clone();
    fs::write(path.with_extension("lrc"), "[00:00]Start\n[00:01]Chorus").unwrap();
    let mut media = super::media::Media::default();
    assert!(media.follow(Some(&path), true, 0.));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut art = false;
    while Instant::now() < deadline && !media.complete {
        art |= media.poll().is_some();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(art && media.lyrics.synced);
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok()
    {
        let frame = media.frame(1.).unwrap();
        assert!(frame.level > 0.1);
        assert!(frame.bands.iter().any(|v| *v > 0.5));
        assert!(frame.bands.iter().any(|v| *v < 0.1));
    }
    assert!(media.follow(Some(&dir.path().join("another.wav")), false, 0.));
    assert!(media.frames.is_empty());
    assert!(media.lyrics.lines.is_empty());
}

#[test]
fn app_resume_uses_saved_position_and_stays_silent_until_play() {
    let (_temp, mut db) = library();
    db.queue = db.tracks.keys().cloned().collect();
    db.current = Some(2);
    db.position = 1.1;
    let mut app = App::new(db).unwrap();
    assert!(!app.player.active);
    key(&mut app, Char(' '));
    assert_eq!(app.db.current, Some(2));
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        app.poll().unwrap();
        if app.db.position > 1.15 {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("saved track did not resume");
}

#[test]
fn config_accepts_custom_palettes_and_validates_download_options() {
    use crate::settings::Settings;
    let settings = Settings::parse(include_str!("../config.example.toml")).unwrap();
    let (name, midnight) = settings.themes.last().unwrap();
    assert_eq!(name, "Midnight");
    assert_eq!(
        midnight.accent,
        ratatui::style::Color::Rgb(0x84, 0xc7, 0xf4)
    );
    let settings = Settings::parse("download_dir = '~/songs'\nparallel_downloads = 4\n[[themes]]\nname='Custom'\nbase='Nord'\naccent='#aabbcc'").unwrap();
    assert_eq!(settings.folder, crate::library::expand("~/songs"));
    assert_eq!(settings.parallel, 4);
    assert_eq!(
        settings.themes.last().unwrap().1.bg,
        settings.themes.iter().find(|t| t.0 == "Nord").unwrap().1.bg
    );
    for s in [
        "discord_client_id='invalid'",
        "download_dir='relative'",
        "parallel_downloads = 0",
        "parallel_downloads = 5",
        "[[themes]]\nname='bad'\nbase='Nord'\naccent='invalid'",
    ] {
        assert!(Settings::parse(s).is_err());
    }
}

#[test]
fn theme_preview_and_grid_selection_are_persistent() {
    let (temp, db) = library();
    let mut app = App::new(db).unwrap();
    assert!(app.grid());
    app.grid_cols = 2;
    key(&mut app, KeyCode::Right);
    assert_eq!(app.view.cursor, 1);
    key(&mut app, KeyCode::Left);
    key(&mut app, Down);
    assert_eq!(app.view.cursor, 2);
    type_keys(&mut app, "tj");
    assert!(matches!(app.dialog, Some(crate::input::Dialog::Themes(1))));
    key(&mut app, Esc);
    assert_eq!(app.db.theme, 0);
    type_keys(&mut app, "Vtj");
    key(&mut app, Enter);
    assert!(!app.grid());
    let path = temp.path().join("lilt.json");
    app.db.save(&path).unwrap();
    let saved = Library::load(&path).unwrap();
    assert_eq!(saved.theme, 1);
    assert!(!saved.grid);
    let old = serde_json::from_str::<Library>("{}").unwrap();
    assert!(old.grid && old.jobs.is_empty());
}

fn result(playlist: bool) -> crate::online::Entry {
    crate::online::Entry {
        cover_video: None,
        id: if playlist {
            "PL_example"
        } else {
            "abcd1234567"
        }
        .into(),
        title: "Test song · 日本語".into(),
        artist: "Test artist".into(),
        duration: 150,
        playlist,
    }
}

#[test]
fn online_controls_manage_downloads_without_interrupting_playback() {
    let (dir, db) = library();
    let mut app = App::new(db).unwrap();
    app.settings.folder = dir.path().to_owned();
    key(&mut app, Enter);
    let playing = app.db.current_path().cloned();
    type_keys(&mut app, "y");
    assert!(matches!(
        app.dialog,
        Some(crate::input::Dialog::Input(
            crate::input::Prompt::YouTube,
            _
        ))
    ));
    key(&mut app, Esc);
    app.search.query = "Test".into();
    app.search.songs.entries.push(result(false));
    app.search.lists.entries.push(result(true));
    type_keys(&mut app, "dd");
    assert_eq!(app.db.jobs.len(), 1);
    key(&mut app, KeyCode::Right);
    type_keys(&mut app, "d");
    assert!(matches!(
        app.dialog,
        Some(crate::input::Dialog::Download(_))
    ));
    key(&mut app, Esc);
    let mut songs = crate::online::Results::default();
    songs.entries.push(result(false));
    app.search.opened = Some((result(true), songs));
    type_keys(&mut app, "A");
    key(&mut app, Enter);
    assert_eq!(app.view.tab, Tab::Downloads);
    type_keys(&mut app, "P");
    assert_eq!(app.db.jobs[0].state, crate::online::State::Paused);
    type_keys(&mut app, "P");
    assert_eq!(app.db.jobs[0].state, crate::online::State::Queued);
    type_keys(&mut app, "x");
    assert!(app.db.jobs.is_empty());
    key(&mut app, KeyCode::Right);
    assert!(app.transfers.installed);
    assert_eq!(app.view.rows.len(), 3);
    assert_eq!(app.db.current_path(), playing.as_ref());
    assert!(app.player.active);
}

#[test]
fn vim_motions_and_thumbnail_toggle_preserve_input_and_selection() {
    use crossterm::event::KeyModifiers;
    let (dir, db) = library();
    let mut app = App::new(db).unwrap();
    app.grid_cols = 2;
    type_keys(&mut app, "lh");
    assert_eq!(app.view.cursor, 0);
    assert!(app.db.liked.is_empty());
    type_keys(&mut app, "$");
    assert_eq!(app.view.cursor, 1);
    type_keys(&mut app, "0j");
    assert_eq!(app.view.cursor, 2);
    type_keys(&mut app, "gg");
    assert_eq!(app.view.cursor, 0);
    type_keys(&mut app, "G");
    assert_eq!(app.view.cursor, 2);
    type_keys(&mut app, "LT");
    assert_eq!(app.db.liked.len(), 1);
    assert!(app.thumbnails() && !app.grid());
    assert_eq!(app.view.cursor, 2);
    let path = dir.path().join("prefs.json");
    app.db.save(&path).unwrap();
    assert!(Library::load(&path).unwrap().thumbnails);
    type_keys(&mut app, "Tgg");
    assert!(!app.thumbnails());
    app.page_size = 2;
    for (c, expected) in [('d', 1), ('u', 0), ('f', 2), ('b', 0)] {
        app.key(KeyEvent::new(Char(c), KeyModifiers::CONTROL))
            .unwrap();
        assert_eq!(app.view.cursor, expected);
    }
    type_keys(&mut app, "gt");
    assert_eq!(app.view.tab, Tab::Albums);
    type_keys(&mut app, "l");
    assert!(app.view.group.is_some());
    type_keys(&mut app, "hgT");
    assert_eq!(app.view.tab, Tab::Library);
    type_keys(&mut app, "/hjklggG");
    assert_eq!(app.view.query, "hjklggG");
    key(&mut app, Esc);
    type_keys(&mut app, "Dl");
    assert!(app.transfers.installed);
    type_keys(&mut app, "h");
    assert!(!app.transfers.installed);
    app.search.query = "test".into();
    type_keys(&mut app, "yl");
    assert!(app.search.in_lists);
    type_keys(&mut app, "h");
    assert!(!app.search.in_lists);
}

#[test]
fn kuro_commands_and_named_theme_restore() {
    use ratatui::style::Color::Rgb;
    let (_dir, db) = library();
    let mut app = App::new(db).unwrap();
    for name in ["Kuro", "Sumi", "Moss", "Paper", "Mist", "Paradise"] {
        type_keys(&mut app, &format!(":KuroTheme {}", name.to_lowercase()));
        key(&mut app, Enter);
        assert_eq!(app.db.theme_name.as_deref(), Some(name));
    }
    let t = app.settings.themes[app.db.theme].1;
    assert_eq!(t.bg, Rgb(21, 21, 21));
    assert_eq!(t.accent, Rgb(0x8d, 0xa3, 0xb9));
    assert_eq!(t.swatches()[3], Rgb(0xd9, 0xbc, 0x8c));
    assert_eq!(t.selection, Some(Rgb(46, 46, 46)));
    type_keys(&mut app, ":colorscheme One Dark");
    key(&mut app, Enter);
    assert_eq!(app.db.theme_name.as_deref(), Some("One Dark"));
    let settings =
        crate::settings::Settings::parse(include_str!("../config.example.toml")).unwrap();
    let custom = settings.restore_theme(10, None);
    assert_eq!(settings.themes[custom].0, "Midnight");
    assert_eq!(settings.restore_theme(0, Some("Midnight")), custom);
}

#[test]
fn timed_word_highlights_follow_offsets_repeats_and_seeks() {
    let lyrics = Lyrics::parse(
        "[offset:100]\n[00:01.00][00:10.00]<00:01.00>青い <00:01.80>空<00:02.50>\n[00:03.00]Morning",
    );
    assert!(lyrics.cue(0.7).is_none());
    for time in [1.74, 10.74, 1.74] {
        let cue = lyrics.cue(time).unwrap();
        assert_eq!(cue.line, "青い 空");
        assert_eq!(&cue.line[cue.word.unwrap()], "空");
        assert!((cue.age - 0.04).abs() < 0.001);
    }
    assert!(lyrics.cue(2.6).is_none());
    let cue = lyrics.cue(3.).unwrap();
    assert_eq!(cue.line, "Morning");
    assert!(cue.word.is_none());
    assert!(Lyrics::parse("Untimed").cue(1.).is_none());
}

#[test]
fn visualizer_preference_migrates_and_expanded_mode_is_temporary() {
    let old: Library = serde_json::from_str(r#"{"spectrum_bars":true}"#).unwrap();
    assert_eq!(old.visualizer, Visualizer::Spectrum);
    let old: Library = serde_json::from_str(r#"{"spectrum_bars":false}"#).unwrap();
    assert_eq!(old.visualizer, Visualizer::Wave);
    let mut app = App::new(old).unwrap();
    type_keys(&mut app, "fwW");
    assert!(app.expanded_viz);
    assert_eq!(app.db.visualizer, Visualizer::Sphere);
    let saved: Library = serde_json::from_slice(&serde_json::to_vec(&app.db).unwrap()).unwrap();
    assert_eq!(saved.visualizer, Visualizer::Sphere);
    key(&mut app, Esc);
    app.poll().unwrap();
    assert!(!app.expanded_viz && app.monitor.is_none());
}

#[test]
fn random_mix_remembers_real_listening_and_preserves_manual_playback() {
    let (temp, mut db) = library();
    let first = temp.path().join("An Album/Blue - Dawn.wav");
    let next = temp.path().join("An Album/Blue - Skylight.wav");
    let unrelated = temp.path().join("An Album/Red - Sunset.WAV");
    for track in db.tracks.values_mut() {
        track.genre = "Music".into();
    }
    let mut app = App::new(db).unwrap();
    app.replace_queue(vec![first.clone(), unrelated.clone()], 0)
        .unwrap();
    app.record_listening(50.);
    assert!(
        app.db.recent.is_empty(),
        "seeks should never count as listens"
    );
    app.record_listening(1.25);
    app.db.position = 1.25;
    app.record_listening(1.65);
    assert_eq!(app.db.recent, std::slice::from_ref(&first));
    app.next(false).unwrap();
    app.record_listening(0.2);
    assert_eq!(app.db.recent.last(), Some(&first));
    let path = temp.path().join("state.json");
    app.db.save(&path).unwrap();
    let mut app = App::new(Library::load(&path).unwrap()).unwrap();
    app.db.shuffle = true;
    app.db.repeat = Repeat::One;
    type_keys(&mut app, "8o");
    let end = Instant::now() + Duration::from_secs(6);
    while app.mix.is_some() {
        assert!(Instant::now() < end, "Random did not finish");
        app.poll().unwrap();
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.db.queue, std::slice::from_ref(&next));
    assert_eq!(app.view.track(), Some(&next));
    assert!(app.player.active && !app.db.shuffle);
    assert_eq!(app.db.repeat, Repeat::Off);
    assert!(app.db.tracks[&next].sound.is_some());
    type_keys(&mut app, "oo");
    assert!(app.mix.is_none());
    assert_eq!(app.db.current_path(), Some(&next));
    type_keys(&mut app, "fo");
    app.replace_queue(vec![unrelated.clone()], 0).unwrap();
    assert!(app.mix.is_none());
    app.poll_mix().unwrap();
    assert_eq!(app.db.current_path(), Some(&unrelated));
    app.forget(&first).unwrap();
    assert!(app.db.recent.is_empty());
}

#[test]
fn random_handles_one_song_and_no_playable_tracks() {
    let (temp, mut db) = library();
    let only = temp.path().join("An Album/Red - Sunset.WAV");
    db.tracks.retain(|path, _| path == &only);
    let mut app = App::new(db).unwrap();
    type_keys(&mut app, ":random");
    key(&mut app, Enter);
    let deadline = Instant::now() + Duration::from_secs(6);
    while app.mix.is_some() {
        assert!(Instant::now() < deadline);
        app.poll_mix().unwrap();
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.db.current_path(), Some(&only));
    fs::remove_file(&only).unwrap();
    assert!(app.random_mix().is_err());
}

#[test]
fn text_prompts_keep_the_terminal_cursor_hidden() {
    let (temp, db) = library();
    let mut app = App::new(db).unwrap();
    app.picker_dir = temp.path().to_owned();
    let mut ui = Ui::new(Picker::halfblocks());
    let mut term = Terminal::new(TestBackend::new(90, 30)).unwrap();
    for keys in ["a/~/Mu", "/Blue", ":theme", "Ntest", "ytest"] {
        type_keys(&mut app, keys);
        term.draw(|f| ui.draw(f, &mut app)).unwrap();
        assert!(!term.backend().cursor_visible());
        key(&mut app, Esc);
    }
}

#[test]
fn home_uses_listening_order_and_reopens_confirmed_searches() {
    let (temp, mut db) = library();
    let sunset = temp.path().join("An Album/Red - Sunset.WAV");
    let dawn = temp.path().join("An Album/Blue - Dawn.wav");
    db.recent = vec![sunset.clone(), dawn.clone(), sunset.clone()];
    let mut app = App::new(db).unwrap();
    let mut term = Terminal::new(TestBackend::new(110, 38)).unwrap();
    let mut ui = Ui::new(Picker::halfblocks());
    type_keys(&mut app, "H");
    assert_eq!(app.view.tab, Tab::Home);
    assert_eq!(app.view.track(), Some(&sunset));
    assert_eq!(app.view.home.artists[0], ("Red".to_owned(), 2));
    assert_eq!(app.view.rows.len(), 3);
    type_keys(&mut app, "l");
    assert_eq!(app.view.track(), Some(&dawn));
    type_keys(&mut app, "/unconfirmed");
    key(&mut app, Esc);
    assert_eq!(app.view.tab, Tab::Home);
    assert!(app.db.searches.is_empty());
    type_keys(&mut app, "/blue");
    key(&mut app, Enter);
    assert_eq!(app.db.searches[0].query, "blue");
    assert_eq!(app.db.queue.len(), 2);
    let playing = app.db.current_path().cloned();
    type_keys(&mut app, "H");
    term.draw(|f| ui.draw(f, &mut app)).unwrap();
    key(&mut app, Down);
    assert_eq!(app.view.home.focus, Some((0, 0)));
    key(&mut app, Enter);
    assert_eq!(app.view.query, "blue");
    assert_eq!(app.view.rows.len(), 2);
    key(&mut app, Esc);
    assert_eq!(app.view.tab, Tab::Home);
    term.draw(|f| ui.draw(f, &mut app)).unwrap();
    type_keys(&mut app, "jl");
    key(&mut app, Enter);
    assert_eq!(app.view.tab, Tab::Artists);
    assert_eq!(app.view.group.as_deref(), Some("Red"));
    assert_eq!(app.db.current_path(), playing.as_ref());
    key(&mut app, Esc);
    assert_eq!(app.view.tab, Tab::Home);
}

#[test]
fn recent_search_history_is_local_bounded_and_clearable() {
    let (dir, db) = library();
    let mut app = App::new(db).unwrap();
    for n in 1..=10 {
        app.remember_search(&format!("song {n}"), false);
    }
    app.remember_search("  SONG 9  ", false);
    app.remember_search("Song 9", true);
    app.remember_search("https://youtu.be/example", true);
    app.remember_search("  ", false);
    assert_eq!(app.db.searches.len(), 8);
    assert_eq!(app.db.searches[0].query, "Song 9");
    assert!(app.db.searches[0].youtube);
    assert_eq!(app.db.searches[1].query, "SONG 9");
    assert_eq!(app.db.searches[2].query, "song 10");
    assert_eq!(app.db.searches[3].query, "song 8");
    let path = dir.path().join("saved.json");
    app.db.save(&path).unwrap();
    assert_eq!(Library::load(&path).unwrap().searches, app.db.searches);
    type_keys(&mut app, ":clearsearches");
    key(&mut app, Enter);
    assert!(app.db.searches.is_empty());
}

#[test]
fn lyrics_return_to_the_previous_filter_and_seek_from_a_click() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let (_dir, db) = library();
    let mut app = App::new(db).unwrap();
    type_keys(&mut app, "/blue");
    key(&mut app, Enter);
    let track = app.featured().cloned();
    type_keys(&mut app, "f");
    app.key(KeyEvent::new(Char('l'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.view.tab, Tab::Lyrics);
    assert!(!app.fullscreen);
    app.media.lyrics = Lyrics::parse(
        "[00:00.00]<00:00.00>First <00:00.50>word\n[00:01.00]Second line\n[00:02.00]Last line",
    );
    let mut term = Terminal::new(TestBackend::new(100, 32)).unwrap();
    let mut ui = Ui::new(Picker::halfblocks());
    term.draw(|f| ui.draw(f, &mut app)).unwrap();
    let screen = term.backend().buffer();
    let (column, row) = (0..32)
        .find_map(|row| {
            let line: String = (0..100).map(|x| screen[(x, row)].symbol()).collect();
            line.find("Second line")
                .map(|offset| (line[..offset].chars().count() as u16, row))
        })
        .unwrap();
    ui.mouse(
        &mut app,
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
    )
    .unwrap();
    assert_eq!(app.db.position, 1.0);
    assert!(app.view.lyric_scroll.is_none());
    key(&mut app, Down);
    key(&mut app, Esc);
    assert_eq!(app.view.tab, Tab::Lyrics);
    assert!(app.view.lyric_scroll.is_none());
    key(&mut app, Esc);
    assert!(app.fullscreen);
    assert_eq!(app.view.query, "blue");
    assert_eq!(app.featured().cloned(), track);
    type_keys(&mut app, "99");
    assert!(app.fullscreen);
    assert_eq!(app.view.tab, Tab::Library);
}

#[test]
fn transport_and_playlist_keys_work_across_views() {
    let (_dir, db) = library();
    let mut app = App::new(db).unwrap();
    key(&mut app, Enter);
    let first = app.db.current_path().cloned();
    for mode in ["H", "D", "f", "9", "Q"] {
        type_keys(&mut app, mode);
        type_keys(&mut app, "n");
        assert_ne!(first, app.db.current_path().cloned());
        type_keys(&mut app, "p");
        assert_eq!(first, app.db.current_path().cloned());
        assert!(app.dialog.is_none());
    }
    app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL))
        .unwrap();
    assert_ne!(first, app.db.current_path().cloned());
    type_keys(&mut app, "b");
    assert_eq!(first, app.db.current_path().cloned());
    app.key(KeyEvent::new(Char('p'), KeyModifiers::CONTROL))
        .unwrap();
    assert!(matches!(&app.dialog,Some(Dialog::Playlists(paths,_)) if paths.len()==1));
    key(&mut app, Esc);
    type_keys(&mut app, ":home");
    key(&mut app, Enter);
    assert_eq!(app.view.tab, Tab::Home);
    type_keys(&mut app, ":sphere");
    key(&mut app, Enter);
    assert!(app.fullscreen && app.db.spectrum);
    assert_eq!(app.db.visualizer, Visualizer::Sphere);
    key(&mut app, Esc);
    assert_eq!(app.view.tab, Tab::Home);
}

#[test]
fn action_picker_keeps_command_arguments_and_shortcuts_in_sync() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    app.key(KeyEvent::new(Char('k'), KeyModifiers::CONTROL))
        .unwrap();
    type_keys(&mut app, "alb");
    key(&mut app, KeyCode::Tab);
    assert!(
        matches!(&app.dialog, Some(Dialog::Input(Prompt::Command(0), text)) if text == "albums")
    );
    key(&mut app, Enter);
    assert_eq!(app.view.tab, Tab::Albums);

    type_keys(&mut app, ":art");
    key(&mut app, Enter);
    assert_eq!(app.view.tab, Tab::Artists);
    type_keys(&mut app, ":");
    key(&mut app, Down);
    key(&mut app, Enter);
    assert!(matches!(app.dialog, Some(Dialog::Files(_))));
    key(&mut app, Esc);
    type_keys(&mut app, ":search blue");
    key(&mut app, Enter);
    assert_eq!(app.view.query, "blue");
    assert_eq!(app.view.rows.len(), 2);

    type_keys(&mut app, ":q");
    assert!(!app.quit && app.actions("q").is_empty());
    key(&mut app, Esc);
    assert!(!app.quit && app.dialog.is_none());
    type_keys(&mut app, ":q");
    key(&mut app, Enter);
    assert!(app.quit);
}

#[test]
fn cancel_search_restores_position_filters_and_fullscreen() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    type_keys(&mut app, "1G");
    let previous = app.view.track().cloned();
    app.view.offset = 1;
    type_keys(&mut app, "/no match");
    key(&mut app, Enter);
    assert!(matches!(
        app.dialog,
        Some(Dialog::Input(Prompt::Search(_), _))
    ));
    key(&mut app, Esc);
    assert_eq!(app.view.track(), previous.as_ref());
    assert_eq!(app.view.offset, 1);

    type_keys(&mut app, "3/bl");
    key(&mut app, Enter);
    assert_eq!(app.view.group.as_deref(), Some("Blue"));
    type_keys(&mut app, "jfFsunset");
    assert_eq!(app.view.tab, Tab::Library);
    key(&mut app, Esc);
    assert!(app.fullscreen);
    assert_eq!(app.view.tab, Tab::Artists);
    assert_eq!(app.view.cursor, 1);
    key(&mut app, Esc);
    key(&mut app, Esc);
    assert!(app.view.group.is_none());
    assert_eq!(app.view.query, "bl");
    assert_eq!(app.view.rows.len(), 1);
}

#[test]
fn text_entry_deletes_a_grapheme_at_a_time() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    type_keys(&mut app, "1/");
    app.paste("a🎧e\u{301}👩‍💻");
    for expected in ["a🎧e\u{301}", "a🎧", "a", ""] {
        key(&mut app, KeyCode::Backspace);
        assert_eq!(app.view.query, expected);
    }
    key(&mut app, Esc);
}

#[test]
fn switching_local_tabs_keeps_the_filtered_item_after_library_changes() {
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    type_keys(&mut app, "3/bl");
    key(&mut app, Enter);
    key(&mut app, Down);
    let selected = app.view.track().cloned().unwrap();
    type_keys(&mut app, "81");
    app.db.tracks.get_mut(&selected).unwrap().title = "A different title".into();
    type_keys(&mut app, "3");
    assert_eq!(app.view.group.as_deref(), Some("Blue"));
    assert_eq!(app.view.track(), Some(&selected));
    key(&mut app, Esc);
    assert_eq!(app.view.query, "bl");
    type_keys(&mut app, "9H3");
    assert_eq!(app.view.query, "bl");
}

#[test]
fn fullscreen_captions_seek_or_scroll_without_changing_the_queue() {
    use crossterm::event::{MouseEvent, MouseEventKind};
    let (_dir, db) = library();
    let mut app = App::new(db).unwrap();
    key(&mut app, Enter);
    let queue = app.db.queue.clone();
    type_keys(&mut app, "fc");
    assert!(app.fullscreen && app.captions && app.dialog.is_none());
    assert!(app.download_lyrics_as("Missing separator").is_err());
    assert!(app.lookup.is_none());
    app.media.lyrics = Lyrics::parse("[00:00]One\n[00:01]Two\n[00:02]Three");
    let mut term = Terminal::new(TestBackend::new(100, 32)).unwrap();
    let mut ui = Ui::new(Picker::halfblocks());
    term.draw(|f| ui.draw(f, &mut app)).unwrap();
    let volume = app.db.volume;
    ui.mouse(
        &mut app,
        MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 10,
            row: 12,
            modifiers: KeyModifiers::NONE,
        },
    )
    .unwrap();
    assert_eq!(app.db.position, 1.);
    assert_eq!(app.db.volume, volume);
    key(&mut app, KeyCode::PageUp);
    assert_eq!(app.db.position, 0.);
    app.media.lyrics = Lyrics::parse("One\nTwo\nThree");
    key(&mut app, KeyCode::PageDown);
    assert_eq!(app.caption_line, 1);
    assert_eq!(app.db.position, 0.);
    type_keys(&mut app, "Wc");
    assert!(app.captions && !app.expanded_viz);
    type_keys(&mut app, "99c");
    assert!(app.fullscreen && !app.captions);
    assert_eq!(app.db.queue, queue);
    key(&mut app, Esc);
    type_keys(&mut app, ":captions");
    key(&mut app, Enter);
    assert!(app.fullscreen && app.captions);
    key(&mut app, Esc);
    assert!(app.dialog.is_none());
    key(&mut app, Char('c'));
    assert!(matches!(app.dialog, Some(Dialog::Confirm(_))));
}

#[test]
fn automatic_playlists_play_and_copy_but_never_edit_a_saved_playlist() {
    let (_dir, mut db) = library();
    db.playlists
        .insert("Blue".into(), db.tracks.keys().cloned().collect());
    let saved = db.playlists.clone();
    let mut app = App::new(db).unwrap();
    key(&mut app, Char('6'));
    app.view.cursor = app
        .view
        .rows
        .iter()
        .position(|r| r.name.as_deref() == Some("Artist mixes"))
        .unwrap();
    key(&mut app, Enter);
    assert_eq!(app.view.selected().unwrap().name.as_deref(), Some("Blue"));
    let blue = app.selected_paths();
    assert_eq!(blue.len(), 2);
    app.key(KeyEvent::new(Char('p'), KeyModifiers::CONTROL))
        .unwrap();
    assert!(matches!(&app.dialog, Some(Dialog::Playlists(paths, _)) if paths == &blue));
    key(&mut app, Esc);
    key(&mut app, Char('A'));
    assert_eq!(app.db.queue, blue);
    key(&mut app, Enter);
    assert_eq!(app.view.all(), blue);
    for command in ['w', 'd', 'J'] {
        assert!(app.key(KeyEvent::from(Char(command))).is_err());
        assert!(app.dialog.is_none());
    }
    assert_eq!(app.db.playlists, saved);
    key(&mut app, Esc);
    key(&mut app, Esc);
    assert_eq!(
        app.view.selected().unwrap().name.as_deref(),
        Some("Artist mixes")
    );
}

#[test]
fn stream_meter_tracks_playback_time_and_ignores_mute() {
    let (_dir, db) = library();
    let mut player = Player::new(0).unwrap();
    player.mute().unwrap();
    let song = db.tracks.keys().next().unwrap();
    // Exercise the exact network audio filter with a deterministic PCM source.
    player.stream(song.to_str().unwrap(), 0., false).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match player.poll() {
            Some(Event::Position(t)) if t > 0.12 => {
                if let Some(f) = player.frame(t) {
                    assert!(f.mids > f.bass && f.level > 0.005);
                    return;
                }
            }
            Some(Event::End | Event::Failed(_) | Event::Disconnected) => break,
            _ => thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("Expected timestamped pre-volume spectrum from mpv");
}

#[test]
#[ignore = "Live YouTube search, audio streaming and related tracks via yt-dlp"]
fn youtube_search_stream_and_continue() {
    let mut app = App::new(Library::default()).unwrap();
    app.view.switch(Tab::YouTube, &app.db);
    app.search
        .start("Kevin MacLeod Monkeys Spinning Monkeys")
        .unwrap();
    let end = Instant::now() + Duration::from_secs(45);
    while app.search.songs.loading() && app.search.songs.entries.is_empty() && Instant::now() < end
    {
        app.search.poll();
        thread::sleep(Duration::from_millis(30));
    }
    assert!(
        !app.search.songs.entries.is_empty(),
        "{:?}",
        app.search.songs.error
    );
    key(&mut app, Enter);
    assert!(app.resolver.is_some());
    while (app.resolver.is_some() || app.player.active) && Instant::now() < end {
        app.poll().unwrap();
        if app.db.position > 0.25
            && app
                .analysis(app.visual_time())
                .is_some_and(|f| f.level > 0.001)
        {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    assert!(
        app.db.position > 0.2 && app.analysis(app.visual_time()).is_some(),
        "No stream audio at {}: {:?}",
        app.db.position,
        app.notice
    );
    let track = app.db.current_path().unwrap().clone();
    assert!(crate::online::video_id(&track).is_some());
    key(&mut app, Char('O'));
    while app.mix.is_some() && Instant::now() < end {
        app.poll().unwrap();
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.db.current_path(), Some(&track));
    assert!(app.db.queue.len() > 1, "{:?}", app.notice);
    assert!(app.db.jobs.is_empty() && app.db.tracks.is_empty());
    assert!(app.player.active);
    assert!(
        !serde_json::to_string(&app.db)
            .unwrap()
            .contains("googlevideo.com")
    );
    app.seek(12.).unwrap();
    while Instant::now() < end {
        app.poll().unwrap();
        if app.db.position > 12.1 && app.analysis(app.visual_time()).is_some() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("Missing audio after seek at {}", app.db.position);
}

#[test]
fn mix_next_keeps_the_prefix_and_transport_and_respects_cancellation() {
    let (temp, db) = library();
    let mut app = App::new(db).unwrap();
    assert!(app.key(KeyEvent::from(Char('O'))).is_err());
    let album = temp.path().join("An Album");
    let older = album.join("Red - Sunset.WAV");
    let seed = album.join("Blue - Dawn.wav");
    let matched = album.join("Blue - Skylight.wav");
    let original = vec![older.clone(), seed.clone(), older.clone()];
    app.replace_queue(original.clone(), 1).unwrap();
    app.play_pause().unwrap();
    app.seek(0.65).unwrap();
    app.listened = 0.6;
    app.db.shuffle = true;
    app.db.repeat = Repeat::One;
    type_keys(&mut app, "8OO");
    assert!(app.mix.is_none());
    assert_eq!(app.db.queue, original);
    type_keys(&mut app, "f");
    app.key(KeyEvent::new(Char('o'), KeyModifiers::SHIFT))
        .unwrap();
    assert!(app.mix.is_some());
    let end = Instant::now() + Duration::from_secs(6);
    while app.mix.is_some() {
        assert!(Instant::now() < end);
        app.poll_mix().unwrap();
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.db.queue, [older, seed.clone(), matched.clone()]);
    assert_eq!(app.db.current, Some(1));
    assert_eq!(app.db.current_path(), Some(&seed));
    assert_eq!(app.db.position, 0.65);
    assert_eq!(app.listened, 0.6);
    assert!(app.player.active && app.player.paused && !app.db.shuffle);
    assert_eq!(app.db.repeat, Repeat::Off);
    assert_eq!(app.view.all(), app.db.queue);
    key(&mut app, Char('O'));
    assert!(app.mix.is_some());
    app.next(false).unwrap();
    assert!(app.mix.is_none());
    assert_eq!(app.db.current_path(), Some(&matched));
    // All songs now belong to the prefix. Don't replay the seed.
    let queue = app.db.queue.clone();
    key(&mut app, Char('O'));
    assert!(app.mix.is_none());
    assert_eq!(app.db.queue, queue);
}

#[test]
fn a_stream_can_be_enqueued_and_reopened_without_downloading() {
    let (temp, db) = library();
    let mut app = App::new(db).unwrap();
    let local = app.db.tracks.keys().next().unwrap().clone();
    app.replace_queue(vec![local.clone(), local.clone()], 0)
        .unwrap();
    app.view.switch(Tab::YouTube, &app.db);
    app.search.query = "Test".into();
    app.search.songs.entries.push(result(false));
    type_keys(&mut app, "eE");
    let remote = PathBuf::from("https://www.youtube.com/watch?v=abcd1234567");
    assert_eq!(
        app.db.queue,
        [local.clone(), remote.clone(), local, remote.clone()]
    );
    assert!(app.resolver.is_none() && app.db.jobs.is_empty());
    assert_eq!(app.db.tracks.len(), 3);
    assert_eq!(app.db.streams.len(), 1);
    assert_eq!(app.db.current, Some(0));
    let path = temp.path().join("stream-state.json");
    app.db.prune_streams();
    app.db.save(&path).unwrap();
    let mut db = Library::load(&path).unwrap();
    assert_eq!(db.track(&remote).unwrap().title, result(false).title);
    let mut view = Browser::default();
    view.switch(Tab::Queue, &db);
    assert_eq!(view.all(), db.queue);
    db.queue.clear();
    db.current = None;
    db.liked.insert(remote.clone());
    db.prune_streams();
    view.switch(Tab::Liked, &db);
    assert_eq!(view.track(), Some(&remote));
    db.liked.clear();
    db.prune_streams();
    assert!(db.streams.is_empty());
    assert!(app.media.follow(Some(&remote), true, 0.));
    app.media.lyrics = Lyrics::parse("[00:00]Line one");
    assert!(!app.media.follow(Some(&remote), false, 5.));
    assert!(app.media.lyrics.synced);
}

#[test]
fn hover_moves_every_visualizer_without_touching_playback_or_selection() {
    use crossterm::event::{MouseEvent, MouseEventKind};
    let (_temp, db) = library();
    let mut app = App::new(db).unwrap();
    let mut ui = Ui::new(Picker::halfblocks());
    let mut term = Terminal::new(TestBackend::new(110, 32)).unwrap();
    app.fullscreen = true;
    app.expanded_viz = true;
    app.db.spectrum = true;
    let hover = |column, row| MouseEvent {
        kind: MouseEventKind::Moved,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let original = (app.db.volume, app.db.position, app.view.cursor);
    for mode in [
        Visualizer::Wave,
        Visualizer::Sphere,
        Visualizer::Cube,
        Visualizer::Spectrum,
    ] {
        ui.reset_pointer();
        app.db.visualizer = mode;
        term.draw(|f| ui.draw(f, &mut app)).unwrap();
        let before = term.backend().buffer().clone();
        // Aim at an actual strand or bar. Hovering empty space should
        // no longer rotate or bend a shape on the other side of the pane.
        let (column, row) = (7..22)
            .flat_map(|y| (6..104).map(move |x| (x, y)))
            .filter(|&pos| matches!(before[pos].symbol().chars().next(), Some('⠁'..='⣿' | '▁')))
            .min_by_key(|&(x, y)| x.abs_diff(55) + 2 * y.abs_diff(15))
            .expect("visualizer ink");
        ui.mouse(&mut app, hover(column, row)).unwrap();
        assert!(ui.interacting());
        term.draw(|f| ui.draw(f, &mut app)).unwrap();
        thread::sleep(Duration::from_millis(45));
        term.draw(|f| ui.draw(f, &mut app)).unwrap();
        assert!(
            term.backend().buffer() != &before,
            "No response from {mode:?}"
        );
        assert_eq!(original, (app.db.volume, app.db.position, app.view.cursor));
        assert_eq!(app.db.visualizer, mode);
    }
    key(&mut app, Char('H'));
    term.draw(|f| ui.draw(f, &mut app)).unwrap();
    ui.mouse(&mut app, hover(55, 15)).unwrap();
    assert!(!ui.interacting());
}
