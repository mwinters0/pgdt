//! A partitioned replay of one [`Table`](crate::Table) — the whole table in
//! file order, a serial resume, and its partitions under one dynamic
//! filter.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_stream::try_stream;
use futures::StreamExt;
use tokio::sync::OnceCell;

use pgdt_codec::ResolvedSchema;
use pgdt_core::{Error, Result};
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::SourceWatch;
use pgdt_io::{Arrangement, ByteRangeSource, Holdings, Ledger, Partitioning};
use pgdt_model::{Archive, Block, BlockId, BlockRecord, DumpMetadata, Sortedness, TableName};

use super::merge;
use super::note::PlanNote;
use super::replay::dynamic::{Cut, DynamicBlock, DynamicFilter, DynamicRead, RowEvaluation};
use super::replay::partition::cut_blocks;
use super::replay::plan::{HeldLine, PlannedReplay, ReplayPlan, held_line, plan_replay};
use super::replay::replay;
use super::replay::segment::Segment;
use super::resume::{ResumeToken, query_fingerprint};
use super::table::{Settled, StreamShared, TableStream};
use crate::options::QueryOptions;
use crate::summary::partition_orders;

/// A partitioned replay of one [`Table`](crate::Table), planned once
/// ([`Table::plan`](crate::Table::plan)) and streamed per partition, for an
/// embedder that schedules partitions itself and runs them in any order, or
/// more than once (`docs/design/decisions.md`, "D90"), or as one stream in
/// file order ([`Self::in_file_order`]).
///
/// **The mapping pass is over before it exists**: no cache is loaded or
/// written and no byte is scanned for structure, the table's blocks being
/// every block of it a complete map holds, or a cold query's pass settled
/// ([`Table::settle`](crate::Table::settle)).
///
/// The cut is made where the source said it was willing to be cut
/// ([`ByteRangeSource::partitions`]) and no finer than the parallelism of
/// the arrangement it was planned under allows; **what N sub-streams cost
/// resident is N times one, beside a pool term they share**,
/// N solved against what the source charges concurrent readers
/// (`Partitioning::worker_memory`, a shared pool term included) plus, on a
/// source retaining by chunk alone, what a sub-stream's in-flight batch pins
/// (`QueryOptions::max_source_span`) — see `plan_partitions`
/// (`docs/design/decisions.md`, "D4").
///
/// **It owns its source**, so its sub-streams outlive the call that planned
/// them — `'static`, which is what a scheduler holding a plan across tasks
/// needs. Its watch is the dump's: its baseline is what each sub-stream
/// checks the source against when it ends, taken by the open the map was
/// loaded or built under and shared across every replay of that map.
///
/// **It shares each matched block's statistics with the dump's map**,
/// whether or not the query uses them, for a [`DynamicFilter`] to be read against as its
/// sub-streams run ([`Self::under`]): nothing is copied, so they cost
/// nothing the map does not while the dump is held, and a plan kept after
/// the dump is dropped keeps them. Keeping none until a filter arrives would
/// free nothing: the [`Table`](crate::Table) still holds them, and the
/// provider bills its dump whole.
///
/// **Its sub-streams progress while their caller polls or drops each one
/// it holds**, the ordinary `Stream` contract — a task per partition, as
/// DataFusion's `CoalescePartitionsExec` runs them, or a re-poll on wake. A
/// sub-stream holding a line past its chunk term draws on the ledger of the
/// arrangement it was planned under ([`Table::plan`](crate::Table::plan)): its
/// bytes and what the query's batch decodes beside them, its query's one
/// factor, until the batch holding its row is emitted, a line given up read
/// again from its start (`docs/design/decisions.md`, "D157", "D159"); where an earlier line cannot be admitted it is
/// asked to give its line up, and hears that only when next polled, so one
/// left unpolled mid-line keeps its draw and an earlier line waits on it.
/// Where a line alone passes the room, the sub-streams reading later in the
/// file are asked to park, each parking at its next read with the rows of
/// its batch, their views re-owned, emitting nothing for it, and holding no
/// read, until the lines and statistics past the room fall; one hears that
/// only when polled, and the line waits on it only while it reads (`docs/design/decisions.md`, "D163"). **One left unpolled
/// at a batch it yielded draws nothing and is asked nothing**: each returns
/// its draw and stands aside before it yields, so a caller holding back a
/// stream whose batch it has, as a merge in file order does
/// ([`Self::in_file_order`]), stalls no line (`docs/design/decisions.md`,
/// "D159"); what it holds there — the read it yielded inside, and its share
/// of the source's pools — stays beside a line admitted past the room
/// without its park.
///
/// The contract is the caller's polling, not a ledger reaching past it:
/// owning each held buffer to drop it under a suspended holder frees memory
/// the stream is mid-way through using, and driving the sub-streams in tasks
/// of the replay's own is threads by surprise (`docs/design/decisions.md`,
/// "D1").
pub struct TablePartitions {
    source: Arc<dyn ByteRangeSource>,
    watch: Arc<SourceWatch>,
    plan: Arc<ReplayPlan>,
    /// The planned cut: each sub-stream's segments, over the row groups the
    /// static filter keeps.
    groups: Arc<Vec<Vec<Segment>>>,
    plan_notes: Vec<PlanNote>,
    orders: Vec<Sortedness>,
    table: TableName,
    /// Every matched block's record, which a dynamic filter's read of a
    /// block takes ([`DynamicRead`]): the map's own, shared.
    records: Arc<BTreeMap<BlockId, Arc<BlockRecord>>>,
    /// Every matched block in file order, its record shared with the map, and
    /// the advice the planned cut was made by: what a dynamic filter's cut is
    /// made from again ([`Self::cut_under`]).
    matches: Vec<Block>,
    advice: Vec<Partitioning>,
    /// What each sub-stream's held line draws on: its arrangement's.
    ledger: Ledger,
}

