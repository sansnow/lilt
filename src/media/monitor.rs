//! Read only the default sink's monitor. Never fall back to a microphone.
use super::signal::{Analysis, Analyzer, RATE, Samples};
#[cfg(unix)]
use rustix::fs::{OFlags, fcntl_setfl};
use std::{
    io::{self, Read},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub struct Monitor {
    child: Child,
    analyzer: Analyzer,
    bytes: Samples,
    filled: usize,
    latest: Option<(Instant, Analysis)>,
}

impl Monitor {
    pub fn start() -> io::Result<Self> {
        let mut cmd = Command::new("parec");
        cmd.args([
            "--device=@DEFAULT_MONITOR@",
            "--raw",
            "--format=float32le",
            "--channels=1",
            &format!("--rate={RATE}"),
            "--latency-msec=30",
            "--process-time-msec=10",
            "--client-name=Lilt",
            "--stream-name=Lilt visualizer",
        ]);
        Self::spawn(cmd)
    }

    fn spawn(mut cmd: Command) -> io::Result<Self> {
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let monitor = Self {
            child,
            analyzer: Analyzer::new(),
            bytes: [0; size_of::<Samples>()],
            filled: 0,
            latest: None,
        };
        #[cfg(unix)]
        fcntl_setfl(monitor.child.stdout.as_ref().unwrap(), OFlags::NONBLOCK)?;
        Ok(monitor)
    }

    pub fn poll(&mut self) -> io::Result<()> {
        let stream = self.child.stdout.as_mut().unwrap();
        // Drain the pipe each refresh and keep only the newest measurement.
        for _ in 0..32 {
            #[cfg(windows)]
            if !crate::windows::readable(stream)? {
                break;
            }
            match stream.read(&mut self.bytes[self.filled..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.filled += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
            if self.filled == self.bytes.len() {
                self.latest = Some((Instant::now(), self.analyzer.push(&self.bytes)));
                self.filled = 0;
            }
        }
        Ok(())
    }

    pub fn frame(&self) -> Option<&Analysis> {
        self.latest
            .as_ref()
            .filter(|(when, _)| when.elapsed() < Duration::from_millis(150))
            .map(|(_, frame)| frame)
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
