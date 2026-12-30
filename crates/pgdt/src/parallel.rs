//! `--jobs` and `--memory`: what a caller states, what a run discovers, and
//! the arrangement each pass resolves to.

use clap::Args;
use pgdt_io::{
    Allowance, Arrangement, ArrangementRequest, BatchSpan, ByteRangeSource, Parallelism, RowWork,
};

use crate::alloc::RETAINED_BOUND;

/// The two numbers a caller states its parallelism in, shared by the two
/// scanning commands (`docs/design/decisions.md`, "I/O, memory and parallelism").
///
/// **An omitted `--jobs` is the source's own recommendation**, not a constant
/// here: [`ByteRangeSource::default_workers`] answers it, which is why
/// [`Discovered::resolve`] takes the open source
/// (`docs/design/decisions.md`, "D64"). `--jobs 1` is the serial path as a
/// property of `Parallelism::workers` rather than of anything here.
#[derive(Args)]
pub(crate) struct ParallelArgs {
    /// How many workers pgdt may ask for. Left unstated, the file decides: a
    /// local plain dump's `parse` starts on one worker and reads wider only
    /// where that is measurably faster, up to the CPUs this process was
    /// given, and `query` reads its rows serially; a local `.xz`, seekable
    /// zstd or indexed gzip, zstd or lz4 one takes the CPUs this process was
    /// given, or its own block count where that is smaller; the first pass of a
    /// local gzip, zstd or lz4 one, or of an archive's compressed table, takes
    /// up to those CPUs, each worker once there is text ready for it, where
    /// `parse` gathers statistics or checks rows, and elsewhere a gzip one's
    /// takes its physical cores at most and a zstd or lz4 one's one; and a
    /// fetched one of any kind a single worker — lowered again
    /// to the number of readers the memory allowance can pay for, where that is
    /// fewer, whether that allowance was discovered or stated with `--memory`,
    /// or is the library's default where no available memory can be read.
    /// A count stated here is never lowered that way. Under an allowance that
    /// cannot pay for every reader, those of a first pass may leave a table's
    /// statistics no room: `--jobs 4` there keeps most of the speed and leaves
    /// more. A `parse` that reads
    /// wider by trying says on stderr the most it may read at and the
    /// widths it settled at.
    ///
    /// **It states what is asked for, not what is delivered.** Some input
    /// shapes admit no parallelism whatever this says, among them a `.xz` file
    /// with one block and a compressed file whose blocks the memory allowance
    /// cannot hold, and a plain file reads with no more workers than its
    /// read-buffer budget pays a read chunk each for
    /// (`docs/manual/dump-inspection.md`).
    ///
    /// What it reaches is `query`'s row replay, cut into at most this many
    /// sub-streams merged back into file order; a `parse`'s
    /// structure scan, which splits the interior of every `COPY` block and
    /// `INSERT` run large enough to cut and folds the answers back into one
    /// block list; and how
    /// many decoded `.xz` blocks the source retains, and read buffers a plain
    /// file's pool keeps: four, or one per would-be reader where that is
    /// more, as far as the budget holds them.
    ///
    /// **On `query`, `--memory` has to cover a second cost before this number
    /// is delivered at all** — see that flag's own doc.
    #[arg(long, value_name = "N", value_parser = parse_jobs)]
    jobs: Option<usize>,
    // Kept out of the help below: `docs/design/decisions.md`, "I/O, memory
    // and parallelism" and "D84".
    /// How much memory pgdt may hold resident in total, in bytes or with a
    /// binary unit (`512m`, `4g`, `1.5g`) — the number you would give the
    /// container. Left unstated, pgdt reads the
    /// memory limit it is running under — the smallest cgroup limit that binds
    /// — and uses that; where no limit is set it stays inside half the memory
    /// the machine reports available, or the library's default where that
    /// cannot be read. A number typed here replaces whatever
    /// was discovered and is carved up exactly as a discovered limit is.
    ///
    /// **What it is carved into.** A 384 MiB reserve comes off the top for
    /// everything pgdt holds that no buffer accounts for — the runtime's
    /// threads, the allocator's per-thread arenas, the decoder state a
    /// compressed source keeps outside its pools, the binary itself. What is
    /// left is what the read buffers may hold, and the buffer budget is what
    /// as many workers spend as leave a fifth of the whole number, plus a
    /// further 256 MiB and what the allocator is billed for keeping of the
    /// memory pgdt frees, unspent — the worker count itself lowered to that
    /// where the source states a charge and `--jobs` did not. So the buffer
    /// budget a run reports is always smaller than what you typed, and the
    /// `resolved the arrangement` line on stderr names both.
    ///
    /// **What is left under that margin is what a gathering `parse`'s
    /// statistics may hold**, named as `statistics_bytes=` on the same line. A
    /// block whose statistics will not fit it is skipped — the scan finishes,
    /// stderr names the block's table and offset and what it declined under,
    /// the cache records it, and only a larger allowance re-reads it. Nothing is killed for want
    /// of statistics, and raising this is what fits a wide table.
    ///
    /// It is a real bound rather than a target: a `.xz` file that does not
    /// leave room inside the buffer budget for one reader — one of its blocks,
    /// a read buffer and the decompressor's own working memory, beside the
    /// three further blocks the pool keeps however few workers run — is read
    /// through the streaming decoder instead of being decoded a block at a
    /// time, which is correct but slower on backward reads. Raise this to buy
    /// the parcel path back on a file written with large blocks (`xz -9 -T0`,
    /// `xz --block-size=`).
    ///
    /// **It is also what decides how many of `--jobs`' workers read at once**,
    /// on both commands: the largest count whose whole cost fits inside the
    /// buffer budget. For an ordinary 24 MiB-block `.xz` the first reader is
    /// about 106 MiB and each one past the fourth about 58, so a 64 MiB buffer
    /// budget affords none of them — which is why a discovered allowance is
    /// sized off the count the source recommends rather than off a constant.
    ///
    /// **On `query` the buffer budget covers two terms rather than one**:
    /// what a worker costs to read, plus the 64 MiB a sub-stream's held batch
    /// may pin — charged on a plain file, where a batch pins read buffers the
    /// first term never counted, and not on a parcel-path `.xz`, whose
    /// first term already counts a decoded block. The workers are counted at
    /// a batch of one read chunk each, and the budget then grows toward the
    /// whole 64 MiB a batch as far as the allowance leaves room, so where it
    /// is short, rather than decline the readers, the plan narrows each
    /// sub-stream's batch span to seat them: `--jobs N` buys sub-streams with
    /// batch size rather than with buffers, down to a span of one read chunk,
    /// below which the count is cut.
    /// `parse` is unaffected by the second term: it builds no batches, so
    /// nothing on that path pins a span.
    #[arg(long, value_name = "BYTES", value_parser = parse_memory)]
    memory: Option<u64>,
}

