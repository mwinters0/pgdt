# P55.4.4 — A piece's first read ends where its parcel does: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D325"; no cache
format moved and no charge did.

## What is there to build on

- **A source's advice says where its parcels start** beside where its pallets do (`PartitionRead::Whole`'s `starts`,
  read off `Parcels::starts_inside` in `partition_advice`, both arms' one place), and `PartitionRead::first` answers a
  piece's first read. A tar member's advice counts both from the member (`Partitioning::counted_from`).
- **A `COPY` piece's read past a chunk is a slice of one parcel**; only a chunk is ever put together out of two.
- **A file whose pallets are each one parcel reads as it read**: a piece there lies in one parcel, its first read already
  the rest of it. A `long` zstd dump's pallets are of several at the default share.

## What holds it

- `a_local_pieces_first_read_ends_where_its_parcel_does` and the fetched arm's: over gzip, lz4 and zstd at three shares,
  parcels of several lengths, and lz4 and zstd in parcels of one, the pieces a leader cuts from each parcel's start and
  inside it.
- `no_read_a_worker_makes_past_a_chunk_crosses_a_parcels_end`: the reads the leader's workers make.
- Each fails on a first read as long as the largest parcel.

## What was read by hand

No figure: the Rust heap's peak on the introspection build, over `control_zst`, its predictions written first
(`runs/p55.4.4-first-read-20261219/`, `README.txt`, `probe.txt`). Within 2% it falls by a parcel at two and eight
readers, and at four by about a parcel in two runs of three and by 10 MB in the third; at the default share it stands.
The numbers are in [`../design/measurements.md`](../design/measurements.md), "What a zstd or lz4 scan holds against its
charge". Why one run in three at four readers falls short is unattributed, as it was with a first read of a chunk.

## What the figure says

`zstd-resident`, taken at `f062fa87` and held to what was stated before it. The numbers are in
[`../design/measurements.md`](../design/measurements.md), "What a zstd or lz4 scan holds against its charge".

- **Every cell is billed what it was at `f95f5611`, byte for byte**, on both builds, and every remainder is inside
  `MEMORY_UNPOOLED_BOUND`.
- **Within 2% the cell at four readers fell by about a parcel** on either allocator, its reps overlapping the last
  sitting's. **At twenty-four it did not**, which refutes nothing, its reps spreading wider than a parcel.
- **The `long` frame's cell at three readers fell by about five parcels on the shipped build and stood on `system`.** The
  buffer gone is one parcel of it at most in each window; the rest is unattributed, and this slice claims none of it.
- **The one-reader cells and the first passes stand.**
- **No leg's median wall is 3% past the last sitting's**, which is no test of one.

## What is unread

- **An `INSERT` run's piece reads by chunks from its start**, so its first read may cross a parcel's end, put together in
  the chunk it is billed. A chunk stated longer than a parcel does the same in a `COPY` piece past its first read.
- **No wall clock over gzip, lz4 or zstd**: 55.6.1's sitting, which covers this slice with the others, reads a plain file
  and an `.xz` alone, the `.xz` scan level with the phase's parent
  ([`roadmap-P55.6.1-insert-aligned-notes.md`](roadmap-P55.6.1-insert-aligned-notes.md), "What else the sitting says"). 55.9 times them.
