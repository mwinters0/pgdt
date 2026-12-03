//! What a read will hold, answered before a byte of it is read: a bulk read
//! over a range, [`RangePlan`], and one decode of the whole file, the footprint
//! `Layout` publishes.
//!
//! A bulk read is bounded by two numbers the caller supplies — a worker count
//! and a byte budget, [`Bulk`] — and **whichever binds first wins**. The worker
//! count is the caller's because the right one is a property of their device and
//! their build, which this crate cannot see; the byte budget is there because a
//! worker count cannot be promised to a memory cgroup, where the same count is
//! 192 MiB on a file of 24 MiB blocks and 1 GiB on a file of 128 MiB ones.
//!
//! [`RangePlan`] is the answer, and it is readable **before the read starts**:
//! how many workers the two numbers admit over *this* range, and exactly how
//! many bytes that will hold. It costs no source read and no decode — the seek
//! table already carries every block size the arithmetic needs, **and since the
//! walk fills [`StreamEntry::first_block_dict_size`](crate::StreamEntry::first_block_dict_size)
//! that includes the decoder's own dictionary**. See
//! `docs/design/decisions.md`, "D252" and "D253".
//!
//! **A budget too small even for one worker clamps to one and reports.** It
//! never refuses: a caller told *"1 worker, 142.4 MiB, which exceeds the budget
//! you set"* can fall back to its own streaming decoder, which holds a
//! dictionary and a chunk and never materializes a block at all, where a caller
//! handed an error has a number it must recover from the block sizes itself.
//!
//! **The whole-file footprint is priced here too**: what one positioned decode
//! holds beyond the caller's buffer — the dictionary the file's streams
//! declare, the compressed input chunk, and the backend's own state. Two of the
//! three terms are facts about the file and the third is a fact about whoever
//! decodes it, so none of it is public: `Layout` and [`RangePlan`] supply the
//! backend they will decode with. `docs/design/decisions.md`, "D223" and
//! "D240"; the dictionary term's limit is `KD214`.

use core::ops::Range;

use crate::backend::Backend;
use crate::decode::INPUT_CHUNK;
use crate::table::{BlockEntry, SeekTable};

/// The two numbers a bulk read is bounded by: a worker count and a byte budget.
///
/// **Neither is defaulted.** The worker count is required because the right
/// value is a property of the device and the build — the same file saturates at
/// about 8 workers in the default build and about 17 in the unsafe-free one, and
/// on tmpfs or NVMe there is no such cap at all — so a value derived from the
/// machine would be this crate making the caller's device-awareness decision
/// from underneath it. The budget is required because bytes are the unit a
/// memory cgroup is denominated in, and it is the only one of the two that can
/// be promised to one.
///
/// A caller with no memory bound passes [`u64::MAX`], which is a budget that
/// binds on nothing; a caller with no opinion on the worker count has one to
/// form, and this type is where they are told so.
///
/// ```
/// use pgdt_xz_seek::Bulk;
///
/// // Eight workers, inside a 512 MiB cgroup.
/// let bulk = Bulk::new(8, 512 << 20);
/// assert_eq!(bulk.workers(), 8);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bulk {
    workers: usize,
    budget: u64,
}

impl Bulk {
    /// `workers` decoders at most, inside `budget_bytes` of memory.
    ///
    /// A worker count of zero is read as one — the floor every plan clamps to —
    /// rather than being an error, for the same reason a range past the end of
    /// the file clamps: it is a shape a caller's own arithmetic produces, and an
    /// error would only make them do that arithmetic twice.
    pub const fn new(workers: usize, budget_bytes: u64) -> Bulk {
        Bulk { workers, budget: budget_bytes }
    }

    /// The worker count asked for, as it was passed.
    ///
    /// [`RangePlan::workers`] is the count a range actually admits, which is
    /// this one clamped by the budget and by how many blocks there are to work
    /// on.
    pub fn workers(self) -> usize {
        self.workers
    }

    /// The byte budget, as it was passed.
    pub fn budget(self) -> u64 {
        self.budget
    }
}

