//! One contiguous piece of one block a sub-stream replays, and where a
//! piece's first row starts.

use std::ops::Range;

use pgdt_core::BlockHeader;
use pgdt_core::Result;
use pgdt_io::ByteRangeSource;
use pgdt_model::{Block, BlockAddress, RowSyntax};

/// What state a [`Segment`]'s scanner starts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::stream) enum SegmentEntry {
    /// Outside a block, at [`Segment::start`] — the `COPY` header line for a
    /// whole block, so the header the scanner reads is what resolves the
    /// schema, or an `INSERT` run's first `INSERT INTO`, which is read only
    /// so. Also how a [`ResumeToken`](crate::stream::resume::ResumeToken) that paused *between* blocks
    /// re-enters.
    Header,
    /// Inside the block's data: reading begins at the first row boundary
    /// after [`Segment::start`], and the schema comes from the map's own
    /// copy of the header, no header line being in range.
    Interior,
}

/// One contiguous piece of one block that a sub-stream replays: a `COPY`
/// block's, or an `INSERT` run's whole, which no piece starts inside
/// (`docs/design/decisions.md`, "D185").
///
/// **The two offsets are not a byte range, and the difference is what makes
/// the pieces tile** (`docs/design/decisions.md`, "D51"). `start` is where the
/// *search* for this piece's first row begins: its first row is the one just
/// past the first LF at or after it. `limit` is not where reading stops: the
/// piece runs through the line that *ends* at the first LF at or after
/// `limit`, which is the row the next piece's search then skips. So a row
/// straddling a cut belongs to the piece before it, once.
#[derive(Debug, Clone)]
pub(in crate::stream) struct Segment {
    /// What the block this piece is of holds rows of, cloned rather than
    /// shared: a header is a name and its columns, and what made cloning a
    /// block costly was its record (`docs/design/decisions.md`, "D168").
    pub(in crate::stream) header: BlockHeader,
    /// Where that block is. **Its record is not held**: nothing reading a
    /// segment needs it once [`ReplayPlan::new`](super::plan::ReplayPlan::new)
    /// has planned and pruned — a replay under a
    /// [`DynamicFilter`](crate::stream::replay::dynamic::DynamicFilter) reads
    /// it from the
    /// [`TablePartitions`](crate::stream::partitions::TablePartitions) holding
    /// it — and a plan's cuts, which a dynamic filter's cut copies again, hold
    /// a segment per piece.
    pub(in crate::stream) address: BlockAddress,
    /// How that block's rows are written, which a run's reader resumes under.
    pub(in crate::stream) syntax: RowSyntax,
    pub(in crate::stream) start: u64,
    pub(in crate::stream) limit: u64,
    pub(in crate::stream) entry: SegmentEntry,
}

impl Segment {
    /// The piece of `block` from `start` to `limit`, entered as `entry`.
    pub(in crate::stream) fn new(
        block: &Block,
        start: u64,
        limit: u64,
        entry: SegmentEntry,
    ) -> Self {
        let (header, address, syntax) = (block.header.clone(), block.address, block.syntax);
        Segment { header, address, syntax, start, limit, entry }
    }

    /// The piece of `block` replaying `run`, a range in segment terms: the
    /// run that begins before the block's first row starts at its header, as
    /// a whole block's first piece does, and any other inside its data.
    pub(in crate::stream) fn over(block: &Block, run: Range<u64>) -> Self {
        let (start, entry) = if run.start < block.address.data_offset {
            (block.address.header_offset, SegmentEntry::Header)
        } else {
            (run.start, SegmentEntry::Interior)
        };
        Segment::new(block, start, run.end, entry)
    }

    /// This piece as a stream resuming at `offset` — a row's start, or 0 —
    /// replays it: `None` where every row it owns lies before `offset`, and
    /// starting at `offset`'s row where the piece began before it. A piece
    /// begun at its block's header is then entered inside the data — but an
    /// `INSERT` run's, which is entered at its start, the replay passing by
    /// the tuples the token says were read.
    pub(in crate::stream) fn resumed_at(mut self, offset: u64) -> Option<Self> {
        let Some(search) = offset.checked_sub(1) else { return Some(self) };
        if self.limit < offset {
            return None;
        }
        if self.start < search && !self.syntax.is_insert() {
            self.start = search;
            self.entry = SegmentEntry::Interior;
        }
        Some(self)
    }

    /// The rest of this piece from `start`, the search start of a group
    /// inside its data ([`DynamicRead::at_row`](super::dynamic::DynamicRead::at_row)): entered there, its limit
    /// unchanged.
    pub(in crate::stream) fn rest_from(&self, start: u64) -> Self {
        debug_assert!(!self.syntax.is_insert(), "a run is entered at its start alone");
        let (header, address, syntax) = (self.header.clone(), self.address, self.syntax);
        Segment { header, address, syntax, start, limit: self.limit, entry: SegmentEntry::Interior }
    }

    /// The bytes this piece is responsible for, for balancing sub-streams
    /// against each other. Approximate at both ends by at most one row, which
    /// is why nothing reads it as an extent. Measured from the block's
    /// **data**, so the first piece is not charged for the header line it also
    /// covers.
    pub(in crate::stream) fn weight(&self) -> u64 {
        self.limit.saturating_sub(self.start.max(self.address.data_offset))
    }
}

/// The offset of the first row boundary after `from`, searching no
/// further than `end` — the byte just past the first LF in `[from, end)`, or
/// `None` when there is none.
///
/// **A partition never resyncs by handing the scanner a mid-row byte**
/// (`docs/design/decisions.md`, "D51"). The scanner in its `InCopy` state
/// treats every line as a row, and a row's tail can be the two bytes `\.`,
/// which it would read as the block's terminator; I7's guarantee is about a
/// *line start*, so it covers a scanner started here and not one started
/// mid-row.
///
/// **A segment searches only to its own limit**, as a piece of the leader's
/// split does: a row starting past it is the next segment's, so one holding
/// none is empty and reads nothing more, the segment before it reading
/// through the line — and refusing it where it passes the line bound. The
/// search holds one read of `chunk_size` bytes at a time.
pub(in crate::stream) async fn first_row_start(
    source: &dyn ByteRangeSource,
    from: u64,
    end: u64,
    chunk_size: usize,
) -> Result<Option<u64>> {
    let mut pos = from;
    while pos < end {
        let want = chunk_size.max(1).min((end - pos) as usize);
        let bytes = source.read_range(pos, want).await?;
        if bytes.is_empty() {
            return Ok(None);
        }
        if let Some(nl) = memchr::memchr(b'\n', &bytes) {
            return Ok(Some(pos + nl as u64 + 1));
        }
        pos += bytes.len() as u64;
    }
    Ok(None)
}
