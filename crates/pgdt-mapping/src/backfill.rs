//! Reading blocks the map already holds, `INSERT` runs among them
//! ([`run`]): the first read of each it lists that no pass has read
//! ([`unread`]), the statistics back-fill a pass makes after EOF, its
//! reports, and the one block a caller back-fills.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use bytes::Bytes;
use pgdt_core::{Error, Result};
use pgdt_dump::internal::{
    Drawing, FieldFold, ReadsChunks, announce_read_loop, finish_block, read_out,
};
use pgdt_dump::{ChunkedScanner, CopyEnd, Event, Scanner};
use pgdt_io::internal::ReaderThread;
use pgdt_io::{BlockingRead, Holder};
use pgdt_model::{
    Block, BlockId, BlockRecord, BlockStatistics, DataBlock, DumpIndex, DumpMetadata,
    PostgresInvalidValues, Span, SpanBody, StandardStrings, UnreadBlock,
    internal::{BlockRecordExt, Recorder},
};
use tokio_util::sync::CancellationToken;

use crate::context::{Gathering, PassContext, ReadContext};
use crate::forward::{SaveThrottle, cancelled_read};
use crate::interior::{Region, RegionScan, report_arrangement, scan_region};
use crate::open::{OpenBlock, Policy, Reread, open};
use crate::statistics::account::{StatisticsAccount, Term};
use crate::statistics::density::BlockStatisticsExt;
use crate::statistics::request::{StatisticsBackfill, StatisticsRequest};

mod places;
mod run;
mod unread;

use self::run::BACKFILL_READER;
pub use self::unread::{UnreadRun, read_unread};

/// What [`backfill_statistics`] did.
pub(crate) struct BackfillRun {
    pub(crate) lacking: usize,
    pub(crate) reread: usize,
    /// The blocks re-read only because no strict parse had checked them, or
    /// also for that.
    pub(crate) checked: usize,
    pub(crate) interrupted: bool,
}

/// Which blocks [`backfill_statistics`] re-reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Backfill {
    /// Every block lacking what the request asks for, and under
    /// [`PostgresInvalidValues::Strict`] every block no strict parse checked:
    /// the pass once the map has reached EOF.
    Lacking,
    /// Only the blocks no strict parse checked, and only to check them: the
    /// pass a strict parse resuming a map short of EOF runs over the blocks
    /// it holds before mapping on, so the first field it refuses is the first
    /// in file order.
    Unchecked,
}

