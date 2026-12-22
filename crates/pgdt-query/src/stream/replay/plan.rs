//! What a replay plans before it reads: the table's one column order, each
//! matched block resolved for the query and projected, the row groups its
//! filter prunes, the columns whose values the front end cannot hold, and the
//! plan cut into sub-streams.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use pgdt_codec::compare::ComparisonSemantics;
use pgdt_codec::internal::{read_as_text, schema_of};
use pgdt_codec::{ResolvedSchema, SchemaMode, resolve_columns};
use pgdt_codec::{
    UnrepresentableMode,
    internal::{UnrepresentableRead, unrepresentable_reads, unrepresentable_tests},
};
use pgdt_core::BlockHeader;
use pgdt_core::{Error, Holding, Position, Result};
use pgdt_dump::ReadOptions;
use pgdt_dump::internal::{held_charge, line_rows as rows_of};
use pgdt_io::{ByteRangeSource, Holdings, Parallelism, Partitioning, ReadingRun};
use pgdt_model::{
    Archive, ArrayShape, Block, BlockId, DumpMetadata, Unrepresentable, UnrepresentableTier,
    union_census,
};

use super::partition::{BlockSources, plan_partitions};
use super::segment::Segment;
use crate::Predicate;
use crate::batch::{Factor, column_factor};
use crate::options::QueryOptions;
use crate::predicate::{ComparisonNote, ResolvedExpr, check_columns, resolve_expr};
use crate::prune::{SortedStop, prune_block};
use crate::stream::note::{PlanNote, PlanNoteKind};

/// Everything a replay needs that the mapping pass produced, shared unchanged
/// by every sub-stream of a partitioned replay
/// (`docs/design/decisions.md`, "D51"). Held behind an `Arc`, its `metadata`
/// the whole dump's DDL shared with the map it was planned over, and never
/// mutated once shared with a sub-stream —
/// `plan_replay` writes the derived span onto `query_options`
/// after the mapping pass and before the `Arc`: the table's columns
/// in particular — their order, and their census, the union over **every**
/// block the query will replay — are settled once, so two partitions of one
/// table cannot order its columns or resolve its arrays differently
/// (`docs/design/decisions.md`, "D35").
#[derive(Clone)]
pub(in crate::stream) struct ReplayPlan {
    /// What each block, and so each piece of it, is read through.
    pub(in crate::stream) sources: BlockSources,
    /// The chunk every piece of the replay reads with.
    pub(in crate::stream) read: ReadOptions,
    pub(in crate::stream) query_options: QueryOptions,
    /// The replay as a run, of the count and budget its arrangement carved
    /// it: what the cut is solved against and each sub-stream registers with
    /// every source it reads (`docs/design/decisions.md`, "D83", "D324"). The
    /// plan's, which is billed once, so streams of one plan are one run
    /// however many times it is streamed.
    pub(in crate::stream) run: ReadingRun,
    pub(in crate::stream) metadata: Option<Arc<DumpMetadata>>,
    /// The database every matched block is in — the one their spans record,
    /// a table's blocks sharing it (`docs/design/decisions.md`, "D49").
    pub(in crate::stream) database: Option<String>,
    pub(in crate::stream) table: TableColumns,
    /// The schema every batch of the table is reported under ([`read_schema`]).
    pub(in crate::stream) schema: ResolvedSchema,
    /// Every matched block, resolved and keyed by the
    /// block's [`BlockId`] — see [`plan_blocks`], which refuses the whole
    /// plan on any block's resolution refusal.
    pub(in crate::stream) blocks: BTreeMap<BlockId, PlannedBlock>,
    /// The runs of row groups each pruned block keeps, keyed as `blocks` is
    /// ([`crate::prune::BlockPruning::kept`]); a block absent here is read
    /// whole, or to its stop.
    pub(in crate::stream) kept: BTreeMap<BlockId, Vec<Range<u64>>>,
    /// Where each block sorted on a column the filter bounds stops being read,
    /// keyed as `blocks` is ([`SortedStop`]).
    pub(in crate::stream) stops: BTreeMap<BlockId, SortedStop>,
    /// What pruning skipped, where any block's statistics were consulted.
    pruned: Option<PlanNote>,
    /// Each materialized column's values read as NULL
    /// ([`PlanNoteKind::ReadAsNull`]).
    read_as_null: Vec<PlanNote>,
    /// What the table's read hears of TimescaleDB's catalog, the
    /// [`Table`](crate::Table)'s to settle and empty until it does
    /// (`TablePartitions::noting`).
    pub(in crate::stream) table_notes: Vec<PlanNote>,
    /// At least the rows the replay can emit ([`Pruned::rows`]).
    pub(in crate::stream) kept_rows: u64,
    /// At least the text bytes the replay emits of each projected field
    /// ([`Pruned::value_bytes`]).
    pub(in crate::stream) kept_value_bytes: Vec<Option<u64>>,
    /// The thread each job scanning a replay of it ran on, in order.
    #[cfg(test)]
    pub(in crate::stream) scanned_on: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
}

