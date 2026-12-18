//! The listing `info` prints, and `parse` closes on.

use std::collections::{BTreeMap, BTreeSet};

use arrow::datatypes::DataType;
use pgdt_codec::ColumnResolution;
use pgdt_core::{ArchiveRefusal, NotWhole};
use pgdt_dump::cache::CompressionShape;
use pgdt_mapping::StrictUnchecked;
use pgdt_model::{
    Archive, ArchiveFormat, Diagnostic, DumpIndex, DumpMetadata, EntryData, Finding, RowSyntax,
    Severity, StandardStrings,
};

use super::files::{FilePlace, Files, compressions};
use super::labels::{
    RowCount, UnreadAt, arrow_type_label, block_resolutions, block_rows, block_unchecked,
    database_label, enum_labels, label_list, span_summary, type_kind_summary, unread_statements,
};
use super::logical::{self, Folds};
use super::statistics;

/// Prints a `database: <name>` line each time the database changes, and only
/// when a listing spans more than one.
///
/// **The rows are already in file order and every `\connect` segment is
/// contiguous in the file**, so a header whenever the value changes is the
/// whole grouping rule. It is also what makes an `AmbiguousTable` error's
/// candidate names ones this listing already showed.
struct DatabaseHeadings<'a> {
    multi: bool,
    current: Option<Option<&'a str>>,
}

impl<'a> DatabaseHeadings<'a> {
    /// `databases` is every row's database, in listing order; only its
    /// cardinality is read here.
    fn new(databases: impl Iterator<Item = Option<&'a str>>) -> Self {
        let multi = databases.collect::<BTreeSet<_>>().len() > 1;
        Self { multi, current: None }
    }

    fn before(&mut self, database: Option<&'a str>) {
        if self.multi && self.current != Some(database) {
            self.current = Some(database);
            println!("database: {}", database_label(database));
        }
    }
}

/// Dump-level metadata header: server/`pg_dump` versions, extension and
/// user-defined-type counts (`docs/design/decisions.md`, "The CLI"). The
/// `database: <name>` line is shown only when it is informative — a single
/// unnamed database prints no header line.
///
/// Under `detail`, the `user-defined types` count becomes the heading of a
/// listing of the types themselves, one line each, in the order the dump
/// declares them. The count, and `--map`'s line naming each one's kind, are
/// otherwise all that says what each is.
pub(crate) fn print_metadata(metadata: &DumpMetadata, detail: bool) {
    let multi = metadata.databases.len() > 1;
    for db in &metadata.databases {
        let show_name = multi || db.name.is_some();
        let indent = if show_name { "  " } else { "" };
        if show_name {
            println!("database: {}", database_label(db.name.as_deref()));
        }
        if let Some(v) = &db.server_version {
            println!("{indent}server version: {v}");
        }
        if let Some(v) = &db.pg_dump_version {
            println!("{indent}pg_dump version: {v}");
        }
        println!("{indent}extensions: {}", db.extensions.len());
        println!("{indent}user-defined types: {}", db.types.len());
        if detail {
            // Padded to the widest name this database declares, so the kinds
            // line up; the right edge stays ragged.
            let width = db.types.iter().map(|t| t.name.chars().count()).max().unwrap_or(0);
            for def in &db.types {
                println!(
                    "{indent}    {:width$}  {}",
                    def.name,
                    type_kind_summary(&def.kind),
                    width = width
                );
            }
        }
    }
}

