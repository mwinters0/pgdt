//! The file map as the cache persists it: the [`Span`]s tiling a dump, what
//! each holds, the `COPY` blocks among them and the [`DumpIndex`] carrying
//! them (`docs/design/decisions.md`, "D30", "D34"). What reads them is
//! `crate::span`'s.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::archive::Archive;
use super::block::BlockCensus;
use super::catalog::DumpMetadata;
use super::insert::{RunCheckpoint, StatementLine, UnreadStatement};
use super::statement::SchemaStatement;
use super::statistics::{BlockStatistics, IgnoredRefusals, deserialize_block_statistics};
use super::timescaledb::RecordedRows;
use crate::Diagnostic;
use pgdt_core::{BlockHeader, EntryName};

/// One tile of the full file map. `start`/`end` are absolute file offsets;
/// `[start, end)` never overlaps another span's range, and every span
/// together tiles the file, a partial scan's unread rest one `Unscanned`
/// span — or tiles it to the scan's watermark where the file's end is not
/// known yet — see `pgdt_dump::check_tiling`. An archive's block nothing has
/// found the place of, or that the file ends ahead of, is a span of no bytes at
/// the file's end
/// ([`EntryData::Unplaced`](super::archive::EntryData::Unplaced)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: u64,
    pub end: u64,
    /// The database this span belongs to — the name from the governing
    /// `\connect`, an archive's from its header, or `None` for a plain dump (or content before any
    /// `\connect`), which falls back to the single unnamed
    /// [`crate::DatabaseMetadata`]. Not an ordinal into `metadata.databases`:
    /// an incremental scan's metadata can hold one entry however many
    /// databases the file contains. **Stored here alone**, a `COPY` block's
    /// included (`docs/design/decisions.md`, "D34"):
    /// [`DumpIndex::blocks_with_database`] pairs a block with it.
    pub database: Option<String>,
    /// The span's own bytes, sliced from the file by offset and stored in the
    /// cache so `pgdt info` answers without re-reading the dump — of an
    /// archive's entry, its statement alone, its other fields being `toc`'s
    /// (`docs/design/decisions.md`, "D30"). `None` until `pgdt_dump::attach_text` has
    /// run over a plain dump, and permanently `None` for [`SpanBody::Data`] and
    /// [`SpanBody::Unscanned`] spans, whose bytes are unbounded.
    pub text: Option<SpanText>,
    /// The TOC entry this span **belongs to** — not necessarily the comment
    /// this span's own bytes start with. A follow-on statement with no TOC
    /// comment of its own **inherits** the governing entry's header rather
    /// than carrying `None`, and [`toc_owned`](Self::toc_owned) distinguishes
    /// the two (`docs/design/decisions.md`, "D31"). `None` for a span with no
    /// governing entry at all: the header-less-input fallback, or a span of
    /// one of the kinds inheritance never crosses (`Framing`, `Connect`,
    /// `VersionHeader`) carrying no TOC comment of its own, or a `COPY` block's or large-object region's, with
    /// no TOC comment of its own, or one whose own TOC-shaped comment did not
    /// parse, or a `Framing` statement's, whose header is vetoed even where it
    /// has its own. Not a substitute for
    /// [`SpanBody`]'s own per-kind
    /// fields: the two are separately-sourced observations of one object
    /// (`docs/design/decisions.md`, "D30").
    pub toc: Option<TocHeader>,
    /// Whether *this span's own* preceding comment carried the TOC header
    /// text (`true`), as opposed to `toc` being inherited from an earlier
    /// entry's span (`false`) — `false` when `toc` is `None`, but for a comment
    /// block shaped like a TOC entry whose header did not parse and that a
    /// statement closes, and `false` for a statement classified `Framing`,
    /// whose header is vetoed (`docs/design/decisions.md`, "D31"). An object
    /// census (`pgdt info`'s `object kinds:`) counts `toc_owned` spans, one
    /// per archive entry, while TOC coverage counts every attributed span
    /// (`toc.is_some()`), inherited ones included
    /// (`docs/design/decisions.md`, "D31").
    pub toc_owned: bool,
    pub body: SpanBody,
}

