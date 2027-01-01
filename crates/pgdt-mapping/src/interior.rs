//! The interior split (`docs/design/decisions.md`, "D52"): an open `COPY`
//! block's interior cut where its source says it may be, handed out one piece
//! and then one more at each folded, or at its width at once where its end is
//! stated, up to as many at once as its width, one whose own rows are read
//! beside them, and folded until one piece holds the terminator.
//!
//! A serial leader that has just read `COPY … FROM stdin;` knows every byte
//! until `\.` is line-structured rows, so the interior can be handed out in
//! LF-split ranges to workers that never parse *structure*. [`scan_region`] is
//! the scheduler: it asks the source where a range may be cut, hands out
//! pieces up to its width, another as each is folded, until one holds the
//! terminator. What one piece answers on its own, and how the pieces fold
//! back into the block's totals, is `pgdt_dump`'s, beside the scanner
//! ([`scan_read`], [`merge`]).
//!
//! **[`map_forward`](crate::forward::map_forward) is a leader, as a
//! back-fill's or a query's re-read is.** Its
//! `CopyStart` arm offers each open region the block's open says is offered
//! (`crate::open`), every one but a TimescaleDB catalog block's
//! (`docs/design/decisions.md`, "D133"), to [`scan_region`] and closes one
//! it took through the same path a serial `CopyEnd` takes, then puts the
//! serial scanner back down past it. Its `RunStart` arm offers an `INSERT`
//! run so, whole, to [`run::scan_run`], cut as [`arrange`] says, as the first
//! read of a run a map lists does.

use std::future::poll_fn;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;

use bytes::Bytes;
use pgdt_core::{Error, Position, Result};
use pgdt_dump::internal::{
    Absorbing, Begun, BlockEndings, ChunkCarry, Drawing, Here, PastOwn, PieceEntry, PieceScan,
    Reading, draw_absorbed, draw_here, draw_past_own, folding, merge, scan_read,
};
use pgdt_dump::{CopyEnd, ScannedLine};
use pgdt_io::{
    BlockingRead, Decoded, Extent, FoldThreads, HeldBack, Holder, OwnedSource, PartitionRead,
    Partitioning, Placed, Scanning, WaitPolicy, WorkerMemory,
    internal::{ReaderThread, worker_count},
};
use pgdt_model::internal::{Recorder, RowObserver};
use tokio::sync::Notify;

use crate::context::ReadContext;
use width::{Laps, Shape, Under};

/// One open `COPY` region, as the leader is offered it: the block it opens,
/// where its rows begin, and what records them.
pub(crate) struct Region<'a> {
    /// The block's table, as a refusal inside it names it.
    pub table: &'a str,
    /// Where the block's header begins, naming the block in
    /// [`Error::UnterminatedCopyBlock`], and every refusal inside it in what
    /// this is in.
    pub header: Position,
    /// The block's first data byte, after `COPY … FROM stdin;`.
    pub data_offset: u64,
    /// Where the block ends, where that is stated before it is read: past its
    /// terminator by the map that holds it, or the end of an archive's entry,
    /// which holds it and the blank lines after it. No piece is cut past it.
    pub end: Option<u64>,
    /// The block's recorder, which a closed region has handed every row
    /// ([`scan_region`]).
    pub recorder: &'a mut Recorder,
    /// The caller's, counted among the readers scanning rows they gather or
    /// check, where the block's are: what a stream still being indexed is
    /// decoded ahead of ([`arrange`]).
    pub scanning: Option<&'a Scanning>,
}

/// What the leader made of one open `COPY` region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RegionScan {
    /// The block closed, its recorder handed every row: `end`, what the serial
    /// scanner would have stated at its `CopyEnd`, byte for byte
    /// (`docs/design/decisions.md`, "D52"), and the `lines` it counts past the
    /// block's header, each row's and its `\.` line's, but one the file's end
    /// closes with no LF.
    Closed { end: CopyEnd, lines: u64 },
    /// The region was not cut at all, and the serial scanner still owns it:
    /// the caller allows one worker or the budget affords one, or two where a
    /// first pass places the pieces, its thread being one of them, the source
    /// declines to be split here or, its end not known yet, says nothing of
    /// where it is cut, what is left of the file is smaller than one partition,
    /// or the caller holds the block's end already.
    Declined,
    /// The pass's cancellation fired and no piece out held the region's end:
    /// nothing about the region is known, and the caller banks what it had
    /// before it.
    Cancelled,
}

/// What the leader made of one region, and what `scan arrangement` says of
/// its arrangement. The second half is here because the two are known at
/// the same instant and nowhere else: [`arrange`] is the one place the
/// source's advice is read, for a region and for a run
/// (`docs/design/decisions.md`, "D64").
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegionOutcome {
    /// What happened to the region.
    pub scan: RegionScan,
    /// What the arrangement delivered short of what was asked, and a probed
    /// pass's ceiling.
    pub report: ArrangementReport,
}

/// **What `scan arrangement` says of an arrangement** ([`report_arrangement`]):
/// what it delivered short of what was asked, and, where the pass's count is a
/// ceiling, the most it may read at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ArrangementReport {
    /// What the arrangement delivered, where the run is short of readers its budget
    /// or its source keeps from it ([`Shortfall`], which says what is not said).
    pub shortfall: Option<Shortfall>,
    /// **The most readers a pass under a ceiling may read at**: the readers the
    /// budget affords at its count, one fewer where the region is cut and a first
    /// pass's thread is one of them, which no lap is read wider than
    /// (`docs/design/decisions.md`, "D201"). `None` where the pass's count is
    /// fixed, where neither a cut nor a shortfall arranged anything, and where the
    /// table has fewer readers for its own sake ([`Delivery::Own`]), a later one's
    /// being the run's.
    pub ceiling: Option<usize>,
}

/// Which rule cut the delivered reader count below the count asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoundBy {
    /// The source leaves the stream to one reader **at any budget**: a file it cuts
    /// into one piece or does not cut at all, or a stream whose end is not known yet
    /// and no pass is to place the pieces of ([`Partitioning::placing`]), its rows only
    /// passed by the run.
    Source,
    /// Some budget would seat another reader, and the caller's affords fewer of them
    /// than were asked for (`pgdt_io::internal::worker_count`): one, of a stream whose
    /// first pass it does not hold ahead of its readers ([`HeldBack::Budget`]), and of
    /// an indexed file whose largest block it does not hold, read then through the
    /// streaming decoder ([`pgdt_io::ByteRangeSource::partitions`]).
    Budget,
}

impl BoundBy {
    /// The token the status line carries: stable, lowercase, and in the
    /// library's own vocabulary rather than any caller's flag names.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Budget => "budget",
        }
    }
}

