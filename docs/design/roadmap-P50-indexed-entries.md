# P50 — An archive's large entries read again by index

**Specified**, grilled with the maintainer, and complete; its notes are
[`../status/roadmap-P50-indexed-entries-notes.md`](../status/roadmap-P50-indexed-entries-notes.md).

## What it does, and why first

A read of an entry some read has finished decodes it from its start, by one reader, whatever a filter left of it
([`decisions.md`](decisions.md), "D306"): the end of koji's largest table is 63 GB of one core's decode away. P50 keeps
what a first read learns of where an entry can be entered, so a later one skips to its rows and is split among readers,
as a compressed file's is. It is the first of four phases that make archives fast ([`roadmap.md`](roadmap.md), "P50"),
the typed query being first in the order of workloads ("Where a setting trades one workload for another, the typed
DataFusion query wins"), and P51 reusing its codecs' passes over an entry's stream.

**It is stated shape first**, as each phase of the arc is: what it joins and removes leads, and its speed lines are
guards. What it joins is two machineries decoding a compressed stream, a file's and an entry's, and the three ways
compressed bytes reach a decode.

## What it must pass

*Shape.*

1. One compressed source and one first pass read every compressed stream of rows; an entry's source holds no decode.
2. A source built over another forwards what a reader and a planner ask of it, and nothing else.
3. No first pass over an entry's stream is built knowing that stream's length.

*Behaviour.*

4. A read of an entry already indexed enters at its rows and is split among readers, held by a test over a wide entry
   generated for each container and codec, never committed.

*Guards.*

5. A repeat query over an indexed entry is no slower than over its plain compressed twin, past the figure's noise and
   3%.
6. An entry's first parse is no slower than before this phase by small or more
   ([`roadmap.md`](roadmap.md), "Four workers is the optimization baseline; twenty-four is the guard"). A first pass
   keeps checkpoints and compresses windows where an entry's decode kept nothing, so this is the line expected to
   bind; slower than small, it comes to the maintainer, who has it reworked or accepts it, filed for P58.
7. A plain dump pays nothing.
8. Resident stays inside the charge over a query of many entries.

## Settled

- **It lands on a cache written once** ([`decisions.md`](decisions.md), "D114", "D318"): windows compressed and written
  once, what a pass learns appended in frames, one file once a `parse` finishes, and a table of indexes by stream
  (`CacheFile::streams`, a stream keyed by its entry's name, the file's own by none), in which each indexed entry is a
  row. An entry with no index has none, and an entry's index is not on the model's `ArchiveEntry`: `CompressionIndex`
  is `pgdt-io`'s, which the model is below ("D68").
- **Every compressed stream of rows is read by one source and one first pass**, a compressed dump's: what it reads is
  stored bytes, a file's, the dump's or a directory's, or a custom entry's chunks without their framing. An entry's
  first read is a first pass placing checkpoints at the shipped spacing; a read of one indexed is by its pallets, split
  among readers. The entry's own decode of its rows goes ("D306", "D313"). Why: two machineries decode a compressed
  stream, and this phase would otherwise grow the second into the first; P51's work on a first pass then lands once,
  and `pg_dump -Fc | gzip` is the source over itself.
- **A small file decoded whole at the open keeps a path of its own**: a directory's compressed `toc.dat` and its
  listings ("D313"), and large objects' data walked. That path is renamed for what it is, so no reader takes it for a
  second way to read rows. *Rejected:* those files through the compressed source, placing checkpoints nobody enters
  in a file read once, in order, bounded by the schema.
- **A decode pulls its stream's bytes through one positioned read**, the synchronous face of a stream's stored bytes
  (`Positioned`): a file's, and a de-framed entry's, positional by its places. Its end may be unmet. An entry's source
  keeps the de-framing and loses its decode. *Rejected for this phase and returned to:* every decode fed windows of
  bytes read through the read contract itself, on either driver, a file's own positioned read going. It is the
  tidier form, and it moves the gated local path through pooled chunks and changes what a decode is charged, so a
  probe reads it as this phase's twelfth slice and P53's grilling decides on that reading.
- **A stream's end may be met, not told.** A custom entry states no compressed length, ending at a zero chunk length;
  a first pass over one learns its end from the read that meets it, and what a pass holds its stream's length to moves
  to where the end is met.
- **Every codec's entry is passed first by the serial pass** ("D326"), gzip's through an adapter over its leaf crate's
  forward decode, a zlib stream as a custom archive writes one. A gzip file keeps its parallel pass, which reads gzip
  framing alone. A gzip index of a zlib stream states its framing and each parcel's Adler-32, which bumps the cache's
  format. **Then, the adapter in hand, a slice tries a gzip file's pass as the serial pass with its tasks ahead laid
  over it**: taken if it fits, the decode behind a frontier then written once
  ([`concepts.md`](concepts.md), "The byte sources", *Not in one place*); dropped if not, what blocked it filed for
  P51. *Rejected:* the parallel pass taught zlib and run with no task for an entry, which adds a framing to the one
  decoder that speculates for a read this phase makes serially.
- **The read contract is narrowed before anything new is built over it**, behaviour kept. Of `ByteRangeSource`'s
  methods, what a reader asks and what a planner asks stay. The five of identity and the three saying what the dump is
  (`compression_index`, `directory`, `hint_entry_decode`) are asked of the opened dump, as what sizes its pools already
  is ("D327"). Why: a source over another forwards sixteen methods today, a test a source holding it to that, and this
  phase and P53 put sources over sources. *Rejected:* a phase of its own, for a change of no behaviour.
- **The opened dump holds the table of indexes by stream**, laid out as the cache's: a compressed source takes its
  index from it as it is built and files it there as its first pass ends, a load fills it and a save reads it. Each
  site above `pgdt-io` asking a source for its index as a question of kind is restated by what it asks, read as that
  slice is landed.
- **The opened dump's owner holds one decode budget, one parcel cache and one set of standing decoders** ("D322",
  "D324"), every compressed source of the dump drawing from them, a decoded parcel keyed by its stream's index and its
  number; and a chunk pool a read unit ("D327"), the stored bytes' and its entries' plaintext. A stream's source owns
  its stored bytes alone. Why: a query's plan holds a source for each block it reads, and each compressed source sizes
  its own budget to every seated run's bytes today, right for the one a dump has and N times over for N indexed
  entries. P52 is left how readers are spread across entries, not who owns memory. *Rejected*: the budget divided among
  live sources, starving the one read.