impl ParallelArgs {
    /// [`Discovered::resolve`] over the allowance this process runs under,
    /// composing both halves in one call — what a test wants and production
    /// cannot use, a run having a line to print between them — billing no
    /// retention, as [`ParallelArgs::found`].
    #[cfg(test)]
    fn resolve(&self, source: &dyn ByteRangeSource) -> pgdt_core::Result<Resolved> {
        self.found(Allowance::discover()).resolve(
            source,
            pgdt_io::SCAN_CHUNK_DEFAULT_SIZE_BYTES,
            RowWork::Recorded,
            0,
        )
    }

    /// [`ParallelArgs::resolve`] as though discovery had found `found`: no
    /// machine is a v1 hierarchy, an unlimited host and an allocation under
    /// the reserve at once, and what each finds is `pgdt_io`'s to pin
    /// (`crates/pgdt-io/tests/data/runtime/`).
    #[cfg(test)]
    fn resolve_under(
        &self,
        found: Allowance,
        source: &dyn ByteRangeSource,
    ) -> pgdt_core::Result<Resolved> {
        self.found(found).resolve(
            source,
            pgdt_io::SCAN_CHUNK_DEFAULT_SIZE_BYTES,
            RowWork::Recorded,
            0,
        )
    }

    /// The half of the resolution that needs no dump: the flags as typed, and
    /// the allowance this process runs under. A separate step because
    /// everything on this side is true before the file is touched, while
    /// opening a fresh `.xz` walks every stream footer first
    /// (`docs/design/decisions.md`, "D64").
    ///
    /// **Read once, even where `--memory` was stated**: the mode is a fact
    /// about the run, not the flag, and every pass the run carves under no
    /// stated one resolves from this one reading, so the limit announced is
    /// then the limit carved.
    ///
    /// **What the allocator retains is billed on every pass it carves**
    /// (`crate::alloc::RETAINED_BOUND`; `docs/design/decisions.md`, "D165").
    pub(crate) fn discover(&self) -> Discovered<'_> {
        Discovered { args: self, found: Allowance::discover(), retained: RETAINED_BOUND }
    }

    /// What a run knows once discovery has found `found`, **billing no
    /// retention**: the tests pin how `pgdt` composes its flags with what
    /// discovery found, the bill's arithmetic being `pgdt_io`'s
    /// (`arrangement/tests.rs`), and `a_run_bills_what_the_allocator_retains`
    /// that [`ParallelArgs::discover`] hands the bill to every pass.
    #[cfg(test)]
    fn found(&self, found: Allowance) -> Discovered<'_> {
        Discovered { args: self, found, retained: 0 }
    }
}

