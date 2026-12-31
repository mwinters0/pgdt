//! A cold query's mapping pass, whole: the map an open's cache holds
//! extended until one table is settled, the census a metadata-level table
//! lacks read for it, and that table handed back as the [`Table`] a complete
//! map's would be (`docs/design/decisions.md`, "D48", "D49").

use std::sync::Arc;

use pgdt_codec::SchemaMode;
#[cfg(feature = "introspect")]
use pgdt_core::internal::statistics_loaded;
use pgdt_core::{BlockHeader, Error, Result};
use pgdt_dump::cache::{CacheWriter, Opened, SourceWatch};
use pgdt_dump::internal::{Prepass, announce_read_loop, scan_preamble};
use pgdt_dump::{ReadOptions, attach_text};
use pgdt_io::{Arrangement, OwnedSource, ReadingRun, RowWork};
use pgdt_mapping::internal::{
    Carved, MapStop, Pass, PassContext, ReadContext, Reread, Target, Width, map_forward,
    read_unread, reread_rows, splice,
};
use pgdt_model::timescaledb::TimescaleDb;
use pgdt_model::{Archive, Block, DumpIndex, DumpMetadata, TableName, UnreadBlock};
use tokio_util::sync::CancellationToken;

use super::descendants::{TableRead, declared_name, listed_tables, table_read};
use super::{Table, TableSelector, select};
use crate::options::ScanExtent;

/// What the pass settled: the table, what a read of it reads, the DDL to
/// type its blocks against, and the map's archive, its entries placed as far as
/// the pass went.
type Settled = (TableName, TableRead, Option<Arc<DumpMetadata>>, Option<Arc<Archive>>);

impl Table {
    /// **A cold query's one table**: the dump `opened` opened, its map
    /// extended from wherever its cache stops — in `read`'s chunks under
    /// `arrangement`, saving through the open's writer as it goes, and not at
    /// all where another run writes the cache — until the table `selector` selects is
    /// settled, or to the file's end under [`ScanExtent::Full`]; then that
    /// table, as [`Dump::table`](crate::Dump::table) would hand it back over a
    /// complete map, sharing the open's source and watch. `None` where the
    /// map reached selects no table, and [`Error::AmbiguousTable`] where it
    /// selects several, naming each.
    ///
    /// **It maps and yields no row**: rows come from the plan's streams, the
    /// table's bytes read again there (`docs/design/decisions.md`, "D48").
    /// The first database's preamble is captured first, whatever is selected
    /// (`docs/design/decisions.md`, "D30"). Under [`ScanExtent::UntilTargetSettled`]
    /// a conflicting table past where the pass stopped is never seen
    /// (`KD6`, at [`ScanExtent`]).
    ///
    /// **Over an archive it reads the blocks the table needs that no pass
    /// has**, and no other table's: its own and its descendants', after the
    /// catalog's in a TimescaleDB database, whose verdict may refuse it —
    /// walked to where the archive does not say where they are ("D307"). They
    /// are saved as a plain dump's are, so the next query reads their rows
    /// alone (`docs/design/decisions.md`, "D304").
    ///
    /// **A table the map holds at the metadata level is read again for its
    /// census** under [`SchemaMode::Typed`], as this pass would have censused
    /// it, which the table holds for this query alone — the map and the cache
    /// keep the level a parse gave them, so the price is a second read of the
    /// table each time (`docs/design/decisions.md`, "D35"). A table settled
    /// under [`SchemaMode::Strings`] holds none, and its plan under
    /// [`SchemaMode::Typed`] refuses as a complete map's does.
    ///
    /// **Its readers draw on `arrangement`'s ledger** for what they hold
    /// past their chunk, as [`map_file`](pgdt_mapping::map_file)'s do: the
    /// census's counted container a block's row holds whole, and the census
    /// read again for a metadata-level table (`docs/design/decisions.md`,
    /// "D157", "D158"). The arrangement is the pass's own, carved around the
    /// statistics its cache hands it; the replay's is another, carved once
    /// the table is settled.
    ///
    /// **It learns no [`Inheritance`](crate::Inheritance) mode**: a table any
    /// descendant is declared for is settled with them, so the table it hands
    /// back is read under either, as a complete map's is
    /// (`docs/design/decisions.md`, "D132").
    ///
    /// **`cancel` is the caller's ask that the pass stop**, polled as a
    /// mapping pass polls it (`docs/design/decisions.md`, "D26"): a pass it
    /// stops saves what it holds and answers [`Error::ScanCancelled`], the
    /// table being unsettled. A caller that never stops one passes a token it
    /// never fires. A plain dump's source is not handed it, so a
    /// remote read in flight finishes before the next chunk's poll; an
    /// archive's entries are.
    pub async fn settle(
        opened: Opened,
        selector: &TableSelector,
        read: ReadOptions,
        arrangement: &Arrangement,
        extent: ScanExtent,
        schema_mode: SchemaMode,
        cancel: &CancellationToken,
    ) -> Result<Option<Table>> {
        let Opened { source, watch, cache, contents, writer, .. } = opened;
        watch.require_checkable(source.dump())?;
        // Before the first read: a source whose decode the file sizes as it
        // reads checks it against the pass's floor (`docs/design/decisions.md`, "D289").
        source.hint_floor(arrangement.ledger().run_floor());
        let width = Width::of(arrangement);
        let pass = ColdPass {
            source: &source,
            watch: &watch,
            writer: &writer,
            options: read,
            run: ReadingRun::new(arrangement.parallelism()),
            arrangement,
            cancel,
            width: &width,
        };
        let index = cache.into_map(contents);
        let settled = pass.settle(index, selector, extent, schema_mode).await;
        let settled = watch.attribute(source.dump(), settled).await?;
        let watch = Arc::new(watch);
        Ok(settled.map(|(name, read, metadata, archive)| Table {
            source,
            archive,
            watch,
            metadata,
            name,
            blocks: read.blocks,
            through: read.through,
            refused: read.refused,
            notes: read.notes,
        }))
    }
}

