//! A speculation: one reach of a gzip file decoded from a place found in it,
//! before anything ahead of it is decoded, to guess where the reach begins
//! and stops and what history it stops with — or, in a BGZF file, that guess
//! read off its members' headers and trailers with nothing decoded
//! ([`members`]).
//!
//! The file is cut into reaches of a fixed compressed length, reach `k`
//! covering the bits from `k` reaches in to `k + 1`. A reach holding a BGZF
//! header the bytes after its member bear out is read off its member chain
//! from there; any other speculation
//! searches its reach for the first place a decode may resume
//! ([`find`](crate::find)), and decodes from there — markers for the unknown history, as the
//! [`native`](crate::native) decoder writes them — until the first member
//! start at or past the reach's end, or block boundary there that the next
//! reach's search would begin at, so that a guess stops where the next one
//! begins wherever both are right, but for `KD139`'s. What it hands back is
//! a [`Guess`]: that start and stop, the plaintext's length between them, and
//! the 32 KiB of history at the stop, still marked. Its plaintext is never
//! handed out: the parallel pass resolves the history once the history at the
//! start is known, and the engine decodes the reach from it
//! (`docs/design/decisions.md`, "D117").
//!
//! **A bound cuts a guess, never the chain.** Plaintext that would pass the
//! limit ends the guess at the last boundary it met, marked
//! [`cut`](Guess::cut), and the pass speculates on from that stop
//! ([`Speculation::continuing`]) — a start no search need find — to where the
//! reach's guess would have stopped, so guesses still chain where each piece
//! meets a boundary under the limit, which [`SPECULATION_LIMIT`] is chosen
//! for. So do the two bounds on what a guess spans that plaintext does not
//! count: [`EVENTS_A_GUESS`] events, and the limit's worth of compressed bytes
//! past the reach's end (`docs/design/decisions.md`, "D122").
//!
//! **A speculation never fails.** A candidate whose decode is refused was not
//! a block's start, and the search goes on past it — up to a few refused only
//! after passing a boundary, past which the bytes are more likely damaged than
//! the guess wrong; then one more such refusal ends the reach at the last boundary it
//! met, the rest left to the pass's own decode, which meets whatever the
//! file holds there and refuses it as the engine does. A reach in which
//! nothing is found, or a piece meeting no boundary under the limit, hands
//! back nothing.
//!
//! **Nothing here reads a file**: the caller feeds the bytes from
//! [`Speculation::wants`] on, as many at a time as it has, on whatever thread.

use crate::find::{Candidate, Found, find, is_searched_for, stored_length_at};
use crate::member::{Header, Trailer};
use crate::native::{
    Inflater, Input, LONGEST_HEADER, MARKER, Marked, PAD, Plain, ROOM_PAST_LIMIT, Sink, Stop,
};
use crate::zlib::WINDOW_SIZE;

use self::members::{Members, Read, Walked};

mod members;

/// The plaintext limit to pass [`Parallel`](crate::Parallel), the most a
/// speculation decodes and so a reach's decode holds: twice the largest block
/// zlib ends, `lit_bufsize - 1` symbols of at most 258 bytes at
/// its largest `memLevel` (`deflate.c`) — and GNU gzip's at its default
/// level, its symbol buffer being that size — so a piece begun at a boundary
/// reaches the next under it, a limit cutting the guess there rather than
/// ending the chain of windows. A writer ending blocks more seldom gives a
/// piece nothing to stop at, and the frontier decodes those bytes itself.
pub const SPECULATION_LIMIT: usize = 2 * ((1 << (9 + 6)) - 1) * 258;

/// The most events a guess spans before a bound cuts it: sixteen times the
/// blocks a writer that never flushes ends under [`SPECULATION_LIMIT`], each
/// at least `lit_bufsize - 1` symbols at zlib's default `memLevel`, so only a
/// flushing, many-membered or crafted writer's file is cut by it, or one written
/// at a `memLevel` of a few. A guess's
/// count bounds what the engine's decode of its reach records, twice as many
/// at most, a static block's start beside its end; a chain read counts three
/// a member, all that decode records of a BGZF member (but `KD154`)
/// (`docs/design/decisions.md`, "D122").
pub(crate) const EVENTS_A_GUESS: usize = 16 * (SPECULATION_LIMIT / ((1 << (8 + 6)) - 1));

