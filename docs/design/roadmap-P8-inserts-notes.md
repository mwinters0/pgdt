# P8 notes — `--inserts` and `--column-inserts` rows

What the phase leaves the next one, and what it tried and refused. The spec is
[`roadmap-P8-inserts.md`](roadmap-P8-inserts.md); the mechanisms' decisions are
[`decisions.md`](decisions.md), D172–D202, each crate's part
[`concepts.md`](concepts.md). The per-slice notes went at the wrap, and git
holds them at `19263674`; the one fact for P46 went to its inbox. The phase
owned no `(b)` entry at its wrap: `KD207`, which its last sitting found, is
P47's.

## What the next phase inherits

### P47

- **The attribution is `8.23`'s profile** (below, "What `8.23` found").
- **`8.20`'s sitting is `runs/measure-20261201T062831/`**, launched from
  `runs/parallel-scan-throughput-p8.20-20261201-0618/`; `M327`'s, the first
  `margin_judgment` states, `runs/measure-20261201T202707/`.
- **The ceiling an unstated `--jobs` probes to is the container's CPUs**, cut
  to what the budget seats: no measurement container states `--cpus`, so every
  plain unstated row probed up to this machine's 24 threads.
- **The SATA SSD's run may gain past four**: its probe read eight and sixteen
  gaining under the margin over four, and no stated cold row reads past four
  there (`PARALLEL_COLD_JOBS`).
- **A dump of one shape climbs once**: `control` holds `COPY` blocks and
  `insert_run` one run, so no column prices the second climb a dump mixing both
  pays, nor a later block entered at the width carried. No span longer than
  four is rendered (`PROBE_SPANS`), so whether a longer window narrows the
  HDD's noise is unread.
- **`tests/climb.rs` reads wall clock**: each width's rate is a read delay set
  by the readers the source sees, and the delays dwarf a read's own work. It
  passed twelve concurrent runs; a host adding a millisecond to each read would
  move the step to two toward the margin.

### Whoever regenerates the fixtures

- **TimescaleDB 2.28.3 writes no `INSERT` dump** (`INSERT_PINS`): any `SELECT`
  from its compressed hypertable's root fails ("chunk … has no dimension
  slices"), and `pg_dump --inserts` reads rows through one.
