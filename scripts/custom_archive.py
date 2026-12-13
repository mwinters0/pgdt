#!/usr/bin/env python3
"""A `pg_dump --format=custom` archive read apart: its header, its table of
contents, and the chunks of each entry's data.

The check behind the fixtures `generate_fixtures.py` writes as `<flag-set>.dump`
and behind the custom-format entries of `docs/design/postgres-invariants.md`
(I106 to I113): `test_custom_archive` holds every committed archive to them, and
to the plain dump taken off the same load. It reads what an archive of versions
1.14 to 1.16 holds and refuses another version, or a structure that does not
read, by raising `Malformed`, so a major writing another shape fails there rather
than being read as something it is not; a method or an offset's state it does not
know is handed on as read.
It is no reader of `pgdt`'s and shares nothing with one: an independent reading
is what makes it a check.

It holds the whole archive in memory, so it is for fixtures, not for dumps.

Usage:

    cd scripts
    uv run custom_archive.py ../fixtures/18/edge_cases/custom.dump [...]
    uv run custom_archive.py --entries ../fixtures/18/edge_cases/custom.dump
    uv run python -m unittest test_custom_archive
"""

from __future__ import annotations

import argparse
import zlib
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path

import lz4.frame
import zstandard

#: `pg_backup_archiver.h`: the format byte of a custom archive, the two kinds
#: of data block, and what an entry says of its data's offset.
ARCH_CUSTOM = 1
BLK_DATA, BLK_BLOBS = 1, 3
OFFSET_NOT_SET, OFFSET_SET, OFFSET_NO_DATA = 1, 2, 3
#: `pg_backup.h`'s `teSection`.
SECTIONS = {1: "none", 2: "pre-data", 3: "data", 4: "post-data"}
#: `common/compression.h`'s `pg_compress_algorithm`, which 1.15's header names.
METHODS = {0: "none", 1: "gzip", 2: "lz4", 3: "zstd"}
#: The archive versions `pg_dump` 13 to 19 write.
VERSIONS = ((1, 14, 0), (1, 15, 0), (1, 16, 0))


class Malformed(ValueError):
    """The bytes are not a custom archive of a version this reads, or end
    where one does not."""


class Truncated(Malformed):
    """The bytes end inside a value."""


@dataclass(frozen=True)
class Entry:
    """One entry of the table of contents, in `WriteToc`'s field order."""

    dump_id: int
    had_dumper: bool
    table_oid: str
    oid: str
    tag: str
    desc: str
    section: int
    defn: bytes | None
    #: Where `defn`'s bytes start in the file.
    defn_at: int
    drop: bytes | None
    copy: bytes | None
    namespace: str | None
    tablespace: str | None
    table_am: str | None
    #: From 1.16 alone.
    relkind: int | None
    owner: str | None
    with_oids: str | None
    dependencies: tuple[int, ...]
    offset_state: int
    offset: int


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
class Archive:
    version: tuple[int, int, int]
    int_size: int
    offset_size: int
    format: int
    method: str
    #: The level 1.14 states in place of a method; None from 1.15.
    level: int | None
    #: `struct tm`'s seconds to `tm_isdst`, in the writer's time zone.
    created: tuple[int, ...]
    database: str | None
    server_version: str | None
    dump_version: str | None
    toc_at: int
    toc_end: int
    entries: tuple[Entry, ...]
    blocks: tuple[DataBlock, ...] = field(repr=False)

    def entry(self, dump_id: int) -> Entry:
        return next(e for e in self.entries if e.dump_id == dump_id)

    def plaintext(self, stream: Stream) -> bytes:
        return decompress(self.method, stream.stored())


class _Reader:
    def __init__(self, data: bytes) -> None:
        self.data = data
        self.at = 0
        self.int_size = 0

    def take(self, n: int) -> bytes:
        if self.at + n > len(self.data):
            raise Truncated(f"{n} bytes at {self.at}, the file ending at {len(self.data)}")
        out = self.data[self.at : self.at + n]
        self.at += n
        return out

    def byte(self) -> int:
        return self.take(1)[0]

    def int(self) -> int:
        """`WriteInt`: a sign byte, then the magnitude, least byte first."""
        at, sign = self.at, self.byte()
        if sign not in (0, 1):
            raise Malformed(f"sign byte {sign} at {at}")
        value = int.from_bytes(self.take(self.int_size), "little")
        return -value if sign else value

    def bytes(self) -> bytes | None:
        """`WriteStr`: a length, then that many bytes; -1 is a null."""
        at, n = self.at, self.int()
        if n < -1:
            raise Malformed(f"string length {n} at {at}")
        return None if n == -1 else self.take(n)

    def str(self) -> str | None:
        value = self.bytes()
        return None if value is None else value.decode()


