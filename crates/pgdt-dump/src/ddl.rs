//! The statement grammar: `CREATE TABLE`/`TYPE`/`DOMAIN`/`EXTENSION`/
//! `COLLATION`/`DATABASE`, the `ALTER` statements amending them, `\connect`, and the
//! roles and tablespaces a statement references, read from any complete
//! statement the map builder closes, before the data or after it
//! (`docs/design/decisions.md`, "D36"). Tables are [`table`], a column's
//! grammar, which a table's list, a composite's fields and a domain's tail
//! share, [`column`], a database's [`database`], the other declarations [`types`], the references
//! [`refs`], the derived view [`metadata`], and the syntax they all read a
//! statement by, [`syntax`].
//!
//! **This module owns the DDL grammar, not a second pass over the file.**
//! [`classify`] turns a complete statement into a
//! [`pgdt_model::SchemaStatement`], which the map builder calls while it builds
//! the full file map in its one pass over the scanner's events, or an
//! archive's table of contents. [`pgdt_model::DumpMetadata`] is then a fold of
//! those statements ([`dump_metadata_from_spans`] over a plain dump's spans) — a
//! derived view, computed once, never a second
//! line-by-line scan (`docs/design/decisions.md`, "D34").
//!
//! It stores what the dump said, never what we concluded: declared types are
//! kept as the words written (`character varying(16)`, not a parsed
//! `(base, typmod)` pair), the model being unable to hold a codec conclusion
//! (`docs/design/decisions.md`, "D74"). Resolving those strings into Arrow
//! types is `pgdt_codec::pgtype`'s job.
//!
//! [`extract_statement_cross_refs`] is a second, independent kind
//! of statement scan this module owns: unlike [`classify`], it
//! doesn't try to parse a statement — it just pulls out whatever
//! role/tablespace references the statements
//! `crate::map::Builder::push_statement_span` feeds it hold — every one,
//! before [`classify`] reads it — by markers [`classify`] does not keep
//! (`OWNER TO`, `GRANT`/`REVOKE`/`ALTER DEFAULT PRIVILEGES FOR ROLE`, `SET
//! default_tablespace`).

mod column;
mod database;
mod metadata;
mod refs;
mod syntax;
mod table;
mod types;

use self::database::{CreateDatabase, parse_create_database};
pub use self::metadata::{Invocations, dump_metadata_from_spans};
pub(crate) use self::metadata::{Stated, fold_schema};
pub(crate) use self::refs::{extract_statement_cross_refs, insert_role, insert_tablespace};
pub(crate) use self::syntax::parse_qualified_parts;
use self::table::{parse_alter_table_reference, parse_create_table};
use self::types::{
    alter_type_labels_unread, parse_alter_type_add_value_body,
    parse_alter_type_drop_attribute_body, parse_create_collation, parse_create_domain,
    parse_create_extension, parse_create_type,
};
use crate::lex::strip_kw;
use pgdt_core::internal::Cursor;
use pgdt_model::{Extension, SchemaStatement, TypeDef};

/// Parse a complete statement (one the scanner ended) the schema is folded
/// from, `None` for anything this grammar does not read. The map builder has
/// already taken the framing statements out (`looks_like_framing_statement`),
/// which are the map's, not the grammar's.
///
/// Four `ALTER` statements declare nothing: each amends an already-declared
/// object rather than introducing one, so it is folded into it later — `ALTER
/// TYPE ADD VALUE`, `DROP ATTRIBUTE` and an `ALTER TYPE` whose labels this
/// grammar does not read by `fold_alter_type_add_value`,
/// `fold_alter_type_drop_attribute` and `fold_enum_labels_unread` in
/// [`metadata`]'s fold, an `ALTER TABLE` adding a
/// [`pgdt_model::TableReference`] by [`pgdt_model::TableDef`]. The rest are the
/// `CREATE` shapes introducing one ([`classify_create`]).
pub(crate) fn classify(stmt: &str) -> Option<SchemaStatement> {
    if let Some(rest) = strip_kw(stmt.trim_start(), "ALTER TYPE") {
        if let Some((type_name, label, placement)) = parse_alter_type_add_value_body(rest) {
            return Some(SchemaStatement::AlterTypeAddValue { type_name, label, placement });
        }
        if let Some((type_name, attribute)) = parse_alter_type_drop_attribute_body(rest) {
            return Some(SchemaStatement::AlterTypeDropAttribute { type_name, attribute });
        }
        if let Some(type_name) = alter_type_labels_unread(rest) {
            return Some(SchemaStatement::EnumLabelsUnread { type_name });
        }
    }
    if let Some((table, reference)) = parse_alter_table_reference(stmt) {
        return Some(SchemaStatement::AlterTableReference { table, reference });
    }
    classify_create(stmt)
}

