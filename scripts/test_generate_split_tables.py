"""Tests for generate_split_tables.py: a one-table dump's rows dealt in order
into several tables, the first holding half."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

import generate_perf_data as perf
import generate_split_tables as gen


def _blocks(data: bytes) -> list[tuple[bytes, list[bytes]]]:
    """Each `COPY` block's table and rows, in order."""
    blocks, rows = [], None
    for line in data.splitlines(keepends=True):
        if rows is None:
            if line.startswith(b"COPY "):
                rows = []
                blocks.append((line.split(b" ")[1], rows))
        elif line == gen.COPY_END:
            rows = None
        else:
            rows.append(line)
    return blocks


class SplitTables(unittest.TestCase):
    TABLES = 5

    def setUp(self):
        with tempfile.TemporaryDirectory() as tmp:
            source, out = Path(tmp) / "control.sql", Path(tmp) / "split.sql"
            perf.generate(source, 1 << 20, 42, arrays=False, composites=False)
            gen.split(source, out, self.TABLES)
            self.source, self.out = source.read_bytes(), out.read_bytes()

    def test_the_rows_are_the_source_s_in_its_order(self):
        ((_, rows),) = _blocks(self.source)
        dealt = [row for _, block in _blocks(self.out) for row in block]
        self.assertEqual(dealt, rows)

    def test_each_table_is_declared_ahead_of_the_first_block(self):
        names = [name for name, _ in _blocks(self.out)]
        self.assertEqual(names, [gen.table_name(at) for at in range(self.TABLES)])
        self.assertEqual(names[0], perf.TABLE.encode())
        head = self.out[: self.out.index(b"COPY ")]
        for name in names:
            self.assertEqual(head.count(b"CREATE TABLE " + name + b" (\n"), 1)
        self.assertEqual(head.count(b"CREATE TABLE "), self.TABLES)

    def test_the_first_holds_half_and_the_rest_equal_shares(self):
        sizes = [sum(map(len, rows)) for _, rows in _blocks(self.out)]
        longest = max(len(row) for _, rows in _blocks(self.out) for row in rows)
        half = len(self.source) // 2
        self.assertLessEqual(abs(sizes[0] - half), longest)
        for size in sizes[1:-1]:
            self.assertLessEqual(abs(size - half // (self.TABLES - 1)), longest)
        self.assertGreater(sizes[-1], 0)

    def test_a_source_of_another_shape_is_refused(self):
        create, copy = b"CREATE TABLE public.perf (\n    id integer\n);\n\n", b"COPY public.perf (id) FROM stdin;\n"
        rows = [b"%d\n" % n for n in range(40)]
        size = sum(map(len, rows))
        good = [create, copy, *rows, gen.COPY_END]
        self.assertEqual(sum(1 for line in gen.split_lines(good, size, 2) if line in rows), len(rows))
        for lines, why in (
            ([create], "no COPY block"),
            ([create, b"CREATE INDEX i ON t (a);\n", copy, *rows, gen.COPY_END], "beside its one table"),
            ([create, copy, *rows], "never ends"),
            ([*good, copy, *rows, gen.COPY_END], "behind its one COPY block"),
            ([create, copy, rows[0], gen.COPY_END], "fill 1 of 2 tables"),
        ):
            with self.subTest(why=why), self.assertRaisesRegex(SystemExit, why):
                list(gen.split_lines(lines, size, 2))
        with self.assertRaises(ValueError):
            list(gen.split_lines(good, size, 1))


if __name__ == "__main__":
    unittest.main()