impl ReplayPlan {
    /// The plan for replaying `matches` of the dump `file` reads, `archive`
    /// its map's where it is one: what each is read through, the table's
    /// columns ([`TableColumns::settle`]), and every one of its blocks
    /// resolved against them and the DDL before any sub-stream exists — or the
    /// table's refusal, or else the first refusing block's ([`plan_blocks`]),
    /// or else, under the refuse mode, its first materialized column holding a
    /// value the query cannot hold ([`materialized_unrepresentable`]).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::stream) fn new(
        (file, holdings): (&Arc<dyn ByteRangeSource>, &Holdings),
        archive: Option<&Archive>,
        read: ReadOptions,
        query_options: QueryOptions,
        parallelism: Parallelism,
        database: Option<String>,
        table: &str,
        matches: &[Block],
        metadata: Option<Arc<DumpMetadata>>,
    ) -> Result<Self> {
        let (table, blocks, schema) =
            plan_table(database.as_deref(), table, matches, &query_options, metadata.as_deref())?;
        let mut unrepresentable =
            materialized_unrepresentable(&table, matches, &blocks, &query_options);
        if query_options.unrepresentable == UnrepresentableMode::Refuse
            && !unrepresentable.is_empty()
        {
            let MaterializedUnrepresentable { table, column, declared_type, values } =
                unrepresentable.swap_remove(0);
            return Err(Error::Unrepresentable { table, column, declared_type, values });
        }
        let read_as_null = read_as_null(unrepresentable, &query_options);
        let Pruned { kept, stops, note: pruned, rows: kept_rows, value_bytes: kept_value_bytes } =
            prune_blocks(
                matches,
                &blocks,
                &query_options,
                metadata.as_deref(),
                database.as_deref(),
            );
        Ok(Self {
            sources: BlockSources::new(file, holdings, archive, matches)?,
            read,
            query_options,
            run: ReadingRun::new(parallelism),
            metadata,
            database,
            table,
            schema,
            blocks,
            kept,
            stops,
            pruned,
            read_as_null,
            table_notes: Vec::new(),
            kept_rows,
            kept_value_bytes,
            #[cfg(test)]
            scanned_on: Arc::default(),
        })
    }

    /// What the plan settled before any row is read, as every sub-stream
    /// carries it
    /// ([`TableStream::plan_notes`](crate::stream::table::TableStream::plan_notes))
    /// bar what cutting it into sub-streams adds.
    pub(in crate::stream) fn notes(&self) -> impl Iterator<Item = PlanNote> + '_ {
        self.table_notes.iter().chain(&self.read_as_null).chain(&self.pruned).cloned()
    }

    /// **The query's one factor**: the largest of every planned block's
    /// decode factors over the columns its batch reads and key factors over
    /// its filter's terms, each term's key dropped before its row is
    /// decoded — `None` where the query holds nothing beside its line that
    /// grows with it (`docs/design/decisions.md`, "D154"). What a held line
    /// draws beside its bytes ([`replay`](super::replay)).
    pub(in crate::stream) fn factor(&self) -> Option<Factor> {
        query_factor(&self.blocks)
    }

    /// The segments that replay `block` whole, or the runs of groups its
    /// statistics keep: the run holding group 0 starts at the block's header,
    /// as a whole block does, and every other starts inside its data — none
    /// for a block they keep no group of ([`prune_blocks`]).
    pub(in crate::stream) fn segments(&self, block: &Block) -> Vec<Segment> {
        let Some(kept) = self.kept.get(&block.address.id()) else {
            let whole = block.address.header_offset..block.address.end_offset;
            return vec![Segment::over(block, whole)];
        };
        kept.iter().map(|run| Segment::over(block, run.clone())).collect()
    }
}

/// The largest of `blocks`' decode and key factors ([`ReplayPlan::factor`]).
fn query_factor(blocks: &BTreeMap<BlockId, PlannedBlock>) -> Option<Factor> {
    blocks.values().flat_map(PlannedBlock::factors).reduce(Factor::max)
}

/// **What a line holding `held` bytes past its chunk term draws** under a
/// query's one `factor`: its bytes and what its batch decodes beside them
/// (`docs/design/decisions.md`, "D159") — the one formula a replay's draw and
/// its arrangement's line charge are both read off, through
/// [`held_charge`] where a run's rows are written beside the line.
pub(in crate::stream) fn charged(factor: Option<Factor>, held: u64) -> u64 {
    held.saturating_add(factor.map_or(0, |f| f.of(held)))
}

/// **The charge of the longest line of the blocks a read of `matches`
/// reaches** — a block's own longest, whatever of it the pruning keeps — its pieces
/// read `chunk` bytes at a time, under the factor `blocks` — `matches`
/// planned for its query — fold to: what that line draws once it outgrows its
/// chunk, its length as I71 measures it held whole — a run's longest hold
/// with the rows it writes beside it ([`held_charge`]; "D187"), or a run's
/// line within its chunk, its rows a reader's term ([`reader_charge`];
/// "D190") — and nothing where every such line fits its chunk and writes
/// no run's rows, which no reader draws for
/// (`docs/design/decisions.md`, "D160"). **A run's largest row excess is
/// charged beside its block's line**, read as that line is, whether or not
/// the line fits its chunk: what a tuple's draw holds is its reader's line
/// and its excess ("D188").
///
/// **Only a block whose rows the read holds is charged**: not one whose every
/// run of groups the static filter prunes, the read reaching none of its
/// rows, nor one whose batch, static filter and sorted stop read no field
/// ([`PlannedBlock::reads_fields`]), whose long rows the replay streams
/// whatever a dynamic filter later reads (`docs/design/decisions.md`,
/// "D138") — but an `INSERT` run's, whose units its scanner holds whatever
/// the read decodes, and whose rows it writes ("D187"). The replay's
/// `reads_no_field` states the same rule off what `activate` builds from the
/// header, so a header resolving otherwise than its plan would split them;
/// no test dump does.
pub(in crate::stream) fn line_charge(
    blocks: &BTreeMap<BlockId, PlannedBlock>,
    matches: &[Block],
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
    chunk: usize,
) -> u64 {
    held_line(blocks, matches, query_options, metadata, database, chunk)
        .map_or(0, |held| held.charge)
}

/// **[`held_line`]'s answer**: where its line or run's rows are, their
/// charge, and which of the two it is, a run's rows named by their block's
/// table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::stream) struct HeldLine {
    pub(in crate::stream) offset: Position,
    pub(in crate::stream) charge: u64,
    pub(in crate::stream) holding: Holding,
}

