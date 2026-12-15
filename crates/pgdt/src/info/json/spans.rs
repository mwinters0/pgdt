//! The file map as `info --json` exports it: every span as the cache holds it
//! under `--detail`, and without it each block's record less its statistics
//! and checkpoints, which grow with the block's data
//! (`docs/design/decisions.md`, "D67").
//!
//! **The shorter export's types restate the model's**, whose own `Serialize`
//! is the cache's encoding and can leave nothing out. Each is built from the
//! model's type with every field named, so one the model gains does not
//! compile until it is placed here, and `tests/info_json.rs` holds the two
//! exports equal but for what this one omits.

use pgdt_core::BlockHeader;
use pgdt_model::{
    Block, BlockAddress, BlockCensus, BlockRecord, DataBlock, IgnoredRefusals, LongestLine,
    RowExcess, RowSyntax, Span, SpanBody, SpanText, StatementLine, TocHeader, UnreadStatement,
    timescaledb::RecordedRows,
};
use serde::{Serialize, Serializer};

use super::super::files::{FilePlace, Files};

/// The map's spans, whole under `detail` and each a [`BriefSpan`] otherwise,
/// written one at a time, each of a directory archive's with its place in its
/// own file beside it ([`InFile`]).
pub(super) struct SpansJson<'a> {
    pub(super) spans: &'a [Span],
    pub(super) detail: bool,
    pub(super) files: Option<Files<'a>>,
}

impl Serialize for SpansJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Self { spans, detail, files } = self;
        match (files, detail) {
            (None, true) => spans.serialize(serializer),
            (None, false) => serializer.collect_seq(spans.iter().map(BriefSpan::of)),
            (Some(files), true) => serializer
                .collect_seq(spans.iter().map(|span| InFile { file: files.place(span), span })),
            (Some(files), false) => serializer.collect_seq(
                spans
                    .iter()
                    .map(|span| InFile { file: files.place(span), span: BriefSpan::of(span) }),
            ),
        }
    }
}

/// A span and the file of a directory archive it is in, the offsets of the span
/// itself being the map's.
#[derive(Serialize)]
struct InFile<'a, T> {
    file: FilePlace<'a>,
    #[serde(flatten)]
    span: T,
}

/// A [`Span`], its block brief where it holds one.
#[derive(Serialize)]
struct BriefSpan<'a> {
    start: u64,
    end: u64,
    database: Option<&'a str>,
    text: Option<&'a SpanText>,
    toc: Option<&'a TocHeader>,
    toc_owned: bool,
    body: BriefBody<'a>,
}

impl<'a> BriefSpan<'a> {
    fn of(span: &'a Span) -> Self {
        let Span { start, end, database, text, toc, toc_owned, body } = span;
        Self {
            start: *start,
            end: *end,
            database: database.as_deref(),
            text: text.as_ref(),
            toc: toc.as_ref(),
            toc_owned: *toc_owned,
            body: match body {
                SpanBody::Data(DataBlock::Rows(block)) => {
                    BriefBody::Data(BriefData::Rows(BriefBlock::of(block)))
                }
                other => BriefBody::Other(other),
            },
        }
    }
}

/// A [`SpanBody`], tagged as it is.
// One value at a time, written and dropped, so boxing the block would buy an
// allocation a span and save nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Serialize)]
enum BriefBody<'a> {
    Data(BriefData<'a>),
    #[serde(untagged)]
    Other(&'a SpanBody),
}

/// A [`DataBlock`] holding a block a pass has read, tagged as it is.
#[derive(Serialize)]
enum BriefData<'a> {
    Rows(BriefBlock<'a>),
}

/// A [`Block`], its record brief.
#[derive(Serialize)]
struct BriefBlock<'a> {
    syntax: RowSyntax,
    header: &'a BlockHeader,
    partition_root: Option<&'a str>,
    address: &'a BlockAddress,
    record: BriefRecord<'a>,
}

impl<'a> BriefBlock<'a> {
    fn of(block: &'a Block) -> Self {
        let Block { syntax, header, partition_root, address, record } = block;
        Self {
            syntax: *syntax,
            header,
            partition_root: partition_root.as_deref(),
            address,
            record: BriefRecord::of(record),
        }
    }
}

/// A [`BlockRecord`] less its statistics and its checkpoints.
#[derive(Serialize)]
struct BriefRecord<'a> {
    row_count: u64,
    statistics_declined: Option<u64>,
    ignored_refusals: Option<&'a IgnoredRefusals>,
    vertical_tab_refusals: Option<&'a IgnoredRefusals>,
    checked_in_full: bool,
    census: Option<&'a BlockCensus>,
    recorded_rows: Option<&'a RecordedRows>,
    longest_line: Option<LongestLine>,
    row_excess: Option<RowExcess>,
    unread_statement: Option<UnreadStatement>,
    vertical_tab_statement: Option<StatementLine>,
}

impl<'a> BriefRecord<'a> {
    fn of(record: &'a BlockRecord) -> Self {
        let BlockRecord {
            row_count,
            statistics: _,
            statistics_declined,
            ignored_refusals,
            vertical_tab_refusals,
            checked_in_full,
            census,
            recorded_rows,
            longest_line,
            row_excess,
            unread_statement,
            vertical_tab_statement,
            checkpoints: _,
        } = record;
        Self {
            row_count: *row_count,
            statistics_declined: *statistics_declined,
            ignored_refusals: ignored_refusals.as_deref(),
            vertical_tab_refusals: vertical_tab_refusals.as_deref(),
            checked_in_full: *checked_in_full,
            census: census.as_ref(),
            recorded_rows: recorded_rows.as_deref(),
            longest_line: *longest_line,
            row_excess: *row_excess,
            unread_statement: *unread_statement,
            vertical_tab_statement: *vertical_tab_statement,
        }
    }
}
