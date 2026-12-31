//! A whole file's map: [`map_file`], resumed from what a cache holds and
//! back-filled where its blocks lack what was asked.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

#[cfg(feature = "introspect")]
use pgdt_core::internal::statistics_loaded;
use pgdt_core::{Error, Result};
use pgdt_dump::ReadOptions;
use pgdt_dump::attach_text;
use pgdt_dump::cache::{Held, LoadedCache, Opened, SourceWatch};
use pgdt_dump::dump_metadata_from_spans;
use pgdt_dump::internal::{Prepass, derived_diagnostics, scan_preamble};
use pgdt_io::{Arrangement, Extent, OwnedSource, ReadingRun};
use pgdt_model::internal::IgnoredRefusalsExt;
use pgdt_model::{BlockId, Diagnostic, DumpIndex, PostgresInvalidValues};
use tokio_util::sync::CancellationToken;

use crate::backfill::{
    Backfill, backfill_statistics, read_unread, report_density_shortfall,
    report_statistics_declines,
};
use crate::context::{Carved, Gathering, PassContext, ReadContext};
use crate::forward::{MapStop, cancelled_read, map_forward, splice};
use crate::interior::width::Width;
use crate::open::Pass;
use crate::statistics::account::{StatisticsAccount, StatisticsHeld, Term};
use crate::statistics::request::StatisticsRequest;

/// What one [`map_file`] run did, and **what a dump read through its map is
/// built from**: the source and the watch the open took, handed back beside
/// the map the run built over them. `resumed_from` is the frontier the run
/// *started* at: `0` for a scan that began at byte 0, the cache's
/// `scanned_through` for one that resumed.
///
/// **Only a run builds one**: its fields are public, but it is
/// `#[non_exhaustive]`, so no crate above assembles one from a map and a
/// source or a watch it was not built over, as [`Opened`] is not assembled
/// from the parts of different opens — though it may reassign a field of one
/// it holds.
#[non_exhaustive]
pub struct MapRun {
    /// The source the run read, paired with what the dump's readers hold, as
    /// the open handed them over.
    pub source: OwnedSource,
    /// The open's watch on it: every later check of the source compares
    /// against the baseline this run started from.
    pub watch: SourceWatch,
    /// The map as it stands after the run: whole-file when `interrupted` is
    /// `None` or [`StoppedIn::Backfill`], and otherwise everything up to the
    /// last block or run to have closed short of the file's end, which an
    /// interrupt saves (`SaveThrottle`) — or the whole file, where what was
    /// stopped is the read of the blocks it lists unread.
    pub index: DumpIndex,
    /// The frontier this run started from.
    pub resumed_from: u64,
    /// **Which pass the run's cancellation stopped, if it stopped one**:
    /// short of EOF, or short of re-reading every block that lacked the
    /// requested statistics or, in a strict run, that no strict parse
    /// checked. The index and the cache agree either way, but after an
    /// interrupt inside the preamble prepass, which writes nothing; whether
    /// the index describes the whole file is [`DumpIndex::is_complete`]'s to
    /// say, a stop in the mapping able to land as its map reached the end.
    pub interrupted: Option<StoppedIn>,
    /// How many blocks the scan had already mapped lacked the statistics this
    /// run asked for ([`backfill_one`](crate::internal::backfill_one)) — zero for a run
    /// stopped in its mapping ([`StoppedIn::Mapping`]), the count being taken
    /// after it.
    pub lacking_statistics: usize,
    /// How many of those were re-read — including a re-read that declined,
    /// which leaves the block lacking still.
    pub backfilled: usize,
    /// **How many blocks the map already held that no strict parse had
    /// checked were re-read to check them**, under
    /// [`PostgresInvalidValues::Strict`]
    /// ([`BlockRecord::checked_in_full`](pgdt_model::BlockRecord::checked_in_full))
    /// — zero under every other mode, and for a run stopped in its mapping,
    /// whatever it checked and banked before the interrupt.
    pub checked: usize,
    /// **How many blocks of the finished map declined to gather statistics**,
    /// under this run's allowance or an earlier, larger one, or under an
    /// earlier, smaller one where the statistics the block holds already cover
    /// this request, so nothing re-reads it
    /// ([`pgdt_model::BlockRecord::statistics_declined`]) — zero for a run the
    /// interrupt reached before the back-fill finished, which is where the
    /// count is taken. A run stating no allowance declines nothing itself, so
    /// it counts only a block an earlier run declined whose held statistics
    /// already cover this request (`docs/design/decisions.md`, "D85").
    pub declined_statistics: usize,
    /// What the run's statistics held when it returned, by term, and the most
    /// they held (`docs/design/decisions.md`, "D81").
    pub statistics: StatisticsHeld,
}

