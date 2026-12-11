# P18.11 — The decode left behind the frontier dropped first: notes

What `18.8` and a later `zstd-resident` sitting inherit. `KD227` is struck:
it was a defect, and the change removes it. `KD226` is struck into a property
beside `pgdt_zstd_seek::decoder_bytes`. No reading was taken, and none is owed.
The figure's cells are stale against this commit, which is the normal state
for a figure (`CLAUDE.md`'s `measurements.md` trigger).

## What landed

- **Each codec's pass drops the decode it leaves before it begins the next.**
  This is done at the two `begin_behind` call sites in each of `zstd`, `lz4`
  and `deflate`'s `first_pass/pass.rs`. `begin_behind` still calls
  `behind_begun(self.behind.is_some())`, so the holding count guards against
  the order coming back. `Sizing::pass_bytes` now states the two decodes it
  charges.
- **The three codec tests are inverted.** Each now asserts that the holding
  count does not move and that at least three decodes are begun: the first
  read behind the frontier, a move to another unit, and a crossing.
- **`zstd-resident` counts two legs before any timed leg runs**, each with one
  rep on the introspection build. These are the cold query (as before) and
  the resumed pass's new twin, `resumed_instrument_spec`. `behind_problem`
  refuses the figure if either leg counts a decode begun while another was
  held, or if it begins fewer decodes than its leg names. The cold query
  must begin one plus its crossings (`cold_count_problem`). The resumed pass
  must begin `RESUMED_BEGUN`, which is two (`resumed_count_problem`). Both
  counts are rendered. The twin's stopped builder writes a report too, and
  the timed run's report overwrites it, since the last writer wins
  (`introspect.rs`, `write_report`).
- **D287 rewritten.** A resumed decode holds libzstd's copy of its window in
  place of the caller's window. The Rejected line now covers billing a
  fourth window.

## What a sitting inherits

- **The begun count includes a decode that holds nothing.** The holding
  count used to leave out the decode that the settle's preamble begins
  (18.10's trial counted 3 holding of 4 begun, `runs/p18.10-probe/`). The
  begun count includes it, so the cold floor proves one decode less than its
  docstring names. 18.12 moves both floors onto a count of crossings
  ([`history/2026-12-11.md`](history/2026-12-11.md), "Decisions reviewed:
  18.11, the count floors").
- **The resumed twin's count has never been run.** Its floor comes from the
  spec's reading of `runs/p18.7.5-probe/trial.txt`. If the twin counts fewer
  decodes than the floor, the figure refuses before any timed leg.
- **Nothing tests the property's ordering.** The caller's window is a local
  of `resumed` and `begin_behind`, and is dropped before any feed. No unit
  test checks that order, and `frame.rs` says so.
