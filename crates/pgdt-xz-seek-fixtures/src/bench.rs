//! The bench corpus: the inputs the measurement regime takes its figures
//! over.
//!
//! Separate from the differential corpus in every way that matters, and the
//! separations are the point:
//!
//! * **It is built by its own subcommand, into a directory the caller names.**
//!   Nothing in `cargo test` reaches it, so the standing gate's cost is
//!   untouched. The staging directory is a tmpfs path, which is machine-local
//!   and therefore named on the command line or in `XZ_SEEK_BENCH_DIR` rather
//!   than compiled in.
//! * **Every fixture declares the compression ratio it is meant to have, and
//!   the builder refuses a file that missed it.** Decode work per uncompressed
//!   byte is a direct function of how compressible the content is, so a figure
//!   taken over a shape whose ratio drifted is a figure about a different shape.
//!   `mix` is the knob and `BenchFixture::target_ratio` is the claim; the
//!   check between them is what makes the claim worth writing down.
//! * **It uses the same PCG32 and the same stamp discipline as the differential
//!   corpus.** A bench input built by different machinery would be an input
//!   whose content is unaccounted for.
//!
//! **A change that adds a fixture must pick one corpus, and the choice is not a
//! formality.** A measured shape added to `crates/pgdt-xz-seek-fixtures/generated/`
//! costs the standing gate seconds per swept pair it cannot answer differently; a fixture
//! the oracle should referee, added here, is silently outside it. The two tests
//! that hold the line are this crate's
//! `each_axis_varies_one_parameter_against_the_hub` and the walk invariant's
//! refusal to put a many-stream file in the differential corpus —
//! `docs/design/decisions.md`, "D274".
//!
//! The shape the differential corpus cannot supply is why this module exists at
//! all: [`crate::synth`] makes roughly a third of its bytes incompressible and
//! so is bounded at about 3:1, where the corpus that motivated this crate sits
//! near 19x. Both ends are here, differing in nothing but `mix`'s noise
//! fraction.
//!
//! # Two axes, and what each one holds still
//!
//! `BENCH_FIXTURES` is not a list of interesting files; it is two experiments
//! sharing a hub. `ratio-19.xz` is that hub — 24 MiB blocks, an 8 MiB
//! dictionary, CRC64, 19.5x — and **every other file differs from it in exactly
//! one declared parameter**.
//!
//! * **The content axis** varies the ratio and holds the block size: `ratio-3`
//!   against `ratio-19`.
//! * **The check axis** varies the check and holds everything else.
//! * **The block-size axis** varies the block size and holds the *content* —
//!   one `mix` recipe across all four arms, 1/8/24/128 MiB, at the 8 MiB
//!   dictionary `BENCH_DICT` fixes for the whole corpus.
//!
//!   **The ratio therefore moves along this axis, from 6.4x at 1 MiB to 24.1x
//!   at 128 MiB, and that is the answer rather than a confound.** A block starts
//!   with an empty dictionary, so block size *causes* the ratio, and a producer
//!   choosing `--block-size` for their own fixed content gets that whether they
//!   want it or not. This axis exists to give that producer its number, so the
//!   total effect is what it must report; holding the ratio would measure a
//!   counterfactual nobody can act on, and would do it by giving up the content
//!   identity a unit test can check for a per-byte equality nothing measured.
//!
//!   **The alternative was built, generated and measured before it was
//!   replaced**, not merely considered: every block-size arm had its own
//!   `noise_permille` so that all four compressed at about 19.5x. It failed on
//!   what it measures rather than on how it is built, which is the reading
//!   above, and it is recorded here so that the recipe's single `mix` call
//!   does not look like the arrangement nobody thought about.
//!
//!   The per-byte term is not lost, it is relocated: `ratio-3` against
//!   `ratio-19` is a 6.5x ratio span at one block size, wider than this axis
//!   covers, and it is measured there as the `read-at/ratio-3` control. The
//!   caveat that went with the relocation is that the two routes reach a ratio
//!   differently — the content axis by noise fraction, this one by dictionary
//!   fill — so equal ratios need not mean equal instructions per byte.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::rng::{Pcg32, WORDS};

