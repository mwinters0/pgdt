# P42.2 — How an entry is compressed, stated an entry: notes

What the next slices inherit. The decision is
[`../design/decisions.md`](../design/decisions.md), "D308".

## What is there to build on

- **`ArchiveEntry` states both facts a read needs**, `method` and `data`, and
  `entry_source` takes the entry. `Archive::method` is the header's, printed and
  read by nothing that decodes. `mapped.rs` sets every entry's from it, which is
  where a directory's found files say otherwise.
- **`announce_entry_decode` already takes a mixed archive**: each codec sized by its
  first placed entry of rows, the widest announced.

## What still holds of the whole archive

Each is true of a custom archive and not of a directory, and is left to the slice
that meets it:

- **One compressed entry of rows makes an unstated `--jobs` one reader**
  (`LocalFileSource::default_workers`), the uncompressed files beside it included.
  A directory keeps that: the spec says so, and what a stated count gives.
- **`EntryCodec::Gzip` is a zlib stream**; a directory's `.gz` is a gzip member (I116).
- **A decode is fed by the chunk walk** (`source/entry/decode.rs` over
  `walk::Entry`), so a file or a member, which nothing frames, needs the decode's
  input parted from the walk first.
- **`mark_cut` and `Frontier` condemn every later entry** with the one cut, and
  `place_data` unplaces all where one is (D307).

## Held against the build before it

`parse` unstated, under `--memory 64m`, `--memory 8m` and `--jobs 4`, then `info --map
--detail`, over v16's sixteen custom archives: the output and the log are the same but
for `custom-schema-only`'s, charged no decode (D308), and `info --json`
gains each entry's `method` alone (`runs/p42.2/`, the script and both outputs).
