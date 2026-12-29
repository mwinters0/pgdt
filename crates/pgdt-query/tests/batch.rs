//! End-to-end tests for the row/batch layer over the hand-written
//! edge-case dump, generated fixtures and dumps a test writes itself (see `pgdt-mapping`'s `tests/scan.rs` for the same fixture used at the
//! event-stream level).

use std::path::Path;
use std::sync::Arc;

use arrow::datatypes::DataType;
use futures::StreamExt;
use pgdt_dump::{ReadOptions, ScanOptions};
use pgdt_io::OwnedSource;
use pgdt_io::{ByteRangeSource, LocalFileSource};
use pgdt_query::{Expr, Predicate, PredicateOp, QueryOptions, TablePartitions, render_field};

mod common;
use common::{
    Cold, edge_cases, edge_cases_fixture, rows_of, scalar_column, types_fixture, widgets_expected,
};

/// `path` opened as a source a cold query reads.
fn open(path: impl AsRef<Path>) -> OwnedSource {
    LocalFileSource::open(path).unwrap().into()
}

/// Collect every batch a cold query of `table` yields, as decoded rows,
/// along with each batch's row count (so batch-size-limit tests can see the
/// split points, not just the flattened data); none for a table the dump
/// does not hold.
async fn collect(
    path: &Path,
    table: &str,
    cold: &Cold,
    batch_options: &QueryOptions,
) -> (Vec<usize>, Vec<Vec<Option<String>>>) {
    let mut batch_sizes = Vec::new();
    let mut rows = Vec::new();

    let stream = cold.stream(open(path), table, batch_options.clone()).await.unwrap();
    let Some(mut stream) = stream else { return (batch_sizes, rows) };
    while let Some(batch) = stream.next().await {
        let batch = batch.unwrap();
        batch_sizes.push(batch.num_rows());
        rows.extend(rows_of(&batch));
    }

    (batch_sizes, rows)
}

async fn collect_with_predicate(
    path: &Path,
    table: &str,
    predicate: Predicate,
) -> pgdt_core::Result<Vec<Vec<Option<String>>>> {
    collect_with_filters(path, table, vec![predicate]).await
}

/// The same, for a conjunction: every term must match for a row to survive.
async fn collect_with_filters(
    path: &Path,
    table: &str,
    filters: Vec<Predicate>,
) -> pgdt_core::Result<Vec<Vec<Option<String>>>> {
    collect_with_expr(path, table, Expr::all(filters)).await
}

/// The same, for an arbitrary filter expression: a row survives where the
/// root evaluates true.
async fn collect_with_expr(
    path: &Path,
    table: &str,
    filter: Expr,
) -> pgdt_core::Result<Vec<Vec<Option<String>>>> {
    let mut rows = Vec::new();
    let options = QueryOptions { filter, ..Default::default() };
    let Some(mut stream) = Cold::default().stream(open(path), table, options).await? else {
        return Ok(rows);
    };
    while let Some(batch) = stream.next().await {
        rows.extend(rows_of(&batch?));
    }
    Ok(rows)
}

#[tokio::test]
async fn widgets_table_decodes_correctly() {
    let (_, rows) =
        collect(&edge_cases(), "public.widgets", &Cold::default(), &QueryOptions::default()).await;
    assert_eq!(rows, widgets_expected());
}

#[tokio::test]
async fn predicate_eq_filters_to_matching_rows() {
    let rows = collect_with_predicate(
        &edge_cases(),
        "public.widgets",
        Predicate { column: "name".into(), op: PredicateOp::Eq("beta".into()) },
    )
    .await
    .unwrap();
    assert_eq!(rows, vec![widgets_expected()[1].clone()]);
}

#[tokio::test]
async fn predicate_ne_excludes_the_matching_row() {
    let rows = collect_with_predicate(
        &edge_cases(),
        "public.widgets",
        Predicate { column: "name".into(), op: PredicateOp::Ne("beta".into()) },
    )
    .await
    .unwrap();
    let expected: Vec<_> =
        widgets_expected().into_iter().filter(|r| r[1].as_deref() != Some("beta")).collect();
    assert_eq!(rows, expected);
}

