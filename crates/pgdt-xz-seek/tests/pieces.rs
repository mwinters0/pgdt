//! The public pieces: a block, its compressed bytes, and the caller's buffer.
//!
//! The second product for a parallel caller is not the pool but the pieces a
//! caller drives itself — [`BlockTask`] plus a [`Window`] over the block's compressed range —
//! because the parallel unit a consumer wants is often one worker decoding *and
//! parsing* one block on one thread, which a pool that hands back ordered bytes
//! forecloses.
//!
//! The property is the harness's own, read one block at a time:
//!
//! > for every block, the pieces deliver exactly the bytes `xz -dc` produces
//! > over that block's uncompressed range.
//!
//! **It is asserted here at the public API, and `src/decode.rs` asserts the
//! same bytes through the internal decode.** The two are not the same question:
//! this one goes through the check the *task* resolved off the stream, the
//! extent the *task* computed for the fetch, and a window that refuses every
//! byte outside it — so a task that paired a block with the wrong stream's
//! check, or that named `unpadded_size` where `total_size` was meant, fails
//! here.
//!
//! **The handle is the same property read in pieces.** `BlockTask::begin` hands
//! back a `BlockRead`, for a caller whose buffer is smaller than a block, and it
//! is held to the same sentence: what a handle walked forward delivers is what
//! `xz -dc` produces over the same range, and a handle completed over a damaged
//! block refuses it where `decode_into` refuses it. The forward walk runs every
//! block **from the file and from a window over its own compressed range** and
//! compares the two **step for step** — otherwise the window-fed branch, which
//! is the one a remote caller ships on, has no local twin to disagree with; the
//! landing arm runs both sources and compares bytes; the tiny-step, damaged and
//! cross-thread arms are window-fed only, the window being the shape under
//! test there.

mod common;

use std::cell::Cell;
use std::fs::File;
use std::sync::Arc;

use pgdt_xz_seek::{BlockRead, BlockTask, Builder, Error, Reader, Verify, Window};

use common::{compiled_backends, fixture, reader_on};

/// A window holding exactly the bytes one task needs, cut from a file already
/// in memory.
///
/// The extent is the task's own — `total_size()`, not `unpadded_size` — because
/// the point is to check that number, not to restate it here.
fn window_for(bytes: &[u8], task: &pgdt_xz_seek::BlockTask) -> Window<Vec<u8>> {
    let extent = task.compressed_range();
    Window::new(
        extent.start,
        bytes.len() as u64,
        bytes[extent.start as usize..extent.end as usize].to_vec(),
    )
}