- **An uncompressed custom entry's de-framed copy stays**, its chunks as short as a value and each behind its own
  length ([`postgres-invariants.md`](postgres-invariants.md), I111): rows contiguous for the scanner are a copy by
  nature, into the plaintext's pool.
- **A custom entry keeps its places among its chunks**, one list, each an offset in its de-framed stream and the
  file's offset of the chunk holding it: at each parcel start where it is compressed, so a parcel a budget left inside
  a pallet ("D319", "D320") has a place in the file for P53's fetched read of its extent ("D323"); at the checkpoint
  spacing where it is not. They are on the model's `ArchiveEntry` beside where its data starts, naming no codec, and
  saved as its index is. An uncompressed entry is then cut at its places and split as a tar's member is, and the places
  a source kept of where its reads ended go. A directory's file and a tar's member need none.
- **An entry's index is saved when a read of the entry finishes, and not before.** A read stopped inside an entry keeps
  nothing of it and the next begins it again, as today, and nothing splits an indexed part among readers while a
  stream's end is unknown. What would make a partial index pay is P51's
  ([`roadmap-P51-first-parse-inbox.md`](roadmap-P51-first-parse-inbox.md), "A read stopped inside an entry begins it
  again on one reader").
- **A source over an entry is told which entry, by `block_source` alone** ("D299"), for the data block's head it checks
  and its own refusals; the compressed source over it is told what its offsets count in, as it is told the name its
  status lines say, and knows no table of contents. A row's position still comes from its block's address.
- **What a stream's stored bytes are read through admits P53's two archives as sources composed**, one fetched and one
  of compressed entries under a whole-file compression: no arm is added for either, and P53 lifts their refusals.
- **The local and fetched arms stay two** ("D15"), one decode under two drivers, and **its readers stay whole on their
  threads** ("D281"): a reader decodes the parcel it scans.
- **Unstated, an archive recommends as a compressed dump does, capped by its widest stream** ("D2"): the CPU count,
  capped at the most any one stream of it allows, an indexed one its pallets, a pallet being where a decode may begin,
  a gzip file not yet indexed its chunks, a zstd, lz4 or zlib stream not yet indexed one. A block's plan is still cut
  by its own stream's advice, and an archive of uncompressed entries keeps its ceiling.
- **No earlier decision binds this phase's design**, by the maintainer's word: the mechanisms and limits decided on the
  way are how we got here, not what the design is held to.
- **Its names**: the two `EntryRead`s and the two `Decoding`s are renamed apart as their files are touched; `deflate`
  stays, the module reading gzip, zlib and BGZF from this phase on, and says so in its first line
  ([`roadmap.md`](roadmap.md), "P50").

## Where its parts live

Each on [`concepts.md`](concepts.md)'s map, the slice landing a part updating its line.

- **"The byte sources", `pgdt-io`'s `source/`**, where all of the read's parts are and stay ("D68"): the positioned
  read of a stream's stored bytes beside the read contract, out of the compressed layer, which becomes one of its
  users; the de-framed entry's under `entry/`; gzip's serial adapter under `compressed/deflate/first_pass/`, as lz4's
  and zstd's sit under theirs; the small stream decoded whole with the directory source that reads it; the one decode
  budget, parcel cache and standing decoders, and the table of indexes by stream, with the owner under `holdings/`,
  what they are made of staying the compressed layer's. `source/`'s own doc says how its sources stack once the slice
  over a custom archive's entries makes it so.
- **"The archive container", `pgdt-model`'s `archive.rs` and `persisted/archive.rs`**: a custom entry's places, data
  the cache persists.
- **"The cache", `pgdt-dump`'s `cache/`**: a load filling the owner's table of indexes and a save reading it, through
  the traits io defines ("D114").
- **"The fixture vocabulary", `pgdt-fixtures`**: its re-framing of an archive writing zlib, and widening an entry
  past a spacing.
- **"The register's inputs" and "The figures", `scripts/`**: an input `pg_dump` writes over a server the harness
  starts, a generator of its own beside the others, and the archive figure.

## What is checked and timed

- **The archive figure is the first slice**, so every later one is read by it, and it times what P56 changed of an
  archive too, each phase's sitting rebuilding the commit before P56. Its inputs are `control` dumped `-Fc` with gzip and with
  zstd by `pg_dump` over a server the harness starts, once a stamp; their plain twins are `control_gz` and
  `control_zst`. *Rejected:* a writer of our own held to `pg_restore --list`, which would time our guess at
  `pg_dump`'s chunk sizes, differing by method (I111). **Its cells**: a first parse and a repeat typed query, each
  beside its twin on one build in one sitting, eight or fewer, under the arc's fifteen-minute cut so every phase sits
  it; and one resident leg over an archive of `split`'s tables, for line 8. A figure new to two builds has an A/A of
  its own before it gates ([`measurements.md`](measurements.md), "The apparatus", "A gate holds every cell to the
  change"). A cell slower than its twin is the maintainer's to have reworked or filed for P58.
- **No figure reads a directory archive**, no input of the harness being a directory: once a directory's files are
  read by the compressed source, they are read by what a `.gz` file's figures time, and a test holds that it is that
  source.
- **A wide entry is generated by its test**, a few spacings long under a lowered spacing, for each container and
  codec, for lines 4 and 8, by the slice that first reads one so: a directory's file, a custom archive's compressed
  entry, its uncompressed one; what a reader of an entry holds is charged whole before line 8 is read.
- **The phase's sitting is a slice of its own, and what it says is settled in another, the maintainer's**, both ahead of
  the wrap, by the arc's rule ([`roadmap.md`](roadmap.md), "P50"). What P56's sitting read is
  `runs/p56-wrap-sitting-20261222-1939/READING.md` and `runs/measure-20261222T200032/`: a cell slower there too is
  P56's until a reading says this phase moved it further.
- **That sitting names two longer figures**, `gzip-first-pass` and `zstd-resident`, beside those of fifteen
  minutes or less ([`roadmap.md`](roadmap.md), "P50"): every first pass is fed anew and gzip's may be replaced, and the
  second is the one resident reading of a serial first pass and a resumed one. Lines 6 and 7 are read off it and the
  short ones.
- **The archive figure's resident leg is judged by its allowance, and the sitting's reading says what a rise in it is.** Nothing sets
  the two builds' resident sets side by side, `--separation` reading walls alone, and an entry read by the compressed
  source is expected to hold more, toward what the gzipped dump of the same tables does. So the reading takes both builds'
  peaks for that leg off its sitting's `raw.json` by hand and accounts for any rise, one that fits the allowance
  included. **A pass says the total fits this allowance, not that every scan was charged**: most of the query's scans
  are planned once the others drew it, and each holds a batch nothing bills (`KD38`, `KD220`), whatever file it reads,
  so a smaller allowance is passed. Line 8 is met at the allowance stated and promises nothing below it. *Rejected:*
  line 8 held at smaller allowances, any source's shortfall and not an entry's; a second leg over that gzipped dump,
  whose own reps range too widely to show a small excess; a resident set gated between builds, which stops the rise this
  phase means to make.
- **Both koji archives are read by hand in a slice of their own, ahead of the wrap**, so what the read finds is still
  this phase's to mend: `pg_dump -Fc` with gzip and `-Ft | zstd`, each held to the plain dump's counts by the `compare.py` its run directory holds (`runs/koji-custom-20261213-1530/`,
  `runs/p55.8-koji-tar-20261220-1232/`). No other archive in hand is large enough to split; a cache of either made
  before this phase's format bump is refused and made again. Where the phase wraps at its seam the read goes with the
  custom archive's entries, to the phase that finishes them.
- **The blind read is sat again at the wrap** and read against the baseline's
  ([`arc-shape-forecast.md`](arc-shape-forecast.md), "The reading it is checked by").

## Its slices

Fourteen, then the wrap; each makes the next one's mistakes visible.

1. **The archive figure**: the harness starting a server, the two inputs and `split`'s archive, the cells, the A/A.
2. **The read contract narrowed**, behaviour kept, the table of indexes by stream with it.
3. **A stream's stored bytes**: the positioned read beside the contract, its end possibly unmet, a first pass fed
   through it; a file reads as before.
4. **One decode budget, parcel cache and set of standing decoders, the owner's.**
5. **A directory's compressed files** through the compressed source and first pass, their indexes in the cache's
   table; the path a small file is decoded whole by renamed.
   **The seam.** The tree here ships something whole, a directory archive's entries indexed and split. If what follows
   swells, the phase wraps here and the rest is a phase allocated then.
6. **gzip's serial adapter** over a zlib stream; the index stating its framing and Adler-32; the format bumped.
7. **A custom archive's compressed entries**: places at each parcel start, saved; the entry's decode of its rows gone;
   the names told apart; `source/`'s doc saying the stack.
8. **An uncompressed custom entry** cut at its places and split.
9. **The archive's recommendation**, capped by its widest stream.
10. **A gzip file's pass as the serial pass with its tasks ahead**, if it fits.
11. **Both koji archives read by hand**, each held to the plain dump's counts.
12. **The probe of the tidier feed**: a throwaway build feeding one codec's local indexed decode windows of bytes
    read through the read contract, nothing landed; read by a count pair of `instructions:u` against the tree it forks
    from and one resident reading against the charge, each under the `evidence` skill; the result filed in P53's
    inbox.
13. **The phase's sitting**, two builds, and its reading: each cell the arc's rule names beside what P56's sitting read
    there, the resident leg's rise accounted for, lines 5 to 8 read. It settles no cell and files none for P58.
14. **What the figures say, settled with the maintainer**: each cell the reading names reworked, by slices admitted
    here with a sitting and a settling slice of their own after them, or accepted and filed for P58.
