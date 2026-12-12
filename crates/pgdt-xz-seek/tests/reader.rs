//! `Reader::read_at` against `xz -dc`'s bytes.
//!
//! **A subset of the sweep `tests/sweep.rs` asserts**: the boundary and EOF
//! pairs, a seeded random set, and a full sequential walk at several buffer
//! sizes, over every `intact` fixture (`tests/common`), in one order. The exhaustive fixture, the two orders and the literal
//! `xz -dc | dd skip= count=` pipeline are the report's; the damaged fixtures
//! against the error taxonomy are `tests/taxonomy.rs`'s.
//!
//! It is kept beside the report because a failure here names a fixture and a
//! pair in the assertion message rather than through a report value, and
//! because the four tests below the sweep pin things bytes alone would not
//! show — the verification states, the seek-away escape, the memory limit, and
//! that a sequential walk verifies its last block.
//!
//! **Those four run under every compiled backend**, and they are the only ones
//! here that do. Each is a claim about what the reader *decides* rather than
//! about the bytes it returns, and a decision established under one backend is
//! established for one backend: `Verify` is per-block state the seam knows
//! nothing about, the escape completes a check on a block a backend abandoned
//! part-way, and the memory limit is compared against a dictionary the header
//! declares — where the two arms genuinely differ on what will decode
//! (`KD209`). The byte subset above them takes no axis
//! because the sweep already sweeps every pair under every backend, and a second
//! copy of that would cost minutes to re-assert it.
//!
//! The oracle is [`pgdt_xz_seek_harness::oracle::plaintext_for`] — `xz -dc` decoded once and
//! held in memory, sliced per pair. Every assertion below is
//! `read_at(offset, len) == plaintext[offset..offset + len]`, clamped at the
//! end of the file, which is the property the whole crate exists to have.

use std::fs::File;
use std::sync::Arc;

use pgdt_xz_seek::{Builder, Verify, Window};

mod common;
use common::{check_pair, compiled_backends, expected, fixture, intact, pairs, reader, reader_on};

/// **The differential evidence for the positioned read.** Every structured pair
/// over every `intact` fixture, against `xz -dc`.
///
/// One long-lived reader per fixture, so the continuation arithmetic is what
/// serves most of these: the pairs are visited in an order that walks
/// backward, forward within a block and forward across blocks, which is the
/// whole of what `route` has to get right.
#[test]
fn every_structured_pair_returns_the_bytes_xz_produces() {
    let mut pairs_run = 0usize;
    for name in intact() {
        let path = fixture(name);
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path)
            .unwrap_or_else(|e| panic!("{name}: the oracle: {e}"));
        let table = pgdt_xz_seek::walk(&File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");
        assert_eq!(plaintext.len() as u64, table.uncompressed_size(), "{name}");

        let mut r = reader(&path);
        for (offset, len) in pairs(&table) {
            check_pair(&mut r, &plaintext, name, offset, len);
            pairs_run += 1;
        }
    }
    assert!(pairs_run > 4_000, "{pairs_run} pairs run");
}

/// A full sequential walk at several buffer sizes: the first downstream's real
/// pattern, and the one place `read_at` has to fill across block and stream
/// boundaries call after call.
#[test]
fn a_sequential_walk_reproduces_the_whole_plaintext() {
    for name in intact() {
        let path = fixture(name);
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");
        for size in [1usize, 7, 4096, 100_000] {
            let mut r = reader(&path);
            let mut buf = vec![0u8; size];
            let mut got = Vec::with_capacity(plaintext.len());
            loop {
                let n = r
                    .read_at(got.len() as u64, &mut buf)
                    .unwrap_or_else(|e| panic!("{name} at {} buf {size}: {e}", got.len()));
                if n == 0 {
                    break;
                }
                // Fill-or-EOF: a short return is the end of the file and
                // nothing else.
                assert!(
                    n == size || got.len() + n == plaintext.len(),
                    "{name}: short read of {n} at {} that is not EOF",
                    got.len()
                );
                got.extend_from_slice(&buf[..n]);
            }
            assert!(got == plaintext, "{name} at buffer size {size}");
        }
    }
}