/// **A count asked for and not delivered**, and the bytes that buy it back.
///
/// **It says of a run what is the run's**, one line standing for the whole scan
/// (`docs/design/decisions.md`, "D64"), so what leaves one table fewer readers for its
/// own sake is no shortfall:
///
/// - **readers there is no piece for**, where an index states the pieces: those of the
///   dump's whole file, or of an archive's entry or member ([`Delivery`]);
/// - **an entry or a member of one piece**, or of no more than the readers seated, and
///   **a table whose rows a run gathering others passes by**
///   ([`HeldBack::RowsPassed`]), which set no ceiling either;
/// - **a block's end or its size**: [`scan_region`]'s floor, a region the source
///   advises one partition of where the file advises more, and a block or run ending in
///   the chunk its caller holds;
/// - **what is first read once the run's own first pass has ended** ([`arrange`]), the
///   budget having been carved for that pass.
///
/// What else is short is said all the same, the count what was seated and not what
/// then read it.
///
/// **Silence means the announced count was started, one of those kept the table
/// from it, or two were asked for of a stream its first pass places, whose one
/// reader beside the pass is the serial loop**, never that every worker read at once
/// or that the arrangement was a good one (`docs/design/decisions.md`, "D52", "D341").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shortfall {
    /// Readers the caller asked for — [`pgdt_io::Parallelism::jobs`], the number
    /// `scan started` already announced.
    pub asked: usize,
    /// Readers seated instead: one where the source, or a decode the budget does not
    /// hold, leaves the stream to one, and what the budget affords otherwise, a first
    /// pass's thread counted where it places the pieces.
    pub delivered: usize,
    /// Which rule cut it.
    pub bound_by: BoundBy,
    /// **The read-buffer budget that seats the count asked for**, over this table and
    /// every other: the run's own bill at the count typed
    /// ([`Carved::names`](crate::context::Carved)). `None` under
    /// [`BoundBy::Source`], no budget seating more; with no count typed; and wherever
    /// that bill would not pay for this table's readers, no allowance carving the run
    /// more ([`pgdt_io::Arrangement::most_budget`]).
    pub would_hold_bytes: Option<u64>,
}

/// Correct `scan started`'s `jobs=` where the leader delivered fewer readers
/// than the caller asked for, **once per pass**, and say what would buy the
/// arrangement back (`docs/design/decisions.md`, "D64"). `scan started` names
/// what was asked for, the source's advice not having been read when it fires;
/// a query's mapping pass says it here too, its replay's cut falling short
/// being a `pgdt_query::PlanNote` on a `TableStream`.
///
/// **A pass under a ceiling says it in `jobs=`'s place**, at the first
/// region it arranges, short or not: its count is the most a lap is read
/// at, not what runs, and the widths a plain file's settled at are its `scan
/// complete`'s (`docs/design/decisions.md`, "D201").
///
/// What its silence means is [`Shortfall`]'s. A decline is *not* silent: the
/// shortfall is computed before it and returned with it, so a region left
/// serial by the budget or by the source still prints. `flag` keeps one
/// scan-wide fact from printing once per block, which is also why
/// [`Shortfall`] reports no reason that is one region's own. The first
/// shortfall said stands, its count the first short table's: a later block an
/// archive's plain file or an ended first pass lets be cut wider corrects nothing.
pub(crate) fn report_arrangement(flag: &mut bool, report: ArrangementReport) {
    if *flag {
        return;
    }
    match report {
        ArrangementReport { ceiling: Some(ceiling), shortfall } => tracing::info!(
            ceiling,
            asked = shortfall.map(|shortfall| shortfall.asked),
            bound_by = shortfall.map(|shortfall| shortfall.bound_by.as_str()),
            would_hold_bytes = shortfall.and_then(|shortfall| shortfall.would_hold_bytes),
            "scan arrangement",
        ),
        ArrangementReport { ceiling: None, shortfall: Some(shortfall) } => tracing::info!(
            jobs = shortfall.delivered,
            asked = shortfall.asked,
            bound_by = shortfall.bound_by.as_str(),
            would_hold_bytes = shortfall.would_hold_bytes,
            "scan arrangement",
        ),
        ArrangementReport { ceiling: None, shortfall: None } => return,
    }
    *flag = true;
}

/// Scan the interior of the `COPY` block `region` opens with concurrent fused
/// workers, and answer the block's totals.
///
/// The caller has read `COPY … FROM stdin;`, or the map has, so it knows every byte from
/// the region's `data_offset` until `\.` is line-structured rows — which is the whole
/// licence for handing them out to workers that never parse structure
/// (`docs/design/decisions.md`, "D52").
///
/// **Where the file ends is the source's to say as the region is offered**
/// ([`arrange`]). One whose end is not known yet is cut only as the pass
/// indexing it decodes it ([`pgdt_io::Placing`]), which it does ahead of readers
/// gathering or checking rows alone, and is left to the serial scanner
/// elsewhere, as a source declining to be split is.
/// [`Error::UnterminatedCopyBlock`] is this function's to raise: a
/// `scan_piece` never claims end of file, and the leader is the only party
/// that knows there is none left. A line that end closes is told to the leader
/// by the piece it begins in, and judged as the serial scanner judges it
/// ([`BlockEndings::hold`]).
///
/// **The region's recorder is the block's.** Each partition records its rows
/// into one [`Recorder::piece`] made, and every partition up to the one
/// holding the terminator is absorbed back into it in file order, so a block
/// closed here has recorded what the serial scanner would have handed it. A
/// declined region leaves it untouched.
///
/// **`keeps` is called once the region is to be cut**, before a piece is: it
/// answers whether the block's end is in the chunk the caller read its header
/// in, which is then the caller's to read on from, declined; otherwise the
/// caller lets go of that chunk there. Asked no earlier, so a pass of one
/// reader looks for no block's end (`docs/design/decisions.md`, "D341").
///
/// **It reads `partitions()` for the shape of the cut and never for whether
/// cutting pays**, beyond a source stating one partition at most and a
/// region too short for one of its partitions. That is the
/// caller's economics, stated as
/// the run's parallelism — which is why a plain file is cut here exactly
/// as a compressed one is, and why how wide an unstated `--jobs` reads a
/// plain file lives in the plain source's own recommendation, a ceiling the
/// split probes (`ByteRangeSource::default_workers`), rather than in a branch
/// (`docs/design/decisions.md`, "D2", "D25", "D201").
///
/// **Past a block whose end its caller holds, the one rule of its
/// own it applies is a floor**, and it is derived rather than chosen: cutting
/// spends a whole reader's worth of the caller's budget on
/// each piece and charges the scheduling besides, so what is cut must be worth
/// at least one `partition_bytes()`. A block's extent is mostly not known here —
/// finding it *is* the work — so the bound taken is what is left of the
/// file, which the region cannot exceed: the floor leaves a file's tail
/// shorter than one reader's charge to the serial scanner, and a small region
/// earlier in the file is cut, reading past its end a chunk at most, by the
/// leader after it, and by its one piece, whose own rows over a parcel-path
/// source are read a parcel at a time. A file whose end is not known has no
/// tail to leave. A stated end ([`Region::end`]) moves
/// neither: it says where cutting stops and how wide the block is entered.
///
/// **That floor is a memory charge and not a span**, which is visible on a
/// parcel-path source, where the charge covers a parcel slot, a chunk and the
/// decoder: such a tail is left serial until it is worth more than one reader
/// costs. Erring towards the serial scanner is the direction this bound is
/// wanted in — the alternative admits readers the budget never granted.
///
/// **Each worker draws what its carry holds past its chunk from `ctx`'s
/// ledger**, the run's, waiting in file order behind an earlier piece's line
/// and giving its own up to one, so the leftmost line always progresses and no
/// region deadlocks (`docs/design/decisions.md`, "D157"); every piece out is
/// polled while any waits.
pub(crate) async fn scan_region(
    ctx: &ReadContext<'_>,
    region: Region<'_>,
    keeps: impl FnOnce() -> bool,
) -> Result<RegionOutcome> {
    let (arrangement, report) = arrange(ctx, region.data_offset).await?;
    let Some(arrangement) = arrangement.filter(|_| !keeps()) else {
        return Ok(RegionOutcome { scan: RegionScan::Declined, report });
    };
    let header_offset = region.header.clone();
    let range = (region.data_offset, region.end);
    let threads = region.scanning.map(|scanning| scanning.leads(arrangement.workers));
    let rows = Rows::of(region, &arrangement);
    let scanned = granting_wait(ctx, run_region(*ctx, &arrangement, range, threads, rows)).await;

    let scan = match scanned?.and_then(|rows| rows.closed) {
        Some((end, lines)) => RegionScan::Closed { end, lines },
        None if ctx.cancel.is_cancelled() => RegionScan::Cancelled,
        // Every piece was folded to the end of the file, or to the end the
        // block's map or entry states, and none held the terminator:
        // `UnterminatedCopyBlock`, reached the parallel way, which a caller
        // holding a map to its file says as a changed block
        // (`crate::backfill::reread_rows`).
        None => return Err(Error::UnterminatedCopyBlock { header_offset }),
    };
    Ok(RegionOutcome { scan, report })
}