/// What a speculation's or a reach decode's own state holds besides the
/// buffers its bound names — a decoder's code tables, and the bookkeeping
/// around its buffers — held under it by an assertion beside each.
pub(crate) const STATE_BYTES: u64 = 32 * 1024;
const _: () = assert!(
    std::mem::size_of::<Speculation>()
        + std::mem::size_of::<Decode>()
        + std::mem::size_of::<Inflater>()
        <= STATE_BYTES as usize
);

/// The most compressed bytes a BGZF chain read holds past its reach's end:
/// the member reaching past it, as long as a `BSIZE` states, and the header
/// after that.
const CHAIN_PAST: u64 = u16::MAX as u64 + 1 + crate::bgzf::BGZF_HEADER_LEN as u64;

/// The most bytes one speculation holds written, of a file cut into reaches of
/// `reach_bytes` under `limit`, its caller supplying at most `feed` bytes at
/// a time: what a caller's memory is charged for it running.
///
/// - **Its input**, from where its decode began — no earlier than its reach's
///   first byte, or a continuation's start — to its compressed bound, the
///   limit's worth past the reach's end, or a chain read's member and header
///   past it: the decode stops for more short of the bound by at most a
///   block's header ([`LONGEST_HEADER`]), and one feed then reaches past it;
///   and the padding.
/// - **Its two sinks, each at its room** (`Held::new`): the marked one, two
///   bytes a value, and the plain one, made for the whole limit at the
///   decode's start and written once a member begins inside the decode, so
///   both are full where that member begins about halfway to the limit.
/// - **The guess it hands back**, at most a window of values, built while
///   the sinks are held.
///
/// Bytes a buffer has room for and never wrote are not counted, since no
/// page of them is touched; what an allocator keeps of a buffer outgrown is
/// the caller's to charge (`docs/design/decisions.md`, "D124").
pub(crate) const fn most_held(reach_bytes: u64, limit: usize, feed: u64) -> u64 {
    let limit = limit as u64;
    let past = if limit > CHAIN_PAST { limit } else { CHAIN_PAST };
    let input = reach_bytes + past + LONGEST_HEADER as u64 + feed + PAD as u64;
    let sinks = 3 * (limit + ROOM_PAST_LIMIT as u64);
    let guess = 2 * WINDOW_SIZE as u64;
    input + sinks + guess + STATE_BYTES
}

/// A place a decode stands between two steps: where a reach begins or ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Point {
    /// A block begins at this bit, after one that was not its member's last.
    Block(u64),
    /// A member's header begins at this bit.
    Member(u64),
    /// The file's end, after the last member's trailer.
    End,
}

impl Point {
    /// The bit a decode standing here takes next, the end's being past every
    /// bit.
    pub(crate) fn bit(self) -> u64 {
        match self {
            Point::Block(bit) | Point::Member(bit) => bit,
            Point::End => u64::MAX,
        }
    }
}

/// An event inside a reach, at a plaintext offset from the reach's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// A block that is not its member's last ended; the next begins at `bit`.
    Block { bit: u64 },
    /// A member's trailer was read: what it states, unchecked.
    MemberEnd { crc: u32, isize: u32 },
    /// A member's header begins at compressed `offset`.
    MemberStart { offset: u64 },
    /// The member's header has been read, and is a BGZF member's or not.
    Header { bgzf: bool },
    /// A static block's header, beginning at compressed `bit`, has been read:
    /// recorded by a reach's decode, never a speculation's, for the pass to
    /// see where a checkpoint inside one may fall.
    Static { bit: u64 },
}

impl Event {
    /// The place a decode may resume at that this event stands for.
    pub(crate) fn point(&self) -> Option<Point> {
        match *self {
            Event::Block { bit } => Some(Point::Block(bit)),
            Event::MemberStart { offset } => Some(Point::Member(8 * offset)),
            _ => None,
        }
    }
}

/// A reach speculated: where a decode of it begins and stops, and what it
/// would hand the next reach.
pub(crate) struct Guess {
    pub(crate) start: Point,
    /// Where the length of the stored block the reach begins with is, for a
    /// reach that begins with one.
    pub(crate) stored: Option<u64>,
    pub(crate) stop: Point,
    /// The plaintext's length from the start to the stop.
    pub(crate) len: u64,
    /// The last 32 KiB the reach wrote before its stop, no further back than
    /// its member's start: markers among it for bytes of the history before
    /// the reach's start.
    pub(crate) end: Vec<u16>,
    /// Whether `end` is the whole history at the stop, its member beginning
    /// inside the reach or at its start; otherwise the history before the
    /// start makes up the rest.
    pub(crate) fresh: bool,
    /// Whether a bound stopped it short of where its reach's guess stops,
    /// so the pass speculates on from its stop.
    pub(crate) cut: bool,
}

