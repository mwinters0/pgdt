# `xz-seek` — initial design handoff

**Frozen.** This file records what we thought at the start and is never edited
again (`docs/process.md`, "Freezing"). What is *true now* lives in the roadmap,
the phase specs and `docs/status/STATUS.md` — none of which exist yet. The next
session is a **grilling**, not an implementation.

It was written from `pgdump_query`, the first downstream, on 2026-09-02, at the
moment that project's P13 (compressed input) discovered it was blocked on a
library nobody had written. Its requirements are the ones stated here; a second
downstream may want more, and the grilling is where that gets decided.

The name is provisional. `xz-seek`, `xzseek`, `seekable-xz`, `xz-index` and
`xz-random-access` were all free on crates.io on 2026-09-02.

---

## The problem, in one sentence

**Given an `.xz` file and an uncompressed byte offset, return the bytes at that
offset without decoding the file from zero — and do it over a byte source the
caller supplies, not a file the crate opens.**

## Why this crate exists: nothing does that

Surveyed on 2026-09-02, by reading the sources rather than the summaries:

| Crate | License | What it has | Why it is not this |
|---|---|---|---|
| `liblzma` 0.4.8 / `liblzma-sys` (vendors xz 5.8.3) | MIT/Apache | the fastest decoder available; `lzma_index_buffer_decode`, `lzma_block_header_decode`, `lzma_block_decoder` | those three are **raw FFI only** — the safe API is `new_stream_decoder`/`new_raw_decoder` and nothing else |
| `lzma-rust2` 0.20.1 | Apache-2.0 | `StreamHeader`, `StreamFooter`, `Index`, `BlockHeader::parse`, multi-stream block scanning, a parallel block decoder | every one of them **private**; the sole public hook is `XzReaderMt::block_count()`, and **no `Seek` impl exists anywhere in the crate** |
| `xz4rust` 0.2.3 | MIT | pure-Rust, no-std, memory-safe decoder; public `XzBlockHeader`, `XzCheckType`, decoder reset, caller-driven in/out buffers | a decoder, not an addressing layer — no index parsing, no seek table |
| `gibblox-xz` 0.0.2-rc.4 | **GPL-3.0-or-later** | the closest in shape: async block reader over xz, decoded-block cache, footer scanning, multi-stream | GPL, pre-alpha, hard-caps an uncompressed block at **64 MiB**, and drags in `gibblox-core`'s own `ByteReader`/error framework |
| `ixz-core` 1.0.0 | BSD-2 | pixz-compatible indexed extraction; seeks to a block's compressed offset | extraction-oriented (`WantedFile` → `Write`), not a positioned read; provenance is poor — `repository = "https://github.com/example/ixz-core"`, authors "ixz contributors" |
| `iluvatar` 0.3.0 | MIT/Apache | random access to compressed **tar/cpio** via decompression checkpoints | archive-scoped, checkpoint model rather than block addressing |

The substrates all exist and two are permissively licensed. **The addressing
layer is the gap**, and it is the same gap for every consumer who wants to read
part of a large `.xz` rather than all of it.

## Philosophy

**The decoder is borrowed; the addressing is ours.** LZMA2 decoding is hard,
well-solved and not interesting here. Parsing a stream footer, an index and a
block header, and turning them into a table that maps uncompressed offsets to
compressed ones, is easy, unsolved in public, and the whole product.

**Correctness is demonstrated differentially, not argued.** The reference
implementation is `xz` itself, it is installed everywhere, and it can be
diffed against for every offset of every fixture. A crate in this position that
ships without that harness is asking to be trusted, which is the wrong request.

**A positioned read is the primitive, not a stream.** `Read + Seek` is the
familiar idiom and it is the wrong one: it makes the crate own a cursor and a
stream, which every caller then has to work around.

## The use case that shaped it

`pgdump_query` reads multi-hundred-gigabyte PostgreSQL dumps through one
abstraction:

```rust
trait ByteRangeSource {
    async fn read_range(&self, offset: u64, len: usize) -> Result<Bytes>;
    async fn size(&self) -> Result<u64>;
    async fn stored_size(&self) -> Result<u64>;   // bytes on the device
    async fn modified(&self) -> Result<Option<SystemTime>>;
}
```

Almost every read it makes is sequential, and exactly two are not: a replay pass
re-reads a block it has already walked past, and a text-attachment pass re-reads
the gaps behind a finished scan. Over a forward-only decompressor those two
become a decode from byte 0 of a 730 GiB stream. That is the entire reason this
crate exists, and it generalizes: any consumer with a structural index over the
uncompressed bytes has the same two reads.

## Requirements

### R1 — Positioned reads over the uncompressed stream

The primary operation is `read_at(offset, buf) -> usize` (or equivalent): fill
`buf` from uncompressed offset `offset`. **Sync, not async**, and **positioned,
not `Seek`** — the caller wraps it in `spawn_blocking` and holds it behind its
own mutex, so the crate needs no runtime, no interior mutability and no seek
cursor of its own.

### R2 — The compressed bytes come through a trait