/// What a run knows about its own allowance **before the dump is opened**: the
/// two flags as they were stated, `--memory` in bytes, and the allowance this process runs
/// under — a memory limit with the file that stated it, half of what the
/// machine reports available, or none where it reports nothing. Nothing here
/// is downstream of the source
/// ([`ParallelArgs::discover`]).
pub(crate) struct Discovered<'a> {
    args: &'a ParallelArgs,
    /// What discovery found, whether or not `--memory` replaces it.
    found: Allowance,
    /// What the allocator retains of what it frees, held beside every pass
    /// (`pgdt_io::ArrangementRequest::retained`).
    retained: u64,
}

impl Discovered<'_> {
    /// A flag's value as stated, or `(not stated)`.
    ///
    /// Parenthesised, like every other provenance marker on these lines, so
    /// that absence can never be read as a value.
    fn flag_display(value: Option<u64>) -> String {
        match value {
            Some(v) => v.to_string(),
            None => "(not stated)".to_string(),
        }
    }

    /// Say what was stated or discovered, before a byte of the dump is read.
    ///
    /// **The flags are reported as stated here.** Every other status line names
    /// the arrangement in the library's own vocabulary
    /// (`docs/design/decisions.md`, "D64"), except that a stated `--memory` is
    /// quoted beside the budget carved from it ([`Resolved::budget_display`]).
    pub(crate) fn announce(&self) {
        let jobs_flag = Self::flag_display(self.args.jobs.map(|j| j as u64));
        let memory_flag = Self::flag_display(self.args.memory);
        match &self.found {
            Allowance::Limit(limit) => tracing::info!(
                limit_bytes = limit.bytes,
                limit_read_from = %limit.read_from.display(),
                jobs_flag = %jobs_flag,
                memory_flag = %memory_flag,
                "running inside a stated memory allocation",
            ),
            _ => tracing::info!(
                jobs_flag = %jobs_flag,
                memory_flag = %memory_flag,
                "no memory limit found: nothing is enforcing one on this process",
            ),
        }
    }

    /// The [`Parallelism`] these flags state over `source`, filling in what was
    /// omitted.
    ///
    /// **A stated flag wins outright; absence is what asks the source**
    /// (`docs/design/decisions.md`, "D64"). There is no spelling for
    /// "discover", and `--jobs 0` is refused by [`parse_jobs`].
    ///
    /// **A stated `--memory` and a discovered limit are the same number to
    /// the library** (`docs/design/decisions.md`, "D83"): the allowance is
    /// typed or read, and `pgdt_io::Arrangement::resolve` carves both the same
    /// way, so the environment's allowance is carved only where the flag is
    /// absent. Only a
    /// *recommended* count is lowered to fit (`docs/design/roadmap.md`, "A
    /// default runs as fast as the allocation permits"); either allowance may
    /// put the budget below `DEFAULT_MEMORY_BUDGET`, and what it affords still
    /// binds through `pgdt_io`'s `worker_count`.
    ///
    /// **A carved budget reaches the library at every worker count**, the
    /// serial state carrying one of its own
    /// (`docs/design/decisions.md`, "I/O, memory and parallelism"). Only a
    /// resolved-serial arrangement can state no budget: `Workers::memory_bytes`
    /// is not an `Option`, so that variant carries `DEFAULT_MEMORY_BUDGET`
    /// bare.
    ///
    /// **`held` is what the pass keeps resident besides its workers while
    /// they are carved**: the heap a cache's statistics hold once a pass loads
    /// them — the opened cache's index — billed
    /// against the margin's ceiling as the provider bills a resident map, so
    /// it lowers the count first and, where the count cannot fall, the budget,
    /// under an allowance carved with a margin — half of what the machine
    /// reports available is not, and holds nothing off
    /// (`pgdt_io::ArrangementRequest::statistics`; `docs/design/decisions.md`,
    /// "D85"); under either it comes off what one reader may hold of a line
    /// ("D161"). A caller holding none passes `0`.
    /// What the allocator retains is held beside it on every pass
    /// ([`ParallelArgs::discover`]).
    ///
    /// **A mapping pass asks what the source recommends to one**
    /// (`pgdt_io::ArrangementRequest::of`): a plain file's ceiling, which its
    /// interior split probes up to from one, and one still being indexed, where
    /// `work` records its rows, a ceiling it seats a reader a parcel up to
    /// (`docs/design/decisions.md`, "D2", "D201").
    ///
    /// **A source whose one decode the allowance cannot leave one reader is
    /// refused here**, before a pass reads a byte (`pgdt_io::Arrangement::resolve`;
    /// `docs/design/decisions.md`, "D288").
    ///
    /// `chunk` is the read chunk the pass reads by, which a source prices its
    /// readers at (`docs/design/decisions.md`, "D4", "D7"), and `work` whether
    /// it records the rows it reads, by which one still building its index says
    /// what decoding ahead of them holds ("D344").
    pub(crate) fn resolve(
        &self,
        source: &dyn ByteRangeSource,
        chunk: usize,
        work: RowWork,
        held: u64,
    ) -> pgdt_core::Result<Resolved> {
        let request = ArrangementRequest::of(source, chunk, work, self.args.jobs);
        self.resolve_carving(request, held, Carve::default())
    }

    /// `request` resolved, carving `carve` — the charge of the longest
    /// line a read over mapped blocks will hold, the rows each of its
    /// readers holds, and the span each one's batch pins — with the readers
    /// (`pgdt_io::ArrangementRequest::line_charge`, `reader_charge`, `span`).
    fn resolve_carving(
        &self,
        request: ArrangementRequest,
        held: u64,
        carve: Carve,
    ) -> pgdt_core::Result<Resolved> {
        // A stated `--memory` replaces the discovered allowance rather than
        // bypassing the reserve and the margin: one carving, whichever end
        // the allowance came from. With neither, a machine that has said
        // nothing is read at half of what it reports available (`RT8`), and
        // `MemAvailable` unreadable leaves no allowance at all, which declines
        // nothing, the library's default capping a source's charge
        // (`docs/design/decisions.md`, "D11", "D85").
        let allowance = self.args.memory.map_or_else(|| self.found.clone(), Allowance::Stated);
        let request = ArrangementRequest {
            statistics: held,
            line_charge: carve.line,
            reader_charge: carve.reader,
            span: carve.span,
            retained: self.retained,
            ..request
        };
        let arrangement = Arrangement::resolve(&allowance, request)?;
        let charged = request.worker_memory.filter(|memory| !memory.is_zero());
        let asks = charged.map(|memory| {
            let jobs = arrangement.recommended_jobs().unwrap_or(arrangement.parallelism().jobs());
            memory.plus_per_worker(carve.span.ceiling).at(jobs)
        });
        let one_reader = charged.map(|memory| memory.at(1));
        Ok(Resolved { arrangement, asks, one_reader })
    }

    /// **`query`'s passes, each carved around what it holds**: the mapping
    /// pass around the statistics a loaded cache hands it, `held` its index's
    /// heap, and the replay — carved only once that pass has settled the
    /// table ([`Discovered::resolve_replay`]) — around the settled table's,
    /// which the table and its plan keep (`pgdt_query::TablePartitions::under`).
    /// Each from the one allowance with nothing drawn, since the two never
    /// run at once and the map is gone before a row is read
    /// (`docs/design/decisions.md`, "D85").
    pub(crate) fn resolve_pass(
        &self,
        source: &dyn ByteRangeSource,
        chunk: usize,
        held: u64,
    ) -> pgdt_core::Result<QueryPass> {
        let resolved = self.resolve(source, chunk, RowWork::Passed, held)?;
        Ok(QueryPass { resolved, held, carve: Carve::default() })
    }

    /// **`query`'s replay**, carved as [`Discovered::resolve_pass`] carves a
    /// pass and around `carve` too: the charge of the longest line the
    /// settled table's blocks hold at its query's factor
    /// (`pgdt_query::Table::line_charge`), so that line is admitted without
    /// waiting on its readers (`docs/design/decisions.md`, "D157"), and the
    /// rows each reader of a run holds beside it
    /// (`pgdt_query::Table::reader_charge`, "D190"), and the span each
    /// reader's batch pins, its budget rising toward it at the count solved at
    /// its floor (`pgdt_query::Table::span_charge`, "D84"). **It plans its
    /// cut before it reads**, so a source's ceiling is taken at its floor, one
    /// (`pgdt_io::ArrangementRequest::planned`; "D2", "D201").
    pub(crate) fn resolve_replay(
        &self,
        source: &dyn ByteRangeSource,
        chunk: usize,
        held: u64,
        carve: Carve,
    ) -> pgdt_core::Result<QueryPass> {
        let request = ArrangementRequest::planned(source, chunk, self.args.jobs);
        Ok(QueryPass { resolved: self.resolve_carving(request, held, carve)?, held, carve })
    }
}

