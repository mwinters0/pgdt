//! The byte-level differential sweep, and the report it produces.
//!
//! The property this crate exists to hold `pgdt-xz-seek` to is one sentence:
//!
//! > for every fixture and every `(offset, len)`, `read_at` returns exactly what
//! > `xz -dc | dd skip=offset count=len` returns.
//!
//! [`run`] is that sentence, executed. It returns a [`Report`] rather than
//! panicking, so the same code serves two callers: a `#[test]` in `pgdt-xz-seek` that
//! asserts it clean, and the `sweep` binary that prints it when a change has to
//! say which fixtures it was run over.
//!
//! # The five things the sweep is, beyond "a lot of pairs"
//!
//! * **The oracle is decoded once.** [`crate::oracle::plaintext_for`] holds a
//!   fixture's whole plaintext in memory and every pair is a comparison against a
//!   slice of it. Spawning the literal pipeline per pair re-decodes the file each
//!   time.
//! * **The literal pipeline is still run, on a handful of pairs per fixture.**
//!   [`pipeline_bytes`] is the exact command the property is stated in, and
//!   [`run`] checks it against the in-memory plaintext — so the shortcut above is
//!   pinned to the sentence rather than trusted.
//! * **Every pair set runs twice**: once against one long-lived reader in
//!   shuffled order, once against a fresh reader per pair. The first exercises
//!   the continuation arithmetic and the restart; the second cannot. A pair the
//!   long-lived reader alone gets wrong is a state bug, which is the failure mode
//!   a `&mut self` reader buys.
//! * **The smallest fixture is swept exhaustively**, so the property holds
//!   literally somewhere rather than only over a structured sample.
//! * **Every pair runs under every compiled backend**, each compared to `xz`'s
//!   bytes and never to the other backend's (`docs/design/decisions.md`,
//!   "D270"). The backends the run was to cover, and the check implementation
//!   every block check was computed by, are named in [`Report`]'s last line
//!   (`docs/design/decisions.md`, "D271").

use std::fmt;
use std::fs::File;
use std::path::Path;
use std::process::Command;

use pgdt_xz_seek::{Backend, Builder, SeekTable};

/// The fixture the exhaustive sweep runs over.
///
/// `pgdt-xz-seek-fixtures`'s own tests hold it to being the smallest intact non-empty fixture in
/// the corpus, which is what keeps the exhaustive sweep affordable.
pub const EXHAUSTIVE_FIXTURE: &str = "stream-padding.xz";

/// How many pairs per fixture also go through the literal `xz -dc | dd` pipeline.
const PIPELINE_PAIRS: usize = 8;

/// The fixtures the byte sweep runs over: every intact one but two, each named
/// here for its own reason.
///
/// `reserved-check.xz` is excluded because full verification refuses it by
/// design, which is a verification-state property rather than a byte property;
/// `tests/reader.rs` asserts it directly instead.
///
/// `bulk-blocks.xz` is excluded on cost. The differentials that iterate
/// `pgdt_xz_seek_fixtures::FIXTURES` — the block-level, piece and walk ones — do
/// run over it; those reading this list, as `tests/common`'s `intact` does,
/// inherit the exclusion — `docs/design/decisions.md`, "D273".
///
/// Read off the generator rather than listed here, so a fixture added to the
/// corpus is swept without anyone remembering to add it; an exclusion is a name
/// in this filter, so adding one is a decision someone has to write down.
pub fn swept_fixtures() -> impl Iterator<Item = &'static str> {
    pgdt_xz_seek_fixtures::FIXTURES
        .iter()
        .filter(|f| f.intact && f.name != "reserved-check.xz" && f.name != "bulk-blocks.xz")
        .map(|f| f.name)
}

/// The sweep's own seeded xorshift64, so the random pairs and the shuffle are
/// the same on every machine and a failure is reproducible — the property the
/// whole corpus rests on.
pub struct Rng(pub u64);

