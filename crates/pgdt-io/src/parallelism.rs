//! A caller's stated parallelism, what a source holds resident per worker,
//! and how many sub-streams a budget affords — the rule the scan and the
//! leader share.

use std::num::NonZeroUsize;

use crate::memory::{DEFAULT_MEMORY_BUDGET, MEMORY_RESERVE, margin_allowance};

/// What a source holds resident while some number of concurrent workers read
/// it — **a shape rather than a scalar**, because the cost is not linear in
/// the count. See `docs/design/decisions.md`, "D4".
///
/// Two terms:
///
/// - **per worker**, paid once for each concurrent reader, which is what
///   [`Partitioning::partition_bytes`](crate::Partitioning::partition_bytes) states; and
/// - a **shared pool**, `(pool_depth.max(workers) − 1) × pool_unit` — the
///   buffers a pool retains beside the one each worker is filling, which is
///   the parcel pool's retention list and nothing every other source has.
///
/// **The pool term is arithmetic from `BufferPool`, not a safety margin.**
/// `BufferPool::slots` clamps the parcel pool at `POOL_DEPTH` or the readers still reading, whichever is more, and
/// `ParcelCache::slot` drains the retention list to `slots − 1` *before*
/// obtaining the buffer a landed decode (`Decoding::land`, of a `ParcelCache::claim`) then pushes back onto it, so
/// the pool holds `slots − 1` retained pallets beside the one pallet each worker
/// has in flight — unbounded in the pallet size, which is why
/// [`MEMORY_RESERVE`] cannot absorb it.
///
/// deficiency: KD111 — at 128 MiB blocks and five parcel-path readers, the
/// process holds one pallet more than this bills in two reps of three: Rust's
/// live high-water, counted in front of the allocator, sits within a few MiB
/// of one pallet above the charge's Rust terms there, and in the third rep at
/// them (`runs/measure-20261021T151351/`, `reserve`'s instrument tables). At
/// four readers on 128 MiB blocks, and at every count from one reader to
/// twenty-four on 24 MiB, it holds none. Nothing here names the pallet. The one
/// read at every count from two readers up at `27593d2c` is gone; its
/// candidate was a worker still holding its own pallet while its tail read
/// decoded its successor's into a second slot, which a miss on a pallet in
/// flight no longer does
/// (`ParcelCache::claim`). Being the program's, it is on every
/// allocator, and in that re-take
/// [`MEMORY_UNPOOLED_BOUND`](crate::internal::MEMORY_UNPOOLED_BOUND) absorbed it. **(b) owned by P23**: closing it
/// means a re-take, and billing the pallet here if it stays.
///
/// **A budget is solved against this, never divided by it**
/// ([`WorkerMemory::affords`]).
///
/// **Part of the per-worker term may be one decode** ([`WorkerMemory::decoder`]):
/// what a compressed source's reader holds to decode at all, sized by the file
/// rather than the budget, so no floor shrinks it and a carve never clamps it
/// (`docs/design/decisions.md`, "D288").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkerMemory {
    per_worker: u64,
    decoder: u64,
    pool_unit: u64,
    pool_depth: usize,
}

impl WorkerMemory {
    /// A cost that is `per_worker` bytes a worker and nothing else — every
    /// source's shape but the parcel-path one's.
    pub const fn per_worker(per_worker: u64) -> Self {
        Self { per_worker, decoder: 0, pool_unit: 0, pool_depth: 0 }
    }

    /// State that `decoder` bytes of the per-worker term are one decode, which
    /// the floors cannot shrink — at most the per-worker term itself
    /// (`docs/design/decisions.md`, "D288").
    pub const fn decoding(mut self, decoder: u64) -> Self {
        self.decoder = if decoder < self.per_worker { decoder } else { self.per_worker };
        self
    }

    /// **The one decode each reader holds whatever its budget**, inside
    /// [`WorkerMemory::bytes_per_worker`]: zero for a source decoding nothing
    /// (`docs/design/decisions.md`, "D288").
    pub const fn decoder(self) -> u64 {
        self.decoder
    }

    /// State that a pool retains `unit` bytes for every slot but the one the
    /// worker in flight is filling, over a pool `depth` slots deep or one slot
    /// per worker, whichever is more — on top of the per-worker term.
    pub const fn pooling(mut self, unit: u64, depth: usize) -> Self {
        self.pool_unit = unit;
        self.pool_depth = depth;
        self
    }

