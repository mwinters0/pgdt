use super::*;

/// [`Lexer::line_observed`] as most tests want it: telling nothing of the
/// boundaries, each run of code handed on alone; or handing no run on.
trait Lines {
    fn line(&mut self, line: &[u8], code: impl FnMut(&[u8])) -> LineLex;
    fn line_boundaries(&mut self, line: &[u8], found: &mut impl Boundaries) -> LineLex;
}

impl Lines for Lexer {
    fn line(&mut self, line: &[u8], mut code: impl FnMut(&[u8])) -> LineLex {
        self.line_observed(line, |run, _| code(run), &mut ())
    }

    fn line_boundaries(&mut self, line: &[u8], found: &mut impl Boundaries) -> LineLex {
        self.line_observed(line, |_, _| {}, found)
    }
}

/// Lex `lines` from a fresh lexer under `standard`, returning where each
/// line left it and what it found.
fn lex(standard: bool, lines: &[&str]) -> Vec<(Region, LineLex)> {
    let mut lexer = Lexer::with_standard_strings(standard);
    lines
        .iter()
        .map(|line| {
            let found = lexer.line(line.as_bytes(), |_| {});
            (lexer.region().clone(), found)
        })
        .collect()
}

fn ends(standard: bool, lines: &[&str]) -> Region {
    lex(standard, lines).pop().unwrap().0
}

fn dollar(tag: &str) -> Region {
    Region::Dollar(tag.as_bytes().into())
}

#[test]
fn a_dollar_inside_a_string_identifier_or_comment_opens_nothing() {
    for line in [
        "COMMENT ON TABLE public.a IS 'costs $$ here';",
        "COMMENT ON TABLE public.a IS E'costs \\' $$ here';",
        "CREATE TABLE public.\"x$$\" (id integer);",
        "SELECT 1; -- $$ in a comment",
        "SELECT /* $x$ */ 1;",
        "-- Name: f$$; Type: FUNCTION; Schema: public; Owner: -",
    ] {
        let found = lex(true, &[line]);
        assert_eq!(found[0].0, Region::Code, "{line}");
        assert!(!found[0].1.dollar, "{line}");
    }
}

#[test]
fn a_dollar_quote_opens_and_closes_across_lines() {
    let found = lex(true, &["    AS $$", "COPY public.t (a) FROM stdin;", "$$;"]);
    assert_eq!(found[0].0, dollar("$$"));
    assert!(found[0].1.dollar);
    assert_eq!(found[1].0, dollar("$$"));
    assert!(found[1].1.dollar, "a line inside a body reports it");
    assert_eq!(found[2].0, Region::Code);
    assert!(found[2].1.dollar, "so does the line closing it");
}

#[test]
fn only_the_opening_tag_closes_a_body() {
    let found = lex(true, &["AS $func$", "SELECT 'x $$ y' AS note;", "$func$;"]);
    assert_eq!(found[1].0, dollar("$func$"));
    assert_eq!(found[2].0, Region::Code);
    // A tag that starts like the open one, and one that ends like it.
    assert_eq!(ends(true, &["AS $ab$ $abc$ $b$ $zab$"]), dollar("$ab$"));
    assert_eq!(ends(true, &["AS $ab$ x$ab$"]), Region::Code);
}

#[test]
fn a_dollar_quote_can_open_and_close_on_one_line() {
    let found = lex(true, &["SELECT $$literal$$ AS x;"]);
    assert_eq!(found[0].0, Region::Code);
    assert!(found[0].1.dollar);
}

#[test]
fn a_dollar_in_an_identifier_or_parameter_opens_nothing() {
    for line in ["SELECT $1$;", "SELECT a$$b$ FROM t;", "SELECT a$b $1 FROM t;", "SELECT é$$;"] {
        assert_eq!(ends(true, &[line]), Region::Code, "{line}");
    }
    // After a number, a parameter or a closed region, a `$` starts a token.
    assert_eq!(ends(true, &["SELECT 1$$"]), dollar("$$"));
    assert_eq!(ends(true, &["SELECT $1$$"]), dollar("$$"));
    assert_eq!(ends(true, &["SELECT $a$ x $a$$b$"]), dollar("$b$"));
    assert_eq!(ends(true, &["SELECT \"a\"$é$"]), dollar("$é$"));
}

#[test]
fn a_string_is_carried_across_lines() {
    let found = lex(true, &["COMMENT ON TABLE t IS 'first", "COPY public.t FROM stdin;", "';"]);
    assert_eq!(found[0].0, Region::Quoted(Quote::Plain));
    assert_eq!(found[1].0, Region::Quoted(Quote::Plain));
    assert_eq!(found[2].0, Region::Code);
}

