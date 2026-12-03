"""Tests for generate_xzseek_bench.py: one fixture of `pgdt-xz-seek`'s bench
corpus, copied out of the corpus the crate's builder keeps beside it."""

from __future__ import annotations

import re
import tempfile
import unittest
from pathlib import Path

import generate_xzseek_bench as gen


class Fixtures(unittest.TestCase):
    def test_every_fixture_a_figure_reads_is_one_the_crate_builds(self):
        source = (gen.REPO / "crates" / gen.PACKAGE / "src" / "bench.rs").read_text()
        built = set(re.findall(r'name: "([^"]+)"', source))
        self.assertTrue(built)
        self.assertEqual(set(gen.FIXTURES) - built, set())

    def test_the_hub_is_among_them(self):
        # Every `xzseek-*` figure reads the hub; the check axis's other arms
        # are `xzseek-checks`' alone.
        self.assertIn("ratio-19.xz", gen.FIXTURES)


class Generate(unittest.TestCase):
    def _builder(self, calls: list[list[str]]):
        """A builder that writes every fixture into the directory it is
        handed, each file its own name's bytes, and records its argv."""

        def run(argv, cwd, check):
            calls.append(argv)
            self.assertEqual(cwd, gen.REPO)
            self.assertTrue(check)
            corpus = Path(argv[-1])
            corpus.mkdir(parents=True, exist_ok=True)
            for name in gen.FIXTURES:
                (corpus / name).write_bytes(name.encode())

        return run

    def test_the_fixture_is_copied_out_of_the_corpus_beside_the_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "xzseek_hub.xz"
            calls: list[list[str]] = []
            gen.generate("ratio-19.xz", out, run=self._builder(calls))
            self.assertEqual(out.read_bytes(), b"ratio-19.xz")
            self.assertEqual(calls, [gen.builder_argv(Path(tmp) / gen.CORPUS_DIR)])
            # Only the output and the kept corpus: no partial copy left behind.
            self.assertEqual(sorted(p.name for p in Path(tmp).iterdir()), sorted([out.name, gen.CORPUS_DIR]))

    def test_the_builder_is_the_crates_bench_subcommand(self):
        argv = gen.builder_argv(Path("/c"))
        self.assertEqual(argv[:2], ["cargo", "run"])
        self.assertIn("--locked", argv)
        self.assertEqual(argv[argv.index("-p") + 1], gen.PACKAGE)
        self.assertEqual(argv[-3:], ["--", "bench", "/c"])

    def test_a_fixture_no_figure_reads_is_refused_before_anything_builds(self):
        calls: list[list[str]] = []
        with self.assertRaises(ValueError):
            gen.generate("blocks-1MiB.xz", Path("/nonexistent/out.xz"), run=self._builder(calls))
        self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main()
