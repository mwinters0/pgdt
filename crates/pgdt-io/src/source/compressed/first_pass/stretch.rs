//! **One stretch of a pass's decoding, stepped under its lock**: a read
//! answered, a parcel decoded to be filed, or the decode behind the frontier
//! left, going on until it is done or its decode wants feeding. Where the bytes
//! come from is the feed's: pulled on the thread stepping it (`shared.rs`), or
//! fetched between two steps (`fetching.rs`).

use std::sync::Arc;

use pgdt_core::Result;

use super::codec::PassCodec;
use super::pass::{Pass, Route, Served};
use crate::source::pool::{BufferPool, PooledBuffer};

/// What a stretch wants before its next step.
pub(super) enum Wants {
    /// Nothing: it is done.
    Nothing,
    /// The compressed bytes from this offset on, for the decode named.
    Bytes(Route, u64),
    /// A task ahead of the frontier to land, as a fetched feed's alone does: a
    /// pulled frontier waits where it stands.
    Landing,
}

/// A stretch of a pass's decoding.
pub(super) trait Stretch<C: PassCodec>: Send + 'static {
    /// Decode on, fed what the last step wanted, `parcel` told where in the
    /// stream a decode of each parcel the frontier begins may read from.
    fn step(&mut self, pass: &mut Pass<C>, parcel: &mut dyn FnMut(u64)) -> Result<Wants>;
}

/// What a run over the pass does: answer a read, or leave the decode behind
/// the frontier.
#[derive(Clone, Copy)]
pub(super) enum Job {
    Read { offset: u64, len: usize },
    Leave,
}

impl Job {
    /// The buffer a read is answered in, taken as the pool's loops may wait for
    /// one.
    pub(super) fn obtain(self, pool: &Arc<BufferPool>) -> Option<PooledBuffer> {
        match self {
            Job::Read { len, .. } => Some(pool.obtain(len)),
            Job::Leave => None,
        }
    }

    /// The decode the job is routed to first, and how much of it that decode
    /// serves, or none where there is nothing to do.
    fn route<C: PassCodec>(self, pass: &mut Pass<C>) -> Result<Option<Leg>> {
        Ok(match self {
            Job::Read { offset, len } => {
                let route = pass.route(offset)?;
                let until = match route {
                    Route::Frontier => len,
                    Route::Behind => {
                        let behind = pass.stands().saturating_sub(offset);
                        len.min(usize::try_from(behind).unwrap_or(usize::MAX))
                    }
                };
                Some(Leg { route, until })
            }
            Job::Leave => pass.leave().then_some(Leg { route: Route::Behind, until: 0 }),
        })
    }

    /// The leg serving the rest of a read once `leg` has filled its part:
    /// the frontier's, where the decode behind it stopped where it stands,
    /// refused where it failed there.
    fn onward<C: PassCodec>(self, leg: Leg, pass: &Pass<C>) -> Result<Option<Leg>> {
        match self {
            Job::Read { len, .. } if leg.until < len => {
                pass.frontier_position()?;
                Ok(Some(Leg { route: Route::Frontier, until: len }))
            }
            _ => Ok(None),
        }
    }

    fn offset(self) -> u64 {
        match self {
            Job::Read { offset, .. } => offset,
            Job::Leave => 0,
        }
    }

    /// Where the job's plaintext goes: the read's buffer as far as `leg`
    /// serves it, or nowhere.
    fn buffer(self, out: &mut Option<PooledBuffer>, leg: Leg) -> &mut [u8] {
        match (self, out) {
            (Job::Read { .. }, Some(out)) => &mut out.as_mut()[..leg.until],
            _ => &mut [],
        }
    }
}

/// The decode serving a read, and how far into the read it serves.
///
/// **A read begun behind the frontier and running past it is the decode
/// behind's to where the frontier stands, and the frontier's from there**, so
/// each byte past the frontier is decoded once, where the index is built, and
/// a read meeting the file's end hands over.
#[derive(Clone, Copy)]
struct Leg {
    route: Route,
    /// The read's bytes this leg fills to: the read's length, or where the
    /// frontier stands.
    until: usize,
}

/// **A job over the pass's decodes**, and what it has come to.
pub(super) struct Doing {
    job: Job,
    /// The decode it is served by, once it is routed to one.
    leg: Option<Leg>,
    /// The buffer it fills, a read's.
    pub(super) out: Option<PooledBuffer>,
    /// How many bytes of it are filled.
    pub(super) filled: usize,
    /// Whether the frontier met the file's end for it.
    pub(super) ended: bool,
}

