#!/usr/bin/env python3
"""A `pg_dump --format=directory` or `--format=tar` archive read apart: the same
files, one a file of a directory and the other a member of a tar.

The check behind the fixtures `generate_fixtures.py` writes as `<flag-set>.dir`
and `<flag-set>.tar` and behind the entries of
`docs/design/postgres-invariants.md` about the two formats:
`test_directory_archive` holds every committed one to I115 to I117 and I119, and
`test_archive_contents` to what they share with a custom archive. `toc.dat` is
read by `archive_contents.py`, which says what both refuse and why neither
shares code with `pgdt`. A tar's headers are read here rather than by Python's
`tarfile`, their fields being what I119 states.

A file is found as `pg_restore` finds one (I118), so an archive whose files
somebody compressed or decompressed by hand reads as it did before.

It holds the whole archive in memory, so it is for fixtures, not for dumps.

Usage:

    cd scripts
    uv run directory_archive.py ../fixtures/18/edge_cases/directory.dir [...]
    uv run directory_archive.py --entries ../fixtures/18/edge_cases/tar.tar
    uv run python -m unittest test_directory_archive
"""

from __future__ import annotations

import argparse
import io
import tarfile
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path

import archive_contents
from archive_contents import ARCH_TAR, Contents, Entry, Malformed, Reader, Truncated

TOC = "toc.dat"
#: The names `pg_restore` tries for a file after its own, in its order, and how
#: each is compressed.
SUFFIXES = {"": "none", ".gz": "gzip", ".lz4": "lz4", ".zst": "zstd"}
#: `pgtar.h`'s `TAR_BLOCK_SIZE`.
BLOCK = 512


@dataclass(frozen=True)
class FileArchive(Contents):
    """An archive of files, each by the name it is stored under."""

    files: dict[str, bytes] = field(repr=False)

    def stored(self, name: str) -> str | None:
        """The name the file an entry calls `name` is stored under."""
        return find(self.files, name)

    def plaintext(self, name: str) -> bytes:
        return read(self.files, name)

    def listing(self, entry: Entry) -> str:
        """The name of a `BLOBS` entry's listing: the entry's own in a
        directory, and in a tar, whose entry names no member, `pg_dump`'s."""
        if self.stored(entry.filename) is not None:
            return entry.filename
        return listing_name(self.version, entry.dump_id)

    def large_objects(self, entry: Entry) -> list[tuple[int, str]]:
        """Each object a `BLOBS` entry's listing holds: its OID and file."""
        lines = self.plaintext(self.listing(entry)).decode().splitlines()
        return [(int(oid), name) for oid, name in (line.split(" ") for line in lines)]

    def tables(self) -> Iterator[tuple[Entry, bytes]]:
        """Each `TABLE DATA` entry and its file's plaintext."""
        for entry in self.entries:
            if entry.desc == "TABLE DATA":
                yield entry, self.plaintext(entry.filename)


