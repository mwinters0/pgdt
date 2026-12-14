//! A statement that declares or amends what the schema holds, parsed, as the
//! cache persists it in the span it lies in: what `pgdt_dump`'s grammar reads
//! one as and its schema fold folds, wherever a dump states it. The words are
//! the statement's own (`docs/design/decisions.md`, "D74"); what they declare
//! is `super::catalog`'s.

use serde::{Deserialize, Serialize};

use super::catalog::{CollationDef, DatabaseCollation, TableDef, TableReference, TypeKind};

/// **A parsed statement the schema is folded from**, apart from what tiles a
/// file ([`SpanBody`](crate::SpanBody)), which holds one as a kind of span
/// (`docs/design/decisions.md`, "D300"). `pgdt_dump::dump_metadata_from_spans`
/// folds those before a database's first data into its
/// [`DatabaseMetadata`](crate::DatabaseMetadata), the `CREATE DATABASE` a plain
/// dump writes ahead of the `\connect` opening the database among them; one after
/// that data is a span of the map alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaStatement {
    /// A `CREATE DATABASE`, which a plain dump holds under `--create` and a
    /// `pg_dumpall` writes for each database it creates (I32): read for the
    /// collation and the encoding it gives the database, each `None` where its
    /// options name none, a collation's where they name a provider this build does
    /// not know.
    Database {
        name: String,
        collation: Option<DatabaseCollation>,
        encoding: Option<String>,
    },
    Table {
        name: String,
        definition: TableDef,
    },
    TypeDef {
        name: String,
        kind: TypeKind,
    },
    Extension {
        name: String,
        schema: Option<String>,
    },
    /// A `CREATE COLLATION` — read because `texteq` on a column of a
    /// non-deterministic collation is not a byte comparison, and this
    /// statement is the only place a plain dump says a collation is one
    /// (I42).
    Collation {
        collation: CollationDef,
    },
    /// A `--binary-upgrade` dump's `ALTER TYPE <name> ADD VALUE '<label>';`
    /// (I6), or a hand-written one placing the label `BEFORE` or `AFTER`
    /// another, folded into the [`TypeDef`](Self::TypeDef) it targets.
    /// `placement` is `None` for the label appended, which is all `pg_dump`
    /// writes.
    AlterTypeAddValue {
        type_name: String,
        label: String,
        placement: Option<LabelPlacement>,
    },
    /// A `--binary-upgrade` dump's `ALTER TYPE <name> DROP ATTRIBUTE
    /// <attr>;`, dropping a composite's placeholder for an attribute the type
    /// has dropped: the fold removes the field from the
    /// [`TypeDef`](Self::TypeDef) it targets.
    AlterTypeDropAttribute {
        type_name: String,
        attribute: String,
    },
    /// An `ALTER TYPE` that could change an enum's labels and that
    /// `pgdt_dump::ddl` does not read — `RENAME VALUE`, `ADD VALUE IF NOT
    /// EXISTS`, a label no plain `'…'` literal spells — naming the type it
    /// alters, or `None` where it names none this grammar reads. No `pg_dump`
    /// writes one; the fold marks the labels it may have changed inexact.
    EnumLabelsUnread {
        type_name: Option<String>,
    },
    /// An `ALTER TABLE` adding to a table what
    /// `pgdt_dump`'s `ddl::table::parse_alter_table_reference` reads — a
    /// `--binary-upgrade` dump's `INHERIT <parent>`, `OF <type>` or `ADD
    /// CONSTRAINT … CHECK`, a pre-v18 `SET NOT NULL`, an `ATTACH PARTITION`,
    /// whose `table` is the partition it attaches — folded into the
    /// [`Table`](Self::Table) it targets.
    AlterTableReference {
        table: String,
        reference: TableReference,
    },
}

/// Where an `ALTER TYPE … ADD VALUE` places its label: `BEFORE` or `AFTER`
/// the existing label named, which the server places it beside in the type's
/// sort order. No `pg_dump` writes one; a hand-written dump can.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LabelPlacement {
    Before(String),
    After(String),
}
