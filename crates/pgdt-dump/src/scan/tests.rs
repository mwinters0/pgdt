use super::*;
use crate::insert::Construct;
use pgdt_core::internal::{BareNumber, BitString};
use pgdt_model::Block;

/// Every event `scanner` reads of `file` in `chunk_size` chunks, through
/// [`ChunkedScanner`] as a read loop drives it, handed to `on_event`.
fn each_event(
    scanner: Scanner,
    file: &[u8],
    chunk_size: usize,
    on_event: impl FnMut(Event<'_>),
) -> Result<()> {
    each_event_read(scanner, file, ReadOptions::default().with_chunk_size(chunk_size), on_event)
}

/// [`each_event`] under `read`.
fn each_event_read(
    scanner: Scanner,
    file: &[u8],
    read: ReadOptions,
    mut on_event: impl FnMut(Event<'_>),
) -> Result<()> {
    let mut chunked = ChunkedScanner::new(scanner, file.len() as u64, read);
    loop {
        let mut chunk = chunked.next_chunk_of(file)?;
        while let Some(event) = chunk.next_event()? {
            on_event(event);
        }
        if chunked.at_end() {
            return Ok(());
        }
    }
}

/// **A raw CR ending a line keeps its byte only where the line ends inside
/// a quoted literal or identifier** (I90), an `E''` one's escaped CR
/// included; a statement's line, a comment, a block comment's line and a
/// `COPY` row lose it, wherever a chunk boundary falls.
#[test]
fn a_raw_cr_ending_a_line_is_kept_only_inside_a_quoted_region() {
    fn lines(file: &[u8], chunk_size: usize) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        each_event(Scanner::new(), file, chunk_size, |event| match event {
            Event::Line(line) => out.push(line.raw.to_vec()),
            Event::Row(row) => out.push(row.raw.to_vec()),
            _ => {}
        })
        .unwrap();
        out
    }
    let file: &[u8] = b"-- comment\r\nCREATE TYPE e AS ENUM ('a\r\nb', E'c\\\r\nd');\r\n\
        CREATE TABLE \"t\r\nu\" (/* x\r\n */ m e);\r\n\
        COPY public.t (m) FROM stdin;\r\na\\r\\nb\r\n\\.\r\n";
    let expected: [&[u8]; 8] = [
        b"-- comment",
        b"CREATE TYPE e AS ENUM ('a\r",
        b"b', E'c\\\r",
        b"d');",
        b"CREATE TABLE \"t\r",
        b"u\" (/* x",
        b" */ m e);",
        b"a\\r\\nb",
    ];
    for chunk_size in [1usize, 2, 7, 4096] {
        let got = lines(file, chunk_size);
        assert_eq!(got, expected.map(<[u8]>::to_vec), "chunk_size {chunk_size}");
    }
}

/// Every row's bytes `scanner` surfaces over `file` in `chunk_size` chunks,
/// or the error it stops on.
fn rows_of(scanner: Scanner, file: &[u8], chunk_size: usize) -> Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    each_event(scanner, file, chunk_size, |event| {
        if let Event::Row(row) = event {
            out.push(row.raw.to_vec());
        }
    })?;
    Ok(out)
}

/// A row's ending is its first CR no backslash escapes, an escaped one —
/// behind an odd run of backslashes — being data.
#[test]
fn a_row_ends_at_its_first_unescaped_cr() {
    let cases: [(&[u8], RowEnding); 8] = [
        (b"1\ta", RowEnding::Lf),
        (b"1\ta\r", RowEnding::CrLf),
        (b"1\ta\\\r", RowEnding::Lf),
        (b"1\ta\\\\\r", RowEnding::CrLf),
        (b"1\\\r\ta\r", RowEnding::CrLf),
        (b"1\ra\r", RowEnding::Cr),
        (b"1\\\\\ra", RowEnding::Cr),
        (b"\r", RowEnding::CrLf),
    ];
    for (line, ending) in cases {
        assert_eq!(RowEnding::of(line), ending, "{:?}", String::from_utf8_lossy(line));
    }
}

/// **A row ending otherwise than its block's first row is refused as a
/// restore refuses it** (I91), naming the table and `COPY`'s line,
/// wherever a chunk boundary falls; the `\.` line ends a block whatever
/// its rows end in, and the next block fixes its own.
#[test]
fn a_row_ending_otherwise_than_its_block_s_first_is_refused() {
    let refused: [(&[u8], u64, RowEndingRefusal); 4] = [
        (b"1\n2\r\n3\n", 2, RowEndingRefusal::LiteralCarriageReturn),
        (b"1\n2\r3\n", 2, RowEndingRefusal::LiteralCarriageReturn),
        (b"1\r\n2\r\n3\n", 3, RowEndingRefusal::LiteralNewline),
        (b"1\r\n2\r3\r\n", 2, RowEndingRefusal::LiteralCarriageReturn),
    ];
    for (rows, at, why) in refused {
        let mut file = b"COPY public.ok (a) FROM stdin;\r\n1\r\n\\.\n".to_vec();
        file.extend_from_slice(b"COPY public.t (a) FROM stdin;\n");
        let line_offset = file.len() as u64
            + rows
                .split_inclusive(|&b| b == b'\n')
                .take(at as usize - 1)
                .map(<[u8]>::len)
                .sum::<usize>() as u64;
        file.extend_from_slice(rows);
        file.extend_from_slice(b"\\.\n");
        for chunk_size in [1usize, 2, 7, 4096] {
            match rows_of(Scanner::new(), &file, chunk_size) {
                Err(Error::RowEndingRefused { table, line, line_offset: offset, refusal }) => {
                    assert_eq!(
                        (table.as_str(), line, offset.offset(), refusal),
                        ("public.t", at, line_offset, why),
                        "{rows:?} at chunk_size {chunk_size}"
                    );
                }
                other => panic!("{rows:?} at chunk_size {chunk_size}: {other:?}"),
            }
        }
    }
}

/// The rows a restore reads are read, each without its ending: a CR LF
/// block's, a CR a backslash escapes kept as the last field's byte, the
/// `\.` line ending either block in either form; a block whose first row
/// holds a bare CR is checked for nothing (`KD101`); and a scanner resumed
/// inside a block checks nothing, its mapping pass having checked.
#[test]
fn the_rows_a_restore_reads_are_read_without_their_endings() {
    let file: &[u8] = b"COPY public.t (a) FROM stdin;\r\n1\r\n2\\\r\r\n\\.\n\
        COPY public.u (a) FROM stdin;\n3\\\r\n4\n\\.\r\n\
        COPY public.v (a) FROM stdin;\n5\r6\n7\r\n\\.\n";
    let expected: [&[u8]; 6] = [b"1", b"2\\\r", b"3\\\r", b"4", b"5\r6", b"7"];
    for chunk_size in [1usize, 2, 7, 4096] {
        let got = rows_of(Scanner::new(), file, chunk_size).unwrap();
        assert_eq!(got, expected.map(<[u8]>::to_vec), "chunk_size {chunk_size}");
    }
    let interior: &[u8] = b"1\n2\r\n3\n\\.\n";
    let resumed =
        Scanner::resume(Position::in_file(0), Some((0, 1)), StandardStrings::On, FileLine::FIRST);
    assert_eq!(rows_of(resumed, interior, 3).unwrap(), [&b"1"[..], b"2", b"3"].map(<[u8]>::to_vec));
}

