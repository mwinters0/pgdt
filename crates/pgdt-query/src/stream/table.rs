//! The stream's handle: the pull-mode stream of one table's batches, what
//! it publishes to its owner while it runs, the schema a query would resolve,
//! and the blocking iterator over it.

use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use arrow::array::RecordBatch;
use futures::Stream;

use pgdt_codec::ResolvedSchema;
use pgdt_core::{Position, Result};
use pgdt_io::{BatchSpan, ByteRangeSource, Holdings};
use pgdt_model::{Archive, Block, DumpMetadata};

use super::note::{EarlyStop, PlanNote};
use super::replay::partition::span_term;
use super::replay::plan::{line_charge, plan_table, reader_charge};
use super::resume::ResumeToken;
use crate::options::QueryOptions;
use crate::predicate::ComparisonNote;

/// A pull-mode stream of `RecordBatch`es for one table query, from a
/// [`TablePartitions`](crate::stream::TablePartitions) plan: one partition,
/// the whole table in file order, or a resume.
pub struct TableStream<'a> {
    inner: Pin<Box<dyn Stream<Item = Result<RecordBatch>> + Send + 'a>>,
    position: Arc<Mutex<ResumeToken>>,
    settled: Settled,
    batch_position: Arc<Mutex<Position>>,
    early_stops: Arc<Mutex<Vec<EarlyStop>>>,
    dynamic_pruned: Arc<AtomicU64>,
    dynamic_rows: Arc<AtomicU64>,
}

impl<'a> Stream for TableStream<'a> {
    type Item = Result<RecordBatch>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

impl<'a> TableStream<'a> {
    /// A token that resumes this stream from just past the last batch
    /// [`futures::StreamExt::next`] returned (or from the start, if nothing
    /// has been polled yet).
    pub fn resume_token(&self) -> ResumeToken {
        self.position.lock().unwrap().clone()
    }

    /// This query's resolved schema and diagnostics — one schema per table,
    /// whichever of its blocks a batch came from
    /// (`TableColumns`) — held from
    /// before the first poll: its plan's
    /// ([`TablePartitions::resolved_schema`](crate::stream::TablePartitions::resolved_schema)),
    /// where the plan reads a block, and the empty schema
    /// (`ResolvedSchema::default`) where it reads none.
    pub fn resolved_schema(&self) -> ResolvedSchema {
        self.settled.schema.clone()
    }

    /// The terms of this query whose comparison does not answer what
    /// PostgreSQL's own operator for that column's type would — one
    /// [`ComparisonNote`] per such term, or per position inside a nested
    /// column's, in term order — held from before
    /// the first poll, as [`Self::resolved_schema`] is: its plan's first
    /// block's, and none where the plan reads no block.
    ///
    /// **Per term, because a divergence is operator-conditional**
    /// (`docs/design/decisions.md`, "D59"): most are divergences of *order*
    /// alone (`pgdt_codec::compare::ComparisonDivergence::affects_equality`), so a
    /// `text` column on a collation not stated bytewise earns a note under `<` and none
    /// under `=`. A third channel beside `DumpIndex.diagnostics` (the model)
    /// and `ResolvedSchema::notes` (the codec), each a [`pgdt_model::Finding`] a
    /// caller drains into one sink with the others.
    pub fn comparison_notes(&self) -> Vec<ComparisonNote> {
        self.settled.comparison_notes.clone()
    }

    /// Facts about *this query's plan* rather than about a column or a
    /// predicate ([`PlanNoteKind`](super::note::PlanNoteKind)): the memory budget in force declining
    /// something or narrowing the batch span, the row groups statistics let
    /// the replay skip, each column's values read as NULL
    /// ([`PlanNoteKind::ReadAsNull`](crate::stream::note::PlanNoteKind::ReadAsNull)),
    /// and where a TimescaleDB read differs from the server's. A fourth
    /// channel beside `DumpIndex.diagnostics` (the model), the column records
    /// `ResolvedSchema::columns` holds (the codec) and
    /// [`Self::comparison_notes`] (query).
    ///
    /// **Settled before any block is read**, from the map and the source's own
    /// advice, and held from the start: a partition's and the whole table's
    /// are the plan's ([`TablePartitions::plan_notes`](crate::stream::TablePartitions::plan_notes)),
    /// and a resume's the table's TimescaleDB notes and the plan's pruning
    /// and read-as-NULL notes alone, a serial stream noting no budget.
    pub fn plan_notes(&self) -> Vec<PlanNote> {
        self.settled.plan_notes.clone()
    }