impl Guess {
    /// Whether a decode standing at `point` stands where this reach begins:
    /// at its start, or, for a reach beginning with a stored block, at any
    /// header of that block's the search could have read
    /// ([`stored_length_at`]).
    pub(crate) fn begins_at(&self, point: Point) -> bool {
        match (self.start, self.stored, point) {
            (Point::Block(start), Some(len), Point::Block(bit)) => {
                bit >= start && stored_length_at(bit) == len
            }
            _ => self.start == point,
        }
    }

    /// The history at the stop, given `window`, the history at the start:
    /// `None` where a marker reaches before the member's history, which no
    /// decode of a real block does.
    pub(crate) fn history_at_stop(&self, window: &[u8]) -> Option<Vec<u8>> {
        let unknown = WINDOW_SIZE - window.len();
        let kept = if self.fresh { 0 } else { WINDOW_SIZE - self.end.len() };
        let mut out = Vec::with_capacity(kept.min(window.len()) + self.end.len());
        out.extend_from_slice(&window[window.len().saturating_sub(kept)..]);
        for &value in &self.end {
            out.push(match value.checked_sub(MARKER) {
                None => value as u8,
                Some(j) => *window.get(usize::from(j).checked_sub(unknown)?)?,
            });
        }
        Some(out)
    }

    /// The bytes held: what a caller's budget is billed.
    pub(crate) fn held(&self) -> usize {
        2 * self.end.capacity()
    }
}

/// What a speculation came to: its guess, if it found a start.
pub(crate) struct Speculated {
    pub(crate) reach: u64,
    /// The bit a continuation began at.
    pub(crate) from: Option<u64>,
    pub(crate) found: Option<Guess>,
}

/// Where the decode is in the gzip framing.
enum Phase {
    Header(Header),
    Deflate,
    Trailer,
    Between,
}

/// A place a decode reached that a guess may stop at.
#[derive(Clone, Copy)]
struct Reached {
    point: Point,
    /// The plaintext offset it stands at.
    at: u64,
}

/// The decode from one candidate.
struct Decode {
    start: Point,
    stored: Option<u64>,
    phase: Phase,
    /// The next bit the decode takes.
    bit: u64,
    /// What was written while the history mattered, where the reach began
    /// inside a member.
    marked: Option<Marked>,
    /// Whether the decode writes bytes: from a member's start, or once the
    /// history stopped mattering.
    bytes: bool,
    plain: Plain,
    /// How many events it has passed: counted, not held, a guess reading
    /// only the last place reached and its member's start.
    events: usize,
    /// The plaintext offset the member being decoded began at, where that
    /// was inside the decode: the last place reached's member too, a
    /// member's start being a place.
    floor: Option<u64>,
    /// The last place reached that a decode may resume at.
    last_point: Option<Reached>,
    /// A boundary past the reach's end, the next block's type not yet read.
    boundary: Option<u64>,
}

impl Decode {
    /// A decode from `start`, its next bit `bit`: past a block's header the
    /// search read into the inflater, or at the header itself — a member's,
    /// or a block's a continuation's fresh inflater reads; its sinks made
    /// for `limit`.
    fn new(start: Point, stored: Option<u64>, bit: u64, limit: usize) -> Decode {
        let (phase, marked) = match start {
            Point::Member(_) => (Phase::Header(Header::new(bit / 8)), None),
            _ => (Phase::Deflate, Some(Marked::new(limit))),
        };
        Decode {
            start,
            stored,
            phase,
            bit,
            bytes: marked.is_none(),
            marked,
            plain: Plain::new(limit),
            events: 0,
            floor: matches!(start, Point::Member(_)).then_some(0),
            last_point: None,
            boundary: None,
        }
    }

    fn produced(&self) -> usize {
        self.marked_len() + self.plain.produced()
    }

    /// How much was written marked, before the decode went on in bytes.
    fn marked_len(&self) -> usize {
        self.marked.as_ref().map_or(0, Sink::produced)
    }