/// **How the leader cuts what it is offered from `data_offset` on**, a
/// `COPY` block's rows or an `INSERT` run's: the source's advice over the
/// rest of the file, the readers the caller's budget affords of it — one fewer
/// over a stream its pass is indexing, whose decode is a worker's — and where the
/// file ends, or that it is not known yet.
pub(crate) struct Arrangement {
    pub advice: Partitioning,
    pub workers: usize,
    pub extent: Extent,
}

/// **Whether the leader cuts what it is offered from `data_offset` on**,
/// and how ([`Arrangement`]), with what `scan arrangement` says of it
/// ([`ArrangementReport`]) — `None` where the region is left to the
/// serial scanner, its rules [`scan_region`]'s.
///
/// **Where the file ends is asked again**, `ctx`'s being what it was as the pass
/// began, and once more where the advice is one of a stream indexed since.
///
/// **What is short is said of the run and not of the table**
/// ([`Delivery`]; `docs/design/decisions.md`, "D64"), and nothing is of a block or run
/// first read once this run's own first pass over the file has ended, the budget having
/// been carved for that pass ([`Carved`](crate::context::Carved)). A ceiling is said then
/// all the same.
///
/// **Its caller scans the rows it is asked about** ([`Scanning`]), where they are
/// gathered or checked: a stream still being indexed is decoded ahead of a reader
/// that says so, and cut nowhere else.
pub(crate) async fn arrange(
    ctx: &ReadContext<'_>,
    data_offset: u64,
) -> Result<(Option<Arrangement>, ArrangementReport)> {
    let mut extent = ctx.extent;
    let mut ended = ctx.carved.pass_ended().await?;
    let (arrangement, delivery) = loop {
        if extent.exact().is_none() {
            extent = ctx.source.extent().await?;
        }
        let arranged = arranged(&ctx.ending_at(extent), data_offset);
        // A pass placing the pieces goes on doing so though it ends meanwhile.
        let placed = |cut: &Arrangement| cut.advice.placing().is_some();
        if arranged.0.as_ref().is_some_and(placed) {
            break arranged;
        }
        let ends = !ended && ctx.carved.pass_ended().await?;
        let indexed = extent.exact().is_none() && ctx.source.extent().await?.exact().is_some();
        if !ends && !indexed {
            break arranged;
        }
        ended |= ends;
    };
    let shortfall = match delivery {
        Delivery::Own => return Ok((arrangement, ArrangementReport::default())),
        Delivery::Short(shortfall) => Some(shortfall),
        Delivery::Full => None,
    };
    // The readers a lap may be read at: what the cut seats, or, declined,
    // what the shortfall delivers.
    let ceiling = (arrangement.as_ref().map(|arrangement| arrangement.workers))
        .or(shortfall.map(|shortfall| shortfall.delivered))
        .filter(|_| ctx.width.is_ceiling());
    let shortfall = shortfall.filter(|_| !ended);
    Ok((arrangement, ArrangementReport { shortfall, ceiling }))
}

/// [`arrange`]'s cut, and what keeps the region from the readers asked for
/// ([`Delivery`]).
fn arranged(ctx: &ReadContext<'_>, data_offset: u64) -> (Option<Arrangement>, Delivery) {
    let (source, parallelism) = (ctx.source.as_ref(), ctx.run.parallelism());
    let (chunk, budget) = (ctx.options.chunk(), parallelism.budget_bytes());
    let size = ctx.extent.exact();
    let advice = source.partitions(data_offset..size.unwrap_or(u64::MAX), chunk, budget);
    let partition_bytes = advice.partition_bytes();
    let memory = advice.mapping_memory(chunk);
    let afforded = worker_count(parallelism, memory);
    // Whether this region could hold one of the source's own partitions — the
    // floor above, and with a region the source advises one partition of,
    // the refusals about *this* block rather than about the arrangement. A source stating no cost fails it always, and is never
    // cut — which every such source's `max_partitions() == Some(1)` also says.
    let left = size.map_or(u64::MAX, |size| size.saturating_sub(data_offset));
    let region_fits = partition_bytes > 0 && left >= partition_bytes;
    let delivery = delivery(ctx, &advice, afforded);
    let (workers, cut) = match advice.placing() {
        // The pass's thread is one of them.
        Some(_) => (afforded - 1, true),
        None => (afforded, size.is_some() && advice.max_partitions() != Some(1)),
    };
    if workers <= 1 || !region_fits || !cut {
        return (None, delivery);
    }
    (Some(Arrangement { advice, workers, extent: ctx.extent }), delivery)
}

/// **Run `leading`, a leader's pieces, granting the wait**
/// (`docs/design/decisions.md`, "D5"): the one place it is granted, to the
/// owner of the dump read. Each worker holds exactly one read at a
/// time, so a worker blocked for a slot is always waiting on a sibling that
/// will finish. **It is restored on the way out**: a leader runs inside a
/// top-level loop and must leave the owner as it found it,
/// and each top-level loop announces `NeverWait` afresh, which covers a region
/// dropped mid-await.
pub(crate) async fn granting_wait<T>(ctx: &ReadContext<'_>, leading: impl Future<Output = T>) -> T {
    let _registered = ctx.run.register(ctx.source);
    let holdings = ctx.source.holdings();
    holdings.set_policy(WaitPolicy::MayWait);
    let led = leading.await;
    holdings.set_policy(WaitPolicy::NeverWait);
    led
}

/// **Whether a region has the readers asked for**, and what keeps it from them
/// ([`delivery`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// They are seated, or as many as its stream has pieces for are.
    Full,
    /// Something of the table's own, of which the run says nothing: neither a
    /// shortfall nor a ceiling.
    Own,
    /// What the run is short of.
    Short(Shortfall),
}