    /// What the early stop did in each block this stream replays with one
    /// planned ([`EarlyStop`]), in file order — **found while rows are read,
    /// so reported after the fact** where [`Self::plan_notes`] is settled
    /// before. Complete once the stream is drained; from its first poll every
    /// block it replays a piece of with a stop planned has an entry, one not
    /// yet read holding `None` as one whose stop saved nothing does, and
    /// before it nothing. A block pruned whole, by the plan or by a dynamic
    /// filter's cut, is no stream's, and has none. A block with no stop
    /// planned has no entry: the filter requires no bound its sort order
    /// closes, or statistics were not used — unless a [`DynamicFilter`](crate::stream::replay::dynamic::DynamicFilter)'s
    /// bound stopped it, which adds the block's entry when it leaves a byte
    /// unread.
    pub fn early_stops(&self) -> Vec<EarlyStop> {
        self.early_stops.lock().unwrap().clone()
    }

    /// The row groups this stream's [`DynamicFilter`](crate::stream::replay::dynamic::DynamicFilter) ruled out, so far —
    /// none where it was handed none, and none of the groups
    /// [`PlanNoteKind::StatisticsPruned`](crate::stream::note::PlanNoteKind::StatisticsPruned) counts, which the replay never
    /// reaches. **Each group is counted by one sub-stream**: one the cut at
    /// the first poll ruled out, by the first sub-stream to take that cut
    /// ([`DynamicPartitions`](crate::stream::partitions::DynamicPartitions)); one ruled out as the replay reached it, by the
    /// sub-stream whose piece holds the byte its search starts at
    /// (`D + k·N − 1`, `crate::prune::BlockPruning::kept`'s terms), where
    /// that sub-stream skipped it — so a group cut between two sub-streams
    /// counts once at most, and not at all where the first read any of it.
    pub fn dynamic_filter_pruned_groups(&self) -> u64 {
        self.dynamic_pruned.load(Ordering::Relaxed)
    }

    /// The rows this stream's [`DynamicFilter`](crate::stream::replay::dynamic::DynamicFilter) dropped, so far, before
    /// decoding them: rows its static filter kept, in any block, that the
    /// state last read rejects — none under [`RowEvaluation::Off`](crate::stream::replay::dynamic::RowEvaluation::Off). None of
    /// the rows
    /// [`Self::dynamic_filter_pruned_groups`] counts the groups of, which
    /// the replay never reads, nor those past an early stop or in the rest
    /// of a group a state read inside it ruled out.
    pub fn dynamic_filter_pruned_rows(&self) -> u64 {
        self.dynamic_rows.load(Ordering::Relaxed)
    }

    /// Where in the dump the batch [`futures::StreamExt::next`] last
    /// returned begins: its first row's position, and the file's start before
    /// anything has been polled.
    ///
    /// **This is the key a caller merges partitions on**
    /// (`docs/design/decisions.md`, "D51"): a caller holding one batch per
    /// sub-stream and always emitting the earliest of these positions re-assembles
    /// the serial order. It is a *start*, not the end [`Self::resume_token`]
    /// reports. A batch carrying no rows — reachable only through a `max_rows`
    /// or `max_bytes` of 0 — reports where its next row starts instead, so the value is monotone
    /// within a sub-stream either way.
    pub fn batch_position(&self) -> Position {
        self.batch_position.lock().unwrap().clone()
    }
}

/// The values a [`TableStream`] publishes to its owner while it runs.
#[derive(Clone)]
pub(super) struct StreamShared {
    pub(super) position: Arc<Mutex<ResumeToken>>,
    pub(super) batch_position: Arc<Mutex<Position>>,
    pub(super) early_stops: Arc<Mutex<Vec<EarlyStop>>>,
    pub(super) dynamic_pruned: Arc<AtomicU64>,
    pub(super) dynamic_rows: Arc<AtomicU64>,
}

/// What a [`TableStream`] holds from before its first poll and never
/// changes, settled with its plan: the schema and comparison notes its plan
/// resolved ([`TableStream::resolved_schema`]), and the plan's notes.
pub(super) struct Settled {
    pub(super) schema: ResolvedSchema,
    pub(super) comparison_notes: Vec<ComparisonNote>,
    pub(super) plan_notes: Vec<PlanNote>,
}

impl StreamShared {
    pub(super) fn new(token: ResumeToken) -> Self {
        Self {
            position: Arc::new(Mutex::new(token)),
            batch_position: Arc::new(Mutex::new(Position::in_file(0))),
            early_stops: Arc::new(Mutex::new(Vec::new())),
            dynamic_pruned: Arc::new(AtomicU64::new(0)),
            dynamic_rows: Arc::new(AtomicU64::new(0)),
        }
    }

    pub(super) fn into_stream<'a>(
        self,
        inner: Pin<Box<dyn Stream<Item = Result<RecordBatch>> + Send + 'a>>,
        settled: Settled,
    ) -> TableStream<'a> {
        TableStream {
            inner,
            position: self.position,
            settled,
            batch_position: self.batch_position,
            early_stops: self.early_stops,
            dynamic_pruned: self.dynamic_pruned,
            dynamic_rows: self.dynamic_rows,
        }
    }
}

