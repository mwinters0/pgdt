//! **Parking**: which of a ledger's readers are asked to stop reading, the
//! latest in the file first, and what their parking gives back, so lines and
//! statistics past the room, a line alone past it among them, are held in it
//! (`docs/design/decisions.md`, "D163").
//!
//! The ledger decides when parks are needed and how many ([`Terms`]); this
//! keeps where each reader last stood, which are asked and parked, and what
//! each parked one keeps, so what they give back is measured, not scheduled
//! ([`Readers`]). **The readers asked are those reading later in the file
//! than the earliest line**, holding no line and waiting on none — a reader
//! whose line waits reads nothing already, nor does one standing aside at a
//! yield — the latest first, and as the excess falls the earliest of them are
//! let go first.
//!
//! **A reader may be out past the count the terms are carved for**
//! ([`Ledger::past_the_count`](super::Ledger::past_the_count)): the first to park then gives back nothing,
//! so one more is asked than the excess needs.

use std::collections::BTreeMap;
use std::task::Waker;

use pgdt_core::Position;

use crate::parallelism::{Parallelism, WorkerMemory};

/// **What parking readers gives back**, by how many are parked: the fall in
/// the read-buffer budget an arrangement carved for its count — what its
/// readers hold at that count, less what they hold at that many fewer,
/// neither past the budget ([`WorkerMemory::past_parks`]). So parking gives back no
/// more than the carve took for those readers: nothing where the source
/// stated no cost, and nothing for the readers a stated count holds past
/// what its budget affords (`KD21`).
///
/// **Where the source stated no cost, a park is credited nothing**: such a
/// source is budgeted no more at its count than at one reader, so the floor —
/// what one reader leaves (`docs/design/decisions.md`, "D161") — already
/// holds beside every reader. A plain file states the chunk a reader holds,
/// which its seat gives back as it parks (but `KD203`), and a replay's sub-stream the span
/// its batch pinned beside it (`ArrangementRequest::span`, "D162", "D163"),
/// **less what its batch keeps** ([`Readers::returned`]): these are what the
/// parks are scheduled to give back, the bound on what they do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Terms {
    /// What each count of parked readers gives back, by the count.
    pub(super) falls: Vec<u64>,
    /// The span each reader's term holds for its batch: the most a parked
    /// reader's batch keeps takes off its credit.
    pub(super) batch: u64,
    /// Whether a parked reader gives back the first pass it reads by, as one of a
    /// replay does: a mapping pass recording rows runs one for all its readers, and
    /// no park lends it (`docs/design/decisions.md`, "D333").
    pub(super) passes: bool,
}

impl Terms {
    /// What parking gives back under `parallelism`, carved for readers each
    /// holding `memory` and a batch of `batch` beside it; nothing for one
    /// reader, which is never parked.
    pub(crate) fn of(parallelism: Parallelism, memory: Option<WorkerMemory>, batch: u64) -> Self {
        let Some(memory) = memory.filter(|memory| !memory.is_zero()) else {
            return Self::default();
        };
        let memory = memory.plus_per_worker(batch);
        let (jobs, budget) = (parallelism.jobs(), parallelism.budget_bytes());
        let holds = |parked: usize| memory.past_parks(jobs, parked).min(budget);
        let falls = (0..jobs).map(|parked| holds(0) - holds(parked)).collect();
        Self { falls, batch, passes: memory.lends_pass() }
    }

    /// What `parked` readers are scheduled to give back.
    pub(super) fn of_parked(&self, parked: usize) -> u64 {
        self.falls.get(parked).or(self.falls.last()).copied().unwrap_or(0)
    }

    /// The fewest readers whose parking gives back `short` bytes, or as many
    /// as give anything back where none covers it.
    pub(super) fn parks_for(&self, short: u64) -> usize {
        let short = short.min(self.of_parked(usize::MAX));
        match short {
            0 => 0,
            short => self.falls.iter().position(|&back| back >= short).unwrap_or(0),
        }
    }
}

/// One holder's reader: where it last stood, and whether it is asked to
/// park and has.
#[derive(Debug, Default)]
struct Reader {
    /// Where it last said it reads, or `None` before its first read and
    /// while it stands aside.
    at: Option<Position>,
    /// Whether the ledger asks it to park.
    asked: bool,
    /// Whether it is parked now.
    parked: bool,
    /// What wakes it, while it is parked.
    waker: Option<Waker>,
    /// What it keeps while it is parked: a sub-stream's batch, its views
    /// re-owned.
    kept: u64,
}

/// Each live holder's reader, by the holder's identity.
#[derive(Debug, Default)]
pub(super) struct Readers {
    live: BTreeMap<u64, Reader>,
    /// How many are out past the count the terms are carved for
    /// ([`PastCount`](super::PastCount)).
    pub(super) past: usize,
}