/// **The differential evidence for the pieces.** Every block of every intact
/// fixture, decoded through the pieces out of a window over its own compressed
/// range, against `xz -dc`.
///
/// Three things are under test that the internal per-block decode cannot reach:
/// the check `Reader::block_task` resolved from the block's *enclosing stream*
/// (`mixed-checks.xz` is the file whose streams' checks differ), the fetch extent
/// the task computed, and the fill contract —
/// the buffer is the largest block in the file, as a pool's slot would be, so
/// every block but the largest is asked to fill a prefix and leave the rest
/// alone.
///
/// `reserved-check.xz` is excluded for the reason it is excluded everywhere: its
/// stream declares a check id nothing implements, and full verification refuses
/// it rather than decoding it.
#[test]
fn every_block_decodes_through_the_pieces_to_the_bytes_xz_produces() {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");
    let mut blocks = 0usize;
    let mut decodes = 0usize;
    let mut files = 0usize;

    for f in
        pgdt_xz_seek_fixtures::FIXTURES.iter().filter(|f| f.intact && f.name != "reserved-check.xz")
    {
        let path = dir.join(f.name);
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path)
            .unwrap_or_else(|e| panic!("{}: {e}", f.name));
        files += 1;

        for backend in compiled_backends() {
            let reader = reader_on(&path, backend);
            // One slot, sized to the largest block, and reused for every block
            // — which is the pool's own decoded-block slot, and the shape that would
            // notice a decode writing past the block it was given.
            let mut slot = vec![0xAAu8; reader.index().max_block_uncompressed() as usize];

            for i in 0..reader.index().block_count() {
                let task = reader.block_task(i).expect("a block the table lists");
                let window = window_for(&bytes, &task);
                // Refilled per block: the slot is the largest block's size, so
                // what a short block leaves untouched is the *previous* block's
                // output unless this puts the sentinel back.
                slot.fill(0xAA);
                task.decode_into(&window, &mut slot)
                    .unwrap_or_else(|e| panic!("{} block {i} on {backend}: {e}", f.name));

                let r = task.uncompressed_range();
                assert_eq!(task.uncompressed_len(), r.end - r.start);
                assert!(
                    slot[..task.uncompressed_len() as usize]
                        == plaintext[r.start as usize..r.end as usize],
                    "{} block {i} on {backend}: bytes differ from xz -dc",
                    f.name
                );
                assert!(
                    slot[task.uncompressed_len() as usize..].iter().all(|b| *b == 0xAA),
                    "{} block {i} on {backend}: the decode wrote past the block",
                    f.name
                );
                decodes += 1;
            }
            blocks += reader.index().block_count();
        }

        // Past the last block there is no task, whatever the caller's
        // arithmetic did.
        let reader = reader_on(&path, compiled_backends()[0]);
        let n = reader.index().block_count();
        assert!(reader.block_task(n).is_none(), "{}", f.name);
        assert!(reader.block_task(usize::MAX).is_none(), "{}", f.name);
    }

    assert_eq!(files, 19, "every intact fixture but the reserved-check one");
    assert_eq!(decodes, blocks);
    assert!(blocks >= 86 * compiled_backends().len(), "{blocks} blocks");
}

/// The pieces compose the way they are meant to: tasks and windows on one
/// thread, decodes on others, and the answer is `xz -dc`'s.
///
/// It is what a `Send + 'static` task and a `Send` window are *for*, and neither
/// capability is declared anywhere — both are auto-traits — so a thread is what
/// asserts them at the composition rather than at the type. The decoded bytes
/// never come back through a channel: each worker returns only whether its own
/// bytes agreed, which is the shape whose whole point is that a decoded block
/// stays on the thread that decoded it.
#[test]
fn the_pieces_decode_on_other_threads_and_agree_with_xz() {
    let path = fixture("many-blocks.xz");
    let bytes: Arc<[u8]> = std::fs::read(&path).expect("the fixture reads").into();
    let plaintext =
        Arc::new(pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("the oracle decodes"));

    for backend in compiled_backends() {
        let reader = reader_on(&path, backend);
        let workers: Vec<_> = (0..reader.index().block_count())
            .map(|i| {
                let task = reader.block_task(i).expect("a block the table lists");
                // One `Arc<[u8]>` over the whole file, shared by every worker:
                // the shape a coalesced fetch hands to the several blocks it
                // covers, and the reason the backing is generic at all.
                let window = Window::new(0, bytes.len() as u64, Arc::clone(&bytes));
                let plaintext = Arc::clone(&plaintext);
                std::thread::spawn(move || {
                    let mut out = vec![0u8; task.uncompressed_len() as usize];
                    task.decode_into(&window, &mut out)
                        .unwrap_or_else(|e| panic!("block {i}: {e}"));
                    let r = task.uncompressed_range();
                    out == plaintext[r.start as usize..r.end as usize]
                })
            })
            .collect();

        let agreed: Vec<bool> =
            workers.into_iter().map(|w| w.join().expect("a worker panicked")).collect();
        assert_eq!(agreed.len(), reader.index().block_count());
        assert!(agreed.len() > 1, "one worker is not a composition");
        assert!(
            agreed.iter().all(|ok| *ok),
            "{backend}: a block decoded off-thread disagrees with xz -dc"
        );
    }
}

