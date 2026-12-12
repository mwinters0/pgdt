#!/usr/bin/env python3
"""Tests for custom_archive.py, run with
`uv run python -m unittest test_custom_archive`.

Two halves. The reader's own, over archives built here a field at a time; and
the committed ones', which hold every `<flag-set>.dump` at every major to what
`docs/design/postgres-invariants.md` says of the format (I106 to I113), to
`pg_restore`'s own listing of it and to its plain twin. The second half is
those invariants' re-verification: a new major's archives join it by being
generated.
"""

from __future__ import annotations

import re
import unittest
import zlib
from functools import lru_cache
from pathlib import Path
from typing import Iterator

import custom_archive as ca
import generate_fixtures as gf


def integer(value: int) -> bytes:
    return bytes([value < 0]) + abs(value).to_bytes(4, "little")


def string(value: bytes | None) -> bytes:
    return integer(-1) if value is None else integer(len(value)) + value


def entry(dump_id: int, *, desc: bytes = b"TABLE DATA", state: int = ca.OFFSET_NOT_SET, offset: int = 0) -> bytes:
    """One 1.16 entry, its strings short and distinct."""
    return (
        integer(dump_id)
        + integer(state != ca.OFFSET_NO_DATA)
        + b"".join(map(string, (b"1259", b"16384", b"t%d" % dump_id, desc)))
        + integer(3)
        + b"".join(map(string, (b"defn", b"", b"COPY t FROM stdin;\n", b"public", b"", None)))
        + integer(0)
        + b"".join(map(string, (b"owner", b"false", b"7", b"-12", None)))
        + bytes([state])
        + offset.to_bytes(8, "little")
    )


def header(version: tuple[int, int, int] = (1, 16, 0), compression: bytes = b"\0", fmt: int = 1) -> bytes:
    return (
        b"PGDMP"
        + bytes([*version, 4, 8, fmt])
        + compression
        + b"".join(map(integer, (1, 2, 3, 4, 5, 126, 0)))
        + b"".join(map(string, (b"db", b"18.7", b"18.7")))
    )


def data(dump_id: int, *chunks: bytes) -> bytes:
    return bytes([ca.BLK_DATA]) + integer(dump_id) + b"".join(map(string, chunks)) + integer(0)


class Reading(unittest.TestCase):
    def test_an_entry_s_fields_are_read_in_order(self):
        toc = header() + integer(1) + entry(5, state=ca.OFFSET_SET, offset=0x0102030405)
        archive = ca.parse(toc)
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
                archive = ca.parse(header((1, 14, 0), integer(level)) + integer(0))
                self.assertEqual((archive.level, archive.method), (level, method))
        # The 1.16 entry's relkind, read as the owner's length, then misreads the rest.
        with self.assertRaises(ca.Malformed):
            ca.parse(header((1, 15, 0)) + integer(1) + entry(5))

    def test_a_version_or_a_format_this_does_not_read_is_refused(self):
        for head in (header((1, 13, 0)), header((1, 17, 0)), header(fmt=3), b"PGDUMP"):
            with self.subTest(head=head[:12]):
                with self.assertRaises(ca.Malformed):
                    ca.parse(head + integer(0))

    def test_a_large_object_block_is_a_stream_an_oid(self):
        block = bytes([ca.BLK_BLOBS]) + integer(9)
        block += integer(16400) + string(b"ab") + integer(0) + integer(16401) + integer(0) + integer(0)
        archive = ca.parse(header() + integer(0) + block)
        self.assertEqual(archive.blocks[0].streams, (ca.Stream(16400, (b"ab",)), ca.Stream(16401, ())))

    def test_a_cut_ends_the_block_it_falls_in_and_the_toc_s_is_refused(self):
        head = header() + integer(1) + entry(5)
        whole = head + data(5, b"one") + data(6, b"two", b"three")
        cut = ca.parse(whole[:-8])
        self.assertEqual([b.complete for b in cut.blocks], [True, False])
        self.assertEqual(cut.blocks[1].streams, (ca.Stream(None, (b"two",)),))
        self.assertTrue(all(b.complete for b in ca.parse(whole).blocks))
        with self.assertRaises(ca.Truncated):
            ca.parse(head[:-1])

    def test_a_cut_falls_inside_the_largest_block_with_a_whole_one_on_each_side(self):
        blocks = [data(1, b"x" * 90), data(2, b"y" * 9), data(3, b"z" * 40), data(4, b"w" * 90)]
        whole = header() + integer(0) + b"".join(blocks)
        cut = ca.parse(ca.cut_inside_an_entry(whole))
        self.assertEqual([(b.dump_id, b.complete) for b in cut.blocks], [(1, True), (2, True), (3, False)])
        with self.assertRaises(ValueError):
            ca.cut_inside_an_entry(header() + integer(0) + blocks[0] + blocks[1])

    def test_one_whole_stream_decompresses_and_nothing_else_does(self):
        stored = zlib.compress(b"rows")
        self.assertEqual(ca.decompress("gzip", stored), b"rows")
        for other in (stored[:-1], stored + b"x", stored + stored, stored[:-1] + b"\xff"):
            with self.subTest(other=other):
                with self.assertRaises(ca.Malformed):
                    ca.decompress("gzip", other)