/// **[`line_charge`]'s line**: where it starts — its block's longest line's,
/// or where that fits its chunk, its largest row excess's tuple's, or a
/// run's data — and its charge, or `None` where that charge is nothing —
/// what a plan holds against its ledger's floor before it reads a byte
/// (`docs/design/decisions.md`, "D161"). **A run's line is never less than
/// what its reader holds while it reads** ([`reader_charge`], "D190"), its
/// line's rows however short the line.
pub(in crate::stream) fn held_line(
    blocks: &BTreeMap<BlockId, PlannedBlock>,
    matches: &[Block],
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
    chunk: usize,
) -> Option<HeldLine> {
    // Each block's longest past its chunk, charged with the rows a run's
    // writes beside it, and a run's largest row excess read as its line
    // beside that (D188); the first of the dearest, as a block's own record
    // keeps its first, where the file holds it.
    let factor = query_factor(blocks);
    let rows = line_rows(factor, chunk);
    let held = held_blocks(blocks, matches, query_options, metadata, database);
    let charges = held.into_iter().filter_map(|block| {
        let data = block.address.data_offset;
        let line = block.record.longest_line.filter(|line| line.len > chunk as u64).map(|line| {
            let charge =
                held_charge(line.len, block.syntax.is_insert(), |held| charged(factor, held));
            (data + line.offset, charge)
        });
        let excess = block
            .record
            .row_excess
            .map(|excess| (data + excess.offset, charged(factor, excess.bytes)));
        // A run's reader holds its line's rows however short the line, a
        // held line's charge passing them (D190), keyed where it draws: at
        // the held line, or the excess's tuple, or else the run's data.
        let rows = if block.syntax.is_insert() { rows } else { 0 };
        let (offset, held) = line.or(excess.map(|(at, _)| (at, 0))).unwrap_or((data, 0));
        let charge = held.max(rows).saturating_add(excess.map_or(0, |(_, excess)| excess));
        let holding = match rows > held {
            true => Holding::Rows { table: Some(block.header.qualified_name()) },
            false => Holding::Line,
        };
        let offset = block.address.header().at(offset);
        (charge > 0).then_some(HeldLine { offset, charge, holding })
    });
    charges.reduce(|first, line| if line.charge > first.charge { line } else { first })
}

/// **The rows each reader of a read of `matches` holds while it reads**:
/// where the read holds an `INSERT` run's block, the rows a line within its
/// chunk writes ([`rows_of`]), at most twice the chunk term but for a
/// row's excess (D189), read as its line at the query's factor, as a held
/// line's rows are (D187); nothing where it holds none, a `COPY` row being
/// its line (`docs/design/decisions.md`, "D190"). What a plan carves for
/// each of its readers but the one holding [`line_charge`]'s line, whose
/// charge holds it.
pub(in crate::stream) fn reader_charge(
    blocks: &BTreeMap<BlockId, PlannedBlock>,
    matches: &[Block],
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
    chunk: usize,
) -> u64 {
    let held = held_blocks(blocks, matches, query_options, metadata, database);
    match held.iter().any(|block| block.syntax.is_insert()) {
        true => line_rows(query_factor(blocks), chunk),
        false => 0,
    }
}

/// The rows a line within its `chunk` writes of a run, read as its line
/// under the query's `factor` ([`reader_charge`]).
fn line_rows(factor: Option<Factor>, chunk: usize) -> u64 {
    charged(factor, rows_of(chunk))
}

/// **The blocks of `matches` whose rows a read holds** ([`line_charge`]): not
/// one whose every run of groups the static filter prunes, nor one whose
/// batch, static filter and sorted stop read no field — but an `INSERT`
/// run's, its scanner holding its units whatever the read decodes.
fn held_blocks<'m>(
    blocks: &BTreeMap<BlockId, PlannedBlock>,
    matches: &'m [Block],
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
) -> Vec<&'m Block> {
    let Pruned { kept, stops, .. } =
        prune_blocks(matches, blocks, query_options, metadata, database);
    let holds = |block: &&Block| {
        let at = &block.address.id();
        let reached = kept.get(at).is_none_or(|runs| !runs.is_empty());
        let reads = blocks.get(at).is_none_or(PlannedBlock::reads_fields) || stops.contains_key(at);
        reached && (reads || block.syntax.is_insert())
    };
    matches.iter().filter(holds).collect()
}

/// What every plan of `matches`, the blocks a read of `table` in `database`
/// reads — its own and its descendants' — opens with, before anything is read: the
/// metadata level refused where a typed plan cannot read it
/// ([`refuse_metadata_level`]), the table's columns settled
/// ([`TableColumns::settle`]), and every block resolved against them
/// ([`plan_blocks`]) — or the first of those refusals. [`ReplayPlan::new`]
/// plans the replay from it, and [`Table::schema`](crate::Table::schema)
/// reads a query's schema off it, so the schema a provider declares is the
/// one the stream's batches carry.
pub(in crate::stream) fn plan_table(
    database: Option<&str>,
    table: &str,
    matches: &[Block],
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
) -> Result<(TableColumns, BTreeMap<BlockId, PlannedBlock>, ResolvedSchema)> {
    refuse_metadata_level(matches, query_options)?;
    let table = TableColumns::settle(database, table, matches, metadata, query_options)?;
    let blocks = plan_blocks(database, matches, query_options, metadata, &table)?;
    let schema = read_schema(database, &table, matches, &blocks, query_options, metadata)?;
    Ok((table, blocks, schema))
}

