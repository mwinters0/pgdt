//! The parallel first pass: [`Forward`](crate::Forward)'s pass, with reaches of
//! the file ahead of it decoded on the caller's threads. It reads gzip's
//! framing alone: what a speculation searches for and stops at is a member's.
//!
//! **Its frontier is a forward pass**, handing out plaintext and checkpoints in
//! file order, exactly as [`Forward`](crate::Forward) does. Beside it, the
//! caller takes [`ReachTask`]s, runs each wherever it likes, and hands each
//! result back. A **speculation** guesses where its reach — the file's
//! compressed bytes from `k` reach lengths in to `k + 1` — begins and stops,
//! and the history at its stop, still marked, or in a BGZF file reads all
//! three off its members' headers, a guess a bound cut being
//! continued by a speculation from its stop; resolving those histories in
//! order from a place the frontier stands at gives each reach ahead a window,
//! and a **decode** decodes the reach through the engine from its start with
//! it (`chain.rs`). At each block boundary or member start its own decode
//! comes to, and at each taken decode's stop, the frontier looks for a decode
//! beginning exactly there and begun with the very
//! history the frontier holds there; finding one whose every member trailer
//! matches, it hands out that decode's plaintext and stands where it stopped.
//! Wherever none does, it decodes on itself (`docs/design/decisions.md`,
//! "D117") — and through any static block a checkpoint may be owed inside,
//! a decode it takes being cut at that block's start.
//!
//! **So every byte handed out is the engine's, and the index is the serial
//! pass's at every worker count.** A decode is taken only where its start and
//! window are those the engine's decode of everything before it ends with —
//! by induction from the file's start, whoever decoded each piece — so a guess
//! changes only who decoded the bytes, never what they are. Both kinds of
//! decode report the same events at the same bits and plaintext offsets — but
//! the symbol a static block is walked to, which only the frontier's decode
//! sets a mark for, a reach being cut where one may be owed, and the blocks
//! inside a BGZF member, where none is owed, which a reach's decode does not
//! report where it read the member's header, but for its stop — and one placement rule turns them into checkpoints
//! (`placement.rs`). A guess
//! that was wrong, or a decode a window the frontier holds contradicts,
//! leaves the frontier to decode those bytes itself, so a pass handing out no
//! task is the serial pass.
//!
//! **The frontier waits only for a decode, never for a speculation**: standing
//! where a decode handed out begins, it waits for that decode — which, begun
//! from the same bytes, is the work decoding them on would be — and
//! anywhere else it decodes on, a speculation landing behind it being dropped,
//! but where a cut one stopped at or past it, which is gone on from there.
//! So the frontier never waits on what a speculation costs, though the tasks
//! share the machine with it (`docs/design/decisions.md`, "D125"), and a
//! speculation is handed out on a reach far enough ahead of the frontier to
//! land before it gets there: as many reaches past the one after the frontier's
//! as it crossed while the last speculation on a reach's own start ran, and the
//! caller's lead past that where the reach the caller stops at is as far
//! ([`Parallel::set_lead`]) — and none from when one finds nothing until
//! the frontier next crosses a block start or a member start, so over a member
//! whose writer ends no block the frontier decodes it alone, as the serial
//! pass does.
//!
//! **Every byte handed out is checked as a forward pass checks it**: each
//! parcel's CRC-32 is recorded from the plaintext, and each member's trailer is
//! compared — by the frontier's own decode where it comes to it, and before a
//! decode is taken where the decode holds it, a mismatch leaving those bytes to
//! the frontier, whose refusal is the one a caller sees.
//!
//! # What the caller does
//!
//! Read as [`Forward::read`](crate::Forward::read) is read, supplying bytes
//! from [`Parallel::compressed_position`], which jumps forward past a decode
//! taken. Take [`Parallel::task`]s while it has memory and threads for them —
//! or decodes and speculations apart, each kind under a bound of its own
//! ([`Parallel::decode_task`], [`Parallel::speculation_through`]) — feed
//! each from its [`ReachTask::wants`], and hand each result to
//! [`Parallel::done`]. A step whose `wait` names a decode stands where that
//! decode's result may be used: the next read waits for it rather than
//! decoding those bytes a second time, so the caller runs every decode it
//! takes. A speculation it takes it may run late or never, the pass not
//! waiting for one.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use crate::check::Check;
use crate::engine::{Engine, Event as EngineEvent, Member};
use crate::error::{Error, Result};
use crate::framing::Framing;
use crate::index::{Checkpoint, End, Index, Size, Start};
use crate::pallet::Progress;
use crate::placement::{Placement, Resumed};
use crate::reach::{Decoded, ReachDecoded};
use crate::speculate::{Event as ReachEvent, Point, Speculation};
use crate::zlib::{self, WINDOW_SIZE};

