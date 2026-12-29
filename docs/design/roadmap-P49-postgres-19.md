# P49 — PostgreSQL 19

**Specified and sliced**, grilled with the maintainer 2026-12-28. Its checklist is
[`STATUS.md`](../status/STATUS.md)'s, "P49 progress".

## What it does, and why

**19 joins the supported majors**: the fixtures and the oracles taken at it, every invariant read at it, its new types
and dump forms covered, `MajorFloor::NEWEST` moved, closing `KD223`. A dump from a 19 server is read today knowing
nothing of that major. What 19 changes is small ("Facts"), so most of the phase is showing that, and the one change to
how a value is read is `oid8`'s.

## How this phase runs

**On branch `he`, beside P51 on `main`**, from `50832ad8`, rebased once when the work here is done. The merge back, the
phase's wrap and any sitting are `cid`'s, no figure being sat here before P57. Two phases are `Current` at once, P51's
mechanisms being `pgdt-io`'s and the mapping pass's and P49's the fixtures, the record and the codec. *Rejected:* a
rebase at each slice, which is the coordination this is meant to spare.

- **A new register entry waits in [`roadmap-P49-postgres-19-merge.md`](roadmap-P49-postgres-19-merge.md)** under a
  heading `TBD<n>`, one sequence for every register, naming the register it is for. A code comment or a doc cites it
  there. The merge moves each to its register, allocates its number and replaces its `TBD<n>` everywhere. An entry that
  exists is edited where it stands. *Rejected:* a `TBD` entry in its register, whose check reads a number alone and
  would count the entry's text as its neighbour's.
- **Slices are 49.1 on**, their checklist `STATUS.md`'s, `P49` being allocated already.
- **History is written in commits holding nothing else**, so the merge may take, trim or skip them. Nothing outside
  `docs/status/history/` cites an entry written here, or skipping one would leave a citation unresolved.
- **The work here ends** when every slice is ticked and the one rebase passes `mise run check` whole. The cache format
  version is then the next above `main`'s, if P51 raised it too. `he` is pushed and `cid`'s agent told, with the merge
  doc and the commits holding only history. `cid` allocates the numbers, repoints, wraps, ticks the README and says
  whether a sitting is owed.

## Facts

- **No input function 19 shares with 18 reads a field otherwise.** Each `*_in` pgdt ports was compared by body: what
  moved is allocation macros, error plumbing and SIMD paths ending in the old scalar loop. The comparison oracle agrees:
  18 to 19 has no additive, exempt or non-additive difference in either half.
- **`pg_dump` 19 writes the fixture schemas as 18 does**, but for times, OIDs and WAL positions, and these:
  - **`--binary-upgrade` writes a `COPY pg_catalog.pg_shdepend` block**, rows or none, whose table no
    `CREATE TABLE` in the file declares, and `pg_catalog.pg_largeobject_metadata`'s beside it from a server
    before 16. It no longer writes a large object's definition or ACL in that mode.
  - **`EXTENDED STATISTICS DATA`** is a new TOC `Type:`, a `pg_restore_extended_stats` call, under `--statistics`.
    I16 calls the vocabulary closed.
  - `CREATE PUBLICATION … EXCEPT (TABLE ONLY …)` and `ALL SEQUENCES`, `CREATE SUBSCRIPTION … SERVER`, a foreign-data
    wrapper's `CONNECTION`, an aggregate's `SUPPORT`, and `NULL` for an empty list setting. No reader consumes one.
- **`standard_conforming_strings` is always on at 19**, server and `pg_dump`. The server refuses to set it `off`, so the
  `emitters` schema's `standard-conforming-strings-off` set cannot run there, and a flag set can state a least major
  and no greatest. A dump an older `pg_dump` wrote with it `off` does not restore on 19 as written.
- **Two types are new**: `regdatabase`, one more `reg*` (I98), and `oid8`, an unsigned 64-bit integer whose input is
  `strtou64` at base 0 and whose output is decimal. The ADBC driver gives both as `arrow.opaque`, so the floor (D38)
  asks nothing. Asked, 19.0 reads `'010'::oid8` as 8, `'0x1F'` as 31, `'-1'` as 18446744073709551615, and refuses `'08'`.
  `smallint`, `integer` and `bigint` cast to `oid8` implicitly and `oid` by assignment. `OrderKey::Int` is an `i64`, which
  `oid8` passes; `xid8` has the same range and is held as text.
- **The archive format is 1.16 still.** I98 on were read at 19.0 already; none of I1 to I97 names it.
- **No `timescaledb-ha` image serves 19**, so no TimescaleDB fixture can be taken there.
- **The Rust tests list their majors by hand**: `pgdt-fixtures`' `VERSIONS` and `COMPRESS_METHOD_VERSIONS`, and a few
  lists of their own. With 19 in the fixture tree and not in them, a sweep fails on a lookup, not on a reading.