/// **Which of [`map_file`]'s passes an interrupt stopped**
/// ([`MapRun::interrupted`]), which is what says whether the back-fill's
/// counts describe anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoppedIn {
    /// The mapping of the file from the cache's frontier: the preamble's
    /// prepass, a strict run's check of the blocks a map short of EOF holds,
    /// the forward pass, or the read of the blocks the map lists unread
    /// ([`DumpIndex::unread`]), some of them then still so. The map is the
    /// file's up to the last save, and is whole where it stopped in that last
    /// read. No back-fill ran, so its counts are zero.
    Mapping,
    /// The back-fill over a map that reached EOF: the map is whole, and
    /// [`MapRun::lacking_statistics`], [`MapRun::backfilled`] and
    /// [`MapRun::checked`] say how far it got.
    Backfill,
}

impl std::fmt::Debug for MapRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The source states nothing of itself; the watch is its baseline.
        f.debug_struct("MapRun")
            .field("watch", &self.watch)
            .field("index", &self.index)
            .field("resumed_from", &self.resumed_from)
            .field("interrupted", &self.interrupted)
            .field("lacking_statistics", &self.lacking_statistics)
            .field("backfilled", &self.backfilled)
            .field("checked", &self.checked)
            .field("declined_statistics", &self.declined_statistics)
            .field("statistics", &self.statistics)
            .finish_non_exhaustive()
    }
}

/// A [`MapRun`] short of the source and the watch, which [`map_file`] holds
/// while the pass borrows them and hands back once it is over.
struct Mapped {
    index: DumpIndex,
    resumed_from: u64,
    interrupted: Option<StoppedIn>,
    lacking_statistics: usize,
    backfilled: usize,
    checked: usize,
    declined_statistics: usize,
    statistics: StatisticsHeld,
}

impl Mapped {
    fn handing_back(self, source: OwnedSource, watch: SourceWatch) -> MapRun {
        let Self {
            index,
            resumed_from,
            interrupted,
            lacking_statistics,
            backfilled,
            checked,
            declined_statistics,
            statistics,
        } = self;
        MapRun {
            source,
            watch,
            index,
            resumed_from,
            interrupted,
            lacking_statistics,
            backfilled,
            checked,
            declined_statistics,
            statistics,
        }
    }
}

