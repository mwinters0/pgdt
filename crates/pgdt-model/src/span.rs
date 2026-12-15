//! What a file map answers of its spans: the blocks among them, `COPY`
//! blocks and `INSERT` runs alike, the tables those hold rows for and the
//! partition roots they are written through (`docs/design/decisions.md`,
//! "D34", "D136"). The shapes are the
//! cache's (`crate::persisted::span`); `pgdt_dump`'s map builder builds them,
//! the mapping pass splicing what it has scanned into what it holds, and
//! `pgdt_dump::cache` persists them.

use std::collections::BTreeSet;
use std::sync::Arc;

use pgdt_core::internal::StatisticsScope;
use pgdt_core::{BlockHeader, Position};

use crate::diagnostic::DiagnosticExt;
use crate::{
    ArrayShape, Block, BlockAddress, BlockRecord, BlockStart, BlockStatistics, DataBlock,
    DatabaseMetadata, Diagnostic, DumpIndex, FileLine, IgnoredRefusals, RowSyntax, RunCheckpoint,
    Span, SpanBody, UnreadBlock, Unrepresentable,
};

/// Per-span cap on stored text (`docs/design/decisions.md`, "D30") — a whole
/// schema's DDL being small, it bites only on one enormous statement.
pub const SPAN_STORED_TEXT_MAX_BYTES: usize = 64 * 1024;

/// **A block's identity**: what every site keying, matching or ordering a
/// block holds, in dump order, and nothing it prints — a display site prints
/// the block's address (`docs/design/decisions.md`, "D167"). Derived from
/// the address wherever one is held ([`BlockAddress::id`]), by a replay from
/// the header it scans, and never persisted: nothing holding one outlives its
/// process.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(Position);

/// What builds a [`BlockId`] outside this crate: a replay deriving one from
/// the header it scans.
pub trait BlockIdExt {
    /// The identity of the block whose `COPY` header starts at `header`.
    fn at_header(header: Position) -> Self;
}

impl BlockIdExt for BlockId {
    fn at_header(header: Position) -> Self {
        Self(header)
    }
}

impl BlockStart {
    /// **Where the block's header starts in the dump**, in its archive's entry
    /// where it is in one, which every position
    /// in the block is derived from ([`Position::at`]) and an error naming
    /// the block names.
    pub fn header(&self) -> Position {
        match &self.entry {
            None => Position::in_file(self.header_offset),
            Some(entry) => Position::in_entry(Arc::clone(entry), self.header_offset),
        }
    }

    /// Where the block's first data byte is.
    pub fn data(&self) -> Position {
        self.header().at(self.data_offset)
    }

    /// Whether the block's header lies before its data in what it is read
    /// through: a `COPY` block's in the file itself does, and no block's in an
    /// entry, whose `COPY` is the entry's own field (I108).
    pub fn has_header_line(&self) -> bool {
        self.header_offset < self.data_offset
    }

    /// The line a `COPY` block's first row is on: its header's next, or its
    /// first where it has no header line, as the server counts them.
    pub fn first_row_line(&self) -> FileLine {
        self.line.after(u64::from(self.has_header_line()))
    }

    /// The block's identity ([`BlockId`]), the same before it is read and
    /// after.
    pub fn id(&self) -> BlockId {
        BlockId::at_header(self.header())
    }

    /// The address of the block starting here, its terminator line at
    /// `terminator_offset` and ending at `end_offset`.
    pub fn ending(self, terminator_offset: u64, end_offset: u64) -> BlockAddress {
        let Self { entry, header_offset, line, data_offset } = self;
        BlockAddress { entry, header_offset, line, data_offset, terminator_offset, end_offset }
    }
}

impl BlockAddress {
    /// The part of the address known before the block is read.
    pub fn start(&self) -> BlockStart {
        let Self { entry, header_offset, line, data_offset, .. } = self;
        BlockStart {
            entry: entry.clone(),
            header_offset: *header_offset,
            line: *line,
            data_offset: *data_offset,
        }
    }

