use std::num::NonZeroUsize;
use std::sync::Arc;

use crate::parallelism::worker_count;
use crate::source::pool::POOL_DEPTH;
use crate::test_support::*;
use crate::{
    BatchSpan, Extent, Parallelism, PartitionBoundaries, ReadingRun, RetainedUnit, WaitPolicy,
};

use super::*;

/// The multi-block shape: `extent()` is the exact uncompressed length from
/// the seek table, with no read yet.
#[tokio::test]
async fn xz_source_extent_is_the_exact_uncompressed_length() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    assert_eq!(source.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
}

/// `stored_size()` is a `stat` on the compressed file itself, not the
/// uncompressed length `extent()` answers — the two must disagree for a
/// payload that actually compresses
/// (`docs/design/decisions.md`, "D21").
#[tokio::test]
async fn xz_source_stored_size_is_the_compressed_files_on_disk_length() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let on_disk = std::fs::metadata(compressed.path()).unwrap().len();
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    assert_eq!(source.dump().identity().stored_size().await.unwrap(), on_disk);
    assert_ne!(
        source.dump().identity().stored_size().await.unwrap(),
        source.extent().await.unwrap().exact().unwrap()
    );
}

/// `compression_index()` is what the cache's save persists — a
/// multi-block file must actually report more than one block, or the
/// "seekable" half of this test proves nothing.
#[tokio::test]
async fn xz_source_seek_table_reports_every_block() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let table = seek_table_of(source.dump());
    assert!(table.is_seekable(), "block_count = {}", table.block_count());
    assert_eq!(table.uncompressed_size(), payload.len() as u64);

    // What an embedder reads of it without naming `pgdt_xz_seek`: blocks that
    // tile the plaintext in order, and the length of the file it describes.
    let ranges: Vec<_> = table.block_ranges().collect();
    assert_eq!(ranges.len(), table.block_count());
    assert_eq!(ranges.first().map(|r| r.start), Some(0));
    assert!(ranges.windows(2).all(|w| w[0].end == w[1].start), "{ranges:?}");
    assert_eq!(ranges.last().map(|r| r.end), Some(table.uncompressed_size()));
    let widest = ranges.iter().map(|r| r.end - r.start).max();
    assert_eq!(widest, Some(table.max_block_uncompressed()));
    assert_eq!(table.compressed_size(), std::fs::metadata(compressed.path()).unwrap().len());
}

/// **A compressed source recommends the cores it was given, capped at its
/// own block count** (`docs/design/decisions.md`, "D2"):
/// a leader cuts at block boundaries, so a file with fewer
/// blocks than the machine has cores offers no seam for the rest.
///
/// The core count is asserted against `available_parallelism()` rather
/// than a literal, the property pinned being that this source asks `std`
/// rather than carrying a constant of its own — which is what makes a
/// container's CPU quota reach the default
/// (`docs/design/runtime-invariants.md`, `RT7`).
#[test]
fn an_xz_source_recommends_the_cores_it_was_given_capped_at_its_block_count() {
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);

    // More blocks than any machine has cores, so `std`'s answer is what
    // binds and the cap is inert.
    let wide: Vec<u8> = (0..4096u32 * 512).map(|i| (i % 251) as u8).collect();
    let compressed = xz_compress(&wide, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    assert!(source.codec.pallet_count() > cores, "{} blocks", source.codec.pallet_count());
    assert_eq!(source.default_workers(crate::RowWork::Passed), Recommendation::Workers(cores));

    // A handful of blocks: the *file* binds on any machine wider than it,
    // which is the half that was missing.
    let narrow = xz_compress(&xz_test_payload(), &["--block-size=4096"]);
    let source = CompressedFileSource::open(narrow.path()).unwrap();
    let blocks = source.codec.pallet_count();
    assert!((2..64).contains(&blocks), "{blocks} blocks");
    assert_eq!(
        source.default_workers(crate::RowWork::Passed),
        Recommendation::Workers(cores.min(blocks))
    );
    if cores > blocks {
        assert_eq!(
            source.default_workers(crate::RowWork::Passed),
            Recommendation::Workers(blocks),
            "the file is what binds here"
        );
    }
}

