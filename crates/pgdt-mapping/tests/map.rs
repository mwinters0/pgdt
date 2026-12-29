//! The full file map (`pgdt_dump`'s `map/`, built through `build_index` and
//! `build_map`): the tiling invariant over every generated fixture plus the
//! hand-written edge-case dump, targeted classification checks, and
//! TOC-enrichment checks.

use std::path::Path;

use pgdt_dump::internal::Builder;
use pgdt_dump::{Event, ScanOptions, Scanner, check_tiling, dump_metadata_from_spans};
use pgdt_fixtures::{build_index, build_map};
use pgdt_io::LocalFileSource;
use pgdt_mapping::internal::splice;
use pgdt_model::DiagnosticKind;
use pgdt_model::{Block, BlockRecord, DataBlock, SchemaStatement, Span, SpanBody, TilingIssue};

use pgdt_fixtures::{all_fixtures, edge_cases, edge_cases_fixture, objects_fixture};

async fn map_of(path: &Path) -> (Vec<pgdt_model::Span>, u64) {
    let source = LocalFileSource::open(path).unwrap();
    let spans = build_map(&source, &ScanOptions::default()).await.unwrap();
    use pgdt_io::ByteRangeSource;
    let size = source.extent().await.unwrap().exact().unwrap();
    (spans, size)
}

/// The standing rule (`docs/design/roadmap.md`, "Coverage increases
/// monotonically") made concrete: every span list this module can produce
/// tiles its file exactly, with no exemptions.
#[tokio::test]
async fn every_fixture_tiles_exactly() {
    let mut failures = Vec::new();
    for path in all_fixtures() {
        let (spans, size) = map_of(&path).await;
        let issues = check_tiling(&spans, size);
        if !issues.is_empty() {
            failures.push(format!("{}: {issues:?}", path.display()));
        }
    }
    assert!(failures.is_empty(), "tiling violations:\n{}", failures.join("\n"));
}

/// **A map appended to at each block's and run's close tiles its file every
/// time**, its `Unscanned` tail included, and ends as the map one builder
/// keeping every span finishes, roles and tablespaces with it, over every
/// fixture (`docs/design/decisions.md`, "D30", "D62"): taking a builder's
/// spans moves nothing it recognizes after.
#[test]
fn the_map_tiles_after_every_close() {
    let mut closes = 0;
    for path in all_fixtures().into_iter().chain(std::iter::once(edge_cases())) {
        let text = std::fs::read(&path).unwrap();
        let size = text.len() as u64;
        let (mut taken, mut kept) = (Builder::new(), Builder::new());
        let (mut map, mut roles, mut tablespaces) =
            (Vec::new(), taken.roles().clone(), taken.tablespaces().clone());
        let mut join_refs = |taken: &mut Builder| {
            let (mut more_roles, mut more_tablespaces) = taken.take_cross_refs();
            roles.append(&mut more_roles);
            tablespaces.append(&mut more_tablespaces);
        };
        let mut scanner = Scanner::new();
        while let Some(event) = scanner.next_event(&text, true).unwrap() {
            let closed = match &event {
                Event::CopyEnd(end) => Some(end.end_offset),
                Event::RunEnd(end) => Some(end.end_offset),
                _ => None,
            };
            for builder in [&mut taken, &mut kept] {
                match &event {
                    Event::Line(line) => builder.feed_line(line),
                    Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
                    Event::LargeObjectStart(start) => {
                        builder.on_large_object_start(start.start_offset)
                    }
                    Event::LargeObjectEnd(end) => builder.on_large_object_end(end.end_offset),
                    Event::CopyStart(start) => builder.on_copy_start((**start).clone()),
                    Event::CopyEnd(end) => {
                        let record =
                            BlockRecord { row_count: end.row_count, ..BlockRecord::default() };
                        builder.on_copy_end((**end).clone(), record);
                    }
                    Event::RunStart(start) => builder.on_run_start((**start).clone()),
                    Event::RunEnd(end) => {
                        builder.on_run_end((**end).clone(), BlockRecord::default())
                    }
                    Event::Row(_)
                    | Event::StreamedRow(_)
                    | Event::RunTuple(_)
                    | Event::RunStatementEnd(_) => {}
                }
            }
            if let Some(watermark) = closed {
                splice(&mut map, taken.take_spans(), watermark, Some(size));
                join_refs(&mut taken);
                closes += 1;
                let issues = check_tiling(&map, size);
                assert!(issues.is_empty(), "{} at {watermark}: {issues:?}", path.display());
            }
        }
        join_refs(&mut taken);
        splice(&mut map, taken.finish(size), size, Some(size));
        assert_eq!(roles, *kept.roles(), "{}", path.display());
        assert_eq!(tablespaces, *kept.tablespaces(), "{}", path.display());
        assert_eq!(map, kept.finish(size), "{}", path.display());
    }
    assert!(closes > 1000, "{closes} closes, too few to say so");
}

