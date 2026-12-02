# P48.1 — The decisions harvested: notes

Slice 48.1 of [`roadmap-P48-xz-seek-adoption.md`](roadmap-P48-xz-seek-adoption.md). No code. `xz-seek`'s `D1`–`D71`
and the seventeen "Standing decisions" of its `roadmap.md`, at `28bfc22`, each read blind against its code by a reader
given only the code and the entry, then kept, folded or struck here. The archive holds every original text, its path
in `CLAUDE.local.md`, "The `xz-seek` archive".

**The archive's handles are written `xzD<k>`, `xzI<n>`, `xzKD<k>` and `xzF<k>` here**, so no check reads one as ours.
In the entries below an invariant is already `XZ<n>`, its number kept (the spec, "Decisions"); `xzKD<k>` and `xzF<k>`
stand until 48.2 maps them, and 48.3 writes the mapped handle as it lands each entry. `xzKD-new-a` and `xzKD-new-b`
are deficiencies this read found, for 48.2 to allocate ("What 48.2 inherits").

## The mapping

Kept entries take `D212`–`D279`, in the archive's topic order. A row naming two sources is a fold; "struck" names where
its content went, if anywhere.

| Archive | Here | Reason, where the read changed the text |
|---|---|---|
| xzD1, standing "The compressed bytes arrive through `CompressedSource`" | D212 | The standing text's "the parallel entry point *will* ask" is stale: `read_range` asks `Clone + Send + 'static`. Its `io::Error` call joins D212; its `slice_at` clauses join D213; its list of shipped impls is mechanism |
| xzD2 | D213 | |
| xzD3 | D265 | Folded: the declining wrapper's home is a consequence of the harness cycle |
| xzD4 | D214 | `new(base..end, ..)` cut, a rejection nobody would propose |
| xzD5 | D215 | Only `Window<Vec<u8>>` is built; the `Arc` and `Bytes` backings are now stated as what the shape admits, not as built |
| xzD6, xzD71 | D216 | One claim, the walk's floor, in two entries. "One read a stream plus one" omitted the magic read (`tests/walk.rs`, `walk_reads`); "no stride was ever confirmed over the real corpus" cites no figure and is cut |
| xzD7 | D217 | Takes the standing "Errors" text's account of `IndexInconsistent`; "an eleventh variant" counted an older taxonomy |
| xzD64, standing "The crate fetches nothing" | D218 | The standing text gave the `u64` to "the reader's table constructor"; it is `Builder::layout`'s, `open_with_table` still asks `size()`. "The local read count is unchanged" compared against a state the code cannot show, and is cut |
| xzD65 | D219 | A supply after the walk finished panics too (`walk.rs`, `supply`'s doc), which xzD64 called "not a state the protocol has". Its evidence's release arm runs in no debug gate (xzKD-new-c) |
| xzD8 | D221 | The derivation is `unpadded_size`, not `total_size` (a method, and a column); the evidence is `tests/walk.rs`'s diff, not `tests/oracle.rs`, the oracle's self-test |
| xzD9 | D222 | |
| xzD10 | D223 | "One header read per stream": the first block header rides the stream header's read |
| xzD11, standing "Shape and cost are queries on the table" | D226 | xzD11 said the reader forwards no "shape and cost" query, while it forwards `Layout`'s seven, two of them costs; the entry now says which. An accessor for a block's uncompressed length is spent, `uncompressed_range()` existing |
| xzD12 | D224 | |
| xzD13 | D225 | |
| xzD14 | struck | A register's scope, not a decision: it is `xz-invariants.md`'s header to state, which 48.2 writes |
| xzD15 | D228 | |
| xzD16, xzD51 | D229 | "Both constructors" is three (`open`, `layout`, `open_with_table`), each calling `compiled_backend` first; "minutes" cut |
| xzD17 | D230 | |
| xzD18 | D231 | |
| xzD19 | D232 | Its last sentence deferred reuse to a parallel-decode phase that has since landed without it; the entry now rejects shipping it, and the cfg is renamed as the spec says |
| xzD20 | D233 | The `decode(&[], out)` and tail-buffering rejections are spent (XZ16 forbids the first; the second was never true of a BCJ chain) |
| xzD21 | D234 | "Rejected: a static variant table" read against `fault`, which is one; the rejection is a variant's class read *without* the phase. Entering `push_trailer` only once complete is spent |
| xzD22 | D235 | |
| standing "The memory limit is enforced from our own parse" | D236 | "The rest is fixed" is false (the input chunk varies by file); the rest is the crate's own terms (D240). The dictionary formula and "a 128 MiB block is never materialized" are mechanism |
| standing "The decoder backend is `liblzma`" | D227 | The throughput ratio is xzF1's, cited, not quoted. The seam paragraph is mechanism, and its "under a memory bound" is wrong: the seam takes none (D228, D236) |
| standing "The seek table is a plain value the caller serializes" | D220 | Its installed base is now `pgdt`'s cache, so a field change is a cache-format bump |
| standing "The reader owns its decode state" | D237 | Its "N independent readers over N clones" is not what was built: parallel decode is `read_range`'s pool |
| standing "`read_at` fills the buffer", xzD33 | D238 | xzD33 omitted the reason `range.rs` gives for spending the handle: a pool's lost worker would read as the caller's `Io` |
| xzD69 | D239 | Its evidence `F3`, `F4` exercise no `Layout` and is cut; `Format` and `Index` "names taken" is spent |
| xzD23, xzD24, xzD70 | D240 | xzD70's "the backend is what `check_implementation` publishes" was wrong: it publishes the check implementation, beside which the backend is published. `SeekTable::decode_footprint` exists `pub(crate)`, so the rejection is of a public one |
| xzD25, standing "Verification streams with the block" | D241 | The standing text's opt-in whole-block mode is unbuilt and "the only configuration verifying before return" is false: `read_range` and `decode_into` do. `UnsupportedCheck` is refused per block of such a stream, not before its first |
| xzD26, standing "Continuing is chosen by arithmetic" | D242 | The standing text pinned "why a forward caller needs the table" on the wrong case |
| xzD27 | D243 | "The roadmap's deferred auto-trait choice" names nothing and is settled (D212); the erased reader's rejection is restated without it |
| xzD28, xzD29, standing "Errors name the case and the offset" | D244 | xzD28's bar "raised before any byte is read" is broken by `BufferTooSmall` from an empty buffer mid-block (`task.rs`, `BlockRead::read`, `advance_to`); the bar is the standing text's, "about the build or the caller's own call". "Reopened once, by D68" (xzD68) is provenance |
| xzD30 | D245 | "The index being right" is not always so: under `xz4rust` an index overstating a block reads as `BlockDataError` (xzKD6) |
| standing "What panics, and what joins the error taxonomy" | D246 | Its `Window::new` example neither panics nor refuses, and is cut |
| xzD31 | D247 | Its implicit rejection, a public `BlockDecode`, made explicit; xzD67 no longer repeats it |
| xzD67 | D248 | "The reversal clause one word wider" points at nothing and is cut |
| xzD68 | D249 | "Which D29 reopened on" (xzD29) inverted the citation's direction; the bar it restated is D244's |
| xzD32 | D250 | The exact-length rejection takes the reason `task.rs`'s doc gives |
| xzD34 | D251 | `std::io::Read` "gives up fill-or-EOF" overstated: its generic callers cannot rely on it |
| xzD35 | D252 | Its read-ahead-knob rejection gave no reason; it is D254's coupling. "The consumer does not choose which file" is outside the code and cut to the cgroup |
| xzD36 | D253 | |
| xzD37 | D254 | |
| xzD38 | D255 | "Every decoder reading its own block needs `S: Sync`" is false (`S: Clone`); the reason is `pool.rs`'s: one fetcher keeps the order checkable and one round trip a block |
| xzD39 | D256 | "Built that way once … at 64 workers" is history; "a spare decoder per worker, whose two arguments oppose (F4)" is unresolvable from the code and cut (D232 carries reuse) |
| xzD40 | D257 | "A join is bounded by a decoder call": the fetcher checks the flag between blocks, so a join also waits out one block's fetch |
| xzD41 | D258 | |
| xzD42 | D259 | "A flag that would do nothing is refused" holds only for `--index`'s combinations: the intent stands, the shortfall is xzKD-new-a. "A member path must arrive as an option" is P5's, which leaves for "Future", and is cut |
| xzD43 | D260 | A command line clap refuses exits 2 (clap's usage code), colliding with the warning; the intent stands, the shortfall is xzKD-new-b |
| xzD44 | D261 | "The only runnable thing" no longer holds (`bench` reads `read_range`, `pgdt-io` names `Bulk`); the reason is that the binary drives the pool end to end |
| xzD45 | D262 | Its reason, `serde` unified workspace-wide, is false there (`cargo check -p xz-seek --lib` is serde-off) and moot here (`pgdt-io` turns it on); the envelope is hand-mirrored so its shape is the tool's, not the cache's |
| xzD46 | D263 | "Renamed from `dictionary`" is provenance; "the downstream's cgroup number" is now "a cgroup-discovered limit" |
| xzD47 | D264 | Its container clause contradicts this repo's standing rule (every reading in a memory-limited container) and is cut, with `F0` and "the apparatus" |
| xzD48 | D265 | |
| xzD49, xzD50 | D266 | Both argued from the crate being its own workspace. There, `cargo tree --workspace --no-default-features --features xz4rust` re-enables `liblzma` and `fast-checks` through the CLI's plain edge, so the standing pure commands never built the pure configuration; here the pure build is per package (`check.py`'s `FeatureBuild`), which no other member's edge reaches |
| xzD52 | D267 | "`check::fast` exists only where the safe code never runs" is false under `cargo test`; the reason is `safe.rs`'s, a diff that would not compile in the pure build |
| xzD53 | D268 | "`crc32fast` has none" means none that closes `unsafe`; the named SHA-256 crates are described, not named, a rejection that dates |
| xzD54 | D269 | |
| xzD55, standing "The oracle is `xz` itself, at two levels" | D270 | |
| xzD56, standing "A harness binary reports the build it was compiled into" | D271 | `bench` reports its build too |
| xzD57 | D272 | |
| xzD58 | D273 | "In every other corpus differential" is false: `tests/common` re-exports `swept_fixtures` as `intact`, so five test files inherit the exclusion; it is in those iterating `FIXTURES` |
| xzD59 | D274 | "Over the corpus" is over the listable fixtures |
| xzD60 | D275 | "The no-progress heuristic" appears nowhere in the code and is cut |
| xzD61, standing "Fixtures are generated deterministically" | D276 | "Declared dictionaries are sized to the fixture where the recipe allows" overstated: most recipes take `-3`'s; only those whose question is the dictionary size one. "All four residues occur already" is unshown, so its rejection is cut. The standing text's times are measurements and go |
| xzD62 | D277 | "N-1 overlapping decoders reassembling to what N do" inverted the code's point; "thirteen" and "half a million" are counts the tests hold |
| xzD63 | D278 | |
| xzD66 | D279 | "Each owing the oracle's table" is wrong: `tests/drivers.rs` compares each with `SeekTable::from_source`, so the rejection is of that comparison *alone* |
| standing "Pre-1.0: no compatibility obligations" | struck | Folded into this repo's own Pre-1.0 standing rule (`CLAUDE.md`), which already binds every member; its seek-table clause is D220's |
| standing "The name is `xz-seek`" | struck | A name chosen for findability binds no unpublished `pgdt-` member; an extraction re-decides it, and the README's extraction section (48.4) cites no archive. The crate doc's "no `Seek` impl" sentence is mechanism and stays |

Nothing of ours absorbs a kept entry. D255's pool and D12's refusal of a thread pool of our own do not conflict: D12
binds `pgdt-io`, whose `.xz` arm decodes `BlockTask`s on its own workers, and the pool serves the general-purpose crate,
spawning nothing unasked (D252, as D1 holds of `pgdt-io`).

## What 48.2 inherits

- **xzF1 is cited** (D227), the backend default resting on it, so it is not retired with xzF5 unless 48.2 finds the
  default stands without a figure. **xzF0 and xzF3 are cited by no kept entry**: xzD47's `F0` went with its container
  clause and xzD69's `F3` exercised no `Layout`. xzF2 (D269) and xzF4 (D232) stay cited.
- **The invariants the entries cite** are XZ5, XZ6, XZ9, XZ11, XZ14, XZ16, XZ18, XZ20–XZ24; a struck one leaves its
  citing entry to be rewritten. **The archive's KDs the entries cite** are xzKD6, xzKD8, xzKD10 and xzKD12.
- **Three deficiencies this read found**, for 48.2 to allocate with the eight, each marker at the site:
  - xzKD-new-a: `--robot` without `--dry-run`, `-f` with `-o`, and `--verify`, `-M` or `--budget` with `--index` are
    accepted, each doing nothing (`xz-seek-cli/src/cli.rs`), against D259.
  - xzKD-new-b: a command line clap refuses exits 2, the warning's code, where `validate`'s refusals exit 1
    (`cli.rs`, `main.rs`), against D260.
  - xzKD-new-c: `the_size_bound_*`'s release arm is `cfg(not(debug_assertions))` (`walk.rs`) and the suite builds
    debug, so no gate runs it, D219's evidence.
- **xzD14's rule goes in `xz-invariants.md`'s header**: the format's own constants and `xz`'s canonical headers earn no
  entry, the second re-checked by `every_real_header_in_the_corpus_re_emits_byte_for_byte`.

## What 48.3 inherits

- **The entries land as `decisions/xz.md`**, "The `.xz` addressing layer", under the header below, each `###` entry as
  written here with the mapped `KD`, `F` and new-deficiency handles, the index lines in `decisions.md` and the
  watermark at `D279`. They are 68 entries of about 46 KB, past `REGISTER_GROWTH_BYTES`: the `repoint` meter goes red,
  a meter rather than a failure, and a repoint is its own round.
