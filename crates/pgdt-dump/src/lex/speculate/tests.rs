use pgdt_fixtures::{
    HAND_WRITTEN_INSERTS, INSERT_FLAG_SETS, VERSIONS, fixture, fixtures_root, inserts,
};

use super::*;
use crate::scan::{ChunkedScanner, Event, ReadOptions, Scanner};

/// The lexer `piece`'s lines leave `from` at.
fn lexed(from: &Lexer, piece: &[u8]) -> Lexer {
    let mut lexer = from.clone();
    lexer.lines(piece);
    lexer
}

/// The offset of each line's start in `text`, its end included where an LF
/// ends its last line.
fn line_starts(text: &[u8]) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(memchr::memchr_iter(b'\n', text).map(|nl| nl + 1));
    if starts.last() != Some(&text.len()) {
        starts.push(text.len());
    }
    starts
}

/// **`text` cut at `cuts`, line starts in ascending order, and each piece
/// speculated and settled in file order from `from`, ends each piece where
/// the serial lexer does**: the lexer each cut is settled at, which the
/// caller holds to the serial one's.
fn settled_at(from: &Lexer, text: &[u8], cuts: &[usize]) -> Vec<Lexer> {
    let mut at = from.clone();
    let mut start = 0;
    cuts.iter()
        .map(|&cut| {
            let piece = &text[start..cut];
            at = Speculation::lex(piece, from.standard_strings()).settle(&at, piece);
            start = cut;
            at.clone()
        })
        .collect()
}

/// The serial lexer at each of `cuts`.
fn serial_at(from: &Lexer, text: &[u8], cuts: &[usize]) -> Vec<Lexer> {
    cuts.iter().map(|&cut| lexed(from, &text[..cut])).collect()
}

/// Every cut of `text` at `every`-th line start, its end last.
fn every(text: &[u8], every: usize) -> Vec<usize> {
    let starts = line_starts(text);
    let mut cuts: Vec<usize> = starts.iter().copied().skip(1).step_by(every).collect();
    if cuts.last() != Some(&text.len()) {
        cuts.push(text.len());
    }
    cuts
}

/// A hand-written run reaching every entry and leaving the set five ways: a
/// literal over lines, plain and escape, one whose backslash escapes its
/// newline, a literal closing a line that a quote after the newline
/// continues, a `/* */` comment, a quoted identifier, a bit string and a
/// dollar-quoted body each over a line.
const RUN: &str = "INSERT INTO public.t VALUES (1, 'a\n\
b''\n\
c');\n\
INSERT INTO public.t VALUES (2, E'd\\\n\
'', \\'e\n\
f');\n\
INSERT INTO public.t VALUES (3, 'g'\n\
'h');\n\
INSERT INTO public.t VALUES (4, /* i\n\
*/ 'j');\n\
INSERT INTO public.t (\"k\n\
\") VALUES (B'1\n\
0');\n\
INSERT INTO public.t VALUES (5, $$l\n\
$$);\n";

#[test]
fn a_line_s_start_is_one_of_three_entries_or_outside_them() {
    let at = |lines: &str| Entry::of(&lexed(&Lexer::new(), lines.as_bytes()));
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
    let off = lexed(&Lexer::with_standard_strings(false), b"INSERT INTO t VALUES (1, 'a\n");
    assert_eq!(Entry::of(&off), Some(Entry::Escape));
}

#[test]
fn each_entry_s_lexer_stands_in_it() {
    for standard_strings in [true, false] {
        for entry in Entry::ALL {
            let lexer = entry.lexer(standard_strings);
            assert_eq!(Entry::of(&lexer), Some(entry));
            assert_eq!(lexer.standard_strings(), standard_strings);
        }
    }
    assert_eq!(Entry::Code.lexer(true), Lexer::new());
}

/// **A piece's speculation is its lexing from each entry**, and settling it
/// at an entry takes that entry's exit.
#[test]
fn a_piece_s_speculation_is_its_lexing_from_each_entry() {
    let piece = &RUN.as_bytes()[..RUN.find("c');").unwrap()];
    for standard_strings in [true, false] {
        let speculation = Speculation::lex(piece, standard_strings);
        for entry in Entry::ALL {
            let from = entry.lexer(standard_strings);
            assert_eq!(speculation.exit(entry), &lexed(&from, piece), "{entry:?}");
            assert_eq!(speculation.settle(&from, piece), lexed(&from, piece), "{entry:?}");
        }
    }
}

