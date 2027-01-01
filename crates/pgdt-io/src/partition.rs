//! Where a source may be cut and what one piece costs: the partition advice
//! a source gives ([`ByteRangeSource::partitions`](crate::ByteRangeSource::partitions)),
//! what a retained batch pins, how a worker reads its piece, where a leader's
//! piece ends, and how a query cuts a block.

use std::any::Any;
use std::ops::Range;
use std::sync::Arc;

use tokio::sync::futures::Notified;

use crate::parallelism::WorkerMemory;

/// How many of a boundaried source's own pallets one partition covers
/// ([`Partitioning::piece_end`], [`PartitionBoundaries::At`]) — **the cut
/// width**. See `docs/design/decisions.md`, "D8".
///
/// A worker reads one chunk past its piece's end, into the pallet its successor
/// owns, and a parcel-path source decodes that pallet once for both
/// ([`ParcelCache::claim`](crate::source::compressed::parcels::ParcelCache::claim)), so a wider cut saves no decode of it.
/// It would spread a piece's wait for that decode, its successor's, over more
/// parcels. It does not widen what a reader holds — retention is capped by [`BufferPool::slots`](crate::source::pool::BufferPool::slots), not by
/// the piece — and it costs granularity.
const BOUNDARIED_PARTITION_PALLETS: usize = 1;

/// Where a source is willing to be split. See `docs/design/decisions.md`,
/// "D7".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartitionBoundaries {
    /// Anywhere in the range: no offset costs more to start reading at than
    /// another. A plain file's answer, and what a caller may cut into as many
    /// equal pieces as it has workers, a leader's piece being the width the
    /// source states apart from its charge
    /// ([`Partitioning::anywhere`]). **A fact about seeking, not a verdict
    /// on concurrency** — a scheduler must not read this arm as
    /// "device-bound, stay serial" (`docs/design/decisions.md`, "D7").
    Anywhere,
    /// Only at these offsets — ascending, and strictly inside the range, so
    /// `n` of them describe `n + 1` partitions.
    ///
    /// **An empty list is "one partition", and it is a policy rather than an
    /// absence**: a source that could enumerate boundaries and still advises
    /// none is saying that splitting this range makes its readers worse
    /// (`docs/design/decisions.md`, "D15").
    At(Vec<u64>),
}

/// What a caller's **retained** bytes are rounded out to on this source — the
/// unit a batch held across reads pins, as against the bytes one concurrent
/// reader costs while it is reading, which is
/// [`Partitioning::partition_bytes`].
///
/// A caller budgeting sub-streams charges each one its held batch's span *on
/// top of* the decode footprint, and that second charge is honest for one
/// source shape and double-counts for the other
/// (`docs/design/decisions.md`, "D46").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RetainedUnit {
    /// The read chunk. A batch spanning `pgdt_query::QueryOptions`'
    /// `max_source_span` bytes pins the chunk buffers those bytes were read
    /// into, and those are bytes [`Partitioning::partition_bytes`] has not
    /// charged for — so a caller adds the span. A plain file's answer.
    ///
    /// **The default, for the same reason [`WaitPolicy::NeverWait`](crate::WaitPolicy::NeverWait) is one**:
    /// over-charging plans fewer readers than the budget could hold, where
    /// under-charging plans readers it cannot.
    #[default]
    ReadChunk,
    /// The partition itself. A batch confined to a partition pins that
    /// partition whatever the span cap says
    /// (`docs/design/decisions.md`, "D46"), and
    /// [`Partitioning::partition_bytes`] has already charged for it — so
    /// adding the span would count the same bytes twice. A parcel-path
    /// source's answer.
    ///
    /// **That rationale holds only where a partition is one parcel wide,
    /// which a query's piece is not** — `KD23`.
    Partition,
}

