//! The preamble — the region before the first data — answered before a scan
//! runs: the bounded prepass reading it ([`scan_preamble`]), and the
//! metadata it declares from a cache or the file ([`preamble_only`]). The map
//! itself is [`pgdt_model::DumpIndex`].

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::Arc;

use crate::archive;
use crate::cache::{CacheWriter, Held, LoadedCache, Opened, SourceWatch};
use crate::ddl::dump_metadata_from_spans;
use crate::map::{Builder, attach_text, newlines_between, non_seekable_compression_diagnostic};
use crate::scan::{Event, ReadOptions, ScanOptions, scan_in};
use pgdt_core::Result;
use pgdt_io::{ByteRangeSource, Holdings, ReadingRun};
use pgdt_model::{Diagnostic, DumpIndex, DumpMetadata, FileLine, Span, SpanBody, StandardStrings};

/// Scan only far enough to recover the first database's preamble — up to (not
/// including) the first `COPY` block or `INSERT` run, its TOC comment
/// included where one precedes it, or to EOF if none exists. Per I1 nothing
/// `crate::ddl` cares about can follow that point for the database open when
/// it is reached, and no earlier database in a multi-`\connect` dump has a
/// block before it, so this one offset closes out the *first* database's
/// preamble. The
/// bounded prepass is what lets a scan that may stop anywhere still state this
/// metadata (`docs/design/decisions.md`, "D30", "D36").
///
/// Returns what [`Preamble`] holds — or, where its first read meets a
/// `pg_dump` archive, which only one no open reads is, that archive's map,
/// read as an open would have (`crate::archive::met`;
/// `docs/design/decisions.md`, "D303", "D316"). A fetched one is refused.
///
/// **It takes no cancellation**, and a stop inside it would read as the first
/// `COPY` header (`docs/design/decisions.md`, "D26"): a caller that has one
/// hands it to the source first ([`ByteRangeSource::hint_cancellation`]), so
/// a read in flight is dropped and fails the prepass, which banks nothing.
///
/// It reads in `read`'s chunks as one of `run`'s readers, registered with
/// `holdings`, the owner of what the dump's readers hold, its caller holding
/// that run registered where it reads on past the preamble
/// ([`ReadingRun::register`]).
pub async fn scan_preamble(
    source: &dyn ByteRangeSource,
    holdings: &Holdings,
    read: ReadOptions,
    run: &ReadingRun,
) -> Result<Prepass> {
    // A block's start is not fed to the map builder: it would open a `Data`
    // span this scan never closes. The stop retreats to a pending TOC
    // comment's own start rather than guessing the comment's kind, leaving it
    // for the later scan that absorbs it into the `Data` span
    // (`docs/design/decisions.md`, "D31", "D33"). Kept beside the block's
    // start and line, which the stop's is counted back from.
    fn stop_at(
        (spans, stop, _): &mut (Builder, Option<(u64, u64, FileLine)>, bool),
        at: u64,
        line: FileLine,
    ) -> ControlFlow<()> {
        *stop = Some((spans.pending_comment_start().unwrap_or(at), at, line));
        ControlFlow::Break(())
    }
    // The builder, the stop, and whether the file is an archive.
    let found = (Builder::new(), None, false);
    let (scanned, (spans, stop, is_archive)) =
        scan_in(run, source, holdings, read, found, |found, event| match event {
            Event::CopyStart(start) => stop_at(found, start.header_offset, start.line),
            Event::RunStart(start) => stop_at(found, start.offset, start.line),
            Event::Line(line) if line.offset == 0 && archive::opens(line.raw) => {
                found.2 = true;
                ControlFlow::Break(())
            }
            Event::Line(line) => {
                found.0.feed_line(&line);
                ControlFlow::Continue(())
            }
            Event::DollarQuoteEnd(end) => {
                found.0.on_dollar_quote_end(end.offset);
                ControlFlow::Continue(())
            }
            // I1/I12: within one database the first `COPY` header this scan stops
            // for cannot follow a large-object region; a `pg_dumpall` file's
            // earlier database can hold one ahead of it. Fed through, so that
            // region, and a file's with large objects but no `COPY` blocks, still
            // maps as its own `Data` span.
            Event::LargeObjectStart(start) => {
                found.0.on_large_object_start(start.start_offset);
                ControlFlow::Continue(())
            }
            Event::LargeObjectEnd(end) => {
                found.0.on_large_object_end(end.end_offset);
                ControlFlow::Continue(())
            }
            // Never actually reached: `CopyStart` and `RunStart` above always
            // break first. Kept explicit rather than a bare `_` so a new `Event`
            // variant fails to compile here instead of silently falling through.
            Event::Row(_)
            | Event::StreamedRow(_)
            | Event::CopyEnd(_)
            | Event::RunTuple(_)
            | Event::RunStatementEnd(_)
            | Event::RunEnd(_) => ControlFlow::Continue(()),
        })
        .await?;
    if is_archive {
        return Ok(Prepass::Archive(archive::met(source).await?));
    }
    // Where the scan stopped for a block, or the end it reached.
    let (end, line) = match stop {
        // Counted back from the block's line over the comment's bytes, read
        // again (`docs/design/decisions.md`, "D180"); none where no comment
        // is pending.
        Some((end, at, line)) => {
            let chunk = read.chunk();
            (end, line.before(newlines_between(source, end..at, chunk).await?))
        }
        None => {
            let end = scanned.reached.expect("a scan not stopped by its callback reached the end");
            (end, scanned.line)
        }
    };
    let roles = spans.roles().clone();
    let tablespaces = spans.tablespaces().clone();
    let mut spans = spans.finish(end);
    // Blank lines open no span, so the first one recognized may start past
    // a file opening on them; it is floored at byte 0, as
    // `pgdt_mapping`'s `forward::splice` floors a map's first span.
    if let Some(first) = spans.first_mut() {
        first.start = 0;
    }
    let metadata = dump_metadata_from_spans(&spans);
    let standard_strings = scanned.standard_strings;
    Ok(Prepass::Preamble(Preamble {
        metadata,
        spans,
        end,
        standard_strings,
        line,
        roles,
        tablespaces,
    }))
}

