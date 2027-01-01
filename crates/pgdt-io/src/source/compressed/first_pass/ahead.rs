//! **The first pass decoding ahead of its readers**: where rows are gathered or
//! checked at more than one worker, the frontier's decode runs on the pass's
//! kept thread, or, its bytes fetched, as a task of the runtime (`fetching.rs`),
//! a parcel at a time into the dump's parcel cache, and a read is handed what it
//! filed (`docs/design/decisions.md`, "D295").
//!
//! **Everywhere else the decode stays in its reader's read**: at one worker, and
//! where rows are neither gathered nor checked, as in a metadata-level parse or
//! a query's mapping, a thread of its own would only hand text over.
//!
//! **Over a pulled stream whoever decodes holds the pass's lock for one parcel, or
//! for one read decoding for itself**, so the decode's state goes from thread to
//! thread between two of those and never within one ("D126"); over a fetched one
//! the lock is held a step, from bytes to the next wait for some, and the pass's
//! turn for the whole. A read decoding for itself may
//! leave the frontier inside a parcel, and the next filed begins where it stands.

use std::sync::Arc;

use bytes::Bytes;
use tokio::runtime::Handle;
use tokio::sync::futures::Notified;

use pgdt_core::{Error, Result};

use crate::parallelism::{PARCELS_AHEAD, RowWork, WorkerMemory};
use crate::partition::{
    HeldBack, PartitionRead, Partitioning, Placed, Places, Placing, RetainedUnit,
};
use crate::source::positioned::Positioned;

use super::codec::PassCodec;
use super::filing::Run;
use super::pass::Pass;
use super::shared::Shared;
use super::stretch::Filling;
use crate::source::compressed::parcels::DecodedParcel;
use crate::source::pool::PooledBuffer;

/// **A read put together of what is in memory of it**, a view of a filed parcel
/// where that holds it whole.
///
/// **One crossing out of a parcel is put together outside the chunk pool**, once
/// a parcel: the rest of it may come of a read taking that pool's buffer, which a
/// buffer already held would have it wait on (`docs/design/decisions.md`, "D5").
pub(super) struct Joined {
    offset: u64,
    len: usize,
    head: Vec<u8>,
    /// Whether any of it came of the last read decoded in step with its reader.
    kept: bool,
    /// Where the pass was last asked for a parcel and files none.
    pub(super) unfiled: Option<u64>,
}

impl Joined {
    pub(super) fn of(offset: u64, len: usize) -> Self {
        Self { offset, len, head: Vec::new(), kept: false, unfiled: None }
    }

    /// Where what is left of it begins, and how much that is.
    pub(super) fn left(&self) -> (u64, usize) {
        (self.offset + self.head.len() as u64, self.len - self.head.len())
    }

    /// `piece`, the next of it: the read, where that is the last.
    fn takes(&mut self, piece: Bytes) -> Option<Bytes> {
        if piece.len() == self.len {
            return Some(piece);
        }
        self.head.reserve_exact(self.len - self.head.len());
        self.head.extend_from_slice(&piece);
        (self.head.len() == self.len).then(|| std::mem::take(&mut self.head).into())
    }
}

/// What a read wants next of a pass whose index is not whole.
pub(super) enum Next {
    /// Nothing: it is answered.
    Read(Bytes),
    /// The parcel beginning where what is left of it does, past every one filed.
    Unfiled,
    /// What is left of it decoded in step with it.
    InStep,
}