/// What a replay's lines are carved before its readers
/// ([`Discovered::resolve_replay`]): nothing for a mapping pass.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Carve {
    /// The charge of its longest line (`pgdt_query::Table::line_charge`).
    pub(crate) line: u64,
    /// The rows each of its readers holds
    /// (`pgdt_query::Table::reader_charge`).
    pub(crate) reader: u64,
    /// The span each of its readers' batches pins
    /// (`pgdt_query::Table::span_charge`).
    pub(crate) span: BatchSpan,
}

/// One of `query`'s passes, the arrangement it runs under beside the
/// statistics heap it was carved around ([`Discovered::resolve_pass`]).
pub(crate) struct QueryPass {
    /// The mapping pass's handed whole to [`pgdt_query::Table::settle`], its
    /// count and budget on its own `scan started` line; the replay's handed
    /// whole to [`pgdt_query::Table::plan`], which `resolved the arrangement`
    /// announces and a plan note's origin clause quotes.
    pub(crate) resolved: Resolved,
    /// The statistics heap the pass holds while it runs.
    held: u64,
    /// The longest line's charge and each reader's the replay was carved
    /// around.
    carve: Carve,
}

impl QueryPass {
    /// The span the mapping pass's own lines — `scan started`, `scan
    /// arrangement`, `scan complete` — are said inside, carrying
    /// `held_bytes`, what the pass was carved around. Its presence is the
    /// cause, so no `bound_by=` rides it (`docs/design/decisions.md`, "D64",
    /// "D85").
    ///
    /// **Opened whenever the cache holds statistics**, not only where they
    /// cut the count: the pass's budget can then differ from what it would
    /// be holding none, stated `--jobs` or not. It prefixes only what the
    /// pass emits, so a cache that already settles the table, whose query
    /// maps nothing, prints none of it.
    pub(crate) fn mapping_span(&self) -> tracing::Span {
        if self.held == 0 {
            return tracing::Span::none();
        }
        tracing::info_span!("mapping", held_bytes = self.held)
    }