/// Reading forward in chunks that each land inside one block, straddle a
/// block boundary, or span several — the shape every real read loop in
/// this crate produces — must reproduce the plaintext exactly.
#[tokio::test]
async fn xz_source_reads_forward_matching_plain_bytes() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();

    let mut offset = 0u64;
    for len in [100usize, 4096, 3000, 5000] {
        let got = source.read_range(offset, len).await.unwrap();
        assert_eq!(&got[..], &payload[offset as usize..offset as usize + len]);
        offset += len as u64;
    }
}

/// A read at an offset behind an earlier one must serve the covering
/// block rather than return the wrong bytes — the one path
/// `LocalFileSource` never has. The default budget affords these blocks,
/// so this is the parcel path; the piecewise arm's backward read is
/// `a_budget_below_the_parcel_slot_reads_in_pieces_and_still_reads_the_same_bytes`'s.
#[tokio::test]
async fn xz_source_seeks_backward_across_a_block_boundary() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    assert!(source.charge.parcel_path().is_some(), "4 KiB blocks fit the default budget");

    // Walk forward past several block boundaries first, exactly like the
    // multi-chunk test above.
    let far = source.read_range(15_000, 2000).await.unwrap();
    assert_eq!(&far[..], &payload[15_000..17_000]);

    // Then jump backward into an earlier block.
    let near = source.read_range(500, 1000).await.unwrap();
    assert_eq!(&near[..], &payload[500..1500]);

    // And forward again, past where the first read left off, into a
    // block neither earlier read touched.
    let later = source.read_range(18_000, 2000).await.unwrap();
    assert_eq!(&later[..], &payload[18_000..20_000]);
}

/// The block a read landed in is retained, so the next read inside it
/// costs a slice rather than a second decode.
#[tokio::test]
async fn a_read_retains_the_block_it_landed_in() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let cache = Arc::clone(&source.charge.budget.parcels);
    assert!(cache.retention.lock().unwrap().parcels.is_empty());

    let first = source.read_range(100, 200).await.unwrap();
    assert_eq!(&first[..], &payload[100..300]);
    let retained = cache.retention.lock().unwrap().parcels.clone();
    assert_eq!(retained.len(), 1, "one read, one block");
    let held = retained.into_iter().next().unwrap();
    assert_eq!(held.key.parcel, 0);
    let block = held.what;

    // A second read inside the same block is served from that same
    // decoded block: the view and the retention list are the only two
    // holders after the first read's `Bytes` are dropped.
    drop(first);
    assert_eq!(Arc::strong_count(&block), 2, "the retention list and this handle");
    let second = source.read_range(1000, 500).await.unwrap();
    assert_eq!(&second[..], &payload[1000..1500]);
    assert_eq!(cache.retention.lock().unwrap().parcels.len(), 1);
    assert_eq!(Arc::strong_count(&block), 3, "plus the view the second read handed back");
}

/// The retention list holds no more than the pool's slot count, so a walk
/// across many blocks does not accumulate decoded plaintext.
#[tokio::test]
async fn retention_is_bounded_by_the_pools_slot_count() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let cache = Arc::clone(&source.charge.budget.parcels);
    source.read_range(0, 100).await.unwrap();
    let slots = cache.pool.slots();

    let mut offset = 0u64;
    while offset < payload.len() as u64 {
        let len = 100.min(payload.len() as u64 - offset) as usize;
        source.read_range(offset, len).await.unwrap();
        assert!(cache.retention.lock().unwrap().parcels.len() <= slots);
        offset += 4096;
    }
    assert!(cache.retention.lock().unwrap().parcels.len() <= slots);
}

