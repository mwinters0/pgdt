"""Tests of `measurement.recipes.slots`."""

from __future__ import annotations

import unittest

from measurement import config
from measurement import inputs
from measurement import parsing
from measurement import shapes
from measurement.builds import image
from measurement.recipes import profile
from measurement.recipes import slots
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class SlotRecipe(unittest.TestCase):
    """A count is read against `parallel-scan-throughput`'s rows, so every
    mistake below returns a count of something the figure never ran."""

    def _recipe(self, cfg: config.Config | None = None) -> str:
        return slots.slot_recipe(cfg or config.Config())

    def _binary(self, cfg: config.Config):
        return slots.SLOT_BUILD.binary(image.image_target_dir(cfg, slots.SLOT_TARGET))

    def test_a_counted_parse_is_the_row_the_figure_times(self):
        # `_script` builds the container line and `slot_argv` a host argv;
        # a flag moved in one alone counts a run no row measured.
        for jobs in shapes.PARALLEL_JOBS:
            with self.subTest(jobs=jobs):
                timed = shapes._script(f"parse-jobs-{jobs}").split()
                self.assertEqual(timed[:2], ["time", "/pgdt"])
                timed = [w for w in timed[2:] if w != ">/dev/null"]
                self.assertEqual(slots.slot_argv("parse", jobs, "/dump.sql", "/tmp/x.pgdt"), timed)
        with self.assertRaises(ValueError):
            slots.slot_argv("parse", 3, "/dump.sql", "/tmp/x.pgdt")

    def test_a_counted_provider_leg_runs_the_timed_query_over_its_builder_s_cache(self):
        cfg = config.Config()
        recipe = self._recipe(cfg)
        binary = self._binary(cfg)
        dump = cfg.warm_dir / inputs.input_file("control")
        builder = shapes.PROVIDER_BUILDER.split(" && ")[0]
        builder = builder.replace("/pgdt ", f"{binary} ").replace("/dump.sql", str(dump))
        self.assertIn(builder, recipe)
        for name, family, counts in slots.SLOT_LEGS:
            if family != shapes.PARALLEL_SCAN:
                continue
            for jobs in counts:
                with self.subTest(jobs=jobs):
                    timed = shapes._script(f"{family}-jobs-{jobs}")
                    run = timed.split(" && time ", 1)[1].split(" >/tmp/result.csv", 1)[0]
                    env, _, rest = run.partition(f"{shapes.SQL_SHELL} ")
                    rest = rest.replace("=/dump.sql ", f"={cfg.warm_dir / inputs.input_file(name)} ")
                    self.assertIn(f"{env}{binary} sql {rest} >/dev/null 2>", recipe)

    def test_every_run_writes_a_report_and_keeps_its_stderr(self):
        # The report is the count; the stderr holds the `scan arrangement`
        # line saying how many readers the run had.
        cfg = config.Config()
        runs = [ln for ln in self._recipe(cfg).splitlines() if parsing.INSTRUMENT_OUT_VAR in ln]
        expected = sum(len(counts) for _, _, counts in slots.SLOT_LEGS) * slots.SLOT_REPS
        self.assertEqual(len(runs), expected)
        for name, family, counts in slots.SLOT_LEGS:
            for jobs in counts:
                for rep in range(1, slots.SLOT_REPS + 1):
                    stem = cfg.out_dir / f"introspect-slots-{family}-{name}-{jobs}-{rep}"
                    with self.subTest(stem=stem.name):
                        (line,) = [ln for ln in runs if f"={stem}.txt " in ln]
                        self.assertTrue(line.endswith(f">/dev/null 2>{stem}.log"), line)

    def test_the_legs_are_the_row_s(self):
        # The `INSERT` shape along the figure's whole axis; the plain `COPY`
        # `parse` and provider legs at four and eight.
        legs = {(name, family): counts for name, family, counts in slots.SLOT_LEGS}
        self.assertEqual(legs[("insert_run", "parse")], shapes.PARALLEL_JOBS)
        self.assertEqual(legs[("control", "parse")], (4, 8))
        self.assertEqual(legs[("control", shapes.PARALLEL_SCAN)], (4, 8))

    def test_the_instrument_is_the_harness_s_and_runs_in_the_figure_s_container(self):
        cfg = config.Config()
        recipe = self._recipe(cfg)
        self.assertEqual(slots.SLOT_BUILD.features, ("introspect",))
        self.assertIn("uv run release.py build --target x86_64-unknown-linux-gnu --features=introspect", recipe)
        self.assertIn(f"--target-dir {image.image_target_dir(cfg, 'introspect')})", recipe)
        c = profile.contained_prefix(cfg, shapes.PARALLEL_MEMORY)
        for line in recipe.splitlines():
            if str(self._binary(cfg)) in line:
                with self.subTest(line=line[:80]):
                    self.assertTrue(line.startswith(f"{c} "), line)

    def test_the_inputs_are_warm(self):
        cfg = config.Config()
        recipe = self._recipe(cfg)
        for name in ("insert_run", "control"):
            with self.subTest(input=name):
                cold = cfg.cache_dir / inputs.input_file(name)
                self.assertIn(f"cp -n {cold} {cfg.warm_dir / inputs.input_file(name)}", recipe)
                self.assertNotIn(f"--source {cold}", recipe)
                self.assertIn(str(cfg.warm_dir / inputs.input_file(name)), recipe.splitlines()[-1])


if __name__ == "__main__":
    unittest.main()