use self::chain::{Chain, Here};
use self::task::Finished;
pub use self::task::{ReachDone, ReachTask, TaskId};

mod chain;
mod task;

/// What a step of the parallel pass did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParallelStep {
    /// Compressed bytes taken from the input given, and plaintext bytes
    /// written; only the frontier's own decode takes input, so a step may
    /// write a taken reach's plaintext after the engine's.
    pub progress: Progress,
    /// The checkpoint this step placed, its window at [`Parallel::window`].
    pub checkpoint: Option<Checkpoint>,
    /// The decode whose result the pass stands waiting for: hand it to
    /// [`Parallel::done`] before reading on.
    pub wait: Option<TaskId>,
    /// The pass moved past a reach to where the input given does not extend.
    moved: bool,
}

impl ParallelStep {
    /// Whether the pass needs more input than it was given to go on: the
    /// caller supplies more from [`Parallel::compressed_position`] or, having
    /// none, calls [`Parallel::finish`].
    pub fn needs_input(&self) -> bool {
        self.progress == Progress::default()
            && self.checkpoint.is_none()
            && self.wait.is_none()
            && !self.moved
    }
}

/// An event either kind of decode reports.
#[derive(Debug, Clone, Copy)]
enum PassEvent {
    MemberStart { offset: u64 },
    Header { bgzf: bool },
    Block { bit: u64 },
    Symbol { bit: u64, last: bool },
    MemberEnd,
}

/// A CRC-32 and the length of what it covers.
#[derive(Debug, Clone, Copy, Default)]
struct Crc {
    crc: u32,
    len: u64,
}

impl Crc {
    fn extend(&mut self, crc: u32, len: u64) {
        if len > 0 {
            self.crc = zlib::crc32_combine(self.crc, crc, len);
            self.len += len;
        }
    }
}

/// The last 32 KiB of the member being decoded.
struct History {
    ring: Box<[u8; WINDOW_SIZE]>,
    /// Where the next byte goes.
    head: usize,
    len: usize,
}

impl History {
    fn new() -> History {
        History { ring: Box::new([0; WINDOW_SIZE]), head: 0, len: 0 }
    }

    fn reset(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    fn push(&mut self, bytes: &[u8]) {
        let bytes = &bytes[bytes.len().saturating_sub(WINDOW_SIZE)..];
        let first = bytes.len().min(WINDOW_SIZE - self.head);
        self.ring[self.head..self.head + first].copy_from_slice(&bytes[..first]);
        self.ring[..bytes.len() - first].copy_from_slice(&bytes[first..]);
        self.head = (self.head + bytes.len()) % WINDOW_SIZE;
        self.len = (self.len + bytes.len()).min(WINDOW_SIZE);
    }

    /// The history, oldest first.
    fn to_vec(&self) -> Vec<u8> {
        let mut out = [0u8; WINDOW_SIZE];
        let len = self.copy_to(&mut out);
        out[..len].to_vec()
    }

    /// Whether the history is `window`.
    fn is(&self, window: &[u8]) -> bool {
        let start = (self.head + WINDOW_SIZE - self.len) % WINDOW_SIZE;
        let first = self.len.min(WINDOW_SIZE - start);
        window.len() == self.len
            && window[..first] == self.ring[start..start + first]
            && window[first..] == self.ring[..self.len - first]
    }

    /// Copy the history, oldest first, into `out`, answering its length.
    fn copy_to(&self, out: &mut [u8; WINDOW_SIZE]) -> usize {
        let start = (self.head + WINDOW_SIZE - self.len) % WINDOW_SIZE;
        let first = self.len.min(WINDOW_SIZE - start);
        out[..first].copy_from_slice(&self.ring[start..start + first]);
        out[first..self.len].copy_from_slice(&self.ring[..self.len - first]);
        self.len
    }
}

/// A reach's decode being handed out.
struct Serving {
    reach: Decoded,
    /// The next plaintext offset handed out, from the reach's start.
    cursor: u64,
    /// The next event and piece not yet passed.
    event: usize,
    piece: usize,
}

/// What one engine step did: its progress, the checkpoint it placed,
/// whether it did anything, and whether the member start is still to be
/// skipped.
struct EngineStep {
    progress: Progress,
    checkpoint: Option<Checkpoint>,
    progressed: bool,
    skip_start: bool,
}

/// Who decodes next.
enum Frontier {
    /// The engine, whose member start is skipped once where the pass already
    /// took it from a reach.
    Engine {
        engine: Box<Engine>,
        skip_start: bool,
    },
    Serving(Box<Serving>),
    /// Between the two, standing at [`Parallel::standing`].
    Idle,
    /// Past the file's last trailer.
    End,
}

/// A parallel first pass over one gzip file.
pub struct Parallel {
    placement: Placement,
    reach_bytes: u64,
    limit: usize,
    file_len: u64,
    frontier: Frontier,
    /// The place the frontier stands at and has yet to look for a reach at.
    standing: Option<Point>,
    /// The bit of the last place the frontier stood at.
    at: u64,
    history: History,
    /// The CRC-32 of the plaintext since the last place, kept or withdrawn,
    /// and since the member's start.
    pallet: Crc,
    member: Crc,
    /// The member's header offset and first plaintext offset.
    member_at: (u64, u64),
    /// The plaintext handed out so far, and how much of it the CRC-32s hold or a
    /// decode being served holds the CRC-32 of, joined once its piece is passed.
    plaintext: u64,
    folded: u64,
    next_reach: u64,
    /// The speculations handed out, each with the reach the frontier stood
    /// in when it was.
    speculating: BTreeMap<TaskId, u64>,
    /// How many reaches the frontier crossed while the last speculation on a
    /// reach's own start ran: the next is handed out at least this many
    /// reaches past the one after the frontier's, to land before the frontier
    /// gets there, a continuation's being shorter and not counted.
    lag: u64,
    /// Each guess a bound cut, its continuation yet to be handed out: its
    /// reach and stop, by the stop's bit.
    to_continue: BTreeMap<u64, (u64, Point)>,
    /// Where the frontier stood when a speculation last landed having found
    /// nothing: none is handed out until it stands past it, at the next block
    /// start or member start it crosses.
    paused_at: Option<u64>,
    chain: Chain,
    window: Box<[u8; WINDOW_SIZE]>,
    window_len: usize,
    /// How many decodes the pass took.
    taken: u64,
    /// How many reaches past where it lands a speculation is placed
    /// ([`Parallel::set_lead`]).
    lead: u64,
}

impl Parallel {
    /// A pass from the file's first byte, placing checkpoints `spacing`
    /// plaintext bytes apart, over a file `file_len` bytes long cut into
    /// reaches of `reach_bytes`, a speculation stopping its decode at `limit`
    /// bytes of plaintext, a match's few hundred past it aside
    /// ([`SPECULATION_LIMIT`](crate::SPECULATION_LIMIT)). Each decode's
    /// plaintext buffer is made with room for `limit` bytes and a byte, and
    /// kept for the next decode rather than freed, so the limit is one the
    /// caller can allocate.
    pub fn new(
        spacing: NonZeroU64,
        reach_bytes: NonZeroU64,
        limit: usize,
        file_len: u64,
    ) -> Result<Parallel> {
        let engine = Box::new(Engine::at_member(Framing::Gzip, 0, 0)?);
        let frontier = Frontier::Engine { engine, skip_start: false };
        let placement = Placement::new(Framing::Gzip, spacing);
        Ok(Parallel::over(placement, frontier, reach_bytes, limit, file_len))
    }

