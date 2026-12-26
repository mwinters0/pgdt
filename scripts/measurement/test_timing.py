"""Tests of `measurement.timing`."""

from __future__ import annotations

import dataclasses
import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import gating
from measurement import machine_state
from measurement import parsing
from measurement import runspec
from measurement import shapes
from measurement import staging
from measurement import test_support
from measurement import timing
from measurement.builds import image
from measurement.figures import parallel
from measurement.figures import register
from measurement.figures import reserve
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class KillLicence(unittest.TestCase):
    """Which families may lose a leg to the kernel and continue.

    The licence is narrow on purpose. `parallel-peak-rss` once measured
    3067 MiB inside a 3072 MiB container, and a kill there is the apparatus
    failure that being loud caught; the flagless family is the opposite case,
    since the rule under test aims resident at the allocation by construction.
    """

    def test_the_flagless_family_carries_it(self):
        for spec in reserve._reserve_flagless_specs():
            with self.subTest(leg=spec.label):
                self.assertTrue(timing.kill_tolerant(spec.command))

    def test_the_mechanism_legs_carry_it_because_they_are_that_same_shape(self):
        for _, spec in reserve._reserve_mechanism_specs():
            with self.subTest(leg=spec.label):
                self.assertTrue(timing.kill_tolerant(spec.command))

    def test_the_resident_figures_that_could_hide_a_near_miss_do_not(self):
        for spec in (*parallel._parallel_rss_specs(), *test_support._peak_rss_specs()):
            with self.subTest(leg=spec.label):
                self.assertFalse(timing.kill_tolerant(spec.command))

    def test_the_stated_families_of_the_same_figure_do_not(self):
        # They state a budget far below their container, so a kill there is the
        # apparatus and not the reading.
        for spec in (*reserve._reserve_specs(), *reserve._reserve_step_specs()):
            with self.subTest(leg=spec.label):
                self.assertFalse(timing.kill_tolerant(spec.command))

    def test_no_shape_outside_the_reserve_figure_is_tolerant(self):
        for command in shapes.command_shapes():
            if command.startswith(shapes.RESERVE_FLAGLESS):
                continue
            with self.subTest(command=command):
                self.assertFalse(timing.kill_tolerant(command))


class EveryRunHasACopyOfItsOwn(unittest.TestCase):
    """A staged run's binaries are copied for it and removed after it
    (`Session.run_copies`, `Session.stage_binary`): a copy two runs shared
    would put its own speed in both."""

    TIMED = "\nreal\t0m0.012s\nuser\t0m0.008s\nsys\t0m0.004s\noom 0\noom_kill 0\n"
    SPEC = runspec.RunSpec("pgdt", "control", "parse", "cold", "")

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.built = self.root / "pgdt"
        self.built.write_bytes(b"a build")
        self.copies = self.root / "warm" / staging.STAGED_BIN_DIR

    def _session(self, **cfg):
        cfg = config.Config(warm_dir=self.root / "warm", **cfg)
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        session.input_path = lambda name, regime: Path("/dev/null")
        session.binary_path = lambda which: self.built
        #: What each step found staged: the cache drop, then the run.
        self.steps = []
        session.drop_caches = lambda: self.steps.append(("drop", self._staged()))
        return session

    def _staged(self):
        return sorted(p.read_bytes() for p in self.copies.glob("*/*"))

    def _ran(self, returncode=0):
        """A stand-in `subprocess.run`, keeping the binary each run mounted."""
        self.mounted = []

        def run(argv, **_kw):
            self.mounted.append(Path(next(a for a in argv if a.endswith(":/pgdt:ro")).split(":")[0]))
            self.steps.append(("run", self._staged()))
            return subprocess.CompletedProcess(argv, returncode, stdout="", stderr=self.TIMED)

        return unittest.mock.patch.object(subprocess, "run", run)

    def test_two_runs_mount_two_copies_each_gone_when_its_run_ends(self):
        session = self._session()
        with self._ran():
            for _ in range(2):
                session.time_run(self.SPEC)
                self.assertEqual(self._staged(), [])
        self.assertEqual(len(set(self.mounted)), 2)
        self.assertNotIn(self.built, self.mounted)
        # Made ahead of the cache drop, whose device the copy may be read off,
        # and one run's alone each time.
        self.assertEqual(self.steps, [("drop", [b"a build"]), ("run", [b"a build"])] * 2)

    def test_a_run_that_fails_leaves_no_copy(self):
        session = self._session()
        with self._ran(returncode=1), self.assertRaises(RuntimeError):
            session.time_run(self.SPEC)
        self.assertEqual(self._staged(), [])

    def test_a_binary_rewritten_under_the_sitting_is_refused(self):
        session = self._session()
        with self._ran():
            session.time_run(self.SPEC)
            self.built.write_bytes(b"another build")
            with self.assertRaisesRegex(RuntimeError, "rewritten since this sitting"):
                session.time_run(self.SPEC)
        self.assertEqual(len(self.mounted), 1)

    def test_an_unstaged_run_and_a_dry_one_copy_nothing(self):
        with self._ran():
            self._session(stage_binaries="off").time_run(self.SPEC)
        self.assertEqual(self.mounted, [self.built])
        self._session(dry_run=True).time_run(self.SPEC)
        self.assertFalse(self.copies.exists())