impl<C: PassCodec> Shared<C> {
    /// Up to `len` bytes at `offset` of a pulled stream, all of them where
    /// `strict`, on the calling thread: a view of a filed parcel where one holds
    /// them, and otherwise decoded for this read ([`Shared::read_here`]), which
    /// files a parcel first where the pass runs ahead.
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
        self.begins(offset.saturating_add(len as u64), runtime);
        let mut read = Joined::of(offset, len);
        loop {
            match self.next_of(&mut read, runtime)? {
                Next::Read(bytes) => return Ok(bytes),
                Next::Unfiled => {
                    let (at, _) = read.left();
                    if !self.file_for(stream, at, runtime)? {
                        read.unfiled = Some(at);
                    }
                }
                Next::InStep => {
                    let (at, left) = read.left();
                    let rest = self.read_here(stream, at, left, strict, runtime)?;
                    return Ok(self.joined(read, rest));
                }
            }
        }
    }

    /// Say the pass has started, at the first read, `to` where that ends, of one
    /// that has not handed over, its tasks run on `runtime` where there is one.
    pub(super) fn begins(&self, to: u64, runtime: Option<&Handle>) {
        if self.done.get().is_none() {
            let tasks = || runtime.map_or(0, |_| self.runs_ahead().unwrap_or(self.ahead_tasks()));
            self.announce(tasks, to);
        }
    }

    /// Take on into `read` what is in memory of it, the driver sent to `runtime`
    /// where it rests and a parcel is taken: the read, or what it wants to go on.
    pub(super) fn next_of(
        self: &Arc<Self>,
        read: &mut Joined,
        runtime: Option<&Handle>,
    ) -> Result<Next> {
        loop {
            let (at, left) = read.left();
            if self.done.get().is_none() {
                let filed_to = self.ahead.parcels.end();
                if let Some((parcel, base, end)) = self.filed(at) {
                    self.run_ahead(runtime);
                    let piece = parcel.slice(base, at, left.min((end - at) as usize))?;
                    match read.takes(piece) {
                        Some(whole) => return Ok(Next::Read(whole)),
                        None => continue,
                    }
                }
                // Before where the last ends, none holds it, or the one that did
                // was dropped: a read behind the frontier.
                let unfiled = at >= filed_to && read.unfiled != Some(at);
                if unfiled && !self.ahead.in_hand.holds(at) {
                    return Ok(Next::Unfiled);
                }
            }
            let Some(piece) = self.ahead.in_hand.from(at, left) else { return Ok(Next::InStep) };
            match read.takes(piece) {
                Some(whole) => return Ok(Next::Read(whole)),
                None => read.kept = true,
            }
        }
    }

    /// `read` ended by `rest`, decoded in step with it.
    pub(super) fn joined(&self, read: Joined, rest: Bytes) -> Bytes {
        let Joined { offset, mut head, kept, .. } = read;
        if head.is_empty() {
            return rest;
        }
        head.extend_from_slice(&rest);
        let read = Bytes::from(head);
        // The scan's first, which begins inside the preamble's last.
        if kept && self.done.get().is_none() {
            self.ahead.in_hand.keep(offset, read.clone());
        }
        read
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
        self.run_ahead(Some(runtime));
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
        let filed = self.filling(pass).and_then(|mut filling| {
            pass.lift(&self.lift(tasks, Some(self.divided()), runtime));
            let decoded = self.pull(pass, stream, &mut filling);
            self.file(pass, filling, decoded)
        });
        self.filed_or_refused(filed);
    }

    /// The parcel beginning where `pass`'s frontier stands, to be decoded into a
    /// slot of its own.
    pub(super) fn filling(&self, pass: &Pass<C>) -> Result<Filling> {
        let (len, step) = (self.ahead.slot, self.budget.pool.slot_bytes());
        let slot = || -> PooledBuffer { self.budget.parcels.slot_among(len, self.slots()) };
        Filling::begun(pass, (len, step), slot)
    }

    /// File what `filling` holds, whatever stopped it, `decoded` saying what did,
    /// `pass` handing over where the stream ends.
    pub(super) fn file(&self, pass: &Pass<C>, filling: Filling, decoded: Result<()>) -> Result<()> {
        let Filling { slot, from, opens, filled, ended, .. } = filling;
        if filled > 0 {
            #[cfg(feature = "introspect")]
            let mut slot = slot;
            #[cfg(feature = "introspect")]
            slot.wrote(filled, pgdt_core::internal::Wrote::Decode);
            let plaintext = from..from + filled as u64;
            let parcel = DecodedParcel { slot, len: filled };
            self.budget.parcels.file(&self.ahead.parcels, plaintext, opens, parcel);
        }
        decoded?;
        if ended { self.hand_over(pass) } else { Ok(()) }
    }

    /// A parcel was `filed`, or what stopped it is kept for each read that comes to
    /// it, past what was decoded before: every one waiting looks again.
    pub(super) fn filed_or_refused(&self, filed: Result<()>) {
        if let Err(refused) = filed {
            self.ahead.driver().refuse(refused);
        }
        self.ahead.moves();
    }

    /// Send the driver where it rests and has room to file, as its feed's is started
    /// ([`Shared::starts`]).
    fn run_ahead(self: &Arc<Self>, runtime: Option<&Handle>) {
        let Some(runtime) = runtime else { return };
        let run = self.ahead.driver().run;
        if run == Run::Rests && self.files_on() && self.sends() {
            (self.starts)(self, runtime);
        }
    }

    /// How a pulled pass's driver is started ([`Shared::starts`]): on the kept thread.
    pub(super) fn start_kept(shared: &Arc<Self>, runtime: &Handle) {
        let Some(stream) = shared.feed.pulled() else { unreachable!("a pulled pass's alone") };
        let (stream, on) = (Arc::clone(stream), runtime.clone());
        let driving = Driving(Arc::clone(shared));
        let _entered = runtime.enter();
        shared.kept.start(move || driving.drive(&stream, &on));
    }

    /// Say the driver is sent, for the caller to send, unless it is out or was
    /// stopped: whether it is to be.
    pub(super) fn sends(&self) -> bool {
        let mut driver = self.ahead.driver();
        let sends = driver.run == Run::Rests && !driver.stopped();
        if sends {
            driver.run = Run::Sent;
        }
        sends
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
    pub(super) fn files_on(&self) -> bool {
        self.done.get().is_none()
            && self.budget.parcels.has_room_for(&self.ahead.parcels, self.slots())
            && self.runs_ahead().is_some()
    }

    /// The fold over what it decodes has come to `through`, or has ended: told to
    /// the parcels it filed, and the pass goes on where that leaves it room.
    pub(super) fn folded(self: &Arc<Self>, through: Option<u64>) {
        self.budget.parcels.folded(&self.ahead.parcels, through);
        self.ahead.in_hand.folded(through);
        self.run_ahead(Handle::try_current().ok().as_ref());
    }

    /// **How many tasks run ahead of a frontier that itself runs ahead of its
    /// readers**, or `None` where it is to stay in its reader's read: no reader
    /// gathers or checks what it scans, no thread is left beside those that do
    /// for each pass running, or the run's budget does not hold the pass, its
    /// parcels ahead and its readers.
    ///
    /// **What that holds is the formula the run was carved by**
    /// ([`Shared::open_memory`]), over this pass's share of the budget among the
    /// passes running: so a pass runs ahead from two workers, wherever the
    /// allowance held the second. A fetched one's are two only where a count was
    /// stated ("D2").
    ///
    /// **This is the most tasks it may run**, those the bill holds beside its
    /// readers: how many do at each moment is what the readers scanning then leave
    /// of the count ([`Shared::divided`]).
    pub(crate) fn runs_ahead(&self) -> Option<usize> {
        let bill = self.recorded();
        if !self.holdings.decodes_ahead(bill, self.holdings.passes().max(1)) {
            return None;
        }
        Some(self.afforded(bill).saturating_sub(2).min(self.reaches_ahead()))
    }

    /// **How many threads the readers scanning and the tasks have between them**,
    /// the frontiers' own, one for each pass running, taken off what the runs
    /// afford (`docs/design/decisions.md`, "D346").
    pub(super) fn divided(&self) -> usize {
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
    /// behind the frontier each beginning the one decode there again, saying what
    /// alone keeps the pass from it, its rows only passed or the budget
    /// ([`Partitioning::held_back`]).
    ///
    /// **What its readers cost is what the run was carved by**
    /// ([`Shared::open_memory`]), the pass a worker of the count it is solved for.
    pub(super) fn open_partitions(
        self: &Arc<Self>,
        range: std::ops::Range<u64>,
        chunk: usize,
    ) -> Partitioning {
        if self.runs_ahead().is_none() {
            self.ahead.in_hand.let_go();
            let one = Partitioning::single(0).costing(self.open_memory(chunk, RowWork::Replayed));
            let held = self.holdings.held_back(self.recorded(), self.holdings.passes().max(1));
            let held = held.map(|held| match held {
                HeldBack::Budget(_) => HeldBack::Budget(self.open_memory(chunk, RowWork::Recorded)),
                HeldBack::RowsPassed => held,
            });
            return one.held_back_by(held);
        }
        let starts = self.ahead.parcels.starts_inside(&range);
        let pallets = starts.iter().filter(|(_, opens)| *opens).map(|(start, _)| *start);
        let memory = self.open_memory(chunk, RowWork::Recorded);
        self.ahead.in_hand.begins(range.start);
        let cuts = Cuts { pass: Arc::clone(self), runtime: Handle::try_current().ok() };
        Partitioning::at(pallets.collect(), 0)
            .costing(memory)
            .retaining(RetainedUnit::Partition)
            .reading(PartitionRead::Whole { starts: starts.iter().map(|(at, _)| *at).collect() })
            .placed_by(Placing::of(Arc::new(cuts)))
    }
}

/// A pass answering where its stream is cut as it decodes it ([`Placing`]).
struct Cuts<C: PassCodec> {
    pass: Arc<Shared<C>>,
    runtime: Option<Handle>,
}

impl<C: PassCodec> Places for Cuts<C> {
    /// **The parcels are read before the pass's end is**, one filed between the
    /// two being answered at the next ask.
    fn piece_end(&self, start: u64) -> Placed {
        let Self { pass, runtime } = self;
        let placed = || pass.ahead.parcels.piece_end(start).map(Placed::At);
        if let Some(placed) = placed() {
            return placed;
        }
        pass.run_ahead(runtime.as_ref());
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

/// One job of a pass's driver, or its task, resting as it is dropped, run or not.
pub(super) struct Driving<C: PassCodec>(pub(super) Arc<Shared<C>>);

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
