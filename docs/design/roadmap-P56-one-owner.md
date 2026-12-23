# P56 — What a run's readers hold, owned by the opened dump

**Specified**: settled with the maintainer, and complete; its notes are
[`../status/roadmap-P56-one-owner-notes.md`](../status/roadmap-P56-one-owner-notes.md).

## What it does, and why first

Every source of a dump holds its own chunk pool and its own count of the runs reading it, a compressed one its own
budget, parcel cache and standing decoders beside them ([`decisions.md`](decisions.md), "D322", "D324"). An archive's
entries are each a source, built for every block a plan reads and all alive while it runs: a query over N entries
holds 1 + N pools, a directory's of compressed files 1 + 2N, each entry's sized to the whole run's budget and to the
depth of all its readers though one reads it, and a directory's compressed file sits in a pool no run is registered
with, at the unregistered default (`pgdt-dump`'s `block_source`; `pgdt-query`'s `BlockSources`). A first pass hands
over to a source it builds afresh, replaying onto it the runs it heard. P56 puts all of it under one owner per opened
dump, the rework of tested paths P50 would otherwise have opened with, reviewed apart from P50's new reads
([`roadmap.md`](roadmap.md), "P56"). It changes nothing a person meets but one case, `KD250`'s, below.

## Settled

- **The owner is `pgdt-io`'s, in `source/` beside the runs**, created by `pgdt_io::open` and returned beside the root
  source: every source is built over it, an entry's by `pgdt-dump`'s `block_source` and an indexed one by a first
  pass's hand-over, and `pgdt-dump`'s `Opened` carries it to a query's plan and to the mapping pass. **A run registers
  with the owner, never with a source**, so a first pass and the source it hands over to hear one registration and
  nothing is replayed. Why: the read contract stays reads and advice, and who holds memory is whoever opened the dump.
  *Rejected*: reached through a `ByteRangeSource` accessor, every implementor carrying one, a test's included; held
  by `Opened` in `pgdt-dump`, the pools and decoders being `pgdt-io`'s ("D68"). **A source opened in hand comes with
  its owner, which its caller states** (`CacheMode::open_source`): a plain file's own, the inner source's for a
  wrapper, a fresh one for a source with none. *Rejected*: `open_source` making one, a caller's file and its entries
  then reading into two. **A source and its owner travel as one value**, `pgdt-io`'s beside the owner: a type pairing
  a source with the owner it was built over, taken wherever the two pass together — `open_source`, `Opened`, a
  pass's read context, a plan's block sources, a reader thread, a scan, the width probe and the guards. A source built
  over an owner is opened as one, a wrapper maps the source and keeps the owner, a source declaring it reads through
  none of ours is paired with a fresh one, and a source whose runs must size none of its pools — an oracle's, a test
  seating a pool apart — takes a fresh one by a constructor the suite alone reaches, named for that. Why: every parse
  in the suite then runs its pools as `pgdt` does, D5's wait among them, and a mismatch is written only by breaking a
  stated contract or by the suite on purpose. *Rejected*: the owner stated beside the source, a
  helper over an erased source stating a fresh one whose pools the file's reads never reach; the pair at
  `open_source` alone, a test building a pass's read context still stating one; a `test-support` check flagging a
  pool read whose owner heard no run, a read before any run being legitimate.
- **The owner holds a pool per read unit, as `BufferPool` describes one**: the stored bytes' — the plain file,
  `toc.dat`, a directory's entry files, a custom archive's framed reads — and its entries' plaintext. Why: a reader
  decoding an entry holds its plaintext while it reads the input, so one pool has it waiting holding a buffer under a
  wait granted to a file cut beside it ("D5"), and a framed read takes a free chunk where no framed buffer fits.
  *Rejected*: one pool for both, an entry's input read never charged, the wait then safe only while that read path
  remembers it; a wait policy per source over one pool, a charge being the pool's.
- **Who holds changes; no sizing rule does.** Each pool keeps the rule it has, summed in one place, so what a figure
  can see is N entries' pools becoming one, which lowers what a run holds and never raises it. `KD21` and `KD24` stay
  unowned, their markers moving with the code. Why: they are how large a pool is, not who owns it, and a sizing
  change in the same review would leave no figure saying the rework alone cost nothing.
