#!/usr/bin/env python3
"""Tests for directory_archive.py, run with
`uv run python -m unittest test_directory_archive`.

Two halves. The reader's own, over archives built a field at a time; and the
committed ones', which hold every `<flag-set>.dir` and `<flag-set>.tar` at every
major to what `docs/design/postgres-invariants.md` says of the two formats (I115
to I117 and I119). What they share with a custom archive is
`test_archive_contents`'s. The second half is those invariants' re-verification:
a new major's archives join it by being generated. What `pg_restore` reads of an
archive somebody changed (I118, I120, I121) is re-verified by running it.
"""

from __future__ import annotations

import dataclasses
import gzip
import io
import tarfile
import unittest

import archive_contents as ac
import directory_archive as da
import generate_fixtures as gf
from test_archive_contents import committed, each, entry, header, integer


def toc(*entries: bytes, version: tuple[int, int, int] = (1, 16, 0)) -> bytes:
    return header(version, fmt=ac.ARCH_TAR) + integer(len(entries)) + b"".join(entries)


def tar(files: dict[str, bytes], format: int = tarfile.USTAR_FORMAT) -> bytes:
    """A tar of these files somebody else made, ended in two blocks of zeros
    and whatever Python pads to."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w", format=format) as t:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            t.addfile(info, io.BytesIO(data))
    return out.getvalue()


class Files(unittest.TestCase):
    def test_a_file_is_found_under_its_name_then_each_suffix_in_order(self):
        names = ["5.dat.zst", "5.dat.lz4", "5.dat.gz", "5.dat"]
        files: dict[str, bytes] = {}
        self.assertIsNone(da.find(files, "5.dat"))
        for name in names:
            files[name] = b""
            self.assertEqual(da.find(files, "5.dat"), name)

    def test_how_a_file_is_compressed_is_its_name_s_to_say(self):
        # The header states no compression, and `toc.dat` is compressed too.
        contents = toc(entry(5, filename=b"5.dat"))
        for files in ({"toc.dat": contents, "5.dat": b"rows"}, {"toc.dat.gz": gzip.compress(contents), "5.dat.gz": gzip.compress(b"rows")}):
            with self.subTest(files=list(files)):
                archive = da.parse_directory(files)
                self.assertEqual([(e.tag, data) for e, data in archive.tables()], [("t5", b"rows")])

    def test_a_missing_file_and_a_toc_going_on_are_refused(self):
        with self.assertRaises(ac.Malformed):
            list(da.parse_directory({"toc.dat": toc(entry(5, filename=b"5.dat"))}).tables())
        with self.assertRaises(ac.Malformed):
            da.parse_directory({"toc.dat": toc() + b"\0"})

    def test_a_listing_the_entry_does_not_name_is_looked_for_as_pg_dump_names_it(self):
        blobs = entry(9, desc=b"BLOBS", filename=b"9.dat")
        for named in ("9.dat", "blobs_9.toc"):
            with self.subTest(listing=named):
                archive = da.parse_directory({"toc.dat": toc(blobs), named: b"16400 blob_16400.dat\n"})
                (e,) = archive.entries
                self.assertEqual(archive.listing(e), named)
                self.assertEqual(archive.large_objects(e), [(16400, "blob_16400.dat")])
        self.assertEqual(da.listing_name((1, 15, 0), 9), "blobs.toc")

    def test_a_directory_leaves_its_container_as_a_tar_of_its_files(self):
        out = io.BytesIO()
        with tarfile.open(fileobj=out, mode="w") as t:
            for name, kind in ((".", tarfile.DIRTYPE), ("./toc.dat", tarfile.REGTYPE)):
                info = tarfile.TarInfo(name)
                info.type = kind
                t.addfile(info)
        self.assertEqual(da.unpack(out.getvalue()), {"toc.dat": b""})
        with self.assertRaises(ac.Malformed):
            da.unpack(tar({"sub/toc.dat": b""}))


class Tar(unittest.TestCase):
    FILES = {"toc.dat": b"", "5.dat": b"x" * 512, "6.dat": b"y" * 513}

    def test_members_tile_the_file_by_blocks_of_512(self):
        found, end = da.members(tar(self.FILES))
        self.assertEqual([(m.name, m.at, m.size) for m in found], [("toc.dat", 0, 0), ("5.dat", 512, 512), ("6.dat", 1536, 513)])
        self.assertEqual(end, 3072)

    def test_a_size_is_octal_or_base_256(self):
        self.assertEqual(da.number(b"00000000012 "), 10)
        self.assertEqual(da.number(b"\x80" + (2**33).to_bytes(11, "big")), 2**33)
        for field in (b"        ", b"00000009 ", b"-0000001 "):
            with self.subTest(field=field):
                with self.assertRaises(ac.Malformed):
                    da.number(field)

    def test_a_cut_or_a_header_that_does_not_sum_is_refused(self):
        whole = tar(self.FILES)
        for end in (100, 1024 + 100, 1536, 1536 + 512 + 100, 3072):
            with self.subTest(end=end):
                with self.assertRaises(ac.Truncated):
                    da.members(whole[:end])
        with self.assertRaises(ac.Malformed):
            da.members(b"u" + whole[1:])


class Committed(unittest.TestCase):
    """Every committed directory and tar, held to the invariant each test
    names."""

    def test_i115_the_toc_is_the_custom_archive_s_but_for_an_entry_s_last_field(self):
        # Whole, so the three are of one load, which the OIDs and the dump IDs
        # follow: regenerated together or not at all.
        def alike(e: ac.Entry) -> ac.Entry:
            return dataclasses.replace(e, defn_at=0, offset_state=None, offset=None, filename=None)

        for _, _, flags, path, archive in each("directory", "tar"):
            with self.subTest(archive=path):
                custom = "custom-inserts" if flags.twin == "inserts" else "custom"
                other = committed(path.with_name(f"{custom}.dump"))
                self.assertEqual(list(map(alike, archive.entries)), list(map(alike, other.entries)))

    def test_i115_an_entry_names_a_file_where_it_has_data(self):
        for version, _, flags, path, archive in each("directory", "tar"):
            with self.subTest(archive=path):
                for e in archive.entries:
                    name = f"{e.dump_id}.dat" if e.had_dumper else ""
                    if e.desc == "BLOBS" and flags.format == "directory":
                        name = "blobs.toc" if version < 17 else f"blobs_{e.dump_id}.toc"
                    self.assertEqual(e.filename, name)

    def test_i116_a_directory_is_its_toc_and_a_file_an_entry(self):
        suffixes = {codec: suffix for suffix, codec in da.SUFFIXES.items()}
        # gzip's: deflate, no flag, so no name, no time, and the system's byte.
        # lz4's and zstd's: no size and no check, as I105's are.
        magic = {
            "gzip": b"\x1f\x8b\x08\0\0\0\0\0\0\x03",
            "lz4": b"\x04\x22\x4d\x18\x40\x40",
            "zstd": b"\x28\xb5\x2f\xfd\x00",
        }
        seen = set()
        for _, _, _, path, archive in each("directory"):
            with self.subTest(archive=path):
                plain, data = {"toc.dat"}, set()
                for e in archive.entries:
                    if e.desc == "BLOBS":
                        plain.add(e.filename)
                        data |= {name for _, name in archive.large_objects(e)}
                    elif e.filename:
                        data.add(e.filename)
                suffix = suffixes[archive.method]
                self.assertEqual(set(archive.files), plain | {name + suffix for name in data})
                for name in data:
                    archive.plaintext(name)
                    if suffix:
                        stored = archive.files[name + suffix]
                        self.assertTrue(stored.startswith(magic[archive.method]), stored[:10])
                        seen.add(archive.method)
        self.assertEqual(seen, set(magic))

    def test_i117_a_listing_names_each_object_s_file(self):
        entries: dict[int, int] = {}
        for version, schema, _, path, archive in each("directory", "tar"):
            blobs = [e for e in archive.entries if e.desc == "BLOBS"]
            if not blobs:
                continue
            with self.subTest(archive=path):
                custom = committed(path.with_name("custom.dump"))
                held = {
                    s.oid: custom.plaintext(s) for b in custom.blocks for s in b.streams if s.oid is not None
                }
                read = {}
                for e in blobs:
                    listing = archive.plaintext(da.listing_name(archive.version, e.dump_id))
                    objects = archive.large_objects(e)
                    self.assertEqual(listing, b"".join(b"%d blob_%d.dat\n" % (oid, oid) for oid, _ in objects))
                    read |= {oid: archive.plaintext(name) for oid, name in objects}
                self.assertEqual(read, held)
                entries[version] = len(blobs)
        self.assertEqual(set(entries), {int(v) for v in gf.ROUTINE_VERSIONS})

    def test_i119_a_tar_s_members_are_the_toc_each_entry_s_data_in_order_and_a_script(self):
        for _, _, _, path, archive in each("tar"):
            with self.subTest(archive=path):
                names = ["toc.dat"]
                for e in archive.entries:
                    if e.desc == "BLOBS":
                        names += [name for _, name in archive.large_objects(e)]
                        names.append(da.listing_name(archive.version, e.dump_id))
                    elif e.filename:
                        names.append(e.filename)
                self.assertEqual([m.name for m in archive.members], [*names, "restore.sql"])
                self.assertEqual(archive.trailer, bytes(2 * da.BLOCK))

    def test_i119_a_member_is_a_ustar_header_and_its_data_padded_with_zeros(self):
        for _, _, _, path, archive in each("tar"):
            data = path.read_bytes()
            with self.subTest(archive=path):
                self.assertEqual(archive.method, "none")
                for m in archive.members:
                    self.assertEqual((m.kind, m.magic), (b"0", b"ustar\x0000"))
                    self.assertEqual((m.mode, m.uid, m.gid, m.owner, m.group), (0o600, 0o4000, 0o2000, "postgres", "postgres"))
                    self.assertEqual(m.size_field, b"%011o " % m.size)
                    self.assertEqual(data[m.data_at + m.size : m.end].strip(b"\0"), b"")


if __name__ == "__main__":
    unittest.main()
