//! The pass's decodes — the frontier's pass placing checkpoints, one behind
//! it reading what the frontier has passed — and which of them serves a
//! read.
//!
//! **A read behind the frontier is checked as the indexed source's piecewise
//! arm checks a pallet.** Inside a closed pallet, one whose end the frontier has
//! placed, it decodes that pallet alone from its checkpoint, so its bytes are
//! compared against the CRC-32 the pallet recorded, or its members' trailers
//! where it is whole BGZF members, when the decode leaves it —
//! reaching its end, giving way to a decode elsewhere, or as the run's reads
//! complete — whichever provider its window was read through. Inside the open
//! pallet it is a forward decode resumed at the pallet's checkpoint, whose bytes
//! are the frontier's own, from the window the frontier began from, and
//! checked where the frontier's are; it serves only while that pallet is the
//! open one, a read once the frontier has closed it beginning the closed
//! pallet's decode at its checkpoint.

use std::sync::Arc;

use pgdt_core::{Error, Result};

use super::super::super::CompressionIndex;
use super::super::super::WindowProvider;
use super::super::super::first_pass::{CodecPass, Lift, PassWindows, Route, Served};
use super::super::{GZIP, GzipIndex, gzip_error};
use super::ahead::Frontier;
use super::inflating::{Decode, Filled, Inflating, Step};
use crate::source::Extent;
use crate::source::positioned::Positioned;

/// How many plaintext bytes a read skipping forward to its first wanted byte
/// throws away per decoder call: the pass's one scratch buffer, which its
/// charge names.
pub(super) const SKIP_SCRATCH: usize = 64 * 1024;

/// The decodes and what the pass has learnt.
pub(crate) struct Pass {
    /// The compressed file's length, told at the open: what the frontier's
    /// chunks are cut from.
    stored_size: u64,
    /// The decode at the frontier, until it reaches the end or fails.
    pub(super) frontier: Option<Inflating<Frontier>>,
    /// The complete index, once the frontier has reached the end.
    pub(super) ended: Option<pgdt_gzip_seek::Index>,
    /// The index as far as a frontier decode got before it failed, which
    /// nothing continues.
    pub(super) stopped: Option<pgdt_gzip_seek::Index>,
    /// How many checkpoints the frontier's pass holds: the next it places is
    /// this one.
    pub(super) placed: usize,
    /// The index the pass was resumed over, answered until the pass places a
    /// checkpoint of its own: a pass resumed at a member start sets that
    /// checkpoint again with its first step.
    pub(super) resumed_over: Option<pgdt_gzip_seek::Index>,
    /// The decode behind the frontier, kept across reads.
    behind: Option<Inflating<Behind>>,
    /// What follows once the decode behind is left — set where a read it
    /// cannot serve, or the run's reads completing, leaves it, so a closed
    /// pallet it sits inside is decoded to its end and compared first.
    leaving: Option<Leaving>,
    /// Where a skipped read's plaintext is thrown away.
    scratch: Vec<u8>,
    /// Every window the pass has placed, and those of the index it resumed
    /// over.
    windows: Arc<PassWindows>,
}

/// A decode behind the frontier.
enum Behind {
    /// Inside a closed pallet: that pallet alone, decoded from its checkpoint and
    /// compared as it ends.
    Closed(pgdt_gzip_seek::PalletRead),
    /// Inside the open pallet: a forward decode resumed at its checkpoint.
    Open(pgdt_gzip_seek::Forward),
}

/// What the decode behind gives way to once it has been left.
#[derive(Clone, Copy)]
enum Leaving {
    /// A decode begun at this checkpoint.
    For(usize),
    /// None: the run's reads are complete.
    Done,
}

impl Pass {
    /// The pass over a stream of `stored_size` bytes, with `frontier` its
    /// decode, `placed` checkpoints held, the
    /// index it was resumed over, if it was, and its windows kept by
    /// `windows`.
    pub(super) fn new(
        stored_size: u64,
        frontier: Inflating<Frontier>,
        placed: usize,
        resumed_over: Option<pgdt_gzip_seek::Index>,
        windows: Arc<PassWindows>,
    ) -> Pass {
        Pass {
            stored_size,
            frontier: Some(frontier),
            ended: None,
            stopped: None,
            placed,
            resumed_over,
            behind: None,
            leaving: None,
            scratch: vec![0u8; SKIP_SCRATCH],
            windows,
        }
    }

