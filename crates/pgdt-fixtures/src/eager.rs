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

use bytes::Bytes;
use pgdt_core::{BlockHeader, Position, Result};
use pgdt_dump::internal::{
    Builder, FieldFold, ReadsChunks, announce_read_loop, derived_diagnostics, finish_block,
};
use pgdt_dump::{
    ChunkedScanner, Event, ReadOptions, ScanOptions, Scanner, attach_text, dump_metadata_from_spans,
};
use pgdt_io::internal::ReaderThread;
use pgdt_io::{
    Arrangement, ByteRangeSource, CompressedFileSource, LocalFileSource, OwnedSource, ReadingRun,
};
use pgdt_mapping::internal::{
    OpenBlock, OpenRun, Policy, ReadContext, Width, backfill_one, open, open_run,
};
use pgdt_mapping::statistics::StatisticsRequest;
use pgdt_model::internal::Recorder;
use pgdt_model::{
    Block, BlockRecord, DumpIndex, DumpMetadata, FileLine, PostgresInvalidValues, Span,
    StandardStrings,
};
use tokio_util::sync::CancellationToken;

/// **A source an oracle reads apart from the readers of its dump**, paired
/// with an owner of its own, its runs seating none of its pools
/// ([`OwnedSource::unseated`]): what an oracle's reads hold is not what it
/// checks (`docs/design/decisions.md`, "D327").
/// A file in hand is opened again, its reads going through a descriptor of
/// the oracle's.
pub trait Oracle {
    /// It, paired with a fresh owner.
    fn oracle(&self) -> OwnedSource;
}

impl Oracle for LocalFileSource {
    fn oracle(&self) -> OwnedSource {
        let again = LocalFileSource::open(self.path()).expect("a file in hand opens again");
        OwnedSource::unseated(Arc::new(again))
    }
}

impl Oracle for CompressedFileSource {
    fn oracle(&self) -> OwnedSource {
        let again = CompressedFileSource::open(self.path()).expect("a file in hand opens again");
        OwnedSource::unseated(Arc::new(again))
    }
}

impl Oracle for OwnedSource {
    fn oracle(&self) -> OwnedSource {
        OwnedSource::unseated(Arc::clone(self.source()))
    }
}

impl Oracle for Arc<dyn ByteRangeSource> {
    fn oracle(&self) -> OwnedSource {
        OwnedSource::unseated(Arc::clone(self))
    }
}

