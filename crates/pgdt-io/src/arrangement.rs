//! The resolution: a resident allowance, stated or discovered, a source's
//! recommendation and what is already held, resolved into the arrangement a
//! pass runs under — the one rule `pgdt` and the DataFusion provider both call.

use std::path::Path;
use std::sync::Arc;

use pgdt_core::{AllowanceFrom, Error, Holding, Position, Result};

use crate::ledger::{Floor, Ledger, Refusing, Terms};
use crate::memory::{
    DEFAULT_MEMORY_BUDGET, MEMORY_RESERVE, MemoryLimit, available_memory_in,
    discover_memory_limit_in, margin_allowance, margin_room,
};
use crate::parallelism::{BatchSpan, Lines, Parallelism, RowWork, WorkerMemory};
use crate::{ByteRangeSource, Recommendation};

/// A resident allowance — the number a container is given — and where it
/// came from.
///
/// **Provenance is carried here and never into [`Parallelism`]**
/// (`docs/design/decisions.md`, "D64"): a front end's status line and a plan
/// note's clause read it beside the arrangement, while every pool reads only
/// the budget carved from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allowance {
    /// Stated by whoever resolves: `pgdt --memory`, or the allowance a
    /// DataFusion session's budget was built with.
    Stated(u64),
    /// Stated by a setting for the arrangements resolved under it, in place
    /// of the caller's own — `datafusion-pgdump`'s `pgdump.memory`.
    Setting(u64),
    /// A memory limit this process runs under, and the file stating it.
    Limit(MemoryLimit),
    /// Half of what the machine reports available, no limit being found
    /// (`docs/design/runtime-invariants.md`, `RT8`).
    HalfAvailable(u64),
    /// Nothing: no limit found, and the machine's available memory
    /// unreadable — resolved under [`DEFAULT_MEMORY_BUDGET`] as an estimate
    /// ([`Arrangement::resolve`]), which is no allowance to carve statistics
    /// from.
    NoneFound,
}

impl Allowance {
    /// The allowance this process runs under: the memory limit that binds,
    /// else half of what the machine reports available, else none — **read
    /// once**, so every arrangement resolved from it carves the one number its
    /// caller announced (`docs/design/decisions.md`, "D11", "D64").
    ///
    /// Taking it is opting in: nothing in the library discovers unasked
    /// (`docs/design/decisions.md`, "D1").
    pub fn discover() -> Self {
        discover_allowance_in(Path::new("/"))
    }

    /// The resident bytes, or `None` where nothing stated or discovered any.
    pub fn bytes(&self) -> Option<u64> {
        match self {
            Self::Stated(bytes) | Self::Setting(bytes) | Self::HalfAvailable(bytes) => Some(*bytes),
            Self::Limit(limit) => Some(limit.bytes),
            Self::NoneFound => None,
        }
    }

    /// Where it came from, as a refusal names it, or `None` where nothing
    /// was found.
    pub fn provenance(&self) -> Option<AllowanceFrom> {
        match self {
            Self::Stated(_) => Some(AllowanceFrom::Stated),
            Self::Setting(_) => Some(AllowanceFrom::Setting),
            Self::Limit(_) => Some(AllowanceFrom::Limit),
            Self::HalfAvailable(_) => Some(AllowanceFrom::HalfAvailable),
            Self::NoneFound => None,
        }
    }

    /// The same kind of allowance, of `bytes`: what a refusal carves again to
    /// find the least that admits a charge.
    fn of(&self, bytes: u64) -> Self {
        match self {
            Self::Stated(_) => Self::Stated(bytes),
            Self::Setting(_) => Self::Setting(bytes),
            Self::Limit(limit) => Self::Limit(MemoryLimit { bytes, ..limit.clone() }),
            Self::HalfAvailable(_) => Self::HalfAvailable(bytes),
            Self::NoneFound => Self::NoneFound,
        }
    }
}

/// [`Allowance::discover`] against an arbitrary filesystem root, the seam
/// [`discover_memory_limit_in`] is (`docs/design/decisions.md`, "D11").
pub(crate) fn discover_allowance_in(root: &Path) -> Allowance {
    match discover_memory_limit_in(root) {
        Some(limit) => Allowance::Limit(limit),
        None => match available_memory_in(root) {
            Some(available) => Allowance::HalfAvailable(available / 2),
            None => Allowance::NoneFound,
        },
    }
}