/// **A `\.` line ending the file with no LF after it is refused where a
/// restore refuses it** (I91), naming the marker's offset and its table,
/// wherever a chunk boundary falls: `\.` alone in any block, and `\.` CR in
/// one whose rows end in LF or CR LF. `\.` LF and `\.` CR LF still end a
/// block there, and `\.` CR ends one of no rows, or of bare-CR rows
/// (`KD101`), which the server reads.
#[test]
fn a_terminator_ending_the_file_with_no_lf_is_refused_where_a_restore_refuses_it() {
    let header: &[u8] = b"COPY public.t (a) FROM stdin;\n";
    let refused: [(&[u8], &[u8]); 5] = [
        (b"1\n", b"\\."),
        (b"1\r\n", b"\\."),
        (b"", b"\\."),
        (b"1\n", b"\\.\r"),
        (b"1\r\n", b"\\.\r"),
    ];
    for (rows, marker) in refused {
        let file = [header, rows, marker].concat();
        let offset = (header.len() + rows.len()) as u64;
        for chunk_size in [1usize, 2, 7, 4096] {
            match rows_of(Scanner::new(), &file, chunk_size) {
                Err(Error::UnendedCopyTerminator { offset: at, table }) => assert_eq!(
                    (at.offset(), table.as_deref()),
                    (offset, Some("public.t")),
                    "{file:?} at chunk_size {chunk_size}"
                ),
                other => panic!("{file:?} at chunk_size {chunk_size}: {other:?}"),
            }
        }
    }
    /// A block's rows, its one row's bytes, and its marker.
    type Read = (&'static [u8], Option<&'static [u8]>, &'static [u8]);
    let read: [Read; 6] = [
        (b"1\n", Some(b"1"), b"\\.\n"),
        (b"1\n", Some(b"1"), b"\\.\r\n"),
        (b"1\r\n", Some(b"1"), b"\\.\n"),
        (b"1\r\n", Some(b"1"), b"\\.\r\n"),
        (b"", None, b"\\.\r"),
        (b"1\r2\n", Some(b"1\r2"), b"\\.\r"),
    ];
    for (rows, row, marker) in read {
        let file = [header, rows, marker].concat();
        for chunk_size in [1usize, 2, 7, 4096] {
            let got = rows_of(Scanner::new(), &file, chunk_size);
            let expected: Vec<Vec<u8>> = row.iter().map(|row| row.to_vec()).collect();
            assert_eq!(got.ok(), Some(expected), "{file:?} at chunk_size {chunk_size}");
        }
    }
    let resumed =
        Scanner::resume(Position::in_file(0), Some((0, 1)), StandardStrings::On, FileLine::FIRST);
    assert!(matches!(
        rows_of(resumed, b"2\n\\.", 3),
        Err(Error::UnendedCopyTerminator { offset, table: None }) if offset.offset() == 2
    ));
}

/// **A row's ending found a read at a time is the one its whole line has**,
/// however its bytes are cut: every line of up to six bytes over a
/// backslash, a CR and a byte that is neither, fed in every split into three
/// runs.
#[test]
fn a_row_ending_found_in_pieces_is_the_whole_lines() {
    let alphabet = *b"\\\ra";
    let mut lines = vec![Vec::new()];
    for _ in 0..6 {
        let longer: Vec<Vec<u8>> = lines
            .iter()
            .filter(|line| line.len() == lines.last().unwrap().len())
            .flat_map(|line| {
                alphabet.iter().map(move |&b| {
                    let mut next = line.clone();
                    next.push(b);
                    next
                })
            })
            .collect();
        lines.extend(longer);
    }
    for line in &lines {
        let whole = RowEnding::of(line);
        for a in 0..=line.len() {
            for b in a..=line.len() {
                let mut scan = EndingScan::default();
                for run in [&line[..a], &line[a..b], &line[b..]] {
                    scan.feed(run);
                }
                assert_eq!(scan.ending(), whole, "{line:?} cut at {a} and {b}");
            }
        }
    }
}

/// **Each line says whether it ends a statement**, at psql's `;` (I96),
/// whatever follows it, and the statement a producer left without one ends
/// as the map closes it — at a `--` line between tokens and where a
/// dollar-quoted body closes — so the next statement is counted afresh;
/// wherever a chunk boundary falls.
#[test]
fn each_line_says_whether_it_ends_a_statement() {
    fn flags(file: &[u8], chunk_size: usize) -> Vec<(Vec<u8>, bool, bool)> {
        let mut out = Vec::new();
        each_event(Scanner::new(), file, chunk_size, |event| match event {
            Event::Line(line) => {
                out.push((line.raw.to_vec(), line.between_tokens, line.ends_statement))
            }
            Event::DollarQuoteEnd(_) => out.push((b"$$".to_vec(), true, false)),
            _ => {}
        })
        .unwrap();
        out
    }
    let file: &[u8] = b"CREATE TABLE t (id int); -- a note\n\
        COMMENT ON TABLE t IS 'a;\n\
        b';\n\
        CREATE TABLE u (id int\n\
        -- its `;` left off\n\
        CREATE TABLE v (\n\
        id int);\n\
        CREATE FUNCTION f() RETURNS int AS $$ SELECT (1 $$\n\
        LANGUAGE sql;\n\
        SELECT 1 \\; SELECT 2;\n";
    let expected: [(&[u8], bool, bool); 10] = [
        (b"CREATE TABLE t (id int); -- a note", true, true),
        (b"COMMENT ON TABLE t IS 'a;", true, false),
        (b"b';", false, true),
        (b"CREATE TABLE u (id int", true, false),
        (b"-- its `;` left off", true, false),
        (b"CREATE TABLE v (", true, false),
        (b"id int);", true, true),
        (b"$$", true, false),
        (b"LANGUAGE sql;", true, true),
        (b"SELECT 1 \\; SELECT 2;", true, true),
    ];
    let expected: Vec<_> =
        expected.iter().map(|&(raw, between, ends)| (raw.to_vec(), between, ends)).collect();
    for chunk_size in [1usize, 3, 4096] {
        assert_eq!(flags(file, chunk_size), expected, "chunk_size {chunk_size}");
    }
}

/// **What it has scanned and what it has consumed are two positions**: a
/// unit held is left unconsumed with the lines scanned after it, which the
/// next buffer begins with and are not scanned again; released, its bytes
/// are consumed with the rest.
#[test]
fn a_held_unit_is_left_unconsumed_and_not_scanned_again() {
    let file = b"SET x;\n(1,\n2,\n3)\n";
    let mut scanner = Scanner::new();
    let mut lines = Vec::new();
    let mut next = |scanner: &mut Scanner, buf: &[u8]| {
        let Some(Event::Line(line)) = scanner.next_event(buf, false).unwrap() else {
            return None;
        };
        lines.push(line.offset);
        Some(line.offset)
    };
    assert_eq!(next(&mut scanner, &file[..14]), Some(0));
    assert_eq!(next(&mut scanner, &file[..14]), Some(7));
    scanner.hold(Some(7)).unwrap();
    assert_eq!(next(&mut scanner, &file[..14]), Some(11));
    assert_eq!(next(&mut scanner, &file[..14]), None);
    assert_eq!((scanner.held_from(), scanner.position(), scanner.ahead()), (7, 14, 7));
    assert_eq!(scanner.take_consumed(), 7, "the bytes before the unit");
    assert_eq!(scanner.ahead(), 7, "the unit's lines, scanned");
    assert_eq!(next(&mut scanner, &file[7..]), Some(14), "the next line, not the unit's");
    scanner.hold(None).unwrap();
    assert_eq!(scanner.take_consumed(), 10);
    assert_eq!((scanner.held_from(), scanner.ahead()), (17, 0));
    assert_eq!(lines, [0, 7, 11, 14]);
}

/// Every event a scan of `file` in `chunk_size` chunks hands out but a
/// line's, rendered against the file: a run's start, each tuple's bytes and
/// its end, the line its last statement ends on, and a block's or another
/// statement's line opening `INSERT INTO`.
fn runs_of(file: &[u8], read: ReadOptions) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let text = |range: std::ops::Range<u64>| {
        String::from_utf8_lossy(&file[range.start as usize..range.end as usize]).into_owned()
    };
    each_event_read(Scanner::new(), file, read, |event| match event {
        Event::RunStart(start) => {
            out.push(format!("run {} at {}", start.qualified_name(), start.offset))
        }
        Event::RunTuple(tuple) => {
            out.push(format!("{} {}", tuple.index, text(tuple.offset..tuple.end)))
        }
        Event::RunEnd(end) => {
            let last = text(0..end.end_offset);
            let last = last.trim_end_matches('\n').rsplit('\n').next().unwrap_or_default();
            out.push(format!("end {} after {last}", end.row_count));
        }
        Event::Line(line) if line.raw.starts_with(b"INSERT INTO") => {
            out.push(format!("line {}", String::from_utf8_lossy(line.raw)));
        }
        Event::CopyStart(_) => out.push("copy".into()),
        _ => {}
    })?;
    Ok(out)
}

