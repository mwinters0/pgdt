#!/usr/bin/env python3
"""Unit tests for source_dirs.py, run with
`uv run python -m unittest test_source_dirs`.

The resolution against a synthetic environment, and the register against what
names it: `CONTRIBUTING.md`'s list, every `*_SOURCE_DIR` a checked-in file
writes but a record of what was, and the majors the fixtures are taken at.
"""

from __future__ import annotations

import io
import re
import subprocess
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

import generate_fixtures as gf
import source_dirs as sd

REPO = Path(__file__).resolve().parent.parent
NAME_RE = re.compile(r"\b[A-Z][A-Z0-9_]*_SOURCE_DIR\b")
REGISTERED = {s.var for s in sd.REGISTER}
#: What may name a variable nothing registers: a dated entry, which carries its
#: day's truth, and a phase's spec, which records intent and may say a variable
#: retires, being never edited to match the code. A slice's or phase's notes and
#: an inbox are read again and followed, so a pointer in one is checked.
RECORDS_WHAT_WAS = re.compile(
    r"docs/status/history/\d{4}-\d{2}-\d{2}\.md"
    r"|docs/design/roadmap-P\d+-(?!.*-(?:inbox|notes)\.md$)[^/]+\.md"
)


def contributing_section() -> str:
    text = (REPO / "CONTRIBUTING.md").read_text()
    start = text.index("### Source checkouts")
    end = text.find("\n## ", start)
    return text[start:] if end == -1 else text[start:end]


class Resolving(unittest.TestCase):
    def test_a_directory_resolves(self):
        with TemporaryDirectory() as tmp:
            env = {sd.TIMESCALEDB.var: tmp}
            self.assertIsNone(sd.problem(sd.TIMESCALEDB, env))
            self.assertEqual(sd.require(sd.TIMESCALEDB, "t", env), Path(tmp))
            self.assertEqual(sd.available(sd.TIMESCALEDB, "t", "x", env), Path(tmp))

    def test_unset_and_empty_are_unset(self):
        for env in ({}, {sd.TIMESCALEDB.var: ""}):
            with self.subTest(env=env):
                self.assertIn("is unset", sd.problem(sd.TIMESCALEDB, env))

    def test_a_path_to_no_directory_is_named(self):
        with TemporaryDirectory() as tmp:
            missing = str(Path(tmp) / "gone")
            self.assertIn("not a directory", sd.problem(sd.TIMESCALEDB, {sd.TIMESCALEDB.var: missing}))

    def test_require_stops_with_the_variable_and_the_list(self):
        with self.assertRaises(SystemExit) as stopped:
            sd.require(sd.postgres("16"), "prog", {})
        message = str(stopped.exception)
        self.assertIn("POSTGRES_16_SOURCE_DIR", message)
        self.assertIn(sd.LISTED_AT, message)

    def test_available_warns_loudly_and_names_what_it_skipped(self):
        err = io.StringIO()
        self.assertIsNone(sd.available(sd.postgres("13"), "prog", "the 13 register", {}, err))
        warning = err.getvalue()
        for needle in ("WARNING", "POSTGRES_13_SOURCE_DIR", "Skipped: the 13 register"):
            self.assertIn(needle, warning)

    def test_a_major_with_no_variable_is_refused(self):
        with self.assertRaises(KeyError):
            sd.postgres("12")

    def test_the_report_fails_only_on_a_variable_naming_no_directory(self):
        with TemporaryDirectory() as tmp:
            _, bad = sd.report({sd.TIMESCALEDB.var: tmp})
            self.assertFalse(bad)
            lines, bad = sd.report({sd.TIMESCALEDB.var: str(Path(tmp) / "gone")})
        self.assertTrue(bad)
        self.assertEqual(len(lines), len(sd.REGISTER))


class TheRegister(unittest.TestCase):
    def test_every_fixture_major_has_a_variable(self):
        self.assertLessEqual(set(gf.ROUTINE_VERSIONS), set(sd.POSTGRES_MAJORS))

    def test_contributing_lists_exactly_the_register(self):
        section = contributing_section()
        named = set(NAME_RE.findall(section))
        self.assertLessEqual(named, REGISTERED)
        first, last = sd.POSTGRES_MAJORS[0], sd.POSTGRES_MAJORS[-1]
        span = f"`POSTGRES_{first}_SOURCE_DIR` … `POSTGRES_{last}_SOURCE_DIR`"
        self.assertIn(span, section)
        others = {s.var for s in sd.REGISTER if not s.var.startswith("POSTGRES_")}
        self.assertLessEqual(others, named)

    def test_every_variable_a_checked_in_file_names_is_registered(self):
        files = subprocess.run(
            ["git", "ls-files", "-z"], cwd=REPO, check=True, capture_output=True
        ).stdout.decode().split("\0")
        unknown = {}
        for name in filter(None, files):
            if RECORDS_WHAT_WAS.fullmatch(name):
                continue
            path = REPO / name
            if path.is_symlink() or not path.is_file():
                continue
            try:
                text = path.read_text()
            except UnicodeDecodeError:
                continue
            for var in set(NAME_RE.findall(text)) - REGISTERED:
                unknown.setdefault(var, name)
        self.assertEqual(unknown, {}, "add each to source_dirs.REGISTER and CONTRIBUTING.md")

    def test_only_a_dated_entry_and_a_spec_record_what_was(self):
        cases = {
            "docs/status/history/2026-12-02.md": True,
            "docs/status/history/README.md": False,
            "docs/design/roadmap-P48-xz-seek-adoption.md": True,
            "docs/design/roadmap-P48.1-decisions-harvest-notes.md": False,
            "docs/design/roadmap-P48-xz-seek-adoption-notes.md": False,
            "docs/design/roadmap-P42-directory-tar-inbox.md": False,
            "docs/design/roadmap.md": False,
        }
        for name, exempt in cases.items():
            with self.subTest(name=name):
                self.assertEqual(bool(RECORDS_WHAT_WAS.fullmatch(name)), exempt)


if __name__ == "__main__":
    unittest.main()
