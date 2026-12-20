# P55.9 — The compressed reads against the phase's parent: notes

The instrument has landed and no reading is taken. No code of the library moved, and no decision.

## What is there to build on

- **`gzip-resident` has a fourth leg, the read over a finished index** (`shapes.GZRSS_PARCEL`): `control_gz`, `pg_dump`'s
  one member, under a strict parse over the cache an untimed metadata-level parse wrote in the same container, at 1, 4
  and 24 workers. It is `zstd-resident`'s parcel cell over gzip, the same script but for the file, and is checked by the
  same function (`zstd_resident.strict_cell_problems`). It sits there because that figure is what reads a gzip scan by
  count as `zstd-resident` does a zstd one's, each run's wall kept in `raw.json` beside its resident.
- **It is read against its charge too**, which no figure did for one member's parcel path: its largest parcel is where a
  deflate block ended past the spacing, so it is solved from the bills, every count's naming one
  (`gzip_resident.indexed_parcel`).
- **The figure's `M404` words are renamed with it**; its stored sitting, lacking the leg, renders no more, and its
  section of `measurements.md` stands, in the old words and without the leg, until its next published sitting. 55.9's
  sittings publish nothing, so they do not replace it.
- **`--tree-alone <commands>` keeps a leg the baseline refuses off its build** (`Config.tree_alone`), the sitting
  recording which and `--separation` naming them. One is needed here: the phase's parent refuses a strict parse over the
  `long` zstd frame at the figure's allowance, its slot a whole pallet where the tree's is a parcel, and a refused leg
  ends its figure (`runs/measure-20261220T165101/tables.md`). What is known of those two cells instead is "The `long`
  frame's indexed cells go uncompared", below.
- **Both figures are rehearsed against the parent**, one rep a leg over the uncommitted instrument, so no reading
  (`runs/measure-20261220T165101`, and `runs/measure-20261220T174036` with the two legs named): every other leg of both
  runs on it.

## The readings that remain

From the commit carrying this instrument, on a clean tree and a quiet machine, one job after another, detached
(`.claude/skills/gosub/handoff.md`):

```sh
cd scripts && uv run measure.py --alone --baseline HEAD --reps 5 --figure frame-first-pass,gzip-resident,zstd-resident
cd scripts && uv run measure.py --alone --baseline 807b824b --figure gzip-first-pass,frame-first-pass
cd scripts && uv run measure.py --alone --baseline 807b824b --reps 5 --tree-alone parse-zrss-long-1,parse-zrss-long-3 --figure gzip-resident,zstd-resident
cd scripts && uv run measure.py --separation ../runs/measure-<each sitting>
```

- **The first is the A/A** `zstd-resident` and gzip's new leg owe, with `frame-first-pass` beside them: two sittings
  kept under `runs/` read it between two builds and none is an A/A of it. `gzip-first-pass` has had its own
  (`runs/measure-20261206T034303`). It must say "one file's bytes", or the tree was not clean.
- **The comparison is two commands because `--reps` is a run's, not a figure's**: the first passes keep their declared
  seven, and the indexed reads get the row's five. Every pair is still two builds in one interleave, which is all
  `--separation` reads. By the rehearsals' and 55.6's runs the A/A takes about two hours and the comparison a little
  longer.
- **`807b824b` is 55.1's parent**, the phase's, as 55.6's and 55.6.1's sittings had it.

## The `long` frame's indexed cells go uncompared

`zstd-resident`'s strict parse over the `long` frame, at 1 and 3 readers, is taken on the tree alone, and 55.9 is ticked
without setting it against the parent in one sitting.

**What is known of them is across two sittings, so no verdict** ([`../design/measurements.md`](../design/measurements.md),
"The apparatus"). Until 55.6 the figure read these cells under a 14 GiB read-buffer budget in a 15g container, which the
code before the phase accepted: `runs/measure-20261216T225521`, at `eb68c45c`, an ancestor of `807b824b` with P54's last
cache slices between them. `runs/measure-20261219T190058`, at `f062fa87`, read them after 55.4.4. Medians of three reps:

| Cell | Reading | `eb68c45c` | `f062fa87` |
|---|---|---|---|
| 1 reader | wall | 33.7 s | 30.4 s |
| | user and system CPU | 33.5 s | 30.3 s |
| | of which user | 29.7 s | 29.7 s |
| 3 readers | wall | 18.9 s | 11.8 s |
| | user and system CPU | 36.2 s | 32.7 s |
| | of which user | 30.7 s | 31.7 s |

- **Nothing there hints at a slowdown**: wall and total CPU fall in both cells, the CPU in system time, where the
  default-level zstd frame's indexed cells moved by 3% or less in wall between the same two sittings. User CPU at three
  readers is about 3% up, unconfirmed and unattributed.
- **A slower cell would change no design**: a reader holding parcels and not pallets is what took one reader's peak over
  this file from 6.4 GiB to about 640 MiB.
- *Rejected:* both builds by hand in alternating pairs, about 20 minutes. It wants the 14 GiB budget and the 15g
  container again: at 8 GiB the parent affords one reader, three being billed 10.5 GiB.

## How they are read

Stated before any is taken.

- **The verdict is the standing one** ([`../design/measurements.md`](../design/measurements.md), "The apparatus"): a
  cell separating slower has its figure re-taken once, and one separating so in both is a slowdown. An A/A cell separating
  in both of its sittings goes to the maintainer, and no comparison is read.
- **The 2% cells compare two arrangements, not one read made faster or slower**: the parent holds whole pallets there, so
  it is billed several times the tree's and at 24 runs 12 readers. One of them separating slower is still a slowdown.
- **A lean the verdict passes is written down and decides nothing**: each file's pairs of one path pooled over its
  counts, by 55.6.1's bar ([`roadmap-P55.6.1-insert-aligned-notes.md`](roadmap-P55.6.1-insert-aligned-notes.md), "The
  criterion"), beside the same pool of the A/A.
- **A slowdown is told from the share's by a parse stating the old one**, `--checkpoint-budget 15%`. The generated zstd,
  gzip and lz4 dumps read at 10% lost no place ([`roadmap-P55.7-default-share-notes.md`](roadmap-P55.7-default-share-notes.md),
  "What is there to build on"), so a share is a suspect only over a file that list does not name.
