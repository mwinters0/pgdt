//! What a mapping pass finds of an `INSERT` run's statements, as the cache
//! persists it on the run's record: its first a read cannot take as written,
//! and what refused it (`docs/design/decisions.md`, "D177"). Which statements
//! are read is `pgdt_dump`'s `insert` module's.

use serde::{Deserialize, Serialize};

/// **A statement of an `INSERT` run a read cannot take as written**: our
/// shortfall, never the dump's fault, so a parse goes on past it
/// (`docs/design/roadmap-P8-inserts.md`, "Which statements are read").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadStatement {
    /// Where the line it begins on starts, relative to the block's first
    /// data byte.
    pub line: u64,
    /// What refused it, at the first token that did.
    pub construct: Construct,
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