/// What keeps a region of `ctx`'s source from the readers asked for, `afforded` of
/// `advice` being seated — the fact `scan started` cannot carry, the source's
/// advice not being read until the leader stands on an open block
/// (`docs/design/decisions.md`, "D64").
///
/// **The source is asked about its whole range**, never the region's, a parcel-path
/// one past its last boundary advising a single partition too: a dump's of its file,
/// and an entry's or a member's of its own. How many pieces that is at any budget is
/// how many readers it could seat, where an index states them: a plain file's are
/// uncounted, and an open pass knows of none. **One piece is the entry's own affair,
/// unless the file it is read out of is left to one reader too** ([`uncut`]): then
/// every other is short alike.
///
/// **Every number comes off the source** ([`Partitioning::mapping_memory`]) or the
/// run's carve ([`Carved::names`](crate::context::Carved)), so a second copy of that
/// arithmetic cannot part company with the first.
fn delivery(ctx: &ReadContext<'_>, advice: &Partitioning, afforded: usize) -> Delivery {
    let parallelism = ctx.run.parallelism();
    let (chunk, budget, asked) =
        (ctx.options.chunk(), parallelism.budget_bytes(), parallelism.jobs());
    if asked <= 1 {
        return Delivery::Full;
    }
    let short = |delivered, bound_by, would_hold_bytes| {
        Delivery::Short(Shortfall { asked, delivered, bound_by, would_hold_bytes })
    };
    let budgeted = |delivered, bill: WorkerMemory| {
        short(delivered, BoundBy::Budget, ctx.carved.names(bill.at(asked), budget))
    };
    match advice.held_back() {
        Some(HeldBack::Budget(bill)) => return budgeted(1, bill),
        Some(HeldBack::RowsPassed) if ctx.carved.records() => return Delivery::Own,
        Some(HeldBack::RowsPassed) | None => {}
    }
    let seated = afforded.max(1);
    if advice.placing().is_some() {
        return match seated < asked {
            true => budgeted(seated, advice.mapping_memory(chunk)),
            false => Delivery::Full,
        };
    }
    let Some(size) = ctx.extent.exact() else { return short(1, BoundBy::Source, None) };
    let one = |advice: &Partitioning| advice.max_partitions() == Some(1);
    if seated >= asked && !one(advice) {
        return Delivery::Full;
    }
    let whole = |budget| ctx.source.partitions(0..size, chunk, budget);
    let file = ctx.carved.file_of(ctx.source);
    let widest = whole(u64::MAX);
    if one(&widest) {
        let own = file.is_some_and(|file| !uncut(file, chunk));
        return if own { Delivery::Own } else { short(1, BoundBy::Source, None) };
    }
    // A block the budget does not hold is decoded by one reader as it goes.
    let seated = if one(advice) && one(&whole(budget)) { 1 } else { seated };
    let has_pieces = widest.max_partitions().is_none_or(|pieces| seated < pieces);
    match (seated < asked, has_pieces, file) {
        (true, true, _) => budgeted(seated, widest.mapping_memory(chunk)),
        (true, false, Some(_)) => Delivery::Own,
        (true, false, None) | (false, ..) => Delivery::Full,
    }
}

/// Whether `file`, which an entry or a member is read out of, is left to one reader at
/// any budget. A directory's is its table of contents, each entry a file of its own.
fn uncut(file: &OwnedSource, chunk: usize) -> bool {
    let whole = || file.partitions(0..u64::MAX, chunk, u64::MAX);
    file.dump().directory().is_none() && whole().max_partitions() == Some(1)
}

/// **What the rolling fold reads a region of** ([`run_region`]): a `COPY`
/// block's rows ([`Rows`]) or an `INSERT` run's statements
/// ([`run::scan_run`]) — how each cuts a piece, reads it and folds it, the
/// order, the width and what is told of it being the fold's alone.
trait Pieces<'a> {
    /// What a lap of it is reported as.
    const SHAPE: Shape;
    /// A piece cut and not yet read, and one read and not yet folded.
    type Ask: Send;
    type Read: Send;

    /// Whether its fold tells `source` its place ([`Folded`]): not where a
    /// piece neither views nor holds the parcel it is in between two of its
    /// reads, which the place would have dropped as one gone by.
    fn tells(source: &OwnedSource) -> bool;

    /// Where the next piece begins, the last cut ending at `at` and `out`
    /// pieces out: `None` where it can be cut only once those are folded.
    fn next_at(&self, at: u64, out: usize) -> Option<u64>;

    /// The piece `range` holds, cut with `out` pieces out before it.
    fn cut(&mut self, range: Range<u64>, out: usize) -> Self::Ask;

    /// `ask` read and scanned on a thread of its own, or on the leader's where a
    /// run's piece is read alone, `own` told once its own rows are read.
    fn read(
        ctx: ReadContext<'a>,
        ask: Self::Ask,
        own: OwnRead,
    ) -> impl Future<Output = Self::Read> + Send;

    /// **`read` folded, the next piece in file order**, its failure and the
    /// first of what it met raised here.
    fn fold(&mut self, read: Self::Read) -> Result<On<Self::Ask>>;
}

/// Where a piece folded leaves its region.
enum On<Ask> {
    /// Folded through this byte, the region going on.
    To(u64),
    /// Ended at this one, in the piece folded.
    Ended(u64),
    /// Not folded: read as this instead, ahead of every other piece out.
    Again(Ask),
}