/// Re-read every block of a map that has reached EOF which lacks what
/// `gathering`'s request asks for ([`Backfill::Lacking`]), or of a map short of it
/// only those no strict parse checked ([`Backfill::Unchecked`]), in file order, storing each block's statistics as it
/// closes and saving through a [`SaveThrottle`] as [`map_forward`](crate::forward::map_forward) does; an
/// interrupt saves and stops. Announces how many blocks lacked them and, once
/// every one is re-read, how many were — and nothing of them when none did, a strict
/// parse announcing what it checks apart. A read dropped by the interrupt is the interrupt, whether this pass made it or
/// the leader dispatched it ([`reread_rows`], [`cancelled_read`]).
///
/// **A block lacking statistics was loaded, or broke a stated maximum**: a
/// block this pass mapped holds what its own request asked, except for a
/// maximum no single read can deliver and a run a read could contradict,
/// which keeps none (`KD193`). So what a re-read replaces leaves the
/// term that carried it — `loaded`, the blocks the cache supplied
/// statistics for, telling the two apart. What a re-read gathers charges
/// `gathering`'s account, under its allowance.
///
/// **Under [`PostgresInvalidValues::Strict`] a block no strict parse checked
/// is re-read too**, checking every field and recording that it did
/// ([`BlockRecord::checked_in_full`](pgdt_model::BlockRecord::checked_in_full))
/// — in the same read where it lacks statistics as well — so a clean strict run
/// has checked every field whichever runs built the map. `which` says whether
/// this is that pass alone ([`Backfill::Unchecked`]).
pub(crate) async fn backfill_statistics(
    ctx: &PassContext<'_>,
    gathering: Gathering<'_>,
    index: &mut DumpIndex,
    loaded: HashSet<BlockId>,
    which: Backfill,
) -> Result<BackfillRun> {
    let (statistics, allowance) = (gathering.request, gathering.allowance());
    let archive = index.archive.clone();
    let ctx = &ctx.within(archive.as_deref());
    // Positions into `index.spans`, which nothing below adds to or reorders.
    let metadata = index.metadata.as_deref();
    let strict = gathering.strict();
    let gathers = statistics.gathers() && which == Backfill::Lacking;
    let rereads: Vec<(usize, Option<StatisticsBackfill>, bool)> = index
        .spans
        .iter()
        .enumerate()
        .filter_map(|(at, span)| {
            let SpanBody::Data(DataBlock::Rows(block)) = &span.body else { return None };
            let backfill = gathers
                .then(|| statistics.backfill(block, metadata, span.database.as_deref(), allowance))
                .flatten();
            // deficiency: KD193 — a run a read could contradict keeps no
            // statistics and is never checked in full (D182), and nothing in
            // its record says a pass has read its rows, so every back-fill
            // whose request tracks its table re-reads it and every strict
            // parse re-checks it — the one that just mapped it included —
            // finding what it found before. **(c) unowned**; promoted by such
            // runs slowing a parse over a complete cache. The fix is a record
            // of what the run's last read gathered and checked.
            let unchecked = strict && !block.record.checked_in_full;
            (backfill.is_some() || unchecked).then_some((at, backfill, unchecked))
        })
        .collect();
    let lacking = rereads.iter().filter(|(_, backfill, _)| backfill.is_some()).count();
    let unchecked = rereads.iter().filter(|(.., unchecked)| *unchecked).count();
    let mut run = BackfillRun { lacking, reread: 0, checked: 0, interrupted: false };
    if rereads.is_empty() {
        return Ok(run);
    }
    if lacking > 0 {
        tracing::info!(blocks = lacking, "statistics back-fill started");
    }
    if unchecked > 0 {
        tracing::info!(blocks = unchecked, "check of blocks no strict parse checked started");
    }
    let _registered = announce_read_loop(ctx.source(), ctx.read.options, &ctx.read.run);
    let mut reader = Rereads {
        read: ctx.read,
        // There is no cache file to name in a `CachedBlockChanged` refusal
        // unless one is enabled. A block can lack what was asked under any
        // mode — a stated maximum no single read delivers leaves a freshly
        // mapped block lacking, `CacheMode::Disabled` included (see this
        // function's doc).
        cache_path: ctx.cache.path(),
        gathering,
        loaded,
        arrangement_reported: false,
    };
    // **This pass's saves check the watch and do not finish it**, though a
    // map at EOF is complete: every pallet it re-reads was compared against its
    // own check by the pass that first read it, under the
    // identity the watch still holds ([`SourceWatch::finish`]), and finishing
    // before each save would decode a pallet again per save and slow an
    // interrupt. `map_file`'s last save finishes it.
    let mut throttle = SaveThrottle::new();
    let blocks = rereads.len();
    for (done, (at, backfill, unchecked)) in rereads.into_iter().enumerate() {
        let regathers = backfill.is_some();
        let DumpIndex { spans, metadata, .. } = &mut *index;
        let Span { database, body, .. } = &mut spans[at];
        let SpanBody::Data(DataBlock::Rows(block)) = body else {
            unreachable!("the positions were read off blocks of this span list");
        };
        if !reader.fill(metadata.as_ref(), database.as_deref(), block, backfill).await? {
            ctx.finish(index).await?;
            run.interrupted = true;
            return Ok(run);
        }
        run.reread += usize::from(regathers);
        run.checked += usize::from(unchecked);
        // Both of `map_forward`'s check points, a block's close being the
        // second (`docs/design/decisions.md`, "D63").
        if ctx.cancel().is_cancelled() && done + 1 < blocks {
            ctx.finish(index).await?;
            run.interrupted = true;
            return Ok(run);
        }
        if throttle.due() {
            throttle.save(ctx, index).await?;
        }
    }
    if lacking > 0 {
        tracing::info!(blocks = run.reread, "statistics back-fill complete");
    }
    if unchecked > 0 {
        tracing::info!(blocks = run.checked, "check of blocks no strict parse checked complete");
    }
    Ok(run)
}

