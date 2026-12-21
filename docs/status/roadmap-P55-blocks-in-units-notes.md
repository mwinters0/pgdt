# P55 — A pallet read a parcel at a time: notes

What P50 and the phases after it inherit, and what the spec does not say. The decisions are
[`../design/decisions.md`](../design/decisions.md), D320 to D325, with D19, D286 and D319 rewritten to this shape and D7,
D15, D162 and D306 reading by it; the cache's format is 135. The slice notes this consolidates are in git at `0af647da`.

## What P50 and the phases after it build on

- **Every parcel has a `ParcelStart`**, a pallet's first at its checkpoint's offsets: its plaintext and compressed
  offsets (gzip's a bit) and its CRC-32. A checkpoint is where a decode begins and its window, with no check. Parcel `n`
  of a file is `Index::parcel_starts()[n]`; `PalletTask::parcel_starts()` is a pallet's own, its first first.
- **Two kinds of parcel carry no check, each a pallet of one parcel**: a zstd seek table's, its frames held to their
  entries, and a gzip pallet of whole BGZF members, held to their trailers. `from_parts` refuses one anywhere else.
- **`PalletTask`'s derived equality compares its index's whole parcel start list**, which it shares by count: a pallet
  of a partial index and the same pallet of the complete one are unequal. Key by index and parcel number, never by a
  task's value, as the parcel cache does.
- **A pallet's decode stops at each parcel's end** (`PalletRead::read`, "D321"). A caller hands a parcel on once
  `checked()` has reached its end, never on `position()`, and loops while `parcel()` is the one it wants: a parcel of no
  plaintext is real, a frame start following its parcel start at the same plaintext.
- **lz4 and zstd stop with `compressed_position()` at the next parcel start's offset; gzip's says nothing there**, its
  stop being by plaintext (D320). So a fetch begins where the decode stands, not at a parcel start's byte, and gzip's
  compressed extent is arithmetic (`STOP_LAG`), not a reading.
- **`Codec::parcels()` is a file's parcels** (`Parcels`): each one's plaintext, compressed extent, pallet and place
  there, the largest and the widest compressed. An `.xz` block is a pallet of one parcel.
- **`Standing` counts every decode of the parcel path**, from before its decoder is begun to its end or its standing,
  on both arms; what may stand is the readers of every run registered with the source, less those parked and those
  with a decode in hand ("D322").
- **A run registers its readers** (`ReadingRun`, held by each read loop's guard; `Seats`, `source/runs.rs`, "D324"),
  and a source tells runs apart by it, so one registered through a tar's member and the tar both is counted once. **A
  source no run is registered with keeps no decoder standing**: whoever reads a compressed source outside a pass or a
  plan registers a run first, or decodes a pallet of several parcels from its start at each read. An archive's entry
  gives back its decode and chunks at its last run's end ("D306").
- **Planning asks; only a read loop tells.** `ByteRangeSource::partitions` takes a chunk and a budget beside its range
  ("D7"), and nothing but `announce_read_loop` and the replay's floor moves what a source holds.
- **A source's advice says where its parcels start** (`PartitionRead::Whole`'s `starts`), so a `COPY` piece's read past
  a chunk is a slice of one parcel; a tar member's advice counts both from the member (`Partitioning::counted_from`).
- **The piecewise arm is charged its chunk and its decode** on both arms, as an archive entry's one partition was.
- **`CompressionIndex::few_places` is the one rule for a file with few places to read from** ("D19"), naming whose
  doing it is; `internal::index_withdrawing` takes chosen places out of a built index, for a test above `pgdt-io` to read
  through a file that lost exactly those.
- **The default share is 10%** (`CheckpointBudget::DEFAULT`, "D319"). An index records the share it was placed within,
  and one begun at 15% is gone on with at it, unsaid by a run stating none. The five generated dumps lose no place at it
  (`runs/p55.7-default-20261220/places.txt`).
- **koji's tar at 10% loses 17 places of 31,154, each a pallet of two parcels, and its cache is still 9.4% of the
  dump**: the lower default saves next to nothing there, and the rest of the file grew by the format, each parcel start
  stating its offsets beside its check (`runs/p55.8-koji-tar-20261220-1232/`). Rows through those pallets are the
  archive's own. That cache is the one P50 reads
  ([`../design/roadmap-P50-archive-speed-inbox.md`](../design/roadmap-P50-archive-speed-inbox.md)).

## What the phase's price reads

- **No compressed read is slower than the phase's parent** (`807b824b`): `gzip-first-pass`, `frame-first-pass`,
  `gzip-resident`'s new indexed leg and `zstd-resident` at five reps, against an A/A separating none
  (`runs/p55.9-compressed-reads-20261220-1811/`). Four cells are faster: the 2% share at four and twenty-four readers,
  where the parent held whole pallets, and the `long` frame's first pass, fresh and resumed, about 9% in wall and user
  CPU, **unattributed** — a count of the two builds over that parse would say whether it is fewer instructions.
- **The `long` frame's two indexed cells are uncompared**: the parent refuses them at the figure's allowance, its slot a
  whole pallet, so `--tree-alone` names them. Across sittings (`runs/measure-20261216T225521` at `eb68c45c`,
  `runs/measure-20261219T190058`, 55.9's indexed sitting) wall and total CPU fall, user CPU at three readers about 3% up,
  unconfirmed. A slower cell would change no design.
- **The `INSERT` parse is slower by one to two percent of user CPU, accepted and unattributed**, no repair owed
  ([`history/2026-12-20.md`](history/2026-12-20.md), "55.6.1 reviewed: the slowdown is real and accepted"): it runs the parent's instructions to about one in 100,000 in
  more cycles, every function aligned in both. A bisect under the same reading would name the commit, at about 80 pairs
  a step (`runs/p55.6.1-fresh-copies-20261220-0123/`). The plain file's typed provider query, leaning in one sitting,
  is accepted on the same terms.
- **A repeat query's cost at every share is the parcels its reads decode**, from a pallet's start to the row's parcel
  (`cache-written`; `runs/p55.6-readings/places.txt`).

## What is unread

- **Two runs at once are read for their time alone**, over a local zstd file: nothing reads their resident against
  their bills, nor a run of a small budget reading by parcels beside a large one, which may hold a parcel and decoder
  past its own budget (the spec's price).
- **Two runs reading piecewise still leave each other's pallet**, the source keeping one live decode (`KD35`).
- **A plan streamed twice at once is one run** (`ReplayPlan::run`), billed once as its ledger is; no front end does it.
- **A fetched read cancelled while its decode runs is in hand until the decode ends**, so a reader reading again
  meanwhile holds two, and another reader's standing decoder is dropped for it. No test holds it.
- **Every sitting was local.** A read landing inside a fetched pallet fetches each parcel before it, one request each,
  and a read behind on the fetched piecewise arm begins its pallet again; no figure prices the requests. Nothing reads
  a binding share over gzip or lz4, whose windows fall under every share a figure states, nor either piecewise arm's
  resident at one.
- **An `INSERT` run's piece reads by chunks from its start**, so its first read may cross a parcel's end, put together
  in the chunk it is billed; a chunk stated longer than a parcel does the same in a `COPY` piece.
- **lz4's last block of each parcel goes through the engine's own buffer**, a copy of at most a block a parcel, unpriced.
- **A held batch over a pallet of several parcels pins more than `RetainedUnit::Partition` bills** (`KD23`), and
  `Parcels` is a term per parcel beside the index, billed by nothing (`KD26`).
- **Within 2%, four readers hold more than the default share's cell**, with the decoders capped at one a reader and no
  first read crossing a parcel; part of it is unattributed. **`zstd-resident` over-bills two cells at twenty-four
  readers over `control_zst`**, whose candidates are [`../design/measurements.md`](../design/measurements.md), "What a
  zstd or lz4 scan holds against its charge".
- **`gzip-resident`'s and `parallel-scan-throughput`'s sections stand in the old words**, until each figure's next
  published sitting (`M406`).

## What guards it

- **Each leaf crate decodes every multi-parcel pallet a parcel at a time against the pallet whole** (`by_parcel`,
  behind lz4's and zstd's `check_pallets` and in gzip's `pallet/tests.rs`), a changed byte refused at its parcel.
- **`a_local_pieces_first_read_ends_where_its_parcel_does`, the fetched arm's beside it, and
  `no_read_a_worker_makes_past_a_chunk_crosses_a_parcels_end`**, each failing on a first read as long as the largest
  parcel.
- **`parcels/standing/tests.rs` counts decoders at the codec**, not at the list; `source/runs/tests.rs` holds the sums,
  the arm and the trims; `pgdt-query`'s `tests/reading_runs.rs` that a pass and a scan are each one run however they
  end, and that planning registers none.
- **`a_plans_question_is_answered_under_its_own_terms_and_moves_no_pool`** and
  **`a_replay_reads_each_block_through_its_own_source`** hold that planning moves nothing.
- **`the_piecewise_arm_is_charged_its_chunk_and_its_decode`** holds that charge equal at every share.
- **`zstd-resident` refuses a sitting whose binding share leaves nothing out** (`binding_problem`), one whose binding
  cells are billed other than the default's at their count (`share_problems`), and a `long` cell not billed by parcel
  (`long_parcels_problem`); `gzip-resident`'s indexed leg is checked by `strict_cell_problems`.

## Negative results

- **Dropping first a decoder further into its pallet than its owner** saves nothing over the least recently used
  (`runs/p55.4.1-decoders/count-behind.txt`).
- **Counting decoders by the reads announced alone** decoded about twenty times the parcels again under two scans at
  once, and 55.4.1's count of reads seen at once past it up to three of 129 under one; a run's registration replaced
  both ("D324").
- **Three reps do not read a peak that turns on which decoders meet**: the `long` frame's three-reader cell sat well
  inside its bill in one sitting and past it in a hand run (`runs/p55.6-readings/long.txt`).
- **A redirection's target is no word `contained.mounts` reads**: a container writing a file only a redirection names
  wants its directory mounted by name.

## A copy of a binary has a speed of its own

Read by hand over the `INSERT` parse at one worker, no figure, the predictions written first
(`runs/p55.6.1-copies-20261219-2306/`, `README.txt`, `summary.txt`, `why.txt`).

- **Copies of one file range from 44.8G to 48.8G cycles**, 29 of them, 25 within 2% of their median, one 8% over it; a
  copy's own runs agree within 1.2%. The slowest against another copy of the same file, run as a sitting runs them, is
  slower in five pairs of five, by a median 7.5% in wall.
- **Its extra cycles are instruction fetches that miss L1 and hit L2**, the whole of the gap; why one copy's pages do it
  and another's do not is unattributed.
- **A remade copy is laid out afresh**, sharing at most 1 in 100 of its pages' frames with an earlier copy's
  (`runs/p55.6.1-fresh-copies-20261220-0123/pfn.py`), so a copy a run varies what one copy a sitting holds fixed:
  the harness makes one for every timed run (`M408`).
