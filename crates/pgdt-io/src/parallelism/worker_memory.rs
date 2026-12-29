//! What a source holds resident for the workers reading it, as a cost a
//! budget is solved against: readers each decoding for itself, or one first
//! pass and those beside it (`docs/design/decisions.md`, "D4", "D344").

/// What a source holds resident while some number of concurrent workers read
/// it — **a shape rather than a scalar**, because the cost is not linear in
/// the count. See `docs/design/decisions.md`, "D4".
///
/// Of readers each decoding for itself, two terms:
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
/// [`MEMORY_RESERVE`](crate::internal::MEMORY_RESERVE) cannot absorb it.
///
/// **Of one first pass and those reading beside it**, what is held once
/// whatever the count and what each worker past the first adds
/// (`WorkerMemory::one_pass`). A source whose readers may be either costs
/// the larger at each count ([`WorkerMemory::most`]).
///
/// **A budget is solved against this, never divided by it**
/// ([`WorkerMemory::affords`]).
///
/// **Part of the per-worker term may be one decode** ([`WorkerMemory::decoder`]):
/// what a compressed source's reader holds to decode at all, sized by the file
/// rather than the budget, so no floor shrinks it and a carve never clamps it
/// (`docs/design/decisions.md`, "D288").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerMemory {
    per_worker: u64,
    decoder: u64,
    pool_unit: u64,
    pool_depth: usize,
    pass: OnePass,
    lends_pass: bool,
}

/// **What the tasks a first pass runs ahead of its frontier hold**, however few
/// of their threads run one at a moment: all zero for a pass that runs none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TasksAhead {
    /// What the frontier holds as it takes what they decoded, once there is one.
    pub(crate) taking: u64,
    /// What each holds, running and then held for the frontier.
    pub(crate) each: u64,
    /// The most there is work for.
    pub(crate) most: u64,
}

impl TasksAhead {
    const NONE: Self = Self { taking: 0, each: 0, most: 0 };

    /// What they hold where `spare` workers may each run one.
    fn at(self, spare: usize) -> u64 {
        match self.most.min(spare as u64) {
            0 => 0,
            tasks => self.taking.saturating_add(self.each.saturating_mul(tasks)),
        }
    }

    /// What holds either's.
    pub(crate) fn larger(self, other: Self) -> Self {
        Self {
            taking: self.taking.max(other.taking),
            each: self.each.max(other.each),
            most: self.most.max(other.most),
        }
    }
}

/// **The cost of one first pass however many workers there are**, one of them
/// the pass's own: all zero for a source with none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OnePass {
    /// What the pass holds as the only worker, its reader's read decoding.
    alone: u64,
    /// What it holds with a worker or more beside it.
    abreast: u64,
    /// What each worker past the first holds.
    reader: u64,
    /// What each holds while the pass decodes in its reader's read, as it does
    /// between the rows it files parcels for.
    in_step: u64,
    /// The frontier's one decode, inside `alone`.
    decoder: u64,
    /// The tasks run ahead of it, and how many of the workers are none: the pass's
    /// own, and the reader there is at the least where it files parcels ahead.
    tasks: TasksAhead,
    untasked: usize,
}

impl OnePass {
    const NONE: Self = Self {
        alone: 0,
        abreast: 0,
        reader: 0,
        in_step: 0,
        decoder: 0,
        tasks: TasksAhead::NONE,
        untasked: 0,
    };

    const fn is_none(self) -> bool {
        self.alone == 0 && self.abreast == 0 && self.reader == 0
    }

    /// What `workers` hold, `parked` of them parked: **one reader at the least**,
    /// and every task and parcel filed ahead, which no reader's park gives back
    /// (`docs/design/decisions.md`, "D344"). A pass filing nothing for the text it
    /// is in has a task more in place of its parcels, the larger of the two at two
    /// workers.
    fn past_parks(self, workers: usize, parked: usize) -> u64 {
        match workers {
            0 => 0,
            1 => self.alone,
            _ => {
                let readers = (workers - 1).saturating_sub(parked).max(1) as u64;
                let held = |once: u64, reader: u64, untasked| {
                    let tasks = self.tasks.at(workers.saturating_sub(untasked));
                    once.saturating_add(reader.saturating_mul(readers)).saturating_add(tasks)
                };
                let ahead = held(self.abreast, self.reader, self.untasked);
                ahead.max(held(self.alone, self.in_step, 1))
            }
        }
    }

    fn at(self, workers: usize) -> u64 {
        self.past_parks(workers, 0)
    }

    /// The largest count in `1..=most` that `cap` affords, one at the least: the
    /// cost never falls as the count grows, so it is halved to.
    fn affords(self, cap: u64, most: usize) -> usize {
        if self.is_none() || self.at(most) <= cap {
            return most;
        }
        let (mut fits, mut over) = (1, most);
        while over - fits > 1 {
            let mid = fits + (over - fits) / 2;
            if self.at(mid) <= cap { fits = mid } else { over = mid }
        }
        fits
    }
}

