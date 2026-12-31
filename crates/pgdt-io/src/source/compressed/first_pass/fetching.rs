//! **A pass over a fetched stream**: its reads, its decode ahead of them and the
//! decode behind its frontier left, each a stretch stepped on a blocking thread
//! and fed on the runtime, one download's pieces to the frontier and its tasks
//! (`download.rs`; `docs/design/decisions.md`, "D15", "D295").
//!
//! **The decode ahead is a task and no kept thread**: a thread held between two
//! steps would wait on the network, and one stepping them all is the runtime's to
//! give at each ("D15", "D126"). So a read waits for a parcel by awaiting it, and
//! files none itself: a read dropped there leaves the parcel to the driver, whose
//! text would else be decoded and lost with it.

use std::sync::Arc;

use bytes::Bytes;
use tokio::runtime::Handle;

use pgdt_core::{Error, Result};

use super::ahead::{Driving, Joined, Next};
use super::codec::{Lift, PassCodec};
use super::filing::Run;
use super::pass::Route;
use super::shared::{Feed, Shared, delegated, locked};
use super::stretch::{Doing, Job, Stretch, Wants};
use crate::source::ByteRangeSource;
use crate::source::compressed::INPUT_CHUNK;

impl<C: PassCodec> Shared<C> {
    /// Up to `len` bytes at `offset` of a fetched stream, all of them where
    /// `strict`: what [`Shared::read_pulled`] answers of a pulled one.
    pub(super) async fn read_fetched(
        self: &Arc<Self>,
        raw: &Arc<dyn ByteRangeSource>,
        offset: u64,
        len: usize,
        strict: bool,
    ) -> Result<Bytes> {
        let runtime = Handle::current();
        self.begins(offset.saturating_add(len as u64), Some(&runtime));
        let mut read = Joined::of(offset, len);
        loop {
            match self.next_of(&mut read, Some(&runtime))? {
                Next::Read(bytes) => return Ok(bytes),
                Next::Unfiled => {
                    let (at, _) = read.left();
                    if !self.filed_for(at, &runtime).await? {
                        read.unfiled = Some(at);
                    }
                }
                Next::InStep => {
                    let (at, left) = read.left();
                    let rest = self.fetch_here(raw, at, left, strict).await?;
                    return Ok(self.joined(read, rest));
                }
            }
        }
    }

    /// Await the parcel beginning at `at`, past every one filed, where the pass
    /// runs ahead: `true` where the read is to look again, and `false` where it is
    /// to decode for itself; what stopped the frontier is the error of each read to
    /// come to it.
    ///
    /// **A driver come to rest short of it is not sent twice**: the read then
    /// decodes for itself and meets what the driver met, a cancellation, which is
    /// no failure of the stream and is kept for nobody.
    async fn filed_for(self: &Arc<Self>, at: u64, runtime: &Handle) -> Result<bool> {
        let there = || self.done.get().is_some() || at < self.ahead.parcels.end();
        let mut sent = false;
        loop {
            // Heard of from here on, whatever is filed as it is looked at.
            let mut moved = std::pin::pin!(self.ahead.placed.notified());
            moved.as_mut().enable();
            if there() {
                return Ok(true);
            }
            let resting = {
                let driver = self.ahead.driver();
                if let Some(refused) = driver.refusal() {
                    return Err(refused);
                }
                driver.run == Run::Rests
            };
            if resting {
                if sent || self.runs_ahead().is_none() {
                    return Ok(false);
                }
                {
                    let _turn = self.turn.lock().await;
                    if there() {
                        return Ok(true);
                    }
                    let stands = self.lock().frontier_position()?;
                    if stands != at {
                        // As a pulled stream's is (`Shared::file_for`).
                        if stands < at {
                            self.budget.parcels.gone_by(&self.ahead.parcels);
                        }
                        return Ok(false);
                    }
                }
                sent = self.sends();
                if !sent {
                    continue;
                }
                self.spawn_ahead(runtime, true);
            }
            moved.await;
        }
    }

    /// How a fetched pass's driver is started ([`Shared::starts`]).
    pub(super) fn start_fetching(shared: &Arc<Self>, runtime: &Handle) {
        shared.spawn_ahead(runtime, false);
    }

    /// Run the driver as a task of `runtime`, sent already ([`Shared::sends`]):
    /// where a read `waits` for it, it files a parcel first whatever room there is.
    fn spawn_ahead(self: &Arc<Self>, runtime: &Handle, waits: bool) {
        let Feed::Fetched(raw) = &self.feed else { unreachable!("a fetched pass's alone") };
        let driving = Driving(Arc::clone(self));
        let task = runtime.spawn(driving.drive_fetched(Arc::clone(raw.source()), waits));
        self.ahead.runs_as(task.abort_handle());
    }