impl<S: ByteRangeSource + 'static> Oracle for Arc<S> {
    fn oracle(&self) -> OwnedSource {
        OwnedSource::unseated(Arc::clone(self) as _)
    }
}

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
pub async fn build_index(
    source: &(impl Oracle + ?Sized),
    options: &ScanOptions,
) -> Result<DumpIndex> {
    let source = source.oracle();
    let (builder, size, standard_strings, line) = eager_pass(&source, options).await?;
    let roles = builder.roles().clone();
    let tablespaces = builder.tablespaces().clone();
    let mut spans = builder.finish(size);
    let metadata = Some(Arc::new(dump_metadata_from_spans(&spans)));
    attach_text(source.as_ref(), &mut spans).await?;
    let mut index = DumpIndex {
        archive: None,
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
pub async fn build_map(
    source: &(impl Oracle + ?Sized),
    options: &ScanOptions,
) -> Result<Vec<Span>> {
    let source = source.oracle();
    let (builder, end, ..) = eager_pass(&source, options).await?;
    let mut spans = builder.finish(end);
    attach_text(source.as_ref(), &mut spans).await?;
    Ok(spans)
}

/// [`build_index`] and [`build_map`]'s one scan: every event to one builder,
/// each block opened under the eager policy ([`Policy::Eager`]) and each run
/// told what its table declares ([`open_run`]), against the DDL above it,
/// restated once per database, and the end of the file it reached, with the
/// `standard_conforming_strings` the file had stated there and the line it
/// ends on. A read loop of its own rather than [`pgdt_dump::scan`]'s, a
/// run's start being answered on the chunk that handed it out. **Each chunk
/// is read and scanned on the thread the pass keeps**, one job a chunk, its
/// scan reading the next, as every reader's is (`docs/design/decisions.md`,
/// "D281").
async fn eager_pass(
    source: &OwnedSource,
    options: &ScanOptions,
) -> Result<(Builder, u64, StandardStrings, FileLine)> {
    let extent = source.extent().await?;
    let run = ReadingRun::new(options.parallelism);
    let _registered = announce_read_loop(source, options.read, &run);
    let chunked = ChunkedScanner::to_source_end(Scanner::new(), extent, options.read);
    let builder = Builder::new();
    let mut eager = Box::new(Eager { chunked, builder, stated: None, opened: None, run: None });
    let thread = ReaderThread::new(source, "the eager pass's reader");
    loop {
        let (read, bytes, _) = ChunkedScanner::read_on(eager, &thread, false).await?;
        let (scanned, done) = thread
            .run_reading(move |next| {
                let mut read = read;
                let done = read.scan(bytes);
                if done.is_ok() && !read.chunked.at_end() {
                    ChunkedScanner::read_here(&mut read, next, false);
                }
                (read, done)
            })
            .await?;
        eager = scanned;
        done?;
        if let Some(end) = eager.chunked.end().filter(|_| eager.chunked.at_end()) {
            let Eager { chunked, builder, .. } = *eager;
            let scanner = chunked.scanner();
            return Ok((builder, end, scanner.standard_strings(), scanner.line()));
        }
    }
}

/// **What [`eager_pass`] holds**, carried to its thread with each job and
/// back: its scanner, the builder, the DDL last stated and for which
/// database, the open `COPY` block's header and what records its rows, and
/// what records the open `INSERT` run's.
struct Eager {
    chunked: ChunkedScanner,
    builder: Builder,
    stated: Option<(Option<String>, DumpMetadata)>,
    opened: Option<(BlockHeader, Recorder)>,
    run: Option<OpenRun>,
}

impl ReadsChunks for Box<Eager> {
    /// Nothing here streams a row, so nothing folds one.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.chunked, None)
    }
}

impl Eager {
    /// **Scan `bytes` on the pass's thread**, every event to the builder or
    /// the open block's or run's recorder.
    fn scan(&mut self, bytes: Bytes) -> Result<()> {
        let Self { chunked, builder, stated, opened, run } = self;
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event()? {
            match event {
                Event::CopyStart(start) => {
                    let header = start.header.clone();
                    let at = (Position::in_file(start.data_offset), start.line);
                    builder.on_copy_start(*start);
                    let (db, metadata) = state(stated, builder);
                    let OpenBlock { recorder, .. } = open(&header, at, metadata, db, Policy::Eager);
                    *opened = Some((header, recorder));
                }
                Event::Row(row) => {
                    if let Some((_, recorder)) = opened {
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
                    let table = start.qualified_name();
                    *run = Some(OpenRun::new(&start, &Position::in_file(0)));
                    builder.on_run_start(*start);
                    let (db, metadata) = state(stated, builder);
                    chunk.declare_run(open_run(&table, metadata, db));
                }
                Event::RunTuple(tuple) => {
                    if let (Some(run), Some(row)) = (run.as_mut(), chunk.run_row()) {
                        let (db, metadata) = stated_ddl(stated, builder);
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
                    if let Some(run) = run {
                        run.statement_end(&end)?;
                    }
                }
                Event::RunEnd(end) => {
                    let record = match run.take() {
                        Some(run) => run.finish(&end, |header, at| {
                            let (db, metadata) = stated_ddl(stated, builder);
                            open(header, at, metadata, db, Policy::Eager)
                        })?,
                        None => BlockRecord::default(),
                    };
                    builder.on_run_end(*end, record);
                }
            }
        }
        Ok(())
    }
}

/// The DDL of the database `builder` has just opened a block or run of,
/// stated once per database, as the forward pass restates it:
/// the database, and its metadata.
fn state<'s>(
    stated: &'s mut Option<(Option<String>, DumpMetadata)>,
    builder: &'s Builder,
) -> (Option<&'s str>, Option<&'s DumpMetadata>) {
    let db = builder.database().map(str::to_owned);
    if stated.as_ref().is_none_or(|(covers, _)| *covers != db) {
        let metadata = dump_metadata_from_spans(builder.spans());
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
    source: &(impl Oracle + ?Sized),
    read: ReadOptions,
    arrangement: &Arrangement,
    invalid: PostgresInvalidValues,
    request: &StatisticsRequest,
    metadata: Option<&Arc<DumpMetadata>>,
    database: Option<&str>,
    block: &mut Block,
) -> Result<bool> {
    // An owner of its own, as an oracle's: no pool it sizes is what it checks.
    let source = &source.oracle();
    let run = ReadingRun::new(arrangement.parallelism());
    let extent = source.extent().await?;
    let cancel = CancellationToken::new();
    let ledger = arrangement.ledger();
    let width = Width::of(arrangement);
    let ctx = ReadContext {
        source,
        archive: None,
        options: read,
        run,
        ledger,
        cancel: &cancel,
        extent,
        width: &width,
    };
    let allowance = arrangement.statistics_allowance();
    backfill_one(ctx, allowance, invalid, request, metadata, database, block).await
}
