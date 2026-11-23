//! The `INSERT` syntax: an `INSERT` statement's table, columns and tuples
//! read off a caller-owned slice, and each tuple transcoded to one `COPY`-text
//! row, so everything that reads a `COPY` block's rows reads a run's
//! unchanged (`docs/design/roadmap-P8-inserts.md`, "How a tuple reaches the
//! pipeline").
//!
//! [`InsertReader`] reads one statement at a time, line by line as every
//! reader of SQL here does, its regions — literals, quoted identifiers,
//! comments, dollar-quoted bodies — the [`crate::lex`] lexer's, so a value
//! ends where the scanner's regions say it can. A line is read where it is
//! handed, what it leaves open carried to the next, so its caller holds no
//! more than the tuple a line stands in. Positions are the caller's: each
//! tuple's `(` and `)`, each field's token, the `;`.
//!
//! **Which statements are read** is the literal rule applied to a statement
//! (`docs/design/roadmap.md`, "A literal is guaranteed in `*_out`'s form and
//! never read past `*_in`'s"):
//!
//! ```text
//! INSERT INTO <table> [(<columns>)] [OVERRIDING SYSTEM VALUE] VALUES (…), … [ON CONFLICT DO NOTHING];
//! INSERT INTO <table> DEFAULT VALUES;
//! ```
//!
//! each value a constant — `NULL`, `DEFAULT`, `true`, `false`, a number, or a
//! string in any of the server's spellings. Anything else is a [`Refusal`]
//! naming the [`Construct`]: our shortfall, never the dump's fault.
//!
//! [`transcode()`] writes a tuple's fields as `COPY` writes them: a string's
//! value escaped as `COPY TO` escapes it, `NULL` as `\N`, a boolean as `t` or
//! `f`, a bit string as its digits, and a bare number as the constant the
//! server makes of it, assigned to its column as its [`BareNumber`] class
//! says ([`number`]). The type's input function reads each, as it reads a
//! `COPY` field.
//!
//! [`StatementScan`] says where a statement ends, psql's `;`, for the reader,
//! the scanner and the run it reads alike (`docs/design/decisions.md`,
//! "D172").
//!
//! [`RunColumns`] settles which columns a run lists and where each
//! statement's positions go in its row, so its rows are written in the
//! run's column order, as a `COPY` block of the table would hold them.
//!
//! [`BareNumber`]: pgdt_core::internal::BareNumber

use std::ops::Range;

mod columns;
mod number;
mod read;
mod statement;
mod transcode;

pub use columns::DeclaredColumn;
pub(crate) use columns::{Layout, RunColumns, listed};
#[cfg(test)]
pub(crate) use read::Statement;
pub(crate) use read::{InsertReader, Tuples};
pub(crate) use statement::StatementScan;
pub(crate) use transcode::transcode;

/// What a statement says before its rows: the table it names and the columns
/// it lists, as a `COPY` header says them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    /// The schema qualifier, if the statement named one.
    pub schema: Option<String>,
    /// The table, unquoted and case-folded as the server reads it.
    pub table: String,
    /// The columns named, in order; empty where it names none, as under
    /// `--inserts`.
    pub columns: Vec<String>,
}

impl Header {
    /// The table as the DDL's keys spell it: `schema.table`, or the table
    /// alone where the statement names no schema, as
    /// [`pgdt_core::BlockHeader::qualified_name`] spells a block's.
    #[cfg(test)]
    pub fn qualified_name(&self) -> String {
        match &self.schema {
            Some(schema) => format!("{schema}.{}", self.table),
            None => self.table.clone(),
        }
    }
}

/// One tuple of a statement, as the slice spells it: a `VALUES` list's
/// `( … )`, or the field-less row `DEFAULT VALUES` inserts. Every position
/// in it is its reader's caller's ([`InsertReader`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tuple<'r> {
    /// The position of its `(`, or of `DEFAULT VALUES`'s `DEFAULT`.
    pub start: usize,
    /// Just past its `)`, or past `VALUES`.
    pub end: usize,
    pub fields: &'r [Field],
    /// The content ranges each [`Value::Text`] field's `pieces` indexes.
    pieces: &'r [Range<usize>],
    /// What holds the tuple's bytes, its first byte at position `base`.
    src: &'r [u8],
    base: usize,
}

impl<'r> Tuple<'r> {
    /// The tuple's bytes at positions `range`.
    pub fn bytes(&self, range: Range<usize>) -> &'r [u8] {
        &self.src[range.start - self.base..range.end - self.base]
    }
}

/// One value of a tuple.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    /// Its token's bytes, a sign and a literal's prefix included.
    pub span: Range<usize>,
    pub value: Value,
}

/// What a field's token is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Null,
    /// `DEFAULT`, which `pg_dump` writes in a generated column's place under
    /// `--inserts`.
    Default,
    Bool(bool),
    /// A number, read off its span.
    Number,
    /// A string constant: its spelling, the [`Tuple`]'s content ranges it
    /// spans — more than one where it is continued across lines — and the
    /// escape character `UESCAPE` gave a `U&''` string.
    Text {
        kind: Text,
        pieces: Range<usize>,
        escape: u8,
    },
}

/// A string constant's spelling, which decides how its content reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Text {
    /// `'…'` under `standard_conforming_strings = on`: `''` is a quote.
    Standard,
    /// `E'…'`, or `'…'` under `off`: a backslash escapes.
    Escape,
    /// `U&'…'`: Unicode escapes after the escape character.
    Unicode,
    /// `B'…'`: binary digits.
    Bits,
    /// `X'…'`: hexadecimal digits, each four bits.
    Hex,
    /// `$tag$…$tag$`: verbatim.
    Dollar,
}

/// A statement this reader does not read, and the position of the token that
/// says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub construct: Construct,
    pub at: usize,
}

/// What made a statement unreadable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Construct {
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
    /// a non-decimal integer, a misplaced `_`, an escape whose meaning
    /// differs by major or that no major reads, `U&''` under
    /// `standard_conforming_strings = off`.
    Literal,
    /// A column list or a width its table's DDL does not hold — a column it
    /// does not declare, one named twice, more values than it has columns —
    /// or columns other than its run's first statement's
    /// ([`RunColumns`]), a value where a run with no DDL first held
    /// `DEFAULT` among them.
    Columns,
    /// A value but `DEFAULT` in a generated column's place, which the server
    /// refuses whatever the statement overrides.
    Generated,
    /// Anything else no server reads as an `INSERT`: a token out of place,
    /// `VALUES` lists of different lengths.
    Syntax,
}

#[cfg(test)]
mod tests;