/// Row 2 (`beta`) has a NULL `description`. Neither `=` nor `!=` against any
/// value selects it — SQL's own three-valued logic collapses both to
/// "excluded" — which is exactly why `IS [NOT] NULL` exists as its own
/// operator below, rather than trying to express it through `=`/`!=`.
#[tokio::test]
async fn predicate_never_matches_a_null_field() {
    for op in [PredicateOp::Eq, PredicateOp::Ne] {
        let rows = collect_with_predicate(
            &edge_cases(),
            "public.widgets",
            Predicate { column: "description".into(), op: op("a simple widget".into()) },
        )
        .await
        .unwrap();
        assert!(
            rows.iter().all(|r| r[1].as_deref() != Some("beta")),
            "{:?}",
            op("a simple widget".into())
        );
    }
}

#[tokio::test]
async fn predicate_is_null_and_is_not_null() {
    let null_rows = collect_with_predicate(
        &edge_cases(),
        "public.widgets",
        Predicate { column: "description".into(), op: PredicateOp::IsNull },
    )
    .await
    .unwrap();
    assert_eq!(null_rows, vec![widgets_expected()[1].clone()]);

    let not_null_rows = collect_with_predicate(
        &edge_cases(),
        "public.widgets",
        Predicate { column: "description".into(), op: PredicateOp::IsNotNull },
    )
    .await
    .unwrap();
    let expected: Vec<_> = widgets_expected().into_iter().filter(|r| r[2].is_some()).collect();
    assert_eq!(not_null_rows, expected);
}

/// Terms are ANDed: a row survives only if every one of them matches. Row 2
/// has a NULL `description` and row 3 a NULL `created_at`, so requiring both
/// to be present drops exactly those two.
#[tokio::test]
async fn every_term_of_a_conjunction_must_match() {
    let rows = collect_with_filters(
        &edge_cases(),
        "public.widgets",
        vec![
            Predicate { column: "description".into(), op: PredicateOp::IsNotNull },
            Predicate { column: "created_at".into(), op: PredicateOp::IsNotNull },
        ],
    )
    .await
    .unwrap();
    let expected: Vec<_> =
        widgets_expected().into_iter().filter(|r| r[2].is_some() && r[3].is_some()).collect();
    assert_eq!(rows, expected);
}

/// A disjunction keeps a row that satisfies either arm, and it is the whole
/// filter rather than a term inside one.
#[tokio::test]
async fn a_disjunction_keeps_either_arm() {
    let name =
        |v: &str| Expr::Term(Predicate { column: "name".into(), op: PredicateOp::Eq(v.into()) });
    let rows = collect_with_expr(
        &edge_cases(),
        "public.widgets",
        Expr::Or(vec![name("alpha"), name("gamma")]),
    )
    .await
    .unwrap();
    let expected: Vec<_> = widgets_expected()
        .into_iter()
        .filter(|r| matches!(r[1].as_deref(), Some("alpha") | Some("gamma")))
        .collect();
    assert_eq!(rows, expected);
}

