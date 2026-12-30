//! A map extended from its frontier (`docs/design/decisions.md`, "D48"):
//! each `COPY` block closed, its open region offered to the interior split,
//! each `INSERT` run offered whole at its start (D199), and the cache saved
//! when a save has earned its cost.

use std::sync::Arc;

use bytes::Bytes;
use pgdt_core::{BlockHeader, Error, Position, Result};
use pgdt_dump::attach_text;
use pgdt_dump::dump_metadata_from_spans;
use pgdt_dump::internal::derived_diagnostics;
use pgdt_dump::internal::{Builder, Invocations};
use pgdt_dump::internal::{Drawing, FieldFold, ReadsChunks, announce_read_loop, finish_block};
use pgdt_dump::{ChunkedScanner, CopyEnd, CopyStart, Event, RunStart, Scanner};
use pgdt_io::internal::{ReaderThread, memory_budget_display};
use pgdt_io::{BlockingRead, Extent, Holder, OwnedSource};
use pgdt_model::internal::Recorder;
use pgdt_model::{
    BlockRecord, DumpIndex, DumpMetadata, FileLine, Span, SpanBody, StandardStrings, timescaledb,
};
use tokio_util::sync::CancellationToken;

use crate::context::PassContext;
use crate::interior::run::{RunRegion, RunScan, scan_run};
use crate::interior::width::{Shape, Width};
use crate::interior::{
    ArrangementReport, Region, RegionOutcome, RegionScan, arrange, report_arrangement, scan_region,
};
use crate::open::{OpenRun, Opener, Pass, open_run, run_group_size, run_observed};

mod save;
#[cfg(test)]
mod tests;

pub(crate) use self::save::SaveThrottle;

/// **Append `built` to the map at its frontier**: `built`, the spans a scan
/// recognized from the frontier on ([`pgdt_dump::internal::Builder`]), join
/// `spans`, the map so far, which then ends at `watermark`, with the trailing
/// [`SpanBody::Unscanned`] span that makes it tile the whole file though the
/// scan stopped early (`docs/design/decisions.md`, "D30") — where the file's
/// end, `end`, is known: a map of a source whose end is not yet read ends at
/// `watermark`. It costs what `built` holds, whatever the map does.
///
/// The seam is closed the way `Builder::push_span` closes every other
/// boundary: **by extending the preceding span to where the next one
/// starts**. That is what keeps interstitial blank lines attributed to the
/// span before them (`docs/design/decisions.md`, "D48") even across a
/// stopping point: a map ending on a block's `end_offset` has that block's
/// span end exactly there, and the blank line that follows belongs to it, not
/// to whatever is recognized next.
pub fn splice(
    spans: &mut Vec<Span>,
    built: impl IntoIterator<Item = Span>,
    watermark: u64,
    end: Option<u64>,
) {
    let seam = mapped(spans).len();
    spans.truncate(seam);
    spans.extend(built);
    match seam.checked_sub(1) {
        Some(last) => spans[last].end = spans.get(seam).map_or(watermark, |next| next.start),
        // Nothing precedes these, so the file's first byte is the floor —
        // otherwise leading blank lines, which open no span, would be left
        // unattributed.
        None => {
            if let Some(first) = spans.first_mut() {
                first.start = 0;
            }
        }
    }
    if let Some(last) = spans.last_mut() {
        last.end = watermark;
    }
    if let Some(end) = end.filter(|&end| watermark < end) {
        spans.push(Span {
            start: watermark,
            end,
            database: None,
            text: None,
            toc: None,
            toc_owned: false,
            body: SpanBody::Unscanned,
        });
    }
}

/// The spans a scan has mapped: `spans` without the [`SpanBody::Unscanned`]
/// tail a partial map ends on ([`splice`]).
fn mapped(spans: &[Span]) -> &[Span] {
    match spans.split_last() {
        Some((tail, mapped)) if matches!(tail.body, SpanBody::Unscanned) => mapped,
        _ => spans,
    }
}

/// The table a query's pass may stop early for, as the query states it: whether
/// a block, in the database its span records, holds rows for it. A test of
/// the caller's, so the pass names no selector of its own.
pub type Target<'a> = &'a (dyn Fn(Option<&str>, &BlockHeader) -> bool + Sync);

/// Whether `index`'s map now answers the query for good, so the mapping scan
/// can stop short of EOF (`docs/design/decisions.md`, "D49"). Two things can
/// make a further block share the queried name, and both are ruled out:
///
/// - **A partition-root marker on a matching block**, a `COPY` block or an
///   `INSERT` run, whose header names the partition's **root**: other blocks carry the same name and are
///   not adjacent to it (I2), so only reaching EOF enumerates them.
/// - **Any `\connect` at all**, the file then being a `pg_dumpall`, a
///   concatenation or a `--create` dump, where a qualified name can be defined
///   again in a later database (I2). A target naming its database does not
///   lift this: two `\connect` segments can name the *same* database.
///
/// What neither catches is a file whose *first* segment has no `\connect` —
/// deficiency `KD6`, detailed at its marker
/// (`pgdt_query::ScanExtent::UntilTargetSettled`).
fn target_settled(index: &DumpIndex, target: Target<'_>) -> bool {
    if index.spans.iter().any(|s| matches!(s.body, SpanBody::Connect { .. })) {
        return false;
    }
    let mut matched = false;
    for (database, block) in index.blocks_with_database() {
        if !target(database, &block.header) {
            continue;
        }
        if block.partition_root.is_some() {
            return false;
        }
        matched = true;
    }
    matched
}

