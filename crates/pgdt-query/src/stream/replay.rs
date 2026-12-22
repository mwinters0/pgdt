//! Pass 2, for one sub-stream: replaying its segments in file order, and a
//! block made active — at a `COPY` header or an `INSERT` run's first
//! statement the scanner read, inside a block where a piece of it starts (a
//! partition's, a pruned run's, or one a dynamic filter skips to), at an
//! `INSERT` run's checkpoint, or where a token resumes — with what the loop
//! records of where it is.

pub(super) mod dynamic;
pub(super) mod partition;
pub(super) mod plan;
pub(super) mod segment;

use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use arrow::array::RecordBatch;
use async_stream::try_stream;
use bytes::Bytes;
use futures::Stream;

use pgdt_codec::SchemaMode;
use pgdt_core::BlockHeader;
use pgdt_core::internal::{RawRow, RowSplit, validated_prefix};
use pgdt_core::{Error, Holding, Position, Result};
use pgdt_dump::internal::{Drawing, FieldFold, ReadsChunks, announce_read_loop, read_out};
use pgdt_dump::{ChunkedScanner, Event, Row, RunRow, RunTuple, Scanner};
use pgdt_io::internal::ReaderThread;
use pgdt_io::{Admission, BlockingRead, ByteRangeSource, Holder, Ledger, RegisteredRun, RunFloor};
use pgdt_mapping::internal::open_run;
use pgdt_model::internal::BlockIdExt;
use pgdt_model::{BlockAddress, BlockId, Construct, FileLine, RowSyntax, StandardStrings};

use self::dynamic::{DynamicRead, Skip};
use self::plan::{ReplayPlan, charged, resolve_for_query};
use self::segment::{Segment, SegmentEntry, first_row_start};
use super::note::EarlyStop;
use super::resume::{InCopyResume, ResumeToken};
use super::table::StreamShared;
use crate::batch::{RetainedChunks, RowBatcher, RowsOf};
use crate::predicate::ResolvedExpr;
use crate::prune::SortedStop;

/// What a replay's scanner resumes under at a `COPY` block, whose rows no
/// `standard_conforming_strings` reads; an `INSERT` run's is its tag's
/// (`docs/design/decisions.md`, "D179").
const COPY_ONLY: StandardStrings = StandardStrings::On;

/// What a replay's scanner numbers lines from where it resumes inside a
/// block's rows, or at a token, knowing no line there: it reads no line's
/// number, a `COPY` refusal keeping the server's count of its rows.
const UNNUMBERED: FileLine = FileLine::FIRST;

