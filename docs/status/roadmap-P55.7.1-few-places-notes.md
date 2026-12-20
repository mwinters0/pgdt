# P55.7.1 — Few places to read from, warned of by its cause: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D19"; no cache format
moved, the rule being read off what an index already holds.

## What is there to build on

- **`CompressionIndex::few_places` is the one rule**, over every codec, answering whose doing it is (`FewPlaces`):
  `is_seekable` is its absence, and the three layouts' own copies are gone. The file's warning and the declined parcel
  path's note both read it, so neither speaks over the other.
- **The line is twice the spacing an index's parcels end at**, the shipped one for every index a run builds, so a test
  states it small. `zstd_indexed_in_memory` takes both of zstd's spacings.
- **`internal::index_withdrawing` takes chosen places out of a built index**, as a budget's pass does, its windows
  following: a test above `pgdt-io` reads through a file that lost exactly the places it names, which no share picks.
- **`info --json` states `passed_over` in the warning only where the budget is its cause**, `null` where the writer is;
  the index's own `spend` counts what was left out either way.

## Where the rule draws its lines

- **"As many as it kept" counts every pallet's start but the file's**, a member's or frame's start needing no window
  among them.
- **A pallet a little past the line is said of nobody where the spacing is inside it**: a 4 MiB window spaces
  checkpoints at the line itself, and one placed a block past its mark makes a pallet a block past it.
- **A file of one pallet is warned of nothing while it is no longer than the line**, and its declined parcel path is not
  noted either: one pallet is read by one reader on both paths.

## What is unread

- **No dump written by `pg_dump` was parsed at a share that leaves one place out of many**; the cases are held by tests
  over indexes built small, and one first pass at the shipped spacing with every place left out. 55.8's parse of koji's
  tar, expected to lose a few places of many, is the first to meet it, and should warn of nothing.
