//! One run writes a cache at a time (`docs/design/decisions.md`, "D317"), read
//! from outside: the other run a `pgdt` of its own, killed, or this process
//! holding the kernel's lock as one would.

mod common;

use std::fs::File;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::oracle::Oracle;
use common::{
    archive_fixture, fixture, pgdt, remove_cache, run, run_in, run_ok, run_ok_in,
    sandboxed_edge_cases, stderr_of, stdout_of,
};

/// What every run going on without its saves says, whichever way the cache is
/// another's.
const SAVES_NOTHING: &str = "so this one saves nothing to it";

/// The lock a run writing the cache at `path` holds, in this process's hands:
/// another open file's, as another process's is.
fn held(path: &Path) -> File {
    let file = File::open(path).unwrap();
    file.try_lock().unwrap();
    file
}

/// **While a `parse` writes a cache, another is refused before it asks the
/// server anything, and a `query` answers and saves nothing, saying so once**;
/// a `parse` killed outright leaves no lock, and nothing a run takes for a
/// cache.
#[test]
fn a_running_parse_keeps_its_cache_and_a_killed_one_does_not() {
    let body = std::fs::read(fixture(16, "edge_cases", "default")).unwrap();
    // The probe is the first request and the scan's first read the second,
    // which hangs: the first `parse` sits in it, having saved nothing.
    let oracle = Oracle::serving(body).stalling_request(2, Duration::from_secs(25)).start();
    let url = oracle.url();
    let dir = tempfile::tempdir().unwrap();
    let mut first = pgdt()
        .current_dir(dir.path())
        .args(["parse", "--source", &url, "--cache", "c.pgdt"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while oracle.request_count() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(oracle.request_count(), 2, "the stalled read arrived");

    let parse = ["parse", "--source", &url, "--cache", "c.pgdt"];
    let refused = run_in(&dir, &parse);
    let said = stderr_of(&refused);
    assert!(!refused.status.success(), "{said}");
    assert!(said.contains(&format!("{url}: another run is writing the cache at c.pgdt")), "{said}");
    assert!(said.contains("(`--cache <path>`)"), "{said}");
    assert_eq!(oracle.request_count(), 2, "refused at its start");

    // Over the same dump on disk, the server answering one connection at a
    // time and the first run's being open.
    let dump = fixture(16, "edge_cases", "default");
    let dump = dump.to_str().unwrap();
    let query = ["query", "--source", dump, "--table", "public.widgets", "--cache", "c.pgdt"];
    let answered = run_in(&dir, &query);
    let said = stderr_of(&answered);
    assert!(answered.status.success(), "{said}");
    assert_eq!(said.matches(SAVES_NOTHING).count(), 1, "{said}");
    assert!(!stdout_of(&answered).is_empty());
    assert_eq!(std::fs::metadata(dir.path().join("c.pgdt")).unwrap().len(), 0);

    first.kill().unwrap();
    first.wait().unwrap();
    let info = run_in(&dir, &["info", "--source", &url, "--cache", "c.pgdt"]);
    assert!(stderr_of(&info).contains("no cache at c.pgdt"), "{}", stderr_of(&info));
    run_ok_in(&dir, &parse);
    run_ok_in(&dir, &["info", "--cache", "c.pgdt"]);
}

/// **What writes nothing never asks for the lock**: over a whole cache
/// another run holds, a `query`, an `info` and a `sql` answer as over a free
/// one and warn of nothing, where a `parse` of any kind is refused. Over a
/// partial one a `query` maps on, saves nothing and says so once, its rows the
/// same.
#[test]
fn a_held_cache_is_read_by_all_and_written_by_none() {
    let (dir, dump) = sandboxed_edge_cases();
    let (dump, cache) = (dump.to_str().unwrap(), dir.path().join("edge_cases.sql.pgdt"));
    let parse = ["parse", "--source", dump];
    let preamble = ["parse", "--source", dump, "--preamble-only"];
    let query = ["query", "--source", dump, "--table", "public.widgets"];
    let info = ["info", "--source", dump];
    let table = format!("edge={dump}");
    let sql = ["sql", "-q", "--source", &table, "-c", "SELECT count(*) FROM edge.public.widgets"];
    let reading = |args: &[&str], saves_nothing: usize| {
        let out = run(args);
        let said = stderr_of(&out);
        assert!(out.status.success(), "{args:?}: {said}");
        assert_eq!(said.matches(SAVES_NOTHING).count(), saves_nothing, "{args:?}: {said}");
        stdout_of(&out)
    };

    run_ok(&preamble);
    let head = dir.path().join("edge_cases.sql.pgdt.head");
    let partial = || (std::fs::read(&cache).unwrap(), std::fs::read(&head).unwrap());
    let before = partial();
    let lock = held(&cache);
    let mapped = reading(&query, 1);
    assert_eq!(partial(), before, "the query saved nothing");
    drop(lock);
    assert_eq!(reading(&query, 0), mapped);
    assert_ne!(partial(), before, "and saves once it may");

    run_ok(&parse);
    let whole = std::fs::read(&cache).unwrap();
    let free: Vec<String> = [&query[..], &info, &sql].iter().map(|args| reading(args, 0)).collect();
    let _lock = held(&cache);
    let locked: Vec<String> =
        [&query[..], &info, &sql].iter().map(|args| reading(args, 0)).collect();
    assert_eq!(locked, free);
    for args in [&parse[..], &preamble] {
        let refused = run(args);
        let said = stderr_of(&refused);
        assert!(!refused.status.success(), "{args:?}: {said}");
        assert!(said.contains("another run is writing the cache at "), "{args:?}: {said}");
        assert!(said.contains(cache.to_str().unwrap()), "{args:?}: {said}");
    }
    assert_eq!(std::fs::read(&cache).unwrap(), whole);
}

/// **A cache is two files until a `parse` finishes, and one from then on**: a
/// header block alone, and a cold `query` stopping at its table, each leave the
/// map beside the cache's file, and a `parse` over what they left takes it in,
/// as one that finds more to gather over a finished cache does again. So is an
/// archive only queried, its map whole from its open. One of the two alone is
/// refused, naming both, and left as it is.
#[test]
fn a_cache_is_two_files_until_a_parse_finishes() {
    let (dir, dump) = sandboxed_edge_cases();
    let archive = dir.path().join("archive.dump");
    std::fs::copy(archive_fixture(16, "edge_cases", "custom").0, &archive).unwrap();
    for dump in [&dump, &archive] {
        let beside = |suffix: &str| {
            let name = dump.file_name().unwrap().to_str().unwrap();
            dir.path().join(format!("{name}{suffix}"))
        };
        let (cache, head) = (beside(".pgdt"), beside(".pgdt.head"));
        let files = || (cache.exists(), head.exists());
        let dump = dump.to_str().unwrap();
        let parse = ["parse", "--source", dump, "--statistics-level", "metadata"];
        for (args, left) in [
            (&["parse", "--source", dump, "--preamble-only"][..], (true, true)),
            (&["query", "--source", dump, "--table", "public.widgets"], (true, true)),
            (&parse, (true, false)),
            (&["parse", "--source", dump], (true, false)),
        ] {
            run_ok(args);
            assert_eq!(files(), left, "{args:?}");
            run_ok(&["info", "--cache", cache.to_str().unwrap()]);
        }

        remove_cache(&cache);
        run_ok(&["query", "--source", dump, "--table", "public.widgets"]);
        assert_eq!(files(), (true, true), "a query alone");
        std::fs::remove_file(&cache).unwrap();
        for args in [&parse[..3], &["info", "--source", dump]] {
            let refused = run(args);
            let said = stderr_of(&refused);
            assert!(!refused.status.success(), "{args:?}: {said}");
            assert!(said.contains(head.to_str().unwrap()), "{args:?}: {said}");
            assert_eq!(files(), (false, true), "{args:?}: left as it is");
        }
        run_ok(&["parse", "--source", dump, "--overwrite-unusable-cache"]);
        assert_eq!(files(), (true, false));
    }
}

/// **A finished cache beside a map that is not its is refused naming that map
/// alone**, `info` proposing no fresh parse, which would cost the whole cache;
/// and a file there that pgdt did not write is replaced by no flag.
#[test]
fn a_finished_cache_loses_only_the_file_beside_it() {
    let (dir, dump) = sandboxed_edge_cases();
    let (dump, beside) = (dump.to_str().unwrap(), |name: &str| dir.path().join(name));
    let (cache, head) = (beside("edge_cases.sql.pgdt"), beside("edge_cases.sql.pgdt.head"));
    let other = beside("other.pgdt");
    run_ok(&["parse", "--source", dump]);
    let whole = std::fs::read(&cache).unwrap();
    run_ok(&["parse", "--source", dump, "--preamble-only", "--cache", other.to_str().unwrap()]);
    let another_s = std::fs::read(beside("other.pgdt.head")).unwrap();

    let refused = |args: &[&str], left: &[u8]| {
        let out = run(args);
        assert!(!out.status.success(), "{args:?}: {}", stdout_of(&out));
        let files = (std::fs::read(&cache).unwrap(), std::fs::read(&head).unwrap());
        assert_eq!(files, (whole.clone(), left.to_vec()), "{args:?}: left as they were");
        stderr_of(&out)
    };
    std::fs::write(&head, &another_s).unwrap();
    for args in [&["info", "--source", dump][..], &["parse", "--source", dump]] {
        let said = refused(args, &another_s);
        assert!(said.contains(&format!("remove {} alone,", head.display())), "{args:?}: {said}");
        assert!(said.contains("`--overwrite-unusable-cache`"), "{args:?}: {said}");
        assert!(!said.contains("builds a fresh one"), "{args:?}: {said}");
    }

    std::fs::write(&head, b"notes").unwrap();
    let parse = ["parse", "--source", dump, "--overwrite-unusable-cache"];
    for args in [&["info", "--source", dump][..], &parse[..3], &parse] {
        let said = refused(args, b"notes");
        assert!(said.contains(&format!("{} is not a pgdt file", head.display())), "{said}");
        assert!(said.contains("(`--cache <path>`)"), "no flag replaces it: {said}");
    }
    std::fs::remove_file(&head).unwrap();
    run_ok(&["info", "--source", dump]);
}
