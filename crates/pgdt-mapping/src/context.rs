//! What a mapping pass runs under, stated once: the source and how it is
//! read, the ledger and the token its readers share, where the file ends,
//! where the pass saves, and what a parse gathers under.

use std::sync::Arc;

use pgdt_core::Result;
use pgdt_dump::ReadOptions;
use pgdt_dump::cache::{CacheWriter, SourceWatch};
use pgdt_dump::internal::{announce_read_loop, block_source};
use pgdt_io::{ByteRangeSource, Extent, Holdings, Ledger, ReadingRun, RegisteredRun};
use pgdt_model::{Archive, BlockStart, DumpIndex, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

use crate::interior::width::Width;
use crate::statistics::account::StatisticsAccount;
use crate::statistics::request::StatisticsRequest;

/// What every reader of a pass reads under: the source, the read options, the
/// pass as a run, of the parallelism it was carved
/// (`docs/design/decisions.md`, "D324"), the run's ledger, which each reader
/// draws a line held past its chunk from (`docs/design/decisions.md`, "D157"),
/// the caller's ask that it stop (`docs/design/decisions.md`, "D26"), where
/// what they read ends, where the source has said so, and the pass's window
/// width.
///
/// **The half of a [`PassContext`] a read needs**, apart because a block read
/// again outside a pass ([`backfill_one`](crate::internal::backfill_one)) reads
/// under one and saves nowhere.
#[derive(Clone, Copy)]
pub struct ReadContext<'a> {
    /// The source every reader reads: the file's, or under a block's re-read
    /// the block's own (`Self::over`).
    pub source: &'a Arc<dyn ByteRangeSource>,
    /// What the dump's readers hold, which a block's own source is built
    /// over ([`block_source`]) and every reader registers and parks with.
    pub holdings: &'a Holdings,
    /// What the map says of the archive that source is of, `None` where it is
    /// none and until a map is read over (`PassContext::within`): where each entry holding a block lies
    /// ([`block_source`]).
    pub archive: Option<&'a Archive>,
    /// The chunk every read loop reads with.
    pub options: ReadOptions,
    /// The pass, which every read loop registers with [`Self::holdings`] and
    /// the source it reads, and the concurrency the leader may use.
    pub run: ReadingRun,
    /// The run's ledger.
    pub ledger: &'a Ledger,
    /// The caller's ask that the pass stop, polled once per chunk, leader
    /// window and closed block.
    pub cancel: &'a CancellationToken,
    /// Where that source ends, or that it is not known yet.
    pub extent: Extent,
    /// How the interior split sets each window's width, and what the pass
    /// carries between blocks of each shape (`docs/design/decisions.md`,
    /// "D201").
    pub width: &'a Width,
}

impl<'a> ReadContext<'a> {
    /// This context with the file ending at `extent`: a back-fill run once the
    /// map has reached the end reads to the end the map found.
    pub(crate) fn ending_at(self, extent: Extent) -> Self {
        Self { extent, ..self }
    }

    /// What the block starting at `start` is read through: its own source
    /// ([`block_source`]), which [`Self::over`] reads it under.
    pub(crate) fn block_source(&self, start: &BlockStart) -> Result<Arc<dyn ByteRangeSource>> {
        block_source(self.source, self.holdings, self.archive, start)
    }

    /// **This context reading a block through `own`, the block's source**
    /// ([`Self::block_source`]): as it stands
    /// where that is the source it reads, which its pass is registered with
    /// and found the end of, and otherwise `own` told what that one was, its
    /// floor and the caller's cancel with it, and read to the end it states,
    /// the pass registered with it until the second answer is dropped.
    pub(crate) async fn over<'b>(
        &self,
        own: &'b Arc<dyn ByteRangeSource>,
    ) -> Result<(ReadContext<'b>, Option<RegisteredRun<'b>>)>
    where
        'a: 'b,
    {
        if Arc::ptr_eq(own, self.source) {
            return Ok((*self, None));
        }
        let registered = announce_read_loop(own.as_ref(), self.holdings, self.options, &self.run);
        own.hint_floor(self.ledger.run_floor());
        own.hint_cancellation(self.cancel.clone());
        let extent = own.extent().await?;
        Ok((ReadContext { source: own, extent, ..*self }, Some(registered)))
    }
}

/// A mapping pass's context: what its readers read under, and the writer and
/// watch it saves through, the watch being the open's, which every save an
/// enabled cache takes checks the source against ([`CacheWriter::save`]).
#[derive(Clone, Copy)]
pub struct PassContext<'a> {
    /// What every reader of the pass reads under.
    pub read: ReadContext<'a>,
    /// The writer every save goes through, whose path a moved block's refusal
    /// names.
    pub cache: &'a CacheWriter,
    /// The open's watch on the source.
    pub watch: &'a SourceWatch,
}

impl<'a> PassContext<'a> {
    /// The source the pass reads.
    pub(crate) fn source(&self) -> &'a dyn ByteRangeSource {
        self.read.source.as_ref()
    }

    /// The caller's ask that the pass stop.
    pub(crate) fn cancel(&self) -> &'a CancellationToken {
        self.read.cancel
    }

    /// This context with the file ending at `extent` ([`ReadContext::ending_at`]).
    pub(crate) fn ending_at(self, extent: Extent) -> Self {
        Self { read: self.read.ending_at(extent), ..self }
    }

    /// This context over the blocks of `archive`, the map's own as it stands: a
    /// pass placing its entries (`docs/design/decisions.md`, "D307") leaves an
    /// earlier one short of them, so each read of a map's blocks takes it anew.
    pub(crate) fn within(self, archive: Option<&'a Archive>) -> Self {
        Self { read: ReadContext { archive, ..self.read }, ..self }
    }

    /// Persist `index` through the pass's writer, checking the source first
    /// where one is written ([`CacheWriter::save`]).
    pub(crate) async fn save(&self, index: &DumpIndex) -> Result<()> {
        self.cache.save(self.watch, self.source(), index).await
    }

    /// [`PassContext::save`], the run's last: a finished parse's map goes inside
    /// the cache's file ([`CacheWriter::finish`]).
    pub(crate) async fn finish(&self, index: &DumpIndex) -> Result<()> {
        self.cache.finish(self.watch, self.source(), index).await
    }
}

/// What a parse's observers gather under: the levels its request gives each
/// table, the account every observer charges, bounded by the run's statistics
/// allowance, and what a field its type's `*_in` refuses does
/// ([`PostgresInvalidValues`]). A query's pass gathers nothing, so holds none
/// ([`Pass`](crate::open::Pass)).
#[derive(Clone, Copy)]
pub struct Gathering<'a> {
    pub(crate) request: &'a StatisticsRequest,
    pub(crate) account: &'a Arc<StatisticsAccount>,
    pub(crate) invalid: PostgresInvalidValues,
}

impl Gathering<'_> {
    /// The bytes every statistic alive may hold between them, where the run
    /// states an allowance: the account's bound.
    pub(crate) fn allowance(&self) -> Option<u64> {
        self.account.allowance()
    }

    /// Whether every field is checked ([`PostgresInvalidValues::Strict`]).
    pub(crate) fn strict(&self) -> bool {
        self.invalid == PostgresInvalidValues::Strict
    }
}

#[cfg(test)]
mod tests;