/// **`NOT` is why the evaluator had to become three-valued.** Row 2's
/// `description` is NULL, so `description = 'a simple widget'` is *unknown*
/// there rather than false, and `NOT unknown` is unknown — so negating an
/// equality drops the NULL row, exactly as PostgreSQL does. `IS DISTINCT
/// FROM` is the spelling that keeps it, and the two are asserted as the pair
/// they are.
#[tokio::test]
async fn not_drops_a_null_row_and_is_distinct_from_keeps_it() {
    let term = |op: fn(String) -> PredicateOp| Predicate {
        column: "description".into(),
        op: op("a simple widget".into()),
    };
    let negated = collect_with_expr(
        &edge_cases(),
        "public.widgets",
        Expr::Not(Box::new(Expr::Term(term(PredicateOp::Eq)))),
    )
    .await
    .unwrap();
    let expected: Vec<_> = widgets_expected()
        .into_iter()
        .filter(|r| r[2].is_some() && r[2].as_deref() != Some("a simple widget"))
        .collect();
    assert_eq!(negated, expected);
    assert!(expected.iter().all(|r| r[1].as_deref() != Some("beta")), "the NULL row is dropped");

    let distinct = collect_with_expr(
        &edge_cases(),
        "public.widgets",
        Expr::Term(term(PredicateOp::IsDistinctFrom)),
    )
    .await
    .unwrap();
    let with_null: Vec<_> = widgets_expected()
        .into_iter()
        .filter(|r| r[2].as_deref() != Some("a simple widget"))
        .collect();
    assert_eq!(distinct, with_null);
    assert_eq!(with_null.len(), negated.len() + 1);
}

/// Nothing dedupes or contradicts terms: two terms on one column are
/// evaluated independently, so a pair no row can satisfy yields no rows
/// rather than an error.
#[tokio::test]
async fn a_contradictory_conjunction_yields_no_rows() {
    let rows = collect_with_filters(
        &edge_cases(),
        "public.widgets",
        vec![
            Predicate { column: "name".into(), op: PredicateOp::Eq("alpha".into()) },
            Predicate { column: "name".into(), op: PredicateOp::Eq("beta".into()) },
        ],
    )
    .await
    .unwrap();
    assert!(rows.is_empty());
}

/// An unknown column is refused wherever in the conjunction it sits, and the
/// error names that term's column rather than the first term's.
#[tokio::test]
async fn an_unknown_column_in_a_later_term_is_refused() {
    let err = collect_with_filters(
        &edge_cases(),
        "public.widgets",
        vec![
            Predicate { column: "name".into(), op: PredicateOp::IsNotNull },
            Predicate { column: "nope".into(), op: PredicateOp::Eq("x".into()) },
        ],
    )
    .await
    .unwrap_err();
    match err {
        pgdt_core::Error::UnknownPredicateColumn { column, .. } => assert_eq!(column, "nope"),
        other => panic!("expected UnknownPredicateColumn, got {other:?}"),
    }
}

/// The resume token's query fingerprint covers the whole conjunction, not
/// just its first term: adding a term changes which rows come back, so a
/// token from the narrower query must not silently continue the wider one.
#[tokio::test]
async fn a_resume_token_covers_the_whole_conjunction() {
    use futures::StreamExt;

    let source = open(edge_cases());
    let plan = async |options: QueryOptions| -> TablePartitions {
        let plan = Cold::default().plan(source.clone(), "public.widgets", options).await;
        plan.unwrap().unwrap()
    };
    let one = Predicate { column: "id".into(), op: PredicateOp::IsNotNull };
    let two = Predicate { column: "name".into(), op: PredicateOp::IsNotNull };
    let options = QueryOptions { filter: Expr::all([one.clone()]), ..QueryOptions::default() };
    let mut stream = plan(options.clone()).await.in_file_order(1);
    stream.next().await.unwrap().unwrap();
    let token = stream.resume_token();
    drop(stream);

    let wider = QueryOptions { filter: Expr::all([one.clone(), two]), ..options.clone() };
    let wrong = plan(wider).await.resume(token.clone(), 1);
    assert!(matches!(wrong, Err(pgdt_core::Error::ResumeQueryMismatch)));

    // The stamp covers the tree's *shape*, not just its terms: one term
    // under `Or` is a different query from the same term under `And`, even
    // though the two select the same rows.
    let reshaped = QueryOptions {
        filter: pgdt_query::Expr::Or(vec![pgdt_query::Expr::Term(one)]),
        ..options.clone()
    };
    let reshaped = plan(reshaped).await.resume(token.clone(), 1);
    assert!(matches!(reshaped, Err(pgdt_core::Error::ResumeQueryMismatch)));

    // And the semantics its terms compare in, which can change the rows the
    // same terms select.
    let arrow = QueryOptions {
        semantics: pgdt_codec::compare::ComparisonSemantics::DataFusion,
        ..options.clone()
    };
    let arrow = plan(arrow).await.resume(token.clone(), 1);
    assert!(matches!(arrow, Err(pgdt_core::Error::ResumeQueryMismatch)));

    // And whose rows the table holds, which can change the blocks read.
    let alone = QueryOptions { inheritance: pgdt_query::Inheritance::Only, ..options.clone() };
    let alone = plan(alone).await.resume(token.clone(), 1);
    assert!(matches!(alone, Err(pgdt_core::Error::ResumeQueryMismatch)));

    let mut resumed = plan(options).await.resume(token, 1).unwrap();
    assert!(resumed.next().await.unwrap().is_ok(), "the same conjunction resumes");
}

