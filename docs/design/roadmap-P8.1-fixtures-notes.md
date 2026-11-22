# P8.1 — Fixtures and the register: notes

Slice 8.1 of [`roadmap-P8-inserts.md`](roadmap-P8-inserts.md). No crate code
and no format change.

## What the next slices inherit

- **Every generated schema runs the four `INSERT` sets**, `inserts`,
  `column-inserts`, `rows-per-insert` (`--rows-per-insert=2`) and
  `on-conflict-do-nothing`, named once as `generate_fixtures.INSERT_FLAG_SETS`
  and spliced into each schema's sets, so `fixtures/<major>/<schema>/<set>.sql`
  is the same name everywhere and a set's `default.sql` is its `COPY`
  reference — of another load for `objects`, `partitions` and
  `timescaledb`, whose sets were regenerated alone
  ([8.2's notes](roadmap-P8.2-tuple-reader-notes.md), "What remains: `8.2.1`"). `partitions`, `inheritance` and `timescaledb` carry each set's
  answers beside it (D130). They nearly treble `fixtures/`, `statistics`'
  sets most of it, each holding its long value.
- **`pgdt_fixtures::INSERT_FLAG_SETS` names the sets for the tests**, and
  `holds_inserts` says a path is one. Two tests of what a `COPY` block holds
  pass them by until a run is read: `pgtype.rs`'s bit-string test and
  `value_oracle.rs`'s flag-set list. `cache.rs`'s persisted-index digest is
  re-pinned over the larger tree, `CACHE_FORMAT_VERSION` unchanged: no dump
  saves other bytes.
- **TimescaleDB runs them at every pin but 2.28.3's** (`INSERT_PINS`): there
  any `SELECT` from the compressed hypertable's root fails ("chunk ... has no
  dimension slices"), and `pg_dump` reads an `INSERT` dump's rows through
  one, so it exits non-zero and writes no dump. Its `COPY` dump is unaffected.
- **A plain `--inserts` run written through a partition root lists the
  partition's values in the partition's column order**, naming the root
  (`dumpTableData_insert`: `targettab` for the name, `tbinfo`'s attributes
  for the values). Where the two orders differ a restore reads them in the
  root's: `partitions`' `shuffle_z` is refused in every `inserts`,
  `rows-per-insert` and `on-conflict-do-nothing` answers file at 13–18, the
  rows refused differing by major with the hash routing. `column-inserts`
  names the columns and restores. 8.3 reads such a run in the root's order
  ([`roadmap-P8-inserts.md`](roadmap-P8-inserts.md), "Which columns a run
  has").
- **A v13 server refuses `DEFAULT` for a generated column in a multi-row
  `VALUES` list** ("cannot insert into column"), so 13's `rows-per-insert`
  restore holds none of `partitions`' `derived`, whose every column is
  generated; 14 and later hold its two rows. The `COPY` differential holds
  there and the answers do not.
- **`partitions`' `derived` and `hollow` are the generated zero-column
  shapes**: `DEFAULT VALUES` under `--column-inserts` and under every set
  respectively, `(DEFAULT, DEFAULT)` for `derived` under the plain sets.
- **The hand-written fixtures are `crates/pgdt-fixtures/inserts/`**, each
  PostgreSQL 18.6 `pg_dump` output, edited by hand where its header says, and
  each beside `<name>.copy.sql`, that server's `COPY` dump of a restore of
  it: the reference 8.2 holds a transcoded row to. `ceiling.sql` holds the
  forms between floor and ceiling and comments inside and after a statement;
  `refused.sql` one table per construct past the ceiling, each opening with
  it and going on with a readable statement, and `readable` holding none;
  `standard-conforming-strings-off.sql`, `data-only.sql` (the `column<N>`
  case) and `column-inserts-generated.sql` (`DEFAULT VALUES` for a table
  whose every column is generated). Each was restored and read back equal to
  its source database. Nothing names them yet: 8.2 adds their accessor to
  `pgdt_fixtures`.
- **`COPY` writes a table with no column to copy as `COPY t  FROM stdin;`**,
  two spaces and no list, a row an empty line
  (`column-inserts-generated.copy.sql`) — the reference an
  all-generated table's `DEFAULT VALUES` run is held to.
- **The emitter register's literal half already held every
  `dumpTableData_insert` literal**, reached at every major. What it could not
  say is that an `INSERT` spelled a value: `B''`, a quoted `NaN`, `DEFAULT`
  and the rest are under `MIN_RUN` or words a `COPY` dump holds too. Six
  value forms (`VALUE_FORMS`) now name them, by `types/inserts` and
  `edge_cases/inserts`.
- **The statement bound is I96**: `MaxAllocSize − 6` bytes from v14,
  `MaxAllocSize − 2` at 13, the statement from its first token through its
  `;`, lines joined by `\n`.

## Negative results

- **`standard_conforming_strings = off` writes no `E''`** (I50): a backslash
  is doubled inside a plain literal. The spec said otherwise and is
  corrected. The fixture's one `E''` is a hand edit, a form between floor and
  ceiling. No generated set reaches an `INSERT` under `off`, D71 refusing the
  cross product of a setting with a flag, so the register has no row for it.
- **The spec's `load-via-partition-root` with `--inserts` is reached only
  where `pg_dump` forces it** (`partitions`' hash-on-enum tables); no set
  passes both flags. `inheritance`'s partitions of partitions are not dumped
  through their root under `--inserts`.
