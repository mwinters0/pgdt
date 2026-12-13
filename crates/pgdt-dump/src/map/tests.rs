use super::*;
use crate::insert::DeclaredColumn;
use crate::scan::{Event, Scanner};
use pgdt_core::{BlockHeader, Position};
use pgdt_model::{
    CompressedContainer, DataBlock, DiagnosticKind, FileLine, Finding, LabelPlacement, RowSyntax,
    SchemaStatement, Span, SpanBody, StandardStrings, StatementLine, TocHeader, TypeKind,
};

/// Feed `lines`, `\n`-joined from `*offset`, through a scanner resumed
/// there, handing `builder` each line, each dollar-quoted body's close and
/// each `INSERT` run's start and end as a pass does, and move `*offset` past
/// them: the file's bytes up to whatever the test hands `builder` next.
fn feed(builder: &mut Builder, offset: &mut u64, lines: &[&str]) {
    feed_to(builder, offset, lines, false);
}

/// [`feed`], `eof` saying whether `lines` end the file.
fn feed_to(builder: &mut Builder, offset: &mut u64, lines: &[&str], eof: bool) {
    let mut text = Vec::new();
    for line in lines {
        text.extend_from_slice(line.as_bytes());
        text.push(b'\n');
    }
    // Numbering from the first line wherever it resumes: no test feeding
    // through here reads a block's line.
    let mut scanner =
        Scanner::resume(Position::in_file(*offset), None, StandardStrings::On, FileLine::FIRST);
    while let Some(event) = scanner.next_event(&text, eof).unwrap() {
        match event {
            Event::Line(line) => builder.feed_line(&line),
            Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
            Event::RunStart(start) => builder.on_run_start(*start),
            Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
            Event::RunTuple(_) | Event::RunStatementEnd(_) => {}
            other => panic!("only lines and runs are fed here, got {other:?}"),
        }
    }
    *offset += text.len() as u64;
}

/// Feed `lines` through a fresh [`Builder`] and return the finished spans.
fn spans_of(lines: &[&str]) -> Vec<Span> {
    let mut builder = Builder::new();
    let mut offset = 0u64;
    feed_to(&mut builder, &mut offset, lines, true);
    builder.finish(offset)
}

#[test]
fn looks_like_framing_statement_matches_set_and_set_config_only() {
    assert!(looks_like_framing_statement("SET statement_timeout = 0;"));
    assert!(looks_like_framing_statement(
        "SELECT pg_catalog.set_config('search_path', '', false);"
    ));
    assert!(looks_like_framing_statement("set client_encoding = 'UTF8';"));
    assert!(!looks_like_framing_statement("CREATE TABLE t (id integer);"));
    assert!(!looks_like_framing_statement("SELECT 1;"));
}

#[test]
fn a_toc_commented_table_is_one_span_from_the_comment_through_the_statement() {
    let spans = spans_of(&[
        "--",
        "-- Name: t; Type: TABLE; Schema: public; Owner: postgres",
        "--",
        "",
        "CREATE TABLE public.t (",
        "    id integer",
        ");",
    ]);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].start, 0);
    assert!(
        matches!(&spans[0].body, SpanBody::Statement(SchemaStatement::Table { name, .. }) if name == "public.t")
    );
    assert_eq!(
        spans[0].toc,
        Some(TocHeader {
            dump_id: None,
            name: "t".to_string(),
            kind: "TABLE".to_string(),
            schema: Some("public".to_string()),
            owner: Some("postgres".to_string()),
            tablespace: None,
        })
    );
}

/// The input `pg_dump` writes on which `looks_like_toc_name_line`'s refusal
/// of `"Data for "` changes an outcome, and therefore what pins it: I31's
/// `--disable-triggers` shape, where `SET SESSION
/// AUTHORIZATION DEFAULT;` stands between the `-- Data for Name:` block
/// and the `COPY` header it heads. Accepting the prefix would run the
/// entry into that statement's span, where `push_statement_span`'s
/// `Framing` veto discards the header outright; refusing keeps it on a
/// `Framing` span of its own. The data span is unattributed either way,
/// which is not what this test is about.
///
/// Deficiency register: `deficiency: KD1` — under I31's shape every data
/// span in the file loses its TOC attribution, `COPY` and `INSERT` alike,
/// so `Span::toc` is `None` where a plain dump names the table, and the
/// coverage diagnostic, counting the entry once on its comment block's own
/// span, counts it against more spans than a plain dump's. Under `--inserts`
/// a table holding no rows has no run of no rows either, the statements
/// following its entry (D174), so it is unlisted where its `COPY` dump lists
/// it empty. **(c) unowned**, the shape being opt-in. Closing it takes three changes that land together —
/// accept the prefix, veto on framing differently, re-tile the seam — and
/// this test is the only thing that can observe the outcome.
#[test]
fn a_data_entry_keeps_its_own_span_when_disable_triggers_intervenes() {
    let mut builder = Builder::new();
    let mut offset = 0u64;
    feed(
        &mut builder,
        &mut offset,
        &[
            "--",
            "-- Data for Name: t; Type: TABLE DATA; Schema: public; Owner: postgres",
            "--",
            "",
            "SET SESSION AUTHORIZATION DEFAULT;",
            "",
            "ALTER TABLE public.t DISABLE TRIGGER ALL;",
            "",
        ],
    );
    let header_offset = offset;
    builder.on_copy_start(CopyStart {
        header: BlockHeader {
            schema: Some("public".to_string()),
            table: "t".to_string(),
            columns: vec!["id".to_string()],
        },
        header_offset,
        data_offset: header_offset + 32,
        line: FileLine::FIRST,
    });
    let terminator_offset = header_offset + 48;
    let end_offset = terminator_offset + 3;
    let end = CopyEnd { terminator_offset, end_offset, row_count: 1, longest_line: None };
    builder.on_copy_end(end, BlockRecord { row_count: 1, ..BlockRecord::default() });
    let spans = builder.finish(end_offset);

    assert_eq!(spans[0].start, 0);
    assert!(matches!(spans[0].body, SpanBody::Framing));
    assert!(spans[0].toc_owned, "the entry survives on the comment block's own span");
    assert_eq!(spans[0].toc.as_ref().map(|t| t.name.as_str()), Some("t"));

    let data = spans.last().expect("the COPY block is the last span");
    assert!(matches!(data.body, SpanBody::Data(_)));
    assert_eq!(data.toc, None, "I31: the intervening statements cost the data its entry");
}

