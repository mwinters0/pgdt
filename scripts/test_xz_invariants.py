#!/usr/bin/env python3
"""Unit tests for xz_invariants.py, run with
`uv run python -m unittest test_xz_invariants`.

As for `test_timescaledb_invariants`: each failing case breaks exactly one
thing and asserts the failure names it, beside cases asserting what parses and
what passes, and `ThisRepo` holds the tree's markers to the invariants and
asserts the population is not empty.
"""

from __future__ import annotations

import io
import subprocess
import tempfile
import unittest
from pathlib import Path

import xz_invariants as xz

MARK = "xz" + ": "

INVARIANTS = """# `.xz` invariants we rely on

Prose naming `XZ1` and `some_fn`, outside every entry.

---

## XZ1 — a thing the format states

**Claim.** It states it.

**Relied on by:** `decisions/xz.md`, "D221" — a `-T4` file:
`read_thing` and `BlockDecode::read` (`pgdt-xz-seek`'s `decode.rs`).

**Re-verify:** `grep -n not_a_site file`.

---

## XZ2 — another

**Relied on by:** `write_answers`.
"""

RUST = f"""/// Reads a thing.
// {MARK}XZ1 — attached.
pub fn read_thing() {{}}

impl BlockDecode {{
    fn read(&self) -> u8 {{
        // {MARK}XZ1 — inside.
        1
    }}
}}

fn write_answers() {{
    // {MARK}XZ2 — inside.
}}
"""


class Parsing(unittest.TestCase):
    def test_a_site_is_a_bare_identifier_or_a_path_ending_in_one(self):
        entries = xz.sites(INVARIANTS)
        self.assertEqual(entries["XZ1"], {"read_thing", "read"})
        self.assertEqual(entries["XZ2"], {"write_answers"})


class Reconciling(unittest.TestCase):
    def repo(self, files: dict[str, str]) -> Path:
        root = Path(tempfile.mkdtemp())
        for rel, text in files.items():
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            (root / rel).write_text(text)
        subprocess.run(["git", "init", "-q"], cwd=root, check=True)
        return root

    def run_check(self, files: dict[str, str]) -> tuple[int, str]:
        base = {"docs/design/xz-invariants.md": INVARIANTS}
        out = io.StringIO()
        code = xz.check(self.repo(base | files), out=out)
        return code, out.getvalue()

    def test_markers_at_listed_sites_resolve(self):
        code, out = self.run_check({"crate/src/decode.rs": RUST})
        self.assertEqual(code, 0, out)
        self.assertIn("3 marker(s)", out)

    def test_a_site_the_invariant_does_not_list_is_caught(self):
        code, out = self.run_check(
            {"crate/src/decode.rs": RUST + f"fn unlisted() {{\n    // {MARK}XZ1\n}}\n"}
        )
        self.assertEqual(code, 1)
        self.assertIn("`unlisted`", out)

    def test_a_listed_site_no_marker_marks_is_caught(self):
        code, out = self.run_check({"crate/src/decode.rs": RUST.split("fn write_answers")[0]})
        self.assertEqual(code, 1)
        self.assertIn("names `write_answers`", out)

    def test_a_marker_naming_no_invariant_is_caught(self):
        code, out = self.run_check(
            {"crate/src/decode.rs": RUST + f"// {MARK}XZ9\nfn read_thing() {{}}\n"}
        )
        self.assertEqual(code, 1)
        self.assertIn("XZ9", out)

    def test_a_marker_with_no_function_is_caught(self):
        code, out = self.run_check(
            {"crate/src/decode.rs": RUST + f"// {MARK}XZ1\nconst X: u8 = 1;\n"}
        )
        self.assertEqual(code, 1)
        self.assertIn("no function", out)

    def test_a_marker_outside_a_rust_file_is_not_a_site(self):
        code, out = self.run_check({
            "crate/src/decode.rs": RUST,
            "docs/design/x.md": f"`{MARK}XZ1`\n",
            "scripts/x.py": f"# {MARK}XZ1\ndef unlisted():\n    pass\n",
        })
        self.assertEqual(code, 0, out)


class ThisRepo(unittest.TestCase):
    """The tree's markers, held to the invariants they name."""

    def test_every_marker_resolves_both_ways(self):
        out = io.StringIO()
        self.assertEqual(xz.check(out=out), 0, out.getvalue())

    def test_the_population_is_not_empty(self):
        found = xz.markers(xz.REPO, xz.upstream.tracked_files(xz.REPO))
        self.assertTrue(found)


if __name__ == "__main__":
    unittest.main()
