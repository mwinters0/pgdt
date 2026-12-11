# P18.12 — `zstd-resident`'s count floors read crossings: notes

What `18.8` and the next `zstd-resident` sitting inherit. No figure was
taken; the figure's cells stay stale against this commit, which is the
normal state for a figure (`CLAUDE.md`'s `measurements.md` trigger).

## What landed

- **A third `introspect` count, `first_pass_behind_crossed`**: the unit ends
  a read behind a first pass's frontier crossed from a closed unit into the
  next (`pgdt_core::internal::behind_crossed`). It is called in the
  `Filled::UnitEnded` arm of each codec's `serve_behind`, in `zstd`, `lz4`
  and `deflate`'s `first_pass/pass.rs`. The drain a leaving read runs to
  compare a closed unit's check reaches `UnitEnded` too, and is no crossing:
  the read has landed elsewhere, and its decode is begun by `Leaving::For`.
- **The three codec tests assert a crossing** beside their decodes begun
  and the zero holding count.
- **`zstd-resident`'s floors are on the crossings.** The cold query must
  cross its table's geometric crossings (`cold_crossings`) and the resumed
  pass `RESUMED_CROSSED`, one; both still refuse any decode begun holding
  the one it left. Each count is rendered as its crossings with the decodes
  begun beside them (`counts_text`). The stand-ins report what the probe
  counted.

## The counted runs

Taken by hand on the `introspect` build of this tree, before the floors
landed, each the harness's own shell (`shapes._script`) with its paths
filled in, in `contained.py`'s 6 GiB container, over the measure cache's
inputs (`runs/p18.12-probe/`: `cold.{sh,txt,report}`,
`resumed.{sh,txt,report}`). They are counts, not a figure.

- **The cold query** crossed 2 unit ends behind the frontier, of 4 decodes
  begun, none holding another: `control`'s two geometric crossings exactly.
- **The resumed pass** crossed 1, of 2 begun, none holding another. It
  resumed at checkpoint 1. So a read starting at the map's watermark in a
  closed unit, and running on past its end, reaches the `UnitEnded` arm,
  which the review asked these runs to show.
- **Each floor is met with no margin.** A cold run crossing one end fewer
  than its geometry refuses the figure, as the spec asks. So does a resumed
  run that reaches the open unit through a read landing there rather than
  running on into it. Neither happened here.
- **The resumed input is no longer 18.7.5's.** `control_zst_long` is now
  9,932,112,997 bytes in seven units, at least `inputs.ZSTD_LONG_UNITS`
  whole, where the 18.7.5 probe read a 3 GiB file of three. Its builder
  stopped at the same checkpoint, 1.

## What a sitting inherits

- **The readings** are `cd scripts && uv run measure.py --figure
  zstd-resident`, from a commit carrying this slice, handed off as 18.7.6's
  notes say. The counted legs run first, so a floor these runs did not meet
  refuses the figure before any timed leg.