impl Readers {
    /// A reader for the holder `id`, standing nowhere yet.
    pub(super) fn join(&mut self, id: u64) {
        self.live.insert(id, Reader::default());
    }

    /// The holder `id`'s reader gone, its holder dropped.
    pub(super) fn leave(&mut self, id: u64) {
        self.live.remove(&id);
    }

    /// The holder `id`'s reader reads from `at` now.
    pub(super) fn stand(&mut self, id: u64, at: Position) {
        if let Some(reader) = self.live.get_mut(&id) {
            reader.at = Some(at);
        }
    }

    /// The holder `id`'s reader stands nowhere until it next stands: it
    /// reads nothing meanwhile, so it is asked nothing.
    pub(super) fn stand_aside(&mut self, id: u64) {
        if let Some(reader) = self.live.get_mut(&id) {
            reader.at = None;
        }
    }

    /// Whether the holder `id`'s reader is asked to park.
    pub(super) fn asked(&self, id: u64) -> bool {
        self.live.get(&id).is_some_and(|reader| reader.asked)
    }

    /// How many are parked now.
    pub(super) fn parked(&self) -> usize {
        self.live.values().filter(|reader| reader.parked).count()
    }

    /// What the parked readers keep of what `terms` schedules them to give
    /// back, each taking no more than its batch's term off it.
    pub(super) fn kept(&self, terms: &Terms) -> u64 {
        let parked = self.live.values().filter(|reader| reader.parked);
        parked.map(|reader| reader.kept.min(terms.batch)).sum()
    }

    /// **What the parked readers give back now**: what `terms` schedules for
    /// their count, less what they keep (`docs/design/decisions.md`, "D163"),
    /// a reader past the count the terms are carved for giving back nothing.
    pub(super) fn returned(&self, terms: &Terms) -> u64 {
        let parked = self.parked().saturating_sub(self.past);
        terms.of_parked(parked).saturating_sub(self.kept(terms))
    }

    /// **How many readers to ask where `short` bytes are wanted back**: as
    /// many as `terms` schedules for them and what the parked keep of it
    /// ([`Terms::parks_for`]), and as many more as are out past their count.
    pub(super) fn parks_for(&self, terms: &Terms, short: u64) -> usize {
        match terms.parks_for(short.saturating_add(self.kept(terms))) {
            0 => 0,
            parks => parks + self.past,
        }
    }

    /// Whether every reader asked has parked: none is left reading to wait
    /// on.
    pub(super) fn settled(&self) -> bool {
        self.live.values().all(|reader| !reader.asked || reader.parked)
    }

    /// The `parks` readers latest in the file of those standing past `after`,
    /// but `skip`'s — the line's own and those whose line holds or waits — by
    /// their holders: whom [`Self::ask`] asks.
    pub(super) fn latest(&self, after: &Position, skip: &[u64], parks: usize) -> Vec<u64> {
        let mut later: Vec<(&Position, u64)> = self
            .live
            .iter()
            .filter(|(id, _)| !skip.contains(id))
            .filter_map(|(&id, reader)| Some((reader.at.as_ref().filter(|&at| at > after)?, id)))
            .collect();
        later.sort_unstable_by(|a, b| b.cmp(a));
        later.into_iter().take(parks).map(|(_, id)| id).collect()
    }

    /// **Ask the holders `asked`'s readers to park**, letting every other one
    /// go, gathering into `woken` each parked one let go. Whether any
    /// reader's ask moved.
    pub(super) fn ask(&mut self, asked: &[u64], woken: &mut Vec<Waker>) -> bool {
        let mut moved = false;
        for (id, reader) in &mut self.live {
            let ask = asked.contains(id);
            if reader.asked == ask {
                continue;
            }
            moved = true;
            reader.asked = ask;
            if !ask {
                woken.extend(reader.waker.take());
            }
        }
        moved
    }

    /// **The holder `id`'s reader parks, or stays parked, woken by `waker`,
    /// keeping `kept` bytes** — `Some(true)` where it parks now, `Some(false)`
    /// where it was already parked — or `None` where it is not asked, and
    /// goes on reading.
    pub(super) fn park(&mut self, id: u64, waker: &Waker, kept: u64) -> Option<bool> {
        let reader = self.live.get_mut(&id).filter(|reader| reader.asked)?;
        let newly = !reader.parked;
        (reader.parked, reader.kept) = (true, kept);
        if !reader.waker.as_ref().is_some_and(|known| known.will_wake(waker)) {
            reader.waker = Some(waker.clone());
        }
        Some(newly)
    }

    /// The holder `id`'s reader resumes.
    pub(super) fn resume(&mut self, id: u64) {
        if let Some(reader) = self.live.get_mut(&id) {
            (reader.parked, reader.waker, reader.kept) = (false, None, 0);
        }
    }
}
