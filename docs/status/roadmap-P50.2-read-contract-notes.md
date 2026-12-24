# P50.2 — The read contract narrowed: notes

What a dump is, is asked of `OpenedDump`, which its owner carries; the decision is
[`decisions.md`](../design/decisions.md), "D330". No behaviour moved, and no cache's bytes: every row of the table a
save writes is still the file's own.

## What the slices after inherit

- **For 50.3 and 50.7, a source over another now answers eleven methods and says nothing of the dump.** Three tests
  hold an implementor to answering each itself, the entry's, the member's and the directory's; a method added to the
  trait fails them until it is placed.
- **For 50.3, a source's own stored length is no longer asked of it.** `Identity::stored_size` is the dump's file's, a
  directory's its `toc.dat`'s, so a stream's length comes from what opens the stream.
- **For 50.4, one owner already holds a fetched dump's transport and its compressed source**: a compressed source and
  a first pass are built over their transport's pair, so nothing remains to be joined before the budget, cache and
  decoders move to the owner.
- **For 50.5, a stream's row is filed with `OpenedDump::file_index`**, named by its entry. A save writes every row
  (`StreamIndex::of_dump`) in the table's order. A load is another matter: `against_source` compares the file's own
  stream alone, `loaded_from_file` drops every other, and nothing yet hands an entry's index to the source built over
  it, which can be a row filed at the load.
- **What a row holds must reach no source holding the dump**, or neither is freed. A compressed source files its codec
  and a pass its decodes, never themselves. A fetched pass's decodes hold its transport through the download, which is
  sound because `RemoteSource` holds no owner; a transport built over one would leak.
- **For 50.5, `EntryFileSource` is close to a plain forward.** Its file is a `LocalFileSource` on the archive's owner,
  so that file would recommend and charge as the archive's source does, by the same `OpenedDump`. It still asks the
  archive's source for both; only the hints need it.

## What a caller of the watch and the cache passes

- **What only compares identity takes `&OpenedDump`**, a load included; what also reads takes the pair, a save and
  `SourceWatch::finish` included. A plain source built over an owner answers its own through `BuiltOver::dump`.
- **Kind is asked by name**: `is_fetched`, `is_compressed`, `in_first_pass`. What still takes the index itself reads
  something in it: the seekability warning, the declined parcel path, the budget a kept index was placed within.

## In the suite

- **A dump of another identity is `OwnedSource::identified`**, over a real file's pair, where a test wrapped a source
  to answer for it. A source of no file at all (`Ownerless`) now states an `Identity` of its own.
- **An oracle reads the pair it is given, unseated**, or a plain source opened again; an `Arc` of any source is no
  longer taken, having no dump to be unseated from.
