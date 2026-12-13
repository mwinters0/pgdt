//! One contiguous piece of one block a sub-stream replays, and where a
//! piece's first row starts.

use std::ops::Range;

use pgdt_core::{BlockHeader, Position, Result};
use pgdt_io::ByteRangeSource;
use pgdt_model::{Block, BlockAddress, RowSyntax, RunCheckpoint};

/// What state a [`Segment`]'s scanner starts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::stream) enum SegmentEntry {
    /// Outside a block, at its address — the `COPY` header line for a
    /// whole block, so the header the scanner reads is what resolves the
    /// schema, or an `INSERT` run's first `INSERT INTO`. Also how a
    /// [`ResumeToken`](crate::stream::resume::ResumeToken) that paused
    /// *between* blocks re-enters.
    Header,
    /// At the first row of a `COPY` block that has no header line in what it
    /// is read through, an archive's entry's, the map's own copy of the header
    /// standing for it: what is read on from there is read as an
    /// [`Interior`](Self::Interior) piece is.
    FirstRow,
    /// Inside a `COPY` block's data: reading begins at the first row
    /// boundary after [`Segment::start`], and the schema comes from the
    /// map's own copy of the header, no header line being in range.
    Interior,
    /// Inside an `INSERT` run's data, at the checkpoint the map recorded
    /// nearest before the first tuple the piece owns — block-relative, as
    /// the record holds it — its statement's head read from the source
    /// first (`docs/design/decisions.md`, "D181", "D185").
    Checkpoint(RunCheckpoint),
}

/// One contiguous piece of one block that a sub-stream replays.
///
/// **The two offsets are not a byte range, and the difference is what makes
/// the pieces tile** (`docs/design/decisions.md`, "D51"). `start` is where the
/// *search* for this piece's first row begins: its first row is the one just
/// past the first LF at or after it. `limit` is not where reading stops: the
/// piece runs through the line that *ends* at the first LF at or after
/// `limit`, which is the row the next piece's search then skips. So a row
/// straddling a cut belongs to the piece before it, once.
///
/// **An `INSERT` run's piece owns the tuples starting in `(start, limit]`**
/// — from the run's first where `start` is at or before its data — and is
/// entered at its first statement or a checkpoint, never at an LF, a literal
/// holding one ([`Self::owns`]; "D185"): the tuples between the checkpoint
/// and its first are read and passed by.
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
    /// a segment per piece; a run's piece holds the one checkpoint it enters
    /// at.
    pub(in crate::stream) address: BlockAddress,
    /// How that block's rows are written, which a run's reader resumes under.
    pub(in crate::stream) syntax: RowSyntax,
    pub(in crate::stream) start: u64,
    pub(in crate::stream) limit: u64,
    pub(in crate::stream) entry: SegmentEntry,
}

impl Segment {
    /// The piece of `block` replaying `run`, a range in segment terms: the
    /// run that begins before the block's first row starts at its header, as
    /// a whole block's first piece does, and any other inside its data — an
    /// `INSERT` run's at the checkpoint before its first tuple.
    pub(in crate::stream) fn over(block: &Block, run: Range<u64>) -> Self {
        let (header, address, syntax) = (block.header.clone(), block.address.clone(), block.syntax);
        let (start, entry) = entered(block, run.start);
        Segment { header, address, syntax, start, limit: run.end, entry }
    }

    /// This piece as a stream resuming at `at` — a row's start, or the
    /// file's — replays it, `block` the block it is of: whole where that is
    /// no later than the block's header, `None` where every row it
    /// owns lies before `at`, and starting at `at`'s row where the
    /// piece began before it — entered inside a `COPY` block's data, or at
    /// the checkpoint before that row in an `INSERT` run.
    pub(in crate::stream) fn resumed_at(mut self, block: &Block, at: &Position) -> Option<Self> {
        if *at <= block.address.header() {
            return Some(self);
        }
        // Past the block's header, so inside its entry and past its start.
        let offset = at.offset();
        let search = offset - 1;
        if self.limit < offset {
            return None;
        }
        if self.entry == SegmentEntry::FirstRow {
            // The row at `at` is past the first, which a search from the
            // data's first byte on finds.
            (self.start, self.entry) = (search, SegmentEntry::Interior);
        } else if self.start < search
            && !(self.syntax.is_insert() && search <= block.address.data_offset)
        {
            (self.start, self.entry) = entered(block, search);
        }
        Some(self)
    }