/// The rolling fold: pieces tiling the region at its source's cuts, as many
/// out as its width, each folded in file order and the next cut as it is,
/// until one holds the region's end — what `pieces` then holds of it. `None` is
/// either cancellation or the end of what it cuts with none found, the file's
/// or `end`, the one stated ([`Region::end`]), which its caller tells apart.
///
/// **Nothing drains and nothing re-anchors.** A `COPY` piece owns the lines
/// through the first that ends past its limit, and the next, entered at that
/// limit, skips to the line after it ([`PieceEntry::Resync`]), and an `INSERT`
/// run's piece is as definite ([`run`]), so the pieces count each row once
/// wherever they are cut, before any is read (`docs/design/decisions.md`,
/// "D52", "D199").
///
/// *Rejected:* the leader scanning the structure and handing out rows cut at
/// line starts, which guesses nothing and cannot serve an indexed block, whose
/// readers each decode their own text.
///
/// **A piece counts against the width until its own rows are read, over a
/// source cut at its pallets** ([`PartitionRead::Whole`], [`OwnReads`]). It ends
/// its last line in its neighbour's first parcel, and waits there for the
/// neighbour's decode, so with only that line left it frees its reader for
/// another piece, and as many readers decode as were asked for. **One such piece
/// is out past the width at most**, so a piece slower than its siblings still
/// stops the cut once they are read (`docs/design/decisions.md`, "D340"). A plain
/// file's tail is a chunk no reader waits for, and its pieces count until they
/// are folded.
///
/// Deficiency register: `deficiency: KD252` — an uncompressed custom archive
/// inside a whole-file codec keeps a reader idle still. It is read a chunk at a
/// time from the places kept in its entry, the first past each pallet's start,
/// so its pieces read rows of their own out of a neighbour's parcel and count
/// until they are folded: one uncounted sooner would be a worker past the count
/// with rows still to scan, and one cut at the place before its pallet's start
/// would begin in the parcel before its own. **(c) unowned**.
///
/// **The pieces reading rows of their own are `workers` at most**, so the
/// memory the region holds at its peak is what the source said that many
/// workers cost — the `WorkerMemory` `Parallelism::memory_bytes` was solved
/// against to reach that count, a parcel pool's retention included — while no
/// line outgrows its chunk, a worker's carried line drawing on the run's
/// ledger where one does (`docs/design/decisions.md`, "D157"). A piece read
/// again waits for that where it is out past the width ([`On::Again`]).
/// **A piece is as wide as the source states, apart from its charge**
/// (`Partitioning::piece_end`, and `docs/design/decisions.md`, "D8").
///
/// **A stream still being indexed is cut as its pass places it**
/// ([`pgdt_io::Placing`]), a piece the parcel it begins in: the fold waits, beside
/// the pieces out, for the one its next begins in to be decoded, and so hands no
/// reader text to wait for but its last line's. Where nothing is decoding it, no
/// read having begun the pass, or it having failed there or lost its thread, a
/// piece is one read, alone, whose reader decodes it or meets the failure. The
/// pass's decode is one of the count's threads ("D345"): beside as many readers
/// as the count it would be a thread nobody stated.
/// **A pass running tasks shares its threads with the pieces** ([`FoldThreads`]):
/// each piece takes one as it is cut, waiting for a task to end where they hold
/// the rest, and those whose own rows are read by then hold none
/// (`docs/design/decisions.md`, "D346").
///
/// **The piece past the width holds no reader's charge**: neither a parcel nor
/// a decoder while it waits, its read being dropped before the next one, and
/// the ledger is told of it, its parking giving nothing back
/// ([`pgdt_io::Ledger::past_the_count`]).
/// The line it carries is billed once a pass (`Partitioning::mapping_memory`),
/// and a parcel it finds in no memory, its line running past its neighbour's
/// first or that one dropped ("D342"), it draws for on the ledger before it
/// decodes it (`docs/design/decisions.md`, "D348").
///
/// **How many are out is the region's probe's** ([`Laps`]): `workers` where
/// the pass's count is fixed, the probe measuring and never steering, and where
/// the count is a ceiling the width its climb keeps over a plain file, and over a
/// stream still being indexed as many as its pass has parcels ready for
/// ([`width`]; `docs/design/decisions.md`, "D2", "D201"). **A region whose end nothing states is
/// entered one piece wide and widens to it by one**, at each piece folded
/// without that end, so the pieces out past its end are no more than it
/// has folded, and the one past the width; one whose end is stated is entered at it, no piece being cut
/// past that end (`docs/design/decisions.md`, "D341").
async fn run_region<'a, P: Pieces<'a>>(
    ctx: ReadContext<'a>,
    arrangement: &Arrangement,
    (from, end): (u64, Option<u64>),
    threads: Option<FoldThreads>,
    mut pieces: P,
) -> Result<Option<P>> {
    let Arrangement { advice, workers, extent } = arrangement;
    let size = extent.exact().unwrap_or(u64::MAX);
    let mut cut_to = end.map_or(size, |end| end.min(size));
    let probe = ctx.width.probe(ctx.source, *workers, (P::SHAPE, Under::of(advice)));
    let mut laps = Laps::new(probe, from, end.is_some());
    let own_reads = OwnReads::over(advice);
    // Asked once a piece, on the same argument the mapping loop asks once
    // per chunk (`docs/design/decisions.md`, "D26"): a stop cuts no more,
    // and folds what is out, which may close the region.
    let next = |pieces: &P, (at, cut_to): (u64, u64), out: usize, width: usize| {
        let at = pieces.next_at(at, out).filter(|at| *at < cut_to)?;
        let room = out < width + usize::from(own_reads.any());
        (room && !ctx.cancel.is_cancelled()).then_some(at)
    };
    // A read followed by the parse of what it read, on a blocking thread the
    // piece keeps: the fused worker (`docs/design/decisions.md`, "D52",
    // "D281"), begun once a sibling frees a reader for it where it `waits`.
    let read = |ask: P::Ask, waits: bool| {
        let own_reads = own_reads.clone();
        async move {
            if waits {
                own_reads.heard().await;
            }
            P::read(ctx, ask, own_reads.one()).await
        }
    };
    let scanning = |out: usize| out - own_reads.count();
    let mut past = None;
    let mut out = futures::stream::FuturesOrdered::new();
    let mut at = from;
    let folded = Folded::to(P::tells(ctx.source).then_some(ctx.source), from);

    loop {
        // Until its pass has decoded where the next piece ends, where it has
        // not, or its tasks give back a thread to read it on.
        let mut coming = None;
        while let Some(start) = next(&pieces, (at, cut_to), out.len(), laps.width()) {
            let end = match advice.placing() {
                None => advice.piece_end(start, cut_to),
                Some(placing) => {
                    let moved = placing.moved();
                    match placing.piece_end(start) {
                        Placed::At(end) => end.min(cut_to),
                        Placed::Over => {
                            cut_to = start;
                            break;
                        }
                        Placed::Resting if out.is_empty() => {
                            start.saturating_add(ctx.options.chunk().max(1) as u64).min(cut_to)
                        }
                        Placed::Coming | Placed::Resting => {
                            coming = Some(moved);
                            break;
                        }
                    }
                }
            };
            if let Some(threads) = &threads {
                let freed = threads.freed();
                if !threads.take(scanning(out.len())) {
                    coming = Some(freed);
                    break;
                }
            }
            if out.len() >= laps.seated() {
                past.get_or_insert_with(|| ctx.ledger.past_the_count());
            }
            at = end;
            laps.cut(out.len() + 1);
            out.push_back(read(pieces.cut(start..end, out.len()), false));
        }
        let mut coming = std::pin::pin!(coming);
        // **The lowest-offset error is the one raised, and this is what
        // arranges it** (`docs/design/decisions.md`, "D52"). The pieces tile
        // the region in ascending order, so the order they were cut in *is*
        // file order and [`futures::stream::FuturesOrdered`] hands the results
        // back in it: the `?` below fires on the earliest failing piece, not
        // on the first to fail.
        let folds = poll_fn(|cx| {
            if coming.is_none() || !out.is_empty() {
                let folds = futures::StreamExt::poll_next_unpin(&mut out, cx);
                if let Poll::Ready(folds) = folds {
                    return Poll::Ready(Some(folds));
                }
            }
            match coming.as_mut().as_pin_mut() {
                Some(coming) => coming.poll(cx).map(|()| None),
                // A piece just polled read the last of its own rows, which wakes
                // nobody but this loop: the next is cut now, not at the next fold.
                None if next(&pieces, (at, cut_to), out.len(), laps.width()).is_some() => {
                    Poll::Ready(None)
                }
                None => Poll::Pending,
            }
        });
        let Some(folds) = folds.await else { continue };
        let Some(piece) = folds else { return Ok(None) };
        let on = pieces.fold(piece)?;
        own_reads.folded();
        if let On::Again(ask) = on {
            // Beside its siblings and never alone, one of them waiting on the
            // ledger holding what this one may draw ("D157").
            let waits = out.len() >= laps.seated();
            if waits {
                past.get_or_insert_with(|| ctx.ledger.past_the_count());
            }
            if let Some(threads) = &threads {
                // The pass's tasks end whoever polls them, so this waits on none
                // of what is out.
                loop {
                    let freed = threads.freed();
                    if threads.take(scanning(out.len())) {
                        break;
                    }
                    freed.await;
                }
            }
            out.push_front(read(ask, waits));
            continue;
        }
        if out.len() <= laps.seated() {
            drop(past.take());
        }
        match on {
            On::To(through) => {
                folded.through(through);
                laps.folded(through, out.len());
            }
            // **What is out read past the region**, where the serial scanner
            // stops at its end: neither what it recorded nor its failure — a
            // line past the bound, a corrupt pallet, a failed fetch — is the
            // region's, and what follows it is the leader's to read and
            // refuse. It is waited for all the same: the serial scanner reads
            // on under a policy that waits for no buffer, which a read still
            // out would hold.
            On::Ended(end) => {
                folded.through(end);
                while futures::StreamExt::next(&mut out).await.is_some() {}
                laps.closed(end);
                return Ok(Some(pieces));
            }
            On::Again(_) => unreachable!("read again above"),
        }
    }
}