    /// [`BlockStart::header`].
    pub fn header(&self) -> Position {
        self.start().header()
    }

    /// The block's identity ([`BlockId`]), derived from its address.
    pub fn id(&self) -> BlockId {
        self.start().id()
    }
}

impl Block {
    /// The block as a map lists it before a pass reads it: what a read of it
    /// is handed, again or the first time.
    pub fn unread(&self) -> UnreadBlock {
        UnreadBlock {
            syntax: self.syntax,
            header: self.header.clone(),
            partition_root: self.partition_root.clone(),
            start: self.address.start(),
        }
    }
}

/// **A block as a map lists it, read or not**: what everything naming a map's
/// blocks takes, and where what a pass found of one is asked for
/// ([`Self::read`]; `docs/design/decisions.md`, "D302").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListedBlock<'a> {
    Read(&'a Block),
    Unread(&'a UnreadBlock),
}

impl<'a> ListedBlock<'a> {
    /// How its rows are written.
    pub fn syntax(self) -> RowSyntax {
        match self {
            Self::Read(block) => block.syntax,
            Self::Unread(block) => block.syntax,
        }
    }

    /// The table it holds rows of and the columns they hold.
    pub fn header(self) -> &'a BlockHeader {
        match self {
            Self::Read(block) => &block.header,
            Self::Unread(block) => &block.header,
        }
    }

    /// The partition root it is written through ([`Block::partition_root`]).
    pub fn partition_root(self) -> Option<&'a str> {
        match self {
            Self::Read(block) => block.partition_root.as_deref(),
            Self::Unread(block) => block.partition_root.as_deref(),
        }
    }

    /// Where it starts.
    pub fn start(self) -> BlockStart {
        match self {
            Self::Read(block) => block.address.start(),
            Self::Unread(block) => block.start.clone(),
        }
    }

    /// The block, where a pass has read it.
    pub fn read(self) -> Option<&'a Block> {
        match self {
            Self::Read(block) => Some(block),
            Self::Unread(_) => None,
        }
    }
}

impl FileLine {
    /// The file's first line, where its first byte is.
    pub const FIRST: Self = Self(1);

    /// The number psql prints.
    pub fn get(self) -> u64 {
        self.0
    }

    /// The line `newlines` LFs after this one's start begins.
    pub fn after(self, newlines: u64) -> Self {
        Self(self.0 + newlines)
    }

    /// The line `newlines` LFs before this one's start begins, which lie in
    /// the file.
    pub fn before(self, newlines: u64) -> Self {
        debug_assert!(newlines < self.0, "a line before the file's first");
        Self(self.0 - newlines)
    }

    /// **The line the byte just past `bytes` is on**, `bytes` beginning on
    /// this one: how an offset inside a block is turned into the line psql
    /// numbers, counted from its address's ([`BlockAddress::line`]).
    pub fn past(self, bytes: &[u8]) -> Self {
        self.after(memchr::memchr_iter(b'\n', bytes).count() as u64)
    }
}

impl Default for FileLine {
    /// [`FileLine::FIRST`]: the line a map of no bytes stands on.
    fn default() -> Self {
        Self::FIRST
    }
}

impl std::fmt::Display for FileLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl BlockRecord {
    /// The census's array shapes, where the block holds one.
    pub fn array_shapes(&self) -> Option<&[ArrayShape]> {
        self.census.as_ref().map(|census| census.shapes.as_slice())
    }

    /// The census's unrepresentable counts, where the block holds one.
    pub fn unrepresentable(&self) -> Option<&[Unrepresentable]> {
        self.census.as_ref().map(|census| census.unrepresentable.as_slice())
    }
}

