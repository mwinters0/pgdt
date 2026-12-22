//! The pruning consumer: a query skips the row groups whose statistics prove
//! no row satisfies its filter, and stops reading a block sorted past the
//! filter's bound (`QueryOptions::use_statistics`).
//!
//! **A pruned query returns exactly what the same query returns unpruned**,
//! checked over every fixture with generated filters — the phase's
//! correctness check. That skipping and stopping actually happen is pinned
//! apart from it, by filters whose skip is known from the `statistics`
//! fixture's shapes (`pgdt-mapping`'s `tests/statistics_fixture.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::RecordBatch;
use arrow::compute::concat_batches;
use futures::StreamExt;
use pgdt_codec::UnrepresentableMode;
use pgdt_codec::compare::ComparisonSemantics;
use pgdt_dump::cache::{self, CacheMode, CacheStatus, LoadedCache};
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_io::{ByteRangeSource, LocalFileSource, Parallelism};
use pgdt_mapping::map_file;
use pgdt_mapping::statistics::{RowGroupSize, StatisticsRequest, StatisticsSizing};
use pgdt_model::{
    Block, BlockId, Bounds, BoundsSet, ColumnStatistics, DumpIndex, Finding, StatisticsView,
};
use pgdt_query::{
    EarlyStop, Expr, PlanNote, PlanNoteKind, Predicate, PredicateOp, QueryOptions, TablePartitions,
};

mod common;
use common::{
    Cold, VERSIONS, all_fixtures, fixture_seed, parsed_copy, per_fixture, statistics_fixture,
    types_fixture,
};
use pgdt_fixtures::{arranged, arranged_as};
use pgdt_model::PostgresInvalidValues;
use tokio_util::sync::CancellationToken;

/// Each group's bounds in `column`'s stored set `set`, over the values its
/// type holds: what gathering stored, read through the view that reads it as
/// stored.
fn stored_bounds(column: &ColumnStatistics, set: BoundsSet) -> Vec<Option<&Bounds>> {
    let groups = column.listed_groups(set).expect("the set was kept");
    (0..groups).map(|g| column.group_bounds(set, StatisticsView::Representable, g)).collect()
}

/// The group size the generated check gathers at: tens of bytes, where the
/// shipped mebibyte makes every fixture block one group and pruning has
/// nothing to skip.
const TINY_GROUP: u64 = 32;

/// Random trees per table, each run pruned and unpruned, serially and split.
const TREES_PER_TABLE: usize = 24;

/// Random trees per table under DataFusion's semantics
/// (`ComparisonSemantics::DataFusion`), over the terms that resolve there.
const ARROW_TREES_PER_TABLE: usize = 8;

/// Literals drawn for each operator over each column.
const LITERALS_PER_OPERATOR: usize = 2;

/// The sub-streams the split legs ask for.
const SPLIT_JOBS: usize = 3;

/// SplitMix64, seeded, so a failing filter is the same filter on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// `dump` mapped into a cache beside a private copy of it, gathering every
/// statistic at `group_size` — what a query then reads its statistics from —
/// but for a column holding a field PostgreSQL refuses, which a data-level
/// parse fails on (`common::sweep_request`).
async fn gathered(dump: &Path, group_size: u64) -> (tempfile::TempDir, PathBuf, DumpIndex) {
    let dir = tempfile::tempdir().unwrap();
    let request = StatisticsRequest {
        selection: common::sweep_request(dump).selection,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(group_size).unwrap()),
    };
    let copy = parsed_copy(dump, dir.path(), &request).await;
    let path = cache::colocated_path(&copy);
    let CacheStatus::Loaded(LoadedCache {
        index, extent: pgdt_io::Extent::Exact(total_size), ..
    }) = pgdt_dump::internal::load_offline(&path).await.unwrap()
    else {
        panic!("the parse left a complete cache")
    };
    assert!(index.is_complete(total_size));
    (dir, copy, index)
}

/// One query's answer: every row in file order as one batch (`None` for no
/// row), the plan's notes, the schema, and every sub-stream's early stops
/// once drained, in file order — or the error, as text.
type Answer = Result<(Option<RecordBatch>, Vec<PlanNote>, Resolved, Vec<EarlyStop>), String>;

/// What the first sub-stream says of the schema once drained — what `pgdt
/// query` announces.
type Resolved = (pgdt_codec::ResolvedSchema, Vec<pgdt_query::ComparisonNote>);

/// One query as far as it got: its rows and schema or its error, beside the
/// plan's notes and the early stops its sub-streams reached — which say,
/// whichever it ended in, whether it left a row unread.
struct Attempt {
    outcome: Result<(Option<RecordBatch>, Resolved), String>,
    notes: Vec<PlanNote>,
    stops: Vec<EarlyStop>,
}

/// A query's options beside the parallelism its replay is cut under — the
/// serial path, from options alone.
#[derive(Debug, Clone)]
struct Query {
    options: QueryOptions,
    replay: Parallelism,
}

impl From<QueryOptions> for Query {
    fn from(options: QueryOptions) -> Self {
        Self { options, replay: Parallelism::default() }
    }
}

/// The plan of a cold query of `table` — in `database`, where one is named —
/// in `source`, opened through the cache at `cache` and read with `scan`,
/// under `query`; `None` where the dump holds no such table.
async fn planned(
    source: Arc<dyn ByteRangeSource>,
    cache: &Path,
    database: Option<&str>,
    table: &str,
    scan: ScanOptions,
    query: impl Into<Query>,
) -> pgdt_core::Result<Option<TablePartitions>> {
    let Query { options, replay } = query.into();
    let cache = CacheMode::enabled(cache.to_path_buf());
    let database = database.map(str::to_owned);
    let cold = Cold { scan, cache, database, replay, ..Cold::default() };
    cold.plan(source, table, options).await
}

/// `query` against `table`, its partitions drained in the order the plan
/// cut them, which is file order (`docs/design/decisions.md`, "D51"), up to
/// the first error.
async fn attempt(dump: &Path, cache: &Path, table: &str, query: impl Into<Query>) -> Attempt {
    attempt_in(dump, cache, None, table, query).await
}

/// [`attempt`], of `table` in `database` where one is named.
async fn attempt_in(
    dump: &Path,
    cache: &Path,
    database: Option<&str>,
    table: &str,
    query: impl Into<Query>,
) -> Attempt {
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(dump).unwrap());
    let plan = planned(source, cache, database, table, ScanOptions::default(), query).await;
    let plan = match plan {
        Ok(Some(plan)) => plan,
        Ok(None) => {
            let outcome = Ok((None, Default::default()));
            return Attempt { outcome, notes: Vec::new(), stops: Vec::new() };
        }
        Err(e) => {
            return Attempt { outcome: Err(e.to_string()), notes: Vec::new(), stops: Vec::new() };
        }
    };
    let mut streams: Vec<_> = (0..plan.len()).map(|i| plan.stream(i, 8192)).collect();
    let notes = plan.plan_notes().to_vec();
    let (mut batches, mut failure) = (Vec::new(), None);
    'drain: for stream in &mut *streams {
        while let Some(batch) = stream.next().await {
            match batch {
                Ok(batch) => batches.push(batch),
                Err(e) => {
                    failure = Some(e.to_string());
                    break 'drain;
                }
            }
        }
    }
    let stops = streams.iter().flat_map(|stream| stream.early_stops()).collect();
    let outcome = match failure {
        Some(e) => Err(e),
        None => {
            let rows =
                batches.first().map(|first| concat_batches(&first.schema(), &batches).unwrap());
            Ok((rows, (streams[0].resolved_schema(), streams[0].comparison_notes())))
        }
    };
    Attempt { outcome, notes, stops }
}

/// [`attempt`], its notes and stops kept only where it answers.
async fn answer(dump: &Path, cache: &Path, table: &str, query: impl Into<Query>) -> Answer {
    answer_in(dump, cache, None, table, query).await
}

/// [`answer`], of `table` in `database` where one is named.
async fn answer_in(
    dump: &Path,
    cache: &Path,
    database: Option<&str>,
    table: &str,
    query: impl Into<Query>,
) -> Answer {
    let Attempt { outcome, notes, stops } = attempt_in(dump, cache, database, table, query).await;
    outcome.map(|(rows, resolved)| (rows, notes, resolved, stops))
}

/// Per block, what `stops` — gathered over sub-streams — left unread, a block
/// whose stop fired in no sub-stream mapping to `None`.
fn unread_per_block(stops: &[EarlyStop]) -> BTreeMap<BlockId, Option<u64>> {
    let mut out = BTreeMap::new();
    for stop in stops {
        let entry: &mut Option<u64> = out.entry(stop.block.clone()).or_default();
        if let Some(bytes) = stop.unread_bytes {
            *entry.get_or_insert(0) += bytes;
        }
    }
    out
}

fn pruned(notes: &[PlanNote]) -> Option<(u64, u64, u64, u64)> {
    notes.iter().find_map(|note| match note.kind {
        PlanNoteKind::StatisticsPruned { skipped_groups, groups, skipped_bytes, bytes } => {
            Some((skipped_groups, groups, skipped_bytes, bytes))
        }
        _ => None,
    })
}

