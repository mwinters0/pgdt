//! The full file map: an ordered, tiling set of [`Span`]s covering every byte
//! of a `pg_dump` plain-format file, or of an archive
//! (`docs/design/decisions.md`, "D30", "D303").
//!
//! [`Builder`] classifies DDL statements directly. A TOC comment block is
//! recognized both as a **boundary** — see below — and as an **enrichment
//! layer** read off the same lines: owner, kind label, the `Tablespace:`
//! field, and a per-file TOC-coverage count.
//!
//! ## Span boundaries: TOC-block-anchored, with a statement-grammar fallback
//!
//! A span opens at the `--` of a comment block — a TOC entry's, recognized
//! lexically by a line opening `-- Name: ` or `-- Statistics for Name: ` and
//! holding `; Type: `, running into the statement it heads, a data entry's
//! into its `COPY` block or `INSERT` run, and any other closing as a span of
//! its own unless a block, a run or a large-object region it precedes absorbs
//! it — or, absent one, at the first byte of a recognized statement.
//! It runs greedily to the byte before the next span opens. **A span's `end`
//! is where the next span starts**: pushing a span closes the one before it
//! there, and [`Builder::finish`] closes the last at the scan's end; one
//! [taken](Builder::take_spans) first is closed by the map it joined.
//!
//! The anchor is the TOC block rather than statement completion because
//! [`crate::scan::Scanner`] emits no [`crate::scan::Event::Line`] for a
//! dollar-quoted line — not even the one carrying a `CREATE FUNCTION`'s own
//! terminating `;` — and it filters TOC-shaped lines inside such a body out
//! before any event reaches this module (I3).
//!
//! Three fallbacks complete a statement no TOC header closes, on any input,
//! besides a block, a run, a large-object region or the scan's end opening
//! after it:
//! [`crate::scan::Event::DollarQuoteEnd`], which
//! [`Builder::on_dollar_quote_end`] treats as completing whatever statement
//! is in flight, the scanner's [`Line::ends_statement`] at a statement's
//! terminating `;`, whether or not it is its own TOC entry, and a `--` line
//! outside a quote, a TOC header's among them. The scanner ends its own
//! statement at each of them too, so the next line's answer is the next
//! statement's. The dollar-quoted lines themselves stay unsurfaced either
//! way.
//!
//! **Consequence: no "grouping".** A definition and its ungrouped trailing
//! statement tile as two adjacent spans rather than one, both carrying the
//! same [`Span::toc`]; grouping via the TOC's `Dependencies:` field is
//! unimplemented and unassigned.
//!
//! ## What this module owns
//!
//! Its children hold a comment block read line by line ([`toc`]), what
//! every map is checked for and carries ([`tiling`]), and a byte numbered as
//! psql numbers it ([`line`]); where a statement ends is the scanner's.
//!
//! - **Boundaries and classification.** [`Builder`] is the state machine,
//!   driven directly by [`crate::preamble::scan_preamble`],
//!   `pgdt_mapping`'s forward pass and the fixtures' eager pass
//!   (`pgdt_fixtures::build_index`, `build_map`), fed the same
//!   [`crate::scan::Event`] stream those already walk, and by
//!   [`crate::archive`], off each entry's definition.
//!
//!   A [`Builder`] that starts partway through a file opens its first span at
//!   its own first recognized content, **not** at the byte it began reading;
//!   closing that seam is the caller's job (`pgdt_mapping::forward::splice`).
//!
//! - **Bulk regions.** [`SpanBody::Data`] holds a [`DataBlock`] — a block,
//!   a `COPY` block's or an `INSERT` run's as its [`RowSyntax`] says, or the
//!   whole `BEGIN;`/`COMMIT;`-wrapped large-object region (I12), merged
//!   across however many archive entries `pg_dump` split it into.
//!   `crate::scan` skips a large-object region **unread**, and reads a run,
//!   whose start and end it surfaces as it does a block's
//!   ([`Builder::on_run_start`], [`Builder::on_run_end`]). Only
//!   [`DataBlock::Rows`] carries a row reader's offsets, an unread block where
//!   it starts (`docs/design/decisions.md`, "D33", "D302").
//!
//! - **TOC enrichment.** [`Span::toc`] is an archive's entry's fields, and in
//!   a plain dump is filled by [`parse_toc_header_line`]
//!   whenever a comment block's TOC-Name line parses (I3, I16), unless the
//!   statement it heads classifies as `Framing`, whose header is vetoed, it
//!   heads a large-object entry after a merged region's first, whose header is
//!   harvested and kept by no span, or the block is dropped unclosed
//!   (`KD106`). The
//!   verbose `-- TOC entry N (class C OID O)` / `-- Dependencies: ...` lines
//!   that can precede the Name line are ordinary comment lines to this parser.
//!
//! - **TOC inheritance for follow-on statements.** A TOC entry is not one
//!   statement: `Builder`'s `governing_toc` is the entry a comment-less
//!   follow-on inherits, and [`Span::toc_owned`] records whether a span
//!   carried the header text itself (`docs/design/decisions.md`, "D31").
//!
//! - **The cross-reference set.** [`Builder`] accumulates `roles`/`tablespaces`
//!   (both [`pgdt_model::DumpIndex`] fields of the same name) as spans close, and
//!   a large-object entry's at its `BEGIN;`: [`Builder::push_span`] reads
//!   `toc.owner`/`toc.tablespace`, and
//!   [`Builder::push_statement_span`] scans the closing statement's own text
//!   via [`extract_statement_cross_refs`] — the sources `Span::toc` alone
//!   cannot cover.
//!
//! - **Span text and the tiling check.** [`attach_text`] fills [`Span::text`]
//!   by slicing the file at each span's own offsets, capped at
//!   [`SPAN_STORED_TEXT_MAX_BYTES`](pgdt_model::SPAN_STORED_TEXT_MAX_BYTES);
//!   `Data` and `Unscanned` spans store none. [`check_tiling`]'s production
//!   callers report a failure as a [`pgdt_model::DiagnosticKind::TilingBroken`]
//!   on the index and return the map anyway (`docs/design/decisions.md`,
//!   "D30").
//!
//! [`SpanBody::Unscanned`] covers whatever a partial scan has not reached, so
//! **every** `DumpIndex` tiles its file to its end, one built by a query
//! included — or, where the source's end is not known yet, to its watermark
//! (`docs/design/decisions.md`, "D6").
//! `every_fixture_tiles_exactly` (`pgdt-mapping`'s `tests/map.rs`) checks an
//! eagerly built map over the fixtures,
//! `the_map_tiles_after_every_close` beside it a map appended to at each
//! block's and run's end, and `pgdt-query`'s `tests/cache.rs` and
//! `tests/query_cache.rs` a partial index with its `Unscanned` tail and a
//! query's.
//! `DumpMetadata` is [`crate::ddl::dump_metadata_from_spans`], a derived
//! view over `spans` — which is what [`SpanBody::Connect`],
//! [`SpanBody::VersionHeader`] and [`SpanBody::Statement`] exist for rather
//! than generic [`SpanBody::Framing`]/[`SpanBody::Unparsed`].

