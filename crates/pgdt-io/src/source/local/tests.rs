use std::time::Duration;

use crate::source::pool::POOL_DEPTH;
use crate::test_support::*;
use crate::*;

use super::*;

/// The pool's whole risk: a reused buffer still holding the previous
/// read's bytes past the length of the current one. A shorter range read
/// after a longer one must see the file's bytes and nothing else.
#[tokio::test]
async fn short_read_after_long_read_sees_only_its_own_bytes() {
    let (_file, source) = source_of(b"0123456789abcdef");
    let long = source.read_range(0, 16).await.unwrap();
    assert_eq!(&long[..], b"0123456789abcdef");
    drop(long);
    let short = source.read_range(0, 4).await.unwrap();
    assert_eq!(&short[..], b"0123");
    let elsewhere = source.read_range(10, 3).await.unwrap();
    assert_eq!(&elsewhere[..], b"abc");
}

/// A retained chunk must not be handed back out while it is still
/// referenced — the query path holds chunks past the read that produced
/// them, and a zero-copy view into a recycled buffer would silently
/// return another chunk's bytes.
#[tokio::test]
async fn a_retained_chunk_is_not_recycled_under_it() {
    let (_file, source) = source_of(b"0123456789abcdef");
    let held = source.read_range(0, 8).await.unwrap();
    let next = source.read_range(8, 8).await.unwrap();
    assert_eq!(&held[..], b"01234567");
    assert_eq!(&next[..], b"89abcdef");
}

/// The read size reaches the pool through its owner, which a read loop
/// states it to.
#[test]
fn a_source_s_owner_passes_the_read_size_to_its_pool() {
    let (_file, source) = source_of(b"0123456789abcdef");
    let chunk = POOL_MAX_BYTES + 1;
    source.holdings().set_read_size(chunk);
    source.pool.give(vec![0u8; chunk]);
    assert_eq!(source.pool.free_len(), 1);
}

/// **A one-worker budget reaches the pool it is a budget for**, driven
/// through the registration a serial read loop makes rather than the value
/// alone: the stated budget sizes the pool, where the same source's owner
/// told nothing keeps `DEFAULT_MEMORY_BUDGET`'s depth.
#[test]
fn a_serial_budget_sizes_the_source_it_is_announced_to() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.sql");
    std::fs::write(&path, b"x").unwrap();
    let source = LocalFileSource::open(&path).unwrap();
    source.holdings().set_read_size(4 << 10);

    let stated =
        ReadingRun::new(Parallelism::workers(1, 12 << 10)).register(source.holdings(), &source);
    assert_eq!(source.pool.slots(), 3, "the serial path's stated budget sizes the pool");
    drop(stated);

    let _unstated = ReadingRun::new(Parallelism::default()).register(source.holdings(), &source);
    assert_eq!(source.pool.slots(), POOL_DEPTH, "stating nothing keeps the default depth");
}

/// **A plain file seats a run's readers, `POOL_DEPTH` its floor, where
/// the budget affords them** (`docs/design/decisions.md`, "D4"): a mapping
/// pass's reader holds one chunk while it scans it, so a pool held at
/// `POOL_DEPTH` keeps the readers past it waiting on a slot the budget paid
/// for, and below it the depth is the replay's.
#[test]
fn a_plain_source_seats_a_run_s_readers_where_the_budget_affords_them() {
    let (_file, source) = source_of(b"0123456789abcdef");
    source.holdings().set_read_size(1 << 20);
    assert_eq!(source.pool.slots(), POOL_DEPTH);

    let slots = |jobs: usize, budget: u64| {
        let _run = ReadingRun::new(Parallelism::workers(jobs, budget))
            .register(source.holdings(), &source);
        source.pool.slots()
    };
    assert_eq!(slots(8, 64 << 20), 8, "a slot a reader");
    assert_eq!(slots(2, 64 << 20), POOL_DEPTH, "the replay's depth the floor");
    assert_eq!(slots(16, 2 << 20), 2, "the stated budget binds");
    assert_eq!(source.pool.slots(), POOL_DEPTH, "its own depth once no run reads it");
}

