use crate::source::pool::POOL_DEPTH;
use crate::test_support::bare_holdings;
use crate::*;

use super::*;

/// A file of `bytes`, kept alive by the returned directory.
fn file_of(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.sql");
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

/// The file at `path` over `holdings`, and it paired with that owner.
fn over(path: &std::path::Path, holdings: &Holdings) -> (Arc<LocalFileSource>, OwnedSource) {
    let file = Arc::new(LocalFileSource::open_in(path, holdings).unwrap());
    let owned = OwnedSource::built(Arc::clone(&file));
    (file, owned)
}

/// **Two sources over one owner read into one pool**, which a run registered
/// with the owner reading either sizes: an archive's entries' files beside its
/// contents.
#[test]
fn two_sources_over_one_owner_share_its_pool() {
    let (_dir, path) = file_of(b"0123456789abcdef");
    let holdings = bare_holdings();
    let ((one, owned), (two, _)) = (over(&path, &holdings), over(&path, &holdings));
    assert!(Arc::ptr_eq(&one.pool, &two.pool), "one pool");

    holdings.set_read_size(4 << 10);
    let _run = ReadingRun::new(Parallelism::workers(8, 32 << 10)).register(&owned);
    assert_eq!(one.pool.slots(), 8, "the run one hears sizes the pool two reads into");
    assert_eq!(two.seated(), 8);
}

/// **A run counted once however many of its readers' sources it is
/// registered with the owner for**, as a replay registers reading the file
/// and reading the entry (`docs/design/decisions.md`, "D324").
#[test]
fn a_run_registered_through_two_sources_is_counted_once() {
    let (_dir, path) = file_of(b"x");
    let holdings = bare_holdings();
    let ((_, one), (_, two)) = (over(&path, &holdings), over(&path, &holdings));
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
    let holdings = bare_holdings();
    let run = ReadingRun::new(Parallelism::workers(6, 6 << 20));
    holdings.hear(run, true);
    holdings.set_read_size(1 << 20);
    holdings.set_policy(WaitPolicy::MayWait);

    let source = LocalFileSource::open_in(&path, &holdings).unwrap();
    assert_eq!(source.pool.slots(), 6);
    assert_eq!(source.pool.slot_bytes(), 1 << 20);
    assert_eq!(source.pool.policy(), WaitPolicy::MayWait);
}

/// **An owner nothing is built over holds no pool and no decode budget**: a run
/// it hears makes none, nor does a plain file built over it make the second.
#[test]
fn an_owner_nothing_is_built_over_holds_no_pool() {
    let holdings = bare_holdings();
    let _run = ReadingRun::new(Parallelism::workers(2, 2 << 20));
    holdings.hear(_run, true);
    holdings.park(true);
    assert!(holdings.owned.stored.get().is_none() && holdings.owned.plaintext.get().is_none());
    let (_dir, path) = file_of(b"x");
    let _file = over(&path, &holdings);
    assert!(holdings.owned.stored.get().is_some() && holdings.owned.decoding.get().is_none());
}

/// **An entry's plaintext is a pool apart from the stored bytes'**, made
/// as the first entry built over the owner reads and sized as the stored one
/// is, so a plain file's owner holds none, nor one whose entry was built only
/// to size its decode (`docs/design/decisions.md`, "D327").
#[test]
fn an_entry_s_plaintext_is_a_pool_apart_from_the_stored_bytes() {
    let (_dir, path) = file_of(b"x");
    let holdings = bare_holdings();
    let (file, owned) = over(&path, &holdings);
    holdings.set_read_size(1 << 10);
    let run = ReadingRun::new(Parallelism::workers(6, 64 << 20));
    let _run = run.register(&owned);
    assert!(holdings.owned.plaintext.get().is_none(), "no entry, no plaintext pool");

    let name = Arc::new(pgdt_core::EntryName {
        place: 3,
        dump_id: 7,
        kind: "TABLE DATA".into(),
        table: Some("public.t".into()),
    });
    let entry = EntrySource::new(&owned, 0, name, &Arc::default());
    assert!(holdings.owned.plaintext.get().is_none(), "an entry unread, none");
    let _read = entry.blocking_read().expect("a local file reads synchronously");
    let plaintext = Arc::clone(holdings.owned.plaintext.get().expect("an entry read, one"));
    assert!(!Arc::ptr_eq(&plaintext, &file.pool), "two pools");
    assert_eq!((plaintext.slots(), plaintext.slot_bytes()), (6, 1 << 10));
    let _parked = ParkedReader::park(&owned);
    assert_eq!((plaintext.slots(), file.pool.slots()), (5, 5), "a park comes off both");
}

/// **A park of a reader of any source over the owner comes off its one
/// depth**, never below `POOL_DEPTH`'s floor.
#[test]
fn a_park_through_any_source_comes_off_the_owner_s_depth() {
    let (_dir, path) = file_of(b"x");
    let holdings = bare_holdings();
    let ((one, on_one), (_, two)) = (over(&path, &holdings), over(&path, &holdings));
    holdings.set_read_size(1 << 10);
    let _run = ReadingRun::new(Parallelism::workers(6, 64 << 20)).register(&on_one);
    assert_eq!(one.pool.slots(), 6);
    let mut parked: Vec<_> = (0..2).map(|_| ParkedReader::park(&two)).collect();
    assert_eq!(one.pool.slots(), POOL_DEPTH);
    parked.pop();
    assert_eq!(one.pool.slots(), 5);
}

/// **A tap on an owner hears what it is told, as it is told** — a reader
/// beginning and ending, a park and a resume, a read size and a wait — and a
/// source over it is told none of them, having no hint to be told them by
/// (`docs/design/decisions.md`, "D327").
#[test]
fn a_tap_hears_what_the_owner_is_told_in_order() {
    let (_dir, path) = file_of(b"x");
    let holdings = bare_holdings();
    let (_file, owned) = over(&path, &holdings);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let ear = Arc::clone(&heard);
    holdings.tap(move |told| ear.lock().unwrap().push(told));
    let run = ReadingRun::new(Parallelism::workers(6, 64 << 20));
    holdings.set_read_size(1 << 10);
    let registered = run.register(&owned);
    let parked = ParkedReader::park(&owned);
    holdings.set_policy(WaitPolicy::MayWait);
    drop(parked);
    drop(registered);
    let told = [
        Told::ReadSize(1 << 10),
        Told::Run(run, true),
        Told::Parked(true),
        Told::Policy(WaitPolicy::MayWait),
        Told::Parked(false),
        Told::Run(run, false),
    ];
    assert_eq!(*heard.lock().unwrap(), told);
}

/// **A source and its owner travel as one value, made only where the pairing
/// is known** (`docs/design/decisions.md`, "D327"): a file is paired with the
/// owner it was built over, a wrapper keeps its inner's, an entry built over a
/// pair answers that pair's owner, and only a source built over none, or one
/// whose runs size none of its pools, is paired with a fresh one.
#[test]
fn a_source_is_paired_with_the_owner_it_was_built_over() {
    let (_dir, path) = file_of(b"x");
    let holdings = bare_holdings();
    let same = |owned: &OwnedSource| Arc::ptr_eq(&owned.holdings().owned, &holdings.owned);
    let file = OwnedSource::from(LocalFileSource::open_in(&path, &holdings).unwrap());
    assert!(same(&file), "a file, its own");
    assert!(same(&file.wrap(|inner| inner)), "a wrapper, its inner's");
    let name = Arc::new(pgdt_core::EntryName {
        place: 3,
        dump_id: 7,
        kind: "TABLE DATA".into(),
        table: Some("public.t".into()),
    });
    let entry = EntrySource::new(&file, 0, name, &Arc::default());
    assert!(same(&OwnedSource::from(entry)), "an entry, its file's");
    assert!(same(&OwnedSource::from(MemberSource::new(&file, 0, named_member()))), "a member");
    assert!(!same(&file.unseated()), "an unseated one's, its own");
    let bare = OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    assert!(!same(&bare), "a source over none, a fresh one");
}

/// A tar member's entry name.
fn named_member() -> Arc<pgdt_core::EntryName> {
    let (kind, table) = ("TABLE DATA".into(), Some("public.t".into()));
    Arc::new(pgdt_core::EntryName { place: 1, dump_id: 7, kind, table })
}
