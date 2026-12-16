//! Only the public watch link and display metadata belong in a queue.
//! Resolve a fresh, short-lived audio URL on demand and pass it to mpv over IPC.
use super::{Entry, Process, command, valid_id};
use anyhow::{Result, ensure};
use std::path::Path;
use url::Url;

const WATCH: &str = "https://www.youtube.com/watch?v=";

pub fn video_id(path: &Path) -> Option<&str> {
    let id = path.to_str()?.strip_prefix(WATCH)?;
    (id.len() == 11 && valid_id(id)).then_some(id)
}

pub struct Resolver {
    process: Process,
    audio: Option<String>,
    pub id: String,
    // A search result is inserted only on success. For an existing queue
    // item the cursor, pause state and initial seek are already set.
    pub selection: Option<Entry>,
    pub paused: bool,
    // The previous song can finish while a chosen result is still opening.
    pub advance_on_cancel: bool,
}

impl Resolver {
    pub fn new(id: &str, selection: Option<Entry>, paused: bool) -> Result<Self> {
        ensure!(id.len() == 11 && valid_id(id), "Invalid YouTube song");
        let process = Process::spawn(command().args([
            "--no-playlist",
            "--skip-download",
            // Test the selected format before handing its URL to mpv. A
            // listed stream can be unavailable even when search succeeds.
            "--check-formats",
            "--get-url",
            "-f",
            "bestaudio[protocol=https]/best[protocol=https]",
            "--",
            &format!("{WATCH}{id}"),
        ]))?;
        Ok(Self {
            process,
            id: id.into(),
            selection,
            paused,
            audio: None,
            advance_on_cancel: false,
        })
    }

    pub fn poll(&mut self) -> Option<Result<String, String>> {
        let result = self.process.poll(35, |line| {
            if let Ok(url) = Url::parse(line)
                && url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|host| host.ends_with(".googlevideo.com"))
                && url.username().is_empty()
                && url.password().is_none()
            {
                self.audio = Some(url.into());
            }
        })?;
        Some(result.and_then(|_| {
            self.audio
                .take()
                .ok_or_else(|| "No playable audio stream".into())
        }))
    }
}