/// **The parcel arm takes none of the piecewise arm's locks**: with the live
/// piecewise handle's mutex held by another thread outright, a parcel-path
/// read — a cache miss as well as a hit — still answers. Naming a pallet is
/// arithmetic over the codec's index, so what this arm locks is the
/// budget's pools, retention list and standing decoders and never the live handle.
#[tokio::test]
async fn a_parcel_path_read_is_served_while_the_live_handle_is_held() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    assert!(source.charge.parcel_path().is_some(), "4 KiB blocks fit the default budget");

    // Warm the block one of the reads below lands in: 9_000..10_000 is
    // inside the 8_192..12_288 block.
    source.read_range(9_000, 100).await.unwrap();

    // Held on a thread of its own rather than across the await, so the
    // guard's lifetime is not entangled with the future being tested.
    let (locked, is_locked) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let live = Arc::clone(&source.live);
    let holder = std::thread::spawn(move || {
        let guard = live.lock().unwrap_or_else(|e| e.into_inner());
        locked.send(()).unwrap();
        released.recv().unwrap();
        drop(guard);
    });
    is_locked.recv().unwrap();

    let hit = source.read_range(9_000, 1_000).await.unwrap();
    assert_eq!(&hit[..], &payload[9_000..10_000], "a retained block");
    let miss = source.read_range(100, 200).await.unwrap();
    assert_eq!(&miss[..], &payload[100..300], "a block decoded for the first time");

    release.send(()).unwrap();
    holder.join().unwrap();
}

/// Concurrent reads over different blocks all answer their own bytes, on
/// **both** arms: the parcel path runs them at once, and the piecewise arm
/// serializes them behind one live handle whose position each read has to
/// leave usable for the next.
///
/// The piecewise leg is what a single live decode makes easy to get wrong —
/// a read served out of another read's position answers the wrong bytes
/// rather than failing — so it is asserted at the same offsets, in the same
/// order, under a budget that holds no block.
#[tokio::test]
async fn concurrent_reads_each_answer_their_own_bytes() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    for budget in [None, Some(1)] {
        let source = Arc::new(CompressedFileSource::open(compressed.path()).unwrap());
        read_under(&*source, Parallelism::Serial { memory_bytes: budget });
        assert_eq!(source.charge.parcel_path().is_none(), budget.is_some(), "{budget:?}");

        let mut tasks = Vec::new();
        for offset in (0..16_000u64).step_by(997) {
            let source = Arc::clone(&source);
            tasks.push(tokio::spawn(async move {
                (offset, source.read_range(offset, 900).await.unwrap())
            }));
        }
        for task in tasks {
            let (offset, got) = task.await.unwrap();
            let at = offset as usize;
            assert_eq!(&got[..], &payload[at..at + 900], "at {offset}, budget {budget:?}");
        }
    }
}

/// The stated budget bounds the **source**, not each of its pools: the
/// chunk pool takes its own ceiling and the parcel pool takes what is left,
/// and the two hints may arrive in either order because the split is
/// re-derived from the stated number rather than composed incrementally. The
/// parcel pool's slot is the block a first decode leaves it at.
#[tokio::test]
async fn a_stated_budget_is_divided_between_the_two_pools() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let held = |source: &CompressedFileSource| {
        let blocks = &source.charge.budget.parcels;
        blocks.pool.widen(4096);
        (source.charge.budget.pool.held_bytes(), blocks.pool.held_bytes(), blocks.pool.slots())
    };

    // Budget then chunk size, and chunk size then budget: same split.
    let one = CompressedFileSource::open(compressed.path()).unwrap();
    let reading =
        crate::test_support::heard(ReadingRun::new(Parallelism::workers(8, 32 << 20)), &one);
    one.owner().set_read_size(1 << 20);
    let two = CompressedFileSource::open(compressed.path()).unwrap();
    two.owner().set_read_size(1 << 20);
    read_under(&two, Parallelism::workers(8, 32 << 20));
    assert_eq!(held(&one), held(&two));

    let (chunks, blocks, slots) = held(&one);
    assert_eq!(chunks, POOL_DEPTH * (1 << 20), "four slots of the announced chunk");
    assert_eq!(blocks, slots * 4096);
    assert!(chunks + blocks <= 32 << 20, "the two pools sum inside the stated budget");
    // Eight workers, so eight retained blocks where the budget affords
    // them — the depth is the caller's number and the floor is the pool's.
    assert_eq!(slots, 8);
    drop(reading);
    assert_eq!(held(&one).2, POOL_DEPTH, "the pool's own depth once no run reads it");
}

