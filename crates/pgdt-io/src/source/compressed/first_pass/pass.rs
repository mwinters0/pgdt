//! Every codec's first pass, written once: one forward decode at the frontier
//! placing checkpoints, one behind it reading what the frontier has passed, and
//! which of them serves a read — generic over [`PassCodec`], what each
//! codec's adapter reads of its leaf crate (`docs/design/decisions.md`,
//! "D326").
//!
//! **The frontier is serial**: one decode stepped under the pass's lock, a
//! read at a time inside its reader's read, or a parcel at a time ahead of its
//! readers (`ahead.rs`; `docs/design/decisions.md`, "D295"). A gzip file's alone has tasks run ahead of it, which it hands out
//! and takes back within its own steps ([`ForwardDecode::lift`]): the pass
//! knows of them only that a step may need no input, or stand waiting for one.
//!
//! **A read behind the frontier is checked as the indexed source's piecewise
//! arm checks a pallet.** Inside a closed pallet, one whose end the frontier has
//! placed, it decodes that pallet alone from its checkpoint, so its bytes are
//! compared against each parcel's recorded CRC-32 as the decode passes its end, or
//! its members' trailers where it is whole BGZF members, the rest of the pallet
//! decoded and compared where the decode leaves it short of its end — giving way
//! to a decode elsewhere, or as the run's reads complete — whichever provider its
//! window was read through. Inside the open
//! pallet it is a forward decode resumed at the pallet's checkpoint, whose bytes
//! are the frontier's own, from the window the frontier began from, and
//! checked where the frontier's are; it serves only while that pallet is the
//! open one, a read once the frontier has closed it beginning the closed
//! pallet's decode at its checkpoint.

use std::sync::Arc;

use pgdt_core::{Error, Result, internal::Repeated};

use super::PassWindows;
use super::codec::{Decode, ForwardDecode, Lift, PalletDecode, PassCodec, PassIndex, Step};
use crate::ledger::RunFloor;
use crate::source::Extent;
use crate::source::compressed::{CompressionIndex, WindowProvider};
use crate::source::positioned::Positioned;

mod feeding;

use self::feeding::{Feeding, Filled};

/// How many plaintext bytes a read skipping forward to its first wanted byte
/// throws away per decoder call: the pass's one scratch buffer, which its
/// charge names.
pub(crate) const SKIP_SCRATCH: usize = 64 * 1024;

/// Which decode a read is served by.
#[derive(Clone, Copy)]
pub(crate) enum Route {
    Frontier,
    Behind,
}

/// What a decode step left a read at.
pub(crate) enum Served {
    /// The read's buffer is full.
    Full,
    /// The decode needs the compressed bytes from this offset on.
    Needs(u64),
    /// The decode reached the file's end, the read holding what there was.
    Ended,
    /// The frontier stands at a parcel's start, the read holding the one before
    /// it ([`Pass::serve_parcel`]).
    Parcel,
    /// The frontier stands waiting for a task ahead, whose landing the read
    /// awaits before serving on: a fetched feed's.
    Waits,
}

/// The decodes, what the pass has learnt, and the index they build, its windows
/// stored through the `PassWindows` it holds.
///
/// **Every call is made under the pass's lock**, one read's at a time, so it
/// places its checkpoints in file order whichever thread reads.
pub(crate) struct Pass<C: PassCodec> {
    /// Where the stream ends: told at the open, or `None` until a read of
    /// either decode's input meets it (`docs/design/decisions.md`, "D331").
    end: Option<u64>,
    /// The decode at the frontier, until it reaches the end or fails.
    frontier: Option<Feeding<C::Frontier>>,
    /// The complete index, once the frontier has reached the end.
    ended: Option<C::Index>,
    /// Where a frontier decode failed, which nothing continues.
    stopped: Option<Stopped<C>>,
    /// How many checkpoints the frontier's pass holds: the next it places is
    /// this one.
    placed: usize,
    /// Where in the plaintext the frontier last met a pallet's start, its own
    /// first byte before it has met any.
    opened: Option<u64>,
    /// The decode behind the frontier, kept across reads.
    behind: Option<Feeding<Behind<C>>>,
    /// What follows once the decode behind is left — set where a read it
    /// cannot serve, or the run's reads completing, leaves it, so a closed
    /// pallet it sits inside is decoded to its end and compared first.
    leaving: Option<Leaving>,
    /// Where a skipped read's plaintext is thrown away.
    scratch: Vec<u8>,
    /// Every window the pass has placed, and those of the index it resumed
    /// over.
    windows: Arc<PassWindows>,
    /// The codec, and what its hooks keep.
    codec: C,
}