/// **Say which blocks still hold more rows than a stated maximum asks for**,
/// one line each: a block too dense for it is re-read at the size its own
/// groups predicted, and one whose rows cluster can miss it there. Nothing
/// re-reads such a block for the maximum but one whose finer read declined, which a run
/// under a larger allowance re-reads, so every run under that maximum says
/// what it keeps rather than what it will fix.
pub(crate) fn report_density_shortfall(statistics: &StatisticsRequest, index: &DumpIndex) {
    let Some(max_rows) = statistics.density_max_rows() else { return };
    for block in index.blocks() {
        let Some(held) = block.record.statistics.as_deref() else { continue };
        if statistics.tracked_columns(&block.header).is_some() && held.breaks_max_rows(max_rows) {
            tracing::info!(
                table = block.header.table,
                group_size = held.group_size,
                max_rows,
                "row groups still hold more rows than the stated maximum",
            );
        }
    }
}

/// **Say which blocks declined statistics an allowance could not hold**, one
/// line each, and answer how many — what
/// [`MapRun::declined_statistics`](crate::MapRun::declined_statistics) carries.
///
/// **Every run under an allowance says it, not only the run that declined**: a
/// block's decline is recorded in the map
/// ([`BlockRecord::statistics_declined`](pgdt_model::BlockRecord::statistics_declined))
/// and re-read only under a larger allowance, or none, so the run that skips
/// one is the run that has to say what it is leaving and what would fix it
/// (`docs/design/decisions.md`, "D85"). A pass that gathers nothing says
/// nothing: the blocks it did not ask about are none of its business.
pub(crate) fn report_statistics_declines(
    statistics: &StatisticsRequest,
    allowance: Option<u64>,
    index: &DumpIndex,
) -> usize {
    if !statistics.gathers() {
        return 0;
    }
    let mut declined = 0;
    for block in index.blocks() {
        let Some(under) = block.record.statistics_declined else { continue };
        if statistics.tracked_columns(&block.header).is_none() {
            continue;
        }
        declined += 1;
        tracing::info!(
            table = block.header.table,
            header_offset = block.address.header_offset,
            declined_under_bytes = under,
            allowance_bytes = %allowance.map_or_else(|| "(none)".to_string(), |a| a.to_string()),
            "statistics declined: this block's do not fit the statistics allowance, and a larger \
             one is what re-reads it",
        );
    }
    declined
}