impl TablePartitions {
    /// Plan the replay of `table` over `blocks`, every block of it in a
    /// complete map of `source`, `archive` that map's where it is one, against
    /// `metadata`, the dump's DDL: its
    /// columns, every block resolved, statistics consulted, and the blocks
    /// cut into as many partitions as `arrangement`'s parallelism and the
    /// source's own advice allow, each drawing on its ledger. A request
    /// [`QueryOptions::validate`] refuses is refused here, and so is a source
    /// `watch` cannot check during a read, where the replay's reads are
    /// planned ([`SourceWatch::require_checkable`]), and a read whose longest
    /// line passes its ledger's floor, one reader being unable to hold it
    /// (`docs/design/decisions.md`, "D161").
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        (source, holdings): (Arc<dyn ByteRangeSource>, &Holdings),
        archive: Option<&Archive>,
        watch: Arc<SourceWatch>,
        metadata: Option<Arc<DumpMetadata>>,
        table: &TableName,
        blocks: &[Block],
        read: ReadOptions,
        query_options: QueryOptions,
        arrangement: &Arrangement,
    ) -> Result<Self> {
        query_options.validate()?;
        watch.require_checkable(source.as_ref())?;
        let PlannedReplay { plan, groups, plan_notes, advice } = plan_replay(
            (&source, holdings),
            archive,
            table.database.clone(),
            &table.qualified_name(),
            blocks,
            metadata,
            read,
            query_options,
            arrangement.parallelism(),
        )?;
        if arrangement.ledger().floor().is_some() {
            let database = plan.database.as_deref();
            let chunk = plan.read.chunk();
            let metadata = plan.metadata.as_deref();
            let held =
                held_line(&plan.blocks, blocks, &plan.query_options, metadata, database, chunk);
            if let Some(HeldLine { offset, charge, holding }) = held {
                arrangement.ledger().check(offset, charge, || holding)?;
            }
        }
        let resolved = plan.schema.clone();
        let reading = plan.query_options.statistics_view();
        let orders = partition_orders(
            blocks,
            plan.metadata.as_deref(),
            plan.database.as_deref(),
            &resolved,
            &block_runs(&groups),
            reading,
        );
        let matches = blocks.to_vec();
        let records =
            matches.iter().map(|block| (block.address.id(), Arc::clone(&block.record))).collect();
        Ok(Self {
            source,
            watch,
            plan,
            groups: Arc::new(groups),
            plan_notes,
            orders,
            table: table.clone(),
            records: Arc::new(records),
            matches,
            advice,
            ledger: arrangement.ledger().clone(),
        })
    }

    /// This plan, reporting `schema` — a plan over no block, of a table read
    /// alone that holds none of its own, keeping the schema its descendants'
    /// blocks settle (`docs/design/decisions.md`, "D132").
    pub(crate) fn reporting(mut self, schema: ResolvedSchema) -> Self {
        debug_assert!(self.matches.is_empty(), "a plan reading blocks reports their schema");
        Arc::make_mut(&mut self.plan).schema = schema;
        self
    }

    /// This plan, raising `notes` ahead of its own — what the table's read
    /// hears of TimescaleDB's catalog, settled with the table rather than the
    /// plan (`docs/design/decisions.md`, "D135") — on every stream of it, a
    /// resumed one included.
    pub(crate) fn noting(mut self, notes: &[PlanNote]) -> Self {
        if !notes.is_empty() {
            Arc::make_mut(&mut self.plan).table_notes = notes.to_vec();
            self.plan_notes.splice(0..0, notes.iter().cloned());
        }
        self
    }

    /// How many sub-streams the plan cut: at least one, and never more than
    /// the parallelism it was planned under allows.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// Always `false`: a plan holds at least one partition, the degenerate one
    /// of a table with no blocks included.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The schema every sub-stream's batches carry, known before any is read.
    pub fn resolved_schema(&self) -> ResolvedSchema {
        self.plan.schema.clone()
    }

    /// What the plan settled before any row is read ([`TableStream::plan_notes`]).
    pub fn plan_notes(&self) -> &[PlanNote] {
        &self.plan_notes
    }

    /// **Never fewer rows than the plan's partitions emit together**, settled
    /// with the plan and reading nothing: the rows of every row group the
    /// filter's pruning kept ([`pgdt_model::RowGroup::rows`]), plus
    /// every row of each block it did not consult — one without statistics,
    /// or a query that turned them off or whose filter reads no field. It is
    /// a bound and not a count, since a kept group's rows may fail the filter
    /// and a block sorted past its bound stops early; with no filter it is
    /// the table's rows.
    pub fn kept_rows(&self) -> u64 {
        self.plan.kept_rows
    }

    /// **Never fewer text bytes than the plan's partitions emit of each
    /// field together**, parallel to [`Self::resolved_schema`]'s fields where
    /// the plan holds a block, empty where it holds none, and
    /// settled as [`Self::kept_rows`] is: each field's values' text bytes over
    /// the groups pruning kept and every group of a block it did not consult
    /// ([`pgdt_model::ColumnStatistics::value_bytes`]). `None` for a
    /// field some block's statistics did not count.
    pub fn kept_value_bytes(&self) -> &[Option<u64>] {
        &self.plan.kept_value_bytes
    }

    /// **The order every partition emits each column in**, parallel to
    /// [`Self::resolved_schema`]'s fields where the plan holds a block: `Ascending` or `Descending` where
    /// the map's statistics prove that each partition's rows come out in that
    /// order under Arrow's comparator, with no NULL among them, and
    /// `Unsorted` wherever they do not — which says nothing about the rows,
    /// only about the proof. Settled with the plan, reading nothing
    /// (`summary::partition_orders`).
    pub fn orders(&self) -> &[Sortedness] {
        &self.orders
    }

    /// A fresh stream over partition `partition`, cutting batches at
    /// `max_rows` rows — the one batching knob a scheduler states only when it
    /// runs the partition, and outside the plan it was cut under. Each call
    /// starts the partition from its beginning; a partition past [`Self::len`] is an empty stream.
    pub fn stream(&self, partition: usize, max_rows: usize) -> TableStream<'static> {
        self.sub_stream(partition, max_rows, None)
    }

    /// **The whole table in file order, as one stream**: every partition
    /// polled in the first round and after it only the one just emitted from
    /// (`KD57`), cutting batches at `max_rows` rows, and merged on each
    /// batch's source offset, so it yields exactly the rows and the order a
    /// serial replay does, holding at most one batch per partition
    /// ([`TableStream::batch_position`]). A failure is the lowest-indexed
    /// failing partition's, raised after every row before it
    /// (`docs/design/decisions.md`, "D52").
    ///
    /// Its schema and comparison notes are the plan's, held before the first
    /// poll; its early stops and dynamic-filter counts are its partitions'
    /// together, a block read by two counted once. **Its resume token is the
    /// whole table's**, which [`Self::resume`] takes, where a partition's
    /// resumes nothing (`docs/design/decisions.md`, "D51").
    pub fn in_file_order(&self, max_rows: usize) -> TableStream<'static> {
        let streams = (0..self.len()).map(|partition| self.stream(partition, max_rows)).collect();
        let fingerprint = self.whole_fingerprint();
        let shared = StreamShared::new(ResumeToken::start(fingerprint));
        let settled = self.settled(self.plan_notes.clone());
        merge::in_file_order(streams, shared, settled, fingerprint)
    }

    /// The table in file order from just past where `token`'s stream stopped,
    /// **serially**, cutting batches at `max_rows` rows: one stream over the
    /// rest of the plan's segments, whatever cut it was planned under, its
    /// own tokens resuming as [`Self::in_file_order`]'s do. Nothing is mapped,
    /// loaded or saved (`docs/design/decisions.md`, "D49"). Serial because a
    /// re-cut would need a piece starting inside a block at the token's
    /// in-copy state (`docs/design/decisions.md`, "D51").
    ///
    /// Refused, [`Error::ResumeQueryMismatch`](pgdt_core::Error::ResumeQueryMismatch),
    /// for a token another query produced — another table, filter,
    /// projection, schema mode, semantics, unrepresentable mode or
    /// inheritance — or one
    /// partition's ([`Self::stream`]), which knows nothing of the range it
    /// was confined to.
    pub fn resume(&self, token: ResumeToken, max_rows: usize) -> Result<TableStream<'static>> {
        let fingerprint = self.whole_fingerprint();
        if token.query_fingerprint != fingerprint {
            return Err(Error::ResumeQueryMismatch);
        }
        let plan = Arc::clone(&self.plan);
        let segments: Vec<Segment> = self
            .matches
            .iter()
            .filter(|block| block.address.header().at(block.address.end_offset) > token.offset)
            .flat_map(|block| {
                let segments = plan.segments(block).into_iter();
                segments.filter_map(|segment| segment.resumed_at(block, &token.offset))
            })
            .collect();
        // The plan's own notes, not the cut's: one stream reads them.
        let settled = self.settled(plan.notes().collect());
        let shared = StreamShared::new(token.clone());
        let shared_for_stream = shared.clone();
        let (source, watch) = (Arc::clone(&self.source), Arc::clone(&self.watch));
        let ledger = self.ledger.clone();
        let inner = try_stream! {
            let mut rows = Box::pin(replay(
                plan,
                ledger,
                max_rows,
                segments,
                shared_for_stream,
                Some(token),
                fingerprint,
                None,
            ));
            while let Some(batch) = rows.next().await {
                yield watch.attribute(source.as_ref(), batch).await?;
            }
            drop(rows);
            watch.finish(source.as_ref()).await?;
        };
        Ok(shared.into_stream(Box::pin(inner), settled))
    }

    /// The stamp of a stream over the whole table under this plan's query,
    /// as no partition's is ([`query_fingerprint`]).
    fn whole_fingerprint(&self) -> u64 {
        query_fingerprint(&self.table, &self.plan.query_options, None)
    }

    /// What every stream of this plan holds before its first poll: the
    /// plan's schema and its first block's comparison notes, whichever
    /// table's DDL resolved it ([`ReplayPlan::new`]), where the plan reads a
    /// block, the empty schema and none where it reads none; and
    /// `plan_notes`.
    fn settled(&self, plan_notes: Vec<PlanNote>) -> Settled {
        let (schema, comparison_notes) = match self.plan.blocks.values().next() {
            Some(planned) => (self.plan.schema.clone(), planned.notes.clone()),
            None => (ResolvedSchema::default(), Vec::new()),
        };
        Settled { schema, comparison_notes, plan_notes }
    }

    /// These partitions under `filter`, which each of their sub-streams reads
    /// as it runs, against the statistics the plan holds, evaluating each row
    /// against it as `evaluation` says, and whose state when the first of
    /// them is polled decides their byte cut ([`DynamicPartitions`]). Where
    /// the plan does not use statistics it skips no group, and still drops
    /// each row a state rejects where it evaluates rows.
    pub fn under(
        self: &Arc<Self>,
        filter: Arc<dyn DynamicFilter>,
        evaluation: RowEvaluation,
    ) -> DynamicPartitions {
        DynamicPartitions {
            partitions: Arc::clone(self),
            filter,
            evaluation,
            cut: Arc::new(OnceCell::new()),
        }
    }

    /// The cut a [`DynamicPartitions`] makes at its first poll: the matched
    /// blocks cut again into at most [`Self::len`] sub-streams over the row groups the
    /// static filter and `filter`'s state now both keep, beside how many of
    /// the groups the static filter kept that state rules out.
    ///
    /// **The planned cut stands, ruling nothing out,** where the state rules
    /// out no group — a TopK's or an aggregate's, the empty conjunction until
    /// the scan streams — and where the new cut would lose an order
    /// [`Self::orders`] declared ([`Self::keeps_orders`]).
    fn cut_under(&self, filter: &dyn DynamicFilter) -> Cut {
        let (generation, state) = filter.current();
        let semantics = self.plan.query_options.semantics;
        let mut kept = self.plan.kept.clone();
        let (mut ruled_out, mut verdicts) = (0, BTreeMap::new());
        let use_statistics = self.plan.query_options.use_statistics;
        for block in &self.matches {
            if !use_statistics || block.record.statistics.is_none() {
                continue;
            }
            let (header, address, record) = (&block.header, &block.address, &block.record);
            let at = (header, address);
            let Some(mut dynamic) = DynamicBlock::new(at, record, &self.plan) else {
                continue;
            };
            dynamic.read(generation, &state, semantics, RowEvaluation::Off);
            let Some(pruning) = dynamic.pruning.as_mut() else { continue };
            let id = block.address.id();
            let within = self.plan.kept.get(&id).map(Vec::as_slice);
            let (runs, out) = pruning.kept_within(within);
            verdicts.insert(id.clone(), pruning.verdicts().to_vec());
            if out > 0 {
                ruled_out += out;
                kept.insert(id, runs);
            }
        }
        let cut = (ruled_out > 0)
            .then(|| cut_blocks(&self.matches, &kept, &self.advice, self.groups.len()))
            .filter(|groups| self.keeps_orders(groups));
        let (groups, ruled_out) = match cut {
            Some(groups) => (Arc::new(groups), ruled_out),
            None => (Arc::clone(&self.groups), 0),
        };
        Cut { groups, ruled_out: AtomicU64::new(ruled_out), generation, verdicts }
    }

    /// Whether every sub-stream of `groups` is proved to emit each column
    /// [`Self::orders`] declares ordered in that order — which the planned
    /// cut was, and the caller planned on. **A cut made again can lose it
    /// only across a block boundary**, where it puts two blocks in one
    /// sub-stream that the planned cut kept apart, and nothing proves the
    /// later one's rows follow the earlier one's.
    ///
    /// Deficiency register: `deficiency: KD53` — where it would, the planned
    /// cut stands whole, so a selective join into a table of several blocks
    /// declared in order is read balanced over what its static filter keeps,
    /// not over what the join's filter does. A cut breaking at every block
    /// boundary nothing proves, and balanced between them, would keep both.
    /// **(c) unowned**; promoted by such a table's probe side seen unbalanced.
    fn keeps_orders(&self, groups: &[Vec<Segment>]) -> bool {
        if self.orders.iter().all(|order| *order == Sortedness::Unsorted) {
            return true;
        }
        let (metadata, database) = (self.plan.metadata.as_deref(), self.plan.database.as_deref());
        let resolved = self.resolved_schema();
        let reading = self.plan.query_options.statistics_view();
        let runs = block_runs(groups);
        let proved = partition_orders(&self.matches, metadata, database, &resolved, &runs, reading);
        self.orders
            .iter()
            .zip(&proved)
            .all(|(declared, proved)| *declared == Sortedness::Unsorted || declared == proved)
    }

    /// Partition `partition`'s stream, cutting batches at `max_rows` rows,
    /// over the planned cut — or under `dynamic`, over the cut it makes when
    /// the first of its sub-streams is polled, the groups that cut ruled out
    /// counted as this stream's where it is the first to take it
    /// ([`TableStream::dynamic_filter_pruned_groups`]), and its filter read
    /// as the stream runs, against the statistics the plan holds.
    fn sub_stream(
        &self,
        partition: usize,
        max_rows: usize,
        dynamic: Option<DynamicPartitions>,
    ) -> TableStream<'static> {
        let plan = Arc::clone(&self.plan);
        let fingerprint = query_fingerprint(
            &self.table,
            &plan.query_options,
            Some((partition, self.groups.len())),
        );
        let shared = StreamShared::new(ResumeToken::start(fingerprint));
        let settled = self.settled(self.plan_notes.clone());
        let planned = Arc::clone(&self.groups);
        let records = Arc::clone(&self.records);
        let shared_for_stream = shared.clone();
        let source = Arc::clone(&self.source);
        let watch = Arc::clone(&self.watch);
        let ledger = self.ledger.clone();
        let inner = try_stream! {
            let (groups, dynamic) = match dynamic {
                None => (planned, None),
                Some(under) => {
                    let cut = under.cut().await;
                    let pruned = Arc::clone(&shared_for_stream.dynamic_pruned);
                    pruned.fetch_add(cut.ruled_out.swap(0, Ordering::Relaxed), Ordering::Relaxed);
                    let groups = Arc::clone(&cut.groups);
                    let (filter, evaluation) = (under.filter, under.evaluation);
                    let rows = Arc::clone(&shared_for_stream.dynamic_rows);
                    let read = DynamicRead::new(filter, evaluation, records, cut, pruned, rows);
                    (groups, Some(read))
                }
            };
            let segments = groups.get(partition).cloned().unwrap_or_default();
            let mut rows = Box::pin(replay(
                plan,
                ledger,
                max_rows,
                segments,
                shared_for_stream,
                None,
                fingerprint,
                dynamic,
            ));
            while let Some(batch) = rows.next().await {
                yield watch.attribute(source.as_ref(), batch).await?;
            }
            drop(rows);
            watch.finish(source.as_ref()).await?;
        };
        shared.into_stream(Box::pin(inner), settled)
    }
}

