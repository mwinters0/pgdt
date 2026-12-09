//! An every-fixture test's fixtures run on a pool of threads inside the one
//! test, which keeps the corpus-wide tallies it asserts
//! (`docs/design/decisions.md`, "D293").

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::fixtures_root;

/// `check` run once for each of `fixtures`, on as many threads as
/// `.config/nextest.toml` declares the running test's `threads-required`
/// (`declared_width`), each pulling the next fixture in the order given and
/// running it on one current-thread runtime of its own, as `#[tokio::test]`
/// would; the results in the order given. A fixture panicking stops the
/// others taking more, and the panic is the test's.
///
/// Says on stderr what the pool did — its wall time, the fixtures' summed
/// time and the longest — which nextest prints for a pooled test that passes
/// (`.config/nextest.toml`), so a check's log reads each pool's length
/// against the sum it ran in parallel. A fixture's time is its own under
/// whatever else the machine runs, so the sum is a pooled one, not a serial
/// run's.
pub fn per_fixture<R, F, Fut>(fixtures: Vec<PathBuf>, check: F) -> Vec<R>
where
    F: Fn(PathBuf) -> Fut + Sync,
    Fut: Future<Output = R>,
    R: Send,
{
    pool(declared_width(), fixtures, check)
}

/// [`per_fixture`] for a test whose check is not `async`, as `#[test]`
/// runs one: `check` called on the pool's thread itself, under no runtime,
/// so a check may start one of its own.
pub fn per_fixture_sync<R, F>(fixtures: Vec<PathBuf>, check: F) -> Vec<R>
where
    F: Fn(PathBuf) -> R + Sync,
    R: Send,
{
    pooled(declared_width(), fixtures, || (), |(), fixture| check(fixture))
}

/// [`per_fixture`] at `width`, which a unit test here states, having no
/// declaration.
fn pool<R, F, Fut>(width: usize, fixtures: Vec<PathBuf>, check: F) -> Vec<R>
where
    F: Fn(PathBuf) -> Fut + Sync,
    Fut: Future<Output = R>,
    R: Send,
{
    let runtime = || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    pooled(width, fixtures, runtime, |runtime, fixture| runtime.block_on(check(fixture)))
}

/// `run` called once for each of `fixtures` on a pool of `width` threads, each
/// holding what `start` makes it, and the pool's line said.
fn pooled<R, S, F>(
    width: usize,
    fixtures: Vec<PathBuf>,
    start: impl Fn() -> S + Sync,
    run: F,
) -> Vec<R>
where
    F: Fn(&S, PathBuf) -> R + Sync,
    R: Send,
{
    let width = width.min(fixtures.len()).max(1);
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let done: Mutex<Vec<(usize, R, Duration)>> = Mutex::new(Vec::new());
    let started = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..width {
            scope.spawn(|| {
                let _stop = StopOnPanic(&failed);
                let held = start();
                while !failed.load(Ordering::Relaxed) {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(fixture) = fixtures.get(at) else { break };
                    let began = Instant::now();
                    let result = run(&held, fixture.clone());
                    done.lock().unwrap().push((at, result, began.elapsed()));
                }
            });
        }
    });
    let wall = started.elapsed();
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|(at, ..)| *at);
    let serial: Duration = done.iter().map(|(.., took)| *took).sum();
    if let Some((at, _, longest)) = done.iter().max_by_key(|(.., took)| *took) {
        eprintln!(
            "pool: {} fixtures on {width} threads: {:.1}s wall, {:.1}s summed, longest {} at \
             {:.1}s",
            done.len(),
            wall.as_secs_f64(),
            serial.as_secs_f64(),
            relative(&fixtures[*at]).display(),
            longest.as_secs_f64(),
        );
    }
    done.into_iter().map(|(_, result, _)| result).collect()
}