/// What a bulk read over one range will hold, and how many workers it admits.
///
/// Produced by [`Reader::plan_range`](crate::Reader::plan_range) from a
/// [`Bulk`] and a range, and carried by the read that
/// [`Reader::read_range`](crate::Reader::read_range) hands back
/// ([`RangeRead::plan`](crate::RangeRead::plan)). Every field is arithmetic over
/// the seek table: no byte of the source is read to produce one, so a caller can
/// plan a read it then decides not to make.
///
/// **The footprint is what the read holds at once, not what it allocates over
/// its life.** Per worker: one decoded block, one compressed window, and the
/// decoder itself — its LZMA2 dictionary plus the backend's own state. Beyond
/// one worker there are two spare compressed windows besides, so that the stage
/// fetching them always has somewhere to put the next block while every worker
/// is busy.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use std::sync::Arc;
/// use pgdt_xz_seek::{Bulk, Reader};
///
/// let reader = Reader::new(Arc::new(std::fs::File::open("dump.xz")?))?;
/// let plan = reader.plan_range(0..40 << 30, Bulk::new(8, 512 << 20));
/// if !plan.fits() {
///     eprintln!(
///         "{} worker(s), {} bytes, which exceeds the budget",
///         plan.workers(),
///         plan.footprint()
///     );
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangePlan {
    /// [`Bulk::workers`], unclamped, so a caller can see that it was clamped.
    requested_workers: usize,
    /// The count the budget and the work admit. Never zero.
    workers: usize,
    /// How many blocks the range covers.
    blocks: usize,
    /// [`Bulk::budget`].
    budget: u64,
    /// The largest block the range covers, in uncompressed bytes.
    slot: u64,
    /// The largest block the range covers, in compressed bytes — header, payload,
    /// padding and check, which is what a fetch of that block asks for.
    window: u64,
    /// The decoder one worker holds: the largest LZMA2 dictionary any stream
    /// this range touches declares, plus the backend's own state. Zero for a
    /// range covering no blocks, which builds no decoder.
    decoder: u64,
}

impl RangePlan {
    /// The plan for `range` under `bulk`, from the table alone.
    ///
    /// `backend` and `memlimit` are the reader's, and they enter for the
    /// decoder term alone: the backend fixes its own state, and `memlimit` is
    /// what a stream whose first block header did not parse is charged.
    pub(crate) fn new(
        table: &SeekTable,
        range: Range<u64>,
        bulk: Bulk,
        backend: Backend,
        memlimit: u64,
    ) -> RangePlan {
        let indices = table.blocks_in(range);
        let blocks = indices.len();
        let mut slot = 0u64;
        let mut window = 0u64;
        for block in &table.blocks[indices.clone()] {
            slot = slot.max(block.uncompressed_size);
            window = window.max(block.total_size());
        }
        let decoder = if blocks == 0 {
            0
        } else {
            max_dict_over(table, indices, memlimit).saturating_add(backend.decoder_state_bytes())
        };
        RangePlan::derive(blocks, slot, window, decoder, bulk)
    }

    /// The arithmetic, over the four numbers it is arithmetic in.
    ///
    /// Split out from [`RangePlan::new`] so that the sizes a real file has —
    /// 24 MiB blocks against 1.29 MB windows and an 8 MiB dictionary, 128 MiB
    /// against 6.7 MB — can be pinned without a fixture that shape, which no
    /// generated corpus will ever hold.
    // xz: XZ22 — a budget too small for one worker clamps to one and reports, as
    // `xz`'s soft limit does
    fn derive(blocks: usize, slot: u64, window: u64, decoder: u64, bulk: Bulk) -> RangePlan {
        let unit = slot.saturating_add(window).saturating_add(decoder);
        // A range covering no blocks holds nothing, so nothing binds; one
        // worker is still what is reported, because the floor is one worker and
        // not zero.
        let admitted =
            if unit == 0 { usize::MAX } else { admitted_workers(unit, window, bulk.budget) };
        let workers = bulk.workers.max(1).min(blocks.max(1)).min(admitted).max(1);
        RangePlan {
            requested_workers: bulk.workers,
            workers,
            blocks,
            budget: bulk.budget,
            slot,
            window,
            decoder,
        }
    }

    /// How many workers this range admits under the budget it was planned with.
    ///
    /// **Never zero, and never more than the range has blocks for.** It is
    /// [`Bulk::workers`] clamped three ways: by the budget, by the block count —
    /// a two-block range cannot occupy eight workers however much memory there
    /// is — and by the floor of one, which is what a budget too small for a
    /// single worker clamps to.
    pub fn workers(self) -> usize {
        self.workers
    }