    /// The index as far as the pass has got.
    pub(super) fn index(&self) -> pgdt_gzip_seek::Index {
        let known = self.ended.as_ref().or(self.resumed_over.as_ref()).or(self.stopped.as_ref());
        match (known, &self.frontier) {
            (Some(index), _) => index.clone(),
            (None, Some(frontier)) => frontier.decode.pass.index(),
            (None, None) => unreachable!("a pass that lost its frontier records where it stood"),
        }
    }

    /// `index` with its windows read through the pass's own provider.
    fn gzip_index(&self, index: pgdt_gzip_seek::Index) -> GzipIndex {
        let spend = Some(self.windows.spend(index.is_complete()));
        let windows = Some(Arc::clone(&self.windows) as Arc<dyn WindowProvider>);
        GzipIndex { index, windows, spend }
    }

    fn serve_frontier(
        &mut self,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
    ) -> Result<Served> {
        let stored_size = self.stored_size;
        let Pass { frontier, scratch, placed, resumed_over, ended, stopped, windows, .. } = self;
        let decode = frontier.as_mut().expect("a frontier read has its decode");
        let served = decode.fill(offset, out, filled, stored_size, scratch, |frontier, at| {
            match windows.place(*placed, at, frontier.pass.window())? {
                true => {
                    *placed += 1;
                    *resumed_over = None;
                }
                false => frontier.pass.withdraw(),
            }
            Ok(())
        });
        match served {
            Ok(Filled::Ended) => {
                let decode = frontier.take().expect("the frontier was decoding");
                let before = decode.decode.pass.index();
                match decode.decode.pass.finish() {
                    Ok(index) => {
                        *resumed_over = None;
                        *ended = Some(index);
                        Ok(Served::Ended)
                    }
                    Err(e) => {
                        *stopped = Some(before);
                        Err(gzip_error(e))
                    }
                }
            }
            Ok(Filled::Full) => Ok(Served::Full),
            Ok(Filled::Needs(at)) => Ok(Served::Needs(at)),
            Ok(Filled::Waits) => Ok(Served::Waits),
            Ok(Filled::PalletEnded) => unreachable!("the frontier is a forward pass"),
            Err(e) => {
                let decode = frontier.take().expect("the frontier was decoding");
                *stopped = Some(decode.decode.pass.index());
                Err(e)
            }
        }
    }

    /// A read behind the frontier: the decode it was routed to left first
    /// where it must be, and the next pallet's decode begun wherever a closed
    /// pallet ends inside the read.
    fn serve_behind(&mut self, offset: u64, out: &mut [u8], filled: &mut usize) -> Result<Served> {
        loop {
            if let Some(leaving) = self.leaving {
                if let Some(decode) =
                    self.behind.as_mut().filter(|decode| decode.decode.owes_check())
                {
                    match decode.fill(
                        u64::MAX,
                        &mut [],
                        &mut 0,
                        self.stored_size,
                        &mut self.scratch,
                        |_, _| Ok(()),
                    )? {
                        Filled::PalletEnded => {}
                        Filled::Needs(at) => return Ok(Served::Needs(at)),
                        Filled::Full | Filled::Ended | Filled::Waits => {
                            return Err(Error::Io(std::io::Error::other(
                                "a gzip pallet's decode stopped short of its check",
                            )));
                        }
                    }
                }
                self.leaving = None;
                match leaving {
                    Leaving::For(at) => {
                        self.behind = None;
                        self.behind = Some(self.begin_behind(at)?);
                    }
                    Leaving::Done => {
                        self.behind = None;
                        return Ok(Served::Full);
                    }
                }
            }
            let Pass { stored_size, behind, scratch, .. } = self;
            let decode = behind.as_mut().expect("a read behind has its decode");
            match decode.fill(offset, out, filled, *stored_size, scratch, |_, _| Ok(()))? {
                Filled::Full => return Ok(Served::Full),
                Filled::Needs(at) => return Ok(Served::Needs(at)),
                Filled::Ended => return Ok(Served::Ended),
                Filled::Waits => unreachable!("only the frontier waits for a task"),
                Filled::PalletEnded => {
                    let Behind::Closed(read) = &decode.decode else {
                        unreachable!("only a closed pallet's decode ends at its pallet's end")
                    };
                    let next = read.task().pallet() + 1;
                    pgdt_core::internal::behind_crossed();
                    self.behind = None;
                    self.behind = Some(self.begin_behind(next)?);
                }
            }
        }
    }