/// The whole statistics entry — comment block and the
/// `pg_restore_relation_stats()` call it heads — is **one** span owning
/// its TOC entry.
#[test]
fn a_statistics_entry_is_one_attributed_span() {
    let spans = spans_of(&[
        "--",
        "-- Statistics for Name: widgets; Type: STATISTICS DATA; Schema: objects; Owner: -",
        "--",
        "",
        "SELECT * FROM pg_catalog.pg_restore_relation_stats(",
        "    'version', '180000'::integer,",
        "    'relation', 'objects.widgets'::regclass,",
        "    'relpages', '1'::integer",
        ");",
    ]);
    assert_eq!(spans.len(), 1);
    assert!(spans[0].toc_owned);
    assert_eq!(spans[0].toc.as_ref().map(|t| t.kind.as_str()), Some("STATISTICS DATA"));
}

/// A `-- Data for Name: ...` entry heading an `INSERT` run is **one**
/// span owning its TOC entry, the same shape `on_copy_start` produces for
/// a `COPY` block: `on_run_start` absorbs the pending comment, so the run
/// starts at the comment's offset rather than at its first `INSERT` line.
/// Its block is addressed from that line, to just past its last, and with
/// no DDL said its columns are the server's names for an unnamed `VALUES`
/// list's.
#[test]
fn an_insert_run_absorbs_its_data_entry_and_owns_it() {
    let lines = [
        "--",
        "-- Data for Name: widgets; Type: TABLE DATA; Schema: public; Owner: postgres",
        "--",
        "",
        "INSERT INTO public.widgets VALUES (1, 'alpha');",
        "INSERT INTO public.widgets VALUES (2, 'beta');",
    ];
    let first: u64 = lines[..4].iter().map(|line| line.len() as u64 + 1).sum();
    let spans = spans_of(&lines);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].start, 0, "the span opens at the comment, not at the first INSERT");
    assert!(spans[0].toc_owned);
    assert_eq!(spans[0].toc.as_ref().map(|t| t.kind.as_str()), Some("TABLE DATA"));
    match &spans[0].body {
        SpanBody::Data(DataBlock::Rows(run)) if run.syntax.is_insert() => {
            assert_eq!(run.header.qualified_name(), "public.widgets");
            assert_eq!(run.header.columns, ["column1", "column2"]);
            assert_eq!(run.record.row_count, 2);
            assert_eq!(run.address.header_offset, first);
            assert_eq!(run.address.data_offset, first);
            assert_eq!(run.address.end_offset, spans[0].end);
            assert_eq!(run.address.terminator_offset, spans[0].end);
        }
        other => panic!("expected an INSERT run, got {other:?}"),
    }
}

/// **A `TABLE DATA` entry no statement follows is a span of its own up to
/// the next entry's comment** (`docs/design/decisions.md`, "D174"): a run
/// of no rows owning its entry, addressed just past its comment, its columns
/// those its table is said to declare — or, declared nowhere, the comment
/// alone, a `Framing` span owning it. Either way the next entry keeps its
/// own comment and header.
#[test]
fn a_data_entry_no_statement_follows_is_its_own_span() {
    let lines = [
        "--",
        "-- Data for Name: empty; Type: TABLE DATA; Schema: public; Owner: postgres",
        "--",
        "",
        "",
        "",
        "--",
        "-- Data for Name: full; Type: TABLE DATA; Schema: public; Owner: postgres",
        "--",
        "",
        "INSERT INTO public.full VALUES (1);",
    ];
    let offset_of = |k: usize| lines[..k].iter().map(|line| line.len() as u64 + 1).sum::<u64>();
    let text = lines.iter().map(|line| format!("{line}\n")).collect::<String>();
    for declared in [true, false] {
        let mut builder = Builder::new();
        let mut scanner = Scanner::new();
        while let Some(event) = scanner.next_event(text.as_bytes(), true).unwrap() {
            match event {
                Event::Line(line) => builder.feed_line(&line),
                Event::RunStart(start) => {
                    let said = (declared && start.table == "empty").then(|| {
                        let class = pgdt_core::internal::BareNumber::Text;
                        let bits = pgdt_core::internal::BitString::Digits;
                        vec![DeclaredColumn { name: "id".into(), generated: false, class, bits }]
                    });
                    builder.on_run_start(*start);
                    scanner.declare_run(said);
                }
                Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
                Event::RunTuple(_) | Event::RunStatementEnd(_) => {}
                other => panic!("{other:?}"),
            }
        }
        let spans = builder.finish(text.len() as u64);
        assert_eq!(spans.len(), 2, "declared: {declared}");
        assert_eq!((spans[0].start, spans[0].end), (0, offset_of(6)));
        assert!(spans[0].toc_owned);
        assert_eq!(spans[0].toc.as_ref().map(|t| t.name.as_str()), Some("empty"));
        assert_eq!(spans[1].toc.as_ref().map(|t| t.name.as_str()), Some("full"));
        match &spans[0].body {
            SpanBody::Data(DataBlock::Rows(run)) => {
                assert!(declared);
                assert_eq!(run.syntax, RowSyntax::Insert { strings: StandardStrings::On });
                assert_eq!(run.header.qualified_name(), "public.empty");
                assert_eq!(run.header.columns, ["id"]);
                assert_eq!(run.record.row_count, 0);
                let at = offset_of(3);
                let address = &run.address;
                let offsets = [address.header_offset, address.data_offset];
                assert_eq!(offsets, [at, at]);
                assert_eq!([address.terminator_offset, address.end_offset], [at, at]);
            }
            SpanBody::Framing => assert!(!declared),
            other => panic!("{other:?}"),
        }
    }
}

/// A run whose lines take every shape that is not its first line's prefix
/// restated is one run, its tuples counted: a value carrying a raw newline;
/// a continuation that *looks* like a comment and is really string content;
/// a blank line between statements; and a statement spelled with an extra
/// space, which the byte-prefix check refuses and the name's parse accepts.
#[test]
fn an_insert_run_folds_the_same_way_when_its_lines_take_the_slow_path() {
    let spans = spans_of(&[
        "--",
        "-- Data for Name: widgets; Type: TABLE DATA; Schema: public; Owner: postgres",
        "--",
        "",
        "INSERT INTO public.widgets VALUES (1, 'alpha');",
        "INSERT INTO public.widgets VALUES (2, 'two",
        "-- lines, and this is not a comment');",
        "",
        "INSERT INTO  public.widgets VALUES (3, 'gamma');",
        "INSERT INTO public.widgets VALUES (4, 'it''s ok');",
    ]);
    assert_eq!(spans.len(), 1);
    match &spans[0].body {
        SpanBody::Data(DataBlock::Rows(run)) if run.syntax.is_insert() => {
            assert_eq!(run.header.qualified_name(), "public.widgets");
            assert_eq!(run.record.row_count, 4);
        }
        other => panic!("expected an INSERT run, got {other:?}"),
    }
}