/// **A retained block is storage, not a waiting holder, so no read loop's
/// permission reaches the parcel pool** (`docs/design/decisions.md`,
/// "D5"). A retained block is normally one some reader is holding a view
/// into, so `ParcelCache::slot`'s drain can free nothing the waiting reader
/// is not itself holding.
///
/// The third read below is the one that would block: it runs on a detached
/// thread against a bounded receive, so a pool that charges parcel slots
/// fails this test rather than hanging the suite.
#[test]
fn a_permitted_wait_never_reaches_the_parcel_pool() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    // 12 KiB: four chunk slots of the announced 1 KiB, and the 8 KiB left
    // over is two 4 KiB parcel slots.
    source.owner().set_read_size(1 << 10);
    read_under(&source, Parallelism::workers(2, 12 << 10));
    source.owner().set_policy(WaitPolicy::MayWait);
    let cache = Arc::clone(&source.charge.budget.parcels);
    cache.pool.widen(4096);
    assert_eq!(cache.pool.slots(), 2, "two parcel slots inside the stated budget");

    let file_read = source.file_read();
    let read = |offset: u64| CompressedFileSource::read_by_parcels(offset, 100, &file_read, &cache);
    // One live view per slot, and both blocks are retained as well.
    let held = vec![read(0).unwrap(), read(4096).unwrap()];
    assert_eq!(cache.retention.lock().unwrap().parcels.len(), 2);

    let (tx, rx) = std::sync::mpsc::channel();
    let (third_read, blocks) = (source.file_read(), Arc::clone(&cache));
    std::thread::spawn(move || {
        let got = CompressedFileSource::read_by_parcels(8192, 100, &third_read, &blocks);
        let _ = tx.send(got.map(|bytes| bytes.to_vec()));
    });
    let third = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("a third block decoded while two are held")
        .unwrap();
    assert_eq!(&third[..], &payload[8192..8292]);
    drop(held);
}

/// Two pools, one permission, and it reaches one of them: the chunk
/// pool takes what the loop granted and the parcel pool stays at
/// `NeverWait`, its holder being the retention list rather than the loop.
#[tokio::test]
async fn a_compressed_source_states_the_policy_to_its_chunk_pool_only() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let policies = |source: &CompressedFileSource| {
        (source.charge.budget.pool.policy(), source.charge.budget.parcels.pool.policy())
    };
    assert_eq!(policies(&source), (WaitPolicy::NeverWait, WaitPolicy::NeverWait));
    source.owner().set_policy(WaitPolicy::MayWait);
    assert_eq!(policies(&source), (WaitPolicy::MayWait, WaitPolicy::NeverWait));
    source.owner().set_policy(WaitPolicy::NeverWait);
    assert_eq!(policies(&source), (WaitPolicy::NeverWait, WaitPolicy::NeverWait));

    // And the parcel path still reads correctly while a wait is permitted.
    source.owner().set_policy(WaitPolicy::MayWait);
    source.owner().set_read_size(1024);
    let got = source.read_range(0, 4096).await.unwrap();
    assert_eq!(&got[..], &payload[..4096]);
}

