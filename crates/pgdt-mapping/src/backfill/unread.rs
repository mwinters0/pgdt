//! **The blocks a map lists that no pass has read, read** for the first time
//! (`docs/design/decisions.md`, "D302"): each as a mapping pass maps a block
//! it scans to, through its own source, the read finding where it ends and
//! recording what the pass asks of its rows.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use pgdt_core::Result;
use pgdt_dump::internal::{announce_read_loop, finish_block, read_out};
use pgdt_model::{Block, DataBlock, DumpIndex, DumpMetadata, Span, SpanBody, UnreadBlock};

use super::{Rereads, cached_block_changed, read_copy, run};
use crate::context::{Gathering, PassContext, ReadContext};
use crate::forward::SaveThrottle;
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
/// **Under a strict parse the blocks no strict parse checked are read again
/// among them**, each where it lies: a query may have read one past others
/// still unread, and the first field the parse refuses is the first in file
/// order.
pub async fn read_unread(
    ctx: &PassContext<'_>,
    index: &mut DumpIndex,
    pass: Pass<'_>,
    wanted: &(dyn Fn(&UnreadBlock) -> bool + Sync),
) -> Result<UnreadRun> {
    let mut run = UnreadRun { read: 0, checked: 0, interrupted: false };
    let archive = index.archive.clone();
    let ctx = &ctx.within(archive.as_deref());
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
    // Positions into `index.spans`, which nothing below adds to or reorders.
    let spans = index.spans.iter().enumerate();
    let listed: Vec<usize> =
        spans.filter(|(_, span)| reads(span) || unchecked(span)).map(|(at, _)| at).collect();
    tracing::info!(blocks, "read of the blocks listed and not read started");
    announce_read_loop(ctx.source(), ctx.read.scan.read, ctx.read.scan.parallelism);
    let (mut throttle, mut arrangement_reported) = (SaveThrottle::new(), false);
    let last = listed.len();
    for (done, at) in listed.into_iter().enumerate() {
        let DumpIndex { spans, metadata, .. } = &mut *index;
        let Span { database, body, .. } = &mut spans[at];
        let (metadata, database) = (metadata.as_ref(), database.as_deref());
        let stopped = match body {
            SpanBody::Data(DataBlock::Unread(block)) => {
                let (path, reported) = (ctx.cache.path(), &mut arrangement_reported);
                let ddl = (metadata, database);
                let read = read_block(&ctx.read, path, ddl, block, pass, reported).await?;
                let stopped = read.is_none();
                if let Some(read) = read {
                    *body = SpanBody::Data(DataBlock::Rows(read));
                    run.read += 1;
                }
                stopped
            }
            SpanBody::Data(DataBlock::Rows(block)) => {
                let checker = checker.as_mut().expect("a block is read again to check it");
                let checked = checker.fill(metadata, database, block, None).await?;
                run.checked += usize::from(checked);
                !checked
            }
            _ => unreachable!("the positions were read off blocks of this span list"),
        };
        // Both of `map_forward`'s check points, a block's close being the
        // second (`docs/design/decisions.md`, "D63").
        if stopped || ctx.cancel().is_cancelled() && done + 1 < last {
            ctx.save(index).await?;
            run.interrupted = true;
            return Ok(run);
        }
        if throttle.due() {
            throttle.save(ctx, index).await?;
        }
    }
    tracing::info!(blocks, "read of the blocks listed and not read complete");
    Ok(run)
}

/// **`block` read as `pass` maps one**, through its own source
/// (`ReadContext::over`), against `metadata`'s DDL for `database`: offered to
/// the leader as a pass offers it, an `INSERT` run read by one reader
/// ([`run::read_unread_run`]), and its source read out, the checks of an entry
/// it fills compared before anything read of it is kept ([`read_out`]).
/// `None` is the token stopping it; bytes not the block the map lists are
/// [`pgdt_core::Error::CachedBlockChanged`], naming `cache_path`.
async fn read_block(
    ctx: &ReadContext<'_>,
    cache_path: Option<&Path>,
    (metadata, database): (Option<&Arc<DumpMetadata>>, Option<&str>),
    block: &UnreadBlock,
    pass: Pass<'_>,
    arrangement_reported: &mut bool,
) -> Result<Option<Block>> {
    let own = ctx.block_source(&block.start)?;
    let ctx = &ctx.over(&own).await?;
    if block.syntax.is_insert() {
        let moved = || cached_block_changed(cache_path, block);
        let read = run::read_unread_run(ctx, (metadata, database), block, pass, moved).await?;
        if let Some(read) = &read {
            read_out(own.as_ref(), &block.start, read.address.end_offset).await?;
        }
        return Ok(read);
    }
    let (ddl, policy) = ((metadata.map(Arc::as_ref), database), Policy::Maps(pass));
    let Some((end, recorder)) = read_copy(ctx, ddl, block, policy, arrangement_reported).await?
    else {
        return Ok(None);
    };
    read_out(own.as_ref(), &block.start, end.end_offset).await?;
    let record = Arc::new(finish_block(recorder, &block.header, &end)?);
    let UnreadBlock { syntax, header, partition_root, start } = block.clone();
    let address = start.ending(end.terminator_offset, end.end_offset);
    Ok(Some(Block { syntax, header, partition_root, address, record }))
}
