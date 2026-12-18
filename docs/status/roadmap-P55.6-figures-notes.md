# P55.6 — The figures: notes

What the next round inherits. The instrument has landed and been repaired once; `cache-written` has been read and not
folded in, the other two sittings not; no decision and no cache format moved.

## What is there to build on

- **`zstd-resident` reads `control_zst`'s parcel path again within 2%** (`shapes.ZRSS_SHARE`,
  `ZRSS_BINDING_SHARE`), at the default share's counts. The builder and the strict parse both state
  `--checkpoint-budget 2%`. The sitting refuses the figure where a placing parse of that file within that share leaves
  nothing out (`binding_problem`, through `cache_written.placement`, recorded once a sitting), and where any binding cell
  is billed other than the default cell at its count, byte for byte (`share_problems`).
- **The `long` frame's parcel path is held to parcels** (`FrameTerms.parcel` beside `.pallet`): its cells run under
  `GZPASS_BUDGET` in the figure's container, `ZRSS_LONG_BUDGET` and `ZRSS_LONG_MEMORY` gone, and
  `long_parcels_problem` replaces `long_pallets_problem`.
- **The `M404` renames are done for both figures**: `zstd-resident`'s family is `parse-zrss-parcel-`, its labels say
  "parcel path" and its prose "pallet"; `cache-written` records `pallets` and `parcels` where it recorded `units`, and
  its table gains a Parcels column. So neither figure's stored sitting renders any more, and both are re-taken whole.
- **`cache-written` reads two more shares**, 8% and 2% (`shapes.REPEAT_SHARES`).
- **What a run bills is a trial reading**, of the shipped build at `27daa3ec`, whose crates `HEAD` has not moved:
  `control_zst` at 2% keeps 30 pallets of its 129 parcels, 21 of four and 9 of five, and is billed what the default share
  is billed at 1, 4 and 24 readers, byte for byte (`runs/p55.6-probe-2pct/`, each leg's `info --json --detail` beside
  it); the `long` frame's 7 pallets hold 395 parcels, nothing left out at the default share, and its bills solve to a
  24 MiB parcel (`runs/p55.6-probe/out.txt`). `test_zstd_resident.STATED_BILLS` holds the mirror to them.
- **`binding_problem` refuses a share that leaves nothing out, not one whose pallets hold no middle parcel**: the
  placement records counts, not each pallet's width, so the middle is the probe's reading alone.

## The readings that remain

**`cache-written` is taken, at `bbe8cb92`, and waits to be folded in**: `runs/measure-20261218T202406/tables.md`, exit 0,
replacing its section whole. The repair below touches no path it declares, so it stays fresh. Its prose is re-read
against the rows, not carried: the section has 5% double the default's plaintext, a pallet decoded whole, and this
sitting's 5% row reads well under double. A read inside a pallet now stops at its parcel's end (55.3), which the
fold-in accounts for, row by row against where each of the eight rows lies, before the prose says so.

**`zstd-resident`'s first sitting failed before its first reading**, at `binding_placement`: the placing parse's
`pgdt info` wrote into a temp directory the container never mounted, named only by a redirection, which
`contained.mounts` does not read (`runs/p55.6-sittings-20261218-2025/1-zstd-resident.log`). `cache_written`'s two
container lines now mount `out` by name, `test_the_placing_parse_is_the_traced_one_untraced` holding both to it with
a real directory; by hand, the placing parse of `control_zst` at 2% left out 99 places, 30 pallets of 129 parcels.

So two sittings remain, from the commit carrying the repair, none from a tree with it uncommitted
([`../design/measurements.md`](../design/measurements.md), "A figure may be published outside the sweep"; any harness
edit is under `session-drift`'s declared paths, so it makes a sitting dirty):

```sh
cd scripts && uv run measure.py --figure zstd-resident
cd scripts && uv run measure.py --alone --baseline 807b824b --figure gzip-first-pass,frame-first-pass,parallel-scan-throughput
cd scripts && uv run measure.py --separation ../runs/measure-<that sitting>
```

`807b824b` is 55.1's parent, the phase's code parent by P54's precedent
([`roadmap-P54-cache-written-once-notes.md`](roadmap-P54-cache-written-once-notes.md), "What is unread"). The third
sitting is unpublishable and is read with `--separation`; `zstd-resident` and `cache-written` are published and folded
in.

## What is unread

- **`parallel-scan-throughput`'s `M404` sites are not renamed**: a `--baseline` sitting is no figure, so its next
  published sitting still owes them (`M406`).
- **Nothing reads a binding share over gzip or lz4**, whose windows fall under every share a figure states, nor over the
  fetched arm, every sitting here being local.
