"""Tests of `measurement.cell_count`, `--count-cells`."""

from __future__ import annotations

import dataclasses
import inspect
import json
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import measure
from measurement import cell_count
from measurement import config
from measurement import parsing
from measurement import shapes
from measurement import staging
from measurement import timing
from measurement.builds import checkout
from measurement.figures import parallel
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations

BASE = "b" * 40
TREE_ARM = "unpinned+staged"
BASE_ARM = "unpinned+staged+baseline"


def _probed_spec():
    """`parallel-scan-throughput`'s unstated `control` leg, the one probed
    cell a two-build sitting holds there."""
    return next(
        s
        for s in parallel._parallel_specs()
        if s.command == shapes.PARALLEL_UNSTATED and s.env == parsing.PROBE_ENV and s.input == "control"
    )


def _raw(tree: dict, base: dict, runs=(), aligned: bool = False) -> dict:
    return {
        "commit": "abc",
        "builds": {
            "tree": {"sha256": "t"},
            "baseline": {"commit": BASE, "sha256": "b"},
            "identical": False,
            "aligned": aligned,
            "moved": {},
        },
        "arms": {"names": [TREE_ARM, BASE_ARM], "readings": {TREE_ARM: tree, BASE_ARM: base}},
        "runs": [{"figure": figure, "spec": dataclasses.asdict(spec)} for figure, spec in runs],
    }


class WhichCells(unittest.TestCase):
    def test_a_sitting_and_its_re_take_count_the_cells_separating_twice(self):
        first = _raw({"f/pgdt/a/p/warm": [2.0], "f/pgdt/b/p/warm": [2.0]},
                     {"f/pgdt/a/p/warm": [1.0], "f/pgdt/b/p/warm": [1.0]})
        again = _raw({"f/pgdt/a/p/warm": [2.0], "f/pgdt/b/p/warm": [1.0]},
                     {"f/pgdt/a/p/warm": [1.0], "f/pgdt/b/p/warm": [2.0]})
        self.assertEqual(cell_count.cells_to_count(first, again), ["f/pgdt/a/p/warm"])
        # Alone, as an aligned sitting is read: every cell it counts.
        self.assertEqual(cell_count.cells_to_count(first, None), ["f/pgdt/a/p/warm", "f/pgdt/b/p/warm"])
        other = _raw({}, {})
        other["builds"]["tree"]["sha256"] = "other"
        with self.assertRaises(ValueError):
            cell_count.cells_to_count(first, other)

    def test_a_cell_s_spec_is_the_one_its_sitting_ran(self):
        spec = _probed_spec()
        key = spec.key(parallel.FIGURE)
        raw = _raw({}, {}, runs=[(parallel.FIGURE, spec), (parallel.FIGURE, spec)])
        self.assertEqual(cell_count.cell_specs(raw, [key]), {key: (parallel.FIGURE, spec)})
        with self.assertRaisesRegex(ValueError, "records no run of f/pgdt"):
            cell_count.cell_specs(raw, [key, "f/pgdt/a/p/warm"])


class Verdict(unittest.TestCase):
    def _runs(self, tree, base, tree_widths=None, base_widths=None):
        return {
            "tree": [(n, dict(tree_widths or {})) for n in tree],
            "baseline": [(n, dict(base_widths or {})) for n in base],
        }

    def test_counts_apart_are_attributed_as_a_stopped_cell_is(self):
        text = cell_count.verdict(self._runs([110, 111], [100, 101]), probed=False)
        self.assertIn("counts differ, the tree's more", text)
        text = cell_count.verdict(self._runs([90, 91], [100, 101]), probed=False)
        self.assertIn("the tree's fewer", text)

    def test_counts_meeting_are_alike_where_nothing_probes(self):
        self.assertIn("counted alike", cell_count.verdict(self._runs([100, 102], [101, 103]), probed=False))

    def test_a_probed_cell_is_alike_only_at_equal_settled_widths(self):
        same = {"ceiling": 24, "copy_width": 8}
        self.assertIn(
            "counted alike",
            cell_count.verdict(
                self._runs([100, 102], [101, 103], same, {**same, "ceiling": 12}), probed=True
            ),
        )
        text = cell_count.verdict(
            self._runs([100, 102], [101, 103], same, {**same, "copy_width": 4}), probed=True
        )
        self.assertIn("different widths", text)
        self.assertIn("as a stopped cell", text)

    def test_the_table_says_each_probed_run_s_widths(self):
        runs = self._runs([100, 102], [101, 103], {"copy_width": 8}, {"copy_width": 4})
        table = cell_count.count_table({"f/pgdt/a/p/warm": runs}, {"f/pgdt/a/p/warm": True})
        self.assertIn("copy_width 8; copy_width 8", table)
        self.assertIn("copy_width 4; copy_width 4", table)
        table = cell_count.count_table({"f/pgdt/a/p/warm": runs}, {"f/pgdt/a/p/warm": False})
        self.assertNotIn("copy_width", table)


