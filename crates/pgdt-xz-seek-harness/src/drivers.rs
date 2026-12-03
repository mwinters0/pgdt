//! Five fetch policies over one [`Walk`], and what each one paid.
//!
//! [`Walk`] is a parser with no fetch policy: it names a range, takes the bytes
//! back, and names the next one. A **driver** is the policy that answers those
//! requests, and it is the caller's entirely — a `pread` per request, a cache, a
//! whole file already in memory, a speculating remote source. This module is
//! five of them, written against the public surface alone, and the axis they
//! form is a substitution axis: **the substitution changes no outcome.** Five
//! policies, one table, byte for byte.
//!
//! # Why the obvious gate is vacuous and this is what replaces it
//!
//! There is one parser, so "drive the machine and compare against
//! [`SeekTable::from_source`]" compares the machine with itself: it passes on a
//! machine whose request sequence is nonsense, as long as both drivers ask for
//! the same nonsense. What makes the sequence itself the thing under test is
//! two things together — the drivers here, which agree only if every one of
//! them is answering a sequence that describes the file, and
//! [`walklog::requests`], which derives the sequence the walk *must* ask for
//! from the finished table's geometry and never from the machine.
//! [`attribute`] is where the two meet — `docs/design/decisions.md`, "D279".
//!
//! # What a driver may not do
//!
//! Nothing here checks a **machine-emitted** range against a size of its own:
//! the machine bounds every range it emits against the size [`Walk::begin`] was
//! given, and a short answer is the machine's to name. A driver fetches what it
//! is asked for and hands it over — `docs/design/decisions.md`, "D219". Two do
//! hold a size, and neither uses it on the machine's behalf: [`WholeFile`]
//! reads `source.size()` to fetch the file, and [`Speculating`] clamps its own
//! guesses to it.
//!
//! Nothing here decodes a byte, so no part of it depends on which backend the
//! build resolved.

use std::collections::VecDeque;

use pgdt_xz_seek::{CompressedSource, Request, Result, SeekTable, Step, Walk};

use crate::walklog::{self, Kind};

/// The straddling window, which is `src/table/walk.rs`'s `Backfill`'s and this
/// module's.
pub const WINDOW: u64 = walklog::WINDOW;

/// Which of [`Walk`]'s two supply doors a policy answers through.
///
/// Containment is the one rule and there are two ways onto it, so the axis
/// covers both: a policy fetching exactly what it was asked for goes through
/// `supply`, and everything else through `supply_at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    /// `Walk::supply`: the bytes begin at the request's own start.
    Exact,
    /// `Walk::supply_at`: the bytes begin at or below it and contain it.
    Containing,
}

/// What a policy paid.
///
/// [`Cost::reactive`] is the count [`drive`] reads a hit off — a request
/// answered without *that* rising is one a range already held covered. A
/// speculative fetch is not the request's cost even though it happens while the
/// request is being answered, and counting it as one would make every anchor a
/// miss.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    /// Reads issued to the source, reactive and speculative together.
    pub fetches: usize,
    /// Bytes those reads asked the source for.
    pub fetched_bytes: u64,
    /// Reads issued on a guess rather than on a request.
    pub speculative: usize,
    /// Guesses a stream header's own magic confirmed in the bytes fetched.
    pub verified: usize,
}

impl Cost {
    /// Fetches a request forced, as against ones a guess did.
    pub fn reactive(&self) -> usize {
        self.fetches - self.speculative
    }
}

/// A fetch policy: it answers the machine's requests out of whatever it likes.
///
/// The only obligation is containment — the bytes handed back begin at or below
/// the request's start and reach its end — and [`Door::Exact`] narrows that to
/// equality.
pub trait Fetch {
    /// Answer `request`: the offset the bytes begin at, and bytes covering the
    /// range asked for.
    fn fetch(&mut self, request: Request) -> Result<(u64, &[u8])>;

    /// What has been paid so far.
    fn cost(&self) -> Cost;

    /// Which supply door this policy's answers go through.
    fn door(&self) -> Door {
        Door::Containing
    }
}

