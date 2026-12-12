//! The bulk range property, over the fixture built to have blocks to spare.
//!
//! The product this holds is an ordered bulk read over a caller-named range, and
//! the property that makes it trustworthy is not that it is fast but that **N
//! workers reassemble to exactly the serial answer** — which is the differential
//! property the rest of this harness already runs, read over a range instead of
//! over an `(offset, len)` pair:
//!
//! > for every range, a bulk read returns exactly what `xz -dc | dd
//! > skip=start count=len` returns.
//!
//! **It was written before the mechanism it judges.** Every range below was
//! first asserted through a loop over `read_at`; [`range_read`]'s body was then
//! replaced with `Reader::read_range` and not one assertion moved. A property
//! written afterwards is a property shaped by the thing it was meant to check.
//!
//! **The ranges are chosen, not swept.** The sweep's `(offset, len)` axis is
//! refused here — half a million pairs times a worker pool is a
//! different order of cost — so what runs is a handful of ranges at the edges
//! that a range read can be wrong about: the whole file, an empty range, a
//! partial first and last block, a two-byte range straddling one boundary, a
//! run of 64 blocks, and the clamp past the end.
//!
//! **The set runs under a `Bulk` that puts the pool on**, so the property above
//! is the pool's property too: five of the thirteen ranges cover more than one
//! block, and `RangePlan::workers` therefore puts them on threads. Beside it a
//! worker-count axis reads two of the ranges at five counts and requires the
//! bytes to be identical, which is the claim a pool is worth having — *N workers
//! reassemble to exactly the serial answer* — asked directly rather than
//! inferred from one count agreeing with `xz`.

mod common;

use std::fs::File;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use pgdt_xz_seek::{Backend, Builder, Bulk, CompressedSource, Error, Reader};

use common::{expected, fixture};

/// `bulk-blocks.xz`'s block size and total, read off the generator so a recipe
/// change moves the ranges with it rather than leaving them pointing at
/// offsets that no longer mean anything.
const BLOCK: u64 = pgdt_xz_seek_fixtures::BULK_BLOCKS_BLOCK as u64;
const SIZE: u64 = pgdt_xz_seek_fixtures::BULK_BLOCKS_UNCOMPRESSED as u64;

/// The plan parameters every range here is read under.
///
/// Deliberately generous — a worker count only the whole-file range has more
/// blocks than, and no byte budget at all — because this file asks the byte
/// property and the clamp is arithmetic that needs no fixture (`src/plan.rs`).
/// What it does pin is that the parameters reach the read without changing a
/// byte of it.
const BULK: Bulk = Bulk::new(64, u64::MAX);

/// The buffer sizes the range is delivered in.
///
/// **One divides the block and one is coprime with it**, which is the whole
/// reason there are two: delivery is a repeated fill, so a fill boundary
/// that always lands on a block boundary never asks what happens when one falls
/// inside a block or spans two. 4,093 is prime.
const FILLS: &[usize] = &[BLOCK as usize, 4_093];

/// The ranges, each with the number of blocks it must cover.
///
/// The count is stated here rather than derived, and it is asserted against
/// `SeekTable::blocks_in` below: a range chosen to straddle a boundary and
/// quietly landing inside one block would still pass the byte property, and
/// would have stopped testing what it was written for.
fn ranges() -> Vec<(Range<u64>, usize)> {
    vec![
        // Nothing at all: `blocks_in`'s empty answer, seen from the byte side.
        (0..0, 0),
        // The headline shape: every block in the file, in order.
        (0..SIZE, 256),
        // One block exactly, at the head and in the middle.
        (0..BLOCK, 1),
        (7 * BLOCK..8 * BLOCK, 1),
        // Inside one block, both edges partial — the block is decoded whole anyway.
        (7 * BLOCK + 1..8 * BLOCK - 1, 1),
        // A block's worth of bytes straddling a boundary, so the read starts
        // mid-block and ends mid-block a block later.
        (3 * BLOCK + 1_000..4 * BLOCK + 1_000, 2),
        // Two bytes over one boundary: the smallest read that spans two blocks.
        (10 * BLOCK - 1..10 * BLOCK + 1, 2),
        // The overlap shape — 64 whole blocks, and the same run with both edges
        // partial so the first and last blocks are decoded for a few bytes.
        (16 * BLOCK..80 * BLOCK, 64),
        (16 * BLOCK + 12_345..80 * BLOCK - 12_345, 64),
        // The tail: the last block whole, the last ten bytes, and the two
        // shapes that run off the end and must clamp rather than fail.
        (255 * BLOCK..SIZE, 1),
        (SIZE - 10..SIZE, 1),
        (SIZE - 10..SIZE + 4_096, 1),
        (SIZE..SIZE + 4_096, 0),
    ]
}

