//! **The first pass decoding ahead of its readers**: where rows are gathered or
//! checked at more than one worker, the frontier's decode runs on the pass's
//! kept thread, a parcel at a time into the dump's parcel cache, and a read is
//! handed what it filed (`docs/design/decisions.md`, "D295").
//!
//! **Everywhere else the decode stays in its reader's read**: at one worker, and
//! where a scan costs less than a decode, as a metadata-level parse's or a
//! query's mapping does, a thread of its own would only hand text over.
//!
//! **Whoever decodes holds the pass's lock for one parcel**, and files from
//! where the frontier stands, so the decode's state goes from thread to thread
//! between two parcels and never within one ("D126"). The frontier so goes
//! forward a parcel at a time whether its driver, a read that found nothing
//! filed or a read decoding for itself moves it.

use std::sync::Arc;

use bytes::Bytes;
use tokio::runtime::Handle;
use tokio::sync::futures::Notified;

use pgdt_core::{Error, Result};

use crate::parallelism::{PARCELS_AHEAD, RowWork, WorkerMemory};
use crate::partition::{PartitionRead, Partitioning, Placed, Places, Placing, RetainedUnit};
use crate::source::positioned::Positioned;

use super::codec::PassCodec;
use super::filing::Run;
use super::pass::{Pass, Route, SKIP_SCRATCH, Served};
use super::shared::Shared;
use crate::source::compressed::parcels::DecodedParcel;

impl<C: PassCodec> Shared<C> {
    /// Up to `len` bytes at `offset` of a pulled stream, all of them where
    /// `strict`, on the calling thread: a view of a filed parcel where one holds
    /// them, and otherwise decoded for this read ([`Shared::read_here`]), which
    /// files a parcel first where the pass runs ahead.
    ///
    /// **A read crossing out of a parcel is put together outside the chunk
    /// pool**, once a parcel: the rest of it may come of a read taking that
    /// pool's buffer, which a buffer already held would have it wait on
    /// (`docs/design/decisions.md`, "D5").
    pub(super) fn read_pulled(
        self: &Arc<Self>,
        stream: &Arc<dyn Positioned>,
        offset: u64,
        len: usize,
        strict: bool,
        runtime: Option<&Handle>,
    ) -> Result<Bytes> {
        if len == 0 {
            return Ok(Bytes::new());
        }
        if self.done.get().is_none() {
            let tasks = || runtime.map_or(0, |_| self.runs_ahead().unwrap_or(self.ahead_tasks()));
            self.announce(tasks, offset.saturating_add(len as u64));
        }
        let (mut head, mut kept) = (Vec::new(), false);
        loop {
            let (at, want) = (offset + head.len() as u64, len - head.len());
            if self.done.get().is_none() {
                let filed_to = self.ahead.parcels.end();
                if let Some((parcel, base, end)) = self.filed(at) {
                    self.run_ahead(stream, runtime);
                    let piece = parcel.slice(base, at, want.min((end - at) as usize))?;
                    if piece.len() == len {
                        return Ok(piece);
                    }
                    head.reserve_exact(want);
                    head.extend_from_slice(&piece);
                    if head.len() == len {
                        return Ok(head.into());
                    }
                    continue;
                }
                // Before where the last ends, none holds it, or the one that did
                // was dropped: a read behind the frontier.
                if at >= filed_to
                    && !self.ahead.in_hand.holds(at)
                    && self.file_for(stream, at, runtime)?
                {
                    continue;
                }
            }
            if let Some(piece) = self.ahead.in_hand.from(at, want) {
                if piece.len() == len {
                    return Ok(piece);
                }
                head.reserve_exact(want);
                head.extend_from_slice(&piece);
                if head.len() == len {
                    return Ok(head.into());
                }
                kept = true;
                continue;
            }
            let rest = self.read_here(stream, at, want, strict, runtime)?;
            if head.is_empty() {
                return Ok(rest);
            }
            head.extend_from_slice(&rest);
            let read = Bytes::from(head);
            // The scan's first, which begins inside the preamble's last.
            if kept && self.done.get().is_none() {
                self.ahead.in_hand.keep(offset, read.clone());
            }
            return Ok(read);
        }
    }

    /// The filed parcel holding byte `at`, and where it begins and ends.
    fn filed(&self, at: u64) -> Option<(Arc<DecodedParcel>, u64, u64)> {
        let (parcel, within) = self.ahead.parcels.at(at)?;
        let filed = self.budget.parcels.filed(&self.ahead.parcels, parcel)?;
        Some((filed, within.start, within.end))
    }