/// What [`scan_preamble`] found at the start of the file.
// One value a run, matched at once and never stored.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Prepass {
    /// A plain dump's preamble.
    Preamble(Preamble),
    /// **The whole map of the archive the file holds**, every block listed and
    /// none read, as an open builds it (`docs/design/decisions.md`, "D303",
    /// "D316"): what a pass builds forward from in place of a preamble.
    Archive(DumpIndex),
}

/// What [`scan_preamble`] recovered.
#[derive(Debug)]
pub struct Preamble {
    /// The first database's metadata, and that of each `\connect`ed before it
    /// with no block of its own.
    pub metadata: DumpMetadata,
    /// The spans tiling `[0, end)`: no block among them, the scan stopping
    /// before the first block or run rather than walking into it — though a
    /// large-object region before it, an earlier `pg_dumpall` database's or a
    /// file's with no block, maps as a `Data` span.
    pub spans: Vec<Span>,
    /// Where the preamble ends: a safe watermark for a later scan to continue
    /// from.
    pub end: u64,
    /// The `standard_conforming_strings` the file had stated at `end`, which
    /// that scan lexes under (`docs/design/decisions.md`, "D176").
    pub standard_strings: StandardStrings,
    /// The line `end` stands on, which that scan numbers the lines after it
    /// from (`docs/design/decisions.md`, "D180").
    pub line: FileLine,
    /// The roles and tablespaces the preamble referenced
    /// (`DumpIndex::roles`/`tablespaces`'s own partial-scan caveat applies).
    pub roles: BTreeSet<String>,
    pub tablespaces: BTreeSet<String>,
}