/// **A run's tag records the `standard_conforming_strings` it opened
/// under** (`docs/design/decisions.md`, "D179"), a run of no statement's
/// included, and a scanner resumed past the `SET` records the setting its
/// caller states.
#[test]
fn a_run_s_tag_records_the_strings_it_opened_under() {
    let lines = [
        "SET standard_conforming_strings = off;",
        "INSERT INTO public.a VALUES ('x\\'y');",
        "",
        "--",
        "-- Data for Name: empty; Type: TABLE DATA; Schema: public; Owner: postgres",
        "--",
        "",
        "",
        "--",
        "-- A comment",
        "--",
        "",
        "SET standard_conforming_strings = on;",
        "INSERT INTO public.b VALUES ('z\\');",
    ];
    let offset_of = |k: usize| lines[..k].iter().map(|line| line.len() as u64 + 1).sum::<u64>();
    let text = lines.iter().map(|line| format!("{line}\n")).collect::<String>();
    let tags = |mut scanner: Scanner| {
        let at = scanner.position() as usize;
        let mut builder = Builder::new();
        while let Some(event) = scanner.next_event(&text.as_bytes()[at..], true).unwrap() {
            match event {
                Event::Line(line) => builder.feed_line(&line),
                Event::RunStart(start) => {
                    let said = (start.table == "empty").then(|| {
                        let class = pgdt_core::internal::BareNumber::Text;
                        let bits = pgdt_core::internal::BitString::Digits;
                        vec![DeclaredColumn { name: "id".into(), generated: false, class, bits }]
                    });
                    builder.on_run_start(*start);
                    scanner.declare_run(said);
                }
                Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
                Event::RunTuple(_) | Event::RunStatementEnd(_) => {}
                other => panic!("{other:?}"),
            }
        }
        let spans = builder.finish(text.len() as u64);
        let runs = spans.into_iter().filter_map(|span| match span.body {
            SpanBody::Data(DataBlock::Rows(run)) => Some((run.header.table, run.syntax)),
            _ => None,
        });
        runs.collect::<Vec<_>>()
    };
    let (on, off) = (StandardStrings::On, StandardStrings::Off);
    let insert = |strings| RowSyntax::Insert { strings };
    assert_eq!(
        tags(Scanner::new()),
        [("a".into(), insert(off)), ("empty".into(), insert(off)), ("b".into(), insert(on))]
    );
    let resumed = |strings| {
        tags(Scanner::resume(Position::in_file(offset_of(1)), None, strings, FileLine::FIRST))
    };
    assert_eq!(resumed(off)[0], ("a".into(), insert(off)));
    assert_eq!(resumed(on)[0], ("a".into(), insert(on)));
}

/// **A run's rows are its tuples**, however many a statement holds, as
/// `--rows-per-insert` writes them; and a run a `COPY` header follows with
/// no comment between is closed there rather than dropped, the scanner
/// ending it before the block opens.
#[test]
fn a_run_counts_its_tuples_and_closes_before_a_block() {
    let text = b"INSERT INTO public.t VALUES\n\t(1, 'a'),\n\t(2, 'b');\n\
        INSERT INTO public.t VALUES\n\t(3, 'c');\n\
        COPY public.u (a) FROM stdin;\n1\n\\.\n";
    let mut builder = Builder::new();
    let mut scanner = Scanner::new();
    while let Some(event) = scanner.next_event(text, true).unwrap() {
        match event {
            Event::RunStart(start) => builder.on_run_start(*start),
            Event::RunTuple(_) | Event::RunStatementEnd(_) | Event::Row(_) => {}
            Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
            Event::CopyStart(start) => builder.on_copy_start(*start),
            Event::CopyEnd(end) => {
                let record = BlockRecord { row_count: end.row_count, ..BlockRecord::default() };
                builder.on_copy_end(*end, record);
            }
            other => panic!("{other:?}"),
        }
    }
    let offset = text.len() as u64;
    let data: Vec<_> = builder
        .finish(offset)
        .into_iter()
        .filter_map(|span| match span.body {
            SpanBody::Data(DataBlock::Rows(block)) => {
                Some((block.syntax, block.header.qualified_name(), block.record.row_count))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        data,
        [
            (RowSyntax::Insert { strings: StandardStrings::On }, "public.t".to_string(), 3),
            (RowSyntax::Copy, "public.u".to_string(), 1),
        ]
    );
}

/// The byte-prefix check must not let `public.widgets2` continue
/// `public.widgets`'s run: it is a prefix of the longer name, so the
/// byte after it has to end the identifier.
#[test]
fn a_table_whose_name_extends_the_runs_own_starts_a_new_run() {
    let spans = spans_of(&[
        "INSERT INTO public.widgets VALUES (1);",
        "INSERT INTO public.widgets2 VALUES (2);",
    ]);
    let runs: Vec<_> = spans
        .iter()
        .filter_map(|s| match &s.body {
            SpanBody::Data(DataBlock::Rows(run)) if run.syntax.is_insert() => {
                Some((run.header.table.as_str(), run.record.row_count))
            }
            _ => None,
        })
        .collect();
    assert_eq!(runs, vec![("widgets", 1), ("widgets2", 1)]);
}

/// `_printTocEntry()`'s last field runs to the line's end (I18), so the TOC
/// header is read from the line as `pg_dump` wrote it: `COMMENT ON
/// EXTENSION`'s empty `Owner: ` is an attributed entry with no owner, and an
/// owner or tablespace name ending in a space reaches the cross-reference
/// sets whole.
#[test]
fn a_toc_header_is_read_to_the_end_of_its_line() {
    let comment = spans_of(&[
        "--",
        "-- Name: EXTENSION file_fdw; Type: COMMENT; Schema: -; Owner: ",
        "--",
        "",
        "COMMENT ON EXTENSION file_fdw IS 'foreign-data wrapper for flat file access';",
    ]);
    assert_eq!(comment.len(), 1);
    assert!(comment[0].toc_owned);
    assert_eq!(
        comment[0].toc,
        Some(TocHeader {
            dump_id: None,
            name: "EXTENSION file_fdw".to_string(),
            kind: "COMMENT".to_string(),
            schema: None,
            owner: None,
            tablespace: None,
        })
    );

    let mut builder = Builder::new();
    let mut offset = 0u64;
    feed(
        &mut builder,
        &mut offset,
        &[
            "--",
            "-- Name: t; Type: TABLE; Schema: public; Owner: bob ",
            "--",
            "",
            "CREATE TABLE public.t (id integer);",
            "",
            "--",
            "-- Name: u; Type: TABLE; Schema: public; Owner: carol; Tablespace: fast ",
            "--",
            "",
            "CREATE TABLE public.u (id integer);",
        ],
    );
    assert!(builder.roles().contains("bob "), "{:?}", builder.roles());
    assert!(builder.tablespaces().contains("fast "), "{:?}", builder.tablespaces());
    let spans = builder.finish(offset);
    assert_eq!(spans[0].toc.as_ref().and_then(|t| t.owner.as_deref()), Some("bob "));
    assert_eq!(spans[1].toc.as_ref().and_then(|t| t.tablespace.as_deref()), Some("fast "));
}

/// `--verbose` inserts `-- TOC entry ...`/`-- Dependencies: ...` lines
/// ahead of the Name line (`fixtures/*/objects/verbose.sql`) — they don't
/// parse as headers themselves, and don't stop the Name line after them
/// from being recognized.
#[test]
fn verbose_lines_ahead_of_the_name_line_do_not_prevent_it_parsing() {
    let spans = spans_of(&[
        "--",
        "-- TOC entry 7 (class 2615 OID 16386)",
        "-- Name: objects; Type: SCHEMA; Schema: -; Owner: postgres",
        "--",
        "",
        "CREATE SCHEMA objects;",
    ]);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].toc.as_ref().map(|t| t.name.as_str()), Some("objects"));
}