/// Where a frontier decode failed: the index as far as it got, the plaintext
/// offset it stood at, what lies before which is read as it was, and what each
/// read from there on is refused with.
struct Stopped<C: PassCodec> {
    index: C::Index,
    stood: u64,
    why: Repeated,
}

/// A decode behind the frontier.
enum Behind<C: PassCodec> {
    /// Inside a closed pallet: that pallet alone, decoded from its checkpoint and
    /// compared against each parcel's recorded CRC-32 as it passes its end.
    Closed(C::Read),
    /// Inside the open pallet: a forward decode resumed at its checkpoint.
    Open(C::Forward),
}

/// What the decode behind gives way to once it has been left.
#[derive(Clone, Copy)]
enum Leaving {
    /// A decode begun at this checkpoint.
    For(usize),
    /// None: the run's reads are complete.
    Done,
}

impl<C: PassCodec> Pass<C> {
    /// The pass of `codec` over a stream ending at `end`, `None` where nothing
    /// states it, with `frontier` its decode, `placed` checkpoints held, and
    /// its windows kept by `windows`.
    pub(crate) fn new(
        codec: C,
        end: Option<u64>,
        frontier: C::Frontier,
        placed: usize,
        windows: Arc<PassWindows>,
    ) -> Pass<C> {
        Pass {
            end,
            opened: Some(frontier.position()),
            frontier: Some(Feeding::new(frontier)),
            ended: None,
            stopped: None,
            placed,
            behind: None,
            leaving: None,
            scratch: vec![0u8; SKIP_SCRATCH],
            windows,
            codec,
        }
    }

    /// The index as far as the pass has got.
    fn index(&self) -> C::Index {
        let stopped = self.stopped.as_ref().map(|stopped| &stopped.index);
        match (self.ended.as_ref().or(stopped), &self.frontier) {
            (Some(index), _) => index.clone(),
            (None, Some(frontier)) => frontier.decode.index(),
            (None, None) => unreachable!("a pass that lost its frontier records where it stood"),
        }
    }

    /// `index` with its windows read through the pass's own provider.
    fn wrapped(&self, index: C::Index) -> CompressionIndex {
        let spend = self.windows.spend(index.is_complete());
        let windows = Arc::clone(&self.windows) as Arc<dyn WindowProvider>;
        C::compression_index(index, windows, spend)
    }

