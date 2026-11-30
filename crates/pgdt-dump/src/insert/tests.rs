use pgdt_codec::internal::{bare_number, bit_string};
use pgdt_core::internal::{BareNumber, BitString};
use pgdt_model::{ColumnDef, DatabaseMetadata};

use super::*;
use crate::scan::RUN_ROW_FACTOR;

mod columns;
pub(crate) mod fixtures;
mod number;

/// What reading one statement handed on: its header, and each tuple's
/// `COPY` row, or the field's refusal, the indexes in it of the fields the
/// server refuses to assign, and the positions holding `DEFAULT`; and, where
/// a run's columns laid the row out, each of its fields' token positions.
#[derive(Debug, Default)]
struct Read {
    header: Option<Header>,
    rows: Vec<Result<String, Refusal>>,
    unassigned: Vec<Vec<usize>>,
    tuples: Vec<Range<usize>>,
    defaults: Vec<Vec<usize>>,
    fields: Vec<Vec<usize>>,
}

/// The positions of `tuple` holding `DEFAULT`.
fn defaults(tuple: &Tuple<'_>) -> Vec<usize> {
    (0..tuple.fields.len()).filter(|&k| tuple.fields[k].value == Value::Default).collect()
}

/// Each tuple's fields but its `DEFAULT`s transcoded in order, each bare
/// number as [`BareNumber::Numeric`] reads it: as spelled.
#[derive(Default)]
struct Collect {
    read: Read,
}

impl Tuples for Collect {
    fn header(&mut self, header: &Header) {
        assert!(self.read.header.is_none(), "a second header");
        self.read.header = Some(header.clone());
    }

    fn tuple(&mut self, tuple: &Tuple<'_>) {
        let mut row = Vec::new();
        let mut unassigned = Vec::new();
        assert!(self.read.header.is_some(), "a tuple after its header");
        let columns = (0..tuple.fields.len())
            .filter(|&k| tuple.fields[k].value != Value::Default)
            .map(|k| (k, BareNumber::Numeric, BitString::Digits));
        let row = transcode(tuple, columns, &mut row, &mut unassigned)
            .map(|()| String::from_utf8(row).unwrap());
        self.read.rows.push(row);
        self.read.unassigned.push(unassigned);
        self.read.tuples.push(tuple.start..tuple.end);
        self.read.defaults.push(defaults(tuple));
    }
}

/// What reading one statement of a run hands on, its layout settled at its
/// first tuple, the run's columns founded there by its first statement.
struct Settle<'s> {
    database: Option<&'s DatabaseMetadata>,
    columns: &'s mut Option<RunColumns>,
    layout: Option<Result<Layout, Refusal>>,
    read: Read,
}

impl Tuples for Settle<'_> {
    fn header(&mut self, header: &Header) {
        assert!(self.read.header.is_none(), "a second header");
        self.read.header = Some(header.clone());
    }

    fn tuple(&mut self, tuple: &Tuple<'_>) {
        let header = self.read.header.as_ref().expect("a tuple after its header");
        let database = self.database;
        let columns = &mut *self.columns;
        let layout = self.layout.get_or_insert_with(|| match columns {
            Some(run) => run.layout(header, tuple),
            None => {
                let declared = declared_of(database, &header.qualified_name());
                RunColumns::found(declared.as_deref(), header, tuple).map(|(run, layout)| {
                    *columns = Some(run);
                    layout
                })
            }
        });
        let mut row = Vec::new();
        let mut unassigned = Vec::new();
        let row = match (layout, &*columns) {
            (Ok(layout), Some(run)) => {
                self.read.fields.push(layout.fields(tuple).collect());
                run.transcode(layout, tuple, &mut row, &mut unassigned)
                    .map(|()| String::from_utf8(row).unwrap())
            }
            (Err(refusal), _) => {
                self.read.fields.push(Vec::new());
                Err(*refusal)
            }
            (Ok(_), None) => unreachable!("a layout with no run"),
        };
        self.read.rows.push(row);
        self.read.unassigned.push(unassigned);
        self.read.tuples.push(tuple.start..tuple.end);
        self.read.defaults.push(defaults(tuple));
    }
}

