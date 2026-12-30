//! [`DumpMetadata`] derived from a finished map's spans, never a second scan
//! (`docs/design/decisions.md`, "D34"): [`dump_metadata_from_spans`] settles
//! what a plain dump states of each database — its name, its versions, its
//! stretch of the file and where its first data lies — and [`fold_schema`]
//! folds the statements of one into its schema, up to a cut-off it is told.

use std::collections::HashMap;

use pgdt_model::internal::{DatabaseMetadataExt, TableDefExt};
use pgdt_model::{
    DatabaseMetadata, DumpMetadata, Extension, LabelPlacement, SchemaStatement, Span, SpanBody,
    TypeDef, TypeKind,
};

/// Build a [`DumpMetadata`] by walking already-classified [`pgdt_model::Span`]s
/// instead of raw lines — the derived view `docs/design/decisions.md`'s "D34"
/// calls for: multi-database segmenting on
/// [`pgdt_model::SpanBody::Connect`], version-header staging across that
/// boundary on [`pgdt_model::SpanBody::VersionHeader`], and each segment's
/// [`pgdt_model::SpanBody::Statement`]s folded by `fold_schema` up to its
/// first [`pgdt_model::SpanBody::Data`], which per I1 no declaration follows —
/// and with them the `CREATE DATABASE` making it, the last of its name ahead of
/// the `\connect` opening it (I58), which lies in the stretch before.
///
/// `spans` must come from a scan that stops at one of two safe boundaries:
/// end of file, or (per I1) the start of the current database's first `COPY`
/// block or `INSERT` run — `pgdt_fixtures::build_map` and `crate::preamble::scan_preamble`'s own
/// span builder both only ever produce spans this way. A span list with an
/// `Unscanned` tail cut off anywhere else (e.g. a cold query's pass,
/// `pgdt_query::Table::settle`, at its stop) would make the trailing database's `preamble_complete` a lie.
/// Nor may they be an archive's: no `\connect` there names its database, and its
/// first data span follows every post-data statement, so its schema is the one
/// its open folded (`docs/design/decisions.md`, "D303").
pub fn dump_metadata_from_spans<'a>(spans: impl IntoIterator<Item = &'a Span>) -> DumpMetadata {
    let spans: Vec<&Span> = spans.into_iter().collect();
    let mut seen_connect = false;
    let mut current = Segment::default();
    let mut databases = Vec::new();
    let mut pending_headers: (Option<String>, Option<String>) = (None, None);
    // Each database's latest `CREATE DATABASE` so far.
    let mut created: HashMap<&String, usize> = HashMap::new();

    for (at, span) in spans.iter().enumerate() {
        match &span.body {
            // I58: one `pg_dump` invocation `\connect`s only the database it
            // created, again after its `DATABASE PROPERTIES` entry and before
            // any data, so a `\connect` naming the current segment's database,
            // with no new invocation's header pair staged (I9) and no block
            // read, is that reconnect and continues the segment. Every other
            // one opens a segment: two concatenated dumps of one database
            // stay two — though `DumpMetadata::database` answers the first
            // for both (`KD133`).
            SpanBody::Connect { database }
                if seen_connect
                    && current.stated.name.as_deref() == Some(database.as_str())
                    && pending_headers == (None, None)
                    && current.first_data.is_none() => {}
            SpanBody::Connect { database } => {
                let mut next = Stated { name: Some(database.clone()), ..Stated::default() };
                if pending_headers.0.is_some() || pending_headers.1.is_some() {
                    next.server_version = pending_headers.0.take();
                    next.pg_dump_version = pending_headers.1.take();
                } else if !seen_connect {
                    next.server_version = current.stated.server_version.take();
                    next.pg_dump_version = current.stated.pg_dump_version.take();
                }
                let created = created.get(database).copied();
                let next = Segment { stated: next, created, start: at, first_data: None };
                let finished = std::mem::replace(&mut current, next);
                // An invocation without `--create` writes no `\connect`, so a
                // file holding one beside another is segmented wrongly here,
                // which a mapping pass refuses before it maps a block past it
                // ([`Invocations`]).
                if seen_connect {
                    databases.push(finished.fold(&spans[..at]));
                }
                seen_connect = true;
            }
            // I9: one `pg_dump` invocation writes one header pair, ahead of
            // its own `\connect` under `--create`, and after the one
            // `pg_dumpall` writes for `template1` and `postgres`. So a pair
            // arriving into a segment that already holds one opens the next
            // invocation's output, and waits for the `\connect` naming its
            // database.
            SpanBody::VersionHeader { server_version, pg_dump_version } => {
                let stated = &mut current.stated;
                let held = stated.server_version.is_some() || stated.pg_dump_version.is_some();
                let (server, pg_dump) = if held {
                    (&mut pending_headers.0, &mut pending_headers.1)
                } else {
                    (&mut stated.server_version, &mut stated.pg_dump_version)
                };
                if server_version.is_some() {
                    *server = server_version.clone();
                }
                if pg_dump_version.is_some() {
                    *pg_dump = pg_dump_version.clone();
                }
            }
            SpanBody::Data(_) => {
                current.first_data.get_or_insert(at);
            }
            SpanBody::Statement(SchemaStatement::Database { name, .. }) => {
                created.insert(name, at);
            }
            SpanBody::Statement(_)
            | SpanBody::Framing
            | SpanBody::Unparsed
            | SpanBody::Unscanned => {}
        }
    }
    databases.push(current.fold(&spans));
    DumpMetadata { databases }
}

