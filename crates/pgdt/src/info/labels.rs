//! How `info` names what the cache holds — a column's resolution and Arrow
//! type, a type's kind and an enum's labels, a span — and the per-block passes
//! the listing and `--json` share: the one resolution pass, and what a strict
//! parse checks nothing of.

use arrow::datatypes::DataType;
use pgdt_codec::compare::{CompareKind, ComparisonPlan};
use pgdt_codec::pgtype::{NestedPlan, RANGE_STRUCT_FIELDS};
use pgdt_codec::{ColumnResolution, ResolvedSchema, SchemaMode, resolve_columns};
use pgdt_mapping::{StrictUnchecked, strict_unchecked};
use pgdt_model::{
    ArrayShape, Construct, DataBlock, DumpIndex, LabelPlacement, ListedBlock, RowSyntax,
    SchemaStatement, Span, SpanBody, StatementLine, TableReference, TypeKind,
};
use pgdt_query::MajorFloor;

/// How a database is named in the listing. A `\connect`-less dump has no name
/// to print, and `(unnamed)` is what the listing calls it — one spelling, so
/// the metadata header, the block listing and `--map` cannot disagree.
pub(super) fn database_label(database: Option<&str>) -> &str {
    match database {
        Some(name) => name,
        None => "(unnamed)",
    }
}

/// **The rows some of a map's blocks hold, as a listing counts them**: those
/// of the blocks a pass has read, and how many of them none has, whose rows
/// nothing counts (`docs/design/decisions.md`, "D302").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct RowCount {
    rows: u64,
    read: usize,
    unread: usize,
}

impl RowCount {
    /// This count with `block`'s rows.
    pub(super) fn with(self, block: ListedBlock<'_>) -> Self {
        let of_block = match block.read() {
            Some(block) => Self { rows: block.record.row_count, read: 1, unread: 0 },
            None => Self { rows: 0, read: 0, unread: 1 },
        };
        self.and(of_block)
    }

    /// The two counts as one.
    pub(super) fn and(self, other: Self) -> Self {
        Self {
            rows: self.rows + other.rows,
            read: self.read + other.read,
            unread: self.unread + other.unread,
        }
    }

    /// Whether it counts every block's rows.
    pub(super) fn counts_every_block(self) -> bool {
        self.unread == 0
    }
}

impl std::fmt::Display for RowCount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { rows, read, unread } = self;
        match (read, unread) {
            (_, 0) => write!(f, "{rows} row(s)"),
            (0, _) => f.write_str("not read"),
            _ => write!(f, "{rows} row(s) in {read} block(s), {unread} not read"),
        }
    }
}

/// `rows` as a block's own line states them, and that no pass has read it
/// where none has.
pub(super) fn block_rows(rows: Option<u64>) -> String {
    rows.map_or_else(|| "not read".to_owned(), |rows| format!("{rows} rows"))
}

/// One column's resolution outcome as the stable token `--json` prints
/// (`docs/design/decisions.md`, "The CLI"); the sentence `info --detail`
/// prints is the library's, [`ColumnResolution::describe`]. **Both matches are
/// exhaustive**, so a new [`ColumnResolution`] variant is a compile error that
/// has to answer both.
pub(super) fn resolution_token(r: &ColumnResolution) -> &'static str {
    match r {
        ColumnResolution::Mapped => "mapped",
        ColumnResolution::UnknownType => "unknown_type",
        ColumnResolution::NotDeclared => "not_declared",
        ColumnResolution::MetadataNotScanned => "metadata_not_scanned",
        ColumnResolution::OpaqueElementType => "opaque_element_type",
        ColumnResolution::NestedArrayElement => "nested_array_element",
        ColumnResolution::VaryingArrayShape => "varying_array_shape",
        ColumnResolution::OpaqueBaseType => "opaque_base_type",
        ColumnResolution::EmptyEnum => "empty_enum",
        ColumnResolution::UnrepresentableValues => "unrepresentable_values",
    }
}

