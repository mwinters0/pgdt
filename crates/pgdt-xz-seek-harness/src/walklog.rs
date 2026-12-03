//! The footer walk's **logical** request sequence, and a speculating cache
//! written against it.
//!
//! The walk asks `src/walk.rs`'s `Backfill` for ranges and `Backfill` turns
//! those into source reads, each ending where its request ends and at least
//! 4 KiB plus the request's lookahead long, so one read ordinarily serves a
//! stream's header and the previous stream's padding probes, footer and index.
//! A caller driving the walk over a transport of its own answers the
//! *logical* ranges, not the coalesced ones, so that sequence — not the read
//! log — is what a remote fetch policy is written against, and it is what this
//! module reconstructs.
//!
//! # Where the sequence comes from, and why it is not a second parser
//!
//! The obvious way to log the logical requests is to instrument the call sites.
//! That is a library change, and the one thing this module may not be is a
//! second implementation of the walk's grammar — one parser is the whole reason
//! the walk is being inverted rather than mirrored.
//!
//! So [`requests`] derives the sequence from the [`SeekTable`] the real walk
//! produced, by arithmetic and no parsing at all. Every range the walk asks for
//! is a function of geometry the finished table already records: the stream
//! starts, their sizes, their padding, and each block's unpadded size. A stream
//! entry's index region, for instance, is never parsed here — it is the gap
//! between the stream's blocks and its footer, and subtraction finds it.
//!
//! What makes the derivation evidence rather than a claim is [`verify`], which
//! checks it against the walk's own read log: every derived range must lie
//! inside a read the walk really made, the ranges after the magic must descend
//! as a backward walk's do, and the bytes at each one must be the structure it was derived to
//! be — footer magic in a footer, header magic in a header, nulls in every
//! padding probe but the last. A derivation that drifted from the walk fails on
//! the file it drifted over.
//!
//! # What the speculating cache is for
//!
//! [`speculate`] is a prototype, not a shipped policy: it answers whether a
//! caching, speculating source can be *written* against this sequence, or
//! whether it would need the walk to announce what it will want next. It sees
//! only what such a source sees — a stream of ranges, and the bytes it fetched —
//! and it guesses a stream stride, prefetches the window it predicts the next
//! stream header will need, and counts a guess verified where the table has a
//! stream beginning at the predicted offset.
//!
//! Nothing here decodes a byte, so no part of it depends on which backend the
//! build resolved.

use std::cell::RefCell;
use std::collections::HashSet;
use std::collections::VecDeque;

use pgdt_xz_seek::{CompressedSource, SeekTable};

/// A stream header: twelve bytes, and the anchor a speculating policy guesses.
pub const STREAM_HEADER: u64 = 12;
/// A stream footer: twelve bytes.
const STREAM_FOOTER: u64 = 12;
/// The six magic bytes the walk decides `NotXz` on, read before anything else.
const MAGIC: [u8; 6] = [0xfd, b'7', b'z', b'X', b'Z', 0x00];
/// A stream footer's last two bytes.
const FOOTER_MAGIC: [u8; 2] = *b"YZ";
/// The ceiling the format puts on a block header, which bounds how far past a
/// stream header the walk reaches for the first block's header.
/// `docs/design/xz-invariants.md`, XZ26.
pub const BLOCK_HEADER_MAX: u64 = 1024;
/// The straddling driver's window, which is also this prototype's fetch shape.
pub const WINDOW: u64 = 4096;

/// Round up to the next multiple of four: block padding.
fn round4(v: u64) -> u64 {
    (v + 3) & !3
}

/// Whether a stream really begins at `offset`, in bytes fetched from `at`.
///
/// A stream header's own magic is what a speculating cache checks before
/// trusting a boundary it guessed; [`speculate`], having no bytes, asks the
/// table instead, so the two disagree exactly where magic is a false positive.
/// A window that does not reach the offset cannot say, and says no.
pub fn begins_a_stream(bytes: &[u8], at: u64, offset: u64) -> bool {
    let Some(lo) = offset.checked_sub(at) else {
        return false;
    };
    let lo = lo as usize;
    bytes.len() >= lo + MAGIC.len() && bytes[lo..lo + MAGIC.len()] == MAGIC
}