    /// The per-worker term alone — **what one concurrent reader holds on its
    /// own**, and what a reader is billed
    /// ([`Partitioning::partition_bytes`](crate::Partitioning::partition_bytes)),
    /// a cut being sized apart from it (`docs/design/decisions.md`, "D8").
    ///
    /// It is deliberately not "what one more reader adds", which is not one
    /// number: the shared pool grows by a unit for every reader past
    /// `pool_depth` and by nothing below it. What stays true at every count is
    /// that a reader holds this much of its own — [`WorkerMemory::at`] is what
    /// a caller sizing an allowance asks.
    pub const fn bytes_per_worker(self) -> u64 {
        self.per_worker
    }

    /// The shared pool at `workers` readers: `pool_depth.max(workers) − 1`
    /// units, which is `BufferPool::slots` less the slot a decode is writing
    /// into — flat up to the depth and rising with the count above it, and
    /// zero for a shape with no pool unit ([`WorkerMemory::per_worker`]) or a
    /// depth of at most one at one reader.
    pub fn pool_bytes(self, workers: usize) -> u64 {
        (self.pool_depth.max(workers).saturating_sub(1) as u64).saturating_mul(self.pool_unit)
    }

    /// What `workers` concurrent readers cost, in bytes.
    pub fn at(self, workers: usize) -> u64 {
        self.per_worker.saturating_mul(workers as u64).saturating_add(self.pool_bytes(workers))
    }

    /// Whether this source states no cost at all, which is the declining
    /// default: such a source is bounded by the caller's own count and by
    /// nothing here.
    pub const fn is_zero(self) -> bool {
        self.per_worker == 0 && self.pool_unit == 0
    }

    /// **What holds a reader of either**: each term the larger of the two, so
    /// a run carved by it affords whichever its readers read.
    #[must_use]
    pub fn most(self, other: Self) -> Self {
        Self {
            per_worker: self.per_worker.max(other.per_worker),
            decoder: self.decoder.max(other.decoder),
            pool_unit: self.pool_unit.max(other.pool_unit),
            pool_depth: self.pool_depth.max(other.pool_depth),
        }
    }

    /// The same shape with `extra` bytes added to the per-worker term — what a
    /// caller pinning a batch of its own on top of the source's charge pays
    /// (`pgdt_query`'s `plan_partitions`).
    pub const fn plus_per_worker(mut self, extra: u64) -> Self {
        self.per_worker = self.per_worker.saturating_add(extra);
        self
    }

    /// The largest count in `1..=most` that `cap` affords, **never zero**: a
    /// cap too small for even one worker is a real arrangement, and one worker
    /// is what the floors inside the mechanism deliver there.
    ///
    /// **Two regimes, because the cost is piecewise linear.** At or above
    /// `pool_depth` every reader adds its own term *and* a pool slot, so the
    /// cost is `n × (per_worker + pool_unit) − pool_unit` and the largest
    /// affordable count there is a single division. Below the depth the shared
    /// pool is a constant `(pool_depth − 1)` units, so the cost is linear again
    /// with a different intercept; those candidates are enumerated rather than
    /// divided for, and there are at most `pool_depth` of them — which every
    /// shipped shape with a pool sets to `POOL_DEPTH` and every other to zero,
    /// though the type accepts any.
    ///
    /// The cost is non-decreasing in the count on both pieces, so the first
    /// regime's answer is final whenever it reaches the depth at all.
    pub fn affords(self, cap: u64, most: usize) -> usize {
        let most = most.max(1);
        let above = match self.per_worker.saturating_add(self.pool_unit) {
            0 => most,
            slope => usize::try_from(cap.saturating_add(self.pool_unit) / slope)
                .unwrap_or(usize::MAX)
                .min(most),
        };
        if above >= self.pool_depth {
            return above.max(1);
        }
        (1..=most.min(self.pool_depth)).rev().find(|workers| self.at(*workers) <= cap).unwrap_or(1)
    }
}

