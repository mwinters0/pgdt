# P47.1 — the placement instrument: notes

What `47.2` and the fix's grilling inherit from the instrument
([`../design/roadmap-P47-placement.md`](../design/roadmap-P47-placement.md),
"What is read first"). The event's fields and their meaning are
`crates/pgdt-core/src/instrument/placement.rs`; the join's verdicts
`scripts/measurement/placement.py`.

## Running it

`cd scripts && uv run measure.py --placement-recipe` prints every run of
readings 1, 2, 3 and 5 with its paths filled in, each run's stderr a log under
`runs/placement-<commit>/`, then the join over every log into `joined.txt`.
Reading 4's prototype is a throwaway build read through the same lines. The
equal-CPU arms are computed off this machine's L3 groups
(`control_arms`): `0-1` and `0,3`, `0-2,12-14` and `0-5`. Reading 3 saves
`llc_balancing/enabled`, writes `0` then `1`, and writes back what it saved.
The NVMe staging directory must exist; the recipe refuses otherwise.

## What a reading inherits

- **One event a chunk scanned, not a chunk read.** A carry's re-fed rest
  (`ChunkedScanner`'s `kept`) is a second event over the same buffer at its
  own offset, and a read nobody scans — a cut-line search, a first-row
  search, a DDL tile — is none.
- **A chunk names the latest write whose region holds its first byte.** A
  slice of a retained `.xz` block names the block's decode, however long
  before; `waited_nanos` says how long. A straddling read names its copy. A
  fetched `.xz` read in pieces names its last unit's decode, and a gzip first
  pass the thread of the step that finished the read.
- **The serial loop's chunk spans what the leader does inside it**: a block
  the interior split takes out is dispatched from within a serial chunk's
  events, so that one chunk's `scan_ended` and `scan_nanos` are the split's
  end. One chunk a split block.
- **A `run` chunk is a piece's or the leader's.** `read_alone` reads a run's
  piece on the runtime thread under the same reader name; its `scan_tid`
  tells the two apart.
- **`pgdt sql` writes the target only from an `introspect` build**, which
  installs an output for what `PGDT_LOG` names, every other target off
  (`crates/pgdt/src/main.rs`, `init_instrument_output`). A shipped `sql` has
  no status output.
- **The instrument takes one process-wide lock a write, a release and a
  scan** while its target is raised, and nothing otherwise. Its build is
  never timed; whether the lock moves a window's rate is not read.
- **`raw.json`'s `llc_balancing`** holds each knob, or why none was read;
  a dry run reads nothing. The gate's refusal of a baseline under another
  state is `47.3`'s to build.

## Tests outside `mise run check`

The check lints the `introspect` build and does not test it, so the
instrument's tests run by hand:

```sh
cargo nextest run -p pgdt-core --features introspect placement
cargo nextest run -p pgdt-mapping --features introspect --test placement
```

The second holds a parallel mapping pass's every chunk to naming its reader —
`serial`, `rows` and `run` each seen — and a positioned read on a CPU.

The instrument build, made in the image as the recipe makes it, was run once
over the SSD's `control` and `control_xz` at `--jobs 2` and over a fixture's
`sql` replay, each log joined (`runs/p47.1-instrument/`): every chunk named
its write, `read`, `decode` and `read` respectively, and `sql` wrote its
`replay` chunks to stderr. A check of the instrument, not a reading — none of
reading 1's inputs, staging or counts — so nothing is concluded from it.