/// A worker count, and whether it may be lowered to fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jobs {
    /// A count somebody stated, never lowered: what the allowance affords
    /// still binds through the budget beside it (`pgdt_io`'s `worker_count`).
    Stated(usize),
    /// A recommendation — a source's, or a session's `target_partitions` —
    /// lowered to what the allowance affords (`docs/design/roadmap.md`, "A
    /// default runs as fast as the allocation permits").
    Recommended(usize),
    /// **A ceiling**, lowered to what the allowance affords as a
    /// recommendation is: the readers are carved at it, and how many of them
    /// read at a time is the mapping pass's interior split's
    /// ([`Arrangement::is_ceiling`]; `docs/design/decisions.md`, "D2", "D201").
    Ceiling(usize),
}

/// What a caller asks of [`Arrangement::resolve`] besides the allowance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrangementRequest {
    /// The worker count, stated or recommended.
    pub jobs: Jobs,
    /// What one of those workers holds, where the source recommends a cost
    /// ([`ByteRangeSource::default_worker_memory`]).
    ///
    /// **What it comes to at the count is the most any allowance carves**, so a
    /// caller stating a cost of its own here, or none, has stated its budget
    /// outright: a mapping pass short of a reader then says the budget is, and names
    /// this as the bytes that would seat it only where it pays for the readers
    /// ([`Arrangement::most_budget`]).
    pub worker_memory: Option<WorkerMemory>,
    /// The read-buffer budget other arrangements drawing on the same
    /// allowance hold now — concurrent scans in one process.
    pub drawn: u64,
    /// **The statistics the run keeps resident beside its readers**: what a
    /// cache hands a mapping pass, a replay's settled table's, a session's
    /// registered dumps'. Part of what is [`held`](Self::held), and off the
    /// [`Floor`] (`docs/design/decisions.md`, "D161").
    pub statistics: u64,
    /// **Memory granted to something other than a scan** — a session memory
    /// pool's finite limit, a limit on DataFusion's operators rather than a
    /// holding. Part of what is [`held`](Self::held), and never off the
    /// [`Floor`] (`docs/design/decisions.md`, "D161").
    pub granted: u64,
    /// **The longest-line charges other live scans carved**
    /// (`docs/design/decisions.md`, "D160"), reserved for as long as each
    /// lives. Part of what is [`held`](Self::held), and off the [`Floor`].
    pub lines: u64,
    /// **What the process's allocator keeps resident of what it frees**, a
    /// bound the binary that chose the allocator states — `pgdt`'s for
    /// mimalloc's purge delay — and `0` where its embedder states none
    /// (`docs/design/decisions.md`, "D165"). Off the margin's ceiling as what
    /// is [`held`](Self::held) is, and off the [`Floor`], but never part of
    /// the statistics' draw, which a gathering pass's account replaces: it
    /// comes off the ledger's room instead, for the run's whole life.
    pub retained: u64,
    /// Whether [`Allowance::HalfAvailable`] is carved as a stated allowance
    /// is, reserve and margin included, rather than capping the pools alone.
    /// A process hosting more than its scans — DataFusion's operators past
    /// any pool limit they state — sets it, the reserve then standing for
    /// that; `pgdt` holds nothing of the kind and leaves it off, the halving
    /// being its margin. Under [`Allowance::NoneFound`] it fits the workers
    /// to [`DEFAULT_MEMORY_BUDGET`] less what is drawn rather than estimating.
    pub carve_estimate: bool,
    /// **The charge of the longest line a read over mapped blocks will
    /// meet**, carved before its readers so that line is admitted without
    /// waiting on them: it comes off the margin's ceiling the count is solved
    /// against, or an uncarved half of what is available ([`Arrangement::resolve`]), and
    /// off what statistics may hold, never off a carved cap
    /// (`docs/design/decisions.md`, "D157"). Zero for a pass that meets its
    /// lines unknown — a mapping pass — whose ledger is what its readers
    /// leave.
    pub line_charge: u64,
    /// **The rows each reader of the read holds while it reads**, carved
    /// beside `line_charge` for every reader but the one holding that line,
    /// whose term its charge holds: it comes off the margin's ceiling the
    /// count is solved against, an uncarved half-available estimate's cap,
    /// and what statistics may hold, as the line does
    /// (`docs/design/decisions.md`, "D190"). Zero but for a read over an
    /// `INSERT` run's block, and for a mapping pass.
    pub reader_charge: u64,
    /// **The span each reader's held batch pins beside its charge**, where a
    /// replay of a source retaining by the read chunk holds one
    /// (`pgdt_query::Table::span_charge`): the count is solved with each
    /// reader at its floor, and the budget rises toward its ceiling at that
    /// count, inside the cap and the margin's ceiling
    /// (`docs/design/decisions.md`, "D84"). Zero for a mapping pass, which
    /// holds no batch, and wherever the source recommends no cost.
    pub span: BatchSpan,
}

