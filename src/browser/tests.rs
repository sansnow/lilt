use super::*;
use crate::library::{display_artist, display_title};
use serde_json::json;

fn add(db: &mut Library, path: &str, artist: &str, title: &str, album: &str, number: u32) {
    db.tracks.insert(
        path.into(),
        serde_json::from_value(json!({
            "artist": artist, "title": title, "album": album, "album_artist": artist,
            "number": number, "seconds": 180.123
        }))
        .unwrap(),
    );
}

fn enter(view: &mut Browser, db: &Library) {
    view.open(view.selected().unwrap().name.clone().unwrap(), db);
}

#[test]
fn canonical_credits_unify_the_library_and_home_without_rewriting_tags() {
    let mut db = Library::default();
    add(&mut db, "a", "WAVES - Topic", "Title", "One", 3);
    add(
        &mut db,
        "b",
        "Waves, Guest",
        "Verse (feat. Guest)",
        "ONE",
        2,
    );
    add(
        &mut db,
        "c",
        "Lyrics Channel",
        "Waves – Dawn (Official Lyric Video)",
        "One",
        1,
    );
    add(
        &mut db,
        "d",
        "WavesVEVO",
        "WAVES - Dawn (Live) [Official Video]",
        "One",
        4,
    );
    add(&mut db, "e", "Tyler, The Creator", "Who - Live", "Two", 1);
    add(&mut db, "f", "Bjo\u{308}rk", "Lake", "Two", 1);
    add(&mut db, "g", "Björk", "Rose", "Two", 2);
    db.recent = vec!["a".into(), "b".into(), "c".into(), "d".into()];
    let raw = serde_json::to_value(&db).unwrap();

    let mut view = Browser::default();
    view.switch(Tab::Home, &db);
    assert_eq!(view.home.artists, [("Waves".to_owned(), 4)]);
    view.switch(Tab::Artists, &db);
    assert_eq!(view.rows.len(), 3);
    assert_eq!(db.credit(Path::new("e")).artist, "Tyler, The Creator");
    assert_eq!(display_title(&db.tracks[Path::new("e")]), "Who - Live");
    assert_eq!(display_title(&db.tracks[Path::new("d")]), "Dawn (Live)");
    assert_eq!(display_artist(&db.tracks[Path::new("c")]), "Waves");
    view.open("Waves".into(), &db);
    assert_eq!(view.all(), ["c", "b", "a", "d"].map(PathBuf::from));
    view.switch(Tab::Albums, &db);
    assert_eq!(view.rows.len(), 3);
    assert_eq!(
        db.mixes(Mix::Artists)["Waves"],
        db.mixes(Mix::Albums)["One  ·  Waves"]
    );
    assert_eq!(db.mixes(Mix::Artists)["Björk"].len(), 2);
    assert_eq!(serde_json::to_value(&db).unwrap(), raw);
}

#[test]
fn mix_folders_are_distinct_from_saved_playlists_and_restore_navigation() {
    let mut db = Library::default();
    add(&mut db, "a", "A", "Song", "Record", 2);
    add(&mut db, "b", "A", "Another", "Record", 1);
    add(&mut db, "c", "B", "Last", "New", 2);
    add(&mut db, "d", "B", "Start", "New", 1);
    let saved = vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("a")];
    db.playlists.insert("Artist mixes".into(), saved.clone());
    let mut view = Browser::default();
    view.switch(Tab::Playlists, &db);
    assert_eq!(view.rows.len(), 3);
    assert!(!view.automatic());
    assert!(view.selected().unwrap().mix_covers(&db).is_empty());
    enter(&mut view, &db);
    assert_eq!(view.all(), saved);
    view.back(&db);
    view.filter("artist".into(), &db);
    view.cursor = 1;
    assert!(view.automatic());
    assert_eq!(view.selected().unwrap().mix_count, Some(2));
    assert_eq!(view.selected().unwrap().mix_covers(&db).len(), 2);
    assert!(view.selected().unwrap().paths.is_empty());
    enter(&mut view, &db);
    assert_eq!(view.mix_label(), Some("Artist mixes"));
    assert!(view.grouped() && view.automatic());
    view.filter("b".into(), &db);
    enter(&mut view, &db);
    assert_eq!(view.all(), ["d", "c"].map(PathBuf::from));
    assert!(view.automatic() && !view.grouped());
    view.cursor = 1;
    let mut view = Bookmark::save(view).restore(&db);
    assert_eq!(view.track(), Some(&PathBuf::from("c")));
    view.back(&db);
    assert_eq!(view.query, "b");
    view.back(&db);
    view.back(&db);
    assert_eq!((view.cursor, view.query.as_str()), (1, "artist"));
    assert!(view.mix_label().is_none());
    assert_eq!(db.playlists["Artist mixes"], saved);
}