    /// A pass resumed at the last checkpoint of an incomplete `index`, whose
    /// window is `window`, as [`Forward::resume`](crate::Forward::resume)
    /// resumes one.
    ///
    /// # Errors
    ///
    /// As [`Forward::resume`](crate::Forward::resume), and
    /// [`Error::InvalidIndex`] for a zlib stream's index.
    pub fn resume(
        index: &Index,
        window: &[u8],
        reach_bytes: NonZeroU64,
        limit: usize,
        file_len: u64,
    ) -> Result<Parallel> {
        if index.framing() != Framing::Gzip {
            return Err(Error::InvalidIndex {
                reason: "a parallel pass reads gzip's framing alone",
            });
        }
        let (placement, resumed) = Placement::resume(index, window)?;
        let (engine, at, plaintext) = match resumed {
            Resumed::Member { offset, plaintext } => {
                (Engine::at_member(Framing::Gzip, offset, plaintext)?, 8 * offset, plaintext)
            }
            Resumed::Block { bit, plaintext, member } => {
                (Engine::at_block(bit, plaintext, window, member)?, bit, plaintext)
            }
            Resumed::Symbol { bit, last, plaintext, member } => {
                (Engine::at_symbol(bit, last, plaintext, window, member)?, bit, plaintext)
            }
        };
        let frontier = Frontier::Engine { engine: Box::new(engine), skip_start: false };
        let mut pass = Parallel::over(placement, frontier, reach_bytes, limit, file_len);
        pass.at = at;
        pass.plaintext = plaintext;
        pass.folded = plaintext;
        if let Resumed::Block { member, .. } | Resumed::Symbol { member, .. } = resumed {
            pass.history.push(window);
            pass.member_at = (member.offset, member.plaintext);
            let prefix = member.prefix.expect("a resumed member's prefix");
            pass.member = Crc { crc: prefix.crc, len: plaintext - member.plaintext };
        }
        Ok(pass)
    }