/// Each sub-stream's blocks, in the order it reads them.
fn block_runs(groups: &[Vec<Segment>]) -> Vec<Vec<BlockId>> {
    groups
        .iter()
        .map(|segments| segments.iter().map(|segment| segment.address.id()).collect())
        .collect()
}

/// A plan's partitions under one [`DynamicFilter`]
/// ([`TablePartitions::under`]): each sub-stream streamed from it skips the
/// row groups the filter's state rules out as the replay reaches them, ends a
/// block sorted past a bound the state requires, and under
/// [`RowEvaluation::On`] drops each row of the rest the state rejects before
/// decoding it.
///
/// **Their byte cut is made once, when the first of them is polled**, over
/// the row groups the plan's static filter and the filter's state at that
/// moment both keep, so they are byte-balanced over what they read rather
/// than over what the plan kept (`docs/design/decisions.md`, "D51"): a hash
/// join's filter is complete by its probe side's first poll. The count stays
/// the plan's, which the caller planned on, so a sub-stream the new cut
/// leaves nothing to is empty; and the planned cut stands where the state
/// then rules out no group, or where the new cut would put two blocks in one
/// sub-stream that nothing proves in an order [`TablePartitions::orders`]
/// declared. The groups the cut rules out are counted by the first sub-stream
/// to take it.
///
/// Why one handle, and the cut at the first poll: `docs/design/decisions.md`,
/// "D95".
///
/// **The cut lasts as long as the handle, not one run**: a sub-stream
/// streamed again takes the cut already made, which the filter's contract
/// allows — a replay may drop any row a state it read rejects — so a caller
/// whose filter's producer has started over hands it to
/// [`TablePartitions::under`] again.
#[derive(Clone)]
pub struct DynamicPartitions {
    partitions: Arc<TablePartitions>,
    filter: Arc<dyn DynamicFilter>,
    evaluation: RowEvaluation,
    cut: Arc<OnceCell<Arc<Cut>>>,
}

impl DynamicPartitions {
    /// A fresh stream over partition `partition`, as
    /// [`TablePartitions::stream`] makes one, reading the filter as it runs.
    pub fn stream(&self, partition: usize, max_rows: usize) -> TableStream<'static> {
        self.partitions.sub_stream(partition, max_rows, Some(self.clone()))
    }

    /// The cut, made by the first caller.
    async fn cut(&self) -> Arc<Cut> {
        let made = self
            .cut
            .get_or_init(|| async { Arc::new(self.partitions.cut_under(self.filter.as_ref())) });
        Arc::clone(made.await)
    }
}