/// A seed of `fixture`'s own for a test drawing at random over it, the same
/// on every machine and whichever thread of the pool runs it: the FNV-1a hash
/// of its path under the fixture root.
pub fn fixture_seed(fixture: &Path) -> u64 {
    let path = relative(fixture).to_str().expect("a fixture's path is UTF-8");
    path.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// `fixture` under the fixture root, as the pool's report names it.
fn relative(fixture: &Path) -> &Path {
    fixture.strip_prefix(fixtures_root()).unwrap_or(fixture)
}

/// Sets its flag where the thread holding it unwinds, so the pool's other
/// threads take no further fixture.
struct StopOnPanic<'a>(&'a AtomicBool);

impl Drop for StopOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

/// The running test's width: the `threads-required` of the override in
/// `.config/nextest.toml` naming it, which nextest reserves it, so the pool
/// uses the threads nextest counts and no more. Under nextest the test is
/// named as the file names it, `binary_id(<binary>) & test(=<name>)`; outside
/// it, by `test(=<name>)` alone, libtest naming the test's thread after the
/// test (`library/test/src/lib.rs`, `run_test`). A pooled test no override
/// declares at one width refuses to run.
fn declared_width() -> usize {
    let named = match (std::env::var("NEXTEST_BINARY_ID"), std::env::var("NEXTEST_TEST_NAME")) {
        (Ok(binary), Ok(test)) => format!("binary_id({binary}) & test(={test})"),
        _ => {
            let thread = std::thread::current();
            let test = thread.name().filter(|name| *name != "main");
            format!(
                "test(={})",
                test.expect("a pooled test runs on libtest's thread, named for it")
            )
        }
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.config/nextest.toml");
    let config = std::fs::read_to_string(&path).unwrap();
    width_in(&config, &named).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

/// The one width `config`'s overrides naming `named` declare, or why there is
/// not one.
fn width_in(config: &str, named: &str) -> Result<usize, String> {
    let mut widths: Vec<usize> = Vec::new();
    for block in overrides(config).filter(|block| block.contains(named)) {
        let Some(value) = block.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "threads-required").then(|| value.trim())
        }) else {
            continue;
        };
        let width = value
            .parse()
            .map_err(|_| format!("`{named}` declares `threads-required = {value}`, not a count"))?;
        if !widths.contains(&width) {
            widths.push(width);
        }
    }
    match widths[..] {
        [width] => Ok(width),
        [] => Err(format!("no override names `{named}` with a `threads-required`")),
        _ => Err(format!("the overrides naming `{named}` declare widths {widths:?}")),
    }
}