/// The check is compared **before** the bytes are handed back, which is the one
/// thing this path promises that the seeking path does not.
///
/// `corrupt-payload-check.xz`'s first block decodes to its declared length and
/// fails its check, so it is exactly the shape where a path that returned bytes
/// first and verified later would look identical — until the caller had already
/// used them. Here the call fails and there is nothing to use.
///
/// The weaker verification states stay available on this path, and
/// `Verify::Off` is what shows the refusal above was the check rather than the
/// decode: the same block, the same task shape, and the bytes come back.
#[test]
fn a_task_verifies_before_it_returns_and_verify_off_still_turns_it_off() {
    let path = fixture("corrupt-payload-check.xz");
    let bytes = std::fs::read(&path).expect("the fixture reads");

    for backend in compiled_backends() {
        let reader = reader_on(&path, backend);
        assert_eq!(reader.index().block_count(), 2, "the pair's base");
        let task = reader.block_task(0).expect("the damaged block");
        let window = window_for(&bytes, &task);
        let mut out = vec![0u8; task.uncompressed_len() as usize];

        let e = task
            .decode_into(&window, &mut out)
            .expect_err("a block whose check fails must not return Ok");
        match e {
            Error::BlockCheckFailed { compressed_offset, ref uncompressed_range } => {
                assert_eq!(compressed_offset, task.compressed_range().start);
                assert_eq!(*uncompressed_range, task.uncompressed_range());
            }
            other => panic!("{backend}: expected a failed check, got {other}"),
        }

        // Off, and the same bytes the seeking path returns under `Off`.
        let off = Builder::new()
            .backend(backend)
            .verify(Verify::Off)
            .open(File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");
        let task = off.block_task(0).expect("the damaged block");
        task.decode_into(&window, &mut out)
            .unwrap_or_else(|e| panic!("{backend} with verification off: {e}"));

        let mut serial = Builder::new()
            .backend(backend)
            .verify(Verify::Off)
            .open(File::open(&path).expect("the fixture opens"))
            .expect("the fixture walks");
        let mut want = vec![0u8; out.len()];
        serial.read_at(0, &mut want).expect("the seeking path reads");
        assert!(
            out == want,
            "{backend}: the pieces and the seeking path disagree under Verify::Off"
        );
    }
}

/// A task built from a persisted table decodes without the file ever being
/// walked, and without the reader reading a byte.
///
/// That is the path a caller takes on every run after the first, and it is the
/// one where the pieces have to stand on the table alone: `open_with_table`
/// reads nothing but the source's size, and the only bytes that reach a decode
/// are the ones the caller fetched into the window.
#[test]
fn a_task_out_of_a_persisted_table_decodes_from_the_window_alone() {
    let path = fixture("mixed-checks.xz");
    let bytes = std::fs::read(&path).expect("the fixture reads");
    let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("the oracle decodes");
    let table = pgdt_xz_seek::walk(&bytes.as_slice()).expect("the fixture walks");

    for backend in compiled_backends() {
        // The reader's own source states the right length and fails every read,
        // so anything the pieces take from it is a
        // failure rather than a silent success.
        let reader: Reader<Empty> = Builder::new()
            .backend(backend)
            .open_with_table(Empty(bytes.len() as u64), table.clone())
            .expect("a table that describes the source is accepted");

        for i in 0..table.block_count() {
            let task = reader.block_task(i).expect("a block the table lists");
            let window = window_for(&bytes, &task);
            let mut out = vec![0u8; task.uncompressed_len() as usize];
            task.decode_into(&window, &mut out)
                .unwrap_or_else(|e| panic!("block {i} on {backend}: {e}"));
            let r = task.uncompressed_range();
            assert!(
                out == plaintext[r.start as usize..r.end as usize],
                "block {i} on {backend}: bytes differ from xz -dc"
            );
        }
    }
}

/// The step a handle is walked in over the whole corpus.
///
/// Coprime with every block size and every buffer in the crate, so a read's end
/// lands at no block's end but the last's, and at no buffer's.
const WALK_STEP: usize = 997;

/// Walk one block to its end through a handle, in `step`-byte reads.
///
/// Returns the plaintext and the length of every read, because *how many bytes
/// each call produced* is the half of the comparison that says the two source
/// shapes behaved identically rather than merely agreeing in the end. The handle
/// is completed, which for a block read to its end is the call that has nothing
/// left to do.
fn walk_handle<S: pgdt_xz_seek::CompressedSource>(
    source: &S,
    task: &BlockTask,
    step: usize,
    what: &str,
) -> (Vec<u8>, Vec<usize>) {
    let mut handle = task.begin(source).unwrap_or_else(|e| panic!("{what}: the block starts: {e}"));
    let mut got = Vec::new();
    let mut steps = Vec::new();
    let mut buf = vec![0u8; step];
    loop {
        let n = handle
            .read(source, &mut buf)
            .unwrap_or_else(|e| panic!("{what} at {}: {e}", handle.position()));
        if n == 0 {
            break;
        }
        got.extend_from_slice(&buf[..n]);
        steps.push(n);
    }
    assert!(handle.is_finished(), "{what}: the walk stopped short");
    assert_eq!(handle.position(), task.uncompressed_range().end, "{what}");
    handle.complete(source).unwrap_or_else(|e| panic!("{what}: completing a finished block: {e}"));
    (got, steps)
}

/// **The differential evidence for the handle.** Every block of every intact
/// fixture, walked forward through a handle from the file and from a window over
/// its own compressed range, against `xz -dc`.
///
/// The window holds exactly `compressed_range()` and refuses every byte outside
/// it, so a handle that completes over one read the block's **header** out of
/// those same bytes — which is what makes a block one fetch for a caller whose
/// output buffer is far smaller than it.
///
/// The two shapes are compared step for step as well as byte for byte: the
/// window-fed branch is the one a remote caller ships on, and without a local
/// twin a divergence would surface as two *sources* differing rather than as two
/// branches over one file's bytes.
#[test]
fn a_handle_walked_forward_agrees_with_xz_from_a_file_and_from_a_window() {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");
    let mut blocks = 0usize;
    let mut files = 0usize;

    for f in
        pgdt_xz_seek_fixtures::FIXTURES.iter().filter(|f| f.intact && f.name != "reserved-check.xz")
    {
        let path = dir.join(f.name);
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path)
            .unwrap_or_else(|e| panic!("{}: {e}", f.name));
        files += 1;

        for backend in compiled_backends() {
            let reader = reader_on(&path, backend);
            let file = File::open(&path).expect("the fixture opens");

            for i in 0..reader.index().block_count() {
                let task = reader.block_task(i).expect("a block the table lists");
                let window = window_for(&bytes, &task);
                let r = task.uncompressed_range();

                let what = format!("{} block {i} on {backend}", f.name);
                let (from_file, file_steps) =
                    walk_handle(&file, &task, WALK_STEP, &format!("{what}, from the file"));
                let (from_window, window_steps) =
                    walk_handle(&window, &task, WALK_STEP, &format!("{what}, from a window"));

                assert!(
                    from_file == plaintext[r.start as usize..r.end as usize],
                    "{what}: a handle over the file differs from xz -dc"
                );
                assert!(
                    from_window == from_file,
                    "{what}: a handle over a window differs from one over the file"
                );
                assert_eq!(
                    file_steps, window_steps,
                    "{what}: the two source shapes did not agree step for step"
                );
                blocks += 1;
            }
        }
    }

    assert_eq!(files, 19, "every intact fixture but the reserved-check one");
    assert!(blocks >= 86 * compiled_backends().len(), "{blocks} blocks");
}

