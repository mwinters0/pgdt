"""Tests of `measurement.emit`."""

from __future__ import annotations

import contextlib
import inspect
import io
import json
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import emit
from measurement import machine_state
from measurement import quieting
from measurement import replay
from measurement import staging
from measurement.figures import register
from measurement.figures import runners
from measurement.test_support import appending


class StampingTheDocument(unittest.TestCase):
    """Which sittings may re-stamp `measurements.md`.

    The defect: `emit` decided this from the *selection*, before the first
    reading, so a sweep that selected 22 figures and took 20 emitted a full
    session stamp claiming every figure below came from it — over 20 tables,
    with the other two still standing in the document from an older sitting the
    stamp had just claimed."""

    def test_a_whole_sweep_that_took_everything_stamps(self):
        self.assertTrue(emit.stamps_the_document(True, []))

    def test_a_whole_sweep_that_lost_a_figure_does_not(self):
        self.assertFalse(
            emit.stamps_the_document(True, [("per-block-quadratic", "exited 2")])
        )

    def test_a_selection_short_of_the_sweep_never_stamps(self):
        self.assertFalse(emit.stamps_the_document(False, []))
        self.assertFalse(emit.stamps_the_document(False, [("x", "boom")]))

    def test_emit_decides_it_after_the_figure_loop_not_before(self):
        """The predicate has to be evaluated where `failures` is populated.

        Asserted on the source because the ordering *is* the fix: computing it
        early type-checks, runs, and reproduces the defect exactly."""
        source = inspect.getsource(emit.emit)
        self.assertLess(
            source.index("failures.append"),
            source.index("stamps_the_document"),
            "emit decides the stamp before a figure can have failed",
        )


class CensoredSittingsBarPublication(unittest.TestCase):
    """What `emit` does with a figure that lost a leg, and what `--render`
    reproduces."""

    def test_emit_bars_publication_and_names_the_figure(self):
        source = inspect.getsource(emit.emit)
        self.assertIn("NOT PUBLISHABLE — a leg was OOM-killed", source)
        self.assertIn("censored_note(kills)", source)
        self.assertIn("failures or censored", source)

    def test_an_untaken_instruments_sitting_can_be_re_rendered(self):
        """`render` reads `SELECTABLE_BY_ID`, which is wider than `FIGURES`.

        It looked its figures up in `FIGURES`, so a diagnostic sitting of an
        untaken instrument came back "unknown figure" — and an untaken
        instrument is the case that needs re-rendering most, being taken
        repeatedly while its renderer is still being written. The
        past sittings that need re-rendering are exactly the ones taken while
        `UNTAKEN` was not empty."""
        self.assertIn("by_id = register.SELECTABLE_BY_ID", inspect.getsource(emit.render))
        self.assertEqual(
            {f.id for f in register.SELECTABLE},
            {f.id for f in register.FIGURES} | {f.id for f in register.UNTAKEN},
        )

    def test_a_sitting_records_its_kills_so_a_render_reproduces_the_cells(self):
        # The same reconciliation `test_a_sitting_records_what_a_render_needs`
        # makes for every other recorded field: `render` reads `killed` off the
        # sitting, so `emit` must write it.
        self.assertIn('"killed": session.killed', inspect.getsource(emit.emit))
        self.assertIn('raw.get("killed"', inspect.getsource(replay.ReplaySession.__init__))
        self.assertIn("censored_note(kills)", inspect.getsource(emit.render))