/// Each `[[profile.default.overrides]]` table of a nextest config, as its text.
fn overrides(config: &str) -> impl Iterator<Item = &str> {
    config.split("[[profile.default.overrides]]").skip(1).map(|block| {
        // A table ends where the next one begins.
        block.find("\n[").map_or(block, |end| &block[..end])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 4;

    #[test]
    fn a_pool_returns_each_fixture_s_result_in_the_order_given() {
        let fixtures: Vec<PathBuf> = (0..3 * WIDTH).map(|i| PathBuf::from(i.to_string())).collect();
        let got = pool(WIDTH, fixtures.clone(), |fixture| async move { fixture });
        assert_eq!(got, fixtures);
    }

    #[test]
    fn a_pool_runs_a_check_that_is_not_async_on_its_own_thread_under_no_runtime() {
        let fixtures: Vec<PathBuf> = (0..3 * WIDTH).map(|i| PathBuf::from(i.to_string())).collect();
        let got = pooled(
            WIDTH,
            fixtures.clone(),
            || (),
            |(), fixture| {
                assert!(tokio::runtime::Handle::try_current().is_err(), "{}", fixture.display());
                fixture
            },
        );
        assert_eq!(got, fixtures);
    }

    #[test]
    fn a_pool_s_panic_is_the_test_s() {
        let fixtures: Vec<PathBuf> = (0..3).map(|i| PathBuf::from(i.to_string())).collect();
        let outcome = std::panic::catch_unwind(|| {
            pool(WIDTH, fixtures, |fixture| async move { assert_ne!(fixture, Path::new("1")) })
        });
        assert!(outcome.is_err());
    }

    #[test]
    fn a_fixture_s_seed_is_its_path_under_the_root() {
        let fixture = crate::fixture(16, "types", "default");
        assert_eq!(fixture_seed(&fixture), fixture_seed(Path::new("16/types/default.sql")));
        assert_ne!(fixture_seed(&fixture), fixture_seed(&crate::fixture(17, "types", "default")));
    }

    #[test]
    fn an_override_is_read_up_to_the_next_table() {
        let config = "[test-groups]\nx = 1\n\n[[profile.default.overrides]]\nfilter = 'a'\n\
                      threads-required = 8\n\n[[profile.default.overrides]]\nfilter = 'b'\n\n\
                      [profile.ci]\nthreads-required = 8\n";
        let blocks: Vec<&str> = overrides(config).collect();
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].contains("'a'") && blocks[0].contains("threads-required = 8"));
        assert!(blocks[1].contains("'b'") && !blocks[1].contains("threads-required"));
    }

    #[test]
    fn a_pool_runs_on_as_many_threads_as_it_is_given() {
        let fixtures: Vec<PathBuf> = (0..3 * WIDTH).map(|i| PathBuf::from(i.to_string())).collect();
        let threads = Mutex::new(std::collections::HashSet::new());
        let barrier = std::sync::Barrier::new(WIDTH);
        pooled(
            WIDTH,
            fixtures[..WIDTH].to_vec(),
            || (),
            |(), _| {
                // Each fixture waits for the others, so no thread takes two.
                barrier.wait();
                threads.lock().unwrap().insert(std::thread::current().id());
            },
        );
        assert_eq!(threads.into_inner().unwrap().len(), WIDTH);
    }

    const CONFIG: &str = "[[profile.default.overrides]]\n\
                          filter = '(binary_id(a::x) & test(=wide)) | (binary_id(b) & test(=both))'\n\
                          threads-required = 12\n\n\
                          [[profile.default.overrides]]\n\
                          filter = '(binary_id(a::x) & test(=narrow)) | (binary_id(c) & test(=both))'\n\
                          threads-required = 8\n\n\
                          [[profile.default.overrides]]\n\
                          filter = 'binary_id(a::x) & test(=narrow_too)'\n\
                          threads-required = 'num-cpus'\n\n\
                          [[profile.default.overrides]]\n\
                          filter = 'binary_id(a::x) & test(=grouped)'\n\
                          test-group = 'g'\n";

    #[test]
    fn each_test_reads_the_width_its_own_override_declares() {
        assert_eq!(width_in(CONFIG, "binary_id(a::x) & test(=wide)"), Ok(12));
        assert_eq!(width_in(CONFIG, "binary_id(a::x) & test(=narrow)"), Ok(8));
        assert_eq!(width_in(CONFIG, "test(=wide)"), Ok(12));
        assert_eq!(width_in(CONFIG, "binary_id(c) & test(=both)"), Ok(8));
    }

    #[test]
    fn a_test_declared_at_no_one_count_has_no_width() {
        // Undeclared, declared without a width, declared not as a count, and
        // two binaries' tests of one name declared apart, read by name alone.
        assert!(width_in(CONFIG, "binary_id(a::x) & test(=other)").is_err());
        assert!(width_in(CONFIG, "binary_id(a::x) & test(=grouped)").is_err());
        assert!(width_in(CONFIG, "binary_id(a::x) & test(=narrow_too)").is_err());
        assert!(width_in(CONFIG, "test(=both)").is_err());
    }

    #[test]
    fn every_test_the_suite_s_config_declares_reads_one_width() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.config/nextest.toml");
        let config = std::fs::read_to_string(path).unwrap();
        let mut read = 0;
        for block in overrides(&config).filter(|block| block.contains("threads-required")) {
            let mut rest = block;
            while let Some(at) = rest.find("binary_id(") {
                rest = &rest[at..];
                let test = rest.find("test(=").expect("a declaration names its test");
                let end = test + rest[test..].find(')').unwrap() + 1;
                assert!(width_in(&config, &rest[..end]).is_ok(), "{}", &rest[..end]);
                read += 1;
                rest = &rest[end..];
            }
        }
        assert!(read > 0);
    }
}
