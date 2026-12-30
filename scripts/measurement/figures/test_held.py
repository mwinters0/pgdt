"""Tests of `measurement.figures.held`."""

from __future__ import annotations

import tempfile
import types
import unittest
from pathlib import Path

from measurement import borrowing
from measurement import config
from measurement import inputs
from measurement import parsing
from measurement import replay
from measurement import shapes
from measurement.figures import held
from measurement.figures import parallel
from measurement.figures import register
from measurement.figures import stand_ins


class HeldUnitJoin(unittest.TestCase):
    """`held-unit-join`: a metadata-level parse over `insert_held`.

    Each way a leg can time something other than `parallel-scan-throughput`'s
    row over another input is held here: a shape of its own, a leg differing
    from the other by more than the count, and a declaration missing the
    thread each held line's read and draw cross."""

    def test_it_is_taken_and_borrows_nothing(self):
        # Sharing nothing is what lets it be published outside the sweep, its
        # marker naming its own commit (`measurements.md`, "A figure may be
        # published outside the sweep").
        fig = register.SELECTABLE_BY_ID[held.FIGURE]
        self.assertIn(fig, register.FIGURES)
        self.assertEqual(fig.shares, ())
        self.assertEqual(borrowing.entangled_with(fig.id), [])
        self.assertEqual(fig.warm_inputs, ("insert_held",))
        self.assertEqual(fig.memory, shapes.PARALLEL_MEMORY)

    def test_it_reads_the_input_a_count_pair_counts(self):
        # `--count-pair`'s `insert_held` row counts the work; this figure
        # holds its wall, over the same bytes.
        self.assertEqual(held.HELD_INPUT, inputs.INSERT_RUN_INPUTS[1])
        self.assertEqual(held.HELD_INPUT, "insert_held")

    def test_it_declares_the_thread_each_held_line_crosses(self):
        depends = register.SELECTABLE_BY_ID[held.FIGURE].depends
        for path in (
            *(f"crates/pgdt-io/src/{name}.rs" for name in ("kept", "kept/reader", "ledger", "ledger/park")),
            "crates/pgdt-dump/src/scan/chunked.rs",
            "crates/pgdt-dump/src/scan/run.rs",
            "crates/pgdt-mapping/src/forward.rs",
            "crates/pgdt-mapping/src/interior/run.rs",
            "scripts/generate_insert_run_bench.py",
        ):
            with self.subTest(path=path):
                self.assertIn(path, depends)

    def test_its_legs_are_the_parallel_figures_rows(self):
        stated, unstated = (shape for shape, _ in held.HELD_LEGS)
        self.assertEqual(stated, f"parse-jobs-{shapes.PARALLEL_BASELINE}")
        self.assertEqual(unstated, shapes.PARALLEL_UNSTATED)
        self.assertIn(unstated, shapes._UNSTATED_JOBS)
        self.assertEqual(shapes.stated_threads(stated), 1)
        self.assertIsNone(shapes.stated_threads(unstated))

    def test_the_legs_differ_by_the_count_alone(self):
        stated, unstated = (shapes._script(shape) for shape, _ in held.HELD_LEGS)
        self.assertIn(" --jobs 1 ", stated)
        self.assertEqual(unstated, stated.replace("--jobs 1 ", ""))
        for script in (stated, unstated):
            with self.subTest(script=script):
                self.assertTrue(script.startswith("time /pgdt parse "), script)
                self.assertEqual(script.count("time "), 1)
                self.assertIn(shapes.NO_STATISTICS, script)
                self.assertNotIn(shapes.STRICT_FLAG, script)

    def test_every_leg_reads_the_one_input_warm(self):
        specs = held._held_specs()
        self.assertEqual([s.command for s in specs], [shape for shape, _ in held.HELD_LEGS])
        self.assertEqual({(s.binary, s.input, s.regime) for s in specs}, {("pgdt", "insert_held", held.REGIME)})

    def test_every_leg_runs_under_the_probe_as_its_row_does(self):
        # `parallel-scan-throughput` runs every `insert_run` `parse` row under
        # the probe's environment; a leg here differing by its input alone
        # runs under it too, and reads its input as that figure's run shape.
        rows = {
            s.command: s.env
            for s in parallel._parallel_specs()
            if s.input == "insert_run" and s.regime == held.REGIME
        }
        for spec in held._held_specs():
            with self.subTest(leg=spec.command):
                self.assertEqual(spec.env, parsing.PROBE_ENV)
                self.assertEqual(rows[spec.command], spec.env)
        self.assertEqual(held.HELD_SHAPES, {"insert_held": parallel.PROBED_SHAPES["insert_run"]})

    def _session(self, statuses=None, windows=None):
        specs = held._held_specs()
        session = types.SimpleNamespace(
            statuses={s.key(held.FIGURE): [{}] * 5 for s in specs},
            windows={s.key(held.FIGURE): [[]] * 5 for s in specs},
        )
        stand = [stand_ins.parallel_scan(specs[1], bytes([rep] * 8)) for rep in range(5)]
        session.statuses[specs[1].key(held.FIGURE)] = [dict(s.status) for s in stand]
        session.windows[specs[1].key(held.FIGURE)] = [list(s.windows) for s in stand]
        for channel, given in (("statuses", statuses), ("windows", windows)):
            getattr(session, channel).update(given or {})
        return specs, session

    def _render(self, session):
        specs = held._held_specs()
        raw = {
            "readings": {s.key(held.FIGURE): [1.0] * 5 for s in specs},
            "windows": session.windows,
            "statuses": session.statuses,
            "input_sizes": {name: 1 << 30 for name in inputs.INPUTS},
        }
        with tempfile.TemporaryDirectory() as tmp:
            replayed = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            replayed.figure_id = held.FIGURE
            return held.run_held_unit_join(replayed)

    def test_the_unstated_cell_says_its_ceiling_and_settled_width(self):
        _, session = self._session()
        body = self._render(session)
        self.assertIn(f"ceiling {shapes.PARALLEL_JOBS[-1]}, settled at 4 · within 1j's range", body)
        unstated = held._held_specs()[1].key(held.FIGURE)
        session.statuses[unstated] = [{}] * 5
        with self.assertRaises(RuntimeError) as caught:
            self._render(session)
        self.assertIn("did not probe", str(caught.exception))

    def test_legs_reading_what_their_rows_read_pass(self):
        specs, session = self._session()
        self.assertEqual(held.held_problems(specs, session), [])

    def test_a_leg_not_reading_what_its_row_reads_is_refused(self):
        stated, unstated = (s.key(held.FIGURE) for s in held._held_specs())
        window = {"shape": "run", "width": 2, "pieces": 2, "bytes": 1, "nanos": 1, "closes": False}
        status = {"ceiling": 24, "insert_width": 4}
        for name, statuses, windows in (
            # The unstated leg saying no ceiling: it did not probe.
            ("no ceiling", {unstated: [{}]}, None),
            # Its input read as a `COPY` block's rows, not a run's tuples.
            ("rows' width", {unstated: [{"ceiling": 24, "copy_width": 4}]}, None),
            # A window of another shape than a run's.
            ("rows' window", {unstated: [status]}, {unstated: [[window | {"shape": "rows"}]]}),
            # The `--jobs 1` leg cutting a window, a serial pass cutting none.
            ("a serial window", None, {stated: [[window], [], [], [], []]}),
            # No status kept at all.
            ("nothing kept", {unstated: []}, None),
        ):
            with self.subTest(name=name):
                specs, session = self._session(statuses, windows)
                problems = held.held_problems(specs, session)
                self.assertEqual(len(problems), 1, problems)


if __name__ == "__main__":
    unittest.main()
