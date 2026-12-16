//! Discord Rich Presence via local IPC. Only the worker owns a socket.
//! https://docs.discord.com/developers/topics/rpc
use crate::app::App;
use anyhow::{Result, bail};
use serde_json::{Value, json};
#[cfg(unix)]
use std::{
    env,
    os::unix::{fs::MetadataExt, net::UnixStream},
};
#[cfg(unix)]
type Socket = UnixStream;
#[cfg(windows)]
type Socket = std::fs::File;
use std::{
    io::{self, Read, Write},
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub fn valid_id(id: &str) -> bool {
    (17..=20).contains(&id.len())
        && !id.starts_with('0')
        && id.bytes().all(|c| c.is_ascii_digit())
        && id.parse::<u64>().is_ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Status {
    #[default]
    Off,
    Idle,
    Waiting,
    Live,
    Rejected,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Idle => "Ready when playing",
            Self::Waiting => "Waiting for Discord",
            Self::Live => "Connected",
            Self::Rejected => "Unavailable",
        }
    }
}

#[derive(Clone, Debug)]
struct Listening {
    client: String,
    title: String,
    artist: String,
    album: String,
    video: Option<String>,
    start: u64,
    duration: u64,
}

fn field(s: &str) -> String {
    let mut value: String = s.trim().chars().take(128).collect();
    if value.chars().count() < 2 {
        value.push_str(" ♪");
    }
    value
}

impl Listening {
    fn snapshot(app: &App) -> Option<Self> {
        let client = app.discord_id()?;
        if !app.player.active || app.player.paused || !app.db.discord_enabled {
            return None;
        }
        let path = app.db.current_path()?;
        let track = app.db.track(path)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs_f64();
        Some(Self {
            client: client.to_owned(),
            title: field(&track.title),
            artist: field(&track.artist),
            album: field(&track.album),
            video: app
                .db
                .jobs
                .iter()
                .find(|j| j.path() == Some(path))
                .and_then(|j| j.entry.thumbnail_id())
                .or_else(|| crate::online::video_id(path))
                .filter(|id| id.len() == 11 && crate::online::valid_id(id))
                .map(str::to_owned),
            start: (now - app.db.position).round() as u64,
            duration: track.seconds.round() as u64,
        })
    }
    fn same(&self, other: &Self) -> bool {
        self.client == other.client
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.video == other.video
            && self.duration == other.duration
            && self.start.abs_diff(other.start) <= 1
    }
    fn activity(&self) -> Value {
        let mut data = json!({
            "type": 2, "details": self.title, "state":self.artist,
            "timestamps":{"start":self.start}
        });
        if self.duration > 0 {
            data["timestamps"]["end"] = json!(self.start.saturating_add(self.duration));
        }
        if let Some(id) = &self.video {
            data["assets"] = json!({"large_image":format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),"large_text":self.album});
        }
        data
    }
}

#[cfg(windows)]
fn endpoints() -> Vec<PathBuf> {
    (0..10)
        .map(|n| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{n}")))
        .collect()
}

#[cfg(unix)]
fn endpoints() -> Vec<PathBuf> {
    let mut roots = vec![];
    if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        roots.push(runtime.clone());
        for id in [
            "dev.vencord.Vesktop",
            "com.discordapp.Discord",
            "com.discordapp.DiscordCanary",
            "io.github.equicord.equibop",
        ] {
            roots.push(runtime.join("app").join(id));
            roots.push(runtime.join(".flatpak").join(id).join("xdg-run"));
        }
    }
    for key in ["TMPDIR", "TMP", "TEMP"] {
        if let Some(dir) = env::var_os(key) {
            roots.push(PathBuf::from(dir));
        }
    }
    roots.push(PathBuf::from("/tmp"));
    roots
        .into_iter()
        .filter(|root| root.is_absolute())
        .flat_map(|root| (0..10).map(move |n| root.join(format!("discord-ipc-{n}"))))
        .collect()
}

struct Session {
    socket: Socket,
    bytes: Vec<u8>,
    ready: bool,
    nonce: u64,
    waiting: Option<Instant>,
}