/// **A piece entered outside the set is lexed again from where it starts**:
/// no entry's exit is what it settles at.
#[test]
fn a_piece_entered_outside_the_set_is_lexed_again() {
    let piece = b"'a */ b\n";
    let speculation = Speculation::lex(piece, true);
    let from = lexed(&Lexer::new(), b"INSERT INTO t VALUES (1, /* c\n");
    assert_eq!(Entry::of(&from), None);
    let settled = speculation.settle(&from, piece);
    assert_eq!(settled, lexed(&from, piece));
    assert_eq!(settled.region(), &Region::Code);
    assert_ne!(speculation.exit(Entry::Code), &settled, "the comment's close is not code's");
}

/// **Pieces settled in file order end where the serial lexer does**,
/// wherever the run is cut at a line's start, under either setting: [`RUN`]
/// at every line, at every other and every third, at each one cut alone,
/// its end last.
#[test]
fn pieces_settled_in_file_order_end_where_the_serial_lexer_does() {
    let text = RUN.as_bytes();
    for standard_strings in [true, false] {
        let from = Lexer::with_standard_strings(standard_strings);
        let mut cuts: Vec<Vec<usize>> = (1..=3).map(|k| every(text, k)).collect();
        let starts = line_starts(text);
        cuts.extend(starts[1..starts.len() - 1].iter().map(|&cut| vec![cut, text.len()]));
        for cuts in cuts {
            assert_eq!(
                settled_at(&from, text, &cuts),
                serial_at(&from, text, &cuts),
                "{standard_strings}, at {cuts:?}"
            );
        }
        // Each entry is reached, and the set is left: what the run is for.
        let entries: Vec<_> =
            starts.iter().map(|&at| Entry::of(&lexed(&from, &text[..at]))).collect();
        for entry in Entry::ALL.map(Some).into_iter().chain([None]) {
            let reached = entries.contains(&entry);
            assert!(reached || (entry == Some(Entry::Plain) && !standard_strings), "{entry:?}");
        }
    }
}

/// Every run of every fixture: its bytes and the setting it opened under.
fn fixture_runs() -> Vec<(String, bool, Vec<u8>)> {
    let mut dumps: Vec<_> = HAND_WRITTEN_INSERTS.iter().map(|name| inserts(name).0).collect();
    for version in VERSIONS {
        for entry in std::fs::read_dir(fixtures_root().join(version.to_string())).unwrap() {
            let schema = entry.unwrap().file_name().into_string().unwrap();
            for set in INSERT_FLAG_SETS {
                dumps.push(fixture(version, &schema, set));
            }
        }
    }
    let mut runs = Vec::new();
    for dump in dumps.iter().filter(|dump| dump.exists()) {
        let text = std::fs::read(dump).unwrap();
        let read = ReadOptions::default();
        let mut chunked = ChunkedScanner::new(Scanner::new(), text.len() as u64, read);
        let mut open = None;
        loop {
            let mut chunk = chunked.next_chunk_of(&text).unwrap();
            while let Some(event) = chunk.next_event().unwrap() {
                match event {
                    Event::RunStart(start) => open = Some((start.offset, start.strings.is_on())),
                    Event::RunEnd(end) => {
                        let (start, strings) = open.take().expect("a run's start before its end");
                        let bytes = text[start as usize..end.end_offset as usize].to_vec();
                        runs.push((dump.display().to_string(), strings, bytes));
                    }
                    _ => {}
                }
            }
            if chunked.at_end() {
                break;
            }
        }
    }
    runs
}

/// **Every fixture run, cut at its line starts and settled in file order,
/// ends each piece where the serial lexer does**: cut at every line, every
/// other, every seventh and every sixty-fourth. **Its every line starts
/// inside the set**, hand-written ones included: none writes a literal that
/// closes a line or a region but a literal across one, which [`RUN`] does.
#[test]
fn every_fixture_run_settles_where_the_serial_lexer_does() {
    let (mut starts, mut plain, mut escape) = (0, 0, 0);
    for (dump, standard_strings, text) in fixture_runs() {
        let from = Lexer::with_standard_strings(standard_strings);
        for k in [1, 2, 7, 64] {
            let cuts = every(&text, k);
            let serial = serial_at(&from, &text, &cuts);
            assert_eq!(settled_at(&from, &text, &cuts), serial, "{dump}, every {k}");
            if k == 1 {
                for lexer in &serial {
                    starts += 1;
                    match Entry::of(lexer) {
                        Some(Entry::Code) => {}
                        Some(Entry::Plain) => plain += 1,
                        Some(Entry::Escape) => escape += 1,
                        None => panic!("{dump}: a line starts at {lexer:?}"),
                    }
                }
            }
        }
    }
    assert!(starts > 50_000, "{starts} line starts");
    assert!(plain > 0 && escape > 0, "{plain} plain, {escape} escape");
}