/// The columns `table` declares in `database`, each classed as the mapping
/// pass classes it — `None` where it declares no such table.
pub(crate) fn declared_of(
    database: Option<&DatabaseMetadata>,
    table: &str,
) -> Option<Vec<DeclaredColumn>> {
    let database = database.filter(|db| db.tables.contains_key(table))?;
    let declared =
        database.declared_columns(table).into_iter().map(|c: &ColumnDef| DeclaredColumn {
            name: c.name.clone(),
            generated: c.generated,
            class: bare_number(&c.declared_type, &database.types),
            bits: bit_string(&c.declared_type, &database.types),
        });
    Some(declared.collect())
}

/// The statements of `sql`, one after another, read as one run's: its
/// columns, and what each statement read.
fn settled(
    database: Option<&DatabaseMetadata>,
    sql: &str,
) -> (Option<RunColumns>, Vec<(Statement, Read)>) {
    let src = sql.as_bytes();
    let mut reader = InsertReader::new(true);
    let mut columns = None;
    let mut statements = Vec::new();
    let mut at = 0;
    while !sql[at..].trim().is_empty() {
        let mut settle =
            Settle { database, columns: &mut columns, layout: None, read: Read::default() };
        let statement = fed(&mut reader, src, at, &mut settle);
        at = statement.end;
        statements.push((statement, settle.read));
    }
    (columns, statements)
}

/// [`InsertReader::statement`] from `at` with each line handed in a buffer of
/// its own, holding no byte before [`InsertReader::held_from`], so a line
/// reading a byte it was not handed panics. Positions are `src`'s offsets.
fn fed(reader: &mut InsertReader, src: &[u8], at: usize, out: &mut impl Tuples) -> Statement {
    reader.begin(at);
    let mut start = at;
    loop {
        let end = memchr::memchr(b'\n', &src[start..]).map_or(src.len(), |k| start + k);
        let base = reader.held_from().map_or(start, |held| held.min(start));
        let buffer = src[base..end].to_vec();
        if let Some(statement) = reader.line(&buffer, base, start..end, out) {
            return statement;
        }
        if end == src.len() {
            return Statement { semicolon: None, end, refused: reader.refused() };
        }
        start = end + 1;
    }
}

/// What `sql` read, whole and fed a line at a time, which must agree.
fn read_under(sql: &str, standard_strings: bool) -> (Statement, Read) {
    let mut collect = Collect::default();
    let statement = InsertReader::new(standard_strings).statement(sql.as_bytes(), 0, &mut collect);
    let mut each = Collect::default();
    let fed = fed(&mut InsertReader::new(standard_strings), sql.as_bytes(), 0, &mut each);
    assert_eq!(fed, statement, "{sql:?} fed a line at a time");
    assert_eq!(
        (&each.read.header, &each.read.rows, &each.read.unassigned, &each.read.tuples),
        (&collect.read.header, &collect.read.rows, &collect.read.unassigned, &collect.read.tuples),
        "{sql:?} fed a line at a time",
    );
    (statement, collect.read)
}

fn read(sql: &str) -> (Statement, Read) {
    read_under(sql, true)
}

/// The rows of a statement read whole.
fn rows(sql: &str) -> Vec<String> {
    let (statement, read) = read(sql);
    assert_eq!(statement.refused, None, "{sql}");
    assert_eq!(statement.end, sql.trim_end().len(), "{sql}");
    read.rows.into_iter().map(|row| row.unwrap()).collect()
}

fn row(sql: &str) -> String {
    let mut rows = rows(sql);
    assert_eq!(rows.len(), 1, "{sql}");
    rows.pop().unwrap()
}

/// The construct refusing a statement.
fn refused(sql: &str) -> Construct {
    let (statement, _) = read(sql);
    statement.refused.unwrap_or_else(|| panic!("read: {sql}")).construct
}

/// The construct refusing a statement's only row at transcoding.
fn refused_row(sql: &str) -> Construct {
    let (statement, mut read) = read(sql);
    assert_eq!(statement.refused, None, "{sql}");
    read.rows.pop().unwrap().unwrap_err().construct
}