#[cfg(unix)]
fn connect_socket(path: &std::path::Path) -> io::Result<Socket> {
    use rustix::net::{self, AddressFamily, SocketAddrUnix, SocketType};
    // Only trust our own sockets, even in shared /tmp.
    if path.metadata()?.uid() != rustix::process::getuid().as_raw() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let address = SocketAddrUnix::new(path)?;
    // A full accept queue must not delay shutdown. Darwin sets both flags
    // after creating the socket instead of passing them to socket(2).
    #[cfg(target_vendor = "apple")]
    let socket = {
        let fd = net::socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
        let socket = UnixStream::from(fd);
        socket.set_nonblocking(true)?;
        socket
    };
    #[cfg(not(target_vendor = "apple"))]
    let socket = UnixStream::from(net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        net::SocketFlags::CLOEXEC | net::SocketFlags::NONBLOCK,
        None,
    )?);
    net::connect(&socket, &address)?;
    Ok(socket)
}

impl Session {
    fn connect(paths: &[PathBuf], client: &str) -> io::Result<Self> {
        #[cfg(windows)]
        use crate::windows::open_pipe as connect_socket;
        let socket = paths
            .iter()
            .find_map(|path| connect_socket(path).ok())
            .ok_or(io::ErrorKind::NotConnected)?;
        let mut session = Self {
            socket,
            bytes: Vec::new(),
            ready: false,
            nonce: 0,
            waiting: Some(Instant::now()),
        };
        session.write(0, &serde_json::to_vec(&json!({"v":1,"client_id":client}))?)?;
        Ok(session)
    }

    fn write(&mut self, op: u32, payload: &[u8]) -> io::Result<()> {
        let mut frame = Vec::with_capacity(payload.len() + 8);
        frame.extend(op.to_le_bytes());
        frame.extend((payload.len() as u32).to_le_bytes());
        frame.extend(payload);
        self.socket.write_all(&frame)
    }

    fn publish(&mut self, activity: Value) -> io::Result<()> {
        self.nonce += 1;
        let packet = json!({"cmd":"SET_ACTIVITY","args":{"pid":std::process::id(),"activity":activity},"nonce":self.nonce.to_string()});
        self.waiting = Some(Instant::now());
        self.write(1, &serde_json::to_vec(&packet)?)
    }