/// **How many parcels a first pass keeps decoded ahead of its readers**,
/// whatever the worker count: what it is billed holding of them and how far
/// it goes are this one number (`docs/design/decisions.md`, "D295").
pub(crate) const PARCELS_AHEAD: usize = 3;

/// **What a run does with the rows it reads**: what decides whether a source
/// still building its index decodes ahead of the readers, and so what it
/// recommends they hold
/// ([`ByteRangeSource::default_worker_memory`](crate::ByteRangeSource::default_worker_memory)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowWork {
    /// A mapping pass gathering statistics of its rows or checking their
    /// fields: a scan dear beside a decode.
    Recorded,
    /// A mapping pass doing neither, which finds where its rows end.
    Passed,
    /// A query's replay of blocks already mapped.
    Replayed,
}

impl Default for WorkerMemory {
    fn default() -> Self {
        Self::per_worker(0)
    }
}

impl WorkerMemory {
    /// A cost that is `per_worker` bytes a worker and nothing else — every
    /// source's shape but the parcel-path one's.
    pub const fn per_worker(per_worker: u64) -> Self {
        Self {
            per_worker,
            decoder: 0,
            pool_unit: 0,
            pool_depth: 0,
            pass: OnePass::NONE,
            lends_pass: false,
        }
    }

    /// The cost of **one first pass and the workers beside it**: `pass` bytes
    /// once, and `reader` for each worker past the first. Nothing is held a
    /// worker, so a count adds readers and no pass
    /// (`docs/design/decisions.md`, "D344").
    pub(crate) const fn one_pass(pass: u64, reader: u64) -> Self {
        let pass = OnePass {
            alone: pass,
            abreast: pass,
            reader,
            in_step: reader,
            untasked: 1,
            ..OnePass::NONE
        };
        Self { pass, ..Self::per_worker(0) }
    }

    /// The cost of **one first pass filing parcels of `parcel` bytes ahead of
    /// the workers beside it**, each reading `read` bytes at a time: `pass`
    /// alone at one worker, which files none, and past one
    ///
    /// - once, `pass`, the [`PARCELS_AHEAD`], and the buffer a read decodes
    ///   into for itself, where it comes to text no parcel filed holds; and
    /// - for each worker past the pass's own, the parcel it scans and the
    ///   buffer a read crossing out of it is put together in, held outside the
    ///   chunk pool (`docs/design/decisions.md`, "D5").
    ///
    /// **The one statement of what running ahead holds**: a run is carved by it,
    /// an open stream's advice states it, and a pass runs ahead where its run's
    /// budget holds it (`docs/design/decisions.md`, "D344").
    pub(crate) const fn filing(pass: u64, parcel: u64, read: u64) -> Self {
        let parcels = parcel.saturating_mul(PARCELS_AHEAD as u64);
        let pass = OnePass {
            alone: pass,
            abreast: pass.saturating_add(read).saturating_add(parcels),
            reader: parcel.saturating_add(read),
            in_step: read,
            untasked: 2,
            ..OnePass::NONE
        };
        Self { pass, ..Self::per_worker(0) }
    }

    /// State that a pass that is the only worker holds `read` bytes more, the
    /// buffer its reads decode into, which with others beside it is billed
    /// already.
    pub(crate) const fn reading_alone(mut self, read: u64) -> Self {
        self.pass.alone = self.pass.alone.saturating_add(read);
        self
    }

    /// State that the pass runs `tasks` ahead of its frontier, one for each worker
    /// past its own, and past a reader where it files parcels ahead
    /// ([`Self::filing`]).
    ///
    /// **They are billed apart from the readers**, whose number and theirs the
    /// count holds together: a thread that scans leaves held what a task decoded
    /// on it before, until the frontier takes it
    /// (`docs/design/decisions.md`, "D344", "D346").
    pub(crate) const fn running(mut self, tasks: TasksAhead) -> Self {
        self.pass.tasks = tasks;
        self
    }

    /// State that a worker's term holds the first pass its reader reads by, which
    /// its park gives back with the rest of it (`docs/design/decisions.md`,
    /// "D333").
    pub(crate) const fn lending_pass(mut self) -> Self {
        self.lends_pass = true;
        self
    }

    /// State that `decoder` bytes of the per-worker term are one decode, which
    /// the floors cannot shrink — at most the per-worker term itself, and of
    /// one pass's, at most what the pass holds alone
    /// (`docs/design/decisions.md`, "D288").
    pub const fn decoding(mut self, decoder: u64) -> Self {
        self.decoder = if decoder < self.per_worker { decoder } else { self.per_worker };
        self.pass.decoder = if decoder < self.pass.alone { decoder } else { self.pass.alone };
        self
    }