    fn over(
        placement: Placement,
        frontier: Frontier,
        reach_bytes: NonZeroU64,
        limit: usize,
        file_len: u64,
    ) -> Parallel {
        Parallel {
            placement,
            reach_bytes: reach_bytes.get(),
            limit,
            file_len,
            frontier,
            standing: None,
            at: 0,
            history: History::new(),
            pallet: Crc::default(),
            member: Crc::default(),
            member_at: (0, 0),
            plaintext: 0,
            folded: 0,
            next_reach: 0,
            speculating: BTreeMap::new(),
            lag: 0,
            to_continue: BTreeMap::new(),
            paused_at: None,
            chain: Chain::new(file_len, limit),
            window: Box::new([0; WINDOW_SIZE]),
            window_len: 0,
            taken: 0,
            lead: 0,
        }
    }

    /// Place each speculation on a reach's own start `lead` reaches past the
    /// first it may land before the frontier gets to, where the bound it is
    /// handed out under goes that far ([`Parallel::speculation_through`]);
    /// none by default. A decode begins only once the frontier anchors the
    /// chain before its reach, so a guess landing just ahead of the frontier
    /// lets its decode begin barely ahead of it, and the frontier waits for
    /// most of that decode: how far ahead is the caller's, priced against
    /// its threads and the reach it cuts.
    pub fn set_lead(&mut self, lead: u64) {
        self.lead = lead;
    }

    /// The next task: a decode the chain has a window for, in reach order
    /// ([`Parallel::decode_task`]), or else a speculation
    /// ([`Parallel::speculation_through`]); `None` past the file's last
    /// reach, or while speculation is paused with no decode to hand out.
    pub fn task(&mut self) -> Option<ReachTask> {
        self.decode_task().or_else(|| self.speculation_through(u64::MAX))
    }

    /// The next decode the chain has a window for, in reach order: a caller
    /// bounding what its tasks hold bounds decodes apart from speculations
    /// ([`Parallel::decodes_pending`]), so a guess held never keeps a worker
    /// from the decode it lets begin.
    pub fn decode_task(&mut self) -> Option<ReachTask> {
        self.chain.next_task().map(ReachTask::decode)
    }

    /// The next speculation: one continuing a guess a bound cut, from its
    /// stop, or else one on the next reach ahead of the frontier it may land
    /// before the frontier gets to, or its lead past that
    /// ([`Parallel::set_lead`]) — on a reach at or before `last`, and a
    /// continuation only where it begins in one: a caller holding the bytes
    /// its tasks read bounds how far ahead of the frontier they go, a lead
    /// past that bound being dropped. A reach past `last` is handed out once
    /// `last` comes to it, unless the frontier and its lag have placed the
    /// next speculation past it by then. None is handed out from when a
    /// speculation lands having found nothing until the frontier next
    /// crosses a block start or a member start: a writer ending no block
    /// gives the next nothing to find either, and one ending blocks often
    /// pauses for one.
    pub fn speculation_through(&mut self, last: u64) -> Option<ReachTask> {
        if self.paused_at.is_some_and(|stood| self.at <= stood) {
            return None;
        }
        // A continuation the frontier has passed is of no use.
        self.to_continue = self.to_continue.split_off(&self.at);
        if let Some(entry) = self.to_continue.first_entry()
            && *entry.key() / (8 * self.reach_bytes) <= last
        {
            let (reach, from) = entry.remove();
            let task =
                Speculation::continuing(reach, from, self.reach_bytes, self.limit, self.file_len);
            self.speculating.insert(TaskId::speculation(reach, task.from()), self.frontier_reach());
            return Some(ReachTask::speculation(task));
        }
        let frontier = self.frontier_reach();
        // One the frontier gets to before it lands is of no use.
        let lands = frontier + 1 + self.lag;
        let placed = match lands.saturating_add(self.lead) {
            led if led <= last => led,
            _ => lands,
        };
        let reach = self.next_reach.max(placed);
        if reach > last || reach.checked_mul(self.reach_bytes)? >= self.file_len {
            return None;
        }
        self.next_reach = reach + 1;
        self.speculating.insert(TaskId::speculation(reach, None), frontier);
        let task = Speculation::new(reach, self.reach_bytes, self.limit, self.file_len);
        Some(ReachTask::speculation(task))
    }

    /// A task's result, kept until the frontier uses it or passes where it
    /// begins — a decode only where it is still wanted ([`Parallel::wants`]),
    /// a speculation only where it found a guess.
    pub fn done(&mut self, done: ReachDone) {
        match done.0 {
            Finished::Speculated(result) => {
                let id = TaskId::speculation(result.reach, result.from);
                if let Some(handed) = self.speculating.remove(&id)
                    && result.from.is_none()
                {
                    self.lag = self.frontier_reach().saturating_sub(handed);
                }
                // One that found nothing pauses speculation (`docs/design/decisions.md`, "D125").
                let Some(guess) = result.found else {
                    self.paused_at = Some(self.at);
                    return;
                };
                let stop = guess.stop.bit();
                if guess.cut && stop >= self.at {
                    self.to_continue.insert(stop, (result.reach, guess.stop));
                }
                self.chain.guessed(result.reach, guess, self.at);
            }
            Finished::Decoded(result) => self.chain.decoded(result, self.at),
        }
    }

