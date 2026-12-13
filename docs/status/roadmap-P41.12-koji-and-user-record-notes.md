# P41.12 — The koji check, and the user's record: notes

What the next phase inherits.

## The koji check

- **pgdt reads koji's archive as it reads its plain dump**: a gzip `-Fc` archive of the local replica, parsed once by
  `9ed72b8f`'s reader, gives every table the plain dump holds data for, 74 of them and 19,575,829,920 rows, the same row
  count, columns and types. The counts are also the ones `psql` printed restoring the plain dump. No field's value was
  compared. The evidence is `runs/koji-custom-20261213-1530/`, `FAILURE.md` and `full/compare.txt` in it.
- **The archive lists one table more, `public.sessions`, and that is no difference that counts**: its rows are ephemeral,
  the plain dump creates it with no `COPY`, and so the replica's is empty and its entry reads as no rows.
  `compare.py` exits 1 for it, and will over any archive of this replica.
- **The archive is kept for P50**,
  `/mnt/ssd/fedora/scratch/pgdump_query/koji-custom/koji-2026-07-23.custom.dump`: no other archive in hand is large
  enough to split.

## The user's record

- **One section of the manual holds what is an archive's alone**, `dump-inspection.md`'s "`--format=custom` archives";
  P42 widens it, and its table of refusals names what P42 and P50 lift.
- **The sentences a custom archive made false** were `info` needing a cache, every listed table being whole, and the
  database's collation recorded only under `--create`.

## What a user still meets

- **`pgdt sql` over an archive no `parse` has read whole prints an `error:` line for each table it lacks**, one for
  nearly every table where a cold `query` left the cache, and says `map the dump again` ahead of the `pgdt parse` that does it.