/// Map the source `opened` holds end to end, **continuing from whatever its
/// cache already holds** — `pgdt parse`'s scan (`docs/design/decisions.md`,
/// "D61"). The cache is the one the open decoded and judged
/// ([`CacheMode::open`](pgdt_dump::cache::CacheMode::open)), so its refusals are made before this is called and
/// an unusable cache reaches it only as one the mode may replace, which it
/// starts cold over; the watch is the open's, taken before the cache was
/// believed, and saves go through the open's writer, which holds the cache or
/// refuses the run before it reads
/// ([`CacheWriter::require`](pgdt_dump::cache::CacheWriter::require)); the source and the watch come
/// back in the [`MapRun`], beside the map built over them. This is
/// [`map_forward`] with no stop target, plus the three whole-file facts that
/// only a scan reaching EOF may state; `pgdt_fixtures::build_index` stays the
/// eager, cache-blind producer it is held to. Rejected: teaching *it* to resume, which
/// duplicates the append at a frontier here.
///
/// **It opens with the bounded preamble prepass** `pgdt_query::Table::settle` runs, under
/// the same "unless the first database's preamble is already complete" guard
/// (`docs/design/decisions.md`, "D30"), and only for a scan starting at byte 0
/// — its spans *are* the prefix, so running it over a resumed map would
/// discard one.
///
/// **It reads every block the map lists that no pass has read**
/// ([`DumpIndex::unread`]), once the map has reached EOF and in file order,
/// as it would have mapped it, saving as it goes
/// (`docs/design/decisions.md`, "D302").
///
/// **It records what `statistics`' levels ask for**, over the blocks this run
/// maps — a data-level table's census and its data-level columns' statistics,
/// and of a metadata-level table no census — and then
/// **re-reads every block that lacks it** — one the cache already held,
/// a metadata-level one among them, one this run gathered too coarsely for
/// a stated maximum, or a run a read could contradict, which keeps none
/// (`KD193`) ([`backfill_one`](crate::internal::backfill_one)) — never replacing what a
/// block holds with less, one at a time in file order through the
/// same per-block step [`backfill_one`](crate::internal::backfill_one) takes, saving as it
/// goes and charging the run's own account. The back-fill runs once the
/// map has reached EOF, so each block resolves against whole-file metadata,
/// and a run interrupted inside it resumes into it, the blocks still lacking
/// being counted afresh. [`StatisticsRequest::default`] is the data level
/// everywhere. **Under [`PostgresInvalidValues::Strict`] it checks every field
/// it maps, and re-reads every block it holds that no strict parse checked**
/// ([`BlockRecord::checked_in_full`](pgdt_model::BlockRecord::checked_in_full)) — in the back-fill, before mapping on
/// where it resumes short of EOF, or among the blocks it lists unread.
///
/// **The three finishing steps are this function's.**
///
/// - `metadata` is recomputed over the whole span list, but an archive's,
///   which its open folded. EOF is the other
///   boundary [`dump_metadata_from_spans`] may be called at (I1), covering a
///   trailing database with no `COPY` block of its own, and a file with no
///   blocks at all.
/// - `diagnostics` are the derived ones
///   ([`pgdt_dump::internal::derived_diagnostics`]), recomputed rather than
///   inherited, being `#[serde(skip)]` — [`map_forward`] recomputes them at
///   its own EOF exit too — and what is this function's is keeping what the
///   open reported about the cache file's identity ahead of them.
/// - The cache is saved once more at the end, persisting the finished index,
///   unless the back-fill was interrupted.
///
/// **A run stopped in its mapping short of EOF states none of the three**,
/// and returns [`StoppedIn::Mapping`]: a span list cut at a `CopyEnd`
/// watermark is not a boundary `dump_metadata_from_spans` may be called at.
/// One stopped reading the blocks the map lists returns it too, having stated
/// all but the last save.
///
/// **The arrangement is the run's, taken whole**, so its two halves are one
/// carve (`docs/design/decisions.md`, "D83"): the pass reads under its
/// parallelism, and its statistics allowance ([`Arrangement::statistics_allowance`])
/// bounds what the run's statistics hold alive, the cache's loaded ones
/// included, a block whose gathering would pass it declining and recording
/// the number it declined under
/// ([`BlockRecord::statistics_declined`](pgdt_model::BlockRecord::statistics_declined);
/// `docs/design/decisions.md`, "D85"); its ledger ([`Arrangement::ledger`])
/// is what every reader of the run draws a line held past its chunk from,
/// and the statistics draw on first, its `held` being the statistics the
/// cache hands the run, which the account loads (`docs/design/decisions.md`,
/// "D157"). `invalid` is what gathering does with
/// a field its type's `*_in` refuses ([`PostgresInvalidValues`]). **Neither
/// is part of `statistics`**, which a cache's statistics are compared
/// against: they are the run's, not what the cache holds
/// (`docs/design/decisions.md`, "D19", "D103"). No options value groups
/// `read` with `invalid`, a second grouping of [`ReadOptions`], or holds the
/// arrangement too, which is resolved per run where options are reused.
///
/// **`cancel` is the caller's ask that the run stop**
/// (`docs/design/decisions.md`, "D26"): polled once per chunk, leader piece
/// and closed block, and handed to the source first so one whose wait is a
/// request drops it ([`ByteRangeSource::hint_cancellation`](pgdt_io::ByteRangeSource::hint_cancellation)); a run it stops
/// saves what it holds and returns [`MapRun::interrupted`]. A caller that
/// never stops a run passes a token it never fires.
pub async fn map_file(
    opened: Opened,
    read: ReadOptions,
    arrangement: &Arrangement,
    invalid: PostgresInvalidValues,
    statistics: &StatisticsRequest,
    cancel: &CancellationToken,
) -> Result<MapRun> {
    // The open's watch, taken before anything was read, so every later
    // observation compares against what this run started from
    // (`pgdt_dump::cache::SourceWatch`).
    let Opened { source, watch, cache, contents, writer, .. } = opened;
    watch.require_checkable(source.dump())?;
    // The run exists to write the cache, so it holds it or does not begin.
    writer.require()?;
    // Before the first read, the prepass's included: it polls nothing, so a
    // source told of the token is what stops a read it has in flight.
    source.hint_cancellation(cancel.clone());
    // Before the first read too: a source whose decode the file sizes as it
    // reads checks it against the run's floor (`docs/design/decisions.md`, "D289").
    source.hint_floor(arrangement.ledger().run_floor());
    let extent = watch.attribute(source.dump(), source.extent().await).await?;
    let width = Width::of(arrangement);
    let ctx = PassContext {
        read: ReadContext {
            source: &source,
            options: read,
            run: ReadingRun::new(arrangement.parallelism()),
            ledger: arrangement.ledger(),
            cancel,
            extent,
            width: &width,
            carved: Carved::of(arrangement, &source, extent, statistics.row_work(invalid)),
            archive: None,
        },
        cache: &writer,
        watch: &watch,
    };
    let allowance = arrangement.statistics_allowance();
    let run = map_file_watched(&ctx, (cache, contents), statistics, invalid, allowance).await;
    let mapped = watch.attribute(source.dump(), run).await?;
    Ok(mapped.handing_back(source, watch))
}