/// N readers over one source return exactly what one reader does.
///
/// **This is the claim the trait's own documentation makes and the crate could
/// not honour.** `CompressedSource::read_at` takes `&self` so that N readers
/// share one source, but a [`Reader`](pgdt_xz_seek::Reader) owns its source by
/// value, so the shared shapes are `Reader<&File>` and `Reader<Arc<File>>` —
/// and neither compiled until `&T` and `Arc<T>` became sources themselves.
///
/// The two borrowed readers are driven **interleaved and at different
/// positions**, because the failure this would catch is shared state: each
/// reader owns its own live decode and the source is only asked for bytes at an
/// offset, so a divergence would mean one of those two sentences is false. One
/// owning reader is run beside them as the control, and all three are compared
/// to `xz -dc`'s bytes rather than to each other.
#[test]
fn n_readers_over_one_source_agree_with_one() {
    for name in ["many-blocks.xz", "many-streams.xz"] {
        let path = fixture(name);
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");
        let file = File::open(&path).expect("the fixture opens");
        let table = pgdt_xz_seek::walk(&file).expect("the fixture walks");

        // Two readers over one borrowed file, and one over an `Arc` of another.
        let mut a = pgdt_xz_seek::Reader::new(&file).expect("&File is a source");
        let mut b = pgdt_xz_seek::Reader::new(&file).expect("&File is a source");
        let shared = Arc::new(File::open(&path).expect("the fixture opens"));
        let mut c = pgdt_xz_seek::Reader::new(Arc::clone(&shared)).expect("Arc<File> is a source");
        let mut owning = reader(&path);

        // `a` walks the pairs forward and `b` walks them backward, so the two
        // are in different blocks for most of the run.
        let all = pairs(&table);
        let head = all.iter().take(300);
        let tail = all.iter().rev().take(300);
        for ((&(ao, al), &(bo, bl)), &(co, cl)) in head.zip(tail).zip(all.iter().skip(7)) {
            let want_a = check_pair(&mut owning, &plaintext, name, ao, al);
            assert_eq!(check_pair(&mut a, &plaintext, name, ao, al), want_a, "{name}");
            check_pair(&mut b, &plaintext, name, bo, bl);
            check_pair(&mut c, &plaintext, name, co, cl);
        }

        // The table each of them walked is the same table.
        assert_eq!(*a.index(), table, "{name}");
        assert_eq!(*c.index(), table, "{name}");
        assert_eq!(Arc::strong_count(&shared), 2, "{name}");
    }
}

