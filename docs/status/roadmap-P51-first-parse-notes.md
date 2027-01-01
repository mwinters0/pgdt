# P51 — A first parse shared among readers: notes

What P52 and the phases after it inherit, and what the spec does not say. The decisions are
[`../design/decisions.md`](../design/decisions.md), D340 to D348, with D2, D52, D64, D82, D162, D199, D201, D202, D295,
D325, D332, D333 and D336; the spec is [`../design/roadmap-P51-first-parse.md`](../design/roadmap-P51-first-parse.md).
The slice notes this consolidates are in git at `daaa8aab`, and each reading below in the `runs/` directory it names.

## What the phases after it build on

- **One driver folds every split**, `run_region` (`crates/pgdt-mapping/src/interior.rs`): a `COPY` block's pieces and an
  `INSERT` run's, over an indexed source, a plain one and a stream still being indexed. A source says where its pieces end
  by its advice (`PartitionRead`, `Placing`) and is told how far the fold has come (`hint_folded`).
- **A leader waits for an open stream's next cut on no thread** (`Placing::moved`), so a source that places pieces must
  tell every filing, its end and its failure, or the leader waits for good. `Ahead::moves` is the one place that does.
- **The readers counted and the readers scanning are two numbers.** The first is the fold's width and sizes the parcels
  kept; the second is what a gzip pass's tasks are held to (`Division`).
- **A read through another source's passes its reader's hold on** (`BlockingRead::holding`, "D343"). One that answers
  itself holds nothing in silence, and its fold still tells its place, so parcels are decoded again: an indexed entry's
  did, found by reading and by no test, until `parcels_alive.rs` counted it.
- **An entry's pass begins at a read alone.** A first cut that began it itself cost an archive of 3,000 small tables 2 to
  6%, about 20 microseconds of processor time an entry (`runs/51.8.1-entry-fold/`).
- **What a park gives back is said by the bill and not read off its shape** (`WorkerMemory::lending_pass`): an archive's
  bill is the most of several, so whether one term is billed once says nothing of the term a park is credited.
- **A pulled feed and a fetched one share what is decoded and part on who waits** (`Stretch`). No archive is fetched yet,
  so its sources answer `read_holding` with nothing: P53's inbox.
- **`fixtures::build_index` is the serial oracle at any parallelism it is given**: a test that a split maps alike goes
  through `map_file`.

## What is read and not explained

For whoever next works on the mechanism; each was read by hand and is no figure.

- **A custom archive of 3,000 small tables is read over eight times**, where the same tables in a tar are read once
  (`runs/51.8.3-archive-insert-run/`). A trace of the reads by offset would say; over HTTP they would be downloads. P52's.
- **An archive's `INSERT` entry of one parcel or two gains nothing from readers**, where a `COPY` entry of two takes little
  over half the time (`runs/cid/51.10.4-cap/`). A run's first piece being its leader's alone ("D199") is the candidate.
- **Blocks a few pallets long gain nothing from 4 jobs to 24 over gzip** (`runs/51.9-gzip-fold/`), which the ramp's
  cost ("D341") would account for; and over zstd and lz4 they alone want three parcels ahead (`runs/51.8.2-parcels-ahead/`).
- **A directory's `.gz` file of one wide block gains nothing from 3 jobs to 4** (`runs/51.9.2-gzip-entry/`).
- **Peaks past a bill and inside `MEMORY_UNPOOLED_BOUND`**: 281 MiB in one rep of three over 128 MiB blocks, some 119 of it
  unattributed (`runs/51.3.1-freed-reader/`), and a fetched `INSERT` run's at eight jobs (`runs/cid/51.11-fetched/`).
- **Four parcels ahead was never read**, the spec asking for up to three. If the depth reopens, the form worth building is
  one ahead until three readers are seated, then the depth, then more readers; over a gzip dump at 1 GiB it costs a table
  its statistics ("D295").

## What the phase's price reads

Its sitting is `d388501e` against `4a9aa2d5`, the commit before P56 (`runs/cid/51.13-sitting/READING.md`), so it reads
P56, P50 and P51. **Every cell it names was accepted by the maintainer, none reworked**, and is filed for P58 with its
cause where one is known ([`../design/roadmap-P58-cost-of-shape-inbox.md`](../design/roadmap-P58-cost-of-shape-inbox.md),
"P51 accepted its slower cells, two of them attributed").

- **The three claims of `first-parse-readers` are met**, each unmet by one file before the phase
  ([`../design/measurements.md`](../design/measurements.md), "What a first parse's readers buy over a compressed stream").
  The gzip archive is level with its twin at four jobs by a coincidence, its one inflate against the twin's four workers.
- **Two must-pass lines stay missed**: a plain dump's metadata-level `parse` is slower warm from eight stated jobs, the
  rolling fold's; and a zstd archive's metadata-level first parse is slower than before P56, P50's cell.
- **`PROBE_MARGIN` stands by 0.01×**, a plain `COPY` block on the HDD at two workers nearest it: a sitting reading that
  column over it owes the margin its re-read ("D202").

## Taking a sitting again

- **A long sitting is a system unit's** (`runs/cid/51.13-sitting/launch.sh`): an agent's session has a `/tmp` and a
  `/var/tmp` of its own, in which the cold NVMe area does not exist and the container runtime sees no temporary file. A
  gzip input generated there needs `TMPDIR` set to a directory under `runs/`.
- **The harness builds with a figure's files already staged**, `gzip-resident`'s gate twin and `zstd-resident`'s
  `introspect` leg, and is refused short of 16 GiB. Built ahead from the same commit they are found fresh.
- **A peak a few MiB apart between two builds may be the binary's own mapped pages**, some 8 MiB for one just written and
  gone once it is read back from disk (`runs/cid/51.10.4-cap/maps.py`).
- **Where a pallet is one parcel the bytes a parse reads count its decodes**, with no build that prints them.
- **Two caches are not compared by their hashes**, each holding a random id; `tests/determinism.rs`'s `held` strips it.

## Negative results the register does not hold

- **A piece is not doubled in place and then joined** as a block's groups merge: its first group is held open apart from
  its closed ones, so each doubling moves the front of every list. Each group is folded into the block's open one instead
  (`Groups::merge_up`).
- **Dropping the furthest parcel ahead alone broke the bill a split is held to**: it is often one a reader is on, so
  nothing is freed. A dropped parcel still viewed is found by a claim instead (`Retention::viewed`).
- **The fold's place cannot be read off the parcel being decoded**: short blocks took a third longer
  (`runs/51.4.2-short-blocks/trial-first.log`).