/// **The schema a read of the table reports**, whichever block a batch came
/// from: its first own block's, as planned, or — for a table with none —
/// what a block of its own listing its columns resolves, so a descendant's
/// `NOT NULL` the table does not declare is not reported as the table's
/// (`docs/design/decisions.md`, "D131"). Each block keeps its own for the
/// rows it reads, a NULL its table's `NOT NULL` refuses refused there.
fn read_schema(
    database: Option<&str>,
    table: &TableColumns,
    matches: &[Block],
    blocks: &BTreeMap<BlockId, PlannedBlock>,
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
) -> Result<ResolvedSchema> {
    let own = matches.iter().find(|b| b.header.qualified_name() == table.name);
    if let Some(planned) = own.and_then(|own| blocks.get(&own.address.id())) {
        return Ok(planned.resolved.clone());
    }
    let Some(first) = matches.first() else { return Ok(ResolvedSchema::default()) };
    let (schema, name) = match table.name.split_once('.') {
        Some((schema, name)) => (Some(schema.to_string()), name.to_string()),
        None => (None, table.name.clone()),
    };
    let header = BlockHeader { schema, table: name, columns: table.order.clone() };
    let offset = first.address.header();
    Ok(resolve_for_query(&header, &offset, database, query_options, metadata, table, None)?
        .resolved)
}

/// What [`prune_blocks`] settles for a [`ReplayPlan`].
struct Pruned {
    kept: BTreeMap<BlockId, Vec<Range<u64>>>,
    stops: BTreeMap<BlockId, SortedStop>,
    note: Option<PlanNote>,
    /// The rows of every group pruning kept, plus the `row_count` of every
    /// block it did not consult: never fewer than the replay emits, and
    /// nothing guessed below that — where a sorted block stops is found only
    /// as its rows are read.
    rows: u64,
    /// Per projected field, the text bytes of its values in the groups `rows`
    /// counts ([`pgdt_model::ColumnStatistics::value_bytes`]) — `None`
    /// wherever a block counted none — bounding what the replay emits of it
    /// as `rows` bounds its rows.
    value_bytes: Vec<Option<u64>>,
}

/// Settle which row groups of `matches` the query's filter skips
/// ([`prune_block`]), where a sorted block's rows stop being read, and the
/// [`PlanNote`] saying what was skipped. Nothing is pruned or stopped where
/// the caller turned statistics off or the filter reads no field — no
/// statistic can rule out a row of a filter that keeps every one.
///
/// **A block whose statistics keep every group is left out of `kept`**, so
/// it is replayed exactly as an unpruned query replays it, bar its stop. One
/// they keep none of keeps no run, and is read not at all
/// ([`ReplayPlan::segments`]).
fn prune_blocks(
    matches: &[Block],
    blocks: &BTreeMap<BlockId, PlannedBlock>,
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
) -> Pruned {
    let (mut kept, mut stops) = (BTreeMap::new(), BTreeMap::new());
    let mut rows = 0;
    let fields =
        blocks.values().next().map_or(0, |planned| planned.resolved.schema().fields().len());
    let mut value_bytes = vec![Some(0); fields];
    let (mut consulted, mut groups, mut skipped_groups, mut skipped_bytes) = (false, 0, 0, 0);
    for block in matches {
        let pruning = blocks
            .get(&block.address.id())
            .filter(|planned| query_options.use_statistics && planned.filter.reads_fields())
            .and_then(|planned| {
                prune_block(
                    block,
                    &planned.filter,
                    metadata,
                    database,
                    query_options.statistics_view(),
                )
            });
        let kept_groups = pruning.as_ref().map(|pruning| pruning.kept_groups.as_slice());
        let block_bytes = field_value_bytes(block, blocks.get(&block.address.id()), kept_groups);
        for (field, held) in value_bytes.iter_mut().enumerate() {
            *held = held.zip(block_bytes.get(field).copied().flatten()).map(|(a, b)| a + b);
        }
        let Some(pruning) = pruning else {
            rows += block.record.row_count;
            continue;
        };
        consulted = true;
        rows += pruning.kept_rows;
        groups += pruning.groups;
        skipped_groups += pruning.skipped_groups;
        skipped_bytes += pruning.skipped_bytes;
        if let Some(stop) = pruning.stop {
            stops.insert(block.address.id(), stop);
        }
        if pruning.skipped_groups > 0 {
            kept.insert(block.address.id(), pruning.kept);
        }
    }
    let bytes = matches
        .iter()
        .map(|b| b.address.terminator_offset.saturating_sub(b.address.data_offset))
        .sum();
    let note = consulted.then_some(PlanNote {
        kind: PlanNoteKind::StatisticsPruned { skipped_groups, groups, skipped_bytes, bytes },
        levers: Vec::new(),
    });
    Pruned { kept, stops, note, rows, value_bytes }
}

/// A column the query materializes that holds values its front end cannot
/// hold, with the map's count of them in the tiers the query's semantics
/// cannot hold over every block of the table, not the groups a filter keeps.
struct MaterializedUnrepresentable {
    table: String,
    column: String,
    declared_type: String,
    values: u64,
}

/// **Each column the query materializes that holds a value its front end
/// cannot hold**, in the order the query emits them — typed, and never a
/// column read as `Utf8View`, whose text holds every value. What the refuse
/// mode refuses at planning ([`Error::Unrepresentable`],
/// `docs/design/decisions.md`, "D99") and the null mode warns of
/// ([`read_as_null`]).
fn materialized_unrepresentable(
    table: &TableColumns,
    matches: &[Block],
    blocks: &BTreeMap<BlockId, PlannedBlock>,
    query_options: &QueryOptions,
) -> Vec<MaterializedUnrepresentable> {
    if query_options.schema_mode != SchemaMode::Typed {
        return Vec::new();
    }
    let Some(planned) = blocks.values().next() else {
        return Vec::new();
    };
    let reach = query_options.unrepresentable_reach();
    let table = table.name.clone();
    let fields = planned.resolved.schema().fields();
    let mut found = Vec::new();
    for (i, field) in fields.iter().enumerate() {
        if matches!(field.data_type(), arrow::datatypes::DataType::Utf8View) {
            continue;
        }
        let values = unrepresentable_values(matches, field.name(), reach);
        if values == 0 {
            continue;
        }
        found.push(MaterializedUnrepresentable {
            table: table.clone(),
            column: field.name().clone(),
            declared_type: planned.resolved.columns()[i].declared().unwrap_or_default().to_string(),
            values,
        });
    }
    found
}