/// What one column became in Arrow — the other half of `info --detail`'s
/// per-column line (`docs/design/decisions.md`, "The CLI").
///
/// Arrow's own `Display` is what prints, with one substitution: the five-field
/// range struct, identical for every range column in every dump, collapses to
/// `Range<T>`, `T` being the bound type. The manual states the struct's real
/// layout once, which makes the elision lossless.
///
/// **The substitution is detected from the [`NestedPlan`], never from the
/// field names** — a user composite may declare five fields with exactly
/// those names, and `pgtype::RANGE_STRUCT_FIELDS` reserves dispatch to the
/// plan. A built-in multirange and an array of the matching range render
/// *identically* (`List(Range<Int32>)`): the same Arrow type, different plans,
/// told apart by the declared PostgreSQL type, which `info --detail` carries
/// on its `columns:` summary line rather than on this one, and `--json`
/// beside this string.
///
/// The type and the plan are built together and cannot disagree; this
/// being display code, a disagreeing pair falls back to plain `Display`
/// rather than panicking.
pub(super) fn arrow_type_label(data_type: &DataType, plan: &NestedPlan) -> String {
    match (plan, data_type) {
        (NestedPlan::Array(element), DataType::List(field)) => {
            format!("List({})", arrow_type_label(field.data_type(), &element.plan))
        }
        (NestedPlan::Record(field_plans), DataType::Struct(fields))
            if field_plans.len() == fields.len() =>
        {
            let rendered: Vec<String> = fields
                .iter()
                .zip(field_plans)
                .map(|(f, p)| {
                    format!("{:?}: {}", f.name(), arrow_type_label(f.data_type(), &p.plan))
                })
                .collect();
            format!("Struct({})", rendered.join(", "))
        }
        (NestedPlan::Range(bound), _) => range_label(data_type, bound),
        (NestedPlan::Multirange(bound), DataType::List(field)) => {
            format!("List({})", range_label(field.data_type(), bound))
        }
        _ => data_type.to_string(),
    }
}

/// The `Range<T>` substitution itself, shared by the `Range` and `Multirange`
/// plans — the latter is a `List` of exactly this struct.
fn range_label(data_type: &DataType, bound: &NestedPlan) -> String {
    match data_type {
        DataType::Struct(fields) if fields.len() == RANGE_STRUCT_FIELDS.len() => {
            format!("Range<{}>", arrow_type_label(fields[0].data_type(), bound))
        }
        _ => data_type.to_string(),
    }
}

/// An enum column's declared labels, in declaration order, or `None` for
/// every other column — read off the column's own [`ComparisonPlan`], where
/// resolution already put them (`docs/design/decisions.md`, "The CLI").
///
/// A domain over an enum answers here too, `compare::walk::comparison_user_type`
/// recursing through the domain chain. An *empty* enum is
/// `ComparisonPlan::Refused` and has nothing to list, matching the
/// `empty enum` sentence the line above prints.
pub(super) fn enum_labels(plan: &ComparisonPlan) -> Option<&[String]> {
    match plan {
        ComparisonPlan::Compared { kind: CompareKind::Enum { labels, .. }, .. } => Some(labels),
        _ => None,
    }
}

/// The labels as `info --detail` prints them: each one single-quoted with any
/// interior quote doubled, comma-separated.
///
/// **Quoting is forced by the data**: a label is arbitrary text (`has space`,
/// `has,comma`, `has'quote` are all legal and all in the fixtures), so a bare
/// comma-joined list cannot be read back apart. Single quotes with `''`
/// doubling is both what the dump's own `CREATE TYPE … AS ENUM (…)` writes
/// and what a `--filter` value accepts (the term grammar's `dequote`).
///
/// *Rejected:* Rust's `{:?}`, which `arrow_type_label` uses for a composite's
/// field names; it spells a PostgreSQL literal in Rust's escape vocabulary,
/// and the double quote it produces is the *other* quote here.
pub(super) fn label_list(labels: &[String]) -> String {
    labels.iter().map(|l| format!("'{}'", l.replace('\'', "''"))).collect::<Vec<_>>().join(", ")
}

/// One user-defined type's kind, rendered with whatever payload that kind
/// carries — the enum's labels, the domain's base type and `COLLATE` clause,
/// the composite's fields, the range's subtype
/// (`docs/design/decisions.md`, "The CLI").
///
/// **Every arm renders**, not the enum alone. `Composite { fields: None }`
/// says `(fields not parsed)` explicitly, being the one arm whose absence
/// changes how a column of the type resolves; a `Range` naming no subtype
/// says so for symmetry. Neither shape is one `pg_dump` writes, so both are
/// pinned by this module's unit test. [`type_kind_label`] is `--map`'s
/// one-word name for the same vocabulary.
pub(super) fn type_kind_summary(kind: &TypeKind) -> String {
    match kind {
        TypeKind::Enum { labels, exact: true } if labels.is_empty() => {
            "enum: (no labels)".to_string()
        }
        TypeKind::Enum { labels, exact: false } if labels.is_empty() => {
            "enum: (labels not read)".to_string()
        }
        TypeKind::Enum { labels, exact: true } => format!("enum: {}", label_list(labels)),
        TypeKind::Enum { labels, exact: false } => {
            format!("enum: {} (labels not read exactly)", label_list(labels))
        }
        TypeKind::Domain { base_type, collation, not_null, check } => {
            let collation = collation.as_ref().map(|c| format!(" COLLATE {c}")).unwrap_or_default();
            let not_null = if *not_null { " NOT NULL" } else { "" };
            let check = if *check { " CHECK" } else { "" };
            format!("domain over {base_type}{collation}{not_null}{check}")
        }
        TypeKind::Composite { fields: None } => "composite: (fields not parsed)".to_string(),
        TypeKind::Composite { fields: Some(fields) } if fields.is_empty() => {
            "composite: (no fields)".to_string()
        }
        TypeKind::Composite { fields: Some(fields) } => {
            let rendered: Vec<String> = fields
                .iter()
                .map(|f| match &f.collation {
                    Some(c) => format!("{} {} COLLATE {c}", f.name, f.declared_type),
                    None => format!("{} {}", f.name, f.declared_type),
                })
                .collect();
            format!("composite: {}", rendered.join(", "))
        }
        // The `canonical` function is named where the DDL declares one: it
        // is why a column of this type refuses every filter operator.
        TypeKind::Range { subtype, canonical, .. } => {
            let over = match subtype {
                Some(subtype) => format!("range over {subtype}"),
                None => "range (subtype not parsed)".to_string(),
            };
            match canonical {
                Some(function) => format!("{over}, canonical {function}"),
                None => over,
            }
        }
        TypeKind::Base { .. } => "base type".to_string(),
        TypeKind::Shell => "shell type".to_string(),
    }
}