#[test]
fn a_header_names_the_table_and_columns_as_the_server_reads_them() {
    let (_, found) =
        read("INSERT INTO public.\"Odd \"\"name\"\"\" (id, \"Label\") VALUES (1, 'a');");
    let header = found.header.unwrap();
    assert_eq!(header.schema.as_deref(), Some("public"));
    assert_eq!(header.table, "Odd \"name\"");
    assert_eq!(header.columns, ["id", "Label"]);
    let (_, found) = read("insert into Widgets values (1);");
    let header = found.header.unwrap();
    assert_eq!((header.schema, header.table, header.columns.len()), (None, "widgets".into(), 0));
}

#[test]
fn every_form_pg_dump_writes_transcodes_to_its_copy_field() {
    assert_eq!(
        row(
            "INSERT INTO t VALUES (1, -2, 1.500, -1.5e-07, 'NaN', true, false, NULL, B'0101', 'it''s');"
        ),
        "1\t-2\t1.500\t-1.5e-07\tNaN\tt\tf\t\\N\t0101\tit's",
    );
    assert_eq!(
        row("INSERT INTO t VALUES ('a\tb\\c\r\nd\u{b}e\u{8}f\u{c}');"),
        "a\\tb\\\\c\\r\\nd\\ve\\bf\\f"
    );
    assert_eq!(row("INSERT INTO t VALUES ('\\N');"), "\\\\N");
    assert_eq!(
        row("INSERT INTO t (a, b) OVERRIDING SYSTEM VALUE VALUES (1, 'x') ON CONFLICT DO NOTHING;"),
        "1\tx"
    );
}

#[test]
fn rows_per_insert_holds_one_tuple_per_parenthesis_and_a_literal_may_span_lines() {
    let sql = "INSERT INTO t VALUES\n\t(1, 'a'),\n\t(2, 'two\nlines; (here)'),\n\t(3, NULL);";
    assert_eq!(rows(sql), ["1\ta", "2\ttwo\\nlines; (here)", "3\t\\N"]);
    let (statement, read) = read(sql);
    assert_eq!(&sql[read.tuples[1].clone()], "(2, 'two\nlines; (here)')");
    assert_eq!(statement.semicolon, Some(sql.len() - 1));
}

#[test]
fn a_line_is_handed_with_no_more_than_the_header_or_the_tuple_it_stands_in() {
    let sql = "INSERT INTO t\nVALUES\n\t(1, 'a\nb'), (2,\n3),\n\t(4, 5);";
    let mut reader = InsertReader::new(true);
    reader.begin(0);
    let mut collect = Collect::default();
    let mut held = Vec::new();
    let mut start = 0;
    for line in sql.split('\n') {
        let end = start + line.len();
        let base = reader.held_from().unwrap_or(start);
        let ended = reader.line(&sql.as_bytes()[base..end], base, start..end, &mut collect);
        held.push(reader.held_from());
        start = end + 1;
        if ended.is_some() {
            break;
        }
    }
    let open = |tuple: &str| sql.find(tuple);
    assert_eq!(held, [Some(0), None, open("(1,"), open("(2,"), None, None]);
    let rows = ["1\ta\\nb", "2\t3", "4\t5"].map(|row| Ok(row.to_owned()));
    assert_eq!(collect.read.rows, rows);
}

#[test]
fn default_values_is_one_field_less_row_and_a_generated_column_one_default() {
    let (statement, read) = read("INSERT INTO t DEFAULT VALUES;");
    assert_eq!(statement.refused, None);
    assert_eq!(read.rows, [Ok(String::new())]);
    assert_eq!(row("INSERT INTO t VALUES (1, DEFAULT, 'x');"), "1\tx");
    assert_eq!(refused("INSERT INTO t (a) DEFAULT VALUES;"), Construct::Syntax);
    assert_eq!(refused("INSERT INTO t DEFAULT VALUES, (1);"), Construct::Syntax);
}

