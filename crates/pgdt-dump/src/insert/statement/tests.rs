use super::*;

/// The offset of the `;` ending the statement `lines` open, each fed in turn
/// to a scan starting under `standard_strings`, as `(line, offset)`.
fn end_in(lines: &[&str], standard_strings: bool) -> Option<(usize, usize)> {
    let mut scan = StatementScan::new(standard_strings);
    lines
        .iter()
        .enumerate()
        .find_map(|(n, line)| scan.feed_line(line.as_bytes()).semicolon.map(|at| (n, at)))
}

fn end(lines: &[&str]) -> Option<(usize, usize)> {
    end_in(lines, true)
}

/// Guards against an apostrophe in comment prose opening a string that
/// never closes.
#[test]
fn an_apostrophe_in_a_line_comment_opens_nothing() {
    assert_eq!(end(&["SELECT 1", "-- it's here", "SELECT 1;"]), Some((2, 8)));
    assert_eq!(end(&["SELECT 1", "-- it's here;"]), None);
}

/// Guards against an apostrophe inside a double-quoted identifier opening a
/// string that never closes.
#[test]
fn an_apostrophe_in_a_double_quoted_identifier_opens_nothing() {
    assert_eq!(end(&[r#"CREATE TABLE public."it's" (id integer);"#]), Some((0, 39)));
}

#[test]
fn a_doubled_double_quote_stays_inside_its_identifier() {
    assert!(end(&[r#"CREATE TABLE public."a""b" (id integer);"#]).is_some());
    assert_eq!(end(&[r#"CREATE TABLE public."a""b (id integer);"#]), None);
}

/// **psql's `;`**: the first outside every region at no parenthesis's depth,
/// whatever follows it on its line — a comment, or the next statement.
#[test]
fn a_statement_ends_at_its_first_semicolon_outside_every_parenthesis() {
    assert_eq!(end(&["INSERT INTO t VALUES (1); -- note"]), Some((0, 24)));
    assert_eq!(end(&["SET a = 1; SET b = 2;"]), Some((0, 9)));
    assert_eq!(
        end(&["CREATE RULE r AS ON INSERT TO t DO INSTEAD (", "INSERT INTO u VALUES (1);", ");"]),
        Some((2, 1))
    );
    // A `)` with none open closes nothing, as psql's does not.
    assert_eq!(end(&["SELECT 1) (;", ");"]), Some((1, 1)));
}

/// A statement ends where the scanner's lexer says its regions do
/// (`crate::lex`): an escape string's `\'`, a `;` or paren in a block
/// comment, a plain string's backslash under the dump's own setting, and
/// psql's `\;`, which sends a `;` without ending the statement.
#[test]
fn a_statement_ends_where_the_lexer_says_its_regions_do() {
    assert!(end(&["COMMENT ON TABLE t IS E'it\\'s; here';"]).is_some_and(|(_, at)| at == 36));
    assert_eq!(end(&["COMMENT ON TABLE t IS E'it\\';"]), None);
    assert!(end(&["COMMENT ON TABLE t IS 'it\\';"]).is_some());
    assert_eq!(end_in(&["COMMENT ON TABLE t IS 'it\\';"], false), None);
    assert_eq!(end(&["SELECT 1 /* ( ; */;"]), Some((0, 18)));
    assert_eq!(end(&["SELECT 1 /* a", "/* b */;"]), None);
    assert_eq!(end(&["SELECT 'a'", "'b' /* $$ */;"]), Some((1, 12)));
    assert_eq!(end(&["SELECT 1 \\; SELECT 2;"]), Some((0, 20)));
    assert_eq!(end(&["SELECT 1 \\gset;"]), None);
}

/// What follows a `;` on its line is the next statement's, its parentheses
/// counted from zero, so a statement opened there ends where psql ends it.
#[test]
fn what_follows_a_semicolon_is_the_next_statement() {
    let mut scan = StatementScan::new(true);
    assert_eq!(scan.feed_line(b"SET a = 1; CREATE TABLE t (").semicolon, Some(9));
    assert!(scan.complete());
    assert_eq!(scan.feed_line(b"  a int;").semicolon, None);
    assert!(!scan.complete());
    assert_eq!(scan.feed_line(b");").semicolon, Some(1));
}

/// `is_empty` is what [`crate::map`]'s `INSERT` run reads as "a fresh
/// statement starts here": only empty lines fed since a statement began, so
/// a whitespace-only line, which psql collects into the next statement, is
/// not.
#[test]
fn a_statement_scan_is_empty_only_before_anything_is_fed() {
    let mut scan = StatementScan::new(true);
    assert!(scan.is_empty());
    scan.feed_line(b"");
    assert!(scan.is_empty());
    scan.feed_line(b"   ");
    assert!(!scan.is_empty());
    scan.reset();
    assert!(scan.is_empty());
    scan.feed_line(b"SELECT 1;");
    assert!(!scan.is_empty());
    scan.feed_line(b"");
    assert!(scan.is_empty(), "a statement begins after the one a `;` ended");
}

/// A reset keeps the dump's setting: the next statement of an `INSERT`
/// run is written under the same one.
#[test]
fn a_reset_keeps_the_standard_strings_setting() {
    let mut scan = StatementScan::new(false);
    scan.feed_line(b"SELECT 1;");
    scan.reset();
    scan.feed_line(br"INSERT INTO t VALUES ('a\');");
    assert!(scan.in_quote());
}

/// An abandoned statement's parentheses are forgotten and its lexer kept:
/// a caller's fallback closes a statement whose `;` its producer left off,
/// and the next ends at its own.
#[test]
fn an_abandoned_statement_forgets_its_parentheses_and_keeps_its_region() {
    let mut scan = StatementScan::new(true);
    scan.feed_line(b"CREATE TABLE t (a int");
    scan.abandon();
    assert_eq!(scan.feed_line(b"CREATE TABLE u (b int);").semicolon, Some(22));
    scan.feed_line(b"SELECT 'a");
    scan.abandon();
    assert!(scan.in_quote());
}