/// The map's count of column `name`'s values past the tiers `reach` names,
/// over every one of `matches`, the blocks of one table.
fn unrepresentable_values(matches: &[Block], name: &str, reach: UnrepresentableTier) -> u64 {
    matches
        .iter()
        .filter_map(|block| {
            let c = block.header.columns.iter().position(|column| column == name)?;
            let count = block.record.unrepresentable()?.get(c)?;
            Some(
                count.format()
                    + if reach == UnrepresentableTier::Engine { count.engine() } else { 0 },
            )
        })
        .sum()
}

/// **Each column the query materializes that holds a value it reads as
/// NULL**, with the map's count ([`PlanNoteKind::ReadAsNull`]) — under
/// [`pgdt_codec::UnrepresentableMode::Null`] alone.
fn read_as_null(
    columns: Vec<MaterializedUnrepresentable>,
    query_options: &QueryOptions,
) -> Vec<PlanNote> {
    if query_options.unrepresentable != UnrepresentableMode::Null {
        return Vec::new();
    }
    columns
        .into_iter()
        .map(|MaterializedUnrepresentable { table, column, declared_type, values }| PlanNote {
            kind: PlanNoteKind::ReadAsNull {
                table,
                column,
                declared_type,
                values,
                semantics: query_options.semantics,
            },
            levers: Vec::new(),
        })
        .collect()
}

/// Per field of `planned`, the text bytes `block`'s statistics count of its
/// values in the groups `kept` keeps — every group where `kept` is `None` —
/// and `None` for a field the block's statistics did not count
/// ([`pgdt_model::ColumnStatistics::value_bytes_where`]).
fn field_value_bytes(
    block: &Block,
    planned: Option<&PlannedBlock>,
    kept: Option<&[bool]>,
) -> Vec<Option<u64>> {
    let Some(planned) = planned else { return Vec::new() };
    let mut bytes = vec![None; planned.resolved.schema().fields().len()];
    let Some(statistics) = block.record.statistics.as_deref() else { return bytes };
    if statistics.columns.len() != block.header.columns.len() {
        return bytes;
    }
    let groups = statistics.groups.len();
    let keep = |g: usize| kept.is_none_or(|kept| kept.get(g).copied().unwrap_or(false));
    for (column, target) in statistics.columns.iter().zip(&planned.field_targets) {
        if let (Some(column), Some(field)) = (column, *target) {
            bytes[field] = column.value_bytes_where(groups, keep);
        }
    }
    bytes
}

/// One block's schema, filter and projection, resolved against a query —
/// everything [`activate`](super::activate) builds a [`RowBatcher`](crate::batch::RowBatcher) from, bar the batcher,
/// which holds rows and so is built per activation.
///
/// It records the header and the database the block itself contributes, so a
/// lookup can confirm it answers the activation asking rather than trusting
/// the offset alone; the rest are the [`ReplayPlan`]'s, and fixed.
#[derive(Debug, Clone)]
pub(in crate::stream) struct PlannedBlock {
    pub(in crate::stream) header: BlockHeader,
    pub(in crate::stream) database: Option<String>,
    /// The **projected** schema, which is what the batches carry.
    pub(in crate::stream) resolved: ResolvedSchema,
    pub(in crate::stream) field_targets: Vec<Option<usize>>,
    /// Per field of the block, how the query reads its values their type
    /// cannot hold ([`unrepresentable_reads`]) — what the batcher and the
    /// filter both read them by.
    pub(in crate::stream) unrepresentable: Vec<Option<UnrepresentableRead>>,
    pub(in crate::stream) filter: Arc<ResolvedExpr>,
    pub(in crate::stream) notes: Vec<ComparisonNote>,
}

impl PlannedBlock {
    /// Whether a row of the block has a field read: its batch decoding a
    /// column or its filter reading a term. A block reading none, and
    /// holding no sorted stop, streams a row that outgrows its chunk
    /// (`reads_no_field`), so a `COPY` block's lines are charged nothing
    /// ([`line_charge`]), a run's being charged whatever it reads.
    pub(in crate::stream) fn reads_fields(&self) -> bool {
        self.field_targets.iter().any(Option::is_some) || self.filter.reads_fields()
    }

    /// The decode factor of each column the block's batch reads
    /// ([`column_factor`]), and the key factor of each of its filter's terms
    /// ([`ResolvedExpr::key_factors`]).
    fn factors(&self) -> impl Iterator<Item = Factor> + '_ {
        let columns = self.resolved.columns();
        let decoded = self.field_targets.iter().filter_map(|target| {
            let column = &columns[(*target)?];
            column_factor(column.data_type(), column.plan())
        });
        decoded.chain(self.filter.key_factors().into_iter().map(Factor::from))
    }
}

