//! The chunked read loop: a [`Scanner`] driven over a source a chunk at a
//! time, the one line straddling each chunk boundary carried across it up to
//! the line bound ([`ReadOptions::line_bound`]). Every serial pass reads through
//! [`ChunkedScanner`] — the preamble scan here ([`scan`]), `pgdt_mapping`'s
//! forward pass and statistics back-fill, and `pgdt_query`'s replay.

mod line;
mod options;
mod piece;
mod streamed;

use std::future::Future;
use std::num::NonZeroU64;
use std::ops::ControlFlow;
use std::task::{Context, Poll, Waker};

use bytes::Bytes;

use self::line::CarriedLine;
pub use self::line::LineMapping;
pub use self::options::{ReadOptions, ScanOptions, announce_read_loop};
#[cfg(any(test, feature = "test-support"))]
pub use self::options::{with_checkpoint_spacing, with_line_bound};
pub use self::piece::{ChunkedRunPiece, RunChunk, RunPieceEvents};
pub use self::streamed::{FieldFold, StreamedLine};
use super::run::{INSERT_INTO, opened_table};
use super::{Event, Excess, RUN_ROW_FACTOR, RunLine, RunRow, Scanner, Unwritten};
use crate::insert::DeclaredColumn;
use pgdt_core::internal::delimiters;
use pgdt_core::{Error, Holding, Position, Result};
use pgdt_io::{
    Admission, AtHand, BlockingRead, Decoded, Draw, Extent, Holder, OwnedSource, ReadingRun,
    internal::{ReaderThread, memory_budget_display},
};
use pgdt_model::{FileLine, StandardStrings};

/// Which of a chunk's two spans is being scanned. The carry pass comes first:
/// the straddling line, then the rest of the chunk in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkPass {
    /// The line straddling the chunk's front edge — what was carried over
    /// from the previous chunk, completed by this one's first line-terminated
    /// prefix. The bytes a read loop copies, beside a field held whole.
    Carry,
    /// The rest of the chunk, scanned where the reader left it.
    InPlace,
}

/// The one line a chunked read loop has to carry across a chunk boundary —
/// [`ChunkedScanner`]'s, and an interior worker's over its piece
/// (`pgdt_mapping`'s `scan_partition`), so each reads a line once, read by
/// read, and any of it again only where the ledger has it give the line
/// up ([`give_up`](ChunkCarry::give_up)) or its scanner stops inside it, at a
/// tuple or a run's opening line (`docs/design/decisions.md`, "D189", "D191").
///
/// [`Scanner`] consumes whole lines, so whatever a chunk leaves
/// unconsumed is a **single unterminated line** — never more, since
/// [`next_event`](Scanner::next_event) stops only where it finds no
/// newline, but for a unit it holds (below), or a stop at a tuple or a
/// run's opening line, whose rest is read again. That is the entirety of what the next chunk needs joined to it,
/// so a chunk is scanned in two passes: the carry with the chunk's first
/// line-terminated prefix appended, then the chunk's remainder **where it
/// lies** (`docs/design/decisions.md`, "D23"). Per chunk that is one row's
/// worth of copying instead of the chunk's whole length.
///
/// **Handing the scanner two buffers within one chunk costs it nothing**:
/// `Scanner::base` is an absolute file offset, and each pass is
/// bracketed by [`take_consumed`](Scanner::take_consumed) exactly as a
/// single buffer's refill would be.
///
/// **The carry pass's line and what the passes leave over are two buffers**,
/// so a chunk's events may borrow the line while the in-place pass writes the
/// next chunk's carry; [`absorb`](Self::absorb) swaps the in-place pass's tail
/// in rather than copying it, and copies back only what a carry pass held.
///
/// **The line a carry pass scans is frozen and freed after its row**, never
/// kept at its high-water mark: [`absorb`](Self::absorb) hands the completed
/// line over as [`Bytes`] of the allocation it grew in, which a replay keeps
/// as one of its batch's blocks, so an unescaped value inside it is a view
/// rather than a copy ([`Passes::held`]), and the next chunk's absorb drops
/// this carry's reference. A pass whose lines run long holds one line's bytes,
/// not the longest line's twice for the rest of the pass
/// (`docs/design/decisions.md`, "D23").
///
/// **A line that outgrows its chunk moves to a mapping of its own**
/// ([`LineMapping`]), grown by remapping in huge-page steps and unmapped once
/// its last reference drops, so it holds what it has written and less than
/// one step whatever the allocator keeps; a
/// line no longer than a chunk stays in the carry's buffer
/// (`docs/design/decisions.md`, "D139").
///
/// The degenerate case is a chunk containing no newline at all: the whole of
/// it joins the carry, the in-place pass empty wherever there is a carry to
/// join — one arriving with none is handed over whole, finds no newline and
/// consumes nothing, there being no carry yet to base it against. That is the growth
/// [`ReadOptions::line_bound`] bounds ([`passes_bound`](Self::passes_bound)).
/// **Its carry pass is empty too**
/// short of the end of the file, since a span holding no newline is one the
/// scanner can neither consume nor emit anything from; handing it over anyway
/// would search the carried line again from its first byte at every chunk it
/// spans, quadratic in the line.
///
/// **A row whose reader reads nothing past its count is streamed instead**
/// ([`streams`](Passes::streams)): once a whole chunk after the one it began
/// in passes without ending such a row, the carry keeps no byte of it, only
/// what its end needs — its
/// length and how it ends — and its fields' count (`StreamedLine`), which
/// a reader holds to its header's width; and the chunk that ends it, or
/// the file's end, hands it to the carry pass in place of a held line. A
/// reader folding some of its fields ([`FieldFold`]) is handed each run of
/// a field's bytes as they go by, and a field it holds whole once, grown as
/// a long line is. So a pass decoding no field holds no line once a whole
/// chunk passes inside it,
/// and a census holds only the fields it decodes
/// (`docs/design/decisions.md`, "D138").
///
/// **What it holds past its chunk is drawn from the run's ledger**, where its
/// read loop is handed one, before each chunk is absorbed ([`draw_absorbed`]), and dropped and read again
/// where an earlier line needs the room ([`give_up`](Self::give_up))
/// (`docs/design/decisions.md`, "D157", "D158") — with the rows an `INSERT`
/// run writes beside a line of it ([`writes_rows`](Self::writes_rows), "D187").
///
/// **A unit its scanner holds is carried with the lines after it**
/// (`Scanner::hold`), so the buffer the scanner reads the unit's next
/// line in begins at the unit, and the unit's lines scanned already are not
/// scanned again ([`Scanner::ahead`]). **While a carry pass leaves one,
/// the read's rest is not scanned in place**: it is the next chunk
/// (`Passes::kept`), and the next absorb copies the unit into the line's
/// buffer, after the draw for it, where a pass over another line left it, as
/// what a carry pass left of its line is; one left in the line's own buffer
/// is carried on there, its consumed front dropped. The next chunk joins the line whole where the two fit the chunk
/// term, and otherwise to its first LF, the rest of it kept again, the carry
/// pass scanning the line where it grew; so each byte is scanned once, and
/// copied a bounded number of times rather than once a chunk, however many
/// chunks or lines a unit spans. **It is held to
/// the bound and drawn on the ledger as a line is**, to the LF ending what
/// it holds: past the chunk term nothing after that LF joins it, and within
/// it the bound is out of reach and the draw zero. Left by the in-place
/// pass, it is drawn for at the next chunk, as a tail is. A carry pass over
/// a unit's line hands out no frozen line ([`ChunkEvents::held`]): a unit's
/// reader copies what it reads (`docs/design/decisions.md`, "D173").
///
/// **What it carries between two chunks is one `Leftover`**, matched whole
/// both by what it says it will hold once it absorbs the next
/// ([`charge_absorbing`](Self::charge_absorbing)) and by the absorb itself
/// ([`absorb`](Self::absorb)), so a draw cannot price one case while the
/// absorb takes another (`docs/design/decisions.md`, "D158").
#[derive(Debug)]
pub struct ChunkCarry {
    /// What the last chunk's passes left for the next, and where it lies.
    left: Leftover,
    /// The line being carried, extended by [`absorb`](Self::absorb) with the
    /// chunk bytes that complete it, and grown chunk by chunk while no chunk
    /// does ([`Leftover::Waiting`]). Never written while the chunk is scanned.
    line: CarriedLine,
    /// The current chunk's carry pass: `line` frozen once a chunk completes
    /// it or the file ends, but for one carrying a unit, empty while it waits.
    held: Bytes,
    /// What the in-place pass left unconsumed ([`Leftover::Tail`]): the start
    /// of the next chunk's line.
    tail: Vec<u8>,
    /// Whether the line carried into the next chunk is a row whose reader
    /// holds none of its bytes, so it may be streamed.
    streams: bool,
    /// The field of a streamed row its fold holds whole, until it ends.
    field: CarriedLine,
    /// Whether the line carried into the next chunk may write an `INSERT`
    /// run's rows beside it, as its scanner last said.
    run_line: RunLine,
    /// Where the last chunk absorbed stands in its two passes.
    passes: PassState,
}

/// **Where an absorbed chunk's two passes stand**, apart from its bytes: what
/// [`absorb`](ChunkCarry::absorb) found of the chunk, and what its passes
/// have recorded since. Kept in the carry, so the passes handed out again
/// ([`ChunkCarry::passes`]) are the ones its read loop left: a loop scanning
/// a chunk across jobs resumes them (`docs/design/decisions.md`, "D281").
#[derive(Debug, Clone, Copy, Default)]
struct PassState {
    /// Where in the chunk the in-place pass begins.
    split: usize,
    /// Whether the carry pass scans a unit's line where it lies, joined by
    /// the chunk whole or to its first LF.
    unit: bool,
    /// Whether the rest is not scanned in place but kept as the next chunk:
    /// the carry pass left a unit its scanner holds, or either pass's scanner
    /// stopped at a tuple or a run's opening line.
    keeps: bool,
    line_waits: bool,
    /// The streamed row this chunk ended, which the carry pass hands out.
    ended: Option<StreamedLine>,
    /// Bytes of a row still being streamed.
    streaming: usize,
    line_eof: bool,
    eof: bool,
}

/// **What a carry's last chunk left for the next**: nothing, a line in exactly
/// one of the three places a chunk's passes can leave one, or a row being
/// streamed. One value, so no two of them are ever carried at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leftover {
    /// Nothing: the last chunk's passes consumed every byte.
    Nothing,
    /// What the carry pass left of its line, `held` from `used` on, of which
    /// it scanned `ahead` bytes: a unit its scanner holds and the lines after
    /// it, the read's rest kept as the next chunk.
    Held { used: usize, ahead: usize },
    /// A line no chunk has ended yet, in `line`, or one given up and read back.
    Waiting,
    /// What the in-place pass left, in `tail`, of which it scanned `ahead`
    /// bytes, a unit its scanner holds and the lines after it.
    Tail { ahead: usize },
    /// A row being streamed, no chunk having ended it yet, its field held
    /// whole in `field`.
    Streamed(StreamedLine),
    /// What the scanner left unconsumed of a pass over `line`: `line` from
    /// `from` on, of which it scanned to `scanned`, a unit it holds and the
    /// lines after it where it scanned past `from`
    /// ([`Scanner::hold`]).
    Unit { from: usize, scanned: usize },
    /// Nothing, the scanner having stopped at a tuple or a run's opening
    /// line: what the passes held from its `(`, or that line's start, on is
    /// read again as the next chunk, and `line`, which
    /// may still hold some of it, is cleared at the next absorb
    /// ([`Passes::stop`]).
    Dropped,
}

impl Leftover {
    /// The bytes of what it left that the scanner scanned past the first it
    /// did not consume: a unit it holds and the lines after it, or none.
    fn ahead(self) -> usize {
        match self {
            Self::Held { ahead, .. } | Self::Tail { ahead } => ahead,
            Self::Unit { from, scanned } => scanned - from,
            Self::Nothing | Self::Waiting | Self::Streamed(_) | Self::Dropped => 0,
        }
    }
}

/// What a carry dropped at a ledger's asking ([`ChunkCarry::give_up`]): the
/// last bytes it had read, short of a CR a streamed row holds back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GivenUp {
    len: usize,
    /// The bytes read past them: a CR held back, or none.
    after: usize,
}

