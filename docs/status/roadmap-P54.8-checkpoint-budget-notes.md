# P54.8 — The budget: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D319".

## What it read

`cache-written` ([`../design/measurements.md`](../design/measurements.md), "What a cache holds, and what a parse writes
to make it"; `runs/measure-20261217T153931/`).

- **The default leaves out no place of the three files**, as the spec asks of it, and the zstd one's windows are the
  bytes 54.4 read.
- **A tenth leaves none out either, with little room**: by hand over the shipped build, no figure
  (`runs/p54.8-trial/out.txt`), the zstd file passes nothing over down to 9% and 9 places of 129 at 8%.
- **What a budget that binds costs a selective query is the width of the units its rows lie in**: at 5%, where most of
  the plaintext lies in units two spacings wide, nearly twice the wall clock. No leg reads what it costs a scan cut
  into pieces, every one stating `--jobs 1`.

## What is there to build on

- **The default is 15%, confirmed by the maintainer** (`CheckpointBudget::DEFAULT`). A test holds `pgdt`'s help to it
  (`the_checkpoint_budget_is_a_share_and_its_help_names_the_default`); the manual, the figure's test and
  `a_cache_keeps_the_checkpoint_budget_it_was_begun_under` state it too. P50's inbox holds what may move it and the
  spacing both.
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
