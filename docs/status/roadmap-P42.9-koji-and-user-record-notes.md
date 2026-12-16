# P42.9 — The koji check, and the user's record: notes

What the next phase inherits.

## The koji check

- **pgdt reads koji's tar through zstd as it reads its plain dump**: `pg_dump -Ft | zstd` of the local replica, parsed once
  by `7f05b13b`'s reader, gives every table the plain dump holds data for, 74 of them and 19,575,829,920 rows, the same row
  count, columns and types. No field's value was compared. The evidence is `runs/koji-tar-20261215-1636/`, its `HANDOFF.md`
  and `full/compare.txt`.
- **It met what no fixture holds**: three members past 8 GiB, the first's size read off its header in base 256
  ([`../design/postgres-invariants.md`](../design/postgres-invariants.md), "I119"), and a map whose length stayed unknown
  from the open until the first pass ended, after the last table.
- **`public.sessions` is listed empty and the plain dump holds no data for it**, as in the custom archive's check;
  `compare.py` passes that one shape by name.
- **Before the parse, `info` found no cache, and `parse --preamble-only` listed all 75 tables unread**, as 42.8 has it.
- **Nothing later needs the archive**,
  `/mnt/ssd/fedora/scratch/pgdump_query/koji-tar/koji-2026-07-23.tar.zst`: P50's is the custom one. It, `dry.tar.zst`
  beside it and the run's `full/koji.pgdt` are deletable, the first and last 71 and 65 GB.

## The user's record

- **One section of the manual holds all three containers**, `dump-inspection.md`'s "Archives: `--format=custom`, `directory`
  and `tar`"; its table of refusals names what P50 lifts and `KD241`.
- **The help text named a custom archive alone**, in `pgdt`'s own line and `info`'s, and now names the three.

## What a user still meets

- **A `parse` of a large zstd file is silent for minutes after its last table**, copying the windows into the cache, which
  the manual now says. It is filed to P50
  ([`../design/roadmap-P50-archive-speed-inbox.md`](../design/roadmap-P50-archive-speed-inbox.md), "Over a large zstd file, a
  save is the copy of its windows").
- **`M397` is open**: a directory's file cut inside its compressed stream is said to end before its rows do.

No reader's path changed, so no count pair was taken.
