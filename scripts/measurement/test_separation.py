"""Tests of `measurement.separation`, and of the two-build sitting it reads: the arms a baseline
adds, the legs the baseline takes, and the cache each build reads."""

from __future__ import annotations

import contextlib
import dataclasses
import io
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import measure
from measurement import config
from measurement import git
from measurement import machine_state
from measurement import runspec
from measurement import separation
from measurement import staging
from measurement import timing
from measurement.builds import checkout
from measurement.figures import declaration
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations

BASE = "b" * 40
TREE_ARM = "unpinned+staged"
BASE_ARM = "unpinned+staged+baseline"


def _raw(tree: dict, base: dict, commit: str = "abc", sha: str = "t", identical: bool = False) -> dict:
    return {
        "commit": commit,
        "builds": {
            "tree": {"sha256": "b" if identical else sha},
            "baseline": {"commit": BASE, "sha256": "b"},
            "identical": identical,
            "moved": {},
        },
        "arms": {
            "primary": TREE_ARM,
            "names": [TREE_ARM, BASE_ARM],
            "readings": {TREE_ARM: tree, BASE_ARM: base},
        },
    }


class TwoBuildArms(unittest.TestCase):
    def test_a_baseline_adds_an_arm_beside_each_placement_the_tree_s_first(self):
        cfg = config.Config(baseline=BASE)
        self.assertEqual([a.name for a in cfg.arms], [TREE_ARM, BASE_ARM])
        self.assertEqual(cfg.arms[1].tree, cfg.arms[0])
        both = config.Config(baseline=BASE, pin_cpus="alternate").arms
        self.assertEqual(
            [a.name for a in both],
            [TREE_ARM, BASE_ARM, "pinned+staged", "pinned+staged+baseline"],
        )

    def test_a_two_build_sitting_publishes_its_tree_s_arm_where_nothing_else_departs(self):
        self.assertTrue(config.Config(baseline=BASE).publishable)
        self.assertIn("aligned", config.Config(baseline=BASE, aligned=True).unpublishable_reason)
        self.assertIn("--alone", config.Config(baseline=BASE, alone=True).unpublishable_reason)
        placed = config.Config(baseline=BASE, pin_cpus="alternate").unpublishable_reason
        self.assertIn("--pin-cpus alternate", placed)

    def test_a_figure_sharing_a_reading_is_refused_a_two_build_sitting_short_of_a_sweep(self):
        err = io.StringIO()
        with unittest.mock.patch.object(
            separation, "baseline_problem", return_value=(BASE, None)
        ), contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
            measure.main(["--baseline", BASE, "--figure", "peak-rss"])
        self.assertIn("publish outside the document's session stamp", err.getvalue())
        self.assertIn("peak-rss is read beside", err.getvalue())


