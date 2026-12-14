#!/usr/bin/env python3
"""Tests for archive_contents.py, run with
`uv run python -m unittest test_archive_contents`.

Two halves. The reader's own, over contents built here a field at a time; and
the committed archives', which hold every one the generator writes, in every
format at every major, to what `docs/design/postgres-invariants.md` says of all
three (I106 to I108 and I113), to `pg_restore`'s own listing of it and to its
plain twin. The second half is those invariants' re-verification: a new major's
archives join it by being generated. What is one format's alone is in its own
reader's tests, `test_custom_archive` and `test_directory_archive`, which build
and walk archives by what is here.
"""

from __future__ import annotations

import gzip
import re
import unittest
import zlib
from functools import lru_cache
from pathlib import Path
from typing import Iterator

import archive_contents as ac
import custom_archive as ca
import directory_archive as da
import generate_fixtures as gf


def integer(value: int) -> bytes:
    return bytes([value < 0]) + abs(value).to_bytes(4, "little")


def string(value: bytes | None) -> bytes:
    return integer(-1) if value is None else integer(len(value)) + value


def entry(
    dump_id: int,
    *,
    desc: bytes = b"TABLE DATA",
    state: int = ac.OFFSET_NOT_SET,
    offset: int = 0,
    filename: bytes | None = None,
) -> bytes:
    """One 1.16 entry, its strings short and distinct: a custom archive's, or
    with a `filename` a directory's or a tar's."""
    return (
        integer(dump_id)
        + integer(state != ac.OFFSET_NO_DATA)
        + b"".join(map(string, (b"1259", b"16384", b"t%d" % dump_id, desc)))
        + integer(3)
        + b"".join(map(string, (b"defn", b"", b"COPY t FROM stdin;\n", b"public", b"", None)))
        + integer(0)
        + b"".join(map(string, (b"owner", b"false", b"7", b"-12", None)))
        + (bytes([state]) + offset.to_bytes(8, "little") if filename is None else string(filename))
    )


def header(version: tuple[int, int, int] = (1, 16, 0), compression: bytes = b"\0", fmt: int = 1) -> bytes:
    return (
        b"PGDMP"
        + bytes([*version, 4, 8, fmt])
        + compression
        + b"".join(map(integer, (1, 2, 3, 4, 5, 126, 0)))
        + b"".join(map(string, (b"db", b"18.7", b"18.7")))
    )


def contents(data: bytes, fmt: int = ac.ARCH_CUSTOM) -> ac.Contents:
    return ac.read(ac.Reader(data), fmt)