- **With 19 in those lists the whole Rust suite reads its fixtures with no product code changed** but
  `MajorFloor::NEWEST`: 3,064 of 3,076 pass. What fails is a test's own statement: two that 19 is no supported major;
  two counts over every major (`every_archive_s_map_lists_what_pg_restore_does`,
  `an_escape_output_dump_reads_and_filters_as_its_hex_twin`); two pins hashed over the fixtures, which are pinned again
  under the same `CACHE_FORMAT_VERSION`, no existing dump's cache moving; three on `partitions/inserts`' `shuffle`, whose
  rows hashed to other partitions under that load's enum OIDs, so `refused.rs` does not hold at 19 as it stands; two that
  expect every table declared, where `pg_shdepend` is not. The twelfth, the harness's own tests,
  reads as git history missing from the throwaway worktree it ran in, which 49.1 confirms in a whole checkout.

## Settled

- **`oid8` is `UInt64`**, filtered, ordered and given statistics as `oid` is, its text alone determining the value
  (D37). *Rejected:* text, as `xid8` is held. `xid8` stays text in this phase, 13 to 15 reading any field of one (I79).
- **TimescaleDB on 19 is not this phase's.** 19 is supported for PostgreSQL alone and the compatibility matrix says
  TimescaleDB is untested there; its pin is an out-of-band item, admitted by `cid` when an image serves it.
- **`oid8` is read as 19's `oid8in` reads it**, in a field and a filter: decimal, octal after a leading `0`, hex after
  `0x`, a negative wrapped, blanks around it; `08` is refused. Telling a refused text from an unread one computes the
  value, so reading it is free, and no two majors read one otherwise. `0b101` is reported unread, the server's C library
  deciding it. Plain decimal, all `pg_dump` writes, keeps a direct path. The manual says so beside `oid`, whose filter
  refuses `-1`. *Rejected:* decimal alone.
- **A catalog table's rows under `--binary-upgrade` are read as any table's no `CREATE TABLE` declares**, listed and
  every column text, `pg_catalog.pg_shdepend`'s and `pg_largeobject_metadata`'s, held by a fixture and with no case of
  their own. *Rejected:* the rows hidden, leaving bytes unaccounted for; the catalog's column types built in, a list to
  keep at every major.
- **A dump stating `standard_conforming_strings` `off` is read as it states, at every floor, 19 included** (D282): the
  file says what its literals mean. The manual's "Where PostgreSQL majors differ" says 19 does not restore one as
  written. *Rejected:* its `INSERT` rows refused under a floor of 19.
- **`oid8`'s cost to every other type is priced here by `--count-pair`** (D108), an instruction count and no sitting,
  at 49.5 and 49.6: a rise it resolves is reworked before the slice lands. Where the tool does not run on this machine
  the slice says so, and the count is `cid`'s with the wrap.

## Where it lives

No concept and no module is added ([`concepts.md`](concepts.md)): each part of `oid8` goes beside `oid`'s, in the crate
the layering already gives it.

- **`pgdt-codec`**: the type's Arrow type and comparison, its reader and what its input refuses, its key, its classes
  for a bare number and a bit string; `regdatabase` joins the other `reg*` names there.
- **`pgdt-query`**: its batch builder, its rendering, and `MajorFloor`.
- **`pgdt-mapping`** and **`pgdt-model`**: its bounds, its sum, and what a cache persists of them.
- **`datafusion-pgdump`**: its key and its statistics as DataFusion's scalars.
- **`pgdt-fixtures` and the scripts**: the majors a test sweeps, the generator's pins, and a flag set's greatest major.

## What is checked

- **The whole suite over `fixtures/19`**, and the comparison, value, floor and emitter registers at it.
- **19.0's own answers for `oid8` and `regdatabase`**, in the comparison and value oracles, `oid8` past `i64::MAX`
  among them.
- **Each of I1 to I97 names 19.0 under "Verified against"**, its own re-verification run there, or is amended.
- **No figure is taken here**; whether one is owed is `cid`'s to say.

## Slices

The matrix first, the walks citing its fixtures; `oid8` last, the only slices changing how a value is read. *Rejected:*
the walk first, many entries being read against fixtures 19 has none of.

1. **19 joins the matrix**: `fixtures/19` and its oracles, a flag set's greatest major, the tests' lists, counts and
   pins, `MajorFloor::NEWEST`, and every message and manual line naming 13 to 18 as the supported majors. The whole
   suite green.
2. **19's new forms in fixtures**: `regdatabase`, read where the other `reg*` types are, `EXTENDED STATISTICS DATA`
   (I16 amended), the publication, subscription, wrapper and aggregate clauses, and `--binary-upgrade` over large
   objects.
3. **The walk over what `pg_dump` writes**, among I1 to I97, the escapes of `COPY` text (I15) with them, and the
   compatibility matrix, TimescaleDB's row included.
4. **The walk over what the server reads and compares**, the rest of I1 to I97 and the register of majors'
   differences ([`postgres-major-differences.md`](postgres-major-differences.md)), and the manual's "Where PostgreSQL
   majors differ".
5. **`oid8` read as `UInt64`**, filtered and ordered under both semantics, and the manual's section beside `oid`.
6. **`oid8`'s statistics**: bounds, pruning and sums, the cache format version raised; `KD223` struck.
