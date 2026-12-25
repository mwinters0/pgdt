# P50.12 — The probe of the tidier feed: notes

A throwaway build fed a local zstd file's indexed decode windows of bytes read through the read contract, in place of
the decode's own positioned read. Nothing of it landed. What it read is
[`roadmap-P53-archive-reach-inbox.md`](../design/roadmap-P53-archive-reach-inbox.md), "A decode fed windows of bytes
through the read contract is returned to here", and P53's grilling decides on it. The run is
`runs/p50.12-fed-windows-20261225-1210/`: `probe.patch`, on `5eb11fc8`; `probe.py`, whose docstring says what would have
refused the form; and each sitting's log and readings. **None of it is a figure.**

Two forms were read against the parent, over `control_zst`: `chunk`, windows of 1 MiB at most, charged as the parent's
buffer is; and `parcel`, a parcel's whole extent in one window, charged as the fetched arm charges it.

## How the count was read

Five reps a leg, every leg's reps apart from the parent's in every row, in `instructions:u`:

| row | `chunk` | `parcel` |
|---|---|---|
| a strict re-read, a parcel a pallet, one reader | −0.005% | +0.031% |
| the same, about four parcels a pallet | −0.001% | +0.036% |
| `query-typed` | −0.005% | +0.027% |

**`parcel`'s rise is the zeroing of its windows, not layout**, which by the criterion refuses that form as built. The
pool keeps no buffer longer than its slot, so each window is allocated and zeroed afresh. On the first row that is 48.0M
instructions by callgrind, less the 7.2M `chunk` saves by dropping the parent's own zeroed buffer: 40.8M against the
40.9M read. **Callgrind's totals say the opposite**, a fall, because it counts a `rep stosb` once a byte and the
parent's buffer is zeroed by one; the account is by caller, never by the total.

## How the resident set was read

- **The first sitting, three reps, refused `chunk`** at 1, 4 and 24 readers and `parcel` at 4: the worst rep was further
  past its bill than the parent's, by more than the parent's reps range. `chunk` was over that line by under 1 MiB at 1
  and 4 readers and by 8 at 24, `parcel` by 6. Neither was over it at 24 readers with four parcels a pallet.
- **A second sitting of those three rows at ten reps, taken because of that, refused neither, and its pass is worth
  little.** The parent's own reps spanned 47 MiB at 4 readers and 65 at 24, and the criterion allows that range, so it
  could hardly refuse there. The medians say more: `chunk` was 1.7 MiB above the parent at one reader, 7.9 below at
  four, 5.7 above at 24.
- **What `chunk` holds past the parent at 1 and 24 readers is unattributed**, if it is there: both sittings' medians
  have it, and the second's reps overlap. An `introspect` build's live bytes would settle it.
- **`parcel` holds more, and its larger charge covers that but at one reader**: 78 MiB more at 24 readers where it is
  billed 126 more, and 6.7 at one where it is billed 5.3.

## What else is so

- **The query's wall time is the one to take.** `chunk`'s median was 2.8% over the parent's there and 3.5% under it on
  the second row, their reps overlapping in both, so neither is a difference shown.
- **`parcel` was about 4% slower at 24 readers with a parcel a pallet**, in both sittings, on less CPU, the first's reps
  apart from the parent's and the second's not; with four parcels a pallet it was level. Unattributed. Its system time
  was above the parent's, every rep, in the query and at four readers.
- **What the probe does not reach**: a piecewise read, a first pass, xz, gzip and lz4, an entry's de-framed bytes, a
  cold file, and any file but one zstd frame.