def _entry(r: _Reader, version: tuple[int, int, int], offset_size: int) -> Entry:
    dump_id, had_dumper = r.int(), r.int()
    table_oid, oid, tag, desc = r.str(), r.str(), r.str(), r.str()
    section = r.int()
    if None in (table_oid, oid, tag, desc) or section not in SECTIONS or had_dumper not in (0, 1):
        raise Malformed(f"entry {dump_id}, ending before {r.at}")
    defn_at = r.at + 1 + r.int_size
    defn, drop, copy = r.bytes(), r.bytes(), r.bytes()
    namespace, tablespace, table_am = r.str(), r.str(), r.str()
    relkind = r.int() if version >= (1, 16, 0) else None
    owner, with_oids = r.str(), r.str()
    dependencies = []
    while (dependency := r.str()) is not None:
        if not dependency.lstrip("-").isdecimal():
            raise Malformed(f"entry {dump_id}: dependency {dependency!r}, ending before {r.at}")
        dependencies.append(int(dependency))
    state = r.byte()
    return Entry(
        dump_id=dump_id,
        had_dumper=bool(had_dumper),
        table_oid=table_oid,
        oid=oid,
        tag=tag,
        desc=desc,
        section=section,
        defn=defn,
        defn_at=defn_at,
        drop=drop,
        copy=copy,
        namespace=namespace,
        tablespace=tablespace,
        table_am=table_am,
        relkind=relkind,
        owner=owner,
        with_oids=with_oids,
        dependencies=tuple(dependencies),
        offset_state=state,
        offset=int.from_bytes(r.take(offset_size), "little"),
    )


def _blocks(r: _Reader) -> list[DataBlock]:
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
    r = _Reader(data)
    if r.take(5) != b"PGDMP":
        raise Malformed("no PGDMP magic")
    version = (r.byte(), r.byte(), r.byte())
    if version not in VERSIONS:
        raise Malformed(f"archive version {version}")
    r.int_size = r.byte()
    offset_size, fmt = r.byte(), r.byte()
    if fmt != ARCH_CUSTOM:
        raise Malformed(f"archive format {fmt}")
    level = None
    if version >= (1, 15, 0):
        method = METHODS.get(r.byte(), "unknown")
    else:
        level = r.int()
        method = "gzip" if level else "none"
    created = tuple(r.int() for _ in range(7))
    database, server_version, dump_version = r.str(), r.str(), r.str()
    toc_at = r.at
    entries = tuple(_entry(r, version, offset_size) for _ in range(r.int()))
    toc_end = r.at
    return Archive(
        version=version,
        int_size=r.int_size,
        offset_size=offset_size,
        format=fmt,
        method=method,
        level=level,
        created=created,
        database=database,
        server_version=server_version,
        dump_version=dump_version,
        toc_at=toc_at,
        toc_end=toc_end,
        entries=entries,
        blocks=tuple(_blocks(r)),
    )


def decompress(method: str, stored: bytes) -> bytes:
    """`stored` decompressed, refused unless it is one zlib stream, one lz4
    frame or one zstd frame, whole and followed by nothing."""
    if method == "none":
        return stored
    if method == "gzip":
        decoder = zlib.decompressobj()
    elif method == "lz4":
        decoder = lz4.frame.LZ4FrameDecompressor()
    elif method == "zstd":
        decoder = zstandard.ZstdDecompressor().decompressobj()
    else:
        raise Malformed(f"compression method {method}")
    try:
        out = decoder.decompress(stored)
    except (zlib.error, RuntimeError, zstandard.ZstdError) as e:
        raise Malformed(f"{method}: {e}") from e
    if not decoder.eof or decoder.unused_data:
        raise Malformed(f"{method}: not one whole stream")
    return out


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
    level = "" if archive.level is None else f" (level {archive.level})"
    lines = [
        f"  version {'.'.join(map(str, archive.version))}, integers of {archive.int_size} bytes, offsets of "
        f"{archive.offset_size}, {archive.method}{level}, database {archive.database}, server "
        f"{archive.server_version}, pg_dump {archive.dump_version}",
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
        name = " ".join(x for x in (e.namespace or "-", e.tag, e.owner) if x)
        lines.append(f"  {e.dump_id}; {e.table_oid} {e.oid} {e.desc} {name} [{SECTIONS[e.section]}]{data}")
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