/// A reader over a shared source, which is the shape a bulk read is reachable
/// from.
///
/// `Reader::read_range` asks `S: Clone + Send + 'static` — the bound a worker
/// pool needs of a source it shares — and `File` is neither `Clone` nor, behind
/// a reference, `'static`. `Arc<File>` is the shape that satisfies it, and what the
/// rest of this file opens through, so nothing else in `common` had to grow a
/// second constructor.
fn shared_reader_on(path: &std::path::Path, backend: Backend) -> Reader<Arc<File>> {
    Builder::new()
        .backend(backend)
        .open(Arc::new(File::open(path).expect("the fixture opens")))
        .unwrap_or_else(|e| panic!("{backend}: the fixture walks: {e}"))
}

/// A bulk range read: repeated fill into a caller-owned buffer, in order, until
/// a short return says the range ended.
///
/// This is the delivery contract exactly as a consumer writes it — no clipping against
/// the range's end, because the handle owns that, and no `pos` at all. A short
/// fill means the range ended and means nothing else, which is what lets the
/// loop stop on it.
fn range_read(reader: &Reader<Arc<File>>, range: &Range<u64>, fill: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = vec![0u8; fill];
    let mut read = reader
        .read_range(range.clone(), BULK)
        .unwrap_or_else(|e| panic!("{range:?} does not open: {e}"));
    loop {
        let n = read
            .read(&mut buf)
            .unwrap_or_else(|e| panic!("{:?} after {} bytes: {e}", range, out.len()));
        out.extend_from_slice(&buf[..n]);
        if n < buf.len() {
            break;
        }
    }
    out
}

/// The property, under every compiled backend, against one long-lived reader
/// and against a reader built for that range alone.
///
/// **The two readers are the sweep's two orders, at range granularity.** The
/// long-lived one is driven through the whole set in the order above while the
/// fresh one starts from nothing. `read_range` takes `&self` and keeps no
/// range-read state on the reader, so a range where both agree with `xz` and
/// disagree with each other is a state bug and nothing else.
///
/// It takes the backend axis where `tests/reader.rs`'s byte subset does not,
/// and the reason is this fixture rather than this property: `bulk-blocks.xz`
/// is out of the byte sweep on cost (`docs/design/decisions.md`, "D273"), so
/// nothing else compares its bytes to `xz`'s *through a reader* under either
/// arm. `src/decode.rs` compares them block by block, which is not the same
/// question: no reader is constructed and no continuation is exercised.
#[test]
fn a_range_read_returns_the_bytes_xz_produces_over_that_range() {
    let path = fixture("bulk-blocks.xz");
    let plaintext =
        pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("the oracle decodes the fixture");
    assert_eq!(plaintext.len() as u64, SIZE, "the fixture is not 16 MiB");

    for backend in pgdt_xz_seek_harness::compiled_backends() {
        let live = shared_reader_on(&path, backend);
        for (range, _) in ranges() {
            for &fill in FILLS {
                let len = (range.end - range.start) as usize;
                let want = expected(&plaintext, range.start, len);

                let got = range_read(&live, &range, fill);
                assert!(
                    got == want,
                    "{backend} over {range:?} at fill {fill}: the long-lived reader \
                     returned {} bytes, xz -dc says {}",
                    got.len(),
                    want.len()
                );

                let once = shared_reader_on(&path, backend);
                let fresh = range_read(&once, &range, fill);
                assert!(
                    fresh == got,
                    "{backend} over {range:?} at fill {fill}: a fresh reader returned \
                     {} bytes and the long-lived one {}, so the reader carried state \
                     from an earlier range",
                    fresh.len(),
                    got.len()
                );
            }
        }
    }
}

