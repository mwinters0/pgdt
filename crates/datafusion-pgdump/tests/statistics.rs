//! The statistics the provider hands DataFusion, against the answers a scan
//! gives (`docs/design/decisions.md`, "D89").
//!
//! **Each answer has its own oracle**, over the generated fixtures, and the
//! plan shape it changes is asserted beside it:
//!
//! - **An aggregate answered from statistics** is the same query with the
//!   rule that reads them taken out. DataFusion answers `COUNT(*)`,
//!   `COUNT(<column>)`, `COUNT(DISTINCT <column>)`, `MIN`, `MAX` and `SUM`
//!   from `Exact` statistics by replacing the aggregate with a literal, so a
//!   wrong `Exact` is a wrong answer with no error; a session whose physical
//!   optimizer does not carry `aggregate_statistics` reads every row instead,
//!   and the two must agree wherever reading the column answers at all —
//!   everywhere in the typed mode, which reads a value its column's type
//!   cannot hold as NULL; the refuse mode refuses a column holding one at
//!   planning, with the statistics and without them alike.
//! - **An estimate** — a row count, a byte size — is checked as the bound it
//!   claims to be: never below what the scan emits, over generated filters,
//!   and equal to it wherever it says `Exact`.
//! - **A declared ordering** has no blind session, since a wrong one changes
//!   the plan rather than a literal: every partition's rows are checked
//!   sorted under Arrow's own comparator, NULL placement included, and a sort
//!   on the column is checked to be gone exactly where one is declared.
//! - **A join's build side** is read off the plan, its answer off the blind
//!   session.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Array, ArrayRef, AsArray, RecordBatch};
use arrow::datatypes::{DataType, Schema};
use arrow::row::{RowConverter, SortField};
use arrow::util::display::{ArrayFormatter, FormatOptions};
use arrow::util::pretty::pretty_format_batches;
use datafusion::catalog::TableProvider;
use datafusion::common::stats::Precision;
use datafusion::common::{Column, DataFusionError, ScalarValue, Statistics};
use datafusion::execution::session_state::SessionStateBuilder;
use datafusion::logical_expr::{BinaryExpr, Expr, Operator, TableProviderFilterPushDown};
use datafusion::physical_expr::LexOrdering;
use datafusion::physical_expr::expressions::Column as ColumnExpr;
use datafusion::physical_optimizer::PhysicalOptimizerRule;
use datafusion::physical_plan::joins::{HashJoinExec, PartitionMode};
use datafusion::physical_plan::metrics::MetricValue;
use datafusion::physical_plan::statistics::{StatisticsArgs, StatisticsContext};
use datafusion::physical_plan::{ExecutionPlan, displayable, execute_stream_partitioned};
use datafusion::prelude::{SessionConfig, SessionContext};
use datafusion_pgdump::{PgDump, PgDumpOptions, PgDumpTable, register_dump};
use futures::StreamExt;
use pgdt_codec::{SchemaMode, UnrepresentableMode};
use pgdt_fixtures::{
    all_fixtures, fixtures_root, holds_inserts, parsed_copy, past_refused, sweep_request,
};
use pgdt_mapping::statistics::{
    RowGroupSize, StatisticsRequest, StatisticsSelection, StatisticsSizing,
};
use pgdt_model::{DiagnosticKind, Finding, TableName};
use pgdt_query::TableSelector;

/// A sink for a registration whose findings this target is not about.
fn ignore(_: &dyn Finding) {}

/// Every `default.sql`, and every flag set of the `statistics` schema — the
/// one whose tables are several blocks under `--load-via-partition-root`. What
/// the estimate and ordering targets plan over: each executes every table,
/// where the aggregate target plans over [`all_fixtures`].
fn planned_fixtures() -> Vec<PathBuf> {
    all_fixtures()
        .into_iter()
        .filter(|dump| {
            dump.file_stem().is_some_and(|stem| stem == "default")
                || dump.parent().is_some_and(|schema| schema.ends_with("statistics"))
        })
        .collect()
}

/// A group size several rows of every fixture table long, so a pushed filter
/// keeps some of a block's groups and not others.
const SMALL_GROUP: u64 = 1024;

/// Every statistic at [`SMALL_GROUP`], but for a column of `fixture` holding a
/// field PostgreSQL refuses, which a data-level parse fails on
/// (`refused::past_refused`).
fn in_small_groups(fixture: &Path) -> StatisticsRequest {
    let request = StatisticsRequest {
        selection: StatisticsSelection::DATA,
        sizing: StatisticsSizing::Stated(RowGroupSize::new(SMALL_GROUP).unwrap()),
    };
    past_refused(fixture, &request)
}

/// A session that reads the provider's statistics, and one that cannot, each
/// running a scan's partitions however DataFusion schedules them. **The blind
/// session's answer is the oracle, so it must be one answer**: no read
/// refuses a value its column's type cannot hold, so which partition runs
/// first moves only DataFusion's own ungrouped-aggregate dynamic filter,
/// which can lose a `MIN` the rows hold (`KD56`) and is off in both.
fn sessions() -> (SessionContext, SessionContext) {
    // upstream: UF1
    sessions_in(2, false)
}

/// [`sessions`], planning `partitions` partitions to a scan, every dynamic
/// filter DataFusion makes by default on.
fn sessions_at(partitions: usize) -> (SessionContext, SessionContext) {
    sessions_in(partitions, true)
}

fn sessions_in(partitions: usize, aggregate_filter: bool) -> (SessionContext, SessionContext) {
    let config =
        SessionConfig::new().with_target_partitions(partitions).with_batch_size(64).set_bool(
            "datafusion.optimizer.enable_aggregate_dynamic_filter_pushdown",
            aggregate_filter,
        );
    let defaults = SessionContext::new_with_config(config.clone());
    let all = defaults.state().physical_optimizers().to_vec();
    let blind: Vec<_> =
        all.iter().filter(|rule| rule.name() != "aggregate_statistics").cloned().collect();
    assert_eq!(
        blind.len() + 1,
        all.len(),
        "`aggregate_statistics` is the rule that reads a source's statistics"
    );
    let session = |rules: Vec<Arc<dyn PhysicalOptimizerRule + Send + Sync>>| {
        SessionContext::new_with_state(
            SessionStateBuilder::new_with_default_features()
                .with_config(config.clone())
                .with_physical_optimizer_rules(rules)
                .build(),
        )
    };
    (session(all), session(blind))
}

/// A SQL identifier, quoted.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn from(catalog: &str, table: &TableName) -> String {
    format!(
        "{}.{}.{}",
        quoted(catalog),
        quoted(table.schema.as_deref().unwrap_or(datafusion_pgdump::UNQUALIFIED_SCHEMA)),
        quoted(&table.table)
    )
}

/// `dump` registered in both sessions, and the catalog each database took.
fn register_in(
    sessions: (&SessionContext, &SessionContext),
    dump: &Arc<PgDump>,
) -> Vec<(Option<String>, String)> {
    let databases = dump.databases();
    let name = matches!(databases.as_slice(), [None] | []).then_some("dump");
    let catalogs = register_dump(sessions.0, name, dump, Arc::new(ignore)).unwrap();
    register_dump(sessions.1, name, dump, Arc::new(ignore)).unwrap();
    databases.into_iter().zip(catalogs).collect()
}

/// What refused a query. A value its column's type cannot hold (D96), or
/// one that does not decode (`KD2`'s), is named by its table, column and type
/// alone: no query promises which of its partitions' refusals it reports
/// (`docs/design/decisions.md`, "D52"), so a row offset and a value are
/// load's to choose. Anything else keeps its
/// whole text.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Unreadable { table: String, column: String, declared_type: String },
    Undecodable { table: String, column: String, declared_type: String },
    Other(String),
}

impl Refusal {
    fn of(err: &DataFusionError) -> Refusal {
        let mut cause: Option<&dyn std::error::Error> = Some(err);
        while let Some(err) = cause {
            match err.downcast_ref() {
                Some(pgdt_core::Error::Unrepresentable {
                    table, column, declared_type, ..
                }) => {
                    return Refusal::Unreadable {
                        table: table.clone(),
                        column: column.clone(),
                        declared_type: declared_type.clone(),
                    };
                }
                Some(pgdt_core::Error::FieldDecode { table, column, declared_type, .. }) => {
                    return Refusal::Undecodable {
                        table: table.clone(),
                        column: column.clone(),
                        declared_type: declared_type.clone(),
                    };
                }
                _ => {}
            }
            cause = err.source();
        }
        Refusal::Other(err.to_string())
    }
}

async fn rows(ctx: &SessionContext, sql: &str) -> Result<Vec<RecordBatch>, Refusal> {
    match ctx.sql(sql).await {
        Ok(frame) => frame.collect().await.map_err(|err| Refusal::of(&err)),
        Err(err) => Err(Refusal::of(&err)),
    }
}

fn rendered(batches: &Result<Vec<RecordBatch>, Refusal>) -> String {
    match batches {
        Ok(batches) => pretty_format_batches(batches).unwrap().to_string(),
        Err(Refusal::Unreadable { table, column, declared_type }) => {
            format!("refused: {table}.{column} holds a value `{declared_type}` cannot")
        }
        Err(Refusal::Undecodable { table, column, declared_type }) => {
            format!(
                "refused: {table}.{column} holds a value that does not decode as `{declared_type}`"
            )
        }
        Err(Refusal::Other(err)) => format!("refused: {err}"),
    }
}

