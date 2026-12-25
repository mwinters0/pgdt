//! The positioned read of a stream's stored bytes: what every decode pulls its
//! compressed bytes through, synchronously, whatever stores them.

use std::io::Result;

/// A stream's stored bytes, read by position on the calling thread: a file's, or
/// a window of a file's already fetched, in the file's own coordinates.
///
/// **Fill-or-end**: a [`Positioned::read_at`] shorter than its buffer means
/// the stream ended there and nothing else, and [`Positioned::slice_at`] lends a
/// range only where it holds every byte of it, declining being always
/// correct. A codec's adapter turns this into what its crate reads through —
/// `pgdt_xz_seek`'s source trait, or the bytes a `pgdt_gzip_seek` decode is fed — so
/// its readers name no codec's crate.
///
/// **Its end may be unmet**: a stream nothing states the length of
/// ([`Positioned::size`]) ends where a read of it falls short, which its reader
/// keeps (`docs/design/decisions.md`, "D331").
pub(crate) trait Positioned: Send + Sync {
    /// Fill `buf` with the bytes at `offset`, answering how many were written.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize>;
    /// The whole stream's length, `None` where nothing states it.
    fn size(&self) -> Result<Option<u64>>;
    /// The `len` bytes at `offset`, borrowed, where every one is held.
    fn slice_at(&self, _offset: u64, _len: usize) -> Option<&[u8]> {
        None
    }
    /// Hear that a first pass over the stream has begun a parcel, a decode of
    /// which may read from `at`, a byte of the last [`Positioned::read_at`]s:
    /// what a stream whose bytes are found by walking keeps the place of.
    /// Nothing, for one read by position.
    fn parcel_begins(&self, _at: u64) {}
    /// Hear that a first pass has read the stream to its end, every parcel
    /// told ([`Positioned::parcel_begins`]), and is about to hand it over to
    /// the source reading it by its index.
    fn passed(&self) {}
    /// Where the bytes this source holds end, past which a decode is fed
    /// nothing: a fetched window's end, `None` for a file, which holds itself
    /// to its end. A decode reading one parcel's window stops at that
    /// parcel's end without being handed the rest of its pallet
    /// (`docs/design/decisions.md`, "D323").
    fn held_end(&self) -> Option<u64> {
        None
    }
}