/// Which of the walk's four structures a request is reaching for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The six bytes at offset 0, which decide `NotXz` and nothing else.
    Magic,
    /// A four-byte stream-padding probe. All but the last of a stream's probes
    /// read nulls; the last reads the footer's own last four bytes.
    Padding,
    /// A twelve-byte stream footer.
    Footer,
    /// A stream index, whose size its footer declares.
    Index,
    /// A stream header, plus the lookahead that carries the first block's
    /// header with it.
    Header,
}

impl Kind {
    /// The column name this kind prints under.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Magic => "magic",
            Kind::Padding => "padding",
            Kind::Footer => "footer",
            Kind::Index => "index",
            Kind::Header => "header",
        }
    }
}

/// One range the walk asks for, before any fetch policy has seen it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// What the walk is reaching for.
    pub kind: Kind,
    /// File-absolute offset of the first byte.
    pub start: u64,
    /// How many bytes.
    pub len: u64,
}

impl Request {
    /// One past the last byte.
    pub fn end(&self) -> u64 {
        self.start + self.len
    }
}

/// The minimal sequence of ranges the walk asks for, over the file `table`
/// describes.
///
/// Derived from the table alone, in the order a backward walk visits them: the
/// magic, then per stream from the file's tail down, its padding probes, its
/// footer, its index, and its header with the first block header's lookahead.
pub fn requests(table: &SeekTable) -> Vec<Request> {
    // xz: XZ15 — a block's extent is its unpadded size rounded up to four, padding outside it
    // xz: XZ26 — a block header is at most 1024 bytes, the lookahead past a stream header
    let mut out = vec![Request { kind: Kind::Magic, start: 0, len: MAGIC.len() as u64 }];
    let mut end = table.compressed_file_size;

    for s in table.streams.iter().rev() {
        let footer_end = s.compressed_offset + s.compressed_size;

        // The probe loop reads four bytes at a time downward while they are
        // null, so a stream with `padding` bytes of it costs `padding / 4`
        // null probes plus the one that reads the footer's last four.
        let mut p = 0;
        loop {
            out.push(Request { kind: Kind::Padding, start: end - p - 4, len: 4 });
            if p == s.padding {
                break;
            }
            p += 4;
        }

        let footer_start = footer_end - STREAM_FOOTER;
        out.push(Request { kind: Kind::Footer, start: footer_start, len: STREAM_FOOTER });

        let blocks = &table.blocks[s.first_block..s.first_block + s.block_count];
        let blocks_total: u64 = blocks.iter().map(|b| round4(b.unpadded_size)).sum();
        let index_start = s.compressed_offset + STREAM_HEADER + blocks_total;
        out.push(Request {
            kind: Kind::Index,
            start: index_start,
            len: footer_start - index_start,
        });

        // The lookahead is the first block header's largest possible extent,
        // and it cannot be longer than the block the index sized.
        let extent = blocks.first().map_or(0, |b| b.unpadded_size.min(BLOCK_HEADER_MAX));
        out.push(Request {
            kind: Kind::Header,
            start: s.compressed_offset,
            len: STREAM_HEADER + extent,
        });

        end = s.compressed_offset;
    }
    out
}

/// One source read the walk made, with the bytes it returned.
pub struct Chunk {
    /// File-absolute offset of the read.
    pub start: u64,
    /// What came back. A short return would have failed the walk.
    pub bytes: Vec<u8>,
}

impl Chunk {
    /// One past the last byte.
    pub fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }
}

/// A source that keeps every read the walk made, bytes included.
///
/// It declines to lend, which [`CompressedSource::slice_at`]'s contract makes
/// always correct — a loan here would be a read this wrapper never saw.
pub struct Recording<S> {
    source: S,
    reads: RefCell<Vec<Chunk>>,
}

impl<S: CompressedSource> Recording<S> {
    /// Wrap `source`.
    pub fn new(source: S) -> Recording<S> {
        Recording { source, reads: RefCell::new(Vec::new()) }
    }

