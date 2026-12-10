"""Tests for generate_frame_input.py: `control` written as the one zstd or lz4
frame `pg_dump --compress` writes, or the `lz4` CLI's."""

from __future__ import annotations

import contextlib
import io
import tempfile
import unittest
from pathlib import Path

import lz4.frame
import zstandard

import generate_frame_input as gen

REPO = Path(__file__).resolve().parent.parent


class FrameInput(unittest.TestCase):
    def test_the_header_is_pg_dump_s_at_every_major_writing_one(self):
        # Every major's fixture of the default level opens with the bytes the
        # generator holds its frame to.
        for codec, name in (
            ("zstd", "compress-zstd.sql.zst"),
            ("zstd-long", "compress-zstd-long.sql.zst"),
            ("lz4", "compress-lz4.sql.lz4"),
        ):
            fixtures = sorted(REPO.glob(f"fixtures/*/edge_cases/{name}"))
            self.assertGreaterEqual(len(fixtures), 3, f"pg_dump 16 to 18 write {name}")
            for fixture in fixtures:
                with self.subTest(fixture=fixture):
                    head = fixture.read_bytes()[: len(gen.PG_DUMP_HEADERS[codec])]
                    self.assertEqual(head, gen.PG_DUMP_HEADERS[codec])

    def test_each_codec_writes_one_frame_holding_the_source(self):
        plain = b"COPY public.t (a) FROM stdin;\n" + b"".join(
            b"%d\tname%d\n" % (i, i * 7919 % 100_003) for i in range(400_000)
        )
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "plain.sql"
            source.write_bytes(plain)
            for codec in gen.HEADERS:
                with self.subTest(codec=codec):
                    out = Path(tmp) / f"out-{codec}{gen.SUFFIXES[codec]}"
                    gen.compress(source, out, codec)
                    data = out.read_bytes()
                    self.assertEqual(data[: len(gen.HEADERS[codec])], gen.HEADERS[codec])
                    if codec.startswith("zstd"):
                        params = zstandard.get_frame_parameters(data)
                        self.assertEqual(params.content_size, zstandard.CONTENTSIZE_UNKNOWN)
                        self.assertFalse(params.has_checksum)
                        window = 128 << 20 if codec == "zstd-long" else 2 << 20
                        self.assertEqual(params.window_size, window)
                        decoder = zstandard.ZstdDecompressor().decompressobj()
                        self.assertEqual(decoder.decompress(data), plain)
                        # One frame, ended, and nothing behind it.
                        self.assertTrue(decoder.eof)
                        self.assertEqual(decoder.unused_data, b"")
                    else:
                        decoder = lz4.frame.LZ4FrameDecompressor()
                        self.assertEqual(decoder.decompress(data), plain)
                        self.assertTrue(decoder.eof)
                        self.assertFalse(decoder.unused_data)
                        # The end mark, and the CLI's content checksum after
                        # it, `pg_dump`'s frame carrying none.
                        end = data[-8:-4] if codec == "lz4-cli" else data[-4:]
                        self.assertEqual(end, b"\0\0\0\0")
            self.assertFalse(list(Path(tmp).glob("*.partial")))

    def test_another_library_is_refused(self):
        gen.check_zstd(gen.ZSTD_VERSION)
        gen.check_lz4(gen.LZ4_VERSION)
        with self.assertRaises(SystemExit):
            gen.check_zstd((1, 6, 0))
        with self.assertRaises(SystemExit):
            gen.check_lz4("1.10.0")
        # The bundled libraries are the named ones, so the generator runs.
        self.assertEqual(tuple(zstandard.ZSTD_VERSION), gen.ZSTD_VERSION)
        self.assertEqual(lz4.library_version_string(), gen.LZ4_VERSION)

    def test_the_cli_frame_is_read_at_4_mib_independent_blocks(self):
        # The descriptor's flag byte names version 01, independent blocks and
        # a content checksum, and its block byte the 4 MiB maximum: the
        # shape `pg_dump | lz4` writes.
        flg, bd = gen.HEADERS["lz4-cli"][4], gen.HEADERS["lz4-cli"][5]
        self.assertEqual(flg, 0b0110_0100)
        self.assertEqual(bd >> 4, 7)

    def test_another_header_is_refused(self):
        gen.check_header("zstd", gen.PG_DUMP_HEADERS["zstd"])
        with self.assertRaises(SystemExit):
            # The same frame declaring a content checksum.
            gen.check_header("zstd", bytes.fromhex("28b52ffd" "04" "58"))
        with self.assertRaises(SystemExit):
            # Independent blocks.
            gen.check_header("lz4", bytes.fromhex("04224d18" "60" "40" "82"))

    def test_a_codec_is_required(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            gen.main(["--from-dump", "x.sql", "out.zst"])


if __name__ == "__main__":
    unittest.main()
