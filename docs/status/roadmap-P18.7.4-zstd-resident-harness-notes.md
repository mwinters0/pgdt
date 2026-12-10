# P18.7.4 — `zstd-resident`'s harness, the first pass and the block path: notes

What `18.7.5` to `18.7.7` inherit. `18.7.4` was split
([`history/2026-12-10.md`](history/2026-12-10.md), "18.7.4 split: the harness in
three, its readings after"): this row built the figure's first-pass and
block-path legs, and the figure waits in `register.UNTAKEN`. It takes no
reading.

## What landed

- **`zstd-resident`** (`scripts/measurement/figures/zstd_resident.py`): each
  file's first pass at one worker (`shapes.ZRSS_PASS`), and its block path, a
  strict `parse` over the cache an untimed default `parse` wrote in the same
  container (`ZRSS_BLOCK` at 1, 4 and 24 readers, `ZRSS_LONG` at one and
  three), every leg paired with its gate twin. Three files: `control_zst`,
  `control_zst_long` and `control_lz4_cli`, each swept alone on tmpfs.
- **The charge mirror**, `scripts/measurement/frame_charge.py`: a zstd and an
  lz4 decode, a first pass, a block-decoding reader, each file's terms read off
  the header its generator holds it to. Its constants are held to the source
  by `test_zstd_resident.py`, and its bills to the trial runs in
  `runs/p18.7.4-probe/` (`trial.sh`; `trial-default.txt`, `trial-long.txt`).
  Every bill there was the mirror's exactly.
- **The block cell's unit is read off its bill** (`solved_unit`,
  `unit_problem`): where a checkpoint lands decides the largest unit, and no
  constant states it. Every count of one file must solve to one integral unit
  within a few blocks of the spacing. In the trials every unit solved to its
  spacing exactly.
- **Inputs**: `generate_frame_input.py` writes `zstd-long`, `pg_dump`'s
  `zstd:long` header, held to the 16 to 18 fixtures. It also writes
  `lz4-cli`, the `lz4` CLI's default frame, with the header `lz4` 1.11.1
  writes. `control_long` is `control`'s generator at six `long` units and a
  sixth. `long_units_problem` asserts it before the sweep.
- **`parsing.parse_cli_resolution`** reads the CLI's `resolved the
  arrangement` line into `cli_resolved_jobs` and `cli_resolved_budget`. A
  strict parse over a complete cache prints no `scan started`, so this line is
  the only place it states its arrangement.

## What `18.7.5` to `18.7.7` inherit

- **The CLI's `jobs=` is the stated count, even when the allowance lowers it.**
  Only the bill and the leader's `scan arrangement` line show the lowering
  (`trial-long.txt`, `--jobs 4` over a `long` frame). `cell_problems` refuses
  that cell on those two lines, never on `jobs=`.
- **A metadata-level cache is enough for the strict check.** Its strict parse
  re-read every block (`check of blocks … complete blocks=1`), so no leg
  gathers statistics and none joins `GATHERING_FAMILIES`.
- **The `long` cells' allowance** (`ZRSS_LONG_BUDGET`, `long_allowance_problem`)
  holds three readers and not four, inside a `ZRSS_LONG_MEMORY` container under
  `MAX_FRACTION`. A resumed pass and a cold `query` over the `long` frame can
  run under it.
- **No shape interrupts a run today.** `18.7.5`'s builder must be stopped past
  its first checkpoint inside the leg's own script, and its resumed run's
  `first pass started, resuming from a saved checkpoint` line read for the
  checkpoint (`first_pass.rs`, `announce`). `parse_first_pass` reads that
  line's worker count only.
- **The readings** are `cd scripts && uv run measure.py --figure zstd-resident`,
  from a commit carrying `18.7.6`. They generate `control_long` first, and run
  past half an hour, so they are handed off
  (`.claude/skills/gosub/handoff.md`).
- **`frame-first-pass` reads red** until it is re-taken: `generate_frame_input.py`
  is on its edge. `control_zst`'s and `control_lz4`'s bytes are unchanged.
  `_write_zstd` now sets the level through `ZstdCompressionParameters`, and a
  sample came out byte-identical to the old writer's.

## Negative results

- **The `lz4` CLI 1.11.1's frame is not this script's byte for byte.** The
  bundled liblz4 is 1.9.4, so only the header is held to the CLI's.