/// How far [`map_forward`] got.
///
/// Two variants, not three: reaching EOF and stopping at a settled target are
/// the same fact to every caller. Interruption is the one outcome a caller
/// must not mistake for either, the map being short of the file through no
/// decision of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapStop {
    /// EOF, or the queried table settled.
    Reached,
    /// The pass's cancellation fired, which is the only thing that answers
    /// this. The index's spans end at the last block or run to have closed, but
    /// one closing at the end of all that is read of a file whose end is not
    /// known, its metadata perhaps restated at a database's first block past it, and
    /// it has been persisted; everything past that is unscanned.
    Interrupted,
}

/// Whether this error is the interrupt arriving by another door.
///
/// A source whose wait is a request rather than a `pread` answers a
/// cancellation by dropping the read in flight, so what a polled check point
/// would have seen as a set flag reaches its caller as a failed read instead
/// (`docs/design/decisions.md`, "D26"). The token is what tells the two
/// apart: a `ScanCancelled` nobody asked for is a source misreporting itself
/// and stays an error.
pub(crate) fn cancelled_read(error: &Error, cancel: &CancellationToken) -> bool {
    matches!(error, Error::ScanCancelled { .. }) && cancel.is_cancelled()
}

/// [`map_forward`]'s answer to its cancellation at a check point of its own:
/// bank `index` as it stands, whatever the scanner's buffer holds, and stop
/// ([`MapStop::Interrupted`]).
async fn interrupted(ctx: &PassContext<'_>, index: &DumpIndex) -> Result<MapStop> {
    ctx.save(index).await?;
    Ok(MapStop::Interrupted)
}

/// Extend `index`'s map forward from its own `scanned_through`, persisting as
/// it goes, until the queried table is settled, EOF is reached, or `ctx`'s
/// token fires. Emits no rows. `target` is the
/// table a query may stop early for once
/// `target_settled` says so; **`None` means "run to EOF"**, what
/// `pgdt_query::ScanExtent::Full` asks for and what [`map_file`](crate::map_file) always wants. Rejected:
/// a `ScanExtent` beside a sentinel table name, which is dead data any later
/// reader has to prove is unused.
///
/// The [`pgdt_dump::internal::Builder`] is seeded with the database in scope at the
/// frontier, which it cannot infer, and [`splice`] appends what it recognized
/// to the map as each block or run closes (`docs/design/decisions.md`, "D48",
/// "D62").
///
/// **Not every completed block is persisted; every exit from the loop but
/// an error is** — see `SaveThrottle`, an interrupt before the first read
/// included; the two that return before the loop, the map unchanged, save
/// nothing. **`index.metadata` is restated at each `\connect`ed
/// database's first `COPY` block or `INSERT` run** — the first after a change of name, a
/// segment naming the database before it restating nothing (`KD133`) — which per I1 is one of the two boundaries
/// [`dump_metadata_from_spans`] may be called at, and the only one this loop
/// stands on.
///
/// **`mapping` says what to record of each block** ([`Pass`]): [`map_file`](crate::map_file)'s
/// records what its request's levels ask, a query's censuses every block and
/// gathers nothing. A block gathering statistics is observed row by row on
/// this loop, or piece by piece where the leader takes it, every observer
/// charging the account [`Pass::Parse`] carries.
///
/// **Each reader draws what its carry holds past its chunk from `ctx`'s
/// ledger**, the run's (`docs/design/decisions.md`, "D157"): this loop's own,
/// which returns its draw before the leader hands a region or an `INSERT`
/// run to workers that read past it, and each worker's (`scan_region`,
/// `scan_run`).
///
/// **This loop reads and scans each chunk on a thread it keeps**
/// (`docs/design/decisions.md`, "D281"): the scan up to the next event it
/// awaits one job, and the next chunk's read, measure and draw the same job
/// where its events ran out, scanned on there where the draw waits on
/// nothing (`Serial::scan_on`); a draw that waits, a block's offer to the
/// interior and its save awaited here between jobs, its scan's state carried
/// to the thread and back (`Serial`).
/// The pieces of a run the leader reads alone are jobs on it too.
pub async fn map_forward(
    ctx: &PassContext<'_>,
    index: &mut DumpIndex,
    target: Option<Target<'_>>,
    mapping: Pass<'_>,
) -> Result<MapStop> {
    forward(ctx, index, target, mapping, Opener::maps(mapping)).await
}

