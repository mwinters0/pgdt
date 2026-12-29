#!/usr/bin/env python3
"""Generate pg_dump fixture files across PostgreSQL versions and flag combos.

Backs docs/design/decisions.md ("D69") and the
tested/untested matrix in docs/design/pg-dump-compatibility.md. Spins up a
throwaway, memory-limited Postgres container per version (never a host-run
process, per this repo's CPU-heavy-machine / glibc-arena caution), loads one
fixture schema at a time, runs pg_dump across each schema's own flag matrix, and
writes the output under fixtures/<major-version>/<schema>/<flag-set>.sql
(`.sql.gz`, `.sql.lz4` or `.sql.zst` for a set that compresses).

Every schema is also dumped in each archive format, `--format=custom` as
`custom.dump`, `--format=directory` as the directory `directory.dir` and
`--format=tar` as `tar.tar`, and `edge_cases` in the containers' variants besides
([`Archive`]), each with what `pg_restore --list --verbose` says it holds beside
it as `<flag-set>.list`. Each names the plain set holding the same dump, its **twin**, and is refused unless every
table's statement and data in it are in that file byte for byte
(`twin_problems`), but the entry a cut archive ends inside. So a set regenerated alone is held to a twin an earlier run
committed, and is refused where the load's clock or its OIDs reach the data
(`edge_cases`, `objects`, `partitions`, `timescaledb`): those are regenerated
whole, every set of a schema being of one load there. Elsewhere a schema's
archives are regenerated together, their entries being compared with one another's. Which partition of `partitions`' hash-partitioned
tables holds a row follows the enum's OIDs, so what the container loaded before it, and `REFUSED_FIELDS` (`pgdt-fixtures`) needs
`shuffle_z` given one at every major. The runs to repeat: 13's `--schema partitions`
alone, every later major's `--schema objects --schema partitions`.

It also generates the **comparison oracle** -- what the server itself answers
for a table of typed comparisons, written under
fixtures/<major-version>/oracle/ (docs/design/decisions.md, "D71"). That pass lives here rather than in its own script because it runs
against the `types` schema's own database, so it must see the same DDL, in the
same container, as fixtures/<major-version>/types/*.sql. The case table and the
SQL are scripts/comparison_oracle.py.

An oracle pass ends by re-checking two things, and fails on either. The
cross-major differences (scripts/oracle_differences.py) against
fixtures/oracle-differences.tsv: a regenerated answer that changed something
has to be filed rather than noticed later. And the register-to-oracle
reconciliation (scripts/oracle_register.py), which is where a case added for a
type fixture_schema_types.sql does not declare surfaces -- the moment it is
generated, rather than as a column of `E42704` nobody reads.

A second pass in the same database takes the **value oracle** -- the server's
own reading of every typed value of the `types` schema, not in its output
spelling, written to fixtures/<major-version>/oracle/values.tsv
(scripts/value_oracle.py, which also holds the reconciliation the pass ends
with: every typed arm read at every major).

A third pass takes the **ADBC floor oracle** -- what the Arrow ADBC PostgreSQL
driver returns for every declarable `pg_catalog` type, written under
fixtures/<major-version>/adbc/ (docs/design/decisions.md, "D38"). Its sweep and file format are scripts/adbc_floor.py, and the pass
ends by running the floor-to-mapping reconciliation (scripts/floor_mapping.py)
for the same reason an oracle pass runs the other two: a driver release that
answers a type differently has to be met with a stance or a mapping at the
moment it is taken, not found later. Unlike the
comparison oracle it needs no fixture DDL -- it is a pg_catalog question -- but
it does need the container reachable *from the host*, because the driver is a
pip wheel in this script's own `uv` environment rather than something installed
into a `postgres:` image. That is what HOST_PORT is for.

Each plain flag set of the schemas a table is read with its descendants in
(`ANSWERED_SCHEMAS`, and `timescaledb`) is restored into a fresh database and
the server's **answers** over it committed beside the dump, as
`<flag-set>.answers.tsv` (`write_answers`; docs/design/decisions.md, "D130").
`--answers-only` takes them again over the committed dumps, dumping nothing, so
each answer is still its own dump's bytes restored by the server that dumped
them; the oracles and the floor run as usual unless skipped.

`--flag-set` narrows a run to the named flag sets of the schemas `--schema`
names (`run_flag_sets`), so one flag set is regenerated, or answered again,
with every sibling's dump and answers left as committed: a full regeneration
re-dumps, and what drifts run to run -- a chunk's `creation_time`, an OID --
would move every one of them.

The `timescaledb` schema runs on its own servers, one `timescale/timescaledb-ha`
pin per release it is read at, on five of the routine majors (`TIMESCALEDB_PINS`), each dumped by that major's routine
`pg_dump` over the host's loopback (docs/design/timescaledb-invariants.md).

Every container runs on the runtime `PGDT_CONTAINER` names
(`container_runtime.py`), which must run without asking for a password.
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path

import adbc_floor
import floor_mapping
import comparison_oracle
import container_runtime
import custom_archive
import directory_archive
import oracle_differences
import oracle_register
import value_oracle

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
FIXTURES_DIR = REPO_ROOT / "fixtures"

RUNTIME = container_runtime.container()

# The fixture container's port, published on the loopback interface so the ADBC
# floor sweep can reach it from the host (adbc_floor.py: the driver is a wheel,
# not something to install into a `postgres:` image). Versions run one at a
# time, so one port serves all of them. 5432 and 5433 are taken by unrelated
# long-lived containers on this machine (CLAUDE.local.md), which is why this is
# neither.
HOST_PORT = 55432

# Routine version set: the latest minor release of every PostgreSQL major
# from 13 to 19, 13 the oldest this project reads, each an exact
# minor on `-trixie` (docs/design/decisions.md, "D69"). This dict is the one
# place the pins are stated: a floating tag drifts to whatever minor it
# resolves to that day, and the unsuffixed `postgres:16` has already moved
# Debian suites once. A minor that ships is a regeneration, its pin updated
# here and named in the commit message.
#
# `meta.tsv` records the platform triple and the default collation's version,
# and `oracle_differences.py` guards both across majors, so a version left on
# a different base is a reported fault rather than five hundred silent
# differences.
ROUTINE_VERSIONS = {
    "13": "docker.io/library/postgres:13.23-trixie",
    "14": "docker.io/library/postgres:14.25-trixie",
    "15": "docker.io/library/postgres:15.20-trixie",
    "16": "docker.io/library/postgres:16.16-trixie",
    "17": "docker.io/library/postgres:17.12-trixie",
    "18": "docker.io/library/postgres:18.7-trixie",
    "19": "docker.io/library/postgres:19.0-trixie",
}

DB_NAME = "pgdt_fixture"
DB_USER = "postgres"

# A second database, loaded for the `edge_cases` schema only, so that its
# `dumpall` flag set produces a file in which *two* `\connect` segments carry
# `COPY` blocks -- the only shape that exercises I1's recurring
# metadata boundary. By I30 this name sorts
# between DB_NAME and `postgres`, so the segment order is fixed by naming
# rather than observed. See scripts/fixture_schema_edge_cases_tenant.sql for
# why its tables look the way they do.
TENANT_DB_NAME = "pgdt_tenant"
TENANT_SCHEMA = "edge_cases"

# fixture_schema_objects.sql's non-default tablespace, the fixture for I18's
# `Tablespace:` suffix, needs a directory that exists and is owned by the
# container's postgres OS user *before* its `CREATE TABLESPACE` statement
# runs -- see prepare_tablespace_dir.
TABLESPACE_DIR = "/var/lib/postgresql/fixture_tablespace"

# Each schema exercises one concern, which its `fixture_schema_<name>.sql`
# header names, and gets the flag sets that concern needs: a set beyond
# `default` says beside it what it is for.
#
# A [`Dumpall`] runs `pg_dumpall` over the whole cluster instead of `pg_dump`
# over the schema's database, with its own flags -- see dump_flag_set.
#
# A flag-set value is normally a plain flags list (or a `Dumpall`, above). It
# can also be a [`Majors`], a flag set run only at the majors it names:
# `--statistics` (TOC_PREFIX_STATS, I18) is PG18+ only.
#
# A third shape is a **session-setting variant**, [`Setting`]: a plain `pg_dump`
# run while the schema's database carries one setting `pg_dump` does not pin
# (I4), set by `ALTER DATABASE ... SET` as a real server's would be. One
# variant per setting, never a cross product (docs/design/decisions.md, "D71").
# Not `lc_monetary`, `money` staying text (`KD13`), nor `client_encoding`, an
# `Unsupported` row of `pg-dump-compatibility.md`. The value oracle's readings
# are server-side, so every variant is held to the same `values.tsv`.
#
# A fourth is an **archive**, [`Archive`]: the dump a plain set of the schema
# holds, written in one of the archive formats.


@dataclass(frozen=True)
class Setting:
    """A flag set that is a setting rather than a flag: `name = value` on the
    database for the length of one plain dump, reset after it."""

    name: str
    value: str


@dataclass(frozen=True)
class Dumpall:
    """A flag set that is a `pg_dumpall` run over the cluster, with these
    flags besides [`PG_DUMPALL_ARGS`]."""

    flags: tuple[str, ...] = ()


#: Each archive format, and the suffix a flag set's output is written under in
#: it. A `.dir` is a directory.
ARCHIVE_SUFFIXES = {"custom": ".dump", "directory": ".dir", "tar": ".tar"}


@dataclass(frozen=True)
class Archive:
    """A flag set written in an archive `format`, as [`ARCHIVE_SUFFIXES`] names
    it.

    `twin` is the schema's plain flag set holding the same dump, and `flags`
    what the run passes besides the format: the twin's, and the container's
    own. `piped` writes a custom one to a pipe, which `pg_dump` cannot seek in,
    so that its table of contents says no entry's offset; `cut` then ends it
    inside an entry (`custom_archive.cut_inside_an_entry`), as an interrupted
    `pg_dump` leaves a file. Cut here rather than by an interrupt, which would
    land where a race put it.
    """

    twin: str
    flags: tuple[str, ...] = ()
    format: str = "custom"
    piped: bool = False
    cut: bool = False

    def argv(self) -> list[str]:
        return [f"--format={self.format}", *self.flags]


FlagSet = list[str] | Dumpall | Setting | Archive


@dataclass(frozen=True)
class Majors:
    """A flag set run only at some majors: not before `first` nor after
    `last`, whichever is stated, as an option or a setting has a first major
    or a last one."""

    flags: FlagSet
    first: str | None = None
    last: str | None = None

    def at(self, major: str) -> bool:
        return (self.first is None or int(major) >= int(self.first)) and (
            self.last is None or int(major) <= int(self.last)
        )


# The `INSERT` shapes `pg_dump` writes a table's data in, run by every schema
# a `COPY` dump of which is the reference its runs read against: one row a
# statement, its columns named, two rows a statement (and a last statement
# short of two), and the conflict suffix
# (docs/design/decisions.md, "D210"). No set they write holds a `\v`, a row
# past twice its tuple, an unread or `\v` statement past its run's first line,
# a cut line inside a literal, or an `information_schema` domain column: each is
# a hand-written run in its test. Of a value its column refuses they hold
# `REFUSED_FIELDS`' alone.
INSERT_FLAG_SETS: dict[str, list[str]] = {
    "inserts": ["--inserts"],
    "column-inserts": ["--column-inserts"],
    "rows-per-insert": ["--rows-per-insert=2"],
    "on-conflict-do-nothing": ["--inserts", "--on-conflict-do-nothing"],
}

# The archives every schema is dumped as beside its plain sets, a custom one and
# a directory gzip at `pg_dump`'s default level and a tar, which takes no
# compression. The containers' variants are `edge_cases`' alone: what they vary
# is the container, not what the schema puts in it. What a person does to an
# archive afterwards is done to a copy by the test reading it.
ARCHIVE_FLAG_SETS: dict[str, Archive] = {
    "custom": Archive("default"),
    "directory": Archive("default", format="directory"),
    "tar": Archive("default", format="tar"),
}
CONTAINER_FLAG_SETS: dict[str, Archive | Majors] = {
    "custom-uncompressed": Archive("default", ("--compress=0",)),
    "custom-lz4": Majors(Archive("default", ("--compress=lz4",)), first="16"),
    "custom-zstd": Majors(Archive("default", ("--compress=zstd",)), first="16"),
    "custom-pipe": Archive("default", piped=True),
    "custom-cut": Archive("default", piped=True, cut=True),
    "custom-inserts": Archive("inserts", ("--inserts",)),
    "custom-data-only": Archive("data-only", ("--data-only",)),
    "custom-schema-only": Archive("schema-only", ("--schema-only",)),
    "directory-uncompressed": Archive("default", ("--compress=0",), "directory"),
    "directory-lz4": Majors(Archive("default", ("--compress=lz4",), "directory"), first="16"),
    "directory-zstd": Majors(Archive("default", ("--compress=zstd",), "directory"), first="16"),
    "directory-inserts": Archive("inserts", ("--inserts",), "directory"),
    "tar-inserts": Archive("inserts", ("--inserts",), "tar"),
}

SCHEMAS: dict[str, dict[str, FlagSet | Majors]] = {
    "edge_cases": {
        "default": [],
        **ARCHIVE_FLAG_SETS,
        **CONTAINER_FLAG_SETS,
        "data-only": ["--data-only"],
        "schema-only": ["--schema-only"],
        "no-owner": ["--no-owner", "--no-privileges"],
        "clean-if-exists": ["--clean", "--if-exists"],
        **INSERT_FLAG_SETS,
        "binary-upgrade": ["--binary-upgrade"],
        "create": ["--create"],
        "no-comments": ["--no-comments", "--no-security-labels"],
        "dumpall": Dumpall(),
        # The one `--data-only` shape that wraps each block in trigger toggles.
        "disable-triggers": ["--data-only", "--disable-triggers"],
        # The plain dump compressed whole, one gzip member at every major,
        # written as `compress.sql.gz` (`output_suffix`): what the gzip
        # source reads.
        "compress": ["--compress=6"],
        # The same as one lz4 frame, `compress-lz4.sql.lz4`: what the lz4
        # source reads, a method `pg_dump` takes from 16.
        "compress-lz4": Majors(["--compress=lz4"], first="16"),
        # And as one zstd frame, at the default level and in long mode, whose
        # window is the widest `pg_dump` declares: `compress-zstd.sql.zst`
        # and `compress-zstd-long.sql.zst`.
        "compress-zstd": Majors(["--compress=zstd"], first="16"),
        "compress-zstd-long": Majors(["--compress=zstd:long"], first="16"),
    },
    "types": {
        "default": [],
        **ARCHIVE_FLAG_SETS,
        "data-only": ["--data-only"],
        "binary-upgrade": ["--binary-upgrade"],
        "quote-all-identifiers": ["--quote-all-identifiers"],
        "extra-float-digits-0": ["--extra-float-digits=0"],
        "bytea-output-escape": Setting("bytea_output", "escape"),
        "timezone-monrovia": Setting("TimeZone", "Africa/Monrovia"),
        **INSERT_FLAG_SETS,
    },
    # `--verbose` is the one way to widen the TOC comment block past three
    # lines: `_printTocEntry()` writes `-- TOC entry ... (class ... OID ...)`
    # and `-- Dependencies: ...` above the `Name:` line only under it.
    "objects": {
        "default": [],
        **ARCHIVE_FLAG_SETS,
        "verbose": ["--verbose"],
        "stats": Majors(["--statistics"], first="18"),
        # The foreign table's rows, which no other flag set dumps.
        "include-foreign-data": ["--include-foreign-data=objects_files"],
        # Every other `pg_dump` option that moves output bytes, each passed by
        # some set here, since this schema holds an object of every kind an
        # option selects or omits (`emitter_register.py`'s option half). Sets
        # combine options that do not conflict; one a major lacks waits for
        # its minimum.
        "selection-schema": [
            "--schema=objects",
            "--exclude-table=objects.secrets",
            "--exclude-table-data=objects.orders",
            "--blobs",
            "--strict-names",
        ],
        "selection-table": ["--table=objects.widgets", "--table=objects.orders"],
        "omit": [
            "--exclude-schema=public",
            "--no-tablespaces",
            "--no-publications",
            "--no-subscriptions",
            "--no-unlogged-table-data",
            "--no-blobs",
            "--no-acl",
            "--enable-row-security",
            "--disable-dollar-quoting",
            "--use-set-session-authorization",
            "--attribute-inserts",
        ],
        "sections": ["--section=pre-data", "--section=post-data", "--restrict-key=pgdtfixture"],
        "extension": Majors(["--extension=file_fdw", "--no-toast-compression"], first="14"),
        "no-table-access-method": Majors(["--schema=objects", "--no-table-access-method"], first="15"),
        "large-objects": Majors(
            [
                "--schema=objects",
                "--large-objects",
                "--exclude-table-and-children=objects.events",
                "--exclude-table-data-and-children=objects.orders",
            ],
            first="16",
        ),
        "table-and-children": Majors(["--table-and-children=objects.events", "--no-large-objects"], first="16"),
        # The filter file is written by the schema's own script.
        "filter": Majors(["--filter=/tmp/objects_filter.txt", "--exclude-extension=postgres_fdw"], first="17"),
        "no-data": Majors(["--no-data", "--no-policies", "--no-statistics", "--sequence-data"], first="18"),
        "no-schema": Majors(["--no-schema"], first="18"),
        "statistics-only": Majors(["--statistics-only"], first="18"),
        **INSERT_FLAG_SETS,
    },
    # A literal of `pg_dump`'s emitters no other schema reaches
    # (fixture_schema_emitters.sql), and the `pg_dumpall` runs: its globals
    # come from `CLUSTER_SCRIPTS`, and each of its options is passed by some
    # set here.
    "emitters": {
        "default": [],
        **ARCHIVE_FLAG_SETS,
        "binary-upgrade": ["--binary-upgrade"],
        "clean": ["--clean", "--if-exists"],
        "data-only": ["--data-only", "--disable-triggers", "--superuser=postgres"],
        # `_doSetFixedOutputState`'s `escape_string_warning`, and every string
        # literal written as `appendStringLiteralAH` writes one without
        # standard strings (I50). A server from 19 on refuses the setting.
        "standard-conforming-strings-off": Majors(Setting("standard_conforming_strings", "off"), last="18"),
        "dumpall": Dumpall(),
        "dumpall-clean": Dumpall(("--clean", "--if-exists", "--exclude-database=postgres")),
        "dumpall-binary-upgrade": Dumpall(("--binary-upgrade",)),
        "dumpall-data-only": Dumpall(
            (
                "--data-only",
                "--inserts",
                "--column-inserts",
                "--attribute-inserts",
                "--rows-per-insert=2",
                "--on-conflict-do-nothing",
                "--disable-triggers",
                "--superuser=postgres",
                "--extra-float-digits=3",
                "--load-via-partition-root",
            )
        ),
        "dumpall-schema-only": Dumpall(
            (
                "--schema-only",
                "--no-comments",
                "--no-owner",
                "--no-privileges",
                "--no-acl",
                "--no-security-labels",
                "--no-publications",
                "--no-subscriptions",
                "--no-tablespaces",
                "--no-unlogged-table-data",
                "--use-set-session-authorization",
                "--disable-dollar-quoting",
                "--quote-all-identifiers",
                "--restrict-key=pgdtfixture",
            )
        ),
        "dumpall-globals-only": Dumpall(("--globals-only", "--verbose")),
        "dumpall-roles-only": Dumpall(("--roles-only",)),
        "dumpall-tablespaces-only": Dumpall(("--tablespaces-only",)),
        "dumpall-no-toast-compression": Majors(Dumpall(("--schema-only", "--no-toast-compression")), first="14"),
        "dumpall-no-table-access-method": Majors(
            Dumpall(("--schema-only", "--no-table-access-method")), first="15"
        ),
        # The filter file is written by the schema's own script.
        "dumpall-filter": Majors(Dumpall(("--filter=/tmp/emitters_dumpall_filter.txt",)), first="17"),
        "dumpall-no-data": Majors(
            Dumpall(("--no-data", "--no-policies", "--no-statistics", "--sequence-data")), first="18"
        ),
        "dumpall-statistics": Majors(Dumpall(("--no-schema", "--statistics")), first="18"),
        "dumpall-statistics-only": Majors(Dumpall(("--statistics-only",)), first="18"),
        **INSERT_FLAG_SETS,
    },
    # decisions.md's "D48": the one shape where a single `COPY <name>` header
    # owns several blocks (I2). `default` already produces it -- pg_dump
    # forces load-via-partition-root for hash-on-enum partitioning with no
    # flag -- and the explicit flag extends it to the LIST-partitioned
    # table too, so both sets are needed to cover both routes. Under
    # `--inserts` only the forced route is reached: no set passes both flags.
    "partitions": {
        "default": [],
        **ARCHIVE_FLAG_SETS,
        "load-via-partition-root": ["--load-via-partition-root"],
        **INSERT_FLAG_SETS,
    },
    # The column shapes per-row-group statistics are tested against
    # (fixture_schema_statistics.sql). Most flag sets above vary what
    # `pg_dump` writes around a `COPY` block, and this schema's subject is what
    # is inside one; `--load-via-partition-root` is the exception, being what
    # makes one table's rows several blocks, which a table's statistics are
    # combined across (I2).
    "statistics": {
        "default": [],
        **ARCHIVE_FLAG_SETS,
        "load-via-partition-root": ["--load-via-partition-root"],
        **INSERT_FLAG_SETS,
    },
    # A table read with its descendants (fixture_schema_inheritance.sql):
    # inheritance at depth, and partitions of partitions, which
    # `--load-via-partition-root` writes through the top root.
    "inheritance": {
        "default": [],
        **ARCHIVE_FLAG_SETS,
        "load-via-partition-root": ["--load-via-partition-root"],
        **INSERT_FLAG_SETS,
    },
}

# The schemas whose every plain flag set's restore is answered by the server, table
# by table, read through and `ONLY` ([`write_answers`]): what a table read with
# its descendants is checked against (docs/design/decisions.md, "D130").
ANSWERED_SCHEMAS = ("inheritance", "partitions")


@dataclass(frozen=True)
class TimescalePin:
    """One pinned TimescaleDB release: the `timescale/timescaledb-ha` image
    serving it, on the PostgreSQL major it is keyed by, and the scripts loaded
    after `fixture_schema_timescaledb.sql` for the shapes only it has."""

    release: str
    image: str
    scripts: tuple[str, ...] = ()


TIMESCALEDB_SCHEMA = "timescaledb"

# One TimescaleDB release per dump-visible shape (TS3), each the last of its
# shape on a routine major, whose `pg_dump` writes the fixture against the
# pin's server so the dump is the same producer's output as every other. The
# last is the newest release and moves as the routine set does. 2.27 is where
# the first recipe holds with `chunk.dropped` gone, so the catalog read by
# column name meets a missing column; 2.14 and 2.25 change nothing pgdt reads.
# The server is `timescaledb-ha`, TimescaleDB's own Docker image, on Ubuntu
# for its glibc, as TimescaleDB's packages are glibc builds (D69 needs no
# exception); a pin with no `-ha` tag takes TimescaleDB's Debian packages on
# the routine image, and one with neither goes to the maintainer.
TIMESCALEDB_PINS = {
    "13": TimescalePin("2.13.1", "docker.io/timescale/timescaledb-ha:pg13.13-ts2.13.1"),
    "15": TimescalePin(
        "2.21.4",
        "docker.io/timescale/timescaledb-ha:pg15.14-ts2.21.4",
        ("fixture_schema_timescaledb_hypercore.sql",),
    ),
    "16": TimescalePin(
        "2.27.2",
        "docker.io/timescale/timescaledb-ha:pg16.14-ts2.27.2",
        ("fixture_schema_timescaledb_root_rows.sql",),
    ),
    "17": TimescalePin(
        "2.28.3",
        "docker.io/timescale/timescaledb-ha:pg17.10-ts2.28.3",
        ("fixture_schema_timescaledb_root_rows.sql",),
    ),
    "18": TimescalePin(
        "2.31.0",
        "docker.io/timescale/timescaledb-ha:pg18.6-ts2.31.0",
        ("fixture_schema_timescaledb_root_rows.sql",),
    ),
}

# The TimescaleDB flag sets, each with the majors it runs at. Past `default`,
# the two ways a dump leaves chunks out, at the oldest pin and the newest:
# `--schema=public` drops the extension and its catalog with them, and
# excluding the chunks' schema keeps the catalog listing chunks the file lacks;
# and the one dump holding the catalog without the extension, every table
# selected by `--table`, which only the catalog's own blocks reveal. The
# `INSERT` shapes run at every pin but 2.28's, each pin being a catalog shape
# of its own (TS3) whose rows a run then holds: at 2.28.3 any `SELECT` from
# the compressed hypertable's root fails ("chunk ... has no dimension
# slices"), and `pg_dump` reads a table's rows for an `INSERT` by one, so it
# writes no such dump there; `COPY` is unaffected.
INSERT_PINS = tuple(major for major in TIMESCALEDB_PINS if major != "17")
TIMESCALEDB_FLAG_SETS: dict[str, tuple[tuple[str, ...], list[str] | Archive]] = {
    "default": (tuple(TIMESCALEDB_PINS), []),
    **{name: (tuple(TIMESCALEDB_PINS), archive) for name, archive in ARCHIVE_FLAG_SETS.items()},
    **{name: (INSERT_PINS, flags) for name, flags in INSERT_FLAG_SETS.items()},
    "schema-public": (("13", "18"), ["--schema=public"]),
    "exclude-chunks": (("13", "18"), ["--exclude-schema=_timescaledb_internal"]),
    "tables": (
        ("13", "18"),
        [
            "--table=public.*",
            "--table=_timescaledb_internal.*",
            "--table=_timescaledb_catalog.*",
        ],
    ),
}

RESTORED_DB_NAME = "pgdt_restored"


# What every run passes besides its flag set, named so the emitter register
# (scripts/emitter_register.py) counts these options as run too.
PG_DUMP_ARGS = ["-U", DB_USER]
PG_DUMPALL_ARGS = ["-U", DB_USER, "--no-role-passwords"]


def schema_file(schema: str) -> Path:
    return SCRIPT_DIR / f"fixture_schema_{schema}.sql"


_SIDECAR = re.compile(r"^fixture_schema_(?P<schema>[a-z_]+)\.(?P<major>[0-9]+)\.sql$")


def schema_files(schema: str, version: str, directory: Path = SCRIPT_DIR) -> list[Path]:
    """The files loaded for `schema` at `version`, in load order: the base
    file, then each **version sidecar** `fixture_schema_<schema>.<major>.sql`
    whose major is at or below `version`, lowest first.

    A sidecar holds DDL an older major refuses, so the base file loads on
    every major and the sidecar only where it parses
    (docs/design/decisions.md, "D71"). A file named like a sidecar of this
    schema whose middle is not a major is an error, not a file skipped.
    """
    sidecars: list[tuple[int, Path]] = []
    for path in directory.glob(f"fixture_schema_{schema}.*.sql"):
        match = _SIDECAR.match(path.name)
        if match is None or match["schema"] != schema:
            raise ValueError(f"{path.name}: a sidecar is fixture_schema_{schema}.<major>.sql")
        sidecars.append((int(match["major"]), path))
    return [directory / f"fixture_schema_{schema}.sql"] + [
        path for major, path in sorted(sidecars) if major <= int(version)
    ]


@dataclass(frozen=True)
class ClusterScript:
    """Cluster-global objects a schema's `pg_dumpall` runs read: a script run
    in the `postgres` database before the schema loads, the tablespace
    directory it needs, and what [`drop_fixture_db`] removes after."""

    file: str
    tablespace_dir: str
    tablespaces: tuple[str, ...]
    databases: tuple[str, ...]
    roles: tuple[str, ...] = ()

    def files(self, version: str, directory: Path = SCRIPT_DIR) -> list[Path]:
        """The script and its version sidecars at `version`, in load order, as
        [`schema_files`] gives a schema's."""
        return schema_files(self.file.removeprefix("fixture_schema_").removesuffix(".sql"), version, directory)