impl ArrangementRequest {
    /// A recommended count of `jobs` workers, each holding `worker_memory`,
    /// with nothing drawn or held.
    pub fn recommended(jobs: usize, worker_memory: Option<WorkerMemory>) -> Self {
        Self {
            jobs: Jobs::Recommended(jobs),
            worker_memory,
            drawn: 0,
            statistics: 0,
            granted: 0,
            lines: 0,
            retained: 0,
            carve_estimate: false,
            line_charge: 0,
            reader_charge: 0,
            span: BatchSpan::default(),
        }
    }

    /// What `source` recommends to a mapping pass reading `chunk` bytes at a
    /// time and doing `work` with its rows, with `stated` in place of its worker count where somebody stated
    /// one — the source's answer is used only where none was (`docs/design/decisions.md`, "D64") — and a ceiling it
    /// recommends asked as [`Jobs::Ceiling`], under which the pass's interior
    /// split says how many read ("D2", "D201").
    pub fn of(
        source: &dyn ByteRangeSource,
        chunk: usize,
        work: RowWork,
        stated: Option<usize>,
    ) -> Self {
        let jobs = match (stated, source.default_workers(work)) {
            (Some(jobs), _) => Jobs::Stated(jobs),
            (None, Recommendation::Workers(jobs)) => Jobs::Recommended(jobs),
            (None, Recommendation::Ceiling(jobs)) => Jobs::Ceiling(jobs),
        };
        Self { jobs, ..Self::recommended(1, source.default_worker_memory(chunk, work)) }
    }

    /// **What `source` recommends to a reader planning its cut before it
    /// reads** — a query's replay, which no probe steers: [`Self::of`], a
    /// ceiling taken at its floor, one worker recommended
    /// (`docs/design/decisions.md`, "D2", "D201").
    pub fn planned(source: &dyn ByteRangeSource, chunk: usize, stated: Option<usize>) -> Self {
        let request = Self::of(source, chunk, RowWork::Replayed, stated);
        match request.jobs {
            Jobs::Ceiling(_) => Self { jobs: Jobs::Recommended(1), ..request },
            Jobs::Stated(_) | Jobs::Recommended(_) => request,
        }
    }

    /// **What the process holds resident besides any arrangement**: the
    /// statistics, the grant and other scans' line charges together. It comes
    /// off the margin's ceiling alone, where the allowance is carved with one
    /// (`docs/design/decisions.md`, "D85"), and opens the statistics' draw on
    /// the ledger (`docs/design/decisions.md`, "D157"). What the allocator
    /// [`retained`](Self::retained) comes off that ceiling beside it.
    pub fn held(&self) -> u64 {
        self.statistics.saturating_add(self.granted).saturating_add(self.lines)
    }

    /// **What stays beside a line as the run is carved**: the statistics,
    /// other scans' line charges and what the allocator retains, which come
    /// off the [`Floor`]; the grant does not (`docs/design/decisions.md`,
    /// "D161").
    fn beside_the_line(&self) -> u64 {
        self.statistics.saturating_add(self.lines).saturating_add(self.retained)
    }
}

