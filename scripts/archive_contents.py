#!/usr/bin/env python3
"""What every `pg_dump` archive opens with, read apart: its header and its table
of contents, in whichever of the three archive formats holds them.

A custom archive opens with the two, a directory's `toc.dat` and a tar's first
member are the two and nothing else, and they differ in one field, an entry's
last (`docs/design/postgres-invariants.md`, I106, I107, I115). What follows them
is each format's own: `custom_archive.py`, `directory_archive.py`. It reads what
an archive of versions 1.14 to 1.16 holds and refuses another version, or a
structure that does not read, by raising `Malformed`, or a `ValueError` where a
string is no UTF-8, so a major writing another shape fails there rather than
being read as something it is not; a method it does not know is `unknown`, and
an offset's state is handed on as read.

It is no reader of `pgdt`'s and shares nothing with one: an independent reading
is what makes it a check, behind the fixtures `generate_fixtures.py` writes and
the tests holding them to those invariants. It holds what it reads whole in
memory, so it is for fixtures, not for dumps.

It is a library of the two readers above, with no command of its own.

    cd scripts
    uv run python -m unittest test_archive_contents
"""

from __future__ import annotations

import zlib
from dataclasses import dataclass

import lz4.frame
import zstandard

#: `pg_backup_archiver.h`: the format byte of a custom archive and of a tar,
#: which a directory's `toc.dat` states too, and what an entry of a custom one
#: says of its data's offset.
ARCH_CUSTOM, ARCH_TAR = 1, 3
OFFSET_NOT_SET, OFFSET_SET, OFFSET_NO_DATA = 1, 2, 3
#: `pg_backup.h`'s `teSection`.
SECTIONS = {1: "none", 2: "pre-data", 3: "data", 4: "post-data"}
#: `common/compression.h`'s `pg_compress_algorithm`, which 1.15's header names.
METHODS = {0: "none", 1: "gzip", 2: "lz4", 3: "zstd"}
#: The archive versions `pg_dump` 13 to 19 write.
VERSIONS = ((1, 14, 0), (1, 15, 0), (1, 16, 0))


class Malformed(ValueError):
    """The bytes are not an archive of a format and version this reads, or end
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
    #: A custom archive's alone: its data's offset and what it says of it.
    offset_state: int | None = None
    offset: int | None = None
    #: A directory's or a tar's alone: the file its data is in, empty for none.
    filename: str | None = None


@dataclass(frozen=True)
class Contents:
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

    def entry(self, dump_id: int) -> Entry:
        return next(e for e in self.entries if e.dump_id == dump_id)


class Reader:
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


def _entry(r: Reader, version: tuple[int, int, int], offset_size: int, fmt: int) -> Entry:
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
    state = offset = filename = None
    if fmt == ARCH_CUSTOM:
        state, offset = r.byte(), int.from_bytes(r.take(offset_size), "little")
    elif (filename := r.str()) is None:
        raise Malformed(f"entry {dump_id}: a null file name, ending before {r.at}")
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
        offset=offset,
        filename=filename,
    )


def read(r: Reader, fmt: int) -> Contents:
    """The header and table of contents `r` starts at, of an archive stating
    `fmt`, leaving `r` past them. Cut inside either, they are `Truncated`."""
    if r.take(5) != b"PGDMP":
        raise Malformed("no PGDMP magic")
    version = (r.byte(), r.byte(), r.byte())
    if version not in VERSIONS:
        raise Malformed(f"archive version {version}")
    r.int_size = r.byte()
    offset_size, stated = r.byte(), r.byte()
    if stated != fmt:
        raise Malformed(f"archive format {stated}")
    level = None
    if version >= (1, 15, 0):
        method = METHODS.get(r.byte(), "unknown")
    else:
        level = r.int()
        method = "gzip" if level else "none"
    created = tuple(r.int() for _ in range(7))
    database, server_version, dump_version = r.str(), r.str(), r.str()
    toc_at = r.at
    entries = tuple(_entry(r, version, offset_size, fmt) for _ in range(r.int()))
    return Contents(
        version=version,
        int_size=r.int_size,
        offset_size=offset_size,
        format=stated,
        method=method,
        level=level,
        created=created,
        database=database,
        server_version=server_version,
        dump_version=dump_version,
        toc_at=toc_at,
        toc_end=r.at,
        entries=entries,
    )


def decompress(codec: str, stored: bytes) -> bytes:
    """`stored` decompressed, refused unless it is one zlib stream, one gzip
    member, one lz4 frame or one zstd frame, whole and followed by nothing."""
    if codec == "none":
        return stored
    if codec == "zlib":
        decoder = zlib.decompressobj()
    elif codec == "gzip":
        decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)
    elif codec == "lz4":
        decoder = lz4.frame.LZ4FrameDecompressor()
    elif codec == "zstd":
        decoder = zstandard.ZstdDecompressor().decompressobj()
    else:
        raise Malformed(f"compression method {codec}")
    try:
        out = decoder.decompress(stored)
    except (zlib.error, RuntimeError, zstandard.ZstdError) as e:
        raise Malformed(f"{codec}: {e}") from e
    if not decoder.eof or decoder.unused_data:
        raise Malformed(f"{codec}: not one whole stream")
    return out


def describe(contents: Contents) -> str:
    """The header in a line."""
    level = "" if contents.level is None else f" (level {contents.level})"
    return (
        f"  version {'.'.join(map(str, contents.version))}, integers of {contents.int_size} bytes, offsets of "
        f"{contents.offset_size}, {contents.method}{level}, database {contents.database}, server "
        f"{contents.server_version}, pg_dump {contents.dump_version}"
    )


def describe_entry(entry: Entry) -> str:
    """The entry in a line: what `pg_restore -l` names it by, and its section."""
    name = " ".join(x for x in (entry.namespace or "-", entry.tag, entry.owner) if x)
    return f"  {entry.dump_id}; {entry.table_oid} {entry.oid} {entry.desc} {name} [{SECTIONS[entry.section]}]"
