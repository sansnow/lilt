//! Kitty uploads live in a separate store in the terminal. Dropping the Rust
//! image does not remove them. Keep a lease with each cached protocol and flush
//! just the retired IDs on the UI thread, inside the synchronized update.
use image::DynamicImage;
use ratatui::{
    buffer::Buffer,
    layout::{Rect, Size},
};
use ratatui_image::{
    Resize,
    picker::{Capability, Picker, ProtocolType, cap_parser::Parser},
    protocol::{
        Protocol, StatefulProtocol, StatefulProtocolType,
        kitty::{Kitty, StatefulKitty},
    },
};
use std::{
    collections::HashSet,
    io::{self, Write},
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex},
};

const PLACEHOLDER: char = '\u{10eeee}';

// The protocol uses the same combining marks for row and column numbers.
// Read them once from the installed encoder instead of shipping another
// table of 297 codepoints. This strip is only rendered to memory.
fn column_mark(column: usize) -> Option<char> {
    use ratatui::widgets::Widget;
    use ratatui_image::Image;
    static MARKS: std::sync::OnceLock<Vec<char>> = std::sync::OnceLock::new();
    MARKS
        .get_or_init(|| {
            let strip = Rect::new(0, 0, 1, 297);
            let mut cells = Buffer::empty(strip);
            let Ok(image) = Kitty::new(
                DynamicImage::new_rgb8(1, 297),
                strip.as_size(),
                1,
                false,
                false,
                false,
            ) else {
                return Vec::new();
            };
            Image::new(&Protocol::Kitty(image)).render(strip, &mut cells);
            cells
                .content
                .iter()
                .filter_map(|cell| cell.symbol().rsplit_once(PLACEHOLDER)?.1.chars().next())
                .collect()
        })
        .get(column)
        .copied()
}

/// Bare Kitty placeholders inherit coordinates from the cell on their left.
/// A popup breaks that chain, so the first visible cell to its right needs
/// explicit row, column, and image ID marks even if the upload is cached.
pub(super) fn anchor_after_popup(buffer: &mut Buffer, popup: Rect) {
    let edge = popup.right();
    if edge >= buffer.area.right() {
        return;
    }
    for y in popup.y..popup.bottom() {
        if buffer[(edge, y)].symbol() != "\u{10eeee}" {
            continue;
        }
        for x in (buffer.area.x..edge).rev() {
            let symbol = buffer[(x, y)].symbol();
            if symbol == "\u{10eeee}" {
                continue;
            }
            if let Some(marks) = symbol.strip_prefix(PLACEHOLDER)
                && let (Some(row), Some(id)) = (marks.chars().next(), marks.chars().nth(2))
                && let Some(col) = column_mark((edge - x) as usize)
            {
                buffer[(edge, y)].set_symbol(&format!("{PLACEHOLDER}{row}{col}{id}"));
            }
            break;
        }
    }
}

#[derive(Default)]
struct Store {
    live: HashSet<u32>,
    retired: Vec<u32>,
    uploads: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Graphics {
    picker: Picker,
    store: Arc<Mutex<Store>>,
}

impl Deref for Graphics {
    type Target = Picker;
    fn deref(&self) -> &Picker {
        &self.picker
    }
}

struct Lease {
    id: u32,
    store: Arc<Mutex<Store>>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        if store.live.remove(&self.id) {
            store.retired.push(self.id);
        }
    }
}

pub(super) struct Asset<T> {
    inner: T,
    _lease: Option<Lease>,
}

impl<T> Deref for Asset<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.inner
    }
}
impl<T> DerefMut for Asset<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.inner
    }
}

impl Graphics {
    pub(super) fn new(picker: Picker) -> Self {
        Self {
            picker,
            store: Default::default(),
        }
    }