#[test]
fn a_kept_default_refuses_its_row() {
    let sql = b"INSERT INTO t VALUES (1, DEFAULT);";
    struct Keep(Option<Refusal>);
    impl Tuples for Keep {
        fn header(&mut self, _: &Header) {}
        fn tuple(&mut self, tuple: &Tuple<'_>) {
            let keep = (0..tuple.fields.len()).map(|k| (k, BareNumber::Integer, BitString::Digits));
            self.0 = transcode(tuple, keep, &mut Vec::new(), &mut Vec::new()).err();
        }
    }
    let mut keep = Keep(None);
    InsertReader::new(true).statement(sql, 0, &mut keep);
    assert_eq!(keep.0, Some(Refusal { construct: Construct::Default, at: 25 }));
}

#[test]
fn the_forms_between_floor_and_ceiling_read() {
    assert_eq!(row("INSERT INTO t VALUES ($$it's$$, $a$x $ 'y'$a$);"), "it's\tx $ 'y'");
    assert_eq!(
        row(
            "INSERT INTO t VALUES (E'a\\nb', E'\\x41\\101\\u00e9\\U0001F600', E'\\q\\'', e'\\uD83D\\uDE00');"
        ),
        "a\\nb\tAAé😀\tq'\t😀",
    );
    assert_eq!(
        row("INSERT INTO t VALUES (U&'d\\0061t\\+000061', U&'d!0021a' UESCAPE '!', U&'\\\\');"),
        "data\td!a\t\\\\"
    );
    assert_eq!(row("INSERT INTO t VALUES (X'1F', x'0', B'');"), "00011111\t0000\t");
    assert_eq!(
        row("INSERT INTO t VALUES (+1, +1.5e+3, 1_000_000, 1_000.000_1, .5);"),
        "1\t1.5e+3\t1000000\t1000.0001\t.5"
    );
}

/// **An `X''` string passes a row's bound** ([`RUN_ROW_FACTOR`]; `docs/design/decisions.md`, "D189"):
/// it writes four bytes a hex digit, so past five digits its row is more
/// than twice its tuple, and a held one's outgrows its reservation.
#[test]
fn a_hex_bit_string_passes_a_row_s_bound() {
    let tuple = "(X'1F1F1F1F')";
    let written = row(&format!("INSERT INTO t VALUES {tuple};"));
    assert_eq!(written, "00011111".repeat(4));
    assert!(written.len() as u64 > RUN_ROW_FACTOR * tuple.len() as u64);
}

/// `sql`'s one tuple, each field a column taking a bare number as text and a
/// bit string as `bits` says, transcoded into an `O`: the row or what refused
/// it, and the fields the server refuses.
fn assigned_bits<O: RowOut + Default>(
    sql: &str,
    bits: BitString,
) -> (Result<O, Refusal>, Vec<usize>) {
    struct Assign<O> {
        bits: BitString,
        out: Option<(Result<O, Refusal>, Vec<usize>)>,
    }
    impl<O: RowOut + Default> Tuples for Assign<O> {
        fn header(&mut self, _: &Header) {}
        fn tuple(&mut self, tuple: &Tuple<'_>) {
            let columns = (0..tuple.fields.len()).map(|k| (k, BareNumber::Text, self.bits));
            let (mut out, mut refused) = (O::default(), Vec::new());
            let row = transcode(tuple, columns, &mut out, &mut refused).map(|()| out);
            self.out = Some((row, refused));
        }
    }
    let mut assign = Assign { bits, out: None };
    let statement = InsertReader::new(true).statement(sql.as_bytes(), 0, &mut assign);
    assert_eq!(statement.refused, None, "{sql}");
    assign.out.unwrap()
}

/// A row [`assigned_bits`] wrote, and the fields the server refuses.
fn written_bits(sql: &str, bits: BitString) -> (String, Vec<usize>) {
    let (row, refused) = assigned_bits::<Vec<u8>>(sql, bits);
    (String::from_utf8(row.unwrap()).unwrap(), refused)
}

