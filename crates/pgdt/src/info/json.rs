//! `info --json`.

use std::collections::BTreeSet;
use std::io::Write;

use anyhow::{Context, Result};
use pgdt_codec::pgtype::NestedPlan;
use pgdt_core::Position;
use pgdt_dump::cache::{CacheEnvelope, CompressionShape, LoadedCache};
use pgdt_io::CompressionIndex;
use pgdt_mapping::StrictUnchecked;
use pgdt_model::timescaledb::TimescaleDb;
use pgdt_model::{Archive, Diagnostic, DumpIndex, DumpMetadata, FileLine, StandardStrings};

use super::files::Files;
use super::labels::{
    UnreadAt, arrow_type_label, block_resolutions, block_unchecked, resolution_token,
    unread_statements,
};
use spans::SpansJson;

mod spans;

/// `--json`'s shape: the cache file — the [`DumpIndex`] and the
/// [`CacheEnvelope`] around it — flattened to one object, plus what the file
/// does not itself carry: the source's size, the container's shape derived
/// from its seek table, the diagnostics `#[serde(skip)]` drops
/// (`docs/design/decisions.md`, "D34"), the per-block type resolution, a codec
/// conclusion the model's index has no field for, the file of a directory
/// archive each span is in, and what each TimescaleDB database's catalog
/// concludes. No schema stability is promised — see the `--json` flag's help
/// text.
///
/// **Coverage is components, not a rendered percentage**: `scanned_through`
/// and `total_size` sit side by side, so a script computes its own ratio —
/// `total_size` `null` where the source's end had not been read when the
/// cache was saved.
///
/// **What grows with the dump's data is there under `--detail` alone**: every
/// block's per-group statistics as the cache holds them, with no per-table
/// rollup, each `INSERT` run's checkpoints ([`SpansJson`]) and the compression
/// index. Without it their keys are absent, `null` saying that the cache
/// holds none. An archive's `places` alone are there without it too (`KD259`). The document is written compact and straight to stdout, never
/// held whole (`docs/design/decisions.md`, "D67").
#[derive(serde::Serialize)]
struct IndexJson<'a> {
    #[serde(flatten)]
    envelope: &'a CacheEnvelope,
    /// Outer `None` without `--detail`, the key absent; inner `None` a plain
    /// file's `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    compression_index: Option<&'a Option<CompressionIndex>>,
    spans: SpansJson<'a>,
    scanned_through: u64,
    /// `null` for a plain dump.
    ///
    /// deficiency: KD259 — a custom archive's entries carry their places
    /// (`ArchiveEntry::places`) whatever was asked, about one a checkpoint's
    /// spacing of data, where what grows so is `--detail`'s. Leaving them out
    /// wants the archive written through a type of this module's own, as the
    /// spans are. **(c) unowned**; promoted by a reader of the document over a
    /// large archive, or the next change to what it holds.
    archive: Option<&'a Archive>,
    standard_strings: &'a StandardStrings,
    line: FileLine,
    metadata: Option<&'a DumpMetadata>,
    roles: &'a BTreeSet<String>,
    tablespaces: &'a BTreeSet<String>,
    total_size: Option<u64>,
    /// The container's shape, `null` for a plain file — the same
    /// numbers `text::compression_line` prints, in either document: it is what
    /// one without `--detail` says of the index it leaves out.
    compression: Option<CompressionShape>,
    diagnostics: &'a [Diagnostic],
    resolution: Vec<BlockResolutionJson<'a>>,
    /// Per TimescaleDB database, what its catalog concludes — a model
    /// conclusion the index has no field for, its rows being the catalog
    /// blocks' `recorded_rows` — over the databases the text listing walks
    /// (`DumpIndex::databases`), so a plain dump's unnamed one is here too.
    timescaledb: Vec<TimescaleJson<'a>>,
}

/// One database's TimescaleDB catalog, read by its recipe
/// ([`TimescaleDb::of`]).
#[derive(serde::Serialize)]
struct TimescaleJson<'a> {
    database: Option<&'a str>,
    #[serde(flatten)]
    catalog: TimescaleDb,
}

/// One block's resolution, keyed by the block rather than rolled up per
/// table: a table can span blocks (I2), each naming its columns in its own
/// order, so a per-table rollup needs a merge rule that does not exist (`docs/design/decisions.md`, "D67").
#[derive(serde::Serialize)]
struct BlockResolutionJson<'a> {
    database: Option<&'a str>,
    table: String,
    /// The number alone in a plain dump, beside its entry in an archive.
    header_offset: Position,
    columns: Vec<ColumnResolutionJson<'a>>,
    /// What a strict parse checks nothing of, as the listing's `unchecked by
    /// a strict parse` lines state it.
    unchecked: StrictUnchecked,
    /// An `INSERT` run's first statement a query does not take as written, and
    /// its first holding a `\v`, by file line and offset, as the listing's `unread by a query` lines
    /// state them; empty for a `COPY` block, and for a run no pass has read.
    unread: Vec<UnreadAt>,
}

/// One column's resolution: what the DDL declared, what it became, and why.
/// `arrow_type` is the exact string `info --detail` prints for a column that
/// resolved `Mapped` to a type other than `Utf8View`, so the two renderings
/// cannot disagree about such a column's type; `--detail` prints no type for
/// any other column.
#[derive(serde::Serialize)]
struct ColumnResolutionJson<'a> {
    name: &'a str,
    declared: Option<&'a str>,
    outcome: &'static str,
    arrow_type: String,
    plan: &'a NestedPlan,
}

pub(super) fn print_index_json(loaded: &LoadedCache, detail: bool) -> Result<()> {
    let LoadedCache { index, extent, compression, compression_index, envelope, .. } = loaded;
    let resolutions = block_resolutions(index, loaded.is_complete());
    let resolution = resolutions
        .iter()
        .map(|&(database, block, ref resolved)| BlockResolutionJson {
            database,
            table: block.header().qualified_name(),
            header_offset: block.start().header(),
            columns: resolved
                .columns()
                .iter()
                .map(|column| ColumnResolutionJson {
                    name: column.name(),
                    declared: column.declared(),
                    outcome: resolution_token(column.resolution()),
                    arrow_type: arrow_type_label(column.data_type(), column.plan()),
                    plan: column.plan(),
                })
                .collect(),
            unchecked: block_unchecked(index, database, block),
            unread: block.read().map(unread_statements).unwrap_or_default(),
        })
        .collect();
    let timescaledb = index
        .databases()
        .into_iter()
        .filter_map(|database| {
            TimescaleDb::of(index, database).map(|catalog| TimescaleJson { database, catalog })
        })
        .collect();
    // Every field named, so one the index gains is exported or left out here
    // by choice.
    let DumpIndex {
        spans,
        scanned_through,
        archive,
        standard_strings,
        line,
        metadata,
        roles,
        tablespaces,
        diagnostics,
    } = index;
    let wrapped = IndexJson {
        envelope,
        compression_index: detail.then_some(compression_index),
        spans: SpansJson { spans, detail, files: Files::of(index) },
        scanned_through: *scanned_through,
        archive: archive.as_deref(),
        standard_strings,
        line: *line,
        metadata: metadata.as_deref(),
        roles,
        tablespaces,
        total_size: extent.exact(),
        compression: *compression,
        diagnostics,
        resolution,
        timescaledb,
    };
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    serde_json::to_writer(&mut out, &wrapped).context("writing the JSON export")?;
    writeln!(out).and_then(|()| out.flush()).context("writing the JSON export")
}