/// Pass 2, for one sub-stream: replay `segments` in file order, in batches of
/// at most `max_rows` rows and whatever else `plan.query_options` bounds them
/// by. This is the whole of the row path: a serial resume is this function
/// over one segment per kept run of each matching block from the token on, a
/// partitioned replay it over each group
/// [`plan_partitions`](self::partition::plan_partitions) handed out, or a
/// dynamic filter's cut at its first poll.
///
/// **Under a [`DynamicFilter`](crate::stream::replay::dynamic::DynamicFilter)** (`dynamic`), each row group the replay
/// enters is first asked of the filter's state ([`DynamicRead::at_row`]), and
/// the group being read is asked again where the state has moved by the next
/// chunk the replay takes ([`DynamicRead::at_chunk`]): one it rules out ends
/// the segment there, and the replay re-enters the block at the next group it
/// keeps as a piece starting inside the data, the segment's limit unchanged.
/// Under [`RowEvaluation::On`](crate::stream::replay::dynamic::RowEvaluation::On), a row the static filter keeps is evaluated
/// against the state before a column of the row decodes, in every block, and
/// dropped where it rejects it ([`DynamicRead::rejects`]). A block sorted on a
/// bound the state requires stops at its first row past it, as under a static
/// filter's.
///
/// **A row nothing planned here reads a field of is streamed** once it
/// outgrows its chunk ([`reads_no_field`]): counted and held to its block's
/// width, its bytes never held and kept whatever `dynamic` reads, so a
/// replay whose plan reads no field of a `COPY` block holds none of its
/// lines at any length, as its line charge assumes (`docs/design/decisions.md`, "D138", "D160").
///
/// **A line held past its chunk term draws on `ledger`** before its chunk is
/// absorbed (`docs/design/decisions.md`, "D158"), charged its bytes and what
/// the query's one factor says its batch decodes beside them
/// ([`ReplayPlan::factor`]). Its row ends its batch, and the draw is
/// returned before any batch is yielded: a stream suspended at a yield holds
/// nothing, so a caller holding it back stalls no other, and a cut before
/// the row draws again once the earlier rows are out
/// (`docs/design/decisions.md`, "D159").
///
/// **Its reader parks where the ledger asks it to**, as a parse's does: it
/// stands where it reads before absorbing each read, and one asked parks
/// there holding no read and emits nothing for it: the batch it holds rows
/// of is kept, its text columns' views into read chunks re-owned first
/// ([`RowBatcher::own_views`]), so its batches are cut where an unlimited
/// ledger's are, and what the batch keeps comes off what its park gives back,
/// a sub-stream more parked where that leaves the excess uncovered. It resumes as what passes the room falls, a draw returned or
/// statistics freed; it stands aside before every yield, so a caller holding
/// it back at a batch stalls no line (`docs/design/decisions.md`, "D163").
// upstream: UF5 -- a plan may hold a yielded batch, and its line's copy, unreserved.
// deficiency: KD174 — the draw returned at the yield, a round-robin
// repartition above the scan keeps the batch's decoded copy of the line in
// its coalescer, one per output partition, until its output batch fills; at
// fewer scan partitions than `target_partitions` that is several long lines
// held at once outside every reservation and every carve, past what the
// margin absorbs on some cuts, so the process passes the allowance the
// arrangement was carved from. Billing every plan for `target_partitions`
// copies charges one holding none (UF5's rejections). **(c) unowned**;
// promoted by UF5's fix landing or a phase taking up `pgdt sql`'s resident.
#[allow(clippy::too_many_arguments)]
pub(super) fn replay(
    plan: Arc<ReplayPlan>,
    ledger: Ledger,
    max_rows: usize,
    segments: Vec<Segment>,
    shared: StreamShared,
    resume: Option<ResumeToken>,
    fingerprint: u64,
    dynamic: Option<DynamicRead>,
) -> impl Stream<Item = Result<RecordBatch>> + Send {
    try_stream! {
        let read = plan.read;
        let semantics = plan.query_options.semantics;

        // The chunk length every segment's replay repeats, announced once for
        // the whole sub-stream, and the replay registered as a run of its own
        // arrangement, a cold query carving its two passes apart because they
        // split differently: with the file until the sub-stream ends, and
        // with another source a block lies in while it reads that block.
        // **The replay loop could not grant a
        // wait** (`docs/design/decisions.md`, "D5"): a batch's
        // `StringViewBuilder` holds every chunk it has taken a `Utf8View` into
        // until it flushes or its reader parks, so this loop can never be the
        // task that frees one it waits on. Stated rather than left to the
        // default, so whatever the mapping pass granted is un-stated on the
        // same source. And the replay's ledger, whose floor a source sizing
        // its decode as it reads checks it against
        // (`docs/design/decisions.md`, "D289").
        let floor = ledger.run_floor();
        let _registered = begin(plan.sources.file().as_ref(), &plan, &floor);

        let mut emits =
            Emits::new(&shared, resume.as_ref().map_or(0, |t| t.rows_emitted), fingerprint);
        // Where a token paused inside a `COPY` block, and which block: its
        // scanner resumes the first segment only where that segment holds the
        // pause. One paused inside an `INSERT` run is resumed by its segment,
        // entered at the checkpoint before the pause (`Segment::resumed_at`).
        let paused_in = resume
            .as_ref()
            .and_then(|t| t.in_copy.as_ref().map(|ic| (t, ic)))
            .filter(|(_, in_copy)| !in_copy.in_run)
            .map(|(token, in_copy)| (token.offset.offset(), &in_copy.block));

        // Only the first segment can start mid-row (a resumed stream paused
        // between two of one block's rows); its scanner and in-flight batcher
        // are prebuilt here.
        let (active, mut first_scanner) = match &resume {
            Some(token) if paused_in.is_some() => {
                let (scanner, active) = resume_state(token, &plan, max_rows)?;
                (active, Some(scanner))
            }
            _ => (None, None),
        };
        // This sub-stream's draws, for one line at a time, each charged its
        // bytes and the query's decode beside them, and a run's rows
        // (`pgdt_dump::internal::held_charge`), its holder in `Replaying`.
        let factor = plan.factor();
        let charge = move |held: u64| charged(factor, held);

        // Every block holding a stop gets its entry up front, so a drained
        // stream tells one whose stop never fired from one with none planned.
        // A block's segments are adjacent, being in file order.
        {
            let mut early_stops = shared.early_stops.lock().unwrap();
            for segment in &segments {
                let block = segment.address.id();
                if plan.stops.contains_key(&block)
                    && early_stops.last().is_none_or(|last| last.block != block)
                {
                    early_stops.push(EarlyStop { block, unread_bytes: None });
                }
            }
        }

        // This sub-stream's thread, asked for its source's read as it starts
        // and as it goes on to a block lying in another, and what its scan
        // holds, carried there with each job (`docs/design/decisions.md`,
        // "D281", "D299").
        let (file, holdings) = (plan.sources.file().as_ref(), plan.sources.holdings());
        let mut thread = ReaderThread::new(file, holdings, "a replay's reader");
        let mut state = Box::new(Replaying {
            plan: Arc::clone(&plan),
            max_rows,
            split: RowSplit::default(),
            dynamic,
            active,
            reading: None,
            holder: ledger.holder(),
        });

        // A segment a dynamic filter cut short is followed by the rest of it
        // the filter keeps, re-entered ahead of the segments after it.
        let mut queue = VecDeque::from(segments);
        // This sub-stream registered with the source of the block it reads,
        // where that is another than the file's.
        let mut own: Option<RegisteredRun<'_>> = None;
        // The last block read in an archive's entry, and whether to its end.
        let mut entered: Option<(BlockAddress, bool)> = None;
        while let Some(segment) = queue.pop_front() {
            if let Some((left, whole)) = entered.take_if(|(at, _)| at.id() != segment.address.id()) {
                leave(&plan, &left, whole).await?;
                drop(own.take());
            }
            let (header, address) = (&segment.header, segment.address.clone());
            let id = address.id();
            let seg_start = segment.start;
            let seg_limit = segment.limit;
            let seg_end = address.end_offset;
            let block_database = plan.database.clone();
            let source = plan.sources.of(&id).as_ref();
            if thread.reads(source) {
                drop(own.replace(begin(source, &plan, &floor)));
            }
            if address.entry.is_some() {
                entered = Some((address.clone(), false));
            }
            if let Some(dynamic) = state.dynamic.as_mut() {
                dynamic.enter((header, &address), &plan);
            }

            let resumes_here = paused_in.is_some_and(|(offset, paused)| {
                *paused == id
                    && segment.start < offset
                    && offset <= seg_limit
            });
            let resumed = first_scanner.take();
            if resumed.is_some() && !resumes_here {
                // The pause lies before this segment, and every row between
                // the two is in a group pruning skipped: the paused block
                // state holds nothing and is dropped.
                state.active = None;
            }
            let scanner = match resumed.filter(|_| resumes_here) {
                Some(scanner) => scanner,
                None => match segment.entry {
                    SegmentEntry::Header => {
                        let strings = match segment.syntax {
                            RowSyntax::Insert { strings } => strings,
                            RowSyntax::Copy => COPY_ONLY,
                        };
                        Scanner::resume(address.header(), None, strings, address.line)
                    }
                    // Inside an `INSERT` run, at a checkpoint: its
                    // statement's head read first, the table declared as the
                    // pass that mapped it declared it, and the run's tuples
                    // counted on from the checkpoint's row.
                    SegmentEntry::Checkpoint(checkpoint) => {
                        let from = address.header().at(address.data_offset + checkpoint.statement);
                        let head = read_exactly(source, from, checkpoint.head).await?;
                        let declared = open_run(
                            &header.qualified_name(),
                            plan.metadata.as_deref(),
                            block_database.as_deref(),
                        );
                        let at = (header, &address, segment.syntax);
                        let scanner = Scanner::resume_in_run(at, &checkpoint, declared, &head)
                            .ok_or_else(|| moved(address.header()))?;
                        let mut opened = activate(
                            id.clone(),
                            (header.clone(), address.header(), segment.syntax),
                            block_database.clone(),
                            &plan,
                            max_rows,
                        )?;
                        if let Some(run) = opened.run.as_mut() {
                            run.tuples = checkpoint.row;
                        }
                        state.active = Some(opened);
                        scanner
                    }
                    SegmentEntry::Interior | SegmentEntry::FirstRow => {
                        debug_assert!(!segment.syntax.is_insert(), "a run is entered at its start");
                        // Where this piece's first row starts — and whether
                        // it has one at all. A row starting past its limit is
                        // the next piece's, so the search ends there: a piece
                        // finding none had two cuts fall inside one row,
                        // which belongs to the piece before it.
                        let end = seg_limit.min(seg_end);
                        let row_start = match segment.entry {
                            SegmentEntry::FirstRow => Some(address.data_offset),
                            _ => first_row_start(source, segment.start, end, read.chunk()).await?,
                        }
                        .filter(|&start| start <= seg_limit && start < seg_end);
                        let Some(row_start) = row_start else { continue };
                        let skip = state.dynamic.as_mut().map_or(Skip::Read, |dynamic| {
                            dynamic.at_row(row_start, seg_start, seg_limit, semantics)
                        });
                        match skip {
                            Skip::Read => {}
                            Skip::To(start) => {
                                queue.push_front(segment.rest_from(start, &[]));
                                continue;
                            }
                            Skip::Rest => continue,
                        }
                        // No header line is in range, so the block's state
                        // comes off the map's own copy of it.
                        state.active = Some(activate(
                            id.clone(),
                            (header.clone(), address.header(), RowSyntax::Copy),
                            block_database.clone(),
                            &plan,
                            max_rows,
                        )?);
                        let in_copy = Some((address.header_offset, 0));
                        Scanner::resume(address.header().at(row_start), in_copy, COPY_ONLY, UNNUMBERED)
                    }
                },
            };
            let chunked = ChunkedScanner::new(scanner, seg_end, read);
            // What a read's or a draw's refusal names.
            let table = header.qualified_name();
            state.reading = Some(Reading::new(segment, chunked));
            #[cfg(feature = "introspect")]
            state.reading.as_mut().expect(READING).chunked.place(pgdt_core::internal::Reader::Replay);

            // What precedes the segment's first read; each later one is
            // settled by the job whose chunk's events ran out, which reads
            // it there (`Replaying::after_chunk`).
            let mut next = state.before_read();
            loop {
                let kept = match next {
                    Next::End => break,
                    Next::Read(kept) => kept,
                };
                // The read, held to the bound and measured for its draw on
                // the thread — made already by the job before, where it could
                // read there — then drawn for here, what a wait drops read
                // again there.
                let (read_back, mut bytes, absorbing) = ChunkedScanner::read_on(state, &thread, true)
                    .await
                    .map_err(|e| e.in_copy_of(|| table.clone()))?;
                state = read_back;
                let Replaying { holder, reading, .. } = &mut *state;
                let drawing = Drawing::charged(holder, &charge);
                let drawing = match kept {
                    Some(kept) => drawing.keeping(kept),
                    None => drawing,
                };
                let absorbing = absorbing.expect("a read loop drawing measures its draw");
                reading
                    .as_mut()
                    .expect(READING)
                    .chunked
                    .draw_on(drawing, &thread, &mut bytes, absorbing)
                    .await
                    .map_err(|e| e.in_copy_of(|| table.clone()))?;

                // The chunk scanned on the thread, a job ending at each
                // batch it yields and at its events' end, one running on
                // across chunks whose draw waits on nothing: each batch
                // emitted here, and the draw it held taken again where its
                // rows are still held
                // (`docs/design/decisions.md`, "D159", "D191"). The job its
                // events run out in settles what follows, reads the next
                // chunk and scans on where its draw waits on nothing ("D281").
                let mut job = Job::chunk(bytes, &state.holder);
                loop {
                    let (scanned, stop, after) = thread
                        .run_reading(move |read| {
                            let (stop, after) = state.scan_on(job, read, &charge);
                            (state, stop, after)
                        })
                        .await?;
                    state = scanned;
                    match stop? {
                        Scanned::Out => {
                            next = after.expect("a chunk run out settles what follows");
                            break;
                        }
                        Scanned::Emit(flushed, after) => {
                            yield emits.publish(*flushed, &mut state.holder);
                            if let Some(line) = after.hold {
                                let line = (address.header().at(line.0), line.1);
                                hold_again(&mut state.holder, line).await?;
                            }
                            job = Job::Resume(after.then);
                        }
                    }
                }
            }
            // Whatever the segment's last line drew is returned with it.
            state.holder.release();

            let Replaying { dynamic, reading, .. } = &mut *state;
            let reading = reading.as_mut().expect(READING);
            if let Some(stopped_at) = reading.stopped_at {
                let owned_end = seg_limit.saturating_add(1).min(address.terminator_offset);
                let unread = owned_end.saturating_sub(stopped_at);
                if unread > 0 {
                    let mut early_stops = shared.early_stops.lock().unwrap();
                    record_unread(&mut early_stops, id.clone(), unread);
                }
            }
            if let Some((_, whole)) = &mut entered {
                *whole = reading.stopped_at.is_none()
                    && reading.rest_from.is_none()
                    && seg_limit.saturating_add(1) >= address.terminator_offset;
            }
            if let Some(start) = reading.rest_from {
                let checkpoints = dynamic.as_ref().map_or(&[][..], |d| d.checkpoints(&id));
                queue.push_front(reading.segment.rest_from(start, checkpoints));
            }

            // A segment that stopped at its limit rather than at the block's
            // `\.` has no `CopyEnd` to flush it, so it flushes here — and
            // clears the block state either way, the next segment possibly
            // being a different block with a different schema
            // ([`Replaying::flush_out`]).
            if state.active.as_ref().is_some_and(|open| !open.batcher.is_empty()) {
                let (flushed_out, flushed) = thread
                    .run(move || {
                        let flushed = state.flush_out();
                        (state, flushed)
                    })
                    .await?;
                state = flushed_out;
                yield emits.publish(*flushed?, &mut state.holder);
            }
            state.active = None;
            state.reading = None;
        }
        if let Some((left, whole)) = entered {
            leave(&plan, &left, whole).await?;
        }
    }
}