- **Every source comment citing a roadmap section maps to an entry**: "The compressed bytes arrive through
  `CompressedSource`" (`source.rs`) D212/D213; "The reader owns its decode state" (`source.rs`) D237; "The decoder
  backend is `liblzma`" (`backend.rs`) D227; "The memory limit is …" (`decode.rs`) D236; "Errors name the case …"
  (`error.rs`) D244; "What panics …" (`error.rs`) D246; the roadmap's cross-check (`table.rs`) D220; "Fixtures …"
  (`fixtures-gen/src/lib.rs`) D276; `reader.rs`'s "the roadmap's" contract D241 and D242; `lib.rs`'s design-record
  pointer the topic file.
- **The source re-argues most entries in its rustdoc**, where this repo's rule is a one-line citation (`docs/process.md`,
  "The decision register"). The retag cites; trimming the re-arguments is a repoint's, as is the meter they raise.
- **Comments the read found wrong, which the retag touches anyway**: the root manifest cites xzD52 for xzD53's claim and
  the CLI's cites xzD49 for xzD45's; `range.rs` cites xzD33 for "nothing assumes a buffer the whole range fits in", which
  no entry says; `pool.rs` counts "four properties" over five; `tests/range.rs` says four of the thirteen ranges span
  blocks, where five do; `harness/src/sweep.rs` repeats xzD58's false scope; `error.rs`'s `BackendUnavailable` doc says
  it is the only offsetless variant and omits `Builder::layout`; `harness/src/bin/sweep.rs` and `tests/sweep.rs` give a
  `cargo run -p harness --bin sweep` with no features, which resolves no backend.