/// An archive's entry, as its fields state it (I107), or a plain dump's, as
/// the fields of its TOC header comment do (I3/I16) — `-- Name: <name>; Type:
/// <kind>; Schema: <schema>; Owner: <owner>[; Tablespace: <tablespace>]`, or
/// its `-- Data for Name: ...` sibling ahead of a `COPY` block. The second is parsed by
/// `pgdt_dump::map::toc::parse_toc_header_line`; see pgdt-dump's `map.rs`
/// module doc, its "TOC enrichment" bullet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TocHeader {
    /// `te->tag`, sanitized where a comment states it — the object's own name as `pg_dump` wrote it,
    /// which for most kinds is unqualified (just `widgets`, not
    /// `objects.widgets`) unlike a [`SchemaStatement`]'s own `name` field.
    pub name: String,
    /// `te->desc` — one of the closed vocabulary I16 documents (`TABLE`,
    /// `FK CONSTRAINT`, `POLICY`, `TABLE DATA`, ...). Never `None`:
    /// `_printTocEntry()` always writes a `Type:` field.
    pub kind: String,
    /// `None` for `Schema: -` (no namespace — a database-level or
    /// namespace-less object).
    pub schema: Option<String>,
    /// `None` for `Owner: -` (`--no-owner`, or an entry with no owner) and
    /// for an empty `Owner: ` (`COMMENT ON EXTENSION`'s, I18): "no owner
    /// recorded here" to a reader.
    pub owner: Option<String>,
    /// The `; Tablespace: <name>` suffix, present only when the entry has a
    /// non-default tablespace and `--no-tablespaces` was not given.
    pub tablespace: Option<String>,
    /// The entry's dump ID, by which `pg_restore -l` lists it: an archive's,
    /// `None` in a plain dump.
    pub dump_id: Option<u32>,
}

/// A span's stored bytes. Capped at
/// [`SPAN_STORED_TEXT_MAX_BYTES`](crate::SPAN_STORED_TEXT_MAX_BYTES): one
/// pathological function body must not make the cache unbounded, and the
/// offsets are kept regardless, so a caller that needs the rest can always
/// read the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpanText {
    /// Lossy UTF-8 of the span's bytes — truncated to the cap, if it hit one.
    pub text: String,
    /// Whether bytes were dropped to fit the cap.
    pub truncated: bool,
}

/// The payload behind [`SpanBody::Data`] — see that variant's docs for why
/// one `Data` span kind covers all three producers despite them not sharing a
/// shape. `Rows` holds its block unboxed: a block is smaller than
/// [`SchemaStatement::Table`], so a box would not shrink a span. **A `COPY` block
/// and an `INSERT` run are both `Rows`'**, a block whose
/// [`syntax`](Block::syntax) says which (`docs/design/decisions.md`,
/// "D33", "D168"). `Unread` is such a block no pass has read yet, which a pass
/// reading it makes `Rows` ("D302").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataBlock {
    Rows(Block),
    LargeObjects(LargeObjectRegion),
    Unread(UnreadBlock),
}

/// **How a block's rows are written**: what tells a `COPY` block from an
/// `INSERT` run, which are otherwise one shape ([`Block`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowSyntax {
    /// A `COPY … FROM stdin;` block's text rows, `\.` ending them.
    Copy,
    /// A run of `INSERT INTO <table> …;` statements for one table — `pg_dump
    /// --inserts`'s or `--column-inserts`'s, of one row each or, under
    /// `--rows-per-insert`, several — each tuple a row.
    Insert {
        /// The `standard_conforming_strings` its values are written under
        /// (I50): what the file had stated where it opened, and what a
        /// reader resuming inside it lexes under (`docs/design/decisions.md`,
        /// "D179").
        strings: StandardStrings,
    },
}

impl RowSyntax {
    /// Whether it is an `INSERT` run's, whatever its setting.
    pub fn is_insert(self) -> bool {
        matches!(self, Self::Insert { .. })
    }
}

/// **The `standard_conforming_strings` a dump had stated at a point**, which
/// a plain literal's backslash is read under (I50): `On` before it states
/// one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StandardStrings {
    /// A backslash in `'…'` is the value's own byte.
    #[default]
    On,
    /// A backslash in `'…'` escapes the byte after it.
    Off,
}

impl StandardStrings {
    pub fn is_on(self) -> bool {
        self == Self::On
    }
}