/// What one pass runs under, resolved from an allowance: the
/// [`Parallelism`], what a gathering pass's statistics may hold, the
/// [`Ledger`] its held lines draw from, and where the allowance came from.
///
/// **No `Default`, and no constructor an embedder has but [`Self::resolve`]**,
/// so no caller pairs a parallelism with an allowance or a ledger not carved
/// from it: a parallelism stated alone is `Allowance::NoneFound` with
/// `Jobs::Stated`, declining nothing (`docs/design/decisions.md`, "D1",
/// "D83"). A test's own, at a budget it states, is `test-support`'s
/// `arrangement_of`. A clone shares its ledger, being the same run's.
#[derive(Debug, Clone)]
pub struct Arrangement {
    parallelism: Parallelism,
    allowance: Allowance,
    recommended_jobs: Option<usize>,
    ceiling: bool,
    most_budget: Option<u64>,
    statistics_allowance: Option<u64>,
    ledger: Ledger,
}

impl Arrangement {
    /// Resolve `request` inside `allowance`.
    ///
    /// **A stated or discovered allowance is carved one way**
    /// (`docs/design/decisions.md`, "D83"): [`MEMORY_RESERVE`](crate::internal::MEMORY_RESERVE)
    /// off the top, what is `drawn` off the cap and the margin's ceiling, what
    /// is `held` off the ceiling alone, the count solved against the tighter,
    /// its budget, less its readers' decodes, held inside the cap and lowered by what of `held` the
    /// ceiling does not absorb (`Parallelism::within_shared`).
    ///
    /// **An estimate is not an allowance** unless the request says to carve
    /// it: half of what the machine reports available caps the pools with no
    /// reserve and no margin, and nothing drawn or held changes it, the
    /// halving being the margin there. With `MemAvailable` unreadable too,
    /// [`DEFAULT_MEMORY_BUDGET`] is the estimate, a cap with no reserve and no
    /// margin as the halved one is, and carved it is drawn down by what is
    /// `drawn` alone, the holdings having no margin to come off
    /// (`docs/design/decisions.md`, "D11"). A source recommending no cost (`None`), under no limit
    /// and uncarved, is [`Parallelism::default`] at a serial count and
    /// [`DEFAULT_MEMORY_BUDGET`] above one — **the composition is not a
    /// `min`**, which would collapse a compressed scan to serial on an
    /// unlimited host (`docs/design/decisions.md`, "D3").
    ///
    /// **A stated count is kept**, with the budget the count the allowance
    /// affords would spend beside it.
    ///
    /// **The ledger is what the margin's ceiling leaves the budget**
    /// wherever an allowance is found, an estimate's included, less what
    /// others drew and what the allocator retains: one room, which a
    /// gathering pass's statistics and its held lines share, statistics
    /// first. What is `held` opens the
    /// statistics' draw on it: a mapping pass's is the statistics its cache
    /// hands it, which its account's total then replaces, one figure however
    /// a back-fill moves them from loaded to retained; a replay's settled
    /// statistics, and whatever else is resident beside a pass, stay drawn
    /// for the run. Under a carved allowance the `line_charge` comes off the
    /// ceiling the count is solved against, so the room holds it past what is
    /// `held` wherever the count can fall, the line at one reader being the
    /// floor's to place; under an uncarved estimate it comes off the cap the count is
    /// fitted to, which leaves that line room beside the readers, and the
    /// ledger, its room still the margin's, places it as the earliest line
    /// alone. What statistics may hold is what the room leaves past the line
    /// and the other readers' terms ("D190").
    /// With nothing found, a ledger without limit, nothing having been stated
    /// to carve (`docs/design/decisions.md`, "D157").
    ///
    /// **Its [`Floor`] is what the allowance leaves one reader**, at any
    /// count: the cap, or the margin's ceiling where that is higher, less
    /// what others drew, one reader's budget and what the allocator retains —
    /// never less than the room, which is short of that last already — and
    /// less what else stays beside the line as the run is carved, the
    /// statistics and other scans' line charges, an uncarved estimate's
    /// included, never the grant. So no line the
    /// ledger lends room for as it opens is refused, its statistics' draw
    /// opening at all three holdings and what the allocator retains coming off
    /// its room; a back-fill shrinking the statistics later lends room the
    /// floor, fixed at the opening, still refuses
    /// (`docs/design/decisions.md`, "D161", "D165").
    ///
    /// **A replay's [`span`](ArrangementRequest::span) is carved with its
    /// readers** on every arm a source's cost is fitted on: the count solved
    /// at its floor, the budget rising toward its ceiling at that count, and
    /// what one reader leaves its line is short of that reader's span. A
    /// parked reader is credited its source's charge and the span the budget
    /// pays it beside that ([`BatchSpan::derived`]), less what its batch keeps
    /// as it parks, up to its batch's term ([`Holder::park`](crate::Holder::park))
    /// (`docs/design/decisions.md`, "D84", "D162", "D163").
    ///
    /// **One reader's decode comes off its floor first, and a floor that
    /// cannot hold it refuses the run** ([`WorkerMemory::decoder`]): the
    /// decode is sized by the file, so no floor shrinks it and nothing a later
    /// read does would admit it. The refusal is a line's, D211's least
    /// allowance and all, raised here before a pass reads a byte, its holding
    /// [`Holding::Decoder`](pgdt_core::Holding::Decoder); a line is then held
    /// against what the decode leaves (`docs/design/decisions.md`, "D288").
    ///
    /// # Errors
    ///
    /// [`pgdt_core::Error::LineOutgrowsMemory`] where one reader's decode
    /// passes what the allowance leaves one reader.
    pub fn resolve(allowance: &Allowance, request: ArrangementRequest) -> Result<Self> {
        Self::carve(allowance, request).map_err(|short| {
            let least = least_admitting(allowance.clone(), request)(0);
            let Floor { holds, beside, allowance: bytes } = short.floor;
            Error::LineOutgrowsMemory {
                offset: Position::in_file(0),
                needs: short.decoder,
                holds,
                beside,
                allowance: bytes,
                holding: Holding::Decoder,
                from: allowance.provenance().unwrap_or(AllowanceFrom::Stated),
                least,
            }
        })
    }

