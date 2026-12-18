//! Where a pallet decode reads its checkpoint's window from, whatever the
//! codec: the trait a cache, a first pass or a test implements, so a codec's
//! index carries its windows beside it without holding them; the form a
//! window is stored in (`stored.rs`); and the store a first pass keeps those
//! it places in, its caller's file or one of its own (`store.rs`).

mod store;
pub(crate) mod stored;

pub(crate) use self::store::Spilling;
pub use self::store::{KeptWindow, WindowFile, WindowKeeper, WindowPlace, WindowStore};
pub use self::stored::PlacedWindow;

/// Where a pallet decode reads its checkpoint's window from: what a decode
/// resuming there leans on — a gzip member's last 32 KiB of plaintext, a linked
/// lz4 frame's last 64 KiB, a zstd frame's window and entropy — which the
/// forward pass that placed the checkpoint handed out as it did, or a seekable
/// zstd file's seek-table entries for the pallet.
///
/// **Implemented by whoever keeps the windows** — a cache, which holds them in
/// its file; a first pass, which appends those it places to its store's
/// ([`WindowStore`]); a seek table read at open; or a test's memory.
///
/// **What each answers is the stored form**, a pass's compressed once, as it
/// places the window (`docs/design/decisions.md`, "D114").
pub trait WindowProvider: Send + Sync {
    /// The stored form of checkpoint `checkpoint`'s window — the one pallet
    /// `checkpoint` begins at, or an incomplete index's last, which begins
    /// none yet — as [`CompressionIndex::stored_window`] answered it to
    /// whoever kept it. Never asked for an empty window.
    ///
    /// [`CompressionIndex::stored_window`]: crate::CompressionIndex::stored_window
    fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>>;

    /// Which file checkpoint `checkpoint`'s window is in and where, or `None`
    /// where it is in no [`WindowFile`], an empty one aside, which is in none and
    /// may be answered as a place of no length: a cache saving an index names a window
    /// already in its own file there, and copies any other.
    fn kept_window(&self, _checkpoint: usize) -> Option<KeptWindow> {
        None
    }

    /// Fill `out` with the window of checkpoint `checkpoint`: exactly the
    /// length its index states, which `out` is long, and refused where the
    /// stored form holds another. Never asked for an empty one.
    ///
    /// **The stored form is held whole beside `out` until this returns**,
    /// before the decode the window is read for is begun, so what it adds to
    /// that decode's charge is at most libzstd's context, whatever the window.
    fn read_window(&self, checkpoint: usize, out: &mut [u8]) -> std::io::Result<()> {
        stored::read(&self.stored_window(checkpoint)?, out)
    }
}

/// Each checkpoint's window, held in memory: a test's provider, standing in
/// for the cache's.
#[cfg(any(test, feature = "test-support"))]
pub(crate) struct HeldWindows(pub(crate) Vec<Vec<u8>>);

#[cfg(any(test, feature = "test-support"))]
impl WindowProvider for HeldWindows {
    fn stored_window(&self, checkpoint: usize) -> std::io::Result<Vec<u8>> {
        stored::held(&self.0[checkpoint])
    }
}