/// The same bytes when the buffer is narrower than anything the decoder wants to
/// hand over, and when the handle is positioned at the block's very tail.
///
/// Two places a small buffer is the whole question. `filter-x86.xz`'s BCJ chain
/// holds up to sixteen bytes back at the block's end and releases them only to a
/// later call carrying room, so a 1-byte read there is the resume path; and the
/// check is compared on the call that produces the block's last byte, whichever
/// call that turns out to be. `advance_to` is what gets to the tail without
/// decoding the whole block into anything.
///
/// A bounded number of steps per size rather than the whole block: the property
/// is about the buffer's width at a block's two ends, and the corpus-wide arm
/// above already walks every byte of every block.
#[test]
fn a_handle_read_in_tiny_steps_at_both_ends_of_a_block_agrees_with_xz() {
    const STEPS: usize = 64;
    let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");

    for name in ["filter-x86.xz", "check-sha256.xz", "mixed-checks.xz", "stream-padding.xz"] {
        let path = dir.join(name);
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");

        for backend in compiled_backends() {
            let reader = reader_on(&path, backend);
            for i in 0..reader.index().block_count() {
                let task = reader.block_task(i).expect("a block the table lists");
                let window = window_for(&bytes, &task);
                let r = task.uncompressed_range();

                for step in [1usize, 3, 17, 61] {
                    let what = format!("{name} block {i} on {backend} in {step}-byte reads");
                    let mut handle = task.begin(&window).expect("the block starts");
                    let mut buf = vec![0u8; step];
                    let mut got = Vec::new();
                    for _ in 0..STEPS {
                        let n = handle
                            .read(&window, &mut buf)
                            .unwrap_or_else(|e| panic!("{what}: {e}"));
                        if n == 0 {
                            break;
                        }
                        got.extend_from_slice(&buf[..n]);
                    }
                    let head = r.start as usize..r.start as usize + got.len();
                    assert!(got == plaintext[head], "{what}: the block's head");

                    // To the tail, then out of it in the same narrow reads: the
                    // last byte, and with it the check, comes back through a
                    // buffer this size.
                    let tail = r.end.saturating_sub(64).max(handle.position());
                    let mut scratch = vec![0u8; 512];
                    handle
                        .advance_to(&window, tail, &mut scratch)
                        .unwrap_or_else(|e| panic!("{what}: advancing to {tail}: {e}"));
                    assert_eq!(handle.position(), tail, "{what}");

                    let mut end = Vec::new();
                    loop {
                        let n = handle
                            .read(&window, &mut buf)
                            .unwrap_or_else(|e| panic!("{what}: the tail: {e}"));
                        if n == 0 {
                            break;
                        }
                        end.extend_from_slice(&buf[..n]);
                    }
                    assert!(
                        end == plaintext[tail as usize..r.end as usize],
                        "{what}: the block's tail"
                    );
                    handle.complete(&window).unwrap_or_else(|e| panic!("{what}: completing: {e}"));
                }
            }
        }
    }
}