    /// A decode behind the frontier begun at checkpoint `at`, its window read
    /// through the pass's provider: the pallet alone where the frontier has
    /// closed it, a forward decode resumed there where it is the open one.
    ///
    /// **Begun with no decode behind held**: its caller drops the one it
    /// leaves first, the pass being charged two decodes, the frontier's and
    /// this one (`Sizing::pass_bytes`).
    fn begin_behind(&self, at: usize) -> Result<Inflating<Behind>> {
        pgdt_core::internal::behind_begun(self.behind.is_some());
        let index = self.index();
        let checkpoints = index.checkpoints();
        let mut window = vec![0u8; checkpoints[at].window_len()];
        if !window.is_empty() {
            self.windows.read_window(at, &mut window)?;
        }
        let decode = match index.pallet(at) {
            Some(task) => Behind::Closed(task.begin(&window).map_err(gzip_error)?),
            None => {
                let parts = checkpoints[..=at].to_vec();
                let closed = index.parcel_starts().partition_point(|s| s.bit < parts[at].bit);
                let prefix = pgdt_gzip_seek::Index::from_parts(
                    index.framing(),
                    index.spacing(),
                    parts,
                    index.parcel_starts()[..closed].to_vec(),
                    index.member_count(),
                    None,
                )
                .map_err(gzip_error)?;
                Behind::Open(pgdt_gzip_seek::Forward::resume(&prefix, &window).map_err(gzip_error)?)
            }
        };
        Ok(Inflating::new(decode))
    }

    fn frontier_input(&mut self) -> &mut Inflating<Frontier> {
        self.frontier.as_mut().expect("a frontier read has its decode")
    }

    fn behind_input(&mut self) -> &mut Inflating<Behind> {
        self.behind.as_mut().expect("a read behind has its decode")
    }

    /// Whether the decode kept behind the frontier, if there is one, is a
    /// closed pallet's.
    #[cfg(test)]
    pub(super) fn behind_is_closed(&self) -> Option<bool> {
        self.behind.as_ref().map(|decode| matches!(decode.decode, Behind::Closed(_)))
    }
}

impl CodecPass for Pass {
    const CODEC: &'static str = GZIP;
    const KEPT: &'static str = "a gzip first pass's frontier";
    #[cfg(any(feature = "http", test))]
    const INPUT_CHUNK: u64 = super::super::INPUT_CHUNK;

    /// Which decode serves a read from `offset`: the frontier at or past it,
    /// a decode behind it otherwise — the one kept from an earlier read where
    /// it can continue there, or one begun at the last checkpoint at or
    /// before `offset` once the kept one has been left. A kept forward decode
    /// is left once the frontier has closed the pallet it stands in, so every
    /// byte a closed pallet hands out is compared.
    ///
    /// A read continuing the kept decode clears any mark to leave it: one
    /// left by a read, or by the run's reads completing, that was dropped or
    /// failed while it fetched for the drain is owed nothing now, and acting
    /// on it would hand this read a later pallet's bytes, or none. The kept
    /// decode's check is still compared when it is next left or reaches its
    /// pallet's end.
    fn route(&mut self, offset: u64) -> Result<Route> {
        if offset >= self.frontier_position()? {
            return Ok(Route::Frontier);
        }
        let index = self.index();
        let checkpoints = index.checkpoints();
        // Behind the frontier, an offset no closed pallet holds is in the open
        // one, which the last checkpoint begins.
        let pallet = index.pallet_at(offset);
        let closed = pallet.is_some();
        let at = pallet.unwrap_or(checkpoints.len() - 1);
        let begins = checkpoints[at].plaintext;
        // Continuing is never dearer than restarting where the kept decode
        // stands between the checkpoint and the offset, and is the same check
        // where the pallet it stands in is what it was begun as.
        if self.behind.as_ref().is_some_and(|decode| {
            let position = decode.decode.position();
            position <= offset && position >= begins && decode.decode.serves_in(closed)
        }) {
            self.leaving = None;
            return Ok(Route::Behind);
        }
        self.leaving = Some(Leaving::For(at));
        Ok(Route::Behind)
    }

    /// The frontier's plaintext offset.
    fn frontier_position(&self) -> Result<u64> {
        match &self.frontier {
            Some(frontier) => Ok(frontier.decode.position()),
            None => Err(Error::Io(std::io::Error::other(
                "an earlier read of this gzip file's first pass failed, and the pass does not \
                 continue past a failure",
            ))),
        }
    }

    /// Whether the decode behind sits inside a closed pallet it has not been
    /// decoded to the end of — the one thing the run's reads completing owes
    /// a check — marking it to be left, to no decode after it, if so.
    fn leave(&mut self) -> bool {
        let owes = self.behind.as_ref().is_some_and(|decode| decode.decode.owes_check());
        self.leaving = owes.then_some(Leaving::Done);
        owes
    }