class TimeRunHandlesAKill(unittest.TestCase):
    """`Session.time_run`'s kill branch, which no other test reaches.

    It is the one path that only runs when something dies, so it is the one
    most likely to be wrong when it finally does — the previous sitting spent
    an hour finding that out.
    """

    EVENTS = "low 0\nhigh 0\nmax 22\noom 1\noom_kill 1\noom_group_kill 0\n"
    TIMED = "maxrss_kib=68228\n\nreal\t0m0.012s\nuser\t0m0.008s\nsys\t0m0.004s\n"

    def _session(self):
        cfg = config.Config()
        with tempfile.TemporaryDirectory() as tmp:
            session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        # A unit test builds no `peak-rss`: a fresh checkout has none to stage.
        self.enterContext(
            unittest.mock.patch.object(image, "ensure_peak_rss_binary", return_value=Path("/dev/null"))
        )
        session.figure_id = "reserve"
        session.input_path = lambda name, regime: Path("/dev/null")
        session.binary_path = lambda which: Path("/dev/null")
        return session

    def _run(self, spec, stderr, returncode):
        session = self._session()
        proc = subprocess.CompletedProcess([], returncode, stdout="", stderr=stderr)
        with unittest.mock.patch.object(subprocess, "run", lambda *a, **k: proc):
            return session, session.time_run(spec)

    def _flagless(self):
        return reserve._reserve_flagless_specs()[0]

    def test_a_killed_tolerant_leg_is_recorded_and_does_not_raise(self):
        session, _ = self._run(self._flagless(), self.TIMED + self.EVENTS, 1)
        self.assertTrue(session._last_killed)
        self.assertEqual(len(session.records), 1)
        record = session.records[0]
        self.assertTrue(record["killed"])
        self.assertEqual(record["oom_kill"], 1)
        self.assertIsNone(record["seconds"])
        self.assertIsNone(record["maxrss_kib"])
        # The bound the run still reported, under a name no fit reads.
        self.assertEqual(record["maxrss_bound_kib"], 68228)
        self.assertAlmostEqual(record["seconds_to_kill"], 0.012)

    #: A kill by the host's want of memory: the container never at its limit.
    HOST_EVENTS = EVENTS.replace("oom 1", "oom 0")

    def test_a_kill_by_the_host_ends_every_figure_the_tolerant_family_s_included(self):
        # `reserve`'s licence is a leg meeting its own ceiling. A run whose
        # command outlived the kill was still taken on a host out of memory.
        for spec in (self._flagless(), parallel._parallel_rss_specs()[0]):
            for returncode in (137, 1, 0):
                with self.subTest(leg=spec.label, returncode=returncode):
                    session, ran = self._session(), []
                    proc = subprocess.CompletedProcess(
                        [], returncode, stdout="", stderr=self.TIMED + self.HOST_EVENTS
                    )
                    with unittest.mock.patch.object(
                        subprocess, "run", lambda argv, **_k: ran.append(argv) or proc
                    ), self.assertRaises(RuntimeError) as caught:
                        session.time_run(spec)
                    self.assertIn("the apparatus failing", str(caught.exception))
                    self.assertIn("for want of the host's memory", str(caught.exception))
                    self.assertFalse(session._last_killed)
                    self.assertEqual(session.records, [])
                    # No gate twin: the kill says nothing of either build.
                    self.assertEqual(len(ran), 1)

    def test_a_non_oom_failure_of_the_same_leg_still_raises_and_says_so(self):
        with self.assertRaises(RuntimeError) as caught:
            self._run(self._flagless(), self.TIMED + self.EVENTS.replace("oom_kill 1", "oom_kill 0"), 1)
        self.assertIn("not an OOM kill", str(caught.exception))

    def test_an_unreadable_counter_raises_rather_than_reading_as_no_kill(self):
        with self.assertRaises(RuntimeError) as caught:
            self._run(self._flagless(), self.TIMED, 1)
        self.assertIn("cannot be told", str(caught.exception))

    def test_a_kill_outside_the_licence_raises_and_names_the_kill(self):
        # `parallel-peak-rss`'s shape: the near-miss that being loud caught.
        with self.assertRaises(RuntimeError) as caught:
            self._run(parallel._parallel_rss_specs()[0], self.TIMED + self.EVENTS, 1)
        self.assertIn("OOM-killed", str(caught.exception))

    def test_a_surviving_run_records_the_counter_beside_its_reading(self):
        session, seconds = self._run(
            self._flagless(), self.TIMED + self.EVENTS.replace("oom_kill 1", "oom_kill 0"), 0
        )
        self.assertFalse(session._last_killed)
        self.assertAlmostEqual(seconds, 0.012)
        self.assertEqual(session.records[0]["oom_kill"], 0)

    def test_a_run_s_windows_are_read_off_its_stderr(self):
        window = 'DEBUG scan window shape="rows" width=2 pieces=2 bytes=9 nanos=3 closes=false\n'
        session, _ = self._run(self._flagless(), window + self.TIMED, 0)
        self.assertEqual([w["bytes"] for w in session._last_windows], [9])

    def test_a_run_s_probe_status_is_read_off_its_stderr(self):
        said = "INFO scan arrangement ceiling=24\nINFO scan complete bytes=9 reached_eof=true copy_width=4\n"
        session, _ = self._run(self._flagless(), said + self.TIMED, 0)
        self.assertEqual(session._last_status, {"ceiling": 24, "copy_width": 4})

    def test_a_probed_run_s_record_keeps_its_windows_and_widths_under_either_arm(self):
        window = 'DEBUG scan window shape="rows" width=2 pieces=2 bytes=9 nanos=3 closes=false\n'
        said = "INFO scan arrangement ceiling=24\nINFO scan complete bytes=9 reached_eof=true copy_width=4\n"
        probed = runspec.RunSpec("pgdt", "control", "parse", "warm", "", env=parsing.PROBE_ENV)
        for build in (machine_state.TREE_BUILD, machine_state.BASELINE_BUILD):
            with self.subTest(build=build):
                session = self._session()
                session.arm = machine_state.Arm(build=build)
                proc = subprocess.CompletedProcess([], 0, stdout="", stderr=window + said + self.TIMED)
                with unittest.mock.patch.object(subprocess, "run", lambda *a, **k: proc):
                    session.time_run(probed)
                    session.time_run(dataclasses.replace(probed, env=None))
                kept, unprobed = session.records
                self.assertEqual([w["width"] for w in kept["windows"]], [2])
                self.assertEqual(kept["probe_status"], {"ceiling": 24, "copy_width": 4})
                self.assertIsNone(unprobed["windows"])
                self.assertIsNone(unprobed["probe_status"])

    def test_a_killed_probed_run_s_record_keeps_what_it_said(self):
        said = "INFO scan arrangement ceiling=24\n"
        spec = dataclasses.replace(self._flagless(), env=parsing.PROBE_ENV)
        session, _ = self._run(spec, said + self.TIMED + self.EVENTS, 1)
        self.assertTrue(session.records[0]["killed"])
        self.assertEqual(session.records[0]["probe_status"], {"ceiling": 24})
        self.assertEqual(session.records[0]["windows"], [])

    BUILT = "INFO scan started jobs=8 memory_bytes=100\n"

    def _built(self):
        """A leg whose script runs an untimed builder ahead of its timer."""
        return runspec.RunSpec("pgdt", "control", f"{shapes.BACKFILL_FAMILY}1", "warm", "")

    def test_a_leg_records_what_its_timed_run_said_and_nothing_its_builder_did(self):
        mark = f"{parsing.BUILDER_DONE}\n"
        own = "INFO scan started jobs=1 memory_bytes=200\n"
        for timed, want in (("", {}), (own, {"resolved_jobs": "1", "resolved_budget": "200"})):
            with self.subTest(timed=timed):
                session, seconds = self._run(self._built(), self.BUILT + mark + timed + self.TIMED, 0)
                self.assertAlmostEqual(seconds, 0.012)
                self.assertEqual(
                    {k: v for k, v in session.records[0]["reported"].items() if k.startswith("resolved_")},
                    want,
                )

    def test_a_killed_leg_whose_builder_never_finished_records_nothing_it_said(self):
        with unittest.mock.patch.object(timing, "kill_tolerant", lambda _c: True):
            session, _ = self._run(self._built(), self.BUILT + self.EVENTS, 137)
        record = session.records[0]
        self.assertTrue(record["killed"])
        self.assertEqual(record["oom_kill"], 1)
        self.assertEqual(record["reported"], {})
        self.assertIsNone(record["seconds_to_kill"])

    def test_a_session_counting_every_leg_counts_a_figure_that_declares_none(self):
        session = self._session()
        shipped = runspec.RunSpec("pgdt", "control", "parse", "warm", "")
        floor = runspec.RunSpec("none", "control", "dd", "warm", "")
        self.assertFalse(session.counted(shipped))
        session.count_every_leg = True
        self.assertTrue(session.counted(shipped))
        self.assertFalse(session.counted(floor))

    def _kill_then(self, spec, twin_stderr, twin_returncode):
        """The shipped leg killed, then its gate twin's run as given; the
        error raised, and the binaries each run asked for."""
        session = self._session()
        asked = []
        session.binary_path = lambda which: asked.append(which) or Path("/dev/null")
        procs = iter(
            [
                subprocess.CompletedProcess([], 137, stdout="", stderr=self.TIMED + self.EVENTS),
                subprocess.CompletedProcess(
                    [], twin_returncode, stdout="", stderr=twin_stderr
                ),
            ]
        )
        with unittest.mock.patch.object(subprocess, "run", lambda *a, **k: next(procs)):
            with self.assertRaises(RuntimeError) as caught:
                session.time_run(spec)
        return str(caught.exception), asked

    def test_a_kill_outside_the_licence_is_read_on_the_gate_build_before_it_raises(self):
        # A kill is a gate reading wherever it lands: the error has to say
        # whether the platform allocator's build of the same leg survived.
        text, asked = self._kill_then(
            parallel._parallel_rss_specs()[0],
            self.TIMED + self.EVENTS.replace("oom_kill 1", "oom_kill 0"),
            0,
        )
        self.assertEqual(asked, ["pgdt", gating.GATE_BINARY])
        self.assertIn("survived at 66.63 MiB", text)
        self.assertIn("the shipped build alone", text)
        self.assertIn("D13", text)

    def test_a_kill_on_both_legs_says_it_is_not_the_allocators(self):
        text, _ = self._kill_then(parallel._parallel_rss_specs()[0], self.TIMED + self.EVENTS, 137)
        self.assertIn("was OOM-killed too", text)
        self.assertIn("KD34", text)

    def test_a_twin_the_host_killed_classifies_nothing(self):
        text, _ = self._kill_then(parallel._parallel_rss_specs()[0], self.TIMED + self.HOST_EVENTS, 137)
        self.assertIn("the kill is not classified", text)
        self.assertIn("for want of the host's memory", text)
        self.assertNotIn("was OOM-killed too", text)

    def test_a_twin_failing_another_way_classifies_nothing(self):
        text, _ = self._kill_then(
            parallel._parallel_rss_specs()[0],
            self.TIMED + self.EVENTS.replace("oom_kill 1", "oom_kill 0"),
            1,
        )
        self.assertIn("failed another way", text)
        self.assertNotIn("survived", text)

    def test_a_kill_of_a_build_that_does_not_ship_has_no_twin(self):
        # The gate is the shipped build's: an instrument or another allocator
        # leg killed raises as before, one run and no second.
        spec = dataclasses.replace(parallel._parallel_rss_specs()[0], binary="alloc:jemalloc")
        session = self._session()
        asked = []
        session.binary_path = lambda which: asked.append(which) or Path("/dev/null")
        proc = subprocess.CompletedProcess([], 137, stdout="", stderr=self.TIMED + self.EVENTS)
        with unittest.mock.patch.object(subprocess, "run", lambda *a, **k: proc):
            with self.assertRaises(RuntimeError) as caught:
                session.time_run(spec)
        self.assertEqual(asked, ["alloc:jemalloc"])
        self.assertNotIn("gate twin", str(caught.exception))