class TwoBuildSweep(unittest.TestCase):
    def _session(self, tmp: str) -> timing.Session:
        cfg = config.Config(baseline=BASE, dry_run=True, warm_dir=Path(tmp))
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        session.figure_id = "f"
        return session

    def test_the_baseline_takes_the_shipped_legs_alone_alternating_which_goes_first(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = self._session(tmp)
            taken = []

            def take(spec, rep):
                taken.append((rep, spec.binary, session.arm.build))
                session._last_killed = False
                session._last_stdout = {}
                session._last_instrument = {}
                session._last_rss = None
                return 1.0 if session.arm.build == machine_state.TREE_BUILD else 2.0

            session.take = take
            shipped = runspec.RunSpec("pgdt", "control", "parse", "warm", "")
            floor = runspec.RunSpec("none", "control", "dd", "warm", "")
            session._sweep_one("f", [shipped, floor], 2)
        self.assertEqual(
            taken,
            [
                (0, "pgdt", "tree"), (0, "pgdt", "baseline"), (0, "none", "tree"),
                (1, "none", "tree"), (1, "pgdt", "baseline"), (1, "pgdt", "tree"),
            ],
        )
        self.assertEqual(session.readings[shipped.key("f")], [1.0, 1.0])
        self.assertEqual(session.arm_readings[BASE_ARM][shipped.key("f")], [2.0, 2.0])
        self.assertNotIn(floor.key("f"), session.arm_readings[BASE_ARM])
        # A runner asking after its sweep asks the tree's build.
        self.assertEqual(session.arm.build, machine_state.TREE_BUILD)

    def test_a_command_the_baseline_refuses_is_taken_on_the_tree_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = self._session(tmp)
            session.cfg = dataclasses.replace(session.cfg, tree_alone=("refused",))
            taken = []

            def take(spec, rep):
                taken.append((spec.command, session.arm.build))
                session._last_killed = False
                session._last_stdout = {}
                session._last_instrument = {}
                session._last_rss = None
                return 1.0

            session.take = take
            legs = [runspec.RunSpec("pgdt", "a", command, "warm", "") for command in ("refused", "parse")]
            session._sweep_one("f", legs, 1)
        self.assertEqual(taken, [("refused", "tree"), ("parse", "tree"), ("parse", "baseline")])
        self.assertNotIn(legs[0].key("f"), session.arm_readings[BASE_ARM])

    def test_a_tree_alone_command_is_a_shape_and_wants_a_baseline(self):
        for argv, why in (
            (["--figure", "map-only", "--tree-alone", "parse"], "name the baseline"),
            (["--figure", "map-only", "--baseline", "x", "--tree-alone", "no-such"], "no command shape: no-such"),
        ):
            err = io.StringIO()
            with self.subTest(why=why), unittest.mock.patch.object(
                separation, "baseline_problem", return_value=(BASE, None)
            ), contextlib.redirect_stderr(err), self.assertRaises(SystemExit):
                measure.main(argv)
            self.assertIn(why, err.getvalue())

    def test_neither_arm_goes_first_more_often_over_a_sitting_at_an_odd_rep_count(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = self._session(tmp)
            first: list[tuple[str, str]] = []

            def take(spec, rep):
                if not first or first[-1][0] != f"{spec.input}/{rep}":
                    first.append((f"{spec.input}/{rep}", session.arm.build))
                session._last_killed = False
                session._last_stdout = {}
                session._last_instrument = {}
                session._last_rss = None
                return 1.0

            session.take = take
            legs = [runspec.RunSpec("pgdt", name, "parse", "warm", "") for name in ("a", "b", "c")]
            floor = runspec.RunSpec("none", "control", "dd", "warm", "")
            # Two figures' sweeps: the surplus alternates across them too.
            session._sweep_one("f", [legs[0], floor, legs[1]], 3)
            session._sweep_one("g", [legs[2]], 3)
        by_leg: dict[str, list[str]] = {}
        for at, build in first:
            by_leg.setdefault(at.split("/")[0], []).append(build)
        # Each leg alternates rep by rep, its surplus to one arm…
        self.assertEqual(by_leg["a"], ["tree", "baseline", "tree"])
        self.assertEqual(by_leg["b"], ["baseline", "tree", "baseline"])
        self.assertEqual(by_leg["c"], ["tree", "baseline", "tree"])
        # …and the floor, taken under one arm, moves no leg's turn.
        self.assertEqual(by_leg["control"], ["tree"] * 3)
        shipped = [b for leg in ("a", "b", "c") for b in by_leg[leg]]
        self.assertLessEqual(abs(shipped.count("tree") - shipped.count("baseline")), 1)

    def test_a_shipped_leg_runs_the_build_its_arm_names_and_nothing_else_moves(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = self._session(tmp)
            with unittest.mock.patch.object(
                checkout, "ensure_baseline_binary", return_value=Path("/b/pgdt-baseline")
            ):
                self.assertEqual(session.binary_path("pgdt"), session.cfg.bin_pgdt)
                session.arm = session.arms[1]
                self.assertEqual(session.binary_path("pgdt"), Path("/b/pgdt-baseline"))
                self.assertEqual(session.binary_path("dfcli"), Path("/b/pgdt-baseline"))
                self.assertEqual(
                    session.binary_path("dfcli", machine_state.TREE_BUILD), session.cfg.bin_pgdt
                )

    def test_each_build_reads_the_cache_it_built(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = self._session(tmp)
            dump = Path(tmp) / "control.sql"
            session.input_path = lambda name, regime: dump
            builder = declaration.Prebuilt(reads="q", builder="b {cache}")
            session._prebuilt_reads = lambda: builder
            with unittest.mock.patch.object(
                checkout, "ensure_baseline_binary", return_value=Path("/b/pgdt-baseline")
            ):
                session.prebuild(
                    [
                        runspec.RunSpec("dfcli", "control", "q", "warm", ""),
                        runspec.RunSpec("alloc:system", "control", "q-other", "warm", ""),
                    ]
                )
        self.assertEqual(
            session._prebuilt,
            {
                (dump, "tree"): Path(tmp) / "control.sql.pgdt",
                (dump, "baseline"): Path(tmp) / "control.sql.baseline.pgdt",
            },
        )


class Separation(unittest.TestCase):
    def test_chance_is_one_ordering_of_the_interleave(self):
        self.assertEqual(round(1 / separation.chance(3, 3)), 20)
        self.assertEqual(round(1 / separation.chance(5, 5)), 252)
        self.assertEqual(round(1 / separation.chance(6, 6)), 924)

    def test_a_cell_is_a_shipped_leg_s_wall_both_builds_took(self):
        raw = _raw(
            {"f/pgdt/c/parse/warm": [2.0], "f/dfcli/c/q/warm": [1.0], "f/none/c/dd/warm": [3.0],
             "f/alloc:system/c/parse/warm": [1.0], "f/pgdt/c/killed/warm": []},
            {"f/pgdt/c/parse/warm": [1.0], "f/dfcli/c/q/warm": [1.0], "f/pgdt/c/killed/warm": [1.0]},
        )
        self.assertEqual(sorted(separation.cells(raw)), ["f/dfcli/c/q/warm", "f/pgdt/c/parse/warm"])
        with self.assertRaises(ValueError):
            separation.cells({"commit": "abc", "arms": {"names": [TREE_ARM, "pinned+staged"]}})

    def test_a_cell_separates_only_where_every_tree_rep_is_slower_than_every_baseline_rep(self):
        raw = _raw(
            {"f/pgdt/a/p/warm": [1.3, 1.4, 1.5], "f/pgdt/b/p/warm": [1.0, 1.4, 1.5],
             "f/pgdt/c/p/warm": [0.5, 0.6, 0.7], "f/pgdt/d/p/warm": [1.2, 1.3, 1.4]},
            {"f/pgdt/a/p/warm": [1.0, 1.1, 1.2], "f/pgdt/b/p/warm": [1.0, 1.1, 1.2],
             "f/pgdt/c/p/warm": [1.0, 1.1, 1.2], "f/pgdt/d/p/warm": [1.0, 1.1, 1.2]},
        )
        split, expected = separation.separated(raw)
        # Meeting at one value is no separation, as `resolved_above` reads it.
        self.assertEqual(split, {"f/pgdt/a/p/warm": "slower", "f/pgdt/c/p/warm": "faster"})
        self.assertAlmostEqual(expected, 4 / 20)
        text, stops = separation.separation_table(raw)
        self.assertFalse(stops)
        self.assertIn("**1 separate slower**, 0.20 expected by chance; 1 separate faster", text)
        self.assertIn(f"--baseline {BASE[:10]} --figure f`", text)

    def test_an_a_a_counts_either_way_and_re_takes_every_figure_it_counts(self):
        raw = _raw(
            {"f/pgdt/a/p/warm": [2.0], "g/pgdt/b/p/warm": [1.0], "h/pgdt/c/p/warm": [1.0]},
            {"f/pgdt/a/p/warm": [1.0], "g/pgdt/b/p/warm": [2.0], "h/pgdt/c/p/warm": [1.0]},
            identical=True,
        )
        self.assertEqual(separation.counted(raw), {"f/pgdt/a/p/warm": "slower", "g/pgdt/b/p/warm": "faster"})
        text, stops = separation.separation_table(raw)
        self.assertFalse(stops)
        self.assertIn("an A/A: 3 cells, **2 separate either way** (1 slower, 1 faster), 3.00 expected", text)
        self.assertIn("--figure f,g`", text)
        # A cell separating the other way in the re-take is not "twice".
        again = _raw(
            {"f/pgdt/a/p/warm": [1.0], "g/pgdt/b/p/warm": [1.0]},
            {"f/pgdt/a/p/warm": [2.0], "g/pgdt/b/p/warm": [2.0]},
            identical=True,
        )
        text, stops = separation.separation_table(raw, again)
        self.assertTrue(stops)
        self.assertIn("**1 cell(s) separate the same way twice**: `g/pgdt/b/p/warm`.", text)
        # Every counted cell's figure must be re-taken.
        with self.assertRaisesRegex(ValueError, "re-take g"):
            separation.separation_table(raw, _raw({"f/pgdt/a/p/warm": [2.0]}, {"f/pgdt/a/p/warm": [1.0]}, identical=True))

    def test_a_cell_stops_only_when_it_separates_in_the_re_take_too(self):
        first = _raw({"f/pgdt/a/p/warm": [2.0], "g/pgdt/b/p/warm": [2.0]},
                     {"f/pgdt/a/p/warm": [1.0], "g/pgdt/b/p/warm": [1.0]})
        again = _raw({"f/pgdt/a/p/warm": [2.0], "g/pgdt/b/p/warm": [1.0]},
                     {"f/pgdt/a/p/warm": [1.0], "g/pgdt/b/p/warm": [2.0]})
        text, stops = separation.separation_table(first, again)
        self.assertTrue(stops)
        self.assertIn(
            "**1 cell(s) separate the same way twice**: `f/pgdt/a/p/warm`; of 0 faster, the re-take holds 0", text
        )
        # The other way round is said beside it and stops nothing.
        text, stops = separation.separation_table(again, again)
        self.assertTrue(stops)
        self.assertIn("of 1 faster, the re-take holds 1, 1 separating faster twice: `g/pgdt/b/p/warm`", text)
        faster_only = _raw({"g/pgdt/b/p/warm": [1.0]}, {"g/pgdt/b/p/warm": [2.0]})
        text, stops = separation.separation_table(faster_only, _raw({}, {}))
        self.assertFalse(stops)
        self.assertIn("of 1 faster, the re-take holds 0, 0 separating faster twice.", text)
        with self.assertRaises(ValueError):
            separation.separation_table(first, _raw({}, {}, sha="other"))

    def test_a_shift_one_slow_baseline_rep_hides_is_marked_and_moves_no_exit(self):
        raw = _raw(
            # `a` slower by 5% in two pairs of three, its first baseline rep the slowest; `b` by 2%
            # in all three; `c` faster by 5% in all three.
            {"f/pgdt/a/p/warm": [1.05, 1.05, 2.10], "f/pgdt/b/p/warm": [1.02, 2.04, 1.02],
             "f/pgdt/c/p/warm": [0.95, 1.90, 0.95]},
            {"f/pgdt/a/p/warm": [3.00, 1.00, 2.00], "f/pgdt/b/p/warm": [1.00, 2.00, 1.00],
             "f/pgdt/c/p/warm": [1.00, 2.00, 1.00]},
        )
        text, stops = separation.separation_table(raw)
        self.assertFalse(stops)
        self.assertIn("**0 separate slower**", text)
        self.assertIn("**1 of 3 cells slower past small**, a median change of 3% or more", text)
        self.assertIn("| f | `pgdt/a/p/warm` | **+5.00%, past small** | 2 of 3 |", text)
        self.assertIn("| f | `pgdt/b/p/warm` | +2.00% | 3 of 3 |", text)
        self.assertIn("| f | `pgdt/c/p/warm` | -5.00% | 0 of 3 |", text)
        # Marked in the re-take too, it is still no verdict; one the re-take
        # does not hold says so.
        again = _raw({"f/pgdt/a/p/warm": [1.10, 1.0]}, {"f/pgdt/a/p/warm": [1.0, 1.0]})
        text, stops = separation.separation_table(raw, again)
        self.assertFalse(stops)
        self.assertIn("**+5.00%, past small** | 2 of 3 | **+5.00%, past small** | 1 of 2 |", text)
        self.assertIn("| +2.00% | 3 of 3 | — | — |", text)

    def test_a_cell_with_a_killed_run_has_no_pairs(self):
        key = "f/pgdt/a/p/warm"
        raw = _raw({key: [1.0, 2.0], "f/pgdt/b/p/warm": [1.0]}, {key: [2.0, 1.0], "f/pgdt/b/p/warm": [1.0]})
        spec = {"binary": "pgdt", "input": "a", "command": "p", "regime": "warm", "label": ""}
        raw["runs"] = [{"figure": "f", "spec": spec, "killed": True}]
        self.assertEqual(separation.paired(raw), {"f/pgdt/b/p/warm": [0.0]})
        self.assertIn("| f | `pgdt/a/p/warm` | — | — |", separation.paired_table(raw))

    def test_a_gate_cell_separating_twice_is_handed_to_the_layout_test(self):
        first = _raw({"f/pgdt/a/p/warm": [2.0]}, {"f/pgdt/a/p/warm": [1.0]})
        text, _ = separation.separation_table(first, first)
        self.assertIn("`measure.py --count-cells <this> <re-take>`", text)
        self.assertIn(f"--baseline {BASE[:10]} --aligned --figure f`", text)
        # An aligned sitting is that test's own, and says so.
        aligned = _raw({"f/pgdt/a/p/warm": [2.0]}, {"f/pgdt/a/p/warm": [1.0]})
        aligned["builds"]["aligned"] = True
        text, _ = separation.separation_table(aligned, aligned)
        self.assertIn("both built with every function aligned", text)
        self.assertNotIn("--count-cells", text)

    def test_the_legs_a_baseline_did_not_take_are_recorded_and_named(self):
        cfg = config.Config(baseline=BASE, tree_alone=("parse",), dry_run=True)
        with unittest.mock.patch.object(checkout, "ensure_baseline_binary", return_value=Path("/b")), \
             unittest.mock.patch.object(checkout, "ensure_tree_binary", return_value=Path("/t")), \
             unittest.mock.patch.object(separation, "moved_paths", return_value={}):
            record = separation.builds_record(cfg, [], lambda _m: None)
        self.assertEqual(record["tree_alone"], ["parse"])
        raw = _raw({"f/pgdt/a/p/warm": [1.0], "f/pgdt/a/parse/warm": [1.0]}, {"f/pgdt/a/p/warm": [1.0]})
        self.assertNotIn("no cell here", separation.separation_table(raw)[0])
        raw["builds"]["tree_alone"] = record["tree_alone"]
        text, _ = separation.separation_table(raw)
        self.assertIn("**Taken on the tree's build alone, and no cell here**: `parse`.", text)
        self.assertIn(": 1 cells, ", text)

    def test_an_aligned_sitting_records_both_builds_aligned(self):
        self.assertIn("aligned", config.Config(baseline=BASE, aligned=True).unpublishable_reason)
        cfg = config.Config(baseline=BASE, aligned=True, dry_run=True)
        with unittest.mock.patch.object(checkout, "ensure_baseline_binary", return_value=Path("/b")), \
             unittest.mock.patch.object(
                 checkout, "ensure_tree_binary", return_value=Path("/t")
             ) as tree, \
             unittest.mock.patch.object(separation, "moved_paths", return_value={}):
            record = separation.builds_record(cfg, [], lambda _m: None)
        tree.assert_called_once()
        self.assertTrue(record["aligned"])

    def test_an_aligned_sitting_times_the_aligned_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = config.Config(baseline=BASE, aligned=True, dry_run=True, warm_dir=Path(tmp))
            session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
            with unittest.mock.patch.object(checkout, "ensure_tree_binary", return_value=Path("/t")):
                self.assertEqual(session.binary_path("pgdt"), Path("/t"))

    def test_a_baseline_is_an_ancestor_of_the_tree(self):
        with unittest.mock.patch.object(git, "resolve_commit", return_value=None):
            self.assertIn("names no commit", separation.baseline_problem("nope")[1])
        with unittest.mock.patch.object(git, "resolve_commit", return_value=BASE), \
             unittest.mock.patch.object(git, "is_ancestor", return_value=False):
            self.assertIn("no ancestor of HEAD", separation.baseline_problem("x")[1])
        with unittest.mock.patch.object(git, "resolve_commit", return_value=BASE), \
             unittest.mock.patch.object(git, "is_ancestor", return_value=True), \
             unittest.mock.patch.object(checkout, "image_refusal", return_value="moved"):
            self.assertEqual(separation.baseline_problem("x"), (BASE, "moved"))

    def test_the_commits_moving_a_figure_s_paths_are_named(self):
        fig = unittest.mock.Mock(id="f", depends=("crates/a", "scripts/b.py"))
        touching = {"crates/a": ["c1", "c2"], "scripts/b.py": ["c2"]}
        with unittest.mock.patch.object(git, "commits_touching", return_value=touching), \
             unittest.mock.patch.object(git, "dirty_paths", return_value={"crates/a/x.rs", "docs/y.md"}):
            self.assertEqual(
                separation.moved_paths([fig], BASE), {"f": ["c1", "c2", "dirty: crates/a/x.rs"]}
            )

    def test_the_flags_reach_their_commands_and_refuse_before_building(self):
        with unittest.mock.patch.object(separation, "cmd_separation", return_value=0) as cmd:
            self.assertEqual(measure.main(["--separation", "a", "b"]), 0)
        cmd.assert_called_once_with(["a", "b"])
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            measure.main(["--separation", "a", "b", "c"])
        with unittest.mock.patch.object(
            separation, "baseline_problem", return_value=(BASE, "no ancestor")
        ), unittest.mock.patch.object(checkout, "ensure_baseline_binary") as built, \
             contextlib.redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit):
            measure.main(["--baseline", "x", "--figure", "chunk-size", "--alone", "--dry-run"])
        built.assert_not_called()
        self.assertIn("--baseline refused: no ancestor", err.getvalue())
        with contextlib.redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit):
            measure.main(["--aligned", "--figure", "chunk-size", "--alone", "--dry-run"])
        self.assertIn("name the baseline", err.getvalue())


if __name__ == "__main__":
    unittest.main()