    /// Decode on into `out` for a read from `offset`, `filled` bytes of it
    /// already there.
    fn serve(
        &mut self,
        route: Route,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
        _parcel: &mut dyn FnMut(u64),
    ) -> Result<Served> {
        match route {
            Route::Frontier => self.serve_frontier(offset, out, filled),
            Route::Behind => {
                let served = self.serve_behind(offset, out, filled);
                if served.is_err() {
                    self.behind = None;
                    self.leaving = None;
                }
                served
            }
        }
    }

    /// The routed decode's input, pulled from `stream` at `at`.
    fn refill(&mut self, route: Route, stream: &dyn Positioned, at: u64) -> Result<()> {
        let stored_size = self.stored_size;
        match route {
            Route::Frontier => self.frontier_input().refill(stream, at, stored_size),
            Route::Behind => self.behind_input().refill(stream, at, stored_size),
        }
    }

    /// The routed decode's input, `bytes` fetched from `at`.
    #[cfg(any(feature = "http", test))]
    fn supply(&mut self, route: Route, at: u64, bytes: &[u8]) {
        match route {
            Route::Frontier => self.frontier_input().supply(at, bytes),
            Route::Behind => self.behind_input().supply(at, bytes),
        }
    }

    /// Let the frontier run tasks ahead of it as `lift` says, where it still
    /// decodes.
    fn lift(&mut self, lift: &Lift) {
        if let Some(frontier) = &mut self.frontier {
            frontier.decode.lift(lift, self.stored_size);
        }
    }

    /// Open at the frontier until it reaches the end, exact from then on, and
    /// open at nothing once the pass has failed.
    fn extent(&self) -> Extent {
        match (&self.ended, &self.frontier) {
            (Some(index), _) => Extent::Exact(index.end().expect("complete").plaintext),
            (None, Some(frontier)) => Extent::Open { at_least: frontier.decode.pass.position() },
            (None, None) => Extent::Open { at_least: 0 },
        }
    }

    fn compression_index(&self) -> CompressionIndex {
        CompressionIndex::Gzip(self.gzip_index(self.index()))
    }

    fn complete(&self) -> Option<(CompressionIndex, u64)> {
        let index = CompressionIndex::Gzip(self.gzip_index(self.ended.clone()?));
        Some((index, self.stored_size))
    }

    fn say_complete(&self, named: &str) {
        let index = self.ended.as_ref().expect("the frontier reached the end");
        let (pallets, members) = (index.pallet_count(), index.member_count());
        tracing::info!(
            source = %named,
            codec = %GZIP,
            pallets,
            members,
            "first pass complete, the index built",
        );
    }
}

impl Behind {
    /// Whether this may go on serving inside a pallet `closed` says the
    /// frontier has or has not closed: a closed pallet's decode always, a
    /// forward decode only inside the open pallet.
    fn serves_in(&self, closed: bool) -> bool {
        matches!(self, Behind::Closed(_)) || !closed
    }

    /// Whether this sits inside a closed pallet not yet decoded to its end:
    /// bytes may have gone out that its check has not compared.
    fn owes_check(&self) -> bool {
        matches!(self, Behind::Closed(read) if !read.is_finished())
    }
}

impl Decode for Behind {
    fn position(&self) -> u64 {
        match self {
            Behind::Closed(read) => read.position(),
            Behind::Open(forward) => forward.position(),
        }
    }

    fn compressed_position(&self) -> u64 {
        match self {
            Behind::Closed(read) => read.compressed_position(),
            Behind::Open(forward) => forward.compressed_position(),
        }
    }

    /// A closed pallet's decode is fed no further than the pallet's own
    /// compressed extent, so its refusal of a pallet running on past where the
    /// index says it ends is about the file, never about bytes over-supplied.
    fn input_end(&self, stored_size: u64) -> u64 {
        match self {
            Behind::Closed(read) => read.task().compressed_range().end,
            Behind::Open(_) => stored_size,
        }
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        match self {
            Behind::Closed(read) => {
                let progress = read.read(input, out).map_err(gzip_error)?;
                let needs_input = progress == pgdt_gzip_seek::Progress::default();
                Ok(Step { progress, checkpoint: None, needs_input, waits: false })
            }
            Behind::Open(forward) => Decode::step(forward, input, out),
        }
    }

    fn pallet_ended(&self) -> bool {
        matches!(self, Behind::Closed(read) if read.is_finished())
    }
}