class TimeRunHoldsALegsOwnContainer(unittest.TestCase):
    """A leg stating its own container runs only in one its figure declares
    (`Figure.leg_memory`), the set `memory_preflight` held to the ceiling."""

    TIMED = "\nreal\t0m0.012s\nuser\t0m0.008s\nsys\t0m0.004s\n"

    def _argv(self, figure, spec):
        cfg = config.Config()
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        session.figure_id = figure
        session.input_path = lambda name, regime: Path("/dev/null")
        session.binary_path = lambda which: Path("/dev/null")
        argvs = []

        def run(argv, *a, **k):
            argvs.append(argv)
            return subprocess.CompletedProcess(argv, 0, stdout="", stderr=self.TIMED)

        with unittest.mock.patch.object(subprocess, "run", run):
            session.time_run(spec)
        return argvs[-1]

    def test_a_declared_limit_is_the_leg_s_container(self):
        spec = runspec.RunSpec("pgdt", "control", "parse", "warm", "leg", memory="1g")
        argv = self._argv("reserve", spec)
        self.assertEqual(argv[argv.index("-m") + 1], "1g")

    def test_an_undeclared_limit_is_refused_before_it_runs(self):
        for figure, memory in (("reserve", "3g"), ("blocks", "1g"), ("", "1g")):
            with self.subTest(figure=figure, memory=memory):
                spec = runspec.RunSpec("pgdt", "control", "parse", "warm", "leg", memory=memory)
                with self.assertRaises(RuntimeError) as caught:
                    self._argv(figure, spec)
                self.assertIn("leg_memory", str(caught.exception))


