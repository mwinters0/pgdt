# P55.6.1 — The `INSERT` parse with every function aligned: notes

The criterion, stated before the sitting, and what the sitting read. No code moved. What made the sitting owed is
[`roadmap-P55.6-figures-notes.md`](roadmap-P55.6-figures-notes.md), "The `INSERT` parse is slower in both sittings, and
the verdict does not see it".

## The criterion

`insert_run`'s warm `parse` in `parallel-scan-throughput`, the tree against `807b824b`, both builds with every function
aligned. A pair is one rep's tree reading over the baseline's, less one; the pairs of every worker count are pooled, 40
at five reps and eight counts.

- **A measure leans where its median paired change is 1% or more and the pairs slower are so many that a fair coin gives
  as many or more at most 1 time in 20**, 26 of 40.
- **The parse is slower still where its wall or its user CPU leans**: a regression, repaired before the phase wraps.
  Otherwise it is not, and the lean 55.6 read was layout.
- **Every other input, command and regime is read the same way and decides nothing.** One leaning beside `insert_run`
  says the sitting leans, not the parse, and is written down with the verdict.

**What it can tell apart, read off the sittings already taken**: over 55.6's two, `insert_run`'s warm wall and user CPU
lean in both, and no other input's group in either, warm or cold, though the plain `COPY` parse's warm user CPU comes
within a pair of it in the second, +3.58% with 25 of 40 slower. What it cannot: a slowdown under 1% passes, and the coin treats a worker count's five pairs
as independent, which they are not shown to be.

## The verdict: slower still, by one to two percent of user CPU

Read by hand with a new tmpfs copy of the binary for every timed run, over the sitting's own two files and recorded
commands, 40 pairs a row, the predictions written first (`runs/p55.6.1-fresh-copies-20261220-0123/`, `README.txt`,
`fresh.log`, `again.log`). The maintainer takes these readings as the verdict, in place of a second sitting.

| `insert_run`'s warm parse | Wall, median paired change | User CPU |
|---|---|---|
| The tree over the baseline | +1.08%, 27 of 40 slower, leans | +1.29%, 32 of 40, leans |
| Again | +0.90%, 29 of 40, under the bar | +1.19%, 31 of 40, leans |
| Again, over a second baseline leg | +1.35%, 28 of 40, leans | +1.82%, 34 of 40, leans |
| That baseline leg over the first, an A/A | -0.07%, 19 of 40 | -0.30%, 15 of 40 |

- **Accepted as it stands, and no repair is owed**: features still to be built may move these numbers much further than
  1%, so the maintainer has it neither attributed nor repaired now
  ([`history/2026-12-20.md`](history/2026-12-20.md), "55.6.1 reviewed: the slowdown is real and accepted").
- **Its cause is unattributed.** It is no added work: the tree runs the baseline's `instructions:u` to about one in
  100,000, in 0.8% more cycles at one worker and 0.9% at four (`runs/p55.6.1-insert-aligned-20261219-2025/2-count.log`).
  Nor is it where functions start, both builds having every function aligned. A bisect of the phase's commits under the
  same reading would say which one brought it; at 1% a step wants about 80 pairs.
- **What these readings do not cover**: the shipped, unaligned build, and the harness's contention gate, which they ran
  without.

## The aligned sitting: most of its gap is one copy's

The sitting is `runs/measure-20261219T204729`, the tree at `9d7e8dcf`, both builds aligned and differing in bytes.
`runs/p55.6.1-insert-aligned-20261219-2025/` holds `run.sh`, `count.sh`, `judge.py`, which is the criterion, the logs and
the two binaries. Over its pooled pairs:

| `insert_run`'s parse | Wall, median paired change | User CPU |
|---|---|---|
| Warm | +11.33%, 40 of 40 slower | +11.73%, 40 of 40 |
| Cold, NVMe | +7.84%, 40 of 40 | +12.35%, 40 of 40 |
| Cold, SSD | +5.11%, 20 of 20 | +11.25%, 20 of 20 |
| Cold, HDD | +1.73%, 16 of 20 | +10.96%, 20 of 20 |

**That sitting timed one copy of each build**, made in tmpfs once and mounted for every run, so whatever that copy costs
is in every pair. With a copy a run the same files differ by the verdict's one to two percent;
the rest is the copy's, as far as a copy that went with its sitting can be read.

## A copy of a binary has a speed of its own

Read by hand, no figure, the predictions written first (`runs/p55.6.1-copies-20261219-2306/`, `README.txt`,
`summary.txt`), over the parse at one worker:

- **Copies of the tree's one file range from 44.8G to 48.8G cycles**, 29 of them: 25 within 2% of their median, 45.15G,
  three 2 to 4% over it and one 8%. A copy's own runs agree within 1.2%. Five copies of the baseline read 44.9G to
  45.1G, median 45.00G, so over the copies the builds' medians are 0.3% apart.
- **The slowest copy against another of the same file, run as the sitting runs them, is slower in five pairs of five**,
  median +7.5% wall and +6.8% user CPU (`pair.txt`): the lean the criterion reads, with no build in it.
- **Its extra cycles are instruction fetches that miss L1 and hit L2**: 292M more of them in the same instructions, about
  13 cycles each, which is the whole of the gap, one run a copy (`why.txt`). Why one copy's pages do it and another's do
  not is unattributed; each copy's physical page addresses, read beside its count, would say.
- **A remade copy is laid out afresh**: it draws on frames earlier copies held and puts at most 1 in 100 of its pages
  where one of them had that page, unlinked before the next is made or after
  (`runs/p55.6.1-fresh-copies-20261220-0123/pfn.py`). So a copy a run varies what one copy a sitting holds fixed, and
  the harness makes one (`Session.stage_binary`).

## What else the sitting says

- **No cell outside `insert_run` separates**, of 73, and 17 of its do (`measure.py --separation`).
- **Two other groups' user CPU leans, the plain file's typed provider query**: warm, +1.72%, 29 of 35 slower, its wall
  under the bar at +0.75%; and cold on the HDD, +1.19%, 16 of 20, its wall level. It is the same staged copy of the tree, the
  query is unread over a copy a run, and the maintainer accepts it on the `INSERT` parse's terms.
- **The `.xz` scan is level**: its warm parse -0.16% in wall, 17 of 40 slower, its query +0.23%, 21 of 35. The plain
  `COPY` parse is within 1% in wall in every regime.