/// **The scanner reads an `INSERT` run** (`docs/design/decisions.md`,
/// "D33"): from a line opening `INSERT INTO` where no statement is in
/// flight, through each statement restating its table — a tuple across
/// lines, several in one statement, a dollar-quoted value, a comment or a
/// second statement after a `;`, blank lines between — to a line between
/// statements naming another, a `--` line or a `COPY` header between
/// tokens, or the file's end; each tuple handed on at its bounds, and its
/// end just past the line its last statement read ends — wherever a chunk
/// boundary falls, its units held across them. An `INSERT INTO` line inside
/// another statement opens none.
#[test]
fn the_scanner_reads_an_insert_run_as_a_block() {
    let file: &[u8] = b"SET standard_conforming_strings = on;\n\
        INSERT INTO public.t VALUES (1, 'a');\n\
        INSERT INTO public.t VALUES (2, 'two\n\
        lines;'), (3, $$x)$$); -- a comment\n\
        \n\
        INSERT INTO public.t VALUES\n\
        \t(4, 'b'),\n\
        \t(5, 'c');\n\
        INSERT INTO public.t VALUES (6, 'd'); INSERT INTO public.t VALUES (7, 'e');\n\
        INSERT INTO public.u DEFAULT VALUES;\n\
        CREATE RULE r AS ON INSERT TO v DO INSTEAD (\n\
        INSERT INTO w VALUES (1);\n\
        );\n\
        INSERT INTO public.x VALUES (1,\n\
        COPY public.c (a) FROM stdin;\n\
        1\n\
        \\.\n\
        INSERT INTO public.y VALUES (1,\n\
        -- its `;` left off\n\
        INSERT INTO public.z VALUES (1);";
    let at = |table: &str| {
        let line = format!("\nINSERT INTO {table} ");
        let found = file.windows(line.len()).position(|w| w == line.as_bytes());
        found.map(|k| k + 1).unwrap()
    };
    let expected: [String; 21] = [
        format!("run public.t at {}", at("public.t")),
        "0 (1, 'a')".into(),
        "1 (2, 'two\nlines;')".into(),
        "2 (3, $$x)$$)".into(),
        "3 (4, 'b')".into(),
        "4 (5, 'c')".into(),
        "5 (6, 'd')".into(),
        "6 (7, 'e')".into(),
        "end 7 after INSERT INTO public.t VALUES (6, 'd'); INSERT INTO public.t VALUES (7, 'e');"
            .into(),
        format!("run public.u at {}", at("public.u")),
        "0 DEFAULT VALUES".into(),
        "end 1 after INSERT INTO public.u DEFAULT VALUES;".into(),
        "line INSERT INTO w VALUES (1);".into(),
        format!("run public.x at {}", at("public.x")),
        "end 0 after INSERT INTO public.x VALUES (1,".into(),
        "copy".into(),
        format!("run public.y at {}", at("public.y")),
        "end 0 after INSERT INTO public.y VALUES (1,".into(),
        format!("run public.z at {}", at("public.z")),
        "0 (1)".into(),
        "end 1 after INSERT INTO public.z VALUES (1);".into(),
    ];
    for chunk_size in [1usize, 2, 3, 7, 16, 4096] {
        let read = ReadOptions::default().with_chunk_size(chunk_size);
        assert_eq!(runs_of(file, read).unwrap(), expected, "chunk_size {chunk_size}");
    }
}

/// **A run's unit is held to the bound as a line is**, and refused naming
/// its run: a tuple of short lines exactly the bound long from its `(` to
/// the LF ending it is read, and one a byte longer refused at its `(`,
/// whatever the chunk (`docs/design/decisions.md`, "D164", "D173").
#[test]
fn a_run_s_unit_past_the_bound_is_refused_naming_its_table() {
    // The tuple from its `(`, at 38, to the LF after `');`: `len + 50` bytes.
    let file = |len: usize| {
        let lines = "x\n".repeat(20);
        let last = "y".repeat(len);
        format!("SELECT 1;\nINSERT INTO public.t VALUES (1, '\n{lines}{last}');\nSELECT 2;\n")
    };
    let bound = 64;
    for chunk_size in [1usize, 5, 16, 63, 64, 4096] {
        let read = with_line_bound(ReadOptions::default().with_chunk_size(chunk_size), bound);
        let runs = runs_of(file(bound - 50).as_bytes(), read)
            .unwrap_or_else(|e| panic!("chunk {chunk_size}: {e}"));
        assert_eq!(runs.len(), 3, "chunk {chunk_size}: {runs:?}");
        match runs_of(file(bound - 49).as_bytes(), read) {
            Err(Error::LineTooLong { offset, table: Some(LineOf::Insert(table)), bound: 64 })
                if (offset.offset(), table.as_str()) == (38, "public.t") => {}
            other => panic!("chunk {chunk_size}: {other:?}"),
        }
    }
}

/// The columns each run's end lists in `file`, each run told `declared` as
/// a mapping pass tells it what its table declares.
fn run_columns(file: &[u8], declared: Option<Vec<DeclaredColumn>>) -> Vec<Vec<String>> {
    let mut scanner = Scanner::new();
    let mut columns = Vec::new();
    while let Some(event) = scanner.next_event(file, true).unwrap() {
        match event {
            Event::RunStart(_) => scanner.declare_run(declared.clone()),
            Event::RunEnd(end) => columns.push(end.columns.expect("a statement's run lists some")),
            _ => {}
        }
    }
    columns
}

/// **A run's columns are founded at its first tuple over what its reader
/// said its table declares** (`docs/design/decisions.md`, "D33"): a
/// generated column left out, a column list's order kept, a statement whose
/// columns are refused passed over for the next, and the table's listed
/// where none founds them — or, with nothing declared, the server's names
/// for an unnamed `VALUES` list's.
#[test]
fn a_run_s_columns_are_founded_over_what_its_table_declares() {
    let column = |name: &str, generated| DeclaredColumn {
        name: name.into(),
        generated,
        class: BareNumber::Text,
        bits: BitString::Digits,
    };
    let declared = Some(vec![column("id", false), column("name", false), column("g", true)]);
    let plain = b"INSERT INTO public.t VALUES (1, 'a', DEFAULT);\n";
    assert_eq!(run_columns(plain, declared.clone()), [["id", "name"]]);
    let listed = b"INSERT INTO public.t (name, id) VALUES ('a', 1);\n";
    assert_eq!(run_columns(listed, declared.clone()), [["name", "id"]]);
    let refused_first = b"INSERT INTO public.t (nope) VALUES (1);\n\
        INSERT INTO public.t (name, id) VALUES ('a', 1);\n";
    assert_eq!(run_columns(refused_first, declared.clone()), [["name", "id"]]);
    let refused = b"INSERT INTO public.t (nope) VALUES (1);\n";
    assert_eq!(run_columns(refused, declared.clone()), [["id", "name"]]);
    let no_tuple = b"INSERT INTO public.t SELECT 1;\n";
    assert_eq!(run_columns(no_tuple, declared), [["id", "name"]]);
    assert_eq!(run_columns(plain, None), [["column1", "column2"]]);
}

