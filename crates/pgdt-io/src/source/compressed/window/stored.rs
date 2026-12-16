//! A window's stored form, in which a window store, a cache and an embedder
//! keep it: one zstd frame, the window compressed alone, whatever codec it is
//! a window of (`docs/design/decisions.md`, "D114").

use std::io::Write;

/// The level a window is compressed at: zstd's fastest of the ordinary ones,
/// the pass placing a window waiting for it.
const LEVEL: i32 = 1;

/// Write `window`'s stored form to `to`, answering how many bytes it came to.
///
/// **Compressed as it is written**, so what this holds beside `window` is
/// libzstd's context at [`LEVEL`], whose own window is 512 KiB at most however
/// long `window` is (`a_stored_window_s_frame_declares_a_bounded_one`), and
/// never a second buffer of the window's: a first pass places a window with its
/// decodes live, and nothing bills this.
pub(super) fn write(window: &[u8], to: impl Write) -> std::io::Result<u64> {
    let mut encoder = zstd::stream::write::Encoder::new(Counted { to, written: 0 }, LEVEL)?;
    encoder.set_pledged_src_size(Some(window.len() as u64))?;
    encoder.write_all(window)?;
    Ok(encoder.finish()?.written)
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

/// A writer counting the bytes `to` took.
struct Counted<W> {
    to: W,
    written: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.to.write(buf)?;
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

#[cfg(test)]
mod tests;