    /// The value written at plaintext offset `i`, which must still be held: a
    /// byte, or a marker.
    fn value(&self, i: u64) -> u16 {
        let (i, marked) = (i as usize, self.marked_len());
        match &self.marked {
            Some(sink) if i < marked => sink.get(i),
            _ => u16::from(self.plain.get(i - marked)),
        }
    }

    /// Whether the decode is still writing markers.
    fn is_marked(&self) -> bool {
        self.marked.is_some() && !self.bytes
    }

    /// Count `event` here. A place a decode may resume at is the last a
    /// guess may stop at, which reads only the 32 KiB before it, so the sinks
    /// are released up to there.
    fn push(&mut self, event: Event) {
        let at = self.produced();
        self.events += 1;
        if let Event::MemberStart { .. } = event {
            self.floor = Some(at as u64);
        }
        if let Some(point) = event.point() {
            self.last_point = Some(Reached { point, at: at as u64 });
            let keep = at.saturating_sub(WINDOW_SIZE);
            let marked = self.marked_len();
            if let Some(sink) = &mut self.marked {
                sink.release_before(keep);
            }
            self.plain.release_before(keep.saturating_sub(marked));
        }
    }
}

/// Why a decode cannot go on.
enum Halt {
    /// The bytes are refused.
    Refused,
    /// A bound: the plaintext holds the limit, or the decode has passed
    /// [`EVENTS_A_GUESS`] events or its compressed bound.
    Limit,
}

enum State {
    /// Reading a BGZF member chain, the reach searched as any other's where
    /// it holds none.
    Members(Members),
    /// Searching from this bit.
    Finding(u64),
    /// Boxed, being far larger than the others.
    Decoding(Box<Decode>),
    Done(Option<Guess>),
}

/// One reach's speculation, fed by its caller: `Send`, holding no borrow, so
/// it runs on whatever thread the caller has.
///
/// It holds the file's bytes from the place its decode began on — about a
/// reach of them, and past the reach's end those up to its stop, no further
/// than its compressed bound and the feed that came to it — and of its
/// plaintext only what a guess may read, the 32 KiB before the last place it
/// may stop and all written since (`Decode::push`): a few windows and a
/// block, in a buffer that doubles as it grows to the room its limit asks,
/// beside its code tables, about half a window; reading a BGZF reach's members, the
/// reach's bytes, the member it stops in and the header after that alone.
///
/// Deficiency register: `deficiency: KD143` — on `pg_dump`'s level-6 text a
/// speculation's decode rarely goes clean, so it writes nearly its whole
/// reach marked, at more than the engine's cost of inflating the same bytes,
/// and a reach the frontier takes is inflated again by the engine (D117). A
/// run of taken reaches costs one speculation more than it has reaches, its
/// anchor's. At the four-worker baseline the workers are nearly always busy,
/// and the frontier waits for a large share of its time on taken decodes:
/// one can begin only once the frontier anchors the chain before it, and a
/// run longer than the tasks decodes no faster than they do, which
/// `pgdt-io`'s room and lead (D120) narrow and do not remove: the workers'
/// time, not their scheduling, holds it. Neither share is a reading on file; a
/// four-job profile of a level-6 file takes both. At the physical core count the pass
/// is bound by its workers, short of its scan's floor. **(a) deliberate
/// tradeoff** — removing the engine's decode means handing out this
/// decoder's plaintext, which D117 refuses.
pub(crate) struct Speculation {
    reach: u64,
    /// The bit a continuation of a cut guess begins at.
    from: Option<u64>,
    /// Where the reach's search ends, and its decode may stop: the next
    /// reach's first bit.
    until: u64,
    /// The most plaintext the reach holds.
    limit: usize,
    /// The bit at which a decode is cut rather than reading on: the limit's
    /// worth of compressed bytes past the reach's end, or past a
    /// continuation's start where that lies beyond it.
    bound: u64,
    input: Input,
    inflater: Box<Inflater>,
    state: State,
    /// How many candidates have been refused after passing a boundary.
    refused_past_a_boundary: u32,
}

/// The compressed bytes a speculation's input has room for before it grows:
/// its reach, and as much again for the block it stops in, which a caller
/// feeding it a reach at a time hands it whole.
fn input_room(reach_bytes: u64) -> usize {
    usize::try_from(2 * reach_bytes).unwrap_or(usize::MAX)
}

/// How many candidates may be refused after passing a boundary before the next
/// so refused ends the reach instead: a bound on what damaged bytes cost.
const REFUSALS_PAST_A_BOUNDARY: u32 = 4;