class AStoppedSittingKeepsWhatItFinished(unittest.TestCase):
    """`emit` records each figure as it finishes, so a sitting stopped past one
    renders what it finished; it wrote `raw.json` only once every figure had
    run, and a sitting stopped at its nineteenth figure of 32 kept nothing."""

    def test_a_record_is_written_before_each_figure_after_the_first(self):
        source = inspect.getsource(emit.emit)
        loop = source.index("for i, fig in enumerate(figures):")
        interim = source.index("record(figures[:i], whole_sweep=False, finished=False)")
        self.assertLess(loop, interim)
        # Ahead of every way an iteration can end, the skip included.
        self.assertLess(interim, source.index("blocked = [r for r, _ in failures"))
        self.assertLess(interim, source.index("runners.RUNS[fig.id](session)"))

    def test_the_last_record_covers_the_selection_after_the_teardown(self):
        source = inspect.getsource(emit.emit)
        final = source.index("record(figures, whole_sweep=whole_sweep, finished=True)")
        self.assertLess(source.index("whole_sweep = stamps_the_document"), final)
        self.assertLess(source.index("stops.__exit__()"), final)

    def _sit(self, out_dir: Path, **teardown) -> tuple[dict, str]:
        """One figure's dry sitting under `out_dir`, its body a stand-in and
        its teardown's `cleanup` as given: the record it left."""
        fig = register.FIGURES[0]
        cfg = config.Config(dry_run=True, out_dir=out_dir, cache_dir=out_dir, warm_dir=out_dir)
        with (
            unittest.mock.patch.dict(runners.RUNS, {fig.id: lambda _s: "| the table |"}),
            unittest.mock.patch.object(staging.Stager, "preflight", return_value=[]),
            unittest.mock.patch.object(staging.Stager, "ensure_generated"),
            unittest.mock.patch.object(staging.Stager, "cleanup", **teardown),
            unittest.mock.patch.object(emit.preflight, "apparatus_preflight", return_value=[]),
            unittest.mock.patch.object(emit.preflight, "memory_preflight", return_value=[]),
            unittest.mock.patch.object(emit.preflight, "mount_preflight", return_value=[]),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            try:
                emit.emit(cfg, [fig])
            except (OSError, SystemExit):
                pass
        (run,) = out_dir.glob("measure-*")
        raw = json.loads((run / "raw.json").read_text())
        self.assertEqual(raw["figures"], [fig.id])
        return raw, (run / "tables.md").read_text()

    def test_a_sitting_stopped_or_failing_in_its_teardown_keeps_its_last_figure(self):
        for stop in (SystemExit(143), OSError("unlink")):
            with self.subTest(stop=stop), tempfile.TemporaryDirectory() as tmp:
                raw, tables = self._sit(Path(tmp), side_effect=stop)
                self.assertIn("| the table |", tables)
                self.assertIn("stopped in its teardown", "\n".join(raw["header"]))

    def test_a_sitting_whose_teardown_ends_says_nothing_of_a_stop(self):
        with tempfile.TemporaryDirectory() as tmp:
            raw, tables = self._sit(Path(tmp))
            self.assertIn("| the table |", tables)
            self.assertNotIn("stopped", "\n".join(raw["header"]))

    def test_a_record_reads_its_borrows_over_what_it_took(self):
        """A selection whose closure was whole is short of it once stopped
        inside it, so the notes are the record's, not the selection's."""
        source = inspect.getsource(emit.emit)
        body = source[source.index("def record(") : source.index("for i, fig in enumerate(figures):")]
        self.assertIn("borrowing.closure_gaps(taken)", body)
        self.assertIn("borrowing.derivation_gaps(taken)", body)
        self.assertIn('"figures": [f.id for f in taken]', body)
        self.assertIn('"selected": [f.id for f in figures]', body)
        self.assertIn("recorded_input_sizes(stager, taken)", body)
        self.assertIn("stopped_lead(len(taken), len(figures))", body)

    def test_the_lead_names_how_many_of_how_many(self):
        lead = emit.stopped_lead(19, 32)
        self.assertIn("19 of the 32 figures it selected", lead)
        self.assertIn("never a resume", lead)
        self.assertNotIn("teardown", lead)

    def test_a_write_is_whole_or_absent(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "raw.json"
            emit.write_synced(path, "first\n")
            self.assertEqual(path.read_text(), "first\n")
            emit.write_synced(path, "second\n")
            self.assertEqual(path.read_text(), "second\n")
            self.assertEqual(sorted(p.name for p in Path(tmp).iterdir()), ["raw.json"])
            # A write stopped before its rename leaves the last record.
            with unittest.mock.patch.object(emit.os, "replace", side_effect=SystemExit(143)):
                with self.assertRaises(SystemExit):
                    emit.write_synced(path, "third\n")
            self.assertEqual(path.read_text(), "second\n")


class ASittingQuietsTheMachine(unittest.TestCase):
    """`PGDT_MEASURE_QUIET` and its undo about a sitting's readings, the
    sitting itself real but for its containers, root and figure."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name)
        #: What ran, in order: the two commands, and `reading` for the figure.
        self.ran = self.out / "ran"
        self.ran.touch()

    def _sit(self, quiet: str, unquiet: str, dry_run: bool = False, reading=None) -> int:
        fig = register.FIGURES[0]
        cfg = config.Config(
            dry_run=dry_run, out_dir=self.out, cache_dir=self.out, warm_dir=self.out, quiet=quiet, unquiet=unquiet
        )

        def body(_session):
            with self.ran.open("a") as f:
                f.write("reading ")
            if reading is not None:
                raise reading
            return "| the table |"

        patched = unittest.mock.patch.object
        with (
            unittest.mock.patch.dict(runners.RUNS, {fig.id: body}),
            patched(staging.Stager, "preflight", return_value=[]),
            patched(staging.Stager, "ensure_generated"),
            patched(staging.Stager, "cleanup"),
            patched(emit.timing.Session, "stage"),
            patched(emit.leg_binaries, "binary_allocator", return_value="mimalloc"),
            patched(emit.leg_binaries, "glibc_of", return_value="2.41"),
            patched(emit.preflight, "elevation_preflight", return_value=[]),
            patched(emit.preflight, "apparatus_preflight", return_value=[]),
            patched(emit.preflight, "memory_preflight", return_value=[]),
            patched(emit.preflight, "mount_preflight", return_value=[]),
            patched(emit.preflight, "counter_preflight", return_value=[]),
            patched(machine_state, "llc_balancing", return_value=machine_state.LLC_UNREAD),
            contextlib.redirect_stdout(io.StringIO()) as said,
        ):
            try:
                return emit.emit(cfg, [fig])
            finally:
                self.said = said.getvalue()

    def _raw(self) -> dict:
        (raw,) = self.out.glob("measure-*/raw.json")
        return json.loads(raw.read_text())

    def test_the_readings_stand_between_the_command_and_its_undo(self):
        quiet = appending(self.ran, "quiet")
        self.assertEqual(self._sit(quiet, appending(self.ran, "undo")), 0)
        self.assertEqual(self.ran.read_text(), "quiet reading undo ")
        self.assertEqual(self._raw()["quiet"], {"requested": quiet, "quieted": True})
        self.assertFalse((self.out / quieting.MARKER).exists())

    def test_neither_set_runs_and_says_nothing(self):
        self.assertEqual(self._sit("", ""), 0)
        self.assertEqual(self.ran.read_text(), "reading ")
        self.assertEqual(self._raw()["quiet"], {"requested": None, "quieted": False})
        self.assertNotIn("quiet", self.said)

    def test_one_alone_is_refused_before_anything_runs(self):
        self.assertEqual(self._sit(appending(self.ran, "quiet"), ""), 2)
        self.assertEqual(self.ran.read_text(), "")
        self.assertIn("PGDT_MEASURE_UNQUIET is not", self.said)

    def test_a_failing_command_is_undone_and_no_reading_taken(self):
        quiet = appending(self.ran, "quiet", status=3)
        self.assertNotEqual(self._sit(quiet, appending(self.ran, "undo")), 0)
        self.assertEqual(self.ran.read_text(), "quiet undo ")
        self.assertIn(f"`{quiet}` exited 3: quiet said", self.said)
        self.assertIn("no reading was taken", self.said)
        self.assertFalse((self.out / quieting.MARKER).exists())
        self.assertEqual(list(self.out.glob("measure-*/raw.json")), [])

    def test_a_failing_figure_is_still_undone_after(self):
        self.assertEqual(
            self._sit(appending(self.ran, "quiet"), appending(self.ran, "undo"), reading=ValueError("boom")), 1
        )
        self.assertEqual(self.ran.read_text(), "quiet reading undo ")

    def test_a_dry_run_runs_neither_and_says_both(self):
        quiet, undo = appending(self.ran, "quiet"), appending(self.ran, "undo")
        self.assertEqual(self._sit(quiet, undo, dry_run=True), 0)
        self.assertEqual(self.ran.read_text(), "reading ")
        self.assertIn(quiet, self.said)
        self.assertIn(undo, self.said)
        self.assertFalse(self._raw()["quiet"]["quieted"])


class TheCpufreqStateIsRecorded(unittest.TestCase):
    """`raw.json`'s `cpufreq_policy`: the state a sitting ran in, whatever left it there."""

    def test_a_sitting_records_it_after_the_pin_and_whether_or_not_it_pins(self):
        source = inspect.getsource(emit.emit)
        read = source.index("machine_state.cpufreq_policy()")
        self.assertLess(source.index("governor.__enter__()"), read)
        # At the body's own depth, outside the `cfg.pin_governor` and
        # `cfg.dry_run` branches: an unpinned sitting records it too.
        self.assertEqual(source[:read].rsplit("\n", 1)[1], "    cpufreq_policy = ")
        self.assertIn('"cpufreq_policy": cpufreq_policy', source)

    def test_the_cache_aware_scheduling_state_is_recorded_beside_it_but_on_a_dry_run(self):
        source = inspect.getsource(emit.emit)
        read = source.index("machine_state.llc_balancing(cfg.elevation)")
        self.assertLess(source.index("machine_state.cpufreq_policy()"), read)
        self.assertEqual(
            source[:read].rsplit("\n", 1)[1],
            "    llc_balancing = machine_state.LLC_UNREAD if cfg.dry_run else ",
        )
        self.assertIn('"llc_balancing": llc_balancing', source)


if __name__ == "__main__":
    unittest.main()