/// What a crate above calls on [`BlockRecord`] that is not its API: the
/// back-fill's merge, reached through `internal`.
pub trait BlockRecordExt {
    /// **Merge `read`, the record a re-read of this block finished, into
    /// it** — the back-fill's one rule (`docs/design/decisions.md`, "D170").
    /// A read that `gathered` replaces the census, every row having been
    /// read, so a gathering block is at the data level whether its
    /// statistics fitted or not — but for a run a read could contradict,
    /// whose read holds no census (D182); a check alone records that it
    /// checked and, in a run, the checkpoints it placed. A read that
    /// declined keeps the statistics the block held and records the
    /// allowance beside them (D85); one that gathered replaces
    /// them and clears an earlier decline. Each merges the fields it went
    /// past, told to or in a statement holding a `\v`
    /// ([`IgnoredRefusals::merge`]), as a gathering read of an `INSERT`
    /// run a read could contradict does, all it keeps (D182); and an `INSERT`
    /// run keeps the checkpoints either read placed, a finer read's adding to
    /// a coarser's (D184).
    ///
    /// Answers the heap bytes of the statistics a gathered read replaced,
    /// `Some(0)` where the block held none, and `None` where it replaced
    /// none: what the caller's account credits. What is freed is freed
    /// inside a statistics scope, as a gathered read's statistics were
    /// allocated (`pgdt_core::instrument`), but for `KD189`'s refusals.
    fn merge(&mut self, read: BlockRecord, gathered: bool) -> Option<u64>;
}

impl BlockRecordExt for BlockRecord {
    fn merge(&mut self, read: BlockRecord, gathered: bool) -> Option<u64> {
        if gathered {
            self.census = read.census;
        }
        self.checked_in_full |= read.checked_in_full;
        merge_checkpoints(&mut self.checkpoints, read.checkpoints);
        // deficiency: KD189 — the read's boxed refusals, both sets, boxed
        // inside a statistics scope where a gathered read finished
        // (`Recorder::finish`), are unboxed and so freed before this one is
        // entered, and a held record's boxed outside one where an unkept run
        // finished (`Recorder::finish_unkept`) are freed inside it below, so
        // an introspecting build bills either free to the wrong scope.
        // **(c) unowned**; promoted by an attribution reading short by them.
        let ignored = read.ignored_refusals.map(|ignored| *ignored);
        let vertical_tab = read.vertical_tab_refusals.map(|refusals| *refusals);
        let _attributed = StatisticsScope::enter();
        let gone_past = |record: &mut BlockRecord| {
            merge_ignored(&mut record.ignored_refusals, ignored);
            merge_ignored(&mut record.vertical_tab_refusals, vertical_tab);
        };
        if let Some(allowance) = read.statistics_declined {
            // The observer freed its own and holds nothing to replace the
            // block's with.
            self.statistics_declined = Some(allowance);
            gone_past(self);
            None
        } else if let Some(gathered) = read.statistics {
            let replaced = self.statistics.as_deref().map_or(0, BlockStatistics::heap_bytes);
            self.statistics = Some(gathered);
            // A block that holds what was asked declines nothing, so a
            // record from an earlier, tighter allowance goes.
            self.statistics_declined = None;
            gone_past(self);
            Some(replaced)
        } else {
            // A check alone gathered nothing and declined nothing, and
            // records nothing past its check and checkpoints; a gathering
            // read of a run keeping nothing kept the fields it went past
            // (D182).
            if gathered {
                gone_past(self);
            }
            None
        }
    }
}