/// What the pass reads under: the open's source, watch and writer, the
/// caller's read options and token, the run it is, and the caller's arrangement,
/// whose ledger its readers draw a line held past its chunk from.
struct ColdPass<'a> {
    source: &'a OwnedSource,
    watch: &'a SourceWatch,
    writer: &'a CacheWriter,
    options: ReadOptions,
    run: ReadingRun,
    arrangement: &'a Arrangement,
    cancel: &'a CancellationToken,
    /// The pass's lap width (`docs/design/decisions.md`, "D201").
    width: &'a Width,
}

impl ColdPass<'_> {
    /// [`Table::settle`] once its watch is open, which then attributes any
    /// failure: building forward from what the open held.
    async fn settle(
        &self,
        mut index: DumpIndex,
        selector: &TableSelector,
        extent: ScanExtent,
        schema_mode: SchemaMode,
    ) -> Result<Option<Settled>> {
        let (source, watch, writer) = (self.source, self.watch, self.writer);
        let source_extent = source.extent().await?;
        // The one statistics term a query has: it keeps no account, so nothing
        // else says what the cache handed it.
        #[cfg(feature = "introspect")]
        statistics_loaded(index.statistics_heap_bytes());

        // The first database's preamble is captured before anything else runs,
        // whatever table this call settles (`docs/design/decisions.md`, "D30").
        // A disabled cache still runs the scan, its save a no-op. Persisted
        // immediately, so it survives a caller that drops the pass after it.
        let first_db_preamble_known = index
            .metadata
            .as_ref()
            .and_then(|m| m.databases.first())
            .is_some_and(|db| db.preamble_complete);
        // The pass is one run from its first read, each read loop registering
        // it again; one that reads nothing, its map settling the table, is
        // registered nowhere, a plan being made by it.
        let _registered = (!first_db_preamble_known).then(|| self.run.register(source));
        if !first_db_preamble_known {
            // The prepass's spans are kept, not discarded: they tile
            // `[0, preamble_end)`, which is the prefix `map_forward` splices
            // its own output onto.
            match scan_preamble(source, self.options, &self.run).await? {
                Prepass::Preamble(preamble) => {
                    index.metadata = Some(Arc::new(preamble.metadata));
                    // Asked again: a source whose end was open at the start may
                    // have met it in the preamble's reads.
                    let end = source.extent().await?.exact();
                    index.spans = preamble.spans;
                    splice(&mut index.spans, [], preamble.end, end);
                    index.roles.extend(preamble.roles);
                    index.tablespaces.extend(preamble.tablespaces);
                    if preamble.end >= index.scanned_through {
                        index.scanned_through = preamble.end;
                        index.standard_strings = preamble.standard_strings;
                        index.line = preamble.line;
                    }
                    attach_text(source.as_ref(), &mut index.spans).await?;
                    // A file holding no block is mapped whole here, and a map
                    // is saved as complete only once its reads are checked.
                    if end == Some(preamble.end) {
                        watch.finish(source).await?;
                    }
                }
                // The archive the scan met, whole as one an open reads is, the
                // pass building forward from it as from `contents`
                // (`docs/design/decisions.md`, "D316").
                Prepass::Archive(archive) => index = archive,
            }
            writer.save(watch, source, &index).await?;
        }
        // Extend the map until the selected table is settled. No rows come
        // out of this.
        let selects = |database: Option<&str>, header: &BlockHeader| {
            selector.selects_block(database, header.schema.as_deref(), &header.table)
        };
        let target: Option<Target<'_>> = match extent {
            ScanExtent::UntilTargetSettled if !reads_descendants(&index, selector) => {
                Some(&selects)
            }
            ScanExtent::UntilTargetSettled | ScanExtent::Full => None,
        };
        let ctx = PassContext {
            read: ReadContext {
                source: self.source,
                archive: None,
                options: self.options,
                run: self.run,
                ledger: self.arrangement.ledger(),
                cancel: self.cancel,
                extent: source_extent,
                width: self.width,
                carved: Carved::of(self.arrangement, source, source_extent, RowWork::Passed),
            },
            cache: writer,
            watch,
        };
        let stop = map_forward(&ctx, &mut index, target, Pass::Query).await?;
        if stop == MapStop::Interrupted {
            return Err(Error::ScanCancelled { scanned_through: index.scanned_through });
        }

        // Read *after* the mapping pass, not before it: `map_forward` states
        // the metadata at each `\connect`ed database's first block or run, so
        // the schema depends on the map and never on how far a replay has got.
        let metadata = index.metadata.clone();

        // One target per query (`docs/design/decisions.md`, "D49"): the
        // selector narrows the tables mapped to at most one before any block
        // is read again, so a would-be silent union across schemas or
        // databases errors instead. An ambiguous name among the tables mapped
        // errors before a single row goes out; one past an early stop is never
        // seen (`KD6`).
        let tables = listed_tables(&index);
        let Some(name) = select(&tables, selector)? else { return Ok(None) };
        // An archive's map lists every block and may have read none: those
        // this table needs are read now, no other's
        // (`docs/design/decisions.md`, "D304").
        let (mut read, mut saves) = (table_read(&index, name), false);
        while !read.unread.is_empty() {
            let wanted = |block: &UnreadBlock| read.unread.contains(&block.start.id());
            let run = read_unread(&ctx, &mut index, Pass::Query, &wanted).await?;
            if run.interrupted {
                return Err(Error::ScanCancelled { scanned_through: index.scanned_through });
            }
            (read, saves) = (table_read(&index, name), true);
        }
        if saves {
            ctx.cache.finish(watch, source, &index).await?;
        }
        if schema_mode == SchemaMode::Typed && read.refused.reads_either() {
            let database = name.database.as_deref();
            // A table holding no block settles its columns, read alone, from
            // the blocks written through its root (`Table::schema`).
            let blocks = match read.blocks.is_empty() {
                true => &mut read.through,
                false => &mut read.blocks,
            };
            let over = ReadContext { archive: index.archive.as_deref(), ..ctx.read };
            self.census(&over, metadata.as_ref(), database, blocks).await?;
        }
        // **A streamed schema needs no completeness test**
        // (`docs/design/decisions.md`, "D34"): the pass has finished and the
        // blocks are fixed, so the census the plan unions over them is the
        // evidence for exactly the rows its streams will hand back
        // (`docs/design/decisions.md`, "D35").
        Ok(Some((name.clone(), read, metadata, index.archive.clone())))
    }

    /// **A query's cold semantics over a table the map holds at the metadata
    /// level** (`docs/design/decisions.md`, "D35"): each of `blocks` holding
    /// no census is read again for one under `read`, as this pass would have
    /// censused it, and holds it for this query alone.
    async fn census(
        &self,
        read: &ReadContext<'_>,
        metadata: Option<&Arc<DumpMetadata>>,
        database: Option<&str>,
        blocks: &mut [Block],
    ) -> Result<()> {
        let lacking: Vec<usize> =
            (0..blocks.len()).filter(|&i| blocks[i].record.census.is_none()).collect();
        let Some(&first) = lacking.first() else { return Ok(()) };
        tracing::info!(
            table = blocks[first].header.qualified_name(),
            blocks = lacking.len(),
            "table mapped at the metadata level: reading its rows again for this query's census",
        );
        let _registered = announce_read_loop(self.source, self.options, &self.run);
        let mut arrangement_reported = false;
        for at in lacking {
            let path = self.writer.path();
            let reported = &mut arrangement_reported;
            let census = Reread::Censuses;
            let record = reread_rows(read, path, metadata, database, &blocks[at], census, reported);
            let Some(record) = record.await? else {
                return Err(Error::ScanCancelled {
                    scanned_through: blocks[at].address.header_offset,
                });
            };
            // The map's record is shared: this query's copy is its own
            // (`docs/design/decisions.md`, "D168").
            Arc::make_mut(&mut blocks[at].record).census = record.census;
        }
        Ok(())
    }
}