/// A `Data` span's `toc` comes from its own `-- Data for Name: ...`
/// comment, threaded through `pending_data` from `on_copy_start` to
/// `on_copy_end`.
#[test]
fn a_data_span_carries_the_toc_header_its_data_for_name_comment_parsed_to() {
    let mut builder = Builder::new();
    let mut offset = 0u64;
    feed(
        &mut builder,
        &mut offset,
        &["--", "-- Data for Name: t; Type: TABLE DATA; Schema: public; Owner: postgres", "--", ""],
    );
    let header_offset = offset;
    builder.on_copy_start(CopyStart {
        header: BlockHeader {
            schema: Some("public".to_string()),
            table: "t".to_string(),
            columns: vec!["id".to_string()],
        },
        header_offset,
        data_offset: header_offset + 32,
        line: FileLine::FIRST,
    });
    let terminator_offset = header_offset + 48;
    let end_offset = terminator_offset + 3;
    let end = CopyEnd { terminator_offset, end_offset, row_count: 1, longest_line: None };
    builder.on_copy_end(end, BlockRecord { row_count: 1, ..BlockRecord::default() });

    let spans = builder.finish(end_offset);
    assert_eq!(spans.len(), 1);
    assert!(matches!(spans[0].body, SpanBody::Data(_)));
    assert_eq!(spans[0].toc.as_ref().map(|t| t.kind.as_str()), Some("TABLE DATA"));
}

/// An entry whose `; Owner: ` is empty clears a pending partition-root
/// marker as any entry's header does: its header is read with its trailing
/// space, so a block no entry heads after it takes no marker the entry
/// stood between.
#[test]
fn an_entry_with_an_empty_owner_clears_a_pending_partition_root_marker() {
    let mut builder = Builder::new();
    let mut offset = 0u64;
    feed(
        &mut builder,
        &mut offset,
        &[
            "-- load via partition root public.root",
            "",
            "--",
            "-- Name: TABLE t; Type: COMMENT; Schema: public; Owner: ",
            "--",
            "",
            "COMMENT ON TABLE public.t IS 'x';",
            "",
        ],
    );
    let header_offset = offset;
    builder.on_copy_start(CopyStart {
        header: BlockHeader {
            schema: Some("public".to_string()),
            table: "t".to_string(),
            columns: vec!["id".to_string()],
        },
        header_offset,
        data_offset: header_offset + 32,
        line: FileLine::FIRST,
    });
    let terminator_offset = header_offset + 48;
    let end_offset = terminator_offset + 3;
    let end = CopyEnd { terminator_offset, end_offset, row_count: 1, longest_line: None };
    builder.on_copy_end(end, BlockRecord { row_count: 1, ..BlockRecord::default() });

    let roots: Vec<_> = builder
        .finish(end_offset)
        .into_iter()
        .filter_map(|span| match span.body {
            SpanBody::Data(DataBlock::Rows(block)) => Some(block.partition_root),
            _ => None,
        })
        .collect();
    assert_eq!(roots, [None]);
}

/// A statement with no preceding TOC comment at all — the header-less
/// fallback — carries no `toc` and `toc_owned: false`, there being no
/// governing entry for it to inherit.
#[test]
fn a_statement_with_no_toc_comment_carries_no_toc_header() {
    let spans = spans_of(&["CREATE EXTENSION pgcrypto;"]);
    assert_eq!(spans[0].toc, None);
    assert!(!spans[0].toc_owned);
}

/// TOC inheritance: a follow-on statement with no TOC comment of its own
/// (`ALTER SCHEMA ... OWNER TO ...;`, mirroring
/// `fixtures/*/objects/default.sql`) inherits the governing entry's header
/// instead of carrying `None` (`docs/design/decisions.md`, "D31"). Both
/// spans carry the *same* `toc`; only the first has `toc_owned: true`.
#[test]
fn a_follow_on_statement_inherits_the_governing_toc_header() {
    let spans = spans_of(&[
        "--",
        "-- Name: objects; Type: SCHEMA; Schema: -; Owner: postgres",
        "--",
        "",
        "CREATE SCHEMA objects;",
        "",
        "ALTER SCHEMA objects OWNER TO postgres;",
    ]);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[1].body, SpanBody::Unparsed);
    assert_eq!(spans[0].toc, spans[1].toc, "both spans belong to the same TOC entry");
    assert!(spans[0].toc.is_some());
    assert!(spans[0].toc_owned, "the first span's own comment carried the header");
    assert!(!spans[1].toc_owned, "the second span inherited it");
}

/// Inheritance keeps propagating across more than one follow-on in a
/// row — every span until the next boundary carries the *same* governing
/// header, mirroring `fixtures/16/objects/default.sql`'s
/// `objects.simple_config`.
#[test]
fn several_consecutive_follow_ons_all_inherit_the_same_header() {
    let spans = spans_of(&[
        "--",
        "-- Name: t; Type: TEXT SEARCH CONFIGURATION; Schema: public; Owner: postgres",
        "--",
        "",
        "CREATE TEXT SEARCH CONFIGURATION public.t (COPY = simple);",
        "",
        "ALTER TEXT SEARCH CONFIGURATION public.t ALTER MAPPING FOR asciiword WITH simple;",
        "",
        "ALTER TEXT SEARCH CONFIGURATION public.t ALTER MAPPING FOR word WITH simple;",
    ]);
    assert_eq!(spans.len(), 3);
    assert!(spans[0].toc_owned);
    assert!(!spans[1].toc_owned);
    assert!(!spans[2].toc_owned);
    assert!(spans[0].toc.is_some());
    assert_eq!(spans[0].toc, spans[1].toc);
    assert_eq!(spans[1].toc, spans[2].toc);
}

