# P42.8 — An archive inside a whole-file compression: notes

What the next slices inherit. The decision is
[`../design/decisions.md`](../design/decisions.md), "D316".

## What is there to build on

- **`scan_preamble` answers a `Prepass`**: a plain dump's `Preamble`, or the whole map of the
  archive its first read met (`archive::met`), which `map_file`, `Table::settle` and
  `preamble_only` each take in place of a preamble, as they take `Opened::contents`, and save.
  `archive::open` still answers `None` unread for a fetched or a compressed source; `met`
  refuses the first (`Remote`) and reads the second as `open` reads a bare file (`read`).
- **Nothing below the scan changed**: a tar's hop, `MemberSource`, a custom entry's walk and
  D315's open extent read the decoded plaintext as they read a file's, under gzip, `.xz`, zstd
  and lz4, by one reader and by four. `met` reads its table of contents from byte 0, behind
  the scan's first chunk, which a first pass serves since M398.
- **`ArchiveRefusal::Compressed` means an archive with a compressed entry inside a compressed
  file** (`compressed_twice`), refused where the scan meets it, nothing saved; one whose
  entries hold no data, a `-Fc --schema-only | gzip`, is read.
- **`pgdt-fixtures`' `compressed_as`** compresses a file whole under `WHOLE_FILE_SUFFIXES`,
  `.xz` by the `xz` binary in blocks of 4 KiB so that a fixture is several blocks;
  `compressed_directory` writes through it.

## For 42.9

- **koji's tar through zstd is met by the scan**: `pgdt info` before the parse says there is no
  cache, as over a compressed plain dump, and `parse --preamble-only` saves the table of
  contents' map, every table listed and none read, for `info` to answer from.

## What the spec does not say

- **A large-object entry compressed refuses the archive** as a table's would: `compressed_twice`
  asks every entry holding data, and a `-Fc -Z0` archive's objects are not compressed.
- **A local file whose first bytes are an archive's and the rest of whose header is not is
  refused as damaged** (`met`), a tar whose `toc.dat` opens with no archive's magic among them,
  where `elsewhere` called it compressed whatever it was.

## Held against the build before it

A plain dump's scan reads what it read; its prepass's answer is wrapped in `Prepass` and
nothing on a reader's path changed, so no count pair was taken. Nothing persisted changed, so
`CACHE_FORMAT_VERSION` stands: an archive's map over a compressed source is saved in the
fields a bare one's and a compressed plain dump's already fill. The nine first-pass tests the
look at the open failed (`runs/p42.8/suites.log`) pass unchanged.