impl GivenUp {
    /// Where the bytes given up lie, the carry's next chunk being read from
    /// `read_pos`.
    pub fn range(&self, read_pos: u64) -> std::ops::Range<u64> {
        let end = read_pos - self.after as u64;
        end - self.len as u64..end
    }
}

/// **A reader's draws on its run's ledger**: its [`Holder`], and what it is
/// charged for the bytes its carry holds past its chunk — those bytes alone
/// where it holds no copy of them, as a parse does, or with what a query's
/// batch decodes beside them (`docs/design/decisions.md`, "D157") — and
/// whether its reader parks where the ledger asks it to
/// ([`parking`](Self::parking)).
pub struct Drawing<'a> {
    holder: &'a mut Holder,
    charge: &'a (dyn Fn(u64) -> u64 + Sync),
    parks: bool,
    /// What its reader keeps while parked ([`keeping`](Self::keeping)).
    kept: u64,
    /// The draw its reader's job began and did not meet ([`draw_here`]),
    /// which [`draw_absorbed`] takes up.
    begun: Option<Begun>,
    /// Where its reader has read its own rows ([`past_own`](Self::past_own)).
    past: Option<&'a PastOwn>,
}

/// **Where a piece's own rows end, its reader another's from there on**, over a
/// source saying which of its parcels are in memory: a read past there finds its
/// parcels in memory, decoded or being decoded by the piece they are, or is a decode
/// no reader is billed, which its reader draws for before it begins it
/// ([`Holder::hold_beside`]; `docs/design/decisions.md`, "D348").
#[derive(Debug, Clone)]
pub struct PastOwn {
    /// Which parcels are in memory, and what decoding one more holds.
    pub decoded: Decoded,
    /// Where its own rows end.
    pub from: u64,
}

/// What a read of a piece's is to be, asked before it is made
/// ([`PastOwn::reading`]).
pub enum Reading {
    /// Within its reader's term, or what its holder drew beside its line.
    Billed,
    /// Out of parcels in memory, which stay there until this drops.
    AtHand(AtHand),
    /// A decode of its own, to be drawn for first ([`draw_past_own`]).
    Decodes,
}

impl PastOwn {
    /// What a read of `range` is to be, `holder` drawing for its reader.
    pub fn reading(&self, holder: &Holder, range: std::ops::Range<u64>) -> Reading {
        if range.start < self.from || range.is_empty() || holder.beside() > 0 {
            return Reading::Billed;
        }
        self.decoded.at_hand(range).map_or(Reading::Decodes, Reading::AtHand)
    }
}

impl<'a> Drawing<'a> {
    /// `holder`'s draws, charged the bytes held alone.
    pub fn held(holder: &'a mut Holder) -> Self {
        Self { holder, charge: &held_alone, parks: false, kept: 0, begun: None, past: None }
    }

    /// `holder`'s draws, charged `charge` of the bytes held.
    pub fn charged(holder: &'a mut Holder, charge: &'a (dyn Fn(u64) -> u64 + Sync)) -> Self {
        Self { holder, charge, parks: false, kept: 0, begun: None, past: None }
    }

    /// These draws, taking up `begun`, the draw [`draw_here`] began in its
    /// reader's job and left to the runtime, where it began one.
    pub fn begun(self, begun: Option<Begun>) -> Self {
        Self { begun, ..self }
    }

    /// These draws, their reader standing where it reads before each and
    /// parking where the ledger asks it to ([`Holder::park`]), so a line
    /// alone past the room is held in what it gives back
    /// (`docs/design/decisions.md`, "D163").
    pub fn parking(self) -> Self {
        Self { parks: true, ..self }
    }

    /// These draws [`parking`](Self::parking), their reader keeping `kept`
    /// bytes while parked — a replay's batch, its views re-owned — which
    /// come off what its park gives back (`Holder::park`,
    /// `docs/design/decisions.md`, "D163").
    pub fn keeping(self, kept: u64) -> Self {
        Self { parks: true, kept, ..self }
    }

    /// These draws, a piece's whose reader is another's `past` its own rows, where
    /// its source says which of its parcels are in memory: what it reads there by a
    /// decode of its own is drawn for beside its line.
    pub fn past_own(self, past: Option<&'a PastOwn>) -> Self {
        Self { past, ..self }
    }

    /// These draws, for one before the one they are for.
    fn before(&mut self) -> Drawing<'_> {
        let Self { holder, charge, parks, kept, past, .. } = self;
        Drawing { holder, charge: *charge, parks: *parks, kept: *kept, begun: None, past: *past }
    }
}

/// The charge of bytes held with no copy beside them.
fn held_alone(bytes: u64) -> u64 {
    bytes
}

/// **What a reader holding `held` bytes past its chunk is charged**,
/// `charged` its charge for a line its reader reads: that, or where the line
/// writes an `INSERT` run's rows ([`ChunkCarry::writes_rows`]), the bytes
/// held and the rows its reader reads in their place, charged as that line,
/// at [`RUN_ROW_FACTOR`] times the bytes held — so a pass draws three times
/// a held unit, and a query a held unit and twice it at its factor
/// (`docs/design/decisions.md`, "D187"). The one formula a read loop's draw
/// and a query's line charge are read off.
pub fn held_charge(held: u64, rows: bool, charged: impl Fn(u64) -> u64) -> u64 {
    match rows {
        true => held.saturating_add(charged(held.saturating_mul(RUN_ROW_FACTOR))),
        false => charged(held),
    }
}

/// **Draw from `drawing` what `carry` will hold past its chunk once it
/// absorbs `chunk`**, the bytes a read loop read from `read_pos` in what
/// `within` is in, before it absorbs them, an `INSERT` run's rows beside it
/// ([`held_charge`], "D187"): the line it carries, or the field of a streamed row its fold holds whole,
/// keyed by where that starts ([`ChunkCarry::holding_from`]), or nothing,
/// which returns the last draw (`docs/design/decisions.md`, "D157",
/// "D158"). What it holds is `absorbing`, measured where the chunk was read
/// ([`ChunkCarry::absorbing`]), so a reader reading and scanning on a thread
/// of its own touches the chunk there alone, and reads again through `reads`
/// whatever it drops (`docs/design/decisions.md`, "D281").
///
/// **A draw that waits holds no chunk it was handed, and no parcel its read
/// holds** ([`ReaderThread::let_go`]): `chunk` is dropped and read again once
/// the draw is admitted, and a [`ChunkedScanner`] let the
/// read before it go first, so a reader waiting on an earlier line never
/// keeps a pooled buffer that line's reader needs (`docs/design/decisions.md`,
/// "D5"). **A reader told to give up what it holds of a line drops it**
/// ([`ChunkCarry::give_up`]) **and `chunk`**, waits to be admitted again —
/// holding nothing, no later line can ask it — and reads those bytes again
/// from the source, a chunk at a time, then `chunk`; a re-read costs time,
/// never an answer. **A draw past the ledger's floor fails the read**
/// ([`Error::LineOutgrowsMemory`]), naming where what it holds begins
/// (`docs/design/decisions.md`, "D161").
///
/// **A [`parking`](Drawing::parking) reader asked to park drops `chunk`
/// first**, parks holding none of it, and reads it again as it resumes
/// (`docs/design/decisions.md`, "D163"). What it measured of `chunk` stands:
/// the bytes read again are the bytes it measured, at the same place.
///
/// **A row's `excess` is drawn beside what it holds**, charged as a line its
/// reader reads, where its scanner stopped at the tuple writing it: `chunk`
/// then begins at the tuple's `(`, what the carry held from it given up, so
/// the draw is keyed there, and a draw that waits drops `chunk` and reads it
/// again from there (`docs/design/decisions.md`, "D189").
///
/// **Where the line it carries writes a run's rows, it draws no less than
/// the rows a line within its chunk writes** ([`ChunkCarry::writes_rows`],
/// [`line_rows`]), charged as a line its reader reads, keyed where what it
/// holds begins, a held line's charge passing them: the term a query carves
/// for each reader ("D190"), released by the first chunk absorbed outside a
/// run, whose scanner stops at a run's opening line to draw it ("D191").
///
/// **What it dropped it reads again by a decode it drew for**, where its reader is
/// another's by then ([`Drawing::past_own`]): of `chunk`, unless its parcels are in
/// memory; of a line given up, whichever are, more of them than it could keep there.
/// Reading nothing then, it draws for that beside what it holds, and may be told to
/// give up again (`docs/design/decisions.md`, "D348").
///
/// **A draw its reader's job began is taken up where the job left it**
/// ([`Drawing::begun`]): its reader stood there already, and a draw found
/// pending there is the one awaited here, its line waiting under its key
/// throughout (`docs/design/decisions.md`, "D281").
pub async fn draw_absorbed(
    carry: &mut ChunkCarry,
    drawing: Drawing<'_>,
    reads: &ReaderThread<'_>,
    (within, read_pos): (&Position, u64),
    chunk: &mut Bytes,
    absorbing: Absorbing,
    excess: Option<Excess>,
) -> Result<()> {
    let Drawing { holder, charge: charged, parks, kept, mut begun, past } = drawing;
    let len = chunk.len();
    if begun.is_none() && parks && holder.stand(within.at(read_pos)) {
        reads.let_go(chunk);
        holder.park(reads.source(), kept).await;
    }
    let Absorbing { held, start, rows } = absorbing;
    let drawn = absorbing_charge(held, rows, excess, charged);
    debug_assert!(excess.is_none_or(|excess| excess.offset == start), "a row's excess at its `(`");
    let charge = Charge::of(drawn, within.at(start), carry);
    let mut given: Option<GivenUp> = None;
    // What keeps the parcels it reads again in memory while it does.
    let _at_hand = loop {
        while admitted(holder, &charge, (reads, chunk), begun.take()).await? == Admission::GiveUp {
            // Holding nothing past its chunk, or given up already, it has nothing
            // to give up. Dropped whether or not the draw anew waits: one admitted
            // at once would hold it beside each read restoring the line ("D5").
            if held > 0 && given.is_none() {
                given = Some(carry.give_up());
                reads.let_go(chunk);
            }
        }
        let missing = if chunk.len() < len { len as u64 } else { 0 };
        let reading = match past {
            Some(past) if given.is_some() && read_pos >= past.from && holder.beside() == 0 => {
                Reading::Decodes
            }
            Some(past) => past.reading(holder, read_pos..read_pos + missing),
            None => Reading::Billed,
        };
        match (reading, past) {
            (Reading::Decodes, Some(past)) => holder.hold_beside(past.decoded.bytes()),
            (reading, _) => break reading,
        }
    };
    if let Some(given) = given {
        let range = given.range(read_pos);
        let step = carry.line.outgrows().max(1) as u64;
        let mut at = range.start;
        while at < range.end {
            let want = step.min(range.end - at);
            carry.restore(&reads.read_range(at, want as usize).await?);
            at += want;
        }
    }
    if chunk.len() < len {
        *chunk = reads.read_range(read_pos, len).await?;
    }
    Ok(())
}

/// **Draw for the decode a piece's next read would make past its own rows**, `len`
/// bytes at `read_pos`, before it is made and with nothing read in hand
/// ([`Drawing::past_own`]): beside what `carry` holds of its line, which it may be
/// told to give up as any draw may ([`draw_absorbed`]), `fold` what a streamed row's
/// fields go to. What it answers is held while the read is made, so that one drawn
/// for nothing decodes nothing.
pub fn draw_past_own<'a>(
    carry: &'a mut ChunkCarry,
    drawing: Drawing<'a>,
    reads: &'a ReaderThread<'_>,
    (within, read_pos): (&'a Position, u64),
    len: usize,
    fold: Option<&dyn FieldFold>,
) -> impl Future<Output = Result<Reading>> + Send + use<'a> {
    let next = read_pos..read_pos + len as u64;
    let reading = drawing.past.map_or(Reading::Billed, |past| past.reading(drawing.holder, next));
    // Measured here: a fold is its reader's thread's, and crosses no wait.
    let draws = match (&reading, drawing.past) {
        (Reading::Decodes, Some(past)) => {
            drawing.holder.hold_beside(past.decoded.bytes());
            Some((drawing, carry.absorbing(read_pos, &[], false, fold)))
        }
        _ => None,
    };
    async move {
        let Some((drawing, absorbing)) = draws else { return Ok(reading) };
        let (at, nothing) = ((within, read_pos), &mut Bytes::new());
        draw_absorbed(carry, drawing, reads, at, nothing, absorbing, None).await?;
        Ok(Reading::Billed)
    }
}

