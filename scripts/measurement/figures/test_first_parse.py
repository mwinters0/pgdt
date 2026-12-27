"""Tests of `measurement.figures.first_parse`."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from measurement import config
from measurement import inputs
from measurement import memory_model
from measurement import replay
from measurement import shapes
from measurement import staging
from measurement.figures import declaration
from measurement.figures import first_parse as fp
from measurement.figures import register
from measurement.figures import runners
from measurement.figures import stand_ins
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class FirstParse(unittest.TestCase):
    """A default first parse by worker count, over each compressed stream."""

    FIGURE = fp.FIGURE

    def setUp(self):
        self.fig = register.SELECTABLE_BY_ID[self.FIGURE]

    def test_it_borrows_nothing_and_is_bound_to_its_run(self):
        self.assertNotIn(self.fig, register.UNTAKEN)
        self.assertEqual(self.fig.shares, ())
        self.assertEqual(self.fig.memory, shapes.GZPASS_MEMORY)
        self.assertEqual(self.fig.stage, fp.REGIME)
        self.assertIs(runners.RUNS[self.FIGURE], fp.run_first_parse)

    def test_every_pair_read_is_of_files_staged_together(self):
        groups = self.fig.staging_groups
        self.assertEqual(sorted(n for group in groups for n in group), sorted(n for n, _ in fp.FILES))
        self.assertIn((fp.PLAIN,), groups)
        for _, archive, twin in inputs.ARCHIVE_TWINS:
            self.assertTrue(any({archive, twin} <= set(group) for group in groups))
        cfg = config.Config()
        for group in groups:
            self.assertLessEqual(sum(staging.nominal_size(cfg, name) for name in group), staging.warm_bound(cfg))
        self.assertEqual(
            {frozenset(s.inputs) for s in self.fig.subtracts},
            {frozenset(files) for _, *files in inputs.ARCHIVE_TWINS},
        )

    def test_what_can_move_it_is_declared_and_exists(self):
        for path in (
            *register.GZIP_READ,
            *register.FRAME_READ,
            *register.ARCHIVE_READ,
            *declaration.STATISTICS,
            *declaration.INTERIOR,
            "scripts/generate_archive_input.py",
        ):
            with self.subTest(path=path):
                self.assertIn(path, self.fig.depends)
                self.assertTrue((config.REPO / path).exists(), path)

    def test_every_file_holds_the_plain_dumps_rows(self):
        for name, _ in fp.FILES:
            with self.subTest(name=name):
                self.assertEqual(inputs.INPUTS[name].derives_from, None if name == fp.PLAIN else fp.PLAIN)

    # -- the legs ------------------------------------------------------------

    def test_every_file_is_read_at_every_count(self):
        specs = fp.first_parse_specs()
        self.assertEqual(len(specs), len(fp.FILES) * len(shapes.FIRST_PARSE_JOBS))
        self.assertEqual(len({s.key(self.FIGURE) for s in specs}), len(specs))
        self.assertEqual(len({s.label for s in specs}), len(specs))
        self.assertEqual({s.binary for s in specs}, {"pgdt"})

    def test_a_leg_is_a_default_parse_with_no_cache_before_it(self):
        allowance = str(memory_model.stated_allowance(shapes.GZPASS_BUDGET))
        for jobs in shapes.FIRST_PARSE_JOBS:
            command = f"{shapes.FIRST_PARSE_FAMILY}{jobs}"
            with self.subTest(command=command):
                self.assertIn(command, shapes.command_shapes())
                self.assertEqual(shapes.stated_threads(command), jobs)
                script = shapes._script(command)
                self.assertEqual(script.count("/pgdt parse"), 1)
                self.assertIn(shapes.GATHER_STATISTICS, script)
                self.assertIn(f"--memory {allowance} ", script)
        with self.assertRaises(ValueError):
            shapes._script(f"{shapes.FIRST_PARSE_FAMILY}2")

    def test_the_counts_are_read_against_one_and_the_guard_against_the_baseline(self):
        self.assertEqual(shapes.FIRST_PARSE_JOBS, (1, 4, 12, 24))
        self.assertEqual(fp.COUNT_PAIRS, ((4, 1), (12, 1), (24, 1), (24, 4)))

    # -- the renderer ----------------------------------------------------------

    def _raw(self, seconds=None, reported=None):
        """A sitting whose every leg reads two seconds, every rep alike, each
        run reporting what a run of its file did (`stand_ins.first_parse_readers`)."""
        readings, reports = {}, {}
        for spec in fp.first_parse_specs():
            key = spec.key(self.FIGURE)
            cell = (spec.input, int(spec.command.removeprefix(shapes.FIRST_PARSE_FAMILY)))
            readings[key] = [(seconds or {}).get(cell, 2.0)] * fp.REPS
            report = stand_ins.first_parse_readers(spec, bytes(32)).reported | (reported or {}).get(cell, {})
            reports[key] = {k: v for k, v in report.items() if v is not None}
        return {
            "readings": readings,
            "rss": {},
            "killed": {},
            "reported": reports,
            "input_sizes": {name: 1 << 30 for name in inputs.INPUTS},
            "runs": [],
        }

    def _render(self, raw):
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            session.figure_id = self.FIGURE
            return fp.run_first_parse(session)

    def test_a_row_a_file_and_a_row_an_archive(self):
        body = self._render(
            self._raw(seconds={("control_gz", 4): 1.0, ("control_lz4", 24): 3.0, ("control_fc_gz", 4): 1.5})
        )
        lines = body.splitlines()
        for _, label in fp.FILES:
            self.assertEqual(sum(ln.startswith(f"| {label} | ") for ln in lines), 2, label)
        self.assertIn("| gzip dump | faster, 0.50× | level, 1.00× | level, 1.00× | **slower**, 2.00× |", lines)
        self.assertIn("| lz4 dump | level, 1.00× | level, 1.00× | **slower**, 1.50× | **slower**, 1.50× |", lines)
        self.assertIn("| gzip | level, 1.00× | **slower**, 1.50× | level, 1.00× | level, 1.00× |", lines)
        self.assertIn("| zstd | level, 1.00× | level, 1.00× | level, 1.00× | level, 1.00× |", lines)

    def test_a_gap_under_the_margin_is_level(self):
        self.assertEqual(fp.against([2.04] * 5, [2.0] * 5), "level, 1.02×")
        self.assertEqual(fp.against([2.1] * 5, [2.0] * 5), "**slower**, 1.05×")

    def test_a_leg_that_is_not_its_row_s_refuses_the_figure(self):
        for cell, change, why in (
            (("control_fc_gz", 4), {"cli_resolved_jobs": "2"}, "resolved 2 worker"),
            (("control_zst", 1), {"cli_resolved_jobs": None}, "resolved no worker"),
            (("control_lz4", 24), {"first_pass_workers": None}, "opened no first pass"),
            (("control_fc_zst", 1), {"first_pass_workers": None}, "opened no first pass"),
            (("control", 1), {"first_pass_workers": "1"}, "a plain dump opened a first pass"),
        ):
            with self.subTest(cell=cell, why=why), self.assertRaisesRegex(RuntimeError, why):
                self._render(self._raw(reported={cell: change}))


if __name__ == "__main__":
    unittest.main()