- **`corpus_dir` is the manifest's parent's `fixtures/generated`** and `.gitignore` assumes it, both moving with the
  spec's corpus directory.

The topic file's header:

```
# The `.xz` addressing layer

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. Reading an `.xz` file by position: its byte source, the
footer walk and the seek table it builds, the block-payload seam and its two backends, the reader, the block tasks and
the pool, the check algorithms, the `xz-seek` binary, and the differential harness against `xz`. `pgdt-xz-seek` and its
three sibling packages; `pgdt-io`'s use of it is "The compressed source and the cache"'s. Its entries bind these
packages alone, a rule binding the whole project being `../roadmap.md`'s "Standing rules".
```

## The entries

As they land in `decisions/xz.md`, in this order.

### D212 `CompressedSource` is `&self`, fill-or-EOF, `io::Error`, and asks for no auto trait
No `Send`, `Sync` or `Clone` on the trait: each entry point asks for what it needs at its own signature, as `read_range`
asks `Clone + Send + 'static` (D251), rather than taxing every implementor. `&T` and `Arc<T>` are blanket sources,
`?Sized` so `&dyn` counts, which is what puts two readers over one file. `std::io::Error` carries an HTTP or
object-store error losslessly. Rejected: an associated error type, a generic through `Error` and every signature to save
one boxing; a `Box<T>` impl, buying nothing over `Reader<T>`; moving `&[u8]`'s impl down to `[u8]`; a Windows `read_at`,
left absent for the compiler to name rather than shipped never having been built.

### D213 A source may lend its bytes, and declining is always correct
`slice_at` is provided and defaults to `None`, so every EOF and short-read path stays in `read_at` and a loan can only
skip a copy: `Some` only where the source holds the whole range inside its own `size()`, agreeing with `read_at`
wherever both answer. Rejected: a `BorrowingSource` sub-trait — without specialization the bound threads through block
decode, the pool and the range read, or the decode path is written twice. The blanket impls must forward it or a wrapped
lending source goes quiet: a missing provided method is no compile error. Evidence: `a_loan_agrees_with_a_read`.

### D214 The window is in the file's coordinates, refuses what it lacks, and validates nothing
`size()` is the whole file's, so a window is substitutable where the real source goes and no table offset is translated
at the seam that must not get it wrong. A read it cannot answer is an `io::Error` naming both ranges, in every build
profile. `Window::new` checks nothing: a window claiming bytes past `file_size` is a caller contradicting itself (D246).
Rejected: a short fill for bytes not held, EOF's own signal and so a fetch bug read as damage; renumbering to its own
base. Code: `window.rs`.

### D215 The window's backing is generic, and its impl adds no capability to it
`B: AsRef<[u8]>` is `std`-only, so the unsafe-free graph is untouched, and it takes a pooled `Vec` today and an
`Arc<[u8]>` shared by the decodes one coalesced fetch covers, or a `Bytes`, without a change; `into_inner` returns the
buffer to the pool that lent it. `Send`/`Sync` follow from `B`, so a bound on the impl would only withhold it from an
`Rc` backing. Rejected: one fixed backing; `Send + Sync` on the impl; a source composing several windows, needing an
overlap and gap policy only the caller can choose.

### D216 The walk's floor is one round trip a boundary, met by one refill policy, and no stride beats it
A stream boundary's position comes only from the index just read, so it costs a fetch whatever the walk emits. A fixed
`WINDOW` refilled to *end* where the request ends reaches that floor: walking backward, the read fetching a stream's
header also carries the previous stream's index and footer, so the walk reads once a stream plus once, beside the magic,
and the first block header's lookahead grows that read forward. Rejected: the lookahead bought out of the backward
reach, a second read on any stream with a large index; a cursor forward through the index; a stride affordance or an
announced lookahead — a parallel `xz` holds the *uncompressed* size constant, met divided by a content-varying ratio;
sampling one file-wide dictionary size. No throughput target: the walk runs once a file. Reopens: stream padding to a
compressed boundary. Code: `walk.rs`. Evidence: `harness/src/bin/drivers.rs`'s command, `tests/walk.rs`.

### D217 The walk's failures are three, and the lines between them
`NotXz` is the magic at offset 0 and nothing else, keeping a random file apart from a clipped one. `Truncated` is the
structure running off the end, a missing footer magic included; a missing end is a cut only at the tail-most stream.
`IndexInconsistent` is every way an index region can be present and disagree with itself: a caller acts on all of them
alike, the file damaged where its shape is written, and the offset each carries says which it was. Rejected: drawing the
truncation line at the footer's CRC32, which calls a flipped bit a cut; a variant for container damage apart from the
index's; one for an unsupported version. Evidence: XZ11.

### D218 The crate fetches nothing: a sourceless `Layout` and a footer walk the caller drives
What needs no bytes takes no source (`Layout`, D239); what needs them takes them from the caller, through a
`CompressedSource` it pulls or by pushing into `Walk`, the footer parse written once as a machine that `Backfill` drives
for the synchronous path, so every gate on the walk covers the machine. `supply` takes the request back as a value, so
no request kind is public and "nothing pending" is no state. No executor, no allocator choice, no `unsafe`. Rejected: an
async API, an executor in the unsafe-free graph and a runtime a library fixes; a sans-IO `read_at`, which a caller
holding block handles (D248) already spells out; `next_request()`; a public request kind, which no speculating cache
needs (D216); `supply(request, at, bytes)`, an `at` every exact-fetch caller fills in. Code: `walk.rs`, `layout.rs`.
Evidence: `tests/drivers.rs`.

### D219 The file's end is the walk's, and its panics name only a fault outside the file
The size is `Walk::begin`'s argument, so the machine alone holds it: no range it emits passes the size, and a supply
stopping short of the range it answers is `Truncated` where the bytes ran out; `Backfill` holds no size and bounds
nothing. A supply beginning past the request's start, or one after the walk finished, panics, as in debug does a range
derived past the size — no file reaches that, so it is this crate's arithmetic (D246). Release refuses that range all
the same, a transport being liable to wear our bug as its own I/O failure. Rejected: the bound in each driver; a
variant, unconstructible so no test asserts it; `debug_assert!` alone; a pending retry. Evidence: `the_size_bound_*`.