/// Resolve one block for a query: its schema, the filter against
/// the unprojected schema — every term's column, then what each term asks —
/// then the projection, in that order, which is the order their refusals are
/// raised in.
///
/// **An unprojected query projects the table's order** ([`TableColumns`]),
/// so the batches of a block listing its columns in another order come out
/// reordered by name, the same shape as every other block's.
///
/// `counts` is the block's unrepresentable count, where the map holds the
/// block ([`unrepresentable_reads`]).
pub(super) fn resolve_for_query(
    header: &BlockHeader,
    header_offset: &Position,
    database: Option<&str>,
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
    table: &TableColumns,
    counts: Option<&[Unrepresentable]>,
) -> Result<PlannedBlock> {
    let census = table.census_for(&header.columns);
    let text = table.text_for(&header.columns);
    let full = resolve_block(
        header,
        metadata,
        database,
        query_options.schema_mode,
        &census,
        &text,
        query_options.semantics,
    )?;
    let unrepresentable = query_reads(header, metadata, database, &full, counts, query_options);
    // Every term's column before anything a term asks
    // (`docs/design/decisions.md`, "D54"), and a descendant's own column
    // none of the table's (`docs/design/decisions.md`, "D131").
    check_columns(&query_options.filter, &full, header_offset)?;
    let not_the_table_s = |term: &Predicate| !table.order.contains(&term.column);
    if let Some(term) = query_options.filter.first_term(&not_the_table_s) {
        let (column, header_offset) = (term.column.clone(), header_offset.clone());
        return Err(Error::UnknownPredicateColumn { header_offset, column });
    }
    let tests = query_tests(header, metadata, database, counts, query_options)?;
    // Against the *unprojected* schema, in the block's own order: a term's
    // index numbers the raw row's fields, and a term may name a column the
    // projection dropped.
    let filter =
        resolve_expr(&query_options.filter, &full, header_offset, query_options.semantics)?
            .reading(&unrepresentable)
            .testing(&tests)
            .invalid_values(query_options.postgres_invalid_values);
    let notes = filter.comparison_notes();
    let projection = query_options.projection.as_deref().unwrap_or(&table.order);
    if let Some(column) = projection.iter().find(|name| !table.order.contains(name)) {
        let (column, header_offset) = (column.clone(), header_offset.clone());
        return Err(Error::UnknownProjectionColumn { header_offset, column });
    }
    let (resolved, field_targets) = project(&full, Some(projection), header_offset)?;
    Ok(PlannedBlock {
        header: header.clone(),
        database: database.map(str::to_string),
        resolved,
        field_targets,
        unrepresentable,
        filter: Arc::new(filter),
        notes,
    })
}

/// [`unrepresentable_reads`] for `query_options`' mode and front end.
pub(in crate::stream) fn query_reads(
    header: &BlockHeader,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
    full: &ResolvedSchema,
    counts: Option<&[Unrepresentable]>,
    query_options: &QueryOptions,
) -> Vec<Option<UnrepresentableRead>> {
    unrepresentable_reads(
        header,
        metadata,
        database,
        full,
        counts,
        query_options.unrepresentable,
        query_options.unrepresentable_reach(),
    )
}

/// What `query_options`' unrepresentable tests test each column's text by
/// ([`unrepresentable_tests`]), and nothing where its filter holds none — or,
/// under [`SchemaMode::Strings`], which resolves no declared type, the
/// refusal of the first term that reads one
/// ([`crate::PredicateOp::reads_declared_type`];
/// `docs/design/decisions.md`, "D101", "D107").
fn query_tests(
    header: &BlockHeader,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
    counts: Option<&[Unrepresentable]>,
    query_options: &QueryOptions,
) -> Result<Vec<Option<UnrepresentableRead>>> {
    let filter = &query_options.filter;
    if query_options.schema_mode == SchemaMode::Strings {
        let reads = |term: &Predicate| term.op.reads_declared_type(query_options.semantics);
        if let Some(term) = filter.first_term(&reads) {
            return Err(Error::TestNeedsDeclaredType {
                column: term.column.clone(),
                op: term.op.symbol(),
            });
        }
        return Ok(Vec::new());
    }
    if !filter.tests_unrepresentable() {
        return Ok(Vec::new());
    }
    let reach = query_options.unrepresentable_reach();
    Ok(unrepresentable_tests(header, metadata, database, counts, reach))
}

/// **The filter is resolved at plan time**, once per matched block and
/// before any byte of a block is replayed, rather than by each piece of each
/// block as a sub-stream reaches it — so the whole plan's resolved trees are
/// in hand before a segment is cut, and a block split into many pieces
/// resolves once.
///
/// **A resolution refusal is a plan fact**: the first block in file order
/// whose [`resolve_for_query`] refuses — its schema, its filter or its
/// projection, in that order — is the error, before any row of any block
/// (`docs/design/decisions.md`, "D54").
fn plan_blocks(
    database: Option<&str>,
    matches: &[Block],
    query_options: &QueryOptions,
    metadata: Option<&DumpMetadata>,
    table: &TableColumns,
) -> Result<BTreeMap<BlockId, PlannedBlock>> {
    matches
        .iter()
        .map(|block| {
            let planned = resolve_for_query(
                &block.header,
                &block.address.header(),
                database,
                query_options,
                metadata,
                table,
                block.record.unrepresentable(),
            )?;
            Ok((block.address.id(), planned))
        })
        .collect()
}

/// **One table, one schema**: the column order every batch of a table
/// carries, whichever of its blocks — or its descendants' — the rows came
/// from, and the census keyed to it.
///
/// A table can own several blocks (I2), each listing its columns in its own
/// leaf's order (I5), so a block's batches are reordered by name into the
/// table's order — the table's DDL order where the dump declares the table,
/// its first own block's order where it does not, or the first block's where
/// it has none — and a table whose blocks name
/// different *sets* of its columns is refused, naming two of them
/// ([`TableColumns::settle`]). Neither the
/// order nor the refusal reads [`SchemaMode`], so a table's columns come out
/// the same with typing on or off (`docs/design/decisions.md`, "D66").
///
/// **A block naming no columns copies none** (I5: `pg_dump` lists none
/// exactly when every column is dropped or generated), so its set is the
/// empty one: a table whose blocks list nothing has an empty order whatever
/// its DDL declares, and each of its rows is an empty line read as a row of
/// zero fields ([`crate::batch::RowBatcher::push_row`]).
///
/// *Rejected: the first block's order, every other refused*, which refuses
/// ordinary partitioned dumps; *the union of the names, an absent column
/// filled with `NULL`*, which states values PostgreSQL never held; *and a
/// list-less block taking the declared names where its width matches*, which
/// reads an empty line as one field and gives a table of generated columns
/// `''` for every value.
#[derive(Debug, Clone)]
pub(in crate::stream) struct TableColumns {
    /// The table read, as [`pgdt_core::BlockHeader::qualified_name`] spells
    /// it: what a refusal of the table as a whole names.
    name: String,
    pub(in crate::stream) order: Vec<String>,
    /// One entry per name in `order`, its census unioned over every block
    /// ([`union_census`]).
    census: Vec<(String, ArrayShape)>,
    /// **The columns the untyped mode reads as their text**: under
    /// [`UnrepresentableMode::Text`], each whose blocks count, over every one
    /// of them, a value in the tiers the query's front end cannot hold — the
    /// count the refuse mode refuses by (`materialized_unrepresentable`),
    /// settled once for the table as its census is, so no two blocks of it
    /// disagree on a column's type (`docs/design/decisions.md`, "D100").
    /// Empty under every other mode.
    text: Vec<String>,
}