/// The aggregate's answer with and without the statistics, and a note of
/// whether the statistics actually answered it. A query the refuse mode
/// refuses is refused at planning in both sessions alike, before anything
/// is asked of the statistics (`docs/design/decisions.md`, "D99"). One the
/// statistics answer may answer where reading the rows raises a value that
/// does not decode, which they never read ("D54"), their NULL counts kept
/// where a value fails to decode ("D89").
async fn agrees(reading: &SessionContext, blind: &SessionContext, sql: &str) -> Answer {
    let from_statistics = rows(reading, sql).await;
    let from_rows = rows(blind, sql).await;
    if matches!(&from_statistics, Err(Refusal::Unreadable { .. })) {
        assert_eq!(
            rendered(&from_statistics),
            rendered(&from_rows),
            "`{sql}` refused with the statistics, and otherwise without them"
        );
        return Answer::Refused;
    }
    let plan = reading.sql(sql).await.unwrap().create_physical_plan().await.unwrap();
    let answered = !datafusion::physical_plan::displayable(plan.as_ref())
        .indent(false)
        .to_string()
        .contains("PgDumpExec");
    if answered && from_statistics.is_ok() && matches!(from_rows, Err(Refusal::Undecodable { .. }))
    {
        return Answer::Unread;
    }
    assert_eq!(
        rendered(&from_statistics),
        rendered(&from_rows),
        "`{sql}` answered differently with the statistics than without them"
    );
    if answered { Answer::FromStatistics } else { Answer::FromRows }
}

/// Where an aggregate's answer came from, and what it was checked against.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Answer {
    /// The plan read the rows; nothing was asked of the statistics.
    FromRows,
    /// The statistics answered, and the rows agreed.
    FromStatistics,
    /// Both sessions refused, at planning, alike.
    Refused,
    /// The statistics answered, and reading the rows raises a value that
    /// does not decode.
    Unread,
}

impl Answer {
    fn answered(self) -> bool {
        self == Answer::FromStatistics
    }
}

/// Which of the statistics' answers one schema mode's pass saw, so a build
/// that hands none over fails rather than passing vacuously.
#[derive(Default, Debug)]
struct Seen {
    count: bool,
    null_count: bool,
    bound: bool,
    /// A `MIN` over a text or binary column, whose stored lower bound may be
    /// a clipped prefix and says whether it is.
    text_min: bool,
    distinct: bool,
    sum: bool,
    refused: bool,
    /// A `COUNT(<column>)` the statistics answered where the rows raise.
    unread: bool,
}

impl Seen {
    fn or(self, other: Seen) -> Seen {
        Seen {
            count: self.count || other.count,
            null_count: self.null_count || other.null_count,
            bound: self.bound || other.bound,
            text_min: self.text_min || other.text_min,
            distinct: self.distinct || other.distinct,
            sum: self.sum || other.sum,
            refused: self.refused || other.refused,
            unread: self.unread || other.unread,
        }
    }
}

/// `fixtures` grouped by major, each group checked by `check` on a thread of
/// its own, so a sweep over six majors takes about one major's time. Each
/// thread runs one current-thread runtime, as `#[tokio::test]` does.
fn per_major<T, F, Fut>(fixtures: Vec<PathBuf>, check: F) -> Vec<T>
where
    F: Fn(Vec<PathBuf>) -> Fut + Sync,
    Fut: Future<Output = T>,
    T: Send,
{
    let mut majors: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for fixture in fixtures {
        let major = fixture.parent().and_then(Path::parent).unwrap().to_path_buf();
        majors.entry(major).or_default().push(fixture);
    }
    let check = &check;
    std::thread::scope(|scope| {
        let workers: Vec<_> = majors
            .into_values()
            .map(|group| {
                scope.spawn(move || {
                    let runtime =
                        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                    runtime.block_on(check(group))
                })
            })
            .collect();
        workers.into_iter().map(|worker| worker.join().unwrap()).collect()
    })
}

/// `dump` opened in `schema_mode` and registered in a reading and a blind
/// session.
async fn opened(
    copy: &Path,
    schema_mode: SchemaMode,
) -> (Arc<PgDump>, SessionContext, SessionContext, Vec<(Option<String>, String)>) {
    opened_in(copy, schema_mode, UnrepresentableMode::Null).await
}

/// [`opened`], reading a value its column's type cannot hold as `mode` says.
async fn opened_in(
    copy: &Path,
    schema_mode: SchemaMode,
    unrepresentable: UnrepresentableMode,
) -> (Arc<PgDump>, SessionContext, SessionContext, Vec<(Option<String>, String)>) {
    let options = PgDumpOptions { schema_mode, unrepresentable, ..PgDumpOptions::default() };
    let dump = PgDump::open(copy.to_str().unwrap(), options).await.unwrap();
    let (reading, blind) = sessions();
    let catalogs = register_in((&reading, &blind), &dump);
    (dump, reading, blind, catalogs)
}

/// Every table's `COUNT(*)`, and every column's `COUNT`, `MIN` and `MAX`, of
/// `dump` asked of both sessions.
async fn every_aggregate(
    dump: &Arc<PgDump>,
    (reading, blind): (&SessionContext, &SessionContext),
    catalogs: &[(Option<String>, String)],
    seen: &mut Seen,
) {
    for table in dump.tables() {
        let catalog =
            catalogs.iter().find(|(database, _)| *database == table.database).unwrap().1.clone();
        let from = from(&catalog, table);
        let provider = dump.table(&TableSelector::from(table), &table.table, Arc::new(ignore));
        // A partition written through its root is refused, and so is a
        // TimescaleDB chunk whose rows are compressed and each table reading
        // one, a table reaching an `INSERT` statement no read takes, and one
        // with descendants whose TimescaleDB catalog does not read — a plain
        // run's, naming `column<N>` — its catalog leaving each unlisted
        // (`KD158`, `KD159`).
        if let Err(error) = &provider
            && let datafusion_pgdump::Refusal::Library(
                pgdt_core::Error::PartitionThroughRoot { .. }
                | pgdt_core::Error::CompressedChunks { .. }
                | pgdt_core::Error::InsertStatementUnread { .. }
                | pgdt_core::Error::TimescaleCatalogUnreadable { .. },
            ) = error.refusal()
        {
            continue;
        }
        let provider = provider.unwrap();
        seen.count |=
            agrees(reading, blind, &format!("SELECT COUNT(*) FROM {from}")).await.answered();
        for field in provider.resolved_schema().schema().fields() {
            let column = quoted(field.name());
            // `COUNT(c)` is the table's rows less the column's NULLs, so it
            // reads the null count rather than a bound.
            let sql = format!("SELECT COUNT({column}) FROM {from}");
            let answer = agrees(reading, blind, &sql).await;
            seen.null_count |= answer.answered();
            seen.refused |= answer == Answer::Refused;
            seen.unread |= answer == Answer::Unread;
            // DataFusion plans no `MIN`/`MAX` over a list or a struct, in
            // either session, so there is nothing to compare.
            if matches!(
                field.data_type(),
                DataType::List(_) | DataType::LargeList(_) | DataType::Struct(_)
            ) {
                continue;
            }
            let bytes = matches!(
                field.data_type(),
                DataType::Utf8View | DataType::Utf8 | DataType::Binary | DataType::BinaryView
            );
            for op in ["MIN", "MAX"] {
                let sql = format!("SELECT {op}({column}) FROM {from}");
                let answer = agrees(reading, blind, &sql).await;
                seen.bound |= answer.answered();
                seen.text_min |= bytes && op == "MIN" && answer.answered();
            }
            // Asked of every column the rows can answer it for, statistics or
            // none: a `SUM` is answered from an `Exact` sum, a distinct count
            // from an `Exact` distinct count. A lone `COUNT(DISTINCT c)` is
            // planned as a count over `GROUP BY c`, whose rows are never
            // `Exact`, so it is asked beside `COUNT(*)`, which keeps it an
            // aggregate of its own.
            let sql = format!("SELECT COUNT(DISTINCT {column}), COUNT(*) FROM {from}");
            seen.distinct |= agrees(reading, blind, &sql).await.answered();
            if field.data_type().is_numeric() {
                let sql = format!("SELECT SUM({column}) FROM {from}");
                seen.sum |= agrees(reading, blind, &sql).await.answered();
            }
        }
    }
}

