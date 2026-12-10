"""Tests of `measurement.figures.first_pass_thread`."""

from __future__ import annotations

import re
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import host
from measurement import inputs
from measurement import parsing
from measurement import replay
from measurement import shapes
from measurement import staging
from measurement.builds import leg_binaries
from measurement.figures import declaration
from measurement.figures import first_pass_thread as fpt
from measurement.figures import register
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class FirstPassThread(unittest.TestCase):
    """A zstd and an lz4 frame's first pass on its reader's thread against a
    thread ahead of it, at four devices."""

    FIGURE = fpt.FIGURE
    FRAMES = tuple(name for name, _ in inputs.FRAME_INPUTS)

    def test_it_is_built_untaken_and_borrows_nothing(self):
        # Untaken until a sitting from a commit carrying it takes it.
        fig = register.SELECTABLE_BY_ID[self.FIGURE]
        self.assertIn(fig, register.UNTAKEN)
        self.assertNotIn(fig, register.FIGURES)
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
            # Where the leg's feature is declared, through both crates.
            "crates/pgdt/Cargo.toml",
            "crates/pgdt-io/Cargo.toml",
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

    def test_the_counts_are_the_control_the_lead_s_default_and_the_baseline(self):
        # One, where neither build's pass leads; two, the lead's own
        # default; four, the optimization baseline.
        self.assertEqual(shapes.FIRST_PASS_JOBS, (1, 2, 4))
        self.assertEqual(fpt.CONTROL_JOBS, 1)
        self.assertEqual(fpt.CELL_JOBS, (2, 4))
        for jobs in shapes.FIRST_PASS_JOBS:
            script = shapes._script(f"{shapes.FIRST_PASS_FAMILY}{jobs}")
            self.assertIn(f"--jobs {jobs} ", script)
        with self.assertRaises(ValueError):
            shapes._script(f"{shapes.FIRST_PASS_FAMILY}3")

    # -- the leg -----------------------------------------------------------

    def test_the_leg_is_the_feature_its_marker_names(self):
        leg = leg_binaries.LEAD_LEG
        repo = config.REPO
        for manifest in ("crates/pgdt/Cargo.toml", "crates/pgdt-io/Cargo.toml"):
            self.assertIn(f"{leg} = ", (repo / manifest).read_text())
        version = (repo / "crates/pgdt/src/version.rs").read_text()
        marker = re.search(rf'cfg!\(feature = "{leg}"\) {{ " (\([^"]*\))" }}', version)
        self.assertIsNotNone(marker, "the marker is where the harness reads it")
        self.assertRegex(marker.group(1), leg_binaries.LEAD_RE)
        import check

        self.assertIn(check.FeatureBuild("pgdt", (leg,)), check.FEATURE_BUILDS)

    def test_a_binary_leads_only_where_it_says_so(self):
        for out, want in (
            ("pgdt 0.2.0 (allocator: mimalloc) (profile: release) (datafusion: 55.1.0)", False),
            ("pgdt 0.2.0 (allocator: mimalloc) (profile: release) (first pass: lead) "
             "(datafusion: 55.1.0)", True),
        ):  # fmt: skip
            with self.subTest(out=out):
                with unittest.mock.patch.object(host, "run", lambda *a, **k: out):
                    self.assertEqual(leg_binaries.binary_leads(Path("pgdt")), want)

    def test_the_leg_is_built_apart_and_announced_in_a_dry_run(self):
        cfg = config.Config(dry_run=True)
        logged = []
        with unittest.mock.patch.object(leg_binaries, "_LEAD_ANNOUNCED", set()):
            out = leg_binaries.ensure_lead_binary(cfg, leg_binaries.LEAD_LEG, logged.append)
            leg_binaries.ensure_lead_binary(cfg, leg_binaries.LEAD_LEG, logged.append)
        self.assertEqual(out.name, f"pgdt-{leg_binaries.LEAD_LEG}")
        self.assertNotEqual(out, cfg.bin_pgdt)
        self.assertEqual(len(logged), 1)
        with self.assertRaises(ValueError):
            leg_binaries.ensure_lead_binary(cfg, "first-pass-pool", logged.append)

    def test_a_leg_reporting_another_build_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = config.Config(out_dir=Path(tmp))
            built = Path(tmp) / "built"
            built.write_text("")
            answer = "pgdt 0.2.0 (allocator: mimalloc) (profile: release) (datafusion: 55.1.0)"
            with (
                unittest.mock.patch.object(leg_binaries, "_LEAD_BUILT", set()),
                unittest.mock.patch.object(leg_binaries.image, "build_in_image", lambda *a, **k: built),
                unittest.mock.patch.object(host, "run", lambda *a, **k: answer),
            ):
                with self.assertRaisesRegex(RuntimeError, "reports no lead"):
                    leg_binaries.ensure_lead_binary(cfg, leg_binaries.LEAD_LEG, lambda _m: None)
            self.assertFalse((Path(tmp) / f"pgdt-{leg_binaries.LEAD_LEG}").exists())

    # -- the started line ----------------------------------------------------

    def test_a_leading_pass_says_so_on_its_started_line(self):
        fresh = (
            "INFO first pass started, decoding ahead of its scan on one thread while it builds "
            "the index, its scan one reader source=/dump.sql codec=zstd"
        )
        resumed = (
            "INFO first pass started, resuming from a saved checkpoint and decoding ahead of its "
            "scan on one thread while it builds the index, its scan one reader checkpoint=3"
        )
        serial = "INFO first pass started, reading serially while it builds the index codec=lz4"
        for text in (fresh, resumed):
            with self.subTest(text=text):
                self.assertEqual(
                    parsing.parse_first_pass(text),
                    {"first_pass_workers": "1", "first_pass_leads": "1"},
                )
        self.assertEqual(parsing.parse_first_pass(serial), {"first_pass_workers": "1"})
        # A line elsewhere saying the words is no started line's.
        self.assertEqual(
            parsing.parse_first_pass("INFO decoding ahead of its scan on one thread\n" + serial),
            {"first_pass_workers": "1"},
        )

    def test_the_line_is_the_library_s(self):
        lead = (config.REPO / "crates/pgdt-io/src/source/compressed/first_pass/lead.rs").read_text()
        said = re.findall(r'"(first pass started, [^"]*)', lead)
        self.assertEqual(len(said), 2)
        for text in said:
            # A Rust string's `\` at a line's end drops the break and the
            # indentation after it.
            self.assertRegex(re.sub(r"\\\n\s*", "", text), parsing.FIRST_PASS_LEADS_RE)

    # -- the legs ------------------------------------------------------------

    def test_every_file_device_count_and_build_is_read_once(self):
        specs = fpt.first_pass_specs()
        self.assertEqual(specs[0], fpt.FLOOR)
        frames = specs[1:]
        self.assertEqual(
            len(frames),
            len(self.FRAMES) * len(fpt.DEVICES) * len(shapes.FIRST_PASS_JOBS) * len(fpt.LEGS),
        )
        self.assertEqual({s.input for s in frames}, set(self.FRAMES))
        self.assertEqual({s.regime for s in frames}, {regime for regime, _ in fpt.DEVICES})
        self.assertEqual({s.binary for s in frames}, {"pgdt", leg_binaries.LEAD_BINARY})
        self.assertEqual(fpt.FLOOR.regime, "warm-parallel")
        self.assertEqual(len({s.key(self.FIGURE) for s in specs}), len(specs))
        self.assertEqual(len({s.label for s in specs}), len(specs))

    # -- the rule ------------------------------------------------------------

    N = 7
    FAST, SLOW = [1.0] * N, [2.0] * N

    def test_each_outcome(self):
        o = fpt.lead_outcome
        same = self.SLOW
        self.assertEqual(o(same, same, self.SLOW, self.FAST), "ahead")
        self.assertEqual(o(same, same, self.FAST, self.SLOW), "reader")
        self.assertEqual(o(same, same, self.FAST, self.FAST), "level")
        # The builds apart at one worker confound the lead's row, whichever
        # way it reads.
        self.assertEqual(o(self.SLOW, self.FAST, self.SLOW, self.FAST), "layout")
        self.assertEqual(o(self.FAST, self.SLOW, self.FAST, self.FAST), "layout")
        self.assertEqual(set(fpt.LEAD_OUTCOMES), {"layout", "ahead", "reader", "level"})

    def test_the_thread_ahead_ships_where_it_wins_somewhere_and_loses_nowhere(self):
        v = fpt.lead_verdict
        self.assertIn("**The thread ahead ships**", v({"a": "ahead", "b": "ahead"}))
        # A level cell does not keep it from shipping.
        got = v({"a": "ahead", "b": "level"})
        self.assertIn("**The thread ahead ships**", got)
        self.assertIn("at a and is beaten nowhere", got)
        # Nowhere: removed, whether level or beaten.
        for rest in ("level", "reader"):
            self.assertIn("**The reader's thread stands**", v({"a": rest, "b": "reader"}))
            self.assertIn("**The reader's thread stands**", v({"a": rest, "b": "level"}))
        # A cell each wins is the maintainer's.
        got = v({"a": "ahead", "b": "reader", "c": "level"})
        self.assertIn("settles nothing", got)
        self.assertIn("at a and is beaten at b", got)
        self.assertIn("the maintainer's", got)
        # A confounded cell settles nothing, however the rest read.
        got = v({"a": "ahead", "b": "layout"})
        self.assertIn("settles nothing", got)
        self.assertIn("not level at one worker for b", got)
        self.assertNotIn("ships", got)

    # -- the renderer ------------------------------------------------------

    def _raw(self, ahead=1.0, reader=2.0, one=(3.0, 3.0), reported=None, at_jobs=None):
        """A sitting whose lead's leg reads `ahead` past one worker and the
        shipped leg `reader`, or `at_jobs[jobs]`'s `(reader, ahead)` at a
        count it names, `one` the two at one worker, every rep alike, each
        run reporting what its leg should, its budget a worker's apiece."""
        readings, reports = {}, {}
        for spec in fpt.first_pass_specs():
            key = spec.key(self.FIGURE)
            jobs = int(spec.command.removeprefix(shapes.FIRST_PASS_FAMILY))
            lead = spec.binary == leg_binaries.LEAD_BINARY
            if spec.input == "control":
                value = 0.5
            elif jobs == 1:
                value = one[lead]
            elif jobs in (at_jobs or {}):
                value = at_jobs[jobs][lead]
            else:
                value = ahead if lead else reader
            readings[key] = [value] * self.N
            report = {"resolved_jobs": str(jobs), "resolved_budget": str(jobs * ((3 if lead else 2) << 20))}
            if spec.input != "control":
                report["first_pass_workers"] = "1"
                if lead and jobs != 1:
                    report["first_pass_leads"] = "1"
            report.update((reported or {}).get((spec.input, spec.binary, jobs, spec.regime), {}))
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

    def test_a_lead_winning_everywhere_ships(self):
        body = self._render(self._raw())
        self.assertIn("**The thread ahead ships**", body)
        rows = [ln for ln in body.splitlines() if ln.startswith("| zstd") or ln.startswith("| lz4")]
        # A row a file and device in each table.
        self.assertEqual(len(rows), 2 * len(self.FRAMES) * len(fpt.DEVICES))
        self.assertIn("**beats** · faster in 7/7 · -1.000 s, -100.0%", body)
        self.assertIn("plain `parse`", body)
        # Each leg's budget beside its entry: the lead's at four, the
        # shipped build's at one.
        self.assertIn("· 12.0 MiB |", body)
        self.assertIn("· 2.0 MiB |", body)
        # The pairs: the control and both cells, then each cell's outcome.
        self.assertIn("| ahead against reader's, `1` | ahead against reader's, `2` |", body)
        self.assertIn("| Outcome, `2` | Outcome, `4` |", body)

    def test_a_lead_winning_at_one_count_and_level_at_the_other_ships(self):
        body = self._render(self._raw(at_jobs={4: (2.0, 2.0)}))
        self.assertIn("**The thread ahead ships**", body)
        self.assertIn("**level**", body)

    def test_a_lead_winning_at_one_count_and_beaten_at_the_other_is_the_maintainer_s(self):
        body = self._render(self._raw(at_jobs={4: (1.0, 2.0)}))
        self.assertIn("**The figure settles nothing**", body)
        self.assertIn("the maintainer's", body)
        self.assertIn("zstd, the HDD, `2`", body)

    def test_a_lead_winning_nowhere_is_removed(self):
        self.assertIn("**The reader's thread stands**", self._render(self._raw(ahead=2.0)))
        self.assertIn("**The reader's thread stands**", self._render(self._raw(ahead=3.0)))

    def test_builds_apart_at_one_worker_settle_nothing(self):
        body = self._render(self._raw(one=(3.0, 2.0)))
        self.assertIn("**The figure settles nothing**", body)
        self.assertIn("**layout**", body)

    def test_a_count_other_than_the_row_s_refuses_the_figure(self):
        raw = self._raw(
            reported={("control_lz4", "pgdt", 4, "cold-hdd-parallel"): {"resolved_jobs": "3"}}
        )
        with self.assertRaisesRegex(RuntimeError, "resolved 3 worker"):
            self._render(raw)

    def test_a_lead_where_none_should_lead_refuses_the_figure(self):
        for binary, jobs, report, said in (
            ("pgdt", 4, {"first_pass_leads": "1"}, "led its reader"),
            (leg_binaries.LEAD_BINARY, 1, {"first_pass_leads": "1"}, "led its reader"),
            (leg_binaries.LEAD_BINARY, 4, {"first_pass_leads": None}, "did not lead"),
            (leg_binaries.LEAD_BINARY, 2, {"first_pass_leads": None}, "did not lead"),
        ):
            with self.subTest(binary=binary, jobs=jobs):
                raw = self._raw(reported={("control_zst", binary, jobs, "cold-parallel"): report})
                with self.assertRaisesRegex(RuntimeError, said):
                    self._render(raw)

    def test_a_frame_without_its_first_pass_refuses_the_figure(self):
        raw = self._raw(
            reported={("control_zst", "pgdt", 1, "warm-parallel"): {"first_pass_workers": None}}
        )
        with self.assertRaisesRegex(RuntimeError, "opened no serial first pass"):
            self._render(raw)

    def test_a_floor_that_opened_a_first_pass_refuses_the_figure(self):
        raw = self._raw(reported={("control", "pgdt", 1, "warm-parallel"): {"first_pass_workers": "1"}})
        with self.assertRaisesRegex(RuntimeError, "a plain dump opened a first pass"):
            self._render(raw)

    def test_unpaired_legs_refuse_the_figure(self):
        raw = self._raw()
        key = fpt.first_pass_specs()[3].key(self.FIGURE)
        raw["readings"][key] = raw["readings"][key][:-1]
        with self.assertRaisesRegex(RuntimeError, "do not pair"):
            self._render(raw)


if __name__ == "__main__":
    unittest.main()