### D220 The seek table is a plain value with public fields, its serde form an installed base
`SeekTable`, `StreamEntry`, `BlockEntry` and `Check` are public fields handed out by `index()` and taken back by a
constructor that does no walk, their serde derives behind the off-by-default `serde` feature; the crate writes no format
of its own. A caller persisting the table needs the fields, and a format of ours is a second thing to version: `pgdt`'s
cache holds the table, so a field renamed, dropped or added is a cache-format bump, and
`the_serialized_table_is_the_documented_fields` is a tripwire never relaxed to pass. Taking a table back owes validation
(D224) and a size cross-check against the source, never a re-walk. Rejected: a binary format of ours. Code: `table.rs`.
Evidence: `tests/roundtrip.rs`.

### D221 Every table field is an `xz --list -vv --robot` column, or one derivation from them
It makes the table oracle a field-for-field diff rather than a spot check, so a field `xz` prints nothing of is a field
nothing checks. `BlockEntry::unpadded_size` is the derivation, from the header and payload sizes and the check's;
`first_block_dict_size` reads the first `block` line's `filters` column. Reopens: a field with no column, which owes its
own evidence. Evidence: `tests/walk.rs`'s `the_walk_is_the_oracle_s_table_for_every_fixture_xz_can_list`.

### D222 The filter chain is not in the table
A block's header is read at seek time regardless — it is the first bytes of the range carrying the payload — so storing
the chain saves no I/O and makes the persisted table variable-length. The read buys a detector instead: the header's
CRC32 is what evidences that a `compressed_offset` points at a block header at all. Rejected: the chain in `BlockEntry`.
Code: `block.rs`.

### D223 `first_block_dict_size` is a fact about one header, and `Option` spells the one absence
Per stream and per *first* block, the header the walk's read of each stream reaches, and the dictionary is the only
footprint term the file dictates. It states what the walk read, so it cannot be wrong; a bound on it understates only
where a producer varied a chain mid-stream (XZ23, xzKD10), under a `memlimit` backstop charged against each block's own
dictionary. A first header that will not parse leaves the walk succeeding — the index is undamaged, and refusing the
file costs every other block — and records `None`, never 0, which a chain can declare. Rejected: a `MAX` sentinel in a
bare `u64`; a bespoke enum; a field named for the stream's *maximum*; lazy filling.

### D224 `validate` asks "could a walk have produced this", and re-injection reads nothing else
Exact tiling is more than the reader assumes and exactly the walk's postcondition, so it refuses no table a walk builds.
What it buys: a hole would make a short `read_at` mean a fourth thing mid-file, and a block outside its stream would be
verified under a neighbouring stream's check algorithm. Rejected: an exact `compressed_size`, re-implementing the index
*writer* inside the validator; reading the magic at open, which detects nothing the first block header's CRC32 does not
and costs a round trip per open on the path whose point is to touch the file least. Evidence:
`validation_accepts_what_a_walk_could_have_produced`, `re_injecting_a_table_reads_nothing_at_all`.

### D225 The reader's table is shared, not cloned: one `Arc<SeekTable>` aliased both ways
`index_shared` hands out the `Arc` the `Layout` holds and `open_with_table` keeps one it is given, so a caller holding
the table beside a reader behind a lock holds one table, not two — a clone would be the only term in that caller's
read-path memory scaling with the input. Fields, `serde` form and sizes are untouched. Rejected: `Arc`-backed fields
inside `SeekTable`; a second constructor beside the by-value one, where `impl Into<Arc<SeekTable>>` admits both.