/// **A `TABLE DATA` entry no statement follows is a run of no rows**
/// (`docs/design/decisions.md`, "D174"), addressed just past its comment
/// block, or the partition-root marker after it, which names its table
/// (I2): ended by the next entry's comment, a meta-command or the file's
/// end, wherever a chunk boundary falls. One a statement follows — its run,
/// a `COPY` header, or I31's `ALTER TABLE` — is none; another entry's
/// comment opens none, and its columns are none where its table is declared
/// nowhere.
#[test]
fn a_data_entry_no_statement_follows_is_a_run_of_no_rows() {
    let entry = |name: &str| {
        format!("--\n-- Data for Name: {name}; Type: TABLE DATA; Schema: public; Owner: o\n--\n\n")
    };
    let file = [
        entry("empty"),
        "\n\n".into(),
        entry("feel_z"),
        "-- load via partition root public.feel\n\n\n".into(),
        entry("full"),
        "INSERT INTO public.full VALUES (1);\n\n\n".into(),
        entry("copied"),
        "COPY public.copied (a) FROM stdin;\n\\.\n\n\n".into(),
        entry("triggered"),
        "ALTER TABLE public.triggered DISABLE TRIGGER ALL;\n\n".into(),
        "--\n-- Name: s; Type: SEQUENCE SET; Schema: public; Owner: o\n--\n\n".into(),
        "SELECT pg_catalog.setval('public.s', 1, true);\n\n\n".into(),
        entry("before_connect"),
        "\n\\connect other\n".into(),
        entry("last"),
        "\n".into(),
    ]
    .concat();
    let file = file.as_bytes();
    let past = |line: &str| {
        let at = file.windows(line.len()).position(|w| w == line.as_bytes()).unwrap();
        at + line.len() + 1
    };
    let comment_of = |name: &str| {
        past(&format!("-- Data for Name: {name}; Type: TABLE DATA; Schema: public; Owner: o")) + 3
    };
    let expected = [
        format!("run public.empty at {}", comment_of("empty")),
        format!("end 0 at {}", comment_of("empty")),
        format!("run public.feel at {}", past("-- load via partition root public.feel")),
        format!("end 0 at {}", past("-- load via partition root public.feel")),
        format!("run public.full at {}", past("INSERT INTO public.full VALUES (1);") - 36),
        format!("end 1 at {}", past("INSERT INTO public.full VALUES (1);")),
        "copy".into(),
        format!("run public.before_connect at {}", comment_of("before_connect")),
        format!("end 0 at {}", comment_of("before_connect")),
        format!("run public.last at {}", comment_of("last")),
        format!("end 0 at {}", comment_of("last")),
    ];
    for chunk_size in [1usize, 2, 7, 16, 4096] {
        let read = ReadOptions::default().with_chunk_size(chunk_size);
        let mut got = Vec::new();
        each_event_read(Scanner::new(), file, read, |event| match event {
            Event::RunStart(start) => {
                got.push(format!("run {} at {}", start.qualified_name(), start.offset))
            }
            Event::RunEnd(end) => {
                // Declared nowhere: a run of no statement has no columns.
                assert_eq!(end.columns.is_none(), end.row_count == 0);
                got.push(format!("end {} at {}", end.row_count, end.end_offset));
            }
            Event::CopyStart(_) => got.push("copy".into()),
            _ => {}
        })
        .unwrap();
        assert_eq!(got, expected, "chunk_size {chunk_size}");
    }
    let declared = Some(vec![DeclaredColumn {
        name: "id".into(),
        generated: false,
        class: BareNumber::Text,
        bits: BitString::Digits,
    }]);
    let empty = entry("empty");
    assert_eq!(run_columns(empty.as_bytes(), declared), [["id"]]);
}

/// A row the scanner wrote: its text, each field's offset, the fields
/// refused to assign and its first field holding a `\v`.
type WrittenRow = (String, Vec<u64>, Vec<usize>, Option<u64>);

/// Each tuple's index and the row the scanner wrote for it, or why it wrote
/// none; and each run's end's first statement a read cannot take and first
/// holding a `\v`.
type RunRows = (Vec<(u64, std::result::Result<WrittenRow, Unwritten>)>, Vec<RunFindings>);

/// A run's end's [`RunEnd::unread`] and [`RunEnd::vertical_tab`].
type RunFindings = (Option<(StatementStart, Construct)>, Option<StatementStart>);

/// What the scanner says of `file`'s runs ([`RunRows`]), read in
/// `chunk_size` chunks, each run told `declared`.
fn run_rows(file: &[u8], chunk_size: usize, declared: &Option<Vec<DeclaredColumn>>) -> RunRows {
    let read = ReadOptions::default().with_chunk_size(chunk_size);
    let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
    let (mut rows, mut ends) = (Vec::new(), Vec::new());
    loop {
        let mut chunk = chunked.next_chunk_of(file).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(_) => chunk.declare_run(declared.clone()),
                Event::RunTuple(tuple) => {
                    let row = chunk.run_row().expect("a tuple's row").map(|row| {
                        let text = String::from_utf8(row.raw.to_vec()).unwrap();
                        (text, row.fields.to_vec(), row.refused.to_vec(), row.vertical_tab)
                    });
                    rows.push((tuple.index, row));
                }
                Event::RunEnd(end) => {
                    assert!(chunk.run_row().is_none(), "a row outside a run's tuple");
                    ends.push((end.unread, end.vertical_tab));
                }
                _ => assert!(chunk.run_row().is_none(), "a row outside a run's tuple"),
            }
        }
        if chunked.at_end() {
            return (rows, ends);
        }
    }
}

/// **Each tuple of a run is written as its block's row** in the run's
/// columns, under the `standard_conforming_strings` the file stated (I50),
/// wherever a chunk boundary falls (`docs/design/decisions.md`, "D175"): a
/// later statement's columns put in the run's order, a generated column's
/// `DEFAULT` left out, a bare number assigned by its column's class and one
/// no cast assigns named refused, each field's token offset beside the row;
/// a row holding a `\v` written as v17 reads it and said so, by its field;
/// a row whose constant this build does not read, and a statement naming
/// columns other than its run's, written as none, with why and where; and
/// the run's end naming the line of its first statement a read cannot take
/// and of its first holding a `\v` (`docs/design/decisions.md`, "D177").
#[test]
fn a_run_s_tuples_are_written_as_its_block_s_rows() {
    let column = |name: &str, generated, class| DeclaredColumn {
        name: name.into(),
        generated,
        class,
        bits: BitString::Digits,
    };
    let declared = Some(vec![
        column("id", false, BareNumber::Integer),
        column("name", false, BareNumber::Text),
        column("g", true, BareNumber::Integer),
        column("flag", false, BareNumber::Refused),
    ]);
    let file: &[u8] = b"SET standard_conforming_strings = off;\n\
        INSERT INTO public.t VALUES (1.5, 'a\\\\b', DEFAULT, true), (2, 7, DEFAULT,\n\
        1);\n\
        INSERT INTO public.t (flag, name, id) VALUES (NULL, 'two\n\
        lines', -3);\n\
        INSERT INTO public.t VALUES (4, E'\\v', DEFAULT, false);\n\
        INSERT INTO public.t (id, nope) VALUES (5, 'x');\n\
        INSERT INTO public.t VALUES (6, 'f''g', DEFAULT, NULL);\n";
    let at = |token: &str| file.windows(token.len()).position(|w| w == token.as_bytes()).unwrap();
    let row = |text: &str, fields: [&str; 3], refused: &[usize]| {
        let fields = fields.iter().map(|token| at(token) as u64).collect();
        Ok((text.to_owned(), fields, refused.to_vec(), None))
    };
    let vertical_tab = |text: &str, fields: [&str; 3], held: &str| {
        let fields = fields.iter().map(|token| at(token) as u64).collect();
        Ok((text.to_owned(), fields, Vec::new(), Some(at(held) as u64)))
    };
    let unwritten = |construct, token: &str| Err(Unwritten { construct, offset: at(token) as u64 });
    let expected = vec![
        (0, row("2\ta\\\\b\tt", ["1.5", "'a\\\\b'", "true"], &[])),
        (1, row("2\t7\t1", ["2, 7", "7, DEFAULT,\n", "1);"], &[2])),
        (2, row("-3\ttwo\\nlines\t\\N", ["-3", "'two", "NULL"], &[])),
        (3, vertical_tab("4\t\\v\tf", ["4, E", "E'", "false)"], "E'")),
        (4, unwritten(Construct::Columns, "(5, ")),
        (5, row("6\tf'g\t\\N", ["6, 'f", "'f''g'", "NULL)"], &[])),
    ];
    let line = |start: &str| {
        let offset = at(start) as u64;
        StatementStart { offset, line: FileLine::FIRST.past(&file[..offset as usize]) }
    };
    let findings = vec![(
        Some((line("INSERT INTO public.t (id, nope)"), Construct::Columns)),
        Some(line("INSERT INTO public.t VALUES (4,")),
    )];
    for chunk_size in [1usize, 3, 7, 16, 4096] {
        let (rows, ends) = run_rows(file, chunk_size, &declared);
        assert_eq!(rows, expected, "chunk_size {chunk_size}");
        assert_eq!(ends, findings, "chunk_size {chunk_size}");
    }
    // Read from `on`, as a scanner resumed past the `SET` under `On` reads
    // it, the first row's backslashes are both the value's.
    let on = &file[file.iter().position(|&b| b == b'\n').unwrap() + 1..];
    let first = run_rows(on, 4096, &declared).0.swap_remove(0).1.unwrap().0;
    assert_eq!(first, "2\ta\\\\\\\\b\tt");
}