    /// [`Self::resolve`] short of its refusal's wording: what its floor holds
    /// before the decode, where that is short of the decode.
    fn carve(
        allowance: &Allowance,
        request: ArrangementRequest,
    ) -> std::result::Result<Self, Shortfall> {
        let ArrangementRequest {
            jobs,
            worker_memory,
            drawn,
            retained,
            carve_estimate,
            line_charge,
            reader_charge,
            span,
            ..
        } = request;
        let held = request.held();
        let asked = match jobs {
            Jobs::Stated(jobs) | Jobs::Recommended(jobs) | Jobs::Ceiling(jobs) => jobs,
        };
        let shared = |bytes: u64| {
            let held = held.saturating_add(retained);
            let lines = Lines { line: line_charge, reader: reader_charge };
            Parallelism::within_shared(asked, worker_memory, bytes, drawn, held, lines, span)
        };
        let carved = match allowance {
            Allowance::Stated(bytes) | Allowance::Setting(bytes) => shared(*bytes),
            Allowance::Limit(limit) => shared(limit.bytes),
            Allowance::HalfAvailable(bytes) if carve_estimate => shared(*bytes),
            Allowance::HalfAvailable(bytes) => {
                let cap = bytes.saturating_sub(line_charge);
                estimated(asked, worker_memory, cap, reader_charge, span)
            }
            Allowance::NoneFound if carve_estimate => {
                let cap = DEFAULT_MEMORY_BUDGET.saturating_sub(drawn);
                let (jobs, budget) = Parallelism::fit(asked, worker_memory, cap, None, 0, span);
                Parallelism::workers(jobs, budget)
            }
            Allowance::NoneFound => estimated(asked, worker_memory, DEFAULT_MEMORY_BUDGET, 0, span),
        };
        let parallelism = match (jobs, carved.memory_bytes()) {
            (Jobs::Stated(stated), Some(bytes)) => Parallelism::workers(stated, bytes),
            _ => carved,
        };
        let room = allowance.bytes().map(|bytes| {
            margin_room(bytes, parallelism.budget_bytes())
                .saturating_sub(drawn)
                .saturating_sub(retained)
        });
        let readers = Lines { line: line_charge, reader: reader_charge }.at(parallelism.jobs());
        let statistics_allowance = room.map(|room| room.saturating_sub(readers));
        let recommended_jobs = match jobs {
            Jobs::Stated(_) => None,
            Jobs::Recommended(jobs) | Jobs::Ceiling(jobs) => Some(jobs),
        };
        let uncarved = matches!(allowance, Allowance::HalfAvailable(_)) && !carve_estimate;
        let ledger = match (room, allowance.bytes()) {
            (Some(room), Some(bytes)) => {
                // The room is short of what the allocator retains already,
                // and of the decodes the budget carries, of which one
                // reader's comes off below ("D288").
                let beside = request.beside_the_line();
                let decoder = worker_memory.map_or(0, WorkerMemory::decoder);
                let undecoded = parallelism.budget_bytes().saturating_sub(decoder);
                let room_before =
                    margin_room(bytes, undecoded).saturating_sub(drawn).saturating_sub(retained);
                let leaves = one_reader_leaves(bytes, uncarved, worker_memory, drawn, span)
                    .saturating_sub(retained)
                    .max(room_before);
                let before = leaves.saturating_sub(beside.saturating_sub(retained));
                if decoder > before {
                    let floor = Floor { holds: before, beside, allowance: bytes };
                    return Err(Shortfall { floor, decoder });
                }
                let floor = Floor { holds: before - decoder, beside, allowance: bytes };
                // A parked reader gives back its charge and its batch's span,
                // less what its batch keeps (`Holder::park`, "D163").
                let batch = worker_memory.map_or(0, |memory| span.derived(memory, parallelism));
                let terms = Terms::of(parallelism, worker_memory, batch);
                let refusing = Refusing {
                    from: allowance.provenance(),
                    least: Some(least_admitting(allowance.clone(), request)),
                };
                let ledger = Ledger::limited(room, floor, terms, refusing);
                ledger.draw_statistics(held);
                ledger
            }
            _ => Ledger::unlimited(),
        };
        let (_, most) = Parallelism::fit(asked, worker_memory, u64::MAX / 4, None, 0, span);
        Ok(Self {
            parallelism,
            allowance: allowance.clone(),
            recommended_jobs,
            ceiling: matches!(jobs, Jobs::Ceiling(_)),
            most_budget: Some(most),
            statistics_allowance,
            ledger,
        })
    }