@dataclass(frozen=True)
class Member:
    """One member of a tar: where its header lies, and its header's fields."""

    at: int
    name: str
    size: int
    mode: int
    uid: int
    gid: int
    kind: bytes
    magic: bytes
    owner: str
    group: str
    #: The size as its field states it: octal, or past 8 GiB base 256.
    size_field: bytes

    @property
    def data_at(self) -> int:
        return self.at + BLOCK

    @property
    def end(self) -> int:
        """Where the next member's header lies."""
        return self.data_at + -(-self.size // BLOCK) * BLOCK


@dataclass(frozen=True)
class TarArchive(FileArchive):
    members: tuple[Member, ...] = field(repr=False)
    #: What lies after the last member.
    trailer: bytes = field(repr=False)


def find(files: dict[str, bytes], name: str) -> str | None:
    return next((name + suffix for suffix in SUFFIXES if name + suffix in files), None)


def read(files: dict[str, bytes], name: str) -> bytes:
    """The plaintext of the file an entry calls `name`."""
    if (stored := find(files, name)) is None:
        raise Malformed(f"no file {name}")
    return archive_contents.decompress(SUFFIXES[stored.removeprefix(name)], files[stored])


def listing_name(version: tuple[int, int, int], dump_id: int) -> str:
    """What `pg_dump` calls a `BLOBS` entry's listing."""
    return f"blobs_{dump_id}.toc" if version >= (1, 16, 0) else "blobs.toc"


def _contents(files: dict[str, bytes]) -> Contents:
    toc = Reader(read(files, TOC))
    contents = archive_contents.read(toc, ARCH_TAR)
    if contents.toc_end != len(toc.data):
        raise Malformed(f"{TOC} goes on past its last entry, at {contents.toc_end}")
    return contents


def parse_directory(files: dict[str, bytes]) -> FileArchive:
    """The directory archive of these files, each by its name."""
    return FileArchive(**vars(_contents(files)), files=files)


def number(stored: bytes) -> int:
    """`read_tar_number`: octal, or base 256 behind a byte of 0x80."""
    if stored[0] == 0x80:
        return int.from_bytes(stored[1:], "big")
    digits = stored.rstrip(b" \0")
    if not digits or digits.strip(b"01234567"):
        raise Malformed(f"tar number {stored!r}")
    return int(digits, 8)


def _text(stored: bytes) -> str:
    """A string field, ended by a zero byte or by the field's width."""
    return stored.split(b"\0", 1)[0].decode()


def members(data: bytes) -> tuple[tuple[Member, ...], int]:
    """A tar's members and where the last one ends, each header's checksum
    compared. A file ending inside a member, or after one with no block of
    zeros, is `Truncated`."""
    out, at = [], 0
    while (header := data[at : at + BLOCK]) != bytes(BLOCK):
        if len(header) < BLOCK:
            raise Truncated(f"a tar header at {at}, the file ending at {len(data)}")
        if number(header[148:156]) != sum(header) - sum(header[148:156]) + 8 * ord(" "):
            raise Malformed(f"the checksum of the tar header at {at}")
        member = Member(
            at=at,
            name=_text(header[:100]),
            size=number(header[124:136]),
            mode=number(header[100:108]),
            uid=number(header[108:116]),
            gid=number(header[116:124]),
            kind=header[156:157],
            magic=header[257:265],
            owner=_text(header[265:297]),
            group=_text(header[297:329]),
            size_field=header[124:136],
        )
        if member.end > len(data):
            raise Truncated(f"member {member.name} at {at}, the file ending at {len(data)}")
        out.append(member)
        at = member.end
    return tuple(out), at


def parse_tar(data: bytes) -> TarArchive:
    """The tar archive `data` holds, whole."""
    found, end = members(data)
    files = {m.name: data[m.data_at : m.data_at + m.size] for m in found}
    return TarArchive(**vars(parse_directory(files)), members=found, trailer=data[end:])


def unpack(data: bytes) -> dict[str, bytes]:
    """The files of a directory archive handed over as a tar of its contents,
    which is how one leaves the container that wrote it: `tar`'s own, no
    `--format=tar` archive."""
    files = {}
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as tar:
        for member in tar:
            name = member.name.removeprefix("./")
            if member.isdir() and name == ".":
                continue
            if not member.isfile() or "/" in name:
                raise Malformed(f"{member.name} in a directory archive")
            files[name] = tar.extractfile(member).read()
    return files


def load(path: Path) -> FileArchive:
    """The archive at `path`: a directory's, or a tar's."""
    if path.is_dir():
        return parse_directory({p.name: p.read_bytes() for p in sorted(path.iterdir())})
    return parse_tar(path.read_bytes())


def describe(archive: FileArchive) -> str:
    """The archive in a few lines: its header, its entries, and its files."""
    with_file = sum(bool(e.filename) for e in archive.entries)
    lines = [
        archive_contents.describe(archive),
        f"  {len(archive.entries)} entries, {with_file} naming a file; {len(archive.files)} files, "
        f"{sum(map(len, archive.files.values()))} bytes",
    ]
    if isinstance(archive, TarArchive):
        lines.append(f"  members in order: {' '.join(m.name for m in archive.members)}")
    return "\n".join(lines)


def describe_entries(archive: FileArchive) -> str:
    """A line an entry: what `pg_restore -l` names it by, its section, the file
    it names and the one that is stored."""
    lines = []
    for e in archive.entries:
        data = ""
        if e.filename:
            stored = archive.stored(e.filename)
            data = f"; {e.filename}, " + (f"{stored} of {len(archive.files[stored])} bytes" if stored else "not there")
        lines.append(f"{archive_contents.describe_entry(e)}{data}")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("archives", nargs="+", type=Path, metavar="ARCHIVE")
    parser.add_argument("--entries", action="store_true", help="list each archive's entries too")
    args = parser.parse_args()
    for path in args.archives:
        archive = load(path)
        print(path)
        print(describe(archive))
        if args.entries:
            print(describe_entries(archive))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