/// A mid-file `SET default_tablespace = ...;` classifies as `Framing`
/// (`looks_like_framing_statement`), never inherits even when it directly
/// follows a governed entry, and clears the governing header for whatever
/// comes after it (`docs/design/decisions.md`, "D31").
#[test]
fn a_mid_file_framing_statement_never_inherits_and_clears_the_governing_header() {
    let spans = spans_of(&[
        "--",
        "-- Name: t; Type: TABLE; Schema: public; Owner: postgres",
        "--",
        "",
        "CREATE TABLE public.t (id integer);",
        "",
        "SET default_tablespace = '';",
        "",
        "CREATE EXTENSION pgcrypto;",
    ]);
    assert_eq!(spans.len(), 3);
    assert!(spans[0].toc.is_some());
    assert_eq!(spans[1].body, SpanBody::Framing);
    assert_eq!(spans[1].toc, None, "a Framing span never carries an inherited header");
    assert!(!spans[1].toc_owned);
    assert_eq!(
        spans[2].toc, None,
        "the Framing statement must clear the governing header for what follows it"
    );
}

/// `\connect` clears the governing header the same way `Framing` does —
/// a statement in the newly-connected database has no TOC entry of its
/// own to inherit from the previous database's last one.
#[test]
fn connect_clears_the_governing_toc_header() {
    let spans = spans_of(&[
        "--",
        "-- Name: t; Type: TABLE; Schema: public; Owner: postgres",
        "--",
        "",
        "CREATE TABLE public.t (id integer);",
        "\\connect two",
        "CREATE EXTENSION pgcrypto;",
    ]);
    let last = spans.last().unwrap();
    assert!(
        matches!(&last.body, SpanBody::Statement(SchemaStatement::Extension { name, .. }) if name == "pgcrypto")
    );
    assert_eq!(last.toc, None);
}

/// A `COPY` block with no TOC comment of its own resets inheritance the
/// same way `Framing`/`Connect` do: the entry governing *before* the block
/// does not leak past it, the `Data` span itself carrying `toc: None`.
#[test]
fn a_copy_block_with_no_comment_of_its_own_resets_inheritance() {
    let mut builder = Builder::new();
    let mut offset = 0u64;
    feed(
        &mut builder,
        &mut offset,
        &[
            "--",
            "-- Name: t; Type: TABLE; Schema: public; Owner: postgres",
            "--",
            "",
            "CREATE TABLE public.t (id integer);",
            "",
        ],
    );
    let header_offset = offset;
    builder.on_copy_start(CopyStart {
        header: BlockHeader {
            schema: Some("public".to_string()),
            table: "t".to_string(),
            columns: vec!["id".to_string()],
        },
        header_offset,
        data_offset: header_offset + 32,
        line: FileLine::FIRST,
    });
    let terminator_offset = header_offset + 48;
    let end_offset = terminator_offset + 3;
    let end = CopyEnd { terminator_offset, end_offset, row_count: 1, longest_line: None };
    builder.on_copy_end(end, BlockRecord { row_count: 1, ..BlockRecord::default() });
    offset = end_offset;
    feed(&mut builder, &mut offset, &["CREATE EXTENSION pgcrypto;"]);

    let spans = builder.finish(offset);
    assert_eq!(spans.len(), 3, "table, COPY block, extension");
    assert!(matches!(spans[1].body, SpanBody::Data(_)));
    assert_eq!(spans[1].toc, None, "no comment preceded this COPY header");
    assert_eq!(
        spans[2].toc, None,
        "the table's header must not leak across the uncommented COPY block"
    );
}

#[test]
fn a_non_toc_comment_and_a_bare_statement_are_two_adjacent_spans() {
    let spans = spans_of(&["-- just a note, not a TOC entry", "", "CREATE EXTENSION pgcrypto;"]);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].body, SpanBody::Framing);
    assert!(
        matches!(&spans[1].body, SpanBody::Statement(SchemaStatement::Extension { name, .. }) if name == "pgcrypto")
    );
    assert_eq!(spans[0].end, spans[1].start, "no gap between adjacent spans");
}

#[test]
fn a_toc_comment_block_with_no_trailing_statement_closes_at_scan_end() {
    let spans = spans_of(&["--", "-- Name: x; Type: SCHEMA; Schema: -; Owner: postgres", "--"]);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].body, SpanBody::Unparsed);
}

#[test]
fn connect_opens_its_own_connect_span_and_switches_the_database() {
    let spans = spans_of(&["\\connect one", "CREATE EXTENSION pgcrypto;"]);
    assert_eq!(spans[0].body, SpanBody::Connect { database: "one".to_string() });
    assert_eq!(
        spans[0].database.as_deref(),
        Some("one"),
        "the \\connect line's own span is attributed to the database it establishes"
    );
    assert_eq!(spans[1].database.as_deref(), Some("one"));
}

/// The case the module docs' "Span boundaries" section exists for: a
/// dollar-quoted function body swallows its own closing `;` entirely
/// (never reaches `Event::Line`), so with no `DollarQuoteEnd` fed, only
/// the next TOC comment's boundary can close the span. `feed_line` here is given only the lines a real
/// scan would still emit.
#[test]
fn a_dollar_quoted_function_with_no_trailing_statement_closes_at_the_next_toc_comment() {
    let spans = spans_of(&[
        "--",
        "-- Name: f; Type: FUNCTION; Schema: public; Owner: postgres",
        "--",
        "",
        "CREATE FUNCTION public.f() RETURNS void",
        "    LANGUAGE plpgsql",
        // The `AS $$ ... $$;` body is entirely invisible to `Event::Line`
        // (`crate::scan`'s dollar-quote handling) — omitted here, exactly
        // matching what a real scan would (not) emit.
        "",
        "--",
        "-- Name: g; Type: SCHEMA; Schema: -; Owner: postgres",
        "--",
        "",
        "CREATE SCHEMA g;",
    ]);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].body, SpanBody::Unparsed, "CREATE FUNCTION isn't a classified shape");
    assert_eq!(spans[0].end, spans[1].start);
    assert_eq!(spans[1].body, SpanBody::Unparsed, "CREATE SCHEMA isn't a classified shape");
}

#[test]
fn a_backslash_meta_command_is_its_own_single_line_framing_span() {
    let spans = spans_of(&["\\restrict aToken", "CREATE EXTENSION pgcrypto;"]);
    assert_eq!(spans[0].body, SpanBody::Framing);
    assert_eq!(spans[0].end, spans[1].start);
}

/// I9's two-line version-header block gets its own span kind rather than
/// generic `Framing`, so `crate::ddl::dump_metadata_from_spans` can
/// recover the strings without re-reading the file.
#[test]
fn version_header_lines_become_their_own_span() {
    let spans = spans_of(&[
        "-- Dumped from database version 16.15",
        "-- Dumped by pg_dump version 16.15",
        "",
        "CREATE EXTENSION pgcrypto;",
    ]);
    assert_eq!(spans.len(), 2);
    assert_eq!(
        spans[0].body,
        SpanBody::VersionHeader {
            server_version: Some("16.15".to_string()),
            pg_dump_version: Some("16.15".to_string()),
        }
    );
}