    /// Have the parcel beginning at `at`, past every one filed, filed where the
    /// pass runs ahead: by its driver where that is running, and by this read
    /// where not. `true` where the read is to look again, and `false` where it is
    /// to decode for itself; what stopped the frontier is the error of each read to
    /// come to it.
    fn file_for(
        self: &Arc<Self>,
        stream: &Arc<dyn Positioned>,
        at: u64,
        runtime: Option<&Handle>,
    ) -> Result<bool> {
        let there = || self.done.get().is_some() || at < self.ahead.parcels.end();
        {
            let mut driver = self.ahead.driver();
            loop {
                if there() {
                    return Ok(true);
                }
                if let Some(refused) = driver.refusal() {
                    return Err(refused);
                }
                if driver.run != Run::Files {
                    break;
                }
                driver = self.ahead.moved.wait(driver).unwrap_or_else(|e| e.into_inner());
            }
        }
        let (Some(runtime), Some(tasks)) = (runtime, self.runs_ahead()) else { return Ok(false) };
        let mut pass = self.lock();
        if there() {
            return Ok(true);
        }
        let stands = pass.frontier_position()?;
        if stands != at {
            // One read past the frontier leaves what is filed behind it for good;
            // one behind it, of text no parcel holds, nothing.
            if stands < at {
                self.budget.parcels.gone_by(&self.ahead.parcels);
            }
            return Ok(false);
        }
        self.file_next(&mut pass, stream, tasks, runtime);
        drop(pass);
        self.run_ahead(stream, Some(runtime));
        Ok(true)
    }

    /// Decode the parcel beginning where the frontier stands under the locked
    /// `pass`, and file it, handing over where the stream ends: what stops it is
    /// kept for each read that comes to it, past what was decoded before.
    fn file_next(
        &self,
        pass: &mut Pass<C>,
        stream: &Arc<dyn Positioned>,
        tasks: usize,
        runtime: &Handle,
    ) {
        #[cfg(test)]
        self.serves_here();
        let filed = self.decode_parcel(pass, stream, tasks, runtime);
        let mut driver = self.ahead.driver();
        if let Err(refused) = filed {
            driver.refuse(refused);
        }
        self.ahead.moves();
    }

    /// Decode one parcel into a slot of its own and file it, a gzip task's text
    /// copied there (`docs/design/decisions.md`, "D347").
    fn decode_parcel(
        &self,
        pass: &mut Pass<C>,
        stream: &Arc<dyn Positioned>,
        tasks: usize,
        runtime: &Handle,
    ) -> Result<()> {
        let from = pass.frontier_position()?;
        let opens = pass.opens_pallet(from);
        let (cache, len) = (&self.budget.parcels, self.ahead.slot);
        let mut slot = cache.slot_among(len, self.slots());
        pass.lift(&self.lift(stream, tasks, Some(self.divided()), runtime));
        let (mut filled, mut parcel) = (0, |at| stream.parcel_begins(at));
        // A read's length a step, as a pass in step with its reader takes: what
        // a failing one had decoded is lost with it.
        let step = self.budget.pool.slot_bytes().clamp(1, len);
        let served = loop {
            let out = &mut slot.as_mut()[..len.min(filled + step)];
            match pass.serve_parcel(from, out, &mut filled, &mut parcel) {
                Ok(Served::Full) if filled < len => {}
                Ok(Served::Needs(at)) => {
                    if let Err(refused) = pass.refill(Route::Frontier, &**stream, at) {
                        break Err(refused);
                    }
                }
                served => break served,
            }
        };
        if filled > 0 {
            #[cfg(feature = "introspect")]
            slot.wrote(filled, pgdt_core::internal::Wrote::Decode);
            let plaintext = from..from + filled as u64;
            let parcel = DecodedParcel { slot, len: filled };
            cache.file(&self.ahead.parcels, plaintext, opens, parcel);
        }
        match served? {
            Served::Ended => self.hand_over(pass),
            Served::Waits => unreachable!("a pulled frontier waits where it stands"),
            Served::Full | Served::Parcel | Served::Needs(_) => Ok(()),
        }
    }