@lru_cache(maxsize=None)
def committed(path: Path) -> ca.Archive:
    return ca.parse(path.read_bytes())


def archives() -> Iterator[tuple[int, str, str, gf.Archive, Path]]:
    """Every archive the generator's tables say is committed: its major,
    schema and flag set, what its run was, and its path."""
    for version in gf.ROUTINE_VERSIONS:
        sets = [(schema, name, flags) for schema in gf.SCHEMAS for name, flags in gf.flag_sets(schema, version)]
        sets += [
            (gf.TIMESCALEDB_SCHEMA, name, flags)
            for name, (majors, flags) in gf.TIMESCALEDB_FLAG_SETS.items()
            if version in majors
        ]
        for schema, name, flags in sets:
            if isinstance(flags, gf.Archive):
                yield int(version), schema, name, flags, gf.FIXTURES_DIR / version / schema / f"{name}.dump"


def each() -> Iterator[tuple[int, str, gf.Archive, Path, ca.Archive]]:
    for version, schema, _, flags, path in archives():
        yield version, schema, flags, path, committed(path)


class Committed(unittest.TestCase):
    """Every committed archive, held to the invariant each test names."""

    def test_the_archives_committed_are_the_generator_s(self):
        expected = {path for *_, path in archives()}
        self.assertEqual(set(gf.FIXTURES_DIR.rglob("*.dump")), expected)
        self.assertEqual(set(gf.FIXTURES_DIR.rglob("*.list")), {gf.listing_path(p) for p in expected})

    def test_i106_the_header_states_the_major_s_version_and_the_method(self):
        for version, _, flags, path, archive in each():
            with self.subTest(archive=path):
                written = (1, 14, 0) if version < 16 else (1, 15, 0) if version == 16 else (1, 16, 0)
                self.assertEqual(archive.version, written)
                self.assertEqual((archive.int_size, archive.offset_size), (4, 8))
                method = next((f.split("=")[1] for f in flags.flags if f.startswith("--compress=")), "gzip")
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
                stated = [e.section for e in archive.entries if ca.SECTIONS[e.section] != "none"]
                self.assertEqual(stated, sorted(stated))
                unsectioned |= {e.desc for e in archive.entries if ca.SECTIONS[e.section] == "none"}
        # `SECURITY LABEL` too, which no fixture's server holds a provider for.
        self.assertEqual(unsectioned, {"ACL", "COMMENT"})

    def test_i108_a_table_s_entry_holds_its_copy_statement_and_its_rows_to_the_blank_lines(self):
        for _, _, flags, path, archive in each():
            with self.subTest(archive=path):
                for block in archive.blocks:
                    e = archive.entry(block.dump_id)
                    if e.desc != "TABLE DATA" or not block.complete:
                        continue
                    (stream,) = block.streams
                    plaintext = archive.plaintext(stream)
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

    def test_i109_the_data_tiles_the_file_from_the_toc_in_toc_order(self):
        for _, _, flags, path, archive in each():
            with self.subTest(archive=path):
                with_data = [e.dump_id for e in archive.entries if e.had_dumper]
                blocks = [b.dump_id for b in archive.blocks]
                self.assertEqual(blocks, with_data[: len(blocks)])
                self.assertEqual([b.complete for b in archive.blocks], [True] * (len(blocks) - flags.cut) + [False] * flags.cut)
                self.assertEqual(len(blocks) < len(with_data), flags.cut)
                at = archive.toc_end
                for block in archive.blocks:
                    self.assertEqual(block.at, at)
                    at = block.end
                    desc = archive.entry(block.dump_id).desc
                    self.assertEqual(block.kind, ca.BLK_BLOBS if desc == "BLOBS" else ca.BLK_DATA)
                self.assertEqual(at, path.stat().st_size)

    def test_i110_an_offset_is_set_where_the_writer_could_seek_back(self):
        for _, _, flags, path, archive in each():
            with self.subTest(archive=path):
                at = {b.dump_id: b.at for b in archive.blocks}
                for e in archive.entries:
                    if not e.had_dumper:
                        expected = (ca.OFFSET_NO_DATA, 0)
                    elif flags.piped:
                        expected = (ca.OFFSET_NOT_SET, 0)
                    else:
                        expected = (ca.OFFSET_SET, at[e.dump_id])
                    self.assertEqual((e.offset_state, e.offset), expected, e)

    def test_i111_gzip_s_chunks_are_4_kib_but_the_last_and_an_uncompressed_row_is_one(self):
        split = set()
        for version, _, flags, path, archive in each():
            with self.subTest(archive=path):
                for block in archive.blocks:
                    for stream in block.streams:
                        if archive.method == "gzip" and block.complete:
                            self.assertEqual({len(c) for c in stream.chunks[:-1]} - {4096}, set())
                            if len(stream.chunks) > 1:
                                split.add(version)
                        elif archive.method == "lz4":
                            # The frame header: magic, two descriptor bytes, their check.
                            self.assertEqual(len(stream.chunks[0]), 7)
                        elif archive.method == "none" and archive.entry(block.dump_id).desc == "TABLE DATA":
                            self.assertEqual(stream.chunks[-1], b"\\.\n\n\n")
                            self.assertTrue(all(c.count(b"\n") == 1 for c in stream.chunks[:-1]))
        self.assertEqual(split, {int(v) for v in gf.ROUTINE_VERSIONS})

    def test_i112_a_stream_is_one_zlib_stream_or_one_frame_its_own(self):
        magic = {"gzip": b"\x78\x9c", "lz4": b"\x04\x22\x4d\x18\x40\x40", "zstd": b"\x28\xb5\x2f\xfd\x00"}
        # Past lz4's magic, no size and no check, and linked blocks of 64 KiB;
        # past zstd's, no size, no check and no dictionary.
        seen = set()
        for _, _, _, path, archive in each():
            with self.subTest(archive=path):
                for block in archive.blocks:
                    for stream in block.streams:
                        if not block.complete or archive.method == "none":
                            continue
                        self.assertTrue(stream.stored().startswith(magic[archive.method]), stream.stored()[:8])
                        archive.plaintext(stream)
                        seen.add(archive.method)
        self.assertEqual(seen, set(magic))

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
                tables = [
                    (archive.entry(b.dump_id).copy or b"") + archive.plaintext(b.streams[0])
                    for b in archive.blocks
                    if b.kind == ca.BLK_DATA
                ]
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
                self.assertEqual(sum(archive.entry(b.dump_id).desc == "TABLE DATA" for b in archive.blocks), tables)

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
        archive = ca.parse(header() + integer(1) + entry(5) + data(5, b"1\tnow\n", b"\\.\n\n\n"))
        twin = b"COPY t FROM stdin;\n1\tnow\n\\.\n\n\n"
        self.assertEqual(gf.twin_problems(archive, b"--\n" + twin + b"\n--"), [])
        self.assertEqual(
            gf.twin_problems(archive, twin.replace(b"now", b"then")), ["entry 5, public.t5: not in its plain twin"]
        )


if __name__ == "__main__":
    unittest.main()