/// How a worker reads the piece it was handed
/// (`pgdt_mapping::interior::scan_partition`) — **stated by the source, because the
/// right answer differs by source**.
///
/// Separate from [`RetainedUnit`] and [`Partitioning::partition_bytes`], which
/// say what a reader *holds*: this says what shape its reads are, and a
/// boundaried source's cut size must not follow the memory charge
/// ([`Partitioning::piece_end`], and `docs/design/decisions.md`, "D8").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PartitionRead {
    /// `ReadOptions::chunk_size_bytes` at a time, repeating until the piece is
    /// consumed. A plain file's answer, and **the default, for the reason
    /// [`RetainedUnit::ReadChunk`] is one**: a chunk-sized read is the
    /// announced length, so `BufferPool::keeps` pools every buffer a worker
    /// takes, where a partition-length read would allocate a buffer `keeps`
    /// refuses to pool.
    #[default]
    Chunked,
    /// A parcel at a time: each read of the piece's own rows goes to the end of
    /// the parcel it begins in, in a single call ([`PartitionRead::next_len`]) —
    /// the whole piece where the piece is one pallet of one parcel, which is
    /// what `BOUNDARIED_PARTITION_PALLETS` makes it where no checkpoint was left
    /// out. A parcel-path source's answer, where that read is a **zero-copy
    /// slice** of a parcel the worker was going to decode anyway, against one
    /// `ParcelCache::claim` per chunk on the chunked arm.
    ///
    /// **A piece so holds the parcel it is in until it is through it**, the one
    /// its reader is billed, and the parcel cache can drop it to no reader's
    /// cost. **And no such read is put together**: one crossing into the next
    /// parcel is assembled in a buffer of its own, which at a parcel's length
    /// no charge holds (`docs/design/decisions.md`, "D325").
    ///
    /// **It says too that a piece ends its last line in a parcel its neighbour
    /// decodes**, by which the interior split frees such a piece's reader
    /// (`pgdt_mapping::interior::run_region`; `docs/design/decisions.md`,
    /// "D340").
    Whole {
        /// Where the parcels strictly inside the range asked of start,
        /// ascending, counted as [`PartitionBoundaries::At`]'s offsets are.
        starts: Arc<[u64]>,
    },
    /// A chunk at a time as [`PartitionRead::Chunked`] is read, each copied out of
    /// the parcels it lies in, by a read **holding the parcel it is in from one
    /// chunk to the next** ([`BlockingRead::holding`](crate::BlockingRead::holding)):
    /// an entry's answer whose rows lie framed in a file read by
    /// [`PartitionRead::Whole`]. No chunk views its parcel, so between two the
    /// cache would take it for one its reader has gone by, and drop it to be
    /// decoded again (`docs/design/decisions.md`, "D343").
    ///
    /// **An interior split's piece alone holds**: a query's scan and a serial
    /// loop read such an entry as [`PartitionRead::Chunked`]. An `INSERT` run's
    /// piece reads so over any source whose read can hold, on its worker's own
    /// thread or on the runtime ([`PartitionRead::next_len`]), one read by the
    /// leader alone holding nothing.
    Holding,
}

impl PartitionRead {
    /// How long the next read of a piece is, `left` being what it has yet to
    /// read of its own rows: a `chunk`, or to the end of the parcel `left`
    /// begins in and never past the piece ([`PartitionRead::Whole`]). What a
    /// piece reads past its end, for its last line, is a chunk at a time on
    /// either. An `INSERT` run's piece reads by chunks throughout and never asks
    /// this, a worker's holding the parcel it is in between two, a chunk crossing a
    /// parcel's end put together in the buffer it is billed as
    /// (`docs/design/decisions.md`, "D325", "D343").
    pub fn next_len(&self, left: &Range<u64>, chunk: u64) -> u64 {
        let Self::Whole { starts } = self else { return chunk };
        let next = starts.partition_point(|start| *start <= left.start);
        let end = starts.get(next).map_or(left.end, |start| left.end.min(*start));
        end.saturating_sub(left.start)
    }
}

/// **Where the pieces of a stream still being indexed end, answered as its first
/// pass decodes it**: beside the advice such a source gives, whose offsets are
/// what was decoded as it was asked (`docs/design/decisions.md`, "D345").
///
/// **A piece is one parcel the pass has filed**, decoded already wherever in its
/// pallet it lies, so a cut there costs no decode. Its reader finds its own rows
/// in hand, and reads on into the next, which the pass is filing, for its last
/// line.
#[derive(Clone)]
pub struct Placing {
    pass: Arc<dyn Places>,
    /// Where what reads the stream begins in it ([`Partitioning::counted_from`]).
    origin: u64,
}