/// A handle lands at an arbitrary uncompressed offset inside its block and reads
/// what `xz -dc` has there — from the file and from a window alike.
///
/// This is the seeking path's question asked of the handle: the offsets are
/// file-absolute, the coordinate every other method in this crate takes, and the
/// caller's own scratch buffer is where the skipped bytes go. `complete` is then
/// what verifies a block the caller read three hundred bytes out of, which is the
/// guarantee `read_at` offers only a buffer reaching the block's end.
#[test]
fn a_handle_lands_anywhere_inside_its_block_and_completes_the_check() {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");

    for name in ["many-blocks.xz", "mixed-checks.xz", "filter-delta.xz"] {
        let path = dir.join(name);
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let plaintext = pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("xz -dc");

        for backend in compiled_backends() {
            let reader = reader_on(&path, backend);
            let file = File::open(&path).expect("the fixture opens");
            for i in 0..reader.index().block_count() {
                let task = reader.block_task(i).expect("a block the table lists");
                let window = window_for(&bytes, &task);
                let r = task.uncompressed_range();
                let len = task.uncompressed_len();

                for at in [r.start, r.start + 1, r.start + len / 2, r.end - 1, r.end] {
                    let what = format!("{name} block {i} on {backend} at {at}");
                    let from_window = land_and_read(&window, &task, at, 300, &what);
                    let from_file = land_and_read(&file, &task, at, 300, &what);

                    let end = (at as usize + from_window.len()).min(r.end as usize);
                    assert!(
                        from_window == plaintext[at as usize..end],
                        "{what}: a handle over a window differs from xz -dc"
                    );
                    assert!(
                        from_file == from_window,
                        "{what}: a handle over the file differs from one over a window"
                    );
                    assert_eq!(
                        from_window.len(),
                        (r.end - at).min(300) as usize,
                        "{what}: a positioned read came back the wrong length"
                    );
                }
            }
        }
    }
}

