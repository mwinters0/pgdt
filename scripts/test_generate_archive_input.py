"""Tests for generate_archive_input.py: what surrounds the server and its `pg_dump`, which no test
starts -- the creation time pinned in an archive's header, and the check that its rows are the
source's."""

from __future__ import annotations

import io
import os
import shutil
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr
from pathlib import Path

import archive_contents
import custom_archive
import generate_archive_input as gen
import generate_perf_data as perf

FIXTURES = Path(__file__).resolve().parent.parent / "fixtures" / "18" / "edge_cases"
#: A committed archive of each method, by the image's major.
ARCHIVES = {"gzip": "custom.dump", "zstd": "custom-zstd.dump"}


class PinCreated(unittest.TestCase):
    def test_only_the_creation_time_moves(self):
        for method, name in ARCHIVES.items():
            with self.subTest(method=method), tempfile.TemporaryDirectory() as tmp:
                was = (FIXTURES / name).read_bytes()
                path = Path(tmp) / name
                path.write_bytes(was)
                gen.pin_created(path, method)
                now = path.read_bytes()
                at = len(gen.HEADER) + 1
                end = at + 5 * len(gen.CREATED)
                self.assertEqual(now[:at], was[:at])
                self.assertEqual(now[end:], was[end:])
                self.assertEqual(now[at:end], b"".join(map(gen.created_field, gen.CREATED)))
                # The archive still reads as the one it was, entry for entry.
                self.assertEqual(custom_archive.parse(now).entries, custom_archive.parse(was).entries)

    def test_each_field_reads_back(self):
        for value in (*gen.CREATED, -1, 70_000):
            with self.subTest(value=value):
                reader = archive_contents.Reader(gen.created_field(value))
                reader.int_size = 4
                self.assertEqual(reader.int(), value)

    def test_a_file_of_another_method_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "custom.dump"
            path.write_bytes((FIXTURES / ARCHIVES["gzip"]).read_bytes())
            with self.assertRaisesRegex(SystemExit, "archive opens"):
                gen.pin_created(path, "zstd")


class Rows(unittest.TestCase):
    """`ROWS` run by the shell over dumps differing by one thing."""

    ROW = "\t".join(f"{n}.5" for n in range(1, len(perf.COLUMNS) + 1))
    DUMP = f"-- a comment\nCOPY public.perf (id) FROM stdin;\n{ROW}\n\\.\n\nSELECT 1;\n"

    def _rows(self, dump: str, env: dict[str, str] | None = None) -> list[str]:
        ran = subprocess.run(["bash", "-c", gen.ROWS], input=dump, capture_output=True, text=True, check=True, env=env)
        return ran.stdout.split()

    def test_the_length_is_read_however_late_it_is_counted(self):
        copied = self.DUMP[self.DUMP.index("COPY") : self.DUMP.index("\nSELECT")]
        with tempfile.TemporaryDirectory() as tmp:
            for slow in ("wc", "sha256sum"):
                with self.subTest(slow=slow):
                    stub = Path(tmp) / slow / slow
                    stub.parent.mkdir()
                    stub.write_text(f'#!/bin/sh\nsleep 0.2\nexec {shutil.which(slow)} "$@"\n')
                    stub.chmod(0o755)
                    got = self._rows(self.DUMP, {**os.environ, "PATH": f"{stub.parent}:{os.environ['PATH']}"})
                    self.assertEqual(got, self._rows(self.DUMP))
                    self.assertEqual(got[1:], ["-", str(len(copied))])

    def _with(self, field: int, value: str) -> str:
        fields = self.ROW.split("\t")
        fields[field - 1] = value
        return self.DUMP.replace(self.ROW, "\t".join(fields))

    def test_what_surrounds_the_rows_is_not_read(self):
        self.assertEqual(self._rows(self.DUMP), self._rows(self.DUMP.replace("-- a comment\n", "SET a = b;\n")))

    def test_a_float_may_be_spelled_otherwise_in_as_many_bytes(self):
        self.assertEqual([perf.COLUMNS[n - 1][0] for n in gen.FLOAT_FIELDS], ["v_real", "v_double"])
        for field in gen.FLOAT_FIELDS:
            self.assertEqual(self._rows(self.DUMP), self._rows(self._with(field, f"{field}.4")))
            self.assertNotEqual(self._rows(self.DUMP), self._rows(self._with(field, f"{field}.45")))

    def test_any_other_field_a_row_and_a_statement_are_held(self):
        others = [n for n in range(1, len(perf.COLUMNS) + 1) if n not in gen.FLOAT_FIELDS]
        for field in others:
            self.assertNotEqual(self._rows(self.DUMP), self._rows(self._with(field, f"{field}.4")), field)
        self.assertNotEqual(
            self._rows(self.DUMP), self._rows(self.DUMP.replace("public.perf", "public.pref"))
        )
        two = self.DUMP.replace(self.ROW, f"{self.ROW}\n{self._with(1, '9.5').splitlines()[2]}")
        swapped = self.DUMP.replace(self.ROW, f"{self._with(1, '9.5').splitlines()[2]}\n{self.ROW}")
        self.assertNotEqual(self._rows(two), self._rows(swapped))


class Arguments(unittest.TestCase):
    def test_a_method_it_does_not_pin_is_refused(self):
        with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            gen.main(["--from-dump", "a.sql", "--method", "lz4", "out.dump"])


if __name__ == "__main__":
    unittest.main()