/// **The pieces out whose own rows are read**, each told by its [`OwnRead`]:
/// counted over a source read by whole parcels alone
/// ([`PartitionRead::Whole`]), whose pieces free their readers so
/// ([`run_region`]).
#[derive(Clone)]
struct OwnReads(Option<Arc<Counted>>);

#[derive(Default)]
struct Counted {
    read: AtomicUsize,
    told: Notify,
}

impl OwnReads {
    fn over(advice: &Partitioning) -> Self {
        let whole = matches!(advice.partition_read(), PartitionRead::Whole { .. });
        Self(whole.then(Arc::default))
    }

    /// How many are out.
    fn count(&self) -> usize {
        self.0.as_ref().map_or(0, |counted| counted.read.load(Ordering::Relaxed))
    }

    /// Whether one is.
    fn any(&self) -> bool {
        self.count() > 0
    }

    /// Until one is out, and at once where none is counted.
    async fn heard(&self) {
        let Some(counted) = &self.0 else { return };
        loop {
            let told = counted.told.notified();
            if self.any() {
                return;
            }
            told.await;
        }
    }

    /// One more piece's.
    fn one(&self) -> OwnRead {
        OwnRead(self.0.clone())
    }

    /// A piece handed back is out no more.
    fn folded(&self) {
        if let Some(counted) = &self.0 {
            counted.read.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// **One piece's own rows, told read once** ([`OwnReads`]): as its reads come
/// to their end, or as it is done.
struct OwnRead(Option<Arc<Counted>>);

impl OwnRead {
    /// Whether it is still to be told.
    fn untold(&self) -> bool {
        self.0.is_some()
    }

    fn read(&mut self) {
        if let Some(counted) = self.0.take() {
            counted.read.fetch_add(1, Ordering::Relaxed);
            counted.told.notify_waiters();
        }
    }
}

impl Drop for OwnRead {
    fn drop(&mut self) {
        self.read();
    }
}

/// **A `COPY` block's rows, as the fold reads them**: each piece entered at the
/// last one's limit and folded into the block's recorder and totals.
struct Rows<'a> {
    table: &'a str,
    header: Position,
    recorder: &'a mut Recorder,
    how: PartitionRead,
    /// Which of the source's parcels are in memory, where it says.
    decoded: Option<Decoded>,
    extent: Extent,
    /// How the next piece is entered: at a row's start, for the first alone.
    entry: PieceEntry,
    endings: BlockEndings,
    rows: u64,
    longest_line: Option<ScannedLine>,
    /// The block's end and the lines counted to it, once a piece held it
    /// ([`RegionScan::Closed`]).
    closed: Option<(CopyEnd, u64)>,
}

impl<'a> Rows<'a> {
    fn of(region: Region<'a>, arrangement: &Arrangement) -> Self {
        let Region { table, header, recorder, .. } = region;
        Self {
            table,
            header,
            recorder,
            how: arrangement.advice.partition_read().clone(),
            decoded: arrangement.advice.decoded().cloned(),
            extent: arrangement.extent,
            entry: PieceEntry::RowStart,
            endings: BlockEndings::default(),
            rows: 0,
            longest_line: None,
            closed: None,
        }
    }
}

/// A `COPY` piece cut: how its source has it read, how it is entered, what the
/// block's header is in, its range, where the file ends, and what records its
/// rows.
struct RowsPiece {
    how: PartitionRead,
    past: Option<PastOwn>,
    entry: PieceEntry,
    header: Position,
    range: Range<u64>,
    extent: Extent,
    recorder: Recorder<dyn RowObserver>,
}

/// What a `COPY` piece answers: the scans it made, and what recorded their rows
/// or its failure.
type RowsRead = (Vec<PieceScan>, Result<Recorder<dyn RowObserver>>);

impl<'a> Pieces<'a> for Rows<'a> {
    const SHAPE: Shape = Shape::Rows;
    type Ask = RowsPiece;
    /// Its limit, and its answer.
    type Read = (u64, RowsRead);

    fn tells(_: &OwnedSource) -> bool {
        true
    }

    fn next_at(&self, at: u64, _: usize) -> Option<u64> {
        Some(at)
    }

    fn cut(&mut self, range: Range<u64>, _: usize) -> RowsPiece {
        RowsPiece {
            how: self.how.clone(),
            past: self.decoded.clone().map(|decoded| PastOwn { decoded, from: range.end }),
            entry: std::mem::replace(&mut self.entry, PieceEntry::Resync),
            header: self.header.clone(),
            range,
            extent: self.extent,
            recorder: self.recorder.piece(),
        }
    }

    async fn read(ctx: ReadContext<'a>, ask: RowsPiece, own: OwnRead) -> Self::Read {
        let RowsPiece { how, past, entry, header, range, extent, recorder } = ask;
        let limit = range.end;
        let (at, how) = ((&header, range), (how, past));
        (limit, scan_partition(&ctx, how, entry, at, extent, recorder, own).await)
    }

    fn fold(&mut self, (limit, (scans, read)): Self::Read) -> Result<On<RowsPiece>> {
        // Held ahead of its piece's own failure, which lies past every scan it
        // made, and in file order, so ahead of any later piece's.
        for scan in &scans {
            self.endings.hold(scan, (&self.header, self.table))?;
        }
        self.recorder.absorb(read.map_err(|e| e.in_copy_of(|| self.table.to_owned()))?);
        if let Some(end) = merge(&scans) {
            let end = CopyEnd {
                row_count: self.rows + end.row_count,
                longest_line: ScannedLine::fold(self.longest_line, end.longest_line),
                ..end
            };
            let ended = scans.iter().any(|scan| scan.terminator.is_some());
            let (at, lines) = (end.end_offset, end.row_count + u64::from(ended));
            self.closed = Some((end, lines));
            return Ok(On::Ended(at));
        }
        for scan in &scans {
            self.rows += scan.rows;
            self.longest_line = ScannedLine::fold(self.longest_line, scan.longest_line);
        }
        Ok(On::To(limit))
    }
}

/// **How far a region's fold has come, told its source** while this lives
/// ([`pgdt_io::ByteRangeSource::hint_folded`]), so a compressed one keeps the
/// parcels still wanted: each pallet's first, which two pieces read, and those a
/// block ends short of, the next one's (`docs/design/decisions.md`, "D342").
/// Nothing is told where there is no source to tell ([`Pieces::tells`]).
struct Folded<'a>(Option<&'a OwnedSource>);

impl<'a> Folded<'a> {
    fn to(source: Option<&'a OwnedSource>, through: u64) -> Self {
        let folded = Self(source);
        folded.through(through);
        folded
    }