    /// Send the driver to the kept thread where it rests and has room to file.
    fn run_ahead(self: &Arc<Self>, stream: &Arc<dyn Positioned>, runtime: Option<&Handle>) {
        let Some(runtime) = runtime else { return };
        let run = self.ahead.driver().run;
        if run != Run::Rests || !self.files_on() {
            return;
        }
        {
            let mut driver = self.ahead.driver();
            if driver.run != Run::Rests || driver.stopped() {
                return;
            }
            driver.run = Run::Sent;
        }
        let (driving, stream, on) =
            (Driving(Arc::clone(self)), Arc::clone(stream), runtime.clone());
        let _entered = runtime.enter();
        self.kept.start(move || driving.drive(&stream, &on));
    }

    /// **How many slots a pass running ahead keeps**: the [`PARCELS_AHEAD`] no
    /// read has come for yet, and the one each of its readers is in.
    fn slots(&self) -> usize {
        PARCELS_AHEAD + self.readers()
    }

    /// How many readers scan the text it decodes, among the passes running.
    fn readers(&self) -> usize {
        self.holdings.scanned_each(self.holdings.passes().max(1))
    }

    /// Whether a parcel more is to be filed ahead of the readers.
    fn files_on(&self) -> bool {
        self.done.get().is_none()
            && self.budget.parcels.has_room_for(&self.ahead.parcels, self.slots())
            && self.runs_ahead().is_some()
    }

    /// The fold over what it decodes has come to `through`, or has ended: told to
    /// the parcels it filed, and the pass goes on where that leaves it room.
    pub(super) fn folded(self: &Arc<Self>, through: Option<u64>) {
        self.budget.parcels.folded(&self.ahead.parcels, through);
        self.ahead.in_hand.folded(through);
        if let Some(stream) = self.feed.pulled() {
            self.run_ahead(stream, Handle::try_current().ok().as_ref());
        }
    }

    /// **How many tasks run ahead of a frontier that itself runs ahead of its
    /// readers**, or `None` where it is to stay in its reader's read: no reader
    /// gathers or checks what it scans, no thread is left beside those that do
    /// for each pass running, the stream is fetched, or the run's budget does not
    /// hold the pass, its parcels ahead and its readers.
    ///
    /// **What that holds is the formula the run was carved by**
    /// ([`Shared::filing`]), over this pass's share of the budget among the
    /// passes running: so a local pass of one decode runs ahead from two
    /// workers, wherever the allowance held the second.
    ///
    /// **A pass that runs tasks is carved a charge a worker instead**
    /// ([`Shared::open_memory`]), and holds its parcels, its frontier and a reader
    /// inside two of them. **This is the most it may run**: how many do at each
    /// moment is what the readers scanning then leave of the count
    /// ([`Shared::divided`]).
    pub(super) fn runs_ahead(&self) -> Option<usize> {
        let passes = self.holdings.passes().max(1);
        let ahead = self.filing(self.budget.pool.slot_bytes());
        if self.is_fetched() {
            return None;
        }
        if !self.sizing.runs_tasks() {
            return self.holdings.decodes_ahead(ahead, passes).then_some(0);
        }
        self.holdings.spare_threads(passes).filter(|spare| *spare > 0)?;
        let budget = self.holdings.together().memory_bytes()? / passes as u64;
        let left = budget.checked_sub(ahead.at(2))? / self.sizing.task_bytes;
        let held = usize::try_from(left).unwrap_or(usize::MAX);
        let tasks = self.afforded(self.recorded()).saturating_sub(2);
        Some(tasks.min(held).min(self.reaches_ahead()))
    }

    /// **How many threads the readers scanning and the tasks have between them**,
    /// the frontiers' own, one for each pass running, taken off what the runs
    /// afford (`docs/design/decisions.md`, "D346").
    fn divided(&self) -> usize {
        (self.afforded(self.recorded()).saturating_sub(1)) * self.holdings.passes().max(1)
    }

    /// What the workers recording rows are carved by.
    fn recorded(&self) -> WorkerMemory {
        self.open_memory(self.budget.pool.slot_bytes(), RowWork::Recorded)
    }