/// **Where a plain dump's `pg_dump` invocations are, as far as a `\connect`
/// names each one's database**, fed a map's spans in file order — the
/// segmenting [`dump_metadata_from_spans`] does, by the same I9 and I58 rules,
/// kept as it goes so a mapping pass can ask of each span as it is recognized
/// (`docs/design/decisions.md`, "D328").
///
/// It refuses a file holding an invocation that writes no `\connect` beside
/// another, which [`dump_metadata_from_spans`] would read wrongly: a header
/// pair (I9) still waiting for its `\connect` when data arrives, or a
/// `\connect` past the first invocation's data or another's pair with none
/// ahead of it. One after the first holding no data passes, its pair taken by
/// the next `\connect` where one follows and by nothing elsewhere, and its
/// statements unread past the first data of the segment it lies
/// in, or folded into that segment's schema where it has none.
///
/// deficiency: KD253 — such a file is refused, not read. Reading it wants the
/// metadata keyed by segment rather than by name (`KD133`) and a way to select
/// a database no `\connect` names; nothing else in the file says which
/// database an invocation without one dumped.
#[derive(Debug, Default)]
pub struct Invocations {
    /// Whether a `\connect` has been met.
    connected: bool,
    /// The database the segment in hand is named for, by its `\connect`.
    database: Option<String>,
    /// Where the segment in hand's header pair lies, where it holds one.
    stated: Option<u64>,
    /// Where the segment in hand's first data lies, where it holds some.
    data: Option<u64>,
    /// Where a later invocation's header pair lies, staged for the
    /// `\connect` naming its database.
    pending: Option<u64>,
}

impl Invocations {
    /// The invocations `spans` hold, refused as [`Self::observe`] refuses.
    pub fn over<'a>(spans: impl IntoIterator<Item = &'a Span>) -> pgdt_core::Result<Self> {
        let mut invocations = Self::default();
        invocations.observe_all(spans)?;
        Ok(invocations)
    }

    /// The next spans, in file order, each as [`Self::observe`] takes it.
    pub fn observe_all<'a>(
        &mut self,
        spans: impl IntoIterator<Item = &'a Span>,
    ) -> pgdt_core::Result<()> {
        spans.into_iter().try_for_each(|span| self.observe(span))
    }

    /// The next span, in file order.
    pub fn observe(&mut self, span: &Span) -> pgdt_core::Result<()> {
        match &span.body {
            // I58's reconnect, as `dump_metadata_from_spans` continues it.
            SpanBody::Connect { database }
                if self.connected
                    && self.database.as_deref() == Some(database.as_str())
                    && self.pending.is_none()
                    && self.data.is_none() => {}
            SpanBody::Connect { database } => {
                // Ahead of the first `\connect`, a segment holding data, or a
                // second invocation's pair, is an invocation that wrote none.
                if !self.connected && (self.pending.is_some() || self.data.is_some()) {
                    return Err(refused(self.stated.or(self.data)));
                }
                let carried = if self.connected { None } else { self.stated };
                self.stated = self.pending.take().or(carried);
                self.database = Some(database.clone());
                self.data = None;
                self.connected = true;
            }
            SpanBody::VersionHeader { .. } => match self.stated {
                Some(_) => {
                    self.pending.get_or_insert(span.start);
                }
                None => self.stated = Some(span.start),
            },
            SpanBody::Data(_) => self.opens_data(span.start)?,
            SpanBody::Statement(_)
            | SpanBody::Framing
            | SpanBody::Unparsed
            | SpanBody::Unscanned => {}
        }
        Ok(())
    }

    /// A block or run opening at `at`, whose span its builder has not closed
    /// yet: refused where a later invocation's pair is still waiting for its
    /// `\connect`, which no `pg_dump` writes after data.
    pub fn opens_data(&mut self, at: u64) -> pgdt_core::Result<()> {
        if let Some(pending) = self.pending {
            return Err(refused(Some(pending)));
        }
        self.data.get_or_insert(at);
        Ok(())
    }
}

