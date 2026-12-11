# P18 — zstd and lz4 input

**`pg_dump`'s other two plain-format codecs, read as gzip is read**: a file
`pg_dump --compress=zstd|lz4` writes, or any other writer's `.zst` or `.lz4`,
opens, its first full pass building the checkpoint index later reads seek by,
and a seekable-format file seeks from its own table at open. It closes the
`--compress` and `.zst`/`.lz4` rows of
[`pg-dump-compatibility.md`](pg-dump-compatibility.md), and lands the decoders
P41's and P42's compressed entries read through. **Its first slice is
evidence**: the zstd resume this design stands on is proven before anything is
built on it.

## What the inputs are

Facts this phase decides against, found while grilling it.

**`pg_dump --format=plain --compress=zstd|lz4` writes one frame for the whole
file, at every major from 16 to 19.** Plain output takes one file handle,
opened once and closed once (`pg_backup_archiver.c`, `SetOutput` and
`RestoreArchive`); zstd's writes are all `ZSTD_e_continue` and the frame ends
only at `Zstd_close`, lz4's are all `LZ4F_compressUpdate` and the frame ends
only at `LZ4Stream_close` (`compress_zstd.c`, `compress_lz4.c`). No flush ends
a block or a frame early. 19 buffers its `fwrite`s and changes no frame. No
suffix is appended to `-f`'s name.

- **zstd**: no content size (the first call is `ZSTD_e_continue`, and only an
  `ZSTD_e_end` first call fills it), no content checksum (`ZSTD_c_checksumFlag`
  is never set), level 3 by default. The parameters are only level and `long`:
  with the size unknown, level 3 declares a 2 MiB window (windowLog 21), level
  1 512 KiB, levels 9–10 4 MiB, and `long` 128 MiB (windowLog 27).
  `workers=N` is parsed and warned unsupported, so output is single-threaded
  everywhere.
- **lz4**: an LZ4 frame with zero-filled preferences beside the level — no
  content size, no content checksum, no block checksum, 64 KiB **linked**
  blocks.
- **Several frames** appear only in the archive formats, one a data entry
  (`EndCompressorZstd`, `EndCompressorLZ4`) — P41's and P42's input, not
  this phase's.

**Resuming a zstd frame at a block boundary needs four things** (RFC 8878,
§3.1.1.3 and §3.1.1.5): the window, up to the frame's declared size; the
Huffman table of the last compressed literals section, which a `Treeless` one
reuses; the three FSE tables in effect, which `Repeat_Mode` reuses; and the
three repeat offsets. **libzstd takes all four as a dictionary**: a
zstd-format dictionary (magic `0xEC30A437`) carries a Huffman description,
three FSE normalized-count descriptions, three repeat offsets and content used
as history (`ZSTD_loadDEntropy`), through the stable
`ZSTD_DCtx_loadDictionary`, so a checkpoint is resumable by stock libzstd
without a fork in every table mode but a repeated RLE table, which no
dictionary seeds and the first block after the checkpoint restates
(`decisions.md`, "D283"). No libzstd API hands back the tables or the
offsets a decode is holding. A frame's block headers are 3 bytes, each stating
its compressed size, so its blocks are walked without decoding; their
plaintext sizes are not.

**Resuming an lz4 frame of linked blocks needs the last 64 KiB of plaintext
alone**; there is no entropy state. Block headers are 4 bytes and walkable.

**Other writers.** `zstd -T` writes one frame, its jobs past the first
resetting the repeat offsets and entropy but reading the previous job's tail
as history. `pzstd` writes independent frames, each behind a skippable frame.
The **seekable format** (`contrib/seekable_format`) ends the file with a
skippable frame (magic `0x184D2A5E`) holding one compressed and one
decompressed `u32` size per frame and an optional XXH64-low checksum, behind a
9-byte footer ending in `0x8F92EAB1`; `t2sz` and `zeekstd` write it, the zstd
CLI does not. Nothing open-source indexes an arbitrary single zstd frame but
a .NET project storing window, tables and offsets per resume point;
`indexed_zstd` and `ratarmount` seek only at frame starts.