    /// The worker count that was asked for, whether or not it was admitted.
    ///
    /// `plan.workers() < plan.requested_workers()` is the whole of "you were
    /// clamped"; comparing [`RangePlan::workers`] with [`RangePlan::blocks`]
    /// says whether it was the work that bound rather than the budget, and
    /// [`RangePlan::fits`] is false only where the budget bound below one
    /// worker.
    pub fn requested_workers(self) -> usize {
        self.requested_workers
    }

    /// How many blocks the range covers.
    ///
    /// The same number as
    /// [`SeekTable::blocks_in`](crate::SeekTable::blocks_in)'s, and the reason a
    /// caller may be given fewer workers than it asked for even under an
    /// unbounded budget.
    pub fn blocks(self) -> usize {
        self.blocks
    }

    /// The byte budget this plan was made under.
    pub fn budget(self) -> u64 {
        self.budget
    }

    /// The bytes the read holds at once, at [`RangePlan::workers`] workers.
    ///
    /// `workers × (decoded slot + compressed window + decoder)`, plus two spare
    /// compressed windows above one worker. Zero for a range covering no
    /// blocks, which allocates nothing at all.
    ///
    /// **No decoder on this path owns an input buffer.** Every block is fetched
    /// whole into its window and decoded out of it, at every worker count, so
    /// the 1 MiB chunk a *positioned* read holds — [`Reader::input_chunk_bytes`](crate::Reader::input_chunk_bytes)
    /// — is not a term here.
    ///
    /// **The decoder's dictionary is in it**, read off
    /// [`StreamEntry::first_block_dict_size`](crate::StreamEntry::first_block_dict_size)
    /// over the streams this range touches, so the whole a bulk read holds is
    /// this one number. It is **not a sound ceiling**: a stream whose later
    /// block declares a larger dictionary than its first is charged the first's
    /// — `KD214`. The number that cannot understate is
    /// [`Builder::memlimit`](crate::Builder::memlimit) per worker, which is a
    /// refusal threshold about the file rather than a charge for this read, and
    /// which the decode compares against each block's own declared dictionary
    /// before any backend object is built.
    pub fn footprint(self) -> u64 {
        let unit = self.slot.saturating_add(self.window).saturating_add(self.decoder);
        let spares = if self.workers > 1 { self.window.saturating_mul(2) } else { 0 };
        (self.workers as u64).saturating_mul(unit).saturating_add(spares)
    }

    /// Whether [`RangePlan::footprint`] is inside [`RangePlan::budget`].
    ///
    /// **False is not an error and does not stop the read.** It is the
    /// clamp-and-report case: the plan is already down to one worker and one
    /// worker still costs more than the budget allows, which is a number the
    /// caller acts on — usually by falling back to a decoder that never
    /// materializes a whole block.
    pub fn fits(self) -> bool {
        self.footprint() <= self.budget
    }

    /// The decoded-block slot, in bytes: the largest block **this range
    /// covers**, not the largest in the file.
    ///
    /// There is one per worker. A three-block range in a file whose largest
    /// block is 128 MiB is planned — and read — against its own three blocks.
    pub fn decoded_slot_bytes(self) -> u64 {
        self.slot
    }

    /// One compressed window, in bytes: the largest block the range covers,
    /// measured as
    /// [`BlockTask::compressed_range`](crate::BlockTask::compressed_range) is —
    /// header, payload, padding and check.
    pub fn compressed_window_bytes(self) -> u64 {
        self.window
    }

    /// How many compressed windows are held at once.
    ///
    /// [`RangePlan::workers`] plus two above one worker, and exactly one at one
    /// worker, where nothing is fetching ahead. The two spares are what let a
    /// fetch overlap a decode: without them there would be nowhere to put block
    /// *k+1* while every worker is busy, so each worker's next block would begin
    /// with a cold source read.
    ///
    /// **One at one worker is what the read holds**, not a charge standing in
    /// for one: the calling thread fetches each block into a window of its own
    /// and reuses it, which is the same fetch the pool's stage makes.
    pub fn compressed_windows(self) -> usize {
        if self.workers > 1 { self.workers + 2 } else { 1 }
    }

