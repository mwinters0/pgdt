# P18.5.3 — a decoder's charge below the floor: notes

What `18.5.4`, `18.7` and `18.8` inherit from refusing, at planning, a run whose
floor cannot hold one reader's decode (D288;
[`../design/roadmap-P18-zstd.md`](../design/roadmap-P18-zstd.md), "A window
wider than the spacing").

## What landed

- **`WorkerMemory::decoder`**: the part of a reader's per-worker charge no
  floor shrinks, stated by `.decoding(..)`. An indexed file states its codec's
  `lending_footprint` (`DecodeBudget::block_worker_memory`), a first pass its
  frontier decode (`Sizing::decoder_bytes`: gzip's and lz4's `DECODE_BYTES`,
  zstd's `decode_bytes(window)`); a plain file and a source recommending no
  cost state none. `Partitioning`'s advice states none either: the cut never
  needs it.
- **`Parallelism::fit` carries every reader's decode whole**: below one
  reader the budget is `cap` plus the decode, and `within_shared`'s holdings
  never take a decode off it.
- **`Arrangement::resolve` is fallible**: the floor is computed before the
  decode (`one_reader_leaves` and the room both net of the budget's one
  decode), a decode past it is `LineOutgrowsMemory` with `Holding::Decoder`,
  offset 0, `least` from `least_admitting` at no further charge, and a line is
  then held against what the decode leaves. `ramp_end` ends where the cap
  holds what one reader can shrink. `pgdt`'s `Discovered::resolve*` and
  `datafusion-pgdump`'s `ScanBudget::draw` pass the error up, `pgdt` spelling
  `--memory` and the provider `SET pgdump.memory` as for a line.
- **The below-floor note names one reader's whole charge**: the source's
  recommendation at one reader, else the footprint.
- **Tests**: `arrangement/tests.rs`'s
  `a_decode_one_reader_cannot_hold_refuses_the_run`, and a decoding request in
  `refused_requests` (`a_floor_rises_with_its_allowance`,
  `a_refusal_names_the_least_allowance_that_reads_it`); zstd's
  `a_long_windows_pass_is_refused_under_an_allowance_below_its_decode`; `pgdt`'s
  `a_long_frame_s_decode_past_one_reader_s_allowance_is_refused`. `pgdt`'s
  seven tests that read a compressed file below the refusal assert it instead
  (`a_decode_one_reader_cannot_hold_is_refused_naming_the_allowance_that_reads_it`,
  which reads the file at the least allowance it names;
  `a_parse_refusing_its_decode_scans_nothing`), state 1 GiB where the
  allowance was incidental, and `determinism.rs`'s starved legs map through
  the library at a stated budget (`starved_cache_of`).

## What `18.5.4` inherits

- **A first pass learns no floor today**: nothing hands a source its run's
  ledger (`hint_parallelism` carries a `Parallelism` alone), so a later, wider
  frame is still decoded past its charge (D287). Refusing it needs the floor
  at the source, and a ceiling on the window `pgdt_zstd_seek`'s engine admits
  before `Decoder::whole` and the history ring allocate
  (`engine.rs`, `between_frames`): after the header is read it is too late.
- **The least allowance for a wider window** is `least_admitting` at the extra
  decode, `decode_bytes(wider) − decode_bytes(charged)`: the floor is already
  net of the charged decode.

## Negative results

- **The refusal ends near 720 MiB in `pgdt` for a large-block file**, not past
  one reader's whole charge by `MEMORY_RESERVE + RETAINED_BOUND`, and below it
  for a reader charging less, whose cap's route opens first: the floor
  before the decode is the larger of what the cap and what the margin leave
  one reader, and where `within_shared` lowers the budget to the margin, the
  margin's room before the decode is the decode itself. So past that line a
  large-block file reads with its block path declined, the floor holding
  nothing beside the decode (`runs/p18.5.3-decoder-floor/band-probe.txt`). A
  `pgdt` test of the decline wants blocks of a few MiB, declined across tens of
  MiB of allowance past the refusal; the edge-case fixture's 512-byte blocks
  decline only in a sliver of it.
- **Under `pgdt`'s retained bound a compressed file is refused in a small
  container**: every compressed source states a decode, and where the floor
  is zero before it — a carved allowance whose cap, less one reader's
  shrinkable charge, the allocator's retention and the margin leave nothing —
  any decode refuses, gzip's 64 KiB included. Under that allowance a line past
  its chunk was already refused.