/// `build_index` builds its spans via the same `map::Builder`
/// `build_map` drives, fed from the same scan pass as `build_index`'s own
/// `Block`/metadata extraction — no second pass over the file, and
/// `DumpIndex::blocks()` is a filter over the result rather than a second
/// stored structure (`docs/design/decisions.md`, "D34"). This pins the two
/// producers from drifting apart across every fixture shape, including the
/// hand-written `edge_cases.sql` this file's other tests single out for its
/// TOC-comment-less dollar-quoted functions.
#[tokio::test]
async fn build_index_spans_match_build_map_exactly() {
    for path in all_fixtures().into_iter().chain(std::iter::once(edge_cases())) {
        let source = LocalFileSource::open(&path).unwrap();
        let index = build_index(&source, &ScanOptions::default()).await.unwrap();
        let (spans, _size) = map_of(&path).await;
        assert_eq!(index.spans, spans, "{}", path.display());
    }
}

/// `dump_metadata_from_spans` must be a pure function of `Span::body` — the
/// metadata a fresh call derives from an index's spans is the metadata that
/// index carries — across every fixture shape — multi-database `\connect` segmenting,
/// version-header staging across that boundary, and `--binary-upgrade` enum
/// label folding included (`docs/design/decisions.md`, "D30").
#[tokio::test]
async fn metadata_from_spans_is_a_pure_function_of_the_spans() {
    for path in all_fixtures().into_iter().chain(std::iter::once(edge_cases())) {
        let source = LocalFileSource::open(&path).unwrap();
        let index = build_index(&source, &ScanOptions::default()).await.unwrap();
        let from_spans = dump_metadata_from_spans(&index.spans);
        assert_eq!(from_spans, *index.metadata.unwrap(), "{}", path.display());
    }
}

/// The hand-written `edge_cases.sql` is not real `pg_dump` output —
/// no `-- Name: ...; Type: ...` TOC comments at all, unlike every generated
/// fixture — so it's exactly the "statement-grammar fallback, no TOC
/// header" path, and its two dollar-quoted `CREATE FUNCTION`s (including
/// one whose adversarial body contains lines that look exactly like `COPY`
/// headers, `docs/design/decisions.md`, "D30") still have to tile.
#[tokio::test]
async fn edge_cases_dump_tiles_exactly() {
    let (spans, size) = map_of(&edge_cases()).await;
    assert!(check_tiling(&spans, size).is_empty());
    assert!(spans.iter().any(|s| matches!(s.body, SpanBody::Data(_))));
    assert_eq!(
        spans.iter().filter(|s| matches!(s.body, SpanBody::Unparsed)).count(),
        2,
        "the two CREATE FUNCTIONs, with no TOC comment to anchor on, via the statement fallback"
    );
}

/// A schema-only dump (no `COPY` blocks at all) still tiles: every span is
/// DDL/framing, and `check_tiling` finds nothing amiss with no `Data` span.
#[tokio::test]
async fn schema_only_dump_has_no_data_spans_but_still_tiles() {
    let path = edge_cases_fixture(18, "schema-only");
    let (spans, size) = map_of(&path).await;
    assert!(check_tiling(&spans, size).is_empty());
    assert!(!spans.iter().any(|s| matches!(s.body, SpanBody::Data(_))));
}

/// A data-only dump (no DDL) is nothing but `Data` spans (and framing) —
/// still tiles.
#[tokio::test]
async fn data_only_dump_tiles_exactly() {
    let path = edge_cases_fixture(18, "data-only");
    let (spans, size) = map_of(&path).await;
    assert!(check_tiling(&spans, size).is_empty());
    assert!(spans.iter().any(|s| matches!(s.body, SpanBody::Data(_))));
}

/// `--inserts` output has zero `COPY` blocks; per the `Data`-span fast path, a whole table's run of `INSERT INTO` statements is one `Data`
/// span rather than one `Unparsed` span per statement — this fixture has six
/// `TABLE DATA` entries (`logs.events`, `public.dropped_column`,
/// `public.empty_table`, `public.escapes`, `public.generated_column`,
/// `public.widgets`), so six runs — `public.empty_table`'s of no rows, its
/// entry writing no statement (`docs/design/decisions.md`, "D174") — not
/// 132-plus `Unparsed` spans. The value that matters here is tiling across
/// the embedded-raw-newline row (`public.escapes` row 10) and the zero-row
/// table.
#[tokio::test]
async fn inserts_dump_with_an_embedded_newline_value_still_tiles() {
    let path = edge_cases_fixture(18, "inserts");
    let (spans, size) = map_of(&path).await;
    assert!(check_tiling(&spans, size).is_empty());

    let runs: Vec<&Block> = spans.iter().filter_map(run_of).collect();
    let tables: Vec<String> = runs.iter().map(|r| r.header.qualified_name()).collect();
    assert_eq!(
        tables,
        vec![
            "logs.events",
            "public.dropped_column",
            "public.empty_table",
            "public.escapes",
            "public.generated_column",
            "public.widgets",
        ]
    );
    let escapes = runs.iter().find(|r| r.header.table == "escapes").unwrap();
    assert_eq!(escapes.record.row_count, 132, "the same 132 codepoint rows tests/scan.rs checks");
    // Founded over the DDL above the run, as the `COPY` dump's header lists
    // them: the generated column left out.
    let generated = runs.iter().find(|r| r.header.table == "generated_column").unwrap();
    assert_eq!(generated.header.columns, ["id", "a", "b"]);
    let empty = runs.iter().find(|r| r.header.table == "empty_table").unwrap();
    assert_eq!(empty.record.row_count, 0);
    assert_eq!(empty.header.columns, ["id", "value"]);

    assert!(
        spans.iter().filter(|s| matches!(s.body, SpanBody::Unparsed)).count() < 20,
        "no more Unparsed spans than framing/DDL lines — INSERT rows must not leak into it"
    );
}

