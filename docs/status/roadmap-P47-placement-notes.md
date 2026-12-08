# P47 notes — a chunk scanned where it was read

What the phase leaves the phases after it, and what it tried and refused. The spec is
[`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md); the mechanism's decisions are
[`../design/decisions.md`](../design/decisions.md), "D280" and "D281", and why work runs on the threads it does is
[`../design/threading.md`](../design/threading.md). The per-slice notes went at the wrap and git holds them at
`e4e4b575`. The gate closed `KD207` (`47.3`); the phase owned no other `(b)` entry.

## What a later phase inherits

### Whoever adds a reader

- **No reader reads a chunk on the runtime** but from a source declining the synchronous read (D280). A reader holds a
  `ReaderThread` (`pgdt_io::internal`) for its life and reads through `ChunkedScanner::read_on`, `read_here` and
  `draw_here`, or `ChunkedRunPiece`'s; the scanner's old read on the runtime is deleted, and the deletion compiling is
  what proved no loop was left on it (D281).
- **A job is an owned `'static` closure**, so a loop's state is one value carried to the thread with each job and
  back (`forward.rs`'s `Serial`, `replay.rs`'s `Replaying`, `backfill.rs`'s `Rows`), its `Holder` inside it; a
  callback borrowing its caller cannot go (D27), so `scan` takes owned state.
- **What still costs a job of its own**: a reader's first read, a read after an await that ends no chunk, a draw's
  re-read after a wait, a run piece's held bytes, and every chunk of a source declining its synchronous read. The
  preamble scan and the eager fixture pass draw nothing and send one job a chunk.
- **A reader dropped mid-job returns its draw when that job ends**, its holder on the kept thread: one chunk's scan
  later at most. A cancel is read before each chunk's draw in the job, so an interrupted pass banks what it did.
- **A test polling a reader by hand** sees `Pending` while a job runs, which says nothing of the ledger: it polls
  through `settled_poll` and waits jobs out by `jobs_in_flight`; `counting_jobs` counts a future's jobs, and
  `waiting_ledger` and `waits_behind` make a draw wait behind an earlier line (all `test-support`). Each reader's `…_on_one_thread` and
  `…_ends_on_a_draw_that_waits` tests are the pattern a new reader's copy.
- **Reads off the ledger stay on the runtime**: a segment's first-row search, a run's checkpoint head, the preamble's
  comment recount and `attach_text` read no `ChunkedScanner` chunk.

### P18

- **Its inbox carries what it inherits**: a streamed zstd pass gives the synchronous read, or its readers cross
  ([`../design/roadmap-P18-zstd-inbox.md`](../design/roadmap-P18-zstd-inbox.md), "The source over an open extent is
  gzip's alone, and sits outside `Codec`").

### Whoever reads a placement

- **`--placement-recipe` and the instrument's tests run by hand**: `mise run check` lints the `introspect` build and
  does not test it (`cargo nextest run -p pgdt-core --features introspect placement`, `-p pgdt-mapping --features
  introspect --test placement`). An `introspect` build's events take a process-wide lock, so a pass rate off it is an
  attribution and never set beside a figure's wall.
- **One event a chunk scanned**, a carry's re-fed rest a second; a chunk names the latest write whose region holds its
  first byte, so about half an `.xz` input's `rows` chunks name another piece's decode of a block the two share (D15),
  which no reader row changes.
- **What crosses on the fix's build is a thread moving between its read and its scan**, never a hand-off; `sql`'s
  replay moves most, among DataFusion's workers. The pool's reuse, `threading.md`'s neighbour (g), is the larger share
  of what is left.
- **A kept thread's fresh heap puts a reader's first objects at page starts**, mimalloc's per-thread heaps crowding
  five L1 sets. It cost the strict `INSERT` re-read no cycles; a cell slower on an L1-bound reader is where it would
  show, read by `sets.py` over an IBS recording (`runs/p47.19-misses-20261206/`).

### Whoever sits a two-build comparison

- **`--baseline`, `--separation`, `--count-cells` and `--aligned` are the apparatus's** (`measurements.md`, "The
  apparatus"). `--count-cells` and `--aligned` have never run on a real sitting: no gate cell separated slower.
- **Only the tree's arm is checked as a figure checks its own**, and tabled: answer digests, readers, windows,
  `held_to` and each figure's own problems read the recorded arm alone, every run's record keeping both arms' counts,
  windows and widths for a hand read.
- **A baseline is a fresh checkout's build**: about ten minutes warm, its target dir `alloc-builds/image/baseline` and
  its binary `runs/pgdt-baseline`, overwritten by the next sitting.
- **Only `backfill-reread` and `held-unit-join` declare the kept thread and its ledger** (`declaration.KEPT`), outside
  `READ`; in this phase's sittings `backfill-reread`'s `raw.json` `resolved_jobs` and `resolved_budget` are the
  untimed builder's, a later sitting's none (`M356`).

## Open past the phase

- **`M357`**: the tree's join over `insert_held` reads slower past width 2, each held line's draw contending for the
  ledger's lock across pieces, D173's first "Reopens" (STATUS, "Decisions worth another look").
- **Unattributed, no decision waiting**: what the strict `INSERT` check spends beyond the `COPY` block's (about ten
  times at one worker); `user` falling by three-quarters over `insert_held` at `--jobs 1` where the count falls a third,
  caches refilled after each wake a candidate; a climbing step's first window reading slow on a `COPY` block with its
  chunks hardly crossing, which the climb sets aside (D202); two cores across two L3s reading slower than two in one at
  a stated two with their chunks hardly crossing; the zlib-ng level 1 file reading faster than its published figure.

## Negative results

- **Three accounts of the strict `INSERT` re-read's excess were refuted**: more work (the count pair rose 0.011%),
  where the thread runs (pinned to one CPU, the excess stayed), and code layout in the front end. Its cycles left with
  `47.18`, not by that row's second job a chunk; its L1 misses stayed and cost nothing.
- **`L1-dcache-load-misses` is no cost by its size**: two builds at one count differ by 3–4 G cycles, and two six
  times apart read alike. A miss excess is attributed by a build removing it and the cycles following.
- **Reading 3 did not read**: two arms of one configuration an hour apart in one sitting were disjoint, so overlapping
  three-rep ranges cannot tell a configuration from drift. The kernel's aggregation is an experiment's arm alone.
- **No odd rep count balances a cell**, only the sitting: the arm offset alternates which leg carries the surplus rep.
- **The draw in a module of its own, and the first pass's shared body in a child module, each made a module cycle**,
  so the draw stays in `scan/chunked.rs` and the body in `first_pass.rs`.
- **Instruments on this machine**: `perf stat` counts no switch or migration under `perf_event_paranoid` 2 (read
  `/proc`'s); a flat `perf diff` of two fat-LTO builds compares symbols, not code; IBS's `--user-regs=sp` reads the
  kernel's stack pointer under `swfilt`; `contained.py` mounts the host's `/usr/bin` over the image's when a command
  names a path under `/bin`, so name `perf`, never `/bin/perf`.

## Where the readings are

Every one under `runs/`, each directory's script stating what it reads and what would falsify it:

- `47.2`: `placement-ffc0654f/`, `p47.2-readings/` (the fused prototype's patch and `analysis.txt`), and the gate's
  figures before the fix, `measure-20261204T073807/` and `measure-20261204T173346/`.
- The A/As: `measure-20261205T035912/` (every gate figure), `measure-20261206T034303/`, `measure-20261206T052513/` and
  `measure-20261206T234252/`, none separating a cell.
- The gate: stopped at `p47.3-gate-20261206-0615/` and `p47.3-retake-20261206-1045/`, passed at
  `measure-20261207T125453/` (169 cells, none slower), read through the instrument in `placement-4a3bb61e/` and
  `p47.3-placement-4a3bb61e/`.
- The attributions: `count-span-p47.17-20261206-1706/`, `p47.19-misses-20261206/`, `p47.22-readings-20261207/`; each
  reader row's placement run, `p47.7-placement/` to `p47.14-placement/`.