/// [`map_forward`], each block opened by `opener`.
pub(crate) async fn forward(
    ctx: &PassContext<'_>,
    index: &mut DumpIndex,
    target: Option<Target<'_>>,
    mapping: Pass<'_>,
    opener: Opener,
) -> Result<MapStop> {
    let (source, options, extent) = (ctx.source(), ctx.read.options, ctx.read.extent);
    let parallelism = ctx.read.run.parallelism();
    // An archive's map lists every block, its end known or not ("D315").
    if index.is_whole(extent.exact()) {
        return Ok(MapStop::Reached);
    }
    if target.is_some_and(|target| target_settled(index, target)) {
        return Ok(MapStop::Reached);
    }
    // **A file holding a dump that names no database beside another is
    // refused before a block past it is mapped** (`docs/design/decisions.md`,
    // "D328"): the map so far, then each span as the builder recognizes it.
    let mut invocations = Invocations::over(mapped(&index.spans))?;

    // The two checks above are "nothing to do" and earn no line
    // (`docs/manual/dump-inspection.md`, "`parse`: reading the dump"). Past
    // here a real scan runs, at whatever arrangement `--jobs` and the stated
    // budget resolved to (`docs/design/decisions.md`, "D64").
    tracing::info!(
        bytes = %extent,
        resumed_from = index.scanned_through,
        chunk_size = options.chunk(),
        jobs = parallelism.jobs(),
        memory_bytes = %memory_budget_display(parallelism),
        "scan started",
    );

    let start = index.scanned_through;
    // The map tiles `[0, start)`, so its last span ends exactly at the
    // frontier and its `database` is the one in scope there. With no span the
    // file opens here — on a block, past blank lines at most, or a prepass
    // skipped for a first preamble already known — and I1 puts it inside the
    // first database the metadata captured.
    let last = mapped(&index.spans).last();
    debug_assert!(last.is_none_or(|last| last.end == start), "the map ends at its frontier");
    let database = last.and_then(|s| s.database.clone()).or_else(|| {
        index.metadata.as_ref().and_then(|m| m.databases.first()).and_then(|db| db.name.clone())
    });

    // The database at whose first block or run the metadata in hand was computed
    // — the outer `None` meaning "no metadata at all", the inner one a
    // database with no `\connect` to name it. `dump_metadata_from_spans`
    // finalizes the *last* database it walks, so the last entry is it.
    let mut metadata_covers: Option<Option<String>> =
        index.metadata.as_ref().and_then(|m| m.databases.last()).map(|db| db.name.clone());

    // **This loop grants no wait** (`docs/design/decisions.md`, "D5"):
    // [`scan_region`] and [`scan_run`] grant it around a region's or a run's
    // workers and restore this policy on the way out.
    let _registered = announce_read_loop(source, options, &ctx.read.run);
    // Lexing under the setting the map recorded at its frontier (D176), and
    // numbering lines from its line there (D180).
    let resumed =
        Scanner::resume(Position::in_file(start), None, index.standard_strings, index.line);
    let mut serial = Box::new(Serial {
        chunked: ChunkedScanner::to_source_end(resumed, extent, options),
        builder: Builder::with_database(database),
        open: None,
        run: None,
        metadata: index.metadata.clone(),
        opener,
        // One reader, so never waiting on a line of its own.
        holder: ctx.read.ledger.holder(),
    });
    // This loop's thread, asked for its source's read as it starts.
    let thread = ReaderThread::new(source, "the serial loop's reader");
    // Where the file ends, wherever the source has said so: one whose end is
    // not known yet is asked again after each chunk, a read being where it
    // can meet the end — so a map saved after it carries the tail the saved
    // extent states.
    let mut file_end = extent.exact();
    let mut throttle = SaveThrottle::new();
    // Whether the open block — a `COPY` block or an `INSERT` run — is one
    // `target_settled` would count: see `Stop::Closed`'s arm, the
    // `CopyStart` arm's closed region and the `RunStart` arm's closed run,
    // its readers.
    let mut open_block_targets = false;
    // Whether `scan arrangement` has been said for this scan — see
    // [`report_arrangement`], its only reader and writer.
    let mut arrangement_reported = false;
    // A close at the last chunk's end, where the file may end too: owed what
    // `close_block` does once the next read shows that it does not.
    let mut held: Option<(Option<Target<'_>>, Frontier)> = None;
    // Told to the source's owner while this loop itself scans the rows of a
    // block or run the pass gathers or checks, and dropped as it closes.
    let mut scanning = None;

    'chunks: loop {
        // Once per chunk, the close of a block carrying the other check
        // (`docs/design/decisions.md`, "D63").
        // `index`'s spans end at the last block or run to have closed, but one
        // held until a read says whether the file ends there, whatever the
        // buffer holds, so the save needs no snapshot logic of
        // its own. Not at the file's end, where a leader's block or run
        // closed there leaves this loop: nothing is left to stop but the
        // end-of-file path, which keeps that block.
        if ctx.cancel().is_cancelled() && !serial.chunked.at_end() {
            return interrupted(ctx, index).await;
        }
        // The read, held to the bound and measured for the draw on the
        // thread, then drawn for here. Either failing as a cancelled read is
        // the check point above, reached through the read rather than through
        // the token ([`cancelled_read`]): the same chunk and the same
        // watermark, so this banks what that would have banked.
        let (read, mut bytes, absorbing) =
            match ChunkedScanner::read_on(serial, &thread, true).await {
                Ok(read) => read,
                Err(e) if cancelled_read(&e, ctx.cancel()) => {
                    return interrupted(ctx, index).await;
                }
                Err(e) => return Err(e),
            };
        serial = read;
        let Serial { chunked, holder, .. } = &mut *serial;
        let drawing = Drawing::held(holder).parking();
        let absorbing = absorbing.expect("a read loop drawing measures its draw");
        match chunked.draw_on(drawing, &thread, &mut bytes, absorbing).await {
            Ok(()) => {}
            Err(e) if cancelled_read(&e, ctx.cancel()) => return interrupted(ctx, index).await,
            Err(e) => return Err(e),
        }
        if file_end.is_none() {
            file_end = source.extent().await?.exact();
        }
        // The file goes on past the close held, or ended there, its spans then
        // the end-of-file path's to take.
        if let Some((settles, closed)) = held.take()
            && !bytes.is_empty()
        {
            let watermark = closed.0;
            let (builder, throttle) = (&mut serial.builder, &mut throttle);
            match close_block(ctx, index, builder, throttle, file_end, settles, closed).await? {
                BlockClose::Continue => {}
                BlockClose::Settled => {
                    scan_complete(ctx.read.width, watermark, false);
                    return Ok(MapStop::Reached);
                }
                BlockClose::Interrupted => return Ok(MapStop::Interrupted),
            }
        }

        let mut fed = Some(bytes);
        loop {
            let bytes = fed.take();
            // Where the file's end is known, nothing between two chunks
            // awaits but a draw: the job runs on across each boundary whose
            // draw waits on nothing (`docs/design/decisions.md`, "D281").
            let (runs_on, cancel) = (file_end.is_some(), ctx.cancel().clone());
            let (scanned, stop) = thread
                .run_reading(move |next| {
                    let stop = serial.scan_on(bytes, next, runs_on, &cancel);
                    (serial, stop)
                })
                .await?;
            serial = scanned;
            match stop? {
                Stop::Out => break,
                Stop::CopyStart(start) => {
                    // The current database's first `COPY` block is the
                    // recurring one of the two boundaries
                    // `dump_metadata_from_spans` may be called at (I1), and
                    // the builder, opening the block, has closed every span
                    // before it.
                    let builder = &mut serial.builder;
                    // Read off the header, for the offer below.
                    let header_offset = start.header_offset;
                    let data_offset = start.data_offset;
                    let line = start.line;
                    let header = start.header.clone();
                    builder.on_copy_start(*start);
                    invocations.observe_all(builder.spans())?;
                    invocations.opens_data(header_offset)?;
                    let db = builder.database().map(str::to_owned);
                    // Whether this block can be the one that settles
                    // `target` — the close's reason to walk the map for
                    // it. **The target's own test alone**, a superset of
                    // `target_settled`'s, whose partition-root and
                    // `\connect` vetoes need the map.
                    open_block_targets =
                        target.is_some_and(|target| target(db.as_deref(), &header));
                    restate_metadata(index, &mut metadata_covers, builder);
                    serial.metadata = index.metadata.clone();
                    // After the restatement, so the count and the
                    // observer resolve the block against its database's
                    // DDL — the first segment of its name's (`KD133`).
                    let at = (Position::in_file(data_offset), line);
                    let metadata = index.metadata.as_deref();
                    let opened = serial.opener.open(&header, at, metadata, db.as_deref());
                    serial.chunked.events().stream_rows(opened.streams);
                    let (header, recorder) = serial.open.insert((header, opened.recorder));
                    scanning = recorder.observes().then(|| source.holdings().scanning());
                    // **The offer, and this loop is the leader making it**
                    // ([`scan_region`]): everything from
                    // `data_offset` until `\.` is line-structured rows, so
                    // the region may be handed to workers that never parse
                    // structure. It answers the block's totals as the
                    // serial scanner would have, or declines — and a
                    // block it closes holds the statistics its pieces
                    // observed, as a declined one does the rows this loop
                    // hands on.
                    let outcome = match opened.offers_interior {
                        false => RegionOutcome {
                            scan: RegionScan::Declined,
                            report: ArrangementReport::default(),
                        },
                        true => {
                            // The line this loop drew for lies before the
                            // block and is scanned: kept while it waits on
                            // the region, it is the earliest, which no
                            // worker's draw could pass.
                            serial.holder.release();
                            let region = Region {
                                table: &header.qualified_name(),
                                header: Position::in_file(header_offset),
                                data_offset,
                                end: None,
                                recorder,
                                scanning: scanning.as_ref(),
                            };
                            // A block ending in the chunk in hand is this
                            // loop's to read on; otherwise the chunk goes, a
                            // view of a parcel no reader's charge bills.
                            let chunked = &mut serial.chunked;
                            let keeps = || {
                                let ends = chunked.block_ends_in_hand(data_offset);
                                if !ends {
                                    chunked.let_go();
                                }
                                ends
                            };
                            scan_region(&ctx.read, region, keeps).await?
                        }
                    };
                    report_arrangement(&mut arrangement_reported, outcome.report);
                    match outcome.scan {
                        RegionScan::Closed { end, lines } => {
                            // The serial scanner stands at the block's
                            // `data_offset`, and no row sets the strings.
                            let scanner = serial.chunked.scanner();
                            let strings = scanner.standard_strings();
                            let line = scanner.line().after(lines);
                            // The workers recorded the rows into the
                            // block's recorder, which this loop handed
                            // none.
                            let watermark = close_open(&mut serial.builder, &mut serial.open, end)?;
                            drop(scanning.take());
                            let settles = target.filter(|_| open_block_targets);
                            open_block_targets = false;
                            let closed = (watermark, strings, line);
                            if may_end_at(source, &mut file_end, watermark).await? {
                                held = Some((settles, closed));
                                serial.chunked.skip_to(watermark, line);
                                continue 'chunks;
                            }
                            match close_block(
                                ctx,
                                index,
                                &mut serial.builder,
                                &mut throttle,
                                file_end,
                                settles,
                                closed,
                            )
                            .await?
                            {
                                // **The leader took a region, so the serial
                                // scanner is put back down past it**,
                                // `watermark` being a line start past every
                                // byte the carry held: the chunk in hand is
                                // bytes the workers already read.
                                BlockClose::Continue => {
                                    serial.chunked.skip_to(watermark, line);
                                    // What this loop told its source still
                                    // stands: `scan_region` restores
                                    // `WaitPolicy::NeverWait` on its way out,
                                    // registers the same run, and never
                                    // touches the read size.
                                    continue 'chunks;
                                }
                                BlockClose::Settled => {
                                    // A query stopping at its own target,
                                    // not at EOF.
                                    scan_complete(ctx.read.width, watermark, false);
                                    return Ok(MapStop::Reached);
                                }
                                BlockClose::Interrupted => return Ok(MapStop::Interrupted),
                            }
                        }
                        // Nothing happened: the serial scanner owns the
                        // region and reads on into it, scanning its rows.
                        RegionScan::Declined => {}
                        // Cancelled before its end was folded, so nothing about
                        // this block is known. `index`'s map ends at the
                        // last block or run to have closed, before it.
                        RegionScan::Cancelled => return interrupted(ctx, index).await,
                    }
                }
                // A run opens as a block does, its database's first restating
                // the metadata (I1), and its reader is told what its table
                // declares, which its columns are founded over, and the size
                // its rows are gathered at, which its checkpoints are placed
                // by (D181).
                Stop::RunStart(start) => {
                    let builder = &mut serial.builder;
                    let table = start.qualified_name();
                    // The target's own test alone, as at `CopyStart`.
                    let header = BlockHeader {
                        schema: start.schema.clone(),
                        table: start.table.clone(),
                        columns: Vec::new(),
                    };
                    open_block_targets =
                        target.is_some_and(|target| target(builder.database(), &header));
                    serial.run = Some(OpenRun::new(&start, &Position::in_file(0)));
                    let opened = (*start).clone();
                    builder.on_run_start(*start);
                    invocations.observe_all(builder.spans())?;
                    invocations.opens_data(opened.offset)?;
                    restate_metadata(index, &mut metadata_covers, builder);
                    serial.metadata = index.metadata.clone();
                    let db = serial.builder.database();
                    let declared = open_run(&table, index.metadata.as_deref(), db);
                    let mut chunk = serial.chunked.events();
                    let group_size = run_group_size(&header, declared.as_deref(), mapping);
                    if let Some(size) = group_size {
                        chunk.gather_run(size);
                    }
                    scanning =
                        run_observed(group_size, mapping).then(|| source.holdings().scanning());
                    chunk.declare_run(declared);
                    // **The offer, as at `CopyStart`**: the run whole, from
                    // its first line, every one but a TimescaleDB catalog
                    // table's, whose rows this pass records (D133, D199),
                    // and a run of no statement, which has nothing to cut:
                    // offered, one its DDL declares nowhere closes as a
                    // block of no columns, not as no block (D174).
                    let entry = chunk.scanner().run_entry().expect("a run's start opens it");
                    if timescaledb::records_rows(&header) || !entry.opens_statement() {
                        continue;
                    }
                    let (arrangement, report) = arrange(&ctx.read, opened.offset).await?;
                    report_arrangement(&mut arrangement_reported, report);
                    let Some(arrangement) = arrangement else { continue };
                    // A run ending in the chunk in hand is this loop's to read
                    // on, as a block is; it is lexed for, so on the thread.
                    let (looked, ends) = thread
                        .run(move || {
                            let ends = serial.chunked.run_ends_in_hand();
                            (serial, ends)
                        })
                        .await?;
                    serial = looked;
                    if ends {
                        continue;
                    }
                    // The line this loop drew for lies before the run, as
                    // before a region, and the chunk in hand is let go.
                    serial.holder.release();
                    serial.chunked.let_go();
                    let db = serial.builder.database().map(str::to_owned);
                    let opening = serial.opener.within(index.metadata.clone(), db);
                    let run = serial.run.take().expect("a run opened above");
                    let (scanning, thread) = (scanning.take(), &thread);
                    let (start, end) = (&opened, None);
                    let region = RunRegion { start, end, entry, run, opening, thread, scanning };
                    let (end, record) = match scan_run(&ctx.read, &arrangement, region).await? {
                        RunScan::Closed(end, record) => (end, record),
                        // `index`'s map ends at the last block or run to
                        // have closed, before this one.
                        RunScan::Cancelled => return interrupted(ctx, index).await,
                    };
                    // Closed as a run the serial scanner reads is closed,
                    // the serial scanner then put back down past it.
                    let settles = target.filter(|_| open_block_targets);
                    open_block_targets = false;
                    let (end_offset, line) = (end.end_offset, end.end_line);
                    serial.builder.on_run_end(*end, *record);
                    let strings = serial.chunked.scanner().standard_strings();
                    let closed = (end_offset, strings, line);
                    if may_end_at(source, &mut file_end, end_offset).await? {
                        held = Some((settles, closed));
                        serial.chunked.skip_to(end_offset, line);
                        continue 'chunks;
                    }
                    match close_block(
                        ctx,
                        index,
                        &mut serial.builder,
                        &mut throttle,
                        file_end,
                        settles,
                        closed,
                    )
                    .await?
                    {
                        BlockClose::Continue => {
                            serial.chunked.skip_to(end_offset, line);
                            continue 'chunks;
                        }
                        BlockClose::Settled => {
                            scan_complete(ctx.read.width, end_offset, false);
                            return Ok(MapStop::Reached);
                        }
                        BlockClose::Interrupted => return Ok(MapStop::Interrupted),
                    }
                }
                // A block or run the serial scanner read closed: the splice,
                // the throttled save and the early-stop check.
                Stop::Closed(watermark, strings, line) => {
                    drop(scanning.take());
                    let settles = target.filter(|_| open_block_targets);
                    open_block_targets = false;
                    // At the end of all that is read of a file whose end is
                    // not known: whether it ends here is the next read's to
                    // say.
                    if file_end.is_none() && serial.chunked.read_pos().offset() == watermark {
                        held = Some((settles, (watermark, strings, line)));
                        continue;
                    }
                    match close_block(
                        ctx,
                        index,
                        &mut serial.builder,
                        &mut throttle,
                        file_end,
                        settles,
                        (watermark, strings, line),
                    )
                    .await?
                    {
                        BlockClose::Continue => {}
                        BlockClose::Settled => {
                            scan_complete(ctx.read.width, watermark, false);
                            return Ok(MapStop::Reached);
                        }
                        BlockClose::Interrupted => return Ok(MapStop::Interrupted),
                    }
                }
            }
        }

        if serial.chunked.at_end() {
            break;
        }
    }

    // Its last draw held through the text and the save.
    let Serial { chunked, mut builder, holder: _holder, .. } = *serial;
    let (roles, tablespaces) = builder.take_cross_refs();
    let size = chunked.end().expect("a scan out of its loop reached the end");
    let closed = mapped(&index.spans).len();
    let tail = builder.finish(size);
    invocations.observe_all(&tail)?;
    splice(&mut index.spans, tail, size, Some(size));
    // **The map reaches the end only with its text attached and the watch
    // finished**, a map that does being complete to every later run: one past
    // `scanned_through` re-reads nothing, so would never attach the text, and
    // would trust bytes that fail their own check ([`SourceWatch::finish`]) —
    // the file's last pallet, which the scan's last read stopped inside, above
    // all. A read failing in either, one dropped ([`cancelled_read`]) among
    // them, puts the map back where the last block or run it holds closed,
    // short of the end always ([`close_block`]). The text the spans kept have
    // by then is attached again by the run that resumes them.
    let ended = match attach_text(source.as_ref(), &mut index.spans).await {
        Ok(()) => ctx.watch.finish(source).await,
        Err(e) => Err(e),
    };
    if let Err(e) = ended {
        index.spans.truncate(closed);
        splice(&mut index.spans, [], index.scanned_through, file_end);
        return match cancelled_read(&e, ctx.cancel()) {
            true => interrupted(ctx, index).await,
            false => Err(e),
        };
    }
    index.roles.extend(roles);
    index.tablespaces.extend(tablespaces);
    index.scanned_through = size;
    index.standard_strings = chunked.scanner().standard_strings();
    index.line = chunked.scanner().line();
    index.diagnostics =
        derived_diagnostics(index, size, source.dump().compression_index().as_ref());
    // A parse has the whole file's finishing still to do and saves again; a
    // query's cold pass ends here.
    match mapping {
        Pass::Parse(_) => ctx.save(index).await?,
        Pass::Query => ctx.finish(index).await?,
    }
    // The true end of the file, as opposed to the early
    // `Ok(MapStop::Reached)`s above: two before the scan, for a map already
    // there or a target it already settles, and those stopping a query at
    // its settled target.
    scan_complete(ctx.read.width, size, true);
    Ok(MapStop::Reached)
}