/// The literal command the property is stated in, over the ranges short enough
/// to ask it of.
///
/// The sweep pins its in-memory oracle to `xz -dc | dd` on eight pairs per
/// fixture, and this fixture is not in the sweep — so the same pinning is done
/// here, or the range property would rest on a decode nothing checked against
/// the sentence it is written as. The whole-file range is left out: `dd` through
/// a pipe for 16 MiB per call buys nothing the shorter ranges do not already
/// buy, and every one of these re-decodes the file.
#[test]
fn the_literal_pipeline_agrees_with_the_oracle_over_those_ranges() {
    let path = fixture("bulk-blocks.xz");
    let plaintext =
        pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("the oracle decodes the fixture");

    let mut run = 0usize;
    for (range, _) in ranges() {
        let len = (range.end - range.start) as usize;
        if len == 0 || len > 4 * BLOCK as usize {
            continue;
        }
        let got = pgdt_xz_seek_harness::sweep::pipeline_bytes(&path, range.start, len)
            .unwrap_or_else(|e| panic!("the pipeline over {range:?}: {e}"));
        let want = expected(&plaintext, range.start, len);
        assert!(
            got == want,
            "over {range:?}: `xz -dc | dd` returned {} bytes, the in-memory oracle {} \
             — the shortcut and the literal command disagree",
            got.len(),
            want.len()
        );
        run += 1;
    }
    assert!(run >= 6, "only {run} ranges went through the pipeline");
}

/// The ranges cover the blocks they were chosen to cover.
///
/// This is what `blocks_in` is for: the byte property
/// above cannot tell a range that straddles a boundary from one that does not,
/// so a recipe change that moved a block boundary would leave the set green and
/// no longer testing overlap. Asserting the counts here is what notices.
#[test]
fn every_range_covers_the_blocks_it_was_chosen_to_cover() {
    let path = fixture("bulk-blocks.xz");
    let table = pgdt_xz_seek::walk(&File::open(&path).expect("the fixture opens"))
        .expect("the fixture walks");
    assert_eq!(table.block_count(), pgdt_xz_seek_fixtures::BULK_BLOCKS_COUNT);
    assert_eq!(table.max_block_uncompressed(), BLOCK);

    for (range, blocks) in ranges() {
        assert_eq!(
            table.blocks_in(range.clone()).len(),
            blocks,
            "{range:?} does not cover the blocks it was chosen for"
        );
    }

    // And the set as a whole is what makes a worker pool overlap: one of its
    // ranges is the whole file, and the rest reach past a single block.
    let spans: Vec<usize> =
        ranges().iter().map(|(r, _)| table.blocks_in(r.clone()).len()).collect();
    assert!(spans.contains(&pgdt_xz_seek_fixtures::BULK_BLOCKS_COUNT));
    assert!(spans.iter().filter(|n| **n > 1).count() >= 4);
}