    /// **How a stretch of the open stream may be cut while the pass runs ahead**: a
    /// leader's pieces a parcel each, wherever the pass comes to file them
    /// ([`Placing`]; `docs/design/decisions.md`, "D345"), and a query's at the
    /// pallets filed of it as it asks. A single one where it does not, two readers
    /// behind the frontier each beginning the one decode there again.
    ///
    /// **What its readers cost is what the run was carved by**
    /// ([`Shared::open_memory`]), the pass a worker of the count it is solved for.
    ///
    /// Deficiency register: `deficiency: KD157` — a gzip file's one partition is
    /// priced a forward decode and the skip scratch, where a pass read behind
    /// its frontier, as a cold query's replay reads it, holds two decodes and
    /// the scratch ([`Sizing::pass_bytes`](super::Sizing::pass_bytes)), so a plan
    /// may seat more sub-streams than its budget holds. **(c) unowned**; closed
    /// by whatever bills a gzip file's first pass what it holds.
    pub(super) fn open_partitions(
        self: &Arc<Self>,
        range: std::ops::Range<u64>,
        chunk: usize,
    ) -> Partitioning {
        if self.runs_ahead().is_none() {
            self.ahead.in_hand.let_go();
            return match self.sizing.runs_tasks() {
                true => Partitioning::single(self.sizing.decoder_bytes + SKIP_SCRATCH as u64),
                false => {
                    Partitioning::single(0).costing(self.open_memory(chunk, RowWork::Replayed))
                }
            };
        }
        let starts = self.ahead.parcels.starts_inside(&range);
        let pallets = starts.iter().filter(|(_, opens)| *opens).map(|(start, _)| *start);
        let memory = self.open_memory(chunk, RowWork::Recorded);
        let advice = Partitioning::at(pallets.collect(), 0)
            .costing(memory)
            .retaining(RetainedUnit::Partition)
            .reading(PartitionRead::Whole { starts: starts.iter().map(|(at, _)| *at).collect() });
        match self.feed.pulled() {
            None => advice,
            Some(stream) => {
                self.ahead.in_hand.begins(range.start);
                let (pass, stream) = (Arc::clone(self), Arc::clone(stream));
                let cuts = Cuts { pass, stream, runtime: Handle::try_current().ok() };
                advice.placed_by(Placing::of(Arc::new(cuts)))
            }
        }
    }
}

/// A pass answering where its stream is cut as it decodes it ([`Placing`]).
struct Cuts<C: PassCodec> {
    pass: Arc<Shared<C>>,
    stream: Arc<dyn Positioned>,
    runtime: Option<Handle>,
}

impl<C: PassCodec> Places for Cuts<C> {
    /// **Read before the pass's standing is**, a parcel filed between the two
    /// being answered at the next ask.
    fn piece_end(&self, start: u64) -> Placed {
        let Self { pass, stream, runtime } = self;
        let placed = || pass.ahead.parcels.piece_end(start).map(Placed::At);
        if let Some(placed) = placed() {
            return placed;
        }
        pass.run_ahead(stream, runtime.as_ref());
        // Whatever it filed as it came to rest was filed before it says so.
        let run = pass.ahead.driver().run;
        placed().unwrap_or_else(|| match pass.ends.get() {
            Some(end) if start >= *end => Placed::Over,
            None if run != Run::Rests => Placed::Coming,
            _ => Placed::Resting,
        })
    }

    fn moved(&self) -> Notified<'_> {
        self.pass.ahead.placed.notified()
    }
}

impl<C: PassCodec> Drop for Shared<C> {
    /// What it filed that nobody has read is nobody's.
    fn drop(&mut self) {
        self.budget.parcels.forget(&self.ahead.parcels);
    }
}

/// One job of a pass's driver, resting as it is dropped, run or not.
struct Driving<C: PassCodec>(Arc<Shared<C>>);

impl<C: PassCodec> Driving<C> {
    /// File parcels until [`PARCELS_AHEAD`] are unread, the frontier stops or no reader
    /// is to be run ahead of: the job ends rather than wait for a reader, which
    /// sends another as it takes a parcel.
    fn drive(&self, stream: &Arc<dyn Positioned>, runtime: &Handle) {
        let Self(shared) = self;
        while shared.files_on() {
            {
                let mut driver = shared.ahead.driver();
                if driver.stopped() {
                    return;
                }
                driver.run = Run::Files;
            }
            let Some(tasks) = shared.runs_ahead() else { return };
            let mut pass = shared.lock();
            if shared.done.get().is_some() {
                return;
            }
            shared.file_next(&mut pass, stream, tasks, runtime);
        }
    }
}

impl<C: PassCodec> Drop for Driving<C> {
    fn drop(&mut self) {
        let mut driver = self.0.ahead.driver();
        driver.run = Run::Rests;
        if std::thread::panicking() {
            driver.refuse(Error::join(std::io::Error::other(format!(
                "a decode on {} thread panicked",
                C::KEPT
            ))));
        }
        self.0.ahead.moves();
    }
}