impl Rng {
    /// The next value in the stream. Never zero from a non-zero seed, which every
    /// seed here is; `Rng(0)` yields zero forever.
    ///
    /// Named `next` and deliberately not an `Iterator`: the point is a stable
    /// xorshift whose output is identical on every machine, and an iterator
    /// invites an adaptor that changes how many values a caller draws.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

/// What `read_at` must return: the plaintext at that range, clamped at the end
/// of the file.
pub fn expected(plaintext: &[u8], offset: u64, len: usize) -> &[u8] {
    let start = (offset as usize).min(plaintext.len());
    let end = start.saturating_add(len).min(plaintext.len());
    &plaintext[start..end]
}

/// The structured pairs for one fixture: block and stream boundaries at
/// `b-1, b, b+1` crossed with a spread of lengths, the offsets around EOF
/// including past the end, and a seeded random set with log-distributed
/// lengths.
pub fn structured_pairs(table: &SeekTable) -> Vec<(u64, usize)> {
    let size = table.uncompressed_size();
    let mut offsets = vec![0u64];
    for b in &table.blocks {
        for o in [b.uncompressed_offset, b.uncompressed_offset + b.uncompressed_size] {
            offsets.extend([o.saturating_sub(1), o, o + 1]);
        }
    }
    for s in &table.streams {
        let o = s.uncompressed_offset;
        offsets.extend([o.saturating_sub(1), o, o + 1]);
    }
    // Around and past the end: a read there returns zero, not an error.
    offsets.extend([size.saturating_sub(1), size, size + 1, size + 4096, u64::MAX / 2]);
    offsets.retain(|o| *o <= size + 4096);
    offsets.sort_unstable();
    offsets.dedup();

    let block = table.max_block_uncompressed().max(1) as usize;
    let lengths = [1, 2, block.saturating_sub(1).max(1), block, block + 1, 4096];

    let mut out = Vec::new();
    for &o in &offsets {
        for &l in &lengths {
            out.push((o, l));
        }
    }

    // A seeded random set, lengths log-distributed from 1 byte to 512 KiB.
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..200 {
        let offset = if size == 0 { 0 } else { rng.next() % (size + 1) };
        let bits = (rng.next() % 20) as u32;
        let len = (1usize << bits).max(1);
        out.push((offset, len));
    }
    out
}

/// Every `(offset, len)` a file of `size` uncompressed bytes has, with the
/// redundant ones inside it left out.
///
/// **Exhaustive here means every pair that can answer differently.** `read_at`
/// returns `min(len, size - offset)` bytes, so two lengths that both run past the
/// end of the file ask the same question, and so do two offsets that both start
/// past it. The set is therefore every offset in `0..=size` crossed with every
/// length in `0..=size - offset + 1` — the `+ 1` being the one length that
/// overruns — plus a handful of offsets beyond the end. Sweeping the full square
/// instead doubles the count and adds no case.
pub fn exhaustive_pairs(size: u64) -> Vec<(u64, usize)> {
    let size = size as usize;
    let mut out = Vec::with_capacity((size + 1) * (size + 2) / 2 + 8);
    for offset in 0..=size {
        for len in 0..=(size - offset + 1) {
            out.push((offset as u64, len));
        }
    }
    for offset in [size + 1, size + 2, size + 4096] {
        for len in [0, 1, size + 1] {
            out.push((offset as u64, len));
        }
    }
    out
}

/// The bytes the property's own command produces:
/// `xz -dc <path> | dd skip=<offset> count=<len>`.
///
/// **This is the literal pipeline, spawned as a shell pipeline**, because the
/// property is stated as one and a Rust re-implementation of it would be a
/// second thing to be right. It is slow — it re-decodes the whole file per call
/// — so [`run`] uses it on a handful of pairs per fixture and holds the
/// in-memory oracle to it.
///
/// `skip` and `count` are in **bytes**, which is what the property means and
/// what `iflag=skip_bytes,count_bytes` makes them; `dd`'s own default is
/// 512-byte blocks. The block size is then free, and `bs=1` is the wrong
/// choice: skipping to a megabyte offset through a pipe one byte at a time is
/// millions of syscalls, which turns a spot check into the slowest thing in the
/// harness.
///
/// **`iflag=fullblock` is not optional here, and its absence is silent.** `dd`
/// takes whatever one `read` returns as a block, and a pipe hands over whatever
/// the writer has managed so far — so without it a request for 65,536 bytes
/// comes back short, at a length that depends on how `xz` happened to be
/// scheduled. The failure looks like a differential mismatch rather than like a
/// misused tool.
///
/// The pipeline's exit status is deliberately not read: `xz` is killed by
/// `SIGPIPE` as soon as `dd` has its count, which is the normal end of this
/// command and not a failure. The bytes are the whole answer.
pub fn pipeline_bytes(path: &Path, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let script = format!(
        "xz -dc -- \"$1\" | dd iflag=fullblock,skip_bytes,count_bytes bs=65536 \
         skip={offset} count={len} 2>/dev/null"
    );
    let out = Command::new("sh").arg("-c").arg(script).arg("sh").arg(path).output()?;
    Ok(out.stdout)
}

/// One fixture's row of the report.
#[derive(Debug, Clone)]
pub struct FixtureReport {
    /// The fixture's file name.
    pub name: String,
    /// Streams in the file.
    pub streams: usize,
    /// Blocks in the file.
    pub blocks: usize,
    /// The check the streams declare, or `mixed` where they differ.
    pub check: String,
    /// The filter chain of the first block, in `xz`'s own decoder syntax.
    pub filters: String,
    /// `(offset, len)` pairs swept, a structured row's repeats counted again
    /// (an exhaustive row's are deduplicated). Each is run in both orders,
    /// under every backend in [`FixtureReport::backends`].
    pub pairs: usize,
    /// Pairs also checked against the literal `xz -dc | dd` pipeline, a
    /// zero-length one answered empty without spawning it. The pipeline is
    /// `xz`'s own and takes no backend.
    pub pipeline_pairs: usize,
    /// The backends this fixture's pairs ran under, in the order they ran.
    ///
    /// Empty where the row failed before any backend was reached — the oracle,
    /// the walk, or the size cross-check — which is a failure of the fixture and
    /// not of a backend.
    pub backends: Vec<Backend>,
    /// Whether the sweep was exhaustive over this fixture.
    pub exhaustive: bool,
    /// `None` where every pair agreed with `xz` under every backend. A failure a
    /// backend is responsible for names it.
    pub failure: Option<String>,
}

impl FixtureReport {
    /// Whether this fixture swept clean.
    pub fn is_clean(&self) -> bool {
        self.failure.is_none()
    }
}

/// The differential sweep's result over the whole corpus.
#[derive(Debug, Clone)]
pub struct Report {
    /// One row per fixture, in corpus order.
    pub fixtures: Vec<FixtureReport>,
    /// The backends the run was to cover, which is every backend this build
    /// compiled — [`crate::compiled_backends`].
    ///
    /// Held at the run's level rather than derived from the rows, so a run whose
    /// every row failed early still says what it was going to measure.
    pub backends: Vec<Backend>,
    /// The check implementation every block check was computed by,
    /// [`pgdt_xz_seek::check_implementation`]: `fast` or `safe`.
    ///
    /// A build chooses it by a feature's absence, so no command line records
    /// it, and a correct check under one says nothing of the other.
    pub checks: &'static str,
}

impl Report {
    /// Whether every fixture agreed with `xz` on every pair.
    pub fn is_clean(&self) -> bool {
        self.fixtures.iter().all(FixtureReport::is_clean)
    }