The crate must not open files. It reads its compressed input through a
caller-supplied trait — the moral equivalent of `read_at` over the *compressed*
file — so the same crate serves a local file, an `mmap`, an in-memory buffer,
and ranged HTTP GETs against an object store. A convenience `impl` over
`std::fs::File` is welcome; a hard dependency on one is not.

### R3 — The seek table is a first-class, extractable value

**The requirement most likely to be designed away, and the one without which
the first downstream cannot use the crate.**

Building the table means walking the file's stream footers. On the real target
file — 31,150 concatenated streams, 40,397,009,888 bytes — that walk takes
**85 s** on an HDD, because each footer is a separate seek. Downstreams persist
their own structural indexes and must be able to persist this table beside
them, or every run pays 85 s again. Over ranged HTTP the same walk is 31,150
round trips.

So the crate must offer:

- `index()` — hand back the seek table as a value the caller can serialize. Its
  representation must be documented and stable enough to persist, or the crate
  must offer its own serialization. What the caller needs is the table's
  *contents*: enough to reconstruct a reader without re-walking.
- a constructor that **takes** a previously obtained table and does no walk. A
  reader built that way must be indistinguishable in behaviour from one that
  walked.
- `uncompressed_size()` — the exact total, from the index. The first
  downstream's read layer takes this before its first read and clamps every
  read against it, so an estimate is not usable. xz can answer it exactly,
  which is why xz is the codec being addressed.

### R4 — All three shapes, and honesty about which one you have

| Shape | Produced by | What it must do |
|---|---|---|
| One stream, many blocks | `xz` 5.6+ default (`-T0`), any `-T>1`, `--block-size` | seek per block; the index is one footer read |
| Many streams | concatenation | seek per stream; the index is one footer read *per stream* |
| One stream, one block | `xz -T1`, xz older than 5.6, library writers | be correct, necessarily by decoding from zero |

The third shape must **work**, not be refused — but the reader must be able to
say which shape it has and what a backward seek will cost, so a caller can warn
its user rather than stall silently. Something like `seek_granularity()`, or a
descriptor carrying block count, block sizes and whether random access is
meaningful.

**No fixed cap on block size.** `gibblox-xz` is unusable downstream for exactly
this reason: it caps an uncompressed block at 64 MiB, and the target corpus
includes a file written with `--block-size=128MiB`.

### R5 — Bounded, predictable memory

The first downstream runs scans in a **512 MB cgroup** and treats the allocator
as part of its measurement apparatus.

- Memory must be a function of the dictionary size and the caller's buffer, not
  of the block size or the file size. Decoding a 128 MiB block must not
  materialize 128 MiB.
- The dictionary is the floor: the target file uses LZMA2 with an **8 MiB**
  dictionary (`xz -6`), and the format permits up to 1.5 GiB, so the reader must
  expose a memory limit and fail cleanly rather than allocate whatever the file
  asks for.
- Any decoded-block cache must be opt-in, bounded, and **off by default**. The
  first downstream's access pattern is sequential; a retained block is pure
  overhead for it.

### R6 — Integrity is checked, not skipped

xz carries a per-block check — the target file uses **CRC64** — and the first
downstream's posture is that a dump is read exactly or refused. A block decoded
without verifying its check is a silent-corruption path, so verification is on
by default. It may be defeatable by an explicit call; it may not be the default.

Verification is only meaningful over a whole block. A reader answering a 1 MiB
positioned read out of a 24 MiB block either verifies the block as it streams
past, or documents plainly that partial reads are unverified. Say which.

### R7 — Errors distinguish "not xz" from "broken xz"

Callers sniff the six-byte magic `FD 37 7A 58 5A 00` before wrapping a source,
so the crate may assume its input claims to be xz. It must then distinguish, in
its error type: not xz at all; truncated; index inconsistent with the blocks;
block check failed; unsupported filter; memory limit exceeded. A single
"invalid data" variant is not enough — downstreams report a different sentence
to the user for several of these.

## Substrate

**Build on `xz4rust`** — MIT, pure Rust, no-std, memory-safe, with a
`no_unsafe` feature and public block-header and check types. It is what
`gibblox-xz` chose for the same job.

The container parsing is this crate's own code under any substrate, so the
*decoder* backend is genuinely swappable; structure the crate so a second
backend can go behind a feature.

**The first benchmark decides whether that second backend is ever built.**
`liblzma` reaches ~446 MB/s of plaintext per core on this corpus; `xz4rust`'s
figure is unknown, and it matters — the first downstream is comparing against a
~240 MB/s uncompressed scan. Benchmark `xz4rust` against `liblzma` on a
stream-aligned slice of a real file before treating pure Rust as the permanent
answer.

*Not `lzma-rust2` as the starting point*, despite its having every primitive
needed: they are private, so adopting it means landing a public API upstream and
putting this crate's timeline behind someone else's review. Worth revisiting as
a contribution later.

## Scope

**In:** decode-side xz. Container parsing, seek-table construction and
serialization, positioned reads, shape reporting, memory limits, check
verification.

