//! Where a statement ends: psql's `;`, the first outside every region and
//! every parenthesis, found a line at a time over the [`crate::lex`] lexer,
//! so the scanner, the map's `INSERT` run and the tuple reader end a
//! statement by one rule (I96).

use crate::lex::{Boundaries, Lexer, LineLex, Region};

/// An incremental scan of SQL lines for where each statement ends: the
/// lexer's state, which [`crate::scan::CopyScanner`] carries across the file
/// in one of these, and how deep the statement's parentheses are, which
/// psql counts to tell a `;` ending the statement from one inside it
/// (`src/fe_utils/psqlscan.l`, its `"("`, `")"` and `";"` rules).
///
/// Line at a time, as the lexer is. Byte-level rather than `char`-level: the
/// lexer tells a non-ASCII byte from an ASCII one and no further but in a
/// dollar-quote tag, which it matches byte for byte, and no ASCII byte occurs
/// inside a multi-byte UTF-8 sequence, so a line is scanned off its raw bytes
/// with no `String` per line (`docs/design/decisions.md`, "D33").
///
/// What follows a statement's `;` on its line is the next statement's, as
/// psql reads it: its parentheses are counted from zero, and a `;` among them
/// is that statement's end, which a line-at-a-time caller learns from no
/// call — each line answers with its first.
#[derive(Debug, Clone)]
pub(crate) struct StatementScan {
    lexer: Lexer,
    /// Parentheses open in the statement's code. A `)` with none open closes
    /// nothing, as psql's does not.
    depth: u32,
    /// A non-empty line has been fed since the statement began, so that
    /// [`is_empty`](Self::is_empty) answers whether a fresh statement starts
    /// at the next line.
    fed: bool,
    /// The last line fed held the statement's `;`.
    ended: bool,
}

/// What one line fed to a [`StatementScan`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fed {
    /// What the lexer found of the line.
    pub lex: LineLex,
    /// The offset into the line of the `;` ending the statement, if the line
    /// holds it: the first outside every region at no parenthesis's depth.
    pub semicolon: Option<usize>,
}

impl StatementScan {
    /// A scan at a statement's start, under the dump's
    /// `standard_conforming_strings` (I50).
    pub(crate) const fn new(standard_strings: bool) -> Self {
        Self {
            lexer: Lexer::with_standard_strings(standard_strings),
            depth: 0,
            fed: false,
            ended: false,
        }
    }

    /// Start a fresh statement between tokens, under the same setting.
    pub(crate) fn reset(&mut self) {
        *self = Self::new(self.lexer.standard_strings());
    }

    /// End the statement in flight without its `;`, where a caller's
    /// fallback closes one its producer left unterminated: its parentheses
    /// are forgotten, and where the lexer stands is kept.
    pub(crate) fn abandon(&mut self) {
        self.depth = 0;
        self.fed = false;
        self.ended = false;
    }

    /// Nothing has been fed since the statement began but empty lines — a
    /// fresh statement starts at the next line.
    pub(crate) fn is_empty(&self) -> bool {
        !self.fed
    }

    /// The last line fed held the statement's `;`.
    pub(crate) fn complete(&self) -> bool {
        self.ended
    }

    /// Where the lexer stands after the lines fed.
    pub(crate) fn region(&self) -> &Region {
        self.lexer.region()
    }

    /// Whether the lines so far end inside a literal, a quoted identifier, a
    /// `/* */` comment or a dollar-quoted body — the one case where a line
    /// that *looks* like a fresh boundary (starts with `--`, in
    /// [`crate::map`]'s case) is really that region's content.
    pub(crate) fn in_quote(&self) -> bool {
        *self.lexer.region() != Region::Code
    }

    pub(crate) fn standard_strings(&self) -> bool {
        self.lexer.standard_strings()
    }

    /// A `SET standard_conforming_strings` took effect.
    pub(crate) fn set_standard_strings(&mut self, on: bool) {
        self.lexer.set_standard_strings(on);
    }

    /// Feed one more physical line, its newline stripped.
    pub(crate) fn feed_line(&mut self, line: &[u8]) -> Fed {
        self.feed_line_boundaries(line, &mut ())
    }

    /// Feed one more line as [`feed_line`](Self::feed_line) does, telling
    /// `found` where each region opens and closes in it.
    pub(crate) fn feed_line_boundaries(&mut self, line: &[u8], found: &mut impl Boundaries) -> Fed {
        if self.ended {
            self.fed = false;
            self.ended = false;
        }
        self.fed |= !line.is_empty();
        let depth = &mut self.depth;
        let mut semicolon = None;
        // Deficiency register: `deficiency: KD9` — an `INSERT` run costs an
        // order of magnitude more than a `COPY` scan warm, and the device is
        // what decides whether a reader meets it (`measurements.md`,
        // `scan-throughput-warm` and `scan-throughput-nvme`). Three cuts
        // against the remainder are known. No `INSERT` statement `pg_dump`
        // writes holds a `;` in code inside its parentheses, so a run-only
        // scan would skip this count; `insert_run_line` (`map.rs`) feeds the
        // `INSERT INTO <table>` prefix
        // it has just matched, whose lexing is provably a run of code, so
        // those bytes are crossed twice; and `CopyScanner` has already lexed
        // every line of a run by these rules and says where each statement
        // ends (`Line::ends_statement`), which the run's own scan finds again.
        // **(b) owned by P8**, whose row reader is the caller that can say the
        // count is dead weight; it is not a licence to drop `depth`, which
        // every other statement's end reads.
        let lex = self.lexer.line_observed(
            line,
            |code, at| {
                for k in memchr::memchr3_iter(b'(', b')', b';', code) {
                    match code[k] {
                        b'(' => *depth += 1,
                        b')' => *depth = depth.saturating_sub(1),
                        // What follows is the next statement's, its
                        // parentheses counted from zero.
                        //
                        // deficiency: KD187 — from v14 psql also holds a `;`
                        // inside a `CREATE FUNCTION` or `CREATE PROCEDURE`'s
                        // `BEGIN ATOMIC … END` body to end nothing
                        // (`psqlscan.l`, `begin_depth`), and `pg_dump` writes
                        // such a body a statement a line, each ending in `;`
                        // (`ruleutils.c`, `print_function_sqlbody`). Here
                        // each ends the statement, so the map closes the
                        // function's span at its body's first statement and
                        // the rest of it are spans of their own, `Unparsed`
                        // but for a body line opening `INSERT INTO` at its
                        // first byte, which opens a run; `pg_dump` writes
                        // one a space in (`get_insert_query_def`).
                        _ if *depth == 0 => {
                            semicolon.get_or_insert(at + k);
                        }
                        _ => {}
                    }
                }
            },
            found,
        );
        if semicolon.is_some() {
            self.ended = true;
        }
        Fed { lex, semicolon }
    }
}

#[cfg(test)]
mod tests;