impl TableColumns {
    /// The table `table` in `database`, whose read reads `matches` — one
    /// `(database, table)` target, already narrowed
    /// (`docs/design/decisions.md`, "D49") — as `query_options` reads it.
    ///
    /// **Its columns are its own blocks'**, which must name one set, and
    /// every descendant's block must name each of them besides any of its
    /// own, which are projected away (`docs/design/decisions.md`, "D131").
    /// **A table with no block of its own** — a partitioned table — takes
    /// the columns it declares that its first descendant's block names, a
    /// declared column no block names being one `COPY` does not write, and
    /// every other descendant's block must name the same of them.
    fn settle(
        database: Option<&str>,
        table: &str,
        matches: &[Block],
        metadata: Option<&DumpMetadata>,
        query_options: &QueryOptions,
    ) -> Result<Self> {
        let name = table.to_string();
        let Some(first) = matches.first() else {
            return Ok(Self { name, order: Vec::new(), census: Vec::new(), text: Vec::new() });
        };
        let declared: Option<Vec<String>> = metadata
            .and_then(|metadata| metadata.database(database))
            .map(|db| db.declared_columns(table))
            .filter(|columns| !columns.is_empty())
            .map(|columns| columns.iter().map(|c| c.name.clone()).collect());
        let own = |b: &&Block| b.header.qualified_name() == table;
        let set = |b: &Block, of: &dyn Fn(&String) -> bool| -> Vec<String> {
            let mut names: Vec<String> =
                b.header.columns.iter().filter(|c| of(c)).cloned().collect();
            names.sort();
            names
        };
        let disagree = |one: &Block, other: &Block| Error::TableColumnsDisagree {
            table: name.clone(),
            header_offset: one.address.header(),
            other_offset: other.address.header(),
        };
        let mut order = match matches.iter().find(own) {
            Some(founder) => {
                let columns = set(founder, &|_| true);
                let names = |b: &Block| set(b, &|c| columns.contains(c));
                let short = |b: &&Block| match own(b) {
                    true => set(b, &|_| true) != columns,
                    false => names(b) != columns,
                };
                if let Some(other) = matches.iter().find(short) {
                    return Err(disagree(founder, other));
                }
                founder.header.columns.clone()
            }
            None => {
                let of = |c: &String| declared.as_ref().is_none_or(|d| d.contains(c));
                let columns = set(first, &of);
                if let Some(other) = matches.iter().find(|b| set(b, &of) != columns) {
                    return Err(disagree(first, other));
                }
                first.header.columns.iter().filter(|c| of(c)).cloned().collect()
            }
        };
        // Stable, so a name the DDL does not declare keeps the founding
        // block's place for it, after every declared one.
        let rank = |name: &String| declared.as_ref().and_then(|d| d.iter().position(|c| c == name));
        order.sort_by_key(|name| rank(name).unwrap_or(usize::MAX));
        let census = order.iter().cloned().zip(union_census(&order, matches)).collect();
        let text = match (query_options.schema_mode, query_options.unrepresentable) {
            (SchemaMode::Typed, UnrepresentableMode::Text) => {
                let reach = query_options.unrepresentable_reach();
                order
                    .iter()
                    .filter(|name| unrepresentable_values(matches, name, reach) > 0)
                    .cloned()
                    .collect()
            }
            _ => Vec::new(),
        };
        Ok(Self { name, order, census, text })
    }

    /// Which of `names` the untyped mode reads as text, in `names`' order.
    pub(in crate::stream) fn text_for(&self, names: &[String]) -> Vec<bool> {
        names.iter().map(|name| self.text.contains(name)).collect()
    }

    /// `names`' census, one entry per name, in `names`' order.
    pub(in crate::stream) fn census_for(&self, names: &[String]) -> Vec<ArrayShape> {
        names
            .iter()
            .map(|name| {
                self.census.iter().find(|(n, _)| n == name).map(|(_, s)| *s).unwrap_or_default()
            })
            .collect()
    }
}

