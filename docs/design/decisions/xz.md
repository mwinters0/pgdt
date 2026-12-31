# The `.xz` addressing layer

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. Reading an `.xz` file by position: its byte source, the
footer walk and the seek table it builds, the block-payload seam and its two backends, the reader, the block tasks and
the pool, the check algorithms, the `xz-seek` binary, and the differential harness against `xz`. `pgdt-xz-seek` and its
three sibling packages; `pgdt-io`'s use of it is "The compressed source and the cache"'s. Its entries bind these
packages alone, a rule binding the whole project being `../roadmap.md`'s "Standing rules".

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
fewer where streams share a window and once more for an index that read did not carry whole, and the first block
header's lookahead grows that read forward. Rejected: the lookahead bought out of the backward reach, a second read on
any stream with a large index; a cursor forward through the index; a stride affordance or an announced lookahead — a
parallel `xz` holds the *uncompressed* size constant, met divided by a content-varying ratio; sampling one file-wide
dictionary size. No throughput target: the walk runs once a file. Reopens: stream padding to a compressed boundary.
Code: `walk.rs`. Evidence: `harness/src/bin/drivers.rs`'s command, `tests/walk.rs`.

### D217 The walk's failures are three, and the lines between them
`NotXz` is the magic at offset 0 and nothing else, keeping a random file apart from a clipped one. `Truncated` is the
structure running off the end, a missing footer magic included; a missing end is a cut only at the tail-most stream.
`IndexInconsistent` is every way an index region can be present and disagree with itself: a caller acts on all of them
alike, the file damaged where its shape is written, and the offset each carries says where. Rejected: drawing the
truncation line at the footer's CRC32, which calls a flipped bit a cut; a variant for container damage apart from the
index's; one for an unsupported version. Evidence: XZ11.

### D218 The crate fetches nothing: a sourceless `Layout` and a footer walk the caller drives
What needs no bytes takes no source (`Layout`, D239); what needs them takes them from the caller, through a
`CompressedSource` it pulls or by pushing into `Walk`, the footer parse written once as a machine that `walk` drives
through `Backfill`, its read cache, for the synchronous path, so every gate on the walk covers the machine. `supply`
takes the request back as a value, so no request kind is public and "nothing pending" is no state. No executor, no
allocator choice, no `unsafe`. Rejected: an async API, an executor in the unsafe-free graph and a runtime a library
fixes; a sans-IO `read_at`, which a caller holding block handles (D248) already spells out; `next_request()`; a public
request kind, which no speculating cache needs (D216); `supply(request, at, bytes)`, an `at` every exact-fetch caller
fills in. Code: `walk.rs`, `layout.rs`. Evidence: `tests/drivers.rs`.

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
(D224) and a size cross-check against the source, never a re-walk. Rejected: a binary format of ours; the walk a child
of the table, which has two producers, the walk and a caller's copy, and whose `Walk` `pgdt-io` drives without it. Code:
`table.rs`. Evidence: `tests/roundtrip.rs`.

### D221 Every table field is an `xz --list -vv --robot` column, or one derivation from them
It makes the table oracle a field-for-field diff rather than a spot check, so a field `xz` prints nothing of is a field
nothing checks. `BlockEntry::unpadded_size` is derived from the header and payload sizes and the check's,
`StreamEntry::check` from the check's name; `first_block_dict_size` reads the first `block` line's `filters` column.
Reopens: a field with no column, which owes its own evidence. Evidence: `tests/walk.rs`'s
`the_walk_is_the_oracle_s_table_for_every_fixture_xz_can_list`.

### D222 The filter chain is not in the table
A block's header is read at seek time regardless: its CRC32 is what evidences that a `compressed_offset` points at a
block header at all. So storing the chain saves nothing, a decode out of a fetched window reading the header from that
fetch and a positioned one paying a read of its own for the detector, and makes the persisted table variable-length.
Rejected: the chain in `BlockEntry`. Code: `block.rs`.

### D223 `first_block_dict_size` is a fact about one header, and `Option` spells the one absence
Per stream and per *first* block, the header the walk's read of each stream reaches, and the dictionary is the one
footprint term a header declares. It states what the walk read, so it cannot be wrong; a bound on it understates only
where a producer varied a chain mid-stream (XZ23, KD214), under a `memlimit` backstop charged against each block's own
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
decodes faster (`xzseek-backend`), and borrowing the oracle's own decoder leaves this crate's container parsing alone
under test; its safe `Stream::new_raw_decoder` over the header's own filter properties needs no `unsafe`. `xz4rust` is
the build in which no crate outside `std` permits `unsafe` (D268). Rejected: `xz4rust` as the default; one backend only,
the second being what keeps the pure build without a rewrite and proves the seam is not shaped around one crate. Code:
`backend.rs`. Evidence: `xzseek-backend`.

