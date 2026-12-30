# P51.10.2 — An open stream's unstated count a ceiling: notes

With no `--jobs`, the first pass of a local gzip, zstd or lz4 dump whose rows are gathered or checked may run at the CPU
quota, and so may an archive while an entry not read yet is stored in 1 MiB or more; a reader has a seat while a piece
is out for it. The rules are "D2", "D336" and "D162" ([`decisions.md`](../design/decisions.md)); the code is
`ByteRangeSource::default_workers`, asked for a `RowWork`, `OpenedDump::entry_workers`, `cores::SHARED_ENTRY`,
`interior/width.rs`'s `Under`, and `UnseatedReaders`.

## What it does not say elsewhere

- **One variant, `Jobs::Ceiling`, serves a plain file and an open stream**, and which of the two a block's is read off
  its advice, a block at a time: an archive's one arrangement reads both kinds. So an uncompressed file beside
  compressed ones is probed under the ceiling, where it was read at the compressed ones' count.
- **A reader with nothing to read is no parked one.** A park drains the parcels retained to one below the readers left,
  which over an open stream are its siblings' to read, and would be decoded again behind the frontier. The two are
  counted together and only a park gives back.
- **A region tells its readers with nothing to read as one count**, four calls a short entry where one call a reader made
  48.

## What was chosen here

- **An archive of short entries keeps the count it had** ("D336"); 51.10.4 makes that line a cap by the stream's length,
  a dump's with it ([why](history/2026-12-30.md), "The ceiling over a short stream reviewed: 51.10.4 admitted").
- **An archive stating no places is told each entry as all of the file past those placed**, `pg_dump`'s own output
  through a pipe among them, so one of short tables takes the ceiling too.

## What is lost

At 1 GiB on 24 CPUs a default parse of a one-table lz4 dump and of a gzip custom archive kept its table's statistics and
now declines them; `--jobs 4` keeps both, its wall level with the ceiling's. The manual says so ("`--jobs` and
`--memory`"), and P22's inbox has whose the first claim is.

## Evidence

`runs/cid/51.10.2-ceiling/README.txt`, by hand and no figure, its predictions written first, on 24 CPUs against
51.10.1's build, no `--jobs` stated:

| File | Before | Now |
|---|---|---|
| `c.sql.lz4` | 3.19 s | 1.21 s |
| `c.sql.zst` | 6.72 s | 4.46 s |
| `c.sql.gz` | 0.82 s | 0.71 s |
| gzip dump of one reach | 0.41 s | 0.14 s |
| custom archive, lz4 | 3.10 s | 1.07 s |
| custom archive, gzip | 7.25 s | 2.91 s |
| 3,000 short `.gz` files and a long one | 2.04 s | 1.95 s, the ranges overlapping |
| 3,000 short `.gz` files | 1.16 s | 1.14 s, one worker as before |
| custom archive of 3,000 short tables, places stated | 1.22 s | 1.21 s, one worker as before |
| the same stating none, gzip and zstd | 1.20 and 1.12 s | 1.21 and 1.12 s, under the ceiling |

- **Each is level with `--jobs 24` stated**, so seating a reader a parcel costs nothing read. Every cache is the one the
  build before wrote. The metadata level keeps its counts and is no slower.
- **It holds more**: 1.1 GiB for 0.8 over `c.sql.gz`, some 170 MiB for 50 over the one-decode files, all inside
  `--memory`.
- `mutations.py` takes each part out in turn, and a test fails for each (`mutations.txt`, `mutations-2.txt`), and `introspect.log` is the hand run of the codecs' counts
  of decodes begun behind the frontier.

## What the next slices inherit

- **51.10.3**: under a ceiling `scan arrangement` says `ceiling=` in place of `jobs=` with `asked=` and `bound_by=` as
  before, over an open stream too, and `scan complete` no width for one. `ArrangementReport::ceiling` is where.
- **51.11**: a fetched pass answers one worker whatever the run does with its rows, `Feed::Fetched`'s arm of
  `FirstPass::default_workers`.
- **51.13**: every `parse` leg stating no `--jobs` reads a plain or an `.xz` file, whose count is unmoved.