    /// The decoder one worker holds, in bytes: its LZMA2 dictionary plus the
    /// backend's own state.
    ///
    /// The third term of the per-worker cost and, on a real file, the second
    /// largest — 8 MiB of dictionary against a 24 MiB slot. The dictionary is
    /// the largest any stream **this range touches** declares, on the same
    /// range-scoped reading as [`RangePlan::decoded_slot_bytes`]; the state is a
    /// constant of the backend the reader was built with.
    ///
    /// Zero for a range covering no blocks, where no decoder is built. It is the
    /// only term that is not read off a block, which is why it is the one that
    /// can be wrong: see [`RangePlan::footprint`].
    pub fn decoder_bytes(self) -> u64 {
        self.decoder
    }
}

/// The largest worker count whose footprint fits `budget`, or zero.
///
/// Piecewise because the two spare windows are the fetch stage's and one worker
/// has no fetch stage: the general term is `n × unit + 2 × window`, and the
/// one-worker term is `unit` alone.
fn admitted_workers(unit: u64, window: u64, budget: u64) -> usize {
    let with_spares = budget.checked_sub(window.saturating_mul(2)).map_or(0, |left| left / unit);
    if with_spares >= 2 {
        usize::try_from(with_spares).unwrap_or(usize::MAX)
    } else if budget >= unit {
        1
    } else {
        0
    }
}

/// The largest LZMA2 dictionary any stream holding one of `blocks` declares,
/// with `memlimit` standing in for a stream whose first block header did not
/// parse.
///
/// The **range** form of [`decode_footprint`]'s dictionary term,
/// and the one [`RangePlan`] charges: every other size a
/// plan is built from is the range's own and not the file's, so a three-block
/// range inside a 64 KiB-dictionary stream is not priced against the 64 MiB
/// stream beside it.
///
/// Two binary searches and a scan of the streams between them. Streams are
/// ordered by compressed offset like the blocks inside them, so the endpoints
/// are found the way `Reader::check_of` finds one block's; the scan between
/// them is bounded by the block count the caller already iterates, since a
/// stream holding one of `blocks` holds at least one.
///
/// Zero for an empty range, which holds no decoder at all — the file-wide
/// query's *"never zero"* floor is the backend term, and that is added by
/// whoever charges it.
// xz: XZ23 — a stream's first block declares the dictionary its later blocks
// do, unless the producer changed the chain
pub(crate) fn max_dict_over(table: &SeekTable, blocks: Range<usize>, memlimit: u64) -> u64 {
    if blocks.is_empty() || table.streams.is_empty() {
        return 0;
    }
    let first = table.blocks[blocks.start].compressed_offset;
    let last = table.blocks[blocks.end - 1].compressed_offset;
    let lo = table.streams.partition_point(|s| s.compressed_offset <= first).saturating_sub(1);
    let hi = table.streams.partition_point(|s| s.compressed_offset <= last).max(lo + 1);
    table.streams[lo..hi]
        .iter()
        .map(|s| s.first_block_dict_size.unwrap_or(memlimit))
        .max()
        .unwrap_or(0)
}

/// What one decode of this file retains beyond the caller's output buffer,
/// under `backend` and `memlimit`.
///
/// The derivation behind [`Reader::decode_footprint`](crate::Reader::decode_footprint),
/// and **private on purpose**: two of its three terms are facts about the
/// file and the third is a fact about whoever decodes it, so a public
/// `SeekTable` method taking a backend would let a caller charge for one
/// backend while running the other. The reader supplies its own, and there
/// is no second statement of it to keep in step.
///
/// ```text
/// dictionary = max over streams of first_block_dict_size, or memlimit where unknown
/// chunk      = min(INPUT_CHUNK, the largest block's whole compressed extent)
/// state      = Backend::decoder_state_bytes()
/// ```
///
/// **The dictionary term is a very good estimate and not a ceiling.** It is
/// exact for every file whose producer did not vary a filter chain
/// mid-stream and understates for the rest, which is `KD214`; the ceiling
/// that is sound is `memlimit`, which the decode compares against **each
/// block's own** declared dictionary before a backend object is built, so an
/// understatement is a clean
/// [`Error::MemoryLimitExceeded`](crate::Error::MemoryLimitExceeded) and
/// never an overrun.
///
/// **A stream whose dictionary is unknown is charged `memlimit`**, because
/// the two errors are not symmetric: under-charging spends memory the caller
/// did not allow, over-charging admits fewer workers. `None` arises in
/// exactly one way — a first block header that did not parse — and the rest
/// of that stream can still declare anything up to the limit.
///
/// **The two file terms are maximised independently**, which over-charges a
/// file whose largest block is not in its largest-dictionary stream. That is
/// the cheap direction, and one number per file is what the consumer asked
/// for.
///
/// The chunk term uses the padded `total_size()` because [`BlockEntry`]
/// carries no header size, so it is conservative by one block header —
/// `RangePlan` computes its own the same way and for the same reason.
///
/// **Never zero**, even for a file with no blocks: the backend term is
/// unconditional, so a caller dividing a budget by this cannot divide by
/// zero.
pub(crate) fn decode_footprint(table: &SeekTable, backend: Backend, memlimit: u64) -> u64 {
    decoder_bytes(table, backend, memlimit).saturating_add(input_chunk(table))
}