#: The `emitters` schema's globals: a tablespace with options and a comment,
#: a database whose name `appendPsqlMetaConnect` cannot write bare, and roles
#: granted to one another (fixture_schema_emitters_cluster.sql).
CLUSTER_SCRIPTS: dict[str, ClusterScript] = {
    "emitters": ClusterScript(
        file="fixture_schema_emitters_cluster.sql",
        tablespace_dir="/var/lib/postgresql/emitters_tablespace",
        tablespaces=("emitters_ts",),
        databases=("pgdt-emitters",),
        roles=("emitters_member", "emitters_other", "emitters_grantor"),
    ),
}


def tenant_schema_file() -> Path:
    # Named for the fixture set it belongs to, not as a fixture set of its own:
    # nothing dumps `pgdt_tenant` on its own, it only ever shows up inside
    # `edge_cases/dumpall.sql`.
    return SCRIPT_DIR / f"fixture_schema_{TENANT_SCHEMA}_tenant.sql"


def run(cmd: list[str], **kwargs) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, check=True, **kwargs)


def container_name(version: str) -> str:
    return f"pgdt-fixture-{version}"


def start_container(version: str, image: str, name: str | None = None, memory: str = "512m") -> str:
    name = name or container_name(version)
    stop_container(name)
    run(
        container_runtime.run_argv(RUNTIME)
        + [
            "-d",
            "--name",
            name,
            "--memory",
            memory,
            "-e",
            "MALLOC_ARENA_MAX=2",
            "-e",
            "POSTGRES_HOST_AUTH_METHOD=trust",
            "-p",
            f"127.0.0.1:{HOST_PORT}:5432",
            image,
        ],
        stdout=subprocess.DEVNULL,
    )
    return name