    /// The replay's `resolved the arrangement`, said once the mapping pass
    /// has settled the table and the replay is carved: [`Resolved::announce`],
    /// with `held_bytes=` where the settled table holds statistics,
    /// `line_bytes=` where its longest line was carved and `reader_bytes=`
    /// where each reader's term was. Said once,
    /// after the pass: before it the line would name a count the held
    /// statistics may lower; a pass that maps nothing prints no carve of
    /// its own.
    pub(crate) fn announce_replay(&self) {
        self.resolved.announce_holding(self.held, self.carve);
    }
}

/// What a run resolved its two parallelism numbers to, and where each came
/// from — the library's [`Arrangement`], spelled for `pgdt`'s status lines.
/// **Provenance never enters [`Parallelism`]** and cannot be recovered from
/// one downstream (`docs/design/decisions.md`, "D64"); the arrangement carries
/// it beside.
#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    arrangement: Arrangement,
    /// What the source's recommended charge spends at the count asked for,
    /// a replay's whole batch span beside it, uncapped, or `None` where it
    /// recommends no charge: a budget below it is one the allowance or the
    /// estimate bound rather than the source.
    asks: Option<u64>,
    /// One reader's whole charge as the source recommends it, its decode
    /// included, or `None` where it recommends none
    /// ([`Resolved::below_one_reader`]).
    one_reader: Option<u64>,
}