class TimeRunMountsTheCacheOut(unittest.TestCase):
    """The warm directory is mounted where a shape writes its cache out, for
    the shapes `shapes.CACHE_OUT_SHAPES` names and no other."""

    TIMED = "\nreal\t0m0.012s\nuser\t0m0.008s\nsys\t0m0.004s\n"

    def _mounts(self, command):
        cfg = config.Config()
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        session.figure_id = "blocks"
        session.input_path = lambda name, regime: Path("/dev/null")
        session.binary_path = lambda which: Path("/dev/null")
        argvs = []

        def run(argv, *a, **k):
            argvs.append(argv)
            return subprocess.CompletedProcess(argv, 0, stdout="", stderr=self.TIMED)

        with unittest.mock.patch.object(subprocess, "run", run):
            session.time_run(runspec.RunSpec("pgdt", "blocks4000", command, "warm", command))
        return [argvs[-1][i + 1] for i, a in enumerate(argvs[-1]) if a == "-v"]

    def test_a_cache_out_shape_has_the_warm_directory_at_its_mount(self):
        for command in shapes.CACHE_OUT_SHAPES:
            with self.subTest(command=command):
                self.assertIn(
                    f"{config.Config().warm_dir}:{shapes.CACHE_OUT_MOUNT}", self._mounts(command)
                )

    def test_another_shape_has_nothing_there(self):
        mounts = self._mounts("parse")
        self.assertFalse([m for m in mounts if m.endswith(f":{shapes.CACHE_OUT_MOUNT}")], mounts)