/// **What a carry will hold past its chunk once it absorbs one**, measured
/// of the chunk where it was read ([`ChunkCarry::absorbing`]) and drawn for
/// on the runtime ([`draw_absorbed`]).
#[derive(Debug, Clone, Copy)]
pub struct Absorbing {
    /// The bytes held past the chunk ([`ChunkCarry::charge_absorbing`]).
    held: u64,
    /// Where they start ([`ChunkCarry::holding_from`]).
    start: u64,
    /// The rows a line within its chunk writes, where its line writes a
    /// run's ([`line_rows`]).
    rows: Option<u64>,
}

/// **What a reader absorbing a chunk draws**: `held` bytes past its chunk
/// as [`held_charge`] charges them, with a run's rows where its line writes
/// them, `rows` its line's rows — `RUN_ROW_FACTOR` times its chunk —
/// charged as a line its reader reads, the larger of the two
/// (`docs/design/decisions.md`, "D191"), and a row's `excess` charged as a
/// line beside them ("D189") — `None` where it holds none of them, which
/// returns its last draw.
fn absorbing_charge(
    held: u64,
    rows: Option<u64>,
    excess: Option<Excess>,
    charged: impl Fn(u64) -> u64,
) -> Option<Drawn> {
    let line = match held {
        0 => 0,
        held => held_charge(held, rows.is_some(), &charged),
    };
    let rows = rows.map_or(0, &charged);
    let charge = line.max(rows).saturating_add(excess.map_or(0, |excess| charged(excess.bytes)));
    NonZeroU64::new(charge).map(|charge| Drawn { charge, rows: rows > line })
}

/// **A charge [`absorbing_charge`] answers**, and whether a run's rows set
/// it rather than a line: what its refusal says it could not hold.
#[derive(Debug, Clone, Copy)]
struct Drawn {
    charge: NonZeroU64,
    rows: bool,
}

impl Drawn {
    /// What this charge is for, of what `carry` holds: a run's
    /// statements named by the table its opening line names, where the
    /// carry holds that line, and by the scanner's run otherwise
    /// ([`Error::in_run_of`]).
    fn holding(self, carry: &ChunkCarry) -> Holding {
        match self.rows {
            false => Holding::Line,
            true => Holding::Rows { table: carry.opened_table() },
        }
    }
}

/// What a holder draws for: the line or run at `start`, and what it holds, `None`
/// where that is nothing past its chunk.
struct Charge {
    start: Position,
    charge: Option<(NonZeroU64, Holding)>,
}

impl Charge {
    /// `drawn`, for what `carry` holds from `start` on ([`Drawn::holding`]).
    fn of(drawn: Option<Drawn>, start: Position, carry: &ChunkCarry) -> Self {
        Self { start, charge: drawn.map(|drawn| (drawn.charge, drawn.holding(carry))) }
    }

    /// `holder`'s draw of it, with what it holds beside its line: `None` where it
    /// holds neither, which returns its last draw.
    fn begin(&self, holder: &mut Holder) -> Option<Draw> {
        let start = self.start.clone();
        let draw = match &self.charge {
            Some((charge, _)) => Some(holder.begin(start, *charge)),
            None => holder.begin_beside(start),
        };
        if draw.is_none() {
            holder.release();
        }
        draw
    }
}

/// **The rows a line within a `chunk` writes of an `INSERT` run**, at most
/// [`RUN_ROW_FACTOR`] times it but for a row's excess, held until its chunk's
/// events run out: the least a reader reading a run draws, before its
/// query's factor (`docs/design/decisions.md`, "D190", "D191").
pub fn line_rows(chunk: usize) -> u64 {
    (chunk as u64).saturating_mul(RUN_ROW_FACTOR)
}

/// `holder`'s draw of `charge`, `chunk` let go of where it waits, with the
/// parcel `reads` holds ([`ReaderThread::let_go`]), or its refusal where it
/// passes the ledger's floor: the draw its reader's job began, where `begun`
/// holds one, taken up where it was left.
async fn admitted(
    holder: &mut Holder,
    charge: &Charge,
    (reads, chunk): (&ReaderThread<'_>, &mut Bytes),
    begun: Option<Begun>,
) -> Result<Admission> {
    let admission = match begun {
        Some(Begun::Answered(admission)) => admission,
        begun => {
            let draw = match begun {
                Some(Begun::Waits(draw)) => Some(draw),
                _ => charge.begin(holder),
            };
            let Some(mut draw) = draw else { return Ok(Admission::Held) };
            let admission = match futures::poll!(&mut draw) {
                Poll::Ready(admission) => admission,
                Poll::Pending => {
                    reads.let_go(chunk);
                    (&mut draw).await
                }
            };
            holder.settle(&draw, admission);
            admission
        }
    };
    match (admission, &charge.charge) {
        (Admission::Refused(floor), Some((bytes, holding))) => {
            Err(holder.refusal(floor, charge.start.clone(), bytes.get(), holding.clone()))
        }
        (admission, _) => Ok(admission),
    }
}

/// **A draw its reader's job began and did not meet** ([`draw_here`]),
/// handed to the runtime to take up where the job left it ([`Drawing::begun`]).
#[derive(Debug)]
pub enum Begun {
    /// Pending where the job polled it, its line waiting under its key.
    Waits(Draw),
    /// Answered there otherwise than held: a give-up, or a refusal.
    Answered(Admission),
}

/// **What a draw tried in its reader's job came to** ([`draw_here`]).
#[derive(Debug)]
pub enum Here {
    /// It waited on nothing: the chunk is absorbed and scanned in the job.
    Met,
    /// It would wait, park or give up, or is refused: the job ends, and the
    /// runtime takes up the draw it began, where it began one, its reader
    /// standing where it reads ([`draw_absorbed`]).
    Ends(Option<Begun>),
}

/// **Draw from `drawing` in its reader's job what [`draw_absorbed`] would on
/// the runtime, where that waits on nothing**: its reader standing where it
/// reads, `read_pos`, and the draw of what its carry will hold past the chunk
/// `absorbing` measured, polled once where it was measured — the same draw,
/// keyed and ordered as on the runtime (`docs/design/decisions.md`, "D157").
/// Met, the job absorbs the chunk and scans on, so a reader's job runs on
/// across each chunk boundary where nothing waits; a draw that would wait,
/// park or give up ends the job, a pending one reaching the runtime still
/// registered ("D281"). The draw stays in this module: in one of its own it
/// makes a module cycle.
pub fn draw_here(
    drawing: Drawing<'_>,
    (within, read_pos): (&Position, u64),
    absorbing: Absorbing,
    excess: Option<Excess>,
) -> Here {
    let Drawing { holder, charge: charged, parks, begun, .. } = drawing;
    debug_assert!(begun.is_none(), "a draw begun twice");
    if parks && holder.stand(within.at(read_pos)) {
        return Here::Ends(None);
    }
    let Absorbing { held, start, rows } = absorbing;
    debug_assert!(excess.is_none_or(|excess| excess.offset == start), "a row's excess at its `(`");
    // What it is for is named by the runtime, where it is refused.
    let charge = absorbing_charge(held, rows, excess, charged).map(|drawn| drawn.charge);
    let charge = Charge { start: within.at(start), charge: charge.map(|c| (c, Holding::Line)) };
    let Some(mut draw) = charge.begin(holder) else { return Here::Met };
    // Polled where it was measured: pending, it is registered under its key,
    // and the runtime's poll, which follows, is the one that waits.
    match std::pin::Pin::new(&mut draw).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(admission) => {
            holder.settle(&draw, admission);
            match admission {
                Admission::Held => Here::Met,
                admission => Here::Ends(Some(Begun::Answered(admission))),
            }
        }
        Poll::Pending => Here::Ends(Some(Begun::Waits(draw))),
    }
}

/// The longest row a carry holds though it may stream it: a line no longer
/// can be the terminator, `\.` before a CR, which only the scanner tells
/// from a row.
const STREAM_AFTER_BYTES: usize = b"\\.\r".len();

impl ChunkCarry {
    /// A carry for a read loop asking for `chunk_size` bytes a read: a line
    /// longer than that leaves its buffer for a mapping of its own.
    pub fn new(chunk_size: usize) -> Self {
        Self {
            left: Leftover::Nothing,
            line: CarriedLine::new(chunk_size),
            held: Bytes::new(),
            tail: Vec::new(),
            streams: false,
            field: CarriedLine::new(chunk_size),
            run_line: RunLine::No,
            passes: PassState::default(),
        }
    }

    /// The same carry, its line read as `scanner` stands: a run's where it
    /// was resumed inside one, so its first chunk draws the run's line rows
    /// ([`writes_rows`](Self::writes_rows)).
    fn standing(mut self, scanner: &Scanner) -> Self {
        self.run_line = scanner.line_kind();
        self
    }

    /// [`Passes::carried`], between two chunks: the bytes ahead of the next
    /// chunk that its carry pass begins with.
    pub fn carried(&self) -> usize {
        match self.left {
            Leftover::Streamed(row) => row.len as usize,
            _ => self.carried_line().len(),
        }
    }

    /// **Whether the line it carries into the next chunk may write an
    /// `INSERT` run's rows beside it**, which what it holds past its chunk is then
    /// charged with ([`held_charge`]): a run's, or, outside a block and a
    /// run, one opening `INSERT INTO` — a line past its chunk holding its
    /// first bytes (`docs/design/decisions.md`, "D187").
    pub fn writes_rows(&self) -> bool {
        match self.run_line {
            RunLine::No => false,
            RunLine::Run => true,
            RunLine::Opens => self.carried_line().starts_with(INSERT_INTO),
        }
    }

    /// **The table the run opening line it carries names**, where it carries
    /// one whole enough to read the name off: what a refusal of the rows
    /// that line's statement writes names, its scanner standing outside the
    /// run it opens.
    fn opened_table(&self) -> Option<String> {
        match self.run_line {
            RunLine::Opens => opened_table(self.carried_line()),
            RunLine::No | RunLine::Run => None,
        }
    }

    /// **What a draw for absorbing `next`, read from `read_pos`, will
    /// charge** ([`Absorbing`]): what it holds past its chunk, where that
    /// starts, and a run's rows beside it — everything of `next` a draw reads,
    /// read where `next` was, so the draw itself reads none of it, and of the
    /// carry at most a run's opening line (`docs/design/decisions.md`, "D281").
    pub fn absorbing(
        &self,
        read_pos: u64,
        next: &[u8],
        eof: bool,
        fold: Option<&dyn FieldFold>,
    ) -> Absorbing {
        Absorbing {
            held: self.charge_absorbing(next, eof, fold),
            start: self.holding_from(read_pos, next, eof, fold),
            rows: self.writes_rows().then(|| line_rows(self.line.outgrows())),
        }
    }

    /// **What it holds past its chunk once it absorbs `next`**, in bytes, the
    /// read ending the file where `eof`: the line it carries, completed by
    /// `next`'s first line-terminated prefix or joined by the whole of it, a
    /// unit its scanner holds and the lines after it, joined as
    /// `unit_join` says (D173), or the field of a streamed row its fold holds whole, grown to `next`'s
    /// first delimiter — nothing for a row `next` starts streaming but the
    /// field `fold` holds whole across their boundary, or, for a line held
    /// past its chunk before its block streamed rows, the line and `next`
    /// whole (`starting_field`) — and zero where that is no longer than a
    /// chunk, which the reader's own term holds. So a row a pass streams is
    /// otherwise never drawn for (`docs/design/decisions.md`, "D158"). A held
    /// field still empty past a CR the fold held back is charged zero, though
    /// `next` grows it to that CR and a chunk.
    pub fn charge_absorbing(&self, next: &[u8], eof: bool, fold: Option<&dyn FieldFold>) -> u64 {
        let (held, _) = self.holding(next, eof, fold);
        if held > self.line.outgrows() { held as u64 } else { 0 }
    }

