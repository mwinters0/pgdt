//! **The blocks a map lists that no pass has read, read** for the first time
//! (`docs/design/decisions.md`, "D302"): each as a mapping pass maps a block
//! it scans to, through its own source, the read finding where it ends and
//! recording what the pass asks of its rows.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::Result;
use pgdt_dump::internal::{announce_read_loop, block_source, finish_block};
use pgdt_model::{Block, DataBlock, DumpIndex, DumpMetadata, Span, SpanBody, UnreadBlock};

use super::{cached_block_changed, read_copy, run};
use crate::context::{PassContext, ReadContext};
use crate::forward::SaveThrottle;
use crate::open::{Pass, Policy};

/// **Read every block `index` lists that no pass has read**, in file order,
/// each becoming a block its span holds, with the record `pass` would have
/// made mapping it, and saving through a [`SaveThrottle`] as
/// [`map_forward`](crate::forward::map_forward) does, so an interrupted run
/// keeps every block it finished. `index`'s DDL is the whole file's, which
/// each resolves against. Answers whether it read every one: `false` is the
/// token stopping it, the map saved as far as it got. A field PostgreSQL
/// refuses fails it as it fails a pass mapping the block.
pub(crate) async fn read_unread(
    ctx: &PassContext<'_>,
    index: &mut DumpIndex,
    pass: Pass<'_>,
) -> Result<bool> {
    // Positions into `index.spans`, which nothing below adds to or reorders.
    let unread = |span: &Span| matches!(span.body, SpanBody::Data(DataBlock::Unread(_)));
    let spans = index.spans.iter().enumerate();
    let listed: Vec<usize> = spans.filter(|(_, span)| unread(span)).map(|(at, _)| at).collect();
    if listed.is_empty() {
        return Ok(true);
    }
    tracing::info!(blocks = listed.len(), "read of the blocks listed and not read started");
    announce_read_loop(ctx.source(), ctx.read.scan.read, ctx.read.scan.parallelism);
    let (mut throttle, mut arrangement_reported) = (SaveThrottle::new(), false);
    let blocks = listed.len();
    for (done, at) in listed.into_iter().enumerate() {
        let DumpIndex { spans, metadata, .. } = &mut *index;
        let Span { database, body, .. } = &mut spans[at];
        let SpanBody::Data(DataBlock::Unread(block)) = body else {
            unreachable!("the positions were read off unread blocks of this span list");
        };
        let ddl = (metadata.as_ref(), database.as_deref());
        let reported = &mut arrangement_reported;
        let read = read_block(&ctx.read, ctx.cache.path(), ddl, block, pass, reported).await?;
        let stopped = read.is_none();
        if let Some(read) = read {
            *body = SpanBody::Data(DataBlock::Rows(read));
        }
        // Both of `map_forward`'s check points, a block's close being the
        // second (`docs/design/decisions.md`, "D63").
        if stopped || ctx.cancel().is_cancelled() && done + 1 < blocks {
            ctx.save(index).await?;
            return Ok(false);
        }
        if throttle.due() {
            throttle.save(ctx, index).await?;
        }
    }
    tracing::info!(blocks, "read of the blocks listed and not read complete");
    Ok(true)
}

/// **`block` read as `pass` maps one**, through its own source
/// (`ReadContext::over`), against `metadata`'s DDL for `database`: offered to
/// the leader as a pass offers it, an `INSERT` run read by one reader
/// ([`run::read_unread_run`]). `None` is the token stopping it; bytes not the
/// block the map lists are [`pgdt_core::Error::CachedBlockChanged`], naming
/// `cache_path`.
async fn read_block(
    ctx: &ReadContext<'_>,
    cache_path: Option<&Path>,
    (metadata, database): (Option<&Arc<DumpMetadata>>, Option<&str>),
    block: &UnreadBlock,
    pass: Pass<'_>,
    arrangement_reported: &mut bool,
) -> Result<Option<Block>> {
    let own = block_source(ctx.source, &block.start)?;
    let ctx = &ctx.over(&own).await?;
    if block.syntax.is_insert() {
        let moved = || cached_block_changed(cache_path, block);
        return run::read_unread_run(ctx, (metadata, database), block, pass, moved).await;
    }
    let (ddl, policy) = ((metadata.map(Arc::as_ref), database), Policy::Maps(pass));
    let Some((end, recorder)) = read_copy(ctx, ddl, block, policy, arrangement_reported).await?
    else {
        return Ok(None);
    };
    let record = Arc::new(finish_block(recorder, &block.header, &end)?);
    let UnreadBlock { syntax, header, partition_root, start } = block.clone();
    let address = start.ending(end.terminator_offset, end.end_offset);
    Ok(Some(Block { syntax, header, partition_root, address, record }))
}