/// Every checkpoint `held` or `read` holds, each once, in file order: a run's
/// tuple is the same checkpoint whichever read placed it, and a read in finer
/// windows places every one a coarser read does (D181, D184).
fn merge_checkpoints(held: &mut Vec<RunCheckpoint>, read: Vec<RunCheckpoint>) {
    if read.len() <= held.len()
        && read.iter().all(|c| held.binary_search_by_key(&c.row, |h| h.row).is_ok())
    {
        return;
    }
    let mut merged = Vec::with_capacity(held.len() + read.len());
    let (mut held_in, mut read_in) =
        (std::mem::take(held).into_iter().peekable(), read.into_iter().peekable());
    loop {
        let next = match (held_in.peek(), read_in.peek()) {
            (Some(h), Some(r)) if h.row < r.row => held_in.next(),
            (Some(h), Some(r)) if h.row > r.row => read_in.next(),
            (Some(_), Some(_)) => {
                read_in.next();
                held_in.next()
            }
            (Some(_), None) => held_in.next(),
            (None, _) => read_in.next(),
        };
        match next {
            Some(checkpoint) => merged.push(checkpoint),
            None => break,
        }
    }
    *held = merged;
}

/// [`IgnoredRefusals::merge`] over a record's boxed field.
fn merge_ignored(record: &mut Option<Box<IgnoredRefusals>>, read: Option<IgnoredRefusals>) {
    let mut merged = record.take().map(|record| *record);
    IgnoredRefusals::merge(&mut merged, read);
    *record = merged.map(Box::new);
}

/// The census of several blocks read as one, one entry per name in `columns`
/// — what a table spanning more than one block (I2) resolves against,
/// and what a query's schema commits to over exactly the blocks it will
/// replay (`docs/design/decisions.md`, "D35").
///
/// **Keyed by column name, not by position**: a leaf partition's block lists
/// its columns in the leaf's own order, which need not be the root's or a
/// sibling's. A name a block carries and `columns` does not contributes
/// nothing, and so does a census entry past its header's list — a block
/// naming no columns copies none (I5). A block holding no census contributes
/// nothing either, so a caller believing the union has first made sure every
/// block holds one.
pub fn union_census<'a>(
    columns: &[String],
    blocks: impl IntoIterator<Item = &'a Block>,
) -> Vec<ArrayShape> {
    let mut out = vec![ArrayShape::default(); columns.len()];
    for block in blocks {
        let census = block.record.array_shapes().into_iter().flatten();
        for (name, shape) in block.header.columns.iter().zip(census) {
            let slot = columns.iter().position(|c| c == name);
            if let Some(slot) = slot.and_then(|slot| out.get_mut(slot)) {
                slot.merge(shape);
            }
        }
    }
    out
}

/// One table as its blocks' headers name it: the database whose `\connect`
/// governs the block or whose archive holds it, the schema qualifier and the table, each as the header
/// spelled it, unquoted and case-folded as `pgdt_core::BlockHeader`'s are.
///
/// **An exact key, never a pattern**: what a caller that read the table off
/// the map holds, so nothing is split and no two tables can answer to it
/// (`docs/design/decisions.md`, "D49"). A name a person typed, bare or
/// qualified, is a front end's to read into what it selects.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TableName {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: String,
}

impl TableName {
    /// The table a block under `header` holds rows for, in `database` — the
    /// one its span records ([`DumpIndex::blocks_with_database`]).
    pub fn of(database: Option<&str>, header: &BlockHeader) -> Self {
        Self {
            database: database.map(str::to_owned),
            schema: header.schema.clone(),
            table: header.table.clone(),
        }
    }

    /// Whether a block under `header`, in `database`, holds rows for this
    /// table.
    pub fn names(&self, database: Option<&str>, header: &BlockHeader) -> bool {
        self.database.as_deref() == database
            && self.schema == header.schema
            && self.table == header.table
    }

    /// `schema.table`, or `table` where no schema qualifies it — the header's
    /// own [`BlockHeader::qualified_name`](pgdt_core::BlockHeader::qualified_name), not re-quoted.
    pub fn qualified_name(&self) -> String {
        match &self.schema {
            Some(schema) => format!("{schema}.{}", self.table),
            None => self.table.clone(),
        }
    }
}