### D228 The seam holds no container knowledge, and buildability is declared there
It is told a chain, a payload and the block's two sizes — the least a backend decoding *streams* needs to find a
*block's* end — and names no offset, header or index. "This crate cannot build that filter" is a statement about a
backend, so the id table lives at the seam. Rejected: an id list in the header parse, one backend's capability on the
wrong side of the seam; concluding a block ended from the loop's counters, which makes `complete`'s cross-check a
tautology; concluding exhaustion from an empty input slice, a contract built on a coincidence. Code: `backend/seam.rs`.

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
The shipped seam builds a decoder per block; `pgdt_xz_seek_decoder_reuse` parks one per thread as a *spare* (two arms
may be alive on one thread), an arm for `xzseek-decoder-reuse` to price the per-block dictionary against. A Cargo
feature unifies across a graph, reaching production by an unrelated edge; `--cfg` comes from `RUSTFLAGS` alone,
`check-cfg` keeping `unexpected_cfgs` sharp for other spellings. Rejected: a checked-in patch, which rots and never ran
the differential gate; reuse shipped, or a spare per pool worker, which the figure does not carry; the re-take taken
with no decision waiting on it. Reopens: a re-take pricing it whole. `instructions:u` sees the zeroing only where
glibc's mmap threshold puts the dictionary in an arena, else the kernel zeroes it; the price grows as blocks shrink
against the dictionary, so the re-take counts `page-faults` on small blocks. Only `xz4rust` pays it, liblzma's
dictionary being unzeroed. Evidence: `xzseek-decoder-reuse`, `runs/dwal-48.5-window-20261203/readings.txt`.

### D233 The seam takes either slice empty, and the `xz4rust` arm pays for it
`decode.rs` offers an empty output slice once a block's last byte is out and an empty input slice once the payload is
spent; `liblzma` answers either, short of the payload's end, with no error and `xz4rust` refuses an empty input slice
(XZ16), so the arm absorbs it. The trailer push is therefore also the block's drain — a BCJ chain holds a bounded tail
back (XZ18) and the trailer is the only input left to release it — so it produces real block output and resumes against
a narrow caller buffer. Rejected: a `finish()` entry point, or a `decode.rs` that guarantees room.

### D234 A fault is classed by phase, and in the trailer by position
One decoder parses the header this crate wrote and the payload the file supplied, and variants that read as chain faults
are raised from payload bytes, so the arm records whose bytes it is offering and `fault` says only *whose* a variant can
be. The trailer's first byte goes in a call of its own: a payload that never ended is refused on it (XZ28) or moves
nothing, so a failure there is `Data`, the variant unconsulted, and one behind it is ours, which makes the positional
rule total. Rejected: a variant's class read alone, without the phase; the block's stated sizes being spent as the
position, which a payload that never ends can also reach; mapping the one variant to the file, which misses the call
that moves nothing; routing the first byte's branch through the variant map, which fires the assertion on a corrupt
file. Evidence: `decode.rs`'s tests.

### D235 `BlockDecode` holds no source, and a loan sits beside the owned buffer
Source-per-call keeps `Reader` from being self-referential and `BlockDecode` lifetime-free — the shape the pool decodes
in — so borrowed input is an extent re-derived per call, held beside `input: Vec<u8>` rather than in an `enum Input`,
which would give up a surviving allocation and disjoint borrows. Rejected: an `Rc`/`Clone` bound on `CompressedSource`;
`BlockDecode<'a>`; an `expect` where a re-derivation declines, `slice_at` saying declining is always correct (D213).

### D236 The memory limit is checked from our own parse, in dictionary bytes, before any backend object
LZMA2's dictionary size is one property byte of the header this crate parses, so the limit is a comparison against a
number in hand: no allocation attempted, alike under both backends, no `unsafe`. Dictionary bytes are the honest unit,
the dictionary being the only footprint term a block declares; the rest are this crate's, or capped by it (D240). The
default admits every preset `xz` writes, `-9` included (XZ3), rather than the format's ceiling, so a refusal means
hostile input or a dictionary stated by hand. Rejected: `lzma_raw_decoder_memusage`, FFI-only and backend-bound. Code:
`decode.rs`, `block.rs`.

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
handle is spent, `failed()` telling it from a delivered one, so a second call never meets a pool already stopped at the
fault and reports the damaged file as the caller's source failing. Rejected: poisoning the range, discarding bytes
verified; `Error: Clone` so the fault re-raises, an `Arc` in a public field changing what a spent handle reports rather
than what it can do. Code: `reader.rs`, `range.rs`.