#[test]
fn a_backslash_escapes_only_where_the_literal_says_it_does() {
    // `standard_conforming_strings = on`: a plain string's backslash is a
    // byte, so `'a\'` closes, and an `E''` string's escapes the quote.
    assert_eq!(ends(true, &["SELECT 'a\\';"]), Region::Code);
    assert_eq!(ends(true, &["SELECT E'a\\';"]), Region::Quoted(Quote::Escape));
    assert_eq!(ends(true, &["SELECT e'a\\'b';"]), Region::Code);
    // `off`: the plain string escapes too, and `U&''` and bit strings never do.
    assert_eq!(ends(false, &["SELECT 'a\\';"]), Region::Quoted(Quote::Escape));
    assert_eq!(ends(false, &["SELECT U&'a\\';"]), Region::Code);
    assert_eq!(ends(false, &["SELECT X'a\\';"]), Region::Code);
    // A prefix that ends an identifier is not one.
    assert_eq!(ends(true, &["SELECT xe'a\\';"]), Region::Code);
    assert_eq!(ends(true, &["SELECT nu&'a\\';"]), Region::Code);
    // An escaped newline leaves the next line's first quote to close it.
    assert_eq!(ends(true, &["SELECT E'a\\", "';"]), Region::Code);
}

#[test]
fn a_doubled_quote_stays_inside_except_in_a_bit_string() {
    assert_eq!(ends(true, &["SELECT 'it''s"]), Region::Quoted(Quote::Plain));
    assert_eq!(ends(true, &["SELECT E'it''s"]), Region::Quoted(Quote::Escape));
    // `B'0''1'` is `B'0'` and a standard string after it.
    assert_eq!(ends(false, &["SELECT B'0''1\\'"]), Region::Quoted(Quote::Escape));
    assert_eq!(ends(true, &["SELECT \"a\"\"b"]), Region::Identifier);
    assert_eq!(ends(true, &["SELECT \"a\"\"b\" $$"]), dollar("$$"));
}

#[test]
fn a_literal_continued_after_a_newline_keeps_its_kind() {
    // `E'…'` continued by a plain-looking `'…'` is still an escape string.
    assert_eq!(
        ends(true, &["SELECT E'a'", "  -- between", "", "'b\\';"]),
        Region::Quoted(Quote::Escape)
    );
    // Without a newline between them, the second is a literal of its own.
    assert_eq!(ends(true, &["SELECT E'a' 'b\\';"]), Region::Code);
    // Nor across anything but whitespace and `--` comments.
    assert_eq!(ends(true, &["SELECT E'a',", "'b\\';"]), Region::Code);
    assert_eq!(ends(true, &["SELECT E'a' /* c */", "'b\\';"]), Region::Code);
}

#[test]
fn block_comments_nest_and_line_comments_end_the_line() {
    assert_eq!(ends(true, &["/* a /* b */ $$"]), Region::Comment(1));
    assert_eq!(ends(true, &["/* a /* b */ $$", "*/ $$"]), dollar("$$"));
    assert_eq!(ends(true, &["SELECT 1 /**/ $$"]), dollar("$$"));
    let found = lex(true, &["SELECT 1; -- it's /* here"]);
    assert_eq!(found[0].0, Region::Code);
    assert!(found[0].1.line_comment);
    // A single `-` or `/` is an operator.
    assert_eq!(ends(true, &["SELECT 1 - -2 / 3, 'x"]), Region::Quoted(Quote::Plain));
}

#[test]
fn a_meta_command_runs_to_the_end_of_its_line() {
    let found = lex(true, &["\\connect -reuse-previous=on \"dbname='a$$b'"]);
    assert_eq!(found[0].0, Region::Code);
    assert!(!found[0].1.dollar);
    assert_eq!(ends(true, &["SELECT 1 \\; SELECT 'a"]), Region::Quoted(Quote::Plain));
}

#[test]
fn code_runs_hold_every_parenthesis_outside_a_region() {
    let mut lexer = Lexer::new();
    let mut depth = 0;
    lexer.line(b"INSERT INTO t VALUES (1, '(', \"(\", $$($$, E'\\'(') -- (", |run| {
        for &b in run {
            depth += match b {
                b'(' => 1,
                b')' => -1,
                _ => 0,
            };
        }
    });
    assert_eq!(depth, 0);
}

#[test]
fn the_setting_line_parses_as_pg_dump_writes_it() {
    let parse = |s: &str| standard_conforming_strings(s.as_bytes());
    assert_eq!(parse("SET standard_conforming_strings = on;"), Some(true));
    assert_eq!(parse("SET standard_conforming_strings = off;"), Some(false));
    assert_eq!(parse("set Standard_Conforming_Strings TO 'off' ;"), Some(false));
    assert_eq!(parse("SET standard_conforming_strings_x = off;"), None);
    assert_eq!(parse("SET standard_conforming_strings = maybe;"), None);
    assert_eq!(parse("SET standard_conforming_strings = off"), None);
    assert_eq!(parse("SET client_encoding = 'UTF8';"), None);
}