/// **Whether the file may end at `watermark`, a block or run its leader read
/// closing there**: where its end is not known, asked for once more into
/// `file_end`, and nothing past there has been read of it either, the next read
/// is what says.
async fn may_end_at(
    source: &OwnedSource,
    file_end: &mut Option<u64>,
    watermark: u64,
) -> Result<bool> {
    if file_end.is_some() {
        return Ok(false);
    }
    let extent = source.extent().await?;
    *file_end = extent.exact();
    Ok(matches!(extent, Extent::Open { at_least } if at_least <= watermark))
}

/// **What the serial loop's scan holds**, carried to its thread with each
/// job and back with its answer (`docs/design/decisions.md`, "D281"): its
/// scanner, the map it builds, what records the open block's or run's rows,
/// what opens a run's block at its first tuple, against the metadata last
/// restated, and its draws.
struct Serial {
    chunked: ChunkedScanner,
    builder: Builder,
    /// The open `COPY` block's header and what records its rows, from its
    /// `CopyStart` to its `CopyEnd`.
    open: Option<(BlockHeader, Recorder)>,
    /// What records the open `INSERT` run's rows, from its `RunStart` to its
    /// `RunEnd`, where this loop reads it: one its `RunStart` was not handed
    /// to [`scan_run`].
    run: Option<OpenRun>,
    /// `index.metadata`, as the loop last restated it.
    metadata: Option<Arc<DumpMetadata>>,
    opener: Opener,
    /// This loop's draws, carried with its scan as a replay's are.
    holder: Holder,
}