mod line;
mod tiling;
mod toc;

use std::collections::BTreeSet;
use std::sync::Arc;

pub use self::line::line_at;
pub(crate) use self::line::newlines_between;
pub use self::tiling::{
    attach_text, check_tiling, derived_diagnostics, non_seekable_compression_diagnostic,
};
use self::toc::{close_comment, looks_like_toc_name_line, version_header_field};
pub(crate) use self::toc::{parse_toc_header_line, partition_root_marker};
use crate::ddl::{
    classify, extract_statement_cross_refs, insert_role, insert_tablespace, parse_connect,
};
use crate::scan::{CopyEnd, CopyStart, FieldFold, Line, RunEnd, RunStart};
use pgdt_core::{BlockHeader, Result};
use pgdt_model::internal::{Recorder, RowObserver};
use pgdt_model::{
    Block, BlockAddress, BlockRecord, BlockStart, DataBlock, FileLine, LargeObjectRegion,
    RowSyntax, Span, SpanBody, TocHeader, UnreadStatement,
};

/// Accumulator state between one span boundary and the next.
enum Mode {
    /// Nothing pending; the next non-blank line (or `CopyStart`) opens a new
    /// span.
    Idle,
    /// Absorbing a run of `--`-prefixed lines. `saw_name` is set the moment
    /// one matches `-- Name: ...; Type: ...` or its `-- Statistics for Name:`
    /// form; `server_version`/`pg_dump_version`
    /// accumulate the two-line version-header block's fields (I9), so the
    /// block can close as a [`SpanBody::VersionHeader`] rather than generic
    /// [`SpanBody::Framing`]. `toc` is set the moment a line parses via
    /// [`parse_toc_header_line`], independent of `saw_name`: a
    /// `-- Data for Name: ...` line parses without matching
    /// `looks_like_toc_name_line`'s stricter boundary check.
    Comment {
        start: u64,
        saw_name: bool,
        server_version: Option<String>,
        pg_dump_version: Option<String>,
        toc: Option<TocHeader>,
    },
    /// Absorbing a statement's lines until the scanner says one ends it
    /// ([`Line::ends_statement`]). Started
    /// either directly (no TOC comment — `toc`/`toc_owned` seeded from
    /// [`Builder::governing_toc`]) or right after a TOC comment block closes
    /// with `saw_name` true (`toc` that comment's own header, `toc_owned`
    /// true). Either way `start` is the *span's* start, which for the TOC
    /// case is the comment block's, not this statement's first line.
    Statement { start: u64, buf: String, toc: Option<TocHeader>, toc_owned: bool },
}

