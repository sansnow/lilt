//! Optional desktop media controls. A terminal without a D-Bus session needs no daemon.
use crate::app::App;
use souvlaki::{
    MediaControlEvent as Control, MediaControls, MediaMetadata, MediaPlayback, MediaPosition,
    PlatformConfig, SeekDirection,
};
use std::{
    env,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

pub struct Desktop {
    controls: MediaControls,
    events: Receiver<Control>,
    track: Option<PathBuf>,
    playback: Option<MediaPlayback>,
    volume: Option<u8>,
}

impl Desktop {
    pub fn connect() -> Option<Self> {
        if env::var_os("LILT_NO_MPRIS").is_some() {
            return None;
        }
        #[cfg(target_os = "linux")]
        {
            let bus = env::var("DBUS_SESSION_BUS_ADDRESS").ok()?;
            if let Some(s) = bus.strip_prefix("unix:path=")
                && !std::path::Path::new(s.split(',').next()?).exists()
            {
                return None;
            }
        }
        #[cfg(windows)]
        // SAFETY: no arguments, and souvlaki only borrows the console HWND.
        let hwnd = unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() };
        #[cfg(windows)]
        if hwnd.is_null() {
            return None;
        }
        let mut controls = MediaControls::new(PlatformConfig {
            dbus_name: "lilt",
            display_name: "Lilt",
            #[cfg(windows)]
            hwnd: Some(hwnd),
            #[cfg(unix)]
            hwnd: None,
        })
        .ok()?;
        let (tx, events) = mpsc::channel();
        controls
            .attach(move |event| {
                let _ = tx.send(event);
            })
            .ok()?;
        Some(Self {
            controls,
            events,
            track: None,
            playback: None,
            volume: None,
        })
    }

    pub fn update(&mut self, app: &mut App) {
        for event in self.events.try_iter() {
            let playing = app.player.active && !app.player.paused;
            let result = match event {
                Control::Play if !playing => app.play_pause(),
                Control::Pause if playing => app.play_pause(),
                Control::Toggle => app.play_pause(),
                Control::Stop => app.stop(),
                Control::Previous => app.previous(),
                Control::Next => app.next(false),
                Control::SeekBy(direction, time) => {
                    let step = if direction == SeekDirection::Forward {
                        time.as_secs_f64()
                    } else {
                        -time.as_secs_f64()
                    };
                    app.seek(app.db.position + step)
                }
                Control::SetPosition(pos) => app.seek(pos.0.as_secs_f64()),
                Control::SetVolume(volume) => {
                    app.volume((volume.clamp(0., 1.) * 100.).round() as u8)
                }
                Control::Quit => {
                    app.quit = true;
                    Ok(())
                }
                _ => Ok(()),
            };
            if let Err(e) = result {
                app.message(e.to_string());
            }
        }

        if app.db.current_path() != self.track.as_ref() {
            self.track = app.db.current_path().cloned();
            let track = self.track.as_ref().and_then(|p| app.db.track(p));
            let metadata = track.map_or_else(MediaMetadata::default, |t| MediaMetadata {
                title: Some(&t.title),
                artist: Some(&t.artist),
                album: Some(&t.album),
                duration: Duration::try_from_secs_f64(t.seconds).ok(),
                cover_url: None,
            });
            let _ = self.controls.set_metadata(metadata);
        }
        let progress = Some(MediaPosition(Duration::from_secs(app.db.position as u64)));
        let state = if app.db.current.is_none() {
            MediaPlayback::Stopped
        } else if !app.player.active || app.player.paused {
            MediaPlayback::Paused { progress }
        } else {
            MediaPlayback::Playing { progress }
        };
        if self.playback.as_ref() != Some(&state) {
            let _ = self.controls.set_playback(state.clone());
            self.playback = Some(state);
        }
        let volume = if app.player.muted { 0 } else { app.db.volume };
        if self.volume != Some(volume) {
            #[cfg(target_os = "linux")]
            let _ = self.controls.set_volume(f64::from(volume) / 100.);
            self.volume = Some(volume);
        }
    }
}