**Already in the workspace's lock**, through DataFusion's Parquet: `zstd`
0.13/0.14 over `zstd-sys` 2.1.0 (libzstd 1.5.7), and `lz4_flex` 0.14, which
decodes a block against a dictionary (`block::decompress_with_dict`). A pure
Rust zstd decoder (`ruzstd`) is 1.4–3.5× slower than libzstd by its own
README.

## What the phase reads

**zstd and lz4 both**, in every shape their writers leave. lz4 is read because
it is `pg_dump`'s own output and so a compatibility gap rather than a scope
choice (`pg-dump-compatibility.md`, the `--compress` row), and because P41's
and P42's lz4 entries read through the decoder this phase lands rather than
refusing; a checkpoint of it is 64 KiB of history, the cheapest of the three
codecs to fit the layout below.

## How a single streamed frame becomes seekable

**Its first full pass builds a checkpoint index, as a gzip member's does**
(`decisions.md`, "D128"): a checkpoint is a plaintext offset, the compressed
offset of the block it resumes at, and the state the frame carries across
that boundary — for zstd the window, the entropy-table descriptions and the
repeat offsets; for lz4 the window. **The engine is the bought one** —
libzstd, resumed at a checkpoint by a synthetic zstd-format dictionary built
from it — and a walker of our own reads beside it what libzstd does not hand
back, the table descriptions and the offsets: it decides where a checkpoint
lies and what it carries, never what a plaintext byte is, as D117's and
D118's native walk does beside zlib-rs. **The first slice proves the resume**
— RLE and predefined tables, a `Treeless` section, `Repeat_Mode` — before
anything is built on it.

*Rejected:* warning the file non-seekable (D19) and decoding every read from
the frame's start — the phase's main case left unseekable; a forked pure-Rust
decoder whose state snapshots directly, which pays 1.4–3.5× on every decode,
first pass and unit alike, to save the walker.

**The first pass is serial.** A speculation from unknown history fails at the
first block reusing the previous block's tables, and a zstd decode runs
several times inflate's pace; whether one decoder keeps up with each device
is a figure this phase takes, not an assumption it makes.

## Every shape, one layout