    /// What it holds past its chunk once it absorbs `next`
    /// ([`charge_absorbing`](Self::charge_absorbing)), uncapped, and how many
    /// of those bytes lie before `next`.
    fn holding(&self, next: &[u8], eof: bool, fold: Option<&dyn FieldFold>) -> (usize, usize) {
        match self.left {
            Leftover::Nothing | Leftover::Dropped => (0, 0),
            Leftover::Streamed(_) if self.field.is_empty() => (0, 0),
            Leftover::Streamed(row) => {
                let before = self.field.len() + usize::from(row.cr);
                (before + memchr::memchr2(b'\t', b'\n', next).unwrap_or(next.len()), before)
            }
            // A unit and the lines after it, and what of `next` joins them.
            left if left.ahead() > 0 => {
                let carried = self.carried();
                (carried + self.unit_join(carried, next), carried)
            }
            Leftover::Unit { from, .. } if from == self.line.len() => (0, 0),
            Leftover::Held { .. }
            | Leftover::Waiting
            | Leftover::Tail { .. }
            | Leftover::Unit { .. } => {
                let line = self.carried_line();
                let newline = memchr::memchr(b'\n', next);
                if self.streams_from(line.len(), next.len(), newline.is_none(), eof) {
                    return self.starting_field(line, next, fold);
                }
                (line.len() + newline.map_or(next.len(), |nl| nl + 1), line.len())
            }
        }
    }

    /// **The bytes of `next` that join a unit its scanner holds**, `carried`
    /// bytes of it and the lines after it: the whole of `next` where the two
    /// fit the chunk term, and otherwise its first line-terminated prefix,
    /// or the whole of it where it holds no LF — so a unit past the term is
    /// held, measured and drawn for to the LF ending what it holds, as a
    /// carried line is, and within it the bound is out of reach and the draw
    /// zero (`docs/design/decisions.md`, "D173"). Not drawn for the read's
    /// rest at once and joined a line at a time under that, which charges a
    /// chunk ahead of the holds; nor a kept rest alone run on in its job, a
    /// special case on whether a read is kept where D281's is whether its
    /// boundary waits.
    fn unit_join(&self, carried: usize, next: &[u8]) -> usize {
        if carried + next.len() <= self.line.outgrows() {
            return next.len();
        }
        memchr::memchr(b'\n', next).map_or(next.len(), |nl| nl + 1)
    }

    /// **Whether the row it carries, `line` bytes so far, streams from the
    /// next chunk on**, `next_len` bytes long, ending no line where
    /// `unfinished`: its block streams rows, a whole chunk passes inside it
    /// short of the file's end, and it is longer than the terminator
    /// (`docs/design/decisions.md`, "D138").
    fn streams_from(&self, line: usize, next_len: usize, unfinished: bool, eof: bool) -> bool {
        unfinished && !eof && self.streams && line + next_len > STREAM_AFTER_BYTES
    }

    /// The field of the row it carries, `line`, that `fold` holds whole as
    /// the row starts streaming over `next`, and how many of its bytes lie
    /// before `next`: the one the line's last delimiter opens, to `next`'s
    /// first, or none where it holds no such field. Any other field it holds
    /// lies in the line or in `next`, each within a chunk — but for a line
    /// held past its chunk before its reader streamed its rows, charged as a
    /// line joined whole, an upper bound.
    fn starting_field(
        &self,
        line: &[u8],
        next: &[u8],
        fold: Option<&dyn FieldFold>,
    ) -> (usize, usize) {
        if line.len() > self.line.outgrows() {
            return (line.len() + next.len(), line.len());
        }
        match fold {
            Some(fold) if fold.holds(delimiters(line)) => {
                let before =
                    memchr::memrchr(b'\t', line).map_or(line.len(), |tab| line.len() - tab - 1);
                (before + memchr::memchr(b'\t', next).unwrap_or(next.len()), before)
            }
            _ => (0, 0),
        }
    }

    /// The line carried into the next chunk, wherever the last one's passes
    /// left it: what its carry pass left of its line, the line still
    /// waiting, or the in-place pass's tail — empty where it carries none,
    /// or streams a row.
    fn carried_line(&self) -> &[u8] {
        match self.left {
            Leftover::Held { used, .. } => &self.held[used..],
            Leftover::Waiting => self.line.bytes(),
            Leftover::Tail { .. } => &self.tail,
            Leftover::Unit { from, .. } => &self.line.bytes()[from..],
            Leftover::Nothing | Leftover::Streamed(_) | Leftover::Dropped => &[],
        }
    }

    /// **Whether absorbing `next` carries the line it holds past `bound`**:
    /// the line, measured to its LF where `next` holds one, or else to
    /// `next`'s end, which no terminator or later byte shortens — so a line
    /// is refused exactly where it is longer than `bound`, its terminator
    /// included, and before it is held past it
    /// (`docs/design/decisions.md`, "D164"). A line `next` holds whole is no
    /// longer than `next`, which [`ReadOptions::chunk`] keeps within the
    /// bound.
    pub fn passes_bound(&self, next: &[u8], bound: usize) -> bool {
        let carried = self.carried();
        carried > 0 && carried + memchr::memchr(b'\n', next).map_or(next.len(), |nl| nl + 1) > bound
    }

    /// Where what it holds past its chunk once it absorbs `next` starts in
    /// the file, `next` being read from `read_pos` ([`charge_absorbing`](Self::charge_absorbing)):
    /// the field of a streamed row its fold holds whole, or of a row `next`
    /// starts streaming, or else the line — what a draw for it is keyed by,
    /// so a row's next held field is a line of its own to the ledger.
    pub fn holding_from(
        &self,
        read_pos: u64,
        next: &[u8],
        eof: bool,
        fold: Option<&dyn FieldFold>,
    ) -> u64 {
        read_pos - self.holding(next, eof, fold).1 as u64
    }

    /// **Drop what it holds of the line it carries**, a ledger having asked
    /// for it (`docs/design/decisions.md`, "D157"): the field of a streamed
    /// row its fold holds whole, or else the line itself, keeping what it
    /// counted of a streamed row. Answers where those bytes lie, for
    /// [`restore`](Self::restore) to take back once they are read again.
    pub fn give_up(&mut self) -> GivenUp {
        let given = match self.left {
            Leftover::Nothing | Leftover::Dropped => GivenUp { len: 0, after: 0 },
            Leftover::Streamed(row) => {
                let given = GivenUp { len: self.field.len(), after: usize::from(row.cr) };
                self.field.clear();
                given
            }
            // Read back into `line`: a unit with the scanner's place in it
            // kept, or else where a line no chunk has ended waits.
            left @ (Leftover::Held { .. }
            | Leftover::Waiting
            | Leftover::Tail { .. }
            | Leftover::Unit { .. }) => {
                let given = GivenUp { len: self.carried(), after: 0 };
                self.held = Bytes::new();
                self.line.clear();
                self.tail.clear();
                self.left = match left.ahead() {
                    0 => Leftover::Waiting,
                    ahead => Leftover::Unit { from: 0, scanned: ahead },
                };
                given
            }
        };
        debug_assert!(given.len > 0, "a carry gives up only what it holds");
        given
    }

    /// Take back the next `bytes` of what [`give_up`](Self::give_up)
    /// dropped, read again from where it said they lie.
    pub fn restore(&mut self, bytes: &[u8]) {
        match self.left {
            Leftover::Streamed(_) => self.field.extend(bytes),
            left => {
                debug_assert!(
                    matches!(left, Leftover::Waiting | Leftover::Unit { from: 0, .. }),
                    "a carry restores only what it gave up"
                );
                self.line.extend(bytes);
            }
        }
    }

    /// The bytes this carry keeps between two chunks: the buffers it reuses,
    /// the length of the line it still references and the field it holds.
    #[cfg(test)]
    pub(super) fn allocated(&self) -> usize {
        self.line.allocated() + self.tail.capacity() + self.held.len() + self.field.allocated()
    }

    /// Take onto the carry whatever prefix of `chunk` completes the line it
    /// holds, and hand out the chunk's two passes; a row it streams hands
    /// its fields to `fold`, where its reader folds them, the line carried
    /// in starting at file offset `line_start`.
    ///
    /// With nothing carried the in-place pass begins at `0` — the chunk is
    /// scanned whole, where it lies. With a carry and no newline anywhere in
    /// `chunk`, it begins at `chunk.len()`, and the carry is left unfinished but
    /// at the file's end.
    pub fn absorb<'a>(
        &'a mut self,
        chunk: &'a [u8],
        eof: bool,
        line_start: u64,
        fold: Option<&mut dyn FieldFold>,
    ) -> Passes<'a> {
        self.take_in(chunk, eof, line_start, fold);
        self.passes(chunk)
    }

    /// [`absorb`](Self::absorb), its passes left to
    /// [`passes`](Self::passes).
    fn take_in(
        &mut self,
        chunk: &[u8],
        eof: bool,
        line_start: u64,
        mut fold: Option<&mut dyn FieldFold>,
    ) {
        // The line carried in is wherever the last passes left it: what a
        // carry pass left of its line is taken back, a tail the in-place pass
        // left becomes the line, and an unfinished line stays where it lies.
        let left = std::mem::replace(&mut self.left, Leftover::Nothing);
        // What a pass over the line left of it moves to the front, and a
        // unit the scanner holds is carried on as one: with the lines after
        // it, or else a line no chunk has ended.
        match left {
            Leftover::Held { used, .. } => self.line.extend(&self.held[used..]),
            Leftover::Tail { .. } => {
                // A line a pass over a unit released, all of it consumed.
                self.line.clear();
                self.line.swap_in(&mut self.tail);
            }
            Leftover::Unit { from, .. } => self.line.drop_front(from),
            // What a pass over the line left of it is read again.
            Leftover::Dropped => self.line.clear(),
            Leftover::Nothing | Leftover::Waiting | Leftover::Streamed(_) => {}
        }
        let left = match left {
            Leftover::Held { .. } | Leftover::Tail { .. } | Leftover::Unit { .. } => {
                match left.ahead() {
                    0 if self.line.is_empty() => Leftover::Nothing,
                    0 => Leftover::Waiting,
                    ahead => Leftover::Unit { from: 0, scanned: ahead },
                }
            }
            Leftover::Dropped => Leftover::Nothing,
            left => left,
        };
        // The last carry pass's line, freed here unless a batch kept it.
        self.held = Bytes::new();
        let mut ended = None;
        // Where in the chunk the in-place pass begins, and whether the chunk
        // ends no line the carry pass would scan.
        let (split, unfinished) = match left {
            Leftover::Nothing | Leftover::Dropped => (0, false),
            Leftover::Streamed(mut line) => {
                let newline = memchr::memchr(b'\n', chunk);
                let split = newline.map_or(chunk.len(), |nl| nl + 1);
                line.read(&chunk[..split], newline.is_some(), fold.as_deref_mut(), &mut self.field);
                if newline.is_some() || eof {
                    line.end(fold.as_deref_mut(), &mut self.field);
                    ended = Some(line);
                } else {
                    self.left = Leftover::Streamed(line);
                }
                (split, newline.is_none())
            }
            Leftover::Held { .. } | Leftover::Waiting | Leftover::Tail { .. } => {
                let newline = memchr::memchr(b'\n', chunk);
                let split = newline.map_or(chunk.len(), |nl| nl + 1);
                // A row a whole chunk passes inside, which its reader does not
                // read, is streamed from here: its bytes are folded in, not kept.
                if self.streams_from(self.line.len(), chunk.len(), newline.is_none(), eof) {
                    let mut line = StreamedLine::default();
                    if let Some(fold) = fold.as_deref_mut() {
                        fold.begin_row(line_start);
                    }
                    line.read(self.line.bytes(), false, fold.as_deref_mut(), &mut self.field);
                    line.read(chunk, false, fold, &mut self.field);
                    self.line.clear();
                    self.left = Leftover::Streamed(line);
                } else {
                    self.line.extend(&chunk[..split]);
                }
                (split, newline.is_none())
            }
            // A unit joined by the chunk, whole or to its first LF, which the
            // carry pass scans where the line grew.
            Leftover::Unit { .. } => {
                let split = self.unit_join(self.line.len(), chunk);
                self.line.extend(&chunk[..split]);
                (split, memchr::memchr(b'\n', &chunk[..split]).is_none())
            }
        };
        // Nothing in an unfinished line is consumable before the end of the
        // file, so it is not searched again (the type's docs), and it grows on
        // where it lies; one the carry pass scans is frozen, its allocation
        // handed over whole, but a unit's, scanned where it lies.
        let line_waits = unfinished && !eof;
        let unit = matches!(left, Leftover::Unit { .. });
        if line_waits && unit {
            self.left = left;
        } else if !self.line.is_empty() {
            if line_waits {
                self.left = Leftover::Waiting;
            } else if !unit {
                self.held = self.line.freeze();
            }
        }
        let streaming = match self.left {
            Leftover::Streamed(row) => row.len as usize,
            _ => 0,
        };
        self.passes = PassState {
            split,
            unit: unit && !line_waits,
            keeps: false,
            line_waits,
            ended,
            streaming,
            // The carry pass runs to the true end of the file only when
            // nothing of the chunk is left over for the in-place pass.
            line_eof: eof && split == chunk.len(),
            eof,
        };
    }

    /// **The passes of `chunk`, the chunk it last absorbed**, where they
    /// stand: as [`absorb`](Self::absorb) handed them out, with what they
    /// have recorded since.
    pub fn passes<'a>(&'a mut self, chunk: &'a [u8]) -> Passes<'a> {
        let Self { left, line, held, tail, streams, run_line, passes, .. } = self;
        let (held, line): (&'a Bytes, &'a CarriedLine) = (held, line);
        let scanned = match passes.line_waits || passes.unit {
            true => line.bytes(),
            false => held.as_ref(),
        };
        Passes {
            line: scanned,
            held,
            rest: &chunk[passes.split..],
            state: passes,
            streams,
            run_line,
            left,
            tail,
        }
    }
}