/// A `--binary-upgrade` dump's `ALTER TYPE ... ADD VALUE ...;` (I6) gets
/// its own span kind rather than falling into the generic `Unparsed`
/// bucket, so `crate::ddl::dump_metadata_from_spans` can fold the
/// label into the `TypeDef` span it targets.
#[test]
fn binary_upgrade_add_value_becomes_its_own_span() {
    let spans = spans_of(&["ALTER TYPE public.mood ADD VALUE 'sad';"]);
    assert_eq!(
        spans[0].body,
        SpanBody::Statement(SchemaStatement::AlterTypeAddValue {
            type_name: "public.mood".to_string(),
            label: "sad".to_string(),
            placement: None,
        })
    );
}

/// A hand-written `ADD VALUE … BEFORE` or `AFTER` places its label beside
/// the neighbour it names, which is where `AddEnumLabel` puts it in the
/// type's sort order (I33): the folded labels are `pg_enum`'s order, not the
/// order the statements came in. One naming a neighbour no label read here
/// carries places it nowhere this can say, so the label is left out and the
/// enum inexact; one carrying more than a placement is not read at all.
#[test]
fn an_added_label_is_placed_beside_its_neighbour() {
    let labels = |lines: &[&str]| -> (Vec<String>, bool) {
        let metadata = crate::ddl::dump_metadata_from_spans(&spans_of(lines));
        match &metadata.databases[0].types[0].kind {
            TypeKind::Enum { labels, exact } => (labels.clone(), *exact),
            other => panic!("{other:?}"),
        }
    };
    let owned = |labels: &[&str]| labels.iter().map(ToString::to_string).collect::<Vec<_>>();
    let declared = "CREATE TYPE public.mood AS ENUM ('sad', 'ok', 'happy');";
    assert_eq!(
        labels(&[
            declared,
            "ALTER TYPE public.mood ADD VALUE 'awful' BEFORE 'sad';",
            "ALTER TYPE public.mood ADD VALUE 'meh' AFTER 'sad';",
            "ALTER TYPE public.mood ADD VALUE 'fine' after  'ok' ;",
            "ALTER TYPE public.mood ADD VALUE 'ecstatic';",
            "ALTER TYPE public.mood ADD VALUE 'glad' BEFORE 'ecstatic';",
        ]),
        (owned(&["awful", "sad", "meh", "ok", "fine", "happy", "glad", "ecstatic"]), true)
    );
    assert_eq!(
        spans_of(&["ALTER TYPE public.mood ADD VALUE 'it''s' BEFORE 'o''k';"])[0].body,
        SpanBody::Statement(SchemaStatement::AlterTypeAddValue {
            type_name: "public.mood".to_string(),
            label: "it's".to_string(),
            placement: Some(LabelPlacement::Before("o'k".to_string())),
        })
    );
    assert_eq!(
        labels(&[declared, "ALTER TYPE public.mood ADD VALUE 'meh' AFTER 'fine';"]),
        (owned(&["sad", "ok", "happy"]), false)
    );
    for unread in [
        "ALTER TYPE public.mood ADD VALUE 'meh' AFTER E'sad';",
        "ALTER TYPE public.mood ADD VALUE 'meh' BESIDE 'sad';",
        "ALTER TYPE public.mood ADD VALUE 'meh' AFTER 'sad' AFTER 'ok';",
    ] {
        assert_eq!(
            spans_of(&[unread])[0].body,
            SpanBody::Statement(SchemaStatement::EnumLabelsUnread {
                type_name: Some("public.mood".to_string())
            }),
            "{unread}"
        );
        assert_eq!(
            labels(&[declared, unread]),
            (owned(&["sad", "ok", "happy"]), false),
            "{unread}"
        );
    }
}

/// So does its `ALTER TYPE ... DROP ATTRIBUTE ...;`, the fold removing the
/// composite's placeholder field.
#[test]
fn binary_upgrade_drop_attribute_becomes_its_own_span() {
    let spans =
        spans_of(&["ALTER TYPE public.trio DROP ATTRIBUTE \"........pg.dropped.2........\";"]);
    assert_eq!(
        spans[0].body,
        SpanBody::Statement(SchemaStatement::AlterTypeDropAttribute {
            type_name: "public.trio".to_string(),
            attribute: "........pg.dropped.2........".to_string(),
        })
    );
}

