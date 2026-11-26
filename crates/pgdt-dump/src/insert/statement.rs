//! Where a statement ends: psql's `;`, the first outside every region and
//! every parenthesis, found a line at a time over the [`crate::lex`] lexer,
//! so the scanner and the tuple reader end a statement by one rule (I96).

use crate::lex::{Boundaries, Lexer, LineLex, Region, is_space};

/// An incremental scan of SQL lines for where each statement ends: the
/// lexer's state, which [`crate::scan::Scanner`] carries across the file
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
    /// The statement in flight holds a token: code other than whitespace has
    /// been fed since the last statement ended or was abandoned. psql
    /// collects nothing ahead of a statement's first token, whitespace and
    /// `--` comments dropped (I96), so where this is false no statement is
    /// in flight, but for `KD199`'s.
    // deficiency: KD199 — only the lexer's code runs set this, so a statement
    // whose first token is a quoted literal or identifier, a dollar-quoted
    // body or a `$1`, or which opens with a `/* */` comment, is not in flight
    // until code follows, where psql's buffer holds it from that first byte:
    // an `INSERT INTO` line after `'abc'` opens a run where psql sends one
    // statement the server refuses. No `pg_dump` writes one. **(c)
    // unowned**; promoted by a hand-written dump reaching a user with one.
    begun: bool,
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
        Self { lexer: Lexer::with_standard_strings(standard_strings), depth: 0, begun: false }
    }

    /// Start a fresh statement between tokens, under the same setting.
    pub(crate) fn reset(&mut self) {
        *self = Self::new(self.lexer.standard_strings());
    }

    /// **Stand as at a tuple's `(`**, the lines fed having moved past it: a
    /// statement in flight between tokens, outside every region and every
    /// parenthesis, no literal to continue — where a reader stopped at a
    /// tuple reads it again from ([`super::InsertReader::stopped`]).
    pub(crate) fn at_tuple(&mut self) {
        *self = Self { begun: true, ..Self::new(self.lexer.standard_strings()) };
    }

    /// End the statement in flight without its `;`, where a caller's
    /// fallback closes one its producer left unterminated: its parentheses
    /// are forgotten, and where the lexer stands is kept.
    pub(crate) fn abandon(&mut self) {
        self.depth = 0;
        self.begun = false;
    }

    /// Whether a statement is in flight: a token has been fed since the last
    /// `;` or [`abandon`](Self::abandon). Where none is, the next token a
    /// line holds begins one.
    pub(crate) fn in_flight(&self) -> bool {
        self.begun
    }

    /// Where the lexer stands after the lines fed.
    pub(crate) fn region(&self) -> &Region {
        self.lexer.region()
    }

    /// Whether the lines so far end inside a literal, a quoted identifier, a
    /// `/* */` comment or a dollar-quoted body — the one case where a line
    /// that *looks* like a fresh boundary (opens with `--`, a `COPY` header)
    /// is really that region's content.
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
        let (depth, begun) = (&mut self.depth, &mut self.begun);
        let mut semicolon = None;
        // Deficiency register: `deficiency: KD9` — an `INSERT` run costs an
        // order of magnitude more than a `COPY` scan warm, and the device is
        // what decides whether a reader meets it (`measurements.md`,
        // `scan-throughput-warm` and `scan-throughput-nvme`). Three cuts
        // against the remainder are known. No `INSERT` statement `pg_dump`
        // writes holds a `;` in code inside its parentheses, and the tuple
        // reader's grammar reads each tuple's own, so a run's scan would skip
        // this count; and each statement's layout in the run's columns is
        // settled afresh at its first tuple (`scan/run.rs`,
        // `Founding::settle`), its header and targets cloned and their names
        // matched, where a statement whose header and width are the one
        // before's could keep the layout that one settled, a refused layout
        // marking its statement unread at either level; and every tuple's
        // row is written as the reader closes it (`scan/run.rs`, `Written`),
        // in a pass at the metadata level too, which reads none, where a say
        // from the reader as `ChunkEvents::stream_rows` gives would skip it.
        // **(b) owned by P8**,
        // whose row reader is the caller that can say the count is dead
        // weight; it is not a licence to drop `depth`, which every other
        // statement's end reads.
        let lex = self.lexer.line_observed(
            line,
            |code, at| {
                // The code after the last `;` here, which a statement in
                // flight past it holds.
                let mut after = 0;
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
                            *begun = false;
                            after = k + 1;
                        }
                        _ => {}
                    }
                }
                *begun |= code[after..].iter().any(|&b| !is_space(b));
            },
            found,
        );
        Fed { lex, semicolon }
    }
}

#[cfg(test)]
mod tests;
