//! The eager pass `pgdt_mapping::map_file` is held to, behind `mapping`: a
//! whole file mapped serially in one scan ([`build_index`], [`build_map`]),
//! and one block the map holds back-filled outside any pass
//! ([`backfill_block`]). Tests alone call them, so they are no part of the
//! mapping pass's designed surface (`docs/design/decisions.md`, "D106"). The
//! whole-file two stay an independent oracle — serial, no interior, no
//! resume, no saves — sharing with the passes they check the block's open,
//! its recorder and the builder tiling its spans, the mechanism under test
//! (`docs/design/decisions.md`, "D170"); [`backfill_block`] is the
//! back-fill's own per-block step, run under a caller's arrangement with no
//! cache and no watch.

use std::sync::Arc;

use pgdt_core::Result;
use pgdt_dump::internal::{Builder, announce_read_loop, derived_diagnostics, finish_block};
use pgdt_dump::{
    ChunkedScanner, Event, ReadOptions, ScanOptions, Scanner, attach_text, dump_metadata_from_spans,
};
use pgdt_io::{Arrangement, ByteRangeSource};
use pgdt_mapping::internal::{
    OpenBlock, OpenRun, Policy, ReadContext, Width, backfill_one, open, open_run,
};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::{
    Block, BlockRecord, DumpIndex, DumpMetadata, FileLine, PostgresInvalidValues, Span,
    StandardStrings,
};
use tokio_util::sync::CancellationToken;

/// Scan `source` end to end and build its full file map, every block and
/// run censused and counted and none gathering statistics — the eager,
/// serial pass the incremental one (`pgdt_mapping::map_file`) is held to.
/// One pass: [`Builder`] is fed every [`Event`] but a row, a run's tuple and
/// its statement's end, which go to the block's or the run's recorder, and `DumpIndex::metadata`
/// is [`dump_metadata_from_spans`] over the result and [`DumpIndex::blocks`]
/// a filter over it (`docs/design/decisions.md`, "D34"). It reads with
/// `options`, and nothing stops it from outside.
///
/// Counting a block's values resolves its columns' declared types, and a
/// run's columns are founded over its table's, so the pass states each
/// database's DDL at its first `COPY` block or `INSERT` run, as
/// `pgdt_mapping`'s forward pass does (`docs/design/decisions.md`, "D96").
pub async fn build_index(source: &dyn ByteRangeSource, options: &ScanOptions) -> Result<DumpIndex> {
    let (builder, size, standard_strings, line) = eager_pass(source, options).await?;
    let roles = builder.roles().clone();
    let tablespaces = builder.tablespaces().clone();
    let mut spans = builder.finish(size);
    let metadata = Some(Arc::new(dump_metadata_from_spans(&spans)));
    attach_text(source, &mut spans).await?;
    let mut index = DumpIndex {
        spans,
        scanned_through: size,
        standard_strings,
        line,
        metadata,
        roles,
        tablespaces,
        diagnostics: Vec::new(),
    };
    index.diagnostics = derived_diagnostics(&index, size, source.compression_index().as_ref());
    Ok(index)
}

/// Scan `source` end to end and build its full file map as a span list —
/// [`build_index`]'s spans, alone. Always scans to EOF, so
/// [`pgdt_model::SpanBody::Unscanned`] never appears in the result.
pub async fn build_map(source: &dyn ByteRangeSource, options: &ScanOptions) -> Result<Vec<Span>> {
    let (builder, end, ..) = eager_pass(source, options).await?;
    let mut spans = builder.finish(end);
    attach_text(source, &mut spans).await?;
    Ok(spans)
}

