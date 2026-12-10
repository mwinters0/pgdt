# P18.7 — the thread ahead, built as the first-pass figure's leg: notes

`18.7` built a zstd or lz4 first pass's frontier decoding ahead of its one
reader on a thread of the pass's own, behind the `first-pass-lead` feature, as
the leg the first-pass figure read against the shipped decode. The figure
removed it ([`../design/decisions.md`](../design/decisions.md), "D295";
[`roadmap-P18.7.1-first-pass-figure-notes.md`](roadmap-P18.7.1-first-pass-figure-notes.md)),
so nothing it added is in the tree; `ce2e7f72` holds it whole, for a session
D295's `Reopens` sends back to it.

## Negative results

- **A read longer than the lead less two chunks never reads the queue**: no
  queue of one unit can cover it, so it falls to the shell's read, behind a
  frontier the thread has moved on — a decode from its unit's checkpoint where
  the serial pass decodes it at the frontier. A scan's reads are its chunk,
  1 MiB by default.
- **The queue outlives the hand-over**: an async read must skip its delegation
  to the indexed source while a lead exists, or a scan's last reads decode
  their units a second time once the thread, ahead of them, has met the end.
- **A `long` frame's lead is its unit, about 1.5 GiB**, so under an allowance
  that cannot afford it the pass reads serially on either build.
- **Between the pass's completion and the scan's end a zstd parse lingers**
  several times longer than an lz4 one, at one worker too, where no lead starts
  (`runs/p18.7-lead-probe/parse-*.log`'s timestamps): unattributed.