/// `column <op> value`, `op` the comparing variant's constructor.
fn term(column: &str, op: Comparing, value: &str) -> Predicate {
    Predicate { column: column.to_string(), op: op(value.to_string()) }
}

/// A comparing operator before its value: the [`PredicateOp`] variant, as the
/// constructor taking the value.
type Comparing = fn(String) -> PredicateOp;

/// `filter` read with statistics or without, its replay cut for `jobs`.
fn with(filter: Expr, use_statistics: bool, jobs: usize) -> Query {
    Query {
        options: QueryOptions { filter, use_statistics, ..QueryOptions::default() },
        replay: Parallelism::workers(jobs, 1 << 30),
    }
}

/// `query` with its options changed by `change`.
fn changed(query: Query, change: impl FnOnce(QueryOptions) -> QueryOptions) -> Query {
    Query { options: change(query.options), ..query }
}

/// The literals a column's terms compare against: its stored bounds and
/// dictionary entries, a neighbour on each side of each, and the committed
/// comparison oracle's values for its declared type
/// (`docs/design/decisions.md`, "D71").
fn literals(
    blocks: &[&Block],
    column: usize,
    oracle: &BTreeMap<String, Vec<String>>,
    rng: &mut Rng,
) -> Vec<String> {
    let mut stored = BTreeSet::new();
    let mut declared = None;
    for block in blocks {
        let Some(statistics) = block.record.statistics.as_deref() else { continue };
        let Some(Some(column)) = statistics.columns.get(column) else { continue };
        declared = declared.or(column.declared_type.clone());
        if column.listed_groups(BoundsSet::Primary).is_some() {
            let present: Vec<_> =
                stored_bounds(column, BoundsSet::Primary).into_iter().flatten().collect();
            for _ in 0..present.len().min(3) {
                let group = present[rng.below(present.len())];
                stored.insert(group.min.clone());
                stored.insert(group.max.clone());
            }
        }
        if let Some(dictionary) = &column.dictionary {
            for _ in 0..dictionary.entries.len().min(3) {
                stored.insert(dictionary.entries[rng.below(dictionary.entries.len())].clone());
            }
        }
    }
    let mut out = BTreeSet::new();
    for value in stored {
        if let Ok(n) = value.parse::<i64>() {
            out.extend(
                [n.checked_sub(1), n.checked_add(1)].into_iter().flatten().map(|n| n.to_string()),
            );
        }
        // A spelling just above, and one just below: `1.5` → `1.50` is the
        // same number, `abc` → `abc0` the next text.
        out.insert(format!("{value}0"));
        let mut shorter = value.clone();
        if shorter.pop().is_some() && !shorter.is_empty() {
            out.insert(shorter);
        }
        out.insert(value);
    }
    if let Some(values) = declared.as_ref().and_then(|d| oracle.get(d)) {
        out.extend(values.iter().cloned());
    }
    out.into_iter().collect()
}

/// Each major's oracle literals, by declared type: the `*_out` text of every
/// value the server accepted.
fn oracle_literals(version: &str) -> BTreeMap<String, Vec<String>> {
    let path = common::fixtures_root().join(version).join("oracle/literals.tsv");
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if let [declared, _, "ok", output] = fields[..]
            && output != "\\N"
        {
            out.entry(declared.to_string()).or_default().push(output.to_string());
        }
    }
    out
}

fn random_tree(rng: &mut Rng, terms: &[Predicate], depth: usize) -> Expr {
    let children =
        |rng: &mut Rng| (0..1 + rng.below(3)).map(|_| random_tree(rng, terms, depth - 1)).collect();
    match if depth == 0 { 0 } else { rng.below(5) } {
        0 | 1 => Expr::Term(terms[rng.below(terms.len())].clone()),
        2 => Expr::And(children(rng)),
        3 => Expr::Or(children(rng)),
        _ => Expr::Not(Box::new(random_tree(rng, terms, depth - 1))),
    }
}

/// What the generated check saw, so a sweep that compared nothing fails.
#[derive(Default, Debug)]
struct Tally {
    compared: usize,
    pruning: usize,
    stopping: usize,
    skipped_groups: u64,
    unpruned_errors: usize,
    /// Unpruned errors whose pruned query read every row, so raised too.
    errors_raised_pruned: usize,
}

/// `filter` pruned against unpruned, serially and split: **identical rows in
/// file order** wherever the unpruned query answers. Where it raises, the
/// pruned query may answer instead, never evaluating a group it skipped nor,
/// serially, a row past a sorted block's stop (`docs/design/decisions.md`,
/// "D54") — but **one whose note skips no row's bytes and whose stops left no
/// row unread raises the same error**, having read every row the unpruned
/// query reads, in the same order. Not "skips no group": at [`TINY_GROUP`] a
/// block of rows longer than a group lists groups no row starts in, which
/// every filter reading a field skips. What raises is a value that does not
/// decode, `KD2`'s shape in `public.t_composite_matrix`, where a row holding
/// it is emitted: a term comparing it reads it structurally and answers, the
/// refuse mode's refusals are the plan's, alike in both, and every value a
/// type accepts keys in the filter's order ("D99").
///
/// The unpruned query reads `plain`, a cache holding no statistic, whose rows
/// are the gathered cache's under `use_statistics: false` and which loads in a
/// fraction of the time; that the switch alone reads every group is pinned by
/// the hand-written tests below. Reading both legs from the gathered cache
/// was refused: it doubles the loading, to pin a switch that is one early
/// return before pruning, and two independently mapped caches compare more
/// than one would.
async fn check(
    dump: &Path,
    (plain, gathered): (&Path, &Path),
    (database, table): (Option<&str>, &str),
    base: &QueryOptions,
    filter: Expr,
    tally: &mut Tally,
) {
    for jobs in [1, SPLIT_JOBS] {
        let options = |use_statistics| Query {
            options: QueryOptions { filter: filter.clone(), use_statistics, ..base.clone() },
            replay: Parallelism::workers(jobs, 1 << 30),
        };
        let reference = attempt_in(dump, plain, database, table, options(false)).await;
        // A TimescaleDB chunk whose rows are compressed refuses, and so does
        // every table reading one, whatever the filter (`KD159`).
        if reference.outcome.as_ref().is_err_and(|e| e.contains("TimescaleDB holds compressed")) {
            return;
        }
        let got = attempt_in(dump, gathered, database, table, options(true)).await;
        let (notes, stops) = (&reference.notes, &reference.stops);
        let (pruned_notes, pruned_stops) = (&got.notes, &got.stops);
        match (&reference.outcome, &got.outcome) {
            (Ok((rows, resolved)), Ok((pruned_rows, pruned_resolved))) => {
                assert!(pruned(notes).is_none(), "{notes:?}");
                assert!(stops.is_empty(), "{stops:?}");
                assert_eq!(
                    pruned_rows,
                    rows,
                    "{}: {table} under {filter:?} at {jobs} job(s) pruned {:?}",
                    dump.display(),
                    pruned(pruned_notes)
                );
                assert_eq!(
                    pruned_resolved,
                    resolved,
                    "{}: {table} under {filter:?}",
                    dump.display()
                );
                tally.compared += 1;
                if let Some((skipped, ..)) = pruned(pruned_notes).filter(|p| p.0 > 0) {
                    tally.pruning += 1;
                    tally.skipped_groups += skipped;
                }
                // A stop's unread bytes add to the skipped groups' without
                // overlapping them.
                let unread: u64 = pruned_stops.iter().filter_map(|s| s.unread_bytes).sum();
                if unread > 0 {
                    tally.stopping += 1;
                    let (_, _, skipped_bytes, bytes) = pruned(pruned_notes).unwrap();
                    assert!(
                        skipped_bytes + unread <= bytes,
                        "{}: {table} under {filter:?} at {jobs} job(s): {skipped_bytes} skipped \
                         and {unread} unread of {bytes}",
                        dump.display()
                    );
                }
            }
            (Err(e), pruned_outcome) => {
                tally.unpruned_errors += 1;
                // A group no row starts in lists no bytes (`RowGroup::bytes`),
                // so a note skipping none skipped no row.
                let read_every_row = pruned(pruned_notes).is_none_or(|p| p.2 == 0)
                    && pruned_stops.iter().all(|stop| stop.unread_bytes.is_none());
                if read_every_row {
                    tally.errors_raised_pruned += 1;
                    assert_eq!(
                        pruned_outcome.as_ref().err(),
                        Some(e),
                        "{}: {table} under {filter:?} at {jobs} job(s) skips nothing pruned",
                        dump.display()
                    );
                }
            }
            (Ok(_), Err(e)) => panic!(
                "{}: {table} under {filter:?} at {jobs} job(s) answers unpruned and raises \
                 pruned: {e}",
                dump.display()
            ),
        }
    }
}