/// One request as a driver answered it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Served {
    /// File-absolute offset of the first byte asked for.
    pub start: u64,
    /// How many bytes were asked for.
    pub len: u64,
    /// Whether answering it forced a fetch.
    pub missed: bool,
}

/// Every request a drive emitted, in order, the one a failing walk ended on
/// included.
#[derive(Clone, Debug, Default)]
pub struct Trace {
    /// The requests, in the order the machine handed them out.
    pub served: Vec<Served>,
}

impl Trace {
    /// Requests answered out of bytes the policy already held.
    pub fn hits(&self) -> usize {
        self.served.iter().filter(|s| !s.missed).count()
    }

    /// The share of requests a range already fetched answered.
    pub fn hit_fraction(&self) -> f64 {
        if self.served.is_empty() { 0.0 } else { self.hits() as f64 / self.served.len() as f64 }
    }
}

/// Drive the machine over a file of `size` bytes with the policy `f`.
///
/// The loop is the one [`Walk`]'s own docs show, with the policy in place of
/// `fetch` and a trace kept beside it. A request is recorded as a miss when the
/// policy's [`Cost::reactive`] count rose while answering it, which is the only
/// thing about a cache the machine's side of the seam can see.
///
/// The supply's own result is held rather than propagated so the trace keeps the
/// request a failing walk ended on: the policy answered it, and what the parse
/// then made of the bytes is not the driver's cost.
pub fn drive<F: Fetch>(size: u64, f: &mut F, trace: &mut Trace) -> Result<SeekTable> {
    let door = f.door();
    let (mut walk, mut request) = Walk::begin(size);
    loop {
        let before = f.cost().reactive();
        let supplied = {
            let (at, bytes) = f.fetch(request)?;
            match door {
                Door::Exact => {
                    assert_eq!(at, request.start(), "an exact policy fetched elsewhere");
                    walk.supply(request, bytes)
                }
                Door::Containing => walk.supply_at(request, at, bytes),
            }
        };
        trace.served.push(Served {
            start: request.start(),
            len: request.len(),
            missed: f.cost().reactive() > before,
        });
        match supplied? {
            Step::Need(next) => request = next,
            Step::Done(table) => return Ok(table),
        }
    }
}

/// Requests and misses per request kind, and the check that makes the kinds
/// mean anything.
///
/// The machine does not say what a request is for, so the kinds come from
/// [`walklog::requests`], which derives the sequence the walk must ask for out
/// of the finished table's geometry. Attribution therefore **fails** where the
/// machine's sequence is not that derivation, element for element, which is the
/// comparison that is not vacuous: one side is the machine and the other is
/// arithmetic over the table `xz --list` is the oracle for.
pub fn attribute(table: &SeekTable, trace: &Trace) -> std::result::Result<Breakdown, String> {
    let derived = walklog::requests(table);
    if derived.len() != trace.served.len() {
        return Err(format!(
            "the machine emitted {} requests where the table's geometry derives {}",
            trace.served.len(),
            derived.len()
        ));
    }
    let mut out = Breakdown::default();
    for (n, (s, d)) in trace.served.iter().zip(&derived).enumerate() {
        if (s.start, s.len) != (d.start, d.len) {
            return Err(format!(
                "request {n}: the machine asked for {}..{} where the {} at {}..{} is derived",
                s.start,
                s.start + s.len,
                d.kind.name(),
                d.start,
                d.end(),
            ));
        }
        let row = out.row_mut(d.kind);
        row.requests += 1;
        row.bytes += s.len;
        if s.missed {
            row.misses += 1;
        }
    }
    Ok(out)
}

/// One request kind's share of a drive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Requests of this kind.
    pub requests: usize,
    /// Those that forced a fetch.
    pub misses: usize,
    /// Bytes this kind asked for.
    pub bytes: u64,
}

/// A drive's requests and misses, by request kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Breakdown {
    /// The six bytes at offset 0.
    pub magic: Row,
    /// The four-byte stream-padding probes.
    pub padding: Row,
    /// The twelve-byte stream footers.
    pub footer: Row,
    /// The stream indexes.
    pub index: Row,
    /// The stream headers, lookahead included.
    pub header: Row,
}