/// What a first pass answers of where its stream is cut ([`Placing`]).
pub(crate) trait Places: Send + Sync {
    /// Where the piece beginning at `start` of the stream ends, its decode sent
    /// for where it is not yet known and nothing is making it.
    fn piece_end(&self, start: u64) -> Placed;

    /// Until more is known: a parcel filed, or the pass resting or over. **Each
    /// must be told**, a stream's end and a failure among them: a fold's leader
    /// waits for its next cut on this alone, and on no thread.
    fn moved(&self) -> Notified<'_>;
}

/// Where a piece of a stream still being indexed ends ([`Placing::piece_end`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    /// At this byte, past its start.
    At(u64),
    /// The stream ends where it would begin.
    Over,
    /// Not known yet, the pass decoding it now.
    Coming,
    /// Not known, and the pass is decoding nothing: no read has begun it, its
    /// readers have yet to come for what it filed, it has failed there, or its run
    /// no longer affords it a thread. With no reader out, only a read of it goes on.
    Resting,
}

impl Placing {
    pub(crate) fn of(pass: Arc<dyn Places>) -> Self {
        Self { pass, origin: 0 }
    }

    /// Where the piece beginning at `start` ends, as far as the pass has got.
    pub fn piece_end(&self, start: u64) -> Placed {
        match self.pass.piece_end(start.saturating_add(self.origin)) {
            Placed::At(end) => Placed::At(end - self.origin),
            other => other,
        }
    }

    /// Until [`piece_end`](Self::piece_end) may answer more. **Taken before that
    /// is asked**, it misses nothing the pass does after.
    pub fn moved(&self) -> Notified<'_> {
        self.pass.moved()
    }
}

/// One pass's, from one origin.
impl PartialEq for Placing {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::addr_eq(Arc::as_ptr(&self.pass), Arc::as_ptr(&other.pass))
            && self.origin == other.origin
    }
}

impl Eq for Placing {}

impl std::fmt::Debug for Placing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Placing").field("origin", &self.origin).finish_non_exhaustive()
    }
}

/// **Which of a source's parcels a read finds in memory, and what decoding one more
/// costs**: beside the advice of a source read by whole parcels, for the piece whose
/// reader is another's by then ([`PartitionRead::Whole`]). It asks before each read
/// past its own rows, and draws on its run's ledger for a decode that read would
/// make, no reader's charge holding it (`docs/design/decisions.md`, "D348").
#[derive(Clone)]
pub struct Decoded {
    stream: Arc<dyn Decodes>,
    /// Where what reads the stream begins in it ([`Partitioning::counted_from`]).
    origin: u64,
    /// What one decode holds: a parcel and its decoder.
    bytes: u64,
}

/// What a source answers of its parcels in memory ([`Decoded`]).
pub(crate) trait Decodes: Send + Sync {
    /// What keeps in memory every parcel a read of `range` comes to, each decoded
    /// or another reader's to decode now: `None` where the read would decode one.
    fn at_hand(&self, range: Range<u64>) -> Option<AtHand>;
}

/// **The parcels a read comes to, kept in memory until this drops**, so that the
/// read made meanwhile decodes none ([`Decoded::at_hand`]).
pub struct AtHand(
    #[expect(dead_code, reason = "held for its count")] Vec<Arc<dyn Any + Send + Sync>>,
);

impl AtHand {
    pub(crate) fn of(parcels: Vec<Arc<dyn Any + Send + Sync>>) -> Self {
        Self(parcels)
    }
}

impl Decoded {
    pub(crate) fn of(stream: Arc<dyn Decodes>, bytes: u64) -> Self {
        Self { stream, origin: 0, bytes }
    }

    /// What keeps every parcel a read of `range` comes to in memory until it is
    /// dropped, or `None` where that read would decode one.
    pub fn at_hand(&self, range: Range<u64>) -> Option<AtHand> {
        let at = |offset: u64| offset.saturating_add(self.origin);
        self.stream.at_hand(at(range.start)..at(range.end))
    }

    /// What one decode of its own holds beside every reader's charge.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// What it states, a source answering each question asked of it by another.
impl PartialEq for Decoded {
    fn eq(&self, other: &Self) -> bool {
        (self.origin, self.bytes) == (other.origin, other.bytes)
    }
}

impl Eq for Decoded {}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { origin, bytes, .. } = self;
        f.debug_struct("Decoded")
            .field("origin", origin)
            .field("bytes", bytes)
            .finish_non_exhaustive()
    }
}