impl From<bool> for StandardStrings {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

/// The large-object data region (I12) — every `BEGIN;`/`COMMIT;`-wrapped
/// `lo_open`/`lowrite`/`lo_close` run in the file, merged into a single `Data`
/// span regardless of how many archive entries `pg_dump` split it across (one
/// on v13-16, one per object on v17+ — see `pgdt_dump::internal::Builder::on_large_object_start`).
/// No identity at all: the region's only identity is the OID in each
/// `lo_create('<oid>')` opener, and recovering it costs a walk of the whole
/// region (`docs/design/decisions.md`, "D33").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LargeObjectRegion {}

/// What a span is, at the granularity the statement-driven pass (no
/// TOC enrichment) can tell — see `pgdt_dump::map`'s module docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpanBody {
    /// A statement the schema is folded from, parsed ([`SchemaStatement`]): a
    /// type of its own, since what declares an object and what tiles a file
    /// are apart (`docs/design/decisions.md`, "D300").
    Statement(SchemaStatement),
    /// A bulk region — a `COPY` block or an `INSERT` run, read or not, or the
    /// large-object data region. One span kind for all three; [`DataBlock`] is where they
    /// stop sharing a shape, only [`DataBlock::Rows`], a block of either row
    /// syntax, carrying all the offsets a row reader seeks by
    /// (`docs/design/decisions.md`, "D33").
    Data(DataBlock),
    /// A `\connect <name>` meta-command — distinct from
    /// [`Framing`](SpanBody::Framing) because
    /// `pgdt_dump::dump_metadata_from_spans` needs the database name
    /// itself to reconstruct `DumpMetadata`'s per-database segmenting.
    Connect { database: String },
    /// The dump's (or a `\connect`ed database's) own two-line version-header
    /// comment block (I9): `-- Dumped from database version ...` / `-- Dumped
    /// by pg_dump version ...`. Distinct from [`Framing`](SpanBody::Framing)
    /// for the same reason [`Connect`](SpanBody::Connect) is: the derived view
    /// needs the strings themselves. An archive's header is one too.
    VersionHeader { server_version: Option<String>, pg_dump_version: Option<String> },
    /// File prologue/epilogue framing (the `PostgreSQL database dump`
    /// banner, `\restrict`/`\unrestrict`, the `SET`/`set_config` preamble
    /// block, ...) — never a real database object, and none of the more
    /// specific framing-adjacent kinds above.
    Framing,
    /// A statement — complete (its `;` outside every quote and paren), or
    /// closed early by a `--` line or a dollar body's end — or a TOC comment
    /// no statement followed, that is none of this module's classified shapes — including every object kind
    /// TOC enrichment would otherwise label, and any statement not grouped
    /// into its owning entry's span (`pgdt_dump::map`'s module docs, "no grouping").
    Unparsed,
    /// Bytes no scan has walked yet — always a single trailing span
    /// (`docs/design/decisions.md`, "D30"), or an archive's data no pass has
    /// walked, where the file does not say where each entry's is. Never produced by `pgdt_fixtures::build_map`,
    /// which always scans to EOF; an incremental scan is what emits one.
    Unscanned,
}

/// One located block — a `COPY` block, or an `INSERT` run, as its
/// [`syntax`](Self::syntax) says: what it holds rows *of*, where it is, and
/// what a pass found reading it — each its own part, so a block can be
/// addressed and recorded apart (`docs/design/decisions.md`, "D168").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    /// How its rows are written.
    pub syntax: RowSyntax,
    /// The table it holds rows of and the columns they hold: a `COPY`
    /// block's header as it reads, or a run's as a `COPY` of its table would
    /// list them, founded over the DDL its pass held at the run's start
    /// (`pgdt_dump`'s `insert::RunColumns`).
    pub header: BlockHeader,
    /// The root table named by this block's `-- load via partition root
    /// <name>` marker, if it carried one (I2), which a run carries as a
    /// `COPY` block does — meaning `header` names that
    /// root rather than the partition whose rows follow, and **other blocks
    /// in this same dump carry the same header name**. Stored, not concluded
    /// from (`docs/design/decisions.md`, "D74"), and read by
    /// `pgdt_mapping`'s `target_settled` to decide whether a cold query may stop
    /// once the queried table's block closes or must run to EOF, those blocks
    /// not being adjacent (`docs/design/decisions.md`, "D49").
    pub partition_root: Option<String>,
    /// Where the block is in the dump.
    pub address: BlockAddress,
    /// What the passes that read the block found. **Shared, and changed by
    /// copying on write** ([`Arc::make_mut`]): a clone of the block or the map
    /// copies a reference, and each site changing a record — the back-fill, a
    /// query's census, the cache dropping statistics it loaded — copies that
    /// record alone (`docs/design/decisions.md`, "D168").
    pub record: Arc<BlockRecord>,
}