/// A budget too small for a whole block sends every read through the
/// piecewise arm, and the bytes are the same either way — the budget
/// changes the path, never the answer.
#[tokio::test]
async fn a_budget_below_the_parcel_slot_reads_in_pieces_and_still_reads_the_same_bytes() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    assert!(source.charge.parcel_path().is_some(), "4 KiB blocks fit the default budget");

    // Under a budget of one chunk buffer there is nothing left for a
    // block, so the source falls back — and says so through its own
    // partitioning advice as well.
    source.owner().set_read_size(1 << 20);
    let reading =
        crate::test_support::heard(ReadingRun::new(Parallelism::workers(4, 1 << 20)), &source);
    assert!(source.charge.parcel_path().is_none());
    let advice = source.partitions(0..payload.len() as u64, 1 << 20, 1 << 20);
    assert_eq!(advice.max_partitions(), Some(1));

    let got = source.read_range(4000, 5000).await.unwrap();
    assert_eq!(&got[..], &payload[4000..9000]);
    // Backward inside a block the live handle has already passed, which is
    // what makes it begin a second handle over the same block.
    let back = source.read_range(4100, 100).await.unwrap();
    assert_eq!(&back[..], &payload[4100..4200]);

    drop(reading);
    assert!(source.charge.parcel_path().is_some(), "the default budget takes it back");
    let again = source.read_range(4000, 5000).await.unwrap();
    assert_eq!(&again[..], &payload[4000..9000]);
}

/// **A source asked how a range may be cut answers for the chunk and the
/// budget asked of, and is left as it was**: a plan made while another run
/// reads the file moves neither its pools nor the arm its reads take
/// (`docs/design/decisions.md`, "D7").
#[test]
fn a_plans_question_is_answered_under_its_own_terms_and_moves_no_pool() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let state = || {
        let parcels = &source.charge.budget.parcels;
        let pools =
            [&source.charge.budget.pool, &parcels.pool].map(|p| (p.slots(), p.held_bytes()));
        (pools, source.charge.parcel_path().is_some())
    };
    let whole = || 0..payload.len() as u64;
    for (budget, by_parcel) in [(32 << 20, true), (1, false)] {
        source.owner().set_read_size(1 << 20);
        let _run =
            crate::test_support::heard(ReadingRun::new(Parallelism::workers(8, budget)), &source);
        let announced = state();
        assert_eq!(announced.1, by_parcel, "the arm a run reading under {budget} takes");

        let roomy = source.partitions(whole(), 64 << 10, 1 << 30);
        assert!(roomy.max_partitions() > Some(1), "asked under room for a parcel: {roomy:?}");
        let cost = source.default_worker_memory(64 << 10, crate::RowWork::Replayed).unwrap();
        assert_eq!(roomy.worker_memory(), cost.decoding(0), "priced at the chunk asked of");
        assert_eq!(source.parcel_decode_bytes(64 << 10), Some(cost.at(1)));
        // One byte short of one reader's parcel path, whatever is announced.
        let short = source.partitions(whole(), 64 << 10, cost.at(1) - 1);
        assert_eq!(short.max_partitions(), Some(1));
        assert_eq!(state(), announced, "announced {budget}: nothing moved");
    }
}

/// **The live handle is what keeps a forward scan linear.** A scan that
/// reads a block in pieces continues the decode it already has, so the
/// handle stays on one block across the reads inside it and moves on once —
/// where a handle begun per read would skip from that block's start every
/// time.
#[tokio::test]
async fn a_forward_piecewise_scan_continues_the_decode_it_has() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    read_under(&source, Parallelism::Serial { memory_bytes: Some(1) });
    assert!(source.charge.parcel_path().is_none());

    // Four reads inside the first 4 KiB block: the handle advances with
    // them and never leaves the block.
    for step in 0..4u64 {
        let at = step * 1000;
        let got = source.read_range(at, 1000).await.unwrap();
        assert_eq!(&got[..], &payload[at as usize..at as usize + 1000]);
        let live = source.live.lock().unwrap();
        let live = live.as_ref().expect("the piecewise arm seats a handle");
        assert_eq!(live.index, 0, "still the first block");
        assert_eq!(live.read.position(), at + 1000, "the handle is where the read left it");
    }

    // A read in the next block leaves the first one — which is where its
    // check is compared — and seats a handle there.
    source.read_range(4096, 100).await.unwrap();
    let live = source.live.lock().unwrap();
    assert_eq!(live.as_ref().expect("a handle").index, 1);
}