/// **What alone keeps the first pass over a stream from decoding ahead of its
/// readers**, one reader then having the stream ([`Partitioning::held_back`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBack {
    /// Its rows are only passed, no reader gathering or checking them: one reader
    /// has it at any budget.
    RowsPassed,
    /// The budget of the runs reading it does not hold this, what the pass and the
    /// readers beside it would: a run holding [`WorkerMemory::at`] a count of it has
    /// that many workers, the pass's own among them.
    Budget(WorkerMemory),
}

/// A source's answer to [`ByteRangeSource::partitions`](crate::ByteRangeSource::partitions): where to split, what
/// one partition holds resident while it reads, and what a batch held across
/// reads pins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partitioning {
    boundaries: PartitionBoundaries,
    /// What concurrent readers of this source cost ([`WorkerMemory`]) — the
    /// per-worker term every constructor takes, with what [`Partitioning::pooling`]
    /// and the other builders add to it, or what [`Partitioning::costing`] put in its place.
    memory: WorkerMemory,
    /// What one piece of a leader's covers where the source may be
    /// cut [`PartitionBoundaries::Anywhere`] — **the cut width, stated apart
    /// from the charge** (`docs/design/decisions.md`, "D8"). Zero on
    /// [`PartitionBoundaries::At`], whose width is its boundaries'.
    piece_bytes: u64,
    retained: RetainedUnit,
    read: PartitionRead,
    /// Whether one reader is to read all that is read of it
    /// ([`Partitioning::by_one_reader`]).
    one_reader: bool,
    /// Where a leader's pieces end, of a stream still being indexed
    /// ([`Partitioning::placing`]).
    placing: Option<Placing>,
    /// Which of its parcels are in memory ([`Partitioning::decoded`]).
    decoded: Option<Decoded>,
    /// What alone leaves it to one reader, of a stream still being indexed
    /// ([`Partitioning::held_back`]).
    held_back: Option<HeldBack>,
}

impl Partitioning {
    /// Split anywhere, a leader's pieces `piece_bytes` wide, each reader
    /// holding `partition_bytes` — **two numbers, so the cut cannot follow
    /// the charge** (`docs/design/decisions.md`, "D8").
    pub fn anywhere(piece_bytes: u64, partition_bytes: u64) -> Self {
        Self {
            boundaries: PartitionBoundaries::Anywhere,
            memory: WorkerMemory::per_worker(partition_bytes),
            piece_bytes,
            retained: RetainedUnit::default(),
            read: PartitionRead::default(),
            one_reader: false,
            placing: None,
            decoded: None,
            held_back: None,
        }
    }

    /// Split only at `offsets`, which are sorted and deduplicated here so the
    /// ascending order the accessor promises is a property of the value rather
    /// than of every source that builds one.
    pub fn at(mut offsets: Vec<u64>, partition_bytes: u64) -> Self {
        offsets.sort_unstable();
        offsets.dedup();
        Self {
            boundaries: PartitionBoundaries::At(offsets),
            memory: WorkerMemory::per_worker(partition_bytes),
            piece_bytes: 0,
            retained: RetainedUnit::default(),
            read: PartitionRead::default(),
            one_reader: false,
            placing: None,
            decoded: None,
            held_back: None,
        }
    }

    /// One partition: this range is not to be split at all.
    pub fn single(partition_bytes: u64) -> Self {
        Self::at(Vec::new(), partition_bytes)
    }

    /// This advice, asked of a range of a file, for what reads a stretch of it
    /// beginning `origin` bytes in: each offset counted from there, and
    /// nothing else of it moved. The range asked of began no earlier.
    pub(crate) fn counted_from(mut self, origin: u64) -> Self {
        if let PartitionBoundaries::At(offsets) = &mut self.boundaries {
            offsets.iter_mut().for_each(|offset| *offset -= origin);
        }
        if let PartitionRead::Whole { starts } = &mut self.read {
            *starts = starts.iter().map(|start| start - origin).collect();
        }
        if let Some(placing) = &mut self.placing {
            placing.origin += origin;
        }
        if let Some(decoded) = &mut self.decoded {
            decoded.origin += origin;
        }
        self
    }