/// **Typed, typed refusing, untyped, and as text**, as the provider's other
/// targets are, each read against the rows, bounds included (D89): the
/// refusing pass refuses a column holding a value its type cannot hold at
/// planning, with the statistics and without them alike (D99); the typed
/// mode, reading such a value as NULL, the untyped mode, reading such a
/// column as its text and none of its bounds, and the text pass refuse
/// nothing (D98).
#[test]
fn statistics_never_change_an_answer() {
    let seen = per_major(all_fixtures(), |fixtures| async move {
        let scratch = tempfile::tempdir().unwrap();
        let (mut typed, mut refusing, mut untyped, mut strings) =
            (Seen::default(), Seen::default(), Seen::default(), Seen::default());
        for fixture in fixtures {
            let copy = parsed_copy(&fixture, scratch.path(), &sweep_request(&fixture)).await;
            let (text_dump, text_reading, text_blind, text_catalogs) =
                opened(&copy, SchemaMode::Strings).await;
            let (dump, reading, blind, catalogs) = opened(&copy, SchemaMode::Typed).await;
            every_aggregate(&dump, (&reading, &blind), &catalogs, &mut typed).await;
            let refuse = UnrepresentableMode::Refuse;
            let (dump, reading, blind, catalogs) =
                opened_in(&copy, SchemaMode::Typed, refuse).await;
            every_aggregate(&dump, (&reading, &blind), &catalogs, &mut refusing).await;
            let text = UnrepresentableMode::Text;
            let (dump, reading, blind, catalogs) = opened_in(&copy, SchemaMode::Typed, text).await;
            every_aggregate(&dump, (&reading, &blind), &catalogs, &mut untyped).await;
            every_aggregate(&text_dump, (&text_reading, &text_blind), &text_catalogs, &mut strings)
                .await;
        }
        (typed, strings, refusing.refused, untyped.refused)
    });
    let (typed, strings, refused, untyped_refused) = seen.into_iter().fold(
        (Seen::default(), Seen::default(), false, false),
        |(typed, strings, refused, untyped), (t, s, r, u)| {
            (typed.or(t), strings.or(s), refused || r, untyped || u)
        },
    );
    for (mode, seen) in [(SchemaMode::Typed, &typed), (SchemaMode::Strings, &strings)] {
        assert!(seen.count, "no `COUNT(*)` was answered from the statistics ({mode:?})");
        assert!(
            seen.null_count,
            "no `COUNT(<column>)` was answered from the statistics ({mode:?})"
        );
        assert!(seen.bound, "no `MIN`/`MAX` was answered from the statistics ({mode:?})");
        assert!(
            seen.text_min,
            "no text or binary `MIN` was answered from the statistics ({mode:?})"
        );
        assert!(
            seen.distinct,
            "no `COUNT(DISTINCT <column>)` was answered from the statistics ({mode:?})"
        );
    }
    // A text column has no `SUM`, so only the typed pass asks one.
    assert!(typed.sum, "no `SUM` was answered from the statistics");
    // Populated by `KD2`'s shape alone, so closing it turns this red.
    assert!(typed.unread, "no `COUNT(<column>)` was answered past a value that does not decode");
    assert!(refused, "no refusing `COUNT(<column>)` over a refusing column was checked");
    assert!(!typed.refused, "a typed read refused: {typed:?}");
    assert!(!untyped_refused, "an untyped read refused");
    assert!(!strings.refused, "a text read refused: {strings:?}");
}

/// **An extreme answers exactly where its stored bound is the value**: a text
/// minimum longer than a stored value may be is kept as a prefix, says so and
/// is read, while a column's whole one answers; and a float column holding
/// both zeros at an extreme answers with the one `total_cmp` picks, whichever
/// was seen first. Each answer is the blind session's.
#[tokio::test]
async fn an_extreme_answers_where_its_stored_bound_is_the_value() {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = fixtures_root().join("16/statistics/default.sql");
    let copy = parsed_copy(&fixture, scratch.path(), &sweep_request(&fixture)).await;
    let dump = PgDump::open(copy.to_str().unwrap(), PgDumpOptions::default()).await.unwrap();
    let (reading, blind) = sessions();
    register_in((&reading, &blind), &dump);
    let expected = [
        ("MIN", "v", "long_min", Answer::FromRows),
        ("MIN", "vc", "long_min", Answer::FromRows),
        ("MAX", "v", "long_min", Answer::FromStatistics),
        ("MIN", "c_text", "ordered", Answer::FromStatistics),
        ("MIN", "min_pos_first", "zeros", Answer::FromStatistics),
        ("MIN", "min_neg_first", "zeros", Answer::FromStatistics),
        ("MIN", "r_min_pos_first", "zeros", Answer::FromStatistics),
        ("MAX", "max_neg_first", "zeros", Answer::FromStatistics),
        ("MAX", "max_pos_first", "zeros", Answer::FromStatistics),
        ("MAX", "r_max_neg_first", "zeros", Answer::FromStatistics),
    ];
    for (op, column, table, answer) in expected {
        let aggregate = format!("{op}({column})");
        let sql = format!("SELECT {aggregate} FROM \"dump\".public.{table}");
        assert_eq!(agrees(&reading, &blind, &sql).await, answer, "{sql}");
    }
}

/// **An enum's extremes answer in its labels' text order, as scalars of its
/// own `Dictionary`**: `public.moods.m` holds `happy`, `ok` and `sad`,
/// declared `sad`, `ok`, `happy`, so the extremes DataFusion takes are the
/// declared order's reversed.
///
/// - `MIN(m), MAX(m)` answers from statistics, and the blind session agrees.
/// - Each alone is asked uncoerced, of the scan's own column: SQL's lone
///   `MIN(m)` aggregates a cast to text, which `aggregate_statistics` reads
///   nothing through, so SQL can only ever read the rows for it. Each answers
///   with the value and the type reading the rows gives.
/// - A filter DataFusion evaluates above the scan is planned over the table,
///   and its statistics keep the enum's bounds in the column's type.
#[tokio::test]
async fn an_enum_s_extremes_answer_in_label_text_order() {
    use datafusion::functions_aggregate::min_max::{max_udaf, min_udaf};
    use datafusion::physical_expr::PhysicalExpr;
    use datafusion::physical_expr::aggregate::AggregateExprBuilder;
    use datafusion::physical_optimizer::PhysicalOptimizerRule;
    use datafusion::physical_optimizer::aggregate_statistics::AggregateStatistics;
    use datafusion::physical_plan::aggregates::{AggregateExec, AggregateMode, PhysicalGroupBy};
    use datafusion::physical_plan::coalesce_partitions::CoalescePartitionsExec;

    let scratch = tempfile::tempdir().unwrap();
    let fixture = fixtures_root().join("16/statistics/default.sql");
    let copy = parsed_copy(&fixture, scratch.path(), &sweep_request(&fixture)).await;
    let (dump, reading, blind, _) = opened(&copy, SchemaMode::Typed).await;
    let both = "SELECT MIN(m), MAX(m) FROM \"dump\".public.moods";
    assert_eq!(agrees(&reading, &blind, both).await, Answer::FromStatistics, "{both}");

    let table = dump
        .table(&TableSelector::named("moods").in_schema("public"), "moods", Arc::new(ignore))
        .unwrap();
    let m = table.schema().index_of("m").unwrap();
    let enum_type = table.schema().field(m).data_type().clone();
    let state = reading.state();
    let scan = table.scan(&state, None, &[], None).await.unwrap();
    let extreme = async |plan: Arc<dyn ExecutionPlan>| {
        let batches = datafusion::physical_plan::collect(plan, reading.task_ctx()).await.unwrap();
        let [batch] = batches.as_slice() else { panic!("{batches:?}") };
        ScalarValue::try_from_array(batch.column(0), 0).unwrap()
    };
    for (udaf, expected) in [(min_udaf(), "happy"), (max_udaf(), "sad")] {
        let name = udaf.name().to_string();
        let argument: Arc<dyn PhysicalExpr> = Arc::new(ColumnExpr::new("m", m));
        let aggregate = AggregateExprBuilder::new(udaf, vec![argument])
            .schema(scan.schema())
            .alias(&name)
            .build()
            .unwrap();
        let input: Arc<dyn ExecutionPlan> =
            Arc::new(CoalescePartitionsExec::new(Arc::clone(&scan)));
        let plan: Arc<dyn ExecutionPlan> = Arc::new(
            AggregateExec::try_new(
                AggregateMode::Single,
                PhysicalGroupBy::new_single(vec![]),
                vec![Arc::new(aggregate)],
                vec![None],
                input,
                scan.schema(),
            )
            .unwrap(),
        );
        let options = state.config().options();
        let answered = AggregateStatistics::new().optimize(Arc::clone(&plan), options).unwrap();
        let shown = displayable(answered.as_ref()).indent(false).to_string();
        assert!(!shown.contains("PgDumpExec"), "a lone {name}(m) was not answered:\n{shown}");
        let (from_statistics, from_rows) = (extreme(answered).await, extreme(plan).await);
        assert_eq!(from_statistics, from_rows, "{name}(m)");
        assert_eq!(from_statistics.data_type(), enum_type, "{name}(m)");
        assert_eq!(from_statistics.to_string(), expected, "{name}(m)");
    }

    let filtered = "SELECT id, m FROM \"dump\".public.moods WHERE id % 2 = 1 ORDER BY id";
    agrees(&reading, &blind, filtered).await;
    let plan = reading.sql(filtered).await.unwrap().create_physical_plan().await.unwrap();
    let shown = displayable(plan.as_ref()).indent(false).to_string();
    assert!(shown.contains("FilterExec"), "the filter was not left above the scan:\n{shown}");
    let statistics =
        StatisticsContext::new().compute(plan.as_ref(), &StatisticsArgs::new()).unwrap();
    let bounds = &statistics.column_statistics[1];
    for bound in [&bounds.min_value, &bounds.max_value] {
        let bound_type = bound.get_value().map(ScalarValue::data_type);
        assert_eq!(bound_type.as_ref(), Some(&enum_type), "{filtered}: {bounds:?}");
    }
}