/// The non-seekable shape: one stream, one block, produced by a bare `xz`
/// invocation with no `-T`/`--block-size`. Every read still decodes to the
/// right bytes, backward ones included.
#[tokio::test]
async fn xz_source_reads_a_single_block_non_seekable_file() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &[]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();

    let table = seek_table_of(source.dump());
    assert_eq!(table.block_count(), 1);
    assert!(!table.is_seekable());
    assert!(source.charge.parcel_path().is_some(), "the one block fits the default budget");

    let forward = source.read_range(10_000, 5000).await.unwrap();
    assert_eq!(&forward[..], &payload[10_000..15_000]);

    // Backward, into the sole block the forward read already retained.
    let backward = source.read_range(0, 3000).await.unwrap();
    assert_eq!(&backward[..], &payload[0..3000]);
}

/// **A source recommends what its workers hold**, so that "no limit found"
/// cannot mean "serial" (`docs/design/decisions.md`, "D11", "D3"). The plain
/// source recommends its chunk a worker; a source stating nothing keeps the
/// trait's silence.
///
/// **A shape rather than a scalar**, because the parcel pool's retention
/// list is not per worker: `parcel_decode_bytes` is that same shape
/// evaluated at one reader — the gate's own number — and is strictly above
/// the per-worker term, while past [`POOL_DEPTH`] readers every further
/// reader adds a pallet of list as well as its own term.
#[test]
fn a_compressed_source_recommends_what_its_workers_hold() {
    let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    assert_eq!(BareSource.default_worker_memory(chunk, crate::RowWork::Replayed), None);
    let (_file, plain) = source_of(b"0123456789abcdef");
    let one = WorkerMemory::per_worker(chunk as u64);
    assert_eq!(plain.default_worker_memory(chunk, crate::RowWork::Replayed), Some(one));

    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let memory = source
        .default_worker_memory(chunk, crate::RowWork::Replayed)
        .expect("a parcel path to price");
    let pallet = source.charge.cost.parcel.expect("a parcel") as u64;
    assert_eq!(source.parcel_decode_bytes(chunk), Some(memory.at(1)));
    assert_eq!(
        memory.at(1),
        memory.bytes_per_worker() + (POOL_DEPTH as u64 - 1) * pallet,
        "one reader leaves a retention list nobody else fills"
    );
    assert_eq!(
        memory.at(POOL_DEPTH + 2),
        memory.bytes_per_worker() * (POOL_DEPTH as u64 + 2) + (POOL_DEPTH as u64 + 1) * pallet,
        "past the pool's own depth each reader brings a slot of list with it"
    );
}

/// **The charge an allowance is solved against is the charge the resulting
/// count then meets.** `Parallelism::fit` solves a cap against
/// `default_worker_memory`; `crate::parallelism::worker_count` solves the
/// budget that produced against `partitions().worker_memory()`, at one chunk.
///
/// Asserted end to end rather than by comparing two accessors: what has to
/// agree is the *resolution* and the *scan*.
#[test]
fn the_recommendation_an_allowance_is_solved_against_is_the_scans_own_charge() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    let memory = source
        .default_worker_memory(chunk, crate::RowWork::Replayed)
        .expect("a parcel path to price");

    // Four readers' worth of allowance, as `Parallelism::fit` would spend
    // it, then the charge of the scan it is carved for.
    let (jobs, budget) =
        Parallelism::fit(24, Some(memory), memory.at(4), None, 0, BatchSpan::default());
    assert_eq!(jobs, 4);
    let parallelism = Parallelism::workers(jobs, budget);
    let advice = source.partitions(0..payload.len() as u64, chunk, budget);
    // The advice states no decode of its own: what no floor shrinks is the
    // carve's to know, not the cut's ("D288").
    let shape = memory.decoding(0);
    assert_eq!(advice.worker_memory(), shape, "the recommendation and the charge are one shape");
    assert_eq!(
        worker_count(parallelism, advice.worker_memory()),
        jobs,
        "the count the allowance bought is the count the scan runs"
    );
}

