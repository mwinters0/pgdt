//! **An archive's map, built from its table of contents** ([`map`]): each
//! entry's statements read by the grammar a plain dump's are, where they lie
//! in it, and each entry holding rows a block no pass has read
//! (`docs/design/decisions.md`, "D303").

use std::sync::Arc;

use pgdt_core::{
    ArchiveRefusal, BlockHeader, EntryName, Error, Position, Result, parse_copy_header,
};
use pgdt_model::{
    Archive, ArchiveEntry, ArchiveFormat, ArchiveMethod, ArchiveSection, BlockStart, DataBlock,
    DatabaseMetadata, DumpIndex, DumpMetadata, EntryData, EntryFile, FileLine, LargeObjectRegion,
    RowSyntax, SPAN_STORED_TEXT_MAX_BYTES, Span, SpanBody, SpanText, StandardStrings, TocHeader,
    UnreadBlock,
};

use super::contents::{Contents, DataPlace, Entry};
use crate::ddl::{Stated, fold_schema, parse_qualified_parts};
use crate::map::{Builder, partition_root_marker};
use crate::scan::{Event, Scanner};

/// The kinds of entry that hold data: a table's rows, and large objects
/// (I108, I109).
pub(super) const TABLE_DATA: &str = "TABLE DATA";
pub(super) const LARGE_OBJECTS: &str = "BLOBS";

/// Where an archive's data is, as its format says.
pub(super) struct Placing {
    pub(super) format: ArchiveFormat,
    /// How many bytes the map tiles.
    pub(super) size: u64,
    /// Whether the bytes past the table of contents are a stretch nothing has
    /// read, holding none of the entries it places.
    pub(super) unscanned: bool,
    /// Each entry's, in the table of contents' order.
    pub(super) entries: Vec<Placed>,
}

/// Where one entry's data is, and how compressed.
pub(super) struct Placed {
    pub(super) data: EntryData,
    /// Where its span starts, one it holds none or is not placed in included.
    pub(super) start: u64,
    pub(super) method: Option<ArchiveMethod>,
    pub(super) file: Option<EntryFile>,
}

/// **The whole map of the archive whose table of contents is `contents`**, its
/// data where `placing` says: spans tiling the file — its header, each entry, one a
/// statement where it holds several, then each entry's data — its schema
/// folded from the statements ahead of its data section, and its entries.
pub(super) fn map(contents: &Contents<'_>, placing: Placing) -> Result<DumpIndex> {
    let Placing { format, size, unscanned, entries } = placing;
    let Contents { version, method, created, database, server_version, pg_dump_version, .. } =
        contents;
    let mut builder = Builder::with_database(database.clone());
    builder.on_archive_header(server_version.clone(), pg_dump_version.clone());
    let mut strings = StandardStrings::default();
    // Each entry's first span, whose place the fold's cut-off is.
    let mut firsts = Vec::with_capacity(contents.entries.len());
    for entry in &contents.entries {
        firsts.push(builder.count());
        builder.open_entry(entry.start, toc(entry));
        // A table's data entry holds a marker there and no statement (I108).
        if entry.kind != TABLE_DATA {
            strings = feed(&mut builder, entry, strings);
        }
        builder.close_entry();
    }
    let (roles, tablespaces) = (builder.roles().clone(), builder.tablespaces().clone());
    let mut spans = builder.finish(contents.end);
    attach_statements(&mut spans, &firsts, &contents.entries);

    // The sections run in order, so the first entry stating a later one ends
    // the schema a load meets, whatever states none before it (I107).
    let past = |entry: &Entry<'_>| {
        matches!(entry.section, ArchiveSection::Data | ArchiveSection::PostData)
    };
    let cut_off = contents.entries.iter().position(past).map(|at| firsts[at]);
    let stated = Stated {
        name: database.clone(),
        server_version: server_version.clone(),
        pg_dump_version: pg_dump_version.clone(),
    };
    let statements = spans.iter().enumerate().filter_map(|(at, span)| match &span.body {
        SpanBody::Statement(statement) => Some((at, statement)),
        _ => None,
    });
    let schema = fold_schema(stated, statements, cut_off);

    let names: Vec<Arc<EntryName>> =
        (0..).zip(&contents.entries).map(|(place, entry)| Arc::new(name(place, entry))).collect();
    let mut listed = Vec::new();
    for ((entry, name), placed) in contents.entries.iter().zip(&names).zip(&entries) {
        let body = match entry.kind.as_str() {
            _ if entry.data == DataPlace::None => continue,
            TABLE_DATA => DataBlock::Unread(block(entry, Arc::clone(name), &schema, strings)?),
            // Listed only where they are, as a block is wherever it is.
            LARGE_OBJECTS if !matches!(placed.data, EntryData::At(_)) => continue,
            LARGE_OBJECTS => DataBlock::LargeObjects(LargeObjectRegion {}),
            other => {
                let found = format!("entry {}, a {other} holding data", entry.dump_id);
                return Err(damaged(entry.start, found));
            }
        };
        listed.push((entry, placed.start, SpanBody::Data(body)));
    }
    push_data(&mut spans, listed, unscanned, size, database);

    let entries = contents.entries.iter().zip(names).zip(entries);
    let entries = entries
        .map(|((entry, name), placed)| {
            let Placed { data, start: _, method, file } = placed;
            let section = entry.section;
            ArchiveEntry { name, section, method, data, places: Arc::default(), file }
        })
        .collect();
    let archive =
        Archive { format, version: *version, method: *method, created: *created, entries };
    Ok(DumpIndex {
        spans,
        scanned_through: size,
        archive: Some(Arc::new(archive)),
        standard_strings: strings,
        line: FileLine::FIRST,
        metadata: Some(Arc::new(DumpMetadata { databases: vec![schema] })),
        roles,
        tablespaces,
        diagnostics: Vec::new(),
    })
}