/// One absorbed chunk's two spans, and where each pass's unconsumed bytes go.
#[derive(Debug)]
pub struct Passes<'a> {
    line: &'a [u8],
    /// `line` frozen, where the carry pass scans it.
    held: &'a Bytes,
    rest: &'a [u8],
    /// Where they stand, the carry's, so they are handed out again as they
    /// were left ([`ChunkCarry::passes`]).
    state: &'a mut PassState,
    /// What the passes leave for the next chunk, as each records what it
    /// consumed.
    left: &'a mut Leftover,
    tail: &'a mut Vec<u8>,
    streams: &'a mut bool,
    run_line: &'a mut RunLine,
}

impl<'a> Passes<'a> {
    /// The line the carry pass scans, as the allocation holding it — empty
    /// where there is none, it waits for a chunk to end it, or it carries a
    /// unit. A replay keeps
    /// it beside the chunks its views point into.
    pub fn held(&self) -> &'a Bytes {
        self.held
    }

    /// The streamed row this chunk's carry pass hands out in place of a held
    /// line: one this chunk ended, or the file's end.
    pub fn streamed(&self) -> Option<StreamedLine> {
        self.state.ended
    }

    /// Say whether the line this chunk leaves for the next is a row whose
    /// reader holds none of its bytes — it reads none, or folds its fields
    /// as they go by ([`FieldFold`]) — which the carry may then stream once
    /// a whole chunk passes inside it. A row of a block whose rows are read whole is
    /// never streamed.
    pub fn streams(&mut self, streams: bool) {
        *self.streams = streams;
    }

    /// Say whether the line this chunk leaves for the next may write an
    /// `INSERT` run's rows, as its scanner stands ([`ChunkCarry::writes_rows`]).
    pub(crate) fn run_line(&mut self, run_line: RunLine) {
        *self.run_line = run_line;
    }

    /// The bytes `pass` scans, and whether they run to the true end of the
    /// file. A carry pass handing out a streamed row scans nothing.
    pub fn span(&self, pass: ChunkPass) -> (&'a [u8], bool) {
        match pass {
            ChunkPass::Carry if self.state.line_waits || self.state.ended.is_some() => (&[], false),
            ChunkPass::Carry => (self.line, self.state.line_eof),
            ChunkPass::InPlace if self.state.keeps => (&[], false),
            ChunkPass::InPlace => {
                // **The carry is spent here whenever this span has anything in
                // it**, and that is what keeps `Scanner::base` correct
                // across the switch of buffers: a line the scanner did not
                // finish would leave `base` short of the span's first byte, and
                // the in-place span would be mis-based by exactly the residue.
                // It holds because a line that gained a line-terminated prefix
                // is entirely consumable, and the only one that is not — a
                // chunk with no newline in it — took the whole chunk, leaving
                // this span empty; a carry pass leaving a held unit or a stop
                // keeps the rest, the arm above.
                debug_assert!(
                    !matches!(*self.left, Leftover::Held { .. }) || self.rest.is_empty(),
                    "an unfinished carry beside a non-empty in-place span mis-bases the scanner"
                );
                (self.rest, self.state.eof)
            }
        }
    }

    /// Record that the scanner consumed `used` bytes of `pass`'s span. After
    /// the in-place pass this is what makes the next chunk's carry: the tail
    /// the scanner could not finish — one line, or a unit it holds and the
    /// lines after it. A carry pass
    /// that scanned nothing — its line waits, or it hands out a streamed row —
    /// leaves what the absorb left.
    pub fn consumed(&mut self, pass: ChunkPass, used: usize) {
        self.consumed_ahead(pass, used, 0);
    }

    /// [`consumed`](Self::consumed), the scanner having scanned `ahead`
    /// bytes past the `used` it consumed: a unit it holds and the lines
    /// after it ([`Scanner::ahead`]), which the carry keeps — a carry
    /// pass's where it lies until the next absorb, and the
    /// read's rest as the next chunk ([`ChunkCarry`]).
    fn consumed_ahead(&mut self, pass: ChunkPass, used: usize, ahead: usize) {
        match pass {
            // A line no chunk has ended, or a unit waiting with it: nothing
            // was scanned, and what the absorb left stays.
            _ if self.state.line_waits => {}
            ChunkPass::Carry => {
                self.state.keeps = ahead > 0 && !self.rest.is_empty();
                if self.state.unit {
                    *self.left = Leftover::Unit { from: used, scanned: used + ahead };
                } else if used < self.held.len() {
                    debug_assert!(
                        ahead == 0 || used + ahead == self.held.len(),
                        "a carry pass scans its line whole"
                    );
                    *self.left = Leftover::Held { used, ahead };
                }
            }
            ChunkPass::InPlace if self.state.keeps => {}
            ChunkPass::InPlace if used < self.rest.len() => {
                self.tail.extend_from_slice(&self.rest[used..]);
                *self.left = Leftover::Tail { ahead };
            }
            ChunkPass::InPlace => {}
        }
    }

    /// The bytes at the end of the chunk its passes left unscanned, read
    /// again as the next chunk: the read's rest, behind a unit the carry
    /// pass left its scanner holding (`docs/design/decisions.md`, "D173").
    /// Known once the carry pass has recorded what it consumed.
    fn kept(&self) -> usize {
        if self.state.keeps { self.rest.len() } else { 0 }
    }

    /// **The scanner stopped at a tuple** in the pass now ending, scanning
    /// nothing past its `(`, or at a run's opening line
    /// (`Scanner::stopped`): the passes leave nothing,
    /// what they held from it on being read again as the next chunk, and the
    /// in-place pass, where it is the carry pass's, scans nothing
    /// (`docs/design/decisions.md`, "D189").
    fn stop(&mut self) {
        *self.left = Leftover::Dropped;
        self.state.keeps = true;
    }

    /// Bytes carried over into the next chunk, once both passes have recorded
    /// what they used: a single line's prefix, or a unit its scanner holds and
    /// the lines after it — for a row streaming across the boundary, the row's
    /// length so far, though the carry holds none of it — so a file whose lines
    /// and units fit stays flat here however large it is.
    pub fn carried(&self) -> usize {
        match *self.left {
            Leftover::Nothing => 0,
            Leftover::Held { used, .. } => self.held.len() - used,
            Leftover::Waiting => self.line.len(),
            Leftover::Tail { .. } => self.tail.len(),
            Leftover::Streamed(_) => self.state.streaming,
            // Left only where the carry pass scans the carry's line.
            Leftover::Unit { from, .. } => self.line.len() - from,
            Leftover::Dropped => 0,
        }
    }
}

/// A [`Scanner`] read a chunk at a time from `[position, end)` of a
/// source: the protocol every serial read loop follows, in one place.
///
/// **The end is given or found.** One given ([`new`](Self::new)) bounds every
/// read, which is strict ([`ByteRangeSource::read_range`](pgdt_io::ByteRangeSource::read_range)); one read to a
/// source's end whose extent is open ([`to_source_end`](Self::to_source_end))
/// is found by the read that answers short
/// ([`ByteRangeSource::read_at_most`](pgdt_io::ByteRangeSource::read_at_most)), and is [`end`](Self::end) from then on.
///
/// **A loop reads on a thread of its own** ([`read_on`](Self::read_on)),
/// draws on the runtime ([`draw_on`](Self::draw_on)), and feeds the chunk
/// on its thread ([`feed`](Self::feed)), draining its events
/// ([`ChunkEvents::next_event`]) in as many jobs as it awaits between, the
/// job they run out in reading the next chunk ([`read_here`](Self::read_here))
/// and, where its loop draws, drawing for it and scanning on where that
/// waits on nothing ([`draw_here`](Self::draw_here))
/// (`docs/design/decisions.md`, "D281"); a chunk is read on the runtime
/// only from a source declining the synchronous read.
/// What it does between two chunks — polling a cancellation, consulting a
/// dynamic filter — is its own. Once a chunk's events run out it asks
/// [`at_end`](Self::at_end) whether that chunk was the last. A chunk left
/// before its events run out is taken up again where it was left
/// ([`events`](Self::events)), or let go ([`let_go`](Self::let_go)) and put
/// down past ([`skip_to`](Self::skip_to)).
#[derive(Debug)]
pub struct ChunkedScanner {
    scanner: Scanner,
    carry: ChunkCarry,
    /// The chunk's scan, which an instrumented binary hears end once its
    /// events run out, on the thread its loop took the last of them on —
    /// or once its loop leaves it, before its chunk goes.
    #[cfg(feature = "introspect")]
    scanning: Option<pgdt_core::internal::Scanning>,
    /// The chunk last read, which its events borrow.
    chunk: Bytes,
    /// The end of `chunk` its passes left unscanned behind a unit its
    /// scanner holds, or from where it stopped ([`Passes::stop`]), which is
    /// the next chunk, read from no source ([`ChunkCarry`]); empty otherwise.
    kept: Bytes,
    /// Where the next chunk is read from: `kept`'s first byte, where it
    /// holds any.
    read_pos: u64,
    /// The next chunk, read and measured by the job its last chunk's events
    /// ran out in ([`read_here`](Self::read_here)), or that read's failure:
    /// what [`read_on`](Self::read_on) hands back in place of a job.
    next: Option<Result<(Bytes, Option<Absorbing>)>>,
    /// The draw for `next` its job began and left to the runtime
    /// ([`draw_here`](Self::draw_here)), which [`draw_on`](Self::draw_on)
    /// takes up.
    begun: Option<Begun>,
    /// Where the scan ends — `None` until a short read finds it.
    end: Option<u64>,
    /// Where a read begun before it ends, a run's piece's own reads
    /// ([`ChunkedRunPiece::own_reads_to`]).
    own_end: Option<u64>,
    chunk_size: usize,
    line_bound: usize,
    /// The widest window a run's checkpoints are placed in.
    spacing: u64,
    /// The pass of the chunk last handed out its events come from, `None`
    /// once they have run out: where [`events`](Self::events) resumes them.
    pass: Option<ChunkPass>,
    /// The file offset of the chunk last handed out.
    offset: u64,
    /// The file offset of the first byte of the line its carry pass scans.
    line_start: u64,
    /// The bytes of the carried line the scanner had scanned already.
    #[cfg(test)]
    ahead: usize,
    /// Which reader an instrumented binary hears scan each chunk
    /// ([`place`](Self::place)).
    #[cfg(feature = "introspect")]
    reader: pgdt_core::internal::Reader,
}

