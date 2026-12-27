# P51.3.1 — A piece whose own rows are read frees its reader: notes

Over a source cut at its pallets a `COPY` block's piece stops counting against the width once only its last line is left,
one such piece out past the width at most: "D340" ([`decisions.md`](../design/decisions.md)), `run_region` and
`scan_partition` (`crates/pgdt-mapping/src/interior.rs`), `Ledger::past_the_count` (`crates/pgdt-io/src/ledger.rs`).

## What was read

`runs/51.3.1-freed-reader/`: `README.txt` holds each prediction and what became of it, `level.log` 51.3's fold against
this tree, `decodes*.log` a probe counting the parcels decoding at once, `probe.py` putting that probe in and out,
`live.log` the live peak, `leader*.log` the same with the leader's chunk copied, `tight.log` allowances that bind.

- **Two readers over `.xz` at the metadata level take 9.3 to 9.5 s of one's 17.0 to 17.4**, 1.8 times as fast, where the
  fold's took 16.7. No count of any codec reads slower than the fold past both ranges.
- **No leg keeps more threads busy than the count stated**, the margin stated before the run being 0.15 of one: at two
  and four jobs at most 1.96 and 3.80 over `.xz`, 1.98 and 4.00 over lz4, at the data level.
- **The pieces hold what they are billed, and this slice's process one parcel more.** Resident is about 34 MiB over the
  fold's at two jobs, the last seated reader's parcel and decoder, which the fold left idle. The bar for the pieces is the bill
  (`WorkerMemory::at`) and not the fold's level, a reader counted being one that works and holds. By the live peak in
  front of the allocator, over 24 MiB parcels:

  | Jobs | Parcels billed | The fold holds | This rule | This rule, the leader's chunk copied |
  |---|---|---|---|---|
  | 2 | 5 | unread | 6 | 5 |
  | 3 | 6 | unread | 7 | 6 |
  | 4 | 7 | 7 | 8 | 7 |
  | 8 | 15 | 15 | 16 | 15 |

  The one more is the parcel the leader's chunk pinned, older than this slice and hidden by the fold's idle
  reader (`live.log`, `leader.log`, `leader-128.log`, and `count.log` of `runs/51.3-rolling-fold/`).
  The leader lets go of it now (`M462`, `ChunkedScanner::let_go`).
  `decodes*.log` counts the parcels retained and decoding alone, which the cache bounds at the bill, so it cannot say
  what is held past it; that no more decode at once than jobs, it can.
- **Where the allowance binds, every peak is inside 80% of it**, which is what the memory is accepted on (`tight.log`,
  128 MiB blocks, the count left to the allowance): 1099 to 1217 MiB of 1900 at four readers, 1603 to 1650 of 2700 at
  six. **One rep in three at 1900 stood 281 MiB over its bill, past `MEMORY_UNPOOLED_BOUND`'s 256**: 128 are the
  leader's parcel, about 34 what one job stands over its own bill, and about 119 are unattributed, mimalloc keeping a
  freed parcel (`KD34`) a candidate that nothing here has read.
- **Over lz4 at the data level some parcels are decoded twice from four jobs up**: at four, 129 parcels take 138 or 139
  decodes under the fold and 149 to 153 under this rule, the wall under the fold's all the same (`KD258`). `.xz` and
  zstd decode each once, but for one parcel of zstd's at four and one or two of `.xz`'s in some reps at the metadata
  level (`live.log`, `leader*.log`), at three jobs and under never.

## What the next slices inherit

- **51.4**: `cuts` admits the piece past the width at any width, so a block entered one piece wide has two out once the
  first has read its own rows. The spec refuses two where a block is *entered* at one, which this does not do: no second
  is cut before the first piece's rows are read.
- **51.6**: a run's piece reads by chunks from its start ("D325"), so its reads cross its limit, and must end there, as
  `Reads::ends_at_limit` has a block's do, for the rule to free its reader. The leader counts the pieces whose rows are
  read and the ledger is told of the one past the width; `read_run` does neither.
- **51.8**: `PartitionRead::Whole` is what says a source is cut at its pallets, so an open stream's advice decides whether
  its pieces free their readers.
- **51.10** bills what the piece past the width holds, once a pass: `KD262` its line, `KD263` a decode of its own. No
  reading here shows the second held: where a parcel is decoded twice the pieces' live peak still stands at their bill.