pub(super) fn damaged(offset: u64, found: String) -> Error {
    Error::ArchiveRefused(ArchiveRefusal::Damaged { offset, found })
}

/// `entry`'s fields as a plain dump's comment states them, its tag whole
/// where that comment writes a newline as a space.
fn toc(entry: &Entry<'_>) -> TocHeader {
    TocHeader {
        name: entry.tag.clone(),
        kind: entry.kind.clone(),
        schema: entry.schema.clone(),
        owner: entry.owner.clone(),
        tablespace: entry.tablespace.clone(),
        dump_id: Some(entry.dump_id),
    }
}

/// The name a position in `entry`'s data gives it, `place` its index.
fn name(place: u32, entry: &Entry<'_>) -> EntryName {
    let Entry { dump_id, kind, schema, tag, .. } = entry;
    let table = (kind == TABLE_DATA).then(|| match schema {
        Some(schema) => format!("{schema}.{tag}"),
        None => tag.clone(),
    });
    EntryName { place, dump_id: *dump_id, kind: kind.clone(), table }
}

/// **`entry`'s statements fed to `builder` as a plain dump's are**, lexed
/// under `strings`, answering what it states after them: the setting is an
/// entry of its own ahead of every other (I107).
fn feed(builder: &mut Builder, entry: &Entry<'_>, strings: StandardStrings) -> StandardStrings {
    let at = Position::in_file(entry.defn_at);
    let mut scanner = Scanner::resume(at, None, strings, FileLine::FIRST);
    // Data never lies in a definition, so a line shaped as a block's header or
    // a region's opening is a statement's own, read no further: its span is
    // coarser and still tiles.
    while let Ok(Some(event)) = scanner.next_event(entry.defn, true) {
        match event {
            Event::Line(line) => builder.feed_line(&line),
            Event::DollarQuoteEnd(end) => builder.on_dollar_quote_end(end.offset),
            Event::CopyStart(_)
            | Event::Row(_)
            | Event::StreamedRow(_)
            | Event::CopyEnd(_)
            | Event::RunStart(_)
            | Event::RunTuple(_)
            | Event::RunStatementEnd(_)
            | Event::RunEnd(_)
            | Event::LargeObjectStart(_)
            | Event::LargeObjectEnd(_) => {}
        }
    }
    scanner.standard_strings()
}