### D239 `Layout` is a value the reader holds, and the reader keeps every forwarding method
The seven queries reading no byte are a sourceless handle's; `Reader<S>` holds one and forwards, so the synchronous path
stays the tested one. `Builder::layout` takes the file's size as a `u64`. `Reader::layout` is the one route from a
walked file that cannot disagree with what a rebuild re-states from memory (D240). Rejected: striking `Reader::layout`,
a caller holding a reader hoisting it by hand; a trait the reader implements, unnameable by an async caller; dropping
the forwarding methods. Code: `layout.rs`. Evidence: `tests/layout.rs`.

### D240 What one decode holds is one number, its terms reachable apart, and `memlimit` is neither
`decode_footprint()` maximises dictionary (each stream's first block's, KD214), input chunk and backend state
file-wide, so a pool-sizing caller asks once, and is never zero, safe as a divisor. A lending source allocates no input
chunk, so `decoder_bytes()` is published and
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
`BufferTooSmall` (D250) and `OffsetPastBlockEnd` (D249). `Io` is the caller's source or the machine failing, never
corruption; `InvalidTable` the index fault found in a persisted table, which a caller drops rather than blaming the
file; `UnsupportedCheck` a reserved check id under `Full`. Rejected: `From<io::Error>`, fabricating offset 0 and making
the sharpest field a lie; a fabricated zero; a separate `OpenError`, two enums for every caller that opens and reads.
Coverage is asserted per configuration. Code: `error.rs`. Evidence: `tests/taxonomy.rs`.

### D245 `BlockDataError` means the block did not decode, not that the coder derailed
The wide statement survives the backend seam; `uncompressed_range` is the whole block's, past the damage unrecoverable
and before it unverifiable. Under `xz4rust` an index overstating the size of a block whose header declares none reads as
one (KD211). Rejected: `IndexInconsistent`, which sends a caller to discard a table that is right; `BlockCheckFailed`,
since a `--check=none` stream has none and `Verify::Off` computes none; a variant splitting our own chain bug from a
corrupt file.

### D246 A panic names no offset in a file and is reachable by no correct caller
Both halves bind. Bytes supplied beginning past the walk's request's start, or a block handle moved backward (D249), are
a caller contradicting itself and panic; bytes ending early are the file's length and earn `Truncated`; `BufferTooSmall`
names no offset either, but a correct caller meets it as a runtime fact, so it is a variant. A value reaching the crate
from a file, or from a table a caller persisted, is data however wrong, and earns a refusal. The criterion is recorded
rather than the cases because the cases get misapplied: "driver misuse panics" reads as a rule about a call's shape.
Code: `walk.rs`, `task.rs`.

### D247 The pieces are a second product, and a task carries its block's *resolved* check
`BlockTask` is `Copy`, `Send` and `'static` and carries no bytes: a consumer that decodes *and* parses one block on one
thread never wants ordered delivery, and a pool handing back ordered bytes forecloses it. A `Window` cut to the task's
own `compressed_range()` is a guaranteed shape — no input chunk, header out of memory — trading a capped chunk for a
whole extent. The check is resolved in the task because it is written on the *stream*: a `BlockEntry` and a `Check`
handed out apart can pair wrong, which refuses an intact block as damaged or, for a reserved id of the same size, leaves
it unverified. Rejected: a public `BlockDecode`, pairing a block with its check by hand.

### D248 A block handle is rooted on its task, completed by an explicit call, and forward-only
`BlockTask::begin` opens the incremental decode for a caller whose buffer budget is smaller than a block, while
`BlockDecode` stays private (D247). `complete` consumes the handle, so an unverified block reads as a value dropped;
over a window holding the block whole it verifies what a small budget could not. A failed handle answers its failure
again, to any call but a read into no room, since zero says *exhausted and checked*. Rejected: `Drop` completing it, the
drain needing the source and able to fail; a `debug_assert` or `#[must_use]`, neither reaching the site; a `route()` on
the handle; a variant for going backward, `position()` being free, so that is a panic (D246); a failed source read tried
again in place, what its call had decoded being lost. Code: `task.rs`. Evidence: `tests/pieces.rs`'s handle tests.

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
dictionary. It is not a sound ceiling (KD214); `memlimit` is. Code: `plan.rs`.