/// The container line `info --detail` prints above the listing, and
/// nothing at all for a plain file, which has no container to describe.
///
/// **Three numbers a user is otherwise sent to `xz --list` for**, which on a
/// many-stream file walks every footer. `largest block` is the largest term of
/// what `--memory`'s read-buffer budget has to clear for a query to read this
/// file a pallet at a time — **four times over**, one reader's pallet beside the further
/// pallets the pool keeps however few readers run, plus a read buffer and the
/// decompressor's own working memory (`docs/design/decisions.md`, "D15"); a
/// local file's reader holds its largest parcel in a pallet's place, where a
/// pallet holds several ("D322").
///
/// **In the container's own words**: a gzip, lz4 or zstd file's pallets are
/// the spans between its checkpoints, and its streams its members or frames;
/// a pallet's parcels are said only where its first pass's budget left a
/// checkpoint's window out, or a zstd frame's window spaced its checkpoints
/// wider than its parcels, a pallet being one parcel elsewhere.
fn compression_line(shape: &CompressionShape) -> String {
    let (pallet, stream) = match shape.container {
        "gzip" => ("pallet", "member"),
        "lz4" | "zstd" => ("pallet", "frame"),
        _ => ("block", "stream"),
    };
    let parcels = match shape.parcels == shape.pallets {
        true => String::new(),
        false => format!(" of {} parcel(s)", shape.parcels),
    };
    format!(
        "compression: {} — {} {pallet}(s){parcels} in {} {stream}(s), largest {pallet} {} bytes \
         uncompressed",
        shape.container, shape.pallets, shape.streams, shape.largest_pallet
    )
}

/// The line an archive's listing opens its file's facts with: the format, its
/// version and method, when it was begun, and whether where each table's data is
/// is not known yet, or the file is known to end ahead of some of it. Of a
/// directory, the compressions its files of rows were found in, and which of
/// its files are not whole.
fn archive_line(archive: &Archive) -> String {
    let Archive { format, version, method, created, .. } = archive;
    let (format, method) = match format {
        ArchiveFormat::Custom => ("custom", method.to_string()),
        ArchiveFormat::Tar => ("tar", method.to_string()),
        ArchiveFormat::Directory => {
            ("directory", compressions(archive).unwrap_or_else(|| "no file of rows".to_string()))
        }
    };
    let line = format!(
        "archive: --format={format}, version {version}, {method}, created {created} by its \
         writer's clock"
    );
    if format == "directory" {
        return match &not_whole(archive)[..] {
            [] => line,
            [(file, how)] => format!("{line}; not whole, its file `{file}` {how}"),
            [(file, _), rest @ ..] => format!(
                "{line}; not whole, {} of its files missing or short, `{file}` the first",
                rest.len() + 1
            ),
        };
    }
    match archive.cut() {
        Some(entry) => format!("{line}; cut short, ending before the data of {entry} does"),
        None if archive.unplaced() && format == "tar" => {
            format!("{line}; a tar does not say where each entry's data is, which a parse finds")
        }
        None if archive.unplaced() => format!(
            "{line}; it does not say where each entry's data is, having been written to a pipe or \
             cut short"
        ),
        None => line,
    }
}

/// Each file of a directory archive that is not whole, in the table of
/// contents' order, and what it is short of.
fn not_whole(archive: &Archive) -> Vec<(String, &'static str)> {
    let cut = archive.entries.iter().filter(|entry| entry.data == EntryData::Cut);
    let said = cut.map(|entry| match archive.cut_refusal(&entry.name) {
        ArchiveRefusal::FileNotWhole { file, how, .. } => (
            file,
            match how {
                NotWhole::Missing => "missing",
                NotWhole::Short => "cut short",
                NotWhole::ObjectMissing => "naming a large object whose file is missing",
            },
        ),
        other => unreachable!("a directory's entry is refused by its file: {other}"),
    });
    said.collect()
}