/// The statement-driven boundary/classification pass, shared by
/// [`crate::preamble::scan_preamble`], `pgdt_mapping`'s forward pass, an
/// archive's open and the fixtures' eager pass (`pgdt_fixtures::build_index`,
/// `build_map`), each driving it directly off the events its scan already
/// walks.
pub struct Builder {
    mode: Mode,
    database: Option<String>,
    spans: Vec<Span>,
    /// The open `COPY` block, tracked separately from `mode`, which is always
    /// `Idle` while a `CopyStart`/`CopyEnd` pair is in flight. `.0` is the
    /// span's own start offset, which for a TOC-commented block precedes
    /// `.1`'s `header_offset`. `.2` is the partition-root marker this block's
    /// header carried, consumed at `CopyStart` so a later block cannot inherit
    /// it. `.3` is the TOC header the preceding `-- Data for Name: ...`
    /// comment (if any) parsed to.
    pending_data: Option<(u64, CopyStart, Option<String>, Option<TocHeader>)>,
    /// The open `INSERT` run, tracked as `pending_data` is, `mode` being
    /// `Idle` while a [`RunStart`]/[`RunEnd`] pair is in flight.
    pending_run: Option<PendingRun>,
    /// The `-- load via partition root <name>` marker (I2) seen since the
    /// last TOC entry began, waiting for the `COPY` header it belongs to.
    /// Cleared by the header or run that consumes it and by the next TOC
    /// entry's `Name:` line, data or not, so an entry whose marker nothing
    /// consumed leaves nothing behind.
    pending_partition_root: Option<String>,
    /// The in-progress merged large-object `Data` span, if a `BEGIN;` has
    /// been seen with no flush since — see [`on_large_object_start`](Self::on_large_object_start).
    /// `.0` is the span's own start (the first region's preceding TOC
    /// comment, if it had one, else its own `BEGIN;` line); `.1` is the
    /// first `BEGIN;`'s offset until a `COMMIT;` closes it, then the latest
    /// `COMMIT;`'s as [`on_large_object_end`](Self::on_large_object_end)
    /// receives it, recorded and not read — the span's `end` is the next span's start, as every span's is;
    /// `.2` is the first
    /// region's own TOC header, kept as the merged span's single
    /// representative `toc` (`Span::toc` holds one header; a v17+ run can
    /// carry several — see [`on_large_object_start`](Self::on_large_object_start)).
    pending_large_objects: Option<(u64, u64, Option<TocHeader>)>,
    /// Roles/tablespaces referenced anywhere fed to this builder so far —
    /// accumulated as spans close, and at a large-object entry's `BEGIN;`. See
    /// [`Builder::push_span`] (TOC `Owner:`/`Tablespace:`) and
    /// [`Builder::push_statement_span`] (`OWNER TO`/`GRANT`/`REVOKE`/`ALTER
    /// DEFAULT PRIVILEGES FOR ROLE`/`SET default_tablespace`).
    roles: BTreeSet<String>,
    tablespaces: BTreeSet<String>,
    /// The TOC entry a follow-on statement with no comment of its own would
    /// inherit (`docs/design/decisions.md`, "D31"). Updated by every
    /// [`push_span`](Self::push_span) call: that span's own `toc` for a plain
    /// statement or `Data` span, whether freshly parsed or itself inherited,
    /// and `None` for `Framing`/`Connect`/`VersionHeader`. Reset fresh by
    /// every new `Builder`.
    governing_toc: Option<TocHeader>,
}

/// An `INSERT` run a [`RunStart`] opened and no [`RunEnd`] has closed yet.
struct PendingRun {
    /// The span's own start, at a TOC comment the run absorbed.
    start: u64,
    run: RunStart,
    /// The partition-root marker it consumed (I2).
    partition_root: Option<String>,
    /// The TOC header it carries, and whether it owns it, as a statement span
    /// would.
    toc: Option<TocHeader>,
    toc_owned: bool,
}

/// **A streamed row's fields go to its block's recorder**, every part it
/// records folding each run, a field any of them wants whole held for all
/// (`docs/design/decisions.md`, "D138", "D169"). The trait is the scanner's,
/// the recorder the model's; the serial pass's and an interior worker's
/// alike.
impl<O: ?Sized + RowObserver> FieldFold for Recorder<O> {
    fn holds(&self, field: usize) -> bool {
        Recorder::holds(self, field)
    }

    fn begin_row(&mut self, offset: u64) {
        Recorder::begin_row(self, offset);
    }

    fn fold(&mut self, field: usize, bytes: &[u8], ends: bool) {
        Recorder::fold(self, field, bytes, ends);
    }

    fn end_row(&mut self, fields: usize) {
        Recorder::end_row(self, fields);
    }
}

/// **`recorder` finished into the record of the block `header` opens**, at
/// the scanner's `end`: its row count, and its longest line placed in the
/// block ([`Recorder::finish`]). A field the block's observer refused fails
/// it.
pub fn finish_block(
    recorder: Recorder,
    header: &BlockHeader,
    end: &CopyEnd,
) -> Result<BlockRecord> {
    let data_offset = recorder.data_offset();
    let longest_line = end.longest_line.map(|line| line.in_block(data_offset));
    recorder.finish(header, end.row_count, end.terminator_offset, longest_line)
}

/// **`record`, what a pass recorded of an `INSERT` run's rows, completed
/// with what the scanner's `end` found of it**, the run's first byte at
/// `data`, on `line`: its tuples, its first statement a read cannot take as
/// written and its first holding a `\v` (`docs/design/decisions.md`, "D177"),
/// its checkpoints ("D181"), its longest hold ("D140") and its largest row
/// excess ("D188"), each offset block-relative, as the record's are ("D168").
pub fn finish_run(record: BlockRecord, end: &RunEnd, data: u64, line: FileLine) -> BlockRecord {
    BlockRecord {
        row_count: end.row_count,
        unread_statement: end
            .unread
            .map(|(at, construct)| UnreadStatement { line: at.in_block(data, line), construct }),
        vertical_tab_statement: end.vertical_tab.map(|at| at.in_block(data, line)),
        checkpoints: end.checkpoints.iter().map(|c| c.in_block(data, line)).collect(),
        longest_line: end.longest_line.map(|line| line.in_block(data)),
        row_excess: end.row_excess.map(|excess| excess.in_block(data)),
        ..record
    }
}