/// A predicate on a nested column is where the two schema modes part
/// company, and deliberately: a column typed `List<Utf8View>` is compared
/// **structurally**, through the register's nested plan, while
/// `SchemaMode::Strings` resolves no column at all and so falls back to the
/// byte comparison every column made before types existed.
///
/// They agree on the canonical spelling the file holds — which is the case
/// that must not move — and disagree on `{NULL, plain}`, which the typed path
/// reads through the `array_in` superset and the untyped path reads as bytes.
#[tokio::test]
async fn a_nested_predicate_compares_structurally_when_the_column_is_typed() {
    use futures::StreamExt;

    async fn ids(path: &Path, mode: pgdt_codec::SchemaMode, value: &str) -> Vec<Option<String>> {
        let predicate =
            Predicate { column: "v_text_special".into(), op: PredicateOp::Eq(value.to_string()) };
        let options = QueryOptions {
            schema_mode: mode,
            filter: Expr::all([predicate]),
            ..Default::default()
        };
        let stream = Cold::default().stream(open(path), "public.t_array", options).await;
        let mut stream = stream.unwrap().unwrap();
        let mut ids = Vec::new();
        while let Some(batch) = stream.next().await {
            let batch = batch.unwrap();
            for row in 0..batch.num_rows() {
                // `id` is `integer` in both modes; only the array column's
                // type changed underneath.
                ids.push(
                    render_field(batch.column(0).as_ref(), row, &scalar_column(&DataType::Int32))
                        .expect("renders back"),
                );
            }
        }
        ids
    }

    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        let path = types_fixture(version, "default");
        let matched = r#"{NULL,plain}"#;
        assert_eq!(
            ids(&path, pgdt_codec::SchemaMode::Typed, matched).await,
            vec![Some("2".to_string())],
            "pg_dump {version}"
        );
        assert_eq!(
            ids(&path, pgdt_codec::SchemaMode::Typed, matched).await,
            ids(&path, pgdt_codec::SchemaMode::Strings, matched).await,
            "pg_dump {version}: the canonical spelling matches the same rows either way"
        );
        // A spelling `array_in` accepts and `array_out` never writes: the
        // typed path takes it, the untyped one cannot, because it has no
        // declared type to read a container grammar out of.
        assert_eq!(
            ids(&path, pgdt_codec::SchemaMode::Typed, "{NULL, plain}").await,
            vec![Some("2".to_string())],
            "pg_dump {version}"
        );
        assert!(
            ids(&path, pgdt_codec::SchemaMode::Strings, "{NULL, plain}").await.is_empty(),
            "pg_dump {version}"
        );
    }
}

#[tokio::test]
async fn predicate_on_unknown_column_errors() {
    let err = collect_with_predicate(
        &edge_cases(),
        "public.widgets",
        Predicate { column: "nope".into(), op: PredicateOp::Eq("x".into()) },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, pgdt_core::Error::UnknownPredicateColumn { .. }));
}