/// Answer from the preamble alone (`docs/design/decisions.md`,
/// "D61", `--preamble-only`): reuse the opened cache's already-known metadata
/// when present, falling back to a fresh [`scan_preamble`] otherwise and
/// persisting the result when the cache is enabled (a no-op when it isn't —
/// see [`CacheWriter::save`]). Bounded to the file's first `COPY` block or
/// `INSERT` run regardless of dump size (I1) — independent of
/// `pgdt_fixtures::build_index`'s full structural scan.
///
/// **It reads the cache `opened` decoded** ([`CacheMode::open`](crate::cache::CacheMode::open)), whose
/// refusals have already been made: an unusable cache reaches it only as one
/// the mode may replace, which it starts cold over.
///
/// A fresh scan's spans are persisted alongside the metadata, with a
/// trailing [`SpanBody::Unscanned`] span covering the rest of the file where
/// its end is known — a genuinely partial scan, unlike `pgdt_fixtures::build_index`, which
/// always reaches EOF (`docs/design/decisions.md`, "D30").
///
/// Also returns whatever the open reported on the loaded index (e.g. a
/// `CacheMtimeChanged` warning): answering with `DumpMetadata` alone rather
/// than a whole `DumpIndex`, its diagnostics have nowhere else to go.
///
/// It reads with `options`, and nothing stops it from outside
/// ([`scan_preamble`]).
pub async fn preamble_only(
    opened: Opened,
    options: &ScanOptions,
) -> Result<(DumpMetadata, Vec<Diagnostic>)> {
    let Opened { source, holdings, watch, cache, contents, writer, .. } = opened;
    watch.require_checkable(source.as_ref())?;
    writer.require()?;
    let held = (cache, contents);
    let read = (source.as_ref(), &holdings);
    let answer = preamble_only_watched(read, options, &writer, held, &watch).await;
    watch.attribute(source.as_ref(), answer).await
}

/// [`preamble_only`] once its watch is open, which then attributes any
/// failure.
async fn preamble_only_watched(
    (source, holdings): (&dyn ByteRangeSource, &Holdings),
    options: &ScanOptions,
    cache: &CacheWriter,
    (held, contents): (Held, Option<LoadedCache>),
    watch: &SourceWatch,
) -> Result<(DumpMetadata, Vec<Diagnostic>)> {
    // An archive's map, whole at its open, is in no cache yet.
    let unsaved = contents.is_some();
    let mut base_index = held.into_map(contents);
    let known = base_index
        .metadata
        .as_ref()
        .and_then(|m| m.databases.first())
        .is_some_and(|db| db.preamble_complete);
    // One run from the scan through the text read back after it.
    let run = ReadingRun::new(options.parallelism);
    let (found, _registered) = match known {
        true => (None, None),
        false => {
            let registered = run.register(holdings, source);
            (Some(scan_preamble(source, holdings, options.read, &run).await?), Some(registered))
        }
    };
    match found {
        Some(Prepass::Preamble(Preamble {
            metadata,
            mut spans,
            end: preamble_end,
            standard_strings,
            line,
            roles,
            tablespaces,
        })) => {
            base_index.metadata = Some(Arc::new(metadata));
            base_index.roles.extend(roles);
            base_index.tablespaces.extend(tablespaces);
            if preamble_end >= base_index.scanned_through {
                base_index.scanned_through = preamble_end;
                base_index.standard_strings = standard_strings;
                base_index.line = line;
            }
            // A map of a source whose end is not known yet ends at its watermark:
            // no span can claim bytes nothing has shown exist.
            let end = source.extent().await?.exact().unwrap_or(preamble_end);
            if preamble_end < end {
                spans.push(Span {
                    start: preamble_end,
                    end,
                    database: None,
                    text: None,
                    toc: None,
                    toc_owned: false,
                    body: SpanBody::Unscanned,
                });
            }
            base_index.spans.extend(spans);
            attach_text(source, &mut base_index.spans).await?;
            // Before the save, which records the preamble as complete, so a later
            // run never re-reads bytes that failed their own check
            // (`crate::cache::SourceWatch::finish`).
            watch.finish(source).await?;
            cache.finish(watch, source, &base_index).await?;
        }
        // The archive the scan met, whole as one an open reads is, and saved
        // as that is.
        Some(Prepass::Archive(index)) => {
            base_index = index;
            cache.finish(watch, source, &base_index).await?;
        }
        None if unsaved => cache.finish(watch, source, &base_index).await?,
        None => {}
    }
    // A preamble-only run over a complete cache saves nothing, so this is
    // where it says the file did not move underneath it
    // (`crate::cache::SourceWatch`).
    watch.check(source).await?;
    // A loaded cache already carries this diagnostic, computed by
    // `cache::store::loaded_from_file` off the persisted index — so this is
    // idempotent rather than gated on `!known`, which would add it twice to
    // a cache that exists but whose preamble was not yet complete.
    if let Some(d) = non_seekable_compression_diagnostic(source.compression_index().as_ref())
        && !base_index.diagnostics.contains(&d)
    {
        base_index.diagnostics.push(d);
    }
    Ok((base_index.metadata.map(Arc::unwrap_or_clone).unwrap_or_default(), base_index.diagnostics))
}