/// A parcel-path `.xz` advises its block boundaries, so every cut is a block's
/// start and none falls inside one.
/// The boundaries are ascending and strictly inside the range: the block
/// containing `range.start` begins at or before it, and is not a split.
#[tokio::test]
async fn an_xz_source_advises_its_block_boundaries() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let source = CompressedFileSource::open(compressed.path()).unwrap();
    let table = seek_table_of(source.dump());
    let starts: Vec<u64> = table.block_ranges().map(|r| r.start).collect();
    assert!(starts.len() > 2, "this test needs several blocks, got {}", starts.len());

    let chunk = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    let advised = |range| source.partitions(range, chunk, crate::DEFAULT_MEMORY_BUDGET);
    let whole = advised(0..payload.len() as u64);
    assert_eq!(whole.boundaries(), &PartitionBoundaries::At(starts[1..].to_vec()));
    assert_eq!(whole.max_partitions(), Some(starts.len()));

    // A range opening inside a block: that block's own start is behind
    // `range.start` and is not offered as a split.
    let from = starts[1] + 10;
    let inner = advised(from..payload.len() as u64);
    assert_eq!(inner.boundaries(), &PartitionBoundaries::At(starts[2..].to_vec()));

    // A range inside one block has nothing to split at.
    let one = advised(from..from + 10);
    assert_eq!(one.max_partitions(), Some(1));

    // A partition costs what one concurrent reader holds: one parcel slot
    // — the one being decoded, which is the one it then retains — the
    // chunk buffer a straddling read is assembled into, and the decoder's
    // own retention.
    let pallet = source.charge.cost.parcel.unwrap() as u64;
    assert_eq!(whole.partition_bytes(), pallet + chunk as u64 + source.charge.cost.decode_bytes);
    assert_eq!(whole.worker_memory().bytes_per_worker(), whole.partition_bytes());

    // **And the gate is that same charge at one reader**: the per-reader
    // term plus the `(POOL_DEPTH - 1)` pallets of retention list nobody else
    // is there to take ([`WorkerMemory`]).
    assert_eq!(
        source.parcel_decode_bytes(chunk),
        Some(whole.partition_bytes() + (POOL_DEPTH as u64 - 1) * pallet)
    );
    assert_eq!(source.parcel_decode_bytes(chunk), Some(whole.worker_memory().at(1)));

    // And what a retained batch pins is that same block, which the line
    // above has already charged for — so a caller must not add its span
    // allowance on top ([`RetainedUnit`]).
    assert_eq!(whole.retained_unit(), RetainedUnit::Partition);
}

