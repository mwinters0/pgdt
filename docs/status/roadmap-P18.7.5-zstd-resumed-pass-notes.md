# P18.7.5 — `zstd-resident`'s resumed pass: notes

What `18.7.6` and `18.7.7` inherit. This slice built one leg of the figure. The
figure still waits in `register.UNTAKEN`, and the slice takes no reading.

## What landed

- **`shapes.ZRSS_RESUMED`**, the `long` frame's first pass timed over a cache
  its builder saved when stopped. The table calls it "resumed pass". It is
  billed as `ZRSS_PASS` is (`zstd_resident.PASS_LEGS`), in the figure's own
  container under `GZPASS_BUDGET`, and has a gate twin like every leg.
- **`shapes.stopped_builder`**: the builder is backgrounded, and `SPILLED`
  waits until the builder holds an unnamed file in `/tmp` with bytes in it.
  That file is the spill file (`first_pass/spill.rs`), made at the first
  window holding any bytes, and only a checkpoint past the frame's start
  carries one. `STOPPED_GATE` then sends `SIGTERM` and admits the timed run
  only on `128 + 15`, which is what `pgdt` exits with once it has saved. The
  whole builder is one `{ …; }` group joined by `BUILDER_END`'s `&&`, so the
  builder-join test admits it by its gate (`test_shapes.py`,
  `unjoined_builder`).
- **`parsing.parse_first_pass`** now reads the checkpoint a resumed started
  line names, as `first_pass_checkpoint`. `cell_problems` refuses three
  things: a resumed leg that names no checkpoint, one that names checkpoint 0,
  and a fresh first pass that names any.
- **The trial** is `runs/p18.7.5-probe/`: `resumed.sh` is the leg's script
  with host paths, and `trial.txt` its output. It ran over `control` written
  as a `long` frame, with the release-image `pgdt` from 18.7.4's trial. The
  builder was stopped just past checkpoint 1. The timed run resumed at
  `checkpoint=1` and billed the mirror's pass exactly
  (`test_zstd_resident.py`'s `STATED_BILLS`). The trial input was deleted.
  The trial checked how the leg runs; it is not a reading.

## What `18.7.6` and `18.7.7` inherit

- **The resumed run reads behind its frontier before it reaches it.** The
  trial's plaintext, `control`, is one `COPY` block, so the map's watermark
  stayed at that block's start. The timed run's scan restarted there
  (`resumed_from=425`) while its pass resumed at checkpoint 1. `control_long`
  comes from the same generator and seed, so it is expected to behave the
  same way. The timed run decodes unit 0 behind the frontier first, then
  continues from the resumed decode. Its peak can therefore hold a
  behind decode beside the resumed frontier's. Both decodes are in the pass's
  charge. `18.7.7` must account for both before it attributes the leg's
  remainder to the fourth window `KD226` names.
- **The poll relies on the cache sitting in `/tmp`**: `SPILLED` matches
  `/tmp/`, which is where `--cache /tmp/x.pgdt` puts the spill file. A leg
  that moves the cache must move the pattern too.

## Negative results

- **`kill -0` cannot tell an exited builder from a running one.** It answers
  for a zombie, so a builder that finished before placing a window would have
  left the wait spinning. `SPILLED` reads the state in `/proc/$p/stat`
  instead, and a test runs a builder that ends first.
