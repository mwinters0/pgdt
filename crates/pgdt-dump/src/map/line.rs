//! A byte numbered as psql numbers a file's lines (I102), counted from a
//! line the map records by reading the bytes between back from the file
//! (`docs/design/decisions.md`, "D180").

use pgdt_core::Result;
use pgdt_io::ByteRangeSource;
use pgdt_model::{BlockAddress, FileLine};

/// **The line psql numbers `offset` on**, a byte of the block at `address`:
/// its header's line ([`BlockAddress::line`]) past the LFs between the two,
/// read from `source` a `chunk` at a time — what each line an `INSERT` run's
/// record names, counted by the pass that mapped it, is held to.
pub async fn line_at(
    source: &dyn ByteRangeSource,
    address: &BlockAddress,
    offset: u64,
    chunk: usize,
) -> Result<FileLine> {
    debug_assert!(offset >= address.header_offset, "a byte before its block's header");
    let newlines = newlines_between(source, address.header_offset..offset, chunk).await?;
    Ok(address.line.after(newlines))
}

/// The LFs in `range` of `source`, read a `chunk` at a time.
pub(crate) async fn newlines_between(
    source: &dyn ByteRangeSource,
    range: std::ops::Range<u64>,
    chunk: usize,
) -> Result<u64> {
    let (mut at, mut newlines) = (range.start, 0);
    while at < range.end {
        let len = (range.end - at).min(chunk.max(1) as u64) as usize;
        let bytes = source.read_range(at, len).await?;
        newlines += memchr::memchr_iter(b'\n', &bytes).count() as u64;
        at += len as u64;
    }
    Ok(newlines)
}
