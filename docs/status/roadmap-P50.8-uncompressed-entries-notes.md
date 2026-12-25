# P50.8 — An uncompressed custom entry cut at its places: notes

The first read of a custom archive's uncompressed entry keeps a place among its chunks every checkpoint's spacing, saved
in the archive's map as a compressed one's are, and every read after is cut at them among readers, a back-fill's and a
query's alike; the decision is [`decisions.md`](../design/decisions.md), "D335". The cache's format is bumped.

## What the slices after inherit

- **For 50.9, an archive of uncompressed entries is recommended what its file is**: `EntrySource` passes on its file's
  count and charge, and `LocalFileSource` still answers a probed ceiling where no entry is compressed. A first read of
  such an entry is one reader's whatever the count, so the ceiling is of use to a back-fill alone.
- **Its readers are charged 64 KiB beside their chunk**, the framed bytes they copy out of
  (`EntrySource::charge`, told as the archive opens). A plan of one so narrows its batch span by that much more than its
  plain twin's, which `BatchSpanNarrowed` states.
- **For 50.11, both koji archives are compressed**, so neither reads a place of this slice's; what a real uncompressed
  archive gains is untimed, as is a repeat query of a generated one: `archive-entries` holds no such leg.

## What else is so

- **"The places a source kept of where its reads ended go" was read as the source's shared list**, sixty-four of them
  under one lock. Each reader's own read still knows where its last ended: without it every chunk read would walk from the
  place before it, a spacing of chunk lengths at most. A compressed entry's stream keeps the list, its decodes naming
  themselves to nothing below them.
- **An entry shorter than the spacing keeps its end alone**, so it is one piece, and its extent is known ahead of its
  second read.
- **Nothing is cut inside a chunk**: a row longer than the spacing is one, and the next place is past it.
- **Inside a file compressed whole the cut is the first place past each of its pallets**, so the reader before decodes the
  head of the next one's pallet, both out of the parcel cache.
- **A read crossing between two parcels of such a file puts up to 64 KiB together in a buffer** its reader is not
  charged: the file's charge is its parcel, its decoder and the chunk, the last being the plaintext's here.
- **Over a file giving no synchronous read an entry stays one partition.** None reaches it, an archive over HTTP being
  refused; the fact is filed for P53.
