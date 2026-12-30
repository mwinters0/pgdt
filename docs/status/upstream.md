# Upstream fixes we are waiting on

A defect or limit whose fix belongs to a dependency, what we do until the fix
ships, and what to change once it does. What an entry holds, when one is
added and when it is struck are
[`.claude/skills/upstream-issue/SKILL.md`](../../.claude/skills/upstream-issue/SKILL.md);
every dependency upgrade reads it
([`.claude/skills/upgrade-deps/SKILL.md`](../../.claude/skills/upgrade-deps/SKILL.md)).
A deficiency here may also be a `KD<k>` in [`deficiencies.md`](deficiencies.md),
which keeps the mechanism's detail; this file keeps the upstream side.

Each site to revisit carries an `upstream: UF<k>` comment, and
`cd scripts && uv run upstream.py` resolves every entry to its markers and
back. **`UF1`–`UF10` are allocated, and none is reused.**
<!-- upstream-watermark: UF10 -->

## UF1 — DataFusion's ungrouped-aggregate dynamic filter loses a column's bounds

- **The issue.** In DataFusion 55.1 an ungrouped `MIN`/`MAX` query's dynamic
  filter drops a column's `MIN` side once one partition's batch holds no value
  of it, and publishes other columns' bounds while one has none, so a scan
  pruning under it answers a `MIN` too high, or NULL for a column holding
  values. Default settings meet it. Ours: `KD56`.