/// **The correctness check.** Every fixture, gathered at [`TINY_GROUP`]
/// bytes; for every table, terms under every operator over each column
/// carrying statistics, and seeded random `And`/`Or`/`Not` trees over them —
/// in PostgreSQL's semantics, and again over the terms that resolve in
/// DataFusion's, where statistics are read only as far as they hold there. The
/// fixtures run on the fixture pool, each with its own seed.
///
/// **It runs whole, in the default suite**, though no other test here costs
/// as much: its floors are what make it the check, and every later change to
/// replay is what it exists to catch. Refused: lowering [`TREES_PER_TABLE`],
/// [`LITERALS_PER_OPERATOR`] or the singles' share, and `#[ignore]` or an
/// environment switch leaving only the hand-written tests on by default. Its
/// cost follows the statistics fixtures, each check re-reading its table, and
/// not the code under test (`runs/m153-bisect-20260925/summary.txt`).
#[test]
fn every_fixture_prunes_to_the_rows_it_returns_unpruned() {
    let oracles: BTreeMap<u32, BTreeMap<String, Vec<String>>> =
        VERSIONS.iter().map(|&version| (version, oracle_literals(&version.to_string()))).collect();
    let tallies: Vec<(Tally, Tally)> = per_fixture(all_fixtures(), |fixture| {
        let oracles = &oracles;
        async move {
            let major = fixture.parent().and_then(Path::parent).and_then(Path::file_name);
            let major: u32 = major.unwrap().to_str().unwrap().parse().unwrap();
            let mut rng = Rng(0x5eed_1008 ^ fixture_seed(&fixture));
            let mut tallies = (Tally::default(), Tally::default());
            check_fixture(&fixture, &oracles[&major], &mut rng, &mut tallies).await;
            tallies
        }
    });
    let sum = |tallies: &mut dyn Iterator<Item = Tally>| {
        tallies.fold(Tally::default(), |mut sum, t| {
            sum.compared += t.compared;
            sum.pruning += t.pruning;
            sum.stopping += t.stopping;
            sum.skipped_groups += t.skipped_groups;
            sum.unpruned_errors += t.unpruned_errors;
            sum.errors_raised_pruned += t.errors_raised_pruned;
            sum
        })
    };
    let (tally, arrow): (Vec<Tally>, Vec<Tally>) = tallies.into_iter().unzip();
    let (tally, arrow) = (sum(&mut tally.into_iter()), sum(&mut arrow.into_iter()));
    assert!(arrow.compared > 12_000, "{arrow:?}");
    assert!(arrow.pruning > arrow.compared / 3, "{arrow:?}");
    assert!(arrow.stopping > 10, "{arrow:?}");
    assert!(tally.compared > 40_000, "{tally:?}");
    assert!(tally.pruning > tally.compared / 3, "{tally:?}");
    assert!(tally.stopping > 20, "{tally:?}");
    assert!(tally.unpruned_errors < tally.compared / 100, "{tally:?}");
    // Populated by `KD2`'s shape alone: closing it turns this red, and a
    // hand-built dump holding text no type reads becomes the population.
    assert!(tally.errors_raised_pruned > 0, "{tally:?}");
}

const OPERATORS: [Comparing; 8] = [
    PredicateOp::Eq,
    PredicateOp::Ne,
    PredicateOp::Lt,
    PredicateOp::Le,
    PredicateOp::Gt,
    PredicateOp::Ge,
    PredicateOp::IsDistinctFrom,
    PredicateOp::IsNotDistinctFrom,
];

async fn check_fixture(
    fixture: &Path,
    oracle: &BTreeMap<String, Vec<String>>,
    rng: &mut Rng,
    (tally, arrow_tally): &mut (Tally, Tally),
) {
    let (dir, dump, index) = gathered(fixture, TINY_GROUP).await;
    // Resolution reads no statistic, so what refuses is asked of a cache
    // holding none, which loads in a fraction of the time.
    let plain = dir.path().join("plain.pgdt");
    let local_file = LocalFileSource::open(&dump).unwrap();
    let holdings = local_file.holdings().clone();
    let source: Arc<dyn pgdt_io::ByteRangeSource> = Arc::new(local_file);
    let request = StatisticsRequest::METADATA;
    map_file(
        CacheMode::enabled(plain.clone())
            .open_source(Arc::clone(&source), &holdings)
            .await
            .unwrap(),
        ReadOptions::default(),
        &arranged(1),
        PostgresInvalidValues::Default,
        &request,
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let gathered_cache = cache::colocated_path(&dump);

    let mut tables: BTreeMap<(Option<String>, String), Vec<&Block>> = BTreeMap::new();
    for (database, block) in
        index.blocks_with_database().filter(|(_, b)| b.record.statistics.is_some())
    {
        tables
            .entry((database.map(str::to_owned), block.header.qualified_name()))
            .or_default()
            .push(block);
    }
    for ((database, table), blocks) in tables {
        let db = database.as_deref();
        let header = &blocks[0].header;
        // A table copying no columns (I5) has nothing a filter can name.
        if header.columns.is_empty() {
            continue;
        }
        // Only the columns every row of the table decodes are built, so
        // neither a value the build cannot hold (D96) nor one that does not
        // decode (`KD2`) ends a comparison — in the refuse mode, which
        // refuses a column holding the first, and in the typed mode, which
        // reads it as NULL and so builds more. The untyped mode's base
        // projects every column, and is where the second raises.
        let mut bases = Vec::new();
        for unrepresentable in [UnrepresentableMode::Null, UnrepresentableMode::Refuse] {
            let everything = QueryOptions { unrepresentable, ..Default::default() };
            let projection = match answer_in(&dump, &plain, db, &table, everything.clone()).await {
                Ok(_) => None,
                Err(_) => {
                    let mut decodes = Vec::new();
                    for name in &header.columns {
                        let one = QueryOptions {
                            projection: Some(vec![name.clone()]),
                            ..everything.clone()
                        };
                        if answer_in(&dump, &plain, db, &table, one).await.is_ok() {
                            decodes.push(name.clone());
                        }
                    }
                    Some(decodes)
                }
            };
            bases.push(QueryOptions { projection, ..everything });
        }
        let refusing = bases.pop().expect("the refuse mode's base");
        let base = bases.pop().expect("the typed mode's base");
        // The untyped mode reads every column, one holding such a value as
        // its text.
        let untyped =
            QueryOptions { unrepresentable: UnrepresentableMode::Text, ..Default::default() };
        // Each check draws its mode, so every one is swept at one sweep's
        // cost: in DataFusion's semantics the untyped mode's text column
        // compares bytewise and prunes on no bound gathered in its type's order.
        let draw = |rng: &mut Rng| match rng.below(3) {
            0 => &base,
            1 => &untyped,
            _ => &refusing,
        };
        let arrow = QueryOptions { semantics: ComparisonSemantics::DataFusion, ..base.clone() };
        let arrow_untyped =
            QueryOptions { semantics: ComparisonSemantics::DataFusion, ..untyped.clone() };
        let draw_arrow = |rng: &mut Rng| if rng.below(2) == 0 { &arrow } else { &arrow_untyped };

        let (mut terms, mut arrow_terms) = (Vec::new(), Vec::new());
        for (i, name) in header.columns.iter().enumerate() {
            for op in [
                PredicateOp::IsNull,
                PredicateOp::IsNotNull,
                PredicateOp::IsUnrepresentable,
                PredicateOp::IsNotUnrepresentable,
            ] {
                let test = Predicate { column: name.to_string(), op };
                terms.push(test.clone());
                arrow_terms.push(test);
            }
            let values = literals(&blocks, i, oracle, rng);
            if values.is_empty() {
                continue;
            }
            for op in OPERATORS {
                for _ in 0..LITERALS_PER_OPERATOR {
                    let candidate = term(name, op, &values[rng.below(values.len())]);
                    // Kept only where it resolves: a refusal refuses both
                    // queries alike, and a tree holding one compares nothing.
                    if resolves(&dump, &plain, (db, &table), &arrow, &candidate).await {
                        arrow_terms.push(candidate.clone());
                    }
                    // Resolving reads no mode in PostgreSQL's semantics, a
                    // column read as text comparing in its declared type's
                    // order, so the typed mode's answers for all three; in
                    // DataFusion's a text column resolves every literal.
                    if resolves(&dump, &plain, (db, &table), &base, &candidate).await {
                        terms.push(candidate);
                    }
                }
            }
        }
        for candidate in &terms {
            if rng.below(8) == 0 {
                let filter = Expr::Term(candidate.clone());
                let base = draw(rng);
                check(&dump, (&plain, &gathered_cache), (db, &table), base, filter, tally).await;
            }
        }
        for _ in 0..TREES_PER_TABLE {
            let tree = random_tree(rng, &terms, 3);
            let base = draw(rng);
            check(&dump, (&plain, &gathered_cache), (db, &table), base, tree, tally).await;
        }
        for _ in 0..ARROW_TREES_PER_TABLE {
            let tree = random_tree(rng, &arrow_terms, 3);
            let arrow = draw_arrow(rng);
            let named = (db, table.as_str());
            check(&dump, (&plain, &gathered_cache), named, arrow, tree, arrow_tally).await;
        }
    }
}

/// Whether `candidate` alone resolves against `table`: the plan is settled
/// before a sub-stream exists, so this reads no row.
async fn resolves(
    dump: &Path,
    cache: &Path,
    (database, table): (Option<&str>, &str),
    base: &QueryOptions,
    candidate: &Predicate,
) -> bool {
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(dump).unwrap());
    let options = QueryOptions { filter: Expr::Term(candidate.clone()), ..base.clone() };
    planned(source, cache, database, table, ScanOptions::default(), options).await.is_ok()
}