/// **What a sub-stream of `plan` tells `source`, and the owner of what the
/// dump's readers hold, before its first read of it**: the replay's chunk and
/// that it grants no wait, its ledger's `floor`, and that the replay reads it,
/// until what this answers is dropped ([`announce_read_loop`]).
fn begin<'a>(
    source: &'a dyn ByteRangeSource,
    plan: &ReplayPlan,
    floor: &Option<RunFloor>,
) -> RegisteredRun<'a> {
    let registered = announce_read_loop(source, plan.sources.holdings(), plan.read, &plan.run);
    source.hint_floor(floor.clone());
    registered
}

/// **Leave the entry holding the block at `address`**, a sub-stream's last
/// read of it made: read out where its rows were read to their end, the checks
/// its writer left then compared ([`read_out`]). The sub-stream then ends its
/// registration with the entry's source, which gives back the decode it holds
/// for a reader, a plan holding one source an entry for as long as it lives
/// (`docs/design/decisions.md`, "D306").
async fn leave(plan: &ReplayPlan, address: &BlockAddress, whole: bool) -> Result<()> {
    let source = plan.sources.of(&address.id()).as_ref();
    if whole {
        read_out(source, &address.start(), address.end_offset).await?;
    }
    source.complete_reads().await
}

/// What [`Replaying`]'s scan expects of a replay between a segment's
/// scanner being built and its last chunk read.
const READING: &str = "a segment is being read";

/// **What a replay's scan holds**, carried to its thread with each job and
/// back with its answer (`docs/design/decisions.md`, "D281"): the plan, the
/// one row split it reuses, its dynamic filter, the block it reads rows of,
/// and the segment it is reading.
struct Replaying {
    plan: Arc<ReplayPlan>,
    max_rows: usize,
    /// One buffer for the whole replay: every row of a block has the same
    /// width, so it grows only at a block wider than any before.
    split: RowSplit,
    dynamic: Option<DynamicRead>,
    active: Option<Active>,
    reading: Option<Reading>,
    /// This sub-stream's draws, carried with the scan, so the job whose
    /// chunk's events ran out stands where it reads next before it reads.
    holder: Holder,
}

/// **What follows a chunk of a segment**: its end, or a read, kept to park
/// with the batch's views re-owned where its reader was asked to
/// (`docs/design/decisions.md`, "D162", "D163").
enum Next {
    End,
    /// What the batch keeps while parked, `None` where its reader holding a
    /// batch was not asked to park, `Some(0)` where it holds none and its
    /// draw stands for it ([`Drawing::keeping`]).
    Read(Option<u64>),
}

/// **One segment as its replay reads it**: its scanner, the chunks its rows'
/// views point into, how it ended, and what the chunk in hand drew.
struct Reading {
    segment: Segment,
    chunked: ChunkedScanner,
    chunks: RetainedChunks,
    /// Set once this segment has read the line that ends at or past its
    /// limit — the last it owns, and the one the next segment's search
    /// skips, so the two tile — or a row past its block's sorted bound,
    /// after which it owns none the filter keeps, or the start of a group a
    /// dynamic filter rules out. A later segment of the same block stops at
    /// its own first row, where pruning has not already skipped it.
    past_limit: bool,
    /// Where the row that stopped this segment ends, if one did.
    stopped_at: Option<u64>,
    /// Where the rest of this segment is searched from, where a dynamic
    /// filter ruled out the group its next row starts.
    rest_from: Option<u64>,
    /// The first tuple of an `INSERT` run this segment read and does not own
    /// — past its limit, or in a group a dynamic filter rules out — where a
    /// token past its last batch resumes.
    unowned: Option<u64>,
    /// The line the chunk in hand's carry pass completes, where it was drawn
    /// for past its chunk term, or the run's tuple whose row's excess was
    /// drawn, the chunk beginning at it, and its charge: its row, the
    /// chunk's first, ends its batch (`docs/design/decisions.md`, "D159",
    /// "D189").
    drawn: Option<(u64, NonZeroU64)>,
    /// What the chunk in hand's absorb drew, which a reader reading a run
    /// holds until the chunk's events run out, its rows the scanner's: drawn
    /// again past each batch emitted inside the run ("D191").
    absorbed: Option<(u64, NonZeroU64)>,
    /// Where the chunk in hand ends: every read chunk before it is released
    /// once its events run out.
    chunk_end: u64,
}

impl Reading {
    fn new(segment: Segment, chunked: ChunkedScanner) -> Self {
        Self {
            segment,
            chunked,
            chunks: RetainedChunks::new(),
            past_limit: false,
            stopped_at: None,
            rest_from: None,
            unowned: None,
            drawn: None,
            absorbed: None,
            chunk_end: 0,
        }
    }
}

impl ReadsChunks for Box<Replaying> {
    /// No row a replay streams is folded.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.reading.as_mut().expect(READING).chunked, None)
    }
}

/// **What a job scanning a replay's chunk is handed**: the chunk, read and
/// drawn for, with what its reader held once it was, or where the job
/// before it stopped.
enum Job {
    Chunk {
        bytes: Bytes,
        /// The charge its reader holds for the line it drew for.
        held: u64,
        /// The line and charge its absorb drew.
        absorbed: Option<(u64, NonZeroU64)>,
    },
    Resume(Pending),
}

