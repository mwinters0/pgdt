# P55.8 — koji's tar at the default share: notes

What the next slices and P50 inherit. No code moved, and no figure: one parse by hand, `pg_dump -Ft | zstd` of koji,
71.4 GB, in a 4 GiB container under `strace`, as 54.9's was, so its wall clock is no reading
(`runs/p55.8-koji-tar-20261220-1232/`, `HANDOFF.md` saying what each output is).

## Beside 54.9's

| | 54.9, 15% | 55.8, 10% |
|---|---|---|
| The cache, bytes | 6,687,456,890 | 6,683,767,701 |
| Its windows | 6,672,457,013 | 6,668,216,095 |
| Places left out, of 31,154 | 0 | 17 |
| Pallets, of 31,155 parcels | 31,155 | 31,138, 17 of them of two |
| The parse's peak resident, kB | 225,220 | 226,428 |
| The statistics' own peak, bytes | 90,555,913 | 90,555,913 |

- **The cache is still 9.4% of the dump: on koji the lower default saves next to nothing.** Every place it leaves out
  is in the first 3.1 GB of text.
- **The budget is judged as the arithmetic had it**: windows, places and pallets are to the digit what 54.9's windows
  gave (`runs/p55.7-share-20261220/out.txt`).
- **The rest of the file grew by 551,729 bytes, the format's doing and not the share's**: each parcel's start states
  its two offsets again beside its check ("D320"), 552,510 bytes by arithmetic over the two indexes, less what the 17
  checkpoints left out would have taken.
- **The peaks say no difference.** They are 1.2 MB apart, one run each, sampled every 30 s there and every 5 s here,
  where three short runs of this one binary lay 18 MB apart. The gap is unattributed, and only repeated parses would
  say whether there is one.

## What else it read

- **It warns of nothing**, 17 places left out of many being too few to say ("D19"); `info` says the pallets and
  parcels.
- **Rows through the pallets of two parcels are the archive's own**: all 17 lie in `public.archive_rpm_components`,
  whose `rpm_id`, read through the cache at four workers, is byte for byte what `zstd` and `tar` extract, 799,310,788
  rows. `public.rpminfo`'s ids are what 54.1's builds read, and every table's count, columns and types the plain
  dump's.
- **Every byte of the cache was written once** but the header's mark, the last save under half a second, one file at
  its end, as in 54.9's.

## What is unread

- **What a reader of wide pallets holds, over this dump**: the peak above is a first pass's, whose one reader holds no
  parcel behind its frontier. `zstd-resident`'s binding leg is what holds it, over a generated dump.