/// Where a [`ChunkedScanner`]'s next chunk comes from
/// ([`ChunkedScanner::next_read`]).
enum NextRead {
    /// The last read's rest, behind a unit its scanner holds or from where it
    /// stopped — or nothing, where its end is reached.
    Kept(Bytes),
    /// The `len` bytes at `at`, before the end it knows.
    Exact { at: u64, len: usize },
    /// Up to `len` bytes at `at`, a read short of them finding the end.
    AtMost { at: u64, len: usize },
}

impl ChunkedScanner {
    /// Read `scanner` on from its [`position`](Scanner::position) to
    /// `end`, which is the true end of what it scans — the file's, or a replay
    /// segment's block's — in `read`'s chunks, its lines held to its bound.
    pub fn new(scanner: Scanner, end: u64, read: ReadOptions) -> Self {
        Self::ending(scanner, Some(end), read)
    }

    /// Read `scanner` on to the end of a source whose extent is `extent`:
    /// [`new`](Self::new) where it is exact, and otherwise to wherever a read
    /// first answers short.
    pub fn to_source_end(scanner: Scanner, extent: Extent, read: ReadOptions) -> Self {
        Self::ending(scanner, extent.exact(), read)
    }

    fn ending(scanner: Scanner, end: Option<u64>, read: ReadOptions) -> Self {
        Self {
            carry: ChunkCarry::new(read.chunk()).standing(&scanner),
            read_pos: scanner.position(),
            scanner: scanner
                .held_to(read.line_bound())
                .spaced(read.checkpoint_spacing())
                .chunked(read.chunk()),
            chunk: Bytes::new(),
            kept: Bytes::new(),
            next: None,
            begun: None,
            end,
            own_end: None,
            chunk_size: read.chunk(),
            line_bound: read.line_bound(),
            spacing: read.checkpoint_spacing(),
            pass: None,
            offset: 0,
            line_start: 0,
            #[cfg(test)]
            ahead: 0,
            #[cfg(feature = "introspect")]
            reader: pgdt_core::internal::Reader::Serial,
            #[cfg(feature = "introspect")]
            scanning: None,
        }
    }

    /// Each chunk it hands out from now on heard as scanned by `reader`
    /// (`pgdt_core::instrument`'s placement): the serial loop where nothing
    /// says otherwise.
    #[cfg(feature = "introspect")]
    pub fn place(&mut self, reader: pgdt_core::internal::Reader) {
        self.reader = reader;
    }

    /// **`reader`'s next chunk, read on `thread`, its reader's own** — empty
    /// where nothing is left to read, so the last line is still scanned to
    /// the end: the read, and what is done with it where it was read — held
    /// to the bound, a line the chunk would carry past it refused before it
    /// is absorbed ([`Error::LineTooLong`]), and, where its loop `draws`,
    /// measured for its draw, a streamed row's fold beside it — one job
    /// there, `reader` going with it and coming back with the chunk
    /// (`docs/design/decisions.md`, "D281"). A read's error is returned as
    /// the source gave it. Not yet drawn for ([`draw_on`](Self::draw_on))
    /// nor fed ([`feed`](Self::feed)).
    ///
    /// **A chunk the job before read already is handed back with no job of
    /// its own** ([`read_here`](Self::read_here)), its failure as it failed.
    /// One read here — a reader's first, one after the leader puts its scanner
    /// down past what its workers read, a run piece's past its own reads that
    /// its job left to it, or a fetched source's — stays a read
    /// job then a scan job: the scan is the caller's,
    /// carried into this job in no reader (`docs/design/decisions.md`,
    /// "D280").
    pub async fn read_on<R: ReadsChunks>(
        mut reader: R,
        thread: &ReaderThread<'_>,
        draws: bool,
    ) -> Result<(R, Bytes, Option<Absorbing>)> {
        if let Some(next) = reader.chunked().0.next.take() {
            let (bytes, absorbing) = next?;
            debug_assert_eq!(absorbing.is_some(), draws, "read where it ran out as it reads here");
            return Ok((reader, bytes, absorbing));
        }
        let took = move |mut reader: R, bytes: Bytes, at_most: Option<usize>| {
            let absorbing = took_read(&mut reader, &bytes, at_most, draws)?;
            Ok::<_, Error>((reader, bytes, absorbing))
        };
        match reader.chunked().0.next_read() {
            NextRead::Kept(bytes) => thread.run(move || took(reader, bytes, None)).await?,
            NextRead::Exact { at, len } => {
                thread.read_then(at, len, move |bytes| took(reader, bytes, None)).await?
            }
            NextRead::AtMost { at, len } => {
                thread
                    .read_at_most_then(at, len, move |bytes| took(reader, bytes, Some(len)))
                    .await?
            }
        }
    }

    /// **`reader`'s next chunk, read in the job its last chunk's events ran
    /// out in**, through `read`, its source's read on that thread
    /// ([`ReaderThread::run_reading`]), and done with there as
    /// [`read_on`](Self::read_on) does with it, held for the next `read_on`
    /// to hand back: a chunk's scan to its end and the next chunk's read and
    /// measure are one synchronous stretch, so one job, and a chunk whose
    /// events run out costs its reader one (`docs/design/decisions.md`,
    /// "D281"). Nothing is read where the next chunk is the source's and
    /// `read` is `None`, a source declining its read there: `read_on` reads
    /// it on the runtime. Called only by a loop that reads again, never ahead
    /// of a chunk whose events are still to run out — the read before is let
    /// go first, as `read_on` lets it go ("D5").
    pub fn read_here<R: ReadsChunks>(reader: &mut R, read: Option<&dyn BlockingRead>, draws: bool) {
        let chunked = reader.chunked().0;
        debug_assert!(chunked.pass.is_none(), "a chunk read before its last one's events ran out");
        debug_assert!(chunked.next.is_none(), "a chunk read here twice");
        let (bytes, at_most) = match (chunked.next_read(), read) {
            (NextRead::Kept(bytes), _) => (Ok(bytes), None),
            (NextRead::Exact { at, len }, Some(read)) => (read.read_range(at, len), None),
            (NextRead::AtMost { at, len }, Some(read)) => (read.read_at_most(at, len), Some(len)),
            (NextRead::Exact { .. } | NextRead::AtMost { .. }, None) => return,
        };
        let next = bytes.and_then(|bytes| Ok((took_read(reader, &bytes, at_most, draws)?, bytes)));
        reader.chunked().0.next = Some(next.map(|(absorbing, bytes)| (bytes, absorbing)));
    }

    /// **The chunk [`read_here`](Self::read_here) read, drawn for through
    /// `drawing` in the same job, where its draw waits on nothing**
    /// ([`draw_here`]): its bytes, to feed and scan on in that job, so a
    /// reader's job runs on across each chunk boundary where nothing waits
    /// (`docs/design/decisions.md`, "D281"). `None` where nothing was read
    /// here, the read failed, or the draw would wait, park or give up, or is
    /// refused: the job ends, and [`read_on`](Self::read_on) hands the chunk
    /// back on the runtime, where [`draw_on`](Self::draw_on) takes the draw
    /// up as the job left it, a pending one still waiting under its key.
    pub fn draw_here(&mut self, drawing: Drawing<'_>) -> Option<Bytes> {
        debug_assert!(self.begun.is_none(), "a draw begun twice");
        let Some(Ok((_, Some(absorbing)))) = &self.next else { return None };
        let (absorbing, excess) = (*absorbing, self.scanner.run_drawn());
        match draw_here(drawing, (self.scanner.within(), self.read_pos), absorbing, excess) {
            Here::Met => match self.next.take() {
                Some(Ok((bytes, _))) => Some(bytes),
                _ => unreachable!("a chunk read here is drawn for here"),
            },
            Here::Ends(begun) => {
                self.begun = begun;
                None
            }
        }
    }

    /// **Draw through `drawing` what its carry will hold past `bytes`**, its
    /// [`read_on`](Self::read_on)'s, as `absorbing` measured it, awaiting
    /// here — on the runtime — and reading again on `thread` whatever a
    /// wait drops ([`draw_absorbed`]), the draw its job began taken up where
    /// it was left ([`draw_here`](Self::draw_here)).
    pub async fn draw_on(
        &mut self,
        drawing: Drawing<'_>,
        thread: &ReaderThread<'_>,
        bytes: &mut Bytes,
        absorbing: Absorbing,
    ) -> Result<()> {
        let drawing = drawing.begun(self.begun.take());
        let (carry, excess) = (&mut self.carry, self.scanner.run_drawn());
        let at = (self.scanner.within(), self.read_pos);
        draw_absorbed(carry, drawing, thread, at, bytes, absorbing, excess)
            .await
            .map_err(|e| e.in_run_of(|| self.scanner.run_table()))
    }

    /// **Where its next chunk comes from**, the read before, whose events
    /// have run out, let go first: a reader waiting on its source for a
    /// buffer, on a draw or parked holds none of it, so one always finishes
    /// and a park credits the ledger its whole share, though a plain file's
    /// pool may keep the chunk (`docs/design/decisions.md`, "D5", "D162").
    fn next_read(&mut self) -> NextRead {
        self.let_go_of_read();
        if !self.kept.is_empty() {
            return NextRead::Kept(std::mem::take(&mut self.kept));
        }
        let (at, len) = (self.read_pos, self.next_len());
        match (self.end, len) {
            (Some(_), 0) => NextRead::Kept(Bytes::new()),
            (Some(_), len) => NextRead::Exact { at, len },
            (None, len) => NextRead::AtMost { at, len },
        }
    }

    /// **`bytes`, its [`next_read`](Self::next_read)'s, taken before they
    /// are drawn for**: an open read come back short ends the scan there
    /// (`at_most`, the bytes it asked for), the line they end or grow is held to the bound, and its
    /// scanner told whether its reader `draws` — whether they end the scan,
    /// as `feed` reads its end, but before `read_pos` moves past them. What
    /// a reader on a thread of its own does with a chunk where it was read
    /// (`docs/design/decisions.md`, "D281").
    fn took(&mut self, bytes: &[u8], at_most: Option<usize>, draws: bool) -> Result<bool> {
        if at_most.is_some_and(|asked| bytes.len() < asked) {
            self.end = Some(self.read_pos + bytes.len() as u64);
        }
        self.hold_to_bound(bytes)?;
        self.scanner.draws(draws);
        Ok(self.end.is_some_and(|end| self.read_pos + bytes.len() as u64 >= end))
    }