/// **A parked reader's seat comes off the depth, the free chunks over it
/// dropped at once, and resuming puts it back** (`docs/design/decisions.md`,
/// "D162"); the budget stands, the depth never falls under `POOL_DEPTH`, and
/// a resume past every park counts nothing.
#[test]
fn a_parked_plain_reader_gives_back_its_seat_and_takes_it_again() {
    let chunk = 1 << 20;
    let (_file, source) = source_of(b"0123456789abcdef");
    source.holdings().set_read_size(chunk);
    let wide =
        ReadingRun::new(Parallelism::workers(8, 64 << 20)).register(source.holdings(), &source);
    (0..8).for_each(|_| source.pool.give(vec![0u8; chunk]));
    assert_eq!(source.pool.free_len(), 8);

    (0..3).for_each(|_| source.holdings().park(true));
    assert_eq!(source.pool.slots(), 5, "the five readers still reading");
    assert_eq!(source.pool.free_len(), 5, "the parked readers' chunks dropped as they park");
    (0..2).for_each(|_| source.holdings().park(true));
    assert_eq!(source.pool.slots(), POOL_DEPTH, "never under the floor");

    (0..5).for_each(|_| source.holdings().park(false));
    assert_eq!(source.pool.slots(), 8, "resumed, the seats are back");
    source.holdings().park(false);
    source.holdings().park(true);
    assert_eq!(source.pool.slots(), 7, "an unmatched resume counts nothing");

    drop(wide);
    let _tight = ReadingRun::new(Parallelism::workers(8, 6 * chunk as u64))
        .register(source.holdings(), &source);
    assert_eq!(source.pool.slots(), 6, "the stated budget binds");
    source.holdings().park(false);
    assert_eq!(source.pool.slots(), 6, "and a resume does not lift it");
}

/// **Eight readers of a run each hold a chunk under a granted wait, none
/// waiting**, and a ninth waits for one of theirs: the pool's slots bound
/// what is outstanding at the readers' count, not at `POOL_DEPTH`
/// (`docs/design/decisions.md`, "D5").
#[tokio::test]
async fn eight_readers_of_a_run_each_hold_a_chunk_without_waiting() {
    let (_file, source) = source_of(&[7u8; 128]);
    source.holdings().set_read_size(8);
    source.holdings().hear(ReadingRun::new(Parallelism::workers(8, 64 << 20)), true);
    source.holdings().set_policy(WaitPolicy::MayWait);
    let mut held = Vec::new();
    for reader in 0..8u64 {
        let read = tokio::time::timeout(Duration::from_secs(10), source.read_range(reader * 8, 8));
        held.push(read.await.expect("a run's reader is seated").unwrap());
    }
    assert_eq!(source.pool.charged(), 8);

    let ninth = tokio::time::timeout(Duration::from_millis(150), source.read_range(64, 8));
    assert!(ninth.await.is_err(), "a reader past the run's waits for a slot");
    drop(held);
    let tenth = tokio::time::timeout(Duration::from_secs(10), source.read_range(72, 8));
    assert_eq!(&tenth.await.expect("a released slot seats it").unwrap()[..], &[7u8; 8]);
    source.holdings().set_policy(WaitPolicy::NeverWait);
}

/// The policy reaches the pool through its owner, which a read loop grants
/// one to — and the default is to permit no wait, so a source whose owner
/// nobody announces to allocates rather than blocking.
#[test]
fn a_source_s_owner_states_the_wait_policy_to_its_pool() {
    let (_file, source) = source_of(b"0123456789abcdef");
    assert_eq!(source.pool.policy(), WaitPolicy::NeverWait);
    source.holdings().set_policy(WaitPolicy::MayWait);
    assert_eq!(source.pool.policy(), WaitPolicy::MayWait);
    source.holdings().set_policy(WaitPolicy::NeverWait);
    assert_eq!(source.pool.policy(), WaitPolicy::NeverWait);
}