class TheSittingsBuilds(unittest.TestCase):
    def test_a_build_that_is_not_the_sitting_s_is_refused(self):
        raw = _raw({}, {})
        with tempfile.TemporaryDirectory() as tmp:
            tree, base = Path(tmp) / "t", Path(tmp) / "b"
            tree.write_bytes(b"tree")
            base.write_bytes(b"base")
            raw["builds"]["tree"]["sha256"] = checkout.sha256(tree)
            raw["builds"]["baseline"]["sha256"] = checkout.sha256(base)
            self.assertIsNone(cell_count.builds_problem(raw, {"tree": tree, "baseline": base}))
            base.write_bytes(b"moved")
            problem = cell_count.builds_problem(raw, {"tree": tree, "baseline": base})
            self.assertIn("baseline's build now", problem)


class CountACell(unittest.TestCase):
    def test_both_builds_count_the_cell_alternating_which_goes_first(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = config.Config(baseline=BASE, dry_run=True, warm_dir=Path(tmp))
            session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
            session.count_every_leg = True
            session.input_path = lambda name, regime: Path("/dev/null")
            order = []
            real = session.time_run

            def time_run(spec):
                order.append(session.arm.build)
                return real(spec)

            session.time_run = time_run
            with unittest.mock.patch.object(checkout, "ensure_baseline_binary", return_value=Path("/b")):
                got = cell_count.count_cell(session, parallel.FIGURE, _probed_spec(), 3)
        self.assertEqual(order, ["tree", "baseline", "baseline", "tree", "tree", "baseline"])
        self.assertEqual({leg: len(runs) for leg, runs in got.items()}, {"tree": 3, "baseline": 3})
        # The counter's count, and the widths the stand-in's pass settled at.
        self.assertTrue(all(n > 0 and status for runs in got.values() for n, status in runs))
        self.assertEqual(session.arm, session.arms[0])


class CommandLine(unittest.TestCase):
    def test_a_sitting_of_one_build_or_no_separated_cell_counts_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "raw.json").write_text(json.dumps({"commit": "abc"}))
            said = []
            self.assertEqual(cell_count.cmd_count_cells([tmp], config.Config(), said.append), 2)
            self.assertIn("timed one build", said[-1])
            faster = _raw({"f/pgdt/a/p/warm": [1.0]}, {"f/pgdt/a/p/warm": [2.0]})
            (Path(tmp) / "raw.json").write_text(json.dumps(faster))
            self.assertEqual(cell_count.cmd_count_cells([tmp], config.Config(), said.append), 0)
            self.assertIn("No cell to count", said[-1])

    def test_a_dry_run_counts_a_separated_probed_cell_on_both_builds(self):
        spec = _probed_spec()
        key = spec.key(parallel.FIGURE)
        raw = _raw({key: [2.0, 2.1, 2.2]}, {key: [1.0, 1.1, 1.2]}, runs=[(parallel.FIGURE, spec)])
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "raw.json").write_text(json.dumps(raw))
            said = []
            with unittest.mock.patch.object(checkout, "ensure_baseline_binary", return_value=Path("/b")), \
                 unittest.mock.patch.object(timing.Session, "input_path", lambda *_a: Path("/dev/null")):
                cfg = config.Config(dry_run=True, warm_dir=Path(tmp))
                code = cell_count.cmd_count_cells([tmp], cfg, said.append)
        self.assertEqual(code, 0, said)
        text = "\n".join(said)
        self.assertIn(f"{key}, baseline, rep 1:", text)
        self.assertIn("tree's widths", text)

    def test_the_flag_reaches_its_command(self):
        with unittest.mock.patch.object(cell_count, "cmd_count_cells", return_value=0) as cmd:
            self.assertEqual(measure.main(["--count-cells", "a", "b"]), 0)
        self.assertEqual(cmd.call_args.args[0], ["a", "b"])



class Elevation(unittest.TestCase):
    def test_a_cell_dropping_the_page_cache_is_held_to_the_helper_first(self):
        source = inspect.getsource(cell_count.cmd_count_cells)
        self.assertIn("preflight.elevation_preflight(cfg, log, required=True) if drops else []", source)
        self.assertLess(source.index("elevation_preflight"), source.index("timing.Session("))


if __name__ == "__main__":
    unittest.main()