/// Begin a handle, skip to `at`, take up to `want` bytes, and complete the block.
///
/// One handle over one source for the whole of its life: what two source shapes
/// owe each other is the same file's bytes, not the same object, and mixing them
/// inside one handle would test something no caller does.
fn land_and_read<S: pgdt_xz_seek::CompressedSource>(
    source: &S,
    task: &BlockTask,
    at: u64,
    want: usize,
    what: &str,
) -> Vec<u8> {
    let mut scratch = vec![0u8; 4096];
    let mut handle = task.begin(source).unwrap_or_else(|e| panic!("{what}: the block starts: {e}"));
    handle
        .advance_to(source, at, &mut scratch)
        .unwrap_or_else(|e| panic!("{what}: advancing: {e}"));
    assert_eq!(handle.position(), at, "{what}: advance_to landed elsewhere");
    let mut buf = vec![0u8; want];
    let mut got = Vec::new();
    while got.len() < want {
        let n = handle
            .read(source, &mut buf[..want - got.len()])
            .unwrap_or_else(|e| panic!("{what}: reading: {e}"));
        if n == 0 {
            break;
        }
        got.extend_from_slice(&buf[..n]);
    }
    handle.complete(source).unwrap_or_else(|e| panic!("{what}: completing: {e}"));
    got
}

/// A damaged block is refused through the handle exactly where `decode_into`
/// refuses it, whichever call the caller reaches it from.
///
/// Three shapes, because the handle moves *when* the verdict arrives without
/// moving what it is: a walk to the block's end meets it on the call the decode
/// fails in, or the one that produces the last byte where the check is what
/// fails; a caller that took a few hundred bytes and stopped meets it
/// at `complete`; and a header that does not parse is refused by
/// `begin` before any plaintext exists. The variant is compared against
/// `decode_into`'s over the same block, so this cannot drift into a second
/// taxonomy for the same fault.
///
/// **Nothing is compared part-way through**, which is the same sentence `read_at`
/// carries, and `corrupt-payload-check.xz` is where that is visible: its wrong
/// bytes come back without complaint, and a caller that drops the handle there is
/// never told. Only the completion notices, which is why it is a call and not a
/// `Drop`.
#[test]
fn a_damaged_block_is_refused_through_a_handle_as_decode_into_refuses_it() {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus().expect("the corpus builds");

    for (name, block) in [("corrupt-payload-check.xz", 0), ("corrupt-payload-derail.xz", 1)] {
        let path = dir.join(name);
        let bytes = std::fs::read(&path).expect("the fixture reads");

        for backend in compiled_backends() {
            let reader = reader_on(&path, backend);
            let task = reader.block_task(block).expect("the damaged block");
            let window = window_for(&bytes, &task);

            let mut whole = vec![0u8; task.uncompressed_len() as usize];
            let want = task
                .decode_into(&window, &mut whole)
                .expect_err("decode_into refuses a damaged block");

            // Walked to the end: the verdict arrives from whichever read the
            // decode fails in, or that produces the block's last byte.
            let mut handle = task.begin(&window).expect("the header parses");
            let mut buf = vec![0u8; 4096];
            let mut walked = None;
            loop {
                match handle.read(&window, &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) => {
                        walked = Some(e);
                        break;
                    }
                }
            }
            let walked = walked.unwrap_or_else(|| {
                panic!("{name} on {backend}: a handle walked a damaged block clean")
            });
            assert_eq!(
                std::mem::discriminant(&walked),
                std::mem::discriminant(&want),
                "{name} on {backend}: the handle says {walked}, decode_into says {want}"
            );

            // Taken in part and then completed: the bytes came back, and the
            // verdict waited for the call that consumes the handle.
            let mut handle = task.begin(&window).expect("the header parses");
            let partial = handle.read(&window, &mut buf);
            let stopped = match partial {
                Ok(_) => {
                    handle.complete(&window).expect_err("completing a damaged block must refuse it")
                }
                // The derailed payload can fail inside the first read, which is
                // the same verdict one call earlier.
                Err(e) => e,
            };
            assert_eq!(
                std::mem::discriminant(&stopped),
                std::mem::discriminant(&want),
                "{name} on {backend}: completing says {stopped}, decode_into says {want}"
            );
        }
    }

    // A header that does not parse: refused where the handle is begun, and named
    // the same way.
    let path = fixture("corrupt-block-header.xz");
    let bytes = std::fs::read(&path).expect("the fixture reads");
    for backend in compiled_backends() {
        let reader = reader_on(&path, backend);
        let task = reader.block_task(0).expect("the table lists the block");
        let window = window_for(&bytes, &task);
        let mut out = vec![0u8; task.uncompressed_len() as usize];
        let want =
            task.decode_into(&window, &mut out).expect_err("a header whose CRC32 fails is refused");
        let begun = task
            .begin(&window)
            .err()
            .unwrap_or_else(|| panic!("{backend}: begin accepted an unparseable header"));
        assert_eq!(
            std::mem::discriminant(&begun),
            std::mem::discriminant(&want),
            "{backend}: begin says {begun}, decode_into says {want}"
        );
    }
}

