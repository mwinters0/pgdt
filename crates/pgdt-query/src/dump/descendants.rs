//! A table read with its descendants, as `SELECT … FROM <table>` reads it
//! on the server (`docs/design/decisions.md`, "D131"): which tables a map
//! lists — each a block holds rows for, and each declared ancestor of one —
//! and the blocks a read of one reads, its own and every descendant's, or
//! why it is refused, read with them or alone.
//!
//! **The rule is PostgreSQL's, every descendant's alike**, not TimescaleDB's
//! alone, which would leave a partitioned root empty. A descendant is one
//! more block to prune by its statistics, at least as tight as any declared
//! bound (I86), so no `CHECK`, partition bound or `dimension_slice` is read
//! for pruning: that would be a second proof path serving only the cold and
//! declined cases, reopened only by a figure showing a cold parent query
//! matters. A descendant that cannot be read refuses its parent rather than
//! the rest being read and the gap reported, a short answer being a wrong
//! one. Every table, a chunk included, stays listed under its own name, as
//! on the server: leaving chunks out would make the catalog disagree with
//! the server's.

use std::collections::BTreeSet;

use pgdt_core::{Error, Position};
use pgdt_model::timescaledb::records_rows;
use pgdt_model::{Block, BlockId, Construct, DumpIndex, ListedBlock, StatementLine, TableName};

use super::hypertables::{ReadNotes, Verdict};
use crate::options::{Inheritance, MajorFloor};

/// The table a key of [`DatabaseMetadata::tables`] names, in `database`: its
/// schema up to the first `.`, as [`pgdt_core::BlockHeader::matches`] splits a
/// qualified name.
pub(super) fn declared_name(database: Option<&str>, key: &str) -> TableName {
    let (schema, table) = match key.split_once('.') {
        Some((schema, table)) => (Some(schema.to_owned()), table.to_owned()),
        None => (None, key.to_owned()),
    };
    TableName { database: database.map(str::to_owned), schema, table }
}

/// **Every table `index` lists, each once**: each table a block, read or
/// not, holds rows for — the one its header names, and the partition a block
/// written through its root holds, an `INSERT` run's included — each preceded
/// by every ancestor its database declares and no earlier block listed, in
/// the reverse of `DatabaseMetadata::ancestors`' nearest-first order: a
/// chain's outermost first, though of two parents one inheriting from the
/// other, that one ahead of its own parent. So a partitioned table, which
/// `pg_dump` writes no block for, is listed where its first descendant's
/// block is, and every table is in the order its first block, or its first
/// descendant's, appears.
pub(super) fn listed_tables(index: &DumpIndex) -> Vec<TableName> {
    let mut seen = BTreeSet::new();
    let mut listed = Vec::new();
    for (database, block, held) in index.listed() {
        let named = TableName::of(database, block.header());
        for name in std::iter::once(named).chain(held) {
            let declared = index.ddl(database);
            let ancestors = declared.map(|db| db.ancestors(&name.qualified_name()));
            for ancestor in ancestors.into_iter().flatten().rev() {
                let ancestor = declared_name(database, ancestor);
                if seen.insert(ancestor.clone()) {
                    listed.push(ancestor);
                }
            }
            if seen.insert(name.clone()) {
                listed.push(name);
            }
        }
    }
    listed
}

/// What a read of one table reads ([`table_read`]).
pub(super) struct TableRead {
    /// Its own blocks and every descendant's, in file order.
    pub(super) blocks: Vec<Block>,
    /// The blocks written through a partition root above it that hold its
    /// rows or its descendants', in file order: what a partitioned table below its
    /// root, holding no block, settles its columns from when read alone.
    pub(super) through: Vec<Block>,
    /// **The blocks to read before a read of it under some mode can be made**,
    /// those no pass has read and nothing else refuses it ahead of: its
    /// database's TimescaleDB catalog's alone where any of those is unread,
    /// since what they say may refuse it, and otherwise those its rows or its
    /// columns need.
    pub(super) unread: BTreeSet<BlockId>,
    /// Why a read of it cannot be made, under each mode, where it cannot.
    pub(super) refused: Refusals,
    /// What a read of it hears of TimescaleDB's catalog, under each mode.
    pub(super) notes: ReadNotes,
}

