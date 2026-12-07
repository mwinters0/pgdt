# P47.22 — a held unit's lines joined without a round each: notes

What `47.3` sat again inherits from every drawing reader's job running on
across each chunk boundary whose draw waits on nothing
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"Slices"; [`../design/decisions.md`](../design/decisions.md), "D281", whose
body this row amends). Why the row is shaped so is
[`history/2026-12-07.md`](history/2026-12-07.md), "Grilling `47.22`: a held
unit's lines joined without a round each". Its two readings are "The
readings": the pair falls on every row, and both cells separate faster.

## What landed

- **A draw owns what it waits under** (`pgdt-io`'s `ledger.rs`):
  `Holder::begin` makes a `Draw`, a future whose wait holds its ledger by
  `Arc`, and `Holder::settle` takes its answer into the holder;
  `Holder::draw` is the two around one await, unchanged for its callers. A
  draw found pending in a reader's job is the same future the runtime polls
  on, its line waiting under its key from its first poll.
- **`draw_here`** (`pgdt-dump`'s `chunked.rs`) is what `draw_absorbed` does
  up to its first poll, in the job: the reader stands where it reads, and
  the draw is polled once under a no-op waker. Met — held, or nothing to
  draw — the job absorbs the chunk and scans on (`Here::Met`). Otherwise the
  job ends (`Here::Ends`) with the draw it began, pending (`Begun::Waits`) or
  answered a give-up or a refusal (`Begun::Answered`), or none where the
  reader was asked to park, and `draw_absorbed` on the runtime takes it up
  through `Drawing::begun`, standing nowhere again. `ChunkedScanner::draw_here`
  and `ChunkedRunPiece::draw_here` wrap it over the chunk `read_here` read,
  the scanner holding the begun draw for `draw_on`.
- **Every drawing loop's scan job runs on**: the serial loop
  (`Serial::scan_on`), only where the file's end is known; a `COPY` piece
  (`Piece::scan_on`), its cursor — its scans, its entry, where it reads and
  whether it is done — moved into `Piece` so its job can advance it; a run
  piece, worker or read alone (`interior/run.rs`'s `scan_on`); both
  back-fills (`Rows::scan_on`, `Rereading::scan_on`); and a replay's
  sub-stream (`Replaying::scan_on`), from what `after_chunk` settles. The
  serial loop and the back-fills read their token before each chunk's draw
  in the job.

## What `47.3` sat again inherits

- **A stretch whose draws wait on nothing is one job.** Under no limit, a
  piece or a back-fill on a local source sends two jobs whatever its chunk
  count, the first read's and the stretch's, where `47.18` sent one a chunk;
  the serial loop one a stretch between the events it awaits; a replay one a
  batch it emits, beside the segment's first read and its end.
- **What still costs a job of its own** is what `47.18`'s notes list but a
  chunk whose draw waits on nothing: a reader's first read, a read after an
  await that ends no chunk, a draw's re-read after a wait, a run piece's held
  bytes, and every chunk of a source declining its read. **The preamble scan
  and the eager fixture pass**, which draw nothing, are not drawing readers
  and still send one job a chunk.
- **A draw that waits ends the job**, its line waiting under its key from
  the job's poll; the runtime's first poll drops the chunk, which is read
  again in a job of its own once admitted, as before. A wake between the
  job's end and that poll goes to the job's no-op waker and is lost,
  harmlessly: the runtime polls before it waits.
- **The serial loop under an open extent** — a deflate first pass's — keeps
  a job a chunk until its end is known, `source.extent()` being awaited after
  each chunk's draw.
- **A cancel during a stretch** is read before each chunk's draw in the job,
  so what an interrupted pass banks is unchanged, one read wasted at most.

## The readings

Both taken on `94338787` with this row's change uncommitted over it, as one
detached job, `runs/p47.22-readings-20261207/` (`run.sh`, `log`), each exiting
0 with the tree unchanged beneath it.

### The pair

`cd scripts && uv run measure.py --count-pair HEAD`, its table the log's
middle: 14 of 14 rows resolved, every one a fall. An account, never a price
(D155).

- **`insert_held`'s metadata row falls 33.5%**, 204.0 G `instructions:u` to
  135.7 G: 68.3 G fewer, about 2,700 a line over the 25.1 M held lines
  `47.17`'s notes count, the user-space half of the round a line no longer
  takes.
- **The span's rise is judged.** `--count-span db7f54c0..4814038a` read this
  row rising 77.1%, 147.5 G to 261.2 G (`47.17`'s notes, "`insert_held`");
  this pair's parent, past `47.18`'s removal of one hand-off a line, reads
  204.0 G, and the tree 135.7 G, under the span's base. Three sittings over
  different commits, so an account, not a subtraction: none of the rise is
  left in the count, and no callgrind placement is owed.
- **Every other row falls 0.007–2.3%**, the default metadata parse the most:
  fewer job ends a pass, no row rising.

### The sitting

`cd scripts && uv run measure.py --alone --baseline HEAD --figure held-unit-join`,
`runs/measure-20261207T065832/`, not publishable (`--alone`) and folded
nowhere. `uv run measure.py --separation ../runs/measure-20261207T065832`
reads it by `47.4`'s criterion: two builds, 2 cells, **0 separate slower**,
0.01 expected by chance; **2 separate faster**, every tree rep below every
baseline rep, as the row predicted. No failure, kill or refusal;
`builds.moved` is this row's uncommitted paths alone; `llc_balancing`'s knobs
are `47.2`'s. Off `raw.json`'s `runs`:

- **`--jobs 1`**: 12.63–13.34 s against 94.43–95.67 s; `sys` 0.43–0.48 s
  against 37.08–38.12 s, `user` 12.1–12.8 s against 47.5–48.9 s. The fall in
  `sys` is the run-on's signature (`47.21`'s notes).
- **Unstated**: 7.66–7.80 s against 38.76–40.27 s; `sys` 1.35–1.50 s against
  26.02–26.50 s, `user` 14.3–14.6 s against 60.0–62.3 s.
- **Each arm settled at one width in every rep, and not the same one**: the
  tree's at 2, the baseline's at 4. A width the fix's build moves is what the
  fix does to a parse stating no count, never an excuse
  ([`history/2026-12-07.md`](history/2026-12-07.md), "Decisions reviewed:
  `47.21`'s call").
- **The unstated cell is still faster than its `--jobs 1` range**, by less:
  0.60× its median under the tree, 0.41× under the baseline. The serial join
  gained most.

### What the readings leave unattributed

- **`user` falls by three-quarters at `--jobs 1` where the count falls by a
  third.** The pair's row is the `parse` shape, not this leg's argv
  (`47.20`'s notes), so the two are of one reader and one input. A wake's
  cost beyond its own instructions, caches refilled after each switch, would
  account for it; nothing here names it.
- **Past width 2 the tree reads slower.** Each tree rep's four probe windows
  at width 4 read 165–218 MB/s, under its width-1 windows' 207–219 MB/s and
  about half its width-2 windows' 304–406 MB/s, all five reps alike; the
  baseline's width-4 windows read 62–92 MB/s, faster than its width-2 ones'
  30–66 MB/s. The probe stops at
  2, so no cell is slower for it; a parse stating four or more over held
  units may be, which these windows alone do not show. A candidate,
  unconfirmed: a piece's held line waiting for room the leftmost keeps
  (D157), each wait ending the job and restoring the round, which would be
  D173's "Reopens". What would attribute it: a parse stating `--jobs 4` over
  `insert_held` on both builds, its wall and `sys` beside the windows', then
  a profile of it.

## Negative results

- **No read moved off its thread**, so no `--placement-recipe` run is owed.

## Proof

Each reader's `…_on_one_thread` test holds a stretch of chunks whose draws
wait on nothing to one job (`interior/tests.rs`, `one_job_a_stretch`; the
serial loop's `the_serial_loop_reads_a_stretch_in_one_job`; the replay's own
count). Each reader's `…_ends_on_a_draw_that_waits` test reads a line growing
past its room behind an earlier line (`pgdt_io::internal::waiting_ledger`) and
holds, by hand (`waits_behind`), that the reader waits with no job in flight,
its line under its key, and the jobs it sent: the `COPY` piece, a run piece
worker and read alone, both back-fills, the serial loop and a replay.
`a_job_draws_where_nothing_waits_and_hands_on_a_draw_that_waits` drives
`ChunkedScanner::draw_here` and `draw_on` by hand, and
`a_draw_handed_on_pending_waits_under_its_key_throughout` holds a `Draw`
polled under one waker and then another, a later line waiting behind it.