    fn poll(&mut self) -> io::Result<()> {
        if self
            .waiting
            .is_some_and(|t| t.elapsed() > Duration::from_secs(8))
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut buf = [0u8; 8192];
        for _ in 0..16 {
            #[cfg(windows)]
            if !crate::windows::readable(&self.socket)? {
                break;
            }
            match self.socket.read(&mut buf) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
            while self.bytes.len() >= 8 {
                let op = u32::from_le_bytes(self.bytes[0..4].try_into().unwrap());
                let len = u32::from_le_bytes(self.bytes[4..8].try_into().unwrap()) as usize;
                if len > 1024 * 1024 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                if self.bytes.len() < 8 + len {
                    break;
                }
                let data = self.bytes[8..8 + len].to_vec();
                self.bytes.drain(..8 + len);
                match op {
                    1 => {
                        let packet: Value = serde_json::from_slice(&data)?;
                        if packet["evt"] == "ERROR" {
                            return Err(io::ErrorKind::PermissionDenied.into());
                        }
                        if packet["evt"] == "READY" {
                            self.ready = true;
                            self.waiting = None;
                        } else if packet["cmd"] == "SET_ACTIVITY"
                            && packet["nonce"].as_str().and_then(|n| n.parse().ok())
                                == Some(self.nonce)
                        {
                            self.waiting = None;
                        }
                    }
                    2 => return Err(io::ErrorKind::PermissionDenied.into()),
                    3 => self.write(4, &data)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.ready && self.nonce > 0 {
            let _ = self.publish(Value::Null);
        }
    }
}

pub struct Discord {
    tx: Option<Sender<Option<Listening>>>,
    status: Receiver<Status>,
    worker: Option<thread::JoinHandle<()>>,
    previous: Option<Listening>,
    next: Instant,
}

impl Discord {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let (status, updates) = mpsc::channel();
        let worker = thread::spawn(move || run(rx, status, endpoints()));
        Self {
            tx: Some(tx),
            status: updates,
            worker: Some(worker),
            previous: None,
            next: Instant::now(),
        }
    }

    pub fn update(&mut self, app: &mut App) {
        for status in self.status.try_iter() {
            app.discord_status = status;
        }
        let enabled = app.discord_id().is_some() && app.db.discord_enabled;
        let playing = enabled && app.player.active && !app.player.paused;
        if !playing {
            app.discord_status = if enabled { Status::Idle } else { Status::Off };
        } else if self.previous.is_some() && Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + Duration::from_millis(250);
        let wanted = Listening::snapshot(app);
        match (&self.previous, &wanted) {
            (None, None) => return,
            (Some(a), Some(b)) if a.same(b) => return,
            (None, Some(_)) => app.discord_status = Status::Waiting,
            _ => {}
        }
        let _ = self.tx.as_ref().unwrap().send(wanted.clone());
        self.previous = wanted;
    }
}

impl Drop for Discord {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(rx: Receiver<Option<Listening>>, status: Sender<Status>, paths: Vec<PathBuf>) {
    let mut session: Option<Session> = None;
    let mut desired: Option<Listening> = None;
    let mut retry = Instant::now();
    let mut publish_at = retry;
    let mut dirty = false;
    let mut last = Status::Off;
    loop {
        let wait = if desired.is_none() {
            Duration::from_secs(60)
        } else {
            Duration::from_millis(100)
        };
        match rx.recv_timeout(wait) {
            Ok(mut next) => {
                for latest in rx.try_iter() {
                    next = latest;
                }
                if desired.as_ref().map(|d| &d.client) != next.as_ref().map(|d| &d.client) {
                    session = None;
                    retry = Instant::now();
                    publish_at = retry;
                    last = Status::Off;
                }
                desired = next;
                dirty = true;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let Some(wanted) = &desired else { continue };
        if Instant::now() < retry {
            continue;
        }
        let result = (|| -> io::Result<Status> {
            if session.is_none() {
                session = Some(Session::connect(&paths, &wanted.client)?);
                dirty = true;
            }
            let s = session.as_mut().unwrap();
            s.poll()?;
            if s.ready && dirty && s.waiting.is_none() && Instant::now() >= publish_at {
                s.publish(wanted.activity())?;
                publish_at = Instant::now() + Duration::from_secs(2);
                dirty = false;
            }
            Ok(if s.ready && s.nonce > 0 && s.waiting.is_none() {
                Status::Live
            } else {
                Status::Waiting
            })
        })();
        let current = result.unwrap_or_else(|err| {
            session = None;
            let rejected = err.kind() == io::ErrorKind::PermissionDenied;
            retry = Instant::now() + Duration::from_secs(if rejected { 30 } else { 4 });
            if rejected {
                Status::Rejected
            } else {
                Status::Waiting
            }
        });
        if last != current {
            last = current;
            let _ = status.send(current);
        }
    }
}

impl App {
    pub fn discord_command(&mut self, value: &str) -> Result<()> {
        let enabled = match value.trim() {
            "off" => false,
            "on" => true,
            "toggle" => !self.db.discord_enabled,
            "" => {
                self.message(format!(
                    "Discord · {}    C  Toggle",
                    self.discord_status.label()
                ));
                return Ok(());
            }
            _ => bail!("Use :discord on or :discord off"),
        };
        if enabled && self.discord_id().is_none() {
            self.message("Discord sharing unavailable in this build");
            return Ok(());
        }
        self.db.discord_enabled = enabled;
        self.dirty = true;
        self.message(if enabled {
            "Discord sharing on"
        } else {
            "Discord sharing off"
        });
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn read(socket: &mut UnixStream, opcode: u32) -> Value {
        let mut header = [0; 8];
        socket.read_exact(&mut header).unwrap();
        assert_eq!(header[..4], opcode.to_le_bytes());
        let size = u32::from_le_bytes(header[4..].try_into().unwrap());
        assert!(size < 8192);
        let mut data = vec![0; size as usize];
        socket.read_exact(&mut data).unwrap();
        serde_json::from_slice(&data).unwrap()
    }

    fn reply(socket: &mut UnixStream, opcode: u32, data: Value) {
        let body = serde_json::to_vec(&data).unwrap();
        socket.write_all(&opcode.to_le_bytes()).unwrap();
        socket
            .write_all(&(body.len() as u32).to_le_bytes())
            .unwrap();
        socket.write_all(&body).unwrap();
    }

    #[test]
    fn ipc_handshake_ping_listening_seek_and_clear() {
        // Only this test socket is passed to the worker, even on a live desktop.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("discord-ipc-0");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (tx, rx) = mpsc::channel();
        let (status, events) = mpsc::channel();
        let worker = thread::spawn(move || run(rx, status, vec![path]));
        let mut song = Listening {
            client: "123456789012345678".into(),
            title: "Skylight".into(),
            artist: "Blue".into(),
            album: "Morning".into(),
            video: Some("abcd1234567".into()),
            start: 1000,
            duration: 240,
        };
        let timeout = Duration::from_secs(5);
        tx.send(Some(song.clone())).unwrap();
        assert_eq!(events.recv_timeout(timeout).unwrap(), Status::Waiting);
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(timeout)).unwrap();
        assert_eq!(read(&mut socket, 0), json!({"v":1,"client_id":song.client}));
        reply(&mut socket, 3, json!({"test":42}));
        reply(&mut socket, 1, json!({"evt":"READY","cmd":"DISPATCH"}));
        assert_eq!(read(&mut socket, 4), json!({"test":42}));
        let first = read(&mut socket, 1);
        assert_eq!(first["cmd"], "SET_ACTIVITY");
        assert_eq!(first["args"]["pid"], std::process::id());
        assert_eq!(
            first["args"]["activity"],
            json!({
                "type":2, "details":"Skylight", "state":"Blue",
                "timestamps":{"start":1000, "end":1240},
                "assets":{"large_image":"https://i.ytimg.com/vi/abcd1234567/hqdefault.jpg","large_text":"Morning"}
            })
        );
        reply(
            &mut socket,
            1,
            json!({"cmd":"SET_ACTIVITY","nonce":first["nonce"]}),
        );
        assert_eq!(events.recv_timeout(timeout).unwrap(), Status::Live);
        song.start -= 30;
        tx.send(Some(song)).unwrap();
        let seek = read(&mut socket, 1);
        assert_ne!(first["nonce"], seek["nonce"]);
        assert_eq!(seek["args"]["activity"]["timestamps"]["end"], 1210);
        tx.send(None).unwrap();
        let clear = read(&mut socket, 1);
        assert_eq!(clear["args"].get("activity"), Some(&Value::Null));
        drop(tx);
        worker.join().unwrap();
    }

    #[test]
    fn only_active_opted_in_playback_is_shared() {
        let mut app = App::new(Default::default()).unwrap();
        let path = PathBuf::from("/private/example.wav");
        let track = app.db.tracks.entry(path.clone()).or_default();
        track.title = "Dawn".into();
        track.artist = "Blue".into();
        app.db.queue.push(path);
        app.db.current = Some(0);
        app.player.active = true;
        app.player.paused = false;
        assert!(Listening::snapshot(&app).is_none());
        app.settings.discord_client_id = Some("123456789012345678".into());
        app.discord_command("toggle").unwrap();
        let payload = Listening::snapshot(&app).unwrap().activity();
        assert!(payload.get("assets").is_none());
        assert!(!payload.to_string().contains("/private"));
        app.player.paused = true;
        assert!(Listening::snapshot(&app).is_none());
        app.player.paused = false;
        app.discord_command("off").unwrap();
        assert!(Listening::snapshot(&app).is_none());
        app.discord_command("on").unwrap();
        app.player.active = false;
        assert!(Listening::snapshot(&app).is_none());
    }
}