/// How much concurrency a caller allows a scan or a query, and how much
/// memory that concurrency may hold.
///
/// **The library defaults to a [`Parallelism::Serial`] stating no budget**,
/// which is the serial code path and not a pool of one. See
/// `docs/design/decisions.md`, "D1".
///
/// **Two numbers, and whichever binds first wins**, mirroring
/// `pgdt_xz_seek::Bulk::new(workers, budget_bytes)`. Neither is defaulted inside
/// [`Parallelism::Workers`].
///
/// **The bytes here are a resolved pool budget, not the allowance a person
/// states.** A caller that means "this is all the memory the process may have"
/// says so through [`Arrangement::resolve`](crate::Arrangement::resolve), which carves the budget out of
/// it; what survives into this type is the carved number, because that is the one
/// every pool and every affordability test reads
/// (`docs/design/decisions.md`, "D83").
///
/// **Three constructors**: [`Arrangement::resolve`](crate::Arrangement::resolve), which carves an
/// allowance; [`Parallelism::workers`], for a caller stating both numbers
/// already resolved; and [`Parallelism::default`], the serial path stating
/// nothing.
///
/// **`Serial` is a state, not the number one.** One worker and the serial path
/// are the same execution, so [`Parallelism::workers`] answers `Serial` for a
/// count of one rather than a degenerate `Workers`, which keeps "is this
/// parallel" a match on any value they make; the variants are public, and a
/// `Workers` of one built by hand is answered as parallel. The two numbers are independent, so the
/// collapse takes only the count down: `Serial` carries the stated budget as
/// an `Option`, and `None` is the distinct fact that nobody stated a budget at
/// all ([`Parallelism::default`], answered by [`DEFAULT_MEMORY_BUDGET`]).
///
/// **Three mechanisms read it.** `memory_bytes`
/// sizes both pools in a source and decides whether a compressed source can
/// afford to decode a whole parcel (`docs/design/decisions.md`, "D15"); `jobs`
/// sets the parcel pool's depth and a plain file's chunk pool's, `POOL_DEPTH`
/// or the readers still reading if more, and — capped by what the bytes afford — how many
/// sub-streams a partitioned replay is cut into
/// (`pgdt_query::Table::plan`), a ceiling rather than a request. The
/// third is `pgdt_mapping::interior`, which cuts a `COPY` block's interior and
/// an `INSERT` run into as many pieces at a time
/// (`docs/design/decisions.md`, "D48").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parallelism {
    /// The serial code path: one thread, reading in file order — inside
    /// `memory_bytes` where the caller stated one.
    Serial {
        /// What that one thread's source may hold in pooled buffers, in
        /// bytes, or `None` where the caller stated no allowance at all. The
        /// worker count collapsing to the serial path says nothing about the
        /// budget beside it, so the budget survives the collapse.
        memory_bytes: Option<u64>,
    },
    /// At most `jobs` concurrent workers, holding at most `memory_bytes`
    /// between them.
    Workers {
        /// The ceiling on concurrent workers — a ceiling rather than a
        /// request, since some input shapes admit no parallelism at all.
        jobs: NonZeroUsize,
        /// What those workers may hold in their source's **pools**, in bytes —
        /// a resolved budget and not the resident allowance it was carved from
        /// ([`Arrangement::resolve`](crate::Arrangement::resolve)), which is the number a memory cgroup is
        /// denominated in. A worker count cannot be promised to either: what a
        /// given count costs scales with the source's pallet size
        /// ([`WorkerMemory::at`]).
        memory_bytes: u64,
    },
}

/// The library's own default: the serial path, stating no budget
/// (`docs/design/decisions.md`, "D1").
impl Default for Parallelism {
    fn default() -> Self {
        Self::Serial { memory_bytes: None }
    }
}

impl Parallelism {
    /// `jobs` workers inside `memory_bytes`, or the serial path inside that
    /// same budget where `jobs` is one or zero.
    ///
    /// **The collapse is on the worker count alone**: the bytes beside a count
    /// of one were still stated, so they ride through into
    /// [`Parallelism::Serial`]'s own field.
    ///
    /// Zero reads as one rather than as an error, exactly as
    /// `pgdt_xz_seek::Bulk::new` reads it: it is a shape a caller's own arithmetic
    /// produces.
    pub fn workers(jobs: usize, memory_bytes: u64) -> Self {
        match NonZeroUsize::new(jobs) {
            Some(jobs) if jobs.get() > 1 => Self::Workers { jobs, memory_bytes },
            _ => Self::Serial { memory_bytes: Some(memory_bytes) },
        }
    }

    /// Whether this is the serial path — a match on the variant, so a stated
    /// budget does not change the answer.
    pub fn is_serial(&self) -> bool {
        matches!(self, Self::Serial { .. })
    }

