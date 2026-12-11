#!/usr/bin/env python3
"""The `.zst` and `.lz4` inputs the register's frame figures are taken on.

`--from-dump` compresses an input `scripts/measure.py` already generates (the
brace-free `control`) into **one frame**, of one of four shapes (`--codec`).
Three are what `pg_dump --format=plain --compress=zstd|zstd:long|lz4` writes
(`docs/design/roadmap-P18-zstd.md`, "What the inputs are"):

- **zstd**: level 3, no content size, no content checksum, no dictionary, so a
  2 MiB window, every write `ZSTD_e_continue` and the frame ended once
  (`compress_zstd.c`), through `zstandard`'s `stream_writer`, which is that
  call on a stream of unknown size.
- **zstd-long**: the same with long-distance matching enabled and the window
  left to libzstd, which declares 128 MiB for it (windowLog 27), as
  `compress_zstd.c` sets `ZSTD_c_enableLongDistanceMatching` and nothing else.
- **lz4**: an LZ4 frame of 64 KiB linked blocks at level 0, no content size, no
  content checksum, no block checksum, no flush before the end
  (`compress_lz4.c`'s zero-filled preferences), through `lz4.frame`.

The fourth is the `lz4` CLI's default frame, `pg_dump | lz4`: 4 MiB
independent blocks at level 1 with a content checksum and no content size
(`lz4-cli`), the block size at which a reader's lz4 charge shows in a resident
reading (spec, "What a resident reading must show"). **The CLI's whole frame,
not `pg_dump`'s flags at 4 MiB**, which no writer produces: linking moves only
the 64 KiB window, charged either way (`Descriptor::decoder_bytes`), and the
content checksum only a hash state, so neither moves a reading.

**Through the library each package bundles, and refused unless it is the one
this script names** (`ZSTD_VERSION`, `LZ4_VERSION`), for
`generate_gzip_input.py`'s reason: another version writes another stream from
the same plaintext, and the constants are in this file, which
`measurement.inputs.input_stamp` hashes, so moving one regenerates the input.
`pyproject.toml` pins both packages.

**The frame header is checked against its writer's** (`HEADERS`) on the bytes
written: for `pg_dump`'s three, the bytes the `compress-zstd`,
`compress-zstd-long` and `compress-lz4` fixtures every major from 16 writes
open with, which a test reads back off each.

**A table behind the source** (`--trailing-table MIB`) is written after it into
the same frame: its first `COPY` block's table again under another name
(`TRAILING_TABLE`), holding that block's leading rows to at least `MIB` MiB. A
cold `pgdt query` of the source's table then settles it with plaintext still
ahead of the first pass, so its replay reads that table's units behind the
pass's frontier, which no file ending at that table's end gives
(`zstd-resident`'s cold query).

Generated, never committed. `scripts/measure.py` owns the paths; this script
owns the bytes.

    cd scripts
    uv run generate_frame_input.py --from-dump control.sql --codec zstd out.zst
    uv run generate_frame_input.py --from-dump control.sql --codec lz4 out.lz4
    uv run generate_frame_input.py --from-dump control_long.sql --codec zstd-long out.zst
    uv run generate_frame_input.py --from-dump control.sql --codec lz4-cli out.lz4
    uv run generate_frame_input.py --from-dump control.sql --codec zstd-long --trailing-table 64 out.zst
"""

from __future__ import annotations

import argparse
import io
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

#: The `lz4` CLI's default level (`lz4cli.c`), which the library runs as
#: `LZ4_LEVEL` does, at acceleration 1.
LZ4_CLI_LEVEL = 1

#: The bytes a frame `pg_dump` writes at its default level opens with: zstd's
#: magic, a descriptor naming no content size, checksum or dictionary, and a
#: 2 MiB window, or 128 MiB under `long`; lz4's magic, linked blocks with no
#: checksum or content size, 64 KiB blocks, and the descriptor's checksum.
PG_DUMP_HEADERS: dict[str, bytes] = {
    "zstd": bytes.fromhex("28b52ffd" "00" "58"),
    "zstd-long": bytes.fromhex("28b52ffd" "00" "88"),
    "lz4": bytes.fromhex("04224d18" "40" "40" "c0"),
}

#: Every frame this script writes and the bytes it opens with: `pg_dump`'s,
#: and the `lz4` CLI's default, independent blocks with a content checksum,
#: 4 MiB blocks, and the descriptor's checksum — the bytes `lz4` 1.11.1 opens
#: a file with.
HEADERS: dict[str, bytes] = {
    **PG_DUMP_HEADERS,
    "lz4-cli": bytes.fromhex("04224d18" "64" "70" "b9"),
}

#: The suffix each frame's file carries, `pg_dump`'s fixtures'.
SUFFIXES: dict[str, str] = {"zstd": ".zst", "zstd-long": ".zst", "lz4": ".lz4", "lz4-cli": ".lz4"}

#: Plaintext read from the source at a time. Neither writer's output depends
#: on it: each buffers a block before compressing it, and neither is flushed
#: before the end.
CHUNK = 8 * 1024 * 1024


#: The table `--trailing-table` writes behind the source: its first `COPY`
#: block's, renamed.
TRAILING_TABLE = b"public.trailing"