### D254 One fetch policy at every worker count, and two spare windows above one
`BlockTask::fetch_window` serves the pool's fetch stage and the one-worker path alike; only the buffer differs.
`QUEUE_DEPTH` and the plan's window term are one decision written twice: windows coupled to slots leave the fetcher
nowhere to put block *k+1* while all N slots are busy. One worker has no fetch stage, and charging it the spares would
overstate where the number is most load-bearing. Rejected: skipping the fetch when a source lends (KD215), which needs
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
Workers poll the flag before each decoder call and the fetcher between blocks, so a join waits at most one block's
decode (KD237) or fetch, and nothing here may panic — a handle is dropped on a blocking thread inside an async runtime.
The pool runs with the decoders a machine will start, and with none, or no fetcher, falls back to the one-worker path:
less memory than the plan reported, and no failure a caller could act on. A decoder's panic is caught and sent as its
block's fault, so the blocks before it still deliver. Rejected: a `cancel()`, when a repeated fill already stops; a
panic hanging up the free list, whose sender is the head's, itself waiting. Code: `pool.rs`. Evidence: its tests.

### D258 The slot and the copy are the price of ordered, verified delivery
A block's check is compared as its last byte decodes, so bytes cannot both be handed over as produced and be verified
first; a caller's buffer smaller than a block means the block lands whole elsewhere (KD213). Rejected: streaming into
the caller's buffer at one worker and verifying after — a guarantee holding at eight workers and not at one is worse
than either; an iterator of owned chunks, an allocation below the caller's pool; out-of-order tagged chunks, moving the
reorder buffer into the caller, who has `BlockTask` (D247) for that. Code: `range.rs`.

### D259 The command line follows `xz` first: flags, arity, and the size grammar
Flags mean what `xz` means; wording does not. `-M` diverges: it bounds the dictionary a *block* declares. It takes
`xz`'s special values (XZ27): `0` resets it to its own default, `max` lifts it. `-t` and `-l` are spent, so the tool's
own flags are long but `-o`, which `xz` lacks. A flag the combination leaves unread is refused once typed, `clap`'s
value source telling it from a default, so `--verify streaming` under `--dry-run` is refused. The suffix grammar
strictly supersets `xz`'s, which stops at `G` (XZ20); `1kB` is 1024 as there. Rejected: `--backend`, backends the sweep
holds identical and `--version` naming the build; `-c`; subcommands; `-M 0` lifting the limit, as `xz`'s does only for
its default being none, which would turn D236's guard off by a value meaning the default; `-M 0` refused. Code:
`cli.rs`, `size.rs`.

### D260 Three exit codes, and `-q` and `-Q` independent
`xz`'s `0`/`1`/`2` with its monotonicity (XZ21): every library error and every command line `clap` refuses is `1`, help
and version `0`, `2` the unsupported check alone. Rejected: `clap`'s `2` for bad usage, which a caller following `xz`
reads as bytes delivered; a code per failure class — a caller that branches is a program, and `Error`'s coordinates beat
an integer. `-q` governs what prints, `-Q` only whether a warning reaches the status, as in `xz`; the ladder folds once
rather than stepping. A command line that never parsed reports regardless of either. Code: `report.rs`, `cli.rs`.

### D261 The binary reads through `read_range`, and finds the unsupported check itself
So the one binary exercises `read_range`, `plan_range`, `Bulk` and the pool end to end; hence `Reader<Arc<File>>`.
`Full` and `Streaming` differ here only in what a reserved check id does, not in how much is decoded — the seek-away
escape is `read_at`'s alone. The library raises nothing for a reserved check outside `Full`, so
`report::touches_unsupported_check` reads the table first and is consulted on success. Code: `main.rs`, `report.rs`.

### D262 The sidecar is a flat JSON envelope the binary owns, and a bad one is never silently re-walked
Hand-mirrored `Dto`s, versioned by the envelope, so its shape is the tool's own and not `SeekTable`'s serde form, which
is `pgdt`'s cache's (D220). Staleness is the size cross-check plus the CRC32 of each block header a read reaches, never
a path or an mtime. Unreadable, or refused by `open_with_table`, both error: re-walking hides a bug in our writer and
undoes the `InvalidTable`/`IndexInconsistent` split. A read failing at a byte of the file names the sidecar its table
came from, a stale table and a damaged file failing alike. Rejected: the library's serde form; a packed format, which
asserts no shape; a re-walk to tell those two apart. Code: `sidecar.rs`.

