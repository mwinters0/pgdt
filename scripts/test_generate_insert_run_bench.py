"""Tests for generate_insert_run_bench.py: one `INSERT` a row, and under
`--held-every` a held unit's literal of short lines among them, the rows
between the default output's own."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

import generate_insert_run_bench as gen

MIB = 1 << 20


def _statements(held_every: int = 0, held_bytes: int = 0, size: int = 2 * MIB) -> list[str]:
    """The run's statements, each with its `;\\n`, from a seeded file."""
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "run.sql"
        gen.generate(out, size, 42, held_every, held_bytes)
        text = out.read_text()
    rest = text.partition("Type: TABLE DATA;")[2]
    body = rest.partition("--\n\n")[2].partition("\n--\n-- Name: post_insert_marker")[0]
    statements = body.split(";\n")
    assert statements[-1] == "", statements[-1][:80]
    return [s + ";\n" for s in statements[:-1]]


class GenerateInsertRunBench(unittest.TestCase):
    def test_every_statement_is_one_insert_of_one_tuple(self):
        for statement in _statements():
            with self.subTest(statement=statement[:60]):
                self.assertTrue(statement.startswith(f"INSERT INTO {gen.TABLE} VALUES ("))
                self.assertEqual(statement.count("\n"), 1)

    def test_a_held_unit_replaces_only_its_rows_long_text(self):
        # The scan-throughput figures' input is the default output: a held
        # unit's row keeps every other value, and every other row is the
        # default's byte for byte.
        plain = _statements(size=6 * MIB)
        held = _statements(held_every=1000, held_bytes=2 * MIB, size=6 * MIB)
        self.assertGreater(len(plain), 2000)
        for i, (a, b) in enumerate(zip(plain, held)):
            with self.subTest(row=i + 1):
                if (i + 1) % 1000:
                    self.assertEqual(a, b)
                else:
                    self.assertEqual(a.rpartition(", ")[0], b.rpartition(", '")[0])

    def test_a_held_unit_is_a_literal_of_short_lines_past_a_chunk(self):
        held = [s for s in _statements(held_every=1000, held_bytes=2 * MIB, size=6 * MIB) if s.count("\n") > 1]
        self.assertGreaterEqual(len(held), 1)
        for statement in held:
            literal = statement.rpartition(", '")[2].removesuffix("');\n")
            # No quote inside, so the literal is written as is and closes on
            # the statement's last line.
            self.assertNotIn("'", literal)
            lines = literal.split("\n")
            self.assertGreater(len(literal), MIB)
            self.assertEqual({len(ln) + 1 for ln in lines[:-1]}, {gen.HELD_LINE_BYTES})
            self.assertEqual(len(lines[-1]) + 1, gen.HELD_LINE_BYTES)


if __name__ == "__main__":
    unittest.main()
