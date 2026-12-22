use crate::source::pool::POOL_DEPTH;
use crate::*;

use super::*;

/// A file of `bytes`, kept alive by the returned directory.
fn file_of(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.sql");
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

/// **Two sources over one owner read into one pool**, which a run either of
/// them is told of sizes: an archive's entries' files beside its contents.
#[test]
fn two_sources_over_one_owner_share_its_pool() {
    let (_dir, path) = file_of(b"0123456789abcdef");
    let holdings = Holdings::new();
    let one = LocalFileSource::open_in(&path, &holdings).unwrap();
    let two = LocalFileSource::open_in(&path, &holdings).unwrap();
    assert!(Arc::ptr_eq(&one.pool, &two.pool), "one pool");

    two.hint_read_size(4 << 10);
    let _run = ReadingRun::new(Parallelism::workers(8, 32 << 10)).register(&one);
    assert_eq!(one.pool.slots(), 8, "the run one hears sizes the pool two reads into");
    assert_eq!(two.seated(), 8);
}

/// **A run counted once however many sources over the owner it is
/// registered with**, as a replay registers with the file and with the entry
/// it reads (`docs/design/decisions.md`, "D324").
#[test]
fn a_run_registered_through_two_sources_is_counted_once() {
    let (_dir, path) = file_of(b"x");
    let holdings = Holdings::new();
    let (one, two) = (
        LocalFileSource::open_in(&path, &holdings).unwrap(),
        LocalFileSource::open_in(&path, &holdings).unwrap(),
    );
    let run = ReadingRun::new(Parallelism::workers(5, 64 << 20));
    let (_on_one, on_two) = (run.register(&one), run.register(&two));
    assert_eq!(holdings.seated(), 5);
    drop(on_two);
    assert_eq!(holdings.seated(), 5, "the run still reads through the other");
}

/// **A pool made after a run registered is sized as that run has it**: an
/// entry built once a query's replay is reading the archive, the read size
/// and the wait announced before it included.
#[test]
fn a_pool_made_late_is_sized_for_the_runs_reading() {
    let (_dir, path) = file_of(b"x");
    let holdings = Holdings::new();
    let run = ReadingRun::new(Parallelism::workers(6, 6 << 20));
    holdings.hear(run, true);
    holdings.hint_read_size(1 << 20);
    holdings.set_policy(WaitPolicy::MayWait);

    let source = LocalFileSource::open_in(&path, &holdings).unwrap();
    assert_eq!(source.pool.slots(), 6);
    assert_eq!(source.pool.slot_bytes(), 1 << 20);
    assert_eq!(source.pool.policy(), WaitPolicy::MayWait);
}

/// **An owner nothing is built over holds no pool**, a compressed file's
/// before its sources are the owner's: a run it hears makes none.
#[test]
fn an_owner_nothing_is_built_over_holds_no_pool() {
    let holdings = Holdings::new();
    let _run = ReadingRun::new(Parallelism::workers(2, 2 << 20));
    holdings.hear(_run, true);
    holdings.park(true);
    assert!(holdings.0.chunks.get().is_none());
}

/// **A park anywhere over the owner comes off its one depth**, never below
/// `POOL_DEPTH`'s floor.
#[test]
fn a_park_through_any_source_comes_off_the_owner_s_depth() {
    let (_dir, path) = file_of(b"x");
    let holdings = Holdings::new();
    let one = LocalFileSource::open_in(&path, &holdings).unwrap();
    let two = LocalFileSource::open_in(&path, &holdings).unwrap();
    one.hint_read_size(1 << 10);
    let _run = ReadingRun::new(Parallelism::workers(6, 64 << 20)).register(&one);
    assert_eq!(one.pool.slots(), 6);
    (0..2).for_each(|_| two.hint_parked(true));
    assert_eq!(one.pool.slots(), POOL_DEPTH);
    two.hint_parked(false);
    assert_eq!(one.pool.slots(), 5);
}