/// Classify a complete statement as one of the five `CREATE` shapes this
/// grammar reads — a table, a type or domain, an extension, a collation, a database —
/// or `None` for anything else, the `ALTER` statements [`classify`] reads
/// before it included.
///
/// A table is any of the three `dumpTableSchema` writes as `CREATE %s%s %s`
/// (I54): a plain one, an `UNLOGGED` one and a `FOREIGN TABLE`, whose list
/// and `INHERITS` are a plain table's, its `SERVER` clause after them.
fn classify_create(stmt: &str) -> Option<SchemaStatement> {
    let trimmed = stmt.trim_start();
    if let Some(rest) = ["CREATE TABLE", "CREATE UNLOGGED TABLE", "CREATE FOREIGN TABLE"]
        .into_iter()
        .find_map(|kw| strip_kw(trimmed, kw))
    {
        return parse_create_table(rest)
            .map(|(name, definition)| SchemaStatement::Table { name, definition });
    }
    if let Some(rest) = strip_kw(trimmed, "CREATE TYPE") {
        return parse_create_type(rest)
            .map(|TypeDef { name, kind }| SchemaStatement::TypeDef { name, kind });
    }
    if let Some(rest) = strip_kw(trimmed, "CREATE DOMAIN") {
        return parse_create_domain(rest)
            .map(|TypeDef { name, kind }| SchemaStatement::TypeDef { name, kind });
    }
    if let Some(rest) = strip_kw(trimmed, "CREATE EXTENSION") {
        return parse_create_extension(rest)
            .map(|Extension { name, schema }| SchemaStatement::Extension { name, schema });
    }
    if let Some(rest) = strip_kw(trimmed, "CREATE COLLATION") {
        return parse_create_collation(rest)
            .map(|collation| SchemaStatement::Collation { collation });
    }
    if let Some(rest) = strip_kw(trimmed, "CREATE DATABASE") {
        return parse_create_database(rest).map(|CreateDatabase { name, collation, encoding }| {
            SchemaStatement::Database { name, collation, encoding }
        });
    }
    None
}

/// `\connect <name>` — a bare prefix check on a line the scanner already
/// holds, read by the map builder: tracking which database a `Block`
/// belongs to needs only the name a `\connect` yields, never a column type.
///
/// Both of `appendPsqlMetaConnect`'s forms (I55): the name as an identifier,
/// and for a name holding a byte outside `[A-Za-z0-9_.]`, `-reuse-previous=on`
/// and a connection string `dbname='<name>'` written as one.
pub(crate) fn parse_connect(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("\\connect ")?.trim();
    match rest.strip_prefix("-reuse-previous=on ") {
        Some(conninfo) => conninfo_dbname(&Cursor::new(conninfo.trim().as_bytes()).parse_ident()?),
        None => Cursor::new(rest.as_bytes()).parse_ident(),
    }
}

/// The name in a connection string that is `dbname='<name>'` and nothing
/// more, read as `appendConnStrVal` writes it: single-quoted, `\` escaping a
/// `'` or a `\`.
fn conninfo_dbname(conninfo: &str) -> Option<String> {
    let mut chars = conninfo.strip_prefix("dbname='")?.chars();
    let mut name = String::new();
    loop {
        match chars.next()? {
            '\\' => name.push(chars.next()?),
            '\'' => return chars.as_str().is_empty().then_some(name),
            c => name.push(c),
        }
    }
}

#[cfg(test)]
mod tests;