- **Two tables are answered otherwise by the server, not the load**
  (`ANSWERED_OTHERWISE`, each run held to its own count, failing once it equals
  the reference's): 2.21.4's `hypercore` chunk at 15, which `ONLY` answers with
  every row decompressed beside its batches (TS5), and 2.31.0's hypertable root
  at 18, planned empty under `ONLY` from 2.28 (TS8). `pgdt` owes neither a
  finding (D134).
- **The hash-on-enum routing is the load's**, following the enum's OIDs, so
  which majors' plain sets hold `partitions`' `shuffle_z` refusal, and the value
  each error names, move with a regeneration.
- **A v13 server refuses `DEFAULT` for a generated column in a multi-row
  `VALUES` list** (I99), so 13's `rows-per-insert` restore holds none of
  `partitions`' `derived`; the `COPY` differential holds there and the answers
  do not.
- **`--load-via-partition-root` with `--inserts` is reached only where
  `pg_dump` forces it** (`partitions`' hash-on-enum tables); no set passes both
  flags, and `inheritance`'s partitions of partitions are not dumped through
  their root under `--inserts`.
- **A flag set's name does not say a fixture holds a run**:
  `emitters/dumpall-data-only` and `objects/omit` write `INSERT` runs at every
  major, which `pgdt_fixtures::holds_inserts` misses; read the map instead.
- **No fixture holds** a `\v`, a row past twice its tuple, an unread or `\v`
  statement past its run's first line, a value a run's column refuses, a cut
  line inside a literal, or an `information_schema` domain column: each is held
  by a hand-written run in its test, never by the fixture sweeps.

### The seams round

- **`internal` still carries items nothing outside `pgdt-dump` names**:
  `Passes`, `LineMapping` and `GivenUp`.

## What the readings were held to

Each criterion was written before its sitting (`.claude/skills/evidence/SKILL.md`,
"Before planning a slice whose deliverable is a reading"); the figure the
sittings fold into is `measurements.md`, "What a second scan worker buys, and
where the plain path stops".

### What would falsify what `8.15` expects

`8.17`'s cold `INSERT` `parse` columns, read against:

- **On the HDD a split loses** if the two- or four-worker cell's range sits
  wholly above the one-worker cell's, the one-worker cell expected near its
  `dd` floor. One worker reads at the floor, two overlap it, and four's range
  sits wholly above it: **a split at four loses on the HDD, and one at two
  buys nothing.**
- **On the SATA SSD the regime test predicts** one worker at about half the
  floor's rate and four at the floor, four well short of it, where the warm
  column at four reads past it, being scattered reads costing the device its
  sequential rate. One worker reads at half; four read short of the floor,
  their range wholly above it, and two keep far less of the overlap one
  worker gets. Whether the device or the readers lose it is not separated:
  the floor is one sequential reader's.
- **The warm column past four** was predicted to move off its flat rows once
  the pool seats eight readers, flat again putting the stop on the
  unattributed half of `8.16`'s count. **It moved**: eight workers' range sits
  wholly below four's, so the stop at four was the pool's.

### What would falsify what `8.15.2` expects

`8.15.1`'s window table, read against:

- **The rate probe cannot decide a column** if, at every span the table reads,
  its later-over-earlier p90 at a fixed width is not below the smallest gain
  a doubling buys there in the same sitting. **No column is refuted on its
  own noise**: every column that gains — warm `COPY` from one to two, warm
  `INSERT`, and the run cold on the NVMe and the SATA SSD — reads its widest
  p90, at any width and span, below its smallest doubling gain. On the HDD no
  doubling gains, so the question there is a margin clearing its noise.
- **A drift along a pass reads as a widening's gain** where a span's p10 and
  p90 sit unevenly about one. **The upper tail is the wider** where the noise
  is widest, on the HDD and warm `COPY` at four workers, so the margin clears
  the p90 as read, not a band symmetric about one.
- **The window is bounded by the windows a block holds**: at twenty-four
  workers a 3 GiB block holds enough steady windows for three spans of four,
  so a step narrower inside one block fits there and a step either way at
  every narrower width.
- **A device-bound column should read wider noise cold than warm.** It does
  on the HDD and on the NVMe at two workers, not on the SATA SSD, whose
  `COPY` column is the steadiest of any; and the widest of every column is
  warm `COPY` at four workers, whose windows wander in level within a pass,
  unattributed. So neither the warm nor the cold columns alone set the
  margin: the widest as read does (D202).

### What `8.23` found

A profile of `pgdt parse` over the warm `control` input as
`parallel-scan-throughput`'s plain `parse` leg runs it, at `--jobs 1`, `2`, `4`
and stating none, each in `perf record -k mono --sample-cpu` of user cycles,
taken at `ac82d522`, and the same runs inside `taskset -c 0-2,12-14`, the CPUs
sharing one of the machine's four L3 caches: `runs/p8.23-placement/`,
`placement.py` joining each sample to its probe window and `summary.txt`
holding every number. A profile is read for proportions; none of it is a figure.

- **A slow window is the scan's first pass over its chunks**: its user cycles a
  byte, nearly all the line search (`memchr`), run about four times their
  settled cost while every other frame's stay put. Nothing in the dispatch, the
  fold or the probe changes between a slow window and a fast one.
- **It happens while the pass's threads span several L3 domains**: at a pass's
  opening at every width — a stated `--jobs 2` opens with a stretch of windows
  at one worker's rate — and after a width change, which moves the reads and
  scans onto blocking threads elsewhere. The stretch runs to dozens of windows,
  past a span, so skipping a width's first windows does not hide it.
- **Confined to one L3's CPUs, none of it appears**: `--jobs 2` opens at its
  rate, width-one windows read at the serial scanner's rate, and a parse stating
  no `--jobs` climbs to four and scans the file in under half its unconfined
  time. `--jobs 1` reads alike either way.
- **The reading thread is not seen**: the copy into a chunk is kernel time,
  unsampled under `perf_event_paranoid` 2, and `perf`'s context-switch and
  migration events carry no samples without kernel sampling. That a chunk is
  scanned outside the L3 its read wrote it into is the account the intervention
  supports, not a placement observed read by read.

### What `8.23` refutes

- **`KD207`'s first term**, a pass at one reading its windows slower than the
  serial scanner for the fold the serial scanner does not pay: confined, the
  same windows, fold and all, read at the serial rate.
- **The width change as the cause of two's slow first span**: a stated two,
  which never changes width, opens slow too.

## Negative results

### Reading a statement

- **`standard_conforming_strings = off` writes no `E''`** (I50): a backslash is
  doubled inside a plain literal. No generated set reaches an `INSERT` under
  `off`, D71 refusing the cross product of a setting with a flag.
- **A non-decimal integer (`0x1F`, PG16) is refused**, not read: it needs a
  conversion no decoder makes. `U&''` under `off` is refused as the server
  refuses it.
- **A bare number as spelled is not its value**: only a float's `-0` changes in
  the generated sets, restored as `0`, so a float column's distinct count
  cannot be held across an `INSERT` dump and its `COPY` dump where a column
  holds both zeros.
- **An `oid` column needs its own class**: the constant's digits are decimal
  where an `oid` field's leading zero is octal from v16 (`KD84`), and no cast
  takes a `numeric` constant. A `reg*` column reads the OID's digits, never a
  name; `pg_dump` quotes a `reg*` value, so only `bare_number`'s tests hold it.
- **A run's statement is not held whole**: under `--rows-per-insert` it holds as
  many tuples as asked, up to the statement bound, so the reader is fed lines
  and holds a tuple, the spec's unit, never a statement.
- **The grammar's state cannot stand in for the parenthesis count**: a refused
  statement still ends at psql's `;`.
- **psql's `BEGIN ATOMIC` tracking is not modelled** (`KD187`), and the scanner
  is not psql alone: an unterminated statement's open parentheses would hold
  every later `;`, so it ends a statement where the map's fallbacks do (D172).
- **A `WITH … INSERT` opens no run** (`KD188`), so `refused.sql`'s `with_query`
  reads short of its restore.
- **A line's start needs no backslash state**: a backslash ending a line inside
  an escape literal escapes its LF, so the next line starts inside the literal.
- **A `DEFAULT` in a no-DDL statement naming its columns still refuses**: the
  list says which columns it states. An identity is not recorded, so a
  `GENERATED ALWAYS` identity's value with no `OVERRIDING SYSTEM VALUE` is read
  where the server refuses it (`KD186`).
- **An `X''` digit `bit_in` refuses is a refused field, not a construct**: the
  server's lexer takes any content between the quotes and `bit_in` refuses it.
  A bit-string constant in a column whose casts are unread refuses its row as
  our shortfall. `bytea`'s escape input refuses a raw tab `byteain` reads (D55).

### The run in the map

- **The pass cannot found a run's columns from the events**: under
  `--rows-per-insert` the first tuple is on a later line than the run's start,
  and with no DDL or a hand-written order they are known only there, so the
  scanner founds them and a recorder opens at the first written row.
- **Nothing persisted held `standard_conforming_strings` before D176**: no span
  records a `SET`. A run read under `on` in an `off` dump has each backslash
  twice.
- **"Any `--` line after a blank ends the entry" was not enough** for a run of
  no rows: the I2 marker follows the entry's blank line. Under `--disable-triggers
  --inserts` an empty table is unlisted, I31's `ALTER TABLE` being a statement
  (part of `KD1`).
- **A run's own `-- load via partition root` marker is consumed by its entry**:
  unconsumed, a hash-on-enum partition's marker passed to the next table's run.
- **A hand-written run naming the root's columns in the root's order is warned
  of too**; recording whether a run named its columns is refused (D178). A run
  of no rows is not warned of.
- **The map builder cannot count a pending comment's lines for the prepass's
  stop**: a final line no LF ends overcounts by one, so the prepass reads the
  bytes back. The `Line` event carries no number, one more `u64` breaking
  `scan.rs`'s size assert on `Event`.
- **A tuple's `(` to its LF alone under-states what a read holds** where the
  line opening it begins earlier — the header under `--inserts`, the `\t` under
  `--rows-per-insert` — so the longest hold takes the line where it is longer.
- **A resume's prefix check cannot take an empty prefix**: it matched every line
  opening with a space.

### Values, refusals and a run's record

- **Decoding a refused field cannot refuse it**: `boolin` reads `1` as `true`, so
  a refused field reaches the observer as refused, never as its column's type.
- **A tuple cannot carry its statement's end**: a `;` on a line of its own
  closes a statement whose last tuple went out before, so the end is an event of
  its own.
- **A run's reader cannot stop at the first refused field**: a `\v` may sit in a
  later tuple of its statement. A strict check and the gatherer can disagree on
  a value; in a run the value is lost from its group whichever refused it.
- **The gatherer is not freed at a run's refusal**: under `Default` its
  gathering is the check, so a short run gathers statistics it then drops.
- **A back-fill reads a run to the source's end, not its recorded end**: a
  tuple appended to its last statement reads as the old run cut there. A run
  keeping nothing is re-read by every back-fill tracking it (`KD193`).

### Reading a run

- **A written row may outgrow its tuple** — a bare `1e300` written as 301
  digits — so a span cap does not imply `OFFSET_CUT_BYTES` for it; every form
  that grows is held to the premise in each offset-bounded type by a test.
- **A plain run of a table no DDL declares names `column<N>`**, so its
  differential compares columns alone; a run written through a root in another
  column order states other statistics than its `COPY` dump.
- **A run's header and data offsets are one byte**: a start at or before the
  data is the run's start. A tuple's end is not the next one's start, so a
  piece ends at the next tuple's start, checked as it is handed out.
- **A segment end and a resume token at a line of several tuples** (`KD194`,
  `KD195`, struck): `pg_dump` writes neither shape, each `--rows-per-insert`
  tuple on its own line.

### Memory

- **A `Vec` reserved at twice the tuple was not taken**: it would end the
  doubling, not what mimalloc keeps under its purge delay (D165).
- **A query's term is not the unit at its factor plus twice the unit**: a nested
  column's builders reserve off the escaped field, up to twice the unit (D154,
  D187).
- **The larger of line and excess was not carved** (D188): a held `X''` field of
  unit `U` needs `U` and its row of `4U` where the larger carves `3U`.
- **A tuple is stopped at whether or not its draw would wait**: the scanner is
  synchronous and the draw a future. A carry's bytes from the `(` are dropped and
  read again, on forms `pg_dump` never writes.
- **A reader's term is not in the per-worker budget**, which a source's pools
  would spend on buffers, nor carved for every reader: the line's reader holds
  its own inside the line's charge. A chunk's lines' rows are not summed:
  `Run::read` drops a line's rows as it reads the next.
- **A park credits more than a plain pool frees while fewer than `POOL_DEPTH`
  read** (`KD203`).
- **A park racing an announcement can seat one reader stale**, the counts read
  without a lock: a wait or a kept buffer, never a hang.

### The split

- **A `ChunkedScanner` started at an exact entry with an empty carry never
  ends**: the held bytes must be the carry's unit before the first absorb.
- **A piece holding its last read while it reads the next deadlocks a window
  wider than its source's buffers** (`KD172`, struck by `M328`).
- **A refuted piece is read again after the window drains**, not as it lands
  (D157, D199). A run of no statement is not offered: offered, a TimescaleDB
  catalog-cache entry with no DDL became a block of no columns.
- **Every fixture refutation is a `\t(` line holding its statement's first
  tuple**, the header pending; a guess from the line before was not taken.
- **A run's piece observer is never told `reads_statements`**: its columns
  ignore refusals already, so it copies the run's reader's answer.
- **A wait is the pool's, not a reader's**: a plain source takes its slot on a
  blocking-pool thread no reader owns. The introspection build does not scale
  as the shipped build does from two workers to four, unattributed.

### The probe

- **The narrower step is not held to the margin**: held, a block entered at a
  width kept by passing through walks down a step a block. Narrowing is tried
  only where a block kept no wider step; a window cut short by the file's end is
  not steady.
- **A half step down is absorbing after a pass-through** (on 1:100, 2:118, 4:140
  under four, two stands for the pass), which the ladder replaced (D201).
- **The status lines are the mapping pass's**, in `pgdt-mapping`, not `pgdt`'s
  `parallel.rs` (D64); their fields are the dump's shapes, `copy_width` and
  `insert_width`, not the probe's targets.

### Count pairs accepted

Each under D108, its table the tail of `runs/count-pair-p8.<M>-<date>/log` and
its placements in `callgrind/` beside it.

- **`8.7.1`**: three run rows rise 0.3–1.2%, the piece's checks on the serial
  path, owed to and landed as `M325`; six `COPY` rows rise ten instructions a
  line in `Scanner::next_event`, its frame grown with the run's piece checks,
  winnable only by moving the run's line out of it.
- **`8.7.2`**: the run rows' one instruction a run line in `next_event`, a
  register copy the piece branch moved.
- **`8.7.5`**: `insert_held`'s 1.070%, `read_drawn`'s future one await deeper,
  66 instructions a `next_chunk_folding` call, about 93 a chunk elsewhere;
  `next_event`'s 4 a line or tuple, a codegen reshuffle under fat LTO;
  `map_forward`'s loop paying for the `RunStart` arm's frame.
- **`8.6.3`**: four rises placed and accepted beside its falls.