/// The schema a query of a table would resolve over `blocks`, every block of
/// it in a complete map, in `database`, read off the blocks and the DDL alone
/// ([`Table::schema`](crate::Table::schema)): no byte of the dump is read,
/// and nothing is asked of a source.
///
/// It is the schema every batch of that query carries, projection included
/// ([`TableColumns`](super::replay::plan::TableColumns)), read off the
/// opening every plan of the table shares (`plan_table`), or the refusal its
/// plan would raise — a table whose blocks name different column sets, a
/// projected name no block carries — but for the refuse mode's, which only
/// planning the replay raises, and a projection naming a column twice, which
/// only the query's request check refuses: here the column comes back twice.
/// A table with no block has the empty schema, as its stream has no rows.
/// Every block of a complete map is what a [`Table`](crate::Table) holds by
/// construction: a table's later blocks are part of its census and of its
/// column-set check.
pub(crate) fn table_schema(
    database: Option<&str>,
    table: &str,
    blocks: &[Block],
    metadata: Option<&DumpMetadata>,
    query_options: &QueryOptions,
) -> Result<ResolvedSchema> {
    let (_, _, schema) = plan_table(database, table, blocks, query_options, metadata)?;
    Ok(schema)
}

/// **The charge of the longest line a query of a table over `blocks` will
/// hold**, each piece read `chunk` bytes at a time: that line's length and
/// what its query's batch decodes beside it, nothing where it fits its chunk,
/// writing no run's rows, or the read holds no row of its block
/// ([`Table::line_charge`](crate::Table::line_charge)) — read off the
/// opening every plan of the table shares, as [`table_schema`] is, or the
/// refusal its plan would raise. No byte of the dump is read.
pub(crate) fn table_line_charge(
    database: Option<&str>,
    table: &str,
    blocks: &[Block],
    metadata: Option<&DumpMetadata>,
    query_options: &QueryOptions,
    chunk: usize,
) -> Result<u64> {
    let (_, planned, _) = plan_table(database, table, blocks, query_options, metadata)?;
    Ok(line_charge(&planned, blocks, query_options, metadata, database, chunk))
}

/// **The rows each reader of a query of a table over `blocks` holds while
/// it reads**, each piece read `chunk` bytes at a time: the rows a line
/// within its chunk writes of an `INSERT` run the read holds, read as its
/// line, or nothing ([`Table::reader_charge`](crate::Table::reader_charge))
/// — read off the opening every plan of the table shares, as
/// [`table_line_charge`] is, or the refusal its plan would raise. No byte of
/// the dump is read.
pub(crate) fn table_reader_charge(
    database: Option<&str>,
    table: &str,
    blocks: &[Block],
    metadata: Option<&DumpMetadata>,
    query_options: &QueryOptions,
    chunk: usize,
) -> Result<u64> {
    let (_, planned, _) = plan_table(database, table, blocks, query_options, metadata)?;
    Ok(reader_charge(&planned, blocks, query_options, metadata, database, chunk))
}

/// **The span each reader of a replay of `blocks` from `file` holds
/// through its batch beside its charge**, each piece read `chunk` bytes at a
/// time ([`Table::span_charge`](crate::Table::span_charge)): the stated
/// `max_source_span`, its floor the chunk or the span where stated below it,
/// or nothing where every block's
/// advice retains by the partition or no span was stated
/// (`docs/design/decisions.md`, "D84"). No byte of the dump is read.
pub(crate) fn table_span_charge(
    file: (&Arc<dyn ByteRangeSource>, &Holdings),
    archive: Option<&Archive>,
    blocks: &[Block],
    query_options: &QueryOptions,
    chunk: usize,
) -> Result<BatchSpan> {
    span_term(file, archive, blocks, query_options.max_source_span, chunk)
}

/// Blocking [`Iterator`] wrapper over a [`TableStream`], for sync callers
/// with no ambient `tokio` runtime — nesting this inside one
/// (e.g. a `#[tokio::main]` function) panics, same as any other
/// `Runtime::block_on` call.
pub struct BlockingTableIter<'a> {
    stream: TableStream<'a>,
    rt: tokio::runtime::Runtime,
}

impl<'a> BlockingTableIter<'a> {
    pub fn new(stream: TableStream<'a>) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread().build()?;
        Ok(Self { stream, rt })
    }

    /// A token that resumes from just past the last batch [`Iterator::next`]
    /// returned.
    pub fn resume_token(&self) -> ResumeToken {
        self.stream.resume_token()
    }
}

impl<'a> Iterator for BlockingTableIter<'a> {
    type Item = Result<RecordBatch>;

    fn next(&mut self) -> Option<Self::Item> {
        use futures::StreamExt;
        self.rt.block_on(self.stream.next())
    }
}