/// **Where a job scanning the serial loop's chunk stopped**: its events ran
/// out, or it reached one the loop awaits on.
enum Stop {
    /// The chunk's events ran out.
    Out,
    /// A `COPY` block's header, which the loop opens and offers.
    CopyStart(Box<CopyStart>),
    /// An `INSERT` run's start, which the loop opens and offers.
    RunStart(Box<RunStart>),
    /// A block or run the scanner read closed at a watermark, the file
    /// having stated its strings there, on a line: what the loop appends and
    /// may save.
    Closed(u64, StandardStrings, FileLine),
}

impl ReadsChunks for Box<Serial> {
    /// A row the open block streams hands its fields to its recorder.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        let Serial { chunked, open, .. } = &mut **self;
        let fold = open
            .as_mut()
            .map(|(_, recorder)| recorder)
            .filter(|recorder| recorder.folds())
            .map(|recorder| recorder as &mut dyn FieldFold);
        (chunked, fold)
    }
}

impl Serial {
    /// **Scan the chunk in hand on its thread, and on into each next chunk
    /// whose draw waits on nothing**: [`scan`](Self::scan) until its events
    /// run out, then the next chunk read through `read`, its source's read on
    /// this thread, and drawn for here ([`ChunkedScanner::draw_here`]) where
    /// the loop `runs_on` and `cancel` has not fired — one job until an event
    /// the loop awaits on, a draw that would wait, park or give up, or the
    /// end (`docs/design/decisions.md`, "D281"). What a job ending on a read
    /// or a draw leaves, the loop takes up on the runtime.
    fn scan_on(
        self: &mut Box<Self>,
        mut bytes: Option<Bytes>,
        read: Option<&dyn BlockingRead>,
        runs_on: bool,
        cancel: &CancellationToken,
    ) -> Result<Stop> {
        loop {
            let stop = self.scan(bytes.take())?;
            if !matches!(stop, Stop::Out) || self.chunked.at_end() {
                return Ok(stop);
            }
            ChunkedScanner::read_here(self, read, true);
            if !runs_on || cancel.is_cancelled() {
                return Ok(stop);
            }
            let Self { chunked, holder, .. } = &mut **self;
            match chunked.draw_here(Drawing::held(holder).parking()) {
                Some(drawn) => bytes = Some(drawn),
                None => return Ok(stop),
            }
        }
    }

