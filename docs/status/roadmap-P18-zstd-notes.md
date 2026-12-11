# P18 notes — zstd and lz4 input

What the phase leaves the phases after it, and what it tried and refused. The spec is
[`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md); the mechanism's decisions are
[`../design/decisions.md`](../design/decisions.md), "D283" to "D292" and "D295", and the behaviour of libzstd,
`lz4_flex` and the seekable format they rest on is RT31 to RT36 and I105. The per-slice notes went at the wrap and git
holds them at `2a5a84b5`. No `(b)` entry names the phase at its wrap: it struck `KD225` (`18.9`) and `KD227` (`18.11`) and
closed `KD226` into a property beside `pgdt_zstd_seek::decoder_bytes` (`18.11`).

## What a later phase inherits

### Whoever decodes another codec, or a compressed archive entry (P41)

- **A codec is a leaf crate and an adapter.** `pgdt-gzip-seek`, `pgdt-lz4-seek` and `pgdt-zstd-seek` share one API
  shape — `Forward` (`new`, `resume`, `read`, `window`, `index`, `finish`), `Index` (`from_parts`, `unit`, `unit_at`,
  `size`), `UnitTask`, `UnitRead`, `Descriptor::read`, `Magic::of` — each decoding from bytes it is fed and reading no
  file, so an entry's de-framed bytes can feed it as a file's do. The adapter is `pgdt-io`'s
  `source/compressed/<codec>.rs` and its children: the codec, its persisted index, and its pass.
- **The first-pass shell is codec-neutral**: `first_pass.rs`'s `FirstPass<P>` over a `CodecPass`, its `Sizing` fixed at
  open; a codec's pass owns its windows (`Spill`, `WindowProvider`), and `CompressionIndex` answers the window section,
  so `pgdt-dump` names no codec. A codec is one more arm in `Format` and `CompressionIndex`'s openers.
- **The lz4 and zstd passes are gzip's serial half written again**, not drawn out (`concepts.md`, "The byte sources",
  "Not in one place"): drawing the shared half out reworks three tested passes, a review of its own.
- **A decode the floor cannot shrink is stated as `WorkerMemory::decoder`** and never clamped by `Parallelism::fit`;
  `Arrangement::resolve` refuses a run whose floor cannot hold one reader's (D288), and a pass that may meet a wider
  decode later hears the run's floor through `ByteRangeSource::hint_floor` before its first read (D289).
- **A pass drops the decode it leaves behind its frontier before beginning the next**, in each codec's
  `first_pass/pass.rs`; the `introspect` counts `first_pass_behind_begun`, `…_holding` and `first_pass_behind_crossed`
  guard the order, and a new codec's pass calls `behind_begun` and `behind_crossed` where the three do.
- **A stated content size answers `Exact` at open only for a one-frame file**: nothing short of a pass says no frame
  follows.

### Whoever reads what a compressed scan holds

- **`zstd-resident` is the figure** (`measurements.md`, "What a zstd or lz4 scan holds against its charge"); a re-take
  is `measure.py --figure zstd-resident` from a commit, past half an hour, so handed off
  (`.claude/skills/gosub/handoff.md`). Its two counted legs run first on the `introspect` build and refuse the figure
  before any timed leg: the cold query must cross its table's geometric crossings, the resumed pass one, and neither may
  begin a decode while holding the one it left. Each floor was met with no margin (`runs/p18.12-probe/`), the cold
  query's second crossing narrowly.
- **Both resident figures' published prose predates what they now count and bill**: `zstd-resident`'s section reports
  the decodes begun holding the one left, which 18.11 removed, and `frame-first-pass`'s a zstd pass's budget before
  18.7.2 charged its blocks. Their next re-take re-renders both; neither is owed.
- **`frame_charge.py` mirrors the charge**, its constants held to the source by `test_zstd_resident.py`; a block cell's
  unit is solved from its bill, where a checkpoint lands deciding the largest unit.
- **The over-bills are terms billed at their most**, not mischarges, and none reopens D287: a fresh pass's second
  decode, a unit decode's four windows, an lz4 decode's whole stored block. A `long` input's billed slots are not full
  at once, the readers' units finishing apart.
- **Two window-sized buffers in `pgdt-zstd-seek` grow by doubling**, the history ring and `Forward::window`; neither
  writes past the window, so the capacity past it is uncharged, and a frame whose window is no power of two is where a
  resident reading would show it. Exact reservation is no fix: the ring grows a block at a time, so it would copy at
  every block. No buffer an lz4 decode holds grows past its term (`18.9`).
- **The `introspect`-gated tests are not run by `mise run check`**, which lints that build: `release.py run -- cargo
  nextest run -p pgdt-io -p pgdt-core --features pgdt-io/introspect,pgdt-core/introspect -E 'test(behind) |
  test(an_instrumented_pass)'`, and `pgdt`'s with `--features introspect --bin pgdt`.

### Whoever tests a compressed input

- **`pg_dump`'s frames are pinned to the tests' writers**: `pgdt-io`'s
  `pg_dump_s_{lz4,zstd}_plain_dump_is_one_frame_of_the_shape_the_tests_write` hold the `compress-lz4`, `compress-zstd`
  and `compress-zstd-long` fixtures (16 to 18) to `test_support`'s descriptors, which is what lets every many-unit test
  write its own frames with `lz4_flex` or the `zstd` crate.
- **A `long` frame is one unit in every test above `pgdt-zstd-seek`**, the fixture being a few KiB under a spacing of
  twelve 128 MiB windows; its interior resume is the leaf's tests' and `zstd-resident`'s alone.
- **No `pgdt`-level test reads a damaged byte**: a `pg_dump` frame carries no check, so a flipped byte reads as a
  decode error or wrong rows. The leaves' `tests/refusals.rs` hold the checked shapes.
- **`zeekstd` is pinned at 0.6.2**: 0.6.3 asks for a `zstd-safe` past the pin RT31 is read against. It writes no entry
  checksum, so the tests rewrite its table where a checksum is wanted, and a stated window goes through a `zstd-safe` 7
  dev-dependency, `zstd-safe-7`.

### Whoever reads one over HTTP

- **Every uncached fetched zstd file pays one more ranged read**, its footer, before its pass, and a fetched seekable
  file is read by a first pass held to the table's checksums (D292), its index a pass's: its D19 warning names the
  seekable format, as a streamed frame's does.
- **A fetched source's read after its pass ends fetches its unit again**: the download-once property is the pass's.

## Open past the phase

- **Admitted, unlanded**: `M364` (a cache's checksum and each window's CRC-32), `M366` (D283's evidence under
  `ZSTD_c_targetCBlockSize`), `M367` (`pgdt parse` saying it runs below one reader's charge), `M368` (a unit decode
  refusing a frame wider than its index's `largest_window`), `M369` (a seekable file's open refusing every header
  error a head shows).
- **`(c) unowned`**: `KD228` to `KD235`, each naming what would promote it; `KD156` and `KD157` now name lz4 and zstd
  beside gzip.
- **Unattributed, no decision waiting**: what a zstd pass's CPU is spent on, beside lz4's far faster decode, which a
  profile of one leg would divide between libzstd and D286's walk; a zstd `parse` lingering between its pass's end and
  its scan's, several times an lz4 one's, at one worker too (`runs/p18.7-lead-probe/`); the shipped build holding one
  window more than its `system` twin on the resumed pass and the `long` block path at one reader; and how much of
  `QUERY_SOURCE_SPAN` the cold query's reader holds.

## Negative results

- **An RLE table as a one-symbol distribution does not resume**: a repeat reads its state with no bits, a dictionary's
  table with five or more, so the restatement replaced it (D283). libzstd refuses a run of steps taking and writing
  nothing, so a resume steps with no input only where its last step filled its room.
- **Holding a boundary until a later block settles its resume is no function of the file alone** unless every boundary
  of the held run is held with it: a resumed pass placed a checkpoint the uninterrupted one passed over (D286).
- **A single-segment frame's window is its content size**, which may be smaller than the repeat offsets a frame starts
  with; a resume inside one declares the least window a descriptor states (`Descriptor::resume_window`).
- **The thread ahead had little to hide** (D295): the plain scan is a small share of either pass, the lead's queue cost
  about as much, a read longer than the lead less two chunks never reads the queue, and a `long` frame's lead is its
  whole unit. `ce2e7f72` holds the lead whole.
- **The wider-frame refusal checks one decode's growth**, so a lone wide frame is refused at open over a wider band
  than after a narrower frame (`KD233`); and a ledger an embedder carved without the source's `WorkerMemory` gives a
  ceiling looser by the charged decode.
- **Under `pgdt`'s retained bound a small container reads no compressed file**, every source stating a decode and the
  floor holding nothing before it; the band is P23's
  ([inbox](../design/roadmap-P23-resident-reserve-inbox.md), "Retention billed twice empties `pgdt`'s floor, refusing
  compressed input").
- **A damaged byte in a frame with no checksum is not always refused**: a raw literal decodes to another byte, and the
  pass records each unit's CRC-32 from what it decodes. A pass resumed inside a frame compares no content checksum,
  XXH32 and XXH64 having no combine; behind the frontier nothing is held to a seek table, a closed unit's decode being
  held to its recorded CRC-32 instead.
- **A table's index and a pass's agree only where no window widens the pass's spacing**, a pass beginning a unit at a
  block boundary and a table at a frame; both are complete, and which a cache holds is the arm that built it.
- **`control_zst_long` cannot carry the cold query**: its one table ends the file, so the settle completes the pass and
  the replay is the block path. `first_pass_behind_begun` alone would have passed it, the preamble's decode counting one
  whatever the replay does.
- **`kill -0` cannot tell an exited builder from a running one**, a zombie answering, so `stopped_builder` reads
  `/proc/$p/stat`.
- **The `lz4` CLI's frame is held to its header only**: `generate_frame_input.py` writes through liblz4 1.9.4, not the
  CLI's 1.11.1.
- **A session under a `PrivateTmp` unit takes an NVMe figure only through PID 1's mount namespace**
  (`runs/first-pass-thread-20261210-0545/HANDOFF.md`).

## Where the readings are

Every one under `runs/`, each directory's script stating what it reads:

- The fixtures: `p18.3.2-fixtures-gen.log`, `p18.5.1-fixtures-gen.log`.
- The floor: `p18.5.2-floor-probe/` (no charge refused before `18.5.3`), `p18.5.3-decoder-floor/` (the refusal's band).
- The thread ahead: `p18.7-lead-probe/`; `first-pass-thread` at `measure-20261210T054219/`, launched by
  `first-pass-thread-20261210-0545/`; `frame-first-pass` at `measure-20261210T154924/`.
- `zstd-resident`'s trials, each checking how a leg runs and none a reading: `p18.7.4-probe/`, `p18.7.5-probe/`,
  `p18.7.6-probe/`, `p18.10-probe/`, and the counted runs `p18.12-probe/`; its readings at `measure-20261211T005006/`,
  launched by `zstd-resident-20261211-0040/`.