/// A group size several `ordered` rows long, so its thousand ascending ids
/// span many groups.
const SMALL_GROUP: u64 = 1024;

/// **An ascending column under a range filter reads only the groups past the
/// bound**: `id` ascends, so every group ahead of the one holding `990` has a
/// maximum below it, and at most the group straddling it and those after are
/// read.
#[tokio::test]
async fn a_sorted_column_under_a_range_filter_skips_every_group_before_the_bound() {
    for version in VERSIONS {
        let (_dir, dump, index) =
            gathered(&statistics_fixture(version, "default"), SMALL_GROUP).await;
        let block = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
        let statistics = block.record.statistics.as_deref().unwrap();
        let id = stored_bounds(statistics.columns[0].as_ref().unwrap(), BoundsSet::Primary);
        let below: u64 =
            id.iter().flatten().filter(|b| b.max.parse::<i64>().unwrap() < 990).count() as u64;
        assert!(below > 10, "pg_dump {version}: {below} group(s) below the bound");

        let filter = Expr::all([term("id", PredicateOp::Ge, "990")]);
        for jobs in [1, SPLIT_JOBS] {
            let (rows, notes, ..) = answer(
                &dump,
                &cache::colocated_path(&dump),
                "public.ordered",
                with(filter.clone(), true, jobs),
            )
            .await
            .unwrap();
            let (unpruned, unpruned_notes, ..) = answer(
                &dump,
                &cache::colocated_path(&dump),
                "public.ordered",
                with(filter.clone(), false, jobs),
            )
            .await
            .unwrap();
            assert_eq!(rows, unpruned, "pg_dump {version} at {jobs} job(s)");
            assert_eq!(rows.unwrap().num_rows(), 11);
            assert!(unpruned_notes.is_empty(), "{unpruned_notes:?}");
            let (skipped, groups, skipped_bytes, bytes) = pruned(&notes).unwrap();
            assert_eq!(groups, statistics.groups.len() as u64);
            assert_eq!(skipped, below, "pg_dump {version} at {jobs} job(s)");
            assert_eq!(bytes, block.address.terminator_offset - block.address.data_offset);
            assert!(skipped_bytes > bytes * 9 / 10, "{skipped_bytes} of {bytes}");
        }
    }
}

/// **A plan's row bound is the rows of the groups its pruning kept**: under
/// `id >= 990` over `ordered`, the block's rows less those of every group
/// whose maximum is below the bound — never fewer than the replay emits, and
/// the whole block's where statistics are turned off or nothing is filtered.
/// **Its text bytes are bounded the same way**, per field over the same
/// groups: `id`'s, an integer's, as `low_card`'s, a text's.
#[tokio::test]
async fn a_plan_bounds_its_rows_by_the_groups_its_pruning_kept() {
    use pgdt_io::ByteRangeSource;
    use pgdt_query::{Dump, TableSelector};

    for version in VERSIONS {
        let (_dir, dump, index) =
            gathered(&statistics_fixture(version, "default"), SMALL_GROUP).await;
        let block = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
        let statistics = block.record.statistics.as_deref().unwrap();
        let id = stored_bounds(statistics.columns[0].as_ref().unwrap(), BoundsSet::Primary);
        let skipped: Vec<bool> = id
            .iter()
            .map(|bounds| bounds.is_some_and(|b| b.max.parse::<i64>().unwrap() < 990))
            .collect();
        let below: u64 =
            statistics.groups.iter().zip(&skipped).filter(|&(_, &s)| s).map(|(g, _)| g.rows).sum();
        assert!(below > 0, "pg_dump {version}: no row below the bound");
        // Each of `id`'s and `low_card`'s text bytes, over the block and over
        // the groups the bound keeps.
        let text_bytes = |c: usize| {
            let counted = &statistics.columns[c].as_ref().unwrap().value_bytes;
            let kept = counted.iter().zip(&skipped).filter(|&(_, &s)| !s).map(|(b, _)| b).sum();
            [counted.iter().sum::<u64>(), kept]
        };
        let [ids, low_card] = [text_bytes(0), text_bytes(8)];
        assert!(ids[1] < ids[0], "pg_dump {version}: no id below the bound");
        assert!(low_card[1] < low_card[0], "pg_dump {version}: no text below the bound");

        let local_file = LocalFileSource::open(&dump).unwrap();
        let holdings = local_file.holdings().clone();
        let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
        let mode = CacheMode::enabled(cache::colocated_path(&dump));
        let opened =
            Dump::opened(mode.open_source(source, &holdings).await.unwrap()).await.unwrap();
        let selector = TableSelector::named("ordered").in_schema("public");
        let table = opened.table(&selector).unwrap().unwrap();
        let filter = Expr::all([term("id", PredicateOp::Ge, "990")]);
        for (options, expected, kept) in [
            (with(filter.clone(), true, SPLIT_JOBS), block.record.row_count - below, 1),
            (with(filter.clone(), false, SPLIT_JOBS), block.record.row_count, 0),
            (with(Expr::all(Vec::new()), true, SPLIT_JOBS), block.record.row_count, 0),
        ] {
            let what = format!("pg_dump {version} under {:?}", options.options.filter);
            let Query { options, replay } = options;
            let plan = table.plan(ReadOptions::default(), options, &arranged_as(replay)).unwrap();
            assert_eq!(plan.kept_rows(), expected, "{what}");
            assert_eq!(plan.kept_value_bytes()[0], Some(ids[kept]), "{what}: id");
            assert_eq!(plan.kept_value_bytes()[8], Some(low_card[kept]), "{what}: low_card");
            let mut emitted = 0;
            for partition in 0..plan.len() {
                let mut stream = plan.stream(partition, 1024);
                while let Some(batch) = stream.next().await {
                    emitted += batch.unwrap().num_rows() as u64;
                }
            }
            assert!(plan.kept_rows() >= emitted, "{what}: {emitted} emitted");
        }
    }
}

/// **Text on the database's collation is bounded bytewise, and only DataFusion's
/// semantics reads the bounds**: `default_text` holds `a…` then `Z…`, so
/// under `>= 'a'` every group holding only `Z…` rows is skipped there, while
/// PostgreSQL's semantics — whose order for the column the file does not
/// state — skips none, and both answer the rows an unpruned read does
/// (`docs/design/decisions.md`, "D79").
#[tokio::test]
async fn collated_text_prunes_by_its_bytewise_bounds_in_datafusion_semantics_alone() {
    for version in VERSIONS {
        let (_dir, dump, index) =
            gathered(&statistics_fixture(version, "default"), SMALL_GROUP).await;
        let block = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
        let statistics = block.record.statistics.as_deref().unwrap();
        let bounds = stored_bounds(statistics.columns[11].as_ref().unwrap(), BoundsSet::Primary);
        let below = bounds.iter().flatten().filter(|b| b.max.as_str() < "a").count() as u64;
        assert!(below > 10, "pg_dump {version}: {below} group(s) below the bound");

        let filter = Expr::all([term("default_text", PredicateOp::Ge, "a")]);
        for semantics in [ComparisonSemantics::Postgres, ComparisonSemantics::DataFusion] {
            for jobs in [1, SPLIT_JOBS] {
                let options = |use_statistics| {
                    let query = with(filter.clone(), use_statistics, jobs);
                    changed(query, |options| QueryOptions { semantics, ..options })
                };
                let cache = cache::colocated_path(&dump);
                let (rows, notes, ..) =
                    answer(&dump, &cache, "public.ordered", options(true)).await.unwrap();
                let (unpruned, ..) =
                    answer(&dump, &cache, "public.ordered", options(false)).await.unwrap();
                let what = format!("pg_dump {version}, {semantics:?}, {jobs} job(s)");
                assert_eq!(rows, unpruned, "{what}");
                assert_eq!(rows.unwrap().num_rows(), 500, "{what}");
                let skipped = pruned(&notes).map_or(0, |p| p.0);
                let expected = match semantics {
                    ComparisonSemantics::Postgres => 0,
                    ComparisonSemantics::DataFusion => below,
                };
                assert_eq!(skipped, expected, "{what}");
            }
        }
    }
}