/// [`map_file`] once its watch is open, which then attributes any failure:
/// reading under `ctx`, whose parallelism and ledger are the arrangement's,
/// over what the open `held`, and bounding the account by `allowance`, the
/// arrangement's too.
async fn map_file_watched(
    ctx: &PassContext<'_>,
    (held, contents): (Held, Option<LoadedCache>),
    statistics: &StatisticsRequest,
    invalid: PostgresInvalidValues,
    allowance: Option<u64>,
) -> Result<Mapped> {
    let (source, cache, watch) = (ctx.source(), ctx.cache, ctx.watch);
    let extent = ctx.read.extent;
    // The pass is one run from here to its end, whatever it reads between one
    // of its read loops and the next, each of which registers it again.
    let _registered = ctx.read.run.register(source);
    // An archive's whole map, where no cache resumes one: the run starts from
    // none of its bytes, whatever the map covers.
    let from_contents = contents.is_some();
    let mut index = held.into_map(contents);
    refuse_recorded(invalid, cache.path(), statistics, &index)?;
    let account = Arc::new(StatisticsAccount::charging(allowance, ctx.read.ledger.clone()));
    let gathering = Gathering { request: statistics, account: &account, invalid };
    let loaded = index.statistics_heap_bytes();
    #[cfg(feature = "introspect")]
    statistics_loaded(loaded);
    account.apply(&[(Term::Loaded, loaded as i64)]);
    // Which statistics the *cache* supplied, by the one identity a block keeps
    // across the splice: what a back-fill replaces leaves this term, and what
    // this run gathered leaves `Term::Retained` instead.
    let loaded: HashSet<BlockId> = index
        .blocks()
        .filter(|block| block.record.statistics.is_some())
        .map(|block| block.address.id())
        .collect();
    // The diagnostics about the cache *file* rather than about the map — what
    // the load said about its identity; the rest are the derived ones,
    // recomputed below.
    let carried: Vec<Diagnostic> =
        index.diagnostics.drain(..).filter(Diagnostic::is_identity).collect();
    let resumed_from = match from_contents {
        true => 0,
        false => {
            extent.exact().map_or(index.scanned_through, |size| index.scanned_through.min(size))
        }
    };

    let first_db_preamble_known = index
        .metadata
        .as_ref()
        .and_then(|m| m.databases.first())
        .is_some_and(|db| db.preamble_complete);
    if resumed_from == 0 && !first_db_preamble_known {
        // Persisted before `map_forward` runs, so an interrupt in the very
        // first chunk still finds banked metadata. `scan_preamble` itself
        // polls no cancellation (`docs/design/decisions.md`, "D26") — but a
        // source told of it drops a read in flight anyway, and none of a
        // half-read preamble may be banked, which is that entry's reason.
        // Everything the prepass reads is therefore held aside until it is
        // whole.
        let prepass = async {
            let mut preamble = match scan_preamble(source, ctx.read.options, &ctx.read.run).await? {
                Prepass::Preamble(preamble) => preamble,
                met @ Prepass::Archive(_) => return Ok(met),
            };
            // Asked again rather than read off `extent`: a source whose end
            // was open at the start may have met it in the preamble's reads.
            let end = source.extent().await?.exact();
            splice(&mut preamble.spans, [], preamble.end, end);
            attach_text(source.as_ref(), &mut preamble.spans).await?;
            // A file holding no block is mapped whole here, and a map is saved
            // as complete only once its reads are checked.
            if end == Some(preamble.end) {
                ctx.watch.finish(source).await?;
            }
            Ok::<_, Error>(Prepass::Preamble(preamble))
        }
        .await;
        match prepass {
            // The archive the scan met, whole as one an open reads is
            // (`docs/design/decisions.md`, "D316"): the run builds forward
            // from it as from `contents`, from none of its bytes, banked first
            // as a preamble is.
            Ok(Prepass::Archive(archive)) => {
                index = archive;
                ctx.save(&index).await?;
            }
            Ok(Prepass::Preamble(preamble)) => {
                index.metadata = Some(Arc::new(preamble.metadata));
                index.spans = preamble.spans;
                index.roles.extend(preamble.roles);
                index.tablespaces.extend(preamble.tablespaces);
                index.scanned_through = preamble.end;
                index.standard_strings = preamble.standard_strings;
                index.line = preamble.line;
                ctx.save(&index).await?;
            }
            // **Nothing to bank, so nothing is written.** The prepass holds
            // every span aside until it is whole, and this arm is reached
            // only from a cold start, so a save here would write a map
            // describing zero bytes, which can then refuse the resume it
            // invited through `Error::CacheUnusable`. The source is asked directly,
            // there being no save left to ride ([`pgdt_dump::cache::SourceWatch`]).
            Err(e) if cancelled_read(&e, ctx.cancel()) => {
                return interrupted(ctx, index, resumed_from, &account).await;
            }
            Err(e) => return Err(e),
        }
    }

    // **A strict parse resuming a map short of EOF checks the blocks it holds
    // first**, so the first field it refuses is the first in file order. Over
    // a whole map the back-fill below checks them, in the read gathering any
    // statistics they lack — or, where it lists blocks no pass has read, their
    // read does, each in its place among them ([`read_unread`]). An archive's
    // whose end is not known is short of it here, so what a query read of it is
    // checked ahead of what is unread, whichever lies first.
    let mut checked_before = 0;
    if !extent.reached_by(resumed_from) {
        let checked =
            backfill_statistics(ctx, gathering, &mut index, HashSet::new(), Backfill::Unchecked)
                .await?;
        if checked.interrupted {
            return interrupted(ctx, index, resumed_from, &account).await;
        }
        // Banked before mapping on, which may stop at a refusal.
        if checked.checked > 0 {
            ctx.save(&index).await?;
        }
        checked_before = checked.checked;
    }

    let stopped = match map_forward(ctx, &mut index, None, Pass::Parse(gathering)).await {
        Ok(stop) => stop,
        // The interrupt arriving by another door ([`cancelled_read`]). The
        // pass's own check points save before they return and an unwinding
        // read has not, so the bank happens here, at the watermark the map
        // was already consistent at, and the exit's check follows it. Only a
        // read the leader dispatched unwinds this far; every other one the
        // pass makes is caught at a check point of its own.
        Err(e) if cancelled_read(&e, ctx.cancel()) => {
            ctx.save(&index).await?;
            return interrupted(ctx, index, resumed_from, &account).await;
        }
        Err(e) => return Err(e),
    };
    if stopped == MapStop::Interrupted {
        return interrupted(ctx, index, resumed_from, &account).await;
    }

    // The pass reached the end, so a plain map's watermark is the file's end
    // where the source could not say it at the start, and an archive's is as far
    // as the file is shown to run, which the unread blocks' read moves on.
    let size = extent.exact().unwrap_or(index.scanned_through);
    // An archive's is what its open folded: its spans hold no `\connect`, and
    // its post-data statements lie ahead of its rows (D303).
    if index.archive.is_none() {
        index.metadata = Some(Arc::new(dump_metadata_from_spans(&index.spans)));
    }
    // An archive's map lists every block where its end is not known yet, which
    // its source alone says (`docs/design/decisions.md`, "D315").
    let at_end = match index.archive {
        Some(_) => *ctx,
        None => ctx.ending_at(Extent::Exact(size)),
    };
    let unread = read_unread(&at_end, &mut index, Pass::Parse(gathering), &|_| true).await?;
    checked_before += unread.checked;
    // After that read, the runs and the catalog the findings are of being
    // among what it reads.
    let mut diagnostics = carried;
    diagnostics.extend(derived_diagnostics(
        &index,
        size,
        source.dump().compression_index().as_ref(),
    ));
    index.diagnostics = diagnostics;
    if unread.interrupted {
        return interrupted(ctx, index, resumed_from, &account).await;
    }
    // Deficiency register: `deficiency: KD267` — where this run's own first pass
    // built the index, that pass's bill is the budget the back-fill reads the
    // finished index in, an arrangement being carved once: the pass and its
    // readers' parcels, where an indexed file's bill is a decode a reader. So a
    // zstd file seats fewer readers than a run opening it indexed, by the more the
    // wider its window. A run
    // finishing a map a cache holds without statistics meets it, one whose
    // own pass left a block to re-read, gathered too coarsely for a stated
    // maximum or a run a read could contradict (`KD193`), and one of a zstd or lz4
    // dump whose last few parcels hold several blocks, those the pass ended ahead
    // of, which the forward scan above reads in the same budget. No larger allowance
    // buys those readers, the count's own bill being all the run was carved, so
    // `scan arrangement` names the budget for blocks read again, with no bytes where
    // that bill does not pay for their readers, and says nothing of those first read
    // here ("D64"). **(c) unowned**.
    let backfill =
        backfill_statistics(&at_end, gathering, &mut index, loaded, Backfill::Lacking).await?;
    let checked = checked_before + backfill.checked;
    let mut declined_statistics = 0;
    if backfill.interrupted {
        watch.check(source.dump()).await?;
    } else {
        // Before the save, so this save of a complete map is never written
        // from bytes that fail their own check ([`SourceWatch::finish`]): the
        // forward pass's end-of-file save finishes it too, and the back-fill
        // re-reads only pallets a forward pass checked. An interrupted run
        // leaves the block it stopped inside for the resume to re-read.
        watch.finish(source).await?;
        ctx.finish(&index).await?;
        report_density_shortfall(statistics, &index);
        declined_statistics = report_statistics_declines(statistics, allowance, &index);
    }
    Ok(Mapped {
        index,
        resumed_from,
        interrupted: backfill.interrupted.then_some(StoppedIn::Backfill),
        lacking_statistics: backfill.lacking,
        backfilled: backfill.reread,
        checked,
        declined_statistics,
        statistics: announce_statistics_held(&account),
    })
}