/// The `INSERT` run `span` holds, if it holds one.
fn run_of(span: &Span) -> Option<&Block> {
    match &span.body {
        SpanBody::Data(DataBlock::Rows(block)) if block.syntax.is_insert() => Some(block),
        _ => None,
    }
}

/// Every `INSERT` run carries the `-- Data for Name: ...` entry that heads
/// it, and owns it — the `COPY` path's attribution, on the `--inserts` path.
/// The run's span starts at that comment, so the entry is attributed exactly
/// once rather than to a `Framing` span the run then fails to inherit from
/// (`Framing` is one of the three kinds inheritance never crosses).
/// `public.empty_table`'s entry, which writes no statement, owns its run of
/// no rows.
#[tokio::test]
async fn every_insert_run_owns_its_data_entry() {
    let path = edge_cases_fixture(18, "inserts");
    let (spans, _size) = map_of(&path).await;

    let attributed: Vec<(String, &str, &str)> = spans
        .iter()
        .filter_map(|s| {
            let run = run_of(s)?;
            let table = run.header.qualified_name();
            let toc = s
                .toc
                .as_ref()
                .unwrap_or_else(|| panic!("INSERT run for {table} carries no TOC entry"));
            assert!(s.toc_owned, "INSERT run for {table} inherited its entry");
            Some((table, toc.name.as_str(), toc.kind.as_str()))
        })
        .collect();

    assert_eq!(
        attributed,
        vec![
            ("logs.events".to_owned(), "events", "TABLE DATA"),
            ("public.dropped_column".to_owned(), "dropped_column", "TABLE DATA"),
            ("public.empty_table".to_owned(), "empty_table", "TABLE DATA"),
            ("public.escapes".to_owned(), "escapes", "TABLE DATA"),
            ("public.generated_column".to_owned(), "generated_column", "TABLE DATA"),
            ("public.widgets".to_owned(), "widgets", "TABLE DATA"),
        ]
    );
}

#[tokio::test]
async fn column_inserts_dump_still_tiles() {
    let path = edge_cases_fixture(18, "column-inserts");
    let (spans, size) = map_of(&path).await;
    assert!(check_tiling(&spans, size).is_empty());
}

/// `dumpall.sql` concatenates several `\connect`-separated dumps, each with
/// its own prologue/epilogue banner — still tiles, and spans after each
/// `\connect` are attributed to the new database.
#[tokio::test]
async fn concatenated_dumpall_tiles_and_attributes_databases_by_connect() {
    let path = edge_cases_fixture(18, "dumpall");
    let (spans, size) = map_of(&path).await;
    assert!(check_tiling(&spans, size).is_empty());

    let databases: std::collections::BTreeSet<Option<String>> =
        spans.iter().map(|s| s.database.clone()).collect();
    assert!(databases.len() > 1, "a concatenated dumpall must span more than one database");
}

/// A `CREATE TABLESPACE` among a `pg_dumpall`'s globals is no `CREATE TABLE`:
/// the keyword ends at a word boundary (pgdt-dump's `ddl::strip_kw`). Every
/// fixture holding one is walked, at every major and flag set.
#[tokio::test]
async fn a_tablespace_among_the_globals_is_no_table() {
    let mut walked = 0;
    for path in all_fixtures() {
        if !std::fs::read_to_string(&path).unwrap().contains("CREATE TABLESPACE ") {
            continue;
        }
        walked += 1;
        let (spans, _) = map_of(&path).await;
        let holding: Vec<_> = spans
            .iter()
            .filter(|s| s.text.as_ref().is_some_and(|t| t.text.contains("CREATE TABLESPACE ")))
            .collect();
        assert!(!holding.is_empty(), "{}: no span holds the statement", path.display());
        for span in holding {
            assert!(
                !matches!(span.body, SpanBody::Statement(SchemaStatement::Table { .. })),
                "{}: [{}, {}) reads as {:?}",
                path.display(),
                span.start,
                span.end,
                span.body
            );
        }
    }
    assert!(
        walked >= pgdt_fixtures::VERSIONS.len(),
        "a pg_dumpall fixture holding a tablespace at every major"
    );
}

