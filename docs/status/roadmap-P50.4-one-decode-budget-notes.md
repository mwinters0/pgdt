# P50.4 — One decode budget: notes

An owner holds one `DecodeBudget` — a chunk pool, a parcel cache, the standing decoders — and every compressed source
and first pass built over it draws from that; the decision is [`decisions.md`](../design/decisions.md), "D332". A dump
still has one compressed stream, so nothing a run holds or is charged has moved but a first pass's chunk pool, which is
now its indexed source's.

## What the slices after inherit

- **For 50.5 and 50.7, a source over an entry asks for nothing new**: `CompressedFileSource::over_in` and
  `FirstPass::over` take the budget from the owner they are handed (`Holdings::decoding`).
- **For 50.5 and 50.7, parcels are shared by sharing the index**: a key is the `Arc<dyn Codec>` a source decodes by, not
  the entry. A plan building one source a block hands each the same `Arc`, or each decodes the other's parcels again,
  into the same slots. `with_index_in` makes a codec each call, so an entry wants its codec kept beside its filed index.
- **For 50.5 and 50.7, N first passes share one chunk pool**, `POOL_DEPTH` deep whatever reads it, where a plain
  source's is as deep as its readers. Under a granted wait the readers past four wait on it. An indexed source has the
  same depth, but a reader there takes a chunk only for a read across parcels.
- **For 50.7, an indexed entry reads into three pools**: its framed bytes into the stored pool, its decoded parcels and
  chunks into the budget's two. The plaintext pool is the unindexed entries'. A read holds a budget's chunk while it asks
  for stored bytes, never the other way round.
- **For 50.9, a charge is its stream's own** (`StreamCharge`), and nothing here answers for the widest: the archive's
  recommendation has to take that over its indexes, `Parcels::slot` being one stream's.
- **The parcel pool counts its slots at the widest parcel decoded so far**, for the dump's life. A stream too wide for the
  budget is read in pieces and widens nothing.

## What else moved

- **A pass drops its buffer before it delegates.** A read that took one and then found the pass handed over asks the same
  pool again, a wait on itself where one slot is left
  (`a_read_overtaken_by_the_hand_over_gives_its_buffer_back_first`).
- **A fetched read never waits by how it takes its buffer** (`BufferPool::obtain_now`), not by its pool being kept from
  the permission, which one pool cannot be for one source.
- **A pool whose free list is full of buffers too short for a read drops the shortest**, or a widened parcel pool
  would allocate every wider slot afresh for good.
- **`Held` and `Holdings::hold` are gone**: the owner tells its budget itself.