/// One block's resolved schema, a `COPY` block's or an `INSERT` run's,
/// paired back with the block it came from — the single resolution pass
/// `--detail`'s text and `--json`'s export both render (`docs/design/decisions.md`, "The CLI").
///
/// `complete` says whether `index` covers the file
/// ([`DumpIndex::is_complete`]), which decides whether a block's array-shape
/// census may be believed: a *mapped* block's census is total for that block,
/// but one table's data can occupy several blocks (I2), so a map that stopped
/// short cannot speak for a block past its frontier and every column resolves
/// optimistically until it can (`docs/design/decisions.md`, "D35"). A block
/// mapped at the metadata level holds no census, nor does one no pass has
/// read, and each resolves optimistically too.
///
/// A header-less block copies no columns (I5) and resolves to an empty
/// schema. It is still listed, so the export's shape does not vary per
/// block.
pub(super) fn block_resolutions(
    index: &DumpIndex,
    complete: bool,
) -> Vec<(Option<&str>, ListedBlock<'_>, ResolvedSchema)> {
    index
        .listed()
        .map(|(database, block, _)| {
            let census: &[ArrayShape] =
                match block.read().and_then(|block| block.record.array_shapes()) {
                    Some(census) if complete => census,
                    _ => &[],
                };
            let resolved = resolve_columns(
                &block.header().qualified_name(),
                &block.header().columns,
                index.metadata.as_deref(),
                database,
                SchemaMode::Typed,
                census,
            );
            (database, block, resolved)
        })
        .collect()
}

/// What a strict parse checks nothing of in `block`, in `database`, read off the cache's
/// preamble and the block's own framing (`pgdt_mapping::strict_unchecked`):
/// a property of the dump, so the same whichever mode built the cache.
pub(super) fn block_unchecked(
    index: &DumpIndex,
    database: Option<&str>,
    block: ListedBlock<'_>,
) -> StrictUnchecked {
    strict_unchecked(block, index.metadata.as_deref(), database)
}

/// **A statement of an `INSERT` run a query does not take as written**: the
/// file line it begins on, as psql numbers it, its offset in the file, what
/// refused it, and the floor on the restoring major a query reads it under,
/// where one does — as a read refusing its table names it
/// (`docs/design/decisions.md`, "D177", "D186").
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub(super) struct UnreadAt {
    pub(super) line: u64,
    pub(super) offset: u64,
    pub(super) construct: Construct,
    pub(super) floor: Option<u32>,
}

/// The statements of `block` a query does not take as written, in file
/// order — its record's first unread and its first holding a `\v` — and none
/// for a `COPY` block.
pub(super) fn unread_statements(block: &pgdt_model::Block) -> Vec<UnreadAt> {
    let record = &block.record;
    let unread = record.unread_statement.map(|u| (u.line, u.construct));
    let vertical_tab = record.vertical_tab_statement.map(|line| (line, Construct::VerticalTab));
    let address = &block.address;
    let mut found: Vec<UnreadAt> = unread
        .into_iter()
        .chain(vertical_tab)
        .map(|(StatementLine { offset, lines }, construct)| UnreadAt {
            line: address.line.after(lines).get(),
            offset: address.data_offset + offset,
            construct,
            floor: MajorFloor::reading(construct).map(MajorFloor::major),
        })
        .collect();
    found.sort_by_key(|unread| unread.offset);
    found
}

/// One-line label for a span in `--map` output, an archive's led by its
/// entry's dump ID as `pg_restore -l` leads a line.
pub(super) fn span_summary(span: &Span) -> String {
    let dump_id = span.toc.as_ref().and_then(|toc| toc.dump_id);
    let summary = body_summary(span);
    match dump_id {
        Some(id) => format!("{id}; {summary}"),
        None => summary,
    }
}