/// The `objects` fixture is the one place large objects (I12) and every
/// dollar-quoted-body TOC kind (`FUNCTION`, `AGGREGATE`, `EVENT TRIGGER`,
/// ...) actually appear — the case `pgdt_dump`'s map anchors its boundaries
/// on TOC blocks for.
#[tokio::test]
async fn objects_fixture_with_dollar_quoted_function_bodies_tiles_exactly() {
    for flavor in ["default", "verbose"] {
        let path = objects_fixture(18, flavor);
        let (spans, size) = map_of(&path).await;
        let issues = check_tiling(&spans, size);
        assert!(issues.is_empty(), "{flavor}: {issues:?}");

        let table_span = spans
            .iter()
            .find(|s| matches!(&s.body, SpanBody::Statement(SchemaStatement::Table { name, .. }) if name == "objects.widgets"));
        assert!(table_span.is_some(), "{flavor}: objects.widgets must classify as a Table span");
    }
}

/// The large-object data region (I12) is one `Data(LargeObjects)` span
/// regardless of how many archive entries `pg_dump` split it across: v13-16
/// wraps every object's `lo_open`/`lowrite`/`lo_close` run in a single
/// `BEGIN;`/`COMMIT;` pair, v17+ gives each object its own pair — both
/// fixtures define exactly two large objects
/// (`scripts/fixture_schema_objects.sql`), and both must produce exactly one
/// merged span, not two.
#[tokio::test]
async fn the_large_object_region_is_one_data_span_on_every_routine_version() {
    for version in pgdt_fixtures::VERSIONS {
        let path = objects_fixture(version, "default");
        let (spans, size) = map_of(&path).await;
        assert!(check_tiling(&spans, size).is_empty(), "pg_dump {version}");

        let large_object_spans: Vec<_> = spans
            .iter()
            .filter(|s| matches!(&s.body, SpanBody::Data(DataBlock::LargeObjects(_))))
            .collect();
        assert_eq!(
            large_object_spans.len(),
            1,
            "pg_dump {version}: exactly one merged large-object span, found {large_object_spans:?}"
        );

        // Nothing from inside the region — `BEGIN;`, `lo_open`/`lowrite`/
        // `lo_close`, `COMMIT;` — leaks out as its own `Unparsed` span.
        assert!(
            !spans.iter().any(|s| {
                s.text
                    .as_ref()
                    .is_some_and(|t| t.text.contains("lowrite") || t.text.trim() == "BEGIN;")
            }),
            "pg_dump {version}: large-object region content must not appear in any stored span text"
        );
    }
}

/// A `CREATE TABLE`'s span carries the name and columns
/// pgdt-dump's `ddl::classify` parsed out of the statement, that
/// being the only parser of one in the tree.
#[tokio::test]
async fn create_table_span_carries_name_and_columns() {
    let path = edge_cases_fixture(18, "default");
    let (spans, _) = map_of(&path).await;
    let widgets = spans
        .iter()
        .find(|s| matches!(&s.body, SpanBody::Statement(SchemaStatement::Table { name, .. }) if name == "public.widgets"))
        .expect("public.widgets must be a Table span");
    let SpanBody::Statement(SchemaStatement::Table { definition, .. }) = &widgets.body else {
        unreachable!()
    };
    assert!(definition.columns.iter().any(|c| c.name == "id"));
}

/// A trailing `ALTER TABLE ... OWNER TO` (no TOC comment of its own) tiles
/// as its own `Unparsed` span, immediately adjacent to its table's span —
/// no grouping — but it **inherits** `objects.widgets`' own TOC header rather
/// than carrying `None` (`docs/design/decisions.md`, "D31"): the two spans
/// are attributed to the same entry, and only the first carries the header
/// text itself.
#[tokio::test]
async fn alter_owner_to_is_its_own_adjacent_unparsed_span() {
    let path = objects_fixture(18, "default");
    let (spans, _) = map_of(&path).await;
    let (i, _) = spans
        .iter()
        .enumerate()
        .find(|(_, s)| matches!(&s.body, SpanBody::Statement(SchemaStatement::Table { name, .. }) if name == "objects.widgets"))
        .expect("objects.widgets must be a Table span");
    let next = &spans[i + 1];
    assert_eq!(next.body, SpanBody::Unparsed);
    assert_eq!(next.start, spans[i].end, "adjacent spans must share a boundary — no gap");
    assert!(spans[i].toc_owned, "objects.widgets' own comment carried the header");
    assert!(!next.toc_owned, "the OWNER TO follow-on inherited it instead");
    assert_eq!(next.toc, spans[i].toc, "both spans belong to the same TOC entry");
}

/// The file prologue (banner, `\restrict`, version headers, the
/// `SET`/`set_config` block) and epilogue (`\unrestrict`) all classify as
/// framing, never as an object.
#[tokio::test]
async fn prologue_and_epilogue_classify_as_framing() {
    let path = edge_cases_fixture(18, "default");
    let (spans, _) = map_of(&path).await;
    assert_eq!(spans[0].body, SpanBody::Framing);
    assert_eq!(spans.last().unwrap().body, SpanBody::Framing);
}