impl Job {
    /// `bytes`, read and drawn for through `holder`, with what it holds once
    /// they were.
    fn chunk(bytes: Bytes, holder: &Holder) -> Self {
        let absorbed = holder.drawn().map(|(start, charge)| (start.offset(), charge));
        Job::Chunk { bytes, held: holder.held(), absorbed }
    }
}

/// **Where a job left its chunk's events at a batch it emitted**, for the
/// next to take up.
enum Pending {
    /// A `COPY` row the batch was cut before (`RowBatcher::cuts_before`),
    /// not yet pushed: `len` bytes at `offset` of the span it was scanned
    /// out of, `validated` where they were read as text, and `drawn` where
    /// its line was drawn for, so its row ends its batch.
    Row { offset: u64, len: usize, validated: bool, drawn: bool },
    /// The tuple of an `INSERT` run the batch was cut before, its row the
    /// scanner's still, and `drawn` as a row's.
    Tuple { range: Range<u64>, drawn: bool },
    /// What follows an event once its row, if any, is pushed: a flush where
    /// it `counted` one, and the segment's limit and the dynamic filter's
    /// group asked of the next row where it stands `at_row`.
    Tail { counted: bool, at_row: bool },
}

/// **What a job scanning a replay's chunk answers**.
enum Scanned {
    /// The chunk's events ran out, or its segment ended in it.
    Out,
    /// A batch to emit, and what the job after it takes up.
    Emit(Box<Flushed>, After),
}

/// **What the replay does past a batch it emitted**: draws `hold` again,
/// where its rows are still held, then scans on from `then`.
struct After {
    hold: Option<(u64, NonZeroU64)>,
    then: Pending,
}

/// What one event left its job to do.
enum Step {
    /// Take the next event, nothing following this one.
    Next,
    /// What follows an event ([`Pending::Tail`]).
    Tail { counted: bool, at_row: bool },
    /// End the segment.
    Break,
    /// Emit a batch.
    Emit(Box<Flushed>, After),
}