impl Breakdown {
    fn row_mut(&mut self, kind: Kind) -> &mut Row {
        match kind {
            Kind::Magic => &mut self.magic,
            Kind::Padding => &mut self.padding,
            Kind::Footer => &mut self.footer,
            Kind::Index => &mut self.index,
            Kind::Header => &mut self.header,
        }
    }

    /// The rows in the order a stream's requests arrive, each with its name.
    pub fn rows(&self) -> [(&'static str, Row); 5] {
        [
            (Kind::Magic.name(), self.magic),
            (Kind::Padding.name(), self.padding),
            (Kind::Footer.name(), self.footer),
            (Kind::Index.name(), self.index),
            (Kind::Header.name(), self.header),
        ]
    }

    /// Requests of every kind.
    pub fn requests(&self) -> usize {
        self.rows().iter().map(|(_, r)| r.requests).sum()
    }

    /// Misses of every kind, which is a driver's **reactive** fetch count. It
    /// equals [`Cost::fetches`] only for a policy that never speculates.
    pub fn misses(&self) -> usize {
        self.rows().iter().map(|(_, r)| r.misses).sum()
    }
}

/// Read `range` out of `source`, fill-or-EOF, into a reused buffer.
fn read(source: &impl CompressedSource, buf: &mut Vec<u8>, start: u64, len: u64) -> Result<()> {
    buf.clear();
    buf.resize(len as usize, 0);
    let got = source.read_at(start, buf).map_err(|e| pgdt_xz_seek::Error::io(start, e))?;
    buf.truncate(got);
    Ok(())
}

/// Exactly the range asked for, every time: no cache and no coalescing.
///
/// The one policy that answers through [`Door::Exact`], and the only thing in
/// the tree that does — the synchronous driver hands the machine its whole
/// window, so `supply`'s own arithmetic is otherwise unexercised. It is also
/// the floor of what a policy can buy on the shape this crate is for: a fetch
/// per logical request — four a stream plus one per four bytes of stream
/// padding — where the straddle pays one a stream. [`Superset`] ties it on
/// fetches and loses on bytes, so this is the cheapest of the two that cache
/// nothing rather than the worst policy outright.
pub struct Minimal<'s, S> {
    source: &'s S,
    buf: Vec<u8>,
    cost: Cost,
}

impl<'s, S: CompressedSource> Minimal<'s, S> {
    /// Fetch from `source`.
    pub fn new(source: &'s S) -> Self {
        Minimal { source, buf: Vec::new(), cost: Cost::default() }
    }
}

impl<S: CompressedSource> Fetch for Minimal<'_, S> {
    fn fetch(&mut self, request: Request) -> Result<(u64, &[u8])> {
        read(self.source, &mut self.buf, request.start(), request.len())?;
        self.cost.fetches += 1;
        self.cost.fetched_bytes += request.len();
        Ok((request.start(), &self.buf))
    }

    fn cost(&self) -> Cost {
        self.cost
    }

    fn door(&self) -> Door {
        Door::Exact
    }
}

/// Always more than was asked for: the range grown by `pad` at each end, or to
/// the file's start where `pad` would reach below it.
///
/// The point is the arithmetic on the machine's side — a driver that never
/// hands over a range it was asked for exactly, so every supply has a tail the
/// machine must ignore and, for every request that does not begin inside the
/// first `pad` bytes of the file, a nonzero offset into the bytes. Growing past the
/// file's end is answered short by the source and is still a superset, since the
/// machine asks for nothing past the size it was given.
pub struct Superset<'s, S> {
    source: &'s S,
    pad: u64,
    at: u64,
    buf: Vec<u8>,
    cost: Cost,
}

impl<'s, S: CompressedSource> Superset<'s, S> {
    /// Fetch from `source`, growing every request by `pad` bytes at each end.
    pub fn new(source: &'s S, pad: u64) -> Self {
        Superset { source, pad, at: 0, buf: Vec::new(), cost: Cost::default() }
    }
}