    /// The reads made through it, in order.
    pub fn into_reads(self) -> Vec<Chunk> {
        self.reads.into_inner()
    }
}

impl<S: CompressedSource> CompressedSource for Recording<S> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.source.read_at(offset, buf)?;
        self.reads.borrow_mut().push(Chunk { start: offset, bytes: buf[..n].to_vec() });
        Ok(n)
    }

    fn size(&self) -> std::io::Result<u64> {
        self.source.size()
    }
}

/// An index over the walk's reads, for answering "which read carried this
/// range".
struct Reads<'r> {
    /// `(start, end, index)`, sorted by start.
    spans: Vec<(u64, u64, usize)>,
    longest: u64,
    chunks: &'r [Chunk],
}

impl<'r> Reads<'r> {
    fn new(chunks: &'r [Chunk]) -> Reads<'r> {
        let mut spans: Vec<(u64, u64, usize)> =
            chunks.iter().enumerate().map(|(i, c)| (c.start, c.end(), i)).collect();
        spans.sort_unstable();
        let longest = spans.iter().map(|(a, b, _)| b - a).max().unwrap_or(0);
        Reads { spans, longest, chunks }
    }

    /// The bytes of `req`, out of whichever read carried it.
    fn covering(&self, req: &Request) -> Option<&'r [u8]> {
        let at = self.spans.partition_point(|(start, _, _)| *start <= req.start);
        for &(start, end, i) in self.spans[..at].iter().rev() {
            if req.start - start > self.longest {
                break;
            }
            if end >= req.end() {
                let lo = (req.start - start) as usize;
                return Some(&self.chunks[i].bytes[lo..lo + req.len as usize]);
            }
        }
        None
    }
}

/// Check a derived sequence against the walk that produced the table.
///
/// Three properties, and each one fails on a different kind of drift:
///
/// * every derived range lies inside a read the walk really made, so a range
///   the walk never asked for has nowhere to come from;
/// * the ranges descend after the magic, which is what makes the sequence a
///   backward walk — the magic is at offset 0 and precedes the file's tail, so
///   it is neither checked against a predecessor nor recorded as one;
/// * the bytes at each range are the structure it was derived to be.
pub fn verify(table: &SeekTable, reqs: &[Request], chunks: &[Chunk]) -> Result<(), String> {
    let reads = Reads::new(chunks);
    let ends: HashSet<u64> =
        table.streams.iter().map(|s| s.compressed_offset + s.compressed_size).collect();
    let mut previous: Option<u64> = None;

    for (n, r) in reqs.iter().enumerate() {
        if r.end() > table.compressed_file_size {
            return Err(format!("request {n} at {} runs past the file", r.start));
        }
        if let Some(p) = previous
            && r.start >= p
        {
            return Err(format!("request {n} at {} does not descend from {p}", r.start));
        }
        if r.kind != Kind::Magic {
            previous = Some(r.start);
        }

        let Some(bytes) = reads.covering(r) else {
            return Err(format!(
                "request {n} ({}) at {}..{} was carried by no read",
                r.kind.name(),
                r.start,
                r.end()
            ));
        };

        let wrong = |what: &str| Err(format!("request {n} at {}: {what}", r.start));
        match r.kind {
            Kind::Magic if bytes != MAGIC => return wrong("not the file's magic"),
            // The last probe of a stream reads the footer's own flags and
            // magic, which are never all null; every earlier one reads padding.
            Kind::Padding => {
                let null = bytes.iter().all(|b| *b == 0);
                if null == ends.contains(&r.end()) {
                    return wrong("a padding probe read the wrong thing");
                }
            }
            Kind::Footer if bytes[10..12] != FOOTER_MAGIC => return wrong("no footer magic"),
            // The index indicator, which is what separates an index from the
            // block header that would otherwise start here.
            Kind::Index if bytes[0] != 0x00 => return wrong("no index indicator"),
            Kind::Header if bytes[..6] != MAGIC => return wrong("no stream header magic"),
            _ => {}
        }
    }
    Ok(())
}