    /// State that `decoded` says which of its parcels are in memory.
    pub(crate) fn decoding(mut self, decoded: Decoded) -> Self {
        self.decoded = Some(decoded);
        self
    }

    /// **Which of its parcels a read finds in memory**, of an indexed source read by
    /// whole parcels ([`PartitionRead::Whole`]), and `None` of every other: one a
    /// pass still indexes bills the decode behind its frontier itself, one reader
    /// at a time making it (`docs/design/decisions.md`, "D344").
    pub fn decoded(&self) -> Option<&Decoded> {
        self.decoded.as_ref()
    }

    /// State that the stream is still being indexed, and `placing` where a
    /// leader's pieces of it end.
    pub(crate) fn placed_by(mut self, placing: Placing) -> Self {
        self.placing = Some(placing);
        self
    }

    /// **Where a leader's pieces end, of a stream still being indexed whose pass
    /// decodes ahead of its readers**: `None` of every other, whose advice says
    /// ([`Partitioning::piece_end`]).
    ///
    /// **The readers of one are a worker fewer than it bills**
    /// ([`Partitioning::worker_memory`]), the pass's decode being the other's.
    pub fn placing(&self) -> Option<&Placing> {
        self.placing.as_ref()
    }

    /// State that the stream is still being indexed, and left to one reader by
    /// `held_back` alone, where anything is.
    pub(crate) fn held_back_by(mut self, held_back: Option<HeldBack>) -> Self {
        self.held_back = held_back;
        self
    }

    /// **What alone keeps a stream's first pass from decoding ahead of its
    /// readers**, so that one reader is advised. `None` where the pass does go ahead
    /// ([`Partitioning::placing`]), and where the source would leave the stream to one
    /// reader whatever its rows and the budget (`docs/design/decisions.md`, "D64").
    pub fn held_back(&self) -> Option<HeldBack> {
        self.held_back
    }

    /// This advice, asked of the stretch of a file holding an entry's bytes among
    /// others, for the reader that copies the entry's out: cut at `offsets` of
    /// the entry, each read a chunk at a time and pinning that chunk, out of a
    /// parcel held between them where the file is read by its parcels, a reader
    /// holding `beside` bytes more than the file's does.
    pub(crate) fn copied_out(self, offsets: Vec<u64>, beside: u64) -> Self {
        let Self { memory, one_reader, read, .. } = self;
        let memory = memory.plus_per_worker(beside);
        let read = match read {
            PartitionRead::Chunked => PartitionRead::Chunked,
            PartitionRead::Whole { .. } | PartitionRead::Holding => PartitionRead::Holding,
        };
        Self { memory, one_reader, read, ..Self::at(offsets, 0) }
    }

    /// State that **one reader is to read all a plan reads of this range**,
    /// the pieces of it that plan keeps included, each reader more making the
    /// source decode what lies before its first piece again
    /// (`docs/design/decisions.md`, "D333"). One partition alone says the range
    /// is not cut, not who reads the runs a filter leaves of it.
    pub fn by_one_reader(mut self) -> Self {
        self.one_reader = true;
        self
    }

    /// Whether one reader is to read all that is read of this range
    /// ([`Partitioning::by_one_reader`]).
    pub fn is_one_readers(&self) -> bool {
        self.one_reader
    }

    /// State that what a retained batch pins on this source is `unit`, rather
    /// than the [`RetainedUnit::ReadChunk`] every constructor starts at.
    pub fn retaining(mut self, unit: RetainedUnit) -> Self {
        self.retained = unit;
        self
    }

    /// State how a worker should read one of these partitions, rather than the
    /// [`PartitionRead::Chunked`] every constructor starts at.
    pub fn reading(mut self, read: PartitionRead) -> Self {
        self.read = read;
        self
    }

    /// State that this source's pool retains `unit` bytes for every slot but
    /// the one a worker is filling, over a pool `depth` slots deep or one per
    /// worker — the parcel pool's retention list, and nothing every other
    /// source has ([`WorkerMemory`]).
    pub fn pooling(mut self, unit: u64, depth: usize) -> Self {
        self.memory = self.memory.pooling(unit, depth);
        self
    }