### D263 A fixed default budget, and a ceiling reported beside the footprint
`--threads 0` (every core) resolves in the binary alone; defaulting parallel where the library defaults serial obliges a
bound. It is `xz`'s 32-bit `mem_ceiling`, not its `-T0` default (XZ22): a default must be predictable, and
`lzma_physmem()` is cgroup-blind, so a RAM fraction over-promises worst where it matters. Rejected: `total_ram/4`
clamped; a cgroup-discovered limit. `dictionary_ceiling` (`-M` times the admitted workers) bounds a footprint term
rather than adding one, named apart so summing both fails loudly. Code: `plan.rs`.

### D264 The binary publishes no figure; its evidence crosses a process boundary
A binary's startup and argument parsing are dominated by any real input's decode, so a figure of its overhead prices
nothing a decision rests on. What is observable only across the process boundary is asserted in its `tests/`, every pure
decision in `src/`. Rejected: a CLI-overhead figure. Code: `pgdt-xz-seek-cli`'s `tests/`.

### D265 The harness is its own member, and the dev-dependency cycle it makes is kept
A `[[bin]]` of the library cannot see a dev-dependency, promoting the edge to a normal one is a cargo cycle, and the
oracle's parse is wanted outside `cargo test`. The cost is one permanent constraint: a unit-test binary links two
instances of the library, so anything `src/` calls of the harness returns plain data, which keeps the block-header
differential in `src/`, and the declining wrapper (`Declining`) is the library's own `cfg(test)` type, the two
instances' `CompressedSource` traits being different. Rejected: `tests/support/mod.rs`; a leaf parser split out to sever
the cycle, stranding that test; plain `pub` or a `testing` feature for `Declining`. Reopens: a harness API forced to
speak the library's types on the `src/` side. Code: `harness/src/lib.rs`, `source.rs`.

### D266 No edge names a backend but the library's dev-dependency on itself
Which backend is compiled is a build's choice. The library's tests reach `serde` and `xz4rust` through a dev-dependency
on itself, its `default-features = false` what makes the pure build mean it, and `liblzma` through the package's own
defaults; the harness resolves no backend, its command lines naming the features; the binary offers no choice, so its
plain edge takes the default. The pure build is the library alone, `-p` with `--no-default-features --features xz4rust`,
which no other member's edge reaches. Rejected: a feature passthrough in the harness; a member asking for a backend,
which unifies into every build of the workspace. Code: the four manifests.

### D267 Two check implementations, chosen by `cfg`, and no `safe-checks` feature
The safe side has no optional dependency to switch on and is compiled under `any(not(feature = "fast-checks"), test)` —
absent from a `fast-checks` build but its tests — which no feature expresses. Its tests diff it against the reference
crates as unconditional dev-dependencies, never against `check::fast`, a diff that would not compile in the pure
configuration. Rejected: `safe-checks` as an additive feature — the losing side a path no standing command exercises,
and unification slowing every consumer. Code: `check.rs`, `check/safe.rs`.

### D268 The unsafe-free build is reached by absence, not by features, and its SHA-256 is written here
No feature closes any row: `crc32fast` and `cpufeatures` have none that does, `crc64fast`'s `fake-simd` still declares
`unsafe fn`, `sha2` keeps `cpufeatures` whatever `force-soft` says. So four crates leave the graph, `xz4rust` takes
`no_unsafe` (D230), and `crc` plus a SHA-256 written here fill what `xz4rust`'s private modules cannot. The published
SHA-256 crates read declare no `forbid` of `unsafe`, which the claim asks of every crate. A dependency gaining `unsafe`
with no escape is a deficiency, never a fork. Code: `check/safe.rs`, `scripts/unsafe_free.py`.

### D269 Every check is this crate's, and every structural CRC32 routes through the same swap
`liblzma`'s raw decoder verifies nothing (XZ5), so the block check is ours under either backend. The claim is that the
fast crates are *absent* from the pure build, which a call in `walk.rs` denies as fully as one in `check.rs`, so
the walk's and the header's CRC32s go through `check.rs` too. Rejected: `lzma_crc32`/`lzma_crc64` over FFI — `unsafe
extern` only, SHA-256 unbound, none of them in an `xz4rust` build; the structural CRC32s on `crc32fast`; `crc` for the
default build (`xzseek-checks`). Code: `check.rs`. Evidence: `xzseek-checks`.