/// **A column on its database's collation is ordered as PostgreSQL orders it
/// where the dump states that one is `C`, in UTF-8**: text, `character(n)` and the strings
/// of a `jsonb` are then pruned under PostgreSQL's semantics and announce
/// nothing. The same rows under another stated collation, or another encoding, are
/// pruned by nothing and announce it by name, once, and each answers as an unpruned
/// read does (I32, I43, I114). DataFusion's semantics, comparing the text, prunes under both.
#[tokio::test]
async fn a_stated_database_collation_decides_what_postgres_semantics_prunes() {
    let mut rows = String::new();
    for (letter, n) in [('B', 100), ('a', 200)]
        .into_iter()
        .flat_map(|(l, from)| (from..from + 100).map(move |n| (l, n)))
    {
        rows.push_str(&format!(
            "{letter}{n}\t{letter}{n} \t\"{letter}{n}\"\t{{\"{letter}\": {n}}}\n"
        ));
    }
    let columns = [("v", "a"), ("c", "a"), ("s", "\"a\""), ("o", "{\"a\": 0}")];
    for (encoding, locale, named) in [
        ("UTF8", "C", None),
        ("UTF8", "en_US.utf8", Some("en_US.utf8")),
        ("WIN1251", "C", Some("WIN1251")),
    ] {
        let bytewise = named.is_none();
        let dir = tempfile::tempdir().unwrap();
        let dump = dir.path().join("created.sql");
        let text = format!(
            "CREATE DATABASE app WITH TEMPLATE = template0 ENCODING = '{encoding}' \
             LOCALE_PROVIDER = libc LOCALE = '{locale}';\n\\connect app\nCREATE TABLE public.t (v text, c \
             character(5), s jsonb, o jsonb);\nCOPY public.t (v, c, s, o) FROM \
             stdin;\n{rows}\\.\n"
        );
        std::fs::write(&dump, text).unwrap();
        let (_dir, dump, _) = gathered(&dump, SMALL_GROUP).await;
        let cache = cache::colocated_path(&dump);
        for (column, literal) in columns {
            for semantics in [ComparisonSemantics::Postgres, ComparisonSemantics::DataFusion] {
                let query = |use_statistics| {
                    let filter = Expr::all([term(column, PredicateOp::Ge, literal)]);
                    changed(with(filter, use_statistics, 1), |options| QueryOptions {
                        semantics,
                        ..options
                    })
                };
                let what = format!("{encoding}, {locale}, {column}, {semantics:?}");
                let (kept, notes, (_, comparison), _) =
                    answer(&dump, &cache, "public.t", query(true)).await.unwrap();
                let (unpruned, ..) = answer(&dump, &cache, "public.t", query(false)).await.unwrap();
                assert_eq!(kept, unpruned, "{what}");
                assert_eq!(kept.unwrap().num_rows(), 100, "{what}");
                let postgres = semantics == ComparisonSemantics::Postgres;
                let skipped = pruned(&notes).map_or(0, |p| p.0);
                assert_eq!(skipped > 0, bytewise || !postgres, "{what}: {skipped} skipped");
                if postgres {
                    let said: Vec<String> = comparison.iter().map(Finding::message).collect();
                    assert_eq!(said.len(), usize::from(!bytewise), "{what}: {said:?}");
                    let names = |m: &String| {
                        let named = format!("as `{}`", named.unwrap());
                        m.contains("this dump records") && m.contains(&named)
                    };
                    assert!(said.iter().all(names), "{what}: {said:?}");
                }
            }
        }
    }
}

/// **An enum keeps a second set of bounds in DataFusion's order, and each
/// semantics reads its own**: `v_mood` holds `sad`, `has space`, `has,comma`
/// and `has'quote`, declared in that order, so its one group is bounded
/// `sad`–`has'quote` by declaration and `has space`–`sad` by label text. Each
/// semantics skips the group under a term only its own order rules out, and
/// keeps it under one the other set would have ruled out wrongly
/// (`docs/design/decisions.md`, "D79").
#[tokio::test]
async fn an_enum_is_pruned_by_the_set_of_bounds_in_the_order_asked_for() {
    use ComparisonSemantics::{DataFusion, Postgres};
    for version in VERSIONS {
        let (_dir, dump, index) = gathered(&types_fixture(version, "default"), SMALL_GROUP).await;
        let block = index.blocks().find(|b| b.header.matches("public.t_enum_domain")).unwrap();
        let statistics = block.record.statistics.as_deref().unwrap();
        assert_eq!(statistics.groups.len(), 1, "pg_dump {version}");
        let column = statistics.columns[1].as_ref().unwrap();
        let extremes = |set| {
            let group = stored_bounds(column, set)[0].unwrap().clone();
            (group.min, group.max)
        };
        assert_eq!(extremes(BoundsSet::Primary), ("sad".into(), "has'quote".into()));
        assert_eq!(extremes(BoundsSet::DataFusion), ("has space".into(), "sad".into()));

        for (semantics, op, literal, rows, skipped) in [
            (Postgres, PredicateOp::Gt as Comparing, "sad", 3, 0),
            (Postgres, PredicateOp::Lt, "sad", 0, 1),
            (DataFusion, PredicateOp::Lt, "has,comma", 2, 0),
            (DataFusion, PredicateOp::Gt, "sad", 0, 1),
        ] {
            let leaf = term("v_mood", op, literal);
            let what = format!("pg_dump {version}, {semantics:?}, {} {literal}", leaf.op.symbol());
            let filter = Expr::all([leaf]);
            let options = |use_statistics| {
                let query = with(filter.clone(), use_statistics, 1);
                changed(query, |options| QueryOptions { semantics, ..options })
            };
            let cache = cache::colocated_path(&dump);
            let (answered, notes, ..) =
                answer(&dump, &cache, "public.t_enum_domain", options(true)).await.unwrap();
            let (unpruned, ..) =
                answer(&dump, &cache, "public.t_enum_domain", options(false)).await.unwrap();
            assert_eq!(answered, unpruned, "{what}");
            assert_eq!(answered.map_or(0, |b| b.num_rows()), rows, "{what}");
            assert_eq!(pruned(&notes).map_or(0, |p| p.0), skipped, "{what}");
        }
    }
}

/// **A term reads the set gathering stored under the kind it compares by,
/// whatever its own plan says** (`docs/design/decisions.md`, "D79"). A column
/// no DDL declared — every column of a `--data-only` dump — is bounded as its
/// text, and DataFusion's semantics prunes by it. Under `SchemaMode::Strings`,
/// where every column compares as its text, `v_mood` reads its enum's Arrow
/// set, which is its labels' text, and `id` reads none: its one set is
/// ordered as integers, and a build reading it as text would skip the group
/// under `id > '9'`.
#[tokio::test]
async fn a_term_reads_the_set_gathering_stored_under_the_kind_it_compares_by() {
    use ComparisonSemantics::{DataFusion, Postgres};
    use pgdt_codec::SchemaMode::{Strings, Typed};
    for version in VERSIONS {
        for (flag_set, schema_mode, semantics, column, op, literal, rows, skipped) in [
            ("data-only", Typed, DataFusion, "v_mood", PredicateOp::Gt as Comparing, "sad", 0, 1),
            ("data-only", Typed, DataFusion, "v_mood", PredicateOp::Lt, "has,comma", 2, 0),
            ("data-only", Typed, DataFusion, "id", PredicateOp::Gt, "4", 0, 1),
            // PostgreSQL's semantics believes no bounds for a column it has
            // no plan for: its `=` is bytewise, and it reads none.
            ("data-only", Typed, Postgres, "id", PredicateOp::Eq, "9", 0, 0),
            ("default", Strings, DataFusion, "v_mood", PredicateOp::Gt, "sad", 0, 1),
            ("default", Strings, DataFusion, "id", PredicateOp::Gt, "9", 0, 0),
            ("default", Typed, DataFusion, "id", PredicateOp::Gt, "9", 0, 1),
        ] {
            let (_dir, dump, index) =
                gathered(&types_fixture(version, flag_set), SMALL_GROUP).await;
            let block = index.blocks().find(|b| b.header.matches("public.t_enum_domain")).unwrap();
            let statistics = block.record.statistics.as_deref().unwrap();
            assert_eq!(statistics.groups.len(), 1, "pg_dump {version} {flag_set}");
            let leaf = term(column, op, literal);
            let what = format!(
                "pg_dump {version} {flag_set}, {schema_mode:?}, {semantics:?}, {column} {} \
                 {literal}",
                leaf.op.symbol()
            );
            let filter = Expr::all([leaf]);
            let options = |use_statistics| {
                let query = with(filter.clone(), use_statistics, 1);
                changed(query, |options| QueryOptions { semantics, schema_mode, ..options })
            };
            let cache = cache::colocated_path(&dump);
            let (answered, notes, ..) =
                answer(&dump, &cache, "public.t_enum_domain", options(true)).await.unwrap();
            let (unpruned, ..) =
                answer(&dump, &cache, "public.t_enum_domain", options(false)).await.unwrap();
            assert_eq!(answered, unpruned, "{what}");
            assert_eq!(answered.map_or(0, |b| b.num_rows()), rows, "{what}");
            assert_eq!(pruned(&notes).map_or(0, |p| p.0), skipped, "{what}");
        }
    }
}