/// **A partition root blocks are written through** (I2), and those blocks
/// ([`DumpIndex::through_roots`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThroughRoot<'a> {
    /// The root, which every one of its blocks' headers names, in its
    /// database.
    pub root: TableName,
    /// Each block written through it, in file order, beside the partition
    /// it holds where its TOC entry names one (`KD1` names where none does).
    pub blocks: Vec<(ListedBlock<'a>, Option<TableName>)>,
}

impl ThroughRoot<'_> {
    /// **Its finding**: the root, its blocks' offsets, and the partitions
    /// they hold, each once in file order — `None` where a block's TOC entry
    /// names none, so any partition below the root may hold its rows.
    pub fn finding(&self) -> Diagnostic {
        let header_offsets = self.blocks.iter().map(|(block, _)| block.start().header()).collect();
        let mut partitions: Option<Vec<String>> = Some(Vec::new());
        for (_, held) in &self.blocks {
            let (Some(listed), Some(held)) = (partitions.as_mut(), held) else {
                partitions = None;
                break;
            };
            let held = held.qualified_name();
            if !listed.contains(&held) {
                listed.push(held);
            }
        }
        Diagnostic::partitions_through_root(
            self.root.database.clone(),
            self.root.qualified_name(),
            header_offsets,
            partitions,
        )
    }
}

/// **A partition whose rows are written through its root by `INSERT`
/// runs naming no columns, or the root's in its order, in another column
/// order than the root's**
/// ([`DumpIndex::reordered_partitions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderedPartition<'a> {
    /// The root, which every one of its runs names, in its database.
    pub root: TableName,
    /// The partition the runs' TOC entries name.
    pub partition: TableName,
    /// The root's columns as its DDL declares them, in order, generated ones
    /// included: the positions a run naming none fills (I99).
    pub root_columns: Vec<&'a str>,
    /// The partition's, likewise: the order `pg_dump` lists its values in
    /// (I101).
    pub partition_columns: Vec<&'a str>,
    /// Each run, in file order.
    pub runs: Vec<&'a Block>,
}

impl ReorderedPartition<'_> {
    /// **Its finding**: the root, the partition, both orders, and the runs'
    /// offsets.
    pub fn finding(&self) -> Diagnostic {
        let owned = |columns: &[&str]| columns.iter().map(|c| (*c).to_owned()).collect();
        Diagnostic::partition_columns_reordered(
            self.root.database.clone(),
            self.root.qualified_name(),
            self.partition.qualified_name(),
            owned(&self.root_columns),
            owned(&self.partition_columns),
            self.runs.iter().map(|run| run.address.header()).collect(),
        )
    }
}

impl DumpIndex {
    /// The DDL of `database`, where the map holds it
    /// ([`DumpMetadata::database`](crate::DumpMetadata::database)).
    pub fn ddl(&self, database: Option<&str>) -> Option<&DatabaseMetadata> {
        self.metadata.as_deref().and_then(|metadata| metadata.database(database))
    }

    /// The databases the map holds, each once: every one the DDL names, in
    /// the order it states them, then any a block or an `INSERT` run holds
    /// rows in that it does not — the unnamed database of a plain dump, or one whose catalog blocks
    /// alone name it (TS2). So an unnamed database is one only where a block
    /// is in it: the stretch of a `pg_dumpall` file before its first
    /// `\connect`, holding roles and no table, is not one.
    pub fn databases(&self) -> Vec<Option<&str>> {
        let named = self
            .metadata
            .iter()
            .flat_map(|metadata| &metadata.databases)
            .filter_map(|db| db.name.as_deref().map(Some));
        let holding = self.listed().map(|(database, ..)| database);
        let mut databases = Vec::new();
        for database in named.chain(holding) {
            if !databases.contains(&database) {
                databases.push(database);
            }
        }
        databases
    }

