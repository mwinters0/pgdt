"""Tests of `measurement.figures.held`."""

from __future__ import annotations

import unittest

from measurement import borrowing
from measurement import inputs
from measurement import shapes
from measurement.figures import declaration
from measurement.figures import held
from measurement.figures import register


class HeldUnitJoin(unittest.TestCase):
    """`held-unit-join`: a metadata-level parse over `insert_held`.

    Each way a leg can time something other than `parallel-scan-throughput`'s
    row over another input is held here: a shape of its own, a leg differing
    from the other by more than the count, and a declaration missing the
    thread each held line's read and draw cross."""

    def test_it_is_registered_untaken_and_borrows_nothing(self):
        # Sharing nothing is what lets it be published outside the sweep, its
        # marker naming its own commit (`measurements.md`, "A figure may be
        # published outside the sweep").
        fig = register.SELECTABLE_BY_ID[held.FIGURE]
        self.assertIn(fig, register.UNTAKEN)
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
            *declaration.KEPT,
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


if __name__ == "__main__":
    unittest.main()