    /// Whether a task handed out is still of use: a decode resting on a window
    /// the pass has since dropped, or a speculation on a reach the frontier
    /// has passed — a continuation, past its start — need not be run to its
    /// end, and its result is dropped, but for where a cut one stopped at or past
    /// the frontier, which a continuation begins at. It is still handed back
    /// ([`Parallel::done`]): a speculation dropped instead is counted by
    /// [`Parallel::guesses_pending`] for the rest of the pass, and one handed
    /// back unrun pauses speculation as one finding nothing does.
    pub fn wants(&self, id: TaskId) -> bool {
        match id.decode_of() {
            None => {
                let ahead = match id.continues_from() {
                    Some(from) => from >= self.at,
                    None => (id.reach() + 1) * self.reach_bytes * 8 > self.at,
                };
                self.speculating.contains_key(&id) && ahead
            }
            Some((start, generation)) => self.chain.wants(start, generation),
        }
    }

    /// How many decodes are handed out or held for the frontier: what the
    /// caller's memory holds for them is each running one's ([`ReachTask`])
    /// and [`Parallel::held`], beside the one the frontier is serving, which
    /// neither counts.
    pub fn decodes_pending(&self) -> usize {
        self.chain.decodes()
    }

    /// How many speculations are handed out or their guesses held, as
    /// [`Parallel::decodes_pending`] counts decodes.
    pub fn guesses_pending(&self) -> usize {
        self.speculating.len() + self.chain.guesses()
    }

    /// The bytes the results held for the frontier hold, with the windows of the
    /// decodes queued and of the chain's end, and the plaintext
    /// buffers kept for decodes to come.
    pub fn held(&self) -> usize {
        self.chain.held()
    }

    /// How many reaches' decodes the frontier has taken.
    pub fn taken(&self) -> u64 {
        self.taken
    }

    /// The reach the frontier stands in.
    fn frontier_reach(&self) -> u64 {
        self.at / (8 * self.reach_bytes)
    }

    /// How many reaches' decodes are held ahead of the frontier, each taken
    /// where the frontier comes to its start with the history it began with.
    pub fn ready(&self) -> usize {
        self.chain.ready()
    }

    /// The plaintext offset of the next byte produced.
    pub fn position(&self) -> u64 {
        self.plaintext
    }

    /// The compressed offset of the next byte the pass takes: past a reach
    /// being handed out, where it stops.
    pub fn compressed_position(&self) -> u64 {
        match &self.frontier {
            Frontier::Engine { engine, .. } => engine.compressed_position(),
            Frontier::Serving(serving) => self.offset_of(serving.reach.stop),
            Frontier::Idle => self.standing.map_or(self.file_len, |p| self.offset_of(p)),
            Frontier::End => self.file_len,
        }
    }

    /// The plaintext's length so far: open until [`Parallel::finish`].
    pub fn size(&self) -> Size {
        Size::Open { at_least: self.plaintext }
    }

    /// The window of the last checkpoint a step placed: empty at a member
    /// start.
    pub fn window(&self) -> &[u8] {
        &self.window[..self.window_len]
    }

    /// **Take back the checkpoint the last step placed**, its caller keeping no
    /// window of it: the pallet before it runs on, and the next is owed at the
    /// next multiple of the spacing, as though this one had been kept. So a
    /// caller deciding by the checkpoints and their windows alone still builds
    /// one index, whichever pass runs and wherever one resumes.
    ///
    /// # Panics
    ///
    /// Where the last checkpoint is a member's start, which needs no window. One
    /// not placed by the last step is withdrawn all the same, which is the
    /// caller's to avoid.
    pub fn withdraw(&mut self) {
        self.placement.withdraw();
    }

    /// The index as far as the pass has got, as
    /// [`Forward::index`](crate::Forward::index) answers it.
    pub fn index(&self) -> Index {
        self.placement.index()
    }

