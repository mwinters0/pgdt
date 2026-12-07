"""Tests of `measurement.figures.backfill`."""

from __future__ import annotations

import unittest

from measurement import borrowing
from measurement import memory_model
from measurement import parsing
from measurement import shapes
from measurement.figures import backfill
from measurement.figures import declaration
from measurement.figures import register


class BackfillReread(unittest.TestCase):
    """`backfill-reread`: a strict parse over a cache a default parse wrote.

    Each way a leg can time something other than the check is held here: a
    builder inside the timer or reading another request, a cache a second
    rep finds already checked, two legs differing by more than the count, and
    a run that checked nothing or gathered as well."""

    LEGS = tuple(f"{shapes.BACKFILL_FAMILY}{leg}" for leg in shapes.BACKFILL_LEGS)

    def test_it_is_taken_and_borrows_nothing(self):
        # Sharing nothing is what lets it be published outside the sweep, its
        # marker naming its own commit (`measurements.md`, "A figure may be
        # published outside the sweep").
        fig = register.SELECTABLE_BY_ID[backfill.FIGURE]
        self.assertIn(fig, register.FIGURES)
        self.assertEqual(fig.shares, ())
        self.assertEqual(borrowing.entangled_with(fig.id), [])
        self.assertEqual(fig.warm_inputs, tuple(inp for inp, _ in backfill.BACKFILL_INPUTS))
        self.assertEqual(fig.memory, shapes.PARALLEL_MEMORY)

    def test_it_declares_the_thread_its_re_read_runs_on(self):
        depends = register.SELECTABLE_BY_ID[backfill.FIGURE].depends
        for path in (*declaration.KEPT, "crates/pgdt-mapping/src/backfill.rs", "crates/pgdt-mapping/src/backfill/run.rs"):
            with self.subTest(path=path):
                self.assertIn(path, depends)

    def test_every_rep_checks_a_cache_its_builder_wrote_ahead_of_the_timer(self):
        allowance = f"--memory {memory_model.stated_allowance(shapes.PARALLEL_BUDGET)} "
        builders = set()
        for command in self.LEGS:
            with self.subTest(command=command):
                script = shapes._script(command)
                builder, _, timed = script.partition(" && ")
                builders.add(builder)
                self.assertNotIn("time ", builder)
                self.assertNotIn(shapes.STRICT_FLAG, builder)
                # The builder's status lines are kept out of the leg's log, so
                # a `scan started` there is the timed run's; the timed run's
                # own, its closing count among them, are kept in it.
                self.assertTrue(builder.startswith(f"{shapes.BACKFILL_BUILDER_ENV} /pgdt parse "), builder)
                self.assertNotIn("PGDT_LOG", timed)
                self.assertIn(f"--jobs {shapes.SWEEP_JOBS} ", builder)
                self.assertTrue(timed.startswith("time /pgdt parse "), timed)
                self.assertEqual(timed.count("time "), 1)
                # One cache, one request, one allowance: the timed parse finds
                # nothing lacking and reads under the builder's carve.
                for part in (builder, timed):
                    self.assertIn("--cache /tmp/x.pgdt ", part)
                    self.assertIn(shapes.GATHER_STATISTICS, part)
                    self.assertIn(allowance, part)
                self.assertTrue(timed.endswith(f"{shapes.STRICT_FLAG} >/dev/null"), timed)
        self.assertEqual(len(builders), 1)

    def test_the_legs_differ_by_the_timed_count_alone(self):
        stated, unstated = (shapes._script(c) for c in self.LEGS)
        builder, _, timed = stated.partition(" && ")
        self.assertIn(" --jobs 1 ", timed)
        self.assertEqual(unstated, f"{builder} && {timed.replace(' --jobs 1 ', ' ')}")
        self.assertEqual(shapes.stated_threads(self.LEGS[0]), 1)
        self.assertIsNone(shapes.stated_threads(shapes.BACKFILL_UNSTATED))

    def test_a_leg_reports_its_timed_run_alone(self):
        # The timed strict parse's own lines, as a leg's log holds them with
        # its builder at `WARN`: the CLI's provenance line and the check's,
        # no `scan started`, so the leg records no arrangement rather than
        # the builder's.
        log = (
            "2026-12-06T19:17:56Z  INFO resolved the arrangement jobs=24 (recommended by the source) "
            "memory_bytes=25165824 (stated: --memory allows 2550136832 resident byte(s))\n"
            "2026-12-06T19:17:56Z  INFO check of blocks no strict parse checked started blocks=1\n"
            "2026-12-06T19:18:18Z  INFO check of blocks no strict parse checked complete blocks=1\n"
            "real 0m21.600s\n"
        )
        self.assertEqual(parsing.parse_resolution(log), {})
        self.assertEqual(parsing.parse_backfill(log), {"checked_blocks": "1"})

    def test_a_leg_the_figure_does_not_carry_is_refused(self):
        with self.assertRaises(ValueError):
            shapes._script(f"{shapes.BACKFILL_FAMILY}4")

    def _reported(self, **override):
        good = {
            (inp, leg): {"checked_blocks": "1"}
            for inp, _ in backfill.BACKFILL_INPUTS
            for leg in shapes.BACKFILL_LEGS
        }
        good.update(override)
        return good

    def test_legs_that_checked_alike_pass(self):
        self.assertEqual(backfill.backfill_problems(self._reported()), [])

    def test_a_leg_that_checked_nothing_is_refused(self):
        got = backfill.backfill_problems({**self._reported(), ("control", "1"): {}})
        self.assertEqual(len(got), 2, got)
        self.assertTrue(got[0].startswith("`COPY` block, `--jobs 1`: "), got)
        self.assertIn("checked 0 and 1", got[1])

    def test_a_leg_that_re_gathered_is_refused(self):
        got = backfill.backfill_problems(
            {**self._reported(), ("insert_run", "unstated"): {"checked_blocks": "1", "regathered_blocks": "1"}}
        )
        self.assertEqual(len(got), 1, got)
        self.assertIn("re-gathered", got[0])

    def test_legs_checking_different_counts_are_refused(self):
        got = backfill.backfill_problems({**self._reported(), ("insert_run", "1"): {"checked_blocks": "2"}})
        self.assertEqual(got, ["`INSERT` run: its legs checked 2 and 1 block(s)"])


if __name__ == "__main__":
    unittest.main()
