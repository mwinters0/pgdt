"""Tests of `measurement.inputs`."""

from __future__ import annotations

import dataclasses
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import inputs
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class Stamps(unittest.TestCase):
    def test_the_input_stamp_changes_with_the_arguments(self):
        cfg = config.Config()
        self.assertNotEqual(
            inputs.input_stamp(inputs.INPUTS["control"], cfg),
            inputs.input_stamp(inputs.INPUTS["arrays"], cfg),
        )

    def test_the_input_stamp_changes_with_the_size(self):
        self.assertNotEqual(
            inputs.input_stamp(inputs.INPUTS["control"], config.Config(size_gib=3.0)),
            inputs.input_stamp(inputs.INPUTS["control"], config.Config(size_gib=1.0)),
        )

    def test_the_input_stamp_is_stable(self):
        cfg = config.Config()
        self.assertEqual(
            inputs.input_stamp(inputs.INPUTS["control"], cfg),
            inputs.input_stamp(inputs.INPUTS["control"], cfg),
        )

    def test_the_input_stamp_follows_a_declared_sources_bytes(self):
        # The bench corpus's recipe is a crate's, so an edit there regenerates
        # the fixture a figure reads, as an edit to the script would.
        cfg = config.Config()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "crate" / "src").mkdir(parents=True)
            recipe = root / "crate" / "src" / "bench.rs"
            recipe.write_text("one")
            spec = dataclasses.replace(inputs.INPUTS["xzseek_hub"], sources=("crate/src/",))
            with unittest.mock.patch.object(config, "REPO", root):
                before = inputs.input_stamp(spec, cfg)
                recipe.write_text("two")
                self.assertNotEqual(inputs.input_stamp(spec, cfg), before)
                recipe.unlink()
                (root / "crate" / "src").rmdir()
                with self.assertRaises(FileNotFoundError):
                    inputs.input_stamp(spec, cfg)

    def test_every_xzseek_input_declares_the_crates_recipe(self):
        for name, _ in inputs.XZSEEK_INPUTS:
            with self.subTest(input=name):
                spec = inputs.INPUTS[name]
                self.assertEqual(spec.sources, inputs.XZSEEK_SOURCES)
                self.assertFalse(spec.scales)
                for source in spec.sources:
                    self.assertTrue((config.REPO / source).exists(), source)


if __name__ == "__main__":
    unittest.main()