/// **A bit-string constant is assigned as the server assigns it**
/// (`docs/design/roadmap-P8-inserts.md`, "Which statements are read"): a
/// column taking one holds `bit_out`'s digits of what `bit_in` reads, and a
/// digit `bit_in` refuses is a refused field (I73), as is every constant in a
/// column no cast from `bit` reaches, its spelling written in its place; a
/// column whose casts are the dump's own refuses the row as our shortfall,
/// a sink checking the row and keeping none told the same.
#[test]
fn a_bit_string_is_assigned_by_its_column_s_class() {
    let sql = "INSERT INTO t VALUES (B'0101', X'1F', x'a', B'', B'01'\n  '10', NULL, 7);";
    let digits = "0101\t00011111\t1010\t\t0110\t\\N\t7";
    assert_eq!(written_bits(sql, BitString::Digits), (digits.to_owned(), vec![]));
    let sql = "INSERT INTO t VALUES (B'102', X'1G', B'0 1', B'01'\n'2', X'', 'x');";
    let spelled = "B'102'\tX'1G'\tB'0 1'\tB'01'\\n'2'\t\tx";
    assert_eq!(written_bits(sql, BitString::Digits), (spelled.to_owned(), vec![0, 1, 2, 3]));
    let sql = "INSERT INTO t VALUES (X'41', B'1', NULL, '01');";
    let spelled = "X'41'\tB'1'\t\\N\t01";
    assert_eq!(written_bits(sql, BitString::Refused), (spelled.to_owned(), vec![0, 1]));
    let sql = "INSERT INTO t VALUES (1, B'1');";
    let unread = Err(Refusal { construct: Construct::Assignment, at: 25 });
    assert_eq!(assigned_bits::<Vec<u8>>(sql, BitString::Unread).0.map(drop), unread);
    assert_eq!(assigned_bits::<Checking>(sql, BitString::Unread).0.map(drop), unread);
    let sql = "INSERT INTO t VALUES (B'2', X'41');";
    for bits in [BitString::Digits, BitString::Refused] {
        let (checked, refused) = assigned_bits::<Checking>(sql, bits);
        assert!(checked.is_ok(), "{bits:?}");
        assert_eq!(refused, if bits == BitString::Digits { vec![0] } else { vec![0, 1] });
    }
}

/// **An `X''` string is read to `bit_in`'s length**: its digits up to
/// `VARBITMAXLEN / 4`, one more refused (I73).
#[test]
fn a_hex_bit_string_is_read_to_bit_in_s_length() {
    let chunk = vec![b'f'; 1 << 20];
    let pieces = |digits: usize| {
        let whole = digits / chunk.len();
        let rest = &chunk[..digits % chunk.len()];
        std::iter::repeat_n(&chunk[..], whole).chain(std::iter::once(rest))
    };
    assert!(transcode::bit_in(Text::Hex, pieces(transcode::BIT_HEX_DIGITS_MAX)));
    assert!(!transcode::bit_in(Text::Hex, pieces(transcode::BIT_HEX_DIGITS_MAX + 1)));
    assert!(transcode::bit_in(Text::Bits, pieces(0)));
}

#[test]
fn a_literal_continued_across_a_newline_is_one_value() {
    assert_eq!(row("INSERT INTO t VALUES ('ab'\n  'cd', E'\\n' -- here\n'\\t');"), "abcd\t\\n\\t");
    assert_eq!(refused("INSERT INTO t VALUES ('ab' 'cd');"), Construct::Syntax);
}

#[test]
fn under_standard_conforming_strings_off_a_backslash_escapes() {
    let (statement, read) =
        read_under("INSERT INTO t VALUES ('\\\\', 'it\\'s', E'x', 'a''b');", false);
    assert_eq!(statement.refused, None);
    assert_eq!(read.rows, [Ok("\\\\\tit's\tx\ta'b".into())]);
    let (statement, _) = read_under("INSERT INTO t VALUES (U&'x');", false);
    assert_eq!(statement.refused.unwrap().construct, Construct::Literal);
}

#[test]
fn comments_and_semicolons_inside_regions_end_nothing() {
    let sql = "INSERT INTO t /* a; (comment */ VALUES -- (also;\n\t(1, ';', \"x;\" );";
    assert_eq!(refused(sql), Construct::Expression);
    let sql = "INSERT INTO t /* a; /* nested */ ( */ VALUES -- (also;\n\t(1, ';');";
    assert_eq!(rows(sql), ["1\t;"]);
}

