#!/usr/bin/env python3
"""Tests for custom_archive.py, run with
`uv run python -m unittest test_custom_archive`.

Two halves. The reader's own, over archives built a field at a time; and the
committed ones', which hold every `<flag-set>.dump` at every major to what
`docs/design/postgres-invariants.md` says of the custom format alone (I109 to
I112). What all three archive formats share is `test_archive_contents`'s. The
second half is those invariants' re-verification: a new major's archives join it
by being generated.
"""

from __future__ import annotations

import unittest
import zlib

import archive_contents as ac
import custom_archive as ca
import generate_fixtures as gf
from test_archive_contents import each, entry, header, integer, string


def data(dump_id: int, *chunks: bytes) -> bytes:
    return bytes([ca.BLK_DATA]) + integer(dump_id) + b"".join(map(string, chunks)) + integer(0)


class Reading(unittest.TestCase):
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
        with self.assertRaises(ac.Truncated):
            ca.parse(head[:-1])

    def test_a_cut_falls_inside_the_largest_block_with_a_whole_one_on_each_side(self):
        blocks = [data(1, b"x" * 90), data(2, b"y" * 9), data(3, b"z" * 40), data(4, b"w" * 90)]
        whole = header() + integer(0) + b"".join(blocks)
        cut = ca.parse(ca.cut_inside_an_entry(whole))
        self.assertEqual([(b.dump_id, b.complete) for b in cut.blocks], [(1, True), (2, True), (3, False)])
        with self.assertRaises(ValueError):
            ca.cut_inside_an_entry(header() + integer(0) + blocks[0] + blocks[1])

    def test_gzip_s_streams_are_zlib_s(self):
        self.assertEqual(ca.decompress("gzip", zlib.compress(b"rows")), b"rows")


class Committed(unittest.TestCase):
    """Every committed custom archive, held to the invariant each test names."""

    def test_i109_the_data_tiles_the_file_from_the_toc_in_toc_order(self):
        for _, _, flags, path, archive in each("custom"):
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
        for _, _, flags, path, archive in each("custom"):
            with self.subTest(archive=path):
                at = {b.dump_id: b.at for b in archive.blocks}
                for e in archive.entries:
                    if not e.had_dumper:
                        expected = (ac.OFFSET_NO_DATA, 0)
                    elif flags.piped:
                        expected = (ac.OFFSET_NOT_SET, 0)
                    else:
                        expected = (ac.OFFSET_SET, at[e.dump_id])
                    self.assertEqual((e.offset_state, e.offset), expected, e)

    def test_i111_a_chunk_is_a_row_or_4_kib_to_18_and_a_whole_entry_from_19(self):
        split, whole = set(), set()
        for version, _, flags, path, archive in each("custom"):
            with self.subTest(archive=path):
                for block in archive.blocks:
                    for stream in block.streams:
                        if version >= 19:
                            # Every entry here is under the 128 KiB a chunk holds.
                            self.assertEqual(len(stream.chunks), int(block.complete))
                            # Rows, and not the end alone, whose three newlines close the entry.
                            if archive.method == "none" and stream.chunks[0].count(b"\n") > 4:
                                whole.add(version)
                        elif archive.method == "gzip" and block.complete:
                            self.assertEqual({len(c) for c in stream.chunks[:-1]} - {4096}, set())
                            if len(stream.chunks) > 1:
                                split.add(version)
                        elif archive.method == "lz4":
                            # The frame header: magic, two descriptor bytes, their check.
                            self.assertEqual(len(stream.chunks[0]), 7)
                        elif archive.method == "none" and archive.entry(block.dump_id).desc == "TABLE DATA":
                            self.assertEqual(stream.chunks[-1], b"\\.\n\n\n")
                            self.assertTrue(all(c.count(b"\n") == 1 for c in stream.chunks[:-1]))
        self.assertEqual(split, {int(v) for v in gf.ROUTINE_VERSIONS if int(v) < 19})
        self.assertEqual(whole, {int(v) for v in gf.ROUTINE_VERSIONS if int(v) >= 19})

    def test_i112_a_stream_is_one_zlib_stream_or_one_frame_its_own(self):
        magic = {"gzip": b"\x78\x9c", "lz4": b"\x04\x22\x4d\x18\x40\x40", "zstd": b"\x28\xb5\x2f\xfd\x00"}
        # Past lz4's magic, no size and no check, and linked blocks of 64 KiB;
        # past zstd's, no size, no check and no dictionary.
        seen = set()
        for _, _, _, path, archive in each("custom"):
            with self.subTest(archive=path):
                for block in archive.blocks:
                    for stream in block.streams:
                        if not block.complete or archive.method == "none":
                            continue
                        self.assertTrue(stream.stored().startswith(magic[archive.method]), stream.stored()[:8])
                        archive.plaintext(stream)
                        seen.add(archive.method)
        self.assertEqual(seen, set(magic))


if __name__ == "__main__":
    unittest.main()