/// A filter cuts rows out of the scan, so the table's own counts and extremes
/// stop describing what it emits and nothing may be answered from them.
#[tokio::test]
async fn a_filtered_scan_answers_nothing_from_the_table_s_statistics() {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = fixtures_root().join("16/types/default.sql");
    let copy = parsed_copy(&fixture, scratch.path(), &sweep_request(&fixture)).await;
    let dump = PgDump::open(copy.to_str().unwrap(), PgDumpOptions::default()).await.unwrap();
    let (reading, blind) = sessions();
    register_in((&reading, &blind), &dump);
    let unfiltered = "SELECT COUNT(*), MIN(id), MAX(id) FROM \"dump\".public.t_int";
    assert!(
        agrees(&reading, &blind, unfiltered).await.answered(),
        "the unfiltered aggregate is the control, and it must answer from the statistics"
    );
    for filtered in
        [format!("{unfiltered} WHERE id > 0"), format!("{unfiltered} WHERE v_integer < 100")]
    {
        assert!(
            !agrees(&reading, &blind, &filtered).await.answered(),
            "`{filtered}` was answered from statistics describing the unfiltered table"
        );
    }
}

/// A fetch cuts rows off the scan the same way. Asked of the plan rather than
/// through SQL: DataFusion keeps a limit node of its own above the scan and
/// would hide a scan that answered wrongly, and `scan`'s own `limit` argument
/// is what this pins.
#[tokio::test]
async fn a_fetched_or_filtered_plan_states_no_exact_statistic() {
    use datafusion::catalog::TableProvider;
    use datafusion::common::stats::Precision;
    use datafusion::physical_plan::statistics::{StatisticsArgs, StatisticsContext};
    use datafusion::prelude::{col, lit};

    let scratch = tempfile::tempdir().unwrap();
    let fixture = fixtures_root().join("16/types/default.sql");
    let copy = parsed_copy(&fixture, scratch.path(), &sweep_request(&fixture)).await;
    let dump = PgDump::open(copy.to_str().unwrap(), PgDumpOptions::default()).await.unwrap();
    let (reading, _blind) = sessions();
    let table = dump.table(&TableSelector::named("t_int"), "t_int", Arc::new(ignore)).unwrap();
    let state = reading.state();
    let statistics = async |limit, filters: Vec<datafusion::prelude::Expr>| {
        let plan = table.scan(&state, None, &filters, limit).await.unwrap();
        StatisticsContext::new().compute(plan.as_ref(), &StatisticsArgs::new()).unwrap()
    };

    let whole = statistics(None, vec![]).await;
    assert!(
        matches!(whole.num_rows, Precision::Exact(rows) if rows > 1),
        "the control must state the table's rows exactly: {:?}",
        whole.num_rows
    );
    assert!(
        matches!(whole.column_statistics[0].min_value, Precision::Exact(_)),
        "the control must state `id`'s minimum exactly: {:?}",
        whole.column_statistics[0].min_value
    );

    for (what, statistics) in [
        ("a fetch", statistics(Some(1), vec![]).await),
        ("a filter", statistics(None, vec![col("id").gt(lit(0))]).await),
    ] {
        assert!(
            !matches!(statistics.num_rows, Precision::Exact(_)),
            "{what} left the row count exact: {:?}",
            statistics.num_rows
        );
        for column in &statistics.column_statistics {
            assert!(
                !matches!(column.min_value, Precision::Exact(_))
                    && !matches!(column.max_value, Precision::Exact(_))
                    && !matches!(column.null_count, Precision::Exact(_)),
                "{what} left a column statistic exact: {column:?}"
            );
        }
    }
}

/// A distinct count is `Exact` where every group of every block kept a
/// dictionary of the texts the column emits, and `Absent` everywhere else —
/// never the union's size as a guess (`docs/design/decisions.md`, "D89").
/// Each `Exact` one answers `COUNT(DISTINCT)`, which the blind session reads
/// back; the aggregate target asks every column, and this one pins which
/// qualify.
#[tokio::test]
async fn a_distinct_count_is_exact_only_where_every_group_kept_a_dictionary_of_emitted_text() {
    let scratch = tempfile::tempdir().unwrap();
    let spans = fixtures_root().join("16/statistics/load-via-partition-root.sql");
    let spans = parsed_copy(&spans, scratch.path(), &sweep_request(&spans)).await;
    let types = fixtures_root().join("16/types/default.sql");
    let types = parsed_copy(&types, scratch.path(), &sweep_request(&types)).await;
    // `public.spans` is three blocks. `tint`'s union is larger than any one
    // block's, `small` holds NULLs, and `stamp` wrote one instant from two
    // offsets. `wide` overflows every block's dictionaries and `mixed` the
    // third's; `id` has more values than a group keeps; `padded` and `bare`
    // are `character`, whose entries give up the blanks they emit.
    let exact = [("tint", 9), ("colour", 4), ("flag", 2), ("small", 5), ("stamp", 2)];
    let absent = ["wide", "mixed", "id", "padded", "bare"];
    for schema_mode in [SchemaMode::Typed, SchemaMode::Strings] {
        let (dump, reading, blind, _) = opened(&spans, schema_mode).await;
        let table = dump
            .table(&TableSelector::named("spans").in_schema("public"), "spans", Arc::new(ignore))
            .unwrap();
        let state = reading.state();
        let plan = table.scan(&state, None, &[], None).await.unwrap();
        let statistics =
            StatisticsContext::new().compute(plan.as_ref(), &StatisticsArgs::new()).unwrap();
        let distinct = |name: &str| {
            let index = table.schema().index_of(name).unwrap();
            statistics.column_statistics[index].distinct_count
        };
        for (name, count) in exact {
            assert_eq!(distinct(name), Precision::Exact(count), "{name} ({schema_mode:?})");
            let sql = format!("SELECT COUNT(DISTINCT {name}), COUNT(*) FROM \"dump\".public.spans");
            assert!(agrees(&reading, &blind, &sql).await.answered(), "{sql} ({schema_mode:?})");
        }
        for name in absent {
            assert_eq!(distinct(name), Precision::Absent, "{name} ({schema_mode:?})");
            let sql = format!("SELECT COUNT(DISTINCT {name}), COUNT(*) FROM \"dump\".public.spans");
            assert!(!agrees(&reading, &blind, &sql).await.answered(), "{sql} ({schema_mode:?})");
        }
    }
    // An enum's `COUNT(DISTINCT)` is an `Int64` and counts labels, so it
    // answers. So does an `interval`, a `MonthDayNano` distinct wherever its
    // text is.
    let (_dump, reading, blind, _) = opened(&types, SchemaMode::Typed).await;
    for (column, table) in [("v_mood", "t_enum_domain"), ("v_interval", "t_interval")] {
        let sql = format!("SELECT COUNT(DISTINCT {column}), COUNT(*) FROM \"dump\".public.{table}");
        assert!(agrees(&reading, &blind, &sql).await.answered(), "{sql}");
    }
}

/// **A sum answers where every group of every block kept one, wrapped as
/// DataFusion's `SUM` wraps** (`docs/design/decisions.md`, "D91"): over
/// `public.spans` read as three blocks, every integer, `oid` and typmodded
/// `numeric` column answers — `big` wrapping the `Int64` every integer is
/// summed as, `i2` and `i4` passing their own types, and `huge` wrapping
/// `Decimal128` — and the blind session reads each back, as does a column
/// holding a `NaN`, read as NULL. A float and a column holding no non-NULL
/// value state no sum, and are read.
#[tokio::test]
async fn a_sum_answers_where_every_group_kept_one() {
    let scratch = tempfile::tempdir().unwrap();
    let spans = fixtures_root().join("16/statistics/load-via-partition-root.sql");
    let spans = parsed_copy(&spans, scratch.path(), &sweep_request(&spans)).await;
    let default = fixtures_root().join("16/statistics/default.sql");
    let default = parsed_copy(&default, scratch.path(), &sweep_request(&default)).await;
    let types = fixtures_root().join("16/types/default.sql");
    let types = parsed_copy(&types, scratch.path(), &sweep_request(&types)).await;
    let summed = ["part", "id", "gappy", "small", "i2", "i4", "big", "ident", "amount", "huge"];
    let unsummed = [
        (&spans, "spans", "stamp"),
        (&default, "zeros", "min_pos_first"),
        (&default, "zeros", "r_min_pos_first"),
        (&default, "ordered", "all_null"),
    ];
    let checks = summed.iter().map(|column| (&spans, "spans", *column, true));
    // A `NaN` the typed mode reads as NULL is left out of the sum (D98).
    let checks = checks.chain([(&types, "t_numeric", "v_small", true)]);
    let checks = checks.chain(unsummed.into_iter().map(|(dump, t, c)| (dump, t, c, false)));
    for (copy, table_name, column, answers) in checks {
        let (dump, reading, blind, _) = opened(copy, SchemaMode::Typed).await;
        let table = dump
            .table(
                &TableSelector::named(table_name).in_schema("public"),
                table_name,
                Arc::new(ignore),
            )
            .unwrap();
        let plan = table.scan(&reading.state(), None, &[], None).await.unwrap();
        let statistics =
            StatisticsContext::new().compute(plan.as_ref(), &StatisticsArgs::new()).unwrap();
        let sum = &statistics.column_statistics[table.schema().index_of(column).unwrap()].sum_value;
        let what = format!("{table_name}.{column}");
        assert_eq!(matches!(sum, Precision::Exact(_)), answers, "{what}: {sum:?}");
        let sql = format!("SELECT SUM({column}) FROM \"dump\".public.{table_name}");
        if column == "stamp" {
            continue;
        }
        assert_eq!(agrees(&reading, &blind, &sql).await.answered(), answers, "{sql}");
    }
}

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