- **lz4's and zstd's first passes become one serial pass** in `pgdt-io`'s codec-neutral shell, generic over a narrow
  trait each adapter implements over its leaf crate: its index, its errors, its decode step. zstd's window ceiling
  and its refusal ("D287", "D289") and its warning on a seek table set aside are hooks lz4 answers with nothing.
  gzip's pass stays apart, the one running tasks ahead, and the concept map's "Not in one place" line under "The byte
  sources" falls from three copies to two. Why: with each codec's name put aside the two `feeding.rs` are identical
  and the two `pass.rs` share their structure, zstd's adding its ceiling, the refusal its reads' errors go through,
  and its warning. *Rejected*: gzip's decode behind its frontier
  joining it, a different decode whose scan P51 reworks; a trait in a new crate beneath both leaf crates, each
  licensed apart and naming no other. What a pass reads its stored bytes from stays a `DumpFile`, P50's to replace
  ([`roadmap-P50-indexed-entries.md`](roadmap-P50-indexed-entries.md), "Settled").
- **What governs the owner's pools leaves the read contract for the owner**: a run's registration and its parks, the
  read size and the wait policy, the last toggled while a run is registered (the mapping pass's grant, "D5") and so
  the pool's state, not a run's. The sources over another stop forwarding them. **What governs a source's own decode
  or transport stays a hint**: the floor, the cancellation, the in-flight identity and an archive's entry decode, the
  floor still heard before any run exists where a whole-file mapping pass or a cold settle sends it. *Rejected*: run
  and parked alone leaving, every source then forwarding the pool's hints to an owner it does not hold; every hint
  leaving, the owner holding a decode's floor and a transport's token. **An entry's decode hears a reader begin, end
  and park on it** from the guard registering that reader with the owner, a registered run's or a park's, so a plan's
  entries read and left give their decodes back while it lives. *Rejected*: a decode kept until its source drops,
  which a plan holds for its life; a reader's read handle, sharing the one decode and absent over a fetched file.
- **`KD250` is P56's and struck by it**, its trigger being the next change to the hand-over: the indexed source reads
  through the descriptor the pass opened, so a pass and its hand-over read one file as a plain file's descriptor does,
  and the watch keeps asking that one. A dump renamed over during a first pass is then read as the file opened, where
  it was refused as damaged: the one thing a person can meet.
- **The bills are pinned before anything moves.** The first slice changes no production behaviour: tests stating, for
  each kind of read, what a run is billed and what its pools hold and how many there are, over a custom, a directory
  and a tar archive of several entries under one query, a compressed file across its hand-over, and a plain file, the
  pools read by a `test-support` census each joins where it is made, which a shipped build compiles out. Each later
  slice leaves every bill as pinned and shows the pools falling. Why: the per-source totals are inferred, never
  observed, and a rework that changes no bill has to show it; a pool is its source's alone, so only one counted where
  it is made can be read. *Rejected*: `introspect`'s slot readings, totals by kind that count no pools.
- **It is timed once, at the wrap**: `measure.py --baseline` against the commit this spec lands on, over every figure
  the phase's diff makes stale, read by the arc's rule ([`roadmap.md`](roadmap.md), "P50"). *Rejected*: a sitting
  now, timing the build `--baseline` rebuilds from git at the wrap.
- **What P50 replaces stays as it is**: an entry's own decode ("D306"), one an entry source, its slots drawn from the
  owner's pool; the parcel cache's key, a pallet's index and number, which already tells two streams apart, only a
  whole compressed file reading by parcels before P50, which reads its "keyed by its stream and pallet" against it;
  and a pass's stored bytes, a `DumpFile`. `KD235`, `KD157` and `KD230`, in the first-pass code it touches, stay
  unowned, no charge changing.
- ***Must pass***: no run's bill rises; no figure slower past the arc's rule; a plain dump pays nothing.

## Slices

Sized by review: one family of sources reworked a slice, and the one behaviour a person meets reviewed alone.

1. **The bills pinned**, tests and the census they read (above).
2. **lz4's and zstd's first passes one**, independent of the owner and first so the hand-over's rework touches two
   passes, not three.
3. **The owner, over the plain file and the archives**: the chunk pools, the runs and parks, the read size and the
   wait policy the owner's; the plain file's, an entry's, a directory's, a directory's entry file's and a tar member's
   sources built over it; `block_source`, the query's plan and the mapping pass registering with it. The pool's hints
   stay on the contract for the compressed sources alone.
4. **The compressed arms and the first pass under the owner**: the budget, the parcel cache, the standing decoders
   and the pass's pool; the hand-over built over the owner, replaying nothing; the pool's hints leave the contract.
5. **The hand-over reads through the pass's descriptor**, striking `KD250`.
6. **A source and its owner one value** (above), admitted after 3 and landing before 4, which reworks the guards
   D5's wait rests on and rewrites the wrappers recording hints to read the owner: 4 is then reviewed with every
   helper's parse running the file's own pools.

*Rejected*: 3 and 4 one slice, two families of tested paths in one review; 5 folded into 4, the one behaviour a
person meets reviewed beside a rework that should change none.