class SweepKeepsTheProbesWindows(unittest.TestCase):
    """A probed leg's windows are kept a list per accepted rep, a serial
    rep's empty one included, and an unprobed leg's not at all."""

    def test_only_a_probed_leg_s_reps_are_kept(self):
        cfg = config.Config(dry_run=True)
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        session.figure_id = parallel.FIGURE
        session.input_path = lambda name, regime: Path("/dev/null")
        session.binary_path = lambda which: Path(f"/bin/{which}")
        specs = [
            s
            for s in parallel._parallel_specs()
            if s.regime == "warm-parallel"
            and s.command in ("parse-jobs-1", "parse-jobs-2", shapes.PARALLEL_UNSTATED)
        ]
        session._sweep_one(parallel.FIGURE, specs, 2)
        for spec in specs:
            key = spec.key(parallel.FIGURE)
            with self.subTest(spec=spec.label):
                if spec.env != parsing.PROBE_ENV:
                    self.assertNotIn(key, session.windows)
                    self.assertNotIn(key, session.statuses)
                elif spec.command == "parse-jobs-1":
                    self.assertEqual(session.windows[key], [[], []])
                    self.assertEqual(session.statuses[key], [{}, {}])
                elif spec.command == shapes.PARALLEL_UNSTATED and spec.input == "control":
                    # What its pass said it chose, a dict a rep.
                    self.assertEqual(len(session.statuses[key]), 2)
                    self.assertTrue(all(rep["ceiling"] for rep in session.statuses[key]))
                elif spec.command != shapes.PARALLEL_UNSTATED:
                    self.assertEqual(len(session.windows[key]), 2)
                    self.assertTrue(all(rep for rep in session.windows[key]))
        self.assertTrue(any(s.env is None for s in specs))


