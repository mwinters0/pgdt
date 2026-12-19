# P55.4.1 — No more decoders alive than readers still reading: notes

What the next slices inherit. The decision is [`../design/decisions.md`](../design/decisions.md), "D322"; no cache
format moved and no charge did.

## What is there to build on

- **`Standing` counts every decode of the parcel path**: `Standing::take` puts one in the caller's hand (`InHand`),
  counted from before its decoder is begun, or its window fetched, until it is freed or stands, a pallet of one parcel's
  too. What may stand is the readers less those in hand, `Seats::reading` read under the list's lock, so a park and a
  decode ending beside it cannot leave one over. Both arms go through it, the fetched one carrying its
  `InHand` through each fetch and blocking task, so a cancelled read's decode stays counted until it ends.
- **The readers are those of every run registered with the source**, less those parked
  ([`roadmap-P55.4.3-runs-registered-notes.md`](roadmap-P55.4.3-runs-registered-notes.md)).
- **The tests count at the codec, not at the list** (`parcels/standing/tests.rs`): a codec wrapper counts each decoder
  made and freed. Two fail on 55.4's rule, and the two scans' on the announced count alone.

## What the figure says of it

`zstd-resident`, read at `f95f5611` with 55.4.3 (`runs/measure-20261219T120944`), the published figure being a later
sitting's ([`../design/measurements.md`](../design/measurements.md), "What a zstd or lz4 scan holds against its
charge"):

- **The 2% cell at four readers did not fall with the decoders**, so those past the readers were not most of what it
  holds over the default share's, as 55.6 had it. What it holds over is there, named in part.
- **At twenty-four readers the cap shows**, in glibc's arenas on the introspection build, by about the four decoders.
- **Every `long` rep at three readers is inside its bill**, on both allocators.

## What was counted

By hand, no figure, over the sitting's inputs by a build with each rule
(`runs/p55.4.1-decoders/`), three runs each:

| File, share | Readers | Most alive, 55.4's rule | Most alive now | Parcels decoded again, 55.4's rule | Now |
|---|---|---|---|---|---|
| `control_zst`, 2% | 4 | 7, 7, 6 | 4, 4, 4 | 0, 3, 0 | 2, 3, 3 |
| `control_zst`, 2% | 24 | 28, 28, 28 | 24, 24, 24 | 0, 0, 0 | 0, 0, 0 |
| `control_zst_long`, the default | 3 | 4, 4, 4 | 3, 3, 3 | 0, 0, 0 | 1, 1, 0 |

"Now" here is this slice's own rule, the last count announced and the most reads seen at once past it, which 55.4.3
replaced. So the tighter count costs a strict parse up to three parcels of 129 decoded again, where it costs any. And two scans at
once, four readers each over a table of its own, `control_zst` written twice in one file within 2%, by `pgdt sql`'s
`UNION ALL` (`two.sh`, `two.txt` there), two runs each:

| Rule | Most alive | Parcels decoded again | Wall, s |
|---|---|---|---|
| 55.4's | 9, 9 | 18, 4 | 3.0, 2.9 |
| The announced count alone | 8, 8 | 420, 413 | 6.2, 6.1 |
| Now | 8, 8 | 6, 17 | 2.9, 3.1 |

## What is unread

- **A fetched read cancelled while its decode runs is in hand until the decode ends**, so a reader that reads again
  meanwhile holds two, and the decoder of one reader still reading is dropped for it. No test holds it.

## Negative results

- **Dropping first a decoder with another further into its pallet**, the one a tail read leaves behind its owner, saves
  nothing over the least recently used: 1 to 3 parcels decoded again at four readers against 2 (`count-behind.txt`
  there).