/// The refusal of an invocation naming no database, its output at `at`.
fn refused(at: Option<u64>) -> pgdt_core::Error {
    let offset = pgdt_core::Position::in_file(at.unwrap_or(0));
    pgdt_core::Error::InvocationWithoutConnect { offset }
}

/// One database's stretch of a plain dump's spans, as
/// [`dump_metadata_from_spans`] reads it: each field a span's place counts the
/// whole list.
#[derive(Default)]
struct Segment {
    stated: Stated,
    /// The `CREATE DATABASE` making it, ahead of `start`, where the dump holds one.
    created: Option<usize>,
    /// The `\connect` opening it, or the list's first span.
    start: usize,
    /// Its first data span, where one has been read.
    first_data: Option<usize>,
}

impl Segment {
    /// Its schema, `spans` ending where it does.
    fn fold(self, spans: &[&Span]) -> DatabaseMetadata {
        let stretch = self.created.into_iter().chain(self.start..spans.len());
        let statements = stretch.filter_map(|at| match &spans[at].body {
            SpanBody::Statement(statement) => Some((at, statement)),
            _ => None,
        });
        fold_schema(self.stated, statements, self.first_data)
    }
}

/// What a dump states of a database beside its statements: a plain one's
/// `\connect` and version comments, an archive's header.
#[derive(Default)]
pub(crate) struct Stated {
    pub(crate) name: Option<String>,
    pub(crate) server_version: Option<String>,
    pub(crate) pg_dump_version: Option<String>,
}

/// **The schema fold**: the schema of the database `stated` names, off the
/// statements declaring it, each beside its place in the order the dump states
/// them, ascending. `cut_off` is the first place past those folded, `None`
/// where every statement is: whoever lists them says where the schema a load
/// meets ends, and the fold reads nothing of what lies between them
/// (`docs/design/decisions.md`, "D300").
///
/// Its answer is complete ([`DatabaseMetadata::preamble_complete`]), the
/// caller having handed it every statement before the cut-off.
pub(crate) fn fold_schema<'a>(
    stated: Stated,
    statements: impl IntoIterator<Item = (usize, &'a SchemaStatement)>,
    cut_off: Option<usize>,
) -> DatabaseMetadata {
    let Stated { name, server_version, pg_dump_version } = stated;
    let mut db = DatabaseMetadata {
        preamble_complete: true,
        server_version,
        pg_dump_version,
        ..DatabaseMetadata::empty(name)
    };
    let folded =
        statements.into_iter().take_while(|(at, _)| cut_off.is_none_or(|cut_off| *at < cut_off));
    for (_, statement) in folded {
        match statement {
            // One naming another database is a later invocation's, whose
            // `\connect` follows it: `pg_dumpall` writes the next database's
            // into the stretch of one holding no data.
            SchemaStatement::Database { name, collation, encoding } => {
                if db.name.as_deref() == Some(name) {
                    db.collation = collation.clone();
                    db.encoding = encoding.clone();
                }
            }
            SchemaStatement::Table { name, definition } => {
                db.tables.insert(name.clone(), definition.clone());
            }
            SchemaStatement::AlterTableReference { table, reference } => {
                if let Some(definition) = db.tables.get_mut(table) {
                    definition.add(reference);
                }
            }
            SchemaStatement::TypeDef { name, kind } => record_type(&mut db.types, name, kind),
            SchemaStatement::Extension { name, schema } => {
                db.extensions.push(Extension { name: name.clone(), schema: schema.clone() });
            }
            SchemaStatement::AlterTypeAddValue { type_name, label, placement } => {
                fold_alter_type_add_value(&mut db.types, type_name, label, placement.as_ref());
            }
            SchemaStatement::AlterTypeDropAttribute { type_name, attribute } => {
                fold_alter_type_drop_attribute(&mut db.types, type_name, attribute);
            }
            SchemaStatement::EnumLabelsUnread { type_name } => {
                fold_enum_labels_unread(&mut db.types, type_name.as_deref());
            }
            SchemaStatement::Collation { collation } => db.collations.push(collation.clone()),
        }
    }
    db
}