impl<S: CompressedSource> Fetch for Superset<'_, S> {
    fn fetch(&mut self, request: Request) -> Result<(u64, &[u8])> {
        let at = request.start().saturating_sub(self.pad);
        let len = request.len() + (request.start() - at) + self.pad;
        read(self.source, &mut self.buf, at, len)?;
        self.at = at;
        self.cost.fetches += 1;
        self.cost.fetched_bytes += len;
        Ok((at, &self.buf))
    }

    fn cost(&self) -> Cost {
        self.cost
    }
}

/// The whole file, read once before the walk starts.
///
/// One fetch, and every request a hit — the degenerate end of the axis, and the
/// shape a caller who already holds the bytes is in. It is also the policy that
/// cannot be told apart from a [`pgdt_xz_seek::Window`] over the whole file, which is
/// what `tests/walk.rs` already walks.
pub struct WholeFile {
    bytes: Vec<u8>,
    cost: Cost,
}

impl WholeFile {
    /// Read all of `source`, which must answer its own `size`.
    pub fn new(source: &impl CompressedSource) -> Result<Self> {
        let size = source.size().map_err(|e| pgdt_xz_seek::Error::io(0, e))?;
        let mut bytes = Vec::new();
        read(source, &mut bytes, 0, size)?;
        Ok(WholeFile { bytes, cost: Cost { fetches: 1, fetched_bytes: size, ..Cost::default() } })
    }
}

impl Fetch for WholeFile {
    fn fetch(&mut self, _request: Request) -> Result<(u64, &[u8])> {
        Ok((0, &self.bytes))
    }

    fn cost(&self) -> Cost {
        self.cost
    }
}

/// The straddling window: a cached window **ending where the request ends**.
///
/// This is the policy `src/table/walk.rs`'s `Backfill` implements, written from
/// outside the crate — which means without `Request`'s crate-private lookahead
/// hint, so the window reaches that many bytes less far back than the
/// synchronous driver's does. The read count is the same one, and that is the
/// claim the hint's privacy rests on: an external driver that ignores it fetches
/// the same ranges and gets the same table.
pub struct Straddling<'s, S> {
    source: &'s S,
    window: u64,
    start: u64,
    buf: Vec<u8>,
    cost: Cost,
}

impl<'s, S: CompressedSource> Straddling<'s, S> {
    /// Fetch from `source` in windows of `window` bytes.
    pub fn new(source: &'s S, window: u64) -> Self {
        Straddling { source, window, start: 0, buf: Vec::new(), cost: Cost::default() }
    }
}

impl<S: CompressedSource> Fetch for Straddling<'_, S> {
    fn fetch(&mut self, request: Request) -> Result<(u64, &[u8])> {
        let end = request.start() + request.len();
        if request.start() < self.start || end > self.start + self.buf.len() as u64 {
            let len = request.len().max(self.window);
            let at = end.saturating_sub(len);
            read(self.source, &mut self.buf, at, end - at)?;
            self.start = at;
            self.cost.fetches += 1;
            self.cost.fetched_bytes += end - at;
        }
        Ok((self.start, &self.buf))
    }

    fn cost(&self) -> Cost {
        self.cost
    }
}

/// One window a speculating policy is holding.
struct Held {
    start: u64,
    bytes: Vec<u8>,
}

impl Held {
    fn covers(&self, start: u64, end: u64) -> bool {
        self.start <= start && end <= self.start + self.bytes.len() as u64
    }
}

/// The straddling window plus a stream-stride guess: the remote shape.
///
/// It sees what a caching source sees — the ranges as they arrive and whatever
/// it has already fetched, never the table — and it is the policy
/// [`walklog::speculate`] models, now driving the real machine over real bytes.
/// A request
/// far below its predecessor is a stream header, which is the only signal a
/// policy watching ranges alone has; from two of them it has a stride, and it
/// prefetches the window each of the next `depth` headers would need, widened by
/// `slack`.
///
/// **A guess is verified against the bytes**, not modelled: the prefetched
/// window is searched at the predicted offset for a stream header's own magic,
/// which is what a real cache does before trusting a boundary it guessed.
/// [`walklog::speculate`] has no bytes and counts a prediction landing on a real
/// boundary instead.
pub struct Speculating<'s, S> {
    source: &'s S,
    window: u64,
    slack: u64,
    depth: usize,
    size: u64,
    cache: VecDeque<Held>,
    cap: usize,
    /// The last request's start, for the jump that says "stream header".
    previous: Option<u64>,
    /// The last header-shaped request, and the stride estimate built from them.
    anchor: Option<u64>,
    stride_total: u64,
    strides: u64,
    cost: Cost,
}