/// A plain file prefers no split point to another, a window's piece is
/// [`PLAIN_PARTITION_CHUNKS`] read chunks wide, and a reader is billed one
/// chunk — the caller's own announced number where it announced one, so both
/// scale with the chunk asked of, and a multiple never passes
/// the ceiling above which a released buffer stops being kept.
///
/// **What a piece is a multiple of, and where the multiple stops, are two
/// rules and both are asserted**: a chunk under the ceiling multiplies, one
/// that would carry the product past it is capped, and one already at or past
/// it is a piece on its own. **The charge follows neither**: it is the chunk
/// at every size (`docs/design/decisions.md`, "D8").
#[test]
fn a_plain_file_advises_anywhere_at_several_chunks_a_piece_and_one_a_reader() {
    let (_file, source) = source_of(b"0123456789abcdef");
    let advised = |chunk| source.partitions(0..16, chunk, crate::DEFAULT_MEMORY_BUDGET);
    let advice = advised(POOL_MAX_BYTES);
    assert_eq!(advice.boundaries(), &PartitionBoundaries::Anywhere);
    assert_eq!(advice.max_partitions(), None);
    assert_eq!(
        advice.retained_unit(),
        RetainedUnit::ReadChunk,
        "a batch pins the chunks it was read into, which partition_bytes has not charged"
    );
    let piece = |chunk| advised(chunk).window_end(0, 1, u64::MAX);

    for (chunk, want) in [
        (64 << 10, (PLAIN_PARTITION_CHUNKS as u64) * (64 << 10)),
        (4 << 20, POOL_MAX_BYTES as u64),
        (POOL_MAX_BYTES, POOL_MAX_BYTES as u64),
        (16 << 20, 16 << 20),
    ] {
        assert_eq!(piece(chunk), want, "the piece at a {chunk}-byte chunk");
        assert_eq!(
            advised(chunk).partition_bytes(),
            chunk as u64,
            "a reader is billed the one chunk it holds, whatever the piece"
        );
    }
}

/// **The shipped configuration must be whole chunks, not capped ones.**
/// `SCAN_CHUNK_DEFAULT_SIZE_BYTES * PLAIN_PARTITION_CHUNKS` is exactly
/// [`POOL_MAX_BYTES`], on the cap, and the three constants are justified
/// independently, so this assertion is what stops a later change to any
/// one of them from silently converting the default piece from whole chunks
/// to capped.
#[test]
fn a_shipped_plain_piece_is_eight_whole_chunks() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let source = LocalFileSource::open(file.path()).unwrap();
    let shipped = crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES;
    assert_eq!(
        source.partitions(0..16, shipped, crate::DEFAULT_MEMORY_BUDGET).window_end(0, 1, u64::MAX),
        (PLAIN_PARTITION_CHUNKS as u64) * (shipped as u64),
        "the shipped chunk size must yield a whole multiple, uncapped"
    );
}

/// **A plain reader is recommended the one chunk it holds**: the chunk asked
/// of, whatever chunk a read loop announced, and the charge its advice bills
/// at it, so the count an allowance is solved for is the count the cut meets
/// (`docs/design/decisions.md`, "D4", "D7", "D83").
#[test]
fn a_plain_source_recommends_the_chunk_a_reader_holds() {
    let (_file, source) = source_of(b"0123456789abcdef");
    source.holdings().set_read_size(4 << 10);
    for chunk in [64 << 10, crate::SCAN_CHUNK_DEFAULT_SIZE_BYTES, 16 << 20] {
        let memory = source.default_worker_memory(chunk).expect("a cost to carve");
        assert_eq!(memory, WorkerMemory::per_worker(chunk as u64));
        let advice = source.partitions(0..16, chunk, crate::DEFAULT_MEMORY_BUDGET);
        assert_eq!(memory, advice.worker_memory(), "the charge the cut meets");
    }
}

/// **The synchronous read answers what the async read answers, on the thread
/// that calls it** (`docs/design/decisions.md`, "D280"): made on a thread no
/// runtime owns, which a read reaching for one would panic on, a range
/// running past the end refused as the async read refuses it, and the
/// open-end read short at the end and empty past it, as the async one is.
#[tokio::test]
async fn a_blocking_read_answers_what_the_async_read_answers_on_the_calling_thread() {
    let (_file, source) = source_of(b"0123456789abcdef");
    let read = source.blocking_read().expect("a plain file gives a synchronous read");
    let (within, past, open) = std::thread::spawn(move || {
        let open = [(10, 7), (16, 4), (20, 4)].map(|(at, len)| read.read_at_most(at, len).unwrap());
        (read.read_range(3, 9).unwrap(), read.read_range(10, 7).unwrap_err(), open)
    })
    .join()
    .unwrap();
    assert_eq!(&within[..], b"3456789ab");
    assert_eq!(within, source.read_range(3, 9).await.unwrap());
    let refused = source.read_range(10, 7).await.unwrap_err();
    assert_eq!(past.to_string(), refused.to_string());
    for ((at, len), got) in [(10, 7), (16, 4), (20, 4)].into_iter().zip(open) {
        assert_eq!(got, source.read_at_most(at, len).await.unwrap(), "at {at}");
    }
    assert_eq!(&source.read_at_most(10, 7).await.unwrap()[..], b"abcdef");
}