    /// Up to `len` bytes at `offset`, all of them where `strict`, decoded in step
    /// with this read, one at a time: the indexed source's once the pass has handed
    /// over, the pass's until then, handing over where the frontier meets the end.
    async fn fetch_here(
        &self,
        raw: &Arc<dyn ByteRangeSource>,
        offset: u64,
        len: usize,
        strict: bool,
    ) -> Result<Bytes> {
        self.ahead.in_hand.let_go();
        let turn = self.turn.lock().await;
        if let Some(done) = self.done.get() {
            drop(turn);
            return delegated(done, offset, len, strict).await;
        }
        let forward = offset >= self.lock().stands();
        // On the runtime's own task, so without a wait ("D5").
        let out = self.budget.pool.obtain_now(len);
        let doing = Doing::of(Job::Read { offset, len }, Some(out));
        let lift = self.lift(self.ahead_tasks(), None, &Handle::current());
        let (read, decoded) = self.fetch(raw, lift, doing).await?;
        decoded?;
        self.read_in_step(&self.lock(), read, (offset, len), forward, strict)
    }

    /// Leave the decode behind the frontier, decoding it to where the check it
    /// owes is compared.
    pub(super) async fn leave_fetched(&self, raw: &Arc<dyn ByteRangeSource>) -> Result<()> {
        let _turn = self.turn.lock().await;
        let lift = self.lift(0, None, &Handle::current());
        self.fetch(raw, lift, Doing::of(Job::Leave, None)).await?.1
    }

    /// `stretch` stepped to its end, its decode fed bytes fetched through the
    /// transport and `lift`'s tasks run ahead of the frontier, back on the runtime
    /// for each fetch and each wait for a task ahead: the frontier's out of the
    /// download its tasks read, a read behind it straight from `raw`, the
    /// download holding nothing it has passed. What it came to is handed back
    /// beside what stopped it; under the caller's turn.
    async fn fetch<S: Stretch<C>>(
        &self,
        raw: &Arc<dyn ByteRangeSource>,
        lift: Lift,
        mut stretch: S,
    ) -> Result<(S, Result<()>)> {
        let lift = Arc::new(lift);
        let mut fetched: Option<(Route, u64, Bytes)> = None;
        loop {
            let (inner, lift, given) = (Arc::clone(&self.inner), Arc::clone(&lift), fetched.take());
            let stepped = tokio::task::spawn_blocking(move || {
                let mut pass = locked(&inner);
                pass.lift(&lift);
                if let Some((route, at, bytes)) = given {
                    pass.supply(route, at, &bytes);
                }
                let wants = stretch.step(&mut pass, &mut |_| ());
                (stretch, wants)
            });
            let (back, wants) = stepped.await.map_err(Error::join)?;
            stretch = back;
            let read = match wants {
                Err(stopped) => return Ok((stretch, Err(stopped))),
                Ok(Wants::Nothing) => return Ok((stretch, Ok(()))),
                Ok(Wants::Landing) => {
                    self.landed.notified().await;
                    continue;
                }
                Ok(Wants::Bytes(route, at)) => {
                    let bytes = match route {
                        Route::Frontier => self.download().read_frontier(at).await,
                        Route::Behind => {
                            let left = self.download().stored_size().saturating_sub(at);
                            raw.read_range(at, INPUT_CHUNK.min(left) as usize).await
                        }
                    };
                    bytes.map(|bytes| (route, at, bytes))
                }
            };
            match read {
                Ok(read) => fetched = Some(read),
                Err(stopped) => return Ok((stretch, Err(stopped))),
            }
        }
    }

    /// Decode the parcel beginning where the frontier stands, `tasks` ahead of it,
    /// and file it, handing over where the stream ends: what stops it is kept for
    /// each read that comes to it, but a cancellation, which is the run's. Whether
    /// the driver is to go on.
    async fn fetch_next(
        self: &Arc<Self>,
        raw: &Arc<dyn ByteRangeSource>,
        tasks: usize,
        runtime: &Handle,
    ) -> bool {
        let decoded = async {
            let filling = self.filling(&self.lock())?;
            let lift = self.lift(tasks, Some(self.divided()), runtime);
            let (filling, decoded) = self.fetch(raw, lift, filling).await?;
            // Off the runtime, an index handed over being as long as the file.
            let shared = Arc::clone(self);
            let filed = move || shared.file(&shared.lock(), filling, decoded);
            tokio::task::spawn_blocking(filed).await.map_err(Error::join)?
        };
        match decoded.await {
            Err(Error::ScanCancelled { .. }) => {
                self.ahead.moves();
                false
            }
            filed => {
                self.filed_or_refused(filed);
                true
            }
        }
    }
}

impl<C: PassCodec> Driving<C> {
    /// [`Driving::drive`] over a fetched stream ([`Shared::spawn_ahead`]).
    async fn drive_fetched(self, raw: Arc<dyn ByteRangeSource>, mut waits: bool) {
        let Self(shared) = &self;
        let runtime = Handle::current();
        while std::mem::take(&mut waits) || shared.files_on() {
            {
                let mut driver = shared.ahead.driver();
                if driver.stopped() {
                    return;
                }
                driver.run = Run::Files;
            }
            let _turn = shared.turn.lock().await;
            let Some(tasks) = shared.runs_ahead() else { return };
            if shared.done.get().is_some() || !shared.fetch_next(&raw, tasks, &runtime).await {
                return;
            }
        }
    }
}