/// **A dictionary rules out a literal its bounds cannot**: `low_card` cycles
/// through four texts, so every group holds all four and bounds from `amber`
/// to `dusk`, and `bravo` sorts inside them and is none of them — so every
/// group is skipped, and only the dictionary can have said so.
#[tokio::test]
async fn a_dictionary_under_an_absent_literal_skips_every_group() {
    for version in VERSIONS {
        let (_dir, dump, index) =
            gathered(&statistics_fixture(version, "default"), SMALL_GROUP).await;
        let block = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
        let groups = block.record.statistics.as_ref().unwrap().groups.len() as u64;

        let absent = Expr::all([term("low_card", PredicateOp::Eq, "bravo")]);
        for jobs in [1, SPLIT_JOBS] {
            let (rows, notes, ..) = answer(
                &dump,
                &cache::colocated_path(&dump),
                "public.ordered",
                with(absent.clone(), true, jobs),
            )
            .await
            .unwrap();
            assert!(rows.is_none());
            assert_eq!(
                pruned(&notes).map(|p| (p.0, p.1)),
                Some((groups, groups)),
                "pg_dump {version} at {jobs} job(s)"
            );
        }
    }
}

/// **A statistic is believed only under the declared type it was gathered
/// under.** The cache's `low_card` statistics are relabelled as gathered under
/// another type, and the filter they would rule out reads every group.
#[tokio::test]
async fn statistics_gathered_under_another_declared_type_prune_nothing() {
    let (_dir, dump, mut index) = gathered(&statistics_fixture(16, "default"), SMALL_GROUP).await;
    let absent = Expr::all([term("low_card", PredicateOp::Eq, "bravo")]);
    let (_, notes, ..) = answer(
        &dump,
        &cache::colocated_path(&dump),
        "public.ordered",
        with(absent.clone(), true, 1),
    )
    .await
    .unwrap();
    assert!(pruned(&notes).unwrap().0 > 0);

    for span in &mut index.spans {
        if let pgdt_model::SpanBody::Data(pgdt_model::DataBlock::Rows(block)) = &mut span.body
            && block.header.table == "ordered"
        {
            let mut statistics = (**block.record.statistics.as_ref().unwrap()).clone();
            statistics.columns[8].as_mut().unwrap().declared_type =
                Some("character varying".into());
            Arc::make_mut(&mut block.record).statistics = Some(Arc::new(statistics));
        }
    }
    let source = LocalFileSource::open(&dump).unwrap();
    pgdt_dump::internal::save(&cache::colocated_path(&dump), &source, &index).await.unwrap();
    let (_, notes, ..) =
        answer(&dump, &cache::colocated_path(&dump), "public.ordered", with(absent, true, 1))
            .await
            .unwrap();
    assert_eq!(pruned(&notes).unwrap().0, 0);
}

/// **A serial stream resumed at any batch through pruned gaps continues with
/// exactly the rows it had not delivered**, including a pause on the last row
/// of a run of kept groups, whose next row is in a skipped one.
#[tokio::test]
async fn a_pruned_stream_resumes_across_its_gaps() {
    let (_dir, dump, _index) = gathered(&statistics_fixture(16, "default"), SMALL_GROUP).await;
    let filter = Expr::Or(vec![
        Expr::Term(term("id", PredicateOp::Lt, "40")),
        Expr::Term(term("id", PredicateOp::Ge, "500")),
        Expr::Term(term("id", PredicateOp::Eq, "300")),
    ]);
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&dump).unwrap());
    let cache = cache::colocated_path(&dump);
    let ids = |batch: &RecordBatch| {
        let column = arrow::array::AsArray::as_primitive::<arrow::datatypes::Int32Type>(
            batch.column(0).as_ref(),
        );
        column.values().to_vec()
    };
    let expected: Vec<i32> = (1..40).chain([300]).chain(500..=1000).collect();

    for max_rows in [1, 7, 39, 40] {
        let options = QueryOptions {
            filter: filter.clone(),
            projection: Some(vec!["id".into()]),
            ..QueryOptions::default()
        };
        let scan = ScanOptions::default();
        let plan = planned(Arc::clone(&source), &cache, None, "public.ordered", scan, options);
        let plan = plan.await.unwrap().unwrap();
        let mut delivered = Vec::new();
        let mut token = None;
        let mut resumes = 0;
        loop {
            let mut stream = match token.take() {
                None => plan.in_file_order(max_rows),
                Some(token) => plan.resume(token, max_rows).unwrap(),
            };
            let Some(batch) = stream.next().await else { break };
            let batch = batch.unwrap();
            if resumes == 0 {
                assert!(pruned(&stream.plan_notes()).is_some_and(|p| p.0 > 0));
            }
            delivered.extend(ids(&batch));
            token = Some(stream.resume_token());
            resumes += 1;
        }
        assert_eq!(delivered, expected, "max_rows {max_rows}");
    }
}

/// A local file that records where every read it serves starts, and splits
/// as the file does.
struct Recording {
    inner: LocalFileSource,
    starts: std::sync::Mutex<Vec<u64>>,
}

impl pgdt_io::ByteRangeSource for Recording {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>,
    > {
        self.starts.lock().unwrap().push(offset);
        self.inner.read_range(offset, len)
    }