#[tokio::test]
async fn tiling_issue_reports_a_gap() {
    use pgdt_model::{Span, SpanBody as Body};
    let spans = vec![
        Span {
            start: 0,
            end: 10,
            database: None,
            text: None,
            toc: None,
            toc_owned: false,
            body: Body::Framing,
        },
        Span {
            start: 12,
            end: 20,
            database: None,
            text: None,
            toc: None,
            toc_owned: false,
            body: Body::Framing,
        },
    ];
    let issues = check_tiling(&spans, 20);
    assert_eq!(
        issues,
        vec![TilingIssue::Discontinuity { after_index: 0, span_end: 10, next_start: 12 }]
    );
}

#[tokio::test]
async fn tiling_issue_reports_an_overlap() {
    use pgdt_model::{Span, SpanBody as Body};
    let spans = vec![
        Span {
            start: 0,
            end: 10,
            database: None,
            text: None,
            toc: None,
            toc_owned: false,
            body: Body::Framing,
        },
        Span {
            start: 8,
            end: 20,
            database: None,
            text: None,
            toc: None,
            toc_owned: false,
            body: Body::Framing,
        },
    ];
    let issues = check_tiling(&spans, 20);
    assert_eq!(
        issues,
        vec![TilingIssue::Discontinuity { after_index: 0, span_end: 10, next_start: 8 }]
    );
}

#[tokio::test]
async fn tiling_issue_reports_a_short_final_span() {
    use pgdt_model::{Span, SpanBody as Body};
    let spans = vec![Span {
        start: 0,
        end: 10,
        database: None,
        text: None,
        toc: None,
        toc_owned: false,
        body: Body::Framing,
    }];
    let issues = check_tiling(&spans, 20);
    assert_eq!(issues, vec![TilingIssue::DoesNotReachEnd { last_end: 10, expected_end: 20 }]);
}

/// An `Unscanned` tail is a legitimate, tiling shape — a prefix-covering
/// partial scan (`docs/design/decisions.md`, "D30") is not exempt from the invariant.
#[tokio::test]
async fn an_unscanned_tail_tiles_cleanly() {
    use pgdt_model::{Span, SpanBody as Body};
    let spans = vec![
        Span {
            start: 0,
            end: 10,
            database: None,
            text: None,
            toc: None,
            toc_owned: false,
            body: Body::Framing,
        },
        Span {
            start: 10,
            end: 20,
            database: None,
            text: None,
            toc: None,
            toc_owned: false,
            body: Body::Unscanned,
        },
    ];
    assert!(check_tiling(&spans, 20).is_empty());
}

#[tokio::test]
async fn empty_span_list_against_a_zero_length_scan_tiles_cleanly() {
    assert!(check_tiling(&[], 0).is_empty());
}

/// Span text is **sliced from the file by offset**, so it survives the one
/// thing an accumulator cannot: a dollar-quoted function body, for which
/// `pgdt_dump`'s scanner emits no `Event::Line` at all
/// (`docs/design/decisions.md`, "D30"). If text were accumulated from events,
/// every function body in the file would be missing from it.
#[tokio::test]
async fn span_text_includes_dollar_quoted_bodies_events_never_surface() {
    let path = objects_fixture(16, "default");
    let source = LocalFileSource::open(&path).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    let spans = build_map(&source, &ScanOptions::default()).await.unwrap();

    let with_body =
        spans.iter().filter(|s| s.text.as_ref().is_some_and(|t| t.text.contains("$$"))).count();
    assert!(with_body > 0, "the objects fixture defines dollar-quoted function bodies");

    // Every stored text is exactly the file's own bytes for that range.
    for span in &spans {
        let Some(stored) = &span.text else { continue };
        assert!(!stored.truncated, "no fixture span is anywhere near the 64KB cap");
        assert_eq!(
            stored.text,
            &raw[span.start as usize..span.end as usize],
            "span at {}..{} does not match the file",
            span.start,
            span.end
        );
    }
}

/// `Data` spans never store text (their bytes are unbounded and carry
/// nothing a reader of the *map* wants), and neither does `Unscanned` — its
/// bytes are by definition unread.
#[tokio::test]
async fn data_and_unscanned_spans_store_no_text() {
    for path in all_fixtures() {
        let source = LocalFileSource::open(&path).unwrap();
        let spans = build_map(&source, &ScanOptions::default()).await.unwrap();
        for span in &spans {
            let stores = !matches!(span.body, SpanBody::Data(_) | SpanBody::Unscanned);
            assert_eq!(
                span.text.is_some(),
                stores,
                "{}: span at {} ({:?})",
                path.display(),
                span.start,
                std::mem::discriminant(&span.body)
            );
        }
    }
}