/// A file whose reads fail once a count of them has been answered, and are
/// answered again after `failures` more.
struct Failing {
    bytes: Vec<u8>,
    answered: Cell<usize>,
    failures: Cell<usize>,
}

impl Failing {
    fn after(bytes: &[u8], answered: usize, failures: usize) -> Failing {
        Failing {
            bytes: bytes.to_vec(),
            answered: Cell::new(answered),
            failures: Cell::new(failures),
        }
    }
}

impl pgdt_xz_seek::CompressedSource for Failing {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.answered.get() > 0 {
            self.answered.set(self.answered.get() - 1);
        } else if self.failures.get() > 0 {
            self.failures.set(self.failures.get() - 1);
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the store timed out"));
        }
        self.bytes.as_slice().read_at(offset, buf)
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.bytes.len() as u64)
    }
}

/// Drive `handle` to its failure, and hold every call after it to that failure:
/// none answers the block's end, and none reads the source again.
fn fails_for_good<S: pgdt_xz_seek::CompressedSource>(
    mut handle: BlockRead,
    source: &S,
    what: &str,
) -> Error {
    let mut buf = vec![0u8; 4096];
    let first = loop {
        match handle.read(source, &mut buf) {
            Ok(0) => panic!("{what}: the block read clean"),
            Ok(_) => {}
            Err(e) => break e,
        }
    };
    assert!(!handle.is_finished(), "{what}: a failed block reads as finished");

    // Whatever it is asked of, the block's own start included, which on a handle
    // past it that had not failed is a panic.
    let block = handle.task().uncompressed_range();
    let again = [
        handle.read(source, &mut buf).expect_err("a failed handle read on"),
        handle.advance_to(source, block.start, &mut buf).expect_err("a failed handle advanced"),
        handle.advance_to(source, block.end, &mut buf).expect_err("a failed handle advanced"),
        handle.complete(source).expect_err("a failed handle completed"),
    ];
    for e in again {
        assert_eq!(e.to_string(), first.to_string(), "{what}");
        assert_eq!(std::mem::discriminant(&e), std::mem::discriminant(&first), "{what}");
    }
    first
}