impl Builder {
    /// A builder with no database in scope until a `\connect` establishes
    /// one — right for a scan that starts at byte 0. Public for the crate
    /// above alone (`internal`), so no `Default` stands beside it.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_database(None)
    }

    /// A builder with `database` already in scope — what `pgdt_mapping`'s
    /// `map_forward` needs, starting at the map's frontier rather than at
    /// byte 0 and possibly well inside an already-`\connect`ed database's
    /// territory whose `\connect` line it never reads.
    pub fn with_database(database: Option<String>) -> Self {
        Self {
            mode: Mode::Idle,
            database,
            spans: Vec::new(),
            pending_data: None,
            pending_run: None,
            pending_partition_root: None,
            pending_large_objects: None,
            roles: BTreeSet::new(),
            tablespaces: BTreeSet::new(),
            governing_toc: None,
        }
    }

    /// The database in scope right now — whatever the last `\\connect` this
    /// builder has seen named, or whatever [`with_database`](Self::with_database)
    /// seeded it with, and the value every span is stamped with, a `COPY`
    /// block's included. Exposed for `pgdt_mapping`'s mapping pass, which has to
    /// notice a `COPY` header belonging to a database whose DDL it has not
    /// stated.
    pub fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    /// A TOC comment's own `Owner:`/`Tablespace:` fields, added to the
    /// cross-reference sets — one of every span's two sources whatever its
    /// kind but a statement classified `Framing`, whose header
    /// `push_statement_span` vetoes first (`docs/design/decisions.md`, "D31"),
    /// `_printTocEntry()` writing those fields ahead of *every* entry. The
    /// other is the statement
    /// text, which `extract_statement_cross_refs` reads.
    fn harvest_toc_cross_refs(&mut self, toc: &Option<TocHeader>) {
        let Some(t) = toc else { return };
        if let Some(owner) = &t.owner {
            insert_role(&mut self.roles, owner.clone());
        }
        if let Some(tablespace) = &t.tablespace {
            insert_tablespace(&mut self.tablespaces, tablespace.clone());
        }
    }

    /// Push a newly-completed span, and — since the tiling invariant makes a
    /// span's true end exactly the next span's start — fix up the
    /// previously-pushed span's placeholder `end` at the same time. Only the
    /// span still open when this call returns (`self.spans.last()`) carries a
    /// not-yet-real `end`, which [`finish`](Self::finish) closes out, or
    /// whoever [took](Self::take_spans) it. The partway-through case is the
    /// module docs'.
    ///
    /// `toc_owned` is `true` iff *this span's own* preceding comment carried
    /// a TOC header — `false` for a follow-on statement inheriting
    /// [`governing_toc`](Self::governing_toc), and, for a statement span
    /// and an `INSERT` run a TOC entry's comment opened, `true` with `toc`
    /// `None` where that header did not parse — every other kind owns a header
    /// only where it parsed; a `Framing`
    /// statement's is vetoed
    /// before it reaches here. This is also where
    /// [`governing_toc`](Self::governing_toc) updates, every span this module
    /// produces passing through here.
    fn push_span(&mut self, start: u64, body: SpanBody, toc: Option<TocHeader>, toc_owned: bool) {
        // Any new span means the pending large-object region isn't being
        // extended, so it closes now — the flush itself excepted, having
        // already taken `pending_large_objects` out of `self`.
        self.flush_large_objects();
        self.harvest_toc_cross_refs(&toc);
        // Inheritance never crosses `Framing` or `Connect`
        // (`docs/design/decisions.md`, "D31"), nor a `VersionHeader`; everything else
        // becomes the entry a following comment-less statement inherits.
        self.governing_toc = match &body {
            SpanBody::Framing | SpanBody::Connect { .. } | SpanBody::VersionHeader { .. } => None,
            _ => toc.clone(),
        };
        if let Some(last) = self.spans.last_mut() {
            last.end = start;
        }
        self.spans.push(Span {
            start,
            end: start,
            database: self.database.clone(),
            text: None,
            toc,
            toc_owned,
            body,
        });
    }

    /// Classify a complete statement into a span — but first scan `buf`
    /// itself for the cross-references [`Span::toc`] can't cover: `OWNER TO`,
    /// `GRANT`/`REVOKE`/`ALTER DEFAULT PRIVILEGES FOR ROLE`, and `SET
    /// default_tablespace` (`extract_statement_cross_refs`), so every
    /// statement this module classifies is scanned exactly once.
    ///
    /// A statement that classifies as `Framing` never inherits, even when
    /// `toc`/`toc_owned` arrived carrying an inherited value: the
    /// classification decides the span's final kind, so the veto has to follow that decision
    /// rather than sit at the `Mode::Idle`→`Statement` transition that seeds
    /// it (`docs/design/decisions.md`, "D31").
    fn push_statement_span(
        &mut self,
        start: u64,
        buf: &str,
        toc: Option<TocHeader>,
        toc_owned: bool,
    ) {
        extract_statement_cross_refs(buf, &mut self.roles, &mut self.tablespaces);
        let body = if looks_like_framing_statement(buf) {
            SpanBody::Framing
        } else {
            classify(buf).map_or(SpanBody::Unparsed, SpanBody::Statement)
        };
        let (toc, toc_owned) =
            if matches!(body, SpanBody::Framing) { (None, false) } else { (toc, toc_owned) };
        self.push_span(start, body, toc, toc_owned);
    }

    /// The roles/tablespaces referenced so far — see the [`roles`](Self::roles)
    /// field's docs. Read before [`finish`](Self::finish) consumes the
    /// builder.
    pub fn roles(&self) -> &BTreeSet<String> {
        &self.roles
    }

    pub fn tablespaces(&self) -> &BTreeSet<String> {
        &self.tablespaces
    }

    /// Close whatever's pending at end of scan. `on_copy_start` handles the
    /// analogous mid-scan case itself, needing the interrupted span's start
    /// offset to seed the `Data` span that follows.
    ///
    /// `end` is the stop point [`finish`](Self::finish) is closing out at,
    /// needed here because [`crate::preamble::scan_preamble`] can retreat it to
    /// a pending comment's own `start` rather than guess that comment's kind
    /// (`docs/design/decisions.md`, "D31"). A comment with `start >= end` is
    /// exactly that case, so it is dropped rather than pushed as a
    /// zero-length, wrongly-guessed span.
    fn flush_pending(&mut self, end: u64) {
        match std::mem::replace(&mut self.mode, Mode::Idle) {
            Mode::Idle => {}
            Mode::Comment { start, saw_name, server_version, pg_dump_version, toc } => {
                if start < end {
                    // Reachable for a comment block with no closing
                    // non-`--` line — every `pg_dumpall` file's last, and a
                    // plain `pg_dump` file's from a minor writing no
                    // `\unrestrict` after it. No statement follows, so a TOC entry's
                    // block is a span alone (`close_comment`), owning its
                    // header only where it parsed.
                    let owned = toc.is_some();
                    self.push_span(
                        start,
                        close_comment(saw_name, server_version, pg_dump_version),
                        toc,
                        owned,
                    );
                }
            }
            Mode::Statement { start, buf, toc, toc_owned } => {
                self.push_statement_span(start, &buf, toc, toc_owned)
            }
        }
    }

    /// Feed one outside-block line, as the scanner surfaced it. Loops
    /// internally to let a comment-block-close or statement-complete
    /// transition re-dispatch the *same* line under the new mode without the
    /// caller needing to know.
    pub fn feed_line(&mut self, line: &Line<'_>) {
        let text = String::from_utf8_lossy(line.raw);
        // Tracked here rather than inside `step`'s mode machine: `Mode` has
        // no field to carry the marker in. The block itself does survive to
        // the header — a blank line is absorbed without closing a pending
        // comment (I3), which is what lets `on_copy_start` still read its
        // `toc` — but the marker line is only one `--` line inside it.
        // Its trailing whitespace is kept: an empty owner's `; Owner: `
        // must reach `parse_toc_header_line` whole, as `step` hands it.
        let trimmed = text.trim_start();
        // Any entry's header, a data entry's included: an entry writing no
        // statement is a run of no rows, which takes its marker ahead of the
        // next entry's header, or leaves it to none where it is no block.
        if parse_toc_header_line(trimmed).is_some() {
            self.pending_partition_root = None;
        } else if let Some(root) = partition_root_marker(trimmed) {
            self.pending_partition_root = Some(root);
        }
        while self.step(line, &text) {}
    }

    /// Process one line, its lossy `text`, under the current mode. Returns
    /// `true` when the same line must be reprocessed under a mode this call
    /// just switched into — always the same line, which is why the caller
    /// re-supplies it rather than this returning it.
    fn step(&mut self, scanned: &Line<'_>, text: &str) -> bool {
        let (offset, line) = (scanned.offset, text);
        let trimmed = line.trim();
        match &mut self.mode {
            Mode::Idle => {
                if trimmed.is_empty() {
                    return false;
                }
                if let Some(name) = parse_connect(line) {
                    self.database = Some(name.clone());
                    self.push_span(offset, SpanBody::Connect { database: name }, None, false);
                    return false;
                }
                if trimmed.starts_with('\\') {
                    // Any other psql meta-command (`\restrict`,
                    // `\unrestrict`, ...): a single complete line, never
                    // continued, never real SQL.
                    self.push_span(offset, SpanBody::Framing, None, false);
                    return false;
                }
                if trimmed.starts_with("--") {
                    let (server_version, pg_dump_version) = match version_header_field(trimmed) {
                        Some((true, v)) => (Some(v), None),
                        Some((false, v)) => (None, Some(v)),
                        None => (None, None),
                    };
                    self.mode = Mode::Comment {
                        start: offset,
                        saw_name: looks_like_toc_name_line(trimmed),
                        server_version,
                        pg_dump_version,
                        toc: parse_toc_header_line(line.trim_start()),
                    };
                    return false;
                }
                // No comment precedes this statement: it inherits whatever
                // entry is currently governing, `None` if none is, and
                // `push_statement_span` vetoes even that if the statement
                // classifies as `Framing` (`docs/design/decisions.md`, "D31").
                self.mode = Mode::Statement {
                    start: offset,
                    buf: String::new(),
                    toc: self.governing_toc.clone(),
                    toc_owned: false,
                };
                true
            }
            Mode::Comment { start, saw_name, server_version, pg_dump_version, toc } => {
                if trimmed.starts_with("--") {
                    *saw_name |= looks_like_toc_name_line(trimmed);
                    match version_header_field(trimmed) {
                        Some((true, v)) => *server_version = Some(v),
                        Some((false, v)) => *pg_dump_version = Some(v),
                        None => {}
                    }
                    if let Some(header) = parse_toc_header_line(line.trim_start()) {
                        *toc = Some(header);
                    }
                    return false;
                }
                if trimmed.is_empty() {
                    // A blank line does not close a pending comment
                    // (`_printTocEntry()` writes `--\n\n` whether a DDL
                    // statement or a `COPY` header follows, I3), so it is
                    // absorbed without deciding either way
                    // (`docs/design/decisions.md`, "D31"). Staying in
                    // `Mode::Comment` is what lets `on_copy_start`'s own arm
                    // still see this block and its `toc`; only a non-blank,
                    // non-`--` line reaches the close logic below.
                    return false;
                }
                let start = *start;
                let saw_name = *saw_name;
                let toc = toc.take();
                if saw_name {
                    // The comment block was a real TOC entry: the span
                    // continues into the statement it precedes, starting at
                    // the comment's own offset. `toc_owned: true` — this
                    // comment is where `toc` came from.
                    self.mode = Mode::Statement { start, buf: String::new(), toc, toc_owned: true };
                } else {
                    let body = close_comment(false, server_version.take(), pg_dump_version.take());
                    let owned = toc.is_some();
                    self.push_span(start, body, toc, owned);
                    self.mode = Mode::Idle;
                }
                true
            }
            Mode::Statement { start, buf, toc, toc_owned } => {
                // A `--` line outside a quote closes a statement no line
                // ended: one whose `;` its producer left off, as the scanner
                // ends it there too. The `between_tokens` guard is what keeps
                // a `--`-looking continuation line that is really multi-line
                // string content from counting.
                if trimmed.starts_with("--") && scanned.between_tokens {
                    let start = *start;
                    let buf = std::mem::take(buf);
                    let toc = toc.take();
                    let toc_owned = *toc_owned;
                    self.mode = Mode::Idle;
                    self.push_statement_span(start, &buf, toc, toc_owned);
                    return true;
                }
                push_stmt_line(buf, line);
                if scanned.ends_statement {
                    let start = *start;
                    let buf = std::mem::take(buf);
                    let toc = toc.take();
                    let toc_owned = *toc_owned;
                    self.mode = Mode::Idle;
                    self.push_statement_span(start, &buf, toc, toc_owned);
                }
                false
            }
        }
    }

    /// A dollar-quoted region closed at `offset`
    /// ([`crate::scan::Event::DollarQuoteEnd`]). A statement in flight ends
    /// with it, and any other mode in flight is set idle with no span of its
    /// own: `pg_dump` writes the statement's own terminating
    /// `;` on the closing line (`AS $$ … $$;`), and that line never reaches
    /// [`feed_line`](Self::feed_line), so nothing else will ever complete the
    /// statement (`docs/design/decisions.md`, "D23").
    ///
    /// This is what completes every dollar-quoted statement, `pg_dump`'s
    /// included, so an entry's `ALTER … OWNER TO` after its `$$;` is a span of
    /// its own. A producer that puts the `;` on a *later* line leaves that line as its
    /// own small span — coarser, still tiling.
    pub fn on_dollar_quote_end(&mut self, _offset: u64) {
        // deficiency: KD106 — a comment block in flight is set idle here with
        // no span of its own: a dollar quote opening the line after a
        // comment block drops it, its TOC header reaching no span and its
        // bytes extending the span before it, or lying in none where it
        // opened the map. `pg_dump` follows a comment block with the
        // statement it heads, and opens none with a dollar quote on its first
        // line. **(c) unowned**; promoted by a hand-written dump holding one.
        if let Mode::Statement { start, buf, toc, toc_owned } =
            std::mem::replace(&mut self.mode, Mode::Idle)
        {
            self.push_statement_span(start, &buf, toc, toc_owned);
        }
    }

    /// A `COPY` header opened a block. What its rows hold is recorded by the
    /// pass, whose recorder's record [`on_copy_end`](Self::on_copy_end)
    /// takes.
    pub fn on_copy_start(&mut self, event: CopyStart) {
        // I12 puts the large-object region after every `COPY` block, so a
        // pending one here means non-`pg_dump` input — flushed rather than
        // silently absorbing whatever follows into it.
        self.flush_large_objects();
        let (start, toc) = match std::mem::replace(&mut self.mode, Mode::Idle) {
            Mode::Idle => (event.header_offset, None),
            // A comment block directly precedes the header, a TOC entry's or
            // not: absorbed into the
            // `Data` span's outer boundary, so
            // `span.start <= header_offset` (`docs/design/decisions.md`,
            // "D33").
            Mode::Comment { start, toc, .. } => (start, toc),
            // Never observed in a well-formed dump, but every byte must
            // land somewhere.
            Mode::Statement { start, buf, toc, toc_owned } => {
                self.push_statement_span(start, &buf, toc, toc_owned);
                (event.header_offset, None)
            }
        };
        self.pending_data = Some((start, event, self.pending_partition_root.take(), toc));
    }

    /// Close the open `COPY` block at the scanner's `end`, pushing its span
    /// with `record`, what the pass recorded of its rows
    /// ([`finish_block`]).
    pub fn on_copy_end(&mut self, end: CopyEnd, record: BlockRecord) {
        // `None` only after a scanner resumed inside a block
        // (`Scanner::resume`), whose `CopyEnd` has no `CopyStart`.
        let Some((start, copy_start, partition_root, toc)) = self.pending_data.take() else {
            return;
        };
        debug_assert_eq!(record.row_count, end.row_count, "the record counts the scanner's rows");
        let block = Block {
            syntax: RowSyntax::Copy,
            header: copy_start.header,
            partition_root,
            address: BlockAddress {
                entry: None,
                header_offset: copy_start.header_offset,
                line: copy_start.line,
                data_offset: copy_start.data_offset,
                terminator_offset: end.terminator_offset,
                end_offset: end.end_offset,
            },
            record: Arc::new(record),
        };
        let owned = toc.is_some();
        self.push_span(start, SpanBody::Data(DataBlock::Rows(block)), toc, owned);
    }

    /// A `BEGIN;` line opened a large-object data region (I12) — see
    /// [`crate::scan::Event::LargeObjectStart`].
    ///
    /// Where v13-16's single archive entry and v17+'s one-per-object entries
    /// end up producing the same map. Neither this method nor
    /// [`on_large_object_end`](Self::on_large_object_end) pushes the region's
    /// span, though a statement in flight this one closes flushes a region
    /// pending before it: the region stays *pending* until
    /// `flush_large_objects` closes it, which
    /// happens only when something else is about to open, so consecutive
    /// `BEGIN;`/`COMMIT;` pairs merge into one span. I12 is what makes that
    /// sound without reading each entry's TOC `Type:` field; whatever *does*
    /// arrive in between closes the region the normal way.
    pub fn on_large_object_start(&mut self, offset: u64) {
        let (open_start, toc) = match std::mem::replace(&mut self.mode, Mode::Idle) {
            Mode::Idle => (offset, None),
            Mode::Comment { start, toc, .. } => (start, toc),
            // Never observed in a well-formed dump (I12: nothing but a TOC
            // comment ever precedes a large-object entry's `BEGIN;`), but
            // every byte must land somewhere.
            Mode::Statement { start, buf, toc, toc_owned } => {
                self.push_statement_span(start, &buf, toc, toc_owned);
                (offset, None)
            }
        };
        // Harvested whether or not this entry becomes its own span: one
        // that merges into an already-open region still named an owner.
        self.harvest_toc_cross_refs(&toc);
        match &mut self.pending_large_objects {
            // Continuing an already-open region: keep its own start/toc, not
            // this entry's.
            Some(_) => {}
            None => self.pending_large_objects = Some((open_start, offset, toc)),
        }
    }

    /// A `COMMIT;` line closed the large-object entry [`on_large_object_start`](Self::on_large_object_start)
    /// opened — see [`crate::scan::Event::LargeObjectEnd`]. Extends the
    /// pending region's running end; does not push a span (see that method's
    /// docs for why).
    pub fn on_large_object_end(&mut self, offset: u64) {
        if let Some(region) = &mut self.pending_large_objects {
            region.1 = offset;
        }
    }

    /// Close the pending large-object region, if one is open, into a real
    /// span. Called at the top of every [`push_span`](Self::push_span) (so
    /// any *other* span implies this one isn't being extended further), at
    /// [`on_copy_start`](Self::on_copy_start), and at
    /// [`finish`](Self::finish) (so a file ending right after the region's
    /// last `COMMIT;` still closes it).
    fn flush_large_objects(&mut self) {
        if let Some((start, _end, toc)) = self.pending_large_objects.take() {
            let owned = toc.is_some();
            self.push_span(
                start,
                SpanBody::Data(DataBlock::LargeObjects(LargeObjectRegion {})),
                toc,
                owned,
            );
        }
    }

    /// An `INSERT` run opened ([`crate::scan::Event::RunStart`]). It
    /// absorbs a TOC comment pending at its start and carries its header, as
    /// a `COPY` block does, owning it as a statement the comment heads would
    /// — a `-- Data for Name: ...` entry's, which
    /// `looks_like_toc_name_line` refuses, where it parsed. With none
    /// pending it starts at its first line, inheriting the governing entry as
    /// a statement does where none was in flight, and none after closing one
    /// (`docs/design/decisions.md`, "D31", "D33").
    pub fn on_run_start(&mut self, event: RunStart) {
        let (start, toc, toc_owned) = match std::mem::replace(&mut self.mode, Mode::Idle) {
            Mode::Idle => (event.offset, self.governing_toc.clone(), false),
            Mode::Comment { start, saw_name, toc, .. } => {
                let owned = saw_name || toc.is_some();
                (start, toc, owned)
            }
            // A statement the scanner holds no token of — a block
            // comment's lines alone — closes as its own span.
            Mode::Statement { start, buf, toc, toc_owned } => {
                self.push_statement_span(start, &buf, toc, toc_owned);
                (event.offset, None, false)
            }
        };
        let partition_root = self.pending_partition_root.take();
        self.pending_run = Some(PendingRun { start, run: event, partition_root, toc, toc_owned });
    }

    /// Close the open `INSERT` run at the scanner's `end`, pushing its span:
    /// a block of [`RowSyntax::Insert`], its header the table its start named
    /// and the columns its end lists, addressed from its first `INSERT INTO`
    /// byte, and its tuples as its rows (`docs/design/decisions.md`, "D33"),
    /// its record what its pass recorded of its rows, `record`, completed
    /// ([`finish_run`]). A run of no statement
    /// whose end lists no columns is no block: its span is the comment it
    /// absorbed, as one closing alone is ("D174").
    pub fn on_run_end(&mut self, end: RunEnd, record: BlockRecord) {
        let Some(PendingRun { start, run, partition_root, toc, toc_owned }) =
            self.pending_run.take()
        else {
            return;
        };
        let record = finish_run(record, &end, run.offset, run.line);
        // Its end's line is the mapping pass's, splicing there, and its
        // unclosed statement a pass's to raise at, as each statement's end is.
        let RunEnd { end_offset, columns, .. } = end;
        let Some(columns) = columns else {
            self.push_span(start, close_comment(false, None, None), toc, toc_owned);
            return;
        };
        let begun = BlockStart {
            entry: None,
            header_offset: run.offset,
            line: run.line,
            data_offset: run.offset,
        };
        let block = Block {
            syntax: RowSyntax::Insert { strings: run.strings },
            header: BlockHeader { schema: run.schema, table: run.table, columns },
            partition_root,
            address: begun.ending(end_offset, end_offset),
            record: Arc::new(record),
        };
        self.push_span(start, SpanBody::Data(DataBlock::Rows(block)), toc, toc_owned);
    }

    /// An archive's header opens the file, stating the versions a plain dump's
    /// version header does.
    pub(crate) fn on_archive_header(
        &mut self,
        server_version: Option<String>,
        pg_dump_version: Option<String>,
    ) {
        self.push_span(0, SpanBody::VersionHeader { server_version, pg_dump_version }, None, false);
    }

    /// **An entry of an archive's table of contents opens at `start`**, its
    /// fields `toc`: what a plain dump's TOC comment does, the lines of its
    /// definition then fed as the statements that comment heads are, and the
    /// span of the first reaching back to `start`
    /// (`docs/design/decisions.md`, "D303").
    pub(crate) fn open_entry(&mut self, start: u64, toc: TocHeader) {
        self.mode = Mode::Statement { start, buf: String::new(), toc: Some(toc), toc_owned: true };
    }

    /// The open entry ends, closing what it left in flight: an entry holding no
    /// statement is a span of its own, as a comment none follows is.
    pub(crate) fn close_entry(&mut self) {
        self.flush_pending(u64::MAX);
    }

    /// How many spans are closed or open.
    pub(crate) fn count(&self) -> usize {
        self.spans.len()
    }

    /// Finish the scan: the comment or statement still pending and the
    /// large-object region are closed out using `end` (the scan's own end
    /// offset) as the trigger that would otherwise have opened the next span.
    /// A block or run still open is dropped, its bytes the last span's.
    pub fn finish(mut self, end: u64) -> Vec<Span> {
        self.flush_pending(end);
        // A separate field from `mode`, so `flush_pending` does not cover
        // it: a file ending right after the region's last `COMMIT;` needs
        // this to close it.
        self.flush_large_objects();
        if let Some(last) = self.spans.last_mut() {
            last.end = end;
        }
        self.spans
    }

    /// The spans recognized since [`take_spans`](Self::take_spans) last took
    /// them, the last one's `end` not yet real. At a block's or a run's start
    /// they are every span before it, which at a database's first is the list
    /// I1 lets `crate::ddl::dump_metadata_from_spans` be called over.
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    /// **The spans [`spans`](Self::spans) answers, handed over** as a block
    /// or a run closes, which is how a map is appended to
    /// (`pgdt_mapping::forward::splice`): this builder goes on from there, the
    /// entry a statement inherits and the database in scope unmoved, and the
    /// last span taken is the taker's to close, at that end and then where the
    /// next one taken starts.
    ///
    /// Only sound where nothing is mid-classification — `self.mode` is
    /// `Mode::Idle` **and** no large-object region is pending — since
    /// otherwise the span open there is missing from what is taken. Right
    /// after [`on_copy_end`](Self::on_copy_end) or
    /// [`on_run_end`](Self::on_run_end) both hold: `mode` is `Idle` for the
    /// block's or run's duration, and the span pushed there flushed a pending
    /// region.
    pub fn take_spans(&mut self) -> std::vec::Drain<'_, Span> {
        debug_assert!(matches!(self.mode, Mode::Idle));
        debug_assert!(self.pending_large_objects.is_none());
        self.spans.drain(..)
    }

    /// The [`roles`](Self::roles) and [`tablespaces`](Self::tablespaces)
    /// referenced since they were last taken, handed over.
    pub fn take_cross_refs(&mut self) -> (BTreeSet<String>, BTreeSet<String>) {
        (std::mem::take(&mut self.roles), std::mem::take(&mut self.tablespaces))
    }

    /// The start offset of a comment block currently being absorbed —
    /// `None` unless `self.mode` is `Mode::Comment`. A caller that must stop
    /// scanning *before* the decision a `--`-prefixed run is waiting on
    /// ([`crate::preamble::scan_preamble`]) retreats its stop point here rather
    /// than guess the comment's kind (`docs/design/decisions.md`, "D31"):
    /// closing out at the stopping point would swallow it as a guessed
    /// [`SpanBody::Framing`]/[`SpanBody::Unparsed`] span, permanently wrong
    /// for a `-- Data for Name: ...` block.
    pub fn pending_comment_start(&self) -> Option<u64> {
        match &self.mode {
            Mode::Comment { start, .. } => Some(*start),
            _ => None,
        }
    }
}

/// Append `line` to a statement's text being accumulated line by line,
/// joining with `\n` — but never a leading one before its first line, as
/// psql collects a statement (I96).
fn push_stmt_line(buf: &mut String, line: &str) {
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(line);
}

/// A bare `SET ...;` or `SELECT pg_catalog.set_config(...);` — the two
/// statement shapes `_doSetFixedOutputState()` writes ahead of the archive
/// proper and `_selectTablespace()` writes ahead of a definition (I4, I19).
/// Both
/// classify as framing rather than `Unparsed` whichever producer wrote them;
/// either way
/// `push_statement_span`'s `extract_statement_cross_refs` call still reads
/// the tablespace reference out of the text.
fn looks_like_framing_statement(stmt: &str) -> bool {
    let trimmed = stmt.trim_start();
    let upper_prefix = |kw: &str| {
        trimmed.len() >= kw.len()
            && trimmed.as_bytes()[..kw.len()].eq_ignore_ascii_case(kw.as_bytes())
    };
    upper_prefix("SET ") || upper_prefix("SELECT pg_catalog.set_config(")
}

#[cfg(test)]
mod tests;
