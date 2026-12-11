# P18.7.6 — `zstd-resident`'s cold query: notes

What `18.7.7` inherits. This slice built the figure's last leg. The figure
still waits in `register.UNTAKEN`, and the slice takes no reading.

## What landed

- **`shapes.ZRSS_COLD`**, a `pgdt query --table public.perf --no-columns`
  with no cache before it, at one worker under `GZPASS_BUDGET`, in the
  figure's own container. It has a gate twin like every timed leg. The table
  calls it "cold query".
- **Its input is its own, `control_zst_long_tail`**: `control` written as a
  `long` frame, with a 64 MiB table behind it
  (`generate_frame_input.py --trailing-table`, `inputs.COLD_TRAILING_MIB`).
  `cold_units_problem` asserts that the table holds two whole units.
- **The count**, `cold_instrument_spec`: the same command on the
  introspection build. It is swept once, ahead of every timed leg.
  `holding_problem` refuses the figure where any report counts no
  `first_pass_behind_begun_holding`.
- **The bill**: the settle is billed the pass. The replay is billed one
  reader through the open pass plus the span its batch pins
  (`frame_charge.frame_cold_query_charge`, `QUERY_SOURCE_SPAN`, held to
  `options.rs`). `cold_problems` refuses either bill where it differs from the
  mirror. The cell is read against the replay's bill, the larger of the two.
- **The trial** is `runs/p18.7.6-probe/`: `cold.sh`, a `trial-<file>.txt` and
  a `report-<file>.txt` per file, and the instrument's build log. Over
  `control_zst_long_tail` the settle billed 1,077,745,138 and the replay
  1,144,854,002, the mirror's exactly. The count was 3 holding of 4 begun.
  The trial inputs were deleted. The trial checked how the leg runs; it is not
  a reading.

## What `18.7.7` inherits

- **The three holding decodes are not three unit ends.** The settle's preamble
  begins the first decode behind the frontier, holding nothing (`attach_text`).
  The replay's first read leaves that decode, which is the first holding
  count, and it then crosses two unit ends. Before attributing a peak to
  `KD227`, check which of those moves the peak sits at.
- **The cell's peak covers both arrangements**: the settle, a first pass at
  the frontier, and then the replay, which keeps the frontier's decode and
  reads behind it.
- **The span is billed, and only partly held.** The plan reads `v_smallint`
  ([18.10](roadmap-P18.10-cold-crossings-notes.md)), so its reader holds a
  batch's lines, and two bytes a row of arrays beside them. How much of
  `QUERY_SOURCE_SPAN` that is, nothing has measured; the span is billed in
  full either way. An over-bill on this cell must be accounted for against
  the span before it is read as anything about the decoders.
- **The readings** are `cd scripts && uv run measure.py --figure zstd-resident`,
  from a commit carrying this slice. They now generate `control_zst_long_tail`
  as well as `control_long`. They run past half an hour, so they are handed
  off (`.claude/skills/gosub/handoff.md`).
- **`generate_frame_input.py` moved again.** That regenerates every frame
  input, and `frame-first-pass` stays red until it is re-taken. The existing
  frame inputs' bytes are unchanged: with no `--trailing-table`, the writer is
  fed the source alone.

## Negative results

- **`control_zst_long` cannot carry the cold query.** Its one table ends the
  file, so the settle reaches the frame's end and the first pass completes
  inside it. The replay then reads through the complete index: it is the block
  path, which at `--memory 4697620480` is refused, a 1.5 GiB unit needing
  7.2 GiB. Its count was 0 holding of 1 begun
  (`trial-control_long3.txt`, over `control` as a `long` frame).
- **`first_pass_behind_begun` alone would have passed that file**: the
  preamble's decode counts 1 whatever the replay does.