    /// The file's own advice, without which a split query is one sub-stream.
    fn partitions(
        &self,
        range: std::ops::Range<u64>,
        chunk: usize,
        budget: u64,
    ) -> pgdt_io::Partitioning {
        self.inner.partitions(range, chunk, budget)
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>,
    > {
        self.inner.extent()
    }

    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = pgdt_core::Result<Option<std::time::SystemTime>>>
                + Send
                + '_,
        >,
    > {
        self.inner.modified()
    }
}

/// **A pruned query reads nothing deep inside a run of skipped groups** —
/// split, and serially resumed at every batch, a resumed stream whose pause
/// precedes a gap included. A read may start a little way into a skipped run,
/// the row straddling out of the kept group before it ending there, and on the
/// last byte of one, where the kept group after it searches for its first row;
/// in a skipped group between two skipped groups, neither reaches.
#[tokio::test]
async fn a_pruned_query_reads_nothing_deep_inside_a_skipped_run() {
    let (_dir, dump, index) = gathered(&statistics_fixture(16, "default"), SMALL_GROUP).await;
    let block = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
    let statistics = block.record.statistics.as_deref().unwrap();
    let id = stored_bounds(statistics.columns[0].as_ref().unwrap(), BoundsSet::Primary);
    let skipped: Vec<bool> = id
        .iter()
        .map(|b| {
            let b = b.unwrap();
            b.min.parse::<i64>().unwrap() >= 40 && b.max.parse::<i64>().unwrap() < 500
        })
        .collect();
    let n = statistics.group_size;
    let deep = |offset: u64| {
        let k = offset.checked_sub(block.address.data_offset).map(|at| (at / n) as usize);
        k.is_some_and(|k| k >= 1 && (k - 1..=k + 1).all(|g| skipped.get(g) == Some(&true)))
    };
    assert!(
        (block.address.data_offset..block.address.terminator_offset).any(deep),
        "the fixture has a deep gap"
    );

    let filter = Expr::Or(vec![
        Expr::Term(term("id", PredicateOp::Lt, "40")),
        Expr::Term(term("id", PredicateOp::Ge, "500")),
    ]);
    let source = Arc::new(Recording {
        inner: LocalFileSource::open(&dump).unwrap(),
        starts: std::sync::Mutex::new(Vec::new()),
    });
    let cache = cache::colocated_path(&dump);
    let scan =
        ScanOptions { read: ReadOptions::default().with_chunk_size(64), ..ScanOptions::default() };
    let plan = async |query: Query| {
        let source: Arc<dyn ByteRangeSource> = Arc::clone(&source) as _;
        planned(source, &cache, None, "public.ordered", scan, query).await.unwrap().unwrap()
    };
    let assert_undeep = |what: &str| {
        let starts = std::mem::take(&mut *source.starts.lock().unwrap());
        assert!(!starts.is_empty(), "{what}: read nothing at all");
        let inside: Vec<u64> = starts.into_iter().filter(|&o| deep(o)).collect();
        assert!(inside.is_empty(), "{what}: read at {inside:?}");
    };

    let split = Query {
        options: QueryOptions { filter: filter.clone(), ..QueryOptions::default() },
        replay: Parallelism::workers(SPLIT_JOBS, 1 << 30),
    };
    let split = plan(split).await;
    for mut stream in (0..split.len()).map(|i| split.stream(i, 8192)) {
        while let Some(batch) = stream.next().await {
            batch.unwrap();
        }
    }
    assert_undeep("split");

    // The last row starting in group 2 alone of the rows below 900: a stream
    // pausing on it pauses past its run's end, with a gap before the next.
    let bytes = std::fs::read(&dump).unwrap();
    let data = &bytes[block.address.data_offset as usize..block.address.terminator_offset as usize];
    let mut at = 0u64;
    let mut last_in_group_2 = None;
    for line in data.split_inclusive(|&b| b == b'\n') {
        if at / n == 2 {
            last_in_group_2 = std::str::from_utf8(line).unwrap().split('\t').next();
        }
        at += line.len() as u64;
    }
    let paused = last_in_group_2.unwrap().to_string();
    let straddling = Expr::Or(vec![
        Expr::Term(term("id", PredicateOp::Eq, &paused)),
        Expr::Term(term("id", PredicateOp::Ge, "900")),
    ]);
    for (filter, max_rows, expected) in [(filter, 13, 39 + 501), (straddling, 1, 1 + 101)] {
        let options =
            QueryOptions { filter, projection: Some(vec!["id".into()]), ..QueryOptions::default() };
        let planned = plan(options.clone().into()).await;
        let mut token = None;
        let mut rows = 0;
        loop {
            let mut stream = match token.take() {
                None => planned.in_file_order(max_rows),
                Some(token) => planned.resume(token, max_rows).unwrap(),
            };
            let Some(batch) = stream.next().await else { break };
            rows += batch.unwrap().num_rows();
            token = Some(stream.resume_token());
            drop(stream);
            assert_undeep(&format!("resumed after {rows} row(s) under {:?}", options.filter));
        }
        assert_eq!(rows, expected);
    }
}

/// Where the line of `public.ordered` whose `id` is `id` ends: the byte after
/// its LF.
fn ordered_line_end(dump: &Path, block: &Block, id: u32) -> u64 {
    let bytes = std::fs::read(dump).unwrap();
    let data = &bytes[block.address.data_offset as usize..block.address.terminator_offset as usize];
    let mut at = block.address.data_offset;
    for line in data.split_inclusive(|&b| b == b'\n') {
        at += line.len() as u64;
        if line.starts_with(format!("{id}\t").as_bytes()) {
            return at;
        }
    }
    panic!("no row with id {id}");
}

/// Where a stop is expected in `public.ordered`, for
/// [`a_sorted_block_is_read_no_further_than_its_first_row_past_the_bound`].
#[derive(Debug, Clone, Copy)]
enum Stop {
    /// Reading ends at the row whose `id` is this.
    At(u32),
    /// A stop is planned and ends nothing: the block is read to its end.
    Unreached,
    /// No stop is planned, and the block is read to its end.
    Unplanned,
}

/// **A block sorted on a column its filter bounds is read no further than its
/// first row past the bound**, inside the one group the shipped size makes of
/// it — ascending under `<` and `<=`, descending under `>`, NULLs between
/// values stopping nothing, the term inside a nested conjunction — and read to
/// its end where the order does not close the bound, where no conjunction
/// requires the term, or under `use_statistics: false`. Serially no read
/// starts past the stopping row; split, each piece past it reads only as far
/// as its own first row.
///
/// **What the stop left unread is reported once the streams drain**: serially,
/// every byte of rows past the stopping row; split, fewer but some, a later
/// piece reading its own first row; a stop planned where the bound is never
/// passed, or passed only by the last row, is an entry that saved nothing, and
/// a filter no order closes has no entry.
#[tokio::test]
async fn a_sorted_block_is_read_no_further_than_its_first_row_past_the_bound() {
    let (_dir, dump, index) = gathered(
        &statistics_fixture(16, "default"),
        pgdt_mapping::statistics::ROW_GROUP_DEFAULT_SIZE_BYTES,
    )
    .await;
    let block = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
    assert_eq!(block.record.statistics.as_deref().unwrap().groups.len(), 1);
    let source = Arc::new(Recording {
        inner: LocalFileSource::open(&dump).unwrap(),
        starts: std::sync::Mutex::new(Vec::new()),
    });
    let cache = cache::colocated_path(&dump);
    let scan =
        ScanOptions { read: ReadOptions::default().with_chunk_size(64), ..ScanOptions::default() };
    let single = |column, op, value| Expr::Term(term(column, op, value));

    // A filter, its row count, and where its stop ends reading.
    let cases = [
        (single("id", PredicateOp::Lt, "20"), 19, Stop::At(20)),
        (single("stepped", PredicateOp::Le, "3"), 40, Stop::At(41)),
        (single("reversed", PredicateOp::Gt, "990"), 10, Stop::At(11)),
        (single("gappy", PredicateOp::Lt, "100"), 85, Stop::At(100)),
        (
            Expr::And(vec![
                Expr::And(vec![single("low_card", PredicateOp::Eq, "amber")]),
                single("id", PredicateOp::Lt, "20"),
            ]),
            4,
            Stop::At(20),
        ),
        (single("id", PredicateOp::Le, "1000"), 1000, Stop::Unreached),
        (single("id", PredicateOp::Lt, "1000"), 999, Stop::Unreached),
        (single("id", PredicateOp::Gt, "980"), 20, Stop::Unplanned),
        (single("reversed", PredicateOp::Lt, "20"), 19, Stop::Unplanned),
        (single("unsorted", PredicateOp::Lt, "20"), 20, Stop::Unplanned),
        (
            Expr::Or(vec![
                single("id", PredicateOp::Lt, "20"),
                single("low_card", PredicateOp::Eq, "absent"),
            ]),
            19,
            Stop::Unplanned,
        ),
        (Expr::Not(Box::new(single("id", PredicateOp::Ge, "20"))), 19, Stop::Unplanned),
    ];
    for (filter, expected, stops_at) in cases {
        for (use_statistics, jobs) in [(true, 1), (true, SPLIT_JOBS), (false, 1)] {
            let what = format!("{filter:?} at {jobs} job(s), statistics {use_statistics}");
            let options = with(filter.clone(), use_statistics, jobs);
            let recording: Arc<dyn ByteRangeSource> = Arc::clone(&source) as _;
            let plan = planned(recording, &cache, None, "public.ordered", scan, options);
            let plan = plan.await.unwrap().unwrap();
            let streams: Vec<_> = (0..plan.len()).map(|i| plan.stream(i, 8192)).collect();
            let pieces = streams.len();
            let mut rows = 0;
            let mut stops = Vec::new();
            for mut stream in streams {
                while let Some(batch) = stream.next().await {
                    rows += batch.unwrap().num_rows();
                }
                stops.extend(stream.early_stops());
            }
            assert_eq!(rows, expected, "{what}");
            let unread = unread_per_block(&stops);
            let starts = std::mem::take(&mut *source.starts.lock().unwrap());
            let last = *starts.iter().max().unwrap();
            let stop = if use_statistics { stops_at } else { Stop::Unplanned };
            match stop {
                Stop::At(id) => {
                    let end = ordered_line_end(&dump, block, id);
                    let past = starts.iter().filter(|&&s| s >= end).count();
                    let rest = block.address.terminator_offset - end;
                    let reported = unread.get(&block.address.id()).copied().flatten();
                    assert_eq!(unread.len(), 1, "{what}: {stops:?}");
                    if jobs == 1 {
                        assert_eq!(past, 0, "{what}: read at {last}, past {end}");
                        assert_eq!(reported, Some(rest), "{what}: {stops:?}");
                    } else {
                        assert!(pieces > 1, "{what}: not split");
                        assert!(past <= 4 * pieces, "{what}: {past} read(s) past {end}");
                        let reported = reported.unwrap_or(0);
                        assert!(reported > 0 && reported <= rest, "{what}: {stops:?} of {rest}");
                    }
                }
                Stop::Unreached | Stop::Unplanned => {
                    assert!(
                        last + scan.read.chunk_size_bytes as u64 >= block.address.terminator_offset,
                        "{what}: last read at {last}, the block ending at {}",
                        block.address.terminator_offset
                    );
                    let entries = match stop {
                        Stop::Unreached => BTreeMap::from([(block.address.id(), None)]),
                        _ => BTreeMap::new(),
                    };
                    assert_eq!(unread, entries, "{what}: {stops:?}");
                }
            }
        }
    }
}

/// **Pruned, a stop's unread bytes are the rest of its kept run, and add to
/// the skipped groups'**: under `id < 500` at [`SMALL_GROUP`] every group
/// past the one holding `499` is skipped, and the stop at `500`, where that
/// row starts inside a kept group, reports the bytes from its end to the
/// run's limit. Those, the skipped bytes and the bytes read make up the
/// block's rows but for the tail of the one row straddling the run's limit,
/// which the run owns and neither count holds. Split, a later piece of the run
/// reads its own first row, so the report is smaller but never larger.
#[tokio::test]
async fn a_pruned_stop_reports_the_rest_of_its_run_beside_the_skipped_groups() {
    let mut fired = 0;
    for version in VERSIONS {
        let (_dir, dump, index) =
            gathered(&statistics_fixture(version, "default"), SMALL_GROUP).await;
        let block = index.blocks().find(|b| b.header.matches("public.ordered")).unwrap();
        let n = block.record.statistics.as_deref().unwrap().group_size;
        let cache = cache::colocated_path(&dump);
        let filter = Expr::all([term("id", PredicateOp::Lt, "500")]);
        let end = ordered_line_end(&dump, block, 500);
        let group_of = |offset: u64| (offset - block.address.data_offset) / n;
        // The row 500 starts in: kept only where 499 starts there too.
        let start_of_500 = end - {
            let bytes = std::fs::read(&dump).unwrap();
            let line = &bytes[..end as usize - 1];
            (line.len() - line.iter().rposition(|&b| b == b'\n').unwrap()) as u64
        };
        let stops_inside = group_of(start_of_500) == group_of(start_of_500 - 1);
        let run_end = (block.address.data_offset + (group_of(start_of_500) + 1) * n)
            .min(block.address.terminator_offset);

        let (rows, notes, _, serial) =
            answer(&dump, &cache, "public.ordered", with(filter.clone(), true, 1)).await.unwrap();
        assert_eq!(rows.unwrap().num_rows(), 499, "pg_dump {version}");
        let (_, _, skipped_bytes, bytes) = pruned(&notes).unwrap();
        let serial = unread_per_block(&serial);
        if !stops_inside {
            assert_eq!(serial, BTreeMap::from([(block.address.id(), None)]), "pg_dump {version}");
            continue;
        }
        fired += 1;
        let unread = run_end - end;
        assert_eq!(
            serial,
            BTreeMap::from([(block.address.id(), Some(unread))]),
            "pg_dump {version}"
        );
        let read = end - block.address.data_offset;
        let straddling = bytes - read - unread - skipped_bytes;
        assert!(straddling < n, "pg_dump {version}: {straddling} byte(s) in neither count");

        let (_, _, _, split) =
            answer(&dump, &cache, "public.ordered", with(filter, true, SPLIT_JOBS)).await.unwrap();
        let split = unread_per_block(&split)[&block.address.id()].unwrap_or(0);
        assert!(split <= unread, "pg_dump {version}: {split} of {unread}");
    }
    assert!(fired > 0, "no fixture's stop fell inside a kept group");
}

/// A dump of one table, `public.t (id integer, bad integer, pad text)`: `id`
/// ascends from 1 to `rows`, and `bad` is `0` but in the rows `corrupt` picks,
/// where it holds `0x1F`, which PostgreSQL reads from 16 and no `integer`
/// decoder here reads.
fn with_undecodable(dir: &Path, rows: u32, corrupt: impl Fn(u32) -> bool) -> PathBuf {
    let dump = dir.join("undecodable.sql");
    let mut text = String::from(
        "CREATE TABLE public.t (\n    id integer,\n    bad integer,\n    pad text\n);\n\n",
    );
    text.push_str("COPY public.t (id, bad, pad) FROM stdin;\n");
    for id in 1..=rows {
        let bad = if corrupt(id) { "0x1F" } else { "0" };
        text.push_str(&format!("{id}\t{bad}\t{}\n", "p".repeat(24)));
    }
    text.push_str("\\.\n\nSELECT 1;\n");
    std::fs::write(&dump, &text).unwrap();
    dump
}

/// **A value no decoder reads raises only where evaluation reaches it**
/// (`docs/design/decisions.md`, "D54"), under a filter whose first conjunct
/// reads it, so every row the filter evaluates decodes it. Hand-written, since
/// no value `pg_dump` writes fails a term where no kept row is emitted.
///
/// - **In a group statistics rule out**: `0x1F` deep in the ids below `id >=
///   900`'s bound. Unpruned raises; pruned answers, serially and split.
/// - **Past a sorted block's stop**: `0x1F` in every row past `id < 20`'s
///   stopping row, the block one group. Unpruned raises; pruned answers
///   serially, the stopping row being the last evaluated; split raises, a
///   later piece evaluating its own first row, past the stop.
#[tokio::test]
async fn a_value_no_decoder_reads_raises_only_where_evaluation_reaches_it() {
    let bad_first = |id: Expr| Expr::And(vec![Expr::Term(term("bad", PredicateOp::Ge, "0")), id]);
    let raises = |attempt: Attempt, what: &str| {
        let error = attempt.outcome.err().unwrap_or_else(|| panic!("{what}: answered"));
        assert!(error.contains("0x1F"), "{what}: {error}");
    };
    let ids = |attempt: Attempt, what: &str| -> Vec<i32> {
        let (rows, _) = attempt.outcome.unwrap_or_else(|e| panic!("{what}: {e}"));
        let rows = rows.unwrap();
        let column = arrow::array::AsArray::as_primitive::<arrow::datatypes::Int32Type>(
            rows.column(0).as_ref(),
        );
        column.values().to_vec()
    };

    // In a skipped group: ids 100 to 109, where a group at `SMALL_GROUP` holds
    // some thirty rows, so every group holding one is far below the bound.
    let dir = tempfile::tempdir().unwrap();
    let dump = with_undecodable(dir.path(), 1000, |id| (100..110).contains(&id));
    let (_dir, dump, _) = gathered(&dump, SMALL_GROUP).await;
    let cache = cache::colocated_path(&dump);
    let filter = bad_first(Expr::Term(term("id", PredicateOp::Ge, "900")));
    for jobs in [1, SPLIT_JOBS] {
        let what = format!("a skipped group at {jobs} job(s)");
        raises(attempt(&dump, &cache, "public.t", with(filter.clone(), false, jobs)).await, &what);
        let pruned_attempt =
            attempt(&dump, &cache, "public.t", with(filter.clone(), true, jobs)).await;
        let skipped = pruned(&pruned_attempt.notes).map_or(0, |p| p.0);
        assert!(skipped > 0, "{what}: nothing skipped");
        assert_eq!(ids(pruned_attempt, &what), (900..=1000).collect::<Vec<_>>(), "{what}");
    }

    // Past a stop: every row after the stopping row, `20`, holds `0x1F`.
    let dir = tempfile::tempdir().unwrap();
    let dump = with_undecodable(dir.path(), 2000, |id| id > 20);
    let (_dir, dump, index) =
        gathered(&dump, pgdt_mapping::statistics::ROW_GROUP_DEFAULT_SIZE_BYTES).await;
    assert_eq!(
        index
            .blocks()
            .find(|b| b.header.matches("public.t"))
            .unwrap()
            .record
            .statistics
            .as_deref()
            .unwrap()
            .groups
            .len(),
        1
    );
    let cache = cache::colocated_path(&dump);
    let filter = bad_first(Expr::Term(term("id", PredicateOp::Lt, "20")));
    for jobs in [1, SPLIT_JOBS] {
        let what = format!("past a stop, unpruned, at {jobs} job(s)");
        raises(attempt(&dump, &cache, "public.t", with(filter.clone(), false, jobs)).await, &what);
    }
    let serial = attempt(&dump, &cache, "public.t", with(filter.clone(), true, 1)).await;
    let unread = unread_per_block(&serial.stops);
    assert!(unread.values().all(|bytes| bytes.is_some_and(|b| b > 0)), "{unread:?}");
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert_eq!(ids(serial, "past a stop, serially"), (1..20).collect::<Vec<_>>());
    let split = attempt(&dump, &cache, "public.t", with(filter, true, SPLIT_JOBS)).await;
    raises(split, "past a stop, split");
}

/// **A stream resumed at any batch of a stopped block continues with exactly
/// the rows it had not delivered**: a pause on the last row the filter keeps
/// resumes into the stopping row, and stops there again.
#[tokio::test]
async fn a_stopped_stream_resumes_to_the_same_rows() {
    let (_dir, dump, _index) = gathered(
        &statistics_fixture(16, "default"),
        pgdt_mapping::statistics::ROW_GROUP_DEFAULT_SIZE_BYTES,
    )
    .await;
    let source: Arc<dyn ByteRangeSource> = Arc::new(LocalFileSource::open(&dump).unwrap());
    let cache = cache::colocated_path(&dump);
    let filter = Expr::Term(term("id", PredicateOp::Le, "19"));
    for max_rows in [1, 7, 19, 20] {
        let options = QueryOptions {
            filter: filter.clone(),
            projection: Some(vec!["id".into()]),
            ..QueryOptions::default()
        };
        let scan = ScanOptions::default();
        let plan = planned(Arc::clone(&source), &cache, None, "public.ordered", scan, options);
        let plan = plan.await.unwrap().unwrap();
        let mut delivered = Vec::new();
        let mut token = None;
        loop {
            let mut stream = match token.take() {
                None => plan.in_file_order(max_rows),
                Some(token) => plan.resume(token, max_rows).unwrap(),
            };
            let Some(batch) = stream.next().await else { break };
            let batch = batch.unwrap();
            let column = arrow::array::AsArray::as_primitive::<arrow::datatypes::Int32Type>(
                batch.column(0).as_ref(),
            );
            delivered.extend(column.values().iter().copied());
            token = Some(stream.resume_token());
        }
        assert_eq!(delivered, (1..=19).collect::<Vec<i32>>(), "max_rows {max_rows}");
    }
}
