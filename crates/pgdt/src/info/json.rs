//! `info --json`.

use std::io::Write;

use anyhow::{Context, Result};
use pgdt_codec::pgtype::NestedPlan;
use pgdt_dump::cache::{CacheEnvelope, CompressionShape};
use pgdt_mapping::StrictUnchecked;
use pgdt_model::timescaledb::TimescaleDb;
use pgdt_model::{Diagnostic, DumpIndex};

use super::labels::{
    UnreadAt, arrow_type_label, block_resolutions, block_unchecked, resolution_token,
    unread_statements,
};

/// `--json`'s shape: the whole cache file — the [`DumpIndex`] and the
/// [`CacheEnvelope`] around it — flattened to one object, plus what the file
/// does not itself carry: the source's size, the container's shape derived
/// from its seek table, the diagnostics `#[serde(skip)]` drops
/// (`docs/design/decisions.md`, "D34"), the per-block type resolution, a codec
/// conclusion the model's index has no field for, and what each TimescaleDB
/// database's catalog concludes. No schema stability is promised — see the `--json` flag's help
/// text.
///
/// **Coverage is components, not a rendered percentage**: `scanned_through`
/// and `total_size` sit side by side, so a script computes its own ratio —
/// `total_size` `null` where the source's end had not been read when the
/// cache was saved.
///
/// **Every block's per-group statistics are exported as the cache holds them**,
/// with no per-table rollup, and the document is written compact and straight
/// to stdout, never held whole (`docs/design/decisions.md`, "D67").
#[derive(serde::Serialize)]
struct IndexJson<'a> {
    #[serde(flatten)]
    envelope: &'a CacheEnvelope,
    #[serde(flatten)]
    index: &'a DumpIndex,
    total_size: Option<u64>,
    /// The container's shape, `null` for a plain file — the same three
    /// numbers `text::compression_line` prints, exported because `--json` carries
    /// everything `--detail` would add.
    compression: Option<CompressionShape>,
    diagnostics: &'a [Diagnostic],
    resolution: Vec<BlockResolutionJson<'a>>,
    /// Per TimescaleDB database, what its catalog concludes — a model
    /// conclusion the index has no field for, its rows being the catalog
    /// blocks' `recorded_rows` — over the databases the text listing walks
    /// (`logical.rs`'s `databases`), so one only its catalog blocks name
    /// (TS2) is here too.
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
    header_offset: u64,
    columns: Vec<ColumnResolutionJson<'a>>,
    /// What a strict parse checks nothing of, as the listing's `unchecked by
    /// a strict parse` lines state it.
    unchecked: StrictUnchecked,
    /// An `INSERT` run's statements a query does not take as written, by
    /// file line and offset, as the listing's `unread by a query` lines
    /// state them; empty for a `COPY` block.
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

pub(super) fn print_index_json(
    index: &DumpIndex,
    total_size: Option<u64>,
    compression: Option<CompressionShape>,
    envelope: &CacheEnvelope,
    complete: bool,
) -> Result<()> {
    let resolutions = block_resolutions(index, complete);
    let resolution = resolutions
        .iter()
        .map(|&(database, block, ref resolved)| BlockResolutionJson {
            database,
            table: block.header.qualified_name(),
            header_offset: block.address.header_offset,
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
            unread: unread_statements(block),
        })
        .collect();
    let timescaledb = index
        .databases()
        .into_iter()
        .filter_map(|database| {
            TimescaleDb::of(index, database).map(|catalog| TimescaleJson { database, catalog })
        })
        .collect();
    let wrapped = IndexJson {
        envelope,
        index,
        total_size,
        compression,
        diagnostics: &index.diagnostics,
        resolution,
        timescaledb,
    };
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    serde_json::to_writer(&mut out, &wrapped).context("writing the JSON export")?;
    writeln!(out).and_then(|()| out.flush()).context("writing the JSON export")
}