/// The 64KB cap bounds one span's stored text and marks that it did, while
/// the offsets stay whole — so a caller that needs the rest can still read
/// the file.
#[tokio::test]
async fn text_over_the_cap_is_truncated_and_marked() {
    use pgdt_dump::attach_text;
    use pgdt_model::{SPAN_STORED_TEXT_MAX_BYTES, Span};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.sql");
    let body = "x".repeat(SPAN_STORED_TEXT_MAX_BYTES * 2);
    std::fs::write(&path, &body).unwrap();
    let source = LocalFileSource::open(&path).unwrap();

    let mut spans = vec![Span {
        start: 0,
        end: body.len() as u64,
        database: None,
        text: None,
        toc: None,
        toc_owned: false,
        body: SpanBody::Framing,
    }];
    attach_text(&source, &mut spans).await.unwrap();

    let stored = spans[0].text.as_ref().unwrap();
    assert_eq!(stored.text.len(), SPAN_STORED_TEXT_MAX_BYTES);
    assert!(stored.truncated);
    assert_eq!(spans[0].end, body.len() as u64, "offsets are untouched by the cap");
}

/// A span over the cap ends its run and is read alone, capped, so the short
/// spans either side of it, contiguous and text-storing, are each stored whole.
#[tokio::test]
async fn a_short_span_beside_one_over_the_cap_is_stored_whole() {
    use pgdt_dump::attach_text;
    use pgdt_model::{SPAN_STORED_TEXT_MAX_BYTES, Span};

    let before = "SET client_encoding = 'UTF8';\n";
    // Longer than the cap times the three spans' count, so one read capped
    // from the first span's start ends before the last.
    let long = "x".repeat(SPAN_STORED_TEXT_MAX_BYTES * 4);
    let after = "SELECT 1;\n";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long_then_short.sql");
    std::fs::write(&path, format!("{before}{long}{after}")).unwrap();
    let source = LocalFileSource::open(&path).unwrap();

    let mut offset = 0;
    let mut spans: Vec<Span> = [before.len(), long.len(), after.len()]
        .into_iter()
        .map(|len| {
            let span = Span {
                start: offset,
                end: offset + len as u64,
                database: None,
                text: None,
                toc: None,
                toc_owned: false,
                body: SpanBody::Framing,
            };
            offset += len as u64;
            span
        })
        .collect();
    attach_text(&source, &mut spans).await.unwrap();

    let stored: Vec<_> = spans.iter().map(|s| s.text.as_ref().unwrap()).collect();
    assert_eq!((stored[0].text.as_str(), stored[0].truncated), (before, false));
    assert_eq!(stored[1].text.len(), SPAN_STORED_TEXT_MAX_BYTES);
    assert!(stored[1].truncated);
    assert_eq!((stored[2].text.as_str(), stored[2].truncated), (after, false));
}

/// What `Event::DollarQuoteEnd` is for: with no TOC comments, `scan.rs` emits
/// no `Event::Line` for the line carrying a `CREATE FUNCTION`'s own closing
/// `;`, so nothing else tells the accumulator the statement has ended
/// (`docs/design/decisions.md`, "D23") — without it, the two functions and
/// the table after them would collapse into **one** `Unparsed` span instead
/// of degrading to one span per object.
#[tokio::test]
async fn a_header_less_dump_degrades_to_one_span_per_object() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no_toc.sql");
    std::fs::write(
        &path,
        "CREATE TABLE public.a (id integer);\n\
         CREATE FUNCTION public.f() RETURNS integer\n\
         \x20   LANGUAGE sql\n\
         \x20   AS $$ SELECT 1 $$;\n\
         CREATE FUNCTION public.g() RETURNS integer\n\
         \x20   LANGUAGE sql\n\
         \x20   AS $_$ SELECT 2 $_$;\n\
         CREATE TABLE public.c (id integer);\n",
    )
    .unwrap();

    let (spans, size) = map_of(&path).await;
    assert!(check_tiling(&spans, size).is_empty(), "{:?}", check_tiling(&spans, size));
    assert_eq!(spans.len(), 4, "one span per object, not one span for the whole file");

    let names: Vec<Option<&str>> = spans
        .iter()
        .map(|s| match &s.body {
            SpanBody::Statement(SchemaStatement::Table { name, .. }) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        names,
        vec![Some("public.a"), None, None, Some("public.c")],
        "the table after two dollar-quoted bodies is still recognized as a table"
    );
}

/// `objects.widgets`' own TOC comment (`fixtures/18/objects/default.sql`,
/// `-- Name: widgets; Type: TABLE; Schema: objects; Owner: postgres`) fills
/// its span's `toc` — the TOC's own (unqualified) name alongside
/// `SchemaStatement::Table`'s schema-qualified one
/// (`docs/design/decisions.md`, "D31").
#[tokio::test]
async fn a_real_toc_header_fills_owner_kind_and_schema() {
    let path = objects_fixture(18, "default");
    let (spans, _) = map_of(&path).await;
    let widgets = spans
        .iter()
        .find(|s| matches!(&s.body, SpanBody::Statement(SchemaStatement::Table { name, .. }) if name == "objects.widgets"))
        .expect("objects.widgets must be a Table span");
    let toc = widgets.toc.as_ref().expect("a real pg_dump TOC comment must have parsed");
    assert_eq!(toc.name, "widgets", "the TOC tag is unqualified, unlike the statement's own name");
    assert_eq!(toc.kind, "TABLE");
    assert_eq!(toc.schema.as_deref(), Some("objects"));
    assert_eq!(toc.owner.as_deref(), Some("postgres"));
    assert_eq!(toc.tablespace, None);
}

