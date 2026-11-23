use super::*;
use bytes::Bytes;

/// Every event `scanner` reads of `file` in `chunk_size` chunks, through
/// [`ChunkedScanner`] as a read loop drives it, handed to `on_event`.
fn each_event(
    scanner: CopyScanner,
    file: &[u8],
    chunk_size: usize,
    mut on_event: impl FnMut(Event<'_>),
) -> Result<()> {
    let read = ReadOptions::default().with_chunk_size(chunk_size);
    let mut chunked = ChunkedScanner::new(scanner, file.len() as u64, read);
    let mut read_pos = 0usize;
    loop {
        let want = chunk_size.min(file.len() - read_pos);
        let mut chunk =
            chunked.feed(Bytes::copy_from_slice(&file[read_pos..read_pos + want]), None);
        read_pos += want;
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
        each_event(CopyScanner::new(), file, chunk_size, |event| match event {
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
fn rows_of(scanner: CopyScanner, file: &[u8], chunk_size: usize) -> Result<Vec<Vec<u8>>> {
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
            match rows_of(CopyScanner::new(), &file, chunk_size) {
                Err(Error::RowEndingRefused { table, line, line_offset: offset, refusal }) => {
                    assert_eq!(
                        (table.as_str(), line, offset, refusal),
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
        let got = rows_of(CopyScanner::new(), file, chunk_size).unwrap();
        assert_eq!(got, expected.map(<[u8]>::to_vec), "chunk_size {chunk_size}");
    }
    let interior: &[u8] = b"1\n2\r\n3\n\\.\n";
    let resumed = CopyScanner::resume(0, Some((0, 1)));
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
            match rows_of(CopyScanner::new(), &file, chunk_size) {
                Err(Error::UnendedCopyTerminator { offset: at, table }) => assert_eq!(
                    (at, table.as_deref()),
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
            let got = rows_of(CopyScanner::new(), &file, chunk_size);
            let expected: Vec<Vec<u8>> = row.iter().map(|row| row.to_vec()).collect();
            assert_eq!(got.ok(), Some(expected), "{file:?} at chunk_size {chunk_size}");
        }
    }
    let resumed = CopyScanner::resume(0, Some((0, 1)));
    assert!(matches!(
        rows_of(resumed, b"2\n\\.", 3),
        Err(Error::UnendedCopyTerminator { offset: 2, table: None })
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
        each_event(CopyScanner::new(), file, chunk_size, |event| match event {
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
        INSERT INTO t VALUES (1, 'a;\n\
        b');\n\
        CREATE TABLE u (id int\n\
        -- its `;` left off\n\
        CREATE TABLE v (\n\
        id int);\n\
        CREATE FUNCTION f() RETURNS int AS $$ SELECT (1 $$\n\
        LANGUAGE sql;\n\
        SELECT 1 \\; SELECT 2;\n";
    let expected: [(&[u8], bool, bool); 10] = [
        (b"CREATE TABLE t (id int); -- a note", true, true),
        (b"INSERT INTO t VALUES (1, 'a;", true, false),
        (b"b');", false, true),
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
    let mut scanner = CopyScanner::new();
    let mut lines = Vec::new();
    let mut next = |scanner: &mut CopyScanner, buf: &[u8]| {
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
