mod meter;
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
#[cfg(windows)]
use std::fs::File as Socket;
use std::time::{Duration, Instant};
#[cfg(unix)]
use std::{
    net::Shutdown,
    os::{fd::OwnedFd, unix::net::UnixStream as Socket},
};

#[derive(Debug)]
pub enum Event {
    Position(f64),
    Duration(f64),
    End,
    Failed(String),
    Disconnected,
}

pub struct Player {
    child: Child,
    meter: meter::Meter,
    socket: Socket,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
    legacy_load: bool,
    messages: Receiver<Value>,
    generation: u64,
    loading: bool,
    ready: bool,
    pending_seek: Option<f64>,
    pub active: bool,
    pub paused: bool,
    pub muted: bool,
}

#[cfg(windows)]
fn connect_mpv(child: &mut Child, path: &Path) -> Result<Socket> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            bail!("mpv exited during startup ({status})");
        }
        match crate::windows::open_pipe(path) {
            Ok(pipe) => return Ok(pipe),
            Err(e) if start.elapsed() > Duration::from_secs(8) => {
                return Err(e).context("Could not connect to mpv");
            }
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn legacy_loadfile(version: &str) -> bool {
    version.split_whitespace().any(|part| {
        part.trim_start_matches('v')
            .strip_prefix("0.")
            .and_then(|s| s.split('.').next()?.parse::<u32>().ok())
            .is_some_and(|minor| minor < 38)
    })
}

impl Player {
    pub fn new(volume: u8) -> Result<Self> {
        let mut cmd = crate::runtime::tool("mpv");
        #[cfg(unix)]
        let socket = {
            // A private duplex pipe on stdin. mpv exits on disconnect.
            let (socket, child_fd) = Socket::pair()?;
            cmd.arg("--input-ipc-client=fd://0")
                .stdin(OwnedFd::from(child_fd));
            socket
        };
        #[cfg(windows)]
        let path = {
            let path = format!(r"\\.\pipe\lilt-{:032x}", rand::random::<u128>());
            cmd.arg(format!("--input-ipc-server={path}"))
                .stdin(Stdio::null());
            path
        };
        cmd.args([
            "--no-config",
            "--idle=yes",
            "--no-video",
            "--no-terminal",
            "--audio-display=no",
            "--no-ytdl",
            "--load-scripts=no",
            "--replaygain=track",
            "--audio-client-name=Lilt",
        ])
        .arg(format!("--volume={volume}"));
        if cfg!(test) {
            cmd.arg("--ao=null");
        } else if let Ok(ao) = std::env::var("LILT_AO") {
            cmd.arg(format!("--ao={ao}"));
        }
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Unable to start mpv. Install mpv to play music")?;
        #[cfg(windows)]
        let job = Some(crate::windows::child_job(&mut child)?);
        #[cfg(windows)]
        let socket = connect_mpv(&mut child, Path::new(&path))?;
        let read = socket.try_clone()?;
        #[cfg(windows)]
        let read = crate::windows::Reader(read);
        let (tx, messages) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(read).lines().map_while(Result::ok) {
                if let Ok(message) = serde_json::from_str(&line)
                    && tx.send(message).is_err()
                {
                    return;
                }
            }
            let _ = tx.send(Value::Null);
        });
        let mut player = Self {
            meter: meter::Meter::new(child.stdout.take().unwrap()),
            child,
            socket,
            #[cfg(windows)]
            job,
            legacy_load: false,
            messages,
            generation: 0,
            loading: false,
            ready: false,
            pending_seek: None,
            active: false,
            paused: false,
            muted: false,
        };
        // mpv 0.38 added an insertion index before loadfile options. Older
        // releases are still shipped by some long-term-support distributions.
        player.send(json!(["get_property", "mpv-version"]))?;
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let message = player
                .messages
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .context("No response from mpv during startup")?;
            if message.is_null() {
                bail!("mpv closed during startup. Check your mpv installation");
            }
            if let Some(version) = message["data"].as_str() {
                player.legacy_load = legacy_loadfile(version);
                break;
            }
            if message.get("error").is_some() {
                break;
            }
        }
        player.send(json!(["observe_property", 1, "time-pos"]))?;
        player.send(json!(["observe_property", 2, "duration"]))?;
        Ok(player)
    }

    fn send(&mut self, command: Value) -> Result<()> {
        writeln!(self.socket, "{}", json!({"command": command}))?;
        Ok(())
    }

    pub fn play(&mut self, path: &Path, start: f64, paused: bool) -> Result<()> {
        self.load(path, start, paused, false)
    }

    pub fn stream(&mut self, url: &str, start: f64, paused: bool) -> Result<()> {
        self.load(Path::new(url), start, paused, true)
    }

    pub fn frame(&self, position: f64) -> Option<&crate::media::Analysis> {
        self.meter.frame(position)
    }

    fn load(&mut self, path: &Path, start: f64, paused: bool, stream: bool) -> Result<()> {
        self.meter.clear();
        let mut options = json!({"start":format!("{start:.3}")});
        if stream {
            options["af"] = json!(meter::FILTER);
            options["cache-on-disk"] = json!("no");
            options["network-timeout"] = json!("14");
        }
        self.generation += 1;
        let command = if self.legacy_load {
            json!(["loadfile", path, "replace", options])
        } else {
            json!(["loadfile", path, "replace", -1, options])
        };
        let message = json!({
            "command": command,
            "request_id": self.generation
        });
        self.set_pause(paused)?;
        writeln!(self.socket, "{message}")?;
        self.ready = false;
        self.pending_seek = None;
        self.loading = true;
        self.active = true;
        Ok(())
    }

    pub fn set_pause(&mut self, paused: bool) -> Result<()> {
        self.send(json!(["set_property", "pause", paused]))?;
        self.paused = paused;
        Ok(())
    }

    pub fn set_volume(&mut self, volume: u8) -> Result<()> {
        self.send(json!(["set_property", "volume", volume]))
    }

    pub fn mute(&mut self) -> Result<()> {
        self.send(json!(["set_property", "mute", !self.muted]))?;
        self.muted = !self.muted;
        Ok(())
    }

    pub fn seek(&mut self, seconds: f64) -> Result<()> {
        if !self.ready {
            self.pending_seek = Some(seconds);
            return Ok(());
        }
        self.send(json!(["seek", seconds, "absolute+exact"]))
    }

    pub fn stop(&mut self) -> Result<()> {
        self.active = false;
        self.loading = false;
        self.paused = false;
        self.send(json!(["stop"]))
    }

    pub fn poll(&mut self) -> Option<Event> {
        self.meter.poll();
        while let Ok(msg) = self.messages.try_recv() {
            if msg.is_null() {
                return Some(Event::Disconnected);
            }
            if !self.active {
                continue;
            }
            // Ignore delayed events from the previous file after rapid skips.
            if self.loading {
                if msg["request_id"].as_u64() == Some(self.generation) {
                    self.loading = false;
                    if msg["error"] != "success" {
                        self.active = false;
                        return Some(Event::Failed(msg["error"].to_string()));
                    }
                }
                continue;
            }
            match msg["event"].as_str() {
                Some("file-loaded") => {
                    self.ready = true;
                    if let Some(time) = self.pending_seek.take()
                        && self.seek(time).is_err()
                    {
                        return Some(Event::Disconnected);
                    }
                }
                Some("property-change") => {
                    if let Some(v) = msg["data"].as_f64() {
                        match msg["name"].as_str() {
                            Some("time-pos") => return Some(Event::Position(v.max(0.))),
                            Some("duration") => return Some(Event::Duration(v)),
                            _ => {}
                        }
                    }
                }
                Some("end-file") => match msg["reason"].as_str() {
                    Some("eof") => {
                        self.active = false;
                        return Some(Event::End);
                    }
                    Some("error") => {
                        self.active = false;
                        return Some(Event::Failed(
                            msg["file_error"].as_str().unwrap_or("Audio error").into(),
                        ));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        None
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.send(json!(["quit"]));
        #[cfg(unix)]
        let _ = self.socket.shutdown(Shutdown::Both);
        #[cfg(windows)]
        drop(self.job.take());
        let _ = self.child.wait();
    }
}

#[test]
fn loadfile_syntax_matches_mpv_version() {
    assert!(legacy_loadfile("mpv 0.35.1"));
    assert!(!legacy_loadfile("mpv v0.38.0"));
    assert!(!legacy_loadfile("mpv v0.41.0-123-gabc"));
    assert!(!legacy_loadfile("mpv UNKNOWN"));
}