/// `--no-owner` writes `Owner: -` on every entry (I16) — every parsed `toc`
/// in the file has `owner: None`, and none is lost entirely (the header
/// still parses; only the field is absent).
#[tokio::test]
async fn no_owner_fixture_parses_every_toc_header_with_no_owner() {
    let path = edge_cases_fixture(18, "no-owner");
    let (spans, _) = map_of(&path).await;
    let with_toc: Vec<_> = spans.iter().filter_map(|s| s.toc.as_ref()).collect();
    assert!(!with_toc.is_empty(), "no-owner.sql still carries TOC comments, just no owners");
    assert!(with_toc.iter().all(|t| t.owner.is_none()), "{with_toc:?}");
}

/// `build_index` reports the TOC-coverage figure as a file-level `Info`
/// diagnostic (`docs/design/decisions.md`, "D31"): every span
/// accounted for in `spans`, and a strictly higher `attributed` count than
/// the number
/// of spans that carry their *own* header, because every follow-on statement
/// (`ALTER ... OWNER TO`, etc.) now inherits its governing entry's `toc`
/// rather than counting as uncovered.
#[tokio::test]
async fn build_index_reports_toc_coverage_for_a_real_dump() {
    let path = objects_fixture(18, "default");
    let source = LocalFileSource::open(&path).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    let coverage = index
        .diagnostics
        .iter()
        .find_map(|d| match &d.kind() {
            DiagnosticKind::TocCoverage { attributed, spans } => Some((*attributed, *spans)),
            _ => None,
        })
        .expect("build_index must report a TocCoverage diagnostic");
    assert_eq!(coverage.1, index.spans.len());
    assert!(coverage.0 > 0, "a real pg_dump file carries TOC headers");
    assert!(coverage.0 <= coverage.1);

    let own_headers = index.spans.iter().filter(|s| s.toc_owned).count();
    assert!(
        coverage.0 > own_headers,
        "inheritance must attribute more spans ({}) than carry their own header ({own_headers})",
        coverage.0
    );
}

/// A header-less file — no `-- Name: ...` comments anywhere — reports zero
/// headers, the "running in degraded mode" signal the design calls a normal,
/// reported state rather than an error.
#[tokio::test]
async fn build_index_reports_zero_toc_coverage_for_a_header_less_dump() {
    let source = LocalFileSource::open(edge_cases()).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    let coverage = index
        .diagnostics
        .iter()
        .find_map(|d| match &d.kind() {
            DiagnosticKind::TocCoverage { attributed, spans } => Some((*attributed, *spans)),
            _ => None,
        })
        .expect("build_index must report a TocCoverage diagnostic");
    assert_eq!(coverage.0, 0, "the hand-written edge_cases.sql has no TOC comments at all");
}

/// The cross-reference set over a real fixture: `postgres` (every object's
/// owner, via both `Span::toc.owner` and the file's many `ALTER ... OWNER
/// TO`) and `fixture_reader` (the `GRANT`/`ALTER DEFAULT PRIVILEGES`
/// grantee) are both present; `PUBLIC` — also a real grantee in this fixture
/// (`GRANT SELECT ON TABLE objects.widgets TO PUBLIC;`) — is not.
/// `objects.tablespaced_table` is the fixture's one
/// non-default tablespace, referenced both by its TOC header's `;
/// Tablespace: fixture_ts` suffix and by the `SET default_tablespace =
/// fixture_ts;` framing ahead of its definition; the surrounding `SET
/// default_tablespace = '';` reset lines are never a reference either way.
#[tokio::test]
async fn build_index_records_referenced_roles_and_tablespaces() {
    let path = objects_fixture(16, "default");
    let source = LocalFileSource::open(&path).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    assert!(index.roles.contains("postgres"));
    assert!(index.roles.contains("fixture_reader"));
    assert!(!index.roles.iter().any(|r| r.eq_ignore_ascii_case("public")));
    assert_eq!(index.tablespaces, ["fixture_ts".to_string()].into_iter().collect());
}

/// A role named `PUBLIC` and a tablespace named `PG_DEFAULT`, each a name a
/// server can create, in `pg_dump` 16.15's output verbatim but for its
/// `\restrict` key: kept wherever the dump names them — the TOC `Owner:`
/// and `Tablespace:` fields raw, `OWNER TO`, `SET default_tablespace` and a
/// grantee quoted — while the pseudo-role, written bare as `PUBLIC`, is not
/// (I85).
#[tokio::test]
async fn a_role_named_public_and_a_tablespace_named_pg_default_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kd91.sql");
    std::fs::write(&path, PUBLIC_ROLE_DUMP).unwrap();
    let source = LocalFileSource::open(&path).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    let roles: Vec<&str> = index.roles.iter().map(String::as_str).collect();
    assert_eq!(roles, ["PUBLIC", "postgres"]);
    assert_eq!(index.tablespaces, ["PG_DEFAULT".to_string()].into_iter().collect());

    // The pseudo-role is the one grant on `t` naming `PUBLIC` bare.
    let mut without_role = PUBLIC_ROLE_DUMP.replace("Owner: PUBLIC", "Owner: postgres");
    without_role = without_role.replace("OWNER TO \"PUBLIC\"", "OWNER TO postgres");
    without_role = without_role.replace("TO \"PUBLIC\";", "TO fixture_reader;");
    std::fs::write(&path, without_role).unwrap();
    let source = LocalFileSource::open(&path).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    let roles: Vec<&str> = index.roles.iter().map(String::as_str).collect();
    assert_eq!(roles, ["fixture_reader", "postgres"]);
}