/// An `ALTER TYPE` that could change an enum's labels and is not read is
/// a span of its own naming the type, and leaves that enum's labels
/// inexact — while one changing nothing a label is, and an `ADD VALUE`
/// that is read, leave them exact. One naming no type declared here
/// leaves every enum declared so far inexact, and a definition after it
/// is exact again.
#[test]
fn an_alter_type_changing_labels_unread_leaves_them_inexact() {
    let exactness = |lines: &[&str]| -> Vec<(String, bool)> {
        let metadata = crate::ddl::dump_metadata_from_spans(&spans_of(lines));
        metadata.databases[0]
            .types
            .iter()
            .map(|t| match &t.kind {
                TypeKind::Enum { exact, .. } => (t.name.clone(), *exact),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let declared = [
        "CREATE TYPE public.mood AS ENUM ('sad', 'ok');",
        "CREATE TYPE public.size AS ENUM ('s');",
    ];
    let with = |extra: &[&'static str]| {
        let mut lines = declared.to_vec();
        lines.extend_from_slice(extra);
        exactness(&lines)
    };
    let both = |mood: bool, size: bool| {
        vec![("public.mood".to_string(), mood), ("public.size".to_string(), size)]
    };
    assert_eq!(with(&[]), both(true, true));
    for exact in [
        "ALTER TYPE public.mood OWNER TO postgres;",
        "ALTER TYPE public.mood ADD VALUE 'happy' AFTER 'ok';",
        "ALTER TYPE public.mood  add   Value 'happy';",
        "ALTER TYPE public.mood RENAME TO feeling;",
    ] {
        assert_eq!(with(&[exact]), both(true, true), "{exact}");
    }
    for unread in [
        "ALTER TYPE public.mood RENAME VALUE 'ok' TO 'fine';",
        "ALTER TYPE public.mood ADD VALUE IF NOT EXISTS 'happy';",
        "ALTER TYPE public.mood ADD VALUE E'happy';",
        "ALTER TYPE public.mood /* why */ ADD VALUE 'happy';",
    ] {
        let spans = spans_of(&[unread]);
        assert_eq!(
            spans[0].body,
            SpanBody::Statement(SchemaStatement::EnumLabelsUnread {
                type_name: Some("public.mood".to_string())
            }),
            "{unread}"
        );
        assert_eq!(with(&[unread]), both(false, true), "{unread}");
    }
    for unmatched in
        ["ALTER TYPE mood RENAME VALUE 'ok' TO 'fine';", "ALTER TYPE mood ADD VALUE 'happy';"]
    {
        assert_eq!(with(&[unmatched]), both(false, false), "{unmatched}");
    }
    assert_eq!(
        exactness(&[declared[0], "ALTER TYPE mood ADD VALUE 'happy';", declared[1],]),
        both(false, true)
    );
    assert_eq!(
        exactness(&[
            declared[0],
            "ALTER TYPE public.mood RENAME VALUE 'ok' TO 'fine';",
            "CREATE TYPE public.mood AS ENUM ('ok');",
        ]),
        vec![("public.mood".to_string(), true)]
    );
    assert_eq!(
        exactness(&["CREATE TYPE public.mood AS ENUM ('sad', E'ok');"]),
        vec![("public.mood".to_string(), false)]
    );
}

/// The case [`Builder::snapshot`] exists for: `pgdt_mapping`'s forward pass
/// needs a tiling span list *before* the scan reaches its true end, right
/// after a `CopyEnd`, `mode` being `Idle` from the `CopyStart` before
/// it. `check_tiling` is checked at every such boundary
/// rather than only at the very end.
#[test]
fn snapshot_tiles_the_prefix_seen_so_far_at_every_copy_end() {
    let mut builder = Builder::new();
    let mut offset = 0u64;

    feed(&mut builder, &mut offset, &["CREATE EXTENSION pgcrypto;"]);
    assert!(check_tiling(&builder.snapshot(offset), offset).is_empty());

    feed(&mut builder, &mut offset, &["CREATE SCHEMA g;"]);
    assert!(check_tiling(&builder.snapshot(offset), offset).is_empty());

    let header_offset = offset;
    builder.on_copy_start(CopyStart {
        header: BlockHeader {
            schema: Some("public".to_string()),
            table: "t".to_string(),
            columns: vec!["id".to_string()],
        },
        header_offset,
        data_offset: header_offset + 32,
        line: FileLine::FIRST,
    });
    let terminator_offset = header_offset + 48;
    let end_offset = terminator_offset + 3;
    let end = CopyEnd { terminator_offset, end_offset, row_count: 1, longest_line: None };
    builder.on_copy_end(end, BlockRecord { row_count: 1, ..BlockRecord::default() });
    offset = end_offset;

    let snapshot = builder.snapshot(end_offset);
    let issues = check_tiling(&snapshot, end_offset);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(matches!(snapshot.last().unwrap().body, SpanBody::Data(_)));
    assert_eq!(snapshot.last().unwrap().end, end_offset);

    feed(&mut builder, &mut offset, &["CREATE SCHEMA h;"]);
    let finished = builder.finish(offset);
    let issues = check_tiling(&finished, offset);
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(finished.len(), 4, "extension, schema g, the COPY block, schema h");
}

/// `snapshot` and `finish`, called at the same watermark once nothing
/// more will ever be fed, must agree; `finish` just also takes
/// ownership.
#[test]
fn snapshot_agrees_with_finish_at_the_same_watermark() {
    let lines = ["CREATE EXTENSION pgcrypto;", "", "CREATE SCHEMA g;"];
    let drive = || {
        let mut builder = Builder::new();
        let mut offset = 0u64;
        feed(&mut builder, &mut offset, &lines);
        (builder, offset)
    };

    let (builder, offset) = drive();
    let via_snapshot = builder.snapshot(offset);
    let (builder, offset) = drive();
    let via_finish = builder.finish(offset);

    assert_eq!(via_snapshot, via_finish);
}

/// The spacing the gzip warning tests index at: small enough that a payload
/// of a few MiB spans many spacings, as a dump spans the shipped one.
const GZIP_SPACING: u64 = 256 * 1024;

/// `len` bytes of `COPY`-like lines, each another row.
fn copy_lines(len: usize) -> Vec<u8> {
    let mut plain = Vec::with_capacity(len + 64);
    let mut id = 0u64;
    while plain.len() < len {
        id += 1;
        plain.extend(format!("{id}\trow {id}\t{}\n", id.wrapping_mul(7919) % 10_007).as_bytes());
    }
    plain.truncate(len);
    plain
}

/// `len` bytes of one row repeated: what zlib codes as a match of its
/// longest a symbol, ending a block only when its symbol buffer fills.
fn one_row(len: usize) -> Vec<u8> {
    b"7\n".repeat(len / 2)
}

/// `plain` gzipped by `flate2` — over zlib-rs, the engine `libz-rs-sys`
/// exports, in every build (the workspace's `Cargo.toml`) — at `level`,
/// written 8 KiB a call with `Z_NO_FLUSH` and finished with `Z_FINISH`, the
/// calls `pg_dump`'s `gzwrite` makes: indexed in memory at [`GZIP_SPACING`].
fn gzip_indexed(plain: &[u8], level: u32) -> pgdt_io::CompressionIndex {
    use std::io::Write as _;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(level));
    for piece in plain.chunks(8192) {
        encoder.write_all(piece).unwrap();
    }
    let member = encoder.finish().unwrap();
    pgdt_io::CompressionIndex::Gzip(pgdt_io::internal::gzip_indexed_in_memory(
        &member,
        GZIP_SPACING,
    ))
}

/// **D19's gzip rule**: a member whose writer wrote a block of codes not
/// static across more than twice the spacing has no seek structure, and is
/// warned in gzip's words, naming the unit against the spacing and the
/// remedy. One row repeated is a dynamic block of a few MiB from zlib, its
/// longest match a symbol, more than twice this spacing — and the count
/// says nothing of the writer.
#[test]
fn a_gzip_unit_wider_than_twice_its_spacing_is_warned_in_gzip_words() {
    let index = gzip_indexed(&one_row(16 << 20), 6);
    assert!(
        index.largest_unit() > 2 * GZIP_SPACING,
        "the writer must end no block for a spacing for this to mean anything: {} unit(s), the \
         largest {}",
        index.unit_count(),
        index.largest_unit()
    );
    assert!(!index.is_seekable());
    let warned = non_seekable_compression_diagnostic(Some(&index)).expect("warned");
    let DiagnosticKind::NonSeekableCompressedSource { container, block_count, largest_unit } =
        warned.kind()
    else {
        panic!("{warned:?}");
    };
    assert_eq!(*container, CompressedContainer::Gzip { spacing: GZIP_SPACING });
    assert_eq!((*block_count, *largest_unit), (index.unit_count(), index.largest_unit()));
    let message = warned.message();
    assert!(message.starts_with("this gzip source has no seek structure"), "{message}");
    assert!(message.contains(&format!("{largest_unit} byte(s)")), "{message}");
    assert!(message.contains(&format!("{GZIP_SPACING}-byte spacing")), "{message}");
    assert!(message.contains("`bgzip` or `gzip`"), "{message}");
    assert!(!message.contains(".xz"), "{message}");
}

/// **D19's zstd rule**: a frame declaring an 8 MiB window spaces its
/// checkpoints twelve windows apart, so a file under that spacing and over
/// twice gzip's is one unit, warned in zstd's words, naming the spacing the
/// window set and the seekable format as the remedy.
#[test]
fn a_zstd_unit_wider_than_twice_gzips_spacing_is_warned_in_zstd_words() {
    let plain = one_row((48 << 20) + 2);
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), 1).unwrap();
    encoder.window_log(23).unwrap();
    std::io::Write::write_all(&mut encoder, &plain).unwrap();
    let file = encoder.finish().unwrap();
    let spacing = 12 * (8 << 20);
    let index =
        pgdt_io::CompressionIndex::Zstd(pgdt_io::internal::zstd_indexed_in_memory(&file, spacing));
    assert!(index.largest_unit() > 48 << 20 && !index.is_seekable(), "twice gzip's 24 MiB");
    let warned = non_seekable_compression_diagnostic(Some(&index)).expect("warned");
    let DiagnosticKind::NonSeekableCompressedSource { container, .. } = warned.kind() else {
        panic!("{warned:?}");
    };
    assert_eq!(*container, CompressedContainer::Zstd { spacing, seek_table: false });
    let message = warned.message();
    assert!(message.starts_with("this zstd source has no seek structure"), "{message}");
    assert!(message.contains(&format!("{spacing} bytes apart")), "{message}");
    assert!(message.contains("seekable format"), "{message}");
}