### D226 Shape and cost are queries on the table; the reader forwards only `Layout`'s
`stream_count`, `block_count`, `uncompressed_size`, `max_block_uncompressed`, `is_seekable`, `seek_cost` and `blocks_in`
are `SeekTable`'s, reached as `reader.index().…`, one thing fewer to keep in step. `seek_cost` is exact, not a bound:
the count a caller warns its user on, the offset itself on a one-block file. `blocks_in` answers with no source and no
configuration, so a persisted table alone serves the *"this range admits three workers"* diagnostic a caller owes its
user, `xz -T0` or `--block-size` the remedy, and every caller would otherwise write the same `partition_point` pair and
differ at its edges. Rejected: a shape descriptor summarizing a table the caller holds; forwarding the table's queries
off `Reader` (D239 forwards `Layout`'s); leaving the arithmetic to the public fields.

### D227 The backend is `liblzma` by default, and `xz4rust` is the unsafe-free build's
Neither supplies container parsing, so the backend decides only who turns a chain and a payload into bytes. `liblzma`
decodes faster (xzF1), and borrowing the oracle's own decoder leaves this crate's container parsing alone under test;
its safe `Stream::new_raw_decoder` over the header's own filter properties needs no `unsafe`. `xz4rust` is the build in
which no crate outside `std` permits `unsafe` (D268). Rejected: `xz4rust` as the default; one backend only, the second
being what keeps the pure build without a rewrite and proves the seam is not shaped around one crate. Code:
`backend.rs`. Evidence: xzF1.

### D228 The seam holds no container knowledge, and buildability is declared there
It is told a chain, a payload and the block's two sizes — the least a backend decoding *streams* needs to find a
*block's* end — and names no offset, header or index. "This crate cannot build that filter" is a statement about a
backend, so the id table lives at the seam. Rejected: an id list in the header parse, one backend's capability on the
wrong side of the seam; concluding a block ended from the loop's counters, which makes `complete`'s cross-check a
tautology; concluding exhaustion from an empty input slice, a contract built on a coincidence. Code: `backend.rs`.

### D229 Both backends compile and are chosen at run time; the choice resolves before the walk
`Backend`'s variants exist in every build, and every constructor resolves the choice first, so a caller naming one this
build lacks is refused (`BackendUnavailable`) before a many-stream file's footer walk; a build with neither is a
`compile_error!`. Run-time selection is a branch per decode call, and differential agreement with `xz` then holds for
both whenever the suite runs. Rejected: mutually exclusive backend features, or additive with `liblzma` winning, which
leave the second reachable only from an invocation somebody must remember; `cfg`-gated variants, an enum whose shape
depends on someone else's build; an unresolved name at the seam, naming a crate rather than a feature; a `Builder::open`
error deferring a build mistake to the first read. Code: `Backend`, `COMPILED`, `DEFAULT`, `lib.rs`.

### D230 The `xz4rust` arm synthesizes a one-block stream, and that fixes its features
`check=None` fabricates no field, leaves integrity in `check.rs` under both arms, and makes the backend's own check code
dead — so `crc64` and `sha256` are off, `sha256` also the one edge putting `unsafe` in the pure build (`sha2` takes
`cpufeatures`). `no_unsafe` is on because it is free: it gives up an API this crate never calls, for a per-decoder stack
floor the pool inherits (XZ14), so the backend's `unsafe`-freedom holds unconditionally rather than under a flag.
Rejected: `no_unsafe` behind the unsafe-free build's feature set, two configurations of one crate; `xz4rust`'s default
features, which re-admit `sha2` and `cpufeatures`. Code: the manifest's `xz4rust` edge.

### D231 `PayloadDecoder::new` stays fallible, and the `xz4rust` arm earns it by parsing eagerly
`xz4rust` learns a chain only by parsing a header, so the arm pushes the synthesized stream and block headers through
the decoder in `new`, which also satisfies `NeedsLargerInputBuffer` by construction, the structural bytes never split
across a caller's chunk. Rejected: an infallible `new` with `UnsupportedFilter` and `UnusableChain` deferred to the
first `decode` — the seam's contract moving to suit one crate, the shape the second backend exists to detect.

### D232 Decoder reuse is a `--cfg`, and exists only to be measured against
The shipped seam builds a decoder per block; `pgdt_xz_seek_decoder_reuse` parks one per thread as a *spare* — two arms
can be alive on one thread — so xzF4 has an arm to price the per-block dictionary allocation against. A Cargo feature
unifies across a dependency graph and could reach production through an unrelated edge; `--cfg` comes from `RUSTFLAGS`
alone, and `check-cfg` keeps `unexpected_cfgs` sharp for every other spelling. Rejected: a checked-in patch, which rots
against the file it patches and never ran the differential gate; reuse shipped, or a spare decoder per pool worker,
which xzF4 does not carry. Reopens: a re-take of xzF4 pricing the allocation. Evidence: xzF4.

### D233 The seam takes either slice empty, and the `xz4rust` arm pays for it
`decode.rs` offers an empty output slice on a block's last iteration and an empty input slice once the payload is spent;
`liblzma` answers both with no progress and `xz4rust` refuses an empty input slice (XZ16), so the arm absorbs it. The
trailer push is therefore also the block's drain — a BCJ chain holds a bounded tail back (XZ18) and the trailer is the
only input left to release it — so it produces real block output and resumes against a narrow caller buffer. Rejected: a
`finish()` entry point, or a `decode.rs` that guarantees room.

### D234 A fault is classed by phase, and in the trailer by position
One decoder parses the header this crate wrote and the payload the file supplied, and variants that read as chain faults
are raised from payload bytes, so the arm records whose bytes it is offering and `fault` says only *whose* a variant can
be. Past `in_used == payload_size && out_written == uncompressed_size` a failure is ours; short of it the branch returns
`Data` without consulting the variant, which makes the positional rule total. Rejected: a variant's class read alone,
without the phase; routing the short-of-boundary branch through the variant map, which fires the assertion on a corrupt
file. Evidence: `decode.rs`'s tests.

### D235 `BlockDecode` holds no source, and a loan sits beside the owned buffer
Source-per-call keeps `Reader` from being self-referential and `BlockDecode` lifetime-free — the shape the pool decodes
in — so borrowed input is an extent re-derived per call, held beside `input: Vec<u8>` rather than in an `enum Input`,
which would give up a surviving allocation and disjoint borrows. Rejected: an `Rc`/`Clone` bound on `CompressedSource`;
`BlockDecode<'a>`; an `expect` where a re-derivation declines, `slice_at` saying declining is always correct (D213).

### D236 The memory limit is checked from our own parse, in dictionary bytes, before any backend object
LZMA2's dictionary size is one property byte of the header this crate parses, so the limit is a comparison against a
number in hand: no allocation attempted, alike under both backends, no `unsafe`. Dictionary bytes are the honest unit,
the dictionary being the only footprint term a block dictates; the rest are this crate's (D240). The default admits
every preset `xz` writes, `-9` included, rather than the format's ceiling, so a refusal means hostile input, never a
real file. Rejected: `lzma_raw_decoder_memusage`, FFI-only and backend-bound. Code: `decode.rs`, `block.rs`.

### D237 The reader owns its decode state, behind `&mut self`
`read_at(&mut self, offset, buf)`, with no interior mutability, no runtime and no hidden lock: a reader keeping no
decode state re-decodes the covering block on every call, and a forward path is nearly all of a caller's reads. A caller
sharing a reader holds it behind its own lock; parallel decode is `read_range`'s pool over a cloned source (D251), never
one reader shared. Rejected: `&self` with an internal mutex, a second lock over the caller's and contention fixed into
the type. Code: `reader.rs`.

### D238 `read_at` fills the buffer or the stream ended, and so does a range read
A return shorter than `buf` means the uncompressed stream, or the range, ended, and nothing else — never a partial
decode, a block boundary or a short source read — stronger than `std`'s, so no caller writes the retry loop and none
that forgets is silently wrong. A range read's error ends the range: bytes written before a fault go unreported, and the
handle is spent, `failed()` telling it from a delivered one, so a pool's lost worker never reads as the caller's I/O
failure. Rejected: poisoning the range, discarding bytes verified; `Error: Clone` so the fault re-raises, an `Arc` in a
public field changing what a spent handle reports rather than what it can do. Code: `reader.rs`, `range.rs`.

### D239 `Layout` is a value the reader holds, and the reader keeps every forwarding method
The seven queries reading no byte are a sourceless handle's; `Reader<S>` holds one and forwards, so the synchronous path
stays the tested one. `Builder::layout` takes the file's size as a `u64`. `Reader::layout` is the one route from a
walked file that cannot disagree with what a rebuild re-states from memory (D240). Rejected: striking `Reader::layout`,
a caller holding a reader hoisting it by hand; a trait the reader implements, unnameable by an async caller; dropping
the forwarding methods. Code: `layout.rs`. Evidence: `tests/layout.rs`.

### D240 What one decode holds is one number, its terms reachable apart, and `memlimit` is neither
`decode_footprint()` maximises dictionary, input chunk and backend state file-wide, so a pool-sizing caller asks once,
and is never zero, safe as a divisor. A lending source allocates no input chunk, so `decoder_bytes()` is published and
the sum *defined* as it plus `input_chunk_bytes()`. `memlimit` is a refusal threshold about the *file* (D236), not a
footprint, and has no getter. `Layout::verify()` and `Layout::backend()` publish the build-resolved configuration beside
`check_implementation`, so a caller asserts what the defaults gave it. Rejected: a public
`SeekTable::decode_footprint(backend)`, charging a backend not picked; charging `memlimit` per stream, costing workers
on every file; the backend constant, pairable with the wrong backend and moving with the compiler (XZ24); a `Builder`
accessor, answering about a request. Reopens: a consumer for the memory limit. Evidence: `tests/layout.rs`.

### D241 Verification streams with the block, `Verify::Full` by default, and a seek away completes the check
A block's check is compared when its last byte decodes. `read_at` returning only verified bytes, retaining no decoded
block and never re-decoding forward cannot all hold; the last two stand, as `xz -dc` does, so a check failure surfaces
from the call completing the block, later than the bytes it covers. Seeking away from a part-decoded block completes its
check first (`Reader::leave_live_block`), without which "verified by default" is false of a random-access run; dropping
the reader is no seek. `read_range` and `decode_into` verify before handing over (D250, D258). `Full` refuses a block of
a stream declaring a check nothing implements; `Streaming` decodes it unverified, as `xz` does. Index reconciliation
runs in every state, being the format's own obligation. Rejected: `Streaming` as the default.

### D242 Continuing or restarting is arithmetic, pinnable without bytes
`route(block_start, live_position, target)` takes the cheaper of discarding forward from the live decode and restarting
at the covering block, both exact off the table, so there is no threshold to tune: forward within a block continues,
forward into a later block restarts there, and backward restarts — why a forward caller still needs the table. The three
are read off one comparison rather than branched on. An error drops the live decode, rebuilding it costing one restart.
Rejected: a threshold or heuristic; a match over the three cases.

### D243 `Builder::new()` is the only configured entry point
There is no `Reader::builder()`: nothing in one constrains `S`, so bare it is `E0283` and rustc's turbofish fix names
another source type. Rejected: a phantom-typed `Builder<S>`, costing a `Copy`, source-agnostic builder; an erased
`Box<dyn CompressedSource>` reader, giving up the bounds an entry point asks (D212) to spell one method.

### D244 One `#[non_exhaustive]` `Error`, one coordinate space, and `compressed_offset()` an `Option`
Every variant about a file carries the compressed offset it was detected at, one space, so no variant must be read to
learn which it meant; truncation and check failure, which a user acts on, need it most. A variant about the build or the
caller's own call carries none, and the `Option`'s exhaustive match makes the next variant declare its side, as it made
`BufferTooSmall` (D250) and `OffsetPastBlockEnd` (D249). `Io` is the caller's source, never corruption; `InvalidTable`
the index fault found in a persisted table, which a caller drops rather than blaming the file; `UnsupportedCheck` a
reserved check id under `Full`. Rejected: `From<io::Error>`, fabricating offset 0 and making the sharpest field a lie; a
fabricated zero; a separate `OpenError`, two enums for every caller that opens and reads. Coverage is asserted per
configuration. Code: `error.rs`. Evidence: `tests/taxonomy.rs`.

### D245 `BlockDataError` means the block did not decode, not that the coder derailed
The wide statement survives the backend seam; `uncompressed_range` is the whole block's, past the damage unrecoverable
and before it unverifiable. An index overstating a block's size under `xz4rust` reads as one (xzKD6). Rejected:
`IndexInconsistent`, which sends a caller to discard a table that is right; `BlockCheckFailed`, since a `--check=none`
stream has none and `Verify::Off` computes none; a variant splitting our own chain bug from a corrupt file.

### D246 A panic names no offset in a file and is reachable by no correct caller
Both halves bind. Bytes supplied past the walk's request, or a block handle moved backward (D249), are a caller
contradicting itself and panic; bytes ending early are the file's length and earn `Truncated`; `BufferTooSmall` names no
offset either, but a correct caller meets it as a runtime fact, so it is a variant. A value reaching the crate from a
file, or from a table a caller persisted, is data however wrong, and earns a refusal. The criterion is recorded rather
than the cases because the cases get misapplied: "driver misuse panics" reads as a rule about a call's shape. Code:
`walk.rs`, `task.rs`.

### D247 The pieces are a second product, and a task carries its block's *resolved* check
`BlockTask` is `Copy`, `Send` and `'static` and carries no bytes: a consumer that decodes *and* parses one block on one
thread never wants ordered delivery, and a pool handing back ordered bytes forecloses it. A `Window` cut to the task's
own `compressed_range()` is a guaranteed shape — no input chunk, header out of memory — trading a capped chunk for a
whole extent. The check is resolved in the task because it is written on the *stream*: a `BlockEntry` and a `Check`
handed out apart pair silently wrong. Rejected: a public `BlockDecode`, pairing a block with its check by hand.

### D248 A block handle is rooted on its task, completed by an explicit call, and forward-only
`BlockTask::begin` opens the incremental decode for a caller whose buffer budget is smaller than a block, while
`BlockDecode` stays private (D247). `complete` consumes the handle, so an unverified block reads as a value dropped;
over a window holding the block whole it verifies what a small budget could not. Rejected: `Drop` doing it, the drain
needing the source and able to fail; a `debug_assert` or `#[must_use]`, neither reaching the site; a `route()` on the
handle; a variant for going backward, `position()` being free, so that is a panic (D246). Code: `task.rs`. Evidence:
`tests/pieces.rs`'s handle tests.

### D249 Advancing a handle past its own block is a refusal placed in the uncompressed space
The bound crossed is an **index claim** — the block's end comes from the table — so a target past it may be right and
the table wrong, and data from a persisted table earns a refusal (`OffsetPastBlockEnd`). Backward crosses this decode's
own count of what it produced, which nothing contradicts, so it panics. The block goes in a field of its own, not in
`uncompressed_range()`, which stays the damage variants' "bytes this ruins". Rejected: saturating at the block's end, a
wrong answer for a refusal; reusing `InvalidTable`, which a caller matches to drop a good table. Code: `task.rs`.
Evidence: `tests/taxonomy.rs`.

### D250 `decode_into` fills the caller's slice or refuses it
A slice, because an allocation made here is one the caller's pool cannot reach, and a slice can name a sub-range of one
arena — the shape the budget arithmetic promises a cgroup. A short buffer is `BufferTooSmall`, naming both lengths
before any source read, so no partial fill reads as a short block. Rejected: a resized `Vec`, hiding an allocation in a
call that promised none; an exact-length rule, a slot sized to the largest block serving every block. Code: `task.rs`.

### D251 A range is clamped, never refused, and its handle borrows nothing
Empty, inverted and past-the-end ranges arise in a caller's own span arithmetic, so refusing them makes every caller do
it twice; `read_range` adds no error variant. `&self` plus an owned source clone keeps the seeking reader usable and
several ranges open at once, and `S: Clone + Send + 'static` is the pool's — a handle outliving its call cannot use
`std::thread::scope`. Rejected: a handle borrowing the reader, which forecloses the pool; `std::io::Read`, whose generic
callers could not rely on fill-or-EOF (D238).

### D252 A range read has two bounds, neither defaulted, whichever binds first — and a clamp, never a refusal
The worker count is the caller's, the right value being a property of their device and build; the budget is there
because a count cannot be promised to a memory cgroup, nor the file chosen by the caller. A budget too small for one
worker clamps and reports (`fits()` false): the fallback is the caller's own streaming decode, which fits budgets no
pool can, if told the number. Nothing is spawned unasked, as D1 holds of `pgdt-io`. Rejected: either number alone;
`available_parallelism()`; a `BulkBuilder`; a read-ahead knob, the spare windows being D254's; a refusal. Code:
`plan.rs`.

### D253 Every size in a plan is the range's own, dictionary included
Slot, window and decoder are measured over the blocks and streams the range touches. A three-block range in a file that
also holds far larger blocks is not priced against them, and a stream whose first block header did not parse is charged
`memlimit` — file-wide, that would inflate every range in the file permanently. Rejected: the file-wide maximum
`decode_footprint()` uses (D240), conservative about memory the read never touches, every xz block resetting the
dictionary. It is not a sound ceiling (xzKD10); `memlimit` is. Code: `plan.rs`, `table.rs`.

### D254 One fetch policy at every worker count, and two spare windows above one
`BlockTask::fetch_window` serves the pool's fetch stage and the one-worker path alike; only the buffer differs.
`QUEUE_DEPTH` and the plan's window term are one decision written twice: windows coupled to slots leave the fetcher
nowhere to put block *k+1* while all N slots are busy. One worker has no fetch stage, and charging it the spares would
overstate where the number is most load-bearing. Rejected: skipping the fetch when a source lends (xzKD12), which needs
a `lends()` meaning *resident*, not addressable. Code: `pool.rs`, `task.rs`.

### D255 The pool is `std` alone: one ascending fetcher, one shared queue
`rayon`, `crossbeam` and `parking_lot` each end the unsafe-free claim (D268). One fetcher alone touches the source, so
its ascending order is a promise a caller's prefetching source is built against, checkable, and one round trip a block;
one free to reorder degrades that source to a cache that misses. One block is one unit from a shared FIFO, block cost
not being uniform, so a fixed cut idles workers at the tail. Rejected: each decoder reading its own block from its own
clone, which gives up the order and the round trip; a `fetchers` parameter. Code: `pool.rs`.

### D256 Exactly N slots: a worker takes its slot before it takes work
Taking work first admits a worker holding the very block the delivery head waits for while every remaining slot sits in
the head's stash, which deadlocks a whole-file range at a high worker count. The head returns its spent slot **before**
the wait, so all N circulate, asserted as state (`Pool::slots_while_waiting`) since the symptom is a rate and the cause
is not. Rejected: charging N + 1 for the head's slot; a window free list. Code: `pool.rs`. Evidence: `range.rs`'s tests.

### D257 `Drop` is the only cancellation, and a pool that will not spawn is a serial read
Workers poll the flag inside the decode loop and the fetcher between blocks, so a join waits at most a decoder call or
one block's fetch, and nothing here may panic — a handle is dropped on a blocking thread inside an async runtime. A
machine that will not start a thread falls back to the one-worker path: less memory than the plan reported, and no
failure a caller could act on. Rejected: a `cancel()`, when a repeated fill already stops. Code: `pool.rs`.

### D258 The slot and the copy are the price of ordered, verified delivery
A block's check is compared as its last byte decodes, so bytes cannot both be handed over as produced and be verified
first; a caller's buffer smaller than a block means the block lands whole elsewhere (xzKD8). Rejected: streaming into
the caller's buffer at one worker and verifying after — a guarantee holding at eight workers and not at one is worse
than either; an iterator of owned chunks, an allocation below the caller's pool; out-of-order tagged chunks, moving the
reorder buffer into the caller, who has `BlockTask` (D247) for that. Code: `range.rs`.

### D259 The command line follows `xz` first: flags, arity, and the size grammar
Flags mean what `xz` means; wording does not. `-M` diverges: it bounds the dictionary a *block* declares. `-t` and `-l`
are spent, so the tool takes no short forms of its own. A flag that would do nothing is refused (xzKD-new-a). The suffix
grammar strictly supersets `xz`'s, which stops at `G` (XZ20); `1kB` is 1024 as there. Rejected: `--backend`, backends
the sweep holds identical and `--version` naming the build; `-c`; subcommands. Code: `cli.rs`, `size.rs`.

### D260 Three exit codes, and `-q` and `-Q` independent
`xz`'s `0`/`1`/`2` with its monotonicity (XZ21): every library error is `1`, `2` the unsupported check alone
(xzKD-new-b). Rejected: a code per failure class — a caller that branches is a program, and `Error`'s coordinates beat
an integer. `-q` governs what prints, `-Q` only whether a warning reaches the status, as in `xz`; the ladder folds once
rather than stepping. A command line that never parsed reports regardless of either. Code: `report.rs`.

### D261 The binary reads through `read_range`, and finds the unsupported check itself
So the one binary exercises `read_range`, `plan_range`, `Bulk` and the pool end to end; hence `Reader<Arc<File>>`.
`Full` and `Streaming` differ here only in what a reserved check id does, not in how much is decoded — the seek-away
escape is `read_at`'s alone. The library raises nothing for a reserved check outside `Full`, so
`report::touches_unsupported_check` reads the table first and is consulted on success. Code: `main.rs`, `report.rs`.

### D262 The sidecar is a flat JSON envelope the binary owns, and a bad one is never silently re-walked
Hand-mirrored `Dto`s, versioned by the envelope, so its shape is the tool's own and not `SeekTable`'s serde form, which
is `pgdt`'s cache's (D220). Staleness is the size cross-check plus the CRC32 of each block header a read reaches, never
a path or an mtime. Unreadable, or refused by `open_with_table`, both error: re-walking hides a bug in our writer and
undoes the `InvalidTable`/`IndexInconsistent` split. Rejected: the library's serde form; a packed format, which asserts
no shape. Code: `sidecar.rs`.

### D263 A fixed default budget, and a ceiling reported beside the footprint
`--threads 0` (every core) resolves in the binary alone; defaulting parallel where the library defaults serial obliges a
bound. It is `xz`'s 32-bit `mem_ceiling`, not its `-T0` default (XZ22): a default must be predictable, and
`lzma_physmem()` is cgroup-blind, so a RAM fraction over-promises worst where it matters. Rejected: `total_ram/4`
clamped; a cgroup-discovered limit. `dictionary_ceiling` (`-M` times the admitted workers) bounds a footprint term
rather than adding one, named apart so summing both fails loudly. Code: `plan.rs`.

### D264 The binary publishes no figure; its evidence crosses a process boundary
A binary's startup and argument parsing are dominated by any real input's decode, so a figure of its overhead prices
nothing a decision rests on. What is observable only across the process boundary is asserted in its `tests/`, every pure
decision in `src/`. Rejected: a CLI-overhead figure. Code: `xz-seek-cli/tests/`.

### D265 The harness is its own member, and the dev-dependency cycle it makes is kept
A `[[bin]]` of the library cannot see a dev-dependency, promoting the edge to a normal one is a cargo cycle, and the
oracle's parse is wanted outside `cargo test`. The cost is one permanent constraint: a unit-test binary links two
instances of the library, so anything `src/` calls of the harness returns plain data, which keeps the block-header
differential in `src/`, and the declining wrapper (`Declining`) is the library's own `cfg(test)` type, the two
instances' `CompressedSource` traits being different. Rejected: `tests/support/mod.rs`; a leaf parser split out to sever
the cycle, stranding that test; plain `pub` or a `testing` feature for `Declining`. Reopens: a harness API forced to
speak the library's types on the `src/` side. Code: `harness/src/lib.rs`, `source.rs`.

### D266 No edge names a backend but the library's dev-dependency on itself
Which backend is compiled is a build's choice. The library's tests reach `serde` and both backends through a
dev-dependency on itself, its `default-features = false` what makes the pure build mean it; the harness resolves no
backend, its command lines naming the features; the binary offers no choice, so its plain edge takes the default. The
pure build is the library alone, `-p` with `--no-default-features --features xz4rust`, which no other member's edge
reaches. Rejected: a feature passthrough in the harness; a member asking for a feature, which unifies into every build
of the workspace. Code: the four manifests.

### D267 Two check implementations, chosen by `cfg`, and no `safe-checks` feature
The safe side has no optional dependency to switch on and is compiled under `any(not(feature = "fast-checks"), test)` —
absent from a release build, in every `cargo test` — which no feature expresses. Its tests diff it against the reference
crates as unconditional dev-dependencies, never against `check::fast`, a diff that would not compile in the pure
configuration. Rejected: `safe-checks` as an additive feature — the losing side a path no standing command exercises,
and unification slowing every consumer. Code: `check.rs`, `check/safe.rs`.

### D268 The unsafe-free build is reached by absence, not by features, and its SHA-256 is written here
No feature closes any row: `crc32fast` and `cpufeatures` have none that does, `crc64fast`'s `fake-simd` still declares
`unsafe fn`, `sha2` keeps `cpufeatures` whatever `force-soft` says. So four crates leave the graph, `xz4rust` takes
`no_unsafe` (D230), and `crc` plus a SHA-256 written here fill what `xz4rust`'s private modules cannot. No published
SHA-256 qualifies, each carrying `unsafe` or a lone maintainer at a first release. A dependency gaining `unsafe` with no
escape is a deficiency, never a fork. Code: `check/safe.rs`, `scripts/unsafe_free.py`.

### D269 Every check is this crate's, and every structural CRC32 routes through the same swap
`liblzma`'s raw decoder verifies nothing (XZ5), so the block check is ours under either backend. The claim is that the
fast crates are *absent* from the pure build, which a call in `walk.rs` denies as fully as one in `check.rs`, so the
walk's and the header's CRC32s go through `check.rs` too. Rejected: `lzma_crc32`/`lzma_crc64` over FFI — `unsafe extern`
only, SHA-256 unbound, none of them in an `xz4rust` build; the structural CRC32s on `crc32fast`; `crc` for the default
build (xzF2). Code: `check.rs`. Evidence: xzF2.

### D270 `xz` is the oracle, and it answers at two levels
`xz --list -vv --robot` for the table a read is addressed through, and `xz -dc` for the bytes it returns, so a failure
says which is wrong instead of meaning either; a listing that does not tile the file exactly is an error, not a weaker
table. A change to reading behaviour is done once the sweep has run over it. Rejected: backend against backend — implied
by both agreeing with `xz`, and green while both are wrong. `xz` cannot referee the taxonomy (XZ9): there the expected
variant comes from the recipe that damaged the file. Code: `harness/src/oracle.rs`. Evidence: XZ6.

### D271 What the sweep is, and every harness binary names the build it ran
Structured pairs plus one exhaustively swept fixture; every pair twice (one long-lived reader shuffled, one built for
the pair) and under every compiled backend; the oracle decoded once per fixture but pinned to the literal pipeline on a
few pairs. A harness binary whose behaviour depends on the build's features states them in its own output, the sweep its
backends and `corpus` and `bench` theirs: their configuration comes from a command line written in a document, so the
line that gets quoted shows a mis-featured run. Rejected: asserting a backend count, the pure build carrying one;
keeping the command lines and the docs in agreement by discipline. Code: `harness/src/sweep.rs`, `harness/src/bin/`.

### D272 The gate's cost is the constructed corpus's, and four cuts are refused
The constructed corpus gates a change and nothing sets a wall-clock target, so shaving it moves a line placed
deliberately. Rejected: the exhaustive sweep behind `#[ignore]`, leaving neither the gate nor "not done until swept"
enforceable; the exhaustive set in one order, which is the state property itself. Rejected on judgement, so revisitable:
deleting `tests/reader.rs`'s structured sweep; shrinking the exhaustive fixture, a corpus change since the fixtures
crate pins it as the smallest non-empty file.

### D273 `bulk-blocks.xz` is out of the byte differentials, and in the block-level ones
Its many blocks would add pairs that each restart a block to ask `many-blocks.xz`'s question, at the cost of most of a
sweep again; the block-level, piece and walk differentials, which iterate `FIXTURES`, take it cheaply. The exclusion is
a name in `swept_fixtures`, which `tests/common` re-exports as `intact`, not a flag on the fixture: a flag prices every
differential at the one that is expensive, and a differential names one list or the other. Code: `harness/src/sweep.rs`.

### D274 The walk is gated on a call count, never on a clock
`reads <= streams + 1` plus a byte bound, over the listable fixtures and over concatenated streams at two magnitudes, so
slope and intercept are both pinned; a count is this crate's own decision and identical on every machine. Rejected: any
hardware counter or clock in `cargo test`, which decays to red on the next machine or to a band widened until it is
green; a many-stream fixture in the corpus — no oracle is needed, so it is built in memory. Evidence: `tests/walk.rs`.

### D275 A decode has two width axes, and the block-level check varies the input one
Every block is decoded alone at the default `INPUT_CHUNK` and at `SMALL_CHUNK`: no fixture payload approaches
`INPUT_CHUNK`, and under `xz4rust` that boundary is where its temp buffer lives. Rejected: a chunk axis on the sweep,
multiplying its pairs to cover a block-level fault; leaving the small chunk to the real-corpus pass. The output axis is
the seam's resumption (D233), and is failed separately. Code: `decode.rs`'s tests.

### D276 The corpus is generated, not committed, from synthesized input, and answers to two things only
This crate's source and the system `xz` (XZ6): no dependencies, a hand-rolled PRNG and CRC32, so no `cargo update` moves
a fixture, and input synthesized from seeded random and repeated text, never read from the system, whose bytes differ
per machine. The stamp hashes the source, a forgotten version bump otherwise leaving a stale corpus every later test
trusts; stale files are not pruned. A fixture whose question is its dictionary declares one sized to it. The real corpus
is not in `cargo test`: its pass is a manual detached run, what a change is confirmed against, never what gates it.
Code: the fixtures crate. Rejected: fixtures built from system files; committed fixtures.

### D277 Chosen ranges for the bulk read, and claims about the pool's own state
The pair axis is refused here — the sweep's pairs times a worker pool is another order of cost — so a fixed set of
ranges covers what a range read can be wrong about, each asserted to cover the blocks it was chosen for. A pool owes
what no byte property sees, N workers delivering N-1's throughput being invisible to every one: threads started, slots
overlapped, the whole fetch log, a drop that joins. Rejected: a localizing fixture. Evidence: `tests/range.rs`.

### D278 The footprint's oracle is the kernel, and the bound is two-sided
`measured <= published <= 2 x measured` over RSS differenced across groups of held decodes, the smallest delta taken:
RSS only over-reports, so the minimum is closest and a contaminated sample is excluded, not averaged. A bound checked
only from below decays into a number nobody can act on; only from above it stops being one. Rejected: a counting global
allocator, the crate's first `unsafe` beside a shipped unsafe-free claim. Evidence: `tests/footprint.rs`.

### D279 The request sequence is gated by five fetch policies and a derivation, not by the machine against itself
Driving the one parser (D218) and comparing with `SeekTable::from_source` compares it with itself, so the axis is five
fetch policies — minimal, superset, whole-file, straddling, speculating — over one machine, each owing the shipped
driver's table, and each request's *kind* comes from `walklog::requests`' derivation off the finished table rather than
from the machine, which says nothing. Attribution fails unless the emitted sequence *is* that derivation, element for
element; a speculative fetch is not the answered request's miss. Rejected: the machine against the shipped driver alone,
vacuous; all five over the real corpus file, where two pay a seek per logical request and one reads the whole of it.
Evidence: `tests/drivers.rs`.
