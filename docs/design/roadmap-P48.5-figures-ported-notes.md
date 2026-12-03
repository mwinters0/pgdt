# P48.5 — The figures ported: notes

Slice 48.5 of [`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md). The set 48.2 kept
([`roadmap-P48.2-record-harvest-notes.md`](roadmap-P48.2-record-harvest-notes.md), "The figures") is declared in
`scripts/measure.py` as three figures, each waiting in `measurement.figures.register.UNTAKEN` until a commit carries
its apparatus: `xzseek-backend` (D227), `xzseek-checks` (D269) and `xzseek-decoder-reuse` (D232, XZ19). Their
renderers are `measurement/figures/xzseek.py`; `--list` shows them, `--check` lists them as built and not taken.

## What 48.6 inherits

- **The readings are three commands**, each warm, five reps, every leg counted:
  `cd scripts && uv run measure.py --figure xzseek-backend`, then `--figure xzseek-checks`, then
  `--figure xzseek-decoder-reuse`. Taking one moves it from `UNTAKEN` into `FIGURES` and gives it a section in
  `measurements.md` whose heading begins with its `section` label. 48.7 lands first (the spec), since its cut moves the
  crate's source every figure depends on.
- **The instrument is `bench`'s `read-all`**, built in the release image by `image.ensure_xzseek_binary`, one leg a
  target dir under `alloc-builds/image/xzseek-<leg>` (`XZSEEK_BUILDS`: `both`, `pure`, `pure-fast`, `pure-reuse`, the
  last under `RUSTFLAGS=--cfg pgdt_xz_seek_decoder_reuse`), and asked before it is timed: a read of a few bytes under
  each backend it builds, its `checks:` and `decoder:` lines held to the leg (`xzseek_build_problem`), and every rep's
  report held to the same and to a whole read of its file. `bench` gained the `decoder:` line for this (D271), and
  `release.py build` a `--bin` (`Build.bin`), the harness having five binaries. All four legs were built and passed
  the interrogation on this tree, and two read a generated hub whole in a contained hand run; nothing was timed.
- **The inputs are the crate's bench corpus**, not a recipe here: `scripts/generate_xzseek_bench.py` runs
  `pgdt-xz-seek-fixtures bench` on the host into `xzseek-bench/` beside the input cache, kept, and copies one fixture
  out; `InputSpec.sources` folds the fixtures crate's source into the input stamp. The hub and the three other check
  arms are read; `ratio-3` and the block-size arms are built beside them and read by no figure, kept for a hand run
  of `read-at`.
- **The counts are the whole process's**, `count-instructions` as every counted figure here, so `bench`'s `perf`
  window is unused by the register (its module doc; STATUS, "Decisions worth another look").
- **Each figure takes its own legs.** `xzseek-checks`' CRC64 `check::safe` leg and `xzseek-decoder-reuse`'s per-block
  leg are one arm, which the archive measured once; they are two readings here, no `Shared` declared, so each figure
  stays re-takeable alone.

## Negative results

- **The reuse figure states a difference and its share of the read, not a per-block saving**: `read-all` reports no
  block count, and dividing by one the corpus recipe implies would be a restated constant.
- **The checks figure's per-byte cost is a cross-input subtraction**, each check's count less `none`'s under the same
  build, so the four files are one sweep and the three pairs are declared (`Figure.subtracts`).