/// A plan's decoder term is the streams **its own range** touches.
///
/// The dictionary is the one term of the four that is not read off a block, so
/// it is the one that could quietly have been taken file-wide — which is what
/// `Reader::decode_footprint` does, and what a plan must not do: every other
/// size a plan is built from is the range's own. `mixed-dict-streams.xz` is the
/// only file that can tell the two apart, being a `cat` of a 64 KiB-dictionary
/// stream and a 1 MiB one.
///
/// The backend term is asserted as a difference rather than as a constant:
/// `Backend::decoder_state_bytes` is private and is XZ24's to state, and what
/// this file is checking is which streams were consulted.
#[test]
fn a_plans_decoder_is_the_dictionary_of_the_streams_its_range_touches() {
    let path = fixture("mixed-dict-streams.xz");
    for backend in pgdt_xz_seek_harness::compiled_backends() {
        let reader = shared_reader_on(&path, backend);
        let table = reader.index();
        assert_eq!(table.streams.len(), 2);
        assert_eq!(table.streams[0].first_block_dict_size, Some(64 << 10));
        assert_eq!(table.streams[1].first_block_dict_size, Some(1 << 20));

        let first = table.streams[0].uncompressed_size;
        let whole = first + table.streams[1].uncompressed_size;

        let head = reader.plan_range(0..first, BULK);
        let tail = reader.plan_range(first..whole, BULK);
        let both = reader.plan_range(0..whole, BULK);

        // The state term is whatever it is; the *difference* between the arms
        // is exactly the difference between the two declared dictionaries.
        let state = head.decoder_bytes() - (64 << 10);
        assert_eq!(tail.decoder_bytes(), (1 << 20) + state, "{backend}");
        assert_eq!(both.decoder_bytes(), (1 << 20) + state, "{backend}");
        assert!(
            head.decoder_bytes() < both.decoder_bytes(),
            "{backend}: a range inside the small-dictionary stream is charged the file's"
        );

        // A range covering no block builds no decoder at all, so the term is
        // zero rather than the backend's floor.
        assert_eq!(reader.plan_range(0..0, BULK).decoder_bytes(), 0, "{backend}");

        // And one worker over every block agrees with the file-wide query,
        // term for term: `Reader::decoder_bytes` is that same dictionary and
        // backend state without the chunk no decoder on the range path owns,
        // plus the slot and the window a bulk read holds.
        let alone = reader.plan_range(0..whole, Bulk::new(1, u64::MAX));
        assert_eq!(alone.workers(), 1);
        assert_eq!(
            alone.footprint(),
            reader.decoder_bytes() + alone.decoded_slot_bytes() + alone.compressed_window_bytes(),
            "{backend}: one worker over every block is the published footprint,              less the chunk, plus its buffers"
        );
    }
}

/// A dictionary the walk could not read reaches the plan as `memlimit`.
///
/// The test above is the `Some` path. The `None` path is worth about 3× in worker
/// count and is pinned elsewhere only by the hand-built `dict_table` unit test in
/// `src/plan.rs`, never against a table the walk produced — so what this buys is
/// the half that crosses the walk, the `Option` and `max_dict_over`.
/// `corrupt-block-header.xz` is the corpus's only file with a `None`, and its
/// base is `mixed-dict-blocks.xz`, whose *second* block really does declare
/// 1 MiB and really does decode.
///
/// It cannot buy the localization the range form exists for: this file is a
/// **single** stream, so every range in it touches the damaged one. That half is
/// arithmetic over stream indices, which `dict_table` pins directly, and the
/// fixture that would show it at this level is refused —
/// `docs/design/decisions.md`, "D277".
///
/// `Backend::decoder_state_bytes` is private and is XZ24's to state, so the
/// limit is read out as a **difference** between two readers: only a term that is
/// `memlimit` itself moves the charge by exactly what the limit moved.
#[test]
fn a_plans_decoder_charges_the_limit_for_a_dictionary_the_walk_could_not_read() {
    let path = fixture("corrupt-block-header.xz");

    // `Builder`'s default, which is `-9`'s dictionary. The constant itself is
    // private; what this file needs is a second limit to difference against.
    const DEFAULT_LIMIT: u64 = 64 << 20;
    const LOWERED: u64 = 4 << 20;

    for backend in pgdt_xz_seek_harness::compiled_backends() {
        let reader = shared_reader_on(&path, backend);
        let table = reader.index();
        assert_eq!(table.streams.len(), 1);
        assert_eq!(table.streams[0].first_block_dict_size, None, "{backend}");
        let whole = 0..table.uncompressed_size();

        let plan = reader.plan_range(whole.clone(), BULK);
        assert!(
            plan.decoder_bytes() > DEFAULT_LIMIT,
            "{backend}: an unknown dictionary is charged the whole limit, not zero"
        );

        // Every range in the file touches the damaged stream, so a range over
        // one block is charged the same.
        let head = reader.plan_range(0..1, BULK);
        assert_eq!(head.blocks(), 1, "{backend}");
        assert_eq!(head.decoder_bytes(), plan.decoder_bytes(), "{backend}");

        let lowered = Builder::new()
            .backend(backend)
            .memlimit(LOWERED)
            .open(Arc::new(File::open(&path).expect("the fixture opens")))
            .unwrap_or_else(|e| panic!("{backend}: the fixture walks: {e}"));
        assert_eq!(
            plan.decoder_bytes() - lowered.plan_range(whole, BULK).decoder_bytes(),
            DEFAULT_LIMIT - LOWERED,
            "{backend}: the term is the limit itself, not a constant"
        );

        // One damaged stream is this whole file, so the file-wide query charges
        // the same dictionary: it is this plan's decoder plus the reader's own
        // input chunk. That sum is what says the published figure is the sum of
        // its parts, and the chunk moved to the reader when the range read
        // stopped holding one.
        assert_eq!(
            plan.decoder_bytes() + reader.input_chunk_bytes(),
            reader.decode_footprint(),
            "{backend}"
        );
    }
}

