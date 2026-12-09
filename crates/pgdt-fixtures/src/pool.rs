//! An every-fixture test's fixtures run on a pool of threads inside the one
//! test, which keeps the corpus-wide tallies it asserts
//! (`docs/design/decisions.md`, "D293").

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::fixtures_root;

/// The threads [`per_fixture`] runs on, which `.config/nextest.toml` declares
/// as each pooled test's `threads-required`; a pooled test run by nextest
/// fails unless that file declares it at this width.
pub const POOL_WIDTH: usize = 8;

/// `check` run once for each of `fixtures`, on [`POOL_WIDTH`] threads at most,
/// each pulling the next fixture in the order given and running it on one
/// current-thread runtime of its own, as `#[tokio::test]` would; the results
/// in the order given. A fixture panicking stops the others taking more, and
/// the panic is the test's.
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
    declared();
    pool(fixtures, check)
}

/// [`per_fixture`] for a test whose check is not `async`, as `#[test]`
/// runs one: `check` called on the pool's thread itself, under no runtime,
/// so a check may start one of its own.
pub fn per_fixture_sync<R, F>(fixtures: Vec<PathBuf>, check: F) -> Vec<R>
where
    F: Fn(PathBuf) -> R + Sync,
    R: Send,
{
    declared();
    pooled(fixtures, || (), |(), fixture| check(fixture))
}

/// [`per_fixture`] without the declaration, which a unit test here has none of.
fn pool<R, F, Fut>(fixtures: Vec<PathBuf>, check: F) -> Vec<R>
where
    F: Fn(PathBuf) -> Fut + Sync,
    Fut: Future<Output = R>,
    R: Send,
{
    let runtime = || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    pooled(fixtures, runtime, |runtime, fixture| runtime.block_on(check(fixture)))
}

/// `run` called once for each of `fixtures` on the pool, each thread holding
/// what `start` makes it, and the pool's line said.
fn pooled<R, S, F>(fixtures: Vec<PathBuf>, start: impl Fn() -> S + Sync, run: F) -> Vec<R>
where
    F: Fn(&S, PathBuf) -> R + Sync,
    R: Send,
{
    let width = POOL_WIDTH.min(fixtures.len()).max(1);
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

/// Under nextest, refuses a pooled test `.config/nextest.toml` does not
/// declare at [`POOL_WIDTH`]: an override whose `filter` names it as
/// `binary_id(<binary>) & test(=<name>)` and whose `threads-required` is the
/// width. Outside nextest there is nothing to declare it to.
fn declared() {
    let (Ok(binary), Ok(test)) =
        (std::env::var("NEXTEST_BINARY_ID"), std::env::var("NEXTEST_TEST_NAME"))
    else {
        return;
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.config/nextest.toml");
    let config = std::fs::read_to_string(&path).unwrap();
    let named = format!("binary_id({binary}) & test(={test})");
    let width = format!("threads-required = {POOL_WIDTH}");
    assert!(
        overrides(&config).any(|block| block.contains(&named) && block.contains(&width)),
        "{}: no override names `{named}` with `{width}`",
        path.display()
    );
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

    #[test]
    fn a_pool_returns_each_fixture_s_result_in_the_order_given() {
        let fixtures: Vec<PathBuf> =
            (0..3 * POOL_WIDTH).map(|i| PathBuf::from(i.to_string())).collect();
        let got = pool(fixtures.clone(), |fixture| async move { fixture });
        assert_eq!(got, fixtures);
    }

    #[test]
    fn a_pool_runs_a_check_that_is_not_async_on_its_own_thread_under_no_runtime() {
        let fixtures: Vec<PathBuf> =
            (0..3 * POOL_WIDTH).map(|i| PathBuf::from(i.to_string())).collect();
        let got = pooled(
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
            pool(fixtures, |fixture| async move { assert_ne!(fixture, Path::new("1")) })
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
}