impl Resolved {
    pub(crate) fn parallelism(&self) -> Parallelism {
        self.arrangement.parallelism()
    }

    /// The library's arrangement itself, which a gathering pass takes whole
    /// so its parallelism and its statistics allowance stay one carve
    /// (`pgdt_mapping::map_file`).
    pub(crate) fn arrangement(&self) -> &Arrangement {
        &self.arrangement
    }

    /// Whether the budget is below what the source's charge asks for, so
    /// the allowance or the estimate rather than the source bound it.
    fn cut(&self) -> bool {
        self.asks.is_some_and(|asks| self.parallelism().budget_bytes() < asks)
    }

    /// The worker count and its provenance, for a status line.
    ///
    /// **A recommended count reads differently from a stated one**: a
    /// recommendation is printed lowered to what the allowance affords, a
    /// stated `--jobs` as typed. What did the lowering is named — the stated
    /// allowance, the allocation, half of what the machine reports available
    /// or the library's default, each a different number to change — with
    /// [`Resolved::budget_display`] beside it naming the number
    /// (`docs/design/roadmap.md`, "A default runs as fast as the allocation
    /// permits").
    fn jobs_display(&self) -> String {
        let jobs = self.parallelism().jobs();
        match self.arrangement.recommended_jobs() {
            None => format!("{jobs} (stated)"),
            Some(asked) if asked > jobs => {
                let by = match self.arrangement.allowance() {
                    Allowance::Stated(_) | Allowance::Setting(_) => "the stated allowance",
                    Allowance::Limit(_) => "the allocation",
                    Allowance::HalfAvailable(_) => "half of what the machine reports available",
                    Allowance::NoneFound => "the default budget",
                };
                format!("{jobs} (recommended by the source; lowered from {asked} by {by})")
            }
            Some(_) => format!("{jobs} (recommended by the source)"),
        }
    }