    /// **The events of its next chunk out of `file`, held in memory whole**:
    /// the rest of a read its passes kept, or else the file's next chunk,
    /// held to the bound as [`read_on`](Self::read_on) holds it and drawing
    /// nothing — a test's reference read, reading no source.
    #[cfg(any(test, feature = "test-support"))]
    pub fn next_chunk_of(&mut self, file: &[u8]) -> Result<ChunkEvents<'_>> {
        let bytes = if self.kept.is_empty() {
            let at = self.read_pos as usize;
            Bytes::copy_from_slice(&file[at..at + self.chunk_size.min(file.len() - at)])
        } else {
            std::mem::take(&mut self.kept)
        };
        self.hold_to_bound(&bytes)?;
        Ok(self.feed(bytes, None))
    }

    /// Refuse `bytes`, the source's bytes from [`read_pos`](Self::read_pos) on,
    /// where absorbing them carries the line the scanner stands at past the
    /// bound ([`ChunkCarry::passes_bound`]): the line's or the unit's start
    /// named, and its block's table where the scanner entered the block at
    /// its header or was told it ([`Scanner::holding_endings`]), or its run's.
    pub(super) fn hold_to_bound(&self, bytes: &[u8]) -> Result<()> {
        if self.carry.passes_bound(bytes, self.line_bound) {
            return Err(Error::LineTooLong {
                offset: self.scanner.at(self.scanner.held_from()),
                table: self.scanner.line_of(),
                bound: self.line_bound,
            });
        }
        Ok(())
    }

    /// **Draw through `drawing` for the decode its next read would make past a
    /// piece's own rows** ([`draw_past_own`]), `None` of a next chunk in hand
    /// already, or of none left. The read before, whose events have run out, is let go first
    /// ([`next_read`](Self::next_read)).
    async fn draw_past(
        &mut self,
        drawing: Drawing<'_>,
        thread: &ReaderThread<'_>,
    ) -> Result<Option<Reading>> {
        let Some(next) = self.reads_next() else { return Ok(None) };
        self.let_go_of_read();
        let (at, len) = ((self.scanner.within(), next.start), (next.end - next.start) as usize);
        let reading = draw_past_own(&mut self.carry, drawing, thread, at, len, None).await;
        reading.map(Some).map_err(|e| e.in_run_of(|| self.scanner.run_table()))
    }

    /// The bytes its next chunk is read from its source at, `None` where that is in
    /// hand already or nothing is left.
    fn reads_next(&self) -> Option<std::ops::Range<u64>> {
        let in_hand = self.next.is_some() || !self.kept.is_empty();
        let len = self.next_len() as u64;
        (!in_hand && len > 0).then(|| self.read_pos..self.read_pos + len)
    }

    /// Let go of its last read, whose events have run out.
    fn let_go_of_read(&mut self) {
        #[cfg(feature = "introspect")]
        {
            self.scanning = None;
        }
        self.chunk = Bytes::new();
    }

    /// How long a read of its source from where it stands is.
    fn next_len(&self) -> usize {
        let at = self.read_pos;
        let own = self.own_end.filter(|own| *own > at);
        let len = own.map_or(self.chunk_size, |own| self.chunk_size.min((own - at) as usize));
        self.end.map_or(len, |end| len.min((end - at) as usize))
    }

    /// Hand out the events of `bytes`, the source's bytes from
    /// [`read_pos`](Self::read_pos) on, a streamed row's fields to `fold`.
    pub fn feed(&mut self, bytes: Bytes, fold: Option<&mut dyn FieldFold>) -> ChunkEvents<'_> {
        debug_assert!(self.pass.is_none(), "a chunk was left before its events ran out");
        self.offset = self.read_pos;
        // Where the line carried in starts: the scanner stands at the first
        // byte the last chunk's passes left unconsumed.
        self.line_start = self.scanner.held_from();
        #[cfg(test)]
        {
            self.ahead = self.scanner.ahead();
        }
        self.read_pos += bytes.len() as u64;
        let eof = self.at_end();
        self.chunk = bytes;
        self.pass = Some(ChunkPass::Carry);
        // What its draw, where its loop draws, drew a run's line rows for.
        self.scanner.rows_drawn(self.carry.writes_rows());
        // Begun before the carry pass absorbs the chunk's head, on the thread
        // its events are taken on.
        #[cfg(feature = "introspect")]
        {
            self.scanning =
                Some(pgdt_core::internal::scanning(&self.chunk, self.reader, self.offset));
        }
        self.carry.take_in(&self.chunk, eof, self.line_start, fold);
        self.events()
    }

    /// **The events left of the chunk last handed out**, where its loop
    /// left them — none once they have run out: so a loop scanning a chunk
    /// in several jobs, awaiting between them, takes each up where the last
    /// stopped (`docs/design/decisions.md`, "D281").
    pub fn events(&mut self) -> ChunkEvents<'_> {
        let passes = self.carry.passes(&self.chunk);
        let (span, span_eof) = match self.pass {
            Some(pass) => passes.span(pass),
            None => (&[][..], false),
        };
        ChunkEvents {
            scanner: &mut self.scanner,
            passes,
            pass: &mut self.pass,
            span,
            span_eof,
            chunk: &self.chunk,
            offset: self.offset,
            line_start: self.line_start,
            kept: &mut self.kept,
            read_pos: &mut self.read_pos,
            #[cfg(test)]
            ahead: self.ahead,
            #[cfg(feature = "introspect")]
            scanning: &mut self.scanning,
        }
    }

    /// **Whether the open `COPY` block's end is in the chunk in hand**, its
    /// rows beginning at `data_offset`: searched for and never scanned, as a
    /// line that is `\.` alone, ended by an LF or a CR LF, no row holding
    /// one (I7). An end written any other way is not found, nor is one the
    /// chunk cuts, which costs its asker a read and never a row
    /// (`docs/design/decisions.md`, "D341").
    pub fn block_ends_in_hand(&self, data_offset: u64) -> bool {
        // From the LF ending the block's header, so its first line is one too.
        let rows = data_offset.checked_sub(self.offset + 1);
        let rows = rows.and_then(|from| self.chunk.get(usize::try_from(from).ok()?..));
        let Some(rows) = rows else { return false };
        memchr::memmem::find_iter(rows, b"\n\\.").any(|at| {
            let after = &rows[at + 3..];
            after.starts_with(b"\n") || after.starts_with(b"\r\n")
        })
    }

    /// **Whether the open `INSERT` run ends in the chunk in hand**, its
    /// scanner standing at its first line: read there by a scanner of its own
    /// that writes no row, since only its lexing says where a run ends
    /// (`docs/design/decisions.md`, "D341"), but in the source's last chunk,
    /// which it does not outlast. An end the chunk cuts, a line the
    /// run holds that no scanner reads, and a run whose first line began in an
    /// earlier chunk are not found, which costs its asker a read and never a row.
    pub fn run_ends_in_hand(&self) -> bool {
        if self.at_end() {
            return true;
        }
        let Some(entry) = self.scanner.run_entry() else { return false };
        let at = self.scanner.at(self.scanner.position());
        let mut run = Scanner::enter_run(&entry, at, self.scanner.line(), (u64::MAX, false));
        run.write_run_rows(false);
        let held = run.held_from().checked_sub(self.offset);
        let held = held.and_then(|from| self.chunk.get(usize::try_from(from).ok()?..));
        let Some(held) = held else { return false };
        loop {
            match run.next_event(held, false) {
                Ok(Some(Event::RunEnd(_))) => return true,
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => return false,
            }
        }
    }

    /// **Let go of the chunk in hand, its events not run out**: what a loop
    /// handing the rest to workers does once they are to read it, the chunk
    /// being a view of the parcel or buffer it was read out of, which would
    /// live until the last of them is done and be read by nothing. Nothing is
    /// scanned from here but past [`skip_to`](Self::skip_to).
    pub fn let_go(&mut self) {
        debug_assert!(self.next.is_none(), "a chunk read ahead of one whose events are left");
        self.let_go_of_read();
        self.kept = Bytes::new();
    }

    /// The scanner, standing where the events handed out so far leave it.
    pub fn scanner(&self) -> &Scanner {
        &self.scanner
    }

    /// Where its next chunk is read from: the position a reader stands at
    /// before that read ([`Holder::stand`]).
    pub fn read_pos(&self) -> Position {
        self.scanner.at(self.read_pos)
    }

    /// Whether the chunk last handed out ran to the end: not where
    /// [`read_here`](Self::read_here) holds the next, one of no bytes where
    /// that read met the end, whose feed scans a last line with no LF.
    pub fn at_end(&self) -> bool {
        self.next.is_none() && self.end.is_some_and(|end| self.read_pos >= end)
    }

    /// Where the scan ends: the end it was given, or the one a short read
    /// found, `None` until then.
    pub fn end(&self) -> Option<u64> {
        self.end
    }

    /// Put the scanner back down at `at`, a line start outside any block past
    /// bytes read elsewhere — where a leader closed a block its workers read —
    /// on `line`, which its reader counted them to.
    /// The carry is dropped rather than fixed up, whatever it held being inside
    /// those bytes; the `standard_conforming_strings` reached is kept.
    pub fn skip_to(&mut self, at: u64, line: FileLine) {
        let strings = self.scanner.standard_strings();
        self.scanner = Scanner::resume(self.scanner.at(at), None, strings, line)
            .held_to(self.line_bound)
            .spaced(self.spacing)
            .chunked(self.chunk_size);
        self.carry = ChunkCarry::new(self.chunk_size).standing(&self.scanner);
        self.kept = Bytes::new();
        self.next = None;
        self.begun = None;
        self.read_pos = at;
        self.pass = None;
        #[cfg(feature = "introspect")]
        {
            self.scanning = None;
        }
    }

    /// The same scanner, its read loop drawing on a ledger, so an open run
    /// stops at a tuple whose row's excess is drawn ([`Scanner::draws`]), as
    /// [`read_on`](Self::read_on) says of a loop that draws.
    #[cfg(test)]
    pub(crate) fn drawing(mut self) -> Self {
        self.scanner.draws(true);
        self
    }

    /// Bytes carried into the next chunk.
    #[cfg(test)]
    pub(super) fn carried(&self) -> usize {
        self.carry.carried()
    }
}

/// **What `reader` does with `bytes`, its next read, where it was read**
/// ([`ChunkedScanner::took`]), and, where its loop `draws`, what its draw
/// will charge, a streamed row's fold beside it: [`ChunkedScanner::read_on`]'s
/// and [`ChunkedScanner::read_here`]'s, one body.
fn took_read<R: ReadsChunks>(
    reader: &mut R,
    bytes: &Bytes,
    at_most: Option<usize>,
    draws: bool,
) -> Result<Option<Absorbing>> {
    let (chunked, fold) = reader.chunked();
    let eof = chunked.took(bytes, at_most, draws)?;
    let fold = fold.as_deref();
    Ok(draws.then(|| chunked.carry.absorbing(chunked.read_pos, bytes, eof, fold)))
}

/// **What a reader reading on a thread of its own sends there with each
/// read** ([`ChunkedScanner::read_on`]): its scanner, and what folds a row
/// it streams, where anything does.
pub trait ReadsChunks: Send + 'static {
    /// Its scanner, and its fold.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>);
}

/// One chunk's events, in file order across its two passes.
///
/// An event borrows the chunk, not this, so a loop may hold one while it asks
/// where the scanner stands ([`scanner`](Self::scanner)).
#[derive(Debug)]
pub struct ChunkEvents<'a> {
    scanner: &'a mut Scanner,
    passes: Passes<'a>,
    /// The pass being scanned, `None` once both have run out: its
    /// scanner's, so its events are resumed where they were left
    /// ([`ChunkedScanner::events`]).
    pass: &'a mut Option<ChunkPass>,
    span: &'a [u8],
    span_eof: bool,
    chunk: &'a Bytes,
    offset: u64,
    /// The file offset of the carried line's first byte.
    line_start: u64,
    /// Where the chunk's rest goes where the carry pass keeps it
    /// ([`Passes::kept`]) or the scanner stopped ([`Self::stop`]), and the
    /// read position it moves back to.
    kept: &'a mut Bytes,
    read_pos: &'a mut u64,
    /// The bytes of the carried line the scanner had scanned already.
    #[cfg(test)]
    ahead: usize,
    /// The chunk's scan, which an instrumented binary hears end as these
    /// events run out: where their loop has taken the last of them.
    #[cfg(feature = "introspect")]
    scanning: &'a mut Option<pgdt_core::internal::Scanning>,
}

