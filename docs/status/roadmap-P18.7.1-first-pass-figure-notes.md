# P18.7.1 — the first-pass figure: notes

What the round taking the readings inherits. The instrument landed; nothing
is read, shipped or removed, and no `D<k>` is written
([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Which
thread a serial pass decodes on").

## What landed

- **`first-pass-thread`**, in `register.UNTAKEN` (`measurement/figures/first_pass_thread.py`):
  `pgdt parse` of `control_zst` and `control_lz4` off tmpfs and cold off the
  NVMe, the SATA SSD and the HDD, on the shipped build and on
  `first-pass-lead`'s (`leg_binaries.ensure_lead_binary`, binary
  `lead:first-pass-lead`), each at `--jobs 1` and `--jobs 4`
  (`shapes.FIRST_PASS_FAMILY`), under `GZPASS_BUDGET` in `GZPASS_MEMORY`;
  the plain `parse` of `control` on tmpfs beside them, one sweep. Each run is
  held to its own `scan started` and `first pass started` lines:
  `parse_first_pass` now says `first_pass_leads` where a pass decodes ahead.
- **The rule, written before any reading** (`lead_outcome`, `lead_verdict`):
  pairs by rep at `gzip-first-pass`'s bar (`gzpass_beats`) at `--jobs 4`; the
  one-worker rows, where neither build leads, are the control, and a cell not
  level there settles nothing; the thread ahead ships where it beats the
  reader's thread at every file and device, is removed where it beats it at
  none, and anything between is the maintainer's. **The spec's rule has since
  moved** (below).
- **The inputs**, `generate_frame_input.py`: `control` as the one frame
  `pg_dump --compress=zstd|lz4` writes at its default level, through the
  libzstd and liblz4 `pyproject.toml`'s pinned `zstandard` and `lz4` bundle,
  its header held to the `compress-zstd` and `compress-lz4` fixtures'.
- **`register.FIRST_PASS_SHELL`**, the shell 18.2 drew out of `deflate/`, now
  in `GZIP_READ` too: the gzip figures had declared none of it, so `--stale`
  could not see a change to their first pass.

## What the readings round inherits

- **The rule, brought to the spec's first**
  ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "Which
  thread a serial pass decodes on"): `FIRST_PASS_JOBS` `(1, 2, 4)`, each
  (file, device, count) past one a cell; `lead_verdict` shipping where the
  lead wins a cell and is beaten at none; each leg's `resolved_budget` shown
  beside its cell. The comments claiming the one-worker rows read layout
  alone, and four one arrangement, go: the lead's build charges each worker
  a unit at every count, one included
  ([2026-12-10](history/2026-12-10.md), "Decisions reviewed: 18.7.1, the
  first-pass figure's rule").
- **The command**: `cd scripts && uv run measure.py --figure first-pass-thread`,
  from a commit carrying this round's harness; that round moves the figure
  from `UNTAKEN` to `FIGURES` and its section into `measurements.md`. A dry run
  reaches every leg and renders.
- **What the sitting does first**: generates both frames (not yet generated),
  stages them to the NVMe and the HDD, and builds the lead's leg in its own
  target dir, a cold build; then seven reps of 49 legs once the rule moves,
  36 of them cold, the HDD's reading a frame's whole compressed length each. Expect over
  half an hour: hand it off detached per `gosub`.
- **Removing the loser** is listed in
  [`roadmap-P18.7-lead-notes.md`](roadmap-P18.7-lead-notes.md); the harness's
  part is `LEAD_*` in `leg_binaries.py`, the figure's binary and rule, and
  the feature's `check.py` entry and `version.rs` marker.
- **The frames are `pg_dump`'s shape, not necessarily its bytes**: its
  parameters and header, written by the pinned libraries, where `pg_dump`'s
  build links its distribution's (Debian's liblz4 is not the 1.9.4 `lz4`
  bundles). What the figure prices is a decode, which the frame's parameters
  decide.
