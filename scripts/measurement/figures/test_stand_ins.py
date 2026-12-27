"""Tests for the dry-run stand-ins and the session reading them off the figure in hand."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from measurement import config
from measurement import gzip_charge
from measurement import inputs
from measurement import runspec
from measurement import shapes
from measurement import staging
from measurement import timing
from measurement.figures import long_line
from measurement.figures import register
from measurement.figures import runners
from measurement.figures import stand_ins
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class StandIns(unittest.TestCase):
    def _session(self, figure):
        cfg = config.Config(dry_run=True)
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        session.figure_id = figure
        session.input_path = lambda name, regime: Path("/dev/null")
        session.binary_path = lambda which: Path(f"/bin/{which}")
        return session

    def test_the_session_reports_the_stand_in_its_figure_declares(self):
        spec = runspec.RunSpec("dfcli", "dynfilter", shapes.DYNFILTER_STARTUP, "warm", "")
        session = self._session("dynamic-filter-topk")
        session.time_run(spec)
        self.assertEqual(session._last_stdout, {"startup_answer": "1"})
        # The same leg under a figure declaring no stand-in reports nothing:
        # the session knows no family of its own.
        self.assertIsNone(register.EVERY_BY_ID["map-only"].stand_in)
        session = self._session("map-only")
        session.time_run(spec)
        self.assertEqual(session._last_stdout, {})

    def test_a_factor_leg_names_its_factor_in_the_instrument_report_alone(self):
        spec = long_line._long_factor_specs()[0]
        self.assertTrue(spec.instrument)
        session = self._session("long-line-resident")
        session.time_run(spec)
        self.assertNotIn("planned_factor", session._last_stdout)
        self.assertIn("planned_factor", session._last_instrument)
        self.assertIn("live_peak_bytes", session._last_instrument)

    def test_a_leg_outside_the_family_reports_nothing(self):
        spec = runspec.RunSpec("pgdt", "control", "parse", "warm", "")
        for name in (
            "decode",
            "dynamic_filter",
            "parallel_scan",
            "pruning",
            "first_parse_readers",
            "gzip_first_pass",
            "gzip_resident",
            "long_line",
            "gzip_spacing",
            "xzseek",
            "reserve",
            "backfill",
        ):
            with self.subTest(name=name):
                self.assertEqual(getattr(stand_ins, name)(spec, bytes(32)), stand_ins.NOTHING)

    def test_a_gzip_resident_leg_reports_the_mirrors_bill_and_its_kinds_pass(self):
        for leg, _, kind in shapes.GZIP_RSS_LEGS:
            for jobs in shapes.GZIP_RSS_JOBS:
                with self.subTest(leg=leg, kind=kind, jobs=jobs):
                    spec = runspec.RunSpec(
                        "pgdt", leg, f"{shapes.GZIP_RSS_FAMILIES[kind]}{jobs}", "warm-parallel", ""
                    )
                    got = stand_ins.gzip_resident(spec, bytes(32)).reported
                    if kind == "indexed":
                        billed = gzip_charge.gzip_parcel_charge(gzip_charge.LIBRARY_GZIP_SPACING, jobs)
                        self.assertEqual(got, stand_ins.strict_cell(str(jobs), billed).reported)
                        continue
                    billed, _ = gzip_charge.gzip_leg_charge(kind, jobs, inputs.INPUTS[leg].nominal_bytes)
                    self.assertEqual(got["resolved_jobs"], str(jobs))
                    self.assertEqual(got["resolved_budget"], str(billed))
                    # A first pass ran on a single member; a BGZF file was walked.
                    self.assertEqual(
                        got.get("first_pass_workers"), str(jobs) if kind in shapes.GZIP_PASS_KINDS else None
                    )


def _dry_session(root: Path, figures, kind=timing.Session) -> timing.Session:
    """A dry session planned over `figures`, every directory a fresh one under
    `root`."""
    cfg = config.Config(
        dry_run=True,
        cache_dir=root / "ssd",
        warm_dir=root / "shm",
        nvme_dir=root / "nvme",
        hdd_dir=root / "hdd",
        out_dir=root / "runs",
        alloc_build_root=root / "builds",
    )
    stager = staging.Stager(cfg, lambda _m: None)
    stager.plan(figures)
    return kind(cfg, stager, lambda _m: None, root / "runs")


def _run(session: timing.Session, fig) -> str:
    """`fig`'s table, after what `emit` does for each figure before its run
    function."""
    session.figure_id = fig.id
    session.memory = fig.memory
    for name in fig.cold_inputs:
        session.stager.ensure_generated(name)
    for name in fig.nvme_inputs:
        session.stager.nvme_path(name)
    for name in fig.hdd_inputs:
        session.stager.hdd_path(name)
    session.stage(fig.id, 0)
    return runners.RUNS[fig.id](session)


class EveryFigureDryRuns(unittest.TestCase):
    """A dry sitting of every selectable figure, in the register's run order,
    renders each one's table: a renderer reading a report its figure declares
    no stand-in for refuses its legs here, not on the first sitting that
    selects it. Every directory is a fresh one, so no input already on this
    machine decides what a renderer reads."""

    def test_every_selectable_figure_renders_from_a_dry_run(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = _dry_session(Path(tmp), register.SELECTABLE)
            for fig in register.SELECTABLE:
                with self.subTest(figure=fig.id):
                    self.assertTrue(_run(session, fig))


class _FalseReports(timing.Session):
    """A dry session one of whose sweeps, the `false_sweep`th, reports falsely:
    each value a run of it states is a number no other run states, a count
    delivered among them, and it says no window, status or instrument
    count."""

    false_sweep: int | None = None
    #: How many sweeps have started, and whether one raised, which in a dry
    #: run only its check does.
    sweeps = 0
    refused_in_a_sweep = False

    def time_run(self, spec):
        seconds = super().time_run(spec)
        if self.sweeps - 1 == self.false_sweep:
            stated = str(10**9 + sum(self._dry_reps.values()))
            self._last_stdout = dict.fromkeys(("delivered", *self._last_stdout), stated)
            self._last_windows, self._last_status = [], {}
            if self._last_instrument:
                self._last_instrument = {"instrument": "none"}
        return seconds

    def sweep(self, *args):
        self.sweeps += 1
        try:
            super().sweep(*args)
        except Exception:
            self.refused_in_a_sweep = True
            raise


class EveryCheckIsReadAtTheFirstRep(unittest.TestCase):
    """A figure's check of what its runs reported is handed to its sweep, so
    legs that did not run what their rows name are refused after one rep
    (`Session.sweep`): each figure, over each of its sweeps reporting falsely,
    renders or is refused there, and never by a check read after the last
    rep alone."""

    def _refused(self, fig, false_sweep: int | None) -> tuple[int, bool]:
        """How many sweeps `fig` made, and whether one of them refused it."""
        borrowed = [register.EVERY_BY_ID[name] for name in fig.requires]
        with tempfile.TemporaryDirectory() as tmp:
            session = _dry_session(Path(tmp), [*borrowed, fig], _FalseReports)
            for source in borrowed:
                _run(session, source)
            session.sweeps, session.false_sweep = 0, false_sweep
            try:
                _run(session, fig)
            except Exception as refusal:
                self.assertTrue(session.refused_in_a_sweep, f"refused after its last rep alone: {refusal}")
            return session.sweeps, session.refused_in_a_sweep

    def test_a_figure_refusing_what_its_legs_report_does_so_in_its_sweep(self):
        refused = set()
        for fig in register.SELECTABLE:
            sweeps, _ = self._refused(fig, None)
            for n in range(sweeps):
                with self.subTest(figure=fig.id, sweep=n):
                    if self._refused(fig, n)[1]:
                        refused.add((fig.id, n))
        # Both sweeps of a figure sizing its second from its first are among
        # them, and one whose stand-in reports nothing of its own.
        for checked in (
            ("archive-entries", 0),
            ("first-parse-readers", 0),
            ("zstd-resident", 1),
            ("inflate-throughput", 0),
        ):
            self.assertIn(checked, refused)


if __name__ == "__main__":
    unittest.main()
