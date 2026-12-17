# P54.9 — koji's tar parsed again: notes

`pg_dump -Ft | zstd` of koji, 71,373,530,523 bytes, parsed by hand by the build of `51246e38` under `strace`, 4 GiB and
one reader, its cache on the HDD (`runs/p54.9-koji-tar-20261217-1555/`, `HANDOFF.md` saying what each output is). No
figure, and no duration here prices an untraced parse. "Before" is the parse of 2026-12-15
(`runs/koji-tar-20261215-1636/`).

## What it read

- **The cache is 6,687,456,890 bytes, 9.4% of the dump, where it was 65,352,275,051**: 31,154 windows hold all but
  15 MB of it, each 2 MiB stored in about a tenth. Every byte was written once, but the header's one-byte mark, and the
  journal took 15.5 MB more (`full/account.txt`).
- **No save is one a person waits on.** The journal's 93 took 0.11 s together, the longest 24 ms, and the last, the map
  written inside and synced, 0.42 s, 0.30 of it the sync. Before, the last ran 9 min 38 s with nothing said.
- **One file at its end**, `koji.pgdt`, after the parse and after a second one (`full/files.txt`).
- **The default budget left out no place** (`passed_over` 0), every unit at the shipped spacing.
- **It is the same parse**: every table's count, columns and types the plain dump's (`full/compare.txt`), and
  `public.rpminfo`'s ids, read through the cache, the bytes 54.1's builds read. The peak resident last sampled, 26 s
  before the end, was 220 MiB.

## What the next phase inherits

- **10% would have left places out here**, by arithmetic over the cache's windows, no parse run at it: their running
  share of the compressed bytes passed peaks at 11.8%, 106 MB in, and is over a tenth at 1,929 of the 31,154 places,
  the last 32 GB in (`share.py`, `full/share.txt`). So 12% is the least whole share that leaves this dump alone, and
  the default has room ("D319").
- **The last sync has little left to write**, as far as arithmetic says: the pass stores under 1 MB of windows a second,
  and the kernel writes back what is older than `vm.dirty_expire_centisecs`, 30 s here, as it goes, which leaves some
  20 MB of windows and the 14 MB map. A disk other work keeps busy would be waited on longer. That wait is what reopens
  "D114", and nothing here does.
- **A second `parse`, with nothing to scan, writes the finished cache's map again**, through the journal and back
  inside (`CacheStore::finish` asks only whether the map is finished, not whether it changed). The whole run took half a
  second over koji's, and the cache reads the same after, so nothing is owed for it; a map far larger would show it.