/// Every batch of `plan`, partition by partition, or the error reading one
/// raised.
async fn partitions_of(
    ctx: &SessionContext,
    plan: Arc<dyn ExecutionPlan>,
) -> datafusion::error::Result<Vec<Vec<RecordBatch>>> {
    let mut partitions = Vec::new();
    for mut stream in execute_stream_partitioned(plan, ctx.task_ctx())? {
        let mut batches = Vec::new();
        while let Some(batch) = stream.next().await {
            batches.push(batch?);
        }
        partitions.push(batches);
    }
    Ok(partitions)
}

/// The columns of `table` a scan can read — every one but a column holding a
/// value its Arrow type cannot (D96), which fails the read of any plan
/// projecting it — by index, in schema order.
async fn readable_columns(ctx: &SessionContext, table: &PgDumpTable) -> Vec<usize> {
    let state = ctx.state();
    let mut readable = Vec::new();
    for index in 0..table.schema().fields().len() {
        let plan = table.scan(&state, Some(&vec![index]), &[], None).await.unwrap();
        if partitions_of(ctx, plan).await.is_ok() {
            readable.push(index);
        }
    }
    readable
}

/// The bytes a column emits over `arrays`, its every batch, by the measure a
/// byte-size statistic is checked against: its width for every row of a
/// fixed-width type and a bit a row of a boolean; the length of every non-null
/// value of a variable-width one — the values' own bytes, not the buffers
/// holding them, a view's living in a buffer the batches share
/// (`docs/design/decisions.md`, "D46"); and a dictionary's keys and the values
/// each batch's dictionary holds. `None` for a type with no measure here,
/// where a stated byte size fails the check rather than passing it.
fn emitted_bytes(arrays: &[&dyn Array]) -> Option<usize> {
    if arrays.first().is_some_and(|array| *array.data_type() == DataType::Boolean) {
        return Some(arrays.iter().map(|array| array.len()).sum::<usize>().div_ceil(8));
    }
    arrays.iter().map(|array| batch_bytes(*array)).sum()
}

/// [`emitted_bytes`] of one batch, for a type measured batch by batch.
fn batch_bytes(array: &dyn Array) -> Option<usize> {
    let data_type = array.data_type();
    if let Some(width) = data_type.primitive_width() {
        return Some(array.len() * width);
    }
    match data_type {
        DataType::FixedSizeBinary(width) => Some(array.len() * *width as usize),
        DataType::Utf8View => Some(array.as_string_view().iter().flatten().map(str::len).sum()),
        DataType::Utf8 => Some(array.as_string::<i32>().iter().flatten().map(str::len).sum()),
        DataType::BinaryView => {
            Some(array.as_binary_view().iter().flatten().map(<[u8]>::len).sum())
        }
        DataType::Binary => Some(array.as_binary::<i32>().iter().flatten().map(<[u8]>::len).sum()),
        DataType::Dictionary(..) => {
            let dictionary = array.as_any_dictionary();
            Some(batch_bytes(dictionary.keys())? + batch_bytes(dictionary.values().as_ref())?)
        }
        _ => None,
    }
}

/// A count a statistic states against the one the scan emitted: equal where
/// it says `Exact`, never below where it says `Inexact` — a bound, not a
/// guess.
fn bounds(what: &str, stated: &Precision<usize>, emitted: Option<usize>) {
    if matches!(stated, Precision::Absent) {
        return;
    }
    let emitted = emitted.unwrap_or_else(|| panic!("{what}: stated {stated:?} with no measure"));
    match stated {
        Precision::Exact(stated) => assert_eq!(*stated, emitted, "{what}: an exact count"),
        Precision::Inexact(stated) => {
            assert!(*stated >= emitted, "{what}: {stated} is below the {emitted} the scan emits")
        }
        Precision::Absent => {}
    }
}

/// `statistics` against the batches they describe: the rows, the total bytes
/// and each column's bytes.
fn check_estimates(what: &str, statistics: &Statistics, batches: &[RecordBatch]) {
    let rows = batches.iter().map(RecordBatch::num_rows).sum();
    bounds(&format!("{what}: rows"), &statistics.num_rows, Some(rows));
    let columns = statistics.column_statistics.len();
    let per_column: Vec<Option<usize>> = (0..columns)
        .map(|i| {
            let arrays: Vec<&dyn Array> =
                batches.iter().map(|batch| batch.column(i).as_ref()).collect();
            emitted_bytes(&arrays)
        })
        .collect();
    let total = per_column.iter().copied().sum::<Option<usize>>();
    bounds(&format!("{what}: total bytes"), &statistics.total_byte_size, total);
    for (i, column) in statistics.column_statistics.iter().enumerate() {
        bounds(&format!("{what}: column {i}'s bytes"), &column.byte_size, per_column[i]);
    }
}

/// Where rows were taken out — by a filter or a fetch — no column statistic
/// can be `Exact`: each describes the rows before.
fn nothing_exact_per_column(what: &str, statistics: &Statistics) {
    for column in &statistics.column_statistics {
        let exact = matches!(column.null_count, Precision::Exact(_))
            || matches!(column.min_value, Precision::Exact(_))
            || matches!(column.max_value, Precision::Exact(_))
            || matches!(column.sum_value, Precision::Exact(_))
            || matches!(column.distinct_count, Precision::Exact(_))
            || matches!(column.byte_size, Precision::Exact(_));
        assert!(!exact, "{what}: a column statistic is exact past a filter or fetch: {column:?}");
    }
}

fn column(name: &str) -> Expr {
    Expr::Column(Column::new_unqualified(name))
}

fn binary(left: Expr, op: Operator, right: Expr) -> Expr {
    Expr::BinaryExpr(BinaryExpr::new(Box::new(left), op, Box::new(right)))
}

/// Up to three of `array`'s distinct non-null values, first, middle and last
/// in row order — a column's literals, drawn as `tests/pushdown.rs` draws
/// them.
fn literals(array: &ArrayRef) -> Vec<ScalarValue> {
    let options = FormatOptions::default();
    let formatter = ArrayFormatter::try_new(array.as_ref(), &options).unwrap();
    let mut seen = BTreeMap::new();
    for row in 0..array.len() {
        if array.is_valid(row) {
            seen.entry(formatter.value(row).to_string()).or_insert(row);
        }
    }
    let mut distinct: Vec<usize> = seen.into_values().collect();
    distinct.sort();
    let mut picks = match distinct.len() {
        0 => Vec::new(),
        n => vec![distinct[0], distinct[n / 2], distinct[n - 1]],
    };
    picks.dedup();
    picks.into_iter().map(|row| ScalarValue::try_from_array(array, row).unwrap()).collect()
}

const OPERATORS: [Operator; 6] =
    [Operator::Eq, Operator::NotEq, Operator::Lt, Operator::LtEq, Operator::Gt, Operator::GtEq];

/// Seeded trees over the terms a table pushes, as the library's
/// `tests/pruning.rs` builds its own.
fn random_tree(rng: &mut Rng, terms: &[Expr], depth: usize) -> Expr {
    let child = |rng: &mut Rng| random_tree(rng, terms, depth - 1);
    match if depth == 0 { 0 } else { rng.below(5) } {
        0 | 1 => terms[rng.below(terms.len())].clone(),
        2 => child(rng).and(child(rng)),
        3 => child(rng).or(child(rng)),
        _ => Expr::Not(Box::new(child(rng))),
    }
}

/// Random trees per table, beside each pushed term alone.
const TREES_PER_TABLE: usize = 12;

/// What the estimate target compared, so a sweep that compared nothing fails.
#[derive(Default, Debug)]
struct Estimates {
    filtered: usize,
    /// Scans whose filter pruned a group, where a bound from the kept groups
    /// differs from the table's.
    pruning: usize,
    /// Scans whose filter's row bound fell below the table's rows — each one
    /// a scan that pruned.
    tightened: usize,
    /// Filtered scans stating the bytes they emit.
    sized: usize,
    /// Filtered scans whose byte bound fell below the unfiltered scan's.
    shrunk: usize,
    /// Typed booleans stating `Exact` bytes, typed enums `Inexact` ones and
    /// typed nested columns none, unfiltered.
    booleans: usize,
    enums: usize,
    nested: usize,
    /// Unfiltered scans read as text, every one stating its total bytes.
    text_sized: usize,
}