impl Speculation {
    /// Reach `reach` of a file `file_len` bytes long cut into reaches of
    /// `reach_bytes`, holding at most `limit` bytes of plaintext.
    pub(crate) fn new(reach: u64, reach_bytes: u64, limit: usize, file_len: u64) -> Speculation {
        let from = reach * reach_bytes;
        let until = 8 * (from + reach_bytes);
        Speculation {
            reach,
            from: None,
            until,
            limit,
            bound: bound_past(until, limit),
            input: Input::with_capacity(from, file_len, input_room(reach_bytes)),
            inflater: Inflater::new(),
            state: State::Members(Members::new(from)),
            refused_past_a_boundary: 0,
        }
    }

    /// Reach `reach`'s speculation continued from `from`, the stop of a guess
    /// a bound cut, to where the reach's guess would have stopped: a BGZF
    /// member there read off its chain, a block there decoded from with
    /// nothing searched for first, a plain member's header found by a search
    /// beginning at it.
    pub(crate) fn continuing(
        reach: u64,
        from: Point,
        reach_bytes: u64,
        limit: usize,
        file_len: u64,
    ) -> Speculation {
        let bit = match from {
            Point::Block(bit) | Point::Member(bit) => bit,
            Point::End => 8 * file_len,
        };
        let mut task = Speculation::new(reach, reach_bytes, limit, file_len);
        task.from = Some(bit);
        task.bound = bound_past(task.until.max(bit), limit);
        task.input = Input::with_capacity(bit / 8, file_len, input_room(reach_bytes));
        task.state = match from {
            Point::Block(bit) => {
                State::Decoding(Box::new(Decode::new(Point::Block(bit), None, bit, limit)))
            }
            Point::Member(bit) => State::Members(Members::at(bit / 8)),
            Point::End => State::Done(None),
        };
        task
    }

    /// The bytes its input and its sinks have written: what
    /// [`most_held`] bounds, its guess and code tables aside.
    #[cfg(test)]
    pub(crate) fn written(&self) -> usize {
        let sinks = match &self.state {
            State::Decoding(decode) => {
                let marked = decode.marked.as_ref().map_or(0, Marked::capacity);
                2 * marked + decode.plain.capacity()
            }
            _ => 0,
        };
        self.input.written() + sinks
    }

    /// Which reach of the file this is.
    pub(crate) fn reach(&self) -> u64 {
        self.reach
    }

    /// The bit a continuation begins at; `None` for a reach's own.
    pub(crate) fn from(&self) -> Option<u64> {
        self.from
    }

    /// The compressed offset of the next byte the speculation wants, `None`
    /// once it is done.
    pub(crate) fn wants(&self) -> Option<u64> {
        match self.state {
            State::Done(_) => None,
            _ => Some(self.input.end()),
        }
    }

    /// Take the file's bytes from [`Speculation::wants`] on, as many as the
    /// caller has, and decode as far as they go.
    pub(crate) fn supply(&mut self, bytes: &[u8]) {
        if self.wants().is_none() {
            return;
        }
        self.input.push(bytes);
        self.advance();
    }

    /// What the speculation came to; one not yet done hands back nothing.
    pub(crate) fn finish(self) -> Speculated {
        let found = match self.state {
            State::Done(found) => found,
            _ => None,
        };
        Speculated { reach: self.reach, from: self.from, found }
    }