/// The dictionary and state terms of [`decode_footprint`],
/// without the chunk.
///
/// Published as [`Reader::decoder_bytes`](crate::Reader::decoder_bytes).
/// The split is here rather than left to a caller's subtraction so that a
/// fourth term, if one ever arrives, is placed by this crate on one side or
/// the other instead of being inherited silently by everyone who wrote
/// `decode_footprint() - input_chunk_bytes()`.
///
/// **Never zero**, for the reason the sum is never zero: the backend term is
/// unconditional.
// xz: XZ24 — one decoder's non-dictionary allocation is a per-backend
// constant
pub(crate) fn decoder_bytes(table: &SeekTable, backend: Backend, memlimit: u64) -> u64 {
    let dictionary = table
        .streams
        .iter()
        .map(|s| s.first_block_dict_size.unwrap_or(memlimit))
        .max()
        .unwrap_or(0);
    dictionary.saturating_add(backend.decoder_state_bytes())
}

/// The chunk term of [`decode_footprint`], on its own.
///
/// Published as [`Reader::input_chunk_bytes`](crate::Reader::input_chunk_bytes),
/// which is what keeps the terms of that sum a caller can name reachable
/// separately — the dictionary is a public field, the backend's own state is
/// deliberately not published on its own (XZ24), and the two of them
/// together are [`decoder_bytes`], which is what a caller whose
/// source lends charges instead of the whole sum.
///
/// Zero for a file with no blocks, where the sum's *"never zero"* floor is
/// the backend term alone.
pub(crate) fn input_chunk(table: &SeekTable) -> u64 {
    table.blocks.iter().map(BlockEntry::total_size).max().unwrap_or(0).min(INPUT_CHUNK as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::Check;
    use crate::table::StreamEntry;

    /// The koji multistream file's shape: 24 MiB blocks, 1.29 MB compressed.
    const KOJI_24: (u64, u64) = (24 << 20, 1_290_000);
    /// The recompressed one's: 128 MiB blocks, 6.7 MB compressed.
    const KOJI_128: (u64, u64) = (128 << 20, 6_700_000);
    /// A budget of 512 MiB, which is the cgroup the first downstream runs in.
    const CGROUP: u64 = 512 << 20;
    /// One decoder on either koji file under `liblzma`: the 8 MiB dictionary
    /// both declare, plus that backend's own state.
    ///
    /// Written out rather than called, for the same reason the two shapes above
    /// are: these tests are the arithmetic over numbers a real file has, and
    /// `Backend::decoder_state_bytes` is a struct layout that moves with a
    /// compiler. What holds it against an allocation is `tests/footprint.rs`.
    const KOJI_DECODER: u64 = (8 << 20) + 34_592;

    fn plan_for((slot, window): (u64, u64), workers: usize, budget: u64) -> RangePlan {
        RangePlan::derive(1 << 20, slot, window, KOJI_DECODER, Bulk::new(workers, budget))
    }

    /// One worker's three buffers at one of the two koji shapes.
    fn unit_of((slot, window): (u64, u64)) -> u64 {
        slot + window + KOJI_DECODER
    }

    /// The two counts the two real files' shapes admit, dictionary included.
    ///
    /// This is the arithmetic's headline claim — *"this file's 128 MiB blocks
    /// admit 3 workers under your 512 MB budget"* — and the corpus has no file
    /// of either shape, so the numbers are pinned here or nowhere.
    #[test]
    fn the_budget_admits_fifteen_workers_on_one_real_file_and_three_on_the_other() {
        let plan = plan_for(KOJI_24, 64, CGROUP);
        assert_eq!(plan.workers(), 15);
        assert!(plan.fits());
        assert!(plan.footprint() <= CGROUP);
        assert_eq!(plan.decoder_bytes(), KOJI_DECODER);
        // And one more would not.
        assert!(16 * unit_of(KOJI_24) + 2 * KOJI_24.1 > CGROUP);

        let plan = plan_for(KOJI_128, 64, CGROUP);
        assert_eq!(plan.workers(), 3);
        assert!(plan.fits());
        assert_eq!(plan.compressed_windows(), 5);
        assert_eq!(plan.footprint(), 3 * unit_of(KOJI_128) + 2 * KOJI_128.1);
    }

    /// The worker count binds where it is the smaller of the two.
    #[test]
    fn a_worker_count_under_what_the_budget_admits_is_what_runs() {
        let plan = plan_for(KOJI_24, 4, CGROUP);
        assert_eq!(plan.workers(), 4);
        assert_eq!(plan.requested_workers(), 4);
        assert_eq!(plan.compressed_windows(), 6);
        assert!(plan.fits());
        assert_eq!(plan.footprint(), 4 * unit_of(KOJI_24) + 2 * KOJI_24.1);
    }

    /// A budget too small for one worker clamps to one and reports the number.
    ///
    /// The reason `fits()` exists at all: the plan is a sentence with a number
    /// in it, not a refusal.
    #[test]
    fn a_budget_too_small_for_one_worker_clamps_to_one_and_says_so() {
        let plan = plan_for(KOJI_128, 8, 100 << 20);
        assert_eq!(plan.workers(), 1);
        assert_eq!(plan.requested_workers(), 8);
        assert!(!plan.fits());
        // One worker: one slot, one window, one decoder, no spares.
        assert_eq!(plan.compressed_windows(), 1);
        assert_eq!(plan.footprint(), unit_of(KOJI_128));

        // The floor holds however small the budget is, including zero.
        let plan = plan_for(KOJI_128, 8, 0);
        assert_eq!(plan.workers(), 1);
        assert!(!plan.fits());
    }

    /// Two workers are admitted only with their spare windows paid for.
    ///
    /// The step from one worker to two costs a unit *and* two spare windows, so
    /// a budget between the two is a one-worker budget — which is the piecewise
    /// half of the arithmetic and the easiest thing to get wrong.
    #[test]
    fn the_step_to_two_workers_pays_for_the_spares() {
        let (_, window) = KOJI_24;
        let two = 2 * unit_of(KOJI_24) + 2 * window;

        assert_eq!(plan_for(KOJI_24, 8, two).workers(), 2);
        assert_eq!(plan_for(KOJI_24, 8, two - 1).workers(), 1);
        // ... and one worker fits comfortably inside that, so the report at
        // `two - 1` is a fit rather than the clamp-and-report case.
        assert!(plan_for(KOJI_24, 8, two - 1).fits());
    }

    /// The work binds too: a range cannot use more workers than it has blocks.
    #[test]
    fn a_range_admits_no_more_workers_than_it_covers_blocks() {
        let bulk = Bulk::new(8, u64::MAX);
        let workers =
            |blocks| RangePlan::derive(blocks, KOJI_24.0, KOJI_24.1, KOJI_DECODER, bulk).workers();
        assert_eq!(workers(2), 2);
        assert_eq!(workers(1), 1);
        assert_eq!(workers(9), 8);
    }

    /// A range covering no blocks holds nothing, and still reports one worker.
    ///
    /// The empty, inverted and past-the-end ranges all arrive here as zero
    /// blocks, and `RangeRead` allocates nothing for any of them — so a
    /// footprint of zero is the true number rather than a floor.
    #[test]
    fn an_empty_range_costs_nothing_and_fits_every_budget() {
        for budget in [0, 1, CGROUP, u64::MAX] {
            let plan = RangePlan::derive(0, 0, 0, 0, Bulk::new(8, budget));
            assert_eq!(plan.blocks(), 0);
            assert_eq!(plan.workers(), 1);
            assert_eq!(plan.decoder_bytes(), 0);
            assert_eq!(plan.footprint(), 0);
            assert!(plan.fits(), "an empty range does not fit {budget}");
        }
    }

    /// A worker count of zero is one, not zero and not an error.
    #[test]
    fn a_worker_count_of_zero_is_read_as_one() {
        let plan = plan_for(KOJI_24, 0, CGROUP);
        assert_eq!(plan.workers(), 1);
        assert_eq!(plan.requested_workers(), 0);
        assert!(plan.fits());
    }

    /// A worker costs its three buffers and no input chunk.
    ///
    /// Every fixture in the corpus is this shape — 64 KiB blocks compressing to
    /// a few kilobytes — and the plan charged a fourth term here until the range
    /// read fetched whole blocks at every worker count. A megabyte of imaginary
    /// input buffer per worker is what this asserts is gone: at these sizes the
    /// chunk would have been the block's own 4,000 bytes, so the arithmetic is
    /// checked at the shape where the missing term is small rather than at the
    /// one where it is a whole megabyte.
    #[test]
    fn a_worker_is_charged_three_buffers_and_no_input_chunk() {
        let dict = 1 << 20;
        let plan = RangePlan::derive(256, 64 << 10, 4_000, dict, Bulk::new(4, u64::MAX));
        assert_eq!(plan.workers(), 4);
        assert_eq!(plan.footprint(), 4 * ((64 << 10) + 4_000 + dict) + 2 * 4_000);
    }

    /// A hand-built table's absurd block sizes saturate rather than wrap.
    ///
    /// The table is a plain value with public fields, so nothing stops a caller
    /// handing back a block claiming `u64::MAX` uncompressed bytes; the plan is
    /// arithmetic over exactly those fields and must not overflow on one.
    #[test]
    fn absurd_block_sizes_saturate() {
        let plan = RangePlan::derive(4, u64::MAX, u64::MAX, u64::MAX, Bulk::new(8, u64::MAX));
        assert_eq!(plan.workers(), 1);
        assert_eq!(plan.footprint(), u64::MAX);
        assert!(plan.fits());
    }

    /// A table of one stream per entry, each carrying one block of `block` bytes
    /// uncompressed and `window` bytes of whole compressed extent.
    ///
    /// The real shapes this has to price — 24 MiB blocks behind 1.29 MB windows
    /// under an 8 MiB dictionary — are six times the whole generated corpus, so
    /// they are pinned here rather than against a fixture, exactly as
    /// `RangePlan`'s two counts are.
    fn dict_table(streams: &[(Option<u64>, u64, u64)]) -> SeekTable {
        let mut blocks = Vec::new();
        let mut entries = Vec::new();
        let mut c = 0u64;
        let mut u = 0u64;
        for &(dict, block, window) in streams {
            entries.push(StreamEntry {
                compressed_offset: c,
                uncompressed_offset: u,
                compressed_size: window + 36,
                uncompressed_size: block,
                check: Check::Crc64,
                padding: 0,
                first_block: blocks.len(),
                block_count: 1,
                first_block_dict_size: dict,
            });
            blocks.push(BlockEntry {
                compressed_offset: c + 12,
                uncompressed_offset: u,
                unpadded_size: window,
                uncompressed_size: block,
            });
            c += window + 36;
            u += block;
        }
        SeekTable { compressed_file_size: c, streams: entries, blocks }
    }

    /// The three terms, and the two ways the file half of them is taken.
    ///
    /// The koji multistream shape is the row that matters: an 8 MiB dictionary
    /// behind 24 MiB blocks whose compressed extent is past the input chunk, so
    /// the chunk term is the whole 1 MiB.
    #[test]
    fn the_footprint_is_the_dictionary_the_chunk_and_the_backend() {
        let koji = dict_table(&[(Some(8 << 20), 24 << 20, 1_290_000)]);
        assert_eq!(
            decode_footprint(&koji, crate::Backend::Liblzma, 64 << 20),
            (8 << 20) + (1 << 20) + 34_592
        );
        assert_eq!(
            decode_footprint(&koji, crate::Backend::Xz4rust, 64 << 20),
            (8 << 20) + (1 << 20) + 30_680
        );

        // A block whose whole extent is below the chunk caps it: the buffer is
        // filled with what is left, and a block shorter than a chunk is read in
        // one.
        let small = dict_table(&[(Some(64 << 10), 64 << 10, 26_164)]);
        assert_eq!(
            decode_footprint(&small, crate::Backend::Liblzma, 64 << 20),
            (64 << 10) + 26_164 + 34_592
        );

        // The dictionary is the largest any stream declares, not the first
        // stream's and not the last's.
        let mixed = dict_table(&[
            (Some(64 << 10), 1 << 10, 500),
            (Some(1 << 20), 1 << 10, 500),
            (Some(4 << 10), 1 << 10, 500),
        ]);
        assert_eq!(
            decode_footprint(&mixed, crate::Backend::Liblzma, 64 << 20),
            (1 << 20) + 500 + 34_592
        );

        // The two file terms are maximised independently, which over-charges a
        // file whose largest block is not in its largest-dictionary stream.
        // That is the cheap direction and it is deliberate.
        let apart = dict_table(&[(Some(1 << 20), 1 << 10, 500), (Some(4 << 10), 1 << 10, 900)]);
        assert_eq!(
            decode_footprint(&apart, crate::Backend::Liblzma, 64 << 20),
            (1 << 20) + 900 + 34_592
        );
    }

    /// The absent dictionary is the memory limit, and nothing else reaches for
    /// it.
    #[test]
    fn a_stream_with_no_known_dictionary_is_charged_the_memory_limit() {
        let unknown = dict_table(&[(None, 1 << 10, 500)]);
        assert_eq!(
            decode_footprint(&unknown, crate::Backend::Liblzma, 64 << 20),
            (64 << 20) + 500 + 34_592
        );
        // And the limit is a charge, not a clamp: a stream declaring more than
        // the limit is charged what it declares, since `memlimit` refuses that
        // block rather than shrinking it.
        let over = dict_table(&[(Some(64 << 20), 1 << 10, 500)]);
        assert_eq!(
            decode_footprint(&over, crate::Backend::Liblzma, 1 << 20),
            (64 << 20) + 500 + 34_592
        );
        // Zero is a dictionary. A stream whose chain names no LZMA2 filter, and
        // a stream with no blocks, are both charged nothing for one.
        let none_declared = dict_table(&[(Some(0), 1 << 10, 500)]);
        assert_eq!(
            decode_footprint(&none_declared, crate::Backend::Liblzma, 64 << 20),
            500 + 34_592
        );
    }

    /// Never zero, and never wrapped.
    ///
    /// A caller divides a budget by this, so a file with no blocks must not
    /// answer zero; and the table is a plain value a caller can hand back with
    /// anything in it, so the sum saturates.
    #[test]
    fn the_footprint_is_never_zero_and_never_wraps() {
        let empty = dict_table(&[]);
        assert_eq!(decode_footprint(&empty, crate::Backend::Liblzma, 64 << 20), 34_592);
        let no_blocks = SeekTable { blocks: Vec::new(), ..dict_table(&[(Some(0), 0, 0)]) };
        assert_eq!(decode_footprint(&no_blocks, crate::Backend::Liblzma, 64 << 20), 34_592);

        let absurd = dict_table(&[(Some(u64::MAX), 1 << 10, 500)]);
        assert_eq!(decode_footprint(&absurd, crate::Backend::Liblzma, 64 << 20), u64::MAX);
    }

    #[test]
    fn the_range_form_of_the_dictionary_is_the_streams_the_range_touches() {
        // Four streams of one block each, 100 uncompressed bytes apiece.
        let t = dict_table(&[
            (Some(64 << 10), 100, 200),
            (Some(8 << 20), 100, 200),
            (None, 100, 200),
            (Some(1 << 20), 100, 200),
        ]);
        let limit = 64 << 20;

        // Each stream alone.
        assert_eq!(max_dict_over(&t, 0..1, limit), 64 << 10);
        assert_eq!(max_dict_over(&t, 1..2, limit), 8 << 20);
        assert_eq!(max_dict_over(&t, 3..4, limit), 1 << 20);

        // A run that crosses one boundary takes the larger of the two, and one
        // that crosses into the unknown stream takes the limit — which is the
        // whole file's answer here.
        assert_eq!(max_dict_over(&t, 0..2, limit), 8 << 20);
        assert_eq!(max_dict_over(&t, 2..4, limit), limit);
        assert_eq!(max_dict_over(&t, 0..4, limit), limit);
        assert_eq!(
            max_dict_over(&t, 0..4, limit),
            decode_footprint(&t, crate::Backend::Liblzma, limit) - 200 - 34_592,
            "over every block it is the file-wide query's own dictionary term"
        );

        // A range covering no block holds no decoder, so there is nothing to
        // charge — the file-wide query's "never zero" floor is the backend term,
        // which is added by whoever charges it.
        assert_eq!(max_dict_over(&t, 0..0, limit), 0);
        assert_eq!(max_dict_over(&t, 2..2, limit), 0);
    }
}