    /// The **read-buffer budget** and where the allowance behind it came
    /// from.
    ///
    /// **The number here is never the number typed**, `--memory` being a
    /// resident allowance the reserve and the margin are carved out of
    /// (`docs/design/decisions.md`, "D83"), so a stated allowance is named
    /// beside the budget exactly as a discovered limit is rather than being
    /// abbreviated to `(stated)`.
    ///
    /// Six spellings, one per origin that can bind the number: the flag; a
    /// discovered limit, named by the file that stated it (`memory.high`
    /// throttles where `memory.max` kills, and either may be an ancestor's);
    /// and with neither, the source's own recommendation where nothing cut
    /// it, half of what the machine reports available or the library's
    /// default where that cut it — the default being the estimate where
    /// `MemAvailable` cannot be read (`docs/design/decisions.md`, "D11") —
    /// and the library's default where the source recommends no charge.
    fn budget_display(&self) -> String {
        let bytes = self.parallelism().budget_bytes();
        match self.arrangement.allowance() {
            Allowance::Stated(allowance) | Allowance::Setting(allowance) => {
                format!("{bytes} (stated: --memory allows {allowance} resident byte(s))")
            }
            Allowance::Limit(limit) => format!(
                "{bytes} (discovered: {} states a limit of {} byte(s))",
                limit.read_from.display(),
                limit.bytes
            ),
            _ if self.asks.is_none() => {
                format!("{bytes} (default: this source states no charge of its own)")
            }
            Allowance::HalfAvailable(half) if self.cut() => format!(
                "{bytes} (no limit found: half of what the machine reports available, \
                 {half} byte(s))"
            ),
            Allowance::NoneFound if self.cut() => format!(
                "{bytes} (default: no limit found and the machine's available memory could not \
                 be read)"
            ),
            Allowance::HalfAvailable(_) | Allowance::NoneFound => {
                format!("{bytes} (no limit found: what this source asks for)")
            }
        }
    }

    /// The clause a budget-quoting plan note carries — the half of the story
    /// the library cannot tell. A [`pgdt_query::PlanNote`] that names the
    /// budget which bound the plan
    /// ([`pgdt_query::PlanNote::budget_bytes`]) gets where that number came
    /// from appended: the same [`Resolved::budget_display`] the mode report
    /// prints (`docs/design/decisions.md`, "D64"). One that names no budget —
    /// a statistics skip — takes no clause, there being no number to source.
    ///
    /// **Printed whichever end the allowance came from.** A note names the
    /// budget that bound the plan, and under `--memory` that is a carved
    /// number rather than the one typed, so the clause is what connects the
    /// two (`docs/design/decisions.md`, "D83").
    pub(crate) fn plan_note_origin(&self) -> String {
        format!(" — the budget in force is {}", self.budget_display())
    }

    /// **A mapping pass's budget below one reader's whole charge**, said as
    /// a query's replay says it (`pgdt_query::PlanNoteKind::AllocationBelowFloor`)
    /// in that note's sentence, with [`Resolved::plan_note_origin`] beside it,
    /// or `None` where the budget holds one reader or the source recommends no
    /// charge. The floors still run it, so it is never a refusal; what no floor
    /// shrinks, one decode, was already refused as this was resolved
    /// (`pgdt_io::Arrangement::resolve`; `docs/design/decisions.md`, "D288").
    ///
    /// **It names the allowance alone**: a recommended charge is one a larger
    /// allowance raises the budget toward (`Parallelism::allowance_raises_budget`),
    /// and whether a smaller read chunk lowers this source's reader is the
    /// partitioning advice a pass asks per region
    /// (`pgdt_io::Partitioning::sized_by_read_chunk`), which no resolution reads.
    pub(crate) fn below_one_reader(&self) -> Option<String> {
        let memory_bytes = self.parallelism().memory_bytes()?;
        let unit_bytes = self.one_reader.filter(|&one| memory_bytes < one)?;
        Some(format!(
            "a memory budget of {memory_bytes} byte(s) is less than the {unit_bytes} byte(s) one \
             reader of this source holds, so this runs at its one-slot floor whatever \
             concurrency is asked for — what lifts it off the floor is a larger memory budget, \
             which a larger allowance raises{}",
            self.plan_note_origin()
        ))
    }

    /// **What this run's statistics may hold**, carved from the allowance in
    /// force after the workers ([`Arrangement::statistics_allowance`]). `None`
    /// — no flag, no limit and no `MemAvailable` — declines nothing.
    pub(crate) fn statistics_allowance(&self) -> Option<u64> {
        self.arrangement.statistics_allowance()
    }