/// **Why a read of a table refuses**, under each [`Inheritance`] mode and
/// each [`MajorFloor`]: a table is resolved once and read under any
/// (`docs/design/decisions.md`, "D132", "D186"), so each is settled with its
/// blocks.
#[derive(Debug, Clone, Default)]
pub(super) struct Refusals {
    /// Read with its descendants: an `INSERT` run holding its rows or a
    /// descendant's holds a statement no read under its floor takes as
    /// written, blocks written through a partition root other than it hold
    /// them, a block it needs is unread ([`Refused::NotRead`]), a chunk it
    /// reaches is compressed, or its database's TimescaleDB catalog does not
    /// read.
    descendants: Refusing,
    /// Read alone: such a run or such blocks hold its own rows — a
    /// partitioned table holds none (I93), so it never refuses on blocks
    /// through a root — a block it needs is unread, or it is a compressed
    /// chunk.
    only: Refusing,
}

impl Refusals {
    /// The refusal of a read of `table` under `inheritance` and `floor`,
    /// where it refuses.
    pub(super) fn of(
        &self,
        table: &TableName,
        inheritance: Inheritance,
        floor: MajorFloor,
    ) -> Option<Error> {
        let refusing = match inheritance {
            Inheritance::Descendants => &self.descendants,
            Inheritance::Only => &self.only,
        };
        match refusing.unread_under(floor) {
            Some(unread) => Some(unread.refusal(table)),
            None => refusing.other.as_ref().map(|refused| refused.refusal(table, inheritance)),
        }
    }

    /// Whether a read under either mode is made, under the floor reading
    /// most.
    pub(super) fn reads_either(&self) -> bool {
        let reads = |refusing: &Refusing| {
            refusing.unread_under(MajorFloor::NEWEST).is_none() && refusing.other.is_none()
        };
        reads(&self.descendants) || reads(&self.only)
    }
}

/// Why a read of a table refuses under one [`Inheritance`] mode.
#[derive(Debug, Clone, Default)]
struct Refusing {
    /// The statements of the `INSERT` runs it reads that a read takes under
    /// no floor or only under one, in file order: each run's first unread
    /// and its first holding a `\v` (`docs/design/decisions.md`, "D177").
    unread: Vec<Unread>,
    /// Why it refuses where no such statement does first.
    other: Option<Refused>,
}

impl Refusing {
    /// The first statement a read under `floor` does not take, where there
    /// is one.
    fn unread_under(&self, floor: MajorFloor) -> Option<&Unread> {
        self.unread.iter().find(|unread| !floor.reads(unread.construct))
    }

    /// Whether it refuses for blocks no pass has read.
    fn not_read(&self) -> bool {
        matches!(self.other, Some(Refused::NotRead { .. }))
    }
}

/// **A statement of an `INSERT` run a read may not take as written**,
/// beginning on file line `line`, at `offset`, for what `construct`
/// describes.
#[derive(Debug, Clone)]
struct Unread {
    line: u64,
    offset: Position,
    construct: Construct,
}

impl Unread {
    /// The refusal of a read of `table` it stops, naming the floor that
    /// reads it, where one does.
    fn refusal(&self, table: &TableName) -> Error {
        Error::InsertStatementUnread {
            table: table.qualified_name(),
            line: self.line,
            offset: self.offset.clone(),
            construct: self.construct.describe().to_owned(),
            floor: MajorFloor::reading(self.construct).map(MajorFloor::major),
        }
    }

    /// The statements of `runs`, in file order, a read under some floor
    /// does not take as written: each run's first unread and its first
    /// holding a `\v`, which a floor of 17 reads.
    fn of(runs: &[&Block]) -> Vec<Self> {
        let mut found: Vec<Self> = runs
            .iter()
            .flat_map(|run| {
                let record = &run.record;
                let unread = record.unread_statement.map(|u| (u.line, u.construct));
                let vertical_tab =
                    record.vertical_tab_statement.map(|line| (line, Construct::VerticalTab));
                let address = run.address.clone();
                unread.into_iter().chain(vertical_tab).map(
                    move |(StatementLine { offset, lines }, construct)| Self {
                        line: address.line.after(lines).get(),
                        offset: address.header().at(address.data_offset + offset),
                        construct,
                    },
                )
            })
            .collect();
        found.sort_by(|a, b| a.offset.cmp(&b.offset));
        found
    }
}

/// **Why a read of a table is refused**, under one mode.
#[derive(Debug, Clone)]
enum Refused {
    /// Blocks written through `root` hold its rows, or a descendant's, which
    /// the partition key's bounds alone tell apart.
    Through { root: String, header_offsets: Vec<Position> },
    /// This many blocks it needs are listed and no pass has read them: those
    /// holding the rows it reads, or whose header its columns are settled
    /// from, and its database's TimescaleDB catalog's, without which nothing
    /// says which of its rows are compressed (`docs/design/decisions.md`,
    /// "D302").
    NotRead { blocks: usize },
    /// TimescaleDB chunks it reaches hold rows compressed.
    Compressed { chunks: Vec<String> },
    /// It may be a hypertable, and its database's catalog does not read.
    CatalogUnreadable { missing: Vec<String>, malformed: Vec<String> },
}