/// Print the whole listing, below whatever coverage line [`super::report`] already
/// stated. `complete` is passed straight through to [`block_resolutions`],
/// which is where it means something, and **nothing here is qualified by how
/// much of the file was scanned** — the coverage line says it once
/// (see [`super::completion_line`]), what an archive lists and no pass has read
/// saying so itself. `unchecked` prints each block's `unchecked by
/// a strict parse` lines, which every listing otherwise counts alone: `info`
/// passes its `--detail`, `parse` whether it was strict, so what `info` shows
/// follows its own flag and never which run built the cache.
pub(crate) fn print_index(
    index: &DumpIndex,
    compression: Option<CompressionShape>,
    detail: bool,
    map: bool,
    complete: bool,
    unchecked: bool,
) {
    if let Some(metadata) = &index.metadata {
        print_metadata(metadata, detail);
        println!();
    }

    if let Some(archive) = &index.archive {
        println!("{}", archive_line(archive));
        println!();
    }

    // Above the diagnostics rather than below them, because the shape is what
    // the compression warning beneath it is *about*.
    if let Some(shape) = compression.filter(|_| detail) {
        println!("{}", compression_line(&shape));
        println!();
    }

    if print_diagnostics(&index.diagnostics) {
        println!();
    }

    let printed_roles = print_cross_references(index);
    let printed_kinds = print_object_kinds(index);
    if printed_roles || printed_kinds {
        println!();
    }

    // The logical model, ahead of the blocks: what decides whether a read
    // refuses is what an administrator reads first.
    if logical::print_descendants(index) {
        println!();
    }
    if logical::print_timescaledb(index) {
        println!();
    }

    if map {
        print_map(index);
        println!();
        println!("{} span(s)", index.spans.len());
        return;
    }

    // One resolution pass, shared with `--json` — see `block_resolutions`.
    let blocks = block_resolutions(index, complete);
    if blocks.is_empty() {
        println!("no COPY blocks or INSERT runs found");
        return;
    }

    let mut total_columns = 0usize;
    let mut total_unmapped = 0usize;
    let mut outside_strict = 0usize;
    let runs = blocks.iter().filter(|(_, block, _)| block.syntax().is_insert()).count();

    let mut headings = DatabaseHeadings::new(blocks.iter().map(|(database, ..)| *database));
    // A chunk's block is folded under its hypertable's but where every block
    // is asked for, its unchecked lines included.
    let mut folds = match detail || unchecked {
        true => Folds::none(),
        false => Folds::of(index, blocks.iter().map(|&(database, block, _)| (database, block))),
    };

    for &(database, block, ref resolved) in &blocks {
        let held = block_unchecked(index, database, block);
        outside_strict += usize::from(!held.is_empty());
        if folds.folds(database, block) {
            total_columns += resolved.columns().len();
            total_unmapped += resolved.unmapped_count();
            continue;
        }
        headings.before(database);
        // What a pass found of it, where one has read it.
        let read = block.read();
        let rows = block_rows(read.map(|block| block.record.row_count));
        println!("{} ({rows})", block.header().qualified_name());
        if let Some(folded) = folds.beneath(database, block) {
            println!("    {folded}");
        }
        if let Some(written) = written_as(block.syntax()) {
            println!("    written as: {written}");
        }
        if let Some(block) = read {
            for line in unread_lines(block) {
                println!("    unread by a query: {line}");
            }
            println!("    level: {}", level_label(block));
            if block.record.checked_in_full {
                println!("    checked: every value, by a strict parse");
            }
        }
        if unchecked {
            for line in unchecked_lines(&held) {
                println!("    unchecked by a strict parse: {line}");
            }
        }
        if let Some(block) = read {
            print_refusals(block);
        }
        if block.header().columns.is_empty() {
            println!("    columns: none (every column dropped or generated, or none declared)");
        } else {
            let columns: Vec<String> = resolved
                .columns()
                .iter()
                .map(|column| match column.declared() {
                    Some(ty) => format!("{} {ty}", column.name()),
                    None => format!("{} (unknown)", column.name()),
                })
                .collect();
            println!("    columns: {}", columns.join(", "));
            if detail {
                // One line per column that has something to say: a column
                // that did not map says why, one that mapped says what it
                // mapped *to* unless that is `Utf8View` — the no-information
                // answer, and the only Arrow type a non-`Mapped` resolution
                // produces, so the two arms never both fire.
                //
                // An enum column carries its declared labels on a
                // continuation line beneath, uncapped: the type list above
                // holds them too, far from the column, and a continuation rather than a suffix
                // keeps a long list from breaking the alignment.
                for (i, column) in resolved.columns().iter().enumerate() {
                    let data_type = column.data_type();
                    if *column.resolution() != ColumnResolution::Mapped {
                        println!("    {}: {}", column.name(), column.resolution().describe());
                    } else if *data_type != DataType::Utf8View {
                        println!(
                            "    {}: {}",
                            column.name(),
                            arrow_type_label(data_type, column.plan())
                        );
                    }
                    if let Some(labels) = enum_labels(column.comparison()) {
                        println!("        labels: {}", label_list(labels));
                    }
                    let counts = read.and_then(|block| block.record.unrepresentable());
                    let count = counts.and_then(|counts| counts.get(i));
                    if let Some(count) = count.filter(|c| !c.is_zero())
                        && *data_type != DataType::Utf8View
                    {
                        println!("        unrepresentable: {}", unrepresentable_line(count));
                    }
                }
            }
            total_columns += resolved.columns().len();
            total_unmapped += resolved.unmapped_count();
        }
        if detail {
            println!("    header offset: {}", block.start().header());
            println!("    data offset:   {}", block.start().data());
        }
        if let Some(block) = read.filter(|_| detail) {
            println!("    terminator:    {}", block.address.terminator_offset);
            println!("    end offset:    {}", block.address.end_offset);
            if let Some(line) = block.record.longest_line {
                let offset = block.address.data_offset + line.offset;
                // A run's is what its read holds at a line's end
                // (`docs/design/decisions.md`, "D140").
                match block.syntax.is_insert() {
                    true => println!("    longest hold:  {} bytes at {offset}", line.len),
                    false => println!("    longest line:  {} bytes at {offset}", line.len),
                }
            }
            if block.syntax.is_insert() {
                println!("    checkpoints:   {}", block.record.checkpoints.len());
            }
        }
    }

    if detail {
        println!();
        print_statistics(index);
    }

    println!();
    // No byte count here: `info`'s coverage line owns that.
    let rows = blocks.iter().fold(RowCount::default(), |rows, (_, block, _)| rows.with(*block));
    println!("{}, {rows}", block_count(blocks.len(), runs));
    if total_unmapped > 0 {
        println!(
            "{total_unmapped} of {total_columns} columns unmapped — run with --detail for details"
        );
    }
    if outside_strict > 0 {
        let where_listed = if unchecked {
            ", each listed as `unchecked by a strict parse`"
        } else {
            " — `pgdt info --detail` lists it"
        };
        println!(
            "{outside_strict} of {} hold what a strict parse does not check{where_listed}",
            block_count(blocks.len(), runs)
        );
    }
}