    /// **Scan the chunk in hand on its thread**: `bytes`, read and drawn
    /// for, or what is left of the last where `None`, until its events run
    /// out or one the loop awaits on.
    fn scan(&mut self, bytes: Option<Bytes>) -> Result<Stop> {
        let Self { chunked, builder, open, run, metadata, opener, .. } = self;
        let mut chunk = match bytes {
            // A row the open block streams hands its fields to its recorder.
            Some(bytes) => {
                let fold = open
                    .as_mut()
                    .map(|(_, recorder)| recorder)
                    .filter(|recorder| recorder.folds())
                    .map(|recorder| recorder as &mut dyn FieldFold);
                chunked.feed(bytes, fold)
            }
            None => chunked.events(),
        };
        while let Some(event) = chunk.next_event()? {
            match event {
                Event::CopyStart(start) => return Ok(Stop::CopyStart(start)),
                Event::RunStart(start) => return Ok(Stop::RunStart(start)),
                // This pass needs only the block's extent; row bytes
                // become batches in the replay phase. Rows are read here
                // for a data-level block's census and count
                // (`docs/design/decisions.md`, "D35", "D96"), a
                // gathering block's statistics, a strict parse's checks
                // and TimescaleDB's catalog (D133).
                Event::Row(row) => {
                    if let Some((_, recorder)) = open {
                        recorder.row(row.offset, row.raw);
                    }
                }
                // A row of a block whose rows are not recorded, which the
                // scanner counted and the recorder folded.
                Event::StreamedRow(_) => {
                    debug_assert!(open.as_ref().is_none_or(|(_, r)| !r.holds_rows()));
                }
                Event::CopyEnd(end) => {
                    let watermark = close_open(builder, open, *end)?;
                    let scanner = chunk.scanner();
                    return Ok(Stop::Closed(watermark, scanner.standard_strings(), scanner.line()));
                }
                Event::Line(line) => builder.feed_line(&line),
                Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
                Event::LargeObjectStart(start) => builder.on_large_object_start(start.start_offset),
                Event::LargeObjectEnd(end) => builder.on_large_object_end(end.end_offset),
                // Each tuple's row, written by the scanner (D175), recorded
                // as a block's is — the run opened under this pass's policy
                // at its first, after the restatement, so against its
                // database's DDL (D182) — and a run whose recorder reads no
                // row checked from the next line, none written, a tuple then
                // reaching it only where its check refused it (D193).
                Event::RunTuple(tuple) => {
                    let mut reads = None;
                    if let (Some(run), Some(row)) = (run.as_mut(), chunk.run_row()) {
                        let (metadata, db) = (metadata.as_deref(), builder.database());
                        reads = run.tuple(
                            &tuple,
                            row,
                            || chunk.run_columns(),
                            |header, at| opener.open(header, at, metadata, db),
                        );
                    }
                    if let Some(reads) = reads {
                        chunk.write_run_rows(reads);
                    }
                }
                // A refused field fails the pass as its statement closes, as
                // a restore under `ON_ERROR_STOP` fails it (D183).
                Event::RunStatementEnd(end) => {
                    if let Some(run) = run {
                        run.statement_end(&end)?;
                    }
                }
                // A run closes as a block does, at the line its last
                // statement ends.
                Event::RunEnd(end) => {
                    let record = match run.take() {
                        Some(run) => run.finish(&end, |header, at| {
                            opener.open(header, at, metadata.as_deref(), builder.database())
                        })?,
                        None => BlockRecord::default(),
                    };
                    let (end_offset, line) = (end.end_offset, end.end_line);
                    builder.on_run_end(*end, record);
                    let strings = chunk.scanner().standard_strings();
                    return Ok(Stop::Closed(end_offset, strings, line));
                }
            }
        }
        Ok(Stop::Out)
    }
}