    /// The rows that did not.
    pub fn failures(&self) -> impl Iterator<Item = &FixtureReport> {
        self.fixtures.iter().filter(|f| !f.is_clean())
    }

    /// Pairs swept across the corpus, as each row counts them.
    pub fn pairs(&self) -> usize {
        self.fixtures.iter().map(|f| f.pairs).sum()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let width = self.fixtures.iter().map(|r| r.name.len()).max().unwrap_or(0).max(7);
        writeln!(
            f,
            "{:<width$}  {:>3} {:>5}  {:<8} {:>9}  {:<7}  result",
            "fixture", "str", "block", "check", "pairs", "sweep"
        )?;
        for r in &self.fixtures {
            writeln!(
                f,
                "{:<width$}  {:>3} {:>5}  {:<8} {:>9}  {:<7}  {}",
                r.name,
                r.streams,
                r.blocks,
                r.check,
                r.pairs,
                if r.exhaustive { "exhaust" } else { "struct" },
                match &r.failure {
                    None => format!("ok ({} through the pipeline)", r.pipeline_pairs),
                    Some(why) => format!("FAILED: {why}"),
                }
            )?;
            writeln!(f, "{:<width$}  {}", "", r.filters)?;
        }
        writeln!(
            f,
            "\n{} fixtures, {} pairs, each run in two orders under {} with the {} checks — {}",
            self.fixtures.len(),
            self.pairs(),
            join(&self.backends),
            self.checks,
            if self.is_clean() {
                "clean".to_string()
            } else {
                format!("{} FAILED", self.failures().count())
            }
        )
    }
}

/// The backends, for the report's last line: `liblzma`, or `liblzma and
/// xz4rust`.
///
/// The line is the one a run is quoted by (`docs/design/decisions.md`, "D271"),
/// so it names the backends in words rather than printing a count — a count
/// reads the same whichever backend was left out.
fn join(backends: &[Backend]) -> String {
    match backends {
        [] => "no backend".to_owned(),
        [one] => one.to_string(),
        [rest @ .., last] => format!(
            "{} and {last}",
            rest.iter().map(Backend::to_string).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// Sweep the whole corpus and report.
///
/// Builds the corpus on first use, so this needs no separate step. Every failure
/// is captured into its row rather than panicking: a report naming three broken
/// fixtures is worth more than an assertion naming the first.
pub fn run() -> std::io::Result<Report> {
    run_watching(&mut |_| {})
}

/// The same sweep, calling `observer` as each fixture's row lands.
///
/// The sweep is minutes of work, so the binary that prints it prints rows as
/// they finish rather than after the last one. A `#[test]` wants only the
/// verdict and uses [`run`].
pub fn run_watching(observer: &mut dyn FnMut(&FixtureReport)) -> std::io::Result<Report> {
    let dir = pgdt_xz_seek_fixtures::ensure_corpus()?;
    let backends = crate::compiled_backends();
    let mut fixtures = Vec::new();
    for name in swept_fixtures() {
        let row = sweep_one(&dir.join(name), name, &backends);
        observer(&row);
        fixtures.push(row);
    }
    Ok(Report { fixtures, backends, checks: pgdt_xz_seek::check_implementation() })
}

fn sweep_one(path: &Path, name: &str, backends: &[Backend]) -> FixtureReport {
    let mut row = FixtureReport {
        name: name.to_owned(),
        streams: 0,
        blocks: 0,
        check: String::new(),
        filters: String::new(),
        pairs: 0,
        pipeline_pairs: 0,
        backends: Vec::new(),
        exhaustive: name == EXHAUSTIVE_FIXTURE,
        failure: None,
    };
    match shape_and_sweep(path, &mut row, backends) {
        Ok(()) => {}
        Err(why) => row.failure = Some(why),
    }
    row
}

/// The body of one fixture's sweep, with every failure as an `Err(String)` so
/// the row carries it.
fn shape_and_sweep(
    path: &Path,
    row: &mut FixtureReport,
    backends: &[Backend],
) -> Result<(), String> {
    let plaintext = crate::oracle::plaintext_for(path).map_err(|e| format!("the oracle: {e}"))?;
    let table = pgdt_xz_seek::walk(&open(path)?).map_err(|e| format!("the walk: {e}"))?;

    row.streams = table.stream_count();
    row.blocks = table.block_count();
    row.check = shape_check(&table);
    row.filters = crate::oracle::block_headers_for(path)
        .map_err(|e| format!("the header oracle: {e}"))?
        .first()
        .map(|h| h.filters.clone())
        .unwrap_or_else(|| "(no blocks)".to_owned());

    if plaintext.len() as u64 != table.uncompressed_size() {
        return Err(format!(
            "the walk says {} uncompressed bytes, xz -dc produced {}",
            table.uncompressed_size(),
            plaintext.len()
        ));
    }

    let mut pairs = structured_pairs(&table);
    if row.exhaustive {
        pairs.extend(exhaustive_pairs(table.uncompressed_size()));
        pairs.sort_unstable();
        pairs.dedup();
    }
    row.pairs = pairs.len();

    // Every backend against `xz`, and none against another backend: the row
    // records each one only once it has swept clean, so a partial `backends`
    // beside a failure says which arm the run reached.
    for &backend in backends {
        two_orders(path, backend, &plaintext, &pairs)?;
        row.backends.push(backend);
    }
    row.pipeline_pairs = literal_pipeline(path, &plaintext, &pairs)?;
    Ok(())
}

/// Both orders under one backend, compared against the oracle *and* against
/// each other.
///
/// The shuffled long-lived reader is where continuation and restart happen; the
/// fresh reader per pair starts from nothing every time. The long-lived reader is
/// held to `xz`'s bytes and each fresh one to the long-lived one's, so both
/// answer to the oracle, and a state bug fails the first comparison.
///
/// **Both readers are the same backend, and every message names it.** The two
/// orders are a claim about one decoder's state, so crossing the backends here
/// would compare two things at once; and a failure that does not say which arm
/// produced it sends the next session to the wrong file.
fn two_orders(
    path: &Path,
    backend: Backend,
    plaintext: &[u8],
    pairs: &[(u64, usize)],
) -> Result<(), String> {
    let mut shuffled = pairs.to_vec();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for i in (1..shuffled.len()).rev() {
        shuffled.swap(i, (rng.next() % (i as u64 + 1)) as usize);
    }

    let opener = Builder::new().backend(backend);
    let mut live =
        opener.open(open(path)?).map_err(|e| format!("under {backend}, opening: {e}"))?;
    let mut buf = Vec::new();
    let mut fresh_buf = Vec::new();
    for &(offset, len) in &shuffled {
        buf.clear();
        buf.resize(len, 0);
        let n = live
            .read_at(offset, &mut buf)
            .map_err(|e| format!("under {backend} at {offset}+{len}, long-lived reader: {e}"))?;
        let want = expected(plaintext, offset, len);
        if n != want.len() || buf[..n] != *want {
            return Err(format!(
                "under {backend} at {offset}+{len}: the long-lived reader returned \
                 {n} bytes, xz -dc says {}",
                want.len()
            ));
        }

        let mut once =
            opener.open(open(path)?).map_err(|e| format!("under {backend}, opening: {e}"))?;
        fresh_buf.clear();
        fresh_buf.resize(len, 0);
        let m = once
            .read_at(offset, &mut fresh_buf)
            .map_err(|e| format!("under {backend} at {offset}+{len}, fresh reader: {e}"))?;
        if m != n || fresh_buf[..m] != buf[..n] {
            return Err(format!(
                "under {backend} at {offset}+{len}: a fresh reader returned {m} bytes \
                 and the long-lived one, which matched `xz`, {n}, so a fresh reader's cold read is wrong"
            ));
        }
    }
    Ok(())
}

/// A handful of pairs through the exact command the property is stated in.
fn literal_pipeline(
    path: &Path,
    plaintext: &[u8],
    pairs: &[(u64, usize)],
) -> Result<usize, String> {
    let mut run = 0usize;
    let stride = pairs.len().div_ceil(PIPELINE_PAIRS).max(1);
    for &(offset, len) in pairs.iter().step_by(stride).take(PIPELINE_PAIRS) {
        // The pairs that matter here are the boundary ones, so a long read is
        // clamped to 64 KiB, one of the pipeline's `dd` blocks.
        let len = len.min(64 * 1024);
        let got = pipeline_bytes(path, offset, len)
            .map_err(|e| format!("the pipeline at {offset}+{len}: {e}"))?;
        let want = expected(plaintext, offset, len);
        if got != want {
            return Err(format!(
                "at {offset}+{len}: `xz -dc | dd` returned {} bytes, the in-memory \
                 oracle {} — the shortcut and the literal command disagree",
                got.len(),
                want.len()
            ));
        }
        run += 1;
    }
    Ok(run)
}

fn open(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The check the file's streams declare, or `mixed` where they differ.
fn shape_check(table: &SeekTable) -> String {
    let mut names: Vec<String> = table.streams.iter().map(|s| format!("{:?}", s.check)).collect();
    names.dedup();
    match names.len() {
        0 => "-".to_owned(),
        1 => names.remove(0),
        _ => "mixed".to_owned(),
    }
}