    fn advance(&mut self) {
        loop {
            let state = std::mem::replace(&mut self.state, State::Done(None));
            self.state = match state {
                State::Done(found) => State::Done(found),
                State::Members(mut members) => {
                    match members.read(&self.input, self.until, self.limit, EVENTS_A_GUESS) {
                        Read::Input => {
                            self.state = State::Members(members);
                            return;
                        }
                        Read::Done(found) => State::Done(found.map(read_off)),
                        Read::Search => State::Finding(8 * members.from),
                    }
                }
                State::Finding(from) => {
                    match find(&self.input, from, self.until, &mut self.inflater) {
                        Found::At(candidate) => State::Decoding(Box::new(self.begin(candidate))),
                        Found::Input(at) => {
                            self.input.release_before(at / 8);
                            self.state = State::Finding(at);
                            return;
                        }
                        Found::Nothing => State::Done(None),
                    }
                }
                State::Decoding(mut decode) => match self.step(&mut decode) {
                    Ok(Some(stop)) => {
                        let at = decode.produced() as u64;
                        State::Done(Some(guess(&decode, stop, at, decode.floor)))
                    }
                    Ok(None) => {
                        self.state = State::Decoding(decode);
                        return;
                    }
                    // A bound cuts the guess at the last boundary reached, the
                    // pass speculating on from there.
                    Err(Halt::Limit) => match decode.last_point {
                        Some(reached) => State::Done(Some(truncated(&decode, reached, true))),
                        None => State::Done(None),
                    },
                    // A refused candidate was most likely no place a decode
                    // resumes, even one whose garbage passed a boundary; past
                    // a few of those the bytes are more likely damaged, and
                    // the reach ends at the last boundary met.
                    Err(Halt::Refused) => match decode.last_point {
                        Some(reached)
                            if self.refused_past_a_boundary >= REFUSALS_PAST_A_BOUNDARY =>
                        {
                            State::Done(Some(truncated(&decode, reached, false)))
                        }
                        last => {
                            self.refused_past_a_boundary += u32::from(last.is_some());
                            // Past every alias of a stored header, which all
                            // decode alike.
                            State::Finding(match (decode.start, decode.stored) {
                                (_, Some(len)) => len - 2,
                                (Point::Block(bit) | Point::Member(bit), None) => bit + 1,
                                (Point::End, None) => unreachable!("no decode begins at the end"),
                            })
                        }
                    },
                },
            };
            if let State::Done(_) = self.state {
                return;
            }
        }
    }

    /// A decode from `candidate`, whose block header the search has read.
    fn begin(&mut self, candidate: Candidate) -> Decode {
        match candidate {
            Candidate::Block { bit, body, stored } => {
                Decode::new(Point::Block(bit), stored, body, self.limit)
            }
            Candidate::Member { offset } => {
                Decode::new(Point::Member(8 * offset), None, 8 * offset, self.limit)
            }
        }
    }