/// **A block the map lists and no pass has read**: what it holds rows of and
/// where it starts, as whatever listed it stated them, and neither where it
/// ends nor anything of its rows, which reading it finds. A type apart from
/// [`Block`], so nothing that reads a block's extent or its record is handed
/// one; what only names blocks takes either ([`crate::ListedBlock`];
/// `docs/design/decisions.md`, "D302").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadBlock {
    /// How its rows are written.
    pub syntax: RowSyntax,
    /// As [`Block::header`], but an `INSERT` run's columns are those its
    /// table declares, less the generated: the read founds them, and its block takes the read's.
    pub header: BlockHeader,
    /// As [`Block::partition_root`].
    pub partition_root: Option<String>,
    /// Where it starts.
    pub start: BlockStart,
}

/// **Where a block starts**: what is known of its place before it is read,
/// each field [`BlockAddress`]'s of its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockStart {
    pub entry: Option<Arc<EntryName>>,
    pub header_offset: u64,
    pub line: FileLine,
    pub data_offset: u64,
}

/// **Where a block is**: its four offsets, in the file or in the archive's
/// entry holding it, its
/// identity derived from the header's ([`BlockAddress::id`]), and the line
/// its header begins on. A run has no
/// header line and no terminator: its header and data offsets are both its
/// first `INSERT INTO` byte, and its terminator and end offsets both just
/// past the last line it read. A block in an entry has no header line there
/// either, its `COPY` being a field of the entry (I108): its header and data
/// offsets are both 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockAddress {
    /// The archive's entry whose plaintext the offsets count in, `None` where
    /// they count in the file itself: what each position made from them names
    /// (`docs/design/decisions.md`, "D298"). In an entry the block's span is
    /// its data on disk, framing and compression included, so no length there
    /// is one of these offsets' differences.
    pub entry: Option<Arc<EntryName>>,
    /// Offset of the header line's first byte.
    pub header_offset: u64,
    /// **The line `header_offset` begins**, as psql numbers a file's lines
    /// (I102): what a line inside the block is counted from
    /// ([`FileLine::past`]), recorded by every pass that maps it
    /// (`docs/design/decisions.md`, "D180").
    pub line: FileLine,
    /// Offset of the block's first data byte.
    pub data_offset: u64,
    /// Offset of the `\.` terminator line.
    pub terminator_offset: u64,
    /// Offset just past the terminator line.
    pub end_offset: u64,
}

/// **A line of a dump file, as psql numbers it** (I102): the first is 1, and
/// each LF before a byte puts it on the next — the number a restore's
/// `psql:<file>:<line>` prefix names, `COPY` data lines counted as any other.
/// What it reads off is `crate::span`'s ([`FileLine::past`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileLine(pub(crate) u64);