/// **Back-fill one block the map already holds, outside any pass**: re-read
/// it under `read` for what `request` asks of it, and record what each read
/// found in `block` — what [`map_file`](crate::map_file)'s back-fill does to
/// every block lacking what its request asks, through the same per-block
/// step. Its columns are resolved against `metadata`, the map's, whole-file
/// where it can be, in `database`, the one its span records
/// ([`DumpIndex::blocks_with_database`]). Answers whether it read the block:
/// `false` is a block that holds what was asked already, or one that
/// declined under an allowance no smaller than this one, and that no strict
/// parse is owed a check of, left as it was — or `read`'s token stopping a
/// read, the block keeping what the reads before it recorded.
///
/// **What it asks of the block is the pass's**: whatever `request` lacks
/// there, gathered beside everything the block already held so nothing is
/// lost, and read once more at a finer size where the first read still
/// breaks a stated maximum; and under [`PostgresInvalidValues::Strict`] a
/// block no strict parse checked is read to check every field too. What a
/// read found is recorded as a pass records it: the census, which puts a
/// block mapped at the metadata level at the data level; the statistics, or
/// the allowance they declined under ([`BlockRecord::statistics_declined`];
/// `docs/design/decisions.md`, "D85"); the fields a column it does not track
/// went past ([`BlockRecord::ignored_refusals`]); and a clean check
/// ([`BlockRecord::checked_in_full`]).
///
/// **It reads as a pass's readers do**: offered to the leader under `read`'s
/// parallelism and read serially where it declines — an `INSERT` run read
/// again by one reader, never offered (`run::reread_run`) — each reader reading and
/// scanning its chunks on a thread it keeps (`docs/design/decisions.md`,
/// "D281"), and drawing what they hold past their chunk from `read`'s ledger,
/// which the block's statistics draw on first ("D157"), bounded by
/// `allowance`, those it already holds included, a read past it declining.
/// A block that no longer ends where the map says is refused,
/// [`Error::CachedBlockChanged`] naming no cache, rather than given
/// statistics describing other bytes than its map does; a field its type's
/// `*_in` refuses fails the read, with [`Error::FieldRefused`], in a column
/// `request` tracks — in every column under
/// [`PostgresInvalidValues::Strict`] — unless `invalid` ignores it, and in
/// any other column is recorded.
pub async fn backfill_one(
    read: ReadContext<'_>,
    allowance: Option<u64>,
    invalid: PostgresInvalidValues,
    request: &StatisticsRequest,
    metadata: Option<&Arc<DumpMetadata>>,
    database: Option<&str>,
    block: &mut Block,
) -> Result<bool> {
    let plan = request.backfill(block, metadata.map(Arc::as_ref), database, allowance);
    let unchecked = invalid == PostgresInvalidValues::Strict && !block.record.checked_in_full;
    if plan.is_none() && !unchecked {
        return Ok(false);
    }
    let _registered = announce_read_loop(read.source, read.options, &read.run);
    // What the block holds is alive beside what a read gathers, as a
    // loaded block's statistics are in a pass, until a read replaces them.
    let account = Arc::new(StatisticsAccount::charging(allowance, read.ledger.clone()));
    let held = block.record.statistics.as_deref().map_or(0, BlockStatistics::heap_bytes);
    account.apply(&[(Term::Loaded, held as i64)]);
    let loaded =
        block.record.statistics.is_some().then_some(block.address.id()).into_iter().collect();
    let mut reader = Rereads {
        read,
        cache_path: None,
        gathering: Gathering { request, account: &account, invalid },
        loaded,
        arrangement_reported: false,
    };
    reader.fill(metadata, database, block, plan).await
}

/// What every re-read of one back-fill shares: what it reads under, the
/// cache a moved block's refusal names, what it gathers under, which blocks'
/// statistics it carries as loaded, and the flag [`report_arrangement`] keeps
/// once per pass.
struct Rereads<'a> {
    read: ReadContext<'a>,
    cache_path: Option<&'a Path>,
    gathering: Gathering<'a>,
    /// The blocks whose statistics the gathering's account carries as
    /// [`Term::Loaded`], until a re-read replaces them.
    loaded: HashSet<BlockId>,
    arrangement_reported: bool,
}