    /// Decode as far as the input goes: `Some` with where the reach stops once
    /// it does, `None` for more input, `Err` where it cannot go on.
    ///
    /// Deficiency register: `deficiency: KD139` — past the reach's end a
    /// decoded guess stops at the first block boundary the next reach's
    /// search would begin at, while the next reach's guess begins at the
    /// first BGZF header it holds where it holds one: a plain member running
    /// past a reach's end into BGZF members, with a block the search looks for
    /// beginning in it past that end, gives two guesses that never meet, the
    /// frontier decoding from the one's stop to the other's start, and the
    /// reach it anchors at there, itself.
    /// **(c) unowned**; promoted by a profile of a plain-then-BGZF file's pass
    /// showing that decode.
    fn step(&mut self, decode: &mut Decode) -> Result<Option<Point>, Halt> {
        let complete = self.input.is_complete();
        // A refusal searches on from just past the candidate, so the bytes
        // from it on are held for as long as the decode runs.
        if let Point::Block(bit) | Point::Member(bit) = decode.start {
            self.input.release_before(bit / 8);
        }
        loop {
            match &mut decode.phase {
                Phase::Deflate => {
                    // Past the reach's end, the decode stops at the first
                    // boundary the next reach's search would begin at.
                    if let Some(bit) = decode.boundary {
                        if self.input.end_bit() < bit + 3 {
                            return if complete { Err(Halt::Refused) } else { Ok(None) };
                        }
                        decode.boundary = None;
                        if is_searched_for(self.input.peek(bit)) {
                            return Ok(Some(Point::Block(bit)));
                        }
                    }
                    // Plaintext the limit counts aside, what a guess spans is
                    // bounded here: empty blocks carry none.
                    if decode.events >= EVENTS_A_GUESS || decode.bit >= self.bound {
                        return Err(Halt::Limit);
                    }
                    let limit = self.limit;
                    let stop = if decode.is_marked() {
                        let sink = decode.marked.as_mut().expect("marked");
                        self.inflater.run(&self.input, &mut decode.bit, sink, limit)
                    } else {
                        let before = decode.marked_len();
                        let limit = limit.saturating_sub(before);
                        self.inflater.run(&self.input, &mut decode.bit, &mut decode.plain, limit)
                    }
                    .map_err(|_| Halt::Refused)?;
                    match stop {
                        Stop::Block { bit } => {
                            decode.push(Event::Block { bit });
                            if bit >= self.until {
                                decode.boundary = Some(bit);
                            }
                        }
                        Stop::End { bit } => {
                            decode.bit = bit.div_ceil(8) * 8;
                            decode.phase = Phase::Trailer;
                        }
                        Stop::Input if complete => return Err(Halt::Refused),
                        Stop::Input if decode.bit >= self.bound => return Err(Halt::Limit),
                        Stop::Input => return Ok(None),
                        Stop::Limit => return Err(Halt::Limit),
                        Stop::Clean => {
                            let window = decode.marked.as_ref().expect("marked").window();
                            let limit = self.limit.saturating_sub(decode.marked_len());
                            decode.plain = Plain::after(window, limit);
                            decode.bytes = true;
                        }
                    }
                }
                Phase::Trailer => {
                    let held = self.input.from(decode.bit / 8);
                    let Some(bytes) = held.get(..Trailer::LEN) else {
                        return if complete { Err(Halt::Refused) } else { Ok(None) };
                    };
                    let trailer = Trailer::parse(bytes.try_into().expect("a trailer's bytes"));
                    decode.push(Event::MemberEnd { crc: trailer.crc, isize: trailer.isize });
                    decode.bit += 8 * Trailer::LEN as u64;
                    decode.phase = Phase::Between;
                }
                Phase::Between => {
                    let offset = decode.bit / 8;
                    if complete && offset == self.input.end() {
                        return Ok(Some(Point::End));
                    }
                    if offset == self.input.end() {
                        return Ok(None);
                    }
                    decode.push(Event::MemberStart { offset });
                    if decode.bit >= self.until {
                        return Ok(Some(Point::Member(decode.bit)));
                    }
                    // A member has no history before it: bytes from here.
                    if decode.is_marked() {
                        decode.bytes = true;
                    } else {
                        decode.plain.member_start();
                    }
                    decode.phase = Phase::Header(Header::new(offset));
                }
                Phase::Header(header) => {
                    let taken =
                        header.read(self.input.from(decode.bit / 8)).map_err(|_| Halt::Refused)?;
                    decode.bit += 8 * taken as u64;
                    if !header.is_done() {
                        // A name or comment no length bounds is read no
                        // further than the compressed bound, as a block is.
                        return if complete {
                            Err(Halt::Refused)
                        } else if decode.bit >= self.bound {
                            Err(Halt::Limit)
                        } else {
                            Ok(None)
                        };
                    }
                    let bgzf = crate::bgzf::bgzf_member_len(header.head()).is_some();
                    decode.push(Event::Header { bgzf });
                    self.inflater.reset();
                    decode.phase = Phase::Deflate;
                }
            }
        }
    }
}

/// The guess a BGZF reach's chain is read as: from its first member to its
/// stop, with no history.
fn read_off(walked: Walked) -> Guess {
    Guess {
        start: Point::Member(8 * walked.first),
        stored: None,
        stop: walked.stop.map_or(Point::End, |at| Point::Member(8 * at)),
        len: walked.plaintext,
        end: Vec::new(),
        fresh: true,
        cut: walked.cut,
    }
}

/// The bit a decode is cut at, past `from`: the limit's worth of compressed
/// bytes.
fn bound_past(from: u64, limit: usize) -> u64 {
    from.saturating_add(u64::try_from(limit).unwrap_or(u64::MAX).saturating_mul(8))
}

/// The guess the decode makes, cut at `reached`, the last place it reached
/// that a decode may resume at — by a bound where `cut`.
fn truncated(decode: &Decode, reached: Reached, cut: bool) -> Guess {
    Guess { cut, ..guess(decode, reached.point, reached.at, decode.floor) }
}

/// The guess a decode makes standing at `stop`, plaintext offset `at`, its
/// member begun at plaintext offset `floor` where that was inside it.
fn guess(decode: &Decode, stop: Point, at: u64, floor: Option<u64>) -> Guess {
    let end = match stop {
        Point::Block(_) => {
            let from = at.saturating_sub(WINDOW_SIZE as u64).max(floor.unwrap_or(0));
            (from..at).map(|i| decode.value(i)).collect()
        }
        // Nothing of the history reaches past a member's start.
        Point::Member(_) | Point::End => Vec::new(),
    };
    let fresh = floor.is_some() || !matches!(stop, Point::Block(_));
    Guess { start: decode.start, stored: decode.stored, stop, len: at, end, fresh, cut: false }
}

#[cfg(test)]
mod tests;
