# P48 notes — the `.xz` addressing layer is ours

What the phase leaves the next one, and what it tried and refused. The spec is
[`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md); the mechanisms' decisions are
[`decisions/xz.md`](decisions/xz.md), D212–D279, the external guarantees [`xz-invariants.md`](xz-invariants.md),
XZ1–XZ26, the four packages' parts [`concepts.md`](concepts.md). The per-slice notes went at the wrap and git holds
them at `6a44b095`: 48.1's and 48.2's carry the whole mapping, each archive handle to its handle here or struck, with
what the blind read changed in each. The archive's original text is the checkout `CLAUDE.local.md`, "The `xz-seek`
archive" names. The phase owned no `(b)` entry at its wrap: KD208–KD222 are `(a)` or `(c)`.

## What the next phase inherits

### P47

- **`pgdt-io` decodes `BlockTask`s on its own workers** (D12), never through `read_range`'s pool, which serves the
  general-purpose crate. A fix moving decode onto the reading thread changes `pgdt-io`'s `xz.rs` and may change the
  task's contract; the pool is not on that path, and KD221 is not P47's.
- **The crate is ours to change** (D14): no request to another repository, no vendored copy, and its source is read by
  `check.py`, `concepts.py`, `module_graph.py` and `file_limits.py` like any member's.

### Whoever touches the crate's build

- **The harness builds only with a backend named for it** (D266), so `check.py` names `pgdt-xz-seek/default` wherever
  a cargo run selects it by `-p` (`NAMED_FEATURES`). A default feature in the harness turning the library's on was
  refused: it is the passthrough D266 rejects, and it would put `liblzma` back into the pure build's lint.
- **The pure build is a `tested` feature set** (`FEATURE_BUILDS`), its graph held by `scripts/unsafe_free.py`. Only a
  set offered to an embedder is `tested`; the allocator, engine and profile legs stay lint-only.
- **`pgdt_xz_seek_decoder_reuse` is declared in `[workspace.lints.rust]`**, a member inheriting the workspace's lints
  being unable to declare a `check-cfg` of its own; an extraction re-declares it in the package's manifest, which
  the crate's README says under "Extracting it".
- **No byte a cache persists moved**: `SeekTable`'s serde form is the archive's, so a field change is a
  `CACHE_FORMAT_VERSION` bump (D220).
- **Left as strings, not citations**: the `FIXTURES` descriptions' `R5`–`R7`, requirement handles of
  [`historical/xz-seek-initial.md`](historical/xz-seek-initial.md); the corpus stamps' `fixtures-gen`, a rename
  rebuilding the corpus for nothing; `build_into`'s row numbers, which count that document's fixture table.
- **Two checks skip a record of what was**: `test_source_dirs` reads no dated entry or phase spec
  (`RECORDS_WHAT_WAS`), and `citations.py` reads nothing under `docs/design/historical/` (`FROZEN_DIR`), whose
  imported `initial.md` cites a section of its own tree's `process.md`.

## What the harvest refused

- **Struck from the archive's register**: its `D14`, a register's scope, now `xz-invariants.md`'s header; its
  standing "Pre-1.0", this repo's rule binding every member; "The name is `xz-seek`", an extraction re-deciding it.
- **Retired figures**: `F0`, the archive apparatus's own gate, this repo's apparatus governing a reading here; `F3`,
  what `--block-size` costs a positioned read, producer guidance no decision rests on; `F5`, the pool's coordination
  bound, D256 and D277 resting on state assertions and `pgdt-io` decoding outside the pool. The spec named `F0`, `F2`,
  `F3`, `F4` for porting; 48.1's reads moved the cited set to `F1`, `F2`, `F4`, which are `xzseek-backend`,
  `xzseek-checks` and `xzseek-decoder-reuse`.
- **No at-scale reading stands for the moved crate**: the archive's "Correctness at scale" was taken at commits no tree
  here holds, so the corpus pass (`crates/pgdt-xz-seek-harness/src/bin/corpus.rs`) is what a change is confirmed
  against, when next run.
- **Struck sketches**: an opt-in decoded-block cache and a verify-before-return mode (`pgdt-io` retains blocks itself,
  D15, and `read_range` verifies before handing over, D241); where an eighth worker's throughput goes, a question of
  the pool `pgdt` does not decode through; a sibling crate for gzip and zstd, built as `pgdt-gzip-seek` (D127) and
  P18's for zstd.
- **The archive's 181 commits were not imported**: their messages cite its own `D<k>`, `P<k>` and slice numbers, a
  second meaning for each here.

## What the figures leave unread

- **Three quantities are unattributed**, each said so beside its table in `measurements.md`: why `xz4rust` retires
  instructions more slowly than `liblzma`; why the fast CRC32 costs more a byte than the fast CRC64; and what the reuse
  difference is made of. A profile of the legs would name each; no decision waits on one.
- **The reuse figure states a difference and its share of the read, not a saving a block**: `read-all` reports no block
  count, and dividing by the one the recipe implies would restate a constant. It prices the user-space half of the
  allocation only, glibc's threshold deciding whether a dictionary's zeroing is counted (D232's "Reopens").
- **The checks figure's per-byte cost is a cross-input subtraction**, each check less `none` under one build, so the
  four files are one sweep and the three pairs are declared (`Figure.subtracts`).
- **The counter's agreement across builds and sittings is stability, not independence**: the pairs share the whole
  apparatus (`.claude/skills/evidence/SKILL.md`, rule 3).

## What the module tree refused

- **No crate question**: the tree splits by concept inside one leaf, and nothing points at a second crate.
- **The footprint is `plan`'s**, neither `Layout`'s nor `decode`'s: `RangePlan` reads `max_dict_over` too, so under
  `layout` the range form would be read upward, and `decode` decodes without pricing. `INPUT_CHUNK` stays `decode`'s,
  the decode's read size, which the footprint charges.
- **A parent's doc links into its children stay code spans**: a link from a parent to a child that reads it runs
  against the edges, which `module_graph.py --docs` would list.
