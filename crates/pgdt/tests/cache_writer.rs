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
    fixture, pgdt, run, run_in, run_ok, run_ok_in, sandboxed_edge_cases, stderr_of, stdout_of,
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
    let partial = std::fs::read(&cache).unwrap();
    let lock = held(&cache);
    let mapped = reading(&query, 1);
    assert_eq!(std::fs::read(&cache).unwrap(), partial, "the query saved nothing");
    drop(lock);
    assert_eq!(reading(&query, 0), mapped);
    assert_ne!(std::fs::read(&cache).unwrap(), partial, "and saves once it may");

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