/// A reader over a whole-file [`Window`] reads what a reader over the file does.
///
/// The window's own arithmetic is unit-tested and the walk runs over one in
/// `tests/walk.rs`; this is the same substitution at the public API, with a
/// decode under it — the reader is handed a window in place of the file and
/// nothing else changes, which is what "a window is a source" has to mean for
/// the caller who fetches a whole small file once and never opens it.
///
/// Every fifth structured pair rather than all of them: the pairs are the byte
/// sweep's job, and what is under test here is the source beneath the reader,
/// which does not vary with the pair.
#[test]
fn a_reader_over_a_whole_file_window_agrees_with_one_over_the_file() {
    for name in ["many-blocks.xz", "filter-x86.xz"] {
        let path = fixture(name);
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let table = pgdt_xz_seek::walk(&File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");

        let window = Window::new(0, bytes.len() as u64, bytes);
        let mut windowed = pgdt_xz_seek::Reader::new(window).expect("a window is a source");
        let mut owning = reader(&path);
        assert_eq!(*windowed.index(), table, "{name}");

        for &(offset, len) in pairs(&table).iter().step_by(5) {
            assert_eq!(
                check_pair(&mut windowed, &plaintext, name, offset, len),
                check_pair(&mut owning, &plaintext, name, offset, len),
                "{name} at {offset}+{len}"
            );
        }
    }
}

/// A read past the end of the file returns zero, and so does a zero-length
/// buffer anywhere.
#[test]
fn past_the_end_is_zero_bytes_and_not_an_error() {
    for name in ["one-block.xz", "many-blocks.xz", "empty-stream.xz"] {
        let path = fixture(name);
        let mut r = reader(&path);
        let size = pgdt_xz_seek::walk(&File::open(&path).unwrap()).unwrap().uncompressed_size();
        let mut buf = [0u8; 64];
        assert_eq!(r.read_at(size, &mut buf).unwrap(), 0, "{name}");
        assert_eq!(r.read_at(size + 1_000_000, &mut buf).unwrap(), 0, "{name}");
        assert_eq!(r.read_at(0, &mut []).unwrap(), 0, "{name}");
    }
}

/// The same bytes come out under all three verification states.
///
/// Verification decides what is *checked*, never what is returned — so a
/// divergence here would mean a state was changing the decode rather than the
/// checking of it.
#[test]
fn the_verification_states_agree_on_the_bytes() {
    for backend in compiled_backends() {
        for name in ["many-blocks.xz", "check-sha256.xz", "check-none.xz"] {
            let path = fixture(name);
            let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");
            let table = pgdt_xz_seek::walk(&File::open(&path).unwrap()).unwrap();
            for verify in [Verify::Full, Verify::Streaming, Verify::Off] {
                let mut r = Builder::new()
                    .verify(verify)
                    .backend(backend)
                    .open(File::open(&path).expect("the fixture opens"))
                    .expect("the fixture walks");
                for (offset, len) in pairs(&table).into_iter().take(400) {
                    let mut buf = vec![0u8; len];
                    let n = r.read_at(offset, &mut buf).unwrap_or_else(|e| {
                        panic!("{backend} {name} {verify:?} at {offset}+{len}: {e}")
                    });
                    let want = expected(&plaintext, offset, len);
                    assert_eq!(n, want.len(), "{backend} {name} {verify:?} at {offset}+{len}");
                    assert!(buf[..n] == *want, "{backend} {name} {verify:?} at {offset}+{len}");
                }
            }
        }
    }
}

/// A stream whose check id nothing implements is refused under `Verify::Full`
/// and read under the other two, which is what `xz` itself does (XZ2).
///
/// The refusal comes from the first `read_at` rather than from `Reader::new`:
/// the walk records the check and leaves the shape inspectable, and only
/// decoding a block in such a stream is the thing full verification cannot
/// honour.
#[test]
fn a_reserved_check_id_is_refused_only_under_full_verification() {
    let path = fixture("reserved-check.xz");
    let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");

    let mut full = reader(&path);
    let mut buf = vec![0u8; 1024];
    let e = full.read_at(0, &mut buf).unwrap_err();
    assert!(matches!(e, pgdt_xz_seek::Error::UnsupportedCheck { check_id: 0x05, .. }), "{e}");

    for verify in [Verify::Streaming, Verify::Off] {
        let mut r = Builder::new().verify(verify).open(File::open(&path).unwrap()).unwrap();
        let n = r.read_at(0, &mut buf).unwrap_or_else(|e| panic!("{verify:?}: {e}"));
        assert!(buf[..n] == plaintext[..n], "{verify:?}");
    }
}

/// The memory limit reaches the decode through the builder, and it is the
/// dictionary the *header* declares that is compared — before anything is
/// built.
#[test]
fn the_builder_s_memory_limit_refuses_a_dictionary_over_it() {
    let path = fixture("large-dict.xz");
    let mut buf = [0u8; 64];

    for backend in compiled_backends() {
        // `-9` declares 64 MiB whatever the input size (XZ3), which is the
        // default: the default admits every preset the CLI produces.
        assert!(reader_on(&path, backend).read_at(0, &mut buf).is_ok(), "{backend}");

        let mut tight = Builder::new()
            .memlimit((64 << 20) - 1)
            .backend(backend)
            .open(File::open(&path).unwrap())
            .expect("the walk compares no dictionary against the limit, so it is unaffected");
        let e = tight.read_at(0, &mut buf).unwrap_err();
        assert!(
            matches!(
                e,
                pgdt_xz_seek::Error::MemoryLimitExceeded {
                    required: 67_108_864,
                    limit,
                    ..
                } if limit == (64 << 20) - 1
            ),
            "{backend}: {e}"
        );
    }
}

/// Under `Verify::Full`, seeking away from a partly-decoded block completes its
/// check first — so a corrupt block reports even when the caller read only
/// bytes ahead of the damage and then moved on.
///
/// Under `Verify::Streaming` the same reads succeed, because the abandoned
/// block's check is dropped. That divergence *is* the escape: it is the only
/// thing the two states do differently over a check this crate computes, and it is what makes "verified by
/// default" true of a random-access run rather than only of a forward one.
#[test]
fn the_seek_away_escape_is_what_separates_full_from_streaming() {
    let path = fixture("check-crc64.xz");
    let good = std::fs::read(&path).expect("the fixture reads");
    let whole: &[u8] = &good;
    let table = pgdt_xz_seek::walk(&whole).expect("the fixture walks");
    assert!(table.blocks.len() >= 2);
    let block = table.blocks[0];

    // One bit flipped in the stored check of the first block: the payload
    // decodes perfectly, and only the comparison can fail.
    let mut bad = good.clone();
    let at =
        (block.compressed_offset + block.total_size() - table.streams[0].check.size()) as usize;
    bad[at] ^= 0x01;

    for backend in compiled_backends() {
        let open = |verify| {
            Builder::new()
                .verify(verify)
                .backend(backend)
                .open(bad.as_slice())
                .expect("the walk is untouched")
        };

        // Read the head of block 0 and then jump into block 1. Under full
        // verification, leaving block 0 completes it and the check fails.
        let mut buf = vec![0u8; 64];
        let mut full = open(Verify::Full);
        assert_eq!(full.read_at(0, &mut buf).unwrap(), 64, "{backend}");
        let e = full.read_at(table.blocks[1].uncompressed_offset, &mut buf).unwrap_err();
        assert!(
            matches!(
                &e,
                pgdt_xz_seek::Error::BlockCheckFailed { compressed_offset, uncompressed_range }
                    if *compressed_offset == block.compressed_offset
                        && *uncompressed_range == block.uncompressed_range()
            ),
            "{backend}: {e}"
        );

        // Streaming drops the abandoned block's check, so the same two reads pass.
        let mut streaming = open(Verify::Streaming);
        assert_eq!(streaming.read_at(0, &mut buf).unwrap(), 64, "{backend}");
        assert_eq!(
            streaming.read_at(table.blocks[1].uncompressed_offset, &mut buf).unwrap(),
            64,
            "{backend}"
        );

        // Reading block 0 to its end still fails under Streaming: the check is
        // computed and compared for a block the reader does finish.
        let mut streaming = open(Verify::Streaming);
        let mut whole_block = vec![0u8; block.uncompressed_size as usize + 64];
        let e = streaming.read_at(0, &mut whole_block).unwrap_err();
        assert!(matches!(e, pgdt_xz_seek::Error::BlockCheckFailed { .. }), "{backend}: {e}");

        // `Off` computes nothing, so every read succeeds.
        let mut off = open(Verify::Off);
        assert_eq!(off.read_at(0, &mut whole_block).unwrap(), whole_block.len(), "{backend}");
    }
}

/// A `--check=none` stream has nothing to complete, so the escape does not run
/// there — and the bytes are still the oracle's.
#[test]
fn a_check_none_stream_needs_no_escape() {
    let path = fixture("check-none.xz");
    let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");
    let table = pgdt_xz_seek::walk(&File::open(&path).unwrap()).unwrap();
    assert_eq!(table.streams[0].check, pgdt_xz_seek::Check::None);
    assert!(table.blocks.len() >= 2);

    let mut r = reader(&path);
    let mut buf = vec![0u8; 64];
    // Read the head of each block in turn, abandoning every one of them.
    for b in &table.blocks {
        let o = b.uncompressed_offset;
        assert_eq!(r.read_at(o, &mut buf).unwrap(), 64);
        assert!(buf[..] == plaintext[o as usize..o as usize + 64]);
    }
}

/// A file read straight through verifies its **last** block too.
///
/// Nothing ever seeks away from the last block, so if a block's check were only
/// compared when the reader left it, a sequential walk — the commonest access
/// pattern there is — would return the tail of every file unverified. The check
/// is instead compared on the call that produces the block's last byte, which
/// is what this pins: with one bit flipped in the last block's stored check,
/// the walk must fail rather than run to completion.
#[test]
fn a_sequential_walk_verifies_the_last_block() {
    for backend in compiled_backends() {
        for name in ["check-crc32.xz", "check-crc64.xz", "check-sha256.xz"] {
            let good = std::fs::read(fixture(name)).expect("the fixture reads");
            let whole: &[u8] = &good;
            let table = pgdt_xz_seek::walk(&whole).expect("the fixture walks");
            let last = *table.blocks.last().expect("the fixture has blocks");
            let check = table.streams.last().unwrap().check;

            let mut bad = good.clone();
            let at = (last.compressed_offset + last.total_size() - check.size()) as usize;
            bad[at] ^= 0x01;

            for verify in [Verify::Full, Verify::Streaming] {
                let mut r = Builder::new()
                    .verify(verify)
                    .backend(backend)
                    .open(bad.as_slice())
                    .expect("the walk is untouched");
                let mut buf = vec![0u8; 8192];
                let mut at = 0u64;
                let e = loop {
                    match r.read_at(at, &mut buf) {
                        Ok(0) => panic!(
                            "{backend} {name} {verify:?}: the walk finished without verifying"
                        ),
                        Ok(n) => at += n as u64,
                        Err(e) => break e,
                    }
                };
                assert!(
                    matches!(
                        &e,
                        pgdt_xz_seek::Error::BlockCheckFailed { compressed_offset, .. }
                            if *compressed_offset == last.compressed_offset
                    ),
                    "{backend} {name} {verify:?}: {e}"
                );
            }

            // `Off` computes nothing, so the same walk runs clean.
            let mut r =
                Builder::new().verify(Verify::Off).backend(backend).open(bad.as_slice()).unwrap();
            let mut buf = vec![0u8; 8192];
            let mut at = 0u64;
            loop {
                let n = r
                    .read_at(at, &mut buf)
                    .unwrap_or_else(|e| panic!("{backend} {name} Off at {at}: {e}"));
                if n == 0 {
                    break;
                }
                at += n as u64;
            }
            assert_eq!(at, table.uncompressed_size(), "{backend} {name} Off");
        }
    }
}
