//! A cache's windows as a load hands them out: each stream's index with the
//! provider reading its windows out of the cache's file, by the places the
//! stream's table states, as a pallet's decode begins or an open resumes a first
//! pass (`docs/design/decisions.md`, "D114").

use std::sync::Arc;

use pgdt_io::{KeptWindow, WindowFile, WindowPlace, WindowProvider};

use super::StreamIndex;
use super::layout::HEADER_LEN;

/// Where the windows `streams` name end in their file, the next one placed
/// beginning there.
pub(super) fn end_of(streams: &[StreamIndex]) -> u64 {
    let places = streams.iter().flat_map(|stream| &stream.windows).filter(|place| place.len > 0);
    places.map(WindowPlace::end).max().unwrap_or(HEADER_LEN)
}

/// Whether `stream`'s table states a window a checkpoint, each inside a file
/// `file_len` bytes long: one naming bytes the file does not hold is a cache's
/// file cut short, or another's.
pub(super) fn fits(stream: &StreamIndex, file_len: u64) -> bool {
    let within = |place: &WindowPlace| {
        place.len == 0 || (place.offset >= HEADER_LEN && place.end() <= file_len)
    };
    stream.windows.len() == stream.index.window_count().unwrap_or(0)
        && stream.windows.iter().all(within)
}

/// `stream` reading its windows out of `file`, its table handed to the
/// provider; one whose pallets need none is as it was decoded.
pub(super) fn attach(stream: StreamIndex, file: &Arc<WindowFile>) -> StreamIndex {
    let StreamIndex { entry, index, windows } = stream;
    let index = match index.window_count() {
        None => index,
        Some(_) => {
            index.with_windows(Arc::new(CachedWindows { file: Arc::clone(file), places: windows }))
        }
    };
    StreamIndex { entry, index, windows: Vec::new() }
}

/// One stream's windows, read positionally out of the cache's file
/// ([`WindowFile::read`]), by a descriptor of its own on the file the load
/// decoded, so a cache removed or begun again under its name leaves it reading
/// the bytes it was loaded from, or refusing them by their CRC-32.
///
/// **Its places are resident beside the checkpoints**, one per checkpoint,
/// the index's own term, which no charge bills (`KD26`).
struct CachedWindows {
    file: Arc<WindowFile>,
    places: Vec<WindowPlace>,
}

impl WindowProvider for CachedWindows {
    fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        let place = self.places.get(checkpoint).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "no such checkpoint")
        })?;
        self.file.read(*place)
    }

    fn kept_window(&self, checkpoint: usize) -> Option<KeptWindow> {
        let place = *self.places.get(checkpoint)?;
        Some(KeptWindow { file: Arc::clone(&self.file), place })
    }
}

#[cfg(test)]
mod tests;