    /// Take compressed bytes from `input`, which begins at
    /// [`Parallel::compressed_position`], and produce plaintext into `out`, as
    /// [`Forward::read`](crate::Forward::read) does, until a step
    /// [`ParallelStep::needs_input`]. It returns at a checkpoint, at a full
    /// `out`, or short of both where it waits for a decode or has passed the
    /// input given, so over a file whose plaintext is a small fraction of its
    /// compressed bytes — only a crafted one — the caller gets no chance to
    /// run decodes between.
    ///
    /// # Errors
    ///
    /// As [`Forward::read`](crate::Forward::read): the engine's refusals,
    /// whichever bytes a reach decoded aside.
    pub fn read(&mut self, input: &[u8], out: &mut [u8]) -> Result<ParallelStep> {
        let mut progress = Progress::default();
        let base = self.compressed_position();
        let step =
            |progress, checkpoint, wait, moved| ParallelStep { progress, checkpoint, wait, moved };
        loop {
            if let Some(point) = self.standing {
                if let Some(reach) = self.look(point)? {
                    return Ok(step(progress, None, Some(reach), false));
                }
                self.standing = None;
            }
            let (checkpoint, progressed) =
                match std::mem::replace(&mut self.frontier, Frontier::Idle) {
                    Frontier::Engine { mut engine, skip_start } => {
                        // Past a reach, the engine takes the input given only
                        // where it comes to the engine's own position.
                        let at = engine.compressed_position() - base;
                        let Some(input) = usize::try_from(at).ok().and_then(|at| input.get(at..))
                        else {
                            self.frontier = Frontier::Engine { engine, skip_start };
                            return Ok(step(progress, None, None, true));
                        };
                        let out = &mut out[progress.produced..];
                        let stepped = self.engine_step(&mut engine, skip_start, input, out)?;
                        self.frontier = Frontier::Engine { engine, skip_start: stepped.skip_start };
                        progress.consumed += stepped.progress.consumed;
                        progress.produced += stepped.progress.produced;
                        if !stepped.progressed && at > 0 {
                            // Moved, and short of what the engine needs here.
                            return Ok(step(progress, None, None, true));
                        }
                        (stepped.checkpoint, stepped.progressed)
                    }
                    Frontier::Serving(mut serving) => {
                        let (produced, checkpoint) =
                            self.serving_step(&mut serving, &mut out[progress.produced..]);
                        progress.produced += produced;
                        if serving.cursor == serving.reach.len()
                            && serving.event == serving.reach.events.len()
                        {
                            let Decoded { stop, plain, .. } = serving.reach;
                            self.chain.recycle(plain);
                            self.stand(stop);
                        } else {
                            self.frontier = Frontier::Serving(serving);
                        }
                        (checkpoint, true)
                    }
                    Frontier::Idle => (None, self.standing.is_some()),
                    Frontier::End => {
                        self.frontier = Frontier::End;
                        (None, false)
                    }
                };
            if checkpoint.is_some() || !progressed || progress.produced == out.len() {
                return Ok(step(progress, checkpoint, None, false));
            }
        }
    }

    /// The input has ended: the complete index, as
    /// [`Forward::finish`](crate::Forward::finish) answers it.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] where the input ended inside a member, or held
    /// none.
    pub fn finish(self) -> Result<Index> {
        let truncated = Error::Truncated { offset: self.compressed_position() };
        let compressed = match &self.frontier {
            Frontier::Engine { engine, .. } if engine.is_between() && self.standing.is_none() => {
                engine.compressed_position()
            }
            Frontier::End => self.file_len,
            _ => return Err(truncated),
        };
        if self.placement.is_replacing() {
            return Err(truncated);
        }
        Ok(self.placement.finish(End { plaintext: self.plaintext, compressed }))
    }

    /// One engine step.
    fn engine_step(
        &mut self,
        engine: &mut Engine,
        skip_start: bool,
        input: &[u8],
        out: &mut [u8],
    ) -> Result<EngineStep> {
        engine.set_mark(self.placement.mark());
        let stepped = engine.step(input, out)?;
        let progress = Progress { consumed: stepped.consumed, produced: stepped.produced };
        self.history.push(&out[..stepped.produced]);
        self.plaintext += stepped.produced as u64;
        let mut skip = skip_start;
        let checkpoint = match stepped.event {
            Some(EngineEvent::MemberStart) if skip => {
                skip = false;
                None
            }
            Some(EngineEvent::MemberStart) => {
                let offset = engine.member().offset;
                let placed = self.event(PassEvent::MemberStart { offset });
                self.standing = Some(Point::Member(8 * offset));
                placed
            }
            Some(EngineEvent::Header { bgzf }) => self.event(PassEvent::Header { bgzf }),
            Some(EngineEvent::Block { bit }) => {
                self.fold(engine.cut().crc);
                let placed = self.event(PassEvent::Block { bit });
                self.standing = Some(Point::Block(bit));
                placed
            }
            Some(EngineEvent::Symbol { bit, last }) => {
                self.fold(engine.cut().crc);
                self.event(PassEvent::Symbol { bit, last })
            }
            Some(EngineEvent::MemberEnd) => {
                self.fold(engine.cut().crc);
                self.event(PassEvent::MemberEnd)
            }
            Some(EngineEvent::Static { .. }) | None => None,
        };
        Ok(EngineStep { progress, checkpoint, progressed: stepped.progressed(), skip_start: skip })
    }