/// The bench generator's own source, hashed into the bench stamp.
///
/// Deliberately *not* the differential corpus's list: the two corpora are
/// staged independently, and a bench recipe change must not rebuild a corpus
/// whose bytes it cannot affect. `rng.rs` is on both lists because both read
/// their randomness from it.
const SOURCES: &[&str] = &[include_str!("bench.rs"), include_str!("rng.rs")];

/// FNV-1a over `SOURCES`, on the same argument as
/// [`crate::generator_fingerprint`]: the only adversary is a forgetful edit.
pub fn bench_fingerprint() -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in SOURCES {
        for b in s.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

// ---------------------------------------------------------------------------
// Content
// ---------------------------------------------------------------------------

/// The distinct text a [`mix`] file is assembled from, in bytes.
///
/// Sized against the 8 MiB dictionary every bench fixture declares: comfortably
/// inside it, so the encoder finds matches at distances spread across the whole
/// window rather than all of them a few kilobytes back. A pool small enough to
/// sit in a few pages would compress by a factor nothing real reaches — and the
/// ratio would then stop depending on the block size at all, which sounds like a
/// convenience and is actually the signal the block-size axis is measuring being
/// designed away.
const POOL_BYTES: usize = 1 << 21;

/// One paragraph's length, in bytes. The pool holds [`POOL_BYTES`] of them.
const PARAGRAPH: usize = 2048;

/// The alternation period: each cycle emits `noise_permille` parts noise and
/// the rest text, so the two are interleaved at a scale LZMA2 sees both of.
const CYCLE: usize = 8192;

/// Synthesize `len` bytes whose compression ratio is a declared parameter.
///
/// `noise_permille` is that parameter, expressed as the share of the output
/// drawn from an incompressible stream; the rest is paragraphs drawn at random
/// from a fixed pool, which is what gives the file long-range redundancy an
/// 8 MiB dictionary can find. The two components are additive in compressed
/// size, so the ratio is a smooth, monotone function of the knob: over 24 MiB
/// blocks it runs from 55x at zero, through 19.5x at 33, to 3.0x at 310.
///
/// **The ratio is not a function of `noise_permille` alone.** A block starts
/// with an empty dictionary, so the same content reaches 6.4x in 1 MiB blocks
/// and 24.1x in 128 MiB ones. That is why the target is declared and checked
/// per fixture rather than derived from the knob, and it is the effect the
/// block-size axis is measuring — see the module docs.
///
/// A pure function of its three arguments, like everything else in this crate.
pub fn mix(seed: u64, len: usize, noise_permille: u32) -> Vec<u8> {
    assert!(noise_permille <= 1000);
    let pool = paragraph_pool(seed);
    let mut rng = Pcg32::new(seed ^ 0x6265_6e63_685f_6d78);
    let mut out = Vec::with_capacity(len);
    let noise_len = CYCLE * noise_permille as usize / 1000;
    while out.len() < len {
        for _ in 0..noise_len {
            if out.len() >= len {
                break;
            }
            out.push((rng.next_u32() >> 24) as u8);
        }
        let target = (out.len() + (CYCLE - noise_len)).min(len);
        while out.len() < target {
            let p = &pool[rng.below(pool.len() as u32) as usize];
            let take = p.len().min(target - out.len());
            out.extend_from_slice(&p[..take]);
        }
    }
    out.truncate(len);
    out
}

/// The pool [`mix`] draws its text from: [`POOL_BYTES`] of prose in
/// [`PARAGRAPH`]-byte pieces, assembled from [`WORDS`].
///
/// Built from its own generator rather than from `mix`'s, so that one seed gives
/// one pool whatever the noise fraction — which is what lets the content axis's
/// two arms be drawn from the same text while differing in their knob setting.
fn paragraph_pool(seed: u64) -> Vec<Vec<u8>> {
    let mut rng = Pcg32::new(seed);
    let mut pool = Vec::with_capacity(POOL_BYTES / PARAGRAPH);
    for _ in 0..POOL_BYTES / PARAGRAPH {
        let mut p = Vec::with_capacity(PARAGRAPH + 16);
        let mut since_newline = 0usize;
        while p.len() < PARAGRAPH {
            let w = WORDS[rng.below(WORDS.len() as u32) as usize];
            p.extend_from_slice(w.as_bytes());
            since_newline += w.len() + 1;
            if since_newline > 60 {
                p.push(b'\n');
                since_newline = 0;
            } else {
                p.push(b' ');
            }
        }
        p.truncate(PARAGRAPH);
        pool.push(p);
    }
    pool
}

// ---------------------------------------------------------------------------
// The fixtures
// ---------------------------------------------------------------------------

/// Every bench fixture's uncompressed size.
///
/// One size for all of them, so that a ratio between two arms is never also a
/// ratio between two workloads. The corpus is sized in the hundreds of MiB
/// against a 16 GiB `/dev/shm`, and only the compressed files are staged — the
/// uncompressed bytes exist inside `xz` and inside the bench, never on disk, so
/// the whole staged corpus is about 190 MB.
pub const BENCH_UNCOMPRESSED: usize = 256 << 20;

/// The dictionary every bench fixture declares.
///
/// 8 MiB, which is what `xz`'s own default preset sets and what the corpus that
/// motivated this crate carries. It is also the parameter the decoder-reuse
/// figure is about (`docs/design/measurements.md`, `xzseek-decoder-reuse`): a
/// decoder rebuilt per block zeroes one of these every time.
///
/// **It is the block-size axis's stated hold, not an inherited default.** Both
/// koji files carry an 8 MiB dictionary across a 5.3x difference in block size,
/// because `xz`'s preset sets the dictionary and `--block-size` is chosen
/// separately — so a producer varying one does not normally vary the other.
/// Scaling it with the block size would put a second varying parameter on an
/// axis whose whole discipline is one, and would widen the ratio spread rather
/// than remove it.
pub const BENCH_DICT: &str = "8MiB";

/// The seed every bench fixture is built from.
///
/// One seed, so the paragraph pool is shared across the whole corpus and two
/// fixtures never differ by more than their declared parameters.
pub const BENCH_SEED: u64 = 101;

/// One bench fixture.
pub struct BenchFixture {
    /// File name inside the staging directory.
    pub name: &'static str,
    /// The axis this file sits on, and where on it.
    pub exercises: &'static str,
    /// `xz --block-size=` argument.
    pub block_size: &'static str,
    /// `xz --check=` argument.
    pub check: &'static str,
    /// [`mix`]'s knob: the share of the input drawn from an incompressible
    /// stream, in parts per thousand.
    pub noise_permille: u32,
    /// The compression ratio this file is declared to have, and the claim
    /// [`build_bench_into`] refuses to write a file that misses.
    pub target_ratio: f64,
}

/// How far a built fixture may sit from its declared ratio before the build
/// fails.
///
/// Generation is exactly deterministic, so on one `xz` version the achieved
/// ratio is a constant and any tolerance at all would do. The band is here for
/// the case that actually happens: a new XZ Utils release, or an edited recipe,
/// moving the ratio a little. Wide enough not to fire on either, narrow enough
/// that a fixture drifting from 19.5x to 12x fails the build rather than
/// becoming a figure about a shape nobody declared.
pub const RATIO_TOLERANCE: f64 = 0.10;

/// The bench corpus: eight files on two axes through one hub. The module docs
/// say what each axis holds still and why.
pub const BENCH_FIXTURES: &[BenchFixture] = &[
    BenchFixture {
        name: "ratio-3.xz",
        exercises: "content axis, low end — the ratio `synth` is bounded at",
        block_size: "24MiB",
        check: "crc64",
        noise_permille: 310,
        target_ratio: 3.0,
    },
    BenchFixture {
        name: "ratio-19.xz",
        exercises: "the hub: koji's shape — 24 MiB blocks, 8 MiB dictionary, CRC64",
        block_size: "24MiB",
        check: "crc64",
        noise_permille: 33,
        target_ratio: 19.5,
    },
    BenchFixture {
        name: "check-none.xz",
        exercises: "check axis — the hub with no check to compute",
        block_size: "24MiB",
        check: "none",
        noise_permille: 33,
        target_ratio: 19.5,
    },
    BenchFixture {
        name: "check-crc32.xz",
        exercises: "check axis — CRC32",
        block_size: "24MiB",
        check: "crc32",
        noise_permille: 33,
        target_ratio: 19.5,
    },
    BenchFixture {
        name: "check-sha256.xz",
        exercises: "check axis — SHA-256, the one the safe implementation costs most on",
        block_size: "24MiB",
        check: "sha256",
        noise_permille: 33,
        target_ratio: 19.5,
    },
    BenchFixture {
        name: "blocks-1MiB.xz",
        exercises: "block-size axis, small end — where a positioned read's cost and the \
                    seek table's cost cross",
        block_size: "1MiB",
        check: "crc64",
        noise_permille: 33,
        target_ratio: 6.4,
    },
    BenchFixture {
        name: "blocks-8MiB.xz",
        exercises: "block-size axis — a block the size of the dictionary",
        block_size: "8MiB",
        check: "crc64",
        noise_permille: 33,
        target_ratio: 13.5,
    },
    BenchFixture {
        name: "blocks-128MiB.xz",
        exercises: "block-size axis, large end — the recompressed koji file's block size",
        block_size: "128MiB",
        check: "crc64",
        noise_permille: 33,
        target_ratio: 24.1,
    },
];

/// What one built fixture turned out to be.
pub struct BenchReport {
    pub name: &'static str,
    pub compressed: u64,
    pub uncompressed: u64,
    pub blocks: u64,
    pub achieved_ratio: f64,
    pub target_ratio: f64,
}

// ---------------------------------------------------------------------------
// Building
// ---------------------------------------------------------------------------

/// The staging directory, from `dir` if given and from `XZ_SEEK_BENCH_DIR`
/// otherwise.
///
/// **No default is compiled in.** The staging area is a tmpfs path, which is a
/// fact about one machine. A default here would be that fact hardcoded into a crate that is
/// otherwise machine-independent, and it would silently stage a corpus onto
/// whatever a different machine happened to have at that path.
pub fn staging_dir(dir: Option<&str>) -> io::Result<PathBuf> {
    if let Some(d) = dir {
        return Ok(PathBuf::from(d));
    }
    match std::env::var("XZ_SEEK_BENCH_DIR") {
        Ok(d) if !d.is_empty() => Ok(PathBuf::from(d)),
        _ => Err(io::Error::other(
            "no staging directory: pass one as an argument or set XZ_SEEK_BENCH_DIR \
             (CLAUDE.local.md names this machine's tmpfs path)",
        )),
    }
}

/// Build the bench corpus into `dir` if it is absent or stale.
///
/// Idempotent on the same terms as [`crate::ensure_corpus`]: a stamp over this
/// module's source and the system `xz`, written last, with every file renamed
/// into place. Returns `None` when the corpus was already current — the
/// per-fixture report is what a build produces, and a no-op produces none.
pub fn ensure_bench(dir: &Path) -> io::Result<Option<Vec<BenchReport>>> {
    let stamp = bench_stamp()?;
    if is_current(dir, &stamp) {
        return Ok(None);
    }
    fs::create_dir_all(dir)?;
    let reports = build_bench_into(dir)?;
    crate::write_atomic(dir, ".stamp", stamp.as_bytes())?;
    Ok(Some(reports))
}

fn is_current(dir: &Path, stamp: &str) -> bool {
    match fs::read_to_string(dir.join(".stamp")) {
        Ok(found) if found == stamp => {}
        _ => return false,
    }
    BENCH_FIXTURES.iter().all(|f| dir.join(f.name).exists())
}

fn bench_stamp() -> io::Result<String> {
    let out = Command::new("xz").arg("--version").output()?;
    if !out.status.success() {
        return Err(io::Error::other("`xz --version` failed"));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next().unwrap_or("").trim();
    Ok(format!("fixtures-gen bench {:016x}\n{first}\n", bench_fingerprint()))
}

/// Write every bench fixture into `dir`, unconditionally and with no stamp.
///
/// Fails on the first fixture whose achieved ratio is outside
/// [`RATIO_TOLERANCE`] of its declared one, before that file is renamed into
/// place — so a corpus that exists is one whose declarations hold.
pub fn build_bench_into(dir: &Path) -> io::Result<Vec<BenchReport>> {
    let mut reports = Vec::with_capacity(BENCH_FIXTURES.len());
    for f in BENCH_FIXTURES {
        let input = mix(BENCH_SEED, BENCH_UNCOMPRESSED, f.noise_permille);
        let bytes = compress(dir, f, &input)?;
        let achieved = input.len() as f64 / bytes.len() as f64;
        let drift = (achieved - f.target_ratio).abs() / f.target_ratio;
        if drift > RATIO_TOLERANCE {
            return Err(io::Error::other(format!(
                "{}: declared {:.1}x, built {:.2}x — {:.1}% off, outside the {:.0}% band. \
                 Re-calibrate `noise_permille`, or the declaration describes a shape this \
                 corpus does not have.",
                f.name,
                f.target_ratio,
                achieved,
                drift * 100.0,
                RATIO_TOLERANCE * 100.0,
            )));
        }
        crate::write_atomic(dir, f.name, &bytes)?;
        reports.push(BenchReport {
            name: f.name,
            compressed: bytes.len() as u64,
            uncompressed: input.len() as u64,
            blocks: block_count(&dir.join(f.name))?,
            achieved_ratio: achieved,
            target_ratio: f.target_ratio,
        });
    }
    Ok(reports)
}

/// Compress one fixture's input.
///
/// `-T4` rather than `-T1`, on XZ6: given an explicit `--block-size` the
/// threaded encoder's output is a function of the options and not of how the
/// threads were scheduled, so the corpus stays reproducible while taking a
/// quarter of the time. It is also what wrote the recompressed koji file this
/// corpus's large-block arm imitates, so the block headers carry declared sizes
/// exactly as that file's do.
fn compress(dir: &Path, f: &BenchFixture, input: &[u8]) -> io::Result<Vec<u8>> {
    // xz: XZ4 — `-T4` declares both sizes in every block header, as a threaded
    // producer's file has them.
    // xz: XZ6 — given an explicit `--block-size`, `-T4`'s output is deterministic.
    let filters = format!("--lzma2=preset=6,dict={BENCH_DICT}");
    let block = format!("--block-size={}", f.block_size);
    let check = format!("--check={}", f.check);
    crate::xz(dir, &["-T4", &filters, &block, &check], input)
}

/// The number of blocks `xz` says the file holds.
///
/// Read from the oracle rather than divided out of the block size, because the
/// shape is what every figure is taken over and a `--block-size` the encoder
/// declined to honour would otherwise be invisible.
fn block_count(path: &Path) -> io::Result<u64> {
    let out = Command::new("xz").args(["--list", "--robot"]).arg(path).output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "`xz --list --robot {}` failed: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    // The `totals` line is streams, blocks, compressed, uncompressed, … in `xz`'s
    // robot listing.
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut cols = line.split('\t');
        if cols.next() == Some("totals") {
            return cols
                .nth(1)
                .and_then(|b| b.parse().ok())
                .ok_or_else(|| io::Error::other("`xz --list --robot` totals line has no blocks"));
        }
    }
    Err(io::Error::other("`xz --list --robot` printed no totals line"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The property the whole apparatus rests on, asserted where it is cheap:
    /// content is a pure function of its arguments, so a figure taken today and
    /// one taken next year are taken over the same bytes.
    #[test]
    fn mix_is_a_pure_function_of_its_arguments() {
        assert_eq!(mix(3, 40_000, 100), mix(3, 40_000, 100));
        assert_ne!(mix(3, 40_000, 100), mix(4, 40_000, 100));
        assert_ne!(mix(3, 40_000, 100), mix(3, 40_000, 200));
    }

    /// The knob moves in the direction it claims to. Nothing short of running
    /// `xz` can check the ratio itself, and that belongs in the build rather
    /// than in the standing gate — but a knob wired backwards is visible in the
    /// bytes, and that check costs a millisecond.
    #[test]
    fn more_noise_means_more_distinct_bytes() {
        let distinct = |permille| {
            let mut seen = [false; 256];
            for b in mix(5, 200_000, permille) {
                seen[b as usize] = true;
            }
            seen.iter().filter(|s| **s).count()
        };
        assert!(distinct(0) < distinct(310));
    }

    /// Every fixture is addressable and no name repeats — the staging directory
    /// is flat, so a duplicate would be one file silently standing in for two.
    #[test]
    fn bench_fixture_names_are_distinct() {
        let mut names: Vec<&str> = BENCH_FIXTURES.iter().map(|f| f.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before);
    }

    /// Every arm varies exactly one parameter against the hub, which is the
    /// property the module docs claim and the table can silently lose to an
    /// edit. It is also what the block-size axis buys by letting its ratio
    /// move: content identity is checkable here, and equal decode cost per byte
    /// would not have been.
    #[test]
    fn each_axis_varies_one_parameter_against_the_hub() {
        let hub = BENCH_FIXTURES
            .iter()
            .find(|f| f.name == "ratio-19.xz")
            .expect("the hub is in the table");
        for f in BENCH_FIXTURES {
            let differs = usize::from(f.block_size != hub.block_size)
                + usize::from(f.check != hub.check)
                + usize::from(f.noise_permille != hub.noise_permille);
            assert!(differs <= 1, "{} differs from the hub in {differs} parameters", f.name);
        }
    }

    /// The block-size axis reaches below the 8 MiB dictionary.
    ///
    /// A positioned read's cost and the seek table's (`docs/status/deficiencies.md`,
    /// KD208) are the two halves of one `--block-size` decision — smaller blocks
    /// make a positioned read cheaper and the seek table bigger, at 32 bytes a
    /// block — and they cross well below 8 MiB. An axis that
    /// stopped at the dictionary size would be silent exactly where the trade
    /// bites, and the arm is also the one most likely to break linearity, since
    /// the fixed per-block cost stops being negligible there.
    #[test]
    fn the_block_size_axis_reaches_below_the_dictionary() {
        assert!(BENCH_FIXTURES.iter().any(|f| f.block_size == "1MiB"));
        assert_eq!(BENCH_DICT, "8MiB");
    }

    /// Both ends of the content axis are declared, and the high end is the one
    /// The regime requires a shape near the 19-20x the koji corpus sits at, which
    /// `synth` cannot reach.
    #[test]
    fn the_content_axis_spans_synths_bound_to_kojis_ratio() {
        let ratios: Vec<f64> = BENCH_FIXTURES.iter().map(|f| f.target_ratio).collect();
        assert!(ratios.iter().any(|r| *r <= 3.5));
        assert!(ratios.iter().any(|r| (19.0..=20.0).contains(r)));
    }
}