impl Replaying {
    /// **Scan the chunk in hand on its thread** from where `job` says, until
    /// its events run out, its segment ends, or a batch is to be emitted:
    /// every event the replay reads, its rows filtered and decoded where they
    /// were read (`docs/design/decisions.md`, "D281").
    fn scan(&mut self, job: Job) -> Result<Scanned> {
        #[cfg(test)]
        self.plan.scanned_on.lock().unwrap().push(std::thread::current().id());
        let Self { plan, max_rows, split, dynamic, active, reading, holder: _ } = self;
        let plan: &ReplayPlan = plan;
        let max_rows = *max_rows;
        let Reading {
            segment,
            chunked,
            chunks,
            past_limit,
            stopped_at,
            rest_from,
            unowned,
            drawn,
            absorbed,
            chunk_end,
        } = reading.as_mut().expect(READING);
        let (header, address) = (&segment.header, &segment.address);
        let id = address.id();
        let (seg_start, seg_limit) = (segment.start, segment.limit);
        let stop = plan.stops.get(&id);
        let semantics = plan.query_options.semantics;
        // A field read verbatim is refused by nothing ([`refused_read`]).
        let typed = plan.query_options.schema_mode != SchemaMode::Strings;
        // A `\v` tuple's row is written as v17 reads it, which a floor of 17
        // or later reads (`MajorFloor::reads`).
        let reads_vt = plan.query_options.restoring_major_floor.reads(Construct::VerticalTab);

        let (mut chunk, mut pending) = match job {
            Job::Chunk { bytes, held, absorbed: drew } => {
                let mut chunk = chunked.feed(bytes, None);
                *drawn = chunk
                    .held()
                    .map(|(start, _)| start)
                    .or_else(|| chunk.scanner().run_drawn().map(|excess| excess.offset))
                    .and_then(|start| Some((start, NonZeroU64::new(held)?)));
                if drawn.is_some()
                    && let Some(open) = active.as_mut()
                {
                    open.batcher.holds_drawn_line();
                }
                *absorbed = drew;
                // Whether the line this chunk leaves for the next may be
                // streamed: said again each chunk, a block entered inside
                // its data having no header to say it at.
                if let Some(open) = active.as_ref()
                    && chunk.scanner().in_copy_block()
                {
                    chunk.stream_rows(reads_no_field(open, stop));
                }
                // The carried line first, being earlier in the file: a row of
                // the carry pass lies whole in it and in no read chunk.
                if let Some((start, line)) = chunk.held() {
                    chunks.retain(start, line);
                }
                let (offset, bytes) = chunk.read();
                if !bytes.is_empty() {
                    chunks.retain(offset, bytes);
                }
                *chunk_end = offset + bytes.len() as u64;
                (chunk, None)
            }
            Job::Resume(pending) => (chunked.events(), Some(pending)),
        };
        let (drawn, absorbed) = (*drawn, *absorbed);
        // The rows of the span being scanned, validated as UTF-8 in one pass
        // rather than one `from_utf8` per field: the span's base, where the
        // pass started — the first row this job took that will decode
        // something — and what it validated, which turns a row's file offset
        // into a position in it. **Taken on the first row that will decode
        // something**, so a query that decodes nothing pays nothing
        // (`docs/design/decisions.md`, "D27"), and a job taken up past a
        // batch validates from its own first such row, again over what the job
        // before it validated past that row.
        let mut validated: Option<(u64, u64, &str)> = None;

        loop {
            let step = match pending.take() {
                // The row the batch was cut before, pushed into the next.
                Some(Pending::Row { offset, len, validated: text, drawn }) => {
                    let open = active.as_mut().expect("a row cut before is its block's");
                    if drawn {
                        open.batcher.holds_drawn_line();
                    }
                    let (span_base, span) = chunk.span();
                    let bytes = usize::try_from(offset - span_base)
                        .ok()
                        .and_then(|from| span.get(from..)?.get(..len))
                        .expect("a row lies in the span it was scanned from");
                    let raw = match text.then(|| std::str::from_utf8(bytes).ok()).flatten() {
                        Some(row) => RawRow::validated(row),
                        None => RawRow::unchecked(bytes),
                    };
                    open.batcher.push_row(offset, raw, split, chunks)?;
                    Step::Tail { counted: true, at_row: true }
                }
                // The tuple the batch was cut before, pushed into the next.
                Some(Pending::Tuple { range, drawn }) => {
                    let open = active.as_mut().expect("a tuple cut before is its run's");
                    if drawn {
                        open.batcher.holds_drawn_line();
                    }
                    let Some(Ok(row)) = chunk.run_row() else {
                        return Err(moved(address.header()));
                    };
                    let raw = RawRow::unchecked(row.raw);
                    open.batcher.push_written_row(range, raw, split, chunks)?;
                    Step::Tail { counted: true, at_row: false }
                }
                Some(Pending::Tail { counted, at_row }) => Step::Tail { counted, at_row },
                None => {
                    let Some(event) = chunk.next_event()? else { break };
                    // Whether the scanner now stands at a row's start
                    // inside the block's data, and whether a row was taken.
                    let counted =
                        matches!(event, Event::Row(_) | Event::StreamedRow(_) | Event::RunTuple(_));
                    // A run's tuple is asked of a dynamic filter as it is
                    // read, its next one's start being unknown here.
                    let at_row = matches!(
                        event,
                        Event::Row(_) | Event::StreamedRow(_) | Event::CopyStart(_)
                    );
                    let tail = Step::Tail { counted, at_row };
                    match event {
                        Event::CopyStart(start) => {
                            let at = address.header().at(start.header_offset);
                            let opened = activate(
                                BlockId::at_header(at.clone()),
                                (start.header, at, RowSyntax::Copy),
                                plan.database.clone(),
                                plan,
                                max_rows,
                            )?;
                            chunk.stream_rows(reads_no_field(&opened, stop));
                            *active = Some(opened);
                            tail
                        }
                        Event::Row(row) => 'row: {
                            let Some(open) = active.as_mut() else { break 'row tail };
                            let unchecked = RawRow::unchecked(row.raw);
                            let mut text = false;
                            let raw = if open.batcher.decodes_fields()
                                || open.filter.reads_fields()
                                || dynamic.as_ref().is_some_and(DynamicRead::reads_fields)
                            {
                                let (span_base, span) = chunk.span();
                                let (base, prefix) = match validated {
                                    Some((key, base, prefix)) if key == span_base => (base, prefix),
                                    _ => {
                                        let from = row
                                            .offset
                                            .checked_sub(span_base)
                                            .and_then(|from| usize::try_from(from).ok())
                                            .filter(|&from| from <= span.len())
                                            .unwrap_or(0);
                                        let base = span_base + from as u64;
                                        let prefix = validated_prefix(&span[from..]);
                                        validated = Some((span_base, base, prefix));
                                        (base, prefix)
                                    }
                                };
                                match row_text(prefix, base, &row) {
                                    Some(row) => {
                                        text = true;
                                        RawRow::validated(row)
                                    }
                                    None => unchecked,
                                }
                            } else {
                                unchecked
                            };
                            // One split per row, shared
                            // (`docs/design/decisions.md`, "D28").
                            split.restart();
                            let keep = open.filter.matches(
                                raw,
                                split,
                                open.batcher.block(),
                                row.offset,
                            )?;
                            // A kept row a dynamic filter's state rejects is
                            // dropped before a column of it decodes
                            // (`DynamicRead::rejects`).
                            let rejected = keep
                                && dynamic.as_ref().is_some_and(|dynamic| {
                                    dynamic.rejects(raw, split, open.batcher.block(), row.offset)
                                });
                            // A row a filter keeps makes every term of its
                            // stop `True`, so the static stop is asked only of
                            // a row its filter rejected, and the dynamic
                            // one's, in a group it is armed in
                            // (`DynamicPruning::arm`), of a row either filter
                            // rejected and of every row there where its rows
                            // are not evaluated.
                            let dynamic_stop = dynamic.as_ref().and_then(DynamicRead::stop);
                            let unevaluated =
                                dynamic.as_ref().is_some_and(|dynamic| !dynamic.evaluates_rows());
                            let passed = if keep {
                                (rejected || unevaluated)
                                    && dynamic_stop.is_some_and(|stop| stop.passed(raw, split))
                            } else {
                                stop.is_some_and(|stop| stop.passed(raw, split))
                                    || dynamic_stop.is_some_and(|stop| stop.passed(raw, split))
                            };
                            if passed {
                                *past_limit = true;
                                *stopped_at = Some(chunk.scanner().position());
                            } else if keep && !rejected {
                                // A long nested value starts a batch of its
                                // own (`RowBatcher::cuts_before`): the rows
                                // before it are emitted, and a pause there
                                // resumes at its row, which is counted as
                                // read and is the next. The row's line, still
                                // held, is drawn for again, held once under
                                // the floor, and its row marked drawn again,
                                // the flush having cleared the mark: its row
                                // ends its batch whatever its value reads as
                                // (`docs/design/decisions.md`, "D159").
                                if open.batcher.cuts_before(raw, split) {
                                    let read = open.rows_read(chunk.scanner());
                                    let in_copy = open.in_copy(read.saturating_sub(1));
                                    let flushed = flush(open, chunks, row.offset, Some(in_copy))?;
                                    let hold = drawn.filter(|&(start, _)| start == row.offset);
                                    let (offset, len) = (row.offset, row.raw.len());
                                    let drawn = hold.is_some();
                                    let then = Pending::Row { offset, len, validated: text, drawn };
                                    break 'row Step::Emit(flushed, After { hold, then });
                                }
                                open.batcher.push_row(row.offset, raw, split, chunks)?;
                            }
                            tail
                        }
                        // A row nothing here reads a field of, counted as it
                        // went by (`reads_no_field`): its filter's answer is
                        // the tree's alone, and its fields are held to the
                        // block's width as a held row's are.
                        Event::StreamedRow(row) => {
                            if let Some(open) = active.as_mut()
                                && open.filter.matches_unread(open.batcher.block(), row.offset)?
                            {
                                open.batcher.push_counted_row(row.offset, row.fields, row.len)?;
                            }
                            tail
                        }
                        // The block is over, so its batch resumes outside it.
                        Event::CopyEnd(_) => match active.take() {
                            Some(mut open) if !open.batcher.is_empty() => {
                                let at = chunk.scanner().position();
                                let flushed = flush(&mut open, chunks, at, None)?;
                                let then = Pending::Tail { counted, at_row };
                                Step::Emit(flushed, After { hold: None, then })
                            }
                            _ => tail,
                        },
                        // An `INSERT` run's segment entered at its first
                        // statement: its table declared as the pass that
                        // mapped it declared it, so its tuples are written in
                        // the columns its block lists.
                        Event::RunStart(start) => {
                            if start.offset != address.data_offset {
                                return Err(moved(address.header()));
                            }
                            let metadata = plan.metadata.as_deref();
                            let qualified = start.qualified_name();
                            let database = plan.database.as_deref();
                            chunk.declare_run(open_run(&qualified, metadata, database));
                            *active = Some(activate(
                                id.clone(),
                                (header.clone(), address.header(), segment.syntax),
                                plan.database.clone(),
                                plan,
                                max_rows,
                            )?);
                            tail
                        }
                        Event::RunTuple(tuple) => 'tuple: {
                            let Some(open) = active.as_mut() else { break 'tuple Step::Next };
                            let Some(run) = open.run.as_mut() else { break 'tuple Step::Next };
                            // A statement holding a refused field is failed
                            // as it closes; its later rows are not read, but
                            // the statement is, past any limit or skip.
                            if run.refused.is_some() {
                                run.tuples += 1;
                                break 'tuple Step::Next;
                            }
                            // A tuple past the segment's limit is the next
                            // segment's, so this one ends before it.
                            if tuple.offset > seg_limit {
                                (*past_limit, *unowned) = (true, Some(tuple.offset));
                                break 'tuple Step::Break;
                            }
                            // One ahead of the segment's first, between the
                            // checkpoint it entered at and its start, an
                            // earlier segment's.
                            if !segment.owns(tuple.offset) {
                                run.tuples += 1;
                                break 'tuple Step::Next;
                            }
                            // The next row is this segment's: where it enters
                            // a group a dynamic filter rules out, the segment
                            // ends before it.
                            if let Some(dynamic) = dynamic.as_mut() {
                                let skip =
                                    dynamic.at_row(tuple.offset, seg_start, seg_limit, semantics);
                                if let Skip::To(start) = skip {
                                    *rest_from = Some(start);
                                }
                                if !matches!(skip, Skip::Read) {
                                    (*past_limit, *unowned) = (true, Some(tuple.offset));
                                    break 'tuple Step::Break;
                                }
                            }
                            run.tuples += 1;
                            if !run.founded {
                                if chunk.run_columns().as_ref() != Some(&header.columns) {
                                    return Err(moved(address.header()));
                                }
                                run.founded = true;
                            }
                            let row = match chunk.run_row() {
                                Some(Ok(row)) if row.vertical_tab.is_none() || reads_vt => row,
                                // The table read refused a run holding one,
                                // or a `\v` under a floor not reading it
                                // (`Error::InsertStatementUnread`), so the
                                // run moved.
                                Some(_) | None => return Err(moved(address.header())),
                            };
                            split.restart();
                            let refused = typed
                                .then(|| refused_read(open, &row, &tuple, split, dynamic.as_ref()))
                                .flatten();
                            if let Some(refused) = refused {
                                if let Some(run) = open.run.as_mut() {
                                    run.refused = Some(refused);
                                }
                                break 'tuple Step::Next;
                            }
                            let raw = RawRow::unchecked(row.raw);
                            let block = open.batcher.block();
                            let keep = open.filter.matches(raw, split, block, tuple.offset)?;
                            let rejected = keep
                                && dynamic.as_ref().is_some_and(|dynamic| {
                                    dynamic.rejects(raw, split, block, tuple.offset)
                                });
                            // As a `COPY` row's stops are asked, above.
                            let dynamic_stop = dynamic.as_ref().and_then(DynamicRead::stop);
                            let unevaluated =
                                dynamic.as_ref().is_some_and(|dynamic| !dynamic.evaluates_rows());
                            let passed = if keep {
                                (rejected || unevaluated)
                                    && dynamic_stop.is_some_and(|stop| stop.passed(raw, split))
                            } else {
                                stop.is_some_and(|stop| stop.passed(raw, split))
                                    || dynamic_stop.is_some_and(|stop| stop.passed(raw, split))
                            };
                            if passed {
                                *past_limit = true;
                                *stopped_at = Some(chunk.scanner().position());
                            } else if keep && !rejected {
                                // Cut as a `COPY` row's batch is, the run's
                                // rows, and the line or excess drawn with
                                // them, held still (D191).
                                if open.batcher.cuts_before(raw, split) {
                                    let read = open.rows_read(chunk.scanner());
                                    let in_copy = open.in_copy(read - 1);
                                    let flushed = flush(open, chunks, tuple.offset, Some(in_copy))?;
                                    let range = tuple.offset..tuple.end;
                                    let drawn =
                                        drawn.is_some_and(|(start, _)| start == tuple.offset);
                                    let then = Pending::Tuple { range, drawn };
                                    break 'tuple Step::Emit(
                                        flushed,
                                        After { hold: absorbed, then },
                                    );
                                }
                                open.batcher.push_written_row(
                                    tuple.offset..tuple.end,
                                    raw,
                                    split,
                                    chunks,
                                )?;
                            }
                            tail
                        }
                        Event::RunStatementEnd(end) => {
                            if let Some(open) = active.as_mut()
                                && let Some(run) = open.run.as_mut()
                                && let Some(refused) = run.refused.take()
                            {
                                return Err(refused.into_error(open, end.line, plan));
                            }
                            tail
                        }
                        // The run is over, so its batch resumes outside it:
                        // a statement its end closed with no `;` first.
                        Event::RunEnd(end) => match active.take() {
                            Some(mut open) => {
                                let refused = open.run.as_mut().and_then(|run| run.refused.take());
                                if let (Some(refused), Some(unclosed)) = (refused, end.unclosed) {
                                    return Err(refused.into_error(&open, unclosed.line, plan));
                                }
                                if open.batcher.is_empty() {
                                    tail
                                } else {
                                    let at = chunk.scanner().position();
                                    let flushed = flush(&mut open, chunks, at, None)?;
                                    let then = Pending::Tail { counted, at_row };
                                    Step::Emit(flushed, After { hold: None, then })
                                }
                            }
                            None => tail,
                        },
                        // A replay segment covers exactly one block, so the
                        // only non-row lines in range are a `COPY` block's
                        // header and `\.`, arriving as `CopyStart` and
                        // `CopyEnd`, or a run's statements, as the run's
                        // events above.
                        Event::Line(_) | Event::DollarQuoteEnd(_) => tail,
                        Event::LargeObjectStart(_) | Event::LargeObjectEnd(_) => tail,
                    }
                }
            };
            let (counted, at_row) = match step {
                Step::Next => continue,
                Step::Break => break,
                Step::Emit(flushed, after) => return Ok(Scanned::Emit(flushed, after)),
                Step::Tail { counted, at_row } => (counted, at_row),
            };
            // A run's batch resumes at its next tuple's start, which its line
            // may hold short of the scanner's position, as its piece is owned
            // by tuple starts (D185). Inside a run, its rows are held still
            // past the batch (D191).
            if counted
                && let Some(open) = active.as_mut()
                && open.batcher.should_flush()
            {
                let scanner = chunk.scanner();
                let in_copy = open.in_copy(open.rows_read(scanner));
                let at = scanner.run_next_tuple().unwrap_or_else(|| scanner.position());
                let flushed = flush(open, chunks, at, Some(in_copy))?;
                let hold = absorbed.filter(|_| open.run.is_some());
                let then = Pending::Tail { counted: false, at_row };
                return Ok(Scanned::Emit(flushed, After { hold, then }));
            }
            // The line just consumed ended at or past this segment's limit,
            // so it was its last. Checked after the event, the straddling row
            // being *this* segment's. A statement holding a refused field is
            // read on to its close, which fails the read. Inside an `INSERT`
            // run the scanner's position says nothing of ownership — a line
            // may hold tuples on both sides of the limit — so its first tuple
            // past the limit ends the segment, above.
            let line_past = chunk.scanner().position() > seg_limit
                && !active.as_ref().is_some_and(|open| open.run.is_some());
            if (*past_limit || line_past) && !draining(active.as_ref()) {
                *past_limit = true;
                break;
            }
            // The next row is this segment's: where it enters a group a
            // dynamic filter rules out, the segment ends.
            if at_row && let Some(dynamic) = dynamic.as_mut() {
                match dynamic.at_row(chunk.scanner().position(), seg_start, seg_limit, semantics) {
                    Skip::Read => {}
                    Skip::To(start) => {
                        *rest_from = Some(start);
                        *past_limit = true;
                        break;
                    }
                    Skip::Rest => {
                        *past_limit = true;
                        break;
                    }
                }
            }
        }

        // Every row of the chunk has had its chance to be referenced by a
        // zero-copy view, and what it leaves unconsumed is copied into the
        // carry, so nothing read so far is needed again — a line many chunks
        // long releases each as it is copied. Which chunks that releases is
        // `RetainedChunks`' rule, not this loop's.
        chunks.release_through(*chunk_end);
        Ok(Scanned::Out)
    }