    /// The blocks among `spans` a pass has read, `COPY` blocks and `INSERT`
    /// runs alike ([`RowSyntax`]), in file order — a filtered view, not a
    /// stored field, so a block's byte offsets have exactly one owner
    /// (`docs/design/decisions.md`, "D34"). What is concluded from them alone
    /// is concluded of what was read: a map may list others
    /// ([`Self::listed`]).
    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.blocks_with_database().map(|(_, block)| block)
    }

    /// [`Self::blocks`], each beside the database its span records — the one
    /// place a block's database is stored (`docs/design/decisions.md`, "D34").
    pub fn blocks_with_database(&self) -> impl Iterator<Item = (Option<&str>, &Block)> {
        self.listed().filter_map(|(database, block, _)| Some((database, block.read()?)))
    }

    /// The blocks the map lists that no pass has read, in file order.
    pub fn unread(&self) -> impl Iterator<Item = &UnreadBlock> {
        self.spans.iter().filter_map(|span| match listed_block(span)? {
            ListedBlock::Unread(block) => Some(block),
            ListedBlock::Read(_) => None,
        })
    }

    /// Every block the map lists, read or not, in file order, beside the
    /// database its span records and
    /// the table it holds rows for, where that is not the one its header
    /// names: the partition a block written through its partition root
    /// holds, which its TOC entry names (I2), or `None` where it carries
    /// none.
    pub fn listed(
        &self,
    ) -> impl Iterator<Item = (Option<&str>, ListedBlock<'_>, Option<TableName>)> {
        self.spans.iter().filter_map(|span| {
            let block = listed_block(span)?;
            let database = span.database.as_deref();
            let held = block
                .partition_root()
                .and(span.toc.as_ref())
                .filter(|toc| toc.kind == "TABLE DATA")
                .map(|toc| TableName {
                    database: database.map(str::to_owned),
                    schema: toc.schema.clone(),
                    table: toc.name.clone(),
                });
            Some((database, block, held))
        })
    }

    /// **Every partition root blocks are written through** (I2), each once,
    /// in the order its first such block appears, beside those blocks: what
    /// a read of each partition below it refuses on, which partition a row
    /// belongs to not being read, and what its finding names
    /// ([`ThroughRoot::finding`], `docs/design/decisions.md`, "D136").
    pub fn through_roots(&self) -> Vec<ThroughRoot<'_>> {
        let mut roots: Vec<ThroughRoot<'_>> = Vec::new();
        for (database, block, held) in self.listed() {
            if block.partition_root().is_none() {
                continue;
            }
            let root = TableName::of(database, block.header());
            let at = match roots.iter().position(|through| through.root == root) {
                Some(at) => at,
                None => {
                    roots.push(ThroughRoot { root, blocks: Vec::new() });
                    roots.len() - 1
                }
            };
            roots[at].blocks.push((block, held));
        }
        roots
    }

    /// **Every partition whose values a run reads in its root's column order
    /// where `pg_dump` wrote them in its own** (I101), each once, in the order
    /// its first such run appears, beside those runs: a run holding rows,
    /// written through a root, whose TOC entry names the partition and whose
    /// columns are the root's in the root's order — a run naming none, as
    /// plain `--inserts` writes, `--column-inserts` naming the partition's
    /// own — where the DDL declares both and their orders differ. A run of no
    /// rows reads no value in either order, and one no pass has read is
    /// counted once one has. A hand-written run naming the
    /// root's columns in the root's order is counted too, its values being
    /// read as the finding says (`docs/design/decisions.md`, "D178").
    pub fn reordered_partitions(&self) -> Vec<ReorderedPartition<'_>> {
        let mut reordered: Vec<ReorderedPartition<'_>> = Vec::new();
        for (database, run, held) in self.listed() {
            // `held` is the partition only where the run is written through a
            // root.
            let (Some(run), Some(partition)) = (run.read(), held) else { continue };
            if !run.syntax.is_insert() {
                continue;
            }
            let Some(ddl) = self.ddl(database).filter(|_| run.record.row_count > 0) else {
                continue;
            };
            let root = TableName::of(database, &run.header);
            let (root_name, partition_name) = (root.qualified_name(), partition.qualified_name());
            if !ddl.tables.contains_key(&root_name) || !ddl.tables.contains_key(&partition_name) {
                continue;
            }
            let (root_declared, partition_declared) =
                (ddl.declared_columns(&root_name), ddl.declared_columns(&partition_name));
            let root_columns: Vec<&str> = root_declared.iter().map(|c| c.name.as_str()).collect();
            let partition_columns: Vec<&str> =
                partition_declared.iter().map(|c| c.name.as_str()).collect();
            let listed = root_declared.iter().filter(|c| !c.generated).map(|c| c.name.as_str());
            let in_root_order = listed.eq(run.header.columns.iter().map(String::as_str));
            if root_columns == partition_columns || !in_root_order {
                continue;
            }
            match reordered.iter_mut().find(|r| r.root == root && r.partition == partition) {
                Some(found) => found.runs.push(run),
                None => reordered.push(ReorderedPartition {
                    root,
                    partition,
                    root_columns,
                    partition_columns,
                    runs: vec![run],
                }),
            }
        }
        reordered
    }

    /// Every table this map lists a block for, each once, in the order its
    /// first block appears.
    pub fn tables(&self) -> Vec<TableName> {
        let mut seen = BTreeSet::new();
        self.listed()
            .map(|(database, block, _)| TableName::of(database, block.header()))
            .filter(|name| seen.insert(name.clone()))
            .collect()
    }

    /// The blocks of exactly `table` a pass has read, in file order.
    pub fn blocks_of<'a>(&'a self, table: &'a TableName) -> impl Iterator<Item = &'a Block> {
        self.blocks_with_database()
            .filter(move |(database, b)| table.names(*database, &b.header))
            .map(|(_, block)| block)
    }

    /// The heap every block's statistics hold, a run's among them
    /// ([`BlockStatistics::heap_bytes`]) — what a mapping pass bills
    /// for the statistics a cache handed it, and what a caller holding this
    /// map resident bills for keeping them.
    pub fn statistics_heap_bytes(&self) -> u64 {
        self.blocks()
            .filter_map(|block| block.record.statistics.as_deref())
            .map(BlockStatistics::heap_bytes)
            .sum()
    }

    /// The rows of every block a pass has read.
    pub fn total_rows(&self) -> u64 {
        self.blocks().map(|b| b.record.row_count).sum()
    }

    /// Whether this scan reached the end of a `size`-byte file — the test
    /// that decides when a whole-file fact may be believed.
    /// [`roles`](Self::roles), [`tablespaces`](Self::tablespaces) and a
    /// **reported** table schema carry that partiality; a **streamed** schema
    /// is not gated on it, committing over exactly the blocks it will replay
    /// (`docs/design/decisions.md`, "D34", "D35"). The caller always has
    /// `size` already. Every block is then listed, and may yet be unread
    /// ([`Self::unread`]).
    pub fn is_complete(&self, size: u64) -> bool {
        self.scanned_through >= size
    }

    /// **Whether the map lists every block of its file**, whose length is
    /// `size` where it is known: an archive's always, its table of contents
    /// listing them from its open, whether or not its end is known
    /// (`docs/design/decisions.md`, "D303", "D315"); a plain dump's once its
    /// scan reaches the end, never while that end is not known
    /// ([`Self::is_complete`]).
    pub fn is_whole(&self, size: Option<u64>) -> bool {
        self.archive.is_some() || size.is_some_and(|size| self.is_complete(size))
    }
}

/// **The block `span` holds**, a `COPY` block or an `INSERT` run, read or
/// not.
fn listed_block(span: &Span) -> Option<ListedBlock<'_>> {
    match &span.body {
        SpanBody::Data(DataBlock::Rows(block)) => Some(ListedBlock::Read(block)),
        SpanBody::Data(DataBlock::Unread(block)) => Some(ListedBlock::Unread(block)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