#[test]
fn a_statement_ends_at_its_semicolon_and_a_slice_without_one_is_unended() {
    let sql = "INSERT INTO t VALUES (1); INSERT INTO t VALUES (2);";
    let (statement, _) = read(sql);
    assert_eq!((statement.semicolon, statement.end), (Some(24), 25));
    let mut collect = Collect::default();
    let next = InsertReader::new(true).statement(sql.as_bytes(), 25, &mut collect);
    assert_eq!((next.end, collect.read.rows), (sql.len(), vec![Ok("2".into())]));
    let (statement, read) = read("INSERT INTO t VALUES (1), (2");
    assert_eq!((statement.semicolon, statement.end, read.rows.len()), (None, 28, 1));
}

/// **The reader's `;` is the scanner's**, psql's (I96): the reader counts
/// the parentheses of the tokens it cuts, its lexer none, so a statement it
/// refuses still ends where [`StatementScan`] ends every other — past a `;`
/// inside an open parenthesis, a `)` with none open, psql's `\;` and `\:`,
/// and at no `;` after a meta-command or a `--`.
#[test]
fn the_reader_ends_a_statement_where_the_scanner_does() {
    let scanned = |sql: &str| {
        let mut scan = StatementScan::new(true);
        let mut at = 0;
        sql.split('\n').find_map(|line| {
            let found = scan.feed_line(line.as_bytes()).semicolon.map(|k| at + k);
            at += line.len() + 1;
            found
        })
    };
    for sql in [
        "INSERT INTO t VALUES (1; 2);",
        "INSERT INTO t VALUES (lower(1; 2), 3);",
        "INSERT INTO t VALUES ((1;\n2));",
        "INSERT INTO t VALUES (1)) ;",
        "INSERT INTO t VALUES (1)) (;\n);",
        "INSERT INTO t VALUES (1) \\; (2);",
        "INSERT INTO t VALUES (1 \\: 2);",
        "INSERT INTO t VALUES (1 \\; 2);\n);",
        "INSERT INTO t VALUES (1) \\gset;",
        "INSERT INTO t VALUES (1) \\gset;\n;",
        "INSERT INTO t VALUES (1) -- ;\n;",
        "INSERT INTO t VALUES (lower(\n';', $1;));",
        "INSERT INTO t (a;b) VALUES (1);",
        "INSERT INTO t (a, b VALUES (1);\n);",
        "INSERT INTO t VALUES (1) ON CONFLICT (a;b) DO NOTHING;",
        "INSERT INTO t VALUES ('a' /* ; ( */ ), (\"b;\");",
        "INSERT INTO t VALUES (1), (2);",
        "INSERT INTO t DEFAULT VALUES;",
    ] {
        assert_eq!(read(sql).0.semicolon, scanned(sql), "{sql:?}");
    }
}