    /// The bytes this caller allows, or `None` where it stated none — which is
    /// [`Parallelism::default`] and nothing else.
    ///
    /// `None` rather than [`DEFAULT_MEMORY_BUDGET`]: a source that already
    /// holds a budget from an earlier announcement must be able to tell "the
    /// caller said nothing" from "the caller stated that same number".
    pub fn memory_bytes(&self) -> Option<u64> {
        match self {
            Self::Serial { memory_bytes } => *memory_bytes,
            Self::Workers { memory_bytes, .. } => Some(*memory_bytes),
        }
    }

    /// The bytes every pool budgets under: [`Parallelism::memory_bytes`], or
    /// [`DEFAULT_MEMORY_BUDGET`] — what a pool falls back to — where nobody
    /// stated one.
    pub fn budget_bytes(&self) -> u64 {
        self.memory_bytes().unwrap_or(DEFAULT_MEMORY_BUDGET)
    }

    /// The ceiling on concurrent workers: one for [`Parallelism::Serial`],
    /// which *is* one worker rather than none.
    pub fn jobs(&self) -> usize {
        match self {
            Self::Serial { .. } => 1,
            Self::Workers { jobs, .. } => jobs.get(),
        }
    }

    /// [`Parallelism::within_shared`] with nothing drawn, held or lined —
    /// the carving alone, which the tests pin.
    #[cfg(test)]
    pub(crate) fn within(jobs: usize, memory: Option<WorkerMemory>, allowance: u64) -> Self {
        Self::within_shared(jobs, memory, allowance, 0, 0, Lines::default(), BatchSpan::default())
    }

    /// The arrangement `jobs` workers take inside a **resident allowance** —
    /// a discovered limit, `pgdt --memory`, and an embedder that means by its
    /// number what a container means by one — as one of several arrangements
    /// drawing on it at once, where `drawn` is the read-buffer budget the
    /// others already hold, and `held` what the process holds resident besides
    /// any arrangement: loaded statistics, or memory granted to something other
    /// than a scan ([`Arrangement::resolve`](crate::Arrangement::resolve)).
    ///
    /// **One carving, whichever end the allowance came from**: [`MEMORY_RESERVE`]
    /// comes off the top for everything the pools do not bill, the count is
    /// held to [`margin_allowance`], and the budget it answers with is what
    /// that many workers spend. Neither number the caller gets back is the one
    /// it typed, and that is the point — the typed number bounds the
    /// **process**, where the budget bounds the pools
    /// (`docs/design/decisions.md`, "D83"). The count is a recommendation
    /// lowered to fit (`docs/design/roadmap.md`, "A default runs as fast as
    /// the allocation permits").
    ///
    /// **The reserve comes off once, and what is drawn comes off both
    /// bounds**: [`MEMORY_RESERVE`] covers the process however many
    /// arrangements run inside it, while every byte another arrangement holds
    /// is a byte of the cap and of [`margin_allowance`]'s ceiling this one
    /// cannot spend. An allowance already drawn to nothing leaves a source
    /// recommending a per-worker cost one worker on a budget of its decode,
    /// zero for a source decoding nothing, the floor an allowance under the
    /// reserve has too, and one recommending none
    /// its count on that zero.
    ///
    /// **What is `held` comes off the ceiling alone**, as
    /// [`margin_room`](crate::memory::margin_room) bills statistics (`docs/design/decisions.md`,
    /// "D85"): the cap is the reserve's, which stands for the arrangements'
    /// own excess over their budgets, and a holding is none of that excess.
    /// So a holding lowers the count first.
    ///
    /// **A read's longest line, `line`, bounds the count alone**: it comes off
    /// the ceiling the count is solved against, so the room the ceiling leaves
    /// the budget holds it, and never off the cap or the budget — but for
    /// how far a `span` raises it (below) — so one reader is still budgeted
    /// whatever the cap is, the line at that floor
    /// being the floor's to place (`docs/design/decisions.md`, "D157"). **So
    /// does the term each reader past the first holds beside it**
    /// ([`Lines`]; "D190"), the count solved with it on each reader against
    /// the ceiling alone.
    ///
    /// **Whatever of `held` the ceiling's room cannot absorb at the resolved
    /// count comes off the budget**, for every source: where the count cannot
    /// fall — a source recommending no per-worker memory, whose count no
    /// ceiling bounds, or one worker, the floor — the predicted resident still
    /// stays under the margin, or where one worker alone overruns it, no
    /// further over it than with nothing held, unless what is held is more
    /// than the budget can give up — its decodes it never gives up ("D288") —
    /// and a budget pushed below a
    /// pallet declines it (`docs/design/decisions.md`, "D4"). The cap is
    /// untouched, and with nothing held the budget is [`Parallelism::fit`]'s.
    ///
    /// **A replay's `span` is carved with its readers** ([`BatchSpan`]): the
    /// count solved at its floor, the budget rising toward its ceiling at that
    /// count inside the cap and the margin (`docs/design/decisions.md`,
    /// "D84").
    pub(crate) fn within_shared(
        jobs: usize,
        memory: Option<WorkerMemory>,
        allowance: u64,
        drawn: u64,
        held: u64,
        lines: Lines,
        span: BatchSpan,
    ) -> Self {
        let ceiling = margin_allowance(allowance).saturating_sub(drawn);
        let (jobs, budget) = Self::fit(
            jobs,
            memory,
            allowance.saturating_sub(MEMORY_RESERVE).saturating_sub(drawn),
            Some(ceiling.saturating_sub(held).saturating_sub(lines.line)),
            lines.reader,
            span,
        );
        let unabsorbed = held.saturating_sub(ceiling.saturating_sub(budget));
        // What is held never takes a decode off the budget ("D288").
        let decoders = recommended(memory).map_or(0, |memory| memory.decoder() * jobs as u64);
        let gives = budget.saturating_sub(decoders);
        Self::workers(jobs, budget - unabsorbed.min(gives))
    }