impl Rereads<'_> {
    /// Read `block` for `plan` — gathering what it names, or with `None`
    /// checking every field alone — and, after a gathering read, once more
    /// where the request still finds the block lacking, recording each read
    /// in the block as it closes. `false` is the token stopping a read, the
    /// block keeping what the reads before it recorded.
    async fn fill(
        &mut self,
        metadata: Option<&Arc<DumpMetadata>>,
        database: Option<&str>,
        block: &mut Block,
        plan: Option<StatisticsBackfill>,
    ) -> Result<bool> {
        // **At most two reads of a block**, the second being the finer size a
        // stated maximum a block broke at the size it gathered from asks for
        // ([`StatisticsRequest::backfill`]), or the first again, to no more
        // purpose, of a run that keeps no statistics (`KD193`); nothing asks for
        // a third, and the bound here is what says so. `Some(None)` is a read checking the
        // block alone.
        let mut next = Some(plan);
        for _ in 0..2 {
            let Some(plan) = next.take() else { break };
            let Some(reread) = self.reread(metadata, database, block, plan.as_ref()).await? else {
                return Ok(false);
            };
            self.record(block, reread, plan.is_some());
            if plan.is_some() {
                let (request, allowance) = (self.gathering.request, self.gathering.allowance());
                let ddl = metadata.map(Arc::as_ref);
                next = request.backfill(block, ddl, database, allowance).map(Some);
            }
        }
        Ok(true)
    }

    /// One read of `block`, gathering what `plan` names
    /// ([`Reread::Gathers`]), or with `None` gathering nothing and checking
    /// every field ([`Reread::Checks`]); a refused field read as the
    /// gathering says. `None` is the token stopping it.
    async fn reread(
        &mut self,
        metadata: Option<&Arc<DumpMetadata>>,
        database: Option<&str>,
        block: &Block,
        plan: Option<&StatisticsBackfill>,
    ) -> Result<Option<BlockRecord>> {
        let reread = match plan {
            Some(plan) => Reread::Gathers(plan, self.gathering),
            None => Reread::Checks(self.gathering),
        };
        let reported = &mut self.arrangement_reported;
        reread_rows(&self.read, self.cache_path, metadata, database, block, reread, reported).await
    }

    /// Record in `block` what one read of it found, `read` being the record
    /// that read finished, merged by the record's one rule
    /// ([`BlockRecordExt::merge`]) — what it gathered, or declined, with the
    /// fields its type's `*_in` refuses that the read keyed and went past,
    /// per column, under [`PostgresInvalidValues::Ignore`], or in a column
    /// gathered only because the block held it
    /// ([`StatisticsBackfill::requested`]) — and the account credited for
    /// the statistics it replaced, the account being the pass's.
    fn record(&mut self, block: &mut Block, read: BlockRecord, gathered: bool) {
        let id = block.address.id();
        // Copied on write where another holder shares it (`docs/design/decisions.md`, "D168").
        let record = Arc::make_mut(&mut block.record);
        let Some(replaced) = record.merge(read, gathered) else { return };
        // The re-read's own observer has already credited `Term::Retained`,
        // so what it replaced leaves the term that carried it: `Term::Loaded`
        // for a block the cache supplied, and `Term::Retained` for one this
        // run gathered — which a block re-read for a stated maximum is, its
        // own first read included.
        let term = if self.loaded.remove(&id) { Term::Loaded } else { Term::Retained };
        self.gathering.account.apply(&[(term, -(replaced as i64))]);
    }
}

