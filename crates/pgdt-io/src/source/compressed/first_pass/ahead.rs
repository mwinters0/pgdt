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

use crate::parallelism::{PARCELS_AHEAD, RowWork};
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
    /// to decode for itself; what stopped the frontier is the error of the first
    /// read to come to it.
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
    /// kept for the read that comes to it, past what was decoded before.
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
        pass.lift(&self.lift(stream, tasks, runtime));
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
        self.holdings.scanned_by().div_ceil(self.holdings.passes().max(1)).max(1)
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
    /// ([`Shared::open_memory`]), and holds its parcels inside those of the
    /// threads it keeps busy, its reader's among them, its tasks taking the rest.
    pub(super) fn runs_ahead(&self) -> Option<usize> {
        let scanning = self.holdings.scanned_by();
        if scanning == 0 || self.is_fetched() {
            return None;
        }
        let together = self.holdings.together();
        let passes = self.holdings.passes().max(1);
        let spare = together.jobs().checked_sub(scanning)? / passes;
        let tasks = spare.checked_sub(1)?;
        let budget = together.memory_bytes()?;
        let ahead = self.filing(self.budget.pool.slot_bytes());
        if !self.sizing.runs_tasks() {
            return (ahead.at(self.readers() + 1) <= budget / passes as u64).then_some(0);
        }
        let billed = budget / together.jobs() as u64 * (spare as u64 + 1);
        let left = billed.checked_sub(ahead.at(2))?;
        let held = left
            .checked_div(self.sizing.task_bytes)
            .map_or(tasks, |held| tasks.min(usize::try_from(held).unwrap_or(usize::MAX)));
        Some(held.min(usize::try_from(self.sizing.chunks - 1).unwrap_or(usize::MAX)))
    }

    /// **How a stretch of the open stream may be cut while the pass runs ahead**: a
    /// leader's pieces a parcel each, wherever the pass comes to file them
    /// ([`Placing`]; `docs/design/decisions.md`, "D345"), and a query's at the
    /// pallets filed of it as it asks. A single one where it does not, two readers
    /// behind the frontier each beginning the one decode there again. **A gzip
    /// file's places no leader's pieces**, its tasks and a fold's readers dividing
    /// its workers between them at no count yet.
    ///
    /// **What its readers cost is what the run was carved by**
    /// ([`Shared::filing`], [`Shared::open_memory`]), the pass a worker of the
    /// count it is solved for.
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
        let memory = self.filing(chunk).decoding(self.sizing.decoder_bytes);
        let advice = Partitioning::at(pallets.collect(), 0)
            .costing(memory)
            .retaining(RetainedUnit::Partition)
            .reading(PartitionRead::Whole { starts: starts.iter().map(|(at, _)| *at).collect() });
        match self.feed.pulled().filter(|_| !self.sizing.runs_tasks()) {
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