/// **What a pass found reading a block's rows**: their count, and whatever
/// else the pass recorded of them. Carries no address: every offset in it is
/// relative to the block's first data byte, so it means the same wherever
/// the block is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRecord {
    pub row_count: u64,
    /// This block's per-row-group column statistics, where the mapping pass
    /// that recorded it was asked to gather them (`pgdt_mapping::statistics`).
    /// Shared, so a copy of the record copies a reference
    /// (`docs/design/decisions.md`, "D34").
    #[serde(deserialize_with = "deserialize_block_statistics")]
    pub statistics: Option<Arc<BlockStatistics>>,
    /// **The statistics allowance this block declined to gather under**, where
    /// a mapping pass could not hold what it asked for
    /// (`docs/design/decisions.md`, "D85"): an absence and a number, which is
    /// what stops the next pass at the same allocation re-reading the block
    /// and declining again. `None` is a block that declined nothing — every
    /// block a pass gathering under no allowance maps, and every one whose
    /// gather or re-read succeeded.
    ///
    /// **It is not exclusive with `statistics`**: a block already holding
    /// statistics from an earlier pass keeps them when a re-read for a
    /// *different* request declines, and carries this beside them.
    #[serde(default)]
    pub statistics_declined: Option<u64>,
    /// **The fields PostgreSQL refuses, by type or `NOT NULL`, that a parse
    /// told to ignore them went past in this block** — per column, its first, quoted, and a count
    /// — and `None` where no pass gathering it met one so. Recorded by the
    /// mapping pass and merged with a back-fill's re-read
    /// ([`IgnoredRefusals::merge`]); a default parse over this map fails
    /// with it where it tracks such a column, a strict one re-reading the block
    /// ([`pgdt_core::Error::FieldRefusedRecorded`]). With
    /// [`Self::vertical_tab_refusals`], all an `INSERT` run a read could
    /// contradict keeps of its rows, its shortfall's statement's
    /// left out (`docs/design/decisions.md`, "D182").
    #[serde(default)]
    pub ignored_refusals: Option<Box<IgnoredRefusals>>,
    /// **The fields PostgreSQL refuses in an `INSERT` run's statements
    /// holding an escape string's `\v`**, as v17 reads them — per column, its
    /// first, quoted, and a count — which every parse goes past whatever it
    /// is told, a major below 17 possibly taking them, and keeps out of every
    /// statistic as an ignoring parse does; `None` where no pass observing
    /// the run met one. No parse fails over it, and a read under a floor of
    /// 17 fails at such a field as it reads it (`docs/design/decisions.md`,
    /// "D182").
    #[serde(default)]
    pub vertical_tab_refusals: Option<Box<IgnoredRefusals>>,
    /// **Whether a strict parse checked every field of this block**
    /// ([`crate::PostgresInvalidValues::Strict`]), mapping or re-reading it,
    /// and found none refused — a fact about the dump's bytes, which the
    /// cache's identity binds it to. A strict parse re-reads every block
    /// holding `false`, so a clean one has checked every field whichever runs
    /// built the map; `info --detail` and `--json` report it.
    #[serde(default)]
    pub checked_in_full: bool,
    /// What a pass reading every row of this block found — its array-shape
    /// census and its unrepresentable count — and `None` for a block mapped
    /// at the `pgdt_mapping::statistics::StatisticsLevel::Metadata` level,
    /// which records no census of its rows
    /// (`docs/design/decisions.md`, "D35", "D96"). Recording one puts the
    /// block at the data level.
    pub census: Option<BlockCensus>,
    /// **The block's rows as text, where a pass records them**: TimescaleDB's
    /// catalog ([`crate::timescaledb::records_rows`]), recorded at every
    /// level by every pass that maps the block, and read by
    /// [`crate::timescaledb::TimescaleDb::of`] (`docs/design/decisions.md`,
    /// "D133"). `None` for every other block.
    #[serde(default)]
    pub recorded_rows: Option<Box<RecordedRows>>,
    /// **The block's longest data line**, or a run's longest hold
    /// ([`LongestLine`]), recorded at every level by every
    /// pass that maps the block, which finds each line's end whether or not
    /// it holds the line; `None` for a block holding no row and a run of no
    /// statement. A fact of the
    /// dump's bytes, never what reading the line costs
    /// (`docs/design/decisions.md`, "D140").
    pub longest_line: Option<LongestLine>,
    /// **An `INSERT` run's largest row excess** ([`RowExcess`]), recorded at
    /// every level by every pass that maps the run, which writes every
    /// tuple's row whether or not it holds it; `None` for a `COPY` block and
    /// for a run no row of which passes twice its tuple, as none `pg_dump`
    /// writes does. What a query's plan carves beside the block's longest
    /// line (`docs/design/decisions.md`, "D188").
    pub row_excess: Option<RowExcess>,
    /// **An `INSERT` run's first statement a read cannot take as written**,
    /// recorded at every level by every pass that maps the run: a read of
    /// its table refuses there under any floor on the restoring major
    /// (`docs/design/decisions.md`, "D177"). `None` for a `COPY` block and
    /// for a run whose every statement reads.
    pub unread_statement: Option<UnreadStatement>,
    /// **The line an `INSERT` run's first statement holding an escape
    /// string's `\v` begins on** — a statement a read under no floor on the
    /// restoring major refuses at, and one under a floor of 17 reads, `\v`
    /// being a vertical tab from v17 and a `v` before (I97). Recorded as
    /// `unread_statement` is, apart from it, so one map serves either
    /// reading ("D177").
    pub vertical_tab_statement: Option<StatementLine>,
    /// **The tuples an `INSERT` run is resumed at** ([`RunCheckpoint`]), in
    /// file order, recorded at every level by every pass that maps the run,
    /// the scanner placing them by the file and the size the pass gathers
    /// the run at (`docs/design/decisions.md`, "D181"). Empty for a `COPY` block, whose
    /// rows are lines, and for a run no tuple of which is placed.
    pub checkpoints: Vec<RunCheckpoint>,
}