/// What `span` holds.
fn body_summary(span: &Span) -> String {
    match &span.body {
        SpanBody::Data(DataBlock::Rows(block)) => {
            block_summary(ListedBlock::Read(block), Some(block.record.row_count))
        }
        SpanBody::Data(DataBlock::Unread(block)) => block_summary(ListedBlock::Unread(block), None),
        SpanBody::Data(DataBlock::LargeObjects(_)) => "large objects".to_string(),
        SpanBody::Statement(statement) => statement_summary(statement),
        SpanBody::Connect { database } => format!("\\connect {database}"),
        SpanBody::VersionHeader { .. } => "version header".to_string(),
        SpanBody::Framing => "framing".to_string(),
        SpanBody::Unparsed => match &span.toc {
            Some(toc) => format!("{} {}", toc.kind, toc.name),
            None => "unparsed".to_string(),
        },
        SpanBody::Unscanned => "unscanned".to_string(),
    }
}

/// [`span_summary`] of a block holding `rows`, `None` where no pass has read
/// it.
fn block_summary(block: ListedBlock<'_>, rows: Option<u64>) -> String {
    let (table, rows) = (block.header().qualified_name(), block_rows(rows));
    match block.syntax() {
        RowSyntax::Copy => format!("COPY {table} ({rows})"),
        RowSyntax::Insert { .. } => format!("INSERT run: {table} ({rows})"),
    }
}

/// [`span_summary`] of a statement the schema is folded from.
fn statement_summary(statement: &SchemaStatement) -> String {
    match statement {
        SchemaStatement::Database { name, .. } => format!("DATABASE {name}"),
        SchemaStatement::Table { name, .. } => format!("TABLE {name}"),
        SchemaStatement::TypeDef { name, kind } => {
            format!("TYPE {name} ({})", type_kind_label(kind))
        }
        SchemaStatement::Extension { name, .. } => format!("EXTENSION {name}"),
        SchemaStatement::Collation { collation } => {
            let determinism = if collation.deterministic { "" } else { " (deterministic = false)" };
            format!("COLLATION {}{determinism}", collation.name)
        }
        SchemaStatement::AlterTypeAddValue { type_name, label, placement } => match placement {
            None => format!("ALTER TYPE {type_name} ADD VALUE {label:?}"),
            Some(LabelPlacement::Before(neighbour)) => {
                format!("ALTER TYPE {type_name} ADD VALUE {label:?} BEFORE {neighbour:?}")
            }
            Some(LabelPlacement::After(neighbour)) => {
                format!("ALTER TYPE {type_name} ADD VALUE {label:?} AFTER {neighbour:?}")
            }
        },
        SchemaStatement::AlterTypeDropAttribute { type_name, attribute } => {
            format!("ALTER TYPE {type_name} DROP ATTRIBUTE {attribute:?}")
        }
        SchemaStatement::EnumLabelsUnread { type_name: Some(type_name) } => {
            format!("ALTER TYPE {type_name} (enum labels not read)")
        }
        SchemaStatement::EnumLabelsUnread { type_name: None } => {
            "ALTER TYPE (enum labels not read)".to_string()
        }
        SchemaStatement::AlterTableReference { table, reference } => match reference {
            TableReference::Parent(parent) => format!("ALTER TABLE {table} INHERIT {parent}"),
            TableReference::OfType(of_type) => format!("ALTER TABLE {table} OF {of_type}"),
            TableReference::NotNull(column) => {
                format!("ALTER TABLE {table} ALTER COLUMN {column} SET NOT NULL")
            }
            TableReference::Check(check) => match &check.name {
                Some(name) => format!("ALTER TABLE {table} ADD CONSTRAINT {name} CHECK"),
                None => format!("ALTER TABLE {table} ADD CHECK"),
            },
            TableReference::PartitionOf(of) => format!(
                "ALTER TABLE {} ATTACH PARTITION {table} {}",
                of.parent,
                of.bound.as_deref().unwrap_or("(bound not read)")
            ),
        },
    }
}

/// Short label for a [`TypeKind`] — `--map`'s compact form of the vocabulary
/// `docs/manual/type-handling.md` explains. [`type_kind_summary`] is the
/// `--detail` listing's fuller rendering, payload included.
fn type_kind_label(kind: &TypeKind) -> &'static str {
    match kind {
        TypeKind::Enum { .. } => "enum",
        TypeKind::Domain { .. } => "domain",
        TypeKind::Composite { .. } => "composite",
        TypeKind::Range { .. } => "range",
        TypeKind::Base { .. } => "base",
        TypeKind::Shell => "shell",
    }
}

#[cfg(test)]
mod tests;
