use super::*;
use serde_json::{Value, json};

fn query() -> Query {
    Query {
        title: "New Morning".into(),
        artist: "Luna".into(),
        album: "Dawn".into(),
        seconds: 200,
    }
}

fn data(value: Value) -> Result<Option<Vec<u8>>> {
    Ok(Some(serde_json::to_vec(&value)?))
}

fn hit(name: &str, artist: &str, length: u32) -> Value {
    json!({"trackName":name,"artistName":artist,"duration":length,
        "syncedLyrics":"[00:01]Text one\n[00:30]Text two"})
}

#[test]
fn youtube_credit_and_accent_matching_preserves_recording_variants() {
    let mut track = Track::default();
    track.artist = "Dream Records".into();
    track.title = "Lúna – New Morning (feat. Sol) [Official Audio]".into();
    track.album = "Uploads".into();
    track.seconds = 200.;
    let q = Query::new(&track, Path::new("/private/Uploads/song.mp3"));
    assert_eq!(q.artist, "Lúna");
    assert_eq!(matching::title(&q.title), "New Morning");
    assert!(q.album.is_empty());
    assert!(q.same_artist("LUNA ft. Sol"));
    assert!(q.same_artist("Luna, Sol"));
    assert!(!q.same_artist("Lunar"));
    assert!(q.same_title("New Morning - 2011 Remaster"));
    for title in [
        "New Morning (Live)",
        "New Morning - Remix",
        "New Morning (Slowed)",
        "New Mornings",
    ] {
        assert!(!q.same_title(title));
    }
    let mut q = query();
    q.title = "ਕਲਾ".into();
    assert!(!q.same_title("ਕਲ"));
}

#[test]
fn title_only_search_refuses_ambiguity_and_unknown_duration() {
    let mut q = query();
    q.artist.clear();
    let missing = providers::lookup(&q, false, |url| {
        assert_eq!(url.path(), "/api/search");
        data(json!([
            hit("New Morning", "Dawn", 199),
            hit("New Morning", "Luna", 201)
        ]))
    })
    .unwrap_err();
    assert!(missing.to_string().contains("Several artists"));
    q.seconds = 0;
    assert!(providers::lookup(&q, false, |_| unreachable!()).is_err());
}

#[test]
fn malformed_hits_and_wrong_versions_are_skipped_and_album_is_preferred() {
    let mut q = query();
    q.artist = "Luna ft. Sol".into();
    q.title = "New Morning (feat. Sol)".into();
    let mut calls = 0;
    let text = providers::lookup(&q, false, |url| {
        assert_eq!(url.host_str(), Some("lrclib.net"));
        calls+=1;
        if calls == 1 {return Ok(None);}
        assert_eq!(url.query_pairs().find(|(k,_)|k=="artist_name").unwrap().1,"Luna");
        assert_eq!(url.query_pairs().find(|(k,_)|k=="track_name").unwrap().1,"New Morning");
        let mut preferred=hit("New Morning","Luna",200);
        preferred["albumName"]=json!("Dawn");
        preferred["syncedLyrics"]=json!("[00:04]Correct");
        data(json!([{"trackName":null},hit("New Morning","Runa",200),hit("New Morning (live)","Luna",201),
            hit("New Morning","Luna",199),preferred]))
    }).unwrap();
    assert_eq!(text, "[00:04]Correct");
    assert_eq!(calls, 2);
}

#[test]
fn long_intros_only_supply_plain_lyrics_and_never_replace_a_plain_sidecar() {
    for upgrade in [false, true] {
        let found = providers::lookup(&query(), upgrade, |url| match url.host_str().unwrap() {
            "lrclib.net" => data(hit("New Morning", "Luna", 212)),
            "api.betterlyrics.org" => Ok(None),
            _ => unreachable!(),
        });
        if upgrade {
            assert!(found.is_err());
        } else {
            assert_eq!(found.unwrap(), "Text one\nText two");
        }
    }
}