/// How a prototype speculating cache fetches.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// How far below a fetch's anchor the window reaches.
    pub window: u64,
    /// How far past it, which is what a stream header's block-header lookahead
    /// needs.
    pub lookahead: u64,
    /// How far either side of a *predicted* anchor the fetch is widened. This
    /// is what buys a guess room to be wrong.
    pub slack: u64,
    /// How many streams ahead of the last confirmed anchor it predicts.
    pub depth: usize,
}

/// What a run of [`speculate`] cost.
#[derive(Clone, Copy, Debug, Default)]
pub struct Outcome {
    /// Logical requests served.
    pub requests: usize,
    /// Those answered out of a range already fetched.
    pub hits: usize,
    /// Fetches issued, reactive and speculative together.
    pub fetches: usize,
    /// Bytes those fetches asked for.
    pub fetched_bytes: u64,
    /// Fetches issued on a guess rather than on a request.
    pub speculative: usize,
    /// Guesses that landed on a real stream boundary, read off the table
    /// rather than out of bytes — see [`speculate`].
    pub verified: usize,
}

impl Outcome {
    /// The share of requests a range already fetched answered.
    pub fn hit_fraction(&self) -> f64 {
        if self.requests == 0 { 0.0 } else { self.hits as f64 / self.requests as f64 }
    }

    /// The share of guesses that landed on a real boundary.
    pub fn verified_fraction(&self) -> f64 {
        if self.speculative == 0 { 0.0 } else { self.verified as f64 / self.speculative as f64 }
    }
}

fn remember(cache: &mut VecDeque<(u64, u64)>, extent: (u64, u64), cap: usize) {
    cache.push_back(extent);
    while cache.len() > cap {
        cache.pop_front();
    }
}