class AFigureIsRefusedAtItsFirstRep(unittest.TestCase):
    """`Session.sweep` reads its figure's check once the first rep is in, so
    legs that did not run what their rows name cost one rep and not all of
    them, which on `archive-entries`' first sitting was ninety runs."""

    def _session(self, baseline=None):
        cfg = config.Config(dry_run=True, baseline=baseline)
        self.logged: list[str] = []
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), self.logged.append)
        session.stage = lambda figure, group: None
        self.ran: list[tuple[str, str]] = []

        def take(spec, rep):
            self.ran.append((spec.label, session.arm.build))
            session._last_stdout = {"rep": str(rep)}
            return 1.0

        session.take = take
        return session

    def _legs(self, *names, inp="control"):
        return [runspec.RunSpec("pgdt", inp, "parse", "warm", name, env=f"LEG={name}") for name in names]

    def test_a_refusal_stops_the_sweep_with_one_rep_of_every_leg_under_every_arm(self):
        session = self._session(baseline="0" * 40)
        legs = self._legs("a", "b")

        def check(read):
            self.assertEqual(read, legs)
            self.assertEqual(session.arm.build, machine_state.TREE_BUILD)
            self.assertEqual({session.reported[s.key("f")]["rep"] for s in read}, {"0"})
            raise RuntimeError("the legs answered differently")

        with self.assertRaisesRegex(RuntimeError, "answered differently"):
            session.sweep("f", legs, 5, check)
        builds = (machine_state.TREE_BUILD, machine_state.BASELINE_BUILD)
        self.assertEqual(sorted(self.ran), sorted((leg.label, build) for leg in legs for build in builds))
        self.assertTrue(any("after rep1 of 5" in line for line in self.logged), self.logged)

    def test_a_check_that_passes_is_read_once_and_the_sweep_goes_on(self):
        session = self._session()
        read = []
        session.sweep("f", self._legs("a", "b"), 3, read.append)
        self.assertEqual(len(read), 1)
        self.assertEqual(len(self.ran), 6)

    def test_a_split_figure_s_check_reads_each_group_beside_the_earlier_ones(self):
        fig = register.EVERY_BY_ID["backfill-reread"]
        self.assertEqual(fig.warm_groups, (("control",), ("insert_run",)))
        session = self._session()
        one, two = self._legs("a"), self._legs("b", inp="insert_run")
        read = []
        session.sweep(fig.id, [*two, *one], 2, lambda legs: read.append((list(legs), len(self.ran))))
        self.assertEqual(read, [(one, 1), ([*one, *two], 3)])


if __name__ == "__main__":
    unittest.main()