    fn through(&self, through: u64) {
        if let Some(source) = self.0 {
            source.hint_folded(Some(through));
        }
    }
}

impl Drop for Folded<'_> {
    fn drop(&mut self) {
        if let Some(source) = self.0 {
            source.hint_folded(None);
        }
    }
}

/// One worker: read a piece and parse it, a read at a time, until the piece
/// has consumed the first line that ends past its limit.
///
/// **How the piece is read is the source's own statement**
/// ([`pgdt_io::PartitionRead`]), each read capped here by the line bound.
/// A plain file is read [`pgdt_io::PartitionRead::Chunked`], so
/// `pgdt_io`'s `BufferPool` pools every buffer a worker takes; a
/// parcel-path file is read [`pgdt_io::PartitionRead::Whole`], each read of a
/// piece's own rows ending where the parcel it begins in does, so it is a slice
/// of that parcel, the piece holds the parcel until it is through it however
/// many it covers, and only a chunk past its limit is ever put together out of
/// two (`docs/design/decisions.md`, "D325"); and an entry framed in such a file is
/// read [`pgdt_io::PartitionRead::Holding`], a chunk at a time copied out of the
/// parcel its thread's read holds ("D343"). Both halves of the first two are
/// asserted rather than argued: [`no_read_a_worker_makes_exceeds_the_chunk_size`] and
/// [`no_read_a_worker_makes_past_a_chunk_crosses_a_parcels_end`].
///
/// **Each read begins where the last ended**, so a piece reads each of its
/// bytes once but where a draw waits, parks or gives up, reading again what
/// it dropped (`pgdt_dump`'s `draw_absorbed`): what a read leaves unconsumed — the start of a line it does
/// not end — is carried into the next ([`scan_read`]), a line longer than a
/// read growing there read by read up to the bound the serial loop holds it
/// to, measured as it does ([`ChunkCarry::passes_bound`]), and each read
/// within it ([`pgdt_dump::ReadOptions::chunk`]). The last read of a piece runs past its limit, the line
/// ending past it needing bytes past it, which is why a partition's
/// stated footprint carries a chunk buffer beside whatever the source
/// retains (`ByteRangeSource::partitions`). Handing back several
/// [`PieceScan`]s leaves folding them to the leader (`Rows::fold`). **Exactly one read is
/// alive at a time**, which is what makes [`WaitPolicy::MayWait`] safe here
/// (`docs/design/decisions.md`, "D5").
///
/// **Its own rows are read once its reads reach its limit**, only the line
/// ending past it left, or it is done: `own` is told then ([`OwnRead`]), where
/// the leader counts them ([`run_region`]). Where it does, no read
/// crosses the limit, since one that did would wait on the neighbour's parcel
/// with rows of the piece's own unscanned, and the job reading there ends, so
/// the leader hears of it before the next read.
///
/// **A read past its own rows that would decode a parcel is drawn for first**
/// (`pgdt_dump`'s `draw_past_own`), over a source saying which of them are in
/// memory: its reader is another's by then, so no charge holds that decode ("D348").
/// It stands on its run's ledger before its first read too, so one cut after a piece
/// drawing so parks with nothing decoded.
///
/// **A piece that fails answers what it scanned before it did**, beside the
/// failure, a refusal among those rows being the earlier: what recorded them
/// goes with a piece that read to its end alone.
async fn scan_partition(
    ctx: &ReadContext<'_>,
    (how, past): (PartitionRead, Option<PastOwn>),
    entry: PieceEntry,
    (header, range): (&Position, Range<u64>),
    extent: Extent,
    recorder: Recorder<dyn RowObserver>,
    own: OwnRead,
) -> RowsRead {
    let (chunk, bound) = (ctx.options.chunk(), ctx.options.line_bound());
    let chunk = (chunk as u64).max(1);
    let reads = Reads { limit: range.end, extent, chunk, bound, how, past };
    let (at, mut scans) = ((header, range.start), Vec::new());
    let read = read_partition(ctx, reads, entry, at, recorder, own, &mut scans).await;
    (scans, read)
}

/// [`scan_partition`]'s reads, the first at `at` in what the header is in, each
/// scan they make put in `scans` as it comes back from the piece's thread,
/// before a next read can fail.
async fn read_partition(
    ctx: &ReadContext<'_>,
    reads: Reads,
    entry: PieceEntry,
    (header, at): (&Position, u64),
    recorder: Recorder<dyn RowObserver>,
    mut own: OwnRead,
    scans: &mut Vec<PieceScan>,
) -> Result<Recorder<dyn RowObserver>> {
    let source = ctx.source;
    let Reads { limit, extent, bound, .. } = reads;
    let carry = ChunkCarry::new(ctx.options.chunk());
    let mut holder = ctx.ledger.holder();
    if holder.stand(header.at(at)) {
        holder.park(source, 0).await;
    }
    let header = header.clone();
    let mut piece = Box::new(Piece {
        carry,
        recorder,
        holder,
        out: Vec::new(),
        entry,
        header,
        at,
        reads,
        done: false,
    });

    // One thread for the piece's life, which reads each chunk and scans it,
    // the draw between them awaited here where it waits
    // (`docs/design/decisions.md`, "D281"), its read holding the parcel it is in
    // where the source says so ("D343").
    let named = "a `COPY` piece's reader";
    let thread = match piece.reads.how {
        PartitionRead::Holding => ReaderThread::holding(source, named),
        PartitionRead::Chunked | PartitionRead::Whole { .. } => ReaderThread::new(source, named),
    };
    // The chunk the last scan's job read and did not scan, where it read one,
    // and the draw it began for it.
    let (mut next, mut begun): (Option<Result<Took>>, _) = (None, None);
    while !piece.done && !extent.reached_by(piece.at) {
        let at = piece.at;
        if at >= limit {
            own.read();
        }
        // The read, the line it ends or grows held to the bound before
        // anything is drawn for it, as the serial loop holds it, and what the
        // draw will charge, one job: the piece goes with it — made already by
        // the job that scanned the chunk before, where it could read there.
        let Took { mut bytes, absorbing, eof } = match next.take() {
            Some(read) => read?,
            None => {
                let len = piece.reads.len(at);
                let Piece { carry, recorder, holder, header, reads, .. } = &mut *piece;
                let drawing = Drawing::held(holder).parking().past_own(reads.past.as_ref());
                let drawn = {
                    let (place, fold) = ((&*header, at), folding(recorder));
                    draw_past_own(carry, drawing, &thread, place, len, fold.as_deref())
                };
                let _reading = drawn.await?;
                let took = move |bytes: Bytes| {
                    let Piece { carry, recorder, header, .. } = &mut *piece;
                    let eof = ends(extent, at, len, &bytes);
                    (took_piece(carry, recorder, bytes, (header, at), eof, bound), piece)
                };
                let (read, held) = match extent {
                    Extent::Exact(_) => thread.read_then(at, len, took).await?,
                    Extent::Open { .. } => thread.read_at_most_then(at, len, took).await?,
                };
                piece = held;
                read?
            }
        };
        // Drawn here, which can wait — the draw the job before began taken up
        // where it was left: what it drops is read again on the piece's
        // thread, and the scan absorbs it.
        let Piece { carry, holder, header, reads, .. } = &mut *piece;
        let past = reads.past.as_ref();
        let drawing = Drawing::held(holder).parking().past_own(past).begun(begun.take());
        // A `COPY` block's rows: no run's row excess to draw.
        draw_absorbed(carry, drawing, &thread, (header, at), &mut bytes, absorbing, None).await?;
        // The piece goes to its thread with the bytes and comes back with the
        // scan, one read of the piece at a time, the scan reading each next
        // chunk and scanning on where its draw waits on nothing.
        let (returned, left) = thread
            .run_reading(move |read| {
                let left = piece.scan_on(bytes, eof, read);
                (piece, left)
            })
            .await?;
        piece = returned;
        scans.append(&mut piece.out);
        (next, begun) = left?;
    }
    Ok(piece.recorder)
}