/// **Which columns state their bytes**, unfiltered: read as text every one,
/// its text's length; typed, a boolean exactly, an enum as a bound, and a
/// nested column none (`docs/design/decisions.md`, "D91"). Checked against
/// the emitted bytes by [`check_estimates`]; counted into `seen` here.
fn which_are_sized(
    what: &str,
    schema_mode: SchemaMode,
    schema: &Schema,
    statistics: &Statistics,
    seen: &mut Estimates,
) {
    for (field, column) in schema.fields().iter().zip(&statistics.column_statistics) {
        let (stated, what) = (&column.byte_size, format!("{what}: {}'s bytes", field.name()));
        match (schema_mode, field.data_type()) {
            (SchemaMode::Strings, _) => {
                assert!(matches!(stated, Precision::Inexact(_)), "{what}: {stated:?}");
            }
            (_, DataType::Boolean) => {
                assert!(matches!(stated, Precision::Exact(_)), "{what}: {stated:?}");
                seen.booleans += 1;
            }
            (_, DataType::Dictionary(..)) => {
                assert!(matches!(stated, Precision::Inexact(_)), "{what}: {stated:?}");
                seen.enums += 1;
            }
            (_, data_type) if data_type.is_nested() => {
                assert_eq!(*stated, Precision::Absent, "{what}");
                seen.nested += 1;
            }
            _ => {}
        }
    }
    if schema_mode == SchemaMode::Strings {
        assert!(statistics.total_byte_size.get_value().is_some(), "{what}: no total bytes");
        seen.text_sized += 1;
    }
}

/// **An estimate is never below what the scan emits, and an `Exact` one is
/// what it emits**: every table of [`planned_fixtures`], gathered at
/// [`SMALL_GROUP`] and read typed and as text, unfiltered, fetched, and under
/// each term the provider pushes and seeded trees of them — for the whole node
/// and for each partition, rows and bytes alike. Past a filter or a fetch no
/// column statistic may be `Exact`, and a filter's row bound falls below the
/// table's rows only where its pruning skipped a group. Which columns state
/// their bytes at all is [`which_are_sized`]'s.
#[test]
fn an_estimate_is_never_below_what_the_scan_emits() {
    let seen = per_major(planned_fixtures(), estimates_over).into_iter().fold(
        Estimates::default(),
        |sum, seen| Estimates {
            filtered: sum.filtered + seen.filtered,
            pruning: sum.pruning + seen.pruning,
            tightened: sum.tightened + seen.tightened,
            sized: sum.sized + seen.sized,
            shrunk: sum.shrunk + seen.shrunk,
            booleans: sum.booleans + seen.booleans,
            enums: sum.enums + seen.enums,
            nested: sum.nested + seen.nested,
            text_sized: sum.text_sized + seen.text_sized,
        },
    );
    assert!(seen.filtered > 20_000, "{seen:?}");
    assert!(seen.pruning > seen.filtered / 5, "{seen:?}");
    assert!(seen.tightened > seen.pruning * 9 / 10, "{seen:?}");
    assert!(seen.sized > seen.filtered / 3, "{seen:?}");
    assert!(seen.shrunk > seen.tightened / 3, "{seen:?}");
    assert!(seen.booleans > 0 && seen.enums > 0 && seen.nested > 0, "{seen:?}");
    assert!(seen.text_sized > 0, "{seen:?}");
}

/// [`an_estimate_is_never_below_what_the_scan_emits`] over one major's
/// `fixtures`, its seed the major's own.
async fn estimates_over(fixtures: Vec<PathBuf>) -> Estimates {
    let scratch = tempfile::tempdir().unwrap();
    let major = fixtures[0].parent().and_then(Path::parent).and_then(Path::file_name);
    let major: u64 = major.unwrap().to_str().unwrap().parse().unwrap();
    let mut rng = Rng(0x5eed_2501 + major);
    let mut seen = Estimates::default();
    for fixture in fixtures {
        let copy = parsed_copy(&fixture, scratch.path(), &in_small_groups(&fixture)).await;
        for schema_mode in [SchemaMode::Typed, SchemaMode::Strings] {
            let options = PgDumpOptions { schema_mode, ..PgDumpOptions::default() };
            let dump = PgDump::open(copy.to_str().unwrap(), options).await.unwrap();
            let (ctx, _blind) = sessions_at(3);
            let state = ctx.state();
            for name in dump.tables() {
                let Ok(table) =
                    dump.table(&TableSelector::from(name), &name.table, Arc::new(ignore))
                else {
                    continue;
                };
                let what =
                    format!("{} in {} ({schema_mode:?})", name.qualified_name(), fixture.display());
                let projection = readable_columns(&ctx, &table).await;
                if projection.is_empty() {
                    continue;
                }
                let unfiltered = table.scan(&state, Some(&projection), &[], None).await.unwrap();
                let whole = partitions_of(&ctx, Arc::clone(&unfiltered)).await.unwrap();
                let all: Vec<RecordBatch> = whole.iter().flatten().cloned().collect();
                let table_rows = all.iter().map(RecordBatch::num_rows).sum::<usize>();
                let schema = unfiltered.schema();
                let resolved = table.resolved_schema();
                let mut terms = Vec::new();
                for (at, &index) in projection.iter().enumerate() {
                    let field = schema.field(at);
                    terms.push(column(field.name()).is_null());
                    terms.push(column(field.name()).is_not_null());
                    if !resolved.columns()[index].plan().is_scalar() {
                        continue;
                    }
                    let values =
                        all.iter().map(|batch| Arc::clone(batch.column(at))).collect::<Vec<_>>();
                    let Some(values) = (!values.is_empty()).then(|| {
                        arrow::compute::concat(
                            &values.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
                        )
                        .unwrap()
                    }) else {
                        continue;
                    };
                    for value in literals(&values) {
                        for op in OPERATORS {
                            terms.push(binary(
                                column(field.name()),
                                op,
                                Expr::Literal(value.clone(), None),
                            ));
                        }
                    }
                }
                terms.retain(|term| {
                    table.supports_filters_pushdown(&[term]).unwrap()[0]
                        == TableProviderFilterPushDown::Exact
                });
                let mut filters: Vec<Option<Expr>> = vec![None];
                let mut whole_bytes = None;
                filters.extend(terms.iter().cloned().map(Some));
                if !terms.is_empty() {
                    filters.extend(
                        (0..TREES_PER_TABLE).map(|_| Some(random_tree(&mut rng, &terms, 3))),
                    );
                }
                for filter in filters {
                    let pushed = filter.iter().cloned().collect::<Vec<_>>();
                    for limit in [None, Some(7)] {
                        let what = match &filter {
                            Some(filter) => format!("{what} under {filter}, fetch {limit:?}"),
                            None => format!("{what}, fetch {limit:?}"),
                        };
                        let plan =
                            table.scan(&state, Some(&projection), &pushed, limit).await.unwrap();
                        let partitions = partitions_of(&ctx, Arc::clone(&plan)).await.unwrap();
                        let statistics = StatisticsContext::new()
                            .compute(plan.as_ref(), &StatisticsArgs::new())
                            .unwrap();
                        match limit {
                            // A fetch is applied above the partitions, which may
                            // emit more than it keeps.
                            Some(limit) => {
                                let rows = partitions.iter().flatten().map(RecordBatch::num_rows);
                                let kept = rows.sum::<usize>().min(limit);
                                bounds(&format!("{what}: rows"), &statistics.num_rows, Some(kept));
                            }
                            None => {
                                let batches: Vec<RecordBatch> =
                                    partitions.iter().flatten().cloned().collect();
                                check_estimates(&what, &statistics, &batches);
                                for (i, partition) in partitions.iter().enumerate() {
                                    let args = StatisticsArgs::new().with_partition(Some(i));
                                    let statistics = StatisticsContext::new()
                                        .compute(plan.as_ref(), &args)
                                        .unwrap();
                                    let what = format!("{what}, partition {i}");
                                    check_estimates(&what, &statistics, partition);
                                }
                            }
                        }
                        // A fetch the table's rows fit under takes nothing out.
                        let fetch_cuts = limit.is_some_and(|limit| table_rows > limit);
                        if filter.is_some() || fetch_cuts {
                            nothing_exact_per_column(&what, &statistics);
                        }
                        if filter.is_some() && limit.is_none() {
                            seen.filtered += 1;
                            let metrics = plan.metrics().unwrap_or_default().aggregate_by_name();
                            let pruned = metrics.iter().any(|metric| {
                                matches!(
                                    metric.value(),
                                    MetricValue::PruningMetrics { name, pruning_metrics }
                                        if name == "row_groups_pruned_statistics"
                                            && pruning_metrics.pruned() > 0
                                )
                            });
                            seen.pruning += usize::from(pruned);
                            let bound = statistics.num_rows.get_value().copied();
                            if bound.is_some_and(|bound| bound < table_rows) {
                                assert!(
                                    pruned,
                                    "{what}: a bound below the table's with no pruning"
                                );
                                seen.tightened += 1;
                            }
                            let bytes = statistics.total_byte_size.get_value().copied();
                            seen.sized += usize::from(bytes.is_some());
                            if bytes.zip(whole_bytes).is_some_and(|(bytes, whole)| bytes < whole) {
                                assert!(
                                    pruned,
                                    "{what}: a byte bound below the table's with no pruning"
                                );
                                seen.shrunk += 1;
                            }
                        }
                        if filter.is_none() && limit.is_none() {
                            whole_bytes = statistics.total_byte_size.get_value().copied();
                            which_are_sized(&what, schema_mode, &schema, &statistics, &mut seen);
                        }
                    }
                }
            }
        }
    }
    seen
}