/// Read every row of `block` again, through the block's own source
/// (`ReadContext::over`), as a mapping pass reads them — offered
/// to the leader, and serially where it declines — recording them as a
/// mapping pass records them ([`Recorder`]): censused and counted against the
/// DDL `metadata` states for the block in `database`, and observed as
/// `reread` says — the open building its observer
/// (`docs/design/decisions.md`, "D170") — and answer the record the read
/// finished: what a back-fill's read (`Rereads::reread`) and a query's census
/// of a block mapped at the metadata level (`pgdt_query::Table::settle`,
/// [`Reread::Censuses`]) both read, a field the observer refuses failing it.
/// An `INSERT` run is read again from its first statement, on one reader,
/// and checked against its record as a block is (`docs/design/decisions.md`,
/// "D184"); a reader reads and scans each chunk on a thread it keeps
/// ("D281"). `None` is
/// `ctx`'s token stopping it first, by its flag or by a read it dropped, whichever
/// reader made that read, and nothing else answers it, but a read past an
/// entry's rows dropped so is the error it returns; a block no
/// longer ending where the map says, or ending nowhere, is
/// [`Error::CachedBlockChanged`], naming `cache_path`, at any number of
/// readers, a split one cutting no piece past that end
/// (`docs/design/decisions.md`, "D341"). An entry is read out past its rows, as its first read is
/// ([`read_out`]). Each reader draws what it holds past its chunk from
/// `ctx`'s ledger (`docs/design/decisions.md`, "D157").
pub async fn reread_rows(
    ctx: &ReadContext<'_>,
    cache_path: Option<&Path>,
    metadata: Option<&Arc<DumpMetadata>>,
    database: Option<&str>,
    block: &Block,
    reread: Reread<'_>,
    arrangement_reported: &mut bool,
) -> Result<Option<BlockRecord>> {
    let listed = block.unread();
    let own = ctx.block_source(&listed.start)?;
    let (ctx, _registered) = ctx.over(&own).await?;
    let ctx = &ctx.again();
    let moved = || cached_block_changed(cache_path, &listed);
    // A source cut short of the block's recorded end cannot end it there, and
    // every read loop below takes its length from the end less its position.
    // One whose end is not known yet is read until it ends.
    if ctx.extent.exact().is_some_and(|size| block.address.end_offset > size) {
        return Err(moved());
    }
    if block.syntax.is_insert() {
        let read = run::reread_run(ctx, (metadata, database), block, reread, moved).await?;
        if read.is_some() {
            read_out(own.as_ref(), &listed.start, block.address.end_offset).await?;
        }
        return Ok(read);
    }
    let (ddl, policy) = ((metadata.map(Arc::as_ref), database), Policy::Rereads(reread));
    let stated = Some(block.address.end_offset);
    let read = read_copy(ctx, ddl, &listed, stated, policy, arrangement_reported).await;
    let read = read.map_err(|e| match e {
        Error::UnterminatedCopyBlock { .. } | Error::UnendedCopyTerminator { .. } => moved(),
        e => e,
    });
    let Some((end, recorder)) = read? else { return Ok(None) };
    let recorded = (
        block.address.terminator_offset,
        block.address.end_offset,
        block.record.row_count,
        block.record.longest_line,
    );
    let longest_line = end.longest_line.map(|line| line.in_block(block.address.data_offset));
    if (end.terminator_offset, end.end_offset, end.row_count, longest_line) != recorded {
        return Err(moved());
    }
    read_out(own.as_ref(), &listed.start, end.end_offset).await?;
    finish_block(recorder, &block.header, &end).map(Some)
}

/// **The refusal of a block whose bytes no longer read as its map says**,
/// naming the cache at `cache_path` and where the block starts.
fn cached_block_changed(cache_path: Option<&Path>, block: &UnreadBlock) -> Error {
    Error::CachedBlockChanged {
        path: cache_path.map(Path::to_path_buf),
        header_offset: block.start.header(),
    }
}

