# P42.1 — Directory and tar fixtures, and the formats' invariants: notes

What the next slices inherit. The formats are
[`../design/postgres-invariants.md`](../design/postgres-invariants.md), I115 to
I121; what each flag set is, `scripts/generate_fixtures.py`'s `Archive`.

## What is there to test against

- `fixtures/<major>/<schema>/directory.dir/` and `tar.tar` for every schema at
  every major, `timescaledb`'s at its pins; `edge_cases`' `directory-uncompressed`,
  `directory-lz4` and `directory-zstd` (both from 16), `directory-inserts` and
  `tar-inserts`. The twin is the schema's `default.sql`, and `inserts.sql` for the two
  named for it. `<flag-set>.list` is `pg_restore --list --verbose`'s beside each.
- `pgdt-fixtures`' `all_archives` and `archive_fixture` are the custom ones,
  `all_directories` and `directory_fixture` the directories, `all_tars` and `tar_fixture` the tars.
- `scripts/directory_archive.py <path> [--entries]` prints a directory's or a tar's
  header, entries and files, and finds a file as `pg_restore` does.
- `runs/p42.1/pg_restore_probe.sh` and its log are the run I118, I120 and I121 condense.

## What the spec does not say

- **v17's `pg_restore` fails over an extracted tar's large objects as v18's does** (I117),
  and reads it once the listing is also under the name its entry states.
- **A tar somebody made with GNU tar's `--format=posix` is one `pg_restore` refuses**, its
  first member a pax header (I120), so 42.6's refusal by name meets one whose files are
  all in order. `./toc.dat` as the first member's name is refused too.
- **`pg_restore` asks for neither `restore.sql` nor the closing zeros** (I120): a tar cut
  between the last member and its end restores whole. Such a tar reaches the walk over
  its objects that the spec gives one not ending in zeros, with nothing missing to find.
- **`pg_restore` is no oracle for a tar cut inside a member**: it never returns (I120). Run
  it under `timeout`.
- **A compressed file cut on a row's end and compressed again is as silent as an
  uncompressed one** (I121), so the `\.` is what says a file of rows is whole under every
  method.
- **From v14 a symbolic link is refused and v13 follows it**, both refusals being a minor
  release's (I118).

## What no fixture holds

- An empty large object, or more than one object to an entry from v17.
- A member of 8 GiB or more, or an archive v19 wrote.
- A directory written under `--jobs`.

## Regenerating

The archives alone can be taken for `types`, `statistics`, `inheritance` and
`emitters`, the three together (`--flag-set custom --flag-set directory --flag-set
tar`): an entry's dump ID and OIDs are its load's, and `test_i115_…` compares the
three. `edge_cases`, `objects`, `partitions` and `timescaledb` regenerate whole, each
in a run of its own but `partitions`, whose OIDs decide which partition holds a row
and follow from what the container loaded before: alone at 13, and after `objects`
from 14 (`generate_fixtures.py`'s own doc), which moves no `*.answers.tsv`. Another
order can leave `shuffle_z` no row at some major, failing `REFUSED_FIELDS`' tests.
`PERSISTED_INDEX`'s digest is then re-pinned, and not `CACHE_FORMAT_VERSION`, and the
`crates/pgdt/tests/archive.rs` snapshots stating an archive's creation time
accepted.
