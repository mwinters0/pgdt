# P8.6.2 — A statement restating the one before keeps its layout: notes

Slice 8.6.2 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), `KD9`'s
second cut, re-scoped to the layout by the 8.6 profile
([`roadmap-P8.6-run-profile-notes.md`](roadmap-P8.6-run-profile-notes.md)).
No format change; D192 is the decision.

## What the next slices inherit

- **`Founding` keeps the layout it last settled with the header and width it
  settled it at** (`kept`), and a statement's header is cloned only where it
  is not that one (`Pending::Header`); a restated header waits for its first
  tuple's width (`Pending::Restated`). The comparison is `Header`'s
  `PartialEq`, table and schema included, though a run's statements name one
  table.
- **A refused layout is never kept**, so a statement after a refused one
  settles its own and its refusal names its own tuple, as before.
- **`Read::header` still builds a `Header` per statement**, the term D192
  rejects skipping; it is what the keep compares.
- **`a_statement_restating_the_one_before_keeps_its_layout`** counts the
  layouts a run settles afresh (`Scanner::run_layouts_settled`, a test-only
  count on `Founding`) and fails on each of: the keep removed, the width left
  out of the key (a panic, a narrower tuple read at a wider layout), and a
  refused layout kept.
- **`KD9`'s marker moved to `Written::write`**, the one cut left, `8.6.3`'s.

## The price

`uv run measure.py --count-pair HEAD`, the tree carrying the cut against its
parent `ca759360`, every row in the register's container, the tree unedited
from launch to its leg's build; its table is the tail of
`runs/count-pair-8.6.2-20261126/log`.

- **The three run rows resolve as falls**: 16.19% at the metadata level over
  `insert_run`, of the order the 8.6 profile gave the layout settled per
  statement; 9.14% at the data level over it, the same absolute count, as
  the layout is settled alike at both levels; 7.63% at the metadata level
  over `insert_held`. The fall over `insert_run` is a little above the
  profile's share for `Founding::settle`, which counts cycles rather than
  instructions and leaves out the header clone the keep also spares; the two
  are not separated, and nothing here needs them to be.
- **Every `COPY` row is unresolved.** The `pgdt sql -c` row's readings fall
  in two modes about 30 million apart, in both legs alike, so the step is no
  part of the cut; it is unattributed, and earlier pairs' readings of the row
  spread as wide.
- **No rise to place** (D108), so nothing was read with `--callgrind-recipe`.