/// **A statement restating the header and width of the one before keeps the
/// layout that one settled** (`docs/design/decisions.md`, "D192"): another
/// header settles its own, as does a tuple of another width under the same
/// header, which here refuses its statement; a refused layout is never kept,
/// each refusal naming its own statement's tuple; and every row is what a
/// layout settled afresh writes, wherever a chunk boundary falls.
#[test]
fn a_statement_restating_the_one_before_keeps_its_layout() {
    let column = |name: &str| DeclaredColumn {
        name: name.into(),
        generated: false,
        class: BareNumber::Integer,
        bits: BitString::Digits,
    };
    let declared = Some(vec![column("id"), column("name")]);
    let file: &[u8] = b"INSERT INTO public.t VALUES (1, 'a');\n\
        INSERT INTO public.t VALUES (2, 'b'), (3, 'c');\n\
        INSERT INTO public.t (name, id) VALUES ('d', 4);\n\
        INSERT INTO public.t (name, id) VALUES ('e', 5);\n\
        INSERT INTO public.t VALUES (6, 'f');\n\
        INSERT INTO public.t VALUES (7);\n\
        INSERT INTO public.t VALUES (8);\n\
        INSERT INTO public.t VALUES (9, 'g');\n";
    let at = |token: &str| file.windows(token.len()).position(|w| w == token.as_bytes()).unwrap();
    let unwritten =
        |token: &str| Err(Unwritten { construct: Construct::Columns, offset: at(token) as u64 });
    let mut expected: Vec<std::result::Result<String, Unwritten>> =
        ["1\ta", "2\tb", "3\tc", "4\td", "5\te", "6\tf"].map(|row| Ok(row.to_owned())).into();
    expected.extend([unwritten("(7)"), unwritten("(8)"), Ok("9\tg".to_owned())]);
    // Settled at the first statement, at the column list, back at none, at
    // the narrower tuple, again past its refusal, and at the wider one.
    let settled = [1, 1, 1, 2, 2, 3, 4, 5, 6];
    for chunk_size in [1usize, 5, 16, 4096] {
        let read = ReadOptions::default().with_chunk_size(chunk_size);
        let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
        let (mut rows, mut counts) = (Vec::new(), Vec::new());
        while !chunked.at_end() {
            let mut chunk = chunked.next_chunk_of(file).unwrap();
            while let Some(event) = chunk.next_event().unwrap() {
                match event {
                    Event::RunStart(_) => chunk.declare_run(declared.clone()),
                    Event::RunTuple(_) => {
                        let row = chunk.run_row().expect("a tuple's row");
                        rows.push(row.map(|row| String::from_utf8(row.raw.to_vec()).unwrap()));
                        counts.push(chunk.scanner().run_layouts_settled().unwrap());
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(rows, expected, "chunk_size {chunk_size}");
        assert_eq!(counts, settled, "chunk_size {chunk_size}");
    }
}

/// **A run's end names the line each of its firsts begins on** — a statement
/// after a `;` its line's, one the reader refuses past a tuple holding a
/// `\v` both, and one the run's end closes with no `;` its refusal — and a
/// `\v` hides no construct after it that every major refuses
/// (`docs/design/decisions.md`, "D177").
#[test]
fn a_run_s_end_names_its_first_unread_and_vertical_tab_statements() {
    let column = |name: &str, generated, class| DeclaredColumn {
        name: name.into(),
        generated,
        class,
        bits: BitString::Digits,
    };
    let declared = Some(vec![
        column("id", false, BareNumber::Integer),
        column("name", false, BareNumber::Text),
        column("g", true, BareNumber::Integer),
    ]);
    let file: &[u8] = b"INSERT INTO public.t VALUES (1, 'a', DEFAULT); \
        INSERT INTO public.t VALUES (2, E'\\v', DEFAULT),\n\
        (3, 'b', DEFAULT) RETURNING id;\n\
        INSERT INTO public.t VALUES (4, E'\\u12', DEFAULT);\n\
        INSERT INTO public.u VALUES (5, 'c', DEFAULT);\n\
        INSERT INTO public.u VALUES (6, E'\\v\\u12', DEFAULT);\n\
        INSERT INTO public.u VALUES (7, E'\\v', DEFAULT);\n\
        INSERT INTO public.v VALUES (8, 'd', DEFAULT) RETURNING id\n";
    let line = |start: &str| {
        let offset = file.windows(start.len()).position(|w| w == start.as_bytes()).unwrap();
        StatementStart { offset: offset as u64, line: FileLine::FIRST.past(&file[..offset]) }
    };
    let first = StatementStart { offset: 0, line: FileLine::FIRST };
    let expected = vec![
        (Some((first, Construct::Returning)), Some(first)),
        (
            Some((line("INSERT INTO public.u VALUES (6"), Construct::Literal)),
            Some(line("INSERT INTO public.u VALUES (7")),
        ),
        (Some((line("INSERT INTO public.v"), Construct::Returning)), None),
    ];
    for chunk_size in [1usize, 5, 4096] {
        let (rows, ends) = run_rows(file, chunk_size, &declared);
        assert_eq!(ends, expected, "chunk_size {chunk_size}");
        assert_eq!(rows.len(), 8, "chunk_size {chunk_size}");
    }
}

/// **Each statement of a run ends after its last tuple and before the next
/// statement's first**, on the line psql numbers its `;` on, each tuple
/// placed in its statement, wherever a chunk boundary falls: a statement
/// over several lines, two on one line, a `;` on a line of its own, one the
/// reader refuses past its tuple not read, one holding a `\v` read and said
/// to, and one the file's end closes with no `;` named by its last line, on
/// the run's end (`docs/design/decisions.md`, "D183").
#[test]
fn each_statement_of_a_run_ends_on_its_semicolon_s_line() {
    let column = |name: &str, class| DeclaredColumn {
        name: name.into(),
        generated: false,
        class,
        bits: BitString::Digits,
    };
    let declared = Some(vec![column("id", BareNumber::Integer), column("name", BareNumber::Text)]);
    let file: &[u8] = b"INSERT INTO public.t VALUES\n\t(1, 'a'),\n\t(2, 'b');\n\
        INSERT INTO public.t VALUES (3, 'c'); INSERT INTO public.t VALUES (4, 'd')\n;\n\
        INSERT INTO public.t VALUES (5, 'e') RETURNING id;\n\
        INSERT INTO public.t VALUES (6, E'\\v');\n\
        INSERT INTO public.t VALUES (7, 'f'), (8, 'g')\n";
    #[derive(Debug, PartialEq)]
    enum Out {
        Tuple(u64, u64),
        End(u64, bool, bool),
        Unclosed(Option<(u64, bool)>),
    }
    let expected = [
        Out::Tuple(0, 0),
        Out::Tuple(1, 1),
        Out::End(3, true, false),
        Out::Tuple(2, 0),
        Out::End(4, true, false),
        Out::Tuple(3, 0),
        Out::End(5, true, false),
        Out::Tuple(4, 0),
        Out::End(6, false, false),
        Out::Tuple(5, 0),
        Out::End(7, true, true),
        Out::Tuple(6, 0),
        Out::Tuple(7, 1),
        Out::Unclosed(Some((8, true))),
    ];
    for chunk_size in [1usize, 5, 4096] {
        let read = ReadOptions::default().with_chunk_size(chunk_size);
        let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
        let mut out = Vec::new();
        loop {
            let mut chunk = chunked.next_chunk_of(file).unwrap();
            while let Some(event) = chunk.next_event().unwrap() {
                match event {
                    Event::RunStart(_) => chunk.declare_run(declared.clone()),
                    Event::RunTuple(tuple) => out.push(Out::Tuple(tuple.index, tuple.place)),
                    Event::RunStatementEnd(end) => {
                        assert!(chunk.run_row().is_none(), "a row is its tuple's alone");
                        out.push(Out::End(end.line.get(), end.read, end.vertical_tab));
                    }
                    Event::RunEnd(end) => {
                        let unclosed = end.unclosed.map(|end| (end.line.get(), end.read));
                        out.push(Out::Unclosed(unclosed));
                    }
                    _ => {}
                }
            }
            if chunked.at_end() {
                break;
            }
        }
        assert_eq!(out, expected, "chunk_size {chunk_size}");
    }
}

/// **The scanner numbers each line as psql numbers it** (I102), wherever a
/// chunk boundary falls and whether a row is held or streamed: each block's
/// and run's start, a run of no rows' included, on the line its offset
/// begins, and its position at the end on the line past the file's last LF,
/// a dollar-quoted body's, a large-object region's and a run's lines counted
/// as any other (`docs/design/decisions.md`, "D180").
#[test]
fn the_scanner_numbers_each_line_as_psql_does() {
    let long = "x".repeat(100);
    let entry = |table: &str| {
        format!("--\n-- Data for Name: {table}; Type: TABLE DATA; Schema: public; Owner: o\n--\n\n")
    };
    let text = format!(
        "-- c\r\nCREATE FUNCTION f() RETURNS int AS $$\nSELECT 1;\n$$ LANGUAGE sql;\n\n\
         COPY public.t (id, v) FROM stdin;\n1\ta\n2\t{long}\n\\.\n\n{}\n{}\
         INSERT INTO public.t VALUES (3, 'a\nb');\n\nINSERT INTO public.t VALUES (4, 'c');\n\n\
         BEGIN;\nSELECT pg_catalog.lo_open('1', 131072);\nCOMMIT;\n\nSELECT 1",
        entry("e"),
        entry("t"),
    );
    let file = text.as_bytes();
    let line = |offset: u64| FileLine::FIRST.past(&file[..offset as usize]);
    for chunk_size in [1usize, 3, 7, 16, 64, 4096] {
        let read = ReadOptions::default().with_chunk_size(chunk_size);
        let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
        let mut starts = Vec::new();
        loop {
            let mut chunk = chunked.next_chunk_of(file).unwrap();
            while let Some(event) = chunk.next_event().unwrap() {
                match event {
                    Event::CopyStart(start) => {
                        chunk.stream_rows(true);
                        starts.push((start.header_offset, start.line));
                    }
                    Event::RunStart(start) => starts.push((start.offset, start.line)),
                    _ => {}
                }
            }
            if chunked.at_end() {
                break;
            }
        }
        let expected: Vec<_> = starts.iter().map(|&(at, _)| (at, line(at))).collect();
        assert_eq!(starts.len(), 3, "chunk_size {chunk_size}: the block and both runs");
        assert_eq!(starts, expected, "chunk_size {chunk_size}");
        let end = chunked.scanner().line();
        assert_eq!(end, line(file.len() as u64), "chunk_size {chunk_size}");
    }
}

/// **A run's end states its longest hold** (`docs/design/decisions.md`,
/// "D140", "D173"), wherever a chunk boundary falls: a tuple across lines
/// from its `(` to the LF of the line ending it; a line longer than any
/// hold, from its first byte; a blank line between statements, but not one
/// no statement follows, which lies past the run's end; the earliest of two
/// as long; and none for a run of no statement.
#[test]
fn a_run_s_end_states_its_longest_hold() {
    let held = "y".repeat(60);
    let long = "q".repeat(80);
    let (blank, trailing) = (" ".repeat(50), " ".repeat(90));
    let text = format!(
        "SET standard_conforming_strings = on;\n\
         INSERT INTO public.a VALUES (1, 'x');\n\
         INSERT INTO public.a VALUES (2, 'x\n{held}\nz');\n\
         INSERT INTO public.b VALUES (1, 'x');\n\
         INSERT INTO public.b VALUES (2, '{long}');\n\
         INSERT INTO public.c VALUES (1);\n{blank}\n\
         INSERT INTO public.c VALUES (2);\n{trailing}\n\
         INSERT INTO public.d VALUES (1, 'ab');\n\
         INSERT INTO public.d VALUES (2, 'cd');\n\
         \n--\n-- Data for Name: e; Type: TABLE DATA; Schema: public; Owner: o\n--\n\n"
    );
    let file = text.as_bytes();
    let at = |token: &str| file.windows(token.len()).position(|w| w == token.as_bytes()).unwrap();
    let line = |token: &str| {
        let start = at(token);
        let len = file[start..].iter().position(|&b| b == b'\n').unwrap() + 1;
        Some(ScannedLine { offset: start as u64, len: len as u64 })
    };
    // From the `(` of `(2, 'x` through the LF after `z');`.
    let hold_from = at("(2, 'x\n");
    let hold_to = at("z');\n") + "z');\n".len();
    let expected = vec![
        (
            "public.a".to_owned(),
            Some(ScannedLine { offset: hold_from as u64, len: (hold_to - hold_from) as u64 }),
        ),
        ("public.b".to_owned(), line("INSERT INTO public.b VALUES (2")),
        ("public.c".to_owned(), line(&format!("{blank}\n"))),
        ("public.d".to_owned(), line("INSERT INTO public.d VALUES (1")),
        ("public.e".to_owned(), None),
    ];
    for chunk_size in [1usize, 3, 7, 16, 64, 4096] {
        let mut longest = Vec::new();
        let mut table = String::new();
        each_event(Scanner::new(), file, chunk_size, |event| match event {
            Event::RunStart(start) => table = start.qualified_name(),
            Event::RunEnd(end) => longest.push((table.clone(), end.longest_line)),
            _ => {}
        })
        .unwrap();
        assert_eq!(longest, expected, "chunk_size {chunk_size}");
    }
}

/// **A run's end states its largest row excess** (`docs/design/decisions.md`,
/// "D188"), wherever a chunk boundary falls: the most a row it
/// wrote passes [`RUN_ROW_FACTOR`] times its tuple by — an `X''` string's
/// four bytes a hex digit, a bare number's every digit — at that tuple's
/// `(`, the earliest of two as large, a tuple among others on its line
/// included; and none for a run whose rows are within it, nor for a tuple
/// whose row is not written.
#[test]
fn a_run_s_end_states_its_largest_row_excess() {
    let text = "SET standard_conforming_strings = on;\n\
         INSERT INTO public.a VALUES (1, X'FF');\n\
         INSERT INTO public.a VALUES (2, X'FFFFFFFFFFFF');\n\
         INSERT INTO public.a VALUES (3, X'FFFFFFFFFFFF'), (4, 1e40), (5, X'FFFFFFFFFFFFFF');\n\
         INSERT INTO public.a VALUES (6, 1e40);\n\
         INSERT INTO public.b VALUES (1, 'x\\y', -1, 1.5e3, X'F');\n\
         INSERT INTO public.c VALUES (1, X'FFFFFFFFFFFFFFFFFFFF' + 1);\n\
         \n";
    let file = text.as_bytes();
    let at = |token: &str| file.windows(token.len()).position(|w| w == token.as_bytes()).unwrap();
    // A row of `row` bytes for a tuple of `tuple`, past twice it.
    let excess = |token: &str, row: usize| Excess {
        offset: at(token) as u64,
        bytes: (row - RUN_ROW_FACTOR as usize * token.len()) as u64,
    };
    // `4\t` and `1e40`'s forty-one digits, past twice its nine bytes.
    let expected = vec![
        ("public.a".to_owned(), Some(excess("(4, 1e40)", 2 + 41))),
        ("public.b".to_owned(), None),
        ("public.c".to_owned(), None),
    ];
    assert_eq!(excess("(2, X'FFFFFFFFFFFF')", 2 + 48).bytes, 10, "the first passing twice");
    assert_eq!(excess("(5, X'FFFFFFFFFFFFFF')", 2 + 56).bytes, 14, "less than `1e40`'s");
    for chunk_size in [1usize, 3, 7, 16, 64, 4096] {
        let mut excesses = Vec::new();
        let mut table = String::new();
        each_event(Scanner::new(), file, chunk_size, |event| match event {
            Event::RunStart(start) => table = start.qualified_name(),
            Event::RunEnd(end) => excesses.push((table.clone(), end.row_excess)),
            _ => {}
        })
        .unwrap();
        assert_eq!(excesses, expected, "chunk_size {chunk_size}");
    }
}

/// **A run whose reader reads no row is checked as it would be written**
/// (`docs/design/decisions.md`, "D193"), wherever a chunk boundary falls:
/// each tuple refused as writing it refuses it — an escape string the
/// server refuses once its escapes are read, a `U&''` string's lone
/// surrogate, a kept `DEFAULT` — and every other having no row, an `X''`
/// string's non-hex digit a refused field and not a refused row; a `\v` said by its statement's end as when its row
/// says it, and hiding no later refusal; and its end the one writing every
/// row gives, its largest row excess sized from tuples it never wrote.
#[test]
fn a_run_whose_reader_reads_no_row_is_checked_as_it_would_be_written() {
    let column = |name: &str, class| DeclaredColumn {
        name: name.into(),
        generated: false,
        class,
        bits: BitString::Digits,
    };
    let declared = Some(vec![column("id", BareNumber::Integer), column("v", BareNumber::Text)]);
    let file: &[u8] = b"SET standard_conforming_strings = on;\n\
        INSERT INTO public.t VALUES (1, 'a\tb\\c'), (2, E'\\303'), (3, E'\\000');\n\
        INSERT INTO public.t VALUES (4, U&'\\D800'), (5, X'FG'), (6, DEFAULT);\n\
        INSERT INTO public.t VALUES (7, E'\\303\\251'), (8, 1e40), (9, X'FFFFFFFFFFFF');\n\
        INSERT INTO public.t VALUES (10, E'\\v'), (11, $$d$$), (12, B'101');\n\
        INSERT INTO public.u VALUES (E'\\v', U&'\\DBFF');\n";
    let at = |token: &str| file.windows(token.len()).position(|w| w == token.as_bytes()).unwrap();
    type Tuple = (u64, std::result::Result<Option<u64>, Unwritten>);
    let read = |chunk_size: usize, writes: bool| {
        let (mut tuples, mut statements, mut ends) = (Vec::<Tuple>::new(), Vec::new(), Vec::new());
        let read = ReadOptions::default().with_chunk_size(chunk_size);
        let mut chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
        while !chunked.at_end() {
            let mut chunk = chunked.next_chunk_of(file).unwrap();
            while let Some(event) = chunk.next_event().unwrap() {
                match event {
                    Event::RunStart(_) => {
                        chunk.declare_run(declared.clone());
                        chunk.write_run_rows(writes);
                    }
                    Event::RunTuple(tuple) => {
                        let row = match chunk.run_row() {
                            Some(Ok(row)) if writes => Ok(row.vertical_tab),
                            Some(Ok(row)) => panic!("a row written: {row:?}"),
                            Some(Err(unwritten)) => Err(unwritten),
                            None if writes => panic!("a written tuple's row"),
                            None => Ok(None),
                        };
                        tuples.push((tuple.index, row));
                    }
                    Event::RunStatementEnd(end) => statements.push(end),
                    Event::RunEnd(end) => ends.push(*end),
                    _ => {}
                }
            }
        }
        (tuples, statements, ends)
    };
    let refused = |construct, token: &str| Err(Unwritten { construct, offset: at(token) as u64 });
    let expected: Vec<Tuple> = vec![
        (0, Ok(None)),
        (1, refused(Construct::Literal, "E'\\303'")),
        (2, refused(Construct::Literal, "E'\\000'")),
        (3, refused(Construct::Literal, "U&'")),
        (4, Ok(None)),
        (5, refused(Construct::Default, "DEFAULT)")),
        (6, Ok(None)),
        (7, Ok(None)),
        (8, Ok(None)),
        (9, Ok(Some(at("E'\\v'), (11") as u64))),
        (10, Ok(None)),
        (11, Ok(None)),
        (0, refused(Construct::Literal, "U&'\\DBFF'")),
    ];
    // Checked, a tuple holding a `\v` has no row to say it.
    let checked: Vec<Tuple> =
        expected.iter().map(|(index, row)| (*index, row.map(|_| None))).collect();
    for chunk_size in [1usize, 3, 7, 16, 4096] {
        let written = read(chunk_size, true);
        assert_eq!(written.0, expected, "chunk_size {chunk_size}");
        assert!(written.1.iter().any(|end| end.vertical_tab), "chunk_size {chunk_size}");
        assert!(written.2[0].row_excess.is_some(), "chunk_size {chunk_size}");
        let read = read(chunk_size, false);
        assert_eq!(read.0, checked, "chunk_size {chunk_size}");
        assert_eq!((read.1, read.2), (written.1, written.2), "chunk_size {chunk_size}");
    }
}

/// A run's tuples read through `chunked` to its end, each tuple's bounds,
/// index and row as text, or why it has none; and the run's start and end.
type ReadRun = (Option<RunStart>, Vec<(u64, u64, u64, String)>, Option<RunEnd>);

/// The first run `chunked` reads to the end of `file`.
fn read_run(mut chunked: ChunkedScanner, file: &[u8]) -> ReadRun {
    let (mut start, mut tuples, mut end) = (None, Vec::new(), None);
    loop {
        let mut chunk = chunked.next_chunk_of(file).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(run) if start.is_none() && end.is_none() => start = Some(*run),
                Event::RunTuple(tuple) if end.is_none() => {
                    let row = match chunk.run_row().expect("a tuple's row") {
                        Ok(row) => String::from_utf8(row.raw.to_vec()).unwrap(),
                        Err(unwritten) => format!("{unwritten:?}"),
                    };
                    tuples.push((tuple.offset, tuple.end, tuple.index, row));
                }
                Event::RunEnd(run) if end.is_none() => end = Some(*run),
                _ => {}
            }
        }
        if chunked.at_end() {
            return (start, tuples, end);
        }
    }
}

/// The block a run read from `start` to `end` is, as the map records it.
fn run_block(start: &RunStart, end: &RunEnd) -> Block {
    Block {
        syntax: pgdt_model::RowSyntax::Insert { strings: start.strings },
        header: BlockHeader {
            schema: start.schema.clone(),
            table: start.table.clone(),
            columns: end.columns.clone().unwrap(),
        },
        partition_root: None,
        address: pgdt_model::BlockAddress {
            entry: None,
            header_offset: start.offset,
            line: start.line,
            data_offset: start.offset,
            terminator_offset: end.end_offset,
            end_offset: end.end_offset,
        },
        record: Default::default(),
    }
}

/// A run read through `chunked`: its start, each tuple's bounds, index and
/// row as text, or why it has none, and its end.
type Ran = (RunStart, Vec<(u64, u64, u64, String)>, RunEnd);

/// Every run `chunked` reads to the end of `file`, each said to be gathered
/// at `gathered` where it is stated.
fn read_runs(mut chunked: ChunkedScanner, file: &[u8], gathered: Option<u64>) -> Vec<Ran> {
    let (mut runs, mut open) = (Vec::new(), None);
    loop {
        let mut chunk = chunked.next_chunk_of(file).unwrap();
        while let Some(event) = chunk.next_event().unwrap() {
            match event {
                Event::RunStart(run) => {
                    if let Some(size) = gathered {
                        chunk.gather_run(size);
                    }
                    open = Some((*run, Vec::new()));
                }
                Event::RunTuple(tuple) => {
                    let row = match chunk.run_row().expect("a tuple's row") {
                        Ok(row) => String::from_utf8(row.raw.to_vec()).unwrap(),
                        Err(unwritten) => format!("{unwritten:?}"),
                    };
                    let (_, tuples) = open.as_mut().expect("a tuple in a run");
                    tuples.push((tuple.offset, tuple.end, tuple.index, row));
                }
                Event::RunEnd(end) => {
                    let (start, tuples) = open.take().expect("a run's end after its start");
                    runs.push((start, tuples, *end));
                }
                _ => {}
            }
        }
        if chunked.at_end() {
            return runs;
        }
    }
}

/// **A run's end states its checkpoints** (`docs/design/decisions.md`,
/// "D181"), wherever a chunk boundary falls: the first tuple in each window
/// of the run's data but the run's first, the windows the smaller of the
/// spacing and the size the run is said to be gathered at, so a finer size
/// dividing it only adds checkpoints. Each states the line its `(` is on — one opened on
/// a line a later one closes included — its index, its place in its
/// statement, and its statement's start and head, a statement after a `;`
/// on the line beginning past it; a `DEFAULT VALUES` tuple's is its
/// statement's start, on that statement's line, with a head of none.
/// **And a scanner resumed at each reads the run on as it was read**: each
/// tuple from it at its bounds and index, written as the same row, its
/// columns in the run's order where a later statement names them in
/// another.
#[test]
fn a_run_s_end_states_its_checkpoints_and_a_resume_at_each_reads_on() {
    let text = "SET standard_conforming_strings = on;\n\
         INSERT INTO public.a (k, v) VALUES\n\t(1, 'x'),\n\t(2, 'y\nz'),\n\t(3, 'w');\n\
         INSERT INTO public.a (v, k) VALUES ('v', 4); INSERT INTO public.a (k, v) VALUES (5, 'u');\n\
         INSERT INTO public.a (k, v) VALUES\n\t(6, 't'),\n\t(7, 's');\n\
         INSERT INTO public.b DEFAULT VALUES;\nINSERT INTO public.b DEFAULT VALUES;\n\
         INSERT INTO public.b DEFAULT VALUES; INSERT INTO public.b DEFAULT VALUES;\n\
         INSERT INTO public.b\nDEFAULT VALUES;\nINSERT INTO public.b DEFAULT VALUES;\n";
    let file = text.as_bytes();
    let find = |token: &str, from: usize| {
        from + file[from..].windows(token.len()).position(|w| w == token.as_bytes()).unwrap()
    };
    let at = |token: &str| find(token, 0);
    let line = |offset: usize| FileLine::FIRST.past(&file[..offset]);
    let values =
        |statement: usize| file[statement..].windows(6).position(|w| w == b"VALUES").unwrap() + 6;
    // Each tuple of `public.a`: its `(`, its statement's start and its place.
    let first = at("INSERT INTO public.a (k");
    let fourth = at("INSERT INTO public.a (v");
    let fifth = at(" INSERT INTO public.a (k, v) VALUES (5");
    let sixth = at("INSERT INTO public.a (k, v) VALUES\n\t(6");
    let a = [
        (at("(1, 'x')"), first, 0),
        (at("(2, 'y"), first, 1),
        (at("(3, 'w')"), first, 2),
        (at("('v', 4)"), fourth, 0),
        (at("(5, 'u')"), fifth, 0),
        (at("(6, 't')"), sixth, 0),
        (at("(7, 's')"), sixth, 1),
    ];
    // Each `DEFAULT VALUES` statement of `public.b`: where it begins, a
    // statement after a `;` past it, and its `DEFAULT`.
    let mut b = Vec::new();
    let mut from = at("INSERT INTO public.b");
    while let Some(k) = file[from..].windows(7).position(|w| w == b"DEFAULT") {
        let default = from + k;
        b.push((from, default));
        // Past its `;`, or the LF ending its line.
        from = find(";", default) + 1;
        from += usize::from(file[from] == b'\n');
        if from >= file.len() - 1 {
            break;
        }
    }
    assert_eq!(b.len(), 6, "{b:?}");
    // Each run's tuples: the offset a tuple is handed out at, its
    // statement's start, where a checkpoint there is, and its place.
    let runs: [Vec<(usize, usize, usize, u64)>; 2] = [
        a.iter().map(|&(offset, statement, place)| (offset, statement, offset, place)).collect(),
        b.iter().map(|&(statement, default)| (default, statement, statement, 0)).collect(),
    ];
    let data = [first, b[0].0];
    for spacing in [1u64, 30, 70, 1 << 20] {
        for gathered in [None, Some(16u64), Some(64), Some(1 << 20)] {
            let window = gathered.map_or(spacing, |gathered| gathered.min(spacing));
            let expected: Vec<Vec<Checkpoint>> = runs
                .iter()
                .zip(data)
                .map(|(tuples, data)| {
                    let mut last = None;
                    let mut expected = Vec::new();
                    for (row, &(offset, statement, at, place)) in tuples.iter().enumerate() {
                        let window = (offset - data) as u64 / window;
                        if last.is_some_and(|last| last != window) {
                            let default = at == statement;
                            expected.push(Checkpoint {
                                offset: at as u64,
                                line: line(at),
                                row: row as u64,
                                statement: statement as u64,
                                head: if default { 0 } else { values(statement) as u64 },
                                place,
                            });
                        }
                        last = Some(window);
                    }
                    expected
                })
                .collect();
            for chunk_size in [1usize, 3, 7, 64, 4096] {
                let shown =
                    format!("spacing {spacing}, gathered {gathered:?}, chunk_size {chunk_size}");
                let read = with_checkpoint_spacing(
                    ReadOptions::default().with_chunk_size(chunk_size),
                    spacing,
                );
                let chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
                let ran = read_runs(chunked, file, gathered);
                let got: Vec<_> = ran.iter().map(|(_, _, end)| end.checkpoints.clone()).collect();
                assert_eq!(got, expected, "{shown}");
                for ((start, forward, end), tuples) in ran.iter().zip(&runs) {
                    assert_eq!(forward.len(), tuples.len(), "{shown}");
                    let block = run_block(start, end);
                    for checkpoint in &end.checkpoints {
                        let kept = checkpoint.in_block(start.offset, start.line);
                        let (from, to) = (checkpoint.statement as usize, kept.head as usize);
                        let head = &file[from..from + to];
                        let scanner = Scanner::resume_in_run(
                            (&block.header, &block.address, block.syntax),
                            &kept,
                            None,
                            head,
                        )
                        .unwrap();
                        let chunked = ChunkedScanner::new(scanner, end.end_offset, read);
                        let (_, resumed, resumed_end) =
                            read_run(chunked, &file[..end.end_offset as usize]);
                        let row = checkpoint.row as usize;
                        assert_eq!(resumed, forward[row..], "{shown}: resumed at row {row}");
                        assert_eq!(resumed_end.unwrap().row_count, end.row_count, "{shown}");
                    }
                }
            }
        }
    }
}

/// **A finer window only adds checkpoints**: those placed in windows of a
/// size are among those placed in windows of half that size, so a run
/// gathered at a size dividing another's is cut at every point the coarser is
/// (`docs/design/decisions.md`, "D181").
#[test]
fn a_finer_window_keeps_every_checkpoint_a_coarser_one_places() {
    let mut text = String::from("INSERT INTO public.n VALUES\n");
    for i in 0..400 {
        let value = "x".repeat(i * 7 % 23);
        let end = if i % 9 == 8 { ";\nINSERT INTO public.n VALUES\n" } else { ",\n" };
        text.push_str(&format!("\t({i}, '{value}'){end}"));
    }
    text.push_str("\t(400, 'z');\n");
    let file = text.as_bytes();
    let read = ReadOptions::default().with_chunk_size(64);
    let placed = |size: u64| {
        let chunked = ChunkedScanner::new(Scanner::new(), file.len() as u64, read);
        let ran = read_runs(chunked, file, Some(size));
        assert_eq!(ran.len(), 1);
        ran[0].2.checkpoints.clone()
    };
    let mut coarser = placed(1 << 10);
    assert!(coarser.len() > 2, "{coarser:?}");
    for shift in (3..10).rev() {
        let finer = placed(1 << shift);
        assert!(coarser.iter().all(|c| finer.contains(c)), "a window of {} drops one", 1 << shift);
        assert!(finer.len() >= coarser.len());
        coarser = finer;
    }
}