- **Upstream.** Issue
  [apache/datafusion#25147](https://github.com/apache/datafusion/issues/25147),
  open. Fixed by
  [apache/datafusion#25579](https://github.com/apache/datafusion/pull/25579),
  merged to `main` as `0af68188` on 2026-09-29, which covers both cases;
  [#25149](https://github.com/apache/datafusion/pull/25149), open, covers the
  typed NULL alone and is not enough. Not on `branch-55` on 2026-09-30.
- **Fixed when.** The pinned `datafusion` release contains commit `0af68188`
  or a backport of it.
- **Workaround.** Readying a session (`datafusion-pgdump`'s
  `ready_session`, `crates/datafusion-pgdump/src/session.rs`) sets
  `datafusion.optimizer.enable_aggregate_dynamic_filter_pushdown` false, a
  caller wanting it on setting it after; `pgdt sql` readies its session and
  restores the option where its environment states it. Only a readied session
  is covered: a pushed filter does not say which operator made it, so an
  aggregate's cannot be told from a TopK's and declined by the scan. A shell
  user is told what it costs to turn on in
  [`../manual/pgdt-sql.md`](../manual/pgdt-sql.md),
  "Types". Off whatever the builder's config says, since DataFusion 55.1's
  `ConfigOptions` keeps a value and not whether it was stated, so a stated
  `true` is the default `true`; and off is right for every table in the
  session, the defect being the aggregate's and met by any scan pruning under
  its filter. Rejected: patching DataFusion in this workspace, which fixes our
  builds and no consumer's; a parameter on `ready_session` saying whether to
  keep the config's value, public surface whose one use ends with this entry;
  and the library reading the option's environment variable, which overrides
  an embedder that chose not to build its config from the environment, so the
  override is `pgdt sql`'s alone. That override is the aggregate's own
  variable, not `enable_dynamic_filter_pushdown`'s, which DataFusion's
  `from_env` lets set it too: the umbrella's `true` is DataFusion's default
  and says nothing of this filter.
- **Watch.** `crates/datafusion-pgdump/tests/aggregate_bounds.rs` asserts the wrong
  answers with the filter on, and fails at the pin carrying the fix.
- **When it lands.** Drop the readying's setting, the shell's restoring of
  it and its test; turn
  `aggregate_bounds.rs`'s filter-on cases into ones asserting the answer;
  strike `KD56`, index and marker; drop the crate docs' and the manual's
  paragraphs; remove the harness's `KD56` exclusion
  (`crates/datafusion-pgdump/tests/unrepresentable.rs`, `Config::meets_kd56`); and
  turn the aggregate filter back on in
  `crates/datafusion-pgdump/tests/statistics.rs`'s `sessions()`.

## UF2 — `arrow-cast` prints a `date` or timestamp only to `262142-12-31`

- **The issue.** `arrow-cast` formats `Date32` and `Timestamp` through
  `chrono::NaiveDate`, whose calendar ends at `262142-12-31`, so DataFusion
  cannot print, or cast to text, a valid value past it (`RT21` in
  [`../design/runtime-invariants.md`](../design/runtime-invariants.md)). Ours:
  the engine tier of the unrepresentable count.
- **Upstream.** No issue or discussion found for the display side (searched
  2026-09-30: apache/arrow-rs issues and PRs for "Date32 display", "262143",
  "extended year", "chrono out of range display"; chronotope/chrono for "year
  range", "MAX_YEAR"). `chrono`'s bound is its design, the year packed into
  `NaiveDate`'s high bits. The parse side was
  [apache/arrow-rs#9960](https://github.com/apache/arrow-rs/issues/9960),
  fixed by [#9961](https://github.com/apache/arrow-rs/pull/9961)
  (`2f923f72`), already in our `arrow-cast` 59.2.0; its `display.rs` still
  converts through `chrono`.
- **Fixed when.** `arrow-cast`'s display formats a `Date32` or `Timestamp`
  without `chrono`, or `chrono`'s `NaiveDate::MAX` moves.
- **Workaround.** The typed mode reads such a value as NULL and the text mode
  as its text ([`../design/decisions.md`](../design/decisions.md), "D98");
  `pgdt query` prints it with a renderer of its own (`decode`'s
  `render_date32_into`).
- **Watch.** `every_extreme_is_held_by_arrow_or_recorded`
  (`crates/datafusion-pgdump/tests/unrepresentable.rs`), whose fixture rows sit
  either side of the bound; `RT21`'s re-verify commands.
- **When it lands.** `pgdt_model::calendar_end` reads `chrono`'s bound, so
  a display no longer through `chrono` needs it read from `arrow-cast` or the
  calendar tier retired (`decisions.md`, "D96" and "D98"); a moved bound
  refuses every cache counted under the old one, so the release note says to
  re-parse; rewrite `RT21`; the manual's "Types" names the date.

## UF3 — `RESET` cannot reach a provider's `pgdump.*` settings

- **The issue.** DataFusion 55's `ConfigOptions::reset` refuses a key outside
  `datafusion.`, and `ExtensionOptions` has no `reset`, so `RESET
  pgdump.memory` fails.
- **Upstream.** No issue, PR or discussion found (searched 2026-09-30:
  apache/datafusion issues and PRs for "RESET extension options",
  "ExtensionOptions reset", "ConfigOptions reset extension", "RESET custom
  config"). Unchanged on `main` at `0576a0b40`.
- **Fixed when.** `ExtensionOptions` gains a `reset` that
  `ConfigOptions::reset` routes an extension's key to.
- **Workaround.** `SET pgdump.memory = 0` returns to the budget's own
  allowance, as `target_partitions = 0` does to the machine's parallelism.
- **Watch.** `a_zero_allowance_returns_to_the_budgets_own`
  (`crates/datafusion-pgdump/tests/settings.rs`) asserts `RESET` fails.
- **When it lands.** Implement `reset` on `PgDumpSettings` beside `0`, and
  strike [`../design/roadmap.md`](../design/roadmap.md)'s Future item
  "`RESET` for a provider's session settings, upstream"; the test above then
  asserts `RESET` returns the setting to unstated.

## UF4 — zlib-rs's safe API cannot resume a deflate stream at a block boundary

- **The issue.** `zlib_rs::Inflate`, the engine's safe Rust API, stops at a
  block's end under `InflateFlush::Block` but says nothing of where: it has no
  `data_type` (the unused bits, whether the stop is a block boundary), no
  `prime` to start inside a byte, and no read of the window. A gzip index needs
  all three, so `pgdt-gzip-seek` reaches them through `libz-rs-sys`'s zlib C API,
  whose calls are `unsafe`. A user meets nothing; the crate carries `unsafe` a
  safe API would not need.
- **Upstream.** No issue, PR or discussion found asking for them (searched
  2026-10-22: trifectatechfoundation/zlib-rs issues and PRs for "prime",
  "data_type", "Z_BLOCK", "inflatePrime", "get_dictionary", "internal-api",
  "random access", "index"). Read in passing: #114, `Z_BLOCK` ignored by
  `inflate`, closed 2024-06-13 by PR #113; #439, `Z_BLOCK` at a member's end
  answering `Z_DATA_ERROR` in gzip mode, closed 2025-12-04 by PR #434, in
  0.5.3. Under the unstable `__internal-api` feature `inflate::prime` is safe,
  but `inflate` and `get_dictionary` are not and the stream's `data_type` is
  private. A request is drafted for the maintainer to file,
  `runs/UF4-upstream-request/issue.md`; none open on 2026-10-23.
- **Fixed when.** `zlib_rs::Inflate` answers where a `Block` stop left its
  reader (the unused bits, and whether it is a non-final block's end), primes
  bits ahead of its input, and copies its window out, in a semver-stable API.
- **Workaround.** `crates/pgdt-gzip-seek/src/zlib.rs` drives `libz-rs-sys` 0.6.8's
  `inflateInit2_`, `inflate(Z_BLOCK)`, `inflatePrime`, `inflateSetDictionary`,
  `inflateGetDictionary`, `inflateReset` and `inflateEnd`, and reads
  `zlibVersion`, behind a type whose methods are safe, and its
  `crc32_z`, `crc32_combine`, `adler32` and `adler32_combine` beside them, the crate denying `unsafe`
  everywhere else. Which engine is behind that API is
  [`../design/decisions.md`](../design/decisions.md), "D112". Rejected:
  `__internal-api`, an unstable surface still needing `unsafe` for the decode;
  `miniz_oxide`'s safe `block-boundary` API, its inflate slower than the floor
  in every regime ([`../design/measurements.md`](../design/measurements.md),
  "What serial inflate costs against the plain parse"); an inflater of our
  own, the inflater being bought ([`../design/decisions.md`](../design/decisions.md),
  "D127").
- **Watch.** None can be a test: the fix is an API appearing. The
  `upgrade-deps` skill's read of zlib-rs's `src/stable.rs` at each bump of
  `libz-rs-sys`'s `=0.6.8` pin in `crates/pgdt-gzip-seek/Cargo.toml` is the watch.
- **When it lands.** Rewrite `crates/pgdt-gzip-seek/src/zlib.rs` over
  `zlib_rs::Inflate`, name `zlib-rs` for `libz-rs-sys` in
  `crates/pgdt-gzip-seek/Cargo.toml` — its `crc32` module is safe already — and let
  `crates/pgdt-gzip-seek/src/lib.rs` `forbid` `unsafe` as `xz-seek` does, above
  the workspace's `deny`.

## UF5 — DataFusion's repartition coalescer holds a batch no reservation bills

- **The issue.** In DataFusion 55.1.0 `RepartitionExec`'s per-partition
  `SharedCoalescer` (`repartition/mod.rs`, `push_and_drain`) holds each pushed
  batch until its output batch fills or the last sender finalizes, and
  `OutputChannel::send` reserves only a completed batch, so what it holds is
  in no `MemoryReservation`. Over dense view arrays arrow-select 59.2.0 keeps
  the source's buffers by reference (`coalesce/byte_view.rs`), so a query's
  drawn line, its batch cut at the line and its draw returned at the yield
  (`../design/decisions.md`, "D159"), keeps its decoded copy resident past the
  ledger, up to one per output partition: a plan whose scan exposes fewer
  partitions than `target_partitions` meets it, as `pgdt sql` over the block
  holding the reference dump's longest line did, two decoded copies of its
  longest lines live at the peak while the ledger held almost nothing (the
  `introspect` build's block tracker, `runs/p33.31-blocks-20261117/`): `KD174`.
- **Upstream.** Issue
  [apache/datafusion#25904](https://github.com/apache/datafusion/issues/25904),
  "make `SharedCoalescer` do memory accounting for buffered batches", open,
  taken by a contributor, no PR linked; issue
  [#26166](https://github.com/apache/datafusion/issues/26166), the coalescer's
  in-progress buffers charged to no reservation, open; its PR
  [#26167](https://github.com/apache/datafusion/pull/26167) closed unmerged on
  2026-11-02 under the project's AI policy. Both issues read the copying path;
  neither names the by-reference one. Read 2026-11-17.
- **Fixed when.** The pinned `datafusion`'s `RepartitionExec` grows its output
  channel's reservation by what its coalescer holds, by-reference view
  buffers included, before it emits.
- **Workaround.** None: the replay returns a draw at the yield, and what a plan
  holds past it is past the ledger, which the margin carved above it absorbs
  on some cuts and not others: that query at a zero purge delay holds its
  `--memory` at eight readers, passes it at one, two, six and seven, by most
  at one, and holds at each with `target_partitions` at the carved count,
  which leaves no repartition above the scan
  (`runs/p33.34-delay-readers-20261118/`, `readings.txt` and `probe.sh`). The
  manual tells a user so, and that a `target_partitions` at the carved
  count leaves no repartition (`../manual/pgdt-sql.md`, "Memory"). Rejected:
  returning a draw as its copy's last reference drops, which deadlocks a
  coalescer waiting for rows the ledger withholds (D159); charging a line once
  more per plan holder, `target_partitions` copies on a plan holding none;
  disabling round-robin repartition from the provider, an embedder's session
  setting that leaves every other holder in place.
- **Watch.** No test asserts it; `upgrade-deps` reads both issues at each
  DataFusion bump.
- **When it lands.** Strike the marker at `replay`
  (`crates/pgdt-query/src/stream/replay.rs`) with `KD174` and the manual's
  account of it (`../manual/pgdt-sql.md`, "Memory") and D159's `UF5`, and
  re-take that grid's zero-delay legs; a stated pool (`--memory-limit`) is
  then what bounds it, held off the margin's ceiling (`datafusion-pgdump`'s
  `pool_limit`; `../design/decisions.md`, "D337").

## UF6 — `libmimalloc-sys` declares no constant for mimalloc v3's purge delay

- **The issue.** `libmimalloc-sys` 0.1.49 declares a dozen of mimalloc v3's
  47 `mi_option_e` entries, `mi_option_purge_delay` not among them, nor
  `mi_options_print_out`, which reads every option back by name. `pgdt` sets
  the purge delay as its default and reads it back for `--version`
  (`../design/decisions.md`, "D166"), so it compiles a C shim of its own
  against mimalloc's header to name the option, and carries a `cc`
  build-dependency for it.
- **Upstream.** No issue, PR or discussion found asking for v3's option
  constants or `mi_options_print_out` (searched
  `purpleprotocol/mimalloc_rust` issues and PRs for "purge", "option" and
  "mi_option", 2026-11-17); `master`'s `extended.rs` declares neither. Issue
  [#141](https://github.com/purpleprotocol/mimalloc_rust/issues/141), memory
  kept until `MIMALLOC_PURGE_DELAY=0`, open, is the delay's effect and asks
  for no constant. 0.1.49 is the newest release, read 2026-11-17.
- **Fixed when.** The pinned `libmimalloc-sys` declares
  `mi_option_purge_delay` for v3 (`not(feature = "v2")`).
- **Workaround.** `crates/pgdt/src/alloc/purge.c`, which `crates/pgdt/build.rs`
  compiles against the header `libmimalloc-sys` exports as
  `DEP_MIMALLOC_INCLUDE_DIR` wherever mimalloc is linked, setting the default,
  setting the delay for the block tracker's test and reading it back, called
  from `crates/pgdt/src/alloc.rs`'s `purge`: the C compiler resolves
  `mi_option_purge_delay`, so a reordered enum is followed and a renamed
  option fails the build. Rejected: an index counted by hand from
  `mimalloc.h`, which a renumbering points at another option unnoticed until
  the suite runs; finding the index at startup by counting
  `mi_options_print_out`'s lines, a printed format parsed at every start, and a
  route that reads an option but cannot set one.
- **Watch.** No test fails at the fix, which is a constant appearing;
  `upgrade-deps` reads `extended.rs` at each `libmimalloc-sys` bump.
- **When it lands.** Name the option by `libmimalloc-sys`'s constant in
  `alloc.rs`'s `purge`, calling `mi_option_set_default`, `mi_option_set` and
  `mi_option_get` through it, and drop `purge.c`, `build.rs`'s `purge_shim` and
  `pgdt`'s `cc` build-dependency.

## UF7 — `xz4rust` refuses the format's largest dictionary code

- **The issue.** `xz4rust` 0.2.3 refuses an LZMA2 dictionary property code
  above 39 (`src/decoder.rs`, `props > 39`, `UnsupportedLzmaProperties`) and
  clamps a dictionary to its own `DICT_SIZE_MAX`, 3 GiB, where `liblzma`
  admits code 40, `u32::MAX` bytes. So a block declaring it decodes under the
  `liblzma` backend and is `UnusableChain` under `xz4rust`, though only under
  a memory limit of at least 4 GiB − 1: `KD209`.
- **Upstream.** No issue, PR or discussion found: the repository's tracker
  (`codeberg.org/AlexanderSchuetz97/xz4rust`) holds no issue in any state,
  read through Codeberg's API on 2026-12-02; 0.2.3 is the newest release on
  crates.io, read the same day.
- **Fixed when.** The pinned `xz4rust` accepts property code 40 and sizes its
  dictionary past 3 GiB.
- **Workaround.** None: the `xz4rust` arm refuses the block, naming the chain
  (`Xz4rust::new`, `crates/pgdt-xz-seek/src/backend/seam.rs`). Rejected:
  refusing that code under `liblzma` too, so the backends agree, which
  refuses a valid file (`KD209`'s tradeoff).
- **Watch.** No test asserts it; `upgrade-deps` reads `xz4rust`'s
  `DICT_SIZE_MAX` and the property check at each bump.
- **When it lands.** Strike `KD209` and its marker at `Xz4rust::new`, and the
  marker of this entry beside it.

## UF8 — `xz4rust` does not check a BCJ filter's start-offset alignment

- **The issue.** `xz4rust` 0.2.3 reads a BCJ filter's start offset without
  holding it to the filter's alignment, where `liblzma` and `xz` refuse a
  misaligned one as an unsupported chain. So a handcrafted block naming a
  misaligned offset decodes under the `xz4rust` backend: `KD210`.
- **Upstream.** No issue, PR or discussion found: the repository's tracker
  (`codeberg.org/AlexanderSchuetz97/xz4rust`) holds no issue in any state,
  read through Codeberg's API on 2026-12-02; 0.2.3 is the newest release on
  crates.io, read the same day.
- **Fixed when.** The pinned `xz4rust` refuses a misaligned BCJ start offset.
- **Workaround.** None: the design leaves the chain's rules to the backend, so
  the `xz4rust` arm decodes such a block. Rejected: the check in this crate's
  arm, a second and weaker copy of a rule this design leaves to the backend
  (`../design/decisions.md`, "D228").
- **Watch.** `a_misaligned_bcj_start_offset_is_refused_only_by_liblzma`
  (`crates/pgdt-xz-seek/src/backend/seam.rs`), which fails on the release
  adding the check.
- **When it lands.** Invert or delete that test, and strike `KD210` and its
  marker on it.

## UF9 — `object_store`'s HTTP store states a request's URL whole in its errors

- **The issue.** `object_store` 0.14.2's `RetryError` prints the request's URL,
  query included, unless the request was marked sensitive
  (`src/client/retry.rs`), which its HTTP store never does
  (`src/http/client.rs`), so an error over a presigned URL prints its
  signature.
- **Upstream.** No issue, PR or discussion found for the HTTP store (searched
  2026-12-16: apache/arrow-rs-object-store issues and PRs for "sensitive",
  "redact", "presigned error message", "leak query string", "url in error").
  [#52](https://github.com/apache/arrow-rs-object-store/issues/52), Azure SAS
  tokens visible in the same errors, closed;
  [#415](https://github.com/apache/arrow-rs-object-store/issues/415), asking to
  turn the Azure store's redaction off, open. Unchanged on `main` at `ae762997`.
- **Fixed when.** The pinned `object_store`'s HTTP store marks its requests
  sensitive, or lets a caller.
- **Workaround.** `remote_failure` (`crates/pgdt-io/src/source/remote.rs`) puts
  `?…` for the query wherever the error's text spells it as the URL does, the
  server's own page echoing it included, under
  [`../design/decisions.md`](../design/decisions.md), "D87". Rejected: wording of
  our own from the error's variant, which loses the status, the retries and the
  server's page.
- **Watch.** `no_output_prints_a_url_s_query` (`crates/pgdt/tests/remote.rs`)
  asserts the URL in `object_store`'s own wording, so it fails where the store
  leaves it out.
- **When it lands.** Drop that assertion. The replacement in `remote_failure`
  stays only for a server's page echoing its request.

## UF10 — LLVM's machine outliner holds an arm64 module's machine code whole, to outline almost nothing

- **The issue.** LLVM schedules `MachineOutliner` at every optimized level for a
  target setting `SupportsDefaultOutlining`, which AArch64 does and x86-64 does
  not (`TargetPassConfig::addMachinePasses`). A module pass, it keeps every
  function's machine code live until the module's last is compiled, and by
  default outlines only from functions marked `minsize`. Under fat LTO in one
  codegen unit (`../design/decisions.md`, "D105") the module is the whole
  program, so arm64's link held about twice what x86-64's does and passed the
  release build's container (`runs/m421-arm64-link/`). A user meets nothing;
  whoever builds `pgdt` for arm64 under the shipped profile needs the memory.
- **Upstream.** Issue
  [llvm/llvm-project#247938](https://github.com/llvm/llvm-project/issues/247938),
  "MachineOutliner holds every MachineFunction in memory even when it has
  nothing to outline", open, filed 2026-12-02 over Zig's arm64 build, no
  comment and no PR linked. Unchanged in LLVM 22, which Rust 1.98.0 carries, and
  on `main` at `9b8fbbe2`. Read 2026-12-26.
- **Fixed when.** The pinned Rust's LLVM frees each function's machine code as
  it is emitted where the outliner has none to outline from, or holds only what
  it may outline.
- **Workaround.** `scripts/release.py` builds the arm64 target with `-C
  llvm-args=-enable-machine-outliner=never` (`TARGET_RUSTFLAGS`), and holds it
  to x86-64's limit (`memory_limits.BUILD_MEMORY`). What ships differs in about
  a hundred cold functions, a few kilobytes in all: std's panic, failed-assert,
  allocation-error and backtrace paths and `OnceLock`'s first initialization
  keep their code in place of calls to outlined pieces; every other function's
  instructions are the same but where the linker's Cortex-A53 workaround
  follows an address. Rejected: a larger limit, which this machine has room for
  only when nothing else runs and which every phase's code outgrows; the flag in
  a `.cargo/config.toml`, which a `RUSTFLAGS` of anyone's replaces unsaid and
  which reaches builds that need no such limit; thin LTO for arm64 alone, which
  reopens "D105".
- **Watch.** No test can: the fix is memory given back. `upgrade-deps` reads the
  issue at each move of the Rust pin; an LLVM dropping the option fails the
  arm64 build, naming it.
- **When it lands.** Drop `TARGET_RUSTFLAGS` with `Build.rustc_flags`' use of it
  and its test, once an arm64 build without it is read under `BUILD_MEMORY`; and
  the flag's mention in
  [`../design/roadmap-P59-fedora-copr-inbox.md`](../design/roadmap-P59-fedora-copr-inbox.md),
  while that file stands.