/// Run a prototype speculating cache over a derived request sequence.
///
/// The cache is given what a real one has — the ranges as they arrive, and
/// whatever it has already fetched — and never the table. It learns a stream
/// stride from the big descending jump that a stream header's request is,
/// predicts the next `depth` of them, and fetches the straddling window each
/// would need, widened by `slack`.
///
/// **The boundary is modelled as known exactly**: a guess counts as verified
/// when the table says a stream really starts at the predicted offset. No real
/// cache can ask that — it would check the header's own magic there, or search
/// back over the null stream padding for the previous stream's `YZ` — so this
/// is an upper bound on what any of them confirms, and the gap is what
/// [`drivers::Speculating`](crate::drivers::Speculating) measures by checking
/// magic instead. Magic alone admits false positives: a byte pair in payload
/// bytes, or six magic bytes at an offset no stream begins at, and separating
/// those needs the footer's own CRC32 — the walk's parse, which is the thing
/// the cache does not have. The distinction costs a real cache time and never
/// correctness, so it does not change what this prototype is asked.
pub fn speculate(table: &SeekTable, reqs: &[Request], policy: Policy) -> Outcome {
    let size = table.compressed_file_size;
    let starts: HashSet<u64> = table.streams.iter().map(|s| s.compressed_offset).collect();
    let cap = policy.depth * 2 + 4;
    let mut cache: VecDeque<(u64, u64)> = VecDeque::new();
    let mut out = Outcome::default();

    let mut anchor: Option<u64> = None;
    let mut stride_total = 0u64;
    let mut strides = 0u64;
    let mut previous: Option<u64> = None;

    for r in reqs {
        out.requests += 1;
        if cache.iter().any(|&(lo, hi)| lo <= r.start && r.end() <= hi) {
            out.hits += 1;
        } else {
            // The reactive shape is the straddling one: a window ending where
            // the request ends, so the structures below it come along.
            let hi = r.end();
            let lo = hi.saturating_sub(policy.window.max(r.len));
            remember(&mut cache, (lo, hi), cap);
            out.fetches += 1;
            out.fetched_bytes += hi - lo;
        }

        // A request far below its predecessor is a stream header: everything
        // else a stream costs sits within a window of the one before it. That
        // is the only signal a cache watching ranges alone has.
        let jump = previous.map_or(0, |p: u64| p.saturating_sub(r.start));
        previous = Some(r.start);
        if jump <= policy.window {
            continue;
        }

        if let Some(a) = anchor {
            stride_total += a - r.start;
            strides += 1;
        }
        anchor = Some(r.start);
        if strides == 0 {
            continue;
        }

        let stride = stride_total / strides;
        for k in 1..=policy.depth as u64 {
            let Some(predicted) = r.start.checked_sub(k * stride) else {
                break;
            };
            let lo = predicted.saturating_sub(policy.window + policy.slack);
            let hi = (predicted + STREAM_HEADER + policy.lookahead + policy.slack).min(size);
            remember(&mut cache, (lo, hi), cap);
            out.fetches += 1;
            out.fetched_bytes += hi - lo;
            out.speculative += 1;
            if starts.contains(&predicted) {
                out.verified += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    /// Fixtures whose walk succeeds, chosen for the shapes the derivation has
    /// to get right: stream padding, many streams, an empty stream, and one
    /// stream of many blocks.
    const SHAPES: &[&str] = &[
        "one-block.xz",
        "many-blocks.xz",
        "many-streams.xz",
        "many-streams-uneven.xz",
        "stream-padding.xz",
        "trailing-padding.xz",
        "empty-stream.xz",
        "bulk-blocks.xz",
    ];

    fn walked(name: &str) -> (SeekTable, Vec<Chunk>) {
        let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");
        let file = File::open(dir.join(name)).expect("the fixture opens");
        let recording = Recording::new(file);
        let table = pgdt_xz_seek::walk(&recording).expect("the fixture walks");
        (table, recording.into_reads())
    }

    /// The derivation is checked against the walk it models, over every shape.
    #[test]
    fn the_derived_sequence_is_the_one_the_walk_asked_for() {
        for name in SHAPES {
            let (table, reads) = walked(name);
            let reqs = requests(&table);
            verify(&table, &reqs, &reads).unwrap_or_else(|e| panic!("{name}: {e}"));

            // Four requests a stream, plus the magic, plus one probe for every
            // four bytes of padding.
            let padding: u64 = table.streams.iter().map(|s| s.padding).sum();
            assert_eq!(
                reqs.len() as u64,
                1 + 4 * table.stream_count() as u64 + padding / 4,
                "{name}"
            );
        }
    }

    /// No fixture has enough streams to guess from, and a file that does.
    ///
    /// A stride needs two stream headers before it exists, and every fixture is
    /// one to three streams — by the time the second is known, the file has run
    /// out and there is nowhere for a prediction to land. So the prototype is
    /// exercised over concatenated copies of one fixture, which is a legal
    /// `.xz` file of many streams and the shape `docs/design/decisions.md`,
    /// "D274" already builds in memory rather than committing to the corpus.
    ///
    /// At a constant stride the guess is exact, so every prediction lands on a
    /// stream boundary the table records, with no slack at all. The misses are
    /// the requests before a stride exists.
    #[test]
    fn a_constant_stride_is_guessed_exactly_and_lands_on_every_stream_start() {
        let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");
        let one = std::fs::read(dir.join("trailing-padding.xz")).expect("the fixture reads");
        let copies = 64;
        let bytes = one.repeat(copies);
        let source: &[u8] = &bytes;
        let recording = Recording::new(source);
        let table = pgdt_xz_seek::walk(&recording).expect("concatenated streams walk");
        let reqs = requests(&table);
        verify(&table, &reqs, &recording.into_reads()).expect("the derivation holds");
        assert_eq!(table.stream_count(), copies);

        // The sequence asks for a small fraction of the file, which is what
        // makes fetching it over a transport worth designing for at all.
        let asked: u64 = reqs.iter().map(|r| r.len).sum();
        assert!(
            asked * 20 < table.compressed_file_size,
            "{asked} bytes asked of {}",
            table.compressed_file_size
        );

        let out = speculate(
            &table,
            &reqs,
            Policy { window: WINDOW, lookahead: BLOCK_HEADER_MAX, slack: 0, depth: 1 },
        );
        assert_eq!(out.requests, reqs.len());
        assert_eq!(out.speculative, copies - 2, "one guess a stream, once two are known");
        assert_eq!(out.verified, out.speculative);
        assert!(
            out.hits + 8 > out.requests,
            "{} of {} requests answered from cache",
            out.hits,
            out.requests
        );
    }
}
