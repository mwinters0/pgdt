"""Tests of `measurement.figures.first_pass_thread`."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from measurement import config
from measurement import inputs
from measurement import replay
from measurement import shapes
from measurement import staging
from measurement.figures import declaration
from measurement.figures import first_pass_thread as fpt
from measurement.figures import register
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class FirstPassThread(unittest.TestCase):
    """A zstd and an lz4 frame's first pass on its reader's own thread, at
    four devices."""

    FIGURE = fpt.FIGURE
    FRAMES = tuple(name for name, _ in inputs.FRAME_INPUTS)

    def test_it_is_taken_and_borrows_nothing(self):
        fig = register.SELECTABLE_BY_ID[self.FIGURE]
        self.assertIn(fig, register.FIGURES)
        self.assertNotIn(fig, register.UNTAKEN)
        self.assertEqual(fig.shares, ())
        self.assertEqual(fig.subtracts, ())
        self.assertEqual(fig.memory, shapes.GZPASS_MEMORY)
        self.assertEqual(fig.stage, "+".join(regime for regime, _ in fpt.DEVICES))
        self.assertEqual(fig.warm_inputs, ("control", *self.FRAMES))
        # Every device but tmpfs reads both frames cold, and nothing else.
        for read in (fig.cold_inputs, fig.nvme_inputs, fig.hdd_inputs):
            self.assertEqual(read, self.FRAMES)
        from measurement.figures import runners

        self.assertIs(runners.RUNS[self.FIGURE], fpt.run_first_pass_thread)

    def test_its_sweep_fits_the_tmpfs_budget(self):
        cfg = config.Config()
        for group in register.SELECTABLE_BY_ID[self.FIGURE].staging_groups:
            self.assertLessEqual(
                sum(staging.nominal_size(cfg, name) for name in group), staging.warm_bound(cfg)
            )

    def test_what_can_move_it_is_declared_and_exists(self):
        fig = register.SELECTABLE_BY_ID[self.FIGURE]
        for path in (
            *register.FIRST_PASS_SHELL,
            *register.FRAME_READ,
            *declaration.READ,
            *declaration.SCAN,
            *declaration.QUERY_CLI,
            "scripts/generate_frame_input.py",
            *declaration.GEN_PERF,
        ):
            with self.subTest(path=path):
                self.assertIn(path, fig.depends)
                self.assertTrue((config.REPO / path).exists(), path)
        # The shell is gzip's first pass too.
        for path in register.FIRST_PASS_SHELL:
            self.assertIn(path, register.GZIP_READ)

    def test_each_frame_is_a_compression_of_the_control(self):
        codecs = []
        for name, codec in inputs.FRAME_INPUTS:
            with self.subTest(name=name):
                spec = inputs.INPUTS[name]
                self.assertEqual(spec.derives_from, "control")
                self.assertEqual(spec.generator, "generate_frame_input.py")
                self.assertEqual(spec.args, ("--from-dump", "@SOURCE@", "--codec", codec))
                import generate_frame_input as g

                self.assertEqual(inputs.input_file(name), f"{name}{g.SUFFIXES[codec]}")
                codecs.append(codec)
        self.assertEqual(sorted(codecs), ["lz4", "zstd"])

    def test_the_counts_are_the_default_two_and_the_baseline(self):
        self.assertEqual(shapes.FIRST_PASS_JOBS, (1, 2, 4))
        for jobs in shapes.FIRST_PASS_JOBS:
            script = shapes._script(f"{shapes.FIRST_PASS_FAMILY}{jobs}")
            self.assertIn(f"--jobs {jobs} ", script)
        with self.assertRaises(ValueError):
            shapes._script(f"{shapes.FIRST_PASS_FAMILY}3")

    # -- the legs ------------------------------------------------------------

    def test_every_file_device_and_count_is_read_once(self):
        specs = fpt.first_pass_specs()
        self.assertEqual(specs[0], fpt.FLOOR)
        frames = specs[1:]
        self.assertEqual(len(frames), len(self.FRAMES) * len(fpt.DEVICES) * len(shapes.FIRST_PASS_JOBS))
        self.assertEqual({s.input for s in frames}, set(self.FRAMES))
        self.assertEqual({s.regime for s in frames}, {regime for regime, _ in fpt.DEVICES})
        self.assertEqual({s.binary for s in specs}, {"pgdt"})
        self.assertEqual(fpt.FLOOR.regime, "warm-parallel")
        self.assertEqual(len({s.key(self.FIGURE) for s in specs}), len(specs))
        self.assertEqual(len({s.label for s in specs}), len(specs))

    # -- the renderer ------------------------------------------------------

    N = 7

    def _raw(self, reported=None):
        """A sitting whose every frame's leg reads two seconds and the floor
        half one, every rep alike, each run reporting what its leg should,
        its budget a worker's apiece."""
        readings, reports = {}, {}
        for spec in fpt.first_pass_specs():
            key = spec.key(self.FIGURE)
            jobs = int(spec.command.removeprefix(shapes.FIRST_PASS_FAMILY))
            readings[key] = [0.5 if spec.input == "control" else 2.0] * self.N
            report = {"resolved_jobs": str(jobs), "resolved_budget": str(jobs * (2 << 20))}
            if spec.input != "control":
                report["first_pass_workers"] = "1"
            report.update((reported or {}).get((spec.input, jobs, spec.regime), {}))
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
            return fpt.run_first_pass_thread(session)

    def test_a_row_a_file_and_device_and_a_column_a_count(self):
        body = self._render(self._raw())
        rows = [ln for ln in body.splitlines() if ln.startswith("| zstd") or ln.startswith("| lz4")]
        self.assertEqual(len(rows), len(self.FRAMES) * len(fpt.DEVICES))
        self.assertIn("| File, device | `1` | `2` | `4` |", body)
        self.assertIn("plain `parse`", body)
        # Each leg's budget beside its entry, at four and at one.
        self.assertIn("· 8.0 MiB |", body)
        self.assertIn("· 2.0 MiB |", body)

    def test_a_count_other_than_the_row_s_refuses_the_figure(self):
        raw = self._raw(
            reported={("control_lz4", 4, "cold-hdd-parallel"): {"resolved_jobs": "3"}}
        )
        with self.assertRaisesRegex(RuntimeError, "resolved 3 worker"):
            self._render(raw)

    def test_a_frame_without_its_first_pass_refuses_the_figure(self):
        raw = self._raw(
            reported={("control_zst", 1, "warm-parallel"): {"first_pass_workers": None}}
        )
        with self.assertRaisesRegex(RuntimeError, "opened no serial first pass"):
            self._render(raw)

    def test_a_floor_that_opened_a_first_pass_refuses_the_figure(self):
        raw = self._raw(reported={("control", 1, "warm-parallel"): {"first_pass_workers": "1"}})
        with self.assertRaisesRegex(RuntimeError, "a plain dump opened a first pass"):
            self._render(raw)



if __name__ == "__main__":
    unittest.main()
