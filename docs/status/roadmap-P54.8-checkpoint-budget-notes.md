# P54.8 — The budget: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D319".

## What remains

- **The readings**, from the commit that lands the instrument: `cd scripts && uv run measure.py --figure cache-written`,
  minutes long, whose tables then replace 54.4's in [`../design/measurements.md`](../design/measurements.md), "What a
  cache holds, and what a parse writes to make it", prose included: it speaks of a spill and of saves that copy. The
  figure refuses to be taken where the default leaves a place out of any of its three files.
- **The default, which the maintainer confirms** (`CheckpointBudget::DEFAULT`), open under
  [`STATUS.md`](STATUS.md)'s "Decisions worth another look". A test holds `pgdt`'s help to it
  (`the_checkpoint_budget_is_a_share_and_its_help_names_the_default`); the manual, the figure's test and
  `a_cache_keeps_the_checkpoint_budget_it_was_begun_under` state it too.

## What the instrument read by hand

No figure: one trace a share over the shipped build (`runs/p54.8-trial/out.txt`, `trial.py` beside it).

- **The default zstd file passes nothing over down to 9%**, so at 10% it has its shipped spacing, with little room: at 8%
  it passes over 9 places of 129, and at 5% 54, its units then one or two spacings wide. gzip's and lz4's pass none
  over at the default.
- **At a share leaving nothing out, the cache's windows are 54.4's to the byte.**

## What is there to build on

- **The budget rides on the window store** (`WindowStore::budgeted`), so whoever opens a pass states it once; P50's
  entries, each a stream of its own, want one `PassWindows` each, its `passed` counted from the entry's start.
- **`Forward::withdraw` takes a placed checkpoint back**, in each codec's leaf and gzip's parallel pass: the pass that
  places one hears afterwards whether it was kept. A pass withdrawing one whose window its store refused would close
  `KD156`, a line a codec; not done here.
- **A window past 1 MiB stored is compressed twice** wherever the room left is under its whole length, which a `long`
  frame's is: `zstd-resident` and `frame-first-pass`, owed by the wrap already, are what would show it.

## Negative results

- **Judging at the next block once a place is left out** was not taken: a window compressed at every block until one
  fits, and a place inside a static deflate block the parallel pass, cutting its chunks ahead, does not stop at.