/// **Read every row of the `COPY` block `block` from its start**, through
/// `ctx`'s source, the block's own: opened under `policy` against the DDL
/// and the database it is in, offered to the leader where the open offers it,
/// with the `end` stated of it ([`Region::end`]), and read serially where it
/// declines. Answers the `CopyEnd` met and the
/// recorder handed every row, the caller's to hold to a record and finish —
/// `None` where `ctx`'s token stopped it, by its flag or by a read it
/// dropped, whichever reader made that read.
async fn read_copy(
    ctx: &ReadContext<'_>,
    (metadata, database): (Option<&DumpMetadata>, Option<&str>),
    block: &UnreadBlock,
    end: Option<u64>,
    policy: Policy<'_>,
    arrangement_reported: &mut bool,
) -> Result<Option<(CopyEnd, Recorder)>> {
    let UnreadBlock { header, start, .. } = block;
    let at = (start.data(), start.line);
    let OpenBlock { mut recorder, streams, offers_interior } =
        open(header, at, metadata, database, policy);
    // Told for as long as the block is read, by whichever reads it.
    let scanning = recorder.observes().then(|| ctx.source.holdings().scanning());
    let mut scan = RegionScan::Declined;
    if offers_interior {
        let region = Region {
            table: &header.qualified_name(),
            header: start.header(),
            data_offset: start.data_offset,
            end,
            recorder: &mut recorder,
            scanning: scanning.as_ref(),
        };
        // Nothing of the block is read yet, so no chunk is in hand.
        let outcome = match scan_region(ctx, region, || false).await {
            Ok(outcome) => outcome,
            // A read the leader dispatched, dropped by the interrupt
            // ([`cancelled_read`]): the same `None` the token answers, as
            // [`map_file`](crate::map_file) banks the mapping pass's.
            Err(e) if cancelled_read(&e, ctx.cancel) => return Ok(None),
            Err(e) => return Err(e),
        };
        report_arrangement(arrangement_reported, outcome.report);
        scan = outcome.scan;
    }
    match scan {
        RegionScan::Closed { end, .. } => Ok(Some((end, recorder))),
        RegionScan::Cancelled => Ok(None),
        RegionScan::Declined => record_rows(ctx, block, recorder, streams).await,
    }
}

/// Hand every row of `block` to `recorder`, read serially from its first
/// data byte to its terminator — a row outgrowing its chunk streamed where
/// the block `streams`, its fields folded as they go by
/// (`docs/design/decisions.md`, "D138") — and answer the `CopyEnd` the
/// scanner met and `recorder` back — `None` where `ctx`'s token fired first,
/// read once per chunk as [`map_forward`](crate::forward::map_forward) reads
/// it, in the job where the next chunk is read. **Each chunk is read and
/// scanned on the thread the re-read keeps**, its scan reading and drawing
/// for the next and scanning on where that draw waits on nothing
/// ([`Rows::scan_on`]), a draw that waits awaited here
/// (`docs/design/decisions.md`, "D281").
///
/// Deficiency register: `deficiency: KD264` — each read asks for a whole chunk,
/// though the map of a block read again states its end, so one far shorter than
/// a chunk is read a chunk; a piece of a plain file's split asks as much
/// (`crate::interior`). The rest is asked for again with each block, of a local
/// file's page cache or of a fetched one's server, which is read off the code
/// and measured by nothing. **(c) unowned**; closing it means each read, here and
/// there, ending at that end.
async fn record_rows(
    ctx: &ReadContext<'_>,
    block: &UnreadBlock,
    recorder: Recorder,
    streams: bool,
) -> Result<Option<(CopyEnd, Recorder)>> {
    let cancel = ctx.cancel;
    // A `COPY` block's rows, which no `standard_conforming_strings` reads,
    // from the line its first is on.
    let start = &block.start;
    let in_copy = Some((start.header_offset, 0));
    let line = start.first_row_line();
    // Its rows held to its first's ending as a split's are: an archive's block
    // was entered by no scanner that did.
    let scanner = Scanner::resume(start.data(), in_copy, StandardStrings::On, line)
        .holding_endings(block.header.qualified_name());
    let chunked = ChunkedScanner::to_source_end(scanner, ctx.extent, ctx.options);
    let holder = ctx.ledger.holder();
    let mut rows = Box::new(Rows { chunked, recorder, streams, holder });
    #[cfg(feature = "introspect")]
    rows.chunked.place(pgdt_core::internal::Reader::Backfill);
    let thread = ReaderThread::new(ctx.source, BACKFILL_READER);
    let in_copy = |e: Error| e.in_copy_of(|| block.header.qualified_name());
    loop {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        // Either failing as a cancelled read is the check above, reached
        // through the read rather than through the token
        // ([`cancelled_read`]). This block's re-read is abandoned either
        // way, so the caller hears the same `None`.
        let (read, mut bytes, absorbing) = match ChunkedScanner::read_on(rows, &thread, true).await
        {
            Ok(read) => read,
            Err(e) if cancelled_read(&e, cancel) => return Ok(None),
            Err(e) => return Err(in_copy(e)),
        };
        rows = read;
        let Rows { chunked, holder, .. } = &mut *rows;
        let drawing = Drawing::held(holder).parking();
        let absorbing = absorbing.expect("a read loop drawing measures its draw");
        match chunked.draw_on(drawing, &thread, &mut bytes, absorbing).await {
            Ok(()) => {}
            Err(e) if cancelled_read(&e, cancel) => return Ok(None),
            Err(e) => return Err(in_copy(e)),
        }
        let cancel = cancel.clone();
        let (scanned, end) = thread
            .run_reading(move |next| {
                let end = rows.scan_on(bytes, next, &cancel);
                (rows, end)
            })
            .await?;
        rows = scanned;
        if let Some(end) = end? {
            return Ok(Some((end, rows.recorder)));
        }
        if rows.chunked.at_end() {
            return Err(Error::UnterminatedCopyBlock { header_offset: start.header() });
        }
    }
}

