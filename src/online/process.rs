//! Nonblocking yt-dlp IPC. Each call owns its own process group, including FFmpeg.
use crate::library::clean;
use anyhow::{Context, Result};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

pub fn command() -> Command {
    let mut c = crate::runtime::tool("yt-dlp");
    c.args([
        "--ignore-config",
        "--no-color",
        "--no-warnings",
        "--socket-timeout",
        "12",
        "--extractor-retries",
        "2",
        "--js-runtimes",
        "node",
        "--encoding",
        "utf-8",
    ])
    .env("PYTHONUNBUFFERED", "1");
    c
}

pub struct Process {
    child: Child,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
    lines: Receiver<(bool, String)>,
    last: Instant,
    error: Option<String>,
    finished: bool,
}

fn reader(pipe: impl Read + Send + 'static, err: bool, tx: SyncSender<(bool, String)>) {
    thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            if tx.send((err, line)).is_err() {
                break;
            }
        }
    });
}

impl Process {
    pub fn spawn(cmd: &mut Command) -> Result<Self> {
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Cannot start yt-dlp. Install yt-dlp and FFmpeg")?;
        #[cfg(windows)]
        let job = Some(crate::windows::child_job(&mut child)?);
        let (tx, lines) = mpsc::sync_channel(256);
        reader(child.stdout.take().unwrap(), false, tx.clone());
        reader(child.stderr.take().unwrap(), true, tx);
        Ok(Self {
            child,
            #[cfg(windows)]
            job,
            lines,
            last: Instant::now(),
            error: None,
            finished: false,
        })
    }

    // Drain a bounded number per frame so a large playlist cannot stall navigation.
    pub fn poll(
        &mut self,
        timeout: u64,
        mut output: impl FnMut(&str),
    ) -> Option<Result<(), String>> {
        for _ in 0..128 {
            match self.lines.try_recv() {
                Ok((err, line)) => {
                    self.last = Instant::now();
                    if err {
                        self.error = Some(
                            clean(line.trim_start_matches("ERROR: "))
                                .chars()
                                .take(500)
                                .collect(),
                        )
                    } else {
                        output(&line);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => match self.child.try_wait() {
                    Ok(Some(status)) => {
                        self.finished = true;
                        return Some(if status.success() {
                            Ok(())
                        } else {
                            Err(self
                                .error
                                .take()
                                .unwrap_or_else(|| format!("yt-dlp exited with {status}")))
                        });
                    }
                    Err(e) => return Some(Err(e.to_string())),
                    Ok(None) => break,
                },
            }
        }
        if self.last.elapsed() > Duration::from_secs(timeout) {
            return Some(Err("YouTube timed out. Check your network and retry".into()));
        }
        None
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.finished {
            // The child is unreaped and was spawned as its own group leader.
            #[cfg(unix)]
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            #[cfg(windows)]
            drop(self.job.take());
            let _ = self.child.wait();
        }
    }
}