    /// **Scan on its thread from where `job` says, and on into each next
    /// chunk whose draw waits on nothing**: [`scan`](Self::scan) until its
    /// events run out, what follows settled there
    /// ([`after_chunk`](Self::after_chunk)), and the chunk that reads drawn
    /// for here through its holder, charged `charge`
    /// ([`ChunkedScanner::draw_here`]) — one job until a batch to emit, the
    /// segment's end, a declined read, or a draw that would wait, park or
    /// give up (`docs/design/decisions.md`, "D281"). What follows a chunk
    /// whose events ran out, where it stopped there.
    fn scan_on(
        self: &mut Box<Self>,
        mut job: Job,
        read: Option<&dyn BlockingRead>,
        charge: &(dyn Fn(u64) -> u64 + Sync),
    ) -> (Result<Scanned>, Option<Next>) {
        loop {
            let stop = self.scan(job);
            if !matches!(stop, Ok(Scanned::Out)) {
                return (stop, None);
            }
            let next = Replaying::after_chunk(self, read);
            let Next::Read(kept) = next else { return (stop, Some(next)) };
            let Self { holder, reading, .. } = &mut **self;
            let drawing = Drawing::charged(holder, charge);
            let drawing = match kept {
                Some(kept) => drawing.keeping(kept),
                None => drawing,
            };
            match reading.as_mut().expect(READING).chunked.draw_here(drawing) {
                Some(bytes) => job = Job::chunk(bytes, holder),
                None => return (stop, Some(next)),
            }
        }
    }

    /// **What follows the chunk whose events just ran out**, settled in the
    /// job they ran out in: the segment's end where its last line is read or
    /// its block's end reached, and otherwise what precedes the next read
    /// ([`before_read`](Self::before_read)), that read made here through
    /// `read`, its source's read on this thread, so a chunk costs the replay
    /// one job (`docs/design/decisions.md`, "D281").
    fn after_chunk(state: &mut Box<Self>, read: Option<&dyn BlockingRead>) -> Next {
        let reading = state.reading.as_ref().expect(READING);
        if (reading.past_limit && !draining(state.active.as_ref())) || reading.chunked.at_end() {
            return Next::End;
        }
        let next = state.before_read();
        if matches!(next, Next::Read(_)) {
            ChunkedScanner::read_here(state, read, true);
        }
        next
    }

