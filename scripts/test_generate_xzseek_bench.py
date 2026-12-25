"""Tests for generate_xzseek_bench.py: one fixture of `pgdt-xz-seek`'s bench
corpus, copied out of the corpus the crate's builder keeps beside it."""

from __future__ import annotations

import re
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import generate_xzseek_bench as gen
from test_container_runtime import setUpModule, tearDownModule  # noqa: F401 -- runtimes by name, never asked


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
    CONTAINER = ["docker"]
    TAG = "pgdt-release:test"

    def setUp(self):
        prepared = unittest.mock.patch.object(gen.release, "prepare_state")
        prepared.start()
        self.addCleanup(prepared.stop)

    def _runner(self, calls: list[list[str]]):
        """A runner recording each argv, which writes every fixture into the
        corpus the builder's run names, each file its own name's bytes."""

        def run(argv, cwd, check):
            calls.append(argv)
            self.assertEqual(cwd, gen.REPO)
            self.assertTrue(check)
            if argv[-2:-1] == ["bench"]:
                corpus = Path(argv[-1])
                self.assertTrue(corpus.is_dir(), "the corpus exists before the run mounts it")
                for name in gen.FIXTURES:
                    (corpus / name).write_bytes(name.encode())

        return run

    def _generate(self, fixture: str, out: Path, calls: list[list[str]]) -> Path:
        return gen.generate(fixture, out, run=self._runner(calls), container=self.CONTAINER, tag=self.TAG)

    def test_the_fixture_is_copied_out_of_the_corpus_beside_the_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "xzseek_hub.xz"
            calls: list[list[str]] = []
            self._generate("ratio-19.xz", out, calls)
            self.assertEqual(out.read_bytes(), b"ratio-19.xz")
            corpus = Path(tmp) / gen.CORPUS_DIR
            self.assertEqual(
                calls,
                [gen.build_argv(self.CONTAINER, self.TAG), gen.builder_argv(corpus, self.CONTAINER, self.TAG)],
            )
            # Only the output and the kept corpus: no partial copy left behind.
            self.assertEqual(sorted(p.name for p in Path(tmp).iterdir()), sorted([out.name, gen.CORPUS_DIR]))

    def test_the_builder_is_built_in_the_image_under_its_limit(self):
        argv = gen.build_argv(self.CONTAINER, self.TAG)
        self.assertIn(self.TAG, argv)
        self.assertEqual(argv[argv.index("-m") + 1], gen.BUILD_MEMORY)
        cargo = argv[argv.index("--", argv.index(self.TAG)) + 1 :]
        self.assertEqual(cargo[:2], ["cargo", "build"])
        self.assertIn("--locked", cargo)
        self.assertIn("--release", cargo)
        self.assertEqual(cargo[cargo.index("-p") + 1], gen.PACKAGE)
        self.assertEqual(gen.BUILT.name, gen.PACKAGE)
        self.assertEqual(gen.BUILT.parent.name, "release")

    def test_the_builder_runs_in_the_image_the_corpus_mounted(self):
        corpus = Path(tempfile.mkdtemp())
        self.addCleanup(corpus.rmdir)
        argv = gen.builder_argv(corpus, self.CONTAINER, self.TAG)
        self.assertEqual(argv[-4:], [self.TAG, str(gen.BUILT), "bench", str(corpus)])
        self.assertEqual(argv[argv.index("-m") + 1], gen.BUILDER_MEMORY)
        self.assertIn(f"{corpus}:{corpus}", argv)

    def test_a_fixture_no_figure_reads_is_refused_before_anything_builds(self):
        calls: list[list[str]] = []
        with self.assertRaises(ValueError):
            self._generate("blocks-1MiB.xz", Path("/nonexistent/out.xz"), calls)
        self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main()