def trailing_table(source: Path, size: int) -> bytes:
    """The table written behind `source`: the `CREATE TABLE` of its first
    `COPY` block's table and that block's header, both naming
    `TRAILING_TABLE`, then the block's leading rows, whole, to at least `size`
    bytes, and its end. Refused where the source has no such block, or one
    whose rows fall short of `size`."""
    with source.open("rb") as src:
        head = b""
        while (at := head.find(b"\nCOPY ")) < 0 or head.find(b"\n", at + 1) < 0:
            chunk = src.read(CHUNK)
            if not chunk:
                raise SystemExit(f"{source} holds no COPY block to write a table behind it from")
            head += chunk
        line_end = head.index(b"\n", at + 1) + 1
        copy = head[at + 1 : line_end]
        name = copy.split(b" ")[1]
        create_at = head.find(b"CREATE TABLE " + name + b" (")
        create_end = head.find(b"\n);\n", create_at)
        if create_at < 0 or create_end < 0 or create_at > at:
            raise SystemExit(f"{source} declares no table {name.decode()} ahead of its COPY block")
        create = head[create_at : create_end + len(b"\n);\n")]
        rows = head[line_end:]
        while len(rows) < size and (chunk := src.read(CHUNK)):
            rows += chunk
    cut = rows.find(b"\n", size - 1) if size else -1
    if cut < 0 or rows[: cut + 1].find(b"\n\\.\n") >= 0 or rows.startswith(b"\\.\n"):
        raise SystemExit(f"{source}'s first COPY block holds fewer than {size} bytes of rows")
    create, copy = (text.replace(name, TRAILING_TABLE, 1) for text in (create, copy))
    return b"\n" + create + b"\n" + copy + rows[: cut + 1] + b"\\.\n"


class Behind(io.RawIOBase):
    """`source`'s bytes, then `tail`'s, read as one stream."""

    def __init__(self, source, tail: bytes) -> None:
        self.parts = [source, io.BytesIO(tail)]

    def readable(self) -> bool:
        return True

    def read(self, n: int = -1) -> bytes:
        while self.parts:
            chunk = self.parts[0].read(n)
            if chunk:
                return chunk
            self.parts.pop(0)
        return b""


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
    """Refuse a frame whose header is not the one its writer writes
    (`HEADERS`)."""
    want = HEADERS[codec]
    if header != want:
        raise SystemExit(
            f"the {codec} frame opens {header.hex()}, not its writer's {want.hex()}: this "
            "script writes a frame that writer does not"
        )


def _write_zstd(src, dst, long: bool = False) -> None:
    import zstandard

    check_zstd(zstandard.ZSTD_VERSION)
    # Level and long-distance matching alone, as `compress_zstd.c` sets them,
    # the checksum and the content size off as a stream of unknown size
    # writes them: the window is libzstd's choice for each.
    params = zstandard.ZstdCompressionParameters(
        compression_level=ZSTD_LEVEL, enable_ldm=long, write_checksum=0, write_content_size=0
    )
    compressor = zstandard.ZstdCompressor(compression_params=params)
    with compressor.stream_writer(dst, closefd=False) as writer:
        while chunk := src.read(CHUNK):
            writer.write(chunk)


def _write_lz4(src, dst, cli: bool = False) -> None:
    import lz4
    import lz4.frame

    check_lz4(lz4.library_version_string())
    compressor = lz4.frame.LZ4FrameCompressor(
        block_size=lz4.frame.BLOCKSIZE_MAX4MB if cli else lz4.frame.BLOCKSIZE_MAX64KB,
        block_linked=not cli,
        compression_level=LZ4_CLI_LEVEL if cli else LZ4_LEVEL,
        content_checksum=cli,
        block_checksum=False,
        auto_flush=False,
    )
    dst.write(compressor.begin())
    while chunk := src.read(CHUNK):
        dst.write(compressor.compress(chunk))
    dst.write(compressor.flush())


#: How each frame is written.
WRITERS = {
    "zstd": _write_zstd,
    "zstd-long": lambda src, dst: _write_zstd(src, dst, long=True),
    "lz4": _write_lz4,
    "lz4-cli": lambda src, dst: _write_lz4(src, dst, cli=True),
}


def compress(source: Path, out: Path, codec: str, tail: bytes = b"") -> None:
    """`source`, then `tail`, written as one `codec` frame at `out`, beside it
    first and moved into place once whole and its header checked."""
    write = WRITERS[codec]
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(out.name + ".partial")
    with source.open("rb") as src, tmp.open("wb") as dst:
        write(Behind(src, tail), dst)
    with tmp.open("rb") as written:
        check_header(codec, written.read(len(HEADERS[codec])))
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
        choices=tuple(HEADERS),
        required=True,
        help="which frame: pg_dump --compress's zstd, zstd:long or lz4 at its default level, "
        "or the lz4 CLI's default (lz4-cli)",
    )
    parser.add_argument(
        "--trailing-table",
        type=int,
        default=0,
        metavar="MIB",
        help="write a second table behind the source, its first COPY block's table renamed, "
        "holding at least MIB MiB of that block's leading rows",
    )
    parser.add_argument("out", type=Path, help="where the frame goes")
    args = parser.parse_args(argv)
    tail = trailing_table(args.from_dump, args.trailing_table << 20) if args.trailing_table else b""
    compress(args.from_dump, args.out, args.codec, tail)
    plain = args.from_dump.stat().st_size + len(tail)
    packed = args.out.stat().st_size
    print(f"{args.out}: {packed} bytes, {plain} of plaintext, {plain / packed:.2f}x")
    return 0


if __name__ == "__main__":
    sys.exit(main())
