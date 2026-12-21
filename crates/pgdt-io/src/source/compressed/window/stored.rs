//! A window's stored form, in which a window store, a cache and an embedder
//! keep it: one zstd frame, the window compressed alone, whatever codec it is
//! a window of (`docs/design/decisions.md`, "D114").

use std::io::Write;

use pgdt_core::Result;

/// The level a window is compressed at: zstd's fastest of the ordinary ones,
/// the pass placing a window waiting for it.
const LEVEL: i32 = 1;

/// Write `window`'s stored form to `to`.
///
/// **Compressed as it is written**, so what this holds beside `window` is
/// libzstd's context at [`LEVEL`], whose own window is 512 KiB at most however
/// long `window` is (`a_stored_window_s_frame_declares_a_bounded_one`), and
/// never a second buffer of the window's: a first pass places a window with its
/// decodes live, and nothing bills this, nor the [`HELD`] bytes
/// [`PlacedWindow::within`] may hold of one.
fn write(window: &[u8], to: impl Write) -> std::io::Result<()> {
    let mut encoder = zstd::stream::write::Encoder::new(to, LEVEL)?;
    encoder.set_pledged_src_size(Some(window.len() as u64))?;
    encoder.write_all(window)?;
    encoder.finish().map(drop)
}

/// How much of a window's stored form is held while it is learnt how long the
/// whole is: past what a default zstd frame's 2 MiB of rows takes, short of a
/// `long` one's 128.
const HELD: usize = 1 << 20;

/// **A window on its way to a store's file**, which writes its stored form
/// there ([`WindowFile::append`](super::WindowFile::append)).
#[derive(Debug)]
pub struct PlacedWindow<'a>(Form<'a>);

#[derive(Debug)]
enum Form<'a> {
    /// The stored form, learnt in learning its length.
    Stored(Vec<u8>),
    /// The window, to be compressed as it is written.
    Window(&'a [u8]),
}

impl<'a> From<&'a [u8]> for PlacedWindow<'a> {
    fn from(window: &'a [u8]) -> Self {
        PlacedWindow(Form::Window(window))
    }
}

impl<'a> PlacedWindow<'a> {
    /// `window`, where its stored form takes at most `room` bytes, or `None`
    /// where it takes more.
    ///
    /// **A window is compressed once where its stored form is at most
    /// [`HELD`] bytes, or no length it could have is past the room**, and twice where
    /// neither holds, the first only to count it: its stored form is never held
    /// whole, nothing billing it and the pass's decodes being live.
    pub(crate) fn within(window: &'a [u8], room: u64) -> Result<Option<PlacedWindow<'a>>> {
        if zstd::zstd_safe::compress_bound(window.len()) as u64 <= room {
            return Ok(Some(window.into()));
        }
        if room == 0 {
            return Ok(None);
        }
        let mut counted = Counted { held: Vec::new(), len: 0 };
        write(window, &mut counted)?;
        let Counted { held, len } = counted;
        Ok((len <= room).then(|| match held.len() as u64 == len {
            true => PlacedWindow(Form::Stored(held)),
            false => window.into(),
        }))
    }

    /// Write the stored form to `to`.
    pub(super) fn write_to(&self, mut to: impl Write) -> std::io::Result<()> {
        match &self.0 {
            Form::Stored(stored) => to.write_all(stored),
            Form::Window(window) => write(window, to),
        }
    }
}

/// Counts what is written, holding it until it passes [`HELD`] bytes.
struct Counted {
    held: Vec<u8>,
    len: u64,
}

impl Write for Counted {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.len += buf.len() as u64;
        match self.len <= HELD as u64 {
            true => self.held.extend_from_slice(buf),
            false => self.held = Vec::new(),
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `window`'s stored form, held: a window its provider keeps in memory.
pub(crate) fn held(window: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut stored = Vec::new();
    write(window, &mut stored)?;
    Ok(stored)
}

/// Fill `out` with the window `stored` is the stored form of, exactly its
/// length: one of another length, or bytes that are no stored window, are
/// refused as [`std::io::ErrorKind::InvalidData`].
pub(super) fn read(stored: &[u8], out: &mut [u8]) -> std::io::Result<()> {
    let refused = |why: String| std::io::Error::new(std::io::ErrorKind::InvalidData, why);
    let len = zstd::bulk::decompress_to_buffer(stored, out)
        .map_err(|e| refused(format!("a checkpoint's stored window does not decompress: {e}")))?;
    if len != out.len() {
        return Err(refused(format!(
            "a checkpoint's stored window holds {len} bytes where its index states {}",
            out.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
