#!/usr/bin/env python3
"""A `pg_dump --format=custom` archive read apart: its header, its table of
contents, and the chunks of each entry's data.

The check behind the fixtures `generate_fixtures.py` writes as `<flag-set>.dump`
and behind the custom-format entries of `docs/design/postgres-invariants.md`:
`test_custom_archive` holds every committed one to I109 to I112, which are of
its data alone, and `test_archive_contents` to what it shares with the other
formats. The header and the table of contents are `archive_contents.py`'s, which
says what both readers refuse and why neither shares code with `pgdt`.

It holds the whole archive in memory, so it is for fixtures, not for dumps.

Usage:

    cd scripts
    uv run custom_archive.py ../fixtures/18/edge_cases/custom.dump [...]
    uv run custom_archive.py --entries ../fixtures/18/edge_cases/custom.dump
    uv run python -m unittest test_custom_archive
"""

from __future__ import annotations

import argparse
from collections import Counter
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path

import archive_contents
from archive_contents import (
    ARCH_CUSTOM,
    OFFSET_NO_DATA,
    OFFSET_NOT_SET,
    OFFSET_SET,
    Contents,
    Entry,
    Malformed,
    Reader,
    Truncated,
)

#: `pg_backup_archiver.h`'s two kinds of data block.
BLK_DATA, BLK_BLOBS = 1, 3


@dataclass(frozen=True)
class Stream:
    """One run of chunks, ended by a zero length: an entry's data, or one
    large object's, behind its OID."""

    oid: int | None
    chunks: tuple[bytes, ...]

    def stored(self) -> bytes:
        return b"".join(self.chunks)


@dataclass(frozen=True)
class DataBlock:
    """One entry's data: where its type byte lies, where the next block's
    would, and its streams. `complete` is false for the one the file ends
    inside, which holds the chunks before the cut."""

    at: int
    end: int
    kind: int
    dump_id: int
    streams: tuple[Stream, ...]
    complete: bool = True


@dataclass(frozen=True)
class Archive(Contents):
    blocks: tuple[DataBlock, ...] = field(repr=False)

    def plaintext(self, stream: Stream) -> bytes:
        return decompress(self.method, stream.stored())

    def tables(self) -> Iterator[tuple[Entry, bytes]]:
        """Each whole `TABLE DATA` entry and its data's plaintext."""
        for block in self.blocks:
            entry = self.entry(block.dump_id)
            if entry.desc == "TABLE DATA" and block.complete:
                yield entry, self.plaintext(block.streams[0])


def _blocks(r: Reader) -> list[DataBlock]:
    out = []
    while r.at < len(r.data):
        at = r.at
        kind, dump_id = r.byte(), 0
        streams: list[Stream] = []
        chunks: list[bytes] = []
        oid: int | None = None
        try:
            dump_id = r.int()
            if kind not in (BLK_DATA, BLK_BLOBS):
                raise Malformed(f"block type {kind} at {at}")
            while kind == BLK_DATA or (oid := r.int()) != 0:
                chunks = []
                while length := r.int():
                    chunks.append(r.take(length))
                streams.append(Stream(oid, tuple(chunks)))
                chunks = []
                if kind == BLK_DATA:
                    break
        except Truncated:
            if chunks:
                streams.append(Stream(oid, tuple(chunks)))
            out.append(DataBlock(at, len(r.data), kind, dump_id, tuple(streams), complete=False))
            break
        out.append(DataBlock(at, r.at, kind, dump_id, tuple(streams)))
    return out


def parse(data: bytes) -> Archive:
    """The archive `data` holds. One cut short inside its data is read up to
    the cut; one cut inside its header or table of contents is `Truncated`."""
    r = Reader(data)
    contents = archive_contents.read(r, ARCH_CUSTOM)
    return Archive(**vars(contents), blocks=tuple(_blocks(r)))


def decompress(method: str, stored: bytes) -> bytes:
    """`stored` decompressed, one whole stream of a custom archive's `method`:
    gzip's is zlib's there (I112)."""
    return archive_contents.decompress("zlib" if method == "gzip" else method, stored)


def cut_inside_an_entry(data: bytes) -> bytes:
    """`data` ended halfway through its largest data block that has one whole
    before it and one after: what is left of an archive whose `pg_dump` was
    interrupted there, where `data` was written to a pipe, so that its table
    of contents was never rewritten with the offsets."""
    inner = parse(data).blocks[1:-1]
    if not inner:
        raise ValueError("fewer than three data blocks, so none to cut between two others")
    largest = max(inner, key=lambda b: b.end - b.at)
    return data[: (largest.at + largest.end) // 2]


def describe(archive: Archive) -> str:
    """The archive in a few lines: its header, its entries by kind, the states
    of their offsets, and its chunks' sizes."""
    blocks = archive.blocks
    sizes = Counter(len(c) for b in blocks for s in b.streams for c in s.chunks)
    states = Counter(e.offset_state for e in archive.entries)
    lines = [
        archive_contents.describe(archive),
        f"  {len(archive.entries)} entries over bytes {archive.toc_at}..{archive.toc_end}; offsets unset "
        f"{states[OFFSET_NOT_SET]}, set {states[OFFSET_SET]}, no data {states[OFFSET_NO_DATA]}",
        f"  {len(blocks)} data blocks, {sum(not b.complete for b in blocks)} cut short; "
        f"{sum(sizes.values())} chunks, the commonest sizes "
        + ", ".join(f"{size} x{n}" for size, n in sizes.most_common(4)),
    ]
    return "\n".join(lines)


def describe_entries(archive: Archive) -> str:
    """A line an entry: what `pg_restore -l` names it by, its section, and its
    data's chunks."""
    by_id = {b.dump_id: b for b in archive.blocks}
    lines = []
    for e in archive.entries:
        data = ""
        if (block := by_id.get(e.dump_id)) is not None:
            chunks = [len(c) for s in block.streams for c in s.chunks]
            data = f"; at {block.at}, {len(block.streams)} streams, {len(chunks)} chunks, {sum(chunks)} bytes"
        lines.append(f"{archive_contents.describe_entry(e)}{data}")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("archives", nargs="+", type=Path, metavar="ARCHIVE")
    parser.add_argument("--entries", action="store_true", help="list each archive's entries too")
    args = parser.parse_args()
    for path in args.archives:
        archive = parse(path.read_bytes())
        print(path)
        print(describe(archive))
        if args.entries:
            print(describe_entries(archive))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
