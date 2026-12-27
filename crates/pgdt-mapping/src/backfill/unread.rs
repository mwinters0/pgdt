//! **The blocks a map lists that no pass has read, read** for the first time
//! (`docs/design/decisions.md`, "D302"): each as a mapping pass maps a block
//! it scans to, through its own source, the read finding where it ends and
//! recording what the pass asks of its rows.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, EntryName, Error, Result};
use pgdt_dump::internal::{
    EntryRead, announce_read_loop, entry_source, finish_block, inserts_whole, read_out,
};
use pgdt_io::OwnedSource;
use pgdt_model::{
    Archive, ArchiveFormat, Block, DataBlock, DumpIndex, DumpMetadata, Span, SpanBody, UnreadBlock,
};

use super::places::{Places, Walked, refused};
use super::{Rereads, cached_block_changed, read_copy, run};
use crate::context::{Gathering, PassContext, ReadContext};
use crate::open::{Pass, Policy};

/// What [`read_unread`] did.
pub struct UnreadRun {
    /// How many blocks it read for the first time.
    pub read: usize,
    /// How many it read again, a strict parse's check of a block an earlier
    /// run read unchecked.
    pub(crate) checked: usize,
    /// Whether the token stopped it, the map saved as far as it got.
    pub interrupted: bool,
}

/// **Read every block `index` lists that no pass has read and `wanted` asks
/// for**, in file order, each becoming a block its span holds, with the record
/// `pass` would have made mapping it, and saving through a `SaveThrottle` as
/// [`map_forward`](crate::forward::map_forward) does, so an interrupted run
/// keeps every block it finished. `index`'s DDL is the whole file's, which
/// each resolves against. A field PostgreSQL refuses fails it as it fails a
/// pass mapping the block.
///
/// **Where an archive does not say where an entry is, it is walked to** from
/// the last one placed (`Places`), and one read to its end places the next:
/// what either finds is the map's, so no later run finds it again
/// (`docs/design/decisions.md`, "D307"). **An archive's data that does not read
/// fails it with every block read before it saved**, one the file ends before
/// the end of among them, where the archive is what refuses it: any other
/// failure leaves what the last save held; a parse, which answers for the whole file, is failed
/// by the first such entry whether or not it holds a block. A directory's file
/// not whole condemns its own entry alone, so a parse reads every other first
/// (`docs/design/decisions.md`, "D312").
///
/// **Under a strict parse the blocks no strict parse checked are read again
/// among them**, each where it lies: a query may have read one past others
/// still unread, and the first field the parse refuses is the first in file
/// order. Over a file whose end is not known, `map_file` has checked them
/// already, ahead of every unread one.
pub async fn read_unread(
    ctx: &PassContext<'_>,
    index: &mut DumpIndex,
    pass: Pass<'_>,
    wanted: &(dyn Fn(&UnreadBlock) -> bool + Sync),
) -> Result<UnreadRun> {
    let archive = index.archive.clone();
    let ctx = &ctx.within(archive.as_deref());
    let mut places = Places::of(index);
    let mut read = read_listed(ctx, index, &mut places, pass, wanted).await;
    if let (Ok(run), Pass::Parse(_)) = (&mut read, pass)
        && !run.interrupted
    {
        match places.finish(ctx, index).await {
            Ok(finished) => run.interrupted = !finished,
            Err(error) => read = Err(error),
        }
    }
    match read {
        Ok(run) if run.interrupted => ctx.save(index).await.map(|()| run),
        Err(Error::ArchiveRefused(why)) => {
            places.bank(ctx, index).await?;
            // Large objects cut short may lie ahead of the block that met it.
            let first = index.archive.as_deref().and_then(|archive| archive.cut());
            Err(match (pass, first) {
                (Pass::Parse(_), Some(first)) if why.is_cut() => refused(index, first),
                _ => Error::ArchiveRefused(why),
            })
        }
        read => read,
    }
}

/// The entry holding the block `span` lists and no pass has read.
fn entry_of(span: &Span) -> Option<Arc<EntryName>> {
    match &span.body {
        SpanBody::Data(DataBlock::Unread(block)) => block.start.entry.clone(),
        _ => None,
    }
}

