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

/// **Two sources over one owner read into one pool**, which a run registered
/// with the owner reading either sizes: an archive's entries' files beside its
/// contents.
#[test]
fn two_sources_over_one_owner_share_its_pool() {
    let (_dir, path) = file_of(b"0123456789abcdef");
    let holdings = Holdings::new();
    let one = LocalFileSource::open_in(&path, &holdings).unwrap();
    let two = LocalFileSource::open_in(&path, &holdings).unwrap();
    assert!(Arc::ptr_eq(&one.pool, &two.pool), "one pool");

    holdings.set_read_size(4 << 10);
    let _run = ReadingRun::new(Parallelism::workers(8, 32 << 10)).register(&holdings, &one);
    assert_eq!(one.pool.slots(), 8, "the run one hears sizes the pool two reads into");
    assert_eq!(two.seated(), 8);
}

/// **A run counted once however many of its readers' sources it is
/// registered with the owner for**, as a replay registers reading the file
/// and reading the entry (`docs/design/decisions.md`, "D324").
#[test]
fn a_run_registered_through_two_sources_is_counted_once() {
    let (_dir, path) = file_of(b"x");
    let holdings = Holdings::new();
    let (one, two) = (
        LocalFileSource::open_in(&path, &holdings).unwrap(),
        LocalFileSource::open_in(&path, &holdings).unwrap(),
    );
    let run = ReadingRun::new(Parallelism::workers(5, 64 << 20));
    let (_on_one, on_two) = (run.register(&holdings, &one), run.register(&holdings, &two));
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
    holdings.set_read_size(1 << 20);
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
    assert!(holdings.0.stored.get().is_none() && holdings.0.plaintext.get().is_none());
}

/// **An entry's plaintext is a pool apart from the stored bytes'**, made
/// as the first entry built over the owner reads and sized as the stored one
/// is, so a plain file's owner holds none, nor one whose entry was built only
/// to size its decode (`docs/design/decisions.md`, "D327").
#[test]
fn an_entry_s_plaintext_is_a_pool_apart_from_the_stored_bytes() {
    let (_dir, path) = file_of(b"x");
    let holdings = Holdings::new();
    let file = Arc::new(LocalFileSource::open_in(&path, &holdings).unwrap());
    holdings.set_read_size(1 << 10);
    let run = ReadingRun::new(Parallelism::workers(6, 64 << 20));
    let _run = run.register(&holdings, file.as_ref());
    assert!(holdings.0.plaintext.get().is_none(), "no entry, no plaintext pool");

    let name = Arc::new(pgdt_core::EntryName {
        place: 3,
        dump_id: 7,
        kind: "TABLE DATA".into(),
        table: Some("public.t".into()),
    });
    let entry = EntrySource::new(file.clone(), 0, name, None, &holdings);
    assert!(holdings.0.plaintext.get().is_none(), "an entry unread, none");
    let _read = entry.blocking_read().expect("a local file reads synchronously");
    let plaintext = Arc::clone(holdings.0.plaintext.get().expect("an entry read, one"));
    assert!(!Arc::ptr_eq(&plaintext, &file.pool), "two pools");
    assert_eq!((plaintext.slots(), plaintext.slot_bytes()), (6, 1 << 10));
    let _parked = ParkedReader::park(&holdings, file.as_ref());
    assert_eq!((plaintext.slots(), file.pool.slots()), (5, 5), "a park comes off both");
}

/// **A park of a reader of any source over the owner comes off its one
/// depth**, never below `POOL_DEPTH`'s floor.
#[test]
fn a_park_through_any_source_comes_off_the_owner_s_depth() {
    let (_dir, path) = file_of(b"x");
    let holdings = Holdings::new();
    let one = LocalFileSource::open_in(&path, &holdings).unwrap();
    let two = LocalFileSource::open_in(&path, &holdings).unwrap();
    holdings.set_read_size(1 << 10);
    let _run = ReadingRun::new(Parallelism::workers(6, 64 << 20)).register(&holdings, &one);
    assert_eq!(one.pool.slots(), 6);
    let mut parked: Vec<_> = (0..2).map(|_| ParkedReader::park(&holdings, &two)).collect();
    assert_eq!(one.pool.slots(), POOL_DEPTH);
    parked.pop();
    assert_eq!(one.pool.slots(), 5);
}

/// **A source over the owner hears none of what governs its pools**: a run,
/// a park, the read size or the wait told to it, and not the owner, moves
/// nothing (`docs/design/decisions.md`, "D327").
#[test]
fn a_source_over_the_owner_forwards_nothing_to_it() {
    let (_dir, path) = file_of(b"x");
    let holdings = Holdings::new();
    let file = LocalFileSource::open_in(&path, &holdings).unwrap();
    let before = (file.pool.slots(), file.pool.slot_bytes(), file.pool.policy());
    let run = ReadingRun::new(Parallelism::workers(6, 64 << 20));
    file.hint_run(run, true);
    file.hint_read_size(1 << 10);
    file.hint_wait_policy(WaitPolicy::MayWait);
    file.hint_parked(true);
    assert_eq!(holdings.seated(), 0, "no run seated");
    assert_eq!((file.pool.slots(), file.pool.slot_bytes(), file.pool.policy()), before);
}
