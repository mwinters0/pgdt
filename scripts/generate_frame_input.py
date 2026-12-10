#!/usr/bin/env python3
"""The `.zst` and `.lz4` inputs the register's first-pass figure is taken on.

`--from-dump` compresses an input `scripts/measure.py` already generates (the
brace-free `control`) into **one frame, the shape `pg_dump --format=plain
--compress=zstd|lz4` writes** at its default level
(`docs/design/roadmap-P18-zstd.md`, "What the inputs are"):

- **zstd**: level 3, no content size, no content checksum, no dictionary, so a
  2 MiB window, every write `ZSTD_e_continue` and the frame ended once
  (`compress_zstd.c`), through `zstandard`'s `stream_writer`, which is that
  call on a stream of unknown size.
- **lz4**: an LZ4 frame of 64 KiB linked blocks at level 0, no content size, no
  content checksum, no block checksum, no flush before the end
  (`compress_lz4.c`'s zero-filled preferences), through `lz4.frame`.

**Through the library each package bundles, and refused unless it is the one
this script names** (`ZSTD_VERSION`, `LZ4_VERSION`), for
`generate_gzip_input.py`'s reason: another version writes another stream from
the same plaintext, and the constants are in this file, which
`measurement.inputs.input_stamp` hashes, so moving one regenerates the input.
`pyproject.toml` pins both packages.

**The frame header is checked against `pg_dump`'s** (`PG_DUMP_HEADERS`) on the
bytes written: the bytes the `compress-zstd` and `compress-lz4` fixtures every
major from 16 writes open with, which a test reads back off each.

Generated, never committed. `scripts/measure.py` owns the paths; this script
owns the bytes.

    cd scripts
    uv run generate_frame_input.py --from-dump control.sql --codec zstd out.zst
    uv run generate_frame_input.py --from-dump control.sql --codec lz4 out.lz4
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

#: The libzstd the zstd frame is written through: what `zstandard` 0.25.0
#: bundles, and the version the workspace's `zstd-sys` links. Moving it is a
#: decision about which stream the figure is taken on.
ZSTD_VERSION = (1, 5, 7)

#: The liblz4 the lz4 frame is written through: what `lz4` 4.4.5 bundles.
#: Moving it is `ZSTD_VERSION`'s decision.
LZ4_VERSION = "1.9.4"

#: `pg_dump`'s default levels: `ZSTD_CLEVEL_DEFAULT`, and lz4's "fast mode"
#: (`src/common/compression.c`).
ZSTD_LEVEL = 3

LZ4_LEVEL = 0

#: The bytes a frame `pg_dump` writes at its default level opens with: zstd's
#: magic, a descriptor naming no content size, checksum or dictionary, and a
#: 2 MiB window; lz4's magic, linked blocks with no checksum or content size,
#: 64 KiB blocks, and the descriptor's checksum.
PG_DUMP_HEADERS: dict[str, bytes] = {
    "zstd": bytes.fromhex("28b52ffd" "00" "58"),
    "lz4": bytes.fromhex("04224d18" "40" "40" "c0"),
}

#: The suffix `pg_dump`'s fixtures carry for each codec.
SUFFIXES: dict[str, str] = {"zstd": ".zst", "lz4": ".lz4"}

#: Plaintext read from the source at a time. Neither writer's output depends
#: on it: each buffers a block before compressing it, and neither is flushed
#: before the end.
CHUNK = 8 * 1024 * 1024


def check_zstd(version: tuple[int, ...]) -> None:
    """Refuse a libzstd other than `ZSTD_VERSION`, naming both."""
    if tuple(version) != ZSTD_VERSION:
        raise SystemExit(
            f"the zstandard package bundles libzstd {'.'.join(map(str, version))}, and the "
            f"figure's input is libzstd {'.'.join(map(str, ZSTD_VERSION))}'s: pin the package "
            "that bundles it, or decide in the open that the figure is taken on another one "
            "and move ZSTD_VERSION"
        )


def check_lz4(version: str) -> None:
    """Refuse a liblz4 other than `LZ4_VERSION`, naming both."""
    if version != LZ4_VERSION:
        raise SystemExit(
            f"the lz4 package bundles liblz4 {version}, and the figure's input is liblz4 "
            f"{LZ4_VERSION}'s: pin the package that bundles it, or decide in the open that the "
            "figure is taken on another one and move LZ4_VERSION"
        )


def check_header(codec: str, header: bytes) -> None:
    """Refuse a frame whose header is not the one `pg_dump` writes."""
    want = PG_DUMP_HEADERS[codec]
    if header != want:
        raise SystemExit(
            f"the {codec} frame opens {header.hex()}, not pg_dump's {want.hex()}: this writer "
            "writes a frame pg_dump's does not"
        )


def _write_zstd(src, dst) -> None:
    import zstandard

    check_zstd(zstandard.ZSTD_VERSION)
    compressor = zstandard.ZstdCompressor(
        level=ZSTD_LEVEL, write_checksum=False, write_content_size=False
    )
    with compressor.stream_writer(dst, closefd=False) as writer:
        while chunk := src.read(CHUNK):
            writer.write(chunk)


def _write_lz4(src, dst) -> None:
    import lz4
    import lz4.frame

    check_lz4(lz4.library_version_string())
    compressor = lz4.frame.LZ4FrameCompressor(
        block_size=lz4.frame.BLOCKSIZE_MAX64KB,
        block_linked=True,
        compression_level=LZ4_LEVEL,
        content_checksum=False,
        block_checksum=False,
        auto_flush=False,
    )
    dst.write(compressor.begin())
    while chunk := src.read(CHUNK):
        dst.write(compressor.compress(chunk))
    dst.write(compressor.flush())


def compress(source: Path, out: Path, codec: str) -> None:
    """`source` written as one `codec` frame at `out`, beside it first and
    moved into place once whole and its header checked."""
    write = {"zstd": _write_zstd, "lz4": _write_lz4}[codec]
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(out.name + ".partial")
    with source.open("rb") as src, tmp.open("wb") as dst:
        write(src, dst)
    with tmp.open("rb") as written:
        check_header(codec, written.read(len(PG_DUMP_HEADERS[codec])))
    tmp.replace(out)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument(
        "--from-dump",
        type=Path,
        required=True,
        metavar="SOURCE",
        help="the plain dump to compress, one of the inputs measure.py generates",
    )
    parser.add_argument(
        "--codec",
        choices=tuple(PG_DUMP_HEADERS),
        required=True,
        help="which frame pg_dump --compress writes: zstd's or lz4's, at its default level",
    )
    parser.add_argument("out", type=Path, help="where the frame goes")
    args = parser.parse_args(argv)
    compress(args.from_dump, args.out, args.codec)
    plain = args.from_dump.stat().st_size
    packed = args.out.stat().st_size
    print(f"{args.out}: {packed} bytes, {plain} of plaintext, {plain / packed:.2f}x")
    return 0


if __name__ == "__main__":
    sys.exit(main())