    /// Hand out the reach's plaintext into `out` as far as its next event, or
    /// pass that event: what it wrote, and the checkpoint it placed.
    fn serving_step(
        &mut self,
        serving: &mut Serving,
        out: &mut [u8],
    ) -> (usize, Option<Checkpoint>) {
        while let Some(&(from, to, crc)) = serving.reach.pieces.get(serving.piece)
            && to <= serving.cursor
        {
            self.pallet.extend(crc, to - from);
            self.member.extend(crc, to - from);
            serving.piece += 1;
        }
        self.folded = self.plaintext;
        if let Some(&(at, event)) = serving.reach.events.get(serving.event)
            && at == serving.cursor
        {
            serving.event += 1;
            let placed = match event {
                ReachEvent::Block { bit } => self.event(PassEvent::Block { bit }),
                ReachEvent::MemberEnd { .. } => self.event(PassEvent::MemberEnd),
                ReachEvent::MemberStart { offset } => self.event(PassEvent::MemberStart { offset }),
                ReachEvent::Header { bgzf } => self.event(PassEvent::Header { bgzf }),
                // No checkpoint is owed inside it, or the reach would have
                // been cut here (`Parallel::cut_at_static`).
                ReachEvent::Static { .. } => None,
            };
            match event {
                ReachEvent::Block { bit } => self.at = bit,
                ReachEvent::MemberStart { offset } => self.at = 8 * offset,
                _ => {}
            }
            return (0, placed);
        }
        let next =
            serving.reach.events.get(serving.event).map_or(serving.reach.len(), |&(at, _)| at);
        let next = serving.reach.pieces.get(serving.piece).map_or(next, |&(_, to, _)| to.min(next));
        let n = usize::try_from(next - serving.cursor).unwrap_or(usize::MAX).min(out.len());
        let bytes = &serving.reach.plain[serving.cursor as usize..][..n];
        out[..n].copy_from_slice(bytes);
        self.history.push(bytes);
        self.plaintext += n as u64;
        self.folded = self.plaintext;
        serving.cursor += n as u64;
        (n, None)
    }

