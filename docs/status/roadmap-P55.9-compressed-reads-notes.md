# P55.9 — The compressed reads against the phase's parent: notes

No compressed read is slower than the phase's parent: no cell separates slower in either sitting of the comparison, and
the A/A beside them separates none either way. No code of the library moved, and no decision.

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

## What was read

Three sittings from `6cb365af`, one after another, detached, the later two beginning with documents alone changed
(`runs/p55.9-compressed-reads-20261220-1811/`: `run.sh`, each sitting's `.head` and `.dirty`). `807b824b` is 55.1's
parent, the phase's, as 55.6's and 55.6.1's sittings had it. Each sitting publishes nothing.

```sh
cd scripts && uv run measure.py --alone --baseline HEAD --reps 5 --figure frame-first-pass,gzip-resident,zstd-resident
cd scripts && uv run measure.py --alone --baseline 807b824b --figure gzip-first-pass,frame-first-pass
cd scripts && uv run measure.py --alone --baseline 807b824b --reps 5 --tree-alone parse-zrss-long-1,parse-zrss-long-3 --figure gzip-resident,zstd-resident
cd scripts && uv run measure.py --separation ../runs/measure-<each sitting>
```

| Sitting | Builds | Cells | Separating |
|---|---|---|---|
| The A/A, `runs/measure-20261220T182218` | `6cb365af` twice, one file's bytes | 37 | none either way |
| First passes, `runs/measure-20261220T201607` | against `807b824bda`, differing bytes | 33 | none either way |
| Indexed reads, `runs/measure-20261220T211157` | against `807b824bda`, differing bytes | 26 | none slower, four faster |

- **The verdict is met and no re-take is owed.** `gzip-first-pass` has its A/A in `runs/measure-20261206T034303`.
- **Paired by rep, no cell of the comparison is slower past small.** The A/A marks two on one binary, gzip's indexed
  leg at one worker and the 2% share at four readers, by +3.00% and +4.40%: what five pairs scatter by.
- **The four faster cells are the 2% share at four and twenty-four readers and the `long` frame's first pass, fresh
  and resumed.** The share's are the two arrangements "How they are read" names: the parent holds whole pallets there,
  about 2.9 GiB at twenty-four to the tree's 1.3, and the tree spends more user CPU in less wall. The
  `long` first pass takes about 9% less wall and user CPU, fresh and resumed, where the default level's and lz4's first
  passes are level in both figures. That is **unattributed**: nothing here names a commit, and a count of the two builds
  over that parse would say whether it is fewer instructions.
- **The pooled lean** (`judge.py` and `judge.txt` there; 55.6.1's bar over each figure's file's pairs of one path,
  pooled over its counts, regime and sweep apart, wall and user CPU) **finds one group in the comparison and none in the
  A/A**: `gzip-first-pass`'s plain floor at one worker, in its first sweep, +1.30% wall with 7 of 7 slower. Its other
  sweeps do not lean, and the same group leans in that figure's own A/A, by user CPU, so it says the floor's first sweep
  leans, not a read. The nearest besides is the 2% share's user CPU, +15.4% with 11 of 15, the arrangement above.
- **Every gate passes and no check refused a figure** (`strict_cell_problems`, `binding_problem`, `share_problems`).
- **gzip's indexed leg holds as BGZF's does**, every remainder met and inside `MEMORY_UNPOOLED_BOUND`, its largest
  parcel solved from every count's bill, and each reader added past four held a few MiB past its charge, as BGZF's
  does here and in the published figure.
- **`zstd-resident` over-bills two cells its published sitting met, both at twenty-four readers over `control_zst`**:
  the default share's in both sittings, by 20.2 and 4.0 MiB, as at `f95f5611`, and the 2% share's in the indexed sitting
  alone. The record's account of that count names the candidates
  ([`../design/measurements.md`](../design/measurements.md), "What a zstd or lz4 scan holds against its charge").
- **The `long` frame's three-reader cell's worst rep is about 200 MiB above the published one**, still about 100 MiB
  inside its bill in both sittings: a peak that turns on which decoders meet
  ([`roadmap-P55.6-figures-notes.md`](roadmap-P55.6-figures-notes.md), "Negative results").

## The `long` frame's indexed cells go uncompared

`zstd-resident`'s strict parse over the `long` frame, at 1 and 3 readers, is taken on the tree alone, and 55.9 is ticked
without setting it against the parent in one sitting.

**What is known of them is across two sittings, so no verdict** ([`../design/measurements.md`](../design/measurements.md),
"The apparatus"). Until 55.6 the figure read these cells under a 14 GiB read-buffer budget in a 15g container, which the
code before the phase accepted: `runs/measure-20261216T225521`, at `eb68c45c`, an ancestor of `807b824b` with P54's last
cache slices between them. `runs/measure-20261219T190058`, at `f062fa87`, read them after 55.4.4, and 55.9's indexed
sitting on the tree alone at `6cb365af`. Medians of three reps, and of five at `6cb365af`:

| Cell | Reading | `eb68c45c` | `f062fa87` | `6cb365af` |
|---|---|---|---|---|
| 1 reader | wall | 33.7 s | 30.4 s | 30.4 s |
| | user and system CPU | 33.5 s | 30.3 s | 30.3 s |
| | of which user | 29.7 s | 29.7 s | 29.7 s |
| 3 readers | wall | 18.9 s | 11.8 s | 11.7 s |
| | user and system CPU | 36.2 s | 32.7 s | 33.0 s |
| | of which user | 30.7 s | 31.7 s | 31.8 s |

- **Nothing there hints at a slowdown**: wall and total CPU fall in both cells, the CPU in system time, where the
  default-level zstd frame's indexed cells moved by 3% or less in wall between the same two sittings. User CPU at three
  readers is about 3% up, unconfirmed and unattributed.
- **`6cb365af` reads as `f062fa87` did**, within 1% in every row, and is as far from a verdict, the two being two
  sittings.
- **A slower cell would change no design**: a reader holding parcels and not pallets is what took one reader's peak over
  this file from 6.4 GiB to about 640 MiB.
- *Rejected:* both builds by hand in alternating pairs, about 20 minutes. It wants the 14 GiB budget and the 15g
  container again: at 8 GiB the parent affords one reader, three being billed 10.5 GiB.

## How they are read

Stated before any was taken.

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