impl Refused {
    /// The refusal of a read of `table` under `inheritance`.
    fn refusal(&self, table: &TableName, inheritance: Inheritance) -> Error {
        let table = table.qualified_name();
        match self {
            Refused::Through { root, header_offsets } => Error::PartitionThroughRoot {
                table,
                root: root.clone(),
                header_offsets: header_offsets.clone(),
                inheritance_only: inheritance == Inheritance::Only,
            },
            Refused::NotRead { blocks } => Error::BlocksNotRead { table, blocks: *blocks },
            Refused::Compressed { chunks } => {
                Error::CompressedChunks { table, chunks: chunks.clone() }
            }
            Refused::CatalogUnreadable { missing, malformed } => {
                Error::TimescaleCatalogUnreadable {
                    table,
                    missing: missing.clone(),
                    malformed: malformed.clone(),
                }
            }
        }
    }

    /// Blocks written through a root, refusing a read of what they hold: the
    /// first's root, every one's address; `None` where there are none.
    fn through(blocks: &[(String, ListedBlock<'_>)]) -> Option<Self> {
        let (root, _) = blocks.first()?;
        let header_offsets = blocks.iter().map(|(_, block)| block.start().header()).collect();
        Some(Self::Through { root: root.clone(), header_offsets })
    }

    /// Unread blocks, refusing a read needing them; `None` where there are
    /// none.
    fn not_read(blocks: usize) -> Option<Self> {
        (blocks > 0).then_some(Self::NotRead { blocks })
    }

    /// Compressed chunks, refusing a read reaching them; `None` where there
    /// are none.
    fn compressed(chunks: Vec<String>) -> Option<Self> {
        (!chunks.is_empty()).then_some(Self::Compressed { chunks })
    }
}

/// **What a read of `name` reads**: every block of it and of each table its
/// database declares a descendant of it, an `INSERT` run's as a `COPY`
/// block's, in file order, that a pass has read — and, for each mode it may
/// be read in, how many it needs that none has, the statements of those runs
/// a read under some floor does not take as written, or the blocks written
/// through a partition root that refuse it, a run's among them, or the
/// TimescaleDB catalog's verdict that does ([`Refusals`], [`Verdict`]), and
/// what a read of it hears of that catalog ([`ReadNotes`]).
///
/// deficiency: KD158 — a `--load-via-partition-root` dump's partitions
/// refuse under their own names, read with their descendants or alone, and
/// each partitioned table below its root refuses read with its descendants
/// (`Error::PartitionThroughRoot`): a restore routes each row to the
/// partition whose bound admits it, comparing the partition key under its
/// operator classes and collations (I86), which nothing here evaluates. The
/// root read with its descendants is whole, and a partitioned table read
/// alone reads no row (I93). **(c) unowned**; promoted by `roadmap.md`'s
/// Future item "Rows routed to their partitions".
pub(super) fn table_read(index: &DumpIndex, name: &TableName) -> TableRead {
    let database = name.database.as_deref();
    let qualified = name.qualified_name();
    let declared = index.ddl(database);
    let descendants: Vec<TableName> = declared
        .map(|db| db.descendants(&qualified))
        .into_iter()
        .flatten()
        .map(|key| declared_name(database, key))
        .collect();
    // A partitioned table holds no row of its own, wherever a block written
    // through its root may hold its partitions' (I93).
    let partitioned = declared.is_some_and(|db| db.has_partitions(&qualified));
    let reads = |table: &TableName| table == name || descendants.contains(table);
    // A block a TOC entry names no partition for (`KD1`) may hold any of its
    // root's partitions' rows.
    let below = |root: &TableName| {
        declared
            .is_some_and(|db| db.descendants(&root.qualified_name()).contains(&qualified.as_str()))
    };
    let (mut blocks, mut through) = (Vec::new(), Vec::new());
    // Blocks through another root holding this table's rows or a
    // descendant's, and those of them that may hold its own.
    let (mut through_any, mut through_own) = (Vec::new(), Vec::new());
    // Each run read, and those holding its own rows.
    let (mut runs_any, mut runs_own) = (Vec::new(), Vec::new());
    // The blocks of those it reads no pass has read, and those of them
    // holding its own rows.
    let (mut unread_any, mut unread_own) = (Vec::new(), Vec::new());
    for (in_database, block, _) in index.listed() {
        let named = TableName::of(in_database, block.header());
        if in_database != database || !reads(&named) {
            continue;
        }
        let Some(block) = block.read() else {
            let id = block.start().id();
            if named == *name && block.partition_root().is_none() {
                unread_own.push(id.clone());
            }
            unread_any.push(id);
            continue;
        };
        if block.syntax.is_insert() {
            // deficiency: KD198 — a run written through a root names the
            // root, so a partitioned root read alone takes the run's unread
            // statements as its own, though the run holds the partition
            // `listed` pairs it with and the root no rows (I93): `only`
            // refuses where it should read none. **(c) unowned**; promoted by a
            // `--load-via-partition-root` `--inserts` dump holding a
            // statement no read takes.
            if named == *name {
                runs_own.push(block);
            }
            runs_any.push(block);
        }
        blocks.push(block.clone());
    }
    // The roots the map's findings name, a run written through one among
    // its blocks; and those of them no pass has read.
    let mut unread_through = Vec::new();
    let roots = index.through_roots().into_iter().flat_map(|root| {
        let blocks = root.blocks.into_iter();
        blocks.map(move |(block, held)| (root.root.clone(), block, held))
    });
    for (root, block, held) in roots {
        if root.database.as_deref() != database || reads(&root) {
            continue;
        }
        if !held.as_ref().map_or_else(|| below(&root), reads) {
            continue;
        }
        let at = (root.qualified_name(), block);
        let own = match &held {
            Some(held) => held == name,
            None => !partitioned,
        };
        if own {
            through_own.push(at.clone());
        }
        through_any.push(at);
        match block.read() {
            Some(block) => through.push(block.clone()),
            None => unread_through.push(block.start().id()),
        }
    }
    // In file order, whichever root each is written through.
    through.sort_by_key(|block| block.address.id());
    through_any.sort_by_key(|(_, block)| block.start().id());
    through_own.sort_by_key(|(_, block)| block.start().id());
    let mut refused = Refusals {
        descendants: Refusing {
            unread: Unread::of(&runs_any),
            other: Refused::through(&through_any),
        },
        only: Refusing { unread: Unread::of(&runs_own), other: Refused::through(&through_own) },
    };
    let verdict = Verdict::of(index, database, declared);
    let catalog = verdict.as_ref().map_or(0, Verdict::unread);
    let mut notes = ReadNotes::default();
    if let Some(verdict) = verdict {
        // A compressed chunk refuses read by its own name under either mode,
        // and every table reading it with its descendants.
        let names: Vec<String> = descendants.iter().map(TableName::qualified_name).collect();
        let reached = std::iter::once(qualified.as_str()).chain(names.iter().map(String::as_str));
        let own = verdict.compressed([qualified.as_str()]);
        refused.only.other = refused.only.other.or_else(|| Refused::compressed(own));
        let reached = verdict.compressed(reached);
        refused.descendants.other =
            refused.descendants.other.or_else(|| Refused::compressed(reached));
        if let Some((missing, malformed)) =
            verdict.unreadable_refusal(&qualified, !descendants.is_empty())
        {
            let unreadable = Refused::CatalogUnreadable {
                missing: missing.to_vec(),
                malformed: malformed.to_vec(),
            };
            refused.descendants.other = refused.descendants.other.or(Some(unreadable));
        }
        notes = verdict.notes(&qualified, &names, declared);
    }
    // What each mode needs read: its rows' blocks — and, read alone with none
    // of its own, those its columns are settled from (`Table::columns_from`)
    // — and the catalog, which says nothing until it is. Asked last: a read
    // refused whatever its blocks hold needs none of them.
    if blocks.is_empty() && unread_own.is_empty() {
        unread_own = if unread_any.is_empty() { unread_through } else { unread_any.clone() };
    }
    let mut unread = BTreeSet::new();
    for (refusing, blocks) in
        [(&mut refused.descendants, unread_any), (&mut refused.only, unread_own)]
    {
        if refusing.other.is_none() {
            refusing.other = Refused::not_read(blocks.len() + catalog);
            unread.extend(blocks);
        }
    }
    if catalog > 0 && [&refused.descendants, &refused.only].iter().any(|of| of.not_read()) {
        unread = unread_catalog(index, database);
    }
    TableRead { blocks, through, unread, refused, notes }
}

/// The blocks of `database`'s TimescaleDB catalog a verdict reads the rows of
/// and no pass has read, as many as [`Verdict::unread`] counts.
fn unread_catalog(index: &DumpIndex, database: Option<&str>) -> BTreeSet<BlockId> {
    let unread = index.listed().filter(|(within, block, _)| {
        *within == database && block.read().is_none() && records_rows(block.header())
    });
    unread.map(|(_, block, _)| block.start().id()).collect()
}