/// The plan is read off the blocks the range actually covers, at the public API.
///
/// The arithmetic itself is unit-tested in `src/plan.rs` over the two real
/// files' shapes, which no generated fixture has. What only a real table can
/// check is that its sizes come off the right fields: the decoded slot
/// from the block's uncompressed size, and the compressed window from the
/// block's **whole** extent — header, payload, padding and check — which is what
/// a fetch of that block asks for and is not any single field of the index. The
/// fourth term, the decoder, needs a file whose streams disagree and is the
/// test above.
#[test]
fn a_plan_is_read_off_the_blocks_the_range_covers() {
    let path = fixture("bulk-blocks.xz");
    let reader = shared_reader_on(&path, pgdt_xz_seek_harness::compiled_backends()[0]);
    let table = reader.index();

    for (range, blocks) in ranges() {
        let plan = reader.plan_range(range.clone(), BULK);
        assert_eq!(plan.blocks(), blocks, "{range:?}");

        let covered = &table.blocks[table.blocks_in(range.clone())];
        let slot = covered.iter().map(|b| b.uncompressed_size).max().unwrap_or(0);
        let window = covered.iter().map(|b| b.total_size()).max().unwrap_or(0);
        assert_eq!(plan.decoded_slot_bytes(), slot, "{range:?}");
        assert_eq!(plan.compressed_window_bytes(), window, "{range:?}");
        // Three terms and no fourth: a plan holds a slot, a window and a
        // decoder per worker, and no input chunk at any worker count.
        assert_eq!(
            plan.footprint(),
            plan.workers() as u64 * (slot + window + plan.decoder_bytes())
                + if plan.workers() > 1 { 2 * window } else { 0 },
            "{range:?}"
        );
        assert!(plan.workers() >= 1 && plan.workers() <= blocks.max(1), "{range:?}");
        assert!(plan.fits(), "{range:?} does not fit an unbounded budget");
    }

    // An empty range holds nothing at all, and the read agrees: it allocates
    // neither slot nor decoder.
    assert_eq!(reader.plan_range(0..0, BULK).footprint(), 0);

    // And the budget binds where it is the smaller of the two: a budget of one
    // worker's own three buffers admits exactly one, whatever was asked for.
    let one = reader.plan_range(0..64 * BLOCK, Bulk::new(1, u64::MAX));
    let squeezed = reader.plan_range(0..64 * BLOCK, Bulk::new(64, one.footprint()));
    assert_eq!(one.workers(), 1);
    assert_eq!(squeezed.workers(), 1);
    assert_eq!(squeezed.requested_workers(), 64);
    assert!(squeezed.fits());
    assert!(!reader.plan_range(0..64 * BLOCK, Bulk::new(64, one.footprint() - 1)).fits());
}

