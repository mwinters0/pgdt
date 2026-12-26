"""Tests of `measurement.figures.frame_first_pass`."""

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
from measurement.figures import frame_first_pass as ffp
from measurement.figures import register
from measurement.staleness import outside_sections
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class FrameFirstPass(unittest.TestCase):
    """A zstd and an lz4 frame's first pass at four devices, beside the plain
    floor."""

    FIGURE = ffp.FIGURE
    FRAMES = tuple(name for name, _ in inputs.FRAME_INPUTS)

    def test_it_is_taken_and_borrows_nothing(self):
        # Sharing nothing is what lets it be published outside the sweep, its
        # marker naming its own commit (`measurements.md`, "A figure may be
        # published outside the sweep").
        fig = register.SELECTABLE_BY_ID[self.FIGURE]
        self.assertIn(fig, register.FIGURES)
        self.assertEqual(fig.shares, ())
        self.assertEqual(fig.subtracts, ())
        self.assertEqual(fig.memory, shapes.GZPASS_MEMORY)
        self.assertEqual(fig.stage, "+".join(regime for regime, _ in ffp.DEVICES))
        self.assertEqual(fig.warm_inputs, ("control", *self.FRAMES))
        # Every device but tmpfs reads both frames cold, and nothing else.
        for read in (fig.cold_inputs, fig.nvme_inputs, fig.hdd_inputs):
            self.assertEqual(read, self.FRAMES)
        from measurement.figures import runners

        self.assertIs(runners.RUNS[self.FIGURE], ffp.run_frame_first_pass)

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

    def test_it_states_the_apparatus_s_count_under_the_record_s_allowance(self):
        # One worker, what a frame recommends; a count past one times the same
        # serial pass, which the determinism tests hold.
        script = shapes._script(shapes.FRAME_PASS)
        self.assertIn(f"--jobs {shapes.SWEEP_JOBS} ", script)
        self.assertEqual(shapes.SWEEP_JOBS, 1)
        self.assertIn(f"--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)} ", script)
        self.assertIn(shapes.FRAME_PASS, shapes.command_shapes())

    # -- the legs ------------------------------------------------------------

    def test_every_file_and_device_is_read_once(self):
        specs = ffp.frame_pass_specs()
        self.assertEqual(specs[0], ffp.FLOOR)
        frames = specs[1:]
        self.assertEqual(len(frames), len(self.FRAMES) * len(ffp.DEVICES))
        self.assertEqual({s.input for s in frames}, set(self.FRAMES))
        self.assertEqual({s.regime for s in frames}, {regime for regime, _ in ffp.DEVICES})
        self.assertEqual({s.binary for s in specs}, {"pgdt"})
        self.assertEqual({s.command for s in specs}, {shapes.FRAME_PASS})
        self.assertEqual(ffp.FLOOR.regime, "warm-parallel")
        self.assertEqual(len({s.key(self.FIGURE) for s in specs}), len(specs))
        self.assertEqual(len({s.label for s in specs}), len(specs))

    # -- the renderer ------------------------------------------------------

    N = 7

    def _raw(self, reported=None):
        """A sitting whose every frame's leg reads two seconds and the floor
        half one, every rep alike, each run reporting what its leg should."""
        readings, reports = {}, {}
        for spec in ffp.frame_pass_specs():
            key = spec.key(self.FIGURE)
            readings[key] = [0.5 if spec.input == "control" else 2.0] * self.N
            report = {"resolved_jobs": "1"}
            if spec.input != "control":
                report["first_pass_workers"] = "1"
            report.update((reported or {}).get((spec.input, spec.regime), {}))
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
            return ffp.run_frame_first_pass(session)

    def test_a_row_a_file_and_device_and_the_floor_s_share_beside_it(self):
        body = self._render(self._raw())
        rows = [ln for ln in body.splitlines() if ln.startswith("| zstd") or ln.startswith("| lz4")]
        self.assertEqual(len(rows), len(self.FRAMES) * len(ffp.DEVICES))
        self.assertIn("| File, device | First pass | The floor's share |", body)
        self.assertIn("plain `parse`", body)
        # Half a second's floor under a two-second pass.
        for row in rows:
            self.assertTrue(row.endswith("| 25.0% |"), row)

    def test_a_count_other_than_one_refuses_the_figure(self):
        raw = self._raw(reported={("control_lz4", "cold-hdd-parallel"): {"resolved_jobs": "3"}})
        with self.assertRaisesRegex(RuntimeError, "resolved 3 worker"):
            self._render(raw)

    def test_a_frame_without_its_first_pass_refuses_the_figure(self):
        raw = self._raw(reported={("control_zst", "warm-parallel"): {"first_pass_workers": None}})
        with self.assertRaisesRegex(RuntimeError, "opened no serial first pass"):
            self._render(raw)

    def test_a_floor_that_opened_a_first_pass_refuses_the_figure(self):
        raw = self._raw(reported={("control", "warm-parallel"): {"first_pass_workers": "1"}})
        with self.assertRaisesRegex(RuntimeError, "a plain dump opened a first pass"):
            self._render(raw)


class FirstPassThreadRecord(unittest.TestCase):
    """The two-build sitting D295 was decided on, outside the register."""

    def test_it_is_a_declared_section_and_no_figure(self):
        self.assertIn("first-pass-thread", outside_sections.NOT_OURS)
        self.assertNotIn("first-pass-thread", register.EVERY_BY_ID)

    def test_its_edge_is_the_frame_passes_and_the_zstd_walk(self):
        record = outside_sections.NOT_OURS["first-pass-thread"]
        for codec in ("zstd", "lz4"):
            for path in (f"{codec}/first_pass.rs", f"{codec}/first_pass/"):
                self.assertIn(f"crates/pgdt-io/src/source/compressed/{path}", record.depends)
        for path in ("first_pass/codec.rs", "first_pass/pass.rs", "first_pass/pass/"):
            self.assertIn(f"crates/pgdt-io/src/source/compressed/{path}", record.depends)
        self.assertIn("crates/pgdt-zstd-seek/src/", record.depends)
        for path in record.depends:
            with self.subTest(path=path):
                self.assertTrue((config.REPO / path).exists(), path)


if __name__ == "__main__":
    unittest.main()