/// **The synchronous read answers what the async read answers, on either
/// arm, on the thread that calls it** (`docs/design/decisions.md`, "D280"),
/// over `.xz` and BGZF: inside one parcel, straddling several of the `.xz`
/// file's pallets, and empty, made
/// on a thread no runtime owns and then by the async read, and a range past
/// the end refused alike, and the open-end read short at the end and empty
/// past it, as the async one is. The piecewise arm's two reads share one live
/// handle, so a pallet a synchronous read left seated is the one the run's
/// reads complete.
#[tokio::test]
async fn a_blocking_read_answers_what_the_async_read_answers_on_either_arm() {
    let xz = xz_test_payload();
    let bgzf = gzip_test_payload();
    let files = [(&xz, xz_compress(&xz, &["--block-size=4096"])), (&bgzf, bgzf_compress(&bgzf))];
    for (payload, compressed) in &files {
        let end = payload.len() as u64;
        let ranges = [(100u64, 900usize), (3_000, 6_000), (60_000, 10_000), (12_500, 0), (end, 1)];
        for budget in [None, Some(1)] {
            let source = CompressedFileSource::open(compressed.path()).unwrap();
            read_under(&source, Parallelism::Serial { memory_bytes: budget });
            assert_eq!(source.charge.parcel_path().is_none(), budget.is_some(), "{budget:?}");
            let read = source.blocking_read().expect("a local compressed file gives one");
            let answered =
                std::thread::spawn(move || ranges.map(|(at, len)| read.read_range(at, len)))
                    .join()
                    .unwrap();
            for ((at, len), got) in ranges.into_iter().zip(answered) {
                let awaited = source.read_range(at, len).await;
                if at + len as u64 > end {
                    let (got, awaited) = (got.unwrap_err(), awaited.unwrap_err());
                    assert_eq!(got.to_string(), awaited.to_string(), "at {at}, {budget:?}");
                    continue;
                }
                let got = got.unwrap();
                assert_eq!(&got[..], &payload[at as usize..at as usize + len], "{budget:?}");
                assert_eq!(got, awaited.unwrap(), "at {at}, {budget:?}");
            }
            let read = source.blocking_read().unwrap();
            let tail = std::thread::spawn(move || {
                let tail = read.read_at_most(end - 7, 100).unwrap();
                assert!(read.read_at_most(end, 100).unwrap().is_empty(), "{budget:?}");
                read.read_range(1_000, 10).unwrap();
                tail
            })
            .join()
            .unwrap();
            assert_eq!(tail, source.read_at_most(end - 7, 100).await.unwrap(), "{budget:?}");
            assert_eq!(&tail[..], &payload[payload.len() - 7..], "{budget:?}");
            let seated = || source.live.lock().unwrap().is_some();
            assert_eq!(seated(), budget.is_some(), "the piecewise arm seats a pallet");
            source.complete_reads().await.unwrap();
            assert!(!seated(), "{budget:?}");
        }
    }
}

pub(in crate::source::compressed) mod parcels;

/// **A compressed source built over an owner while a run reads is sized for
/// it**, the readers parked, the read size and the wait announced before it
/// included, as the indexed source a first pass hands over to is: the budget
/// it draws from held by the owner, which a run ending or a reader parking then
/// gives back through, the source hearing none of it
/// (`docs/design/decisions.md`, "D322", "D327").
#[test]
fn a_compressed_source_built_while_a_run_reads_is_sized_for_it() {
    let compressed = xz_compress(&xz_test_payload(), &["--block-size=4096"]);
    let index = CompressedFileSource::open(compressed.path()).unwrap().dump().compression_index();
    let holdings = bare_holdings();
    let run = ReadingRun::new(Parallelism::workers(8, 1 << 30));
    holdings.hear(run, true);
    holdings.park(true);
    holdings.set_read_size(1 << 10);
    holdings.set_policy(WaitPolicy::MayWait);

    let file = Arc::new(DumpFile::open(compressed.path()).unwrap());
    let stored = file.metadata().unwrap().len();
    let source = CompressedFileSource::with_index_in(file, stored, index.unwrap(), None, &holdings);
    let source = source.unwrap();
    let parcels = Arc::clone(&source.charge.budget.parcels.pool);
    let chunks = Arc::clone(&source.charge.budget.pool);
    parcels.widen(4096);
    assert_eq!(parcels.slots(), 7, "a slot a reader still reading");
    assert_eq!((chunks.slot_bytes(), chunks.policy()), (1 << 10, WaitPolicy::MayWait));
    assert_eq!(parcels.policy(), WaitPolicy::NeverWait, "the retention list never waits");

    holdings.park(false);
    assert_eq!(parcels.slots(), 8, "told to the owner, resumed");
    holdings.hear(run, false);
    assert_eq!(parcels.slots(), POOL_DEPTH, "the pool's own depth once no run reads");
}