    fn reserve(&self) -> Lease {
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let id = rand::random::<u32>();
            if id != 0 && !store.retired.contains(&id) && store.live.insert(id) {
                return Lease {
                    id,
                    store: self.store.clone(),
                };
            }
        }
    }

    pub(super) fn encode(
        &self,
        image: DynamicImage,
        size: Size,
        resize: Resize,
    ) -> Result<Asset<Protocol>, ratatui_image::errors::Errors> {
        if self.protocol_type() != ProtocolType::Kitty {
            return self.new_protocol(image, size, resize).map(|inner| Asset {
                inner,
                _lease: None,
            });
        }
        let lease = self.reserve();
        let cells = resize.size_for(&image, self.font_size(), size);
        let pixels = resize.resize(&image, self.font_size(), cells, None);
        let kitty = Kitty::new(
            pixels,
            cells,
            lease.id,
            self.tmux_detected(),
            self.capabilities().contains(&Capability::KittyCompression),
            false,
        )?;
        Ok(Asset {
            inner: Protocol::Kitty(kitty),
            _lease: Some(lease),
        })
    }

    pub(super) fn resizable(&self, image: DynamicImage) -> Asset<StatefulProtocol> {
        if self.protocol_type() != ProtocolType::Kitty {
            return Asset {
                inner: self.new_resize_protocol(image),
                _lease: None,
            };
        }
        let lease = self.reserve();
        let kitty = StatefulKitty::new(
            lease.id,
            self.tmux_detected(),
            self.capabilities().contains(&Capability::KittyCompression),
            false,
        );
        let inner = StatefulProtocol::new(
            image,
            self.font_size(),
            None,
            StatefulProtocolType::Kitty(kitty),
        );
        Asset {
            inner,
            _lease: Some(lease),
        }
    }

    /// A Kitty virtual placement is independent of the cursor. ratatui-image
    /// puts its one-time upload in the first placeholder cell. A dialog can
    /// overwrite that cell after the image has been marked transmitted. Stage
    /// those uploads before compositing, leaving only placeholders in the grid.
    pub(super) fn before_overlay(&self, buffer: &mut Buffer) {
        if self.protocol_type() != ProtocolType::Kitty {
            return;
        }
        let (start, esc, _) = Parser::tmux_start_escape_end(self.tmux_detected());
        let prefix = format!("{start}{esc}_Gq=2,");
        for cell in &mut buffer.content {
            if cell.symbol().starts_with(&prefix)
                && let Some(index) = cell.symbol().rfind(PLACEHOLDER)
            {
                let (payload, placeholder) = cell.symbol().split_at(index);
                let placeholder = placeholder.to_owned();
                self.store
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .uploads
                    .push(payload.to_owned());
                cell.set_symbol(&placeholder);
            }
        }
    }

    pub(super) fn flush(&self, out: &mut impl Write, exiting: bool) -> io::Result<()> {
        if self.protocol_type() != ProtocolType::Kitty {
            return Ok(());
        }
        let (ids, uploads) = {
            let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
            let mut retired = std::mem::take(&mut store.retired);
            if exiting {
                retired.extend(store.live.drain());
            }
            (retired, std::mem::take(&mut store.uploads))
        };
        let (start, esc, end) = Parser::tmux_start_escape_end(self.tmux_detected());
        for id in ids {
            // Upper-case I frees both the placements and their image data.
            write!(out, "{start}{esc}_Ga=d,d=I,i={id},q=2;{esc}\\{end}")?;
        }
        if !exiting {
            for payload in uploads {
                out.write_all(payload.as_bytes())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(gfx: &Graphics) -> Asset<Protocol> {
        gfx.encode(
            DynamicImage::new_rgb8(20, 20),
            Size::new(2, 1),
            Resize::Scale(None),
        )
        .unwrap()
    }

    #[test]
    fn lyric_updates_only_free_retired_images() {
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(ProtocolType::Kitty);
        let gfx = Graphics::new(picker);
        let cover = tile(&gfx);
        let cover_id = cover._lease.as_ref().unwrap().id;
        let mut out = Vec::new();
        for _ in 0..200 {
            // Both the last frame and the worker may own a lyric tile.
            let line = Arc::new(tile(&gfx));
            let id = line._lease.as_ref().unwrap().id;
            assert_ne!(id, cover_id);
            let frame = line.clone();
            drop(line);
            gfx.flush(&mut out, false).unwrap();
            assert!(out.is_empty());

            drop(frame);
            gfx.flush(&mut out, false).unwrap();
            assert_eq!(out, format!("\x1b_Ga=d,d=I,i={id},q=2;\x1b\\").as_bytes());
            out.clear();
            assert_eq!(gfx.store.lock().unwrap().live.len(), 1);
        }
        let deck = gfx.resizable(DynamicImage::new_rgb8(20, 20));
        drop(deck);
        gfx.flush(&mut out, false).unwrap();
        assert!(!out.is_empty());
        out.clear();
        gfx.flush(&mut out, true).unwrap();
        assert_eq!(
            out,
            format!("\x1b_Ga=d,d=I,i={cover_id},q=2;\x1b\\").as_bytes()
        );
        drop(cover);
        out.clear();
        gfx.flush(&mut out, true).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn first_upload_survives_a_dialog_covering_its_anchor() {
        use ratatui::{layout::Rect, widgets::Widget};
        use ratatui_image::Image;

        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(ProtocolType::Kitty);
        let gfx = Graphics::new(picker);
        let album = tile(&gfx);
        let area = Rect::new(0, 0, 2, 1);
        let mut buffer = Buffer::empty(area);
        Image::new(&album).render(area, &mut buffer);
        let original = buffer[(0, 0)].symbol().to_owned();
        gfx.before_overlay(&mut buffer);
        let placeholder = buffer[(0, 0)].symbol().to_owned();
        assert!(placeholder.starts_with('\u{10eeee}'));
        buffer[(0, 0)].reset();
        let mut out = Vec::new();
        gfx.flush(&mut out, false).unwrap();
        assert!(!out.is_empty());
        assert_eq!(String::from_utf8(out).unwrap() + &placeholder, original);

        Image::new(&album).render(area, &mut buffer);
        assert_eq!(buffer[(0, 0)].symbol(), placeholder);
        gfx.before_overlay(&mut buffer);
        let mut out = Vec::new();
        gfx.flush(&mut out, false).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn popup_preserves_the_visible_portion_of_each_image_row() {
        use ratatui::widgets::Widget;
        use ratatui_image::Image;
        let mut buffer = Buffer::empty(Rect::new(0, 0, 30, 8));
        let area = Rect::new(2, 1, 25, 6);
        let image = Kitty::new(
            DynamicImage::new_rgb8(50, 12),
            area.as_size(),
            1,
            false,
            false,
            false,
        )
        .unwrap();
        let protocol = Protocol::Kitty(image);
        Image::new(&protocol).render(area, &mut buffer);
        Image::new(&protocol).render(area, &mut buffer);
        anchor_after_popup(&mut buffer, Rect::new(1, 2, 6, 3));
        assert_eq!(buffer[(7, 2)].symbol(), "\u{10eeee}\u{30d}\u{33d}\u{305}");
        assert_eq!(buffer[(7, 5)].symbol(), "\u{10eeee}");
        assert_eq!(buffer[(8, 2)].symbol(), "\u{10eeee}");
    }

    #[test]
    fn block_art_never_sends_kitty_commands() {
        let gfx = Graphics::new(Picker::halfblocks());
        drop(tile(&gfx));
        drop(gfx.resizable(DynamicImage::new_rgb8(20, 20)));
        let mut out = Vec::new();
        gfx.flush(&mut out, true).unwrap();
        assert!(out.is_empty());
    }
}