    /// The rest of this piece from `start`, the search start of a group
    /// inside its data ([`DynamicRead::at_row`](super::dynamic::DynamicRead::at_row)): entered there, or at the
    /// checkpoint before its first tuple in an `INSERT` run, `checkpoints`
    /// its record's — its limit unchanged.
    pub(in crate::stream) fn rest_from(&self, start: u64, checkpoints: &[RunCheckpoint]) -> Self {
        let (header, address, syntax) = (self.header.clone(), self.address.clone(), self.syntax);
        let entry = match syntax {
            RowSyntax::Copy => SegmentEntry::Interior,
            RowSyntax::Insert { .. } => in_run(&address, checkpoints, start),
        };
        Segment { header, address, syntax, start, limit: self.limit, entry }
    }

    /// **Whether this piece owns the tuple of its `INSERT` run starting at
    /// `offset`**: one in `(start, limit]`, or at or before `limit` where
    /// the piece starts at or before the run's data, which holds the run's
    /// first — never past `limit`, the next piece's.
    pub(in crate::stream) fn owns(&self, offset: u64) -> bool {
        (self.start <= self.address.data_offset || offset > self.start) && offset <= self.limit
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

/// Where a piece of `block` whose search starts at `start` begins, and how
/// it is entered ([`Segment::over`]): at the block's header where `start` is
/// before its data — or, for an `INSERT` run, at or on its data's first
/// byte, which no search inside it starts on — and otherwise inside it.
///
/// **A block with no header line starts at its first row where `start` is its
/// first byte.** A group's search can start there too, where the one before it
/// is a byte long ([`crate::prune`]): the piece then reads that row as well,
/// whose group the filter ruled out, and drops it.
fn entered(block: &Block, start: u64) -> (u64, SegmentEntry) {
    let address = &block.address;
    match block.syntax {
        RowSyntax::Copy if start == 0 && !address.start().has_header_line() => {
            (start, SegmentEntry::FirstRow)
        }
        RowSyntax::Copy if start < address.data_offset => {
            (address.header_offset, SegmentEntry::Header)
        }
        RowSyntax::Copy => (start, SegmentEntry::Interior),
        RowSyntax::Insert { .. } if start <= address.data_offset => {
            (address.header_offset, SegmentEntry::Header)
        }
        RowSyntax::Insert { .. } => (start, in_run(address, &block.record.checkpoints, start)),
    }
}

/// How a piece of the `INSERT` run at `address` whose search starts at
/// `start`, inside its data, is entered: at the last of `checkpoints` at or
/// before the first tuple it can own, the byte past `start`, or at the run's
/// first statement where none is.
fn in_run(address: &BlockAddress, checkpoints: &[RunCheckpoint], start: u64) -> SegmentEntry {
    let first = (start + 1).saturating_sub(address.data_offset);
    let before = checkpoints.partition_point(|checkpoint| checkpoint.offset <= first);
    before
        .checked_sub(1)
        .map_or(SegmentEntry::Header, |at| SegmentEntry::Checkpoint(checkpoints[at]))
}

/// The search bounds in `pieces` — a range of `block`'s cut into pieces
/// tiling it, in segment terms — each but the range's own moved on to just
/// before the next of an `INSERT` run's checkpoints, the empty pieces that
/// leaves dropped, so every piece but a range's first is entered at the
/// tuple it owns first; a `COPY` block's pieces as they are
/// (`docs/design/decisions.md`, "D185").
pub(in crate::stream) fn on_checkpoints(block: &Block, pieces: Vec<Range<u64>>) -> Vec<Range<u64>> {
    if !block.syntax.is_insert() || pieces.len() < 2 {
        return pieces;
    }
    let (first, last) = (pieces[0].start, pieces[pieces.len() - 1].end);
    if first >= last {
        return pieces;
    }
    let data = block.address.data_offset;
    let checkpoints = &block.record.checkpoints;
    let mut bounds = vec![first];
    for piece in &pieces[1..] {
        let past = piece.start.saturating_sub(data);
        let at = checkpoints.partition_point(|checkpoint| checkpoint.offset <= past);
        let bound = checkpoints.get(at).map_or(last, |checkpoint| data + checkpoint.offset - 1);
        bounds.push(bound.clamp(first, last));
    }
    bounds.push(last);
    bounds.dedup();
    bounds.windows(2).map(|w| w[0]..w[1]).collect()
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