/// **The entry `name` whose block a read refused with `error`, where that
/// says its directory's file is not whole**: one ending before a `COPY`'s
/// `\.` does, which a plain dump's reader takes for the file's end, before the
/// newlines ending `INSERT`s ([`read_block`]), or inside its compressed stream;
/// the error itself where it says anything else. A `\.` whose newline alone is
/// gone is such an end to the interior split (`KD177`), and to the serial
/// scanner an `UnendedCopyTerminator`, which is not.
fn not_whole(
    index: &DumpIndex,
    name: Option<&Arc<EntryName>>,
    error: Error,
) -> Result<Arc<EntryName>> {
    let directory = |archive: &&Archive| archive.format == ArchiveFormat::Directory;
    match (index.archive.as_deref().filter(directory), name, &error) {
        (
            Some(_),
            Some(name),
            Error::UnterminatedCopyBlock { .. }
            | Error::ArchiveRefused(ArchiveRefusal::EntryCut(_)),
        ) => Ok(Arc::clone(name)),
        _ => Err(error),
    }
}

/// [`read_unread`]'s blocks, what it finds of `index`'s places told to `places`:
/// interrupted or refused, they are its caller's to save.
async fn read_listed(
    ctx: &PassContext<'_>,
    index: &mut DumpIndex,
    places: &mut Places,
    pass: Pass<'_>,
    wanted: &(dyn Fn(&UnreadBlock) -> bool + Sync),
) -> Result<UnreadRun> {
    let mut run = UnreadRun { read: 0, checked: 0, interrupted: false };
    let reads = |span: &Span| match &span.body {
        SpanBody::Data(DataBlock::Unread(block)) => wanted(block),
        _ => false,
    };
    let blocks = index.spans.iter().filter(|span| reads(span)).count();
    if blocks == 0 {
        return Ok(run);
    }
    let checks = match pass {
        Pass::Parse(gathering) => Some(gathering).filter(Gathering::strict),
        Pass::Query => None,
    };
    let mut checker = checks.map(|gathering| Rereads {
        read: ctx.read,
        cache_path: ctx.cache.path(),
        gathering,
        // A read checking a block alone replaces no statistics.
        loaded: HashSet::new(),
        arrangement_reported: false,
    });
    let unchecked = |span: &Span| match &span.body {
        SpanBody::Data(DataBlock::Rows(block)) => checks.is_some() && !block.record.checked_in_full,
        _ => false,
    };
    let due = |span: &Span| reads(span) || unchecked(span);
    let mut left = index.spans.iter().filter(|span| due(span)).count();
    tracing::info!(blocks, "read of the blocks listed and not read started");
    let _registered = announce_read_loop(ctx.source(), ctx.read.options, &ctx.read.run);
    let mut arrangement_reported = false;
    // Every span ahead of `from` is done with: a place found moves only those
    // past it.
    let mut from = 0;
    while let Some(next) = (from..index.spans.len()).find(|&at| due(&index.spans[at])) {
        // Where its span is once its place is known, and what it is read
        // through where that is an entry's.
        let (mut at, mut entry) = (next, None);
        let name = entry_of(&index.spans[next]);
        if let Some(name) = &name {
            if matches!(pass, Pass::Parse(_)) && Places::passes(index, name) {
                (from, left) = (next + 1, left - 1);
                continue;
            }
            let Walked::Reached { start, block } = places.reach(ctx, index, name, next).await?
            else {
                run.interrupted = true;
                return Ok(run);
            };
            let archive = index.archive.as_deref().expect("a block in an entry is an archive's");
            entry = Some(entry_source(ctx.read.source, archive, name, start)?);
            at = block;
        }
        let own = entry.as_ref().map_or_else(|| ctx.read.source.clone(), EntryRead::source);
        let DumpIndex { spans, metadata, .. } = &mut *index;
        let Span { database, body, .. } = &mut spans[at];
        let (metadata, database) = (metadata.as_ref(), database.as_deref());
        let stopped = match body {
            SpanBody::Data(DataBlock::Unread(block)) => {
                let (path, reported) = (ctx.cache.path(), &mut arrangement_reported);
                let ddl = (metadata, database);
                match read_block(&ctx.read, &own, path, ddl, block, pass, reported).await {
                    Ok(Some(read)) => {
                        *body = SpanBody::Data(DataBlock::Rows(read));
                        run.read += 1;
                        false
                    }
                    Ok(None) => true,
                    Err(error) => match not_whole(index, name.as_ref(), error) {
                        // A directory's file, which condemns no other.
                        Ok(short) if matches!(pass, Pass::Parse(_)) => {
                            places.cut(ctx, index, &short).await?;
                            (from, left) = (next + 1, left - 1);
                            continue;
                        }
                        Ok(short) => {
                            places.cut(ctx, index, &short).await?;
                            return Err(refused(index, &short));
                        }
                        Err(error) => {
                            if let Error::ArchiveRefused(ArchiveRefusal::EntryCut(name)) = &error {
                                places.cut(ctx, index, name).await?;
                            }
                            return Err(error);
                        }
                    },
                }
            }
            SpanBody::Data(DataBlock::Rows(block)) => {
                let checker = checker.as_mut().expect("a block is read again to check it");
                let checked = checker.fill(metadata, database, block, None).await?;
                run.checked += usize::from(checked);
                !checked
            }
            _ => unreachable!("the position is one of a block of this span list"),
        };
        left -= 1;
        // Both of `map_forward`'s check points, a block's close being the
        // second (`docs/design/decisions.md`, "D63").
        if stopped {
            run.interrupted = true;
            return Ok(run);
        }
        // Its place told, its block is where the stretch ahead of it was.
        let entry = name.as_deref().zip(entry.as_ref());
        from = if places.read(ctx, index, at, entry).await? { at } else { at + 1 };
        if ctx.cancel().is_cancelled() && left > 0 {
            run.interrupted = true;
            return Ok(run);
        }
        places.save_if_due(ctx, index).await?;
    }
    tracing::info!(blocks, "read of the blocks listed and not read complete");
    Ok(run)
}