/// Each span's text, its statement's alone: the bytes of its entry's
/// definition it covers, `firsts` each entry's first span. `None` where the
/// entry has no definition, and for the header.
fn attach_statements(spans: &mut [Span], firsts: &[usize], entries: &[Entry<'_>]) {
    let lasts = firsts.iter().skip(1).copied().chain([spans.len()]);
    for ((&first, last), entry) in firsts.iter().zip(lasts).zip(entries) {
        if entry.defn.is_empty() {
            continue;
        }
        let defn_end = entry.defn_at + entry.defn.len() as u64;
        for span in &mut spans[first..last] {
            let within = |at: u64| (at.clamp(entry.defn_at, defn_end) - entry.defn_at) as usize;
            let statement = &entry.defn[within(span.start)..within(span.end)];
            let kept = &statement[..statement.len().min(SPAN_STORED_TEXT_MAX_BYTES)];
            span.text = Some(SpanText {
                text: String::from_utf8_lossy(kept).into_owned(),
                truncated: kept.len() < statement.len(),
            });
        }
    }
}

/// **The block `entry`'s data holds, before it is read** (I108): the table
/// and the columns its `COPY` names, or, under `--inserts`, which states none,
/// the table the entry is of — its partition root's where it goes through one
/// (I2) — and the columns `schema` declares of it, as a plain run of no
/// statement lists them.
fn block(
    entry: &Entry<'_>,
    name: Arc<EntryName>,
    schema: &DatabaseMetadata,
    strings: StandardStrings,
) -> Result<UnreadBlock> {
    let partition_root = partition_root_marker(&String::from_utf8_lossy(entry.defn));
    let (syntax, header) = match entry.copy {
        Some(copy) => {
            let Some(header) = parse_copy_header(copy.trim_ascii_end()) else {
                let found = format!(
                    "entry {}, whose COPY does not read: `{}`",
                    entry.dump_id,
                    String::from_utf8_lossy(copy).trim_end()
                );
                return Err(damaged(entry.copy_at, found));
            };
            (RowSyntax::Copy, header)
        }
        None => {
            let root = partition_root.as_deref().and_then(parse_qualified_parts);
            let (schema_name, table) =
                root.map_or_else(|| (entry.schema.clone(), entry.tag.clone()), |(named, _)| named);
            let mut header = BlockHeader { schema: schema_name, table, columns: Vec::new() };
            let declared = schema.declared_columns(&header.qualified_name());
            header.columns =
                declared.iter().filter(|c| !c.generated).map(|c| c.name.clone()).collect();
            (RowSyntax::Insert { strings }, header)
        }
    };
    let start =
        BlockStart { entry: Some(name), header_offset: 0, line: FileLine::FIRST, data_offset: 0 };
    Ok(UnreadBlock { syntax, header, partition_root, start })
}

/// **The data `listed`, each entry's span after the table of contents'**, at
/// its start, in an archive of `size` bytes: each to the next's start, the last
/// to the end; and, where the data is `unscanned`, the stretch holding it ahead
/// of a span of no bytes for each block at its end.
fn push_data(
    spans: &mut Vec<Span>,
    listed: Vec<(&Entry<'_>, u64, SpanBody)>,
    unscanned: bool,
    size: u64,
    database: &Option<String>,
) {
    let span = |start, body, toc| Span {
        start,
        end: start,
        database: database.clone(),
        text: None,
        toc,
        // The entry's own span in the table of contents owns it.
        toc_owned: false,
        body,
    };
    if unscanned && let Some(end) = spans.last().map(|last| last.end) {
        spans.push(span(end, SpanBody::Unscanned, None));
    }
    for (entry, start, body) in listed {
        if let Some(last) = spans.last_mut() {
            last.end = start;
        }
        spans.push(span(start, body, Some(toc(entry))));
    }
    if let Some(last) = spans.last_mut() {
        last.end = size;
    }
}