/// [`build_index`] and [`build_map`]'s one scan: every event to one builder,
/// each block opened under the eager policy ([`Policy::Eager`]) and each run
/// told what its table declares ([`open_run`]), against the DDL above it,
/// restated once per database, and the end of the file it reached, with the
/// `standard_conforming_strings` the file had stated there and the line it
/// ends on. A read
/// loop of its own rather than [`pgdt_dump::scan`]'s, a run's start being
/// answered on the chunk that handed it out.
async fn eager_pass(
    source: &dyn ByteRangeSource,
    options: &ScanOptions,
) -> Result<(Builder, u64, StandardStrings, FileLine)> {
    let mut builder = Builder::new();
    // The database the metadata in hand was stated for, and that metadata.
    let mut stated: Option<(Option<String>, DumpMetadata)> = None;
    // The open `COPY` block's header and what records its rows.
    let mut opened = None;
    // What records the open `INSERT` run's rows.
    let mut run: Option<OpenRun> = None;
    let extent = source.extent().await?;
    announce_read_loop(source, options.read, options.parallelism);
    let mut chunked = ChunkedScanner::to_source_end(Scanner::new(), extent, options.read);
    loop {
        let mut chunk = chunked.next_chunk(source).await?;
        while let Some(event) = chunk.next_event()? {
            match event {
                Event::CopyStart(start) => {
                    let boundary = builder.pending_comment_start().unwrap_or(start.header_offset);
                    let header = start.header.clone();
                    let at = (start.data_offset, start.line);
                    builder.on_copy_start(*start);
                    let (db, metadata) = state(&mut stated, &builder, boundary);
                    let OpenBlock { recorder, .. } = open(&header, at, metadata, db, Policy::Eager);
                    opened = Some((header, recorder));
                }
                Event::Row(row) => {
                    if let Some((_, recorder)) = &mut opened {
                        recorder.row(row.offset, row.raw);
                    }
                }
                // Nothing here streams a row.
                Event::StreamedRow(_) => unreachable!("an eager pass streams no row"),
                // No block can fail its close: this pass gathers no
                // statistics, so no block meets a refused field.
                Event::CopyEnd(end) => {
                    let record = match opened.take() {
                        Some((header, recorder)) => finish_block(recorder, &header, &end)?,
                        None => BlockRecord::default(),
                    };
                    builder.on_copy_end(*end, record);
                }
                Event::Line(line) => builder.feed_line(&line),
                Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
                Event::LargeObjectStart(start) => builder.on_large_object_start(start.start_offset),
                Event::LargeObjectEnd(end) => builder.on_large_object_end(end.end_offset),
                Event::RunStart(start) => {
                    let boundary = builder.pending_comment_start().unwrap_or(start.offset);
                    let table = start.qualified_name();
                    run = Some(OpenRun::new(&start));
                    builder.on_run_start(*start);
                    let (db, metadata) = state(&mut stated, &builder, boundary);
                    chunk.declare_run(open_run(&table, metadata, db));
                }
                Event::RunTuple(tuple) => {
                    if let (Some(run), Some(row)) = (&mut run, chunk.run_row()) {
                        let (db, metadata) = stated_ddl(&stated, &builder);
                        run.tuple(
                            &tuple,
                            row,
                            || chunk.run_columns(),
                            |header, at| open(header, at, metadata, db, Policy::Eager),
                        );
                    }
                }
                // Nothing here observes a row, so no statement raises.
                Event::RunStatementEnd(end) => {
                    if let Some(run) = &mut run {
                        run.statement_end(&end)?;
                    }
                }
                Event::RunEnd(end) => {
                    let record = match run.take() {
                        Some(run) => run.finish(&end, |header, at| {
                            let (db, metadata) = stated_ddl(&stated, &builder);
                            open(header, at, metadata, db, Policy::Eager)
                        })?,
                        None => BlockRecord::default(),
                    };
                    builder.on_run_end(*end, record);
                }
            }
        }
        if let Some(end) = chunked.end().filter(|_| chunked.at_end()) {
            return Ok((
                builder,
                end,
                chunked.scanner().standard_strings(),
                chunked.scanner().line(),
            ));
        }
    }
}

/// The DDL of the database `builder` has just opened a block or run of at
/// `boundary`, stated once per database, as the forward pass restates it:
/// the database, and its metadata.
fn state<'s>(
    stated: &'s mut Option<(Option<String>, DumpMetadata)>,
    builder: &'s Builder,
    boundary: u64,
) -> (Option<&'s str>, Option<&'s DumpMetadata>) {
    let db = builder.database().map(str::to_owned);
    if stated.as_ref().is_none_or(|(covers, _)| *covers != db) {
        let metadata = dump_metadata_from_spans(&builder.snapshot(boundary));
        *stated = Some((db, metadata));
    }
    (builder.database(), stated.as_ref().map(|(_, metadata)| metadata))
}

/// The DDL [`state`] last stated, and the database `builder` has in scope.
fn stated_ddl<'s>(
    stated: &'s Option<(Option<String>, DumpMetadata)>,
    builder: &'s Builder,
) -> (Option<&'s str>, Option<&'s DumpMetadata>) {
    (builder.database(), stated.as_ref().map(|(_, metadata)| metadata))
}

/// **Back-fill one block the map already holds**, outside any pass: what
/// `pgdt_mapping::map_file`'s back-fill does to every block lacking what its
/// request asks, through the same per-block step
/// ([`backfill_one`]), read with `read` under `arrangement` as a pass's
/// readers read — its parallelism, its ledger and its statistics allowance —
/// and stopped by nothing. Answers whether it read the block, as that step
/// does, a refusal included; it is handed no cache, so persists nothing and
/// names none.
// The parameters it had beside the pass: it opens none, so there is no pass
// context to take.
#[allow(clippy::too_many_arguments)]
pub async fn backfill_block(
    source: &dyn ByteRangeSource,
    read: ReadOptions,
    arrangement: &Arrangement,
    invalid: PostgresInvalidValues,
    request: &StatisticsRequest,
    metadata: Option<&Arc<DumpMetadata>>,
    database: Option<&str>,
    block: &mut Block,
) -> Result<bool> {
    let scan = ScanOptions { read, parallelism: arrangement.parallelism() };
    let extent = source.extent().await?;
    let cancel = CancellationToken::new();
    let ledger = arrangement.ledger();
    let width = Width::of(arrangement);
    let ctx = ReadContext { source, scan, ledger, cancel: &cancel, extent, width: &width };
    let allowance = arrangement.statistics_allowance();
    backfill_one(ctx, allowance, invalid, request, metadata, database, block).await
}