/// **[`map_file`]'s one exit for a run stopped in its mapping**
/// ([`StoppedIn::Mapping`]): the source checked, and the map as far as it is
/// consistent, with **none of the three counts a back-fill states** — a
/// strict parse's check of a map short of EOF, or among the blocks it lists
/// unread, may have re-read and banked blocks before the interrupt, and the
/// caller is told the map is short rather than what was re-read.
///
/// **The check is this exit's own**, the run's last word: an enabled save
/// makes the same one before it writes, but a disabled cache makes none at
/// all, and the prepass's interrupt saves nothing to ride
/// (`pgdt_dump::cache::SourceWatch`). The caller banks first where there is
/// anything to bank — whether that is the pass's own save at a check point
/// or one made where an unwinding read was caught.
async fn interrupted(
    ctx: &PassContext<'_>,
    index: DumpIndex,
    resumed_from: u64,
    account: &StatisticsAccount,
) -> Result<Mapped> {
    ctx.watch.check(ctx.source().dump()).await?;
    Ok(Mapped {
        index,
        resumed_from,
        interrupted: Some(StoppedIn::Mapping),
        lacking_statistics: 0,
        backfilled: 0,
        checked: 0,
        declined_statistics: 0,
        statistics: announce_statistics_held(account),
    })
}