    /// **The one decode each reader holds whatever its budget**, inside
    /// [`WorkerMemory::bytes_per_worker`]: zero for a source decoding nothing
    /// (`docs/design/decisions.md`, "D288").
    pub const fn decoder(self) -> u64 {
        if self.decoder > self.pass.decoder { self.decoder } else { self.pass.decoder }
    }

    /// **The decodes `workers` readers hold whatever their budget**: one a
    /// reader, and of one pass its one (`docs/design/decisions.md`, "D288").
    pub(crate) fn decoders(self, workers: usize) -> u64 {
        self.decoder.saturating_mul(workers as u64).max(self.pass.decoder)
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
    ///
    /// **Of one pass it is a reader beside it**, the pass's own bytes being no
    /// reader's, nor its tasks'.
    pub const fn bytes_per_worker(self) -> u64 {
        if self.per_worker > self.pass.reader { self.per_worker } else { self.pass.reader }
    }

    /// The shared pool at `workers` readers: `pool_depth.max(workers) − 1`
    /// units, which is `BufferPool::slots` less the slot a decode is writing
    /// into — flat up to the depth and rising with the count above it, and
    /// zero for a shape with no pool unit ([`WorkerMemory::per_worker`]) or a
    /// depth of at most one at one reader.
    pub fn pool_bytes(self, workers: usize) -> u64 {
        (self.pool_depth.max(workers).saturating_sub(1) as u64).saturating_mul(self.pool_unit)
    }

    /// What `workers` concurrent readers cost, in bytes, a first pass's thread
    /// among them.
    pub fn at(self, workers: usize) -> u64 {
        self.each_at(workers).max(self.pass.at(workers))
    }

    /// What `workers` readers each decoding for itself cost.
    fn each_at(self, workers: usize) -> u64 {
        self.per_worker.saturating_mul(workers as u64).saturating_add(self.pool_bytes(workers))
    }

    /// What stays held of `workers` readers' cost once `parked` of them are:
    /// one pass and one reader at the least, **the parcels filed ahead staying
    /// held however few read them**, as a pass's tasks are, and of readers of
    /// either ([`Self::most`]) the larger.
    pub(crate) fn past_parks(self, workers: usize, parked: usize) -> u64 {
        let fewest = if self.pass.is_none() { 0 } else { workers.min(2) };
        let each = self.each_at(workers.saturating_sub(parked).max(fewest));
        each.max(self.pass.past_parks(workers, parked))
    }

    /// **Whether a reader's park gives back the first pass it reads by**
    /// ([`Self::lending_pass`]): what [`Self::past_parks`] credits it holds one.
    pub(crate) const fn lends_pass(self) -> bool {
        self.lends_pass
    }

    /// Whether this source states no cost at all, which is the declining
    /// default: such a source is bounded by the caller's own count and by
    /// nothing here.
    pub const fn is_zero(self) -> bool {
        self.per_worker == 0 && self.pool_unit == 0 && self.pass.is_none()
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
            pass: OnePass {
                alone: self.pass.alone.max(other.pass.alone),
                abreast: self.pass.abreast.max(other.pass.abreast),
                reader: self.pass.reader.max(other.pass.reader),
                in_step: self.pass.in_step.max(other.pass.in_step),
                decoder: self.pass.decoder.max(other.pass.decoder),
                tasks: self.pass.tasks.larger(other.pass.tasks),
                untasked: self.pass.untasked.max(other.pass.untasked),
            },
            lends_pass: self.lends_pass || other.lends_pass,
        }
    }

    /// The same shape with `extra` bytes added to the per-worker term — what a
    /// caller pinning a batch of its own on top of the source's charge pays
    /// (`pgdt_query`'s `plan_partitions`), one a worker at every count.
    pub const fn plus_per_worker(mut self, extra: u64) -> Self {
        self.per_worker = self.per_worker.saturating_add(extra);
        if !self.pass.is_none() {
            self.pass.alone = self.pass.alone.saturating_add(extra);
            self.pass.abreast = self.pass.abreast.saturating_add(extra);
            self.pass.reader = self.pass.reader.saturating_add(extra);
            self.pass.in_step = self.pass.in_step.saturating_add(extra);
        }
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
    /// regime's answer is final whenever it reaches the depth at all. One pass's
    /// never falls either, and the larger cost's count is the fewer of the two.
    pub fn affords(self, cap: u64, most: usize) -> usize {
        let most = self.pass.affords(cap, most.max(1));
        let above = match self.per_worker.saturating_add(self.pool_unit) {
            0 => most,
            slope => usize::try_from(cap.saturating_add(self.pool_unit) / slope)
                .unwrap_or(usize::MAX)
                .min(most),
        };
        if above >= self.pool_depth {
            return above.max(1);
        }
        (1..=most.min(self.pool_depth))
            .rev()
            .find(|workers| self.each_at(*workers) <= cap)
            .unwrap_or(1)
    }
}
