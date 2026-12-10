# P18.7.1 — the first-pass figure: notes

What `18.7.2` and a reader of D295 inherit. The figure was taken and the spec's
rule applied ([`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md),
"Which thread a serial pass decodes on"): the reader's thread stands and the
thread ahead is removed ([`../design/decisions.md`](../design/decisions.md),
"D295"; [`../design/measurements.md`](../design/measurements.md), "Which thread
a zstd or lz4 first pass decodes on").

## What landed

- **`first-pass-thread`, taken at `448015db`** and moved into
  `register.FIGURES`, its section the sitting's tables and what they say
  (`runs/measure-20261210T054219/`, `raw.json` beside `tables.md`).
- **The lead removed**: `first_pass/lead.rs` and its tests, `Sizing::leads`, the
  shell's arms and `default_workers`'s and `default_worker_memory`'s, the
  `first-pass-lead` feature in both manifests, `pgdt --version`'s marker and
  `check.py`'s linted build — the crate half of `ce2e7f72` reversed but for its
  `KD` re-pointing, so a zstd or lz4 pass's `task_bytes` is none again. Each
  codec's pass cites D295 at "The frontier is serial".
- **The harness's half**: `LEAD_*` and `ensure_lead_binary` in `leg_binaries.py`,
  `timing.py`'s `lead:` binary, `parsing.py`'s `first_pass_leads`, and the
  figure's leg, `lead_outcome` and `lead_verdict`. The figure now takes the
  shipped build alone, its family renamed `parse-frame-jobs-`, until `M380`
  splits it into the sitting's record and a figure of the shipped pass
  ([`out-of-band.md`](out-of-band.md)).

## What `18.7.2` inherits

- **The frames and their stand-in are the register's**: `inputs.FRAME_INPUTS`
  and `generate_frame_input.py` write `control` as `pg_dump`'s one default-level
  zstd and lz4 frame, staged on every device; `zstd-resident` can read them
  rather than generate its own.
- **A frame's pass charges a worker its decodes alone** again, `task_bytes`
  none, so the charge `KD227` is read against is the shipped one.

## Negative results

- **The thread ahead had little to hide**: the plain scan's user CPU is a small
  share of either pass, the rest being the decode or, for lz4 off the SATA SSD
  and the HDD, the device's read; and the lead's queue cost about as much CPU as
  that share (the section's account).
- **One control came within the bar of voiding the figure**, zstd off the NVMe
  at one worker; and lz4 on tmpfs leans toward the thread ahead under the bar,
  part of it layout. Neither moves the verdict, the rule having been fixed
  before the sitting.
- **Unattributed: what a zstd pass's CPU is spent on**, decoding at about a
  fifth of lz4's rate on tmpfs. No figure reads libzstd's own decode of the
  frame beside D286's walk; a profile of one zstd leg would divide them.
- **A session under a `PrivateTmp` unit takes an NVMe figure only through
  PID 1's mount namespace** (history 2026-12-10, "18.7.1: the first-pass
  figure's readings, detached"), the wrapper in
  `runs/first-pass-thread-20261210-0545/HANDOFF.md`.