/// **The pass's closing status**: where it stopped, whether that is the
/// file's end, and, where it probes, the width it settled at for each shape
/// whose laps it probed — a `COPY` block's as `copy_width=`, an `INSERT`
/// run's as `insert_width=` (`docs/design/decisions.md`, "D201").
fn scan_complete(width: &Width, bytes: u64, reached_eof: bool) {
    tracing::info!(
        bytes,
        reached_eof,
        copy_width = width.settled(Shape::Rows),
        insert_width = width.settled(Shape::Run),
        "scan complete",
    );
}

/// **Restate `index.metadata` at the first block or run of its database**
/// (I1), which `builder` has just opened, where `covers` — the database the
/// metadata in hand was stated for, `None` for none — is another
/// (`docs/design/decisions.md`, "D34"): off the map and the spans `builder`
/// has recognized since it was last appended to, which join it when the block
/// or run closes. Once per database, not once per block, the fold walking the
/// whole map.
fn restate_metadata(index: &mut DumpIndex, covers: &mut Option<Option<String>>, builder: &Builder) {
    let db = builder.database().map(str::to_owned);
    if covers.as_ref() != Some(&db) {
        let spans = mapped(&index.spans).iter().chain(builder.spans());
        index.metadata = Some(Arc::new(dump_metadata_from_spans(spans)));
        *covers = Some(db);
    }
}