    /// State that what concurrent readers of this source cost is `memory`,
    /// whole, in place of the per-worker term its constructor took.
    pub(crate) fn costing(mut self, memory: WorkerMemory) -> Self {
        self.memory = memory;
        self
    }

    /// What concurrent readers of this source cost, as a shape a budget is
    /// solved against — [`Partitioning::partition_bytes`] is its per-worker
    /// term. `pgdt_query`'s `plan_partitions` builds a query's charge from it,
    /// and `pgdt_mapping::interior` reads it with a carried line
    /// ([`Partitioning::mapping_memory`]).
    pub fn worker_memory(&self) -> WorkerMemory {
        self.memory
    }

    /// What a mapping pass's readers of this source cost, each reading `chunk`
    /// bytes at a time: [`Partitioning::worker_memory`], and beside two of them or
    /// more, where a piece frees its reader before its last line ends
    /// ([`PartitionRead::Whole`]), a chunk of that line once
    /// (`docs/design/decisions.md`, "D340"). A replay's have no such piece; a pass
    /// still open bills its own.
    pub fn mapping_memory(&self, chunk: usize) -> WorkerMemory {
        match (&self.read, &self.placing) {
            (PartitionRead::Whole { .. }, None) => self.memory.carrying(chunk as u64),
            _ => self.memory,
        }
    }

    /// Where this source is willing to be split. Any offsets are ascending
    /// and deduplicated, [`Partitioning::at`] having made them so.
    pub fn boundaries(&self) -> &PartitionBoundaries {
        &self.boundaries
    }

    /// What one concurrent reader costs this source resident, in bytes:
    /// **the buffers the source itself allocates per partition**, and nothing
    /// else.
    ///
    /// For a plain file that is **one read chunk**, the buffer a reader
    /// holds while it scans, its window's pieces being
    /// `PLAIN_PARTITION_CHUNKS` of them apart from it
    /// ([`Partitioning::piece_end`]). For a parcel-path compressed one it
    /// is the parcel slot **once** — the parcel being decoded is the one the
    /// reader then retains — plus the chunk buffer a straddling read is
    /// assembled into, plus the decoder's own retention; for a piecewise one,
    /// the chunk and the decoder's retention alone. The rest of the
    /// retention list is shared and is [`WorkerMemory`]'s second term.
    ///
    /// **The decoder's own retention is a declared number rather than a
    /// guess**, the same whatever range is read and so charged once at
    /// construction: its codec's pulling footprint for a local file —
    /// `pgdt_xz_seek::Layout::decode_footprint()` for an `.xz` one — and the
    /// decoder's bytes and the widest parcel's compressed window for a fetched
    /// one. An `.xz` table records only the first block's dictionary per
    /// stream, so it is an estimate and not a ceiling; what cannot understate is the layout's
    /// `memlimit`, compared against each block's own declared dictionary
    /// before any backend object is built (`docs/design/decisions.md`, "D15").
    pub fn partition_bytes(&self) -> u64 {
        self.memory.bytes_per_worker()
    }

    /// What a batch this caller holds across reads pins on this source, which
    /// is what a sub-stream's span allowance is charged against — see
    /// [`RetainedUnit`], and `pgdt_query`'s `charged_span`, which is the
    /// one caller that reads it.
    pub fn retained_unit(&self) -> RetainedUnit {
        self.retained
    }

    /// How a worker should read one of these partitions — see
    /// [`PartitionRead`]. `pgdt_mapping::interior` alone reads it.
    pub fn partition_read(&self) -> &PartitionRead {
        &self.read
    }

    /// Whether a smaller read chunk makes one reader of this source cheaper —
    /// the question a plan note's `pgdt_query::PlanLever::SmallerReadChunk`
    /// answers of [`Partitioning::partition_bytes`].
    ///
    /// **Read off how a reader reads**: a [`PartitionRead::Chunked`] reader
    /// holds chunk buffers, so what it is charged is a count of chunks — the
    /// one chunk a plain file charges, and a compressed source's piecewise arm
    /// beside its decode or a [`PartitionRead::Holding`] one's beside its parcel. A
    /// [`PartitionRead::Whole`] reader holds
    /// the source's own parcel, a decoded parcel the chunk does not size, and a
    /// source charging nothing has no reader cost to lower.
    pub fn sized_by_read_chunk(&self) -> bool {
        !matches!(self.read, PartitionRead::Whole { .. }) && self.partition_bytes() > 0
    }