    /// The arrangement the library's passes are handed.
    pub fn parallelism(&self) -> Parallelism {
        self.parallelism
    }

    /// The allowance it was carved from, and where that came from.
    pub fn allowance(&self) -> &Allowance {
        &self.allowance
    }

    /// The count the request recommended, before the allowance lowered it,
    /// or `None` where the count was stated.
    pub fn recommended_jobs(&self) -> Option<usize> {
        self.recommended_jobs
    }

    /// **Whether the count is a ceiling** ([`Jobs::Ceiling`]): a mapping
    /// pass's interior split says how many of its readers read at a time, up to
    /// it, where a stated or recommended count reads at the count
    /// (`docs/design/decisions.md`, "D201").
    pub fn is_ceiling(&self) -> bool {
        self.ceiling
    }

    /// **The largest read-buffer budget any allowance carves its request**: what
    /// the count asked for, before an allowance lowered it, spends of the cost it
    /// was stated beside. It is what a pass short of a stated count names as the bytes
    /// that seat it, over every table it reads, and it names none where a table's
    /// readers need more (`docs/design/decisions.md`, "D64"). It is not cut to the
    /// pieces a file has, which would be the bytes of a count nobody stated. `None` where the budget
    /// was carved of no request, so any number may be stated.
    pub fn most_budget(&self) -> Option<u64> {
        self.most_budget
    }

    /// **What a gathering pass's statistics may hold**: what the margin
    /// leaves once the read-buffer budget, what others drew, what the
    /// allocator retains, a read's longest line and each other reader's term
    /// come off it — the ledger's room past its readers —
    /// carved after the workers (`docs/design/decisions.md`, "D85"), which
    /// `pgdt_mapping::map_file` and `pgdt_mapping::internal::backfill_one` bound their
    /// statistics by. `None`, where no allowance was found, declines nothing.
    pub fn statistics_allowance(&self) -> Option<u64> {
        self.statistics_allowance
    }