/// A handle that has failed answers its failure again, and never the block's
/// end.
///
/// Zero is how a handle says *exhausted, and checked*, so one said after a
/// failure hands a caller reading on unverified bytes as verified. Three
/// failures, for the three places one is found: the check compared at the
/// block's end, the index's size contradicted there, and a source that fails
/// once under a read and would have answered the next.
#[test]
fn a_handle_that_failed_answers_its_failure_again() {
    let bytes = std::fs::read(fixture("corrupt-payload-check.xz")).expect("the fixture reads");
    let good = std::fs::read(fixture("many-blocks.xz")).expect("the fixture reads");
    for backend in compiled_backends() {
        let reader = reader_on(&fixture("corrupt-payload-check.xz"), backend);
        let task = reader.block_task(0).expect("the damaged block");
        let window = window_for(&bytes, &task);
        let handle = task.begin(&window).expect("the header parses");
        let e = fails_for_good(handle, &window, &format!("{backend}: a check"));
        assert!(matches!(e, Error::BlockCheckFailed { .. }), "{backend}: {e}");

        // The one stream of the file, its second block recorded a byte longer
        // than it is: which of the two verdicts that is, is the backend's.
        let mut table = reader_on(&fixture("many-blocks.xz"), backend).index().clone();
        table.streams[0].uncompressed_size += 1;
        table.blocks[1].uncompressed_size += 1;
        for block in &mut table.blocks[2..] {
            block.uncompressed_offset += 1;
        }
        let reader = Builder::new()
            .backend(backend)
            .open_with_table(good.as_slice(), table)
            .expect("a table that is consistent with itself is accepted");
        let task = reader.block_task(1).expect("the mis-sized block");
        let window = window_for(&good, &task);
        let handle = task.begin(&window).expect("the header parses");
        fails_for_good(handle, &window, &format!("{backend}: a size"));

        // Refused under its header's one read, and again under its payload's.
        let source = Failing::after(&good, 0, 1);
        let task = reader.block_task(0).expect("the first block");
        assert!(matches!(task.begin(&source), Err(Error::Io { .. })), "{backend}");
        let source = Failing::after(&good, 1, 1);
        let handle = task.begin(&source).expect("the header parses");
        let e = fails_for_good(handle, &source, &format!("{backend}: a source"));
        assert!(
            matches!(&e, Error::Io { source, .. } if source.kind() == std::io::ErrorKind::TimedOut),
            "{backend}: {e}"
        );
        // The source answers now, and a second handle reads the block.
        task.begin(&source)
            .expect("the header parses")
            .complete(&source)
            .unwrap_or_else(|e| panic!("{backend}: a second handle: {e}"));
    }
}

/// A handle is begun on one thread and driven on another, which is the shape it
/// exists for.
///
/// `Send` and the absence of a lifetime are both inferred from the fields, so a
/// thread is what asserts them at the composition rather than at the type. The
/// decoded bytes never come back through a channel: the worker returns only
/// whether its own bytes agreed with `xz -dc`, which is the whole point of a
/// decode that lands in the caller's own buffer.
#[test]
fn a_handle_moves_into_a_thread_and_completes_there() {
    let path = fixture("many-blocks.xz");
    let bytes = std::fs::read(&path).expect("the fixture reads");
    let plaintext =
        Arc::new(pgdt_xz_seek_harness::oracle::plaintext_for(&path).expect("the oracle decodes"));

    for backend in compiled_backends() {
        let reader = reader_on(&path, backend);
        let workers: Vec<_> = (0..reader.index().block_count())
            .map(|i| {
                let task = reader.block_task(i).expect("a block the table lists");
                let window = window_for(&bytes, &task);
                let handle = task.begin(&window).expect("the block starts");
                let plaintext = Arc::clone(&plaintext);
                std::thread::spawn(move || {
                    let mut handle = handle;
                    // The handle carries the task, so the worker needs no second
                    // copy of the block's coordinates beside it.
                    let r = handle.task().uncompressed_range();
                    let mut buf = [0u8; 333];
                    let mut got = Vec::new();
                    loop {
                        let n = handle
                            .read(&window, &mut buf)
                            .unwrap_or_else(|e| panic!("block {i}: {e}"));
                        if n == 0 {
                            break;
                        }
                        got.extend_from_slice(&buf[..n]);
                    }
                    handle
                        .complete(&window)
                        .unwrap_or_else(|e| panic!("block {i}: completing: {e}"));
                    got == plaintext[r.start as usize..r.end as usize]
                })
            })
            .collect();

        let agreed: Vec<bool> =
            workers.into_iter().map(|w| w.join().expect("a worker panicked")).collect();
        assert!(agreed.len() > 1, "one worker is not a composition");
        assert!(
            agreed.iter().all(|ok| *ok),
            "{backend}: a handle driven off-thread disagrees with xz -dc"
        );
    }
}

/// A source that knows its size and can answer nothing else.
struct Empty(u64);

impl pgdt_xz_seek::CompressedSource for Empty {
    fn read_at(&self, offset: u64, _buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other(format!(
            "the pieces read the reader's source at {offset}, and it holds nothing"
        )))
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.0)
    }
}