def wait_ready(name: str, timeout: float = 30.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = subprocess.run(
            RUNTIME + ["exec", name, "pg_isready", "-U", DB_USER],
            capture_output=True,
        )
        if result.returncode == 0:
            return
        time.sleep(0.5)
    raise TimeoutError(f"postgres in container {name} did not become ready in {timeout}s")


def wait_final_server(name: str, timeout: float = 120.0) -> None:
    """Wait for the server the image's entrypoint ends on, not the temporary
    one it initializes under: the entrypoint execs `postgres` as process 1
    only once initialization is done, and a connection made before then is
    terminated when the temporary server stops."""
    deadline = time.monotonic() + timeout
    probe = 'test "$(cat /proc/1/comm)" = postgres && pg_isready -q'
    while time.monotonic() < deadline:
        if subprocess.run(RUNTIME + ["exec", name, "sh", "-c", probe], capture_output=True).returncode == 0:
            return
        time.sleep(0.5)
    raise TimeoutError(f"postgres in container {name} did not become ready in {timeout}s")


def prepare_tablespace_dir(name: str, directory: str = TABLESPACE_DIR) -> None:
    # An `exec` defaults to root in the official postgres image (the
    # entrypoint drops to the postgres OS user itself via gosu, but that
    # doesn't apply to a fresh exec) -- root can mkdir here, but CREATE
    # TABLESPACE needs the directory owned by the user postgres itself
    # connects as, so chown it explicitly rather than relying on the
    # container's default exec user.
    run(RUNTIME + ["exec", name, "mkdir", "-p", directory])
    run(RUNTIME + ["exec", name, "chown", "postgres:postgres", directory])


def load_sql(name: str, database: str, sql: str) -> None:
    run(
        RUNTIME
        + ["exec", "-i", name, "psql", "-U", DB_USER, "-d", database, "-v", "ON_ERROR_STOP=1"],
        input=sql,
        text=True,
        stdout=subprocess.DEVNULL,
    )


def create_database(name: str, attempts: int = 10, delay: float = 1.0) -> None:
    # The official postgres image briefly starts a *temporary* instance to
    # run init scripts before restarting for real; pg_isready can succeed
    # against that transient instance. Retry the actual DDL-capable command
    # rather than trusting pg_isready alone.
    last_error: subprocess.CalledProcessError | None = None
    for _ in range(attempts):
        try:
            run(RUNTIME + ["exec", name, "createdb", "-U", DB_USER, DB_NAME], capture_output=True)
            return
        except subprocess.CalledProcessError as exc:
            last_error = exc
            time.sleep(delay)
    assert last_error is not None
    raise last_error


def create_fixture_db(name: str, version: str, schema: str) -> None:
    create_database(name)
    if schema == "objects":
        prepare_tablespace_dir(name)
    if (cluster := CLUSTER_SCRIPTS.get(schema)) is not None:
        prepare_tablespace_dir(name, cluster.tablespace_dir)
        for path in cluster.files(version):
            load_sql(name, "postgres", path.read_text())
    for path in schema_files(schema, version):
        load_sql(name, DB_NAME, path.read_text())
    if schema == TENANT_SCHEMA:
        # A second database in the same cluster, so this schema's `dumpall`
        # flag set has two `COPY`-carrying segments. Gated here rather than in
        # dump_flag_set, which leaves the cluster as it found it.
        run(RUNTIME + ["exec", name, "createdb", "-U", DB_USER, TENANT_DB_NAME], capture_output=True)
        load_sql(name, TENANT_DB_NAME, tenant_schema_file().read_text())


def drop_fixture_db(name: str) -> None:
    # fixture_schema_objects.sql creates a subscription, a role and a
    # tablespace, all of which outlive `dropdb` unless cleared explicitly: a
    # subscription blocks dropping its own database outright, and both a
    # role and a tablespace are cluster-global so they'd otherwise leak into
    # whatever schema runs next in this same container. All three commands
    # are IF EXISTS, so they're safe no-ops for every other schema. The
    # subscription's slot_name = NONE (see that file) is what makes DROP
    # SUBSCRIPTION not need a reachable publisher here; the tablespace drops
    # cleanly once `dropdb` below has removed the only objects using it.
    run(
        RUNTIME
        + ["exec", name, "psql", "-U", DB_USER, "-d", DB_NAME, "-c", "DROP SUBSCRIPTION IF EXISTS objects_sub"],
        capture_output=True,
    )
    run(RUNTIME + ["exec", name, "dropdb", "-U", DB_USER, DB_NAME], capture_output=True)
    # `--if-exists`, so this is a no-op for every schema but TENANT_SCHEMA:
    # a leaked database would appear in a later schema's `pg_dumpall` output.
    run(
        RUNTIME + ["exec", name, "dropdb", "-U", DB_USER, "--if-exists", TENANT_DB_NAME],
        capture_output=True,
    )
    run(
        RUNTIME + ["exec", name, "psql", "-U", DB_USER, "-c", "DROP ROLE IF EXISTS fixture_reader"],
        capture_output=True,
    )
    run(
        RUNTIME + ["exec", name, "psql", "-U", DB_USER, "-c", "DROP TABLESPACE IF EXISTS fixture_ts"],
        capture_output=True,
    )
    for cluster in CLUSTER_SCRIPTS.values():
        for database in cluster.databases:
            run(RUNTIME + ["exec", name, "dropdb", "-U", DB_USER, "--if-exists", database], capture_output=True)
        for tablespace in cluster.tablespaces:
            psql_command(name, "postgres", f"DROP TABLESPACE IF EXISTS {tablespace}")
        for role in cluster.roles:
            psql_command(name, "postgres", f"DROP ROLE IF EXISTS {role}")


def psql_command(name: str, database: str, sql: str) -> None:
    run(RUNTIME + ["exec", name, "psql", "-U", DB_USER, "-d", database, "-c", sql], capture_output=True)


#: Each method a compressing flag set may name, by the name `--compress`
#: takes: the suffix its output is written under and the magic it must open
#: with. A bare level is gzip's.
COMPRESSION_METHODS: dict[str, tuple[str, bytes]] = {
    "gzip": (".sql.gz", b"\x1f\x8b"),
    "lz4": (".sql.lz4", b"\x04\x22\x4d\x18"),
    "zstd": (".sql.zst", b"\x28\xb5\x2f\xfd"),
}


def compression_method(flags: FlagSet) -> str | None:
    """The method a `pg_dump` flag set compresses its plain output whole
    with, or None for one that does not: it passes `-Z`/`--compress`, a bare
    level or `gzip` naming gzip. A level of 0 compresses nothing, and no plain
    set passes one; a method [`COMPRESSION_METHODS`] lacks is refused."""
    if not isinstance(flags, list):
        return None
    for i, flag in enumerate(flags):
        if flag.startswith("-Z"):
            value = flag[2:] or flags[i + 1]
        elif flag.split("=", 1)[0] == "--compress":
            value = flag.split("=", 1)[1] if "=" in flag else flags[i + 1]
        else:
            continue
        method = value.split(":", 1)[0]
        method = "gzip" if method.isdigit() else method
        if method not in COMPRESSION_METHODS:
            raise ValueError(f"{flags}: no fixture is written compressed by {method}")
        return method
    return None


def output_suffix(flags: FlagSet) -> str:
    """The suffix a flag set's output is written under: its method's, `.sql.gz`,
    `.sql.lz4` or `.sql.zst`, for one that compresses ([`compression_method`]), the file being compressed
    rather than text, so that nothing sweeping `*.sql` reads it as a dump; an
    [`Archive`]'s format's, for the same reason; `.sql` otherwise."""
    if isinstance(flags, Archive):
        return ARCHIVE_SUFFIXES[flags.format]
    method = compression_method(flags)
    return COMPRESSION_METHODS[method][0] if method else ".sql"


def listing_path(archive: Path) -> Path:
    """Where what `pg_restore --list` says of an archive is committed: under
    `--verbose`, which lists every entry and its dependencies, where the plain
    listing leaves out the four every archive opens with (I107)."""
    return archive.with_suffix(".list")


def stored_size(path: Path) -> int:
    """What a dump takes on the disk: a directory's files' bytes summed."""
    return sum(p.stat().st_size for p in path.iterdir()) if path.is_dir() else path.stat().st_size


def twin_problems(archive: custom_archive.Archive | directory_archive.FileArchive, twin: bytes) -> list[str]:
    """What of `archive`'s tables its plain twin does not hold: each whole
    `TABLE DATA` entry's `COPY` statement, where it has one, and its data,
    which `pg_dump` writes one after the other in a plain dump. Its rows being
    there byte for byte is what says the two came off one load."""
    return [
        f"entry {entry.dump_id}, {entry.namespace}.{entry.tag}: not in its plain twin"
        for entry, data in archive.tables()
        if (entry.copy or b"") + data not in twin
    ]


# How an archive leaves the container that wrote it: to a file, and then to
# stdout. A file is what `pg_dump` can seek back in to set a custom one's
# offsets, and a directory, which it writes to nothing else, leaves as a tar of
# its files.
_WRITE_FILE = 'pg_dump "$@" --file=/tmp/fixture && cat /tmp/fixture && rm /tmp/fixture'
_WRITE = {
    "custom": _WRITE_FILE,
    "directory": 'pg_dump "$@" --file=/tmp/fixture && tar -C /tmp/fixture -cf - . && rm -r /tmp/fixture',
    "tar": _WRITE_FILE,
}
# The way back, for `pg_restore` to list.
_LIST = {
    "custom": "cat > /tmp/fixture",
    "directory": "mkdir /tmp/fixture && tar -C /tmp/fixture -xf -",
    "tar": "cat > /tmp/fixture",
}


def dump_archive(client: list[str], connection: list[str], flags: Archive, out_path: Path) -> Path:
    """Dump one [`Archive`] and what `pg_restore --list` says of it, checked
    against its plain twin beside it. `client` is the command line a program of
    the routine image's is run under, its stdin open, and `connection` what
    reaches the server."""
    argv = [*connection, *PG_DUMP_ARGS, *flags.argv(), DB_NAME]
    program = ["pg_dump"] if flags.piped else ["sh", "-c", _WRITE[flags.format], "pg_dump"]
    data = run(client + program + argv, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout
    if flags.cut:
        data = custom_archive.cut_inside_an_entry(data)
    archive: custom_archive.Archive | directory_archive.FileArchive
    if flags.format == "custom":
        archive = custom_archive.parse(data)
    elif flags.format == "tar":
        archive = directory_archive.parse_tar(data)
    else:
        archive = directory_archive.parse_directory(directory_archive.unpack(data))
    twin = out_path.with_name(f"{flags.twin}.sql")
    if problems := twin_problems(archive, twin.read_bytes()):
        raise ValueError(
            f"{out_path.relative_to(REPO_ROOT)} and {twin.name} are not off one load: {problems[0]}; "
            "regenerate the schema whole"
        )
    if flags.format == "directory":
        # Its files are named by their entries' dump IDs, which another load moves.
        shutil.rmtree(out_path, ignore_errors=True)
        out_path.mkdir()
        for name, stored in archive.files.items():
            (out_path / name).write_bytes(stored)
    else:
        out_path.write_bytes(data)
    listing = run(
        client
        + ["sh", "-c", f"{_LIST[flags.format]} && pg_restore --list --verbose /tmp/fixture && rm -r /tmp/fixture"],
        input=data,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    ).stdout
    listing_path(out_path).write_bytes(listing)
    return out_path


def dump_flag_set(
    name: str, version: str, schema: str, flag_name: str, flags: FlagSet
) -> Path:
    out_dir = FIXTURES_DIR / version / schema
    out_dir.mkdir(parents=True, exist_ok=True)
    out_path = out_dir / f"{flag_name}{output_suffix(flags)}"
    if isinstance(flags, Archive):
        return dump_archive(RUNTIME + ["exec", "-i", name], [], flags, out_path)
    if method := compression_method(flags):
        cmd = RUNTIME + ["exec", name, "pg_dump", *PG_DUMP_ARGS, *flags, DB_NAME]
        result = run(cmd, stdout=subprocess.PIPE)
        if not result.stdout.startswith(COMPRESSION_METHODS[method][1]):
            raise ValueError(f"{schema}/{flag_name}: {flags} wrote no {method} at {version}")
        out_path.write_bytes(result.stdout)
        return out_path
    if isinstance(flags, Setting):
        # On the database, so the dump's own new session takes it as a
        # server's would hand it over; reset before any other flag set runs.
        psql_command(name, DB_NAME, f"ALTER DATABASE {DB_NAME} SET {flags.name} = '{flags.value}'")
        try:
            cmd = RUNTIME + ["exec", name, "pg_dump", *PG_DUMP_ARGS, DB_NAME]
            result = run(cmd, stdout=subprocess.PIPE)
        finally:
            psql_command(name, DB_NAME, f"ALTER DATABASE {DB_NAME} RESET {flags.name}")
        out_path.write_bytes(result.stdout)
        return out_path
    if isinstance(flags, Dumpall):
        # dumpall: the whole cluster (postgres/template1 plus DB_NAME), not
        # a `pg_dump` invocation against one database -- `--no-role-passwords`
        # keeps the output deterministic (no password hashes to vary run to
        # run). Run before drop_fixture_db so DB_NAME is still loaded.
        cmd = RUNTIME + ["exec", name, "pg_dumpall", *PG_DUMPALL_ARGS, *flags.flags]
    else:
        cmd = RUNTIME + ["exec", name, "pg_dump", *PG_DUMP_ARGS, *flags, DB_NAME]
    # Bytes, not text: a text read translates a raw CR inside a literal, which
    # an `--inserts` dump writes as the value's byte (I90), into a newline.
    result = run(cmd, stdout=subprocess.PIPE)
    out_path.write_bytes(result.stdout)
    return out_path


def stop_container(name: str) -> None:
    """Remove the container and, by `-v`, the anonymous volume its image
    declares for the cluster, which outlives it otherwise."""
    subprocess.run(RUNTIME + ["rm", "-f", "-v", name], capture_output=True)


# The oracle's cases name user-defined types -- the enum, the composites, the
# two user-defined ranges, the domains -- that exist only in this schema, so
# it is the database the oracle is asked in.
ORACLE_SCHEMA = "types"


def write_oracle(name: str, version: str) -> None:
    """Run the comparison oracle's scripts against a loaded ORACLE_SCHEMA
    database and write each one's `COPY ... TO STDOUT` output verbatim.

    One `psql` per file: each script is self-contained (its helpers live in
    `pg_temp`, which dies with the session), and psql is quiet so that the
    only thing on stdout is the COPY stream.
    """
    out_dir = FIXTURES_DIR / version / comparison_oracle.ORACLE_DIRNAME
    out_dir.mkdir(parents=True, exist_ok=True)
    for filename, build in comparison_oracle.SCRIPTS.items():
        result = run(
            RUNTIME
            + [
                "exec",
                "-i",
                name,
                "psql",
                "-U",
                DB_USER,
                "-d",
                DB_NAME,
                "-q",
                "-X",
                "-v",
                "ON_ERROR_STOP=1",
            ],
            input=build(),
            text=True,
            stdout=subprocess.PIPE,
        )
        out_path = out_dir / filename
        out_path.write_text(result.stdout)
        rows = result.stdout.count("\n")
        print(f"  oracle/{filename}: {out_path.relative_to(REPO_ROOT)} ({rows} rows)")


def psql_output(name: str, sql: str, *flags: str) -> str:
    """What a quiet `psql` session over the fixture database prints for
    `sql` on stdin."""
    return run(
        RUNTIME
        + ["exec", "-i", name, "psql", "-U", DB_USER, "-d", DB_NAME, "-q", "-X"]
        + ["-v", "ON_ERROR_STOP=1", *flags],
        input=sql,
        text=True,
        stdout=subprocess.PIPE,
    ).stdout


def write_values(name: str, version: str) -> None:
    """The value oracle over a loaded ORACLE_SCHEMA database: the catalog
    first, which the reading script is built from, then the script."""
    catalog = value_oracle.parse_catalog(psql_output(name, value_oracle.CATALOG_SQL, "-A", "-t"))
    out = psql_output(name, value_oracle.values_script(catalog))
    out_path = value_oracle.values_path(version)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(out)
    print(f"  oracle/{out_path.name}: {out_path.relative_to(REPO_ROOT)} ({out.count(chr(10))} rows)")


def take_floor(version: str) -> None:
    """Take the ADBC floor oracle for one server and write `adbc/floor.tsv`.

    Against the `postgres` database rather than a fixture one: the sweep is a
    `pg_catalog` question and sees nothing any fixture schema loads, so it owes
    no `create_fixture_db`. From the host over the published port, because the
    driver is a wheel in this script's own `uv` environment (adbc_floor.py).
    """
    conn = adbc_floor.connect(f"postgresql://{DB_USER}@127.0.0.1:{HOST_PORT}/postgres")
    try:
        rows = adbc_floor.sweep(conn, version)
    finally:
        conn.close()
    out_path = adbc_floor.write_floor(FIXTURES_DIR, version, rows)
    print(
        f"  adbc/{adbc_floor.FLOOR_FILENAME}: {out_path.relative_to(REPO_ROOT)} "
        f"({len(rows)} rows, driver {adbc_floor.driver_version()})"
    )


def answers_path(version: str, schema: str, flag_name: str) -> Path:
    """Where the server's answers over one flag set's restore are committed:
    beside the dump, as `<flag-set>.answers.tsv`."""
    return FIXTURES_DIR / version / schema / f"{flag_name}.answers.tsv"


# Every table a restore holds but an extension's own, which a dump states as
# its extension's `COPY` blocks rather than as anything a user reads.
ANSWERED_TABLES_SQL = """
SELECT format('%I.%I', n.nspname, c.relname)
FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind IN ('r', 'p')
  AND n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND n.nspname !~ '^pg_'
  AND NOT EXISTS (
      SELECT FROM pg_depend d
      WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'e'
  )
ORDER BY 1
"""

# Every hypertable a TimescaleDB restore's catalog lists, its internal
# compressed and materialization hypertables included.
HYPERTABLES_SQL = """
SELECT format('%I.%I', schema_name, table_name)
FROM _timescaledb_catalog.hypertable
ORDER BY 1
"""

# How each reading reads a table: the settings it runs under, and the
# relation it names. `held` is a hypertable root's own rows as its restore
# holds them, read with TimescaleDB's planner inactive, which reads the root
# with its chunks or `ONLY` as nothing from 2.28
# (docs/design/timescaledb-invariants.md, "TS8").
READINGS = {
    "descendants": ([], "{}"),
    "only": ([], "ONLY {}"),
    "held": (["SET timescaledb.restoring = on"], "ONLY {}"),
}

# A psql line's location prefix, which moves with the dump's length.
_PSQL_PREFIX = re.compile(r"^psql:[^:]*:[0-9]+: ")


def psql_errors(stderr: str) -> list[str]:
    """The `ERROR:` lines of a psql session's stderr, each without the
    location prefix, so a regeneration that moves nothing else moves none."""
    lines = (_PSQL_PREFIX.sub("", line) for line in stderr.splitlines())
    return [line for line in lines if line.startswith("ERROR:")]


# timescaledb: TS8 -- `held` reads a root with the extension's planner inactive.
def answer_lines(query: list[str], relation: str, mode: str) -> list[str]:
    """The server's answer for one table read one way ([`READINGS`]): `rows`
    and its count and a `row` line per row in `COPY` text, in the text's
    order, or the one `error` line the server refused it with. Sorted here
    rather than by the server, which at 2.13 cannot sort a compressed
    hypertable's rows by their text ("could not find pathkey item to sort")."""
    settings, source = READINGS[mode]
    result = subprocess.run(
        query
        + ["-d", RESTORED_DB_NAME, "-v", "ON_ERROR_STOP=1", "-v", "VERBOSITY=terse"]
        + ["-c", "SET TimeZone = 'UTC'"]
        + [arg for setting in settings for arg in ("-c", setting)]
        + ["-c", f"COPY (SELECT t.* FROM {source.format(relation)} AS t) TO STDOUT"],
        capture_output=True,
        text=True,
    )
    key = f"{relation}\t{mode}"
    if result.returncode != 0:
        errors = psql_errors(result.stderr) or [result.stderr.strip()]
        return [f"{key}\terror\t{errors[0]}"]
    rows = sorted(result.stdout.splitlines())
    return [f"{key}\trows\t{len(rows)}"] + [f"{key}\trow\t{row}" for row in rows]


def write_answers(
    query: list[str], restore: list[str], dump: Path, out: Path, timescaledb: bool = False
) -> None:
    """Restore `dump` into a fresh database and write what the server answers
    for every table it then holds, read with its descendants and `ONLY`: the
    reference a table read with its descendants is checked against, short
    being measured against the server the dump restores to
    (docs/design/decisions.md, "D130"). A
    TimescaleDB restore's hypertables are each read `held` too: what its root
    holds itself, which the server's own reads of it leave out (TS8).

    `query` and `restore` are psql command lines reaching the server: the
    restore's is the routine `pg_dump`'s own psql, which reads what it wrote
    (`\\restrict`). A TimescaleDB restore runs between
    `timescaledb_pre_restore()` and `timescaledb_post_restore()`, as its
    documentation states. Errors the restore met open the file as
    `restore-error` lines, not as a failure: they are what the server holds.
    """
    # timescaledb: TS9 -- the restore between the two calls, into the pin it was dumped from.
    run(query + ["-d", "postgres", "-c", f"CREATE DATABASE {RESTORED_DB_NAME}"], capture_output=True)
    try:
        errors: list[str] = []
        if timescaledb:
            run(
                query
                + ["-d", RESTORED_DB_NAME, "-v", "ON_ERROR_STOP=1"]
                + ["-c", "CREATE EXTENSION IF NOT EXISTS timescaledb"]
                + ["-c", "SELECT timescaledb_pre_restore()"],
                capture_output=True,
            )
        restored = subprocess.run(
            restore + ["-d", RESTORED_DB_NAME, "-v", "VERBOSITY=terse"],
            input=dump.read_bytes(),
            capture_output=True,
        )
        errors += psql_errors(restored.stderr.decode())
        if timescaledb:
            post = subprocess.run(
                query
                + ["-d", RESTORED_DB_NAME, "-v", "ON_ERROR_STOP=1", "-v", "VERBOSITY=terse"]
                + ["-c", "SELECT timescaledb_post_restore()"],
                capture_output=True,
                text=True,
            )
            errors += psql_errors(post.stderr)
        tables = run(
            query + ["-d", RESTORED_DB_NAME, "-A", "-t", "-c", ANSWERED_TABLES_SQL],
            capture_output=True,
            text=True,
        ).stdout.split()
        hypertables: list[str] = []
        if timescaledb:
            hypertables = run(
                query + ["-d", RESTORED_DB_NAME, "-A", "-t", "-c", HYPERTABLES_SQL],
                capture_output=True,
                text=True,
            ).stdout.split()
        lines = [f"-\t-\trestore-error\t{error}" for error in errors]
        for relation in tables:
            for mode in ("descendants", "only"):
                lines += answer_lines(query, relation, mode)
            if relation in hypertables:
                lines += answer_lines(query, relation, "held")
    finally:
        run(
            query + ["-d", "postgres", "-c", f"DROP DATABASE IF EXISTS {RESTORED_DB_NAME} WITH (FORCE)"],
            capture_output=True,
        )
    out.write_text("".join(f"{line}\n" for line in lines))
    print(f"  {out.relative_to(REPO_ROOT)} ({len(tables)} tables, {len(errors)} restore errors)")


def generate_timescaledb(
    version: str, pin: TimescalePin, dumps: bool = True, only: frozenset[str] | None = None
) -> None:
    """The TimescaleDB pin at `version`: its server loaded with
    `fixture_schema_timescaledb.sql` and the pin's own scripts, dumped by the
    routine image's `pg_dump` over the host's loopback, and each flag set's
    restore answered by the same server — or, without `dumps`, each committed
    dump's restore answered, nothing loaded or dumped. With `only`, the flag
    sets it names alone."""
    routine = ROUTINE_VERSIONS[version]
    print(f"== {version} timescaledb {pin.release} ({pin.image}) ==")
    name = start_container(version, pin.image, name=f"pgdt-fixture-{TIMESCALEDB_SCHEMA}-{version}", memory="1g")
    client = [*container_runtime.run_argv(RUNTIME), "--rm", "-i", "--network", "host", "--memory", "512m", routine]
    remote = ["-h", "127.0.0.1", "-p", str(HOST_PORT)]
    try:
        wait_final_server(name)
        if dumps:
            create_database(name)
            for path in [schema_file(TIMESCALEDB_SCHEMA)] + [SCRIPT_DIR / script for script in pin.scripts]:
                load_sql(name, DB_NAME, path.read_text())
        out_dir = FIXTURES_DIR / version / TIMESCALEDB_SCHEMA
        out_dir.mkdir(parents=True, exist_ok=True)
        for flag_name, (majors, flags) in TIMESCALEDB_FLAG_SETS.items():
            if version not in majors or (only is not None and flag_name not in only):
                continue
            out_path = out_dir / f"{flag_name}{output_suffix(flags)}"
            if isinstance(flags, Archive):
                if dumps:
                    dump_archive(client, remote, flags, out_path)
                    print(f"  {TIMESCALEDB_SCHEMA}/{flag_name}: {out_path.relative_to(REPO_ROOT)} ({stored_size(out_path)} bytes)")
                continue
            if dumps:
                dump = run(
                    client + ["pg_dump", *remote, *PG_DUMP_ARGS, *flags, DB_NAME],
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                )
                out_path.write_bytes(dump.stdout)
                print(f"  {TIMESCALEDB_SCHEMA}/{flag_name}: {out_path.relative_to(REPO_ROOT)} ({stored_size(out_path)} bytes)")
            write_answers(
                RUNTIME + ["exec", "-i", name, "psql", "-U", DB_USER, "-X", "-q"],
                client + ["psql", *remote, "-U", DB_USER, "-X", "-q"],
                out_path,
                answers_path(version, TIMESCALEDB_SCHEMA, flag_name),
                timescaledb=True,
            )
    finally:
        stop_container(name)


def flag_sets(
    schema: str, version: str, only: frozenset[str] | None = None
) -> list[tuple[str, FlagSet]]:
    """The flag sets `schema` runs at `version`, each by name: every one but
    a [`Majors`] not run there, and with `only`, those it names.
    The archives come last, each being held to its twin as it is written
    ([`dump_archive`])."""
    sets = []
    for flag_name, flag_spec in SCHEMAS[schema].items():
        if only is not None and flag_name not in only:
            continue
        if isinstance(flag_spec, Majors):
            if not flag_spec.at(version):
                continue
            flag_spec = flag_spec.flags
        sets.append((flag_name, flag_spec))
    return sorted(sets, key=lambda named: isinstance(named[1], Archive))


def run_flag_sets(schema: str, version: str, only: frozenset[str] | None = None) -> list[str]:
    """The names of the flag sets `schema` runs at `version` ([`flag_sets`]),
    the `timescaledb` schema's at its pins included."""
    if schema == TIMESCALEDB_SCHEMA:
        return [
            flag_name
            for flag_name, (majors, _) in TIMESCALEDB_FLAG_SETS.items()
            if version in majors and (only is None or flag_name in only)
        ]
    return [flag_name for flag_name, _ in flag_sets(schema, version, only)]


def unrun_flag_sets(names: list[str], schemas: list[str], versions: list[str]) -> list[str]:
    """Each of `names` that no schema of `schemas` runs at any of `versions`:
    a `--flag-set` that would regenerate nothing, refused rather than
    reported done."""
    ran = {name for schema in schemas for version in versions for name in run_flag_sets(schema, version)}
    return [name for name in names if name not in ran]


def generate_for_version(
    version: str,
    image: str,
    schemas: list[str],
    dumps: bool,
    oracle: bool,
    floor: bool,
    values: bool,
    answers_only: bool = False,
    only: frozenset[str] | None = None,
) -> None:
    print(f"== {version} ({image}) ==")
    name = start_container(version, image)
    try:
        wait_ready(name)
        if floor:
            take_floor(version)
        if answers_only:
            psql = RUNTIME + ["exec", "-i", name, "psql", "-U", DB_USER, "-X", "-q"]
            for schema in schemas:
                if schema not in ANSWERED_SCHEMAS:
                    continue
                for flag_name, flags in flag_sets(schema, version, only):
                    if isinstance(flags, Archive):
                        continue
                    out_path = FIXTURES_DIR / version / schema / f"{flag_name}{output_suffix(flags)}"
                    write_answers(psql, psql, out_path, answers_path(version, schema, flag_name))
        elif dumps:
            for schema in schemas:
                if not flag_sets(schema, version, only):
                    continue
                create_fixture_db(name, version, schema)
                for flag_name, flags in flag_sets(schema, version, only):
                    out_path = dump_flag_set(name, version, schema, flag_name, flags)
                    size = stored_size(out_path)
                    print(
                        f"  {schema}/{flag_name}: "
                        f"{out_path.relative_to(REPO_ROOT)} ({size} bytes)"
                    )
                    if schema in ANSWERED_SCHEMAS and not isinstance(flags, Archive):
                        psql = RUNTIME + ["exec", "-i", name, "psql", "-U", DB_USER, "-X", "-q"]
                        write_answers(psql, psql, out_path, answers_path(version, schema, flag_name))
                drop_fixture_db(name)
        if oracle or values:
            create_fixture_db(name, version, ORACLE_SCHEMA)
            try:
                if oracle:
                    write_oracle(name, version)
                if values:
                    write_values(name, version)
            finally:
                drop_fixture_db(name)
    finally:
        stop_container(name)


# Past this, a regeneration is to be handed to a later session rather than run
# inline, so a run that crosses it changes what that session has to plan for.
# The trigger is this print rather than a comment asking someone to notice,
# because a comment is read when the file is edited and this has to fire when
# the run is slow.
HANDOFF_AFTER_SECONDS = 30 * 60


def report_elapsed(seconds: float) -> None:
    """The run's own duration, printed unconditionally, with the hand-off
    warning when it crosses [`HANDOFF_AFTER_SECONDS`]."""
    print(f"\nelapsed: {seconds / 60:.1f} min ({seconds:.0f} s)")
    if seconds > HANDOFF_AFTER_SECONDS:
        print(
            f"this run took longer than {HANDOFF_AFTER_SECONDS // 60} minutes: a "
            "regeneration now has to be handed off to a later session rather "
            "than run inline.",
            file=sys.stderr,
        )


def main() -> int:
    started = time.monotonic()
    try:
        return _run()
    finally:
        report_elapsed(time.monotonic() - started)


def _run() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--version",
        action="append",
        dest="versions",
        choices=sorted(ROUTINE_VERSIONS),
        help="limit to specific major version(s); default: all routine versions",
    )
    parser.add_argument(
        "--schema",
        action="append",
        dest="schemas",
        choices=sorted([*SCHEMAS, TIMESCALEDB_SCHEMA]),
        help="limit to specific fixture schema(s); default: all schemas. "
        f"`{TIMESCALEDB_SCHEMA}` runs at its pins' majors, on their own servers",
    )
    parser.add_argument(
        "--skip-dumps",
        action="store_true",
        help="don't run pg_dump at all; useful with the oracle, which is a "
        "separate pass over the same containers",
    )
    parser.add_argument(
        "--answers-only",
        action="store_true",
        help="dump nothing: restore each committed dump of the schemas a table "
        "is read with its descendants in and take its answers again, so the "
        "dumps stay as they are; the oracles and the floor still run unless "
        "skipped",
    )
    parser.add_argument(
        "--flag-set",
        action="append",
        dest="flag_sets",
        metavar="NAME",
        help="limit to the named flag set(s) of the schemas --schema names, "
        "which it requires: every other dump and its answers stay as "
        "committed; with --answers-only, the named sets' answers alone are "
        "taken again; the oracles and the floor still run unless skipped",
    )
    parser.add_argument(
        "--skip-oracle",
        action="store_true",
        help="don't regenerate fixtures/<version>/oracle/'s comparisons; --skip-values "
        "is its values.tsv's",
    )
    parser.add_argument(
        "--skip-floor",
        action="store_true",
        help="don't regenerate fixtures/<version>/adbc/floor.tsv, the ADBC "
        "floor oracle; it is a third pass over the same containers",
    )
    parser.add_argument(
        "--skip-values",
        action="store_true",
        help="don't regenerate fixtures/<version>/oracle/values.tsv, the value "
        "oracle; a pass of its own over the comparison oracle's database",
    )
    args = parser.parse_args()
    versions = args.versions or sorted(ROUTINE_VERSIONS)
    schemas = args.schemas or sorted([*SCHEMAS, TIMESCALEDB_SCHEMA])
    if args.skip_dumps and args.skip_oracle and args.skip_floor and args.skip_values:
        parser.error(
            "--skip-dumps, --skip-oracle, --skip-floor and --skip-values together "
            "leave nothing to do"
        )
    only = frozenset(args.flag_sets) if args.flag_sets else None
    if only is not None:
        if not args.schemas:
            parser.error("--flag-set names a schema's flag sets, so it needs --schema")
        if args.skip_dumps:
            parser.error("--flag-set selects dumps to take, and --skip-dumps takes none")
        if unrun := unrun_flag_sets(args.flag_sets, schemas, versions):
            parser.error(
                f"no schema named runs flag set(s) {', '.join(unrun)} at the versions selected"
            )

    for version in versions:
        routine = [
            schema for schema in schemas if schema in SCHEMAS and (only is None or flag_sets(schema, version, only))
        ]
        if routine or not (args.skip_oracle and args.skip_floor and args.skip_values):
            generate_for_version(
                version,
                ROUTINE_VERSIONS[version],
                routine,
                dumps=not args.skip_dumps,
                oracle=not args.skip_oracle,
                floor=not args.skip_floor,
                values=not args.skip_values,
                answers_only=args.answers_only,
                only=only,
            )
        dumps = not (args.skip_dumps or args.answers_only)
        timescaledb = TIMESCALEDB_SCHEMA in schemas and version in TIMESCALEDB_PINS
        if timescaledb and only is not None:
            timescaledb = bool(run_flag_sets(TIMESCALEDB_SCHEMA, version, only))
        if timescaledb and (dumps or args.answers_only):
            generate_timescaledb(version, TIMESCALEDB_PINS[version], dumps=dumps, only=only)

    if not args.skip_oracle:
        print("\ncross-major differences:")
        if oracle_differences.check() != 0:
            print(
                "the committed differences no longer match the oracles — re-file "
                "them with `uv run oracle_differences.py --write` and read what "
                "moved before committing.",
                file=sys.stderr,
            )
            return 1

        print("\nregister-to-oracle reconciliation:")
        if oracle_register.check() != 0:
            print(
                "the comparison register and the case table no longer cover each "
                "other — read what `uv run oracle_register.py` names before "
                "committing.",
                file=sys.stderr,
            )
            return 1

    if not args.skip_values:
        print("\nvalue-oracle reconciliation:")
        if value_oracle.check() != 0:
            print(
                "a typed arm has no value-oracle reading — read what "
                "`uv run value_oracle.py` names before committing.",
                file=sys.stderr,
            )
            return 1

    if not args.skip_floor:
        print("\nfloor-to-mapping reconciliation:")
        if floor_mapping.check() != 0:
            print(
                "the ADBC floor and our own mapping no longer cover each other — "
                "read what `uv run floor_mapping.py` names before committing; a "
                "row the driver newly answers needs a mapping or a stance.",
                file=sys.stderr,
            )
            return 1

    print("done.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