#[tokio::test]
async fn table_matching_is_bare_or_qualified() {
    for name in ["widgets", "public.widgets"] {
        let (_, rows) =
            collect(&edge_cases(), name, &Cold::default(), &QueryOptions::default()).await;
        assert_eq!(rows, widgets_expected(), "matching on {name}");
    }
}

#[tokio::test]
async fn empty_table_produces_no_batches() {
    let (sizes, rows) =
        collect(&edge_cases(), "public.empty_table", &Cold::default(), &QueryOptions::default())
            .await;
    assert!(sizes.is_empty());
    assert!(rows.is_empty());
}

#[tokio::test]
async fn unmatched_table_produces_no_batches() {
    let (sizes, rows) =
        collect(&edge_cases(), "no.such.table", &Cold::default(), &QueryOptions::default()).await;
    assert!(sizes.is_empty());
    assert!(rows.is_empty());
}

/// A header with no column list copies no columns (I5), so a row that is
/// not an empty line is refused at the first one — here the row reading
/// `\\.`, which the scanner still reads as a row rather than the block's
/// terminator. `pg_dump` writes no such block; the hand-written fixture
/// keeps it for the scanner.
#[tokio::test]
async fn header_without_column_list_refuses_a_non_empty_row() {
    let cold = Cold::default();
    let stream = cold.stream(open(edge_cases()), "public.no_column_list", Default::default());
    let mut stream = stream.await.unwrap().unwrap();
    let err = stream.next().await.expect("the refusal is yielded").unwrap_err();
    assert!(
        matches!(err, pgdt_core::Error::ColumnCountMismatch { expected: 0, found: 1, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn quoted_identifiers_are_matched_and_decoded() {
    let (_, rows) =
        collect(&edge_cases(), "My Schema.Odd Table", &Cold::default(), &QueryOptions::default())
            .await;
    assert_eq!(rows, vec![vec![Some("1".to_string()), Some("quoted identifiers".to_string())]]);
}

/// `max_rows` splits a table's rows into multiple batches at the expected
/// boundaries; the flattened data must be unaffected by where the splits
/// land.
#[tokio::test]
async fn max_rows_splits_batches() {
    for max_rows in [1, 2, 4, 100] {
        let options = QueryOptions { max_bytes: None, ..Default::default() };
        let cold = Cold { max_rows, ..Cold::default() };
        let (sizes, rows) = collect(&edge_cases(), "public.widgets", &cold, &options).await;
        assert_eq!(rows, widgets_expected(), "max_rows {max_rows}");
        assert_eq!(sizes.iter().sum::<usize>(), 6, "max_rows {max_rows}");
        assert!(sizes.iter().all(|&n| n <= max_rows), "max_rows {max_rows}: sizes {sizes:?}");
    }
}

/// The source-span flush trigger splits a batch on the *source* span it
/// covers, which of it and the row and byte caps is the only one bounding
/// what an in-flight batch pins: `max_rows` counts selected rows and `max_bytes` selected field
/// bytes, and a filter makes both arbitrarily sparse in the file. Both are
/// disabled here so the split points are the span's alone, and the decoded
/// data must be identical however they land — including under a `chunk_size`
/// small enough that a mid-block flush lands between two views into the same
/// chunk, which is what `invalidate_block_cache` is there for.
#[tokio::test]
async fn max_source_span_splits_batches() {
    let reference = collect(
        &edge_cases_fixture(16, "default"),
        "public.escapes",
        &Cold::default(),
        &QueryOptions::default(),
    )
    .await
    .1;
    assert_eq!(reference.len(), 132);

    let mut previous = 0;
    for max_source_span in [1 << 20, 512, 64, 16, 1] {
        for chunk_size in [7, 4096, 1 << 20] {
            let options = QueryOptions {
                max_bytes: None,
                max_source_span: Some(max_source_span),
                ..Default::default()
            };
            let scan = ScanOptions {
                read: ReadOptions::default().with_chunk_size(chunk_size),
                ..Default::default()
            };
            let cold = Cold { scan, max_rows: usize::MAX, ..Cold::default() };
            let (sizes, rows) =
                collect(&edge_cases_fixture(16, "default"), "public.escapes", &cold, &options)
                    .await;
            assert_eq!(rows, reference, "span {max_source_span} chunk {chunk_size}");
            assert_eq!(sizes.iter().sum::<usize>(), 132);
            if chunk_size == 7 {
                // Tighter caps never split less; the widest is one batch and
                // the tightest is one batch per row.
                assert!(
                    sizes.len() >= previous,
                    "span {max_source_span}: {} batches, was {previous}",
                    sizes.len()
                );
                previous = sizes.len();
            }
        }
    }
    assert_eq!(previous, 132, "a one-byte cap flushes after every row");
}

/// `None` disables the trigger: with the row and byte caps off as well, a
/// block is one batch however far apart its rows are.
#[tokio::test]
async fn a_none_source_span_leaves_the_block_as_one_batch() {
    let options = QueryOptions { max_bytes: None, max_source_span: None, ..Default::default() };
    let (sizes, rows) = collect(
        &edge_cases_fixture(16, "default"),
        "public.escapes",
        &Cold { max_rows: usize::MAX, ..Cold::default() },
        &options,
    )
    .await;
    assert_eq!(sizes, vec![132]);
    assert_eq!(rows.len(), 132);
}

/// Fields eligible for a zero-copy view (no escapes) are viewed in the read
/// chunk or the carried line they lie in; a small `chunk_size` forces most
/// fields — and the multi-byte escaped ones — through every code path (a view
/// into a chunk, a view into a carried line, and decode-then-copy). The
/// decoded result must be identical regardless.
#[tokio::test]
async fn batch_contents_are_independent_of_chunk_size() {
    let reference =
        collect(&edge_cases(), "public.widgets", &Cold::default(), &QueryOptions::default())
            .await
            .1;
    for chunk_size in [1, 2, 3, 7, 13, 64, 511, 4096] {
        let scan = ScanOptions {
            read: ReadOptions::default().with_chunk_size(chunk_size),
            ..Default::default()
        };
        let cold = Cold { scan, ..Cold::default() };
        let (_, rows) =
            collect(&edge_cases(), "public.widgets", &cold, &QueryOptions::default()).await;
        assert_eq!(rows, reference, "chunk_size {chunk_size}");
    }
}

/// The token a stream hands back after its first batch picks up exactly
/// there: resumed, it continues without re-delivering the row already seen.
#[tokio::test]
async fn a_resume_token_after_one_batch_continues_correctly() {
    let options = QueryOptions { max_bytes: None, ..Default::default() };
    let plan = Cold::default().plan(open(edge_cases()), "public.widgets", options).await;
    let plan = plan.unwrap().unwrap();
    let mut stream = plan.in_file_order(1);
    let mut rows = rows_of(&stream.next().await.expect("a first batch").unwrap());
    let token = stream.resume_token();

    let mut resumed = plan.resume(token, 1).unwrap();
    while let Some(batch) = resumed.next().await {
        rows.extend(rows_of(&batch.unwrap()));
    }
    assert_eq!(rows, widgets_expected());
}

/// **A long nested value is a batch of its own** (`docs/design/decisions.md`,
/// "D154"): the rows before it are emitted ahead of it and the rows after it
/// behind it, whatever the span allows, so its builders start empty; and the
/// token a stream hands back after the rows before it resumes at its row,
/// delivering every row once.
#[tokio::test]
async fn a_long_nested_value_is_a_batch_of_its_own() {
    use arrow::array::{Array, AsArray, RecordBatch};
    use arrow::datatypes::Int32Type;

    // Each row's `a` and its array's length, NULL as `None`.
    fn rows(batch: &RecordBatch) -> Vec<(i32, Option<i32>)> {
        let a = batch.column(0).as_primitive::<Int32Type>();
        let b = batch.column(1).as_list::<i32>();
        (0..batch.num_rows())
            .map(|row| (a.value(row), b.is_valid(row).then(|| b.value_length(row))))
            .collect()
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.sql");
    let long = format!("{{{}}}", vec!["7"; 4096].join(","));
    let file = format!(
        "CREATE TABLE public.t (\n    a integer,\n    b bigint[]\n);\n\n\
         COPY public.t (a, b) FROM stdin;\n1\t{{1}}\n2\t\\N\n3\t{long}\n4\t{{4,4}}\n5\t{{5}}\n\\.\n\n"
    );
    std::fs::write(&path, file).unwrap();
    let scan =
        ScanOptions { read: ReadOptions::default().with_chunk_size(1 << 10), ..Default::default() };
    let cold = Cold { scan, ..Cold::default() };
    let expected = [(1, Some(1)), (2, None), (3, Some(4096)), (4, Some(2)), (5, Some(1))];

    let plan = cold.plan(open(&path), "public.t", QueryOptions::default()).await;
    let plan = plan.unwrap().unwrap();
    let mut stream = plan.in_file_order(cold.max_rows);
    let mut batches = Vec::new();
    while let Some(batch) = stream.next().await {
        batches.push(rows(&batch.unwrap()));
    }
    assert_eq!(batches, [&expected[..2], &expected[2..3], &expected[3..]]);

    let mut stream = plan.in_file_order(cold.max_rows);
    let mut read = rows(&stream.next().await.expect("a first batch").unwrap());
    let token = stream.resume_token();
    let mut resumed = plan.resume(token, cold.max_rows).unwrap();
    while let Some(batch) = resumed.next().await {
        read.extend(rows(&batch.unwrap()));
    }
    assert_eq!(read, expected);
}

/// Round-trip check against real `pg_dump` output, batched with a small
/// `max_rows` so the 132-row `escapes` table crosses several batches: each
/// batched value must match a value the test computes itself (see
/// `pgdt-mapping`'s `tests/scan.rs`'s equivalent event-stream test for why — comparing
/// against a hand-transcribed literal risks baking in the same misreading
/// twice). Exercises the zero-copy view path against every escape pg_dump
/// emits, not just the hand-written edge cases.
///
/// Runs in both `SchemaMode`s (`docs/design/decisions.md`, "D73"): `codepoint`
/// is `integer` (Int32 in `Typed`, Utf8View
/// in `Strings`) but `value` (`text`) is `Utf8View` either way, so both modes
/// must agree once rendered back through `rows_of`.
#[tokio::test]
async fn escapes_table_round_trips_through_postgres_batched() {
    use pgdt_codec::SchemaMode;
    for version in pgdt_fixtures::SAMPLED_VERSIONS {
        for schema_mode in [SchemaMode::Typed, SchemaMode::Strings] {
            let options = QueryOptions { max_bytes: None, schema_mode, ..Default::default() };
            let (_, rows) = collect(
                &edge_cases_fixture(version, "default"),
                "public.escapes",
                &Cold { max_rows: 17, ..Cold::default() },
                &options,
            )
            .await;

            assert_eq!(rows.len(), 132, "pg_dump {version} {schema_mode:?}");
            for row in &rows {
                let codepoint: u32 = row[0].as_deref().unwrap().parse().unwrap();
                let expected = char::from_u32(codepoint).unwrap().to_string();
                assert_eq!(
                    row[1].as_deref(),
                    Some(expected.as_str()),
                    "pg_dump {version} {schema_mode:?} codepoint {codepoint}"
                );
            }
        }
    }
}

/// An in-memory file whose every read hands out bytes it counts while they
/// are alive, so a test can see how many reads a loop still holds.
/// Its file is in memory, so it is built over no owner.
impl pgdt_io::Ownerless for LiveReads {}

impl pgdt_io::Identity for LiveReads {
    fn modified(
        &self,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = pgdt_core::Result<Option<std::time::SystemTime>>> + Send + '_>,
    > {
        Box::pin(async { Ok(None) })
    }
    fn stored_size(
        &self,
    ) -> std::pin::Pin<Box<dyn Future<Output = pgdt_core::Result<u64>> + Send + '_>> {
        let len = self.file.len() as u64;
        Box::pin(async move { Ok(len) })
    }
}

struct LiveReads {
    file: bytes::Bytes,
    live: Arc<std::sync::atomic::AtomicUsize>,
    /// The most reads alive at once, sampled at each read.
    most: std::sync::atomic::AtomicUsize,
}

/// One read's bytes, counted alive until the last reference to them drops.
struct LiveRead {
    bytes: Vec<u8>,
    live: Arc<std::sync::atomic::AtomicUsize>,
}

impl AsRef<[u8]> for LiveRead {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for LiveRead {
    fn drop(&mut self) {
        self.live.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl ByteRangeSource for LiveReads {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> std::pin::Pin<Box<dyn Future<Output = pgdt_core::Result<bytes::Bytes>> + Send + '_>> {
        use std::sync::atomic::Ordering::SeqCst;
        let alive = self.live.fetch_add(1, SeqCst) + 1;
        self.most.fetch_max(alive, SeqCst);
        let at = offset as usize;
        let read = LiveRead { bytes: self.file[at..at + len].to_vec(), live: self.live.clone() };
        Box::pin(async move { Ok(bytes::Bytes::from_owner(read)) })
    }

    fn extent(
        &self,
    ) -> std::pin::Pin<Box<dyn Future<Output = pgdt_core::Result<pgdt_io::Extent>> + Send + '_>>
    {
        let len = self.file.len() as u64;
        Box::pin(async move { Ok(pgdt_io::Extent::Exact(len)) })
    }
}

/// **A value many chunks long is a view into the line the carry held, and
/// the chunks it was copied out of are released as it grows**: the replay
/// keeps the carried line as a block of the batch rather than copying the
/// value out of it, and holds no read under a line it has copied. The line
/// ends its batch, its draw returned as the batch is emitted
/// (`docs/design/decisions.md`, "D159").
#[tokio::test]
async fn a_long_value_is_a_view_into_its_carried_line() {
    use arrow::array::{AsArray, ByteView};

    let value = "x".repeat(64 << 10);
    let line = format!("2\t{value}\n");
    let file = format!("COPY public.t (a, b) FROM stdin;\n1\tshort\n{line}3\tshort\n\\.\n");
    let chunk_size = 1 << 10;
    let source = Arc::new(LiveReads {
        file: bytes::Bytes::from(file),
        live: Arc::default(),
        most: Default::default(),
    });
    let scan = ScanOptions {
        read: ReadOptions::default().with_chunk_size(chunk_size),
        ..Default::default()
    };
    let cold = Cold { scan, ..Cold::default() };
    let mut stream = cold
        .stream(OwnedSource::ownerless(source.clone()), "public.t", QueryOptions::default())
        .await
        .unwrap()
        .unwrap();
    let batch = stream.next().await.expect("the long line's batch").unwrap();
    let rest = stream.next().await.expect("the row after it").unwrap();
    assert!(stream.next().await.is_none());
    assert_eq!(
        rows_of(&batch),
        [vec![Some("1".into()), Some("short".into())], vec![Some("2".into()), Some(value.clone())]]
    );
    assert_eq!(rows_of(&rest), [vec![Some("3".into()), Some("short".into())]]);

    let column = batch.column(1).as_string_view();
    let view = ByteView::from(column.views()[1]);
    assert_eq!(column.data_buffers()[view.buffer_index as usize].len(), line.len());
    assert_eq!(view.offset, 2, "the value's place in its line");
    drop(batch);

    // The line runs sixty-four reads; a read loop holds the one it scans and
    // the one before, whose carry the line is.
    let most = source.most.load(std::sync::atomic::Ordering::SeqCst);
    assert!(most <= 3, "{most} reads alive at once");
}