#[test]
fn each_construct_past_the_ceiling_is_named_and_read_to_its_end() {
    for (sql, construct) in [
        ("WITH w AS (SELECT 1) INSERT INTO t VALUES (1);", Construct::With),
        ("INSERT INTO t SELECT 1;", Construct::Select),
        ("INSERT INTO t VALUES (1) ORDER BY 1;", Construct::Select),
        ("INSERT INTO t OVERRIDING USER VALUE VALUES (1);", Construct::OverridingUserValue),
        ("INSERT INTO t VALUES (1) ON CONFLICT (id) DO NOTHING;", Construct::OnConflict),
        ("INSERT INTO t VALUES (1) ON CONFLICT DO UPDATE SET a = 1;", Construct::OnConflict),
        ("INSERT INTO t VALUES (1) RETURNING id;", Construct::Returning),
        ("INSERT INTO t VALUES ('1'::integer);", Construct::Cast),
        ("INSERT INTO t VALUES (CAST('2' AS integer));", Construct::Cast),
        ("INSERT INTO t VALUES (date '2020-01-01');", Construct::Cast),
        ("INSERT INTO t VALUES (lower('A'));", Construct::FunctionCall),
        ("INSERT INTO t VALUES (1 + 1);", Construct::Operator),
        ("INSERT INTO t VALUES (- 1);", Construct::Operator),
        ("INSERT INTO t VALUES ('a' || 'b');", Construct::Operator),
        ("INSERT INTO t VALUES (true AND false);", Construct::Operator),
        ("INSERT INTO t VALUES (ARRAY[1, 2]);", Construct::Expression),
        ("INSERT INTO t VALUES ((1));", Construct::Expression),
        ("INSERT INTO t VALUES (CURRENT_DATE);", Construct::Expression),
        ("INSERT INTO t VALUES ('a' COLLATE \"C\");", Construct::Expression),
        ("INSERT INTO t VALUES (0x1F);", Construct::Literal),
        ("INSERT INTO t VALUES (1_);", Construct::Literal),
        ("INSERT INTO t VALUES (1__0);", Construct::Literal),
        ("INSERT INTO t VALUES (1abc);", Construct::Literal),
        ("INSERT INTO t VALUES (1e);", Construct::Literal),
        ("INSERT INTO t VALUES (U&'x' UESCAPE '+');", Construct::Literal),
        ("INSERT INTO t VALUES ($1);", Construct::Syntax),
        ("INSERT INTO t VALUES ();", Construct::Syntax),
        ("INSERT INTO t VALUES (1), (1, 2);", Construct::Syntax),
        ("INSERT INTO t (a, b) VALUES (1);", Construct::Syntax),
        ("INSERT INTO a.b.c VALUES (1);", Construct::Syntax),
        ("UPDATE t SET a = 1;", Construct::Syntax),
        ("INSERT INTO t VALUES (1) \\g", Construct::Syntax),
    ] {
        let (statement, _) = read(sql);
        assert_eq!(statement.refused.map(|r| r.construct), Some(construct), "{sql}");
        if !sql.ends_with("\\g") {
            assert_eq!(statement.semicolon, Some(sql.len() - 1), "{sql}");
        }
    }
}

#[test]
fn a_refusal_names_the_token_that_made_it() {
    let sql = "INSERT INTO t VALUES (1, lower('A'));";
    assert_eq!(read(sql).0.refused, Some(Refusal { construct: Construct::FunctionCall, at: 25 }));
    let sql = "INSERT INTO t VALUES (1 + 1);";
    assert_eq!(read(sql).0.refused, Some(Refusal { construct: Construct::Operator, at: 24 }));
}

#[test]
fn a_literal_the_server_lexer_refuses_or_whose_meaning_differs_by_major_refuses_its_row() {
    for sql in [
        "INSERT INTO t VALUES (E'\\u12');",
        "INSERT INTO t VALUES (E'\\uD83D');",
        "INSERT INTO t VALUES (E'\\uDE00');",
        "INSERT INTO t VALUES (E'\\u0000');",
        "INSERT INTO t VALUES (E'\\000');",
        "INSERT INTO t VALUES (E'\\xff');",
        "INSERT INTO t VALUES (E'\\U00110000');",
        "INSERT INTO t VALUES (U&'\\00');",
        "INSERT INTO t VALUES (U&'\\D83D');",
        "INSERT INTO t VALUES (U&'\\q');",
    ] {
        assert_eq!(refused_row(sql), Construct::Literal, "{sql}");
    }
    // Valid UTF-8 made by octal escapes, as the server accepts it.
    assert_eq!(row("INSERT INTO t VALUES (E'\\303\\251');"), "é");
}

/// **A `\v` refuses its row as itself, but only where nothing after it
/// refuses the row under every major**, so a floor on the restoring major
/// lifts no refusal it hid (`docs/design/decisions.md`, "D177").
#[test]
fn a_vertical_tab_refuses_its_row_behind_every_other_construct() {
    assert_eq!(refused_row("INSERT INTO t VALUES (E'a\\vb', E'\\v');"), Construct::VerticalTab);
    let (_, mut read) = read("INSERT INTO t VALUES (1, E'\\v', E'\\v');");
    assert_eq!(read.rows.pop().unwrap().unwrap_err().at, 25);
    for sql in [
        "INSERT INTO t VALUES (E'\\v\\u12');",
        "INSERT INTO t VALUES (E'\\v', E'\\u12');",
        "INSERT INTO t VALUES (E'\\v', X'1', U&'\\q');",
    ] {
        assert_eq!(refused_row(sql), Construct::Literal, "{sql}");
    }
}