/// **A `COPY` block's longest data line**: where it starts and its length as
/// I71 measures a line, its line ending included — the earliest of them where
/// several are as long (`docs/design/decisions.md`, "D140"). **An `INSERT`
/// run's is its longest hold**, what its read holds at a line's end: a
/// tuple's `(` to the LF of the line ending it, or a line where that is
/// longer, measured as I71's bound and a read's draw measure it ("D173").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LongestLine {
    /// Where the line's first byte is, relative to the block's first data
    /// byte.
    pub offset: u64,
    /// The line's bytes, its line ending included.
    pub len: u64,
}

/// **An `INSERT` run's largest row excess**: the tuple whose row passes
/// twice the tuple by the most — an `X''` string's four bytes a hex digit, a
/// bare number's every digit, a negative one's wrapped OID — the
/// earliest of them where several pass it by as much, and by how many bytes
/// (`docs/design/decisions.md`, "D188").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowExcess {
    /// Where the tuple's `(` is, relative to the block's first data byte.
    pub offset: u64,
    /// The bytes its row passes twice the tuple, its `(` to its `)`, by.
    pub bytes: u64,
}

/// The full file map discovered in a dump, in file order
/// (`docs/design/decisions.md`, "D34"). [`DumpIndex::blocks`] is a derived
/// filter over it, not a second stored structure.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpIndex {
    pub spans: Vec<Span>,
    /// How much of the file the scan covered. Equal to the file size after an
    /// eager scan.
    pub scanned_through: u64,
    /// What the file states of itself where it is an archive, custom, directory
    /// or tar, and its entries: `None` for a plain dump. Its map is whole from its
    /// open, its table of contents listing every block, so `scanned_through`
    /// is where its map ends: the file's size where that is known, and
    /// otherwise as far as the archive or a read has shown the file runs
    /// (`docs/design/decisions.md`, "D303", "D315").
    /// Shared, so what reads an entry's rows holds where they lie beside the
    /// map.
    pub archive: Option<Arc<Archive>>,
    /// The `standard_conforming_strings` the file had stated at
    /// `scanned_through`, which a pass resuming there lexes under
    /// (`docs/design/decisions.md`, "D176").
    pub standard_strings: StandardStrings,
    /// The line `scanned_through` stands on, which a pass resuming there
    /// numbers the lines after it from (`docs/design/decisions.md`, "D180").
    /// An archive's is the first, no line of its file being numbered.
    pub line: FileLine,
    /// Dump-level preamble metadata — see [`DumpMetadata`]. `None` for a
    /// `DumpIndex` built by hand without it, and for a mapping run interrupted before
    /// its preamble prepass was whole. A derived
    /// view over `spans` (`pgdt_dump::dump_metadata_from_spans`), or an
    /// archive's over its entries' statements, computed once (`docs/design/decisions.md`, "D34"), and shared by `Arc`
    /// with every table and plan read over the map rather than copied into
    /// each.
    pub metadata: Option<Arc<DumpMetadata>>,
    /// Roles referenced anywhere the scan has reached — the TOC `Owner:`
    /// field, `ALTER ... OWNER TO`, and `GRANT`/`REVOKE`/`ALTER DEFAULT
    /// PRIVILEGES FOR ROLE`. The pseudo-role `PUBLIC` is never included. Flat and per-file — a
    /// per-database view is a filter over `Span::database`. Persisted, unlike
    /// `diagnostics` (`docs/design/decisions.md`, "D34"), and
    /// complete only once `scanned_through` reaches the file's size.
    pub roles: BTreeSet<String>,
    /// Tablespaces referenced anywhere the scan has reached — the TOC
    /// `Tablespace:` field and `SET default_tablespace = ...;`. `pg_default`
    /// is never included. Same flatness, persistence and partial-scan caveat
    /// as [`roles`](Self::roles).
    pub tablespaces: BTreeSet<String>,
    /// Things worth telling the caller that have no `Result` to travel in —
    /// a tiling failure, a cache mtime mismatch. **Not persisted**
    /// (`#[serde(skip)]`, `docs/design/decisions.md`, "D34"): recomputed
    /// wherever a whole index is mapped or loaded; a mapping run's
    /// interrupted before its map was whole carries none. A preamble-only run maps
    /// only the preamble, so it returns a loaded cache's figures as they were, or none
    /// but its source's. See [`crate::Diagnostic`].
    #[serde(skip)]
    pub diagnostics: Vec<Diagnostic>,
}