/// Read `account` whole as a pass returns, and say what it held on the status
/// output — the total now, the peak and each term's own peak — unless it
/// never held anything: a pass that gathered, loaded or back-filled no
/// statistic prints nothing (`docs/manual/dump-inspection.md`,
/// "`--statistics-level`: what `parse` records for later queries").
fn announce_statistics_held(account: &StatisticsAccount) -> StatisticsHeld {
    let held = account.held();
    if held.peak > 0 {
        let peaks = held.term_peaks;
        tracing::info!(
            bytes = held.now.total(),
            peak_bytes = held.peak,
            retained_peak_bytes = peaks.retained,
            loaded_peak_bytes = peaks.loaded,
            gathering_peak_bytes = peaks.gathering,
            pieces_peak_bytes = peaks.pieces,
            interned_peak_bytes = peaks.interned,
            "statistics held",
        );
    }
    held
}

/// **Fail a parse refusing the fields PostgreSQL refuses at the first such
/// field `index` records an earlier parse went past**
/// ([`BlockRecord::ignored_refusals`](pgdt_model::BlockRecord::ignored_refusals)), in file order, a run's among them, in a column `statistics`
/// tracks — before anything is read, the cache being as much the dump's
/// account as a re-read of the block would be, so the verdict does not depend
/// on which run gathered it. A column the request leaves at the metadata
/// level is one a refusing parse would not key, and is passed over; among the
/// rest, the field quoted is the one a read would have met first.
///
/// **A strict parse does not read the record**: it keys every column, where
/// the record holds only what a gathering went past in the columns it keyed, so it
/// re-reads the block instead, as it re-reads every block no strict parse
/// checked, and fails at the first field there ([`backfill_statistics`]).
fn refuse_recorded(
    invalid: PostgresInvalidValues,
    cache: Option<&Path>,
    statistics: &StatisticsRequest,
    index: &DumpIndex,
) -> Result<()> {
    if invalid != PostgresInvalidValues::Default {
        return Ok(());
    }
    // Only a cache read from a file can hold a record.
    let Some(path) = cache else { return Ok(()) };
    let refused = index.blocks().find_map(|block| {
        let recorded = block.record.ignored_refusals.as_deref()?;
        let tracked = statistics.tracked_columns(&block.header)?;
        let data = block.address.header().at(block.address.data_offset);
        let at = (data, block.address.line.get());
        recorded.error_for(&tracked, &block.header, at, path)
    });
    refused.map_or(Ok(()), Err)
}