class Reading(unittest.TestCase):
    def test_an_entry_s_fields_are_read_in_order(self):
        toc = header() + integer(1) + entry(5, state=ac.OFFSET_SET, offset=0x0102030405)
        archive = contents(toc)
        (e,) = archive.entries
        self.assertEqual((archive.database, archive.method, archive.level), ("db", "none", None))
        self.assertEqual((e.dump_id, e.tag, e.table_oid, e.oid, e.owner), (5, "t5", "1259", "16384", "owner"))
        self.assertEqual((e.defn, e.drop, e.copy, e.table_am), (b"defn", b"", b"COPY t FROM stdin;\n", None))
        self.assertEqual(toc[e.defn_at :][:4], b"defn")
        self.assertEqual((e.dependencies, e.relkind, e.offset), ((7, -12), 0, 0x0102030405))
        self.assertEqual(archive.toc_end, len(toc))

    def test_before_1_15_the_header_states_a_level_and_before_1_16_an_entry_no_relkind(self):
        for level, method in ((0, "none"), (-1, "gzip"), (6, "gzip")):
            with self.subTest(level=level):
                archive = contents(header((1, 14, 0), integer(level)) + integer(0))
                self.assertEqual((archive.level, archive.method), (level, method))
        # The 1.16 entry's relkind, read as the owner's length, then misreads the rest.
        with self.assertRaises(ac.Malformed):
            contents(header((1, 15, 0)) + integer(1) + entry(5))

    def test_a_version_or_a_format_this_does_not_read_is_refused(self):
        for head in (header((1, 13, 0)), header((1, 17, 0)), header(fmt=3), b"PGDUMP"):
            with self.subTest(head=head[:12]):
                with self.assertRaises(ac.Malformed):
                    contents(head + integer(0))

    def test_outside_a_custom_archive_an_entry_ends_in_a_file_s_name(self):
        toc = header(fmt=ac.ARCH_TAR) + integer(2) + entry(5, filename=b"5.dat") + entry(6, filename=b"")
        self.assertEqual([(e.filename, e.offset) for e in contents(toc, ac.ARCH_TAR).entries], [("5.dat", None), ("", None)])
        with self.assertRaises(ac.Malformed):
            contents(header(fmt=ac.ARCH_TAR) + integer(1) + entry(5, filename=b"")[:-5] + string(None), ac.ARCH_TAR)

    def test_one_whole_stream_decompresses_and_nothing_else_does(self):
        for codec, compress in (("zlib", zlib.compress), ("gzip", gzip.compress)):
            stored = compress(b"rows")
            self.assertEqual(ac.decompress(codec, stored), b"rows")
            for other in (stored[:-1], stored + b"x", stored + stored, stored[:-1] + b"\xff"):
                with self.subTest(codec=codec, other=other):
                    with self.assertRaises(ac.Malformed):
                        ac.decompress(codec, other)


@lru_cache(maxsize=None)
def committed(path: Path) -> ca.Archive | da.FileArchive:
    return ca.parse(path.read_bytes()) if path.suffix == ".dump" else da.load(path)


def archives() -> Iterator[tuple[int, str, gf.Archive, Path]]:
    """Every archive the generator's tables say is committed: its major and
    schema, what its run was, and its path."""
    for version in gf.ROUTINE_VERSIONS:
        sets = [(schema, name, flags) for schema in gf.SCHEMAS for name, flags in gf.flag_sets(schema, version)]
        sets += [
            (gf.TIMESCALEDB_SCHEMA, name, flags)
            for name, (majors, flags) in gf.TIMESCALEDB_FLAG_SETS.items()
            if version in majors
        ]
        for schema, name, flags in sets:
            if isinstance(flags, gf.Archive):
                yield int(version), schema, flags, gf.FIXTURES_DIR / version / schema / f"{name}{gf.output_suffix(flags)}"


def each(*formats: str) -> Iterator[tuple[int, str, gf.Archive, Path, ca.Archive | da.FileArchive]]:
    """Every committed archive read, of the formats named or of all three."""
    for version, schema, flags, path in archives():
        if not formats or flags.format in formats:
            yield version, schema, flags, path, committed(path)


