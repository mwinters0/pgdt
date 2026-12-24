# P56 — What a run's readers hold, owned by the opened dump: notes

What P50 and the phases after it inherit, and what the spec does not say. The decisions are
[`../design/decisions.md`](../design/decisions.md), D326 and D327, with D5, D162, D322 and D324 rewritten to the owner;
the spec is [`../design/roadmap-P56-one-owner.md`](../design/roadmap-P56-one-owner.md). The slice notes this
consolidates are in git at `ac072472`.

## What P50 and the phases after it build on

- **The owner is `pgdt_io::Holdings`** (`source/holdings.rs`): the runs and parks (`Seats`), the read size, the wait
  policy, and two pools each made lazily — `stored`, which every `LocalFileSource` built over it reads into (the plain
  file, `toc.dat`, a directory's entry files, a custom archive's framed reads), and `plaintext`, an archive entry's,
  taken at its first synchronous read. What a compressed source holds — its budget's pools, its parcel cache and
  standing decoders, a first pass's chunk pool — is held through `Held`, told under the lock `Seats` changes under.
- **A source and its owner are one value, `OwnedSource`** (`source/holdings/owned.rs`), made four ways: `from`/`built`
  for a source built over an owner (the sealed `BuiltOver`), `wrap`/`wrapped` for a wrapper, `ownerless` for a type
  declaring `Ownerless` (the suite's in-memory sources; a plain remote object is paired so by `Recognized::alone`),
  and `unseated`, behind `test-support`, for an oracle or a test seating a pool apart. Every boundary passing the two
  together takes it: `open_source`, `Opened`, a pass's read context, a plan's block sources, a reader thread, a scan,
  the width probe and the guards.
- **`Ownerless` and `wrap` state contracts nothing checks**; whether an embedder may implement a source at all is the
  public-surface sweep's ([`../design/roadmap.md`](../design/roadmap.md), "Future — wanted, unscheduled").
- **`ByteRangeSource` carries no pool hint.** The guards (`RegisteredRun`, `ParkedReader`) tell the owner, and the
  source's own readers through `Sealed::readers`, which only an archive's compressed entry answers (its decode and the
  `Seats` of its readers); `announce_read_loop` and `granting_wait` state read size and wait to the owner. The hints
  left govern a source's own decode or transport: what an entry's decode holds, the floor, the cancellation, the
  in-flight identity.
- **The hand-over replays nothing**: the indexed source is built over the pass's owner, sized as it is built, and reads
  the pass's `Arc<DumpFile>` (`with_index_in`), so a file renamed over during its pass is read as opened.
- **lz4's and zstd's first passes are `first_pass/serial/`'s `Pass<C: SerialCodec>`**, each adapter's part in
  `<codec>/first_pass/serial.rs`; gzip's stays apart.
- **What an owner is told is read by tapping it** (`Holdings::tap`, `internal::Told`), what is alive by the census
  (`internal::pool_census`), both `test-support`. `crates/pgdt-query/tests/bills.rs` pins each kind of read's bill and
  pools; a change moving a pool rewrites its line, falling.

## What the pins show

- **A custom archive's query over seven entries holds two pools where it held 1 + 7, a directory's of gzip files two
  where it held 1 + 14**, both at the run's bound from the parse on; a plain file's and a tar's one, a first pass's file
  three after its hand-over, an `.xz` file's two, unchanged. No run's bill moved.

## Negative results

- **A first pass's chunk pool and its indexed source's stay two**: a fetched indexed source's never waits
  (`FetchedCompressedSource::budget`) and a pass's takes the loop's grant, so one pool would need two policies (D327).
- **A custom archive's framed reads share the stored pool with its chunk-sized reads**, a framed read taking a free
  chunk where no framed buffer fits; D327's Reopens names the figure that would move it.
- **An oracle's pair is unseated, so what its loops state reaches a fresh owner, and its unseated entry keeps its decode
  until it drops**, which changes what it holds, never what it reads.
- **The two `resumed` constructors in lz4's and zstd's adapters keep like bodies**, each refusing in its leaf crate's
  own error; a hook for the refusal would make them one.
- *Rejected:* recording at reads what the owner holds, in place of a tap: a run registering and reading nothing goes
  unseen, and the order of what was told is lost.

## What the phase's price reads

One sitting of two builds, `d712d814` against `4a9aa2d5`, the commit P56's spec landed on, over every figure the
phase's diff made stale but `reserve` (`runs/p56-wrap-sitting-20261222-1939/`, its `READING.md` and `separation.txt`;
the readings `runs/measure-20261222T200032/`). **The cells slower by 5% or more do not block the wrap**, by the
maintainer's word; each is accepted and unattributed.

- **No run's bill rises.** Every bill in `gzip-resident` and `zstd-resident` is the published table's, byte for byte,
  and their over-bills the cells already published; `crates/pgdt-query/tests/bills.rs` passes.
- **A long `bytea` line is parsed slower, at every length**: `long-line-resident`'s and `purge-delay-resident`'s
  pgdt cells over `long_bytea_*` about 8–10% in a `parse` and 12–16% in a strict one, every pair; every other type
  over the same lengths is level or faster, and the DataFusion CLI's `long_int8array_*` query 4–9% slower. A constant
  share of the length, so a per-byte cost, under a diff touching no decoder (`pgdt-codec`, `pgdt-core` and
  `Cargo.lock` unchanged between the two): **unattributed**, code placement in the shipped build ranked first by that
  shape and named by nothing. `measure.py --count-pair 4a9aa2d5..d712d814` over a `long_bytea` strict parse would say
  whether it is instructions.
- **Warm runs over many blocks are slower**: `per-block-quadratic`'s cache-writing parse 6–20% over two reps a cell,
  `peak-rss` at 4000 blocks 9%, two `rss-attribution` cells 6–9%, `map-only`'s no-match query at 2000 blocks 5%. The
  phase moved `block_source`, the mapping pass and the replay, so a cost per block is a candidate the code could name;
  **unaccounted**.
- **Scattered**: `purge-delay`'s DataFusion CLI query at 24 jobs, a cell of wide spread, and `zstd-resident`'s lz4
  parcel path at 24 readers, 7%.
- **The scan figures are level**: every `scan-throughput-*` and `parallel-scan-throughput` cell within 3% either way.
- **An archive's pools falling to two are timed by no figure**, the register holding no archive shape; it is P50's
  ([`../design/roadmap-P50-archive-speed-inbox.md`](../design/roadmap-P50-archive-speed-inbox.md), "No figure reads an
  archive").