    /// The statistics allowance and, in a word, where the number behind it
    /// came from, as [`Resolved::budget_display`] names the buffer budget's.
    fn statistics_allowance_display(&self) -> String {
        let Some(bytes) = self.statistics_allowance() else {
            return "(none: no limit found and the machine's available memory could not be read)"
                .to_string();
        };
        let origin = match self.arrangement.allowance() {
            Allowance::Stated(_) | Allowance::Setting(_) => "stated",
            Allowance::Limit(_) => "discovered",
            Allowance::HalfAvailable(_) | Allowance::NoneFound => {
                "half of what the machine reports available"
            }
        };
        format!("{bytes} ({origin})")
    }

    /// Say, once per scanning command and before the pass it arranges
    /// starts, what the source's recommendation and the allowance fitted to
    /// — `query`'s replay's once its mapping pass has settled the table
    /// ([`QueryPass::announce_replay`]).
    ///
    /// **The line that names the count the allowance lowered** — a query's
    /// mapping pass, carved around its cached statistics, says what it was
    /// carved around on its own lines' span ([`QueryPass::mapping_span`]), and a
    /// leader's shortfall is `scan arrangement`'s `bound_by=` — which is why
    /// the report is two lines: neither number
    /// exists until the file has been opened and asked
    /// ([`Discovered::announce`] carries the half that does). A recommendation
    /// cut to fit otherwise surfaces as unexplained slowness — with no limit
    /// found pgdt stays inside half of what the kernel says is available
    /// (`RT8`), or the library's default where that cannot be read
    /// (`docs/design/decisions.md`, "D64").
    pub(crate) fn announce(&self) {
        self.announce_holding(0, Carve::default());
    }

    /// [`Resolved::announce`], naming `held` as `held_bytes=` where the pass
    /// was carved around statistics it holds, and `carve`'s as `line_bytes=`
    /// where it was carved around its longest line and `reader_bytes=` where
    /// around what each reader holds.
    fn announce_holding(&self, held: u64, carve: Carve) {
        let (jobs, memory_bytes) = (self.jobs_display(), self.budget_display());
        let statistics_bytes = self.statistics_allowance_display();
        // A field `None` names is left off the line.
        let held_bytes = (held > 0).then_some(held);
        let line_bytes = (carve.line > 0).then_some(carve.line);
        let reader_bytes = (carve.reader > 0).then_some(carve.reader);
        tracing::info!(
            %jobs,
            %memory_bytes,
            %statistics_bytes,
            held_bytes,
            line_bytes,
            reader_bytes,
            "resolved the arrangement",
        );
    }
}

/// A `--jobs` value: a worker count, and never zero. Zero would read as one
/// through `Parallelism::workers`, and silently answering "serial" is a
/// surprise a flag should not hold (`docs/design/decisions.md`, "D64").
fn parse_jobs(text: &str) -> std::result::Result<usize, String> {
    match text.parse::<usize>() {
        Ok(0) => Err("a job count of 0 would run no workers; --jobs 1 is the serial path".into()),
        Ok(n) => Ok(n),
        Err(e) => Err(e.to_string()),
    }
}

/// A `--memory` value: a byte count, with an optional binary unit through the
/// parser `SET pgdump.memory` takes (`pgdt_core::parse_bytes`), and never
/// zero. Zero is not an allowance a process can run inside at all.
///
/// **Anything at or below `MEMORY_RESERVE` is accepted and carves to a budget
/// of nothing but a source's one decode**, which the floors inside the mechanism turn into one reader at its
/// floors — a refusal here would be this crate deciding how small an
/// allocation may be (`docs/design/decisions.md`, "D83"). What the floors
/// cannot shrink, a line or a compressed source's one decode, the arrangement
/// refuses ("D211", "D288").
fn parse_memory(text: &str) -> std::result::Result<u64, String> {
    match pgdt_core::parse_bytes(text, "--memory")? {
        0 => Err("a memory allowance of 0 leaves no room to run in".into()),
        n => Ok(n),
    }
}

#[cfg(test)]
mod tests;