#[test]
fn each_region_is_told_where_it_opens_and_closes() {
    let mut lexer = Lexer::new();
    let mut found = Vec::new();
    lexer.line_boundaries(b"x E'a' \"b\" /* c /* d */ */ $t$e$t$ U&'f' 'g", &mut found);
    lexer.line_boundaries(b"h' 'i'", &mut found);
    assert_eq!(
        found,
        [
            Boundary::Literal { start: 2, quote: 3, prefix: Prefix::Escape, continued: false },
            Boundary::Close(6),
            Boundary::Identifier(7),
            Boundary::Close(10),
            Boundary::Comment(11),
            Boundary::Close(26),
            Boundary::Dollar { start: 27, end: 30 },
            Boundary::Close(34),
            Boundary::Literal { start: 35, quote: 37, prefix: Prefix::Unicode, continued: false },
            Boundary::Close(40),
            Boundary::Literal { start: 41, quote: 41, prefix: Prefix::None, continued: false },
            Boundary::Close(2),
            Boundary::Literal { start: 3, quote: 3, prefix: Prefix::None, continued: false },
            Boundary::Close(6),
        ],
    );
    let mut found = Vec::new();
    lexer.line_boundaries(b"B'1'", &mut found);
    lexer.line_boundaries(b"  -- between", &mut found);
    lexer.line_boundaries(b"'0' X'f'", &mut found);
    assert_eq!(
        found,
        [
            Boundary::Literal { start: 0, quote: 1, prefix: Prefix::Bits, continued: false },
            Boundary::Close(4),
            Boundary::Literal { start: 0, quote: 0, prefix: Prefix::None, continued: true },
            Boundary::Close(3),
            Boundary::Literal { start: 4, quote: 5, prefix: Prefix::Hex, continued: false },
            Boundary::Close(8),
        ],
    );
}

/// The lexer `text`'s lines, each ending at an LF, leave `from` at.
fn lexed(from: &Lexer, text: &str) -> Lexer {
    let mut lexer = from.clone();
    for line in text.as_bytes().split_inclusive(|&b| b == b'\n') {
        lexer.line(line.strip_suffix(b"\n").unwrap_or(line), |_| {});
    }
    lexer
}

#[test]
fn a_line_s_start_is_one_of_three_entries_or_outside_them() {
    let at = |lines: &str| Entry::of(&lexed(&Lexer::new(), lines));
    assert_eq!(at("INSERT INTO t VALUES (1, 'a');\n"), Some(Entry::Code));
    assert_eq!(at("INSERT INTO t VALUES\n"), Some(Entry::Code));
    assert_eq!(at("INSERT INTO t VALUES (1, 'a\n"), Some(Entry::Plain));
    assert_eq!(at("INSERT INTO t VALUES (1, U&'a\n"), Some(Entry::Plain));
    assert_eq!(at("INSERT INTO t VALUES (1, E'a\n"), Some(Entry::Escape));
    // A backslash ending the line escapes its newline: still inside.
    assert_eq!(at("INSERT INTO t VALUES (1, E'a\\\n"), Some(Entry::Escape));
    // A literal a quote after the newline would continue.
    assert_eq!(at("INSERT INTO t VALUES (1, 'a'\n"), None);
    assert_eq!(at("INSERT INTO t VALUES (1, 'a'  \n  -- c\n"), None);
    assert_eq!(at("INSERT INTO t VALUES (1, /* a\n"), None);
    assert_eq!(at("INSERT INTO t (\"a\n"), None);
    assert_eq!(at("INSERT INTO t VALUES (B'1\n"), None);
    assert_eq!(at("INSERT INTO t VALUES (1, $$a\n"), None);
    // Under `off` a standard string escapes.
    let off = lexed(&Lexer::with_standard_strings(false), "INSERT INTO t VALUES (1, 'a\n");
    assert_eq!(Entry::of(&off), Some(Entry::Escape));
}

#[test]
fn each_entry_s_lexer_stands_in_it() {
    for standard_strings in [true, false] {
        for entry in [Entry::Code, Entry::Plain, Entry::Escape] {
            let lexer = entry.lexer(standard_strings);
            assert_eq!(Entry::of(&lexer), Some(entry));
            assert_eq!(lexer.standard_strings(), standard_strings);
        }
    }
    assert_eq!(Entry::Code.lexer(true), Lexer::new());
}