    /// How many partitions this advice describes, or `None` for
    /// [`PartitionBoundaries::Anywhere`], which is bounded by the caller's
    /// worker count rather than by the source.
    pub fn max_partitions(&self) -> Option<usize> {
        match &self.boundaries {
            PartitionBoundaries::Anywhere => None,
            PartitionBoundaries::At(offsets) => Some(offsets.len() + 1),
        }
    }

    /// Where a piece starting at `start` ends, never past `limit`
    /// (`pgdt_mapping::interior::run_region`) — **the cut size, which is not the
    /// memory charge**. Always past `start` where `limit` is, so a leader
    /// cutting pieces by it comes to an end.
    ///
    /// [`Partitioning::partition_bytes`] is what one reader *holds*; this is
    /// what one reader *covers*, computed apart on either arm so a change
    /// made for one cannot silently move the other
    /// (`docs/design/decisions.md`, "D8"): the width the source stated beside
    /// its charge where it may be cut [`PartitionBoundaries::Anywhere`]
    /// ([`Partitioning::anywhere`]), and otherwise the
    /// **`BOUNDARIED_PARTITION_PALLETS`-th boundary strictly past `start`**, so a
    /// piece begun inside a pallet ends with it.
    pub fn piece_end(&self, start: u64, limit: u64) -> u64 {
        match &self.boundaries {
            PartitionBoundaries::Anywhere => {
                start.saturating_add(self.piece_bytes.max(1)).min(limit)
            }
            // Searched for and not walked to: a block of many pallets is cut a
            // piece at a time, each asking this from where the last ended.
            PartitionBoundaries::At(offsets) => {
                let next = offsets.partition_point(|&at| at <= start);
                let end = next.saturating_add(BOUNDARIED_PARTITION_PALLETS - 1);
                offsets.get(end).map_or(limit, |&at| at.min(limit))
            }
        }
    }
}

/// Cut `range` into at most `want` pieces where `advice` permits, in ascending
/// order and tiling it exactly. `Anywhere` is cut evenly; `At(offsets)` at the
/// source's own boundaries, thinned to `want - 1` of them and evenly spaced
/// through the list when it offers more than the caller can use
/// (`docs/design/decisions.md`, "D15"). An empty `At` is the source declining
/// to be split, and it yields the range whole.
///
/// A query's rule (`pgdt_query`'s `cut_blocks`), whose pieces are all cut
/// before any is read; a leader's end one at a time ([`Partitioning::piece_end`]).
pub fn cut(range: Range<u64>, advice: &Partitioning, want: usize) -> Vec<Range<u64>> {
    if want <= 1 || range.start >= range.end {
        return vec![range];
    }
    let mut cuts: Vec<u64> = match advice.boundaries() {
        PartitionBoundaries::Anywhere => {
            let len = range.end - range.start;
            let want = want.min(usize::try_from(len).unwrap_or(usize::MAX)).max(1);
            (1..want as u64).map(|i| range.start + len * i / want as u64).collect()
        }
        PartitionBoundaries::At(offsets) => {
            let inside: Vec<u64> =
                offsets.iter().copied().filter(|&o| o > range.start && o < range.end).collect();
            let take = (want - 1).min(inside.len());
            // `n` offers describe `n + 1` pieces, and what is spread evenly
            // is the **pieces**, not the offers: with four offers and three
            // wanted groups the cuts fall after the second and fourth piece.
            // `ceil` rounds that the right way and keeps the picks strictly
            // increasing, so `cuts.dedup()` below is a no-op on this arm — as
            // it is on the other, once `want` is clamped to the length.
            (1..=take).map(|j| inside[(j * (inside.len() + 1)).div_ceil(take + 1) - 1]).collect()
        }
    };
    cuts.dedup();
    let mut out = Vec::with_capacity(cuts.len() + 1);
    let mut start = range.start;
    for cut in cuts {
        out.push(start..cut);
        start = cut;
    }
    out.push(start..range.end);
    out
}

#[cfg(test)]
mod tests;