    /// Cut `reach`, about to be handed out from where the frontier stands,
    /// at the first static block a checkpoint may be owed inside, its stop
    /// that block's start: a reach's decode walks no block, so the frontier
    /// decodes it itself and stops where the serial pass does.
    ///
    /// The mark a static block is walked to is the first multiple of the
    /// spacing past its start, a boundary there at or past the mark having
    /// been a checkpoint, so one may be owed inside wherever that multiple
    /// falls before the block's end — a mark past its last symbol leaving the
    /// checkpoint to what follows the block, as the serial pass does. No
    /// static block inside a BGZF member is cut at, no place in one but a
    /// member start being a checkpoint (`docs/design/decisions.md`, "D118").
    fn cut_at_static(&self, reach: &mut Decoded) {
        let spacing = self.placement.spacing().get();
        let mut bgzf = self.placement.mark().is_none();
        for (i, &(at, event)) in reach.events.iter().enumerate() {
            match event {
                ReachEvent::Header { bgzf: header } => bgzf = header,
                ReachEvent::Static { bit } if !bgzf => {
                    let end = reach.events[i..]
                        .iter()
                        .find(|(_, e)| {
                            matches!(e, ReachEvent::Block { .. } | ReachEvent::MemberEnd { .. })
                        })
                        .map_or(reach.len(), |&(end, _)| end);
                    let start = self.plaintext + at;
                    if (start / spacing + 1) * spacing < self.plaintext + end {
                        reach.stop = Point::Block(bit);
                        reach.plain.truncate(at as usize);
                        reach.events.truncate(i);
                        reach.pieces.retain(|&(_, to, _)| to <= at);
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// The frontier has come to `point`, a reach's stop, with nothing decoding.
    fn stand(&mut self, point: Point) {
        match point {
            Point::End => self.frontier = Frontier::End,
            point => {
                self.frontier = Frontier::Idle;
                self.standing = Some(point);
            }
        }
    }

    /// Standing at `point`: take a decode beginning there, or answer the
    /// decode running from there to wait for, or go on decoding — with a new
    /// engine where none stands there. A speculation that may begin here is
    /// never waited for: decoding on costs one inflate, and waiting for it
    /// that speculation's remaining time and then its reach's decode.
    fn look(&mut self, point: Point) -> Result<Option<TaskId>> {
        let bit = point.bit();
        self.at = bit;
        self.chain.pass(bit);
        let history = &self.history;
        match self.chain.at(point, || history.to_vec()) {
            Here::Decoded(decoded) => {
                if let Some(serving) = self.take(decoded) {
                    self.taken += 1;
                    self.frontier = Frontier::Serving(Box::new(serving));
                    return Ok(None);
                }
            }
            Here::Running(id) => return Ok(Some(id)),
            Here::Frontier | Here::Nothing => {}
        }
        if let Frontier::Idle = self.frontier {
            self.frontier = self.engine_at(point)?;
        }
        Ok(None)
    }

    /// The engine, decoding on from `point` where a reach stopped.
    fn engine_at(&mut self, point: Point) -> Result<Frontier> {
        self.folded = self.plaintext;
        Ok(match point {
            Point::Block(bit) => {
                let window = self.history.to_vec();
                let (offset, start) = self.member_at;
                let prefix = Some(Check::gzip(self.member.crc));
                let member = Member::resumed(Framing::Gzip, offset, start, prefix, self.plaintext);
                let engine = Engine::at_block(bit, self.plaintext, &window, member)?;
                Frontier::Engine { engine: Box::new(engine), skip_start: false }
            }
            Point::Member(bit) => {
                let engine = Engine::at_member(Framing::Gzip, bit / 8, self.plaintext)?;
                Frontier::Engine { engine: Box::new(engine), skip_start: true }
            }
            Point::End => Frontier::End,
        })
    }

    /// A decode beginning where the frontier stands, ready to hand out:
    /// `None` where the engine refused its bytes, where a trailer it holds
    /// does not match, where it is cut to nothing at a static block it begins
    /// with, or where it was begun with another history than the
    /// frontier's — every decode after it resting on that one's, the chain is
    /// dropped — its bytes then left to the frontier and its buffer kept.
    fn take(&mut self, decoded: ReachDecoded) -> Option<Serving> {
        let ReachDecoded { window, found, spare, .. } = decoded;
        let Some(mut reach) = found else {
            self.chain.recycle(spare);
            return None;
        };
        if !self.history.is(&window) {
            self.chain.reset();
            self.chain.recycle(reach.plain);
            return None;
        }
        self.cut_at_static(&mut reach);
        if (reach.plain.is_empty() && reach.events.is_empty()) || !self.trailers_match(&reach) {
            self.chain.recycle(reach.plain);
            return None;
        }
        Some(Serving { reach, cursor: 0, event: 0, piece: 0 })
    }

    /// Whether every trailer `reach` holds matches the plaintext before it,
    /// checked before a byte of it is handed out.
    fn trailers_match(&self, reach: &Decoded) -> bool {
        let mut member = self.member;
        let mut piece = 0;
        for &(at, event) in &reach.events {
            while let Some(&(from, to, crc)) = reach.pieces.get(piece)
                && to <= at
            {
                member.extend(crc, to - from);
                piece += 1;
            }
            match event {
                ReachEvent::MemberEnd { crc, isize } => {
                    if member.crc != crc || member.len as u32 != isize {
                        return false;
                    }
                }
                ReachEvent::MemberStart { .. } => member = Crc::default(),
                _ => {}
            }
        }
        true
    }

    /// Fold the engine's run since the last fold, CRC-32 `crc`, into the
    /// pallet's and the member's.
    fn fold(&mut self, crc: u32) {
        let len = self.plaintext - self.folded;
        self.pallet.extend(crc, len);
        self.member.extend(crc, len);
        self.folded = self.plaintext;
    }

    /// The placement rule over one event at the current plaintext offset.
    fn event(&mut self, event: PassEvent) -> Option<Checkpoint> {
        let plaintext = self.plaintext;
        let placed = match event {
            PassEvent::MemberStart { offset } => {
                self.history.reset();
                self.pallet = Crc::default();
                self.member = Crc::default();
                self.member_at = (offset, plaintext);
                self.window_len = 0;
                self.placement.member_start(plaintext, offset)
            }
            PassEvent::Header { bgzf } => self.placement.header(bgzf),
            PassEvent::Block { bit } if self.placement.owes_block(plaintext) => {
                self.placement.close(Check::gzip(self.pallet.crc));
                self.window_len = self.history.copy_to(&mut self.window);
                Some(Checkpoint::block(plaintext, bit, self.window_len))
            }
            PassEvent::Symbol { bit, last } if self.placement.owes_block(plaintext) => {
                self.placement.close(Check::gzip(self.pallet.crc));
                self.window_len = self.history.copy_to(&mut self.window);
                Some(Checkpoint::symbol(plaintext, bit, self.window_len, last))
            }
            PassEvent::MemberEnd if self.placement.member_end_records_crc() => {
                self.placement.close(Check::gzip(self.pallet.crc));
                None
            }
            _ => None,
        };
        if let Some(checkpoint) = placed {
            self.placement.place(checkpoint);
            self.pallet = Crc::default();
            if checkpoint.start == Start::Member {
                self.window_len = 0;
            }
        }
        placed
    }

    /// The compressed byte a decode standing at `point` takes next.
    fn offset_of(&self, point: Point) -> u64 {
        match point {
            Point::Block(bit) | Point::Member(bit) => bit / 8,
            Point::End => self.file_len,
        }
    }
}

#[cfg(test)]
mod tests;
