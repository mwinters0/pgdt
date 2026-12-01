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
//! more than the statement's head or the tuple a line stands in. Positions are the caller's: each
//! tuple's `(` and `)`, each field's token, the `;`.
//!
//! **Which statements are read** is the literal rule applied to a statement
//! (`docs/design/roadmap.md`, "A literal is guaranteed in `*_out`'s form and
//! never read past `*_in`'s"):
//!
//! ```text
//! INSERT INTO <table> [(<columns>)] [OVERRIDING SYSTEM VALUE] VALUES (…), …
//! [ON CONFLICT DO NOTHING]; INSERT INTO <table> DEFAULT VALUES [ON CONFLICT DO
//! NOTHING];
//! ```
//!
//! each value a constant — `NULL`, `DEFAULT`, `true`, `false`, a number, or a
//! string in any of the server's spellings. Anything else is a [`Refusal`]
//! naming the [`Construct`]: past what the reader takes, or refused by the
//! server too.
//!
//! [`transcode()`] writes a tuple's fields as `COPY` writes them: a string's
//! value escaped as `COPY TO` escapes it, `NULL` as `\N`, a boolean as `t` or
//! `f`, and a bare number or a bit-string constant as the constant the
//! server makes of it, assigned to its column as its [`BareNumber`] or
//! [`BitString`] class says ([`number`]). The type's input function reads
//! each, as it reads a `COPY` field.
//!
//! [`StatementScan`] says where a statement ends, psql's `;`, for the
//! scanner; the reader ends a run's statement by the same rule over the
//! tokens it cuts, its own scan lexing alone (`docs/design/decisions.md`,
//! "D172").
//!
//! [`RunColumns`] settles which columns a run lists and where each
//! statement's positions go in its row, so its rows are written in the
//! run's column order, as a `COPY` block of the table would hold them.
//!
//! [`BareNumber`]: pgdt_core::internal::BareNumber
//! [`BitString`]: pgdt_core::internal::BitString

use std::ops::Range;

mod columns;
mod number;
mod read;
mod statement;
mod transcode;

pub use columns::DeclaredColumn;
pub(crate) use columns::{Layout, RunColumns, listed};
pub(crate) use pgdt_model::Construct;
#[cfg(test)]
pub(crate) use read::Statement;
pub(crate) use read::{InsertReader, Stop, Tuples, Within};
pub(crate) use statement::StatementScan;
pub(crate) use transcode::transcode;

/// **Where a tuple's row is written**: a run's buffer while its rows fit
/// their chunk, and past it a mapping of its own, which grows keeping nothing
/// it outgrew (`docs/design/decisions.md`, "D187"). The transcoder appends
/// and reads back what it wrote, nothing else.
pub(crate) trait RowOut {
    /// **Whether it keeps a row**: `false` for a sink only checking what
    /// refuses one ([`Checking`]), for which the transcoder skips each
    /// standard and dollar-quoted string and writes no bit string's digits.
    const KEEPS: bool = true;

    /// Append one byte.
    fn push(&mut self, byte: u8);
    /// Append `bytes`.
    fn extend_from_slice(&mut self, bytes: &[u8]);
    /// Every byte written so far.
    fn written(&self) -> &[u8];

    /// Append each of `bytes`.
    fn extend_bytes(&mut self, bytes: impl IntoIterator<Item = u8>) {
        bytes.into_iter().for_each(|byte| self.push(byte));
    }

    /// How many bytes are written.
    fn len(&self) -> usize {
        self.written().len()
    }

    /// Mark where a value the transcoder reads back begins, the mark
    /// [`since`](Self::since) is then asked from.
    fn mark(&mut self) -> usize {
        self.len()
    }

    /// The bytes written since `mark`, for the transcoder to read
    /// back — `None` from a sink keeping none ([`Sizing`]).
    fn since(&self, mark: usize) -> Option<&[u8]> {
        Some(&self.written()[mark..])
    }
}

/// **A sink checking what refuses a row, keeping no row whole**: a tuple
/// checked rather than written, its reader reading no row
/// (`docs/design/decisions.md`, "D193"). The transcoder skips each standard
/// and dollar-quoted string and writes no bit string's digits; of the rest it
/// keeps what is written from the last escape string's
/// [`mark`](RowOut::mark) to the tuple's end, which it reads back, and is one
/// tuple's.
#[derive(Debug, Default)]
pub(crate) struct Checking {
    /// What was written since the last mark, none before the first.
    value: Vec<u8>,
    marked: bool,
}

impl RowOut for Checking {
    const KEEPS: bool = false;

    fn push(&mut self, byte: u8) {
        if self.marked {
            self.value.push(byte);
        }
    }

    fn extend_from_slice(&mut self, bytes: &[u8]) {
        if self.marked {
            self.value.extend_from_slice(bytes);
        }
    }

    /// What was written since the last mark.
    fn written(&self) -> &[u8] {
        &self.value
    }

    fn mark(&mut self) -> usize {
        self.value.clear();
        self.marked = true;
        0
    }
}

/// **A sink counting what a row would be written as**, keeping none of it:
/// a tuple's row sized before it is written, so its excess is drawn first
/// (`docs/design/decisions.md`, "D189"). It reads nothing back, so a value
/// the transcoder verifies once written is sized unverified, a row refused
/// only once written sized as it would have been.
#[derive(Debug, Default)]
pub(crate) struct Sizing {
    len: usize,
}

impl RowOut for Sizing {
    fn push(&mut self, _: u8) {
        self.len += 1;
    }

    fn extend_from_slice(&mut self, bytes: &[u8]) {
        self.len += bytes.len();
    }

    /// None: it keeps no byte ([`since`](RowOut::since)).
    fn written(&self) -> &[u8] {
        &[]
    }

    fn extend_bytes(&mut self, bytes: impl IntoIterator<Item = u8>) {
        self.len += bytes.into_iter().count();
    }

    fn len(&self) -> usize {
        self.len
    }

    fn since(&self, _: usize) -> Option<&[u8]> {
        None
    }
}

impl RowOut for Vec<u8> {
    fn push(&mut self, byte: u8) {
        Vec::push(self, byte);
    }

    fn extend_from_slice(&mut self, bytes: &[u8]) {
        Vec::extend_from_slice(self, bytes);
    }

    fn written(&self) -> &[u8] {
        self
    }

    fn extend_bytes(&mut self, bytes: impl IntoIterator<Item = u8>) {
        self.extend(bytes);
    }

    fn len(&self) -> usize {
        Vec::len(self)
    }
}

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

    /// **Whether its row may pass [`RUN_ROW_FACTOR`] times it**, by the forms
    /// its lexer met: an `X''` string, a bare number with an exponent, or,
    /// where `signed_oid` — its run's columns hold an object-identifier class
    /// — a negative bare number. The only tuples sized before their
    /// row is written (`docs/design/decisions.md`, "D189").
    ///
    /// [`RUN_ROW_FACTOR`]: crate::scan::RUN_ROW_FACTOR
    pub fn may_pass_its_bound(&self, signed_oid: bool) -> bool {
        self.fields.iter().any(|field| match field.value {
            Value::Text { kind: Text::Hex, .. } => true,
            Value::Number => {
                let token = self.bytes(field.span.clone());
                token.iter().any(|b| matches!(b, b'e' | b'E'))
                    || (signed_oid && token.first() == Some(&b'-'))
            }
            _ => false,
        })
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

/// A statement, or a tuple of one, this reader does not take as written, and
/// the position of the token that says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub construct: Construct,
    pub at: usize,
}

#[cfg(test)]
pub(crate) mod tests;
