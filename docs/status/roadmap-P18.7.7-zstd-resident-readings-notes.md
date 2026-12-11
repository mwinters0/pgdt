# P18.7.7 — `zstd-resident`'s readings: notes

What `18.8` and later work inherit. The figure was taken at `baecdc87`
(`runs/measure-20261211T005006/`, launched per
`runs/zstd-resident-20261211-0040/HANDOFF.md`). Its section is folded into
[`measurements.md`](../design/measurements.md), "What a zstd or lz4 scan holds
against its charge". It is now in `register.FIGURES`, and `UNTAKEN` is empty.
The numbers below are all in that section.

## What landed

- **Every leg survived, and the gate passes.** No refusal fired:
  `holding_problem` saw one decode beside each crossing, every block cell's
  bill solved to one unit, and the resumed pass named checkpoint 1.
- **`MEMORY_UNPOOLED_BOUND` carries over to zstd and lz4.** No cell's
  remainder is past it, so D3's evidence now names `zstd-resident`
  ([`decisions.md`](../design/decisions.md), "D3").
- **`KD226` and `KD227` are read within their charges**, and both drop to
  `(c) unowned`. The resumed pass holds `KD226`'s fourth window inside the
  pass's eight. The cold query builds `KD227`'s third decode at every
  crossing, and its peak sits at the eight windows its two decodes are billed.
  Each entry now names what would promote it.

## What later work inherits

- **A pass resumed inside a frame that then reads between units behind its
  frontier is a resumed `parse`'s ordinary arrangement**, its scan restarting
  at the map's watermark. Beside a resumed frontier, which holds the window a
  fresh one is charged and never reads (`KD226`), `KD227`'s third decode would
  hold one window past the charge. 18.11 removes that decode and counts the
  resumed leg's crossings ([2026-12-11](history/2026-12-11.md), "Decisions
  reviewed: 18.7.7, `KD226` and `KD227`").
- **A `long` input of at least the readers plus `POOL_DEPTH` − 1 units does not
  make every billed slot full at once.** At three readers the peak is short of
  the six billed units. A slot fills as its unit decodes, and the readers'
  units finish apart. The split of that over-bill between units and windows is
  unattributed, and a recording of the leg would name it.
- **The shipped build holds one window more than its `system` twin** on the
  resumed pass and on the `long` block path at one reader. This is
  unattributed.
- **The manual's compressed-input section (18.8)** cites this figure for what
  a `long` frame holds, and quotes none of it.

## Negative results

- **The over-bills are terms billed at their most, not mischarges.** A fresh
  first pass is billed a second decode a `parse` never holds at its peak.
  A unit decode is billed four windows where libzstd's buffer is what stays
  once it has begun. An lz4 decode is billed a whole stored block that
  `control` stores in less. None reopens D287, which charges a decode what it
  writes at the most.
- **The wall clocks (`runs/zstd-resident-20261211-0040/log`) agree with the
  account.** The resumed pass took as long as the fresh one, because its read
  of unit 0 behind the frontier decodes the frame from the start again. They
  are not this figure's readings.