/// Whether a table `selector` selects in the DDL `index` holds has a
/// descendant, whose blocks may lie anywhere past the table's own, so the
/// pass settling it runs to the file's end (`docs/design/decisions.md`,
/// "D131") — or, in a TimescaleDB database, an ancestor: it may be a chunk,
/// whose catalog blocks, which say whether its rows are compressed, may lie
/// past it too (`docs/design/decisions.md`, "D134"). A database the map has
/// not reached is a `\connect`'s, which runs the pass to the end already
/// (`docs/design/decisions.md`, "D49").
///
/// deficiency: KD160 — a database is TimescaleDB's here by the extension its
/// DDL creates or a catalog block the map already holds, so a dump holding
/// the catalog without the extension (`--table`, TS2) whose chunk's block
/// precedes the catalog's — its schema sorting before
/// `_timescaledb_catalog` — settles the chunk before its catalog is read:
/// compressed, it reads its own block alone where it should refuse
/// (`KD159`). The closure needing no new invariant runs every `INHERITS`
/// child's cold pass to the end in any database, a chunk being one, which
/// moves the cost onto every inheritance child. **(c) unowned**; promoted by
/// such a dump met in use.
///
/// deficiency: KD161 — a chunk's cold pass maps to the file's end wherever
/// its catalog lies, though the catalog precedes it wherever its schema sorts
/// after `_timescaledb_catalog`. A stop trusting no order is known: once the
/// chunk's block is mapped and the catalog's verdict can no longer change,
/// which bounds only a catalog stating its release (TS3) with each table its
/// recipe reads mapped, an inferred era reading columns of several tables and
/// whether others are there. It is
/// a stop decided over the index, beside the block-header [`Target`]
/// (`docs/design/decisions.md`, "D49"). A file with a `\connect` before the
/// chunk's block never stops early, so pays nothing, and a cached map pays it
/// once. **(c) unowned**;
/// promoted by a cold query by a chunk's name met in use.
// timescaledb: TS1 — a chunk is an inheritance child of its hypertable.
fn reads_descendants(index: &DumpIndex, selector: &TableSelector) -> bool {
    index.metadata.as_deref().is_some_and(|metadata| {
        metadata.databases.iter().any(|db| {
            let timescaledb = TimescaleDb::of(index, db.name.as_deref()).is_some();
            db.tables.keys().any(|key| {
                selector.selects(&declared_name(db.name.as_deref(), key))
                    && (!db.descendants(key).is_empty()
                        || timescaledb && !db.ancestors(key).is_empty())
            })
        })
    })
}
