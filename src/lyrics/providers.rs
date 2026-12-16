//! Sequential requests respect LRCLIB's rate limits. Only a missed timed
//! match sends metadata to another service. No path or audio data is sent.
use super::{
    Lyrics, Query, Record, better,
    matching::{lead, title},
};
use anyhow::{Result, bail, ensure};
use reqwest::{StatusCode, blocking::Client};
use serde::Deserialize;
use std::{
    io::Read,
    time::{Duration, Instant},
};
use url::Url;

pub(super) fn fetch(query: &Query, upgrade: bool) -> Result<String> {
    let client = Client::builder()
        .user_agent(concat!(
            "Lilt v",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/sansnow/lilt)"
        ))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .build()?;
    let deadline = Instant::now() + Duration::from_secs(16);
    lookup(query, upgrade, |url| {
        let left = deadline.saturating_duration_since(Instant::now());
        ensure!(!left.is_zero(), "Lyrics lookup timed out");
        let response = client
            .get(url)
            .timeout(left.min(Duration::from_secs(5)))
            .send()?;
        match response.status() {
            StatusCode::NOT_FOUND => return Ok(None),
            status if !status.is_success() => bail!("Lyrics provider returned {status}"),
            _ => {}
        }
        const LIMIT: u64 = 4 * 1024 * 1024;
        let mut bytes = Vec::new();
        response.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT, "Lyrics response was too large");
        Ok(Some(bytes))
    })
}

#[derive(Deserialize)]
struct Response {
    lyrics: String,
}

type Request<'a> = dyn FnMut(Url) -> Result<Option<Vec<u8>>> + 'a;

fn lrclib(
    query: &Query,
    send: &mut Request<'_>,
    plain: &mut Option<String>,
    instrumental: &mut bool,
) -> Result<Option<String>> {
    let exact = "https://lrclib.net/api/get";
    let search = "https://lrclib.net/api/search";
    let mut requests = vec![];
    if !query.artist.is_empty() {
        let mut url = Url::parse_with_params(
            exact,
            [("artist_name", &query.artist), ("track_name", &query.title)],
        )?;
        if !query.album.is_empty() {
            url.query_pairs_mut()
                .append_pair("album_name", &query.album);
        }
        if (1..=3600).contains(&query.seconds) {
            url.query_pairs_mut()
                .append_pair("duration", &query.seconds.to_string());
        }
        requests.push(url);
        requests.push(Url::parse_with_params(
            search,
            [
                ("track_name", title(&query.title)),
                ("artist_name", lead(&query.artist)),
            ],
        )?);
    }
    // Uploader credits and accent differences can foil a structured search.
    // Apply the same identity and duration checks to all title-only results.
    requests.push(Url::parse_with_params(
        search,
        [("track_name", title(&query.title))],
    )?);
    for url in requests {
        let Some(body) = send(url)? else { continue };
        let mut hits = match serde_json::from_slice::<serde_json::Value>(&body) {
            Ok(serde_json::Value::Array(items)) => items
                .into_iter()
                .filter_map(|v| serde_json::from_value::<Record>(v).ok())
                .collect(),
            Ok(item) => serde_json::from_value::<Record>(item)
                .into_iter()
                .collect::<Vec<_>>(),
            Err(_) => continue,
        };
        hits.retain(|r| query.matches(r));
        if query.ambiguous(&hits) {
            bail!("Several artists match · Try :lyrics Artist - Title");
        }
        hits.sort_by_cached_key(|hit| query.rank(hit));
        for hit in hits {
            let delta = query.difference(&hit);
            if hit.instrumental {
                *instrumental |= delta <= 2.;
                continue;
            }
            let Some(text) = hit.text() else {
                continue;
            };
            let lyrics = Lyrics::parse(&text);
            if !lyrics.lines.iter().any(|(_, line)| !line.is_empty()) {
                continue;
            }
            if lyrics.synced && delta <= 3. {
                return Ok(Some(text));
            }
            if plain.is_none() {
                *plain = Some(if lyrics.synced {
                    lyrics
                        .lines
                        .into_iter()
                        .map(|(_, s)| s)
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    text
                });
            }
        }
    }
    Ok(None)
}

fn better_lyrics(query: &Query, send: &mut Request<'_>) -> Result<Option<String>> {
    let mut failure = None;
    for provider in ["qq", "kugou"] {
        let url = Url::parse_with_params(
            &format!("https://api.betterlyrics.org/{provider}/getLyrics"),
            [
                ("s", title(&query.title)),
                ("a", query.artist.as_str()),
                ("al", &query.album),
                ("d", &query.seconds.to_string()),
            ],
        )?;
        let bytes = match send(url) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(error) => {
                failure = Some(error);
                continue;
            }
        };
        if let Ok(response) = serde_json::from_slice::<Response>(&bytes)
            && let Some(text) = better::decode(query, provider, &response.lyrics)
        {
            return Ok(Some(text));
        }
    }
    failure.map_or(Ok(None), Err)
}

fn ovh(query: &Query, send: &mut Request<'_>) -> Result<Option<String>> {
    let mut url = Url::parse("https://api.lyrics.ovh/v1")?;
    url.path_segments_mut()
        .unwrap()
        .extend([query.artist.as_str(), title(&query.title)]);
    let Some(bytes) = send(url)? else {
        return Ok(None);
    };
    let body = serde_json::from_slice::<Response>(&bytes)?.lyrics;
    let text = body.trim();
    if text.starts_with('<') || text.lines().filter(|l| !l.trim().is_empty()).count() < 2 {
        return Ok(None);
    }
    Ok(Some(text.to_owned()))
}

pub(super) fn lookup(
    query: &Query,
    upgrade: bool,
    mut send: impl FnMut(Url) -> Result<Option<Vec<u8>>>,
) -> Result<String> {
    ensure!(
        !query.title.is_empty() && (!query.artist.is_empty() || query.seconds > 0),
        "Try :lyrics Artist - Title"
    );
    let mut plain = None;
    let mut instrumental = false;
    let mut offline = false;
    match lrclib(query, &mut send, &mut plain, &mut instrumental) {
        Ok(Some(text)) => return Ok(text),
        Err(error) if query.artist.is_empty() => return Err(error),
        Err(_) => offline = true,
        Ok(None) => {}
    }
    if instrumental && plain.is_none() {
        bail!("This recording is marked as instrumental");
    }
    if !query.artist.is_empty() {
        match better_lyrics(query, &mut send) {
            Ok(Some(text)) => return Ok(text),
            Err(_) => offline = true,
            Ok(None) => {}
        }
        if !upgrade && plain.is_none() {
            match ovh(query, &mut send) {
                Ok(Some(text)) => return Ok(text),
                Err(_) => offline = true,
                Ok(None) => {}
            }
        }
    }
    if !upgrade && let Some(text) = plain {
        return Ok(text);
    }
    if offline {
        bail!("Lyrics service unavailable · Retry or check your connection");
    }
    if upgrade {
        bail!("No synced match · Existing lyrics kept");
    }
    bail!("No match · Try :lyrics Artist - Title")
}