/// A damaged block is refused before its bytes are delivered, and it poisons
/// nothing else.
///
/// Bytes are valid up to the fault, and the error names where. Two halves
/// are asserted, and `corrupt-payload-check.xz`'s damage sits in its **first**
/// block, which decides how each is reachable:
///
/// * A range over the damaged block fails, with `BlockCheckFailed` naming that
///   block's own uncompressed range — the position a caller resumes from. The
///   bytes never come back, which is verify-before-return seen from the
///   failure side: a path that delivered first and checked later would have
///   handed over 64 KiB the check then rejected.
/// * A range over the *other* block delivers its bytes with no error at all, so
///   the fault is confined to the block that carries it rather than poisoning
///   the range or the reader.
///
/// The oracle here is the file under `Verify::Off`, not `xz -dc`: `xz` refuses
/// this fixture outright, which is what makes it the fixture for this question.
#[test]
fn a_damaged_block_fails_at_its_own_position_and_leaves_the_rest_alone() {
    let path = fixture("corrupt-payload-check.xz");

    for backend in pgdt_xz_seek_harness::compiled_backends() {
        let reader = shared_reader_on(&path, backend);
        assert_eq!(reader.index().block_count(), 2, "the pair's base");
        let damaged = reader.index().blocks[0].uncompressed_range();
        let good = reader.index().blocks[1].uncompressed_range();

        // The damaged block, read as a range: refused, naming itself.
        let mut read =
            reader.read_range(damaged.clone(), BULK).expect("the range opens without decoding");
        let mut buf = vec![0u8; 4_096];
        assert!(!read.failed(), "{backend}: a fault before the first read");
        match read.read(&mut buf) {
            Err(Error::BlockCheckFailed { uncompressed_range, .. }) => {
                assert_eq!(uncompressed_range, damaged)
            }
            other => panic!("{backend}: a damaged block must not deliver, got {other:?}"),
        }
        // The zero every later call returns is the same zero a delivered range
        // gives, and this is the only thing that tells the two apart.
        assert!(read.failed(), "{backend}: the spent handle reports no fault");
        assert_eq!(read.read(&mut buf).expect("a spent handle reads zero"), 0);
        assert!(read.failed(), "{backend}: the fault stopped being reported");

        // The block beside it is untouched by that, and its bytes are the ones
        // the same file gives with verification off.
        let got = range_read(&reader, &good, 4_093);
        assert_eq!(got.len(), (good.end - good.start) as usize);

        let mut unchecked = Builder::new()
            .backend(backend)
            .verify(pgdt_xz_seek::Verify::Off)
            .open(File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");
        let mut want = vec![0u8; got.len()];
        unchecked.read_at(good.start, &mut want).expect("the seeking path reads the intact block");
        assert!(
            got == want,
            "{backend}: the range read and the seeking path disagree on the \
             block beside the damaged one"
        );
    }
}

/// The worker counts the byte property is also read at.
///
/// **One is the path with no pool in it** and the rest are the pool, from the
/// smallest count that builds one to as many workers as the shorter of the two
/// ranges it is read over has blocks. One worker means no pool, so both ends
/// are the same entry point at one declared parameter, so a disagreement
/// between two of these is a disagreement about nothing but the count.
const COUNTS: &[usize] = &[1, 2, 3, 8, 64];

/// A source that records every read made through it.
///
/// It is the only way to ask what the fetch stage did: the pool is private, its
/// threads are unnamed in the API, and the source is the one thing a test can
/// put underneath it. `Clone + Send + 'static` because `read_range` asks for
/// that, and the log is shared by every clone so that the reader's own walk and
/// the fetcher's reads land in one list.
#[derive(Clone)]
struct Watched {
    bytes: Arc<[u8]>,
    reads: Arc<Mutex<Vec<Range<u64>>>>,
}

impl Watched {
    fn over(path: &std::path::Path) -> Watched {
        Watched {
            bytes: std::fs::read(path).expect("the fixture reads").into(),
            reads: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn take_log(&self) -> Vec<Range<u64>> {
        std::mem::take(&mut self.reads.lock().expect("the log is not poisoned"))
    }

    fn reads_so_far(&self) -> usize {
        self.reads.lock().expect("the log is not poisoned").len()
    }
}

impl CompressedSource for Watched {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let end = (offset + buf.len() as u64).min(self.bytes.len() as u64);
        let n = end.saturating_sub(offset) as usize;
        buf[..n].copy_from_slice(&self.bytes[offset as usize..offset as usize + n]);
        self.reads.lock().expect("the log is not poisoned").push(offset..offset + n as u64);
        Ok(n)
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.bytes.len() as u64)
    }
}

/// Every worker count delivers the same bytes, and they are `xz`'s.
///
/// This is the property a pool exists to preserve rather than to provide: the
/// bytes must not depend on how many threads produced them. It is asked over
/// the whole file — 256 blocks, so the count is what binds at every entry in
/// `COUNTS` — and over the 64-block run whose first and last blocks are decoded
/// for a few bytes each, which is where an off-by-one in the reorder buffer
/// would show as a shifted range rather than as a missing block.
///
/// The fill is the prime one, so a fill boundary never coincides with a block
/// boundary and the delivery head is routinely mid-block when the next result
/// arrives.
#[test]
fn every_worker_count_delivers_the_same_bytes() {
    let path = fixture("bulk-blocks.xz");
    let plaintext =
        pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("the oracle decodes the fixture");

    for backend in pgdt_xz_seek_harness::compiled_backends() {
        let reader = shared_reader_on(&path, backend);
        for range in [0..SIZE, 16 * BLOCK + 12_345..80 * BLOCK - 12_345] {
            let len = (range.end - range.start) as usize;
            let want = expected(&plaintext, range.start, len);
            for &workers in COUNTS {
                let mut out = Vec::new();
                let mut buf = vec![0u8; 4_093];
                let mut read = reader
                    .read_range(range.clone(), Bulk::new(workers, u64::MAX))
                    .expect("the range opens");
                assert_eq!(
                    read.plan().workers(),
                    workers.min(read.plan().blocks()),
                    "{backend} at {workers} workers over {range:?}"
                );
                loop {
                    let n = read.read(&mut buf).expect("the range delivers");
                    out.extend_from_slice(&buf[..n]);
                    if n < buf.len() {
                        break;
                    }
                }
                assert!(
                    out == want,
                    "{backend} at {workers} workers over {range:?}: {} bytes against \
                     xz -dc's {}",
                    out.len(),
                    want.len()
                );
            }
        }
    }
}

/// The fetch stage reads each block's own compressed extent, once, ascending.
///
/// The order is a **promise** rather than an implementation detail: the
/// composition it exists for plugs a prefetching source underneath this crate,
/// issuing concurrent ranged GETs ahead of the fetcher's cursor, and a
/// prefetcher can only anticipate an order it can predict. So the assertion is
/// three things at once — one read per block, each read exactly
/// `BlockTask::compressed_range`, and the starts non-decreasing — because a
/// fetcher that coalesced, split or reordered would still deliver the right
/// bytes and would silently break that composition.
///
/// The reader's own walk is read through the same source and is excluded by
/// clearing the log after it: the walk reads backwards by construction, which is
/// its own invariant and is asserted in `tests/drivers.rs`.
#[test]
fn the_fetch_stage_reads_each_block_once_in_ascending_order() {
    let path = fixture("bulk-blocks.xz");
    let source = Watched::over(&path);
    let reader = Builder::new().open(source.clone()).expect("the fixture walks");
    let table = reader.index().clone();
    source.take_log();

    let range = 8 * BLOCK..40 * BLOCK;
    let covered = table.blocks_in(range.clone());
    let mut read =
        reader.read_range(range.clone(), Bulk::new(4, u64::MAX)).expect("the range opens");
    assert!(read.plan().workers() > 1, "this range must run on the pool");

    let mut buf = vec![0u8; 4_093];
    while read.read(&mut buf).expect("the range delivers") == buf.len() {}
    drop(read);

    let log = source.take_log();
    let want: Vec<Range<u64>> = table.blocks[covered]
        .iter()
        .map(|b| b.compressed_offset..b.compressed_offset + b.total_size())
        .collect();
    assert_eq!(log, want, "the fetch stage did not read each block's whole extent once, ascending");
}

/// Dropping the handle stops the threads, and nothing reads the source after.
///
/// `Drop` is the only cancellation there is, so what has to be true is
/// that it actually joins: a `Drop` that signalled and returned would leave a
/// fetcher reading a caller's source after the caller believed the read was
/// over, which over a remote source is billed round trips nobody asked for.
///
/// Two halves, and the first is what makes the second meaningful. The pool must
/// still be *running* when the handle is dropped — asserted by the fetcher
/// having read far fewer blocks than the range covers, which the exactly-N slot
/// bound guarantees after a single small fill — and then the read count must not
/// move again once `drop` has returned.
#[test]
fn dropping_a_range_read_stops_the_fetch_stage() {
    let path = fixture("bulk-blocks.xz");
    let source = Watched::over(&path);
    let reader = Builder::new().open(source.clone()).expect("the fixture walks");
    source.take_log();

    let mut read = reader.read_range(0..SIZE, Bulk::new(8, u64::MAX)).expect("the range opens");
    let mut buf = vec![0u8; 4_093];
    assert_eq!(read.read(&mut buf).expect("the range delivers"), buf.len());
    drop(read);

    let stopped_at = source.reads_so_far();
    assert!(
        stopped_at < pgdt_xz_seek_fixtures::BULK_BLOCKS_COUNT,
        "the fetcher had already read all {stopped_at} blocks, so the drop \
         cancelled nothing observable"
    );
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(
        source.reads_so_far(),
        stopped_at,
        "the source was read after the handle was dropped, so `Drop` did not join"
    );
}

/// A fault behind good bytes arrives at its own position, through the pool.
///
/// `corrupt-payload-derail.xz` damages its **second** block, which is the shape
/// `corrupt-payload-check.xz` cannot ask: with two workers the fault is found
/// while the delivery head is still on block 0, so it must wait its turn rather
/// than poisoning the block in front of it. That is the mid-range failure rule
/// read against a pool rather than against one thread — *"a fault in block k+3 is found while the
/// caller is still consuming block k"* — and the bytes the first call returned
/// are the ones the seeking path gives.
///
/// The handle is spent afterwards: an error ends the range at every worker
/// count. The second read is the assertion that matters here — without the
/// terminal flag it would wait on decoders that have exited and report the
/// caller's source as having failed, which is the wrong file blamed for the
/// right fault. `failed()` is asserted on both sides of the fault, because that
/// zero is also what a fully delivered range returns.
#[test]
fn a_fault_behind_good_bytes_waits_its_turn_through_the_pool() {
    let path = fixture("corrupt-payload-derail.xz");
    let block = pgdt_xz_seek_fixtures::CORRUPT_BASE_BLOCK as u64;

    for backend in pgdt_xz_seek_harness::compiled_backends() {
        let reader = shared_reader_on(&path, backend);
        assert_eq!(reader.index().block_count(), 2);

        let mut read =
            reader.read_range(0..2 * block, Bulk::new(2, u64::MAX)).expect("the range opens");
        assert_eq!(read.plan().workers(), 2, "{backend}: this range is the pool");

        let mut buf = vec![0u8; block as usize];
        assert_eq!(
            read.read(&mut buf).expect("the good block delivers"),
            buf.len(),
            "{backend}: the block ahead of the damage did not deliver"
        );

        let mut unchecked = Builder::new()
            .backend(backend)
            .verify(pgdt_xz_seek::Verify::Off)
            .open(File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");
        let mut want = vec![0u8; block as usize];
        unchecked.read_at(0, &mut want).expect("the seeking path reads the intact block");
        assert!(buf == want, "{backend}: the pool's good block is not the file's");

        assert!(!read.failed(), "{backend}: the good block ahead of the damage reported a fault");

        let err = read.read(&mut buf).expect_err("the damaged block must not deliver");
        assert!(
            matches!(err, Error::BlockDataError { .. }),
            "{backend}: a derailed chunk is a data error, got {err:?}"
        );
        assert_eq!(
            read.read(&mut buf).expect("a spent handle reads zero"),
            0,
            "{backend}: an error must end the range"
        );
        assert!(
            read.failed(),
            "{backend}: the spent handle is indistinguishable from a delivered one"
        );
    }
}
