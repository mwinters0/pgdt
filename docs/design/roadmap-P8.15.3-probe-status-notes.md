# P8.15.3 — A parse saying what the probe chose: notes

Slice 8.15.3 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), row 15,
after [`8.15.4`](roadmap-P8.15.4-ceiling-notes.md), whose ceiling it reports.
The decisions are D64 and D201.

## What landed

- **`scan arrangement` says a probed pass's ceiling** (`interior.rs`,
  `ArrangementReport`, `report_arrangement`): `ceiling=` in `jobs=`'s place,
  the readers the cut seats, said at the first region a probed pass arranges
  whether or not it is short, `asked=`, `bound_by=` and `would_hold_bytes=`
  beside it where it is. A fixed pass's line is unchanged, and so is its
  silence. `RegionOutcome` carries the report; `report_shortfall` and every
  `shortfall_reported` flag are renamed for it.
- **`scan complete` says the widths settled** (`forward.rs`,
  `scan_complete`): `copy_width=` and `insert_width=`, the top of each
  shape's carried ladder (`Width::settled`), each only where the pass probed
  a window of that shape. A cold `query`'s mapping pass says them too.
- **The account**: `--jobs`' help says a parse reading wider by trying
  states both on stderr; the manual's "Status on stderr" gives the probed
  form of both lines, and its `INSERT` paragraph no longer says a plain run
  splits only under a stated `--jobs`.

## What `8.20` inherits

- **The harness reads neither field**: `parsing.SCAN_ARRANGEMENT_RE` matches
  `jobs=` alone and nothing parses `scan complete`, so a row stating no
  `--jobs` needs both read before a cell can be held to what its run said.
- **A probed run always prints `scan arrangement`** once it splits a block,
  so `parse_arrangement`'s "silence means every reader was dispatched" holds
  only for a stated count.

## Negative results

- **Placed in `pgdt-mapping`, not `pgdt`'s `parallel.rs`** as the spec's
  "Where it lives" says: both lines are the mapping pass's own, emitted where
  it arranges and ends, and a cold query's pass reaches them through
  `map_forward` with no `pgdt` frame between (STATUS, "Decisions worth
  another look").
- **The field names are the dump's, not the probe's**: `copy_width` and
  `insert_width`, where the `pgdt::probe` event says `shape="rows"` and
  `"run"`, the manual naming no probe target.
- **No figure is re-taken and no `--count-pair` taken**: what changes is
  two status lines a pass, and every harness shape states `--jobs`.