/// **Where a gzip file is not warned**: under the spacing, one unit by the
/// reader's choice, whatever its writer; written at the default level, which
/// ends a block every few tens of KB, its units at most a spacing and a block
/// wide; and at level 1 over zlib-rs, which ends no block before the final
/// one, its one static block checkpointed inside.
#[test]
fn a_gzip_file_under_the_spacing_or_ending_its_blocks_is_not_warned() {
    let short = gzip_indexed(&copy_lines(GZIP_SPACING as usize / 2), 1);
    assert_eq!(short.unit_count(), 1);
    assert!(short.is_seekable());
    assert_eq!(non_seekable_compression_diagnostic(Some(&short)), None);

    for level in [6, 1] {
        let ended = gzip_indexed(&copy_lines(4 << 20), level);
        assert!(ended.unit_count() > 2 && ended.is_seekable(), "{}", ended.largest_unit());
        assert_eq!(non_seekable_compression_diagnostic(Some(&ended)), None);
    }
}

/// A statement ends at psql's `;` whatever follows it on its line, a comment
/// here, so the next is a span of its own rather than joined to it.
#[test]
fn a_statement_ends_at_its_semicolon_before_a_comment_on_its_line() {
    let spans = spans_of(&[
        "CREATE TABLE public.t (id integer); -- a note",
        "CREATE TABLE public.u (id integer);",
    ]);
    assert_eq!(spans.len(), 2);
    assert!(
        matches!(&spans[0].body, SpanBody::Statement(SchemaStatement::Table { name, .. }) if name == "public.t")
    );
    assert!(
        matches!(&spans[1].body, SpanBody::Statement(SchemaStatement::Table { name, .. }) if name == "public.u")
    );
}

/// The table and record of each `INSERT` run among `spans`.
fn run_records(spans: &[Span]) -> Vec<(String, &BlockRecord)> {
    fn run(span: &Span) -> Option<(String, &BlockRecord)> {
        match &span.body {
            SpanBody::Data(DataBlock::Rows(run)) if run.syntax.is_insert() => {
                Some((run.header.table.clone(), &*run.record))
            }
            _ => None,
        }
    }
    spans.iter().filter_map(run).collect()
}

/// **A run's record names its first statement a read cannot take as
/// written, and its first holding a `\v`**, each by the line it begins on,
/// its offset and its LFs relative to the run's first byte
/// (`docs/design/decisions.md`, "D177").
#[test]
fn a_run_s_record_names_its_first_unread_and_vertical_tab_statements() {
    let lines = [
        "-- Data for Name: t; Type: TABLE DATA; Schema: public; Owner: o",
        "--",
        "",
        "INSERT INTO public.t VALUES (1, 'a');",
        "INSERT INTO public.t VALUES (2, E'\\v');",
        "INSERT INTO public.t VALUES (3, 1 + 1);",
        "INSERT INTO public.t VALUES (4, lower('b'));",
    ];
    let offset_of = |k: usize| lines[..k].iter().map(|line| line.len() as u64 + 1).sum::<u64>();
    let spans = spans_of(&lines);
    let [(table, record)] = &run_records(&spans)[..] else { panic!("one run: {spans:?}") };
    assert_eq!(table, "t");
    let at = |k: usize| StatementLine { offset: offset_of(k) - offset_of(3), lines: k as u64 - 3 };
    assert_eq!(
        record.unread_statement,
        Some(UnreadStatement { line: at(5), construct: pgdt_model::Construct::Operator })
    );
    assert_eq!(record.vertical_tab_statement, Some(at(4)));
}

/// **Each table of the hand-written `refused` dump opening with a statement
/// past the ceiling has its run's record say so at its first line**, and
/// `readable`'s says nothing; a `WITH` heading `with_query`'s data opens no
/// run, which the statement after it opens (`KD188`).
#[test]
fn every_refused_fixture_run_records_its_first_statement_unread() {
    use pgdt_model::Construct as C;
    let text = std::fs::read(pgdt_fixtures::inserts("refused").0).unwrap();
    let mut builder = Builder::new();
    let mut scanner = Scanner::new();
    while let Some(event) = scanner.next_event(&text, true).unwrap() {
        match event {
            Event::Line(line) => builder.feed_line(&line),
            Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
            Event::RunStart(start) => builder.on_run_start(*start),
            Event::RunEnd(end) => builder.on_run_end(*end, BlockRecord::default()),
            Event::RunTuple(_) | Event::RunStatementEnd(_) => {}
            other => panic!("{other:?}"),
        }
    }
    let spans = builder.finish(text.len() as u64);
    let line = StatementLine { offset: 0, lines: 0 };
    let first = |construct| Some(UnreadStatement { line, construct });
    let expected = [
        ("cast", first(C::Cast)),
        ("expression", first(C::Expression)),
        ("function_call", first(C::FunctionCall)),
        ("insert_select", first(C::Select)),
        ("on_conflict_update", first(C::OnConflict)),
        ("operator", first(C::Operator)),
        ("readable", None),
        ("returning", first(C::Returning)),
        ("with_query", None),
    ];
    let got: Vec<_> = run_records(&spans)
        .into_iter()
        .map(|(table, record)| {
            assert_eq!(record.vertical_tab_statement, None, "{table}");
            (table, record.unread_statement)
        })
        .collect();
    let expected: Vec<_> = expected.iter().map(|(t, u)| (t.to_string(), *u)).collect();
    assert_eq!(got, expected);
}