/// Record one `CREATE TYPE`/`CREATE DOMAIN` into `types`, keyed on the type
/// name rather than on the statement — one entry per type, not one per
/// statement (`docs/design/decisions.md`, "D36"): `pg_dump` emits a completed
/// C-level base type *twice* under one name, `CREATE TYPE x;` under
/// `SHELL TYPE` and then the full definition (I11).
///
/// Two rules, the first of which is what makes the shell lose, written first:
/// a definition for a name already present **replaces** it, and a
/// [`TypeKind::Shell`] never replaces anything. Replacement is in place, so the list stays in the order
/// each name was first declared.
fn record_type(types: &mut Vec<TypeDef>, name: &str, kind: &TypeKind) {
    match types.iter_mut().find(|t| t.name == name) {
        Some(_) if matches!(kind, TypeKind::Shell) => {}
        Some(existing) => existing.kind = kind.clone(),
        None => types.push(TypeDef { name: name.to_string(), kind: kind.clone() }),
    }
}

/// Fold an already-parsed `ALTER TYPE <type_name> ADD VALUE '<label>'` (see
/// [`parse_alter_type_add_value_body`](crate::ddl::parse_alter_type_add_value_body))
/// into the matching `TypeDef` in `types` — a no-op where the type it names
/// is defined and no `Enum`. Used by [`fold_schema`], which meets the label as
/// a [`SchemaStatement::AlterTypeAddValue`] of its own, apart from the
/// [`SchemaStatement::TypeDef`] it targets.
///
/// The label is appended, or placed `BEFORE` or `AFTER` the neighbour it
/// names, as `AddEnumLabel` places it in the type's sort order (I33). A
/// neighbour among no labels read here — one a statement this grammar does
/// not read added or renamed — places the label nowhere this can say, so it
/// is left out and the enum inexact, as [`fold_enum_labels_unread`] leaves it:
/// a field naming it is then unread rather than ordered in the wrong place.
///
/// A name no definition here carries leaves every enum inexact, as
/// [`fold_enum_labels_unread`] does: the server may resolve it to one of
/// them (an unqualified name under a `search_path`) where this does not.
fn fold_alter_type_add_value(
    types: &mut [TypeDef],
    type_name: &str,
    label: &str,
    placement: Option<&LabelPlacement>,
) {
    let Some(position) = types.iter().position(|t| t.name == type_name) else {
        return fold_enum_labels_unread(types, None);
    };
    let TypeKind::Enum { labels, exact } = &mut types[position].kind else { return };
    let at = match placement {
        None => Some(labels.len()),
        Some(LabelPlacement::Before(neighbour)) => labels.iter().position(|l| l == neighbour),
        Some(LabelPlacement::After(neighbour)) => {
            labels.iter().position(|l| l == neighbour).map(|i| i + 1)
        }
    };
    match at {
        Some(at) => labels.insert(at, label.to_string()),
        None => *exact = false,
    }
}

/// Fold an `ALTER TYPE` that could change an enum's labels and is not read (see
/// [`alter_type_labels_unread`](crate::ddl::alter_type_labels_unread)) into
/// `types`: the enum it names keeps its labels, which are no longer known to be
/// all of them. Where it names no definition here — or none this grammar reads
/// — the type it changes could be any enum declared so far, so every one is
/// left inexact.
// deficiency: KD87 — only an `ALTER TYPE` is read for a change to the labels.
// Code that changes them otherwise — a `DO` block or a function a statement
// calls running one, a write to `pg_enum`, a psql `\i` — leaves them marked
// exact, so a field naming a label it added is refused at parse where a
// restore reads it. No `pg_dump` writes such code; a hand-written dump can.
fn fold_enum_labels_unread(types: &mut [TypeDef], type_name: Option<&str>) {
    let named = type_name.and_then(|name| types.iter().position(|t| t.name == name));
    for (i, def) in types.iter_mut().enumerate() {
        if let TypeKind::Enum { exact, .. } = &mut def.kind
            && named.is_none_or(|n| n == i)
        {
            *exact = false;
        }
    }
}

/// Fold an already-parsed `ALTER TYPE <type_name> DROP ATTRIBUTE <attribute>`
/// (see
/// [`parse_alter_type_drop_attribute_body`](crate::ddl::parse_alter_type_drop_attribute_body))
/// into the matching composite in `types`, removing the field so named — a
/// no-op where the type, or the field, is not there. The field is the
/// placeholder `--binary-upgrade` writes for an attribute the type has dropped,
/// which `record_out` skips, so a composite that kept it would expect a value
/// more than every row holds.
fn fold_alter_type_drop_attribute(types: &mut [TypeDef], type_name: &str, attribute: &str) {
    if let Some(TypeDef { kind: TypeKind::Composite { fields: Some(fields) }, .. }) =
        types.iter_mut().find(|t| t.name == type_name)
    {
        fields.retain(|field| field.name != attribute);
    }
}

#[cfg(test)]
mod tests;