class Committed(unittest.TestCase):
    """Every committed archive, held to the invariant each test names."""

    def test_the_archives_committed_are_the_generator_s(self):
        expected = {path for *_, path in archives()}
        found = {path for suffix in gf.ARCHIVE_SUFFIXES.values() for path in gf.FIXTURES_DIR.rglob(f"*{suffix}")}
        self.assertEqual(found, expected)
        self.assertEqual(set(gf.FIXTURES_DIR.rglob("*.list")), {gf.listing_path(p) for p in expected})

    def test_i106_the_header_states_the_major_s_version_and_the_method(self):
        for version, _, flags, path, archive in each():
            with self.subTest(archive=path):
                written = (1, 14, 0) if version < 16 else (1, 15, 0) if version == 16 else (1, 16, 0)
                self.assertEqual(archive.version, written)
                self.assertEqual((archive.int_size, archive.offset_size), (4, 8))
                default = "none" if flags.format == "tar" else "gzip"
                method = next((f.split("=")[1] for f in flags.flags if f.startswith("--compress=")), default)
                self.assertEqual(archive.method, {"0": "none"}.get(method, method))
                if version < 16:
                    self.assertEqual(archive.level, 0 if archive.method == "none" else -1)
                self.assertEqual(archive.database, gf.DB_NAME)
                pinned = gf.ROUTINE_VERSIONS[str(version)].removeprefix("postgres:").removesuffix("-trixie")
                self.assertTrue(archive.dump_version.startswith(f"{pinned} "), archive.dump_version)
                self.assertTrue(archive.server_version.startswith(f"{version}."), archive.server_version)

    def test_i107_four_entries_open_the_toc_and_an_id_names_one(self):
        for _, _, _, path, archive in each():
            with self.subTest(archive=path):
                self.assertEqual(
                    [e.desc for e in archive.entries[:4]], ["ENCODING", "STDSTRINGS", "SEARCHPATH", "DATABASE"]
                )
                encoding, strings, search_path, database = (e.defn for e in archive.entries[:4])
                self.assertRegex(encoding, rb"^SET client_encoding = 'UTF8';\n$")
                self.assertRegex(strings, rb"^SET standard_conforming_strings = 'on';\n$")
                self.assertEqual(search_path, b"SELECT pg_catalog.set_config('search_path', '', false);\n")
                self.assertTrue(database.startswith(b"CREATE DATABASE pgdt_fixture "), database)
                ids = [e.dump_id for e in archive.entries]
                self.assertEqual(len(set(ids)), len(ids))
                self.assertGreater(min(ids), 0)
                self.assertEqual({e.with_oids for e in archive.entries}, {"false"})

    def test_i107_the_sections_run_in_order_and_one_with_none_is_its_predecessor_s(self):
        unsectioned = set()
        for _, _, _, path, archive in each():
            with self.subTest(archive=path):
                stated = [e.section for e in archive.entries if ac.SECTIONS[e.section] != "none"]
                self.assertEqual(stated, sorted(stated))
                unsectioned |= {e.desc for e in archive.entries if ac.SECTIONS[e.section] == "none"}
        # `SECURITY LABEL` too, which no fixture's server holds a provider for.
        self.assertEqual(unsectioned, {"ACL", "COMMENT"})

    def test_i108_a_table_s_entry_holds_its_copy_statement_and_its_rows_to_the_blank_lines(self):
        for _, _, flags, path, archive in each():
            with self.subTest(archive=path):
                for e, plaintext in archive.tables():
                    if "--inserts" in flags.flags:
                        self.assertIsNone(e.copy)
                        self.assertRegex(plaintext, rb"\A(INSERT INTO (?s:.*);\n)?\n\n\Z")
                    else:
                        self.assertRegex(e.copy, rb"\ACOPY [^\n]* FROM stdin;\n\Z")
                        self.assertRegex(plaintext, rb"\A((?s:.*)\n)?\\\.\n\n\n\Z")

    def test_i108_a_partition_s_entry_names_the_root_it_loads_through(self):
        marked = set()
        for version, schema, _, path, archive in each():
            with self.subTest(archive=path):
                for e in archive.entries:
                    if e.desc != "TABLE DATA" or not e.defn:
                        continue
                    root = re.fullmatch(rb"-- load via partition root (\S+)", e.defn)
                    self.assertIsNotNone(root, e.defn)
                    self.assertTrue(e.copy.startswith(b"COPY " + root[1] + b" "), e.copy)
                    marked.add((version, schema))
        self.assertLessEqual({(int(v), "partitions") for v in gf.ROUTINE_VERSIONS}, marked)

    def test_i113_what_a_restore_runs_beside_the_entries_is_made_from_their_fields(self):
        # What is left of the plain twin once each entry's own text is out of
        # it: the preamble `_doSetFixedOutputState` writes, the fields'
        # statements, and a large object's, whose entry holds no statement.
        made = re.compile(
            rb"--.*|\\(un)?restrict \w+"
            rb"|SET (statement_timeout|lock_timeout|idle_in_transaction_session_timeout|transaction_timeout"
            rb"|standard_conforming_strings|check_function_bodies|xmloption|client_min_messages|row_security) = \w+;"
            rb"|ALTER [^;]+ OWNER TO [^;]+;|SET default_tablespace = [^;]+;"
            rb"|SET default_table_access_method = [^;]+;|ALTER TABLE [^;]+ SET ACCESS METHOD [^;]+;"
            rb"|SELECT pg_catalog\.lo(_create|_open|write|_close)\(.*\);|BEGIN;|COMMIT;"
        )
        for _, _, flags, path, archive in each():
            if flags.cut:
                continue
            with self.subTest(archive=path):
                left = path.with_name(f"{flags.twin}.sql").read_bytes()
                tables = [(e.copy or b"") + data for e, data in archive.tables()]
                for text in sorted([*tables, *(e.defn or b"" for e in archive.entries)], key=len, reverse=True):
                    left = left.replace(text, b"", 1)
                unmade = [line for line in left.splitlines() if line and not made.fullmatch(line)]
                self.assertEqual(unmade, [])

    def test_pg_restore_lists_the_entries_read(self):
        line = re.compile(r"^(\d+); (\d+) (\d+) (.*)$")
        depends = re.compile(r"^;\tdepends on:((?: \d+)*)$")
        for _, _, _, path, archive in each():
            with self.subTest(archive=path):
                listed: list[tuple[int, str, str, str, tuple[int, ...]]] = []
                for text in gf.listing_path(path).read_text().splitlines():
                    if m := line.match(text):
                        listed.append((int(m[1]), m[2], m[3], m[4], ()))
                    elif m := depends.match(text):
                        listed[-1] = (*listed[-1][:4], tuple(map(int, m[1].split())))
                read = [
                    (e.dump_id, e.table_oid, e.oid, f"{e.desc} {e.namespace or '-'} {e.tag} {e.owner or ''}", e.dependencies)
                    for e in archive.entries
                ]
                self.assertEqual(listed, read)

    def test_each_table_is_its_plain_twin_s_byte_for_byte(self):
        for _, _, flags, path, archive in each():
            with self.subTest(archive=path):
                twin = path.with_name(f"{flags.twin}.sql").read_bytes()
                self.assertEqual(gf.twin_problems(archive, twin), [])
                if flags.cut:
                    continue
                tables = len(re.findall(rb"^-- Data for Name: .*; Type: TABLE DATA; ", twin, re.MULTILINE))
                self.assertEqual(sum(1 for _ in archive.tables()), tables)

    def test_each_statement_is_in_its_plain_twin_but_those_a_restore_rewrites(self):
        # `BLOB METADATA` is a list of OIDs, `DATABASE` is written under
        # `--create` alone, and the value of `STDSTRINGS` is quoted in an
        # archive alone.
        for _, _, flags, path, archive in each():
            with self.subTest(archive=path):
                twin = path.with_name(f"{flags.twin}.sql").read_bytes()
                for e in archive.entries:
                    rewritten = e.desc in ("STDSTRINGS", "DATABASE", "DATABASE PROPERTIES", "BLOB METADATA")
                    if e.defn and not rewritten:
                        self.assertTrue(e.defn in twin, e)


class TwinProblems(unittest.TestCase):
    def test_a_table_off_another_load_is_named(self):
        archive = da.parse_directory(
            {"toc.dat": header(fmt=3) + integer(1) + entry(5, filename=b"5.dat"), "5.dat": b"1\tnow\n\\.\n\n\n"}
        )
        twin = b"COPY t FROM stdin;\n1\tnow\n\\.\n\n\n"
        self.assertEqual(gf.twin_problems(archive, b"--\n" + twin + b"\n--"), [])
        self.assertEqual(
            gf.twin_problems(archive, twin.replace(b"now", b"then")), ["entry 5, public.t5: not in its plain twin"]
        )


if __name__ == "__main__":
    unittest.main()