/// Where a block or run closed: its watermark, the
/// `standard_conforming_strings` the file had stated there, and the line.
type Frontier = (u64, StandardStrings, FileLine);

/// What closing one `COPY` block or `INSERT` run asks of the loop that
/// closed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockClose {
    /// Nothing: carry on scanning.
    Continue,
    /// The queried table is settled, and the map has been persisted at this
    /// block's watermark.
    Settled,
    /// The pass's cancellation fired, and the map has been persisted at this
    /// block's watermark.
    Interrupted,
}

/// **Close the open block on the [`pgdt_dump::internal::Builder`] at the
/// scanner's `end`**, with its recorder finished into its record
/// ([`finish_block`]) — a default record where no `CopyStart` opened one, a
/// scanner resumed inside a block, whose close the builder ignores — and
/// answer the watermark it closed at. **A refused field fails the pass
/// here**, before the splice and the save: the map stands at the block or
/// run that closed before it. `end_offset` is always a safe, resumable
/// watermark — the scanner is back in its `Outside` state there — and
/// `on_copy_end` leaves the builder `Idle`, where `take_spans` is sound.
fn close_open(
    builder: &mut Builder,
    open: &mut Option<(BlockHeader, Recorder)>,
    end: CopyEnd,
) -> Result<u64> {
    let record = match open.take() {
        Some((header, recorder)) => finish_block(recorder, &header, &end)?,
        None => BlockRecord::default(),
    };
    let watermark = end.end_offset;
    builder.on_copy_end(end, record);
    Ok(watermark)
}

/// Do everything [`map_forward`] owes once a block has closed at
/// `watermark` — a `COPY` block ([`close_open`]) or an `INSERT` run — the
/// file having stated `strings` there, on `line`: the splice, the throttled
/// save, and the early-stop check. **One body, four call sites** — a
/// block or run the serial scanner closed, its `CopyEnd` and `RunEnd`
/// alike, at once or once the next read shows the file to go on past it, a
/// region [`scan_region`] closed and a run `scan_run` closed
/// (`docs/design/decisions.md`, "D52") — and the ordering it holds is
/// splice before the settled test, save before the return. `settles` is the
/// target, where this block's header could be the one that settles it, read
/// at `CopyStart` or `RunStart`, and `None` otherwise.
///
/// **A block or run closing at the file's end is left to the end-of-file
/// path**, whatever is due, settled or asked to stop: a map reaching the end
/// is complete, which only that path makes one, so this one's spans stay the
/// builder's until it takes them.
async fn close_block(
    ctx: &PassContext<'_>,
    index: &mut DumpIndex,
    builder: &mut Builder,
    throttle: &mut SaveThrottle,
    file_end: Option<u64>,
    settles: Option<Target<'_>>,
    (watermark, strings, line): Frontier,
) -> Result<BlockClose> {
    if file_end == Some(watermark) {
        return Ok(BlockClose::Continue);
    }
    // The second of the guard's two check points (`docs/design/decisions.md`,
    // "D63"): the two together bound the response by the shorter of a chunk
    // and a block, or by the leader's pieces out while a region is cut.
    let cancelled = ctx.cancel().is_cancelled();
    let due = throttle.due();
    // **The map is appended to at every close, whatever the throttle says**
    // (`docs/design/decisions.md`, "D62"): what closed since the last joins
    // it, at the cost of that alone, so `index` is current for the settled
    // test below and for an interrupt's save anywhere before the next.
    splice(&mut index.spans, builder.take_spans(), watermark, file_end);
    let (roles, tablespaces) = builder.take_cross_refs();
    index.roles.extend(roles);
    index.tablespaces.extend(tablespaces);
    index.scanned_through = watermark;
    index.standard_strings = strings;
    index.line = line;
    // Only a block `target_settled` counts can turn it from false to true.
    let settled = settles.is_some_and(|target| target_settled(index, target));
    // The save at the *last* watermark before an early stop is what persists
    // the map for the next query, so a settled target and an interrupt save
    // whether or not the throttle would have.
    if settled || cancelled || due {
        throttle.save(ctx, index).await?;
    }
    if settled {
        return Ok(BlockClose::Settled);
    }
    if cancelled {
        return Ok(BlockClose::Interrupted);
    }
    Ok(BlockClose::Continue)
}
