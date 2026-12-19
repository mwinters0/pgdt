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

## The reading that remains

The box waits on this alone: **`zstd-resident`**, from the commit carrying this slice, `cd scripts && uv run measure.py
--figure zstd-resident`, about an hour, detached. Expected, stated before it:

- **Every cell is billed what it was, byte for byte**, no charge having moved, and every remainder stays inside
  `MEMORY_UNPOOLED_BOUND`. Either failing is this slice's to explain before its box is ticked.
- **The cells whose pallets hold several parcels, read by several readers, hold up to a parcel less**: within 2% at four
  and twenty-four readers, and the `long` frame's at three. Each cell's reps spread wider than a parcel at `f95f5611`,
  so one that does not fall refutes nothing; the hand reading above is what says the buffer is gone.
- **The one-reader cells stand**, a serial scan cutting no piece.
- The hand prose under the figure in `measurements.md` is at `f95f5611` and `6d62e0dc`: what the sitting moves there is
  corrected as it is folded in.

## What is unread

- **An `INSERT` run's piece reads by chunks from its start**, so its first read may cross a parcel's end, put together in
  the chunk it is billed. A chunk stated longer than a parcel does the same in a `COPY` piece past its first read.
- **No wall clock**: 55.6.1's sitting covers this slice with the others.
