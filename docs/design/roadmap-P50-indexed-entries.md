# P50 — An archive's large entries read again by index

**Grilled in part**, the rest next; what is here is settled with the maintainer, and what is open is listed
last.

## What it does, and why first

A read of an entry some read has finished decodes it from its start, by one reader, whatever a filter left of it
([`decisions.md`](decisions.md), "D306"): the end of koji's largest table is 63 GB of one core's decode away. P50 keeps
what a first read learns of where an entry can be entered, so a later one skips to its rows and is split among readers,
as a compressed file's is. It is the first of four phases that make archives fast ([`roadmap.md`](roadmap.md), "P50"),
the typed query being first in the order of workloads ("Where a setting trades one workload for another, the typed
DataFusion query wins"), and P51 reusing its codecs' passes over an entry's stream.

## Settled

- **It lands on a cache written once** ([`decisions.md`](decisions.md), "D114", "D318"; what of it P50 builds on,
  [its inbox](roadmap-P50-archive-speed-inbox.md), "What the cache and the parcel leave P50"), split from this phase at
  its grilling: windows compressed and written once, what a pass learns appended
  in frames, one file once a `parse` finishes, and a table of indexes by stream, in which each indexed entry is a row.
  An entry with no index has none, and an entry's index is not on the model's `ArchiveEntry`: `CompressionIndex` is
  `pgdt-io`'s, which the model is below ("D68").
- **It lands on one owner of what a run's readers hold**, split from this phase at a review of the arc
  ([`decisions.md`](decisions.md), "D327"). The line below on the opened dump's one budget, chunk pool and parcel cache
  says what that owner is to fit, its standing decoders and its count of runs with them ("D322", "D324").
- **What a stream's stored bytes are read through admits P53's two archives as sources composed**, one fetched and one
  of compressed entries under a whole-file compression: no arm is added for either, and P53 lifts their refusals.
- **The local and fetched arms stay two** ("D15"), one decode under two drivers, neither merged into the other.
- **Its readers stay whole on their threads** ("D281"): a reader decodes the pallet it scans.
- **An entry's index is saved when a read of the entry finishes, and not before.** A read stopped inside an entry keeps
  nothing of it and the next begins it again, as today: an entry is one block, read again from its first row, and
  nothing splits an indexed part among readers while a stream's end is unknown. What would make a partial index pay is
  P51's ([`roadmap-P51-first-parse-inbox.md`](roadmap-P51-first-parse-inbox.md), "A read stopped inside an entry
  begins it again on one reader"), and under the cache's journal ("D318") keeping one costs no copy.
- **No earlier decision binds this phase's design**, by the maintainer's word: the mechanisms and limits decided on the
  way are how we got here, not what the design is held to.
- **Every compressed stream is read by one source and one first pass**, a compressed dump's: what it reads is stored
  bytes, a file's, the dump's or a directory's, or a custom entry's chunks without their framing. An entry's first
  read is a first pass placing checkpoints at the shipped spacing; a read of one indexed is by its pallets, split among
  readers. The entry's own decode goes (`EntryStream`; "D306", "D313"). Why: two machineries decode a compressed stream,
  and this phase would otherwise grow the second into the first; P51's work on a first pass then lands once, and
  `pg_dump -Fc | gzip` is the source over itself. A gzip index of a zlib stream therefore states its framing and each
  pallet's Adler-32. If the slices swell, the seam is by container: a directory's files, whole files already, before a
  custom archive's entries.
- **A custom entry keeps its places among its chunks**, one list, each an offset in its de-framed stream and the
  file's offset of the chunk holding it: at each checkpoint where it is compressed, at the checkpoint spacing where it
  is not, on the model's `ArchiveEntry` beside where its data starts, naming no codec, and saved as its index is. An
  uncompressed entry is then cut at its places and split as a tar's member is, and the places a source kept of where
  its reads ended go. A directory's file and a tar's member need none.
- **What is indexed is an entry of rows.** A directory's compressed `toc.dat` and listings stay decoded whole at the
  open ("D313"), and large objects' data walked.
- **The opened dump owns one budget, one chunk pool and one parcel cache**, every stream's source drawing from them, the
  file's own, an entry's, or an entry's inside a compressed file: a decoded pallet is keyed by its stream and pallet, and
  a stream's source owns its index and its stored bytes alone. Why: a query's plan holds a source for each block it
  reads and announces the whole parallelism to each, so entries read by the compressed source would each hold a block
  cache sized as the run's only one, a table of many partitions passing its allowance. P52 is left how readers are
  spread across entries, not who owns memory. *Rejected*: the budget divided among live sources, starving the one read.
- **Unstated, an archive recommends as a compressed dump does, capped by its widest stream** ("D2"): the CPU count,
  capped at the most any one stream of it allows, an indexed one its pallets, a gzip file not yet indexed its chunks, a
  zstd, lz4 or zlib stream not yet indexed one. A block's plan is still cut by its own stream's advice, and an archive
  of uncompressed entries keeps its ceiling.

## Open

- What its grilling goes on to: where the new parts live; what is checked and timed; the slices; and its inbox,
  drained then.
- **A pallet is read a parcel at a time** ([`decisions.md`](decisions.md), "D320" to "D324"; what of it P50 builds
  on, [its inbox](roadmap-P50-archive-speed-inbox.md), "What the cache and the parcel leave P50"), split from this
  phase as its grilling resumed: what a reader holds decoded is a parcel, where it was a pallet. The lines above resting on a pallet being
  what is held, "a decoded pallet is keyed by its stream and pallet" and "an indexed one its pallets" among them, are
  read again as the grilling goes on.