/// One line for each column of `block` a pass went past a field PostgreSQL
/// refuses in, an `INSERT` run's statements holding a `\v` apart.
fn print_refusals(block: &pgdt_model::Block) {
    for column in block.record.ignored_refusals.iter().flat_map(|ignored| &ignored.columns) {
        let gone_past = "a parse under --postgres-invalid-values ignore went past";
        println!("    refused by PostgreSQL: {}", refusals_line(block, column, gone_past));
    }
    let vertical_tab = block.record.vertical_tab_refusals.iter();
    for column in vertical_tab.flat_map(|refusals| &refusals.columns) {
        let gone_past = "in a statement holding a `\\v`, read as PostgreSQL 17 reads it";
        println!("    refused by PostgreSQL: {}", refusals_line(block, column, gone_past));
    }
}

/// `blocks` blocks, `runs` of them `INSERT` runs, as the listing counts
/// them: the `COPY` blocks, then the runs where there are any.
fn block_count(blocks: usize, runs: usize) -> String {
    match runs {
        0 => format!("{blocks} COPY block(s)"),
        runs => format!("{} COPY block(s), {runs} INSERT run(s)", blocks - runs),
    }
}

/// How an `INSERT` run's rows are written, and `None` for a `COPY` block's:
/// as statements, and the `standard_conforming_strings` they are read under
/// where it is `off` (I50).
fn written_as(syntax: RowSyntax) -> Option<&'static str> {
    match syntax {
        RowSyntax::Copy => None,
        RowSyntax::Insert { strings: StandardStrings::On } => Some("INSERT statements"),
        RowSyntax::Insert { strings: StandardStrings::Off } => {
            Some("INSERT statements, under standard_conforming_strings off")
        }
    }
}

/// One line for each statement [`unread_statements`] names of an `INSERT` run,
/// none for a `COPY` block.
fn unread_lines(block: &pgdt_model::Block) -> Vec<String> {
    let line = |unread: UnreadAt| {
        let UnreadAt { line, offset, construct, floor } = unread;
        let read = match floor {
            Some(floor) => format!("; a query under --restoring-major-floor {floor} reads it"),
            None => String::new(),
        };
        format!("the statement on line {line}, at offset {offset}: {}{read}", construct.describe())
    };
    unread_statements(block).into_iter().map(line).collect()
}