/// **`block` read as `pass` maps one**, through `own`, its own source
/// (`ReadContext::over`), against `metadata`'s DDL for `database`: offered to
/// the leader as a pass offers it, an `INSERT` run read by one reader
/// ([`run::read_unread_run`]), and its source read out, the checks of an entry
/// it fills compared before anything read of it is kept ([`read_out`]).
/// `None` is the token stopping it; bytes not the block the map lists are
/// [`pgdt_core::Error::CachedBlockChanged`], naming `cache_path`.
async fn read_block(
    ctx: &ReadContext<'_>,
    own: &OwnedSource,
    cache_path: Option<&Path>,
    (metadata, database): (Option<&Arc<DumpMetadata>>, Option<&str>),
    block: &UnreadBlock,
    pass: Pass<'_>,
    arrangement_reported: &mut bool,
) -> Result<Option<Block>> {
    let (ctx, _registered) = &ctx.over(own).await?;
    if block.syntax.is_insert() {
        let moved = || cached_block_changed(cache_path, block);
        let read = run::read_unread_run(ctx, (metadata, database), block, pass, moved).await?;
        if let Some(read) = &read {
            let end = read.address.end_offset;
            if let Some(name) =
                block.start.entry.as_ref().filter(|_| own.dump().directory().is_some())
                && !inserts_whole(own.as_ref(), end).await?
            {
                return Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(Arc::clone(name))));
            }
            read_out(own.as_ref(), &block.start, end).await?;
        }
        return Ok(read);
    }
    let (ddl, policy) = ((metadata.map(Arc::as_ref), database), Policy::Maps(pass));
    // An entry ends with its block and the blank lines after it, where its
    // source knows where that is.
    let stated = block.start.entry.as_ref().and(ctx.extent.exact());
    let read = read_copy(ctx, ddl, block, stated, policy, arrangement_reported).await?;
    let Some((end, recorder)) = read else { return Ok(None) };
    read_out(own.as_ref(), &block.start, end.end_offset).await?;
    let record = Arc::new(finish_block(recorder, &block.header, &end)?);
    let UnreadBlock { syntax, header, partition_root, start } = block.clone();
    let address = start.ending(end.terminator_offset, end.end_offset);
    Ok(Some(Block { syntax, header, partition_root, address, record }))
}