/// **What a `COPY` block's serial re-read holds**, carried to its thread
/// with each job and back: its scanner, what records the block's rows,
/// whether a row outgrowing its chunk is streamed, and its draws.
struct Rows {
    chunked: ChunkedScanner,
    recorder: Recorder,
    streams: bool,
    holder: Holder,
}

impl ReadsChunks for Box<Rows> {
    /// A streamed row hands its fields to the recorder.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.chunked, Some(&mut self.recorder as &mut dyn FieldFold))
    }
}

impl Rows {
    /// **Scan `bytes` on the re-read's thread, and on into each next chunk
    /// whose draw waits on nothing**: [`scan`](Self::scan) until its events
    /// run out, then the next chunk read through `read`, its source's read
    /// on this thread, and drawn for here ([`ChunkedScanner::draw_here`])
    /// where `cancel` has not fired — one job until the block's end, the
    /// source's, a declined read or a draw that would wait, park or give up
    /// (`docs/design/decisions.md`, "D281").
    fn scan_on(
        self: &mut Box<Self>,
        mut bytes: Bytes,
        read: Option<&dyn BlockingRead>,
        cancel: &CancellationToken,
    ) -> Result<Option<CopyEnd>> {
        loop {
            let end = self.scan(bytes)?;
            if end.is_some() || self.chunked.at_end() {
                return Ok(end);
            }
            ChunkedScanner::read_here(self, read, true);
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let Self { chunked, holder, .. } = &mut **self;
            match chunked.draw_here(Drawing::held(holder).parking()) {
                Some(drawn) => bytes = drawn,
                None => return Ok(None),
            }
        }
    }

    /// **Scan `bytes` on the re-read's thread**, read and drawn for, every
    /// row handed to the recorder: the `CopyEnd` the scanner met, or `None`
    /// where the chunk's events ran out first.
    fn scan(&mut self, bytes: Bytes) -> Result<Option<CopyEnd>> {
        let Self { chunked, recorder, streams, .. } = self;
        let mut chunk = chunked.feed(bytes, Some(&mut *recorder as &mut dyn FieldFold));
        chunk.stream_rows(*streams);
        while let Some(event) = chunk.next_event()? {
            match event {
                Event::Row(row) => recorder.row(row.offset, row.raw),
                Event::CopyEnd(end) => return Ok(Some(*end)),
                // A streamed row was folded into the recorder as it went by; a
                // scanner inside a block's rows emits nothing else before
                // its `CopyEnd`.
                _ => {}
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
