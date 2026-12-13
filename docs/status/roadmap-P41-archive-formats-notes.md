# P41 — Archive formats: the shared model, and `--format=custom`: notes

What P42 and P50 inherit, and what the phase tried and found wanting. The decisions are
[`../design/decisions.md`](../design/decisions.md), D298 to D307; the format is
[`../design/postgres-invariants.md`](../design/postgres-invariants.md), I106 to I114; what
is owed to speed is [P50's inbox](../design/roadmap-P50-archive-speed-inbox.md).

## What an archive is tested against

- **Each schema's `custom.dump` has a plain twin off the same load**, `default.sql`, or for
  `-inserts`, `-data-only` and `-schema-only` the set of that name. `edge_cases` alone carries
  the variants. The `.list` beside each is `pg_restore --list --verbose`'s.
  `pgdt_fixtures::all_archives` pairs the three.
- **A `--create` dump is the twin for collations**: an archive always states its database's
  (D301), a `default.sql` never does, so the two announce different divergences.
- **Two writers make of every schema what `edge_cases`' fixtures alone hold**:
  `recompressed_archive` writes a gzip archive again uncompressed, under lz4 or under zstd, its
  chunks re-cut, down to a few bytes each, and `unplaced_archive` unsets its places as a pipe does.
- **No fixture holds** a `SECURITY LABEL`, no server here having a provider; an archive v19
  wrote, its chunks read in its source alone; an empty large object, whose zstd frame states a
  size (I112); or a compressed entry wide enough to split, which P50's tests are to generate.
- **`edge_cases`, `objects`, `partitions` and `timescaledb` regenerate whole**: `now()` and OIDs
  reach their rows, so a set taken alone is refused against a twin of another load
  (`twin_problems`). Which partition holds a row follows from what the container loaded before
  it, so `--schema partitions` alone is the run to repeat. A regeneration re-pins
  `PERSISTED_INDEX`'s digest and not `CACHE_FORMAT_VERSION`.
- `scripts/custom_archive.py <file> [--entries]` prints an archive's header, entries and chunks,
  holding the file in memory, so it is not for koji's.

## What P42 should know

- **`toc.dat` of a directory states a tar's format**, so that its files can be put in one: the
  byte the directory format has is never written, and the refusal names both.
- **`EntryName::place` is the entry's place in the table of contents, never its dump ID**, which
  that order does not follow. It orders positions and indexes the entries, so a dump ID there
  orders lines wrongly before anything fails.
- **A block's span is its data block on disk**, framing included, where its `address` counts in
  plaintext. Anything taking a span for a block's extent, as a plain dump's is, is wrong in an
  archive.
- **`dump_metadata_from_spans` over an archive's spans answers wrongly**: no `\connect` names its
  database, and its first data span follows every post-data statement. The metadata is folded at
  the open and kept; `DumpIndex::archive` is how anything asks whose a map is.
- **`DumpIndex::blocks` yields read blocks alone, `listed` both.** A reader choosing the first
  answers for unread blocks as though they were absent, so it must say how many it left.
- **Each ask of `block_source` is a source of its own**: a query's read for the map, its replay
  and each back-fill walk an entry once each.
- **A `PassContext`'s archive is stale once a pass has placed an entry**: a read of a map's blocks
  takes the index's own anew.
- **A plain dump writes each `ACL` after every other entry** and a run of large objects as one
  span, so a twin's objects are compared as counts and its `BLOBS` left out.
- **One section of the manual is the archive's own**, `dump-inspection.md`'s
  "`--format=custom` archives"; P42 widens it, and its table of refusals names what P42 and P50
  lift.

## What it costs a plain dump

Two slices touched a path run a row or a chunk, and each was priced against its parent; the
others run a statement, a block or a plan. **Four rises resolved and were accepted** (D108):

- **The position type**: `RowBatcher::push` under `pgdt sql -c` and the typed `query` over
  `arrays`, one instruction longer in its hottest loop from unchanged source, so codegen
  (`runs/count-pair-41.2-rework-20261212/log`, `runs/callgrind-41.2-20261212/`).
- **The block's own source**: the metadata level over `insert_held`, where a held statement is
  drawn for a line at a time and a draw now tests for an entry; and the back-fill at `--jobs 1`
  over `insert_run`, codegen again (`runs/count-pair-41.3-rework-20261213/log`,
  `runs/callgrind-41.3-20261213/`).
- **Comparing positions on every stand and draw was refused**: the ledger asks which readers to
  park only where something passes the room, the plainer form being a rise over `insert_held`
  (`runs/count-pair-41.2-20261212.log`).

An archive's own speed and peak are unmeasured: an uncompressed entry's reader holds 64 KiB of
framed bytes billed by no term, and a compressed entry's charge is arithmetic.

## The koji check

- **pgdt reads koji's archive as it reads its plain dump**: a gzip `-Fc` archive of the local
  replica, parsed by `9ed72b8f`'s reader, gives every table the plain dump holds data for, 74 of
  them and 19,575,829,920 rows, the same row count, columns and types, the counts being also those
  `psql` printed restoring the plain dump. No field's value was compared
  (`runs/koji-custom-20261213-1530/`, `full/compare.txt` and `FAILURE.md`).
- **The archive lists one table more, `public.sessions`**, empty: the plain dump creates it with
  no `COPY`, and so the replica's holds nothing. `compare.py` exits 1 for it, and will over any
  archive of this replica.
- **The archive is kept for P50**,
  `/mnt/ssd/fedora/scratch/pgdump_query/koji-custom/koji-2026-07-23.custom.dump`: no other in
  hand is large enough to split.