    /// The frontier's decode on into `out`, no further than the next parcel's
    /// start where `one`.
    fn serve_frontier(
        &mut self,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
        parcel: &mut dyn FnMut(u64),
        one: bool,
    ) -> Result<Served> {
        let Pass { end, frontier, scratch, placed, ended, stopped, windows, codec, opened, .. } =
            self;
        let decode = frontier.as_mut().expect("a frontier read has its decode");
        let served = decode.fill::<C>(offset, out, filled, *end, scratch, |forward, step| {
            if let Some(at) = step.checkpoint {
                match windows.place(*placed, at, forward.window()) {
                    Ok(true) => {
                        *placed += 1;
                        *opened = Some(forward.position());
                    }
                    Ok(false) => forward.withdraw(),
                    // Its window is kept nowhere, so the index the pass stops
                    // at holds no checkpoint nothing can begin at.
                    Err(e) => {
                        forward.withdraw();
                        return Err(e);
                    }
                }
            }
            step.parcel.into_iter().for_each(&mut *parcel);
            Ok(one)
        });
        codec.heard(&decode.decode);
        match served {
            Ok(Filled::Ended) => {
                let decode = frontier.take().expect("the frontier was decoding");
                let (before, stood) = (decode.decode.index(), decode.decode.position());
                match decode.decode.finish() {
                    Ok(index) => {
                        *ended = Some(index);
                        Ok(Served::Ended)
                    }
                    Err(e) => {
                        let why = Repeated::of(e);
                        let refused = why.again();
                        *stopped = Some(Stopped { index: before, stood, why });
                        Err(refused)
                    }
                }
            }
            Ok(Filled::Full) => Ok(Served::Full),
            Ok(Filled::Needs(at)) => Ok(Served::Needs(at)),
            Ok(Filled::Waits) => Ok(Served::Waits),
            Ok(Filled::Parcel) => Ok(Served::Parcel),
            Ok(Filled::PalletEnded) => unreachable!("the frontier is a forward pass"),
            Err(e) => {
                let decode = frontier.take().expect("the frontier was decoding");
                let stood = decode.decode.position();
                let why = Repeated::of(self.codec.refused(e, stood));
                let refused = why.again();
                self.stopped = Some(Stopped { index: decode.decode.index(), stood, why });
                Err(refused)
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
                    match decode.fill::<C>(
                        u64::MAX,
                        &mut [],
                        &mut 0,
                        self.end,
                        &mut self.scratch,
                        |_, _| Ok(false),
                    )? {
                        Filled::PalletEnded => {}
                        Filled::Needs(at) => return Ok(Served::Needs(at)),
                        Filled::Full | Filled::Ended | Filled::Waits | Filled::Parcel => {
                            return Err(Error::Io(std::io::Error::other(format!(
                                "{} pallet's decode stopped short of its check",
                                C::A_CODEC
                            ))));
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
            let Pass { end, behind, scratch, .. } = self;
            let decode = behind.as_mut().expect("a read behind has its decode");
            match decode.fill::<C>(offset, out, filled, *end, scratch, |_, _| Ok(false))? {
                Filled::Full => return Ok(Served::Full),
                Filled::Needs(at) => return Ok(Served::Needs(at)),
                Filled::Ended => return Ok(Served::Ended),
                Filled::Waits | Filled::Parcel => {
                    unreachable!("only the frontier waits for a task or stops at a parcel")
                }
                Filled::PalletEnded => {
                    let Behind::Closed(read) = &decode.decode else {
                        unreachable!("only a closed pallet's decode ends at its pallet's end")
                    };
                    let next = read.pallet() + 1;
                    pgdt_core::internal::behind_crossed();
                    self.behind = None;
                    self.behind = Some(self.begin_behind(next)?);
                }
            }
        }
    }

    /// A decode behind the frontier begun at checkpoint `at`, its window read
    /// through the pass's provider: the pallet alone where the frontier has
    /// closed it, a forward decode resumed there where it is the open one —
    /// the index's last checkpoint, so the index as far as the pass has got
    /// is the one it resumes over.
    ///
    /// **Begun with no decode behind held**: its caller drops the one it
    /// leaves first, the pass being charged two decodes, the frontier's and
    /// this one (`Sizing::pass_bytes`).
    fn begin_behind(&self, at: usize) -> Result<Feeding<Behind<C>>> {
        pgdt_core::internal::behind_begun(self.behind.is_some());
        let index = self.index();
        let mut window = vec![0u8; index.mark(at).window_len];
        if !window.is_empty() {
            self.windows.read_window(at, &mut window)?;
        }
        let decode = match C::begin(&index, at, &window) {
            Some(read) => Behind::Closed(read?),
            None => {
                let mut forward = C::resume(&index, &window)?;
                forward.limit_window(self.codec.window_ceiling());
                Behind::Open(forward)
            }
        };
        Ok(Feeding::new(decode))
    }

    fn frontier_input(&mut self) -> &mut Feeding<C::Frontier> {
        self.frontier.as_mut().expect("a frontier read has its decode")
    }

    fn behind_input(&mut self) -> &mut Feeding<Behind<C>> {
        self.behind.as_mut().expect("a read behind has its decode")
    }

    /// The decode at the frontier, until it reaches the end or fails.
    #[cfg(test)]
    pub(crate) fn frontier(&mut self) -> Option<&mut C::Frontier> {
        self.frontier.as_mut().map(|frontier| &mut frontier.decode)
    }

    /// Whether the decode kept behind the frontier, if there is one, is a
    /// closed pallet's.
    #[cfg(test)]
    pub(crate) fn behind_is_closed(&self) -> Option<bool> {
        self.behind.as_ref().map(|decode| matches!(decode.decode, Behind::Closed(_)))
    }
}

/// What the shell asks of the pass.
impl<C: PassCodec> Pass<C> {
    /// Which decode serves a read from `offset`: the frontier at or past it,
    /// a decode behind it otherwise — the one kept from an earlier read where
    /// it can continue there, or one begun at the last checkpoint at or
    /// before `offset` once the kept one has been left. A kept forward decode
    /// is left once the frontier has closed the pallet it stands in, so every
    /// byte a closed pallet hands out is compared against its parcel's
    /// recorded CRC-32.
    ///
    /// A read continuing the kept decode clears any mark to leave it: one
    /// left by a read, or by the run's reads completing, that was dropped or
    /// failed while it fetched for the drain is owed nothing now. The kept
    /// decode's check is still compared when it is next left or reaches its
    /// pallet's end.
    pub(super) fn route(&mut self, offset: u64) -> Result<Route> {
        if offset >= self.stands() {
            // Refused where it has failed.
            return self.frontier_position().map(|_| Route::Frontier);
        }
        let index = self.index();
        // Behind the frontier, an offset no closed pallet holds is in the open
        // one, which the last checkpoint begins.
        let pallet = index.pallet_at(offset);
        let closed = pallet.is_some();
        let at = pallet.unwrap_or(index.checkpoint_count() - 1);
        let begins = index.mark(at).plaintext;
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

    /// The frontier's plaintext offset, where a read the decode behind it
    /// serves gives way to it, or where it failed.
    pub(super) fn stands(&self) -> u64 {
        let stopped = self.stopped.as_ref().map(|stopped| stopped.stood);
        let frontier = self.frontier.as_ref().map(|frontier| frontier.decode.position());
        // Once ended every read is the indexed source's.
        frontier.or(stopped).unwrap_or(u64::MAX)
    }

    /// The frontier's plaintext offset, refused once the frontier has failed with
    /// what failed it, or with its index handed to nothing.
    pub(super) fn frontier_position(&self) -> Result<u64> {
        match (&self.frontier, &self.stopped) {
            (Some(frontier), _) => Ok(frontier.decode.position()),
            (None, Some(stopped)) => Err(stopped.why.again()),
            // Its end met and its hand-over failed, which its reader was told.
            (None, None) => Err(Error::Io(std::io::Error::other(format!(
                "the index an earlier read of this {} file's first pass built is not read by",
                C::CODEC
            )))),
        }
    }

    /// Whether the decode behind sits inside a closed pallet it has not been
    /// decoded to the end of — the one thing the run's reads completing owes
    /// a check — marking it to be left, to no decode after it, if so.
    pub(super) fn leave(&mut self) -> bool {
        let owes = self.behind.as_ref().is_some_and(|decode| decode.decode.owes_check());
        self.leaving = owes.then_some(Leaving::Done);
        owes
    }

    /// Decode on along `route` into `out` for a read from `offset`, `filled`
    /// bytes of it already there, `parcel` told where in the stream a decode
    /// of each parcel the frontier begins may read from.
    pub(super) fn serve(
        &mut self,
        route: Route,
        offset: u64,
        out: &mut [u8],
        filled: &mut usize,
        parcel: &mut dyn FnMut(u64),
    ) -> Result<Served> {
        match route {
            Route::Frontier => self.serve_frontier(offset, out, filled, parcel, false),
            Route::Behind => {
                let served = self.serve_behind(offset, out, filled);
                served.map_err(|e| {
                    let reached = self.behind.take().map(|behind| behind.decode.position());
                    self.leaving = None;
                    self.codec.refused(e, reached.unwrap_or(offset))
                })
            }
        }
    }

    /// Decode the frontier on into `out`, `filled` bytes there already, from
    /// `from`, where it stood as the first of them was decoded, to where the next
    /// parcel starts, or as [`Self::serve`] does where `out` is full or the
    /// stream ends first.
    pub(super) fn serve_parcel(
        &mut self,
        from: u64,
        out: &mut [u8],
        filled: &mut usize,
        parcel: &mut dyn FnMut(u64),
    ) -> Result<Served> {
        self.serve_frontier(from, out, filled, parcel, true)
    }

    /// Whether plaintext offset `at`, where the frontier stands, begins a pallet,
    /// its checkpoint kept.
    pub(super) fn opens_pallet(&self, at: u64) -> bool {
        self.opened == Some(at)
    }

    /// How far apart the parcels of the index it builds begin.
    pub(super) fn parcel_spacing(&self) -> u64 {
        self.index().parcel_spacing()
    }

    /// The routed decode's input, pulled from `stream` at `at`: short only
    /// where the stream ends, which is refused where its length was told and
    /// where its end is met otherwise (`docs/design/decisions.md`, "D331").
    pub(super) fn refill(&mut self, route: Route, stream: &dyn Positioned, at: u64) -> Result<()> {
        let mut end = self.end;
        let refilled = match route {
            Route::Frontier => self.frontier_input().refill::<C>(stream, at, &mut end),
            Route::Behind => self.behind_input().refill::<C>(stream, at, &mut end),
        };
        self.end = end;
        refilled
    }

    /// The routed decode's input, `bytes` fetched from `at`.
    #[cfg(any(feature = "http", test))]
    pub(super) fn supply(&mut self, route: Route, at: u64, bytes: &[u8]) {
        match route {
            Route::Frontier => self.frontier_input().supply(at, bytes),
            Route::Behind => self.behind_input().supply(at, bytes),
        }
    }

    /// Hear the floor of the run about to read
    /// ([`ByteRangeSource::hint_floor`](crate::ByteRangeSource::hint_floor)):
    /// the codec hears it, and the forward decodes are held to what it admits: the frontier, and a decode behind it resumed in the open
    /// pallet ([`PassCodec::window_ceiling`]).
    pub(super) fn bound(&mut self, floor: Option<RunFloor>) {
        self.codec.bound(floor);
        let widest = self.codec.window_ceiling();
        if let Some(frontier) = &mut self.frontier {
            frontier.decode.limit_window(widest);
        }
        if let Some(Feeding { decode: Behind::Open(forward), .. }) = &mut self.behind {
            forward.limit_window(widest);
        }
    }

    /// Let the frontier run tasks ahead of it as `lift` says, where it still
    /// decodes, and size a fetched download's room to them.
    pub(super) fn lift(&mut self, lift: &Lift) {
        if let Some(frontier) = &mut self.frontier {
            frontier.decode.lift(lift);
        }
    }

    /// Open at the frontier until it reaches the end, or where it failed, and
    /// exact once it has.
    pub(super) fn extent(&self) -> Extent {
        match &self.ended {
            Some(index) => Extent::Exact(index.plaintext_end().expect("complete")),
            None => Extent::Open { at_least: self.stands() },
        }
    }

    /// The index as far as the pass has got — its last pallet open until the
    /// end — its windows read through the pass's own provider: what a save
    /// persists and a later pass resumes from
    /// ([`OpenedDump::compression_index`](crate::OpenedDump::compression_index)).
    /// Every window it names is kept, a pass its window store stopped included.
    pub(super) fn compression_index(&self) -> CompressionIndex {
        self.wrapped(self.index())
    }

    /// The complete index and where the stream ended, once the frontier has
    /// reached the end.
    pub(super) fn complete(&self) -> Option<(CompressionIndex, u64)> {
        self.ended.clone().zip(self.end).map(|(index, end)| (self.wrapped(index), end))
    }

    /// Say the pass has completed, naming the file `named`, and what its
    /// complete index holds.
    pub(super) fn say_complete(&self, named: &str) {
        let index = self.ended.as_ref().expect("the frontier reached the end");
        C::say_complete(index, named);
    }
}

impl<C: PassCodec> Behind<C> {
    /// Whether this may go on serving inside a pallet `closed` says the
    /// frontier has or has not closed: a closed pallet's decode always, a
    /// forward decode only inside the open pallet.
    fn serves_in(&self, closed: bool) -> bool {
        matches!(self, Behind::Closed(_)) || !closed
    }

    /// Whether this sits inside a closed pallet not yet decoded to its end:
    /// bytes may have gone out that its check has not compared.
    fn owes_check(&self) -> bool {
        matches!(self, Behind::Closed(read) if !read.pallet_ended())
    }
}

impl<C: PassCodec> Decode for Behind<C> {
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
    fn input_end(&self) -> Option<u64> {
        match self {
            Behind::Closed(read) => read.input_end(),
            Behind::Open(forward) => forward.input_end(),
        }
    }

    fn step(&mut self, input: &[u8], out: &mut [u8]) -> Result<Step> {
        match self {
            Behind::Closed(read) => read.step(input, out),
            Behind::Open(forward) => forward.step(input, out),
        }
    }

    fn pallet_ended(&self) -> bool {
        matches!(self, Behind::Closed(read) if read.pallet_ended())
    }
}