/// Build the [`ResolvedSchema`] for a table-matching block — the actual batch
/// schema a [`RowBatcher`](crate::batch::RowBatcher) built from it carries (see
/// [`TableStream::resolved_schema`](crate::stream::table::TableStream::resolved_schema)) — scoped to `database`, the block's own
/// attribution, never a guess. Its
/// fields are the header's list, in the order its rows carry them, and
/// `census` is one entry per name, taken
/// from the union over **every block this stream will replay**, a parameter
/// rather than something `resolve_columns` looks up so that no call site can
/// silently disagree (`docs/design/decisions.md`, "D35").
///
/// `Typed` mode against metadata that has no *complete* entry for `database`
/// is `Error::MetadataNotScanned` rather than a silent `NotDeclared`
/// degradation. **A map a mapping pass produced trips it only over a file
/// holding an invocation without `\connect` ahead of one with it** (`KD253`):
/// otherwise a block enters the map only past its database's first `COPY`
/// header, where the pass marks that database's DDL complete. A
/// [`Dump`](crate::Dump) holds the map a cache records, whose fields are
/// public, so one written by hand can.
/// The check is pinned by a unit test.
///
/// `text` marks, as `census` is taken, each column the untyped mode reads as
/// its text ([`TableColumns::text_for`]), compared in `semantics`
/// ([`read_as_text`]).
pub(super) fn resolve_block(
    header: &BlockHeader,
    metadata: Option<&DumpMetadata>,
    database: Option<&str>,
    schema_mode: SchemaMode,
    census: &[ArrayShape],
    text: &[bool],
    semantics: ComparisonSemantics,
) -> Result<ResolvedSchema> {
    if schema_mode == SchemaMode::Typed
        && let Some(meta) = metadata
        && !meta.databases.iter().any(|db| db.name.as_deref() == database && db.preamble_complete)
    {
        return Err(Error::MetadataNotScanned { database: database.map(str::to_string) });
    }
    let mut resolved = resolve_columns(
        &header.qualified_name(),
        &header.columns,
        metadata,
        database,
        schema_mode,
        census,
    );
    read_as_text(&mut resolved, text, semantics);
    Ok(resolved)
}

/// Refuse a typed plan over a block holding no census — one a map the caller
/// holds records at the metadata level ([`Error::TableAtMetadataLevel`]),
/// whose union ([`union_census`]) would read as a table holding no array
/// deeper than its DDL says (`docs/design/decisions.md`, "D35"). A query that
/// maps for itself has censused every block before it plans
/// ([`Table::settle`](crate::Table::settle)); [`SchemaMode::Strings`] reads no census.
fn refuse_metadata_level(matches: &[Block], query_options: &QueryOptions) -> Result<()> {
    if query_options.schema_mode != SchemaMode::Typed {
        return Ok(());
    }
    match matches.iter().find(|block| block.record.census.is_none()) {
        Some(block) => Err(Error::TableAtMetadataLevel { table: block.header.qualified_name() }),
        None => Ok(()),
    }
}

/// Cut `resolved` down to `projection`, and say which of the block's fields
/// each projected column is fed by: each requested column's record, in the
/// requested order (`docs/design/decisions.md`, "D119").
///
/// Returns the projected schema and `field_targets` — one entry per field of
/// the block, `Some(i)` when that field feeds projected column `i`. `None`
/// projection is every column, in file order. Duplicate names are the caller's
/// to reject: this resolves each requested name independently and would
/// silently accept one twice.
fn project(
    resolved: &ResolvedSchema,
    projection: Option<&[String]>,
    header_offset: &Position,
) -> Result<(ResolvedSchema, Vec<Option<usize>>)> {
    let width = resolved.schema().fields().len();
    let Some(names) = projection else {
        return Ok((resolved.clone(), (0..width).map(Some).collect()));
    };
    let mut field_targets = vec![None; width];
    let mut sources = Vec::with_capacity(names.len());
    for name in names {
        let source =
            resolved.schema().fields().iter().position(|f| f.name() == name).ok_or_else(|| {
                let (column, header_offset) = (name.clone(), header_offset.clone());
                Error::UnknownProjectionColumn { header_offset, column }
            })?;
        field_targets[source] = Some(sources.len());
        sources.push(source);
    }
    let projected = schema_of(sources.iter().map(|&i| resolved.columns()[i].clone()).collect());
    Ok((projected, field_targets))
}

/// The plan and the sub-streams' segments for replaying a table's blocks
/// ([`plan_replay`]).
pub(in crate::stream) struct PlannedReplay {
    pub(in crate::stream) plan: Arc<ReplayPlan>,
    /// The blocks cut into sub-streams ([`plan_partitions`]).
    pub(in crate::stream) groups: Vec<Vec<Segment>>,
    /// What every sub-stream carries ([`TableStream::plan_notes`](crate::stream::table::TableStream::plan_notes)).
    pub(in crate::stream) plan_notes: Vec<PlanNote>,
    /// Each block's advice, in file order, as the cut was made by.
    pub(in crate::stream) advice: Vec<Partitioning>,
}

/// The plan and the sub-streams' segments for replaying `matches`: what
/// [`Table::plan`](crate::Table::plan) plans.
#[allow(clippy::too_many_arguments)]
pub(in crate::stream) fn plan_replay(
    file: (&Arc<dyn ByteRangeSource>, &Holdings),
    archive: Option<&Archive>,
    database: Option<String>,
    table: &str,
    matches: &[Block],
    metadata: Option<Arc<DumpMetadata>>,
    read: ReadOptions,
    query_options: QueryOptions,
    parallelism: Parallelism,
) -> Result<PlannedReplay> {
    let mut plan = ReplayPlan::new(
        file,
        archive,
        read,
        query_options,
        parallelism,
        database,
        table,
        matches,
        metadata,
    )?;
    // What an instrumented binary reports of the plan (`long-line-resident`'s
    // legs read it there rather than restating it).
    #[cfg(feature = "introspect")]
    pgdt_core::internal::factor_planned(plan.factor().map(Factor::parts));
    let (groups, mut plan_notes, span, advice) = plan_partitions(
        &plan.sources,
        matches,
        &plan.kept,
        plan.run.parallelism(),
        plan.query_options.max_source_span,
        plan.read.chunk(),
    );
    // **The span the plan was solved against is the span the batches use**, or
    // the charge bounds nothing (`docs/design/decisions.md`, "D84"). It is
    // outside the resume fingerprint, being a batching knob
    // (`docs/design/decisions.md`, "D49"), so writing it back moves no token.
    plan.query_options.max_source_span = span;
    plan_notes.extend(plan.notes());
    Ok(PlannedReplay { plan: Arc::new(plan), groups, plan_notes, advice })
}

#[cfg(test)]
mod tests;