**One checkpoint list serves every shape**, as D128's serves a gzip member,
concatenated members and BGZF: a frame's start is a checkpoint with empty
state. **A seekable-format file's index is read from its seek table at open**
— `Exact` and parallel with no pass, as a local BGZF file's is walked (D18) —
and every other shape's comes from its first pass: concatenated frames
(`pzstd`, `cat`), one frame stating its content size, which answers `Exact` at
open (`decisions.md`, "D6") but still needs its pass for checkpoints, and a
streamed frame. A seek table a unit decode contradicts is a fault, never a
reason to re-walk; one the open or a first pass contradicts is set aside, the
frames read without it and its checksums unapplied; a frame its listed
checksum contradicts is a fault wherever it is found
([2026-12-09](../status/history/2026-12-09.md), "Decisions reviewed: 18.6.1, a
seek table that does not hold").

## Where it lives

**Two leaf crates, `pgdt-zstd-seek` and `pgdt-lz4-seek`**, beside
`pgdt-xz-seek` and `pgdt-gzip-seek` and below `pgdt-io`, each with its own
index type, walker and oracle (the `zstd` and `lz4` CLIs) and kept extractable
(`roadmap.md`, "A leaf crate stays extractable"; `decisions.md`, "D127"). What
three codecs share is the checkpoint list's shape — two offsets and a state —
and what differs is the state; a crate generic over that is generic over the
one part each codec owns. *Rejected:* one crate for zstd and lz4, an
extraction nobody would want; gzip-seek's list drawn into a crate all three
build on; a module of `pgdt-io`, refused for gzip by D127's rule.

**The first pass's codec-neutral shell moves out of `deflate/`** into
`source/compressed/first_pass/` (`pgdt-io`): the handed-over-or-running
forward, hint replay, the hand-over to the indexed source, the download, the
spill (D115) and the kept thread (D126, D280), over a trait a codec's pass
implements — gzip's `Parallel` one, the serial zstd and lz4 passes the others,
each composing over any transport as gzip's does, the fetched arm included.
The openers dispatch on the recognised format, never on a codec's name. **The
move is its own slice, ahead of the new codecs and changing no behaviour**,
being a rework of a tested path (`../process.md`, "The
loop").

## A window wider than the spacing

**A frame's checkpoint spacing is the larger of D113's and twelve times its
declared window** — level 3's own ratio, so `pg_dump`'s default keeps gzip's
units exactly and a `long` frame's units are 1.5 GiB. The window is the frame
header's, read before the pass starts, so the spacing is still derived from
nothing the file's length decides (D113). A checkpoint at D113's spacing over
`long`'s 128 MiB window would carry five units of window apiece, the cache's
window section five times the plaintext; compressing them still leaves
`long` near half, and trimming each to what the next unit references needs
every sequence's offset decoded, for a saving nobody has measured.

**A unit wider than twice D113's spacing warns as D19 does**, naming a
rewrite into the seekable format; the block budget (D15) already decides
whether such units decode whole or stream. **A decode is charged its declared
window. A window past libzstd's largest is refused from its header before
any decoder is built**, as D236 refuses an `.xz` dictionary: a ceiling
admitting every window its writer has, `zstd --long=31`'s included. **A
decoder's charge is one the floors cannot shrink, and a run whose floor cannot
hold it is refused**, naming D211's least allowance as a line held past its
chunk is, for every codec alike: while the run is planned, the charge being
known at open, and where a first pass reaches a later frame wider than the one
it was charged. The charge is one decode; a line is then refused against what
the decoder leaves. What the floors can shrink still runs below one reader, warned
of with that reader's whole charge
([2026-12-09](../status/history/2026-12-09.md), "Decisions reviewed: 18.5.3, a
decoder's charge below the floor"). Under `pgdt`'s retained bound the floor holds
nothing until the cap's route or the margin's leaves one reader's decode room
(D161), so `pgdt` refuses every compressed input below that, as it refuses a
line held past its chunk; where the band ends is P23's
([`roadmap-P23-resident-reserve-inbox.md`](roadmap-P23-resident-reserve-inbox.md),
"Retention billed twice empties `pgdt`'s floor, refusing compressed input";
[2026-12-09](../status/history/2026-12-09.md), "Decisions reviewed: 18.5.3
under `pgdt`'s retained bound", "Decisions reviewed: 18.5.3, where the decode
refusal ends").

## What checks a unit

**As D128 does for gzip.** A first pass verifies every check its writer left —
a zstd frame's content checksum, lz4's content and block checksums, a seek
table's per-frame checksums — and records each unit's CRC-32 besides, which
every later decode of the unit compares. A frame carrying no check, which is
every `pg_dump` frame, has its first pass trusted, there being nothing to
compare it with, as a plain dump's is. A seekable file
read with no pass checks each frame against its table's checksum where it
has one. *Rejected:* trusting units after a checked pass, D128's flipped bit
read as wrong rows; `pgdt info` saying such a file is unchecked, a plain dump's
state and xz `--check=none`'s worse one unremarked, and "unchecked" already
`info`'s word for a strict parse
([2026-12-11](../status/history/2026-12-11.md), "Decisions reviewed: 18.8, a
frame with no check").

## Which thread a serial pass decodes on

**Decided by the phase's first-pass figure**, taken at more than one device:
decoding ahead on one thread of the pass's own, its lead one unit and charged
as D124 charges a task, against decoding on the reader's own thread inside
its synchronous read (D280). **Its cells are each file at each device at two
and at four workers** — the lead's own default and the optimization baseline —
beside a one-worker control, which reads the two builds' layout and the
lead's unspent charge, and a cell whose builds are not level there settles
nothing. **The thread ahead ships where it beats the reader's thread at a cell
and is beaten at none**, the other being the entry's `Rejected` line; where it
wins nowhere it is removed; a cell each wins is the maintainer's
([2026-12-10](../status/history/2026-12-10.md), "Decisions reviewed: 18.7.1,
the first-pass figure's rule").

## Units of many frames, and what is refused

**Frames coalesce into units of at least the spacing**, as BGZF members do
(D116), each frame still checked by its own table checksum where one exists.
**A seek table's frames coalesce at D113's spacing**, the window entering only
a decode's charge: a table-read unit begins at a frame and stores no history,
so twelve windows would widen it for nothing
([2026-12-09](../status/history/2026-12-09.md), "Decisions reviewed: 18.6.2, a
seek table's units").
**A frame naming a dictionary is refused**, zstd's or lz4's, naming the
dictionary's ID — at open where its header is the first read, else where the
pass reaches it; nothing supplies one and nothing will. **lz4's legacy frame
is read** (`lz4 -l`, magic `0x184C2102`): its 8 MiB blocks are independent,
each a place a checkpoint goes with no window, where the spacing owes one
(D284).

## What the cache holds

**`CompressionIndex` gains `Zstd(ZstdIndex)` and `Lz4(Lz4Index)`**, each type
its leaf crate's as `GzipIndex` is `pgdt-gzip-seek`'s; `ContainerKind` stays
`Plain`, the spans' offsets being plain-format offsets (D18). An index holds a
checkpoint's plaintext offset, compressed offset and window locator, and the
frame's declared window with the spacing derived from it, so a resumed pass
derives nothing again. **A zstd checkpoint's entropy descriptions and repeat
offsets travel with its window**, in D114's section and D115's spill, never in
the index, which is the one per-checkpoint structure that grows with the input
unbilled (`KD26`). The leaf crate hands out its index as a shared handle from
the start, never by value (D225). `CACHE_FORMAT_VERSION` is bumped (D22), and
a pass stopped short resumes from its last checkpoint, as gzip's does.

**A streamed frame's extent is `Open` until its pass ends** (`decisions.md`,
"D6"); `Exact` is answered at open by a seek table or a stated content size,
and by a complete index handed back.

**Both arms read a unit from a caller's window**: libzstd's streaming decode
and `lz4_flex`'s block decode take whatever input they are fed, so the fetched
arm exists for both codecs as it does for gzip (D15), over one `DecodeBudget`.

## What a resident reading must show

**A `zstd-resident` figure, shaped as `gzip-resident`**: the block path and
the first pass at one worker, each under its own charge, `long` frames' 1.5 GiB
units included. A frame's pass is serial at
any count, so a cell past one worker re-reads how its charge is built
(`KD235`) and is not taken. **The block path is a strict `parse` over an
untimed builder's cache**, as `backfill-reread`'s is: at 1, 4 and 24 readers
over a default-level frame, where the pool's bend past `POOL_DEPTH` is read,
and at one and three over a `long` frame, the widest charge's secant. Three
is the most a `long` unit affords under the register's ceiling (`contained.py`'s
`MAX_FRACTION`) once the margin lowers a stated count, so the figure refuses
where its `--jobs 3` resolves lower. **Each `long` cell reads an input of at
least its readers plus `POOL_DEPTH` − 1 units**, so every unit the pool is
billed is held, the harness asserting the count from the frame's window and the
plaintext's length before the sitting. **A pass resumed inside a `long` frame** reads
`KD226`'s fourth window: its builder interrupted past its first checkpoint,
the figure refusing where the resumed run's start line names checkpoint 0. An
untimed `introspect` run of it counts the unit ends its decodes behind the
frontier cross, the figure refusing where it counts none, unit 0's end into the
open unit, so the leg reads a resumed frontier beside a decode moving between
units behind it; a count of decodes begun is no floor, including as it does
whatever the scan's restart begins
([`history/2026-12-11.md`](../status/history/2026-12-11.md), "Decisions
reviewed: 18.11, the count floors"). That is the reading `KD226`'s property
rests on once 18.11 strikes the entry: a decode resumed inside a frame holds
libzstd's copy of its window in place of the caller's window it is billed.
`KD226`'s blocks are below a peak's resolution, so `decoder_bytes` is
corrected to the blocks the code holds rather than read. **A cold `query` over a `long` frame** is the
leg whose read moves between units behind a fresh pass's frontier, building the
third decode `KD227` names, which a fresh `parse` never does. A resumed
`parse` does: its scan restarts at the map's watermark, which can lie units
behind its checkpoint, and crosses each unit end between them behind the
frontier (`runs/p18.7.5-probe/trial.txt`, `resumed_from=425` beside
`checkpoint=1 plaintext=1610612736`). **The third decode is removed rather
than read**, by 18.11 ([`history/2026-12-11.md`](../status/history/2026-12-11.md),
"Decisions reviewed: 18.7.7, `KD226` and `KD227`"). An untimed
`introspect` run of the same command counts the decodes it begins behind the
frontier and the unit ends they cross, and the figure refuses where any is
begun holding the one it leaves, or where fewer ends are crossed than its
table's geometry gives, at least one. **Each counted run is taken by hand before
the floor reading it lands**, a floor no count has met being a guess. Its plan reads one narrow field, so its reader
holds lines against the span it is billed
([`history/2026-12-11.md`](../status/history/2026-12-11.md), "Decisions
reviewed: 18.7.6, the cold query"). Inside `MEMORY_UNPOOLED_BOUND`, the bound
carries over with the figure its evidence; overrunning it, the bound is
re-derived from the phase's own readings, `memory_model.py`'s
`charge_model_problem` reporting it. **lz4 is read at 4 MiB blocks**, the
`lz4` CLI's default frame, first pass and block path, where a reader's charge
is past a peak's resolution as it is not at `pg_dump`'s 64 KiB; its decoder
holds a strict subset of zstd's state, and is not taken apart further.
**`KD225`'s doubling is removed rather than read**: a peak sees only the bytes
a buffer has written, and text stores a 4 MiB block in about half that, so no
cell would show it; each buffer is reserved to the length its charge counts
([`history/2026-12-10.md`](../status/history/2026-12-10.md), "Decisions
reviewed: 18.7.4, the lz4 file"). Both
constants were read off `.xz` alone, and nothing obliges a source stating its
own charge to look at the bound its resident is predicted against, so a
decoder retaining more than `liblzma` would pass its charge and die by the
cgroup at a large limit.

## Fixtures and oracle

**`pg_dump`'s own output**: three fixture flag sets from 16 —
`--compress=zstd`, `--compress=zstd:long`, `--compress=lz4` — 19 joining with
P49. **Other writers' output is written at test time by libraries**, never
CLIs, which `mise` cannot pin (`roadmap.md`, "A test may assume the tools
`mise` pins"): the `zstd` crate's frames with and without content size and
checksum, `long`, and `zstdmt`'s; `zeekstd`, a dev-dependency, for seekable
files with and without checksums; `lz4_flex`'s linked and independent blocks,
with and without block and content checksums; `pzstd`'s and legacy lz4's
framings built by hand over library-compressed blocks. **A leaf crate's oracle
is the plaintext and the reference library's whole-stream decode**, its walker
held to them by resuming at every checkpoint a walk places — the bytes and the
resume state checked apart, no CLI involved. `pgdt`'s side is gzip's:
`info`/`query` parity with the plaintext, one cache from every `--jobs` and
across a resume (`determinism.rs`), and over HTTP (`remote.rs`).

## Recognition

**`Origin`'s probe skips leading skippable frames by their stated size** — a
fixed few at most, each one more probe read — and sniffs the magic behind
them (D14): a zstd or lz4 magic is that codec, anything else or a run past the
bound is plain, as today, so nothing newly refuses. zstd and lz4 share the
skippable range (`0x184D2A50`–`5F`), so the bytes behind it decide. A
seekable-format file is recognised by its first frame like any zstd file; its
opener alone reads its footer.

## Where it lives

On the concept map's "The byte sources" ([`concepts.md`](concepts.md)):

- **`pgdt-zstd-seek`** and **`pgdt-lz4-seek`**, leaves beneath `pgdt-io`
  naming no `pg_dump`, as the other two are: a file's positioned read — its
  checkpoint index, the walk placing checkpoints and what each carries, a unit
  decoded from its checkpoint, the frame and seek-table formats. Each takes
  the engine `pgdt` already links, libzstd 1.5.7 through `zstd-sys` and
  `lz4_flex` 0.14, both in its binary through DataFusion, so neither adds an
  engine to a release. `scripts/layering.py`'s crate graph takes both.
- **`pgdt-io`'s `source/compressed/`**: a `zstd` and an `lz4` adapter beside
  `xz` and `deflate`, the only modules naming their crates, and
  `first_pass/`, the shell drawn out of `deflate/`, which keeps only gzip's
  parallel pass and its BGZF walk.

## Invariants it adds

- **An `RT` entry with `18.1`**: libzstd's dictionary loader seeds the
  Huffman table, the three FSE tables, the repeat offsets and the history
  (`ZSTD_loadDEntropy`), re-verified at a `zstd-sys` bump.
- **An `I` entry and an `RT` entry with `18.5`**: `pg_dump` writes plain zstd
  and lz4 output as one frame stating no size, zstd at level 3 by default —
  what the twelve-to-one spacing is fitted to — and libzstd declares level 3's
  window as 2 MiB for an input of unknown size.

## Slices

1. **The zstd resume, proven**: `pgdt-zstd-seek` begun with the
   synthetic-dictionary resume alone, held to a whole-frame libzstd decode
   across compressed, RLE, predefined, `Treeless` and `Repeat_Mode` tables and
   the repeat offsets. A failure reopens "How a single streamed frame becomes
   seekable" before anything is built on it.
2. **The first-pass shell drawn out of `deflate/`**, changing no behaviour,
   gzip's tests carrying it.
3. **lz4 end to end**: `pgdt-lz4-seek`, the adapter, its serial pass through
   the shell, `Lz4Index`, the legacy frame, checksums, recognition behind
   skippable frames, the `pg_dump` lz4 fixtures, and `pgdt`'s parity,
   determinism and remote tests — the cheap codec trying the shell's trait
   before zstd leans on it.
4. **`pgdt-zstd-seek` completed**: the walker beside libzstd, checkpoint
   placement, the window-derived spacing, the index, a unit decoded from its
   checkpoint, a dictionary-naming frame refused, and its oracle.
5. **zstd in `pgdt`**: the adapter, its first pass, `ZstdIndex` in the cache,
   the wide-unit warning, the window's charge and refusal, concatenated frames
   by the pass, the `pg_dump` zstd fixtures, and the parity, determinism and
   remote tests.
6. **The seekable format**: its table read at open, frames coalesced into
   units, each checked by its table's checksum, over `zeekstd`'s files.
7. **The figures**: the first pass's, pricing a thread ahead against the
   reader's own at more than one device, the faster shipped and the other
   removed in this slice; and `zstd-resident`.
8. **The user's record**: the manual's compressed-input section, the
   compatibility matrix's rows, the README.
