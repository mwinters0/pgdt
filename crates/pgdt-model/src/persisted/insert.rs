//! What a mapping pass finds of an `INSERT` run's statements, as the cache
//! persists it on the run's record: its first a read cannot take as written
//! and what refused it, each by the line it begins on
//! (`docs/design/decisions.md`, "D177"), and the tuples a reader resumes it
//! at ("D181"). Which statements are read is `pgdt_dump`'s `insert` module's.

use serde::{Deserialize, Serialize};

/// **A statement of an `INSERT` run a read cannot take as written**, past
/// what it takes or refused by the server too, and a parse goes on past it
/// (`docs/design/roadmap-P8-inserts.md`, "Which statements are read").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadStatement {
    /// The line it begins on.
    pub line: StatementLine,
    /// What refused it, at the first token that did.
    pub construct: Construct,
}

/// **The line a statement of an `INSERT` run begins on**, by where it starts
/// and its number, so a read refusing there names the line psql would with
/// nothing read back from the dump (`docs/design/decisions.md`, "D177").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatementLine {
    /// Where the line starts, relative to the block's first data byte.
    pub offset: u64,
    /// The LFs between the block's first data byte and `offset`: its line is
    /// the block's address's that many after
    /// ([`crate::BlockAddress::line`], [`crate::FileLine::after`]).
    pub lines: u64,
}

/// **A tuple of an `INSERT` run a reader resumes the run at**, and what a
/// resume there needs that the run's block does not hold
/// (`docs/design/decisions.md`, "D181"): its place in the file, the run and
/// its statement, and the statement's head, which lays its values out in the
/// run's columns. Every offset is relative to the block's first data byte, as
/// the record's are. A run's block lists the columns, its tag the
/// `standard_conforming_strings` the values are read under (D179), and its
/// address the line its data begins on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCheckpoint {
    /// Where the tuple's `(` is, or, for `DEFAULT VALUES`, whose one tuple
    /// is in its head, where its statement begins: `statement`.
    pub offset: u64,
    /// The LFs between the block's first data byte and `offset`: its line is
    /// the block's address's that many after
    /// ([`crate::BlockAddress::line`], [`crate::FileLine::after`]).
    pub lines: u64,
    /// The tuple's index in the run: how many rows precede it.
    pub row: u64,
    /// Where the statement holding it begins, whitespace and comments ahead
    /// of it included, as its reader began it.
    pub statement: u64,
    /// The statement's bytes from `statement` through its `VALUES`: what a
    /// resume reads first, so its later tuples are laid out as its first
    /// was, the tuples between skipped — none for `DEFAULT VALUES`, a resume
    /// there starting between statements.
    pub head: u64,
    /// The tuples of its statement before it.
    pub place: u64,
}

/// **What makes an `INSERT` statement's rows other than a reader takes them**
/// — a token past the literal rule's ceiling, a value whose meaning is the
/// restoring server's, or one the server refuses
/// (`docs/design/roadmap-P8-inserts.md`, "Which statements are read").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Construct {
    /// `WITH … INSERT`.
    With,
    /// A source but `VALUES` or `DEFAULT VALUES`: `INSERT … SELECT`, a
    /// `VALUES` list ordered or limited.
    Select,
    /// `OVERRIDING USER VALUE`, under which the restoring server replaces
    /// an identity column's values.
    OverridingUserValue,
    /// `ON CONFLICT` but bare `DO NOTHING`.
    OnConflict,
    /// `RETURNING`.
    Returning,
    /// `::`, `CAST(…)`, or a typed literal, `date '…'`.
    Cast,
    /// A function call.
    FunctionCall,
    /// An operator applied to a value.
    Operator,
    /// Any other expression in a value's place: an array constructor, a
    /// parenthesised value, a column reference, `COLLATE`.
    Expression,
    /// `DEFAULT` in a field a caller reads, whose value is the restoring
    /// server's.
    Default,
    /// A bare number in a column whose value from it is the restoring
    /// server's — `money`'s, scaled by its locale — or of a type this build
    /// cannot say a cast reaches.
    Assignment,
    /// A constant this reader does not read, or the server's lexer refuses:
    /// a non-decimal integer, a misplaced `_`, an escape no major reads,
    /// `U&''` under `standard_conforming_strings = off`.
    Literal,
    /// An escape string's `\v`, whose meaning is the restoring server's
    /// major's (I97): read under a floor of 17, so recorded apart from an
    /// unread statement
    /// ([`crate::BlockRecord::vertical_tab_statement`]).
    VerticalTab,
    /// A column list or a width its table's DDL does not hold — a column it
    /// does not declare, one named twice, more values than it has columns —
    /// or columns other than its run's first statement's, a value where a
    /// run with no DDL first held `DEFAULT` among them.
    Columns,
    /// A value but `DEFAULT` in a generated column's place, which the server
    /// refuses whatever the statement overrides.
    Generated,
    /// Anything else no server reads as an `INSERT`: a token out of place,
    /// `VALUES` lists of different lengths.
    Syntax,
}

impl Construct {
    /// **What it is, in a refusal's words**: the clause a read refusing a
    /// statement for it names.
    pub fn describe(self) -> &'static str {
        match self {
            Self::With => "`WITH … INSERT`",
            Self::Select => "a source other than `VALUES` or `DEFAULT VALUES`",
            Self::OverridingUserValue => {
                "`OVERRIDING USER VALUE`, under which the restoring server replaces an identity column's values"
            }
            Self::OnConflict => "an `ON CONFLICT` clause other than a bare `DO NOTHING`",
            Self::Returning => "`RETURNING`",
            Self::Cast => "a cast or a typed literal",
            Self::FunctionCall => "a function call",
            Self::Operator => "an operator applied to a value",
            Self::Expression => "an expression in a value's place",
            Self::Default => {
                "`DEFAULT` in a column the run lists, whose value is the restoring server's"
            }
            Self::Assignment => {
                "a bare number whose value in its column is the restoring server's, or of a type no known cast reaches"
            }
            Self::Literal => "a constant this build does not read",
            Self::VerticalTab => {
                "an escape string's `\\v`, which PostgreSQL 17 reads as a vertical tab and 13 to 16 as `v`"
            }
            Self::Columns => {
                "a column list or a width its table's DDL, or its run's first statement, does not hold"
            }
            Self::Generated => "a value in a generated column's place",
            Self::Syntax => "something no server reads as an `INSERT`",
        }
    }
}