    /// The largest pair `(count, budget)` that fits inside `cap`: as many of
    /// `jobs` workers as `cap` affords at `per_worker` each, and what that
    /// many of them spend, never more than `cap` but by their decodes (below) —
    /// so at the one-worker floor a worker whose cost but its decode passes
    /// `cap` is budgeted `cap`, and its decode beside it.
    ///
    /// **The floor is one worker at whatever `cap` is**, not one worker's
    /// worth of bytes: a cgroup at or under [`MEMORY_RESERVE`] resolves to a
    /// budget of one reader's decode, zero for a source decoding nothing, and the floors already in the mechanism turn that into
    /// one reader on the streaming path. A caller recommending nothing is
    /// capped at [`DEFAULT_MEMORY_BUDGET`] and keeps its count.
    ///
    /// **It solves rather than divides** ([`WorkerMemory::affords`]), and the
    /// budget it names is what that many workers actually spend, pool
    /// included, up to `cap` (`docs/design/decisions.md`, "D4").
    ///
    /// **`charge_ceiling` is the margin, and it bounds the count**, and how far
    /// a `span` raises the budget (below): the
    /// most this arrangement may be *charged* if its predicted resident —
    /// `memory.at(n)` plus [`MEMORY_UNPOOLED_BOUND`](crate::memory::MEMORY_UNPOOLED_BOUND) — is to leave
    /// [`MEMORY_MARGIN_PERCENT`](crate::memory::MEMORY_MARGIN_PERCENT) of the allowance unused
    /// ([`margin_allowance`]), whether that allowance was discovered or typed
    /// (`docs/design/decisions.md`, "D83"). The budget stays `cap`-bounded
    /// rather than ceiling-bounded, but for that rise, so what a lowered count reports is still
    /// what it spends (`docs/design/decisions.md`, "D3"). **`reader` is what
    /// each worker past the first holds beside its charge**, held to the
    /// ceiling and never the cap, the budget never paying it ("D190").
    ///
    /// **`span` is what each worker's batch pins beside its charge**: the
    /// count is solved with it at its floor, and the budget then rises toward
    /// what that many workers spend at its ceiling, held to the cap and to
    /// what `charge_ceiling` leaves beside their `reader` terms
    /// (`docs/design/decisions.md`, "D84"). A source recommending no cost
    /// carves no span, its budget no count's.
    ///
    /// **Each worker's decode is never clamped** ([`WorkerMemory::decoder`]):
    /// the cap bounds what the floors can shrink, and the budget carries every
    /// decode beside it whole, so at the one-worker floor it may pass `cap` by
    /// that decode, which the arrangement's floor then holds or refuses
    /// (`docs/design/decisions.md`, "D288").
    pub(crate) fn fit(
        jobs: usize,
        memory: Option<WorkerMemory>,
        cap: u64,
        charge_ceiling: Option<u64>,
        reader: u64,
        span: BatchSpan,
    ) -> (usize, u64) {
        let jobs = jobs.max(1);
        let Some(memory) = recommended(memory) else {
            return (jobs, DEFAULT_MEMORY_BUDGET.min(cap));
        };
        let floor = memory.plus_per_worker(span.floor);
        // `at(n) + reader × (n − 1) <= ceiling`, the first reader's term
        // added to both sides.
        let ceiling = charge_ceiling.map(|ceiling| {
            floor.plus_per_worker(reader).affords(ceiling.saturating_add(reader), jobs)
        });
        let affords = ceiling.unwrap_or(jobs).min(floor.affords(cap, jobs));
        // What the margin leaves that many charges beside the other readers'
        // terms: the span rises into it, and into the cap.
        let others = reader.saturating_mul(affords as u64 - 1);
        let room = charge_ceiling.map_or(cap, |ceiling| ceiling.saturating_sub(others).min(cap));
        let toward = memory.plus_per_worker(span.ceiling).at(affords).min(room);
        let decoders = memory.decoder().saturating_mul(affords as u64);
        let shrinks = floor.at(affords).saturating_sub(decoders);
        (affords, cap.min(shrinks).saturating_add(decoders).max(toward))
    }