impl Doing {
    /// `job`, a read's to be answered in `out`.
    pub(super) fn of(job: Job, out: Option<PooledBuffer>) -> Self {
        Self { job, leg: None, out, filled: 0, ended: false }
    }
}

impl<C: PassCodec> Stretch<C> for Doing {
    fn step(&mut self, pass: &mut Pass<C>, parcel: &mut dyn FnMut(u64)) -> Result<Wants> {
        let Self { job, leg, out, filled, ended } = self;
        let mut serving = match leg.take() {
            Some(leg) => leg,
            None => match job.route(pass)? {
                Some(leg) => leg,
                None => return Ok(Wants::Nothing),
            },
        };
        loop {
            let buffer = job.buffer(out, serving);
            let served = pass.serve(serving.route, job.offset(), buffer, filled, parcel)?;
            // The last step's thread, which may not be the first's.
            #[cfg(feature = "introspect")]
            heard_filled(out, *filled, &served);
            match served {
                Served::Full => match job.onward(serving, pass)? {
                    Some(next) => serving = next,
                    None => return Ok(Wants::Nothing),
                },
                Served::Ended => {
                    *ended = matches!(serving.route, Route::Frontier);
                    return Ok(Wants::Nothing);
                }
                Served::Needs(at) => {
                    *leg = Some(serving);
                    return Ok(Wants::Bytes(serving.route, at));
                }
                Served::Waits => {
                    *leg = Some(serving);
                    return Ok(Wants::Landing);
                }
                Served::Parcel => unreachable!("a read's leg stops at no parcel"),
            }
        }
    }
}

/// A read's buffer filled to `filled` where `served` answers it, which an
/// instrumented binary hears as a decode on the thread serving it
/// (`pgdt_core::instrument`'s placement).
#[cfg(feature = "introspect")]
fn heard_filled(out: &mut Option<PooledBuffer>, filled: usize, served: &Served) {
    if matches!(served, Served::Full | Served::Ended)
        && let Some(out) = out.as_mut()
    {
        out.wrote(filled, pgdt_core::internal::Wrote::Decode);
    }
}

/// **A parcel decoded to be filed**, from where the frontier stands into a slot
/// of its own, a gzip task's text copied there (`docs/design/decisions.md`,
/// "D347").
pub(super) struct Filling {
    pub(super) slot: PooledBuffer,
    /// The most of the slot it fills.
    len: usize,
    /// What it asks of the pass a step: a read's length, as a pass in step with
    /// its reader takes, so what the decoder call that fails had decoded is lost
    /// with it, and no more.
    step: usize,
    /// Where it begins, and whether that opens a pallet.
    pub(super) from: u64,
    pub(super) opens: bool,
    pub(super) filled: usize,
    /// Whether the frontier met the file's end in it.
    pub(super) ended: bool,
}

impl Filling {
    /// The parcel beginning where `pass`'s frontier stands, into the first `len`
    /// bytes of what `slot` answers, `step` at a time.
    pub(super) fn begun<C: PassCodec>(
        pass: &Pass<C>,
        (len, step): (usize, usize),
        slot: impl FnOnce() -> PooledBuffer,
    ) -> Result<Self> {
        let from = pass.frontier_position()?;
        let (opens, step) = (pass.opens_pallet(from), step.clamp(1, len));
        Ok(Self { slot: slot(), len, step, from, opens, filled: 0, ended: false })
    }
}

impl<C: PassCodec> Stretch<C> for Filling {
    fn step(&mut self, pass: &mut Pass<C>, parcel: &mut dyn FnMut(u64)) -> Result<Wants> {
        loop {
            let out = &mut self.slot.as_mut()[..self.len.min(self.filled + self.step)];
            match pass.serve_parcel(self.from, out, &mut self.filled, parcel)? {
                Served::Full if self.filled < self.len => {}
                Served::Full | Served::Parcel => return Ok(Wants::Nothing),
                Served::Ended => {
                    self.ended = true;
                    return Ok(Wants::Nothing);
                }
                Served::Needs(at) => return Ok(Wants::Bytes(Route::Frontier, at)),
                Served::Waits => return Ok(Wants::Landing),
            }
        }
    }
}