/// The partition counts the ordering target plans each table at. `public.spans`
/// is three blocks under `--load-via-partition-root`, and a partition crossing
/// a boundary between them is where a declared ordering needs its proof; a
/// count can cut every partition at a boundary, so several are run and the
/// target asserts one of them, past a single partition, crosses — the proof
/// exercised rather than skipped.
const ORDERING_PARTITIONS: [usize; 4] = [1, 2, 3, 5];

/// Whether `plan`, or anything under it, is a sort.
fn sorts(plan: &Arc<dyn ExecutionPlan>) -> bool {
    plan.name() == "SortExec" || plan.children().into_iter().any(sorts)
}

/// **A declared ordering holds in every partition, and drops exactly the sorts
/// it satisfies.** Every table of [`planned_fixtures`] at each of
/// [`ORDERING_PARTITIONS`]: each ordering the scan declares is checked over
/// each partition's rows under Arrow's row comparator, which places NULLs as
/// the ordering says; each readable scalar column's `ORDER BY`, ascending and
/// descending under both NULL placements, plans a sort exactly where the scan
/// declares no ordering satisfying it; and where a partition of
/// `public.spans` crosses a block boundary, the proof is checked to have
/// declared what is ordered across it and nothing that is not
/// ([`crossing_proved`]).
#[test]
fn a_declared_ordering_holds_in_every_partition_and_drops_the_sort() {
    let mut crossings: BTreeMap<usize, bool> = BTreeMap::new();
    for crossed in per_major(planned_fixtures(), orderings_over) {
        for (partitions, crossed) in crossed {
            *crossings.entry(partitions).or_default() |= crossed;
        }
    }
    assert!(
        crossings.iter().any(|(&partitions, &crossed)| partitions > 1 && crossed),
        "no partition of `public.spans` cut among several crossed a block boundary: \
         {crossings:?}"
    );
}

/// [`a_declared_ordering_holds_in_every_partition_and_drops_the_sort`] over one
/// major's `fixtures`: at each partition count, whether a partition of
/// `public.spans` crossed a block boundary.
async fn orderings_over(fixtures: Vec<PathBuf>) -> BTreeMap<usize, bool> {
    let scratch = tempfile::tempdir().unwrap();
    let mut crossings = BTreeMap::new();
    for fixture in fixtures {
        let copy = parsed_copy(&fixture, scratch.path(), &sweep_request(&fixture)).await;
        let dump = PgDump::open(copy.to_str().unwrap(), PgDumpOptions::default()).await.unwrap();
        for partitions in ORDERING_PARTITIONS {
            let (ctx, blind) = sessions_at(partitions);
            let catalogs = register_in((&ctx, &blind), &dump);
            let state = ctx.state();
            for name in dump.tables() {
                let Ok(table) =
                    dump.table(&TableSelector::from(name), &name.table, Arc::new(ignore))
                else {
                    continue;
                };
                let what =
                    format!("{} in {} at {partitions}", name.qualified_name(), fixture.display());
                let projection = readable_columns(&ctx, &table).await;
                if projection.is_empty() {
                    continue;
                }
                let plan = table.scan(&state, Some(&projection), &[], None).await.unwrap();
                let schema = plan.schema();
                let read = partitions_of(&ctx, Arc::clone(&plan)).await.unwrap();
                let equivalences = plan.properties().equivalence_properties();
                if name.table == "moods" {
                    enum_proved(&what, equivalences.oeq_class().iter());
                }
                if name.table == "specials" {
                    floats_proved(&what, equivalences.oeq_class().iter());
                }
                if let Ok(part) = schema.index_of("part")
                    && fixture.file_stem().is_some_and(|stem| stem == "load-via-partition-root")
                    && name.table == "spans"
                {
                    let crossed = read.iter().any(|batches| {
                        let parts: BTreeSet<String> = batches
                            .iter()
                            .flat_map(|batch| {
                                let formatter = ArrayFormatter::try_new(
                                    batch.column(part).as_ref(),
                                    &FormatOptions::default(),
                                )
                                .unwrap();
                                (0..batch.num_rows())
                                    .map(|row| formatter.value(row).to_string())
                                    .collect::<Vec<_>>()
                            })
                            .collect();
                        parts.len() > 1
                    });
                    *crossings.entry(partitions).or_insert(false) |= crossed;
                    if crossed {
                        crossing_proved(&what, equivalences.oeq_class().iter());
                    }
                }
                for ordering in equivalences.oeq_class().iter() {
                    for (i, batches) in read.iter().enumerate() {
                        let fields = ordering
                            .iter()
                            .map(|sort| {
                                SortField::new_with_options(
                                    sort.expr.data_type(&schema).unwrap(),
                                    sort.options,
                                )
                            })
                            .collect();
                        let converter = RowConverter::new(fields).unwrap();
                        let mut previous = None;
                        for batch in batches {
                            let columns = ordering
                                .iter()
                                .map(|sort| {
                                    sort.expr
                                        .evaluate(batch)
                                        .unwrap()
                                        .into_array(batch.num_rows())
                                        .unwrap()
                                })
                                .collect::<Vec<_>>();
                            let rows = converter.convert_columns(&columns).unwrap();
                            for row in rows.iter() {
                                if let Some(previous) = &previous {
                                    assert!(
                                        *previous <= row.owned(),
                                        "{what}: partition {i} is out of the declared {ordering}"
                                    );
                                }
                                previous = Some(row.owned());
                            }
                        }
                    }
                }
                let catalog = catalogs
                    .iter()
                    .find(|(database, _)| *database == name.database)
                    .unwrap()
                    .1
                    .clone();
                let from = from(&catalog, name);
                let resolved = table.resolved_schema();
                for (at, &index) in projection.iter().enumerate() {
                    if !resolved.columns()[index].plan().is_scalar() {
                        continue;
                    }
                    let field = schema.field(at);
                    let quoted_column = quoted(field.name());
                    for (direction, descending, nulls_first) in [
                        ("ASC", false, false),
                        ("DESC", true, true),
                        ("ASC NULLS FIRST", false, true),
                        ("DESC NULLS LAST", true, false),
                    ] {
                        let sql = format!(
                            "SELECT {quoted_column} FROM {from} ORDER BY {quoted_column} {direction}"
                        );
                        let sorted =
                            ctx.sql(&sql).await.unwrap().create_physical_plan().await.unwrap();
                        let declared = equivalences.oeq_class().iter().any(|ordering| {
                            let first = ordering.first();
                            first.options.descending == descending
                                && first.options.nulls_first == nulls_first
                                && first
                                    .expr
                                    .downcast_ref::<ColumnExpr>()
                                    .is_some_and(|c| c.name() == field.name())
                        });
                        assert_eq!(
                            !sorts(&sorted),
                            declared,
                            "{what}: `{sql}` sorts where the scan declares {:?}",
                            equivalences.oeq_class()
                        );
                    }
                }
            }
        }
    }
    crossings
}

/// **The boundary proof, both ways**, over `public.spans` read as three
/// blocks with a partition crossing a boundary between them: every column
/// ordered across the blocks is declared in its direction, and `local`, which
/// restarts in each block, and `gappy`, which holds a NULL, are not.
fn crossing_proved<'a>(what: &str, orderings: impl Iterator<Item = &'a LexOrdering>) {
    let declared: BTreeSet<(String, bool)> = orderings
        .filter_map(|ordering| {
            let first = ordering.first();
            let column = first.expr.downcast_ref::<ColumnExpr>()?;
            Some((column.name().to_string(), first.options.descending))
        })
        .collect();
    for (column, descending) in [
        ("part", false),
        ("id", false),
        ("reversed", true),
        ("label", false),
        ("i4", true),
        ("ident", false),
    ] {
        assert!(
            declared.contains(&(column.to_string(), descending)),
            "{what}: `{column}` is ordered across every block and was not declared so: \
             {declared:?}"
        );
    }
    for column in ["local", "gappy"] {
        assert!(
            !declared.iter().any(|(name, _)| name == column),
            "{what}: `{column}` was declared ordered across a boundary: {declared:?}"
        );
    }
}

/// `public.specials`' `f8` and `f4`, ascending through `-0` then `0` and up to
/// `NaN`, are declared ascending — the partition check above reading them
/// under Arrow's comparator, which puts `-0` below `0` — and `f8_unsorted`,
/// the same values out of order, is not.
fn floats_proved<'a>(what: &str, orderings: impl Iterator<Item = &'a LexOrdering>) {
    let declared: BTreeSet<(String, bool)> = orderings
        .filter_map(|ordering| {
            let first = ordering.first();
            let column = first.expr.downcast_ref::<ColumnExpr>()?;
            Some((column.name().to_string(), first.options.descending))
        })
        .collect();
    for column in ["f8", "f4"] {
        assert!(
            declared.contains(&(column.to_string(), false)),
            "{what}: the float `{column}` is not declared ascending: {declared:?}"
        );
    }
    assert!(
        !declared.iter().any(|(name, _)| name == "f8_unsorted"),
        "{what}: `f8_unsorted` was declared ordered: {declared:?}"
    );
}