    /// Whether a larger allowance, carved as `Parallelism::within_shared`
    /// carves one, would raise a budget of `budget` bytes for a source recommending
    /// `memory` ([`ByteRangeSource::default_worker_memory`](crate::ByteRangeSource::default_worker_memory)) — the question a
    /// plan note's `pgdt_query::PlanLever::LargerAllowance` answers.
    ///
    /// **It is the carving's cap read backwards**, so the rule stays in one
    /// place: a source recommending no cost is carved to
    /// [`DEFAULT_MEMORY_BUDGET`] at most whatever the allowance
    /// (`docs/design/decisions.md`, "D83"), so a budget already
    /// there is one no allowance raises, and one below it — an allowance
    /// under [`MEMORY_RESERVE`] plus that constant, budget other scans drew,
    /// or holdings the margin could not absorb —
    /// is one a larger allowance does. A source recommending a cost is
    /// answered yes, its count unread: its budget rises with the count wherever
    /// the cap or the margin, rather than `jobs`, bounded it.
    pub fn allowance_raises_budget(memory: Option<WorkerMemory>, budget: u64) -> bool {
        recommended(memory).is_some() || budget < DEFAULT_MEMORY_BUDGET
    }
}

/// **The span a replay's sub-stream may pin through its held batch beside
/// what its source charges a reader** (`pgdt_query`'s
/// `QueryOptions::max_source_span`): `ceiling` the span stated, `floor` the
/// read chunk the replay announces, or the stated span where that is smaller
/// — zero for a pass holding no batch, and for a source retaining by the
/// partition, whose charge holds what a batch pins
/// ([`RetainedUnit`](crate::RetainedUnit)).
///
/// **A ceiling, spent before the count is cut**
/// (`docs/design/decisions.md`, "D84"): an arrangement solves its count at
/// the floor and lets the budget rise toward the ceiling at that count
/// ([`Arrangement::resolve`](crate::Arrangement::resolve)), and the replay
/// charges each reader what that budget pays beside its source's charge
/// ([`BatchSpan::derived`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatchSpan {
    /// The least a sub-stream's batch is narrowed to.
    pub floor: u64,
    /// The span stated, which a budget affording it charges whole.
    pub ceiling: u64,
    /// Whether one reader is narrowed as several are
    /// ([`BatchSpan::narrowing_one`]).
    pub narrows_one: bool,
}

impl BatchSpan {
    /// A span stated at `stated` bytes, read in chunks of `chunk`: floored
    /// at the chunk, or at the span where it is stated below it. One reader
    /// keeps it whole ([`BatchSpan::narrowing_one`]).
    pub const fn new(chunk: u64, stated: u64) -> Self {
        let floor = if chunk < stated { chunk } else { stated };
        Self { floor, ceiling: stated, narrows_one: false }
    }

    /// State whether one reader's span is narrowed to what its budget leaves,
    /// as several readers' always are: a plain dump's is, and any other
    /// source's is kept whole (`docs/design/decisions.md`, "D84").
    pub const fn narrowing_one(mut self, narrows: bool) -> Self {
        self.narrows_one = narrows;
        self
    }