/// One line per position a strict parse checks nothing of, then one per
/// `CHECK`, then one per partition bound and one for routing through a
/// partitioned table — or, for a table the dump declares nowhere, every
/// field of which goes unchecked, one saying so and the routing.
fn unchecked_lines(unchecked: &StrictUnchecked) -> Vec<String> {
    let routed = unchecked.routed_through.iter().map(|table| {
        format!("routed through {table}: a row no partition's bound admits is refused")
    });
    if !unchecked.declared {
        let undeclared = "every value — the table is declared nowhere in the dump".to_string();
        return std::iter::once(undeclared).chain(routed).collect();
    }
    let columns = unchecked.columns.iter().map(|c| {
        let at = format!("{}{}", c.column, c.path);
        match c.declared.as_str() {
            "" => format!("{at}: {}", c.why.describe()),
            declared => format!("{at} {declared}: {}", c.why.describe()),
        }
    });
    let checks = unchecked.checks.iter().map(|check| {
        let name = check.name.as_deref().map(|n| format!(" {n}")).unwrap_or_default();
        match &check.inherited_from {
            Some(from) => format!("CHECK{name}, inherited from {from}: an expression"),
            None => format!("CHECK{name}: an expression"),
        }
    });
    let bounds = unchecked.bounds.iter().map(|b| {
        let bound = b.bound.as_deref().unwrap_or("(its bound not read)");
        format!(
            "{} PARTITION OF {} {bound}: a partition bound, compared under its key's operator \
             classes",
            b.partition, b.parent
        )
    });
    columns.chain(checks).chain(bounds).chain(routed).collect()
}

/// A column's unrepresentable count, as `info --detail` states it beneath the
/// column's type: each tier it holds a value in, the engine's with the day
/// its calendar ends (`docs/design/decisions.md`, "D96").
fn unrepresentable_line(count: &pgdt_model::Unrepresentable) -> String {
    let mut parts = Vec::new();
    if count.format() > 0 {
        parts.push(format!("{} value(s) Arrow cannot hold", count.format()));
    }
    if count.engine() > 0 {
        parts.push(format!(
            "{} past {}, which a DataFusion query cannot display",
            count.engine(),
            pgdt_codec::decode::render_date32(pgdt_model::calendar_end())
        ));
    }
    parts.join("; ")
}

/// What a block records of the fields PostgreSQL refuses in one column that a
/// parse went past, as `gone_past` says: how many, and the first as the
/// refusal names it — what a parse under `default` tracking the column fails
/// with over this cache, where one under `ignore` went past it, and what a
/// read under a floor of 17 fails at, where a run's statement holding a `\v`
/// did (`docs/design/decisions.md`, "D182").
fn refusals_line(
    block: &pgdt_model::Block,
    ignored: &pgdt_model::ColumnRefusals,
    gone_past: &str,
) -> String {
    let first = &ignored.first;
    let column = block.header.columns.get(first.column).map_or("?", String::as_str);
    let value = match &first.value {
        Some(value) => format!("`{value}` as `{}`", first.declared_type),
        None => "a NULL in a column declared `NOT NULL`".to_string(),
    };
    // A run's is named as a restore names it, by its statement's `;` line
    // and its tuple's place there (`docs/design/decisions.md`, "D183").
    let (at, offset) = match first.statement {
        Some(place) => (
            format!(
                "in the statement ending on line {}, tuple {}",
                block.address.line.after(place.end_lines).get(),
                place.place + 1
            ),
            place.field,
        ),
        None => (format!("at COPY line {}", first.line), first.offset),
    };
    format!(
        "column {column}, {} field(s) {gone_past}, the first {at}: {value}, at offset {}",
        ignored.count,
        block.address.data_offset + offset,
    )
}

/// The level a block was mapped at, as `--statistics-level` spells it: `data`
/// where it holds a census, `metadata` where it holds nothing drawn from its
/// rows (`docs/design/decisions.md`, "D35").
fn level_label(block: &pgdt_model::Block) -> &'static str {
    match block.record.census {
        Some(_) => "data",
        None => "metadata",
    }
}