### D270 `xz` is the oracle, and it answers at two levels
`xz --list -vv --robot` for the table a read is addressed through, and `xz -dc` for the bytes it returns, so a failure
says which is wrong instead of meaning either; a listing that does not tile the file exactly is an error, not a weaker
table. A change to reading behaviour is done once the sweep has run over it. Rejected: backend against backend — implied
by both agreeing with `xz`, and green while both are wrong. `xz` cannot referee the taxonomy (XZ9): there the expected
variant comes from the recipe that damaged the file. Code: `harness/src/oracle.rs`. Evidence: XZ6.

### D271 What the sweep is, and a harness binary the build's features change names those it ran under
Structured pairs plus one exhaustively swept fixture; every pair twice (one long-lived reader shuffled, one built for
the pair) and under every compiled backend; the oracle decoded once per fixture but pinned to the literal pipeline on a
few pairs. A harness binary whose behaviour depends on the build's features states them in its own output, the sweep its
backends and check implementation, `corpus` and `bench` theirs: their configuration comes from a command line written in
a document, so the line that gets quoted shows a mis-featured run. Rejected: asserting a backend count, the pure build
carrying one; keeping the command lines and the docs in agreement by discipline; the sweep naming its backends alone, a
check correct under one implementation saying nothing of the other's. Code: `harness/src/sweep.rs`, `harness/src/bin/`.

### D272 The gate's cost is the constructed corpus's, and four cuts are refused
The constructed corpus gates a change and nothing sets a wall-clock target, so shaving it moves a line placed
deliberately. Rejected: the exhaustive sweep behind `#[ignore]`, leaving neither the gate nor "not done until swept"
enforceable; the exhaustive set in one order, which is the state property itself. Rejected on judgement, so revisitable:
deleting `tests/reader.rs`'s structured sweep; shrinking the exhaustive fixture, a corpus change since the fixtures
crate pins it as the smallest non-empty intact file.

### D273 `bulk-blocks.xz` is out of the byte differentials, and in the block-level ones
Its many blocks would add pairs that each restart a block to ask `many-blocks.xz`'s question, at the cost of a good part
of a sweep again; the block-level, piece and walk differentials, over `FIXTURES` or a list naming it, take it cheaply.
The exclusion is a name in `swept_fixtures`, which `tests/common` re-exports as `intact`, not a flag on the fixture: a
flag prices every differential at the one that is expensive, and a differential names one list or the other. Code:
`harness/src/sweep.rs`.

### D274 The walk is gated on a call count, never on a clock
`reads <= streams + 1`, the magic's aside, over the listable fixtures, and over concatenated streams at two magnitudes
with a byte bound, so slope and intercept are both pinned; a count is this crate's own decision and identical on every
machine. Rejected: any hardware counter or clock in `cargo test`, which decays to red on the next machine or to a band
widened until it is green; a fixture of those stream counts in the corpus — no oracle is needed, so it is built in
memory. Evidence: `tests/walk.rs`.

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
overlapped, the whole fetch log, a drop that joins. Rejected: a localizing fixture; a figure of the pool's coordination
cost, `pgdt-io` decoding outside the pool. Evidence: `tests/range.rs`, `range.rs`'s own for threads and slots.

### D278 The footprint's oracle is the kernel, and the bound is two-sided
`measured <= published <= 2 x measured` over RSS differenced across groups of held decodes, the smallest delta taken:
RSS over-reports a partly used page or a sibling's allocation, so the minimum excludes a contaminated sample rather than
averaging it in, and under-reports a page reused while resident or never touched, so the fixture's blocks fill their
dictionary. A bound checked only from below decays into a number nobody can act on; only from above it stops being one.
Rejected: a counting global allocator, the crate's first `unsafe` beside a shipped unsafe-free claim. Evidence:
`tests/footprint.rs`.

### D279 The request sequence is gated by five fetch policies and a derivation, not by the machine against itself
Driving the one parser (D218) and comparing with its synchronous driver, `walk`, compares it with itself, so the axis is
five fetch policies — minimal, superset, whole-file, straddling, speculating — over one machine, each owing the shipped
driver's table, and each request's *kind* comes from `walklog::requests`' derivation off the finished table rather than
from the machine, which says nothing. Attribution fails unless the emitted sequence *is* that derivation, element for
element; a speculative fetch is not the answered request's miss. Rejected: the machine against the shipped driver alone,
vacuous; all five over the real corpus file, where two pay a seek per logical request and one reads the whole of it.
Evidence: `tests/drivers.rs`.