**Designed for, deferred:** parallel block decode. It is where the win is —
four `xz -dc -T1` processes on stream-aligned pieces of the target file reach
~1.48 GB/s against ~446 MB/s serial, near-linear — and it sits behind the same
positioned-read interface. It needs only to not be designed out: keep the block
decoders independent of one another and of any shared cursor.

## Non-goals

- **An encoder.** `xz` itself writes well-blocked files, and a test corpus can
  shell out to it.
- **Generalizing to gzip and zstd.** Neither answers R3's exact uncompressed
  size from its own footer: gzip's `ISIZE` is the length mod 2³², useless above
  4 GiB, and zstd's frame content size is optional and omitted by streaming
  writers. That difference is why the first downstream splits those codecs into
  a separate phase, and a crate that treats all three as one shape will get the
  size contract wrong for all three. A sibling crate sharing this interface is
  the shape that would work.
- **Owning I/O.** See R2.
- **Async.** See R1.

## Evidence

Measured on the machine this was written on (`CLAUDE.local.md` has the paths).

**The target corpus**, which is not distributable and is why the crate needs its
own constructed one:

- **Multistream** — the upstream download: 31,150 streams of one block each,
  ~24 MiB uncompressed and ~1.29 MB compressed per stream, 730.2 GiB
  uncompressed, LZMA2 with an 8 MiB dictionary, CRC64. Read out of its first 32
  bytes: the block header declares **neither** the compressed nor the
  uncompressed size, so both live only in the stream index at the footer.
- **Multiblock** — the same 730 GiB recompressed with
  `xz -T15 --block-size=128MiB`: one stream, ~5,700 blocks.

**Container shapes by producer**, on `xz` 5.8.3, compressing one 64.4 MiB file:

| Invocation | Streams | Blocks |
|---|---|---|
| `xz -1` (no `-T`) | 1 | **22** |
| `xz -1 -T4` | 1 | 22 |
| `xz -1 -T1` | 1 | **1** |
| `xz -1 -T1 --block-size=8MiB` | 1 | 9 |
| `cat a.xz a.xz` | **2** | 2 |

Since XZ Utils 5.6 the CLI defaults to multi-threaded, so the *default* output
is seekable for one footer read, and the non-seekable shape takes a deliberate
`-T1` or a pre-5.6 xz.

**Decode throughput**, on a 300 MiB slice cut at a stream boundary ~20 GB into
the multistream file (17.8× ratio there against 19.4× for the whole file, so it
is representative — the file's *head* compresses 54× and decodes at 357 MB/s,
which is not):

| Probe | Result |
|---|---|
| `xz -dc -T1`, one process | 5.59 GB out in 12.5 s — **~446 MB/s** of plaintext, 108% CPU |
| `xz -dc -T8`, one process | 12.65 s, 108% CPU — **no speedup at all** |
| Four `xz -dc -T1` on four stream-aligned pieces | 3.77 s, 397% CPU — **~1.48 GB/s**, near-linear |

The middle row is not an error: xz's threaded decoder parallelises blocks
*within* a stream, and every stream in that file holds one block, so its own CLI
cannot use more than one core on it.

**These are probes, not figures.** No harness, no `drop_caches` discipline,
nothing reproducible on another machine. They are evidence that the crate is
worth its shape; they are not numbers any document may quote.

## The test corpus this has to survive

| Fixture | Built with | Exercises |
|---|---|---|
| one stream, one block | `xz -T1` | the non-seekable path; decode-from-zero correctness |
| one stream, many blocks | `xz -T1 --block-size=64KiB` | block-granular seeking, the index-in-one-read path |
| many streams | `cat a.xz b.xz c.xz` | the footer walk, and cross-stream offset arithmetic |
| many streams, uneven | concatenate files of differing block sizes | that the table is built from each stream's own index |
| stream padding | four zero bytes between concatenated streams | the padding xz permits and `xz4rust` explicitly does **not** skip for you |
| every check type | `--check=none/crc32/crc64/sha256` | R6, including the `none` case |
| BCJ filter chains | `--x86`, `--delta` | filter chains beyond bare LZMA2 |
| large dictionary | `-9` (64 MiB dict) | R5's memory limit, and that it refuses rather than allocates |
| truncated | `head -c` a valid file | R7's truncation error, at several cut points |
| corrupted payload | flip a byte inside a block | R7's check failure — and that it fails rather than returning bytes |
| corrupted index | flip a byte in a footer | that a bad index is caught before it produces wrong offsets |

**The property worth fuzzing**, and the one that makes the crate trustworthy:
for every fixture and every `(offset, len)`, `read_at` returns exactly what
`xz -dc | dd skip=offset count=len` returns.

## What "done enough for the first downstream" means

`pgdump_query` unblocks on considerably less than the full set:

1. R1, R2, R3 and R4 for the **many-streams** and **many-blocks** shapes.
2. R6 on by default.
3. The differential test above, green over the constructed corpus.

R5's memory limit, R7's error taxonomy and the single-block shape can follow —
though the single-block shape must be *correct* early even if it is slow,
because that downstream declines to refuse it.