impl<'s, S: CompressedSource> Speculating<'s, S> {
    /// Fetch from `source`, a file of `size` bytes, guessing `depth` streams
    /// ahead of the last one it saw and widening each guess by `slack`.
    pub fn new(source: &'s S, size: u64, window: u64, slack: u64, depth: usize) -> Self {
        Speculating {
            source,
            window,
            slack,
            depth,
            size,
            cache: VecDeque::new(),
            cap: depth * 2 + 4,
            previous: None,
            anchor: None,
            stride_total: 0,
            strides: 0,
            cost: Cost::default(),
        }
    }

    fn held(&self, start: u64, end: u64) -> Option<usize> {
        self.cache.iter().position(|h| h.covers(start, end))
    }

    /// Fetch `[at, at + len)` into the cache, and return where it landed.
    fn take(&mut self, at: u64, len: u64) -> Result<usize> {
        let mut bytes = Vec::new();
        read(self.source, &mut bytes, at, len)?;
        self.cost.fetches += 1;
        self.cost.fetched_bytes += len;
        self.cache.push_back(Held { start: at, bytes });
        while self.cache.len() > self.cap {
            self.cache.pop_front();
        }
        Ok(self.cache.len() - 1)
    }

    /// Guess where the next stream headers are, and fetch what they would need.
    ///
    /// `request` is the header-shaped one just answered, so it is the newest
    /// anchor; a stride exists once two of them have been seen.
    fn predict(&mut self, start: u64) -> Result<()> {
        // xz: XZ26 — a block header is at most 1024 bytes, so a guess fetches that far past it
        if let Some(a) = self.anchor {
            self.stride_total += a - start;
            self.strides += 1;
        }
        self.anchor = Some(start);
        if self.strides == 0 {
            return Ok(());
        }
        let stride = self.stride_total / self.strides;
        for k in 1..=self.depth as u64 {
            let Some(predicted) = start.checked_sub(k * stride) else {
                break;
            };
            let lo = predicted.saturating_sub(self.window + self.slack);
            let hi = (predicted + walklog::STREAM_HEADER + walklog::BLOCK_HEADER_MAX + self.slack)
                .min(self.size);
            if hi <= lo {
                break;
            }
            let i = self.take(lo, hi - lo)?;
            self.cost.speculative += 1;
            if walklog::begins_a_stream(&self.cache[i].bytes, self.cache[i].start, predicted) {
                self.cost.verified += 1;
            }
        }
        Ok(())
    }
}

impl<S: CompressedSource> Fetch for Speculating<'_, S> {
    fn fetch(&mut self, request: Request) -> Result<(u64, &[u8])> {
        let (start, end) = (request.start(), request.start() + request.len());
        if self.held(start, end).is_none() {
            // The reactive shape is the straddling one: a window ending where
            // the request ends, so the structures below it come along.
            let len = request.len().max(self.window);
            self.take(end.saturating_sub(len), len.min(end))?;
        }

        // A request far below its predecessor is a stream header: everything
        // else a stream costs sits within a window of the one before it.
        let jump = self.previous.map_or(0, |p: u64| p.saturating_sub(start));
        self.previous = Some(start);
        if jump > self.window {
            self.predict(start)?;
        }

        // Prediction can evict, but never a window just fetched: the cache
        // holds `depth * 2 + 4` and a prediction pushes `depth`, so a window
        // pushed on the miss path above survives. On the hit path the window
        // that answered may be an older one, and the counting argument does not
        // cover it — no shape driven here reaches that, the answering window
        // for a header request being the newest prefetch, and this `expect` is
        // what would fire if one did.
        let i = self.held(start, end).expect("the answering window is still held");
        Ok((self.cache[i].start, &self.cache[i].bytes))
    }

    fn cost(&self) -> Cost {
        self.cost
    }
}