const PUBLIC_ROLE_DUMP: &str = r#"--
-- PostgreSQL database dump
--

\restrict kd91

-- Dumped from database version 16.15 (Debian 16.15-1.pgdg13+2)
-- Dumped by pg_dump version 16.15 (Debian 16.15-1.pgdg13+2)

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

SET default_tablespace = "PG_DEFAULT";

SET default_table_access_method = heap;

--
-- Name: t; Type: TABLE; Schema: public; Owner: PUBLIC; Tablespace: PG_DEFAULT
--

CREATE TABLE public.t (
    id integer
);


ALTER TABLE public.t OWNER TO "PUBLIC";

SET default_tablespace = '';

--
-- Name: u; Type: TABLE; Schema: public; Owner: postgres
--

CREATE TABLE public.u (
    id integer
);


ALTER TABLE public.u OWNER TO postgres;

--
-- Data for Name: t; Type: TABLE DATA; Schema: public; Owner: PUBLIC
--

COPY public.t (id) FROM stdin;
\.


--
-- Data for Name: u; Type: TABLE DATA; Schema: public; Owner: postgres
--

COPY public.u (id) FROM stdin;
\.


--
-- Name: TABLE t; Type: ACL; Schema: public; Owner: PUBLIC
--

GRANT SELECT ON TABLE public.t TO PUBLIC;


--
-- Name: TABLE u; Type: ACL; Schema: public; Owner: postgres
--

GRANT SELECT ON TABLE public.u TO "PUBLIC";


--
-- PostgreSQL database dump complete
--

\unrestrict kd91

"#;

/// An `INSERT` run's value holding `$$` neither ends the run nor hides the
/// block after it: the scanner and the run's end lex alike (`pgdt_dump`'s `lex`).
#[tokio::test]
async fn an_insert_run_holding_a_dollar_pair_keeps_every_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inserts.sql");
    std::fs::write(
        &path,
        "--\n-- Data for Name: a; Type: TABLE DATA; Schema: public; Owner: -\n--\n\n\
         INSERT INTO public.a VALUES (1, 'costs $$ here');\n\
         INSERT INTO public.a VALUES (2, E'it\\'s $x$');\n\
         INSERT INTO public.a VALUES (3, 'x');\n\n\
         --\n-- Data for Name: b; Type: TABLE DATA; Schema: public; Owner: -\n--\n\n\
         COPY public.b (id) FROM stdin;\n1\n\\.\n",
    )
    .unwrap();
    let (spans, size) = map_of(&path).await;
    assert!(check_tiling(&spans, size).is_empty());
    let data: Vec<(String, u64)> = spans
        .iter()
        .filter_map(|s| match &s.body {
            SpanBody::Data(DataBlock::Rows(block)) => {
                Some((block.header.qualified_name(), block.record.row_count))
            }
            _ => None,
        })
        .collect();
    assert_eq!(data, [("public.a".to_string(), 3), ("public.b".to_string(), 1)]);
}

/// Real output with `$` outside every dollar-quoted body
/// (`scripts/fixture_schema_objects.sql`, `objects."price$$list"`): `$$` in a
/// quoted name, in its TOC comments, `COPY` header, `COMMENT` and constraint,
/// and `$x$` in a default. At every routine version the scanner finds every
/// block the file holds, that table's two rows included.
#[tokio::test]
async fn a_dollar_outside_a_body_hides_no_block_on_any_routine_version() {
    for version in pgdt_fixtures::VERSIONS {
        for flavor in ["default", "verbose"] {
            let path = objects_fixture(version, flavor);
            let text = std::fs::read_to_string(&path).unwrap();
            let headers = text
                .lines()
                .filter(|line| line.starts_with("COPY ") && line.ends_with(" FROM stdin;"))
                .count();
            let source = LocalFileSource::open(&path).unwrap();
            let index = build_index(&source, &ScanOptions::default()).await.unwrap();
            assert_eq!(index.blocks().count(), headers, "pg_dump {version} {flavor}");
            let rows: Vec<u64> = index
                .blocks()
                .filter(|b| b.header.matches("objects.price$$list"))
                .map(|b| b.record.row_count)
                .collect();
            assert_eq!(rows, [2], "pg_dump {version} {flavor}");
        }
    }
}