impl<'a> ChunkEvents<'a> {
    /// The chunk's next event, or `None` once it has none left.
    #[inline]
    pub fn next_event(&mut self) -> Result<Option<Event<'a>>> {
        loop {
            // Handed back as the scanner gave it, not unwrapped and rebuilt:
            // this is every row's path.
            let next = self.scanner.next_event(self.span, self.span_eof);
            if !matches!(next, Ok(None)) {
                return next;
            }
            match self.end_pass()? {
                PassEnd::Next => {}
                PassEnd::Streamed(row) => return Ok(Some(row)),
                PassEnd::Done => return Ok(None),
            }
        }
    }

    /// Say whether the open block's rows are streamed: where `streams`, its
    /// reader reads none of a row past its count and its fields' count, or
    /// folds its fields as they go by ([`ChunkedScanner::feed`]),
    /// so a row a whole chunk passes inside is counted without its bytes
    /// being held and handed out as an [`Event::StreamedRow`], flat in memory at
    /// any length but for a field its fold holds whole. Asked of the line this chunk leaves for the next, so a reader
    /// whose answer moves says so before each chunk's events run out; a
    /// block's header and its end undo it.
    pub fn stream_rows(&mut self, streams: bool) {
        self.scanner.stream_rows(streams);
    }

    /// Say what the run whose [`Event::RunStart`] this chunk just handed out
    /// declares: its table's columns as the DDL in hand declares them, `None`
    /// where it declares no such table, which the run's columns are founded
    /// over (`Scanner::declare_run`).
    pub fn declare_run(&mut self, declared: Option<Vec<DeclaredColumn>>) {
        self.scanner.declare_run(declared);
    }

    /// Say the size the run whose [`Event::RunStart`] this chunk just handed
    /// out is gathered at, its row groups' — its checkpoints then placed in
    /// windows of it where it is finer than the spacing
    /// (`Scanner::gather_run`). Said by a pass gathering the run's rows
    /// alone.
    pub fn gather_run(&mut self, group_size: u64) {
        self.scanner.gather_run(group_size);
    }

    /// Say whether the open run's rows are written, as
    /// [`stream_rows`](Self::stream_rows) says whether a block's are held:
    /// where its reader reads none, from the next line its tuples are checked
    /// and none written (`Scanner::write_run_rows`). Said by a pass whose
    /// recorder of the run folds no row and holds none.
    pub fn write_run_rows(&mut self, writes: bool) {
        self.scanner.write_run_rows(writes);
    }

    /// The row the scanner wrote for the [`Event::RunTuple`] this chunk last
    /// handed out, or why it wrote none, and nothing for a tuple checked and
    /// not refused ([`write_run_rows`](Self::write_run_rows);
    /// [`Scanner::run_row`]): held by the scanner, not the chunk, so it is let
    /// go before the next event.
    pub fn run_row(&self) -> Option<std::result::Result<RunRow<'_>, Unwritten>> {
        self.scanner.run_row()
    }

    /// The columns the open run lists once a tuple has been written for it
    /// ([`Scanner::run_columns`]).
    pub fn run_columns(&self) -> Option<Vec<String>> {
        self.scanner.run_columns()
    }

    /// Record what the pass just run out consumed, and move to the next —
    /// handing out the streamed row a carry pass stands for first — or say
    /// both have run out.
    ///
    /// Fallible, a streamed row held to its block's first row's ending as it
    /// is handed out; no further attribute or cold continuation splits the switch
    /// (`docs/design/decisions.md`, "D108").
    #[cold]
    fn end_pass(&mut self) -> Result<PassEnd<'a>> {
        let stopped = self.scanner.stopped();
        let used = self.scanner.take_consumed();
        let ahead = self.scanner.ahead();
        if stopped && self.pass.is_some() {
            return Ok(self.stop());
        }
        match *self.pass {
            Some(ChunkPass::Carry) => {
                self.passes.consumed_ahead(ChunkPass::Carry, used, ahead);
                let kept = self.passes.kept();
                if kept > 0 {
                    *self.kept = self.chunk.slice(self.chunk.len() - kept..);
                    *self.read_pos -= kept as u64;
                }
                (self.span, self.span_eof) = self.passes.span(ChunkPass::InPlace);
                *self.pass = Some(ChunkPass::InPlace);
                match self.passes.streamed() {
                    Some(line) => Ok(PassEnd::Streamed(self.scanner.streamed_row(
                        line.bytes(),
                        line.ending(),
                        line.fields(),
                        line.terminated(),
                    )?)),
                    None => Ok(PassEnd::Next),
                }
            }
            Some(ChunkPass::InPlace) => {
                self.passes.consumed_ahead(ChunkPass::InPlace, used, ahead);
                self.scanner.drop_run_rows();
                self.passes.streams(self.scanner.streams_rows());
                self.passes.run_line(self.scanner.line_kind());
                self.run_out();
                Ok(PassEnd::Done)
            }
            None => Ok(PassEnd::Done),
        }
    }

    /// **End the chunk where the scanner stopped at a tuple**, in either
    /// pass, so its read loop draws the tuple's row's excess before the
    /// tuple is read again, or at a run's opening line, so it draws the
    /// line's rows (D191): the next chunk begins there — the rest of
    /// this read from there where the read holds it, or else read again from
    /// the source, what the carry held from it given up
    /// (`docs/design/decisions.md`, "D189").
    fn stop(&mut self) -> PassEnd<'a> {
        let at = self.scanner.position();
        debug_assert_eq!(at, self.scanner.held_from(), "stopped at the tuple it holds");
        self.passes.stop();
        *self.kept = match at.checked_sub(self.offset) {
            Some(from) => self.chunk.slice(from as usize..),
            None => Bytes::new(),
        };
        *self.read_pos = at;
        self.scanner.drop_run_rows();
        self.passes.streams(self.scanner.streams_rows());
        self.passes.run_line(self.scanner.line_kind());
        self.run_out();
        PassEnd::Done
    }

    /// The chunk's events have run out: no pass is left to scan.
    fn run_out(&mut self) {
        (self.span, self.span_eof) = (&[], false);
        *self.pass = None;
        #[cfg(feature = "introspect")]
        {
            *self.scanning = None;
        }
    }

    /// The scanner, standing past the last event handed out.
    pub fn scanner(&self) -> &Scanner {
        self.scanner
    }

    /// The bytes this chunk read, and the file offset of the first — what a
    /// loop keeping zero-copy views into the chunk retains.
    pub fn read(&self) -> (u64, &'a Bytes) {
        (self.offset, self.chunk)
    }

    /// The line this chunk's carry pass scans, as the allocation holding it,
    /// and the file offset of its first byte — `None` where the pass scans
    /// nothing, or scans the line a unit is carried in, which no allocation
    /// is handed out of ([`ChunkCarry`]). A loop keeping zero-copy views retains it as it does
    /// [`read`](Self::read)'s chunk, and it is the only buffer a row of the
    /// carry pass lies whole in.
    pub fn held(&self) -> Option<(u64, &'a Bytes)> {
        let held = self.passes.held();
        (!held.is_empty()).then_some((self.line_start, held))
    }

    /// The span the last event was scanned out of, and the file offset of its
    /// first byte — so a row's offset less it indexes the row in the span.
    /// Not a streamed row's, which no span holds: after one, the span the next
    /// event is scanned from.
    /// Two spans with a row in each start apart, each row consuming its line; a
    /// run's opening steps back over its own, so the span after it may start
    /// where its did.
    pub fn span(&self) -> (u64, &'a [u8]) {
        (self.scanner.base, self.span)
    }

    /// Bytes handed to the scanner over both passes that it had not scanned
    /// before, once its events have run out: a carried unit's are not
    /// scanned again, nor a rest kept for the next chunk.
    #[cfg(test)]
    pub(super) fn scanned(&self) -> usize {
        let line = if self.passes.state.line_waits { 0 } else { self.passes.line.len() };
        let rest = if self.passes.state.keeps { 0 } else { self.passes.rest.len() };
        line - self.ahead.min(line) + rest
    }
}

/// What [`ChunkEvents::end_pass`] moved to.
enum PassEnd<'a> {
    /// The next pass, to be scanned.
    Next,
    /// The streamed row the carry pass stands for, ahead of the in-place
    /// pass.
    Streamed(Event<'a>),
    /// Both passes have run out.
    Done,
}

/// Where [`scan`] stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scanned {
    /// Where the source ended, `None` where the callback stopped the scan
    /// first.
    pub reached: Option<u64>,
    /// The `standard_conforming_strings` the file had stated where it
    /// stopped ([`Scanner::standard_strings`]).
    pub standard_strings: StandardStrings,
    /// The line it stopped on ([`Scanner::line`]).
    pub line: FileLine,
}

/// **Scan `source` from the beginning, handing `state` and every event to
/// `on_event`**, in `options`' chunks, a run of its own of their parallelism
/// registered with the owner of what its dump's readers hold, and answer where it stopped ([`Scanned`]) and `state` back.
///
/// `on_event` may return [`ControlFlow::Break`] to stop early. Nothing
/// stops it from outside: it polls no cancellation
/// (`docs/design/decisions.md`, "D26").
///
/// **Each chunk is scanned on the thread the scan keeps**, and read there
/// but from a source declining the synchronous read, one job a chunk, its
/// scan reading the next, so `on_event` runs there, `state`
/// going with it and coming back — which is why both are owned
/// (`docs/design/decisions.md`, "D281").
pub async fn scan<S, F>(
    source: &OwnedSource,
    options: &ScanOptions,
    state: S,
    on_event: F,
) -> Result<(Scanned, S)>
where
    S: Send + 'static,
    F: FnMut(&mut S, Event<'_>) -> ControlFlow<()> + Send + 'static,
{
    let run = ReadingRun::new(options.parallelism);
    scan_in(&run, source, options.read, state, on_event).await
}

/// [`scan`] as one of `run`'s reads: a pass's prepass, the pass reading on past
/// it.
pub(crate) async fn scan_in<S, F>(
    run: &ReadingRun,
    source: &OwnedSource,
    read: ReadOptions,
    state: S,
    on_event: F,
) -> Result<(Scanned, S)>
where
    S: Send + 'static,
    F: FnMut(&mut S, Event<'_>) -> ControlFlow<()> + Send + 'static,
{
    let parallelism = run.parallelism();
    let extent = source.extent().await?;
    // Named "preamble scan", not "scan": the caller a `parse` runs is
    // `preamble::scan_preamble`, and `pgdt_mapping`'s `map_forward` announces
    // itself as "scan". A single `parse` runs both in sequence, so two passes
    // sharing one name would read as an interrupted-and-resumed run.
    tracing::info!(
        bytes = %extent,
        chunk_size = read.chunk(),
        jobs = parallelism.jobs(),
        memory_bytes = %memory_budget_display(parallelism),
        "preamble scan started",
    );
    let _registered = announce_read_loop(source, read, run);
    #[cfg_attr(not(feature = "introspect"), allow(unused_mut))]
    let mut chunked = ChunkedScanner::to_source_end(Scanner::new(), extent, read);
    #[cfg(feature = "introspect")]
    chunked.place(pgdt_core::internal::Reader::Preamble);
    let thread = ReaderThread::new(source, "the preamble scan's reader");
    let mut scanning = Box::new(EventScan { chunked, state, on_event });
    loop {
        let (read, bytes, _) = ChunkedScanner::read_on(scanning, &thread, false).await?;
        let (scanned, stopped) = thread
            .run_reading(move |next| {
                let mut read = read;
                let stopped = read.scan(bytes);
                if matches!(stopped, Ok(None)) && !read.chunked.at_end() {
                    ChunkedScanner::read_here(&mut read, next, false);
                }
                (read, stopped)
            })
            .await?;
        scanning = scanned;
        let (standard_strings, line) =
            (scanning.chunked.scanner().standard_strings(), scanning.chunked.scanner().line());
        if let Some(bytes) = stopped? {
            // The ordinary outcome for `scan_preamble`, which breaks at the
            // first `COPY` header or `INSERT` run — still this call's completion, just not
            // at EOF, which `reached_eof` says.
            tracing::info!(bytes, reached_eof = false, "preamble scan complete");
            return Ok((Scanned { reached: None, standard_strings, line }, scanning.state));
        }
        if let Some(end) = scanning.chunked.end().filter(|_| scanning.chunked.at_end()) {
            tracing::info!(bytes = end, reached_eof = true, "preamble scan complete");
            return Ok((Scanned { reached: Some(end), standard_strings, line }, scanning.state));
        }
    }
}

/// **What [`scan`] holds**, carried to its thread with each job and back: its
/// scanner, and its caller's state and what it hands each event to.
struct EventScan<S, F> {
    chunked: ChunkedScanner,
    state: S,
    on_event: F,
}

impl<S, F> ReadsChunks for Box<EventScan<S, F>>
where
    S: Send + 'static,
    F: FnMut(&mut S, Event<'_>) -> ControlFlow<()> + Send + 'static,
{
    /// No row is streamed, so nothing folds one.
    fn chunked(&mut self) -> (&mut ChunkedScanner, Option<&mut dyn FieldFold>) {
        (&mut self.chunked, None)
    }
}

impl<S, F> EventScan<S, F>
where
    F: FnMut(&mut S, Event<'_>) -> ControlFlow<()>,
{
    /// **Scan `bytes` on the scan's thread**, every event handed to
    /// `on_event`: where it stops the scan, the end of the chunk it stopped
    /// in, the chunk then left, and `None` where the events ran out first.
    fn scan(&mut self, bytes: Bytes) -> Result<Option<u64>> {
        let Self { chunked, state, on_event } = self;
        let mut chunk = chunked.feed(bytes, None);
        while let Some(event) = chunk.next_event()? {
            if on_event(state, event).is_break() {
                let (offset, read) = chunk.read();
                let through = offset + read.len() as u64;
                chunk.run_out();
                return Ok(Some(through));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
