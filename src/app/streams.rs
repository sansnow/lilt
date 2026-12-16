use super::*;
use crate::online::{Entry, Resolver, video_id};

impl App {
    pub(crate) fn stream(&mut self, item: Entry) -> Result<()> {
        let title = item.title.clone();
        let mut job = Resolver::new(&item.id, Some(item.clone()), false)?;
        job.advance_on_cancel = self.resolver.as_ref().is_some_and(|r| r.advance_on_cancel);
        self.mix = None;
        self.resolver = Some(job);
        self.message(format!("Opening {title}  ·  Esc to cancel"));
        Ok(())
    }

    pub(crate) fn cancel_selection(&mut self) -> Result<()> {
        if self
            .resolver
            .take()
            .is_some_and(|job| job.advance_on_cancel)
        {
            self.next(true)?;
        }
        self.message("Stream cancelled");
        Ok(())
    }

    // Starting from search leaves the current audio and queue untouched
    // while yt-dlp runs. Selecting another song drops the previous resolver.
    pub(super) fn poll_stream(&mut self) -> Result<()> {
        let Some(result) = self.resolver.as_mut().and_then(Resolver::poll) else {
            return Ok(());
        };
        let job = self.resolver.take().unwrap();
        let url = match result {
            Ok(url) => url,
            Err(reason) => {
                if job.selection.is_none() {
                    self.playback_failed(reason)?;
                } else {
                    if job.advance_on_cancel {
                        self.next(true)?;
                    }
                    self.message(format!("Cannot stream  ·  {reason}"));
                }
                return Ok(());
            }
        };
        if let Some(item) = job.selection {
            let path = self.db.remember_stream(&item)?;
            self.player.stream(&url, 0., false)?;
            let i = if self.db.current_path() == Some(&path) {
                self.db.current.unwrap()
            } else {
                let i = self.db.current.map_or(0, |i| i + 1);
                self.db.queue.insert(i, path);
                i
            };
            self.failed = 0;
            if self.view.tab == Tab::Queue {
                self.view.rebuild(&self.db);
            }
            self.set_current(i, 0.);
            self.reset_order();
            self.message(format!("Streaming  ·  {}", item.title));
        } else if self.db.current_path().and_then(|p| video_id(p)) == Some(&job.id) {
            self.player.stream(&url, self.db.position, job.paused)?;
            self.notice = None;
        }
        Ok(())
    }

    pub(super) fn playback_failed(&mut self, reason: String) -> Result<()> {
        let title = self
            .db
            .current_path()
            .and_then(|p| self.db.track(p))
            .map_or("file", |t| &t.title);
        let message = format!("Cannot play {title}  ·  {reason}");
        self.failed += 1;
        // Don't spin forever on an unavailable drive or network.
        if self.failed < self.db.queue.len().min(5) && self.db.repeat != Repeat::One {
            self.next(true)?;
        } else {
            self.stop()?;
        }
        self.message(message);
        Ok(())
    }
}