/// **What a `COPY` piece holds**, carried to its thread with each job and
/// back (`docs/design/decisions.md`, "D281"): its carry, what records its
/// rows, its draws, and how far its scans have come.
struct Piece {
    carry: ChunkCarry,
    recorder: Recorder<dyn RowObserver>,
    holder: Holder,
    /// What its last job's reads scanned, in file order.
    out: Vec<PieceScan>,
    /// How the next read's scan is entered.
    entry: PieceEntry,
    /// Its block's header, which a position it names is made from.
    header: Position,
    /// Where the chunk in hand, or else the next read, begins.
    at: u64,
    /// What fixes where each of its reads ends.
    reads: Reads,
    /// Whether it has read the first line ending past its limit, found the
    /// terminator, or run out of file — the last being the leader's to turn
    /// into an error.
    done: bool,
}

/// **What fixes a `COPY` piece's reads**: the limit its last line ends
/// past, where the file ends, the chunk a read asks for, the bound a line is held
/// to, and how its source has its own rows read ([`scan_partition`]).
#[derive(Debug)]
struct Reads {
    limit: u64,
    extent: Extent,
    chunk: u64,
    bound: usize,
    how: PartitionRead,
    /// What a read past its own rows is drawn for by, where its source says.
    past: Option<PastOwn>,
}

impl Reads {
    /// How long the read at `at` is: as its source says while rows of the
    /// piece's own are left, and a chunk past them, and no further than the
    /// file is known to go.
    fn len(&self, at: u64) -> usize {
        let own = at < self.limit;
        let want = if own { self.how.next_len(&(at..self.limit), self.chunk) } else { self.chunk };
        let want = want.min(self.bound as u64).max(1);
        let left = self.extent.exact().map_or(u64::MAX, |size| size - at);
        usize::try_from(want.min(left)).unwrap_or(usize::MAX)
    }

    /// Whether a read ending at `end` is the last of the piece's own rows,
    /// over a source whose reads stop there.
    fn own_end(&self, end: u64) -> bool {
        end == self.limit && matches!(self.how, PartitionRead::Whole { .. })
    }
}

/// **Whether `bytes`, a read of `len` at `at`, end the file**: reaching its end
/// where that is known, and short of what was asked where it is not.
fn ends(extent: Extent, at: u64, len: usize, bytes: &Bytes) -> bool {
    match extent {
        Extent::Exact(size) => at + bytes.len() as u64 >= size,
        Extent::Open { .. } => bytes.len() < len,
    }
}

/// One read of a `COPY` piece's, taken ([`took_piece`]) and not scanned: what the
/// draw for it will charge, and whether it ends the file.
struct Took {
    bytes: Bytes,
    absorbing: Absorbing,
    eof: bool,
}

/// The next chunk a piece's job read and did not scan, or that read's
/// failure, and the draw it began for it ([`Piece::scan_on`]).
type Left = (Option<Result<Took>>, Option<Begun>);

impl Piece {
    /// **Scan `bytes`, its chunk from `at`, the file's last where `eof`, on the
    /// piece's thread, and on into each next chunk whose draw waits on nothing**: each read
    /// through `read`, its source's read on this thread, where the piece goes
    /// on, and drawn for here ([`draw_here`]) — one job until the piece is
    /// done, its source declines the read, a draw would wait, park or give up
    /// (`docs/design/decisions.md`, "D281"), its own rows are read where a
    /// read ends there ([`Reads`]), or past them the next is a decode to draw for
    /// ("D348"). What it leaves: the chunk it read and the
    /// draw it began, which the loop takes up on the runtime.
    fn scan_on(
        &mut self,
        mut bytes: Bytes,
        mut eof: bool,
        read: Option<&dyn BlockingRead>,
    ) -> Result<Left> {
        loop {
            let Piece { carry, recorder, reads, .. } = self;
            let (at, end) = (self.at, self.at + bytes.len() as u64);
            let scanned = {
                #[cfg(feature = "introspect")]
                let _scanning =
                    pgdt_core::internal::scanning(&bytes, pgdt_core::internal::Reader::Rows, at);
                scan_read(carry, &bytes, at, eof, self.entry, reads.limit, recorder)?
            };
            drop(bytes);
            self.out.extend(scanned.scans);
            (self.entry, self.at) = (scanned.next, end);
            // Finished when it has read the first line ending past its limit,
            // found the terminator, or run out of file.
            if scanned.done || eof {
                self.done = true;
                return Ok((None, None));
            }
            let Some(read) = read else { return Ok((None, None)) };
            if self.reads.own_end(end) {
                return Ok((None, None));
            }
            let len = self.reads.len(end);
            let Piece { carry, recorder, holder, header, reads, .. } = self;
            let next = end..end + len as u64;
            let reading = reads.past.as_ref().map(|past| past.reading(holder, next));
            if matches!(reading, Some(Reading::Decodes)) {
                return Ok((None, None));
            }
            let (extent, read_at) = (reads.extent, (&*header, end));
            let taken = match extent {
                Extent::Exact(_) => read.read_range(end, len),
                Extent::Open { .. } => read.read_at_most(end, len),
            };
            let taken = taken.and_then(|bytes| {
                let eof = ends(extent, end, len, &bytes);
                took_piece(carry, recorder, bytes, read_at, eof, reads.bound)
            });
            let took = match taken {
                Ok(took) => took,
                Err(e) => return Ok((Some(Err(e)), None)),
            };
            // A `COPY` block's rows: no run's row excess to draw.
            match draw_here(Drawing::held(holder).parking(), read_at, took.absorbing, None) {
                Here::Met => (bytes, eof) = (took.bytes, took.eof),
                Here::Ends(begun) => return Ok((Some(Ok(took)), begun)),
            }
        }
    }
}

/// **What a `COPY` piece does with `bytes`, its read at `at`, where it was
/// read**: the line they end or grow held to `bound` before anything is
/// drawn for it, as the serial loop holds it, and what the draw will charge,
/// the read ending the file where `eof`.
fn took_piece(
    carry: &mut ChunkCarry,
    recorder: &mut Recorder<dyn RowObserver>,
    bytes: Bytes,
    (within, at): (&Position, u64),
    eof: bool,
    bound: usize,
) -> Result<Took> {
    if carry.passes_bound(&bytes, bound) {
        let offset = within.at(at - carry.carried() as u64);
        return Err(Error::LineTooLong { offset, table: None, bound });
    }
    let absorbing = carry.absorbing(at, &bytes, eof, folding(recorder).as_deref());
    Ok(Took { bytes, absorbing, eof })
}

pub(crate) mod run;
pub(crate) mod width;

#[cfg(test)]
pub(crate) mod tests;
