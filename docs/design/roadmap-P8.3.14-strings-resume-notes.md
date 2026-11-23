# P8.3.14 — The dump's `standard_conforming_strings` across a resume: notes

Slice 8.3.14 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). A
cache-format bump (`CACHE_FORMAT_VERSION` 95): the map records the setting at
its frontier (D176).

## What the next slices inherit

- **`DumpIndex::standard_strings` is the setting at `scanned_through`**, a
  `StandardStrings` (`On` by default, as a file stating none reads), moved
  with it at every site that moves it: the prepass's end (`Preamble`, which
  `scan_preamble` now returns in place of a tuple, read by `map_file`, a cold
  query's pass and `preamble_only`), a spliced `COPY` block's end
  (`close_copy_block`) and the file's end, the eager pass's included. A run's
  end moves neither, no splice riding it.
- **`map_forward` resumes under it**, so the forward pass after the prepass —
  every mapping pass, a cold query's too — and one resumed from an
  interrupted cache read a run's values, and any hand-written `\'` past the
  first block, under the file's setting.
- **A replay resuming in a run still restarts at `on`**
  (`Scanner::resume`): `8.5`'s segments start at a run's header or a
  checkpoint, which no frontier describes. The spec's checkpoints are tuple
  starts "at which the lexer's state is known", the setting part of that
  state, so a run's own lands with `8.4`'s checkpoints or `8.5`'s reader, as
  D176's `Rejected` line says; `StandardStrings` is the type for it.
- **`scan` returns `Scanned`**, where it stopped and the setting there,
  `reached` being the `Option<u64>` it returned before.

## Negative results

- **Nothing persisted held the setting before**: no span records a `SET`
  (`SpanBody` has no variant for one), so it could not be derived from the
  map, and a database's preamble setting misses a later hand-written `SET`.
