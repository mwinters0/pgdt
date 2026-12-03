# P48.6 — The figures taken: notes

Slice 48.6 of [`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md). `xzseek-backend`, `xzseek-checks`
and `xzseek-decoder-reuse` were each taken at `4cc22f22` in a sitting of its own, on an idle machine, and folded into
[`measurements.md`](measurements.md) after the gzip figures, each marker naming that commit; the register moved them
from `UNTAKEN` into `FIGURES`, which is empty again, and `test_xzseek.py` holds them there. The sittings are
`runs/measure-20261203T101602/`, `runs/measure-20261203T101644/` and `runs/measure-20261203T101824/`, their logs
`runs/p48.6-xzseek-20261203/`.

## What the wrap inherits

- **Every harvested entry citing a figure now resolves to a reading, and each reading bears its entry out**: D227's
  default backend, D269's rejection of `crc` for the default build, and D232's per-block decoder with reuse kept a
  `--cfg`. None reopens, and no entry's text changed; D232's "Reopens" still names a re-take that prices the whole
  allocation, which this one, counting user space alone, is not.
- **Every P48 box is ticked**; the wrap is the next change.

## Negative results

- **The apparatus lines' I/O stall sits above a warm figure's usual, and reads nothing of the decode**: it is the
  machine's pressure over a window holding the container's start, and no rep's wall clock follows it
  (`measurements.md`, "Which backend `pgdt-xz-seek` decodes through"). It is ungated in the warm regime by design
  (`machine_state.CONTENTION_LIMITS`).
- **Three quantities stay unattributed**, each said so beside its table: why `xz4rust` retires instructions more
  slowly than `liblzma`; why the fast CRC32 costs more a byte than the fast CRC64; and what the reuse difference is
  made of, whose per-construction rate is consistent with D232's zeroing account but confirmed by nothing here. A
  profile of the legs would name each; no decision waits on one.
- **The counter's agreement across builds and sittings is stability, not independence**: the pairs it is read over
  share the whole apparatus (`.claude/skills/evidence/SKILL.md`, rule 3).
