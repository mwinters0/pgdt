# P51.8 — The fold over a stream still being indexed: notes

A gathering or checking parse of a local zstd or lz4 dump reads each `COPY` block and `INSERT` run by several readers as
the first pass decodes it, and so each `COPY` block of a tar's member inside one. The rules are "D345", "D295" and "D342"
([`decisions.md`](../design/decisions.md)); the code is `first_pass/ahead.rs`, `partition.rs`'s `Placing` and
`interior.rs`'s `run_region`.

## What changed besides

- **A read before the place a pass failed at is served**, where every read after a failure was refused. A piece past a
  block's end meets a damaged stretch before the piece whose rows end there, so the error alone no longer says how far
  the text was good. What stopped the pass is said to each read that comes to it.
- **What a reader decodes in step at more than one job is kept until the next** (`InHand`). A region's rows begin inside
  the chunk its leader found them in, behind the frontier, and reading that again decoded a whole pallet for its check.
  **The scan's first chunk is one of those**: it begins where the preamble ended, inside the preamble's last read.
- **The parcels behind such a fold go at the next decode**, not when the pool is full: the pool's depth follows the count
  and a stream held at its decode seats few readers, so its peak rose with `--jobs` and bought nothing.
- **`first pass started` says `decoding serially`**, the scan no longer being so.

## What did not move

- **Gzip's file** is read as before at every count, its advice placing nothing: 51.9's.
- **One job, two jobs and the metadata level**: two are the pass's thread and one reader.
- **An archive's compressed entry** is one reader's, 51.8.1's.
- **An archive's `INSERT` run** is one reader's, a tar's inside a zstd file too, 51.8.3's: `read_unread` offers the fold a
  `COPY` block alone.

## Evidence

- `runs/51.8-open-fold/README.txt`, by hand and no figure, its predictions written first and all met, against 51.7.1's
  build. **Lz4 is twice as fast from 4 jobs**, 1.4 times over blocks a few pallets long. **`INSERT` statements** are read
  twice as fast at 3 jobs and at 24 nine times over lz4 and three over zstd. **Zstd's `COPY` blocks are level at every
  count**: its one decode is already the floor at 2 jobs, so only a dearer scan gains there.
- Gzip, one and two jobs and the metadata level are level. Every cache is the one the build before writes, no stream is
  decoded twice, and no peak passes its bill.
- **A peak a few MiB apart between two builds may be the binary's own mapped pages**: `rss.py` there splits it, and a
  difference at one job was that alone.
- `tests/first_pass_ahead.rs` holds every fixture's first parse to one reader's at several counts, and
  `crates/pgdt/tests/determinism.rs` the saved cache byte for byte, from a resumed pass too.

## What the next slices inherit

- **51.8.1**: `CompressedEntry` passes on no placing, hint or open extent, and drops its pass with the last read of it.
  `Partitioning::counted_from` already shifts a placing to a member's own offsets, which a tar's member uses. A custom
  archive's zlib entry is one decode, so it places as zstd's does; a directory's `.gz` runs tasks and is 51.9's.
- **51.8.1**: an uncompressed custom archive's entry inside a whole-file codec is walked by its first read, so nothing
  says where its pieces begin. It stays one reader's on a first parse, as it is in the bare archive.
- **51.8.1**: a second reader come to where a pass stopped is told by text (`Again::Codec`), which `ends_inside` does not
  know for a stream cut short, so a directory's cut file would be refused as damaged, failing the parse and not its table
  alone ("D312"). An entry's one reader hears the error itself, so nothing meets this yet.
- **51.8.1**: an entry's block is offered with nothing of it read, so one shorter than a chunk enters the fold too;
  51.7.1's archive of 3,000 small tables is what reads that cost.
- **51.8.2**: the inputs are `/mnt/ssd/fedora/scratch/pgdump_query/51.7-ahead/`, `mid.sql.{zst,lz4}` the dump of short
  blocks, and `runs/51.8-open-fold/walls.py` takes the walls. All of them are deletable after it.
- **51.9**: `Shared::open_partitions` leaves gzip out by `Sizing::runs_tasks`, and `may_run_ahead` with it, so its
  leader's last read is not kept either.
- **51.11**: a fetched pass places nothing, since it files nothing.
- **A leader waits for the pass on no thread** (`Placing::moved`), so a source placing pieces must tell every filing, its
  end and its failure there, or the leader waits for good. `Ahead::moves` is the one place that does.