/// `--detail`'s statistics section: a line per table and, under one that
/// gathered any block, one per column, or one line saying no block carries any
/// ([`statistics::table_statistics`]).
fn print_statistics(index: &DumpIndex) {
    let tables = statistics::table_statistics(index);
    if tables.iter().all(|t| t.gathered_blocks == 0) {
        println!("statistics: none gathered");
        return;
    }
    println!("statistics:");
    let mut headings = DatabaseHeadings::new(tables.iter().map(|t| t.database));
    for table in &tables {
        headings.before(table.database);
        println!("    {}", table.line());
        if table.gathered_blocks > 0 {
            for column in &table.columns {
                println!("        {}", column.line(table.blocks));
            }
        }
    }
}

/// `DumpIndex::diagnostics` (or, for `--preamble-only`, the diagnostics
/// `preamble_only` reports separately), printed unconditionally with no
/// severity threshold. Cache-only mode's "unverified, historical" banner rides
/// this same path (`DiagnosticKind::CacheOffline`). Returns whether anything
/// was printed.
pub(crate) fn print_diagnostics(diagnostics: &[Diagnostic]) -> bool {
    if diagnostics.is_empty() {
        return false;
    }
    println!("diagnostics:");
    for d in diagnostics {
        println!("    [{}] {}", severity_label(d.severity()), d.message());
    }
    true
}

fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

/// Referenced-role and referenced-tablespace summary — an empty set prints
/// nothing. Returns
/// whether anything was printed, so the caller knows whether to add a
/// separating blank line.
fn print_cross_references(index: &DumpIndex) -> bool {
    let mut printed = false;
    if !index.roles.is_empty() {
        println!("roles: {}", index.roles.iter().cloned().collect::<Vec<_>>().join(", "));
        printed = true;
    }
    if !index.tablespaces.is_empty() {
        println!(
            "tablespaces: {}",
            index.tablespaces.iter().cloned().collect::<Vec<_>>().join(", ")
        );
        printed = true;
    }
    printed
}

/// Per-`Type:` object-kind counts — one per archive entry, the same closed
/// vocabulary the TOC-coverage diagnostic counts against
/// (`docs/design/decisions.md`, "D31"). Counts `toc_owned` spans, not every
/// attributed one: this is an object *census*, and a follow-on statement
/// (`ALTER ... OWNER TO`, etc.) inherits its governing entry's `toc`, so
/// counting `span.toc.is_some()` would count that object twice. A span with
/// no TOC comment at all contributes to no bucket. Returns whether anything
/// was printed.
fn print_object_kinds(index: &DumpIndex) -> bool {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for span in &index.spans {
        if span.toc_owned
            && let Some(toc) = &span.toc
        {
            *counts.entry(toc.kind.as_str()).or_default() += 1;
        }
    }
    if counts.is_empty() {
        return false;
    }
    println!("object kinds:");
    for (kind, count) in counts {
        println!("    {kind}: {count}");
    }
    true
}

/// `--map`: every span the full file map found, in file order — the raw
/// structure `DumpIndex::spans` keeps, not the per-table view `blocks()`
/// filters it down to (`docs/design/decisions.md`, "D34"). Grouped by
/// [`DatabaseHeadings`], as the ordinary block listing is. A directory
/// archive's lead with the file each is in, its offsets that file's, and
/// `toc.dat`'s its plaintext's.
fn print_map(index: &DumpIndex) {
    let mut headings = DatabaseHeadings::new(index.spans.iter().map(|s| s.database.as_deref()));
    let files = Files::of(index);
    for span in &index.spans {
        headings.before(span.database.as_deref());
        let summary = span_summary(span);
        match files.as_ref().map(|files| files.place(span)) {
            None => println!("[{}, {}) {summary}", span.start, span.end),
            Some(FilePlace { name, missing: true, .. }) => println!("{name} (missing) {summary}"),
            Some(FilePlace { name, start, end, .. }) => {
                println!("{name} [{start}, {end}) {summary}");
            }
        }
    }
}