    /// **What precedes a segment's next read**: the dynamic filter's state
    /// read again where it has moved, a group it now rules out ending the
    /// segment before the chunk is read (`docs/design/decisions.md`, "D93") —
    /// but inside a statement holding a refused field, which is read to its
    /// close — and its reader standing where it reads, one asked to park
    /// parking holding no read and with its batch, the read chunks its views
    /// point into given up first ("D162", "D163").
    fn before_read(&mut self) -> Next {
        let Self { plan, dynamic, active, reading, holder, .. } = self;
        let reading = reading.as_mut().expect(READING);
        let (seg_start, seg_limit) = (reading.segment.start, reading.segment.limit);
        if let Some(dynamic) = dynamic.as_mut().filter(|_| !draining(active.as_ref())) {
            let at = reading.chunked.scanner().position();
            match dynamic.at_chunk(at, seg_start, seg_limit, plan.query_options.semantics) {
                Skip::Read => {}
                Skip::To(start) => {
                    reading.rest_from = Some(start);
                    return Next::End;
                }
                Skip::Rest => return Next::End,
            }
        }
        Next::Read(match active.as_mut() {
            Some(open) if !open.batcher.is_empty() => holder
                .stand(reading.chunked.read_pos())
                .then(|| open.batcher.own_views(&mut reading.chunks)),
            _ => Some(0),
        })
    }

    /// **The batch a segment ends with**, where it stopped at its limit
    /// rather than at the block's `\.`, which has no `CopyEnd` to flush it,
    /// its block's state cleared. Its token carries no in-copy state: a
    /// resume re-enters the block's data at its offset as an interior piece,
    /// or a run at the checkpoint before the first tuple it did not own
    /// (`Segment::resumed_at`), or past a sorted stop, the next tuple's.
    fn flush_out(&mut self) -> Result<Box<Flushed>> {
        let mut open = self.active.take().expect("a segment ending in a block flushes it");
        let reading = self.reading.as_mut().expect(READING);
        let scanner = reading.chunked.scanner();
        let next = reading.unowned.or_else(|| scanner.run_next_tuple());
        let at = next.unwrap_or_else(|| scanner.position());
        flush(&mut open, &mut reading.chunks, at, None)
    }
}

/// Whether a row of `active`'s block may be streamed — counted, once a
/// whole chunk passes inside it, without its bytes being held: nothing the
/// plan asks of it reads a field — not its batch, its filter or its block's
/// sorted `stop`. **A dynamic filter is not asked**: its state arrives after
/// the line charge was carved (`docs/design/decisions.md`, "D160"), so a row
/// it would read a field of is streamed and kept unread and unstopped, which
/// its contract allows, a row it keeps never being wrong
/// (`docs/design/decisions.md`, "D138").
fn reads_no_field(active: &Active, stop: Option<&SortedStop>) -> bool {
    !active.batcher.decodes_fields() && !active.filter.reads_fields() && stop.is_none()
}

/// Add `unread` to the entry of `early_stops` for `block`, adding the entry
/// in file order where there is none: a dynamic filter's stop is found as the
/// replay runs, not planned.
fn record_unread(early_stops: &mut Vec<EarlyStop>, block: BlockId, unread: u64) {
    match early_stops.iter().position(|e| e.block >= block) {
        Some(at) if early_stops[at].block == block => {
            *early_stops[at].unread_bytes.get_or_insert(0) += unread;
        }
        at => early_stops.insert(
            at.unwrap_or(early_stops.len()),
            EarlyStop { block, unread_bytes: Some(unread) },
        ),
    }
}

/// **The run a token paused in, or a map no longer describing the file**:
/// what a replay raises where an `INSERT` run reads otherwise than its
/// record says — its first statement elsewhere, its columns other than its
/// block lists, or a tuple with no row in a run whose record holds none.
fn moved(header_offset: Position) -> Error {
    Error::CachedBlockChanged { path: None, header_offset }
}

/// **The first field of `row` PostgreSQL refuses to assign that the query
/// reads** — decodes, filters on, or might under its dynamic filter — of
/// `tuple`, written as `row` in `active`'s run, `split` its boundaries: what
/// fails the read as its statement closes, as a restore under
/// `ON_ERROR_STOP` fails it (`docs/design/decisions.md`, "D183"). A field
/// nothing reads fails nothing, as a `COPY` field no query decodes does not,
/// and nor does one a query in the strings schema mode reads verbatim
/// ("D185").
fn refused_read(
    active: &Active,
    row: &RunRow<'_>,
    tuple: &RunTuple,
    split: &mut RowSplit,
    dynamic: Option<&DynamicRead>,
) -> Option<RefusedField> {
    let dynamic = dynamic.is_some_and(DynamicRead::reads_fields);
    let column = row.refused.iter().copied().find(|&index| {
        dynamic || active.batcher.decodes_field(index) || active.filter.reads_field(index)
    })?;
    let ends = split.complete(row.raw);
    let start = column.checked_sub(1).map_or(0, |before| ends[before] + 1);
    let value = row.raw.get(start..ends[column]).map(String::from_utf8_lossy);
    Some(RefusedField {
        column,
        value: value.map(|value| value.into_owned().into_boxed_str()),
        tuple: tuple.place + 1,
        field_offset: row.fields[column],
    })
}

/// **A field of an `INSERT` run's statement PostgreSQL refuses to assign**,
/// which the read raises once the statement closes, numbered by its `;`
/// line ([`refused_read`]).
struct RefusedField {
    /// Its index in the block's own columns.
    column: usize,
    value: Option<Box<str>>,
    /// Its tuple's place in its statement, from one.
    tuple: u64,
    field_offset: u64,
}

impl RefusedField {
    /// The error a read of `active`'s run fails with, its statement's `;`
    /// on `line`, its column's declared type the DDL's in `plan`.
    fn into_error(self, active: &Active, line: FileLine, plan: &ReplayPlan) -> Error {
        let column = active.header.columns.get(self.column).cloned().unwrap_or_default();
        let qualified = active.header.qualified_name();
        let ddl = plan.metadata.as_deref().and_then(|m| m.database(active.database.as_deref()));
        let declared = ddl.and_then(|ddl| {
            let columns = ddl.declared_columns(&qualified);
            columns.into_iter().find(|c| c.name == column).map(|c| c.declared_type.clone())
        });
        Error::InsertFieldRefused {
            table: qualified,
            column,
            declared_type: declared.unwrap_or_default().into_boxed_str(),
            line: line.get(),
            tuple: self.tuple,
            field_offset: active.header_offset.at(self.field_offset),
            value: self.value,
        }
    }
}

/// **Where a replay stands in the `INSERT` run its block is**: the run's
/// tuples read — from its first, or the checkpoint it was entered at —
/// whether its columns were checked against its block's, and the refused
/// field its statement in flight fails on.
#[derive(Default)]
struct RunRead {
    tuples: u64,
    founded: bool,
    refused: Option<RefusedField>,
}

/// Whether `active` is an `INSERT` run whose statement in flight holds a
/// refused field the read fails on as the statement closes
/// (`docs/design/decisions.md`, "D183"): read on to that close past any
/// limit, stop or skip, so a segment ending inside the statement still
/// fails the read.
fn draining(active: Option<&Active>) -> bool {
    active.and_then(|open| open.run.as_ref()).is_some_and(|run| run.refused.is_some())
}

/// **Draw `charge` for the line at `start` again**, its batch having been
/// emitted while its reader still holds what the draw was for — the line
/// whose row the batch held (`docs/design/decisions.md`, "D159"), or a run's
/// rows ("D191") — waiting where an earlier line holds the room, and refused
/// past the ledger's floor.
async fn hold_again(holder: &mut Holder, (start, charge): (Position, NonZeroU64)) -> Result<()> {
    loop {
        match holder.draw(start.clone(), charge).await {
            Admission::Held => return Ok(()),
            Admission::GiveUp => {}
            // A charge it held already, which its floor admitted.
            Admission::Refused(floor) => {
                return Err(holder.refusal(floor, start, charge.get(), Holding::Line));
            }
        }
    }
}

/// `len` bytes of `source` from `from`, read whole: a run's checkpoint's
/// statement head, which the map recorded, so a source short of it no
/// longer holds the run it mapped.
async fn read_exactly(source: &dyn ByteRangeSource, from: Position, len: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    while (bytes.len() as u64) < len {
        let at = from.offset() + bytes.len() as u64;
        let want = usize::try_from(len - bytes.len() as u64).unwrap_or(usize::MAX);
        let read = source.read_range(at, want).await?;
        if read.is_empty() {
            return Err(moved(from));
        }
        bytes.extend_from_slice(&read);
    }
    Ok(bytes)
}