    /// **The ledger the run's held lines draw from** past their chunk term:
    /// one per resolution, which every clone shares.
    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }
}

/// **A floor short of one reader's decode** ([`Arrangement::carve`]): what it
/// holds before the decode, and the decode.
struct Shortfall {
    floor: Floor,
    decoder: u64,
}

/// **A ledger of `room` bytes beside an earlier line's one**, that line
/// holding its byte at the file's start until the holder returned is dropped:
/// a reader's draws of `room` or less are met beside it, and one of more
/// waits behind it (`docs/design/decisions.md`, "D157"). Carved by
/// [`Arrangement::resolve`] for one reader, so
/// no reader is asked to park. A test's seam, never an embedder's.
#[cfg(feature = "test-support")]
pub fn waiting_ledger(room: u64) -> (Ledger, crate::ledger::Holder) {
    use crate::ledger::Admission;
    use std::task::{Context, Poll, Waker};

    let (allowance, request) =
        (Allowance::Stated(1 << 30), ArrangementRequest::recommended(1, None));
    let resolved = |request| Arrangement::resolve(&allowance, request).expect("nothing decodes");
    let whole = resolved(request).ledger().capacity();
    let drawn = whole.expect("a stated allowance carves a limit") - (1 + room);
    let ledger = resolved(ArrangementRequest { drawn, ..request }).ledger().clone();
    assert_eq!(ledger.capacity(), Some(1 + room));
    let mut earlier = ledger.holder();
    let mut draw = earlier.begin(Position::in_file(0), std::num::NonZeroU64::MIN);
    let held = std::pin::Pin::new(&mut draw).poll(&mut Context::from_waker(Waker::noop()));
    assert_eq!(held, Poll::Ready(Admission::Held), "the earliest line alone");
    earlier.settle(&draw, Admission::Held);
    (ledger, earlier)
}

/// **`parallelism` as an arrangement under [`Allowance::NoneFound`]**, its
/// ledger without limit and its statistics declining nothing, as
/// [`Arrangement::resolve`] makes one of a stated count there — but at the
/// budget `parallelism` states, which no resolution under no allowance
/// carves. A test's seam, never an embedder's: what a test above this crate
/// plans a replay's cut under.
#[cfg(feature = "test-support")]
pub fn arrangement_of(parallelism: Parallelism) -> Arrangement {
    Arrangement {
        parallelism,
        allowance: Allowance::NoneFound,
        recommended_jobs: None,
        ceiling: false,
        most_budget: None,
        statistics_allowance: None,
        ledger: Ledger::unlimited(),
    }
}

/// **What `allowance` bytes leave one reader for its line and its decode**,
/// whatever the count it was resolved at (`docs/design/decisions.md`, "D161"): the cap —
/// the allowance less [`MEMORY_RESERVE`], or the whole of an `uncarved`
/// estimate — or the margin's ceiling where that is higher, as the ledger
/// lends under it below their crossing, less what others drew and the budget
/// one reader of a source recommending `memory` is carved
/// ([`Parallelism::fit`]), its batch's `span` beside it, but for that
/// reader's decode, which the budget carries unclamped. What stays beside
/// the line, and the decode, come off it after ([`Arrangement::resolve`];
/// "D288").
fn one_reader_leaves(
    allowance: u64,
    uncarved: bool,
    memory: Option<WorkerMemory>,
    drawn: u64,
    span: BatchSpan,
) -> u64 {
    let cap = match uncarved {
        true => allowance,
        false => allowance.saturating_sub(MEMORY_RESERVE),
    };
    let (_, one) = Parallelism::fit(1, memory, cap.saturating_sub(drawn), None, 0, span);
    let shrinks = one.saturating_sub(memory.map_or(0, WorkerMemory::decoder));
    cap.max(margin_allowance(allowance)).saturating_sub(drawn).saturating_sub(shrinks)
}