    /// **The span `parallelism`'s budget pays each of its readers beside
    /// `charge`, their source's cost**: the ceiling where the budget seats
    /// every reader at it, else what it leaves once that many readers are paid
    /// for, never below the floor — the largest `s` with
    /// `charge.plus_per_worker(s).at(jobs)` inside the budget,
    /// `(budget − charge.at(jobs)) / jobs`, an inversion of
    /// [`WorkerMemory::at`] rather than a second copy of its arithmetic
    /// (`docs/design/decisions.md`, "D84"). Readers a budget affords no span at
    /// all are narrowed to the floor, leaving the shortfall to
    /// [`worker_count`]. The ceiling where no budget was stated, there being
    /// nothing to solve against, and for one reader not
    /// [narrowed](BatchSpan::narrowing_one), whatever it passes the budget by
    /// (`KD220`).
    pub fn derived(self, charge: WorkerMemory, parallelism: Parallelism) -> u64 {
        let Some(budget) = parallelism.memory_bytes() else { return self.ceiling };
        let jobs = parallelism.jobs();
        // deficiency: KD220 — one reader of anything but a plain dump that
        // reads by chunks, a compressed dump whose budget declines its parcels
        // or an archive's uncompressed entry, keeps the ceiling however far it
        // passes the budget. Narrowed, a query of many tables of a gzip dump
        // read slower by a cause nobody has found; found, the condition goes
        // and every lone reader is narrowed (`docs/design/decisions.md`, "D84").
        let kept_whole = jobs == 1 && !self.narrows_one;
        // Asked of what the readers cost and not of `affords`, which answers
        // one reader whatever the budget.
        if kept_whole || charge.plus_per_worker(self.ceiling).at(jobs) <= budget {
            return self.ceiling;
        }
        let room = budget.saturating_sub(charge.at(jobs)) / jobs.max(1) as u64;
        self.ceiling.min(room.max(self.floor))
    }
}

/// **What a read's lines draw beside its readers' budgets**: its longest
/// line's charge, `line`, and the rows each other reader holds while it
/// reads, `reader`, the line's reader holding its own in the line's charge
/// (`docs/design/decisions.md`, "D157", "D190").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Lines {
    pub(crate) line: u64,
    pub(crate) reader: u64,
}

impl Lines {
    /// What they draw at `workers` readers.
    pub(crate) fn at(self, workers: usize) -> u64 {
        let others = (workers.max(1) - 1) as u64;
        self.line.saturating_add(self.reader.saturating_mul(others))
    }
}

/// A source's recommendation, where it states a cost at all: one stating
/// none is carved as one recommending nothing ([`Parallelism::fit`]).
fn recommended(memory: Option<WorkerMemory>) -> Option<WorkerMemory> {
    memory.filter(|memory| !memory.is_zero())
}

/// The byte budget actually governing reads under `p`, worded for a status
/// line: the stated byte count, or [`DEFAULT_MEMORY_BUDGET`] — what every pool
/// falls back to — marked `(default)`. Deliberately a free function rather
/// than a method on [`Parallelism`], whose own `memory_bytes` must keep "the
/// caller said nothing" apart from "the caller stated that number"
/// (`docs/design/decisions.md`, "D64").
pub fn memory_budget_display(p: Parallelism) -> String {
    match p.memory_bytes() {
        Some(bytes) => bytes.to_string(),
        None => format!("{DEFAULT_MEMORY_BUDGET} (default)"),
    }
}

/// How many sub-streams a caller's [`Parallelism`] and a source's per-partition
/// footprint allow between them.
///
/// **Both numbers bind, and the bytes bind on the *stream* count rather than
/// per block**, the sub-streams being what run at once. A source that states
/// no footprint (the declining default) is bounded by `jobs` alone, and the
/// budget is *solved* against the source's cost, never divided by it
/// ([`WorkerMemory::affords`], and
/// `docs/design/decisions.md`, "D4"). **Shared with the leader**, which asks
/// the same question of an open `COPY` block's interior
/// (`pgdt_mapping::interior::scan_region`, and `docs/design/decisions.md`, "D48").
pub fn worker_count(parallelism: Parallelism, memory: WorkerMemory) -> usize {
    let jobs = parallelism.jobs();
    match parallelism.memory_bytes() {
        Some(budget) if !memory.is_zero() => memory.affords(budget, jobs),
        _ => jobs,
    }
}

#[cfg(test)]
mod tests;