/// State for a block whose table matches the query — a `COPY` block's, or
/// an `INSERT` run's, read as one: the batcher
/// accumulating its rows, `QueryOptions::filter` resolved against this
/// block's own schema (a table's blocks can order its columns differently),
/// and the database this block is attributed to.
struct Active {
    block: BlockId,
    /// Where the block's `COPY` header starts: its address, which a refusal
    /// of one of its rows names.
    header_offset: Position,
    header: BlockHeader,
    batcher: RowBatcher,
    /// Each [`ResolvedExpr`] leaf carries the field index it reads — into
    /// the block's **unprojected** column list — plus the typed comparison
    /// it makes. Shared with the block's
    /// [`PlannedBlock`](self::plan::PlannedBlock) where the plan's entry holds
    /// the block's header and database, so every piece of such a block
    /// evaluates one tree; resolved here where it does not.
    filter: Arc<ResolvedExpr>,
    database: Option<String>,
    /// Where the replay stands in it, where it is an `INSERT` run.
    run: Option<RunRead>,
}

impl Active {
    /// Where a token pausing inside this block stands, `rows_in_block` of
    /// its rows read.
    fn in_copy(&self, rows_in_block: u64) -> InCopyResume {
        InCopyResume {
            header: self.header.clone(),
            block: self.block.clone(),
            header_offset: self.header_offset.clone(),
            rows_in_block,
            database: self.database.clone(),
            in_run: self.run.is_some(),
        }
    }

    /// The rows of this block read so far, `scanner` reading it: a run's
    /// tuples, or a `COPY` block's lines.
    fn rows_read(&self, scanner: &Scanner) -> u64 {
        match &self.run {
            Some(run) => run.tuples,
            None => scanner.in_copy_rows().unwrap_or(0),
        }
    }
}

/// Take one block's resolution from `plan` — resolving it here where the
/// plan holds none (`plan_blocks`) — and build the [`RowBatcher`] that will
/// hold its rows.
///
/// The five places a block becomes active — a `COPY` header the scanner
/// read, a run's first statement, a piece entered inside a block's data, a
/// run's checkpoint, and a resumed token — differ only in where the block's identity, header,
/// address, row syntax and database come from.
/// None publishes a schema: a
/// stream holds its plan's from before its first poll
/// ([`TableStream::resolved_schema`](crate::stream::TableStream::resolved_schema)).
fn activate(
    id: BlockId,
    (header, header_offset, syntax): (BlockHeader, Position, RowSyntax),
    database: Option<String>,
    plan: &ReplayPlan,
    max_rows: usize,
) -> Result<Active> {
    let resolved_here;
    let block = match plan
        .blocks
        .get(&id)
        .filter(|planned| planned.database == database && planned.header == header)
    {
        Some(planned) => planned,
        None => {
            resolved_here = resolve_for_query(
                &header,
                &header_offset,
                database.as_deref(),
                &plan.query_options,
                plan.metadata.as_deref(),
                &plan.table,
                None,
            )?;
            &resolved_here
        }
    };
    let batcher = RowBatcher::new(
        &block.resolved,
        RowsOf { table: header.qualified_name(), header: header_offset.clone() },
        plan.query_options.clone(),
        max_rows,
        plan.read.chunk(),
        block.field_targets.clone(),
        block.unrepresentable.clone(),
    );
    let (batcher, run) = match syntax {
        RowSyntax::Insert { .. } => (batcher.rows_written(), Some(RunRead::default())),
        RowSyntax::Copy => (batcher, None),
    };
    Ok(Active {
        block: id,
        header_offset,
        header,
        batcher,
        filter: Arc::clone(&block.filter),
        database,
        run,
    })
}

/// Reconstruct the in-progress block state a [`ResumeToken`] captured, if any:
/// the scanner's row counter (so a later `CopyEnd` reports the block's true
/// total) and a fresh [`RowBatcher`](crate::batch::RowBatcher) on the original block's schema.
fn resume_state(
    token: &ResumeToken,
    plan: &ReplayPlan,
    max_rows: usize,
) -> Result<(Scanner, Option<Active>)> {
    let scanner = Scanner::resume(
        token.offset.clone(),
        token.in_copy.as_ref().map(|ic| (ic.header_offset.offset(), ic.rows_in_block)),
        COPY_ONLY,
        UNNUMBERED,
    );
    let active = token
        .in_copy
        .as_ref()
        .map(|ic| {
            activate(
                ic.block.clone(),
                (ic.header.clone(), ic.header_offset.clone(), RowSyntax::Copy),
                ic.database.clone(),
                plan,
                max_rows,
            )
        })
        .transpose()?;
    Ok((scanner, active))
}

/// What a replay tells its owner as each batch goes: how many rows its
/// stream has emitted, where the batch begins and the token resuming past
/// it ([`TableStream::batch_position`](crate::stream::TableStream::batch_position),
/// [`TableStream::resume_token`](crate::stream::TableStream::resume_token)).
struct Emits {
    batch_position: Arc<Mutex<Position>>,
    position: Arc<Mutex<ResumeToken>>,
    rows_emitted: u64,
    fingerprint: u64,
}

impl Emits {
    fn new(shared: &StreamShared, rows_emitted: u64, fingerprint: u64) -> Self {
        Self {
            batch_position: Arc::clone(&shared.batch_position),
            position: Arc::clone(&shared.position),
            rows_emitted,
            fingerprint,
        }
    }

    /// **The one step every batch is emitted by**, past its flush on the
    /// thread its rows were scanned on ([`flush`]): the line `holder` drew
    /// returned, the batch published, and the reader stood aside, so a
    /// caller holding the stream back at the yield stalls no line
    /// (`docs/design/decisions.md`, "D159", "D163").
    fn publish(&mut self, flushed: Flushed, holder: &mut Holder) -> RecordBatch {
        let Flushed { batch, begins_at, offset, in_copy } = flushed;
        holder.release();
        self.rows_emitted += batch.num_rows() as u64;
        *self.batch_position.lock().unwrap() = begins_at;
        *self.position.lock().unwrap() = ResumeToken {
            offset,
            rows_emitted: self.rows_emitted,
            query_fingerprint: self.fingerprint,
            generation: 0,
            in_copy,
        };
        holder.stand_aside();
        batch
    }
}

/// **A batch flushed where its rows were scanned**, for its replay to emit
/// ([`Emits::publish`]): where it begins, and where the next row starts and
/// the block a token resumes inside, `None` where the batch ends at its
/// block's `\.`, at its segment's limit, or where a sorted stop or a
/// dynamic filter's skip ends it.
struct Flushed {
    batch: RecordBatch,
    begins_at: Position,
    offset: Position,
    in_copy: Option<InCopyResume>,
}

/// **Flush `open`'s batch**, the block indices `chunks` cached for its
/// builders cleared, `offset` where the next row starts. A batch holding no
/// row — a `max_rows` or `max_bytes` of 0 — begins at `offset`.
fn flush(
    open: &mut Active,
    chunks: &mut RetainedChunks,
    offset: u64,
    in_copy: Option<InCopyResume>,
) -> Result<Box<Flushed>> {
    let begins_at = open.header_offset.at(open.batcher.batch_start().unwrap_or(offset));
    let offset = open.header_offset.at(offset);
    let batch = open.batcher.flush()?;
    chunks.invalidate_block_cache();
    Ok(Box::new(Flushed { batch, begins_at, offset, in_copy }))
}

/// Where `row` sits inside `prefix`, the UTF-8-validated leading part of the
/// span it was scanned out of — `None` when the row runs past it, which is
/// every row of a span whose validation failed, an empty one at its start
/// aside, and none of one whose validation held. `str::get` rather than an index, so a mis-derived offset
/// costs the row its fast path instead of panicking.
fn row_text<'a>(prefix: &'a str, span_base: u64, row: &Row<'_>) -> Option<&'a str> {
    let start = usize::try_from(row.offset.checked_sub(span_base)?).ok()?;
    prefix.get(start..start.checked_add(row.raw.len())?)
}

#[cfg(test)]
mod tests;