#[test]
fn compilation_album_order_follows_disc_and_track_and_skips_fake_releases() {
    let mut db = Library::default();
    add(&mut db, "a", "Zeta", "First", "Stories", 2);
    add(&mut db, "b", "Alpha", "Second", "Stories", 1);
    add(&mut db, "c", "Alpha", "Third", "Stories", 2);
    for (path, disc) in [("a", 1), ("b", 2), ("c", 2)] {
        let track = db.tracks.get_mut(Path::new(path)).unwrap();
        track.album_artist = "Various Artists".into();
        track.disc = disc;
    }
    add(&mut db, "d", "Different", "Cover", "Stories", 4);
    add(&mut db, "Lilt/a", "Unknown artist", "One", "Lilt", 1);
    add(&mut db, "Lilt/b", "Unknown artist", "Two", "Lilt", 2);
    add(&mut db, "Lilt/c", "Stranger", "Three", "Mix - Artist", 1);
    add(&mut db, "Lilt/d", "Stranger", "Four", "Mix - Artist", 2);

    let albums = db.mixes(Mix::Albums);
    assert_eq!(albums.len(), 1);
    assert_eq!(
        albums["Stories  ·  Various Artists"],
        ["a", "b", "c"].map(PathBuf::from)
    );
    assert!(!db.mixes(Mix::Artists).contains_key("Unknown artist"));
    let mut view = Browser::default();
    view.switch(Tab::Albums, &db);
    assert_eq!(view.rows.len(), 3);
    assert_eq!(view.all().len(), db.tracks.len());
}

#[test]
fn automatic_lists_refresh_after_import_and_removal_and_only_collapse_matching_versions() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = Library::default();
    add(&mut db, "a", "Band", "Song", "First", 1);
    add(&mut db, "b", "Band", "Song (Official Video)", "Second", 2);
    assert!(db.mixes(Mix::Artists).is_empty());
    let path = temp.path().join("Band - Song (Live).mp3");
    std::fs::write(&path, [1]).unwrap();
    db.install(&path).unwrap();
    assert_eq!(db.mixes(Mix::Artists)["Band"].len(), 2);
    assert_eq!(db.tracks.len(), 3);
    db.forget(&path);
    assert!(db.mixes(Mix::Artists).is_empty());
    assert_eq!(db.tracks.len(), 2);
}

#[test]
fn upload_formats_and_guests_leave_the_lead_artist_searchable() {
    let mut db = Library::default();
    add(
        &mut db,
        "a",
        "Bright Records",
        "Song (Official Video) | Moon Ft. River | HD",
        "Music",
        1,
    );
    add(
        &mut db,
        "b",
        "Fan Channel",
        "Moon - Clouds (Lyrics) ft. Sky",
        "Music",
        2,
    );
    add(&mut db, "c", "Moon", "Night-Moon", "Music", 3);
    add(
        &mut db,
        "d",
        "Moon",
        "Moon \"Valley\" (Official Audio)",
        "Music",
        4,
    );
    let mut view = Browser::default();
    view.switch(Tab::Library, &db);
    for (index, name) in ["Song", "Clouds", "Night", "Valley"]
        .into_iter()
        .enumerate()
    {
        let path = view.rows[index].first().unwrap();
        assert_eq!(db.credit(path).artist, "Moon");
        assert_eq!(display_title(&db.tracks[path]), name);
    }
    view.filter("bright moon".into(), &db);
    assert_eq!(view.all(), [PathBuf::from("a")]);
    db.forget(Path::new("a"));
    view.rebuild(&db);
    assert!(view.rows.is_empty());
}