/// **The least allowance of `allowance`'s kind from which every larger one's
/// floor holds a charge**, `request` carved again at each candidate with
/// nothing else moved, or `None` where no doubling a `u64` counts does: what
/// a refusal ends in (`docs/design/decisions.md`, "D211").
///
/// **The floor rises with the allowance but across one ramp**
/// (`a_floor_rises_with_its_allowance`): from where the cap opens until it
/// holds one reader's whole budget, that budget grows byte for byte with the
/// cap while the margin's ceiling the floor is read off grows slower, so the
/// floor falls. A charge the ramp's end admits is admitted from the least
/// allowance below it that does, the floor never falling under the end's
/// across the ramp; one it does not, only past it. Below the ramp's end the
/// least is halved back to from that end; past it, from a doubling.
///
/// Deficiency register: `deficiency: KD279` — a request with both a decode and
/// a batch's span has two such ramps, [`ramp_end`] standing inside the second:
/// [`Parallelism::fit`] holds the decode beside the cap as the budget reaches
/// the span's floor, and inside it as the span rises. A reader of 25 MiB, 24 of
/// them its decode, with a span of 1 to 64 MiB, leaves a floor of 46 MiB at an
/// allowance of 410 and of 33 at 473, so a charge of 36 refused at 390 is told
/// some 398, and 470 refuses it again. **(c) unowned**; promoted by an embedder
/// that states no `retained` and meets it, `pgdt`'s own ramps falling below the
/// allowances it runs at.
fn least_admitting(
    allowance: Allowance,
    request: ArrangementRequest,
) -> Arc<dyn Fn(u64) -> Option<u64> + Send + Sync> {
    let uncarved = matches!(allowance, Allowance::HalfAvailable(_)) && !request.carve_estimate;
    let ramp_end = ramp_end(uncarved, request);
    Arc::new(move |needs| {
        let admits = |bytes: u64| {
            let carved = Arrangement::carve(&allowance.of(bytes), request);
            carved.is_ok_and(|carved| carved.ledger().floor().is_some_and(|f| f.holds >= needs))
        };
        let mut refused = allowance.bytes()?;
        if refused < ramp_end && !admits(ramp_end) {
            refused = ramp_end;
        }
        if admits(refused) {
            return Some(refused);
        }
        let mut admitted = match refused < ramp_end {
            true => ramp_end,
            false => refused.max(1),
        };
        while !admits(admitted) {
            refused = admitted;
            admitted = admitted.checked_mul(2)?;
        }
        while admitted - refused > 1 {
            let mid = refused + (admitted - refused) / 2;
            match admits(mid) {
                true => admitted = mid,
                false => refused = mid,
            }
        }
        Some(admitted)
    })
}

/// **Where the floor's ramp ends**: the allowance whose cap, less what others
/// drew, holds the budget one reader of `request`'s source is carved at any
/// cap, but for its decode, which no cap clamps ([`least_admitting`],
/// [`one_reader_leaves`]).
fn ramp_end(uncarved: bool, request: ArrangementRequest) -> u64 {
    let ArrangementRequest { worker_memory, drawn, span, .. } = request;
    let (_, one) = Parallelism::fit(1, worker_memory, u64::MAX / 4, None, 0, span);
    let one = one.saturating_sub(worker_memory.map_or(0, WorkerMemory::decoder));
    let opens = if uncarved { 0 } else { MEMORY_RESERVE };
    opens.saturating_add(drawn).saturating_add(one)
}

/// The arrangement under an estimate rather than an allowance: `cap` bounds
/// the pools, with no reserve and no margin ([`Arrangement::resolve`],
/// `docs/design/decisions.md`, "D11"), and the count beside the `reader`
/// term each reader past the first draws ("D190") and the `span` each
/// one's batch pins ("D84").
fn estimated(
    jobs: usize,
    memory: Option<WorkerMemory>,
    cap: u64,
    reader: u64,
    span: BatchSpan,
) -> Parallelism {
    if memory.is_none() {
        // Nothing recommended: no recommendation to cap, which is the
        // library's own default.
        return if jobs > 1 {
            Parallelism::workers(jobs, DEFAULT_MEMORY_BUDGET)
        } else {
            Parallelism::default()
        };
    }
    let (jobs, budget) = Parallelism::fit(jobs, memory, cap, Some(cap), reader, span);
    Parallelism::workers(jobs, budget)
}

#[cfg(test)]
mod tests;