/// `public.moods.m`, an enum ascending by label text and descending in its
/// declared order, is declared ascending: the order Arrow sorts a dictionary
/// by, which the partition check above then reads it in.
fn enum_proved<'a>(what: &str, mut orderings: impl Iterator<Item = &'a LexOrdering>) {
    let declared = orderings.any(|ordering| {
        let first = ordering.first();
        !first.options.descending
            && first.expr.downcast_ref::<ColumnExpr>().is_some_and(|column| column.name() == "m")
    });
    assert!(declared, "{what}: the enum `m` is not declared ascending");
}

/// Which table the build side of `plan`'s one hash join reads, by a column
/// only it projects, and the join's mode.
fn build_side(plan: &Arc<dyn ExecutionPlan>, marker: &str) -> Option<(bool, PartitionMode)> {
    if let Some(join) = plan.downcast_ref::<HashJoinExec>() {
        let left = join.left().schema();
        return Some((left.index_of(marker).is_ok(), *join.partition_mode()));
    }
    plan.children().into_iter().find_map(|child| build_side(child, marker))
}

/// **Bytes choose a join's build side, where both sides state them**:
/// `public.long_value`, four rows each carrying up to a mebibyte, is the
/// smaller side by rows and the larger by bytes, so `ordered`, a thousand
/// integers, is collected whole to build instead — `long_value` being past
/// the bytes DataFusion collects a side under, where by rows alone it was
/// under them. Its answer is the blind session's.
#[tokio::test]
async fn a_join_builds_the_side_its_statistics_call_smaller() {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = fixtures_root().join("16/statistics/default.sql");
    let copy = parsed_copy(&fixture, scratch.path(), &sweep_request(&fixture)).await;
    let dump = PgDump::open(copy.to_str().unwrap(), PgDumpOptions::default()).await.unwrap();
    let (reading, blind) = sessions();
    register_in((&reading, &blind), &dump);
    let sql = "SELECT o.id, length(l.v) AS v_length FROM \"dump\".public.ordered AS o \
               JOIN \"dump\".public.long_value AS l ON o.id = l.id ORDER BY o.id";
    agrees(&reading, &blind, sql).await;
    let plan = reading.sql(sql).await.unwrap().create_physical_plan().await.unwrap();
    let shape = build_side(&plan, "v");
    assert_eq!(
        shape,
        Some((false, PartitionMode::CollectLeft)),
        "{}",
        displayable(plan.as_ref()).indent(false)
    );
    let threshold =
        reading.state().config().options().optimizer.hash_join_single_partition_threshold;
    let long_value = dump
        .table(
            &TableSelector::named("long_value").in_schema("public"),
            "long_value",
            Arc::new(ignore),
        )
        .unwrap();
    let scan = long_value.scan(&reading.state(), None, &[], None).await.unwrap();
    let statistics =
        StatisticsContext::new().compute(scan.as_ref(), &StatisticsArgs::new()).unwrap();
    assert!(
        statistics.total_byte_size.get_value().is_some_and(|bytes| *bytes > threshold),
        "long_value's bytes, {:?}, are not past the collecting threshold",
        statistics.total_byte_size
    );
}

/// **A pushed filter's row bound moves a join's build side**: `ordered`
/// joined to itself, the right side under `reversed <= 10`, which the small
/// groups prune to the last few, so the filtered side's bound is below the
/// unfiltered side's exact rows and it is swapped in to build. Stated as the
/// whole table's rows, the two sides tie and the left, as written, builds.
/// Its answer is the blind session's.
#[tokio::test]
async fn a_filtered_side_s_bound_moves_a_join_s_build_side() {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = fixtures_root().join("16/statistics/default.sql");
    let copy = parsed_copy(&fixture, scratch.path(), &in_small_groups(&fixture)).await;
    let dump = PgDump::open(copy.to_str().unwrap(), PgDumpOptions::default()).await.unwrap();
    let (reading, blind) = sessions();
    register_in((&reading, &blind), &dump);
    let sql = "SELECT a.unsorted, b.stepped FROM \"dump\".public.ordered AS a \
               JOIN \"dump\".public.ordered AS b ON a.id = b.id \
               WHERE b.reversed <= 10 ORDER BY a.unsorted";
    agrees(&reading, &blind, sql).await;
    let plan = reading.sql(sql).await.unwrap().create_physical_plan().await.unwrap();
    let shape = build_side(&plan, "stepped");
    assert!(
        matches!(shape, Some((true, _))),
        "{shape:?}\n{}",
        displayable(plan.as_ref()).indent(false)
    );
}

/// The statistics `table`'s whole scan states, with each float bound's `-0`
/// read as `0` and a float column's distinct count left out, or `None` where
/// the provider refuses the table: a restore of a run stores the integer
/// constant `pg_dump` wrote for a float's `-0` (`docs/design/roadmap-P8-inserts.md`,
/// "Which statements are read"), so its text differs from the `COPY` block's
/// there and nowhere else.
async fn stated(
    dump: &Arc<PgDump>,
    name: &TableName,
    ctx: &SessionContext,
) -> Option<(Vec<DataType>, Statistics)> {
    let table = dump.table(&TableSelector::from(name), &name.table, Arc::new(ignore)).ok()?;
    let plan = table.scan(&ctx.state(), None, &[], None).await.unwrap();
    let computed = StatisticsContext::new().compute(plan.as_ref(), &StatisticsArgs::new());
    let mut statistics = Statistics::clone(&computed.unwrap());
    let types: Vec<DataType> =
        table.schema().fields().iter().map(|field| field.data_type().clone()).collect();
    let unsigned = |bound: &mut Precision<ScalarValue>| {
        *bound = bound.clone().map(|value| match value {
            ScalarValue::Float64(Some(v)) => ScalarValue::Float64(Some(v + 0.0)),
            ScalarValue::Float32(Some(v)) => ScalarValue::Float32(Some(v + 0.0)),
            other => other,
        });
    };
    for (column, data_type) in statistics.column_statistics.iter_mut().zip(&types) {
        unsigned(&mut column.min_value);
        unsigned(&mut column.max_value);
        if data_type.is_floating() {
            column.distinct_count = Precision::Absent;
        }
    }
    Some((types, statistics))
}

/// **A run's table states its `COPY` block's statistics through the
/// provider** (`docs/design/roadmap-P8-inserts.md`, "What verifies it"):
/// every table of every generated `INSERT` set, at every routine major, its
/// columns' types — the census among what decides them — its rows, and each
/// column's NULLs, extremes, distinct count, sum and bytes as the same table
/// of its schema's `default.sql` states them; but a table the provider
/// refuses in either, a root or partition a plain run writes through the root
/// in another column order (I101), and a table TimescaleDB answers otherwise
/// for (TS5, TS8), each held to its restore by `pgdt-query`'s
/// `run_reads.rs`.
#[test]
fn a_run_s_table_states_its_copy_block_s_statistics() {
    let sets: Vec<PathBuf> = all_fixtures().into_iter().filter(|p| holds_inserts(p)).collect();
    let compared = per_major(sets, |sets| async move {
        let scratch = tempfile::tempdir().unwrap();
        let (ctx, _) = sessions();
        let open = async |fixture: &Path| {
            let copy = parsed_copy(fixture, scratch.path(), &sweep_request(fixture)).await;
            PgDump::open(copy.to_str().unwrap(), PgDumpOptions::default()).await.unwrap()
        };
        let (mut references, mut compared) = (BTreeMap::new(), 0);
        for set in sets {
            let reference = set.with_file_name("default.sql");
            if !references.contains_key(&reference) {
                references.insert(reference.clone(), open(&reference).await);
            }
            let (reference_dump, inserts) = (&references[&reference], open(&set).await);
            // A plain run written through its root in another column order
            // reads in the root's, held to its restore instead (I101).
            let reordered: BTreeSet<&str> = inserts
                .diagnostics()
                .iter()
                .filter_map(|diagnostic| match diagnostic.kind() {
                    DiagnosticKind::PartitionColumnsReordered { root, partition, .. } => {
                        Some([root.as_str(), partition.as_str()])
                    }
                    _ => None,
                })
                .flatten()
                .collect();
            for name in inserts.tables() {
                if reordered.contains(name.qualified_name().as_str()) {
                    continue;
                }
                // timescaledb: TS5 — a `hypercore` chunk's run holds rows its block lacks.
                // timescaledb: TS8 — a root's run from 2.28 holds none of its block's rows.
                let otherwise = matches!(
                    name.qualified_name().as_str(),
                    "_timescaledb_internal._hyper_6_20_chunk" | "public.metrics"
                ) && set.to_string_lossy().contains("timescaledb");
                if otherwise {
                    continue;
                }
                let (Some(found), Some(expected)) =
                    (stated(&inserts, name, &ctx).await, stated(reference_dump, name, &ctx).await)
                else {
                    continue;
                };
                assert_eq!(found, expected, "{} {}", set.display(), name.qualified_name());
                compared += 1;
            }
        }
        compared
    });
    assert!(compared.into_iter().sum::<usize>() > 0);
}