#[test]
fn enhanced_lyrics_upgrade_existing_plain_text_even_when_first_provider_is_down() {
    let qrc = r#"<Lyric_1 LyricContent="[ti:New Morning]
[ar:Luna]
[0,2000]Hi (0,500)&amp; (500,500)you(1000,1000)
[2400,6400](echo) Sky(2400,800)
"/>"#;
    let mut calls = 0;
    let text = providers::lookup(&query(), true, |url| {
        calls += 1;
        match url.host_str().unwrap() {
            "lrclib.net" => anyhow::bail!("rate limited"),
            "api.betterlyrics.org" if url.path() == "/qq/getLyrics" => {
                data(json!({"provider":"qq","lyrics":qrc}))
            }
            _ => unreachable!(),
        }
    })
    .unwrap();
    let lyrics = Lyrics::parse(&text);
    let cue = lyrics.cue(0.7).unwrap();
    assert_eq!(cue.line, "Hi & you");
    assert_eq!(cue.line[cue.word.unwrap()].trim(), "&");
    assert!(lyrics.cue(2.2).is_none());
    assert_eq!(lyrics.lines[1].1, "(echo) Sky");
    assert_eq!(calls, 2);
}

#[test]
fn wrong_qrc_metadata_and_impossible_times_fall_back_to_line_timing() {
    let qrc = r#"<Lyric_1 LyricContent="[ti:New Morning (Remix)]
[ar:Luna]
[0,2000]Hi(0,500)
[2400,1600]Bye(2400,800)
"/>"#;
    assert!(better::decode(&query(), "qq", qrc).is_none());
    assert!(better::decode(&query(), "kugou", "[00:12]One\n[99:03]Two").is_none());
    let text=providers::lookup(&query(),false,|url|match url.path(){
        "/api/get"=>data(json!({"artistName":"Luna","trackName":"New Morning","duration":200,"plainLyrics":"Unsynced"})),
        "/api/search"=>Ok(None),
        "/qq/getLyrics"=>data(json!({"provider":"qq","lyrics":qrc})),
        "/kugou/getLyrics"=>data(json!({"provider":"kugou","lyrics":"[00:01]One\n[00:02]Two"})),
        _=>unreachable!(),
    }).unwrap();
    assert!(Lyrics::parse(&text).synced);
}

#[test]
fn plain_fallback_escapes_path_segments_and_rejects_html() {
    let mut q = query();
    q.artist = "AC/DC".into();
    q.title = "A #b?c".into();
    let text = providers::lookup(&q, false, |url| {
        if url.host_str() == Some("api.lyrics.ovh") {
            assert_eq!(url.path(), "/v1/AC%2FDC/A%20%23b%3Fc");
            return data(json!({"lyrics":"First\nSecond"}));
        }
        Ok(None)
    })
    .unwrap();
    assert_eq!(text, "First\nSecond");
    assert!(
        providers::lookup(&q, false, |_| data(
            json!({"lyrics":"<html>\nError</html>"})
        ))
        .is_err()
    );
}

#[test]
#[ignore = "Explicit smoke test against public providers. Sends a single public track's metadata."]
fn smoke_provider_responses() {
    use reqwest::blocking::Client;
    let q = Query {
        title: "Yellow".into(),
        artist: "Coldplay".into(),
        album: "Parachutes".into(),
        seconds: 267,
    };
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .user_agent(concat!(
            "Lilt v",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/sansnow/lilt)"
        ))
        .build()
        .unwrap();
    for service in [
        "/api/get",
        "/qq/getLyrics",
        "/kugou/getLyrics",
        "/v1/Coldplay/Yellow",
    ] {
        let text = providers::lookup(&q, false, |url| {
            if url.path() != service {
                return Ok(None);
            }
            let response = client.get(url).send()?.error_for_status()?;
            Ok(Some(response.bytes()?.to_vec()))
        })
        .unwrap_or_else(|err| panic!("{service}: {err}"));
        let l = Lyrics::parse(&text);
        assert_eq!(l.synced, service != "/v1/Coldplay/Yellow");
        assert!(l.lines.len() > 5);
        println!("{service}: {} lines, synced={}", l.lines.len(), l.synced);
    }
}

#[test]
fn second_timed_service_is_tried_after_a_network_failure() {
    let text = providers::lookup(&query(), false, |url| match url.path() {
        "/api/get" | "/api/search" => Ok(None),
        "/qq/getLyrics" => anyhow::bail!("unavailable"),
        "/kugou/getLyrics" => data(json!({"lyrics":"[00:01]A\n[00:02]B"})),
        _ => unreachable!(),
    })
    .unwrap();
    assert!(Lyrics::parse(&text).synced);
}
