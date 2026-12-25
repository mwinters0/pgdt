"""Tests of `measurement.recipes.placement`."""

from __future__ import annotations

import shlex
import unittest

import release

from measurement import config
from measurement import inputs
from measurement import machine_state
from measurement import shapes
from measurement.builds import image
from measurement.recipes import placement
from measurement.recipes import profile
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


#: The commit a recipe is printed for; any forty hex digits.
COMMIT = "f210427da01e22c643d0c606afc23012ad15a25d"

#: The reference machine's L3 groups (`measurements.md`, "The apparatus"),
#: each core's SMT sibling twelve CPUs above it.
GROUPS = [frozenset({*range(3 * g, 3 * g + 3), *range(3 * g + 12, 3 * g + 15)}) for g in range(4)]


def cores_of(group: frozenset[int]) -> list[frozenset[int]]:
    """`GROUPS`' physical cores, as `release.physical_cores` reads them."""
    return [frozenset({cpu, cpu + 12}) for cpu in sorted(group) if cpu < 12]


#: The arms a recipe under test is printed with, so no test reads the host.
CONTROL = placement.control_arms(GROUPS, cores_of)
ARMS = CONTROL.arms


class PlacementRecipe(unittest.TestCase):
    """A placement reading is read against `parallel-scan-throughput`'s rows
    and a two-build gate's, so every mistake below reads a run no row measured."""

    def _recipe(self, cfg: config.Config | None = None, control: placement.ControlArms = CONTROL) -> str:
        return placement.placement_recipe(cfg or config.Config(), COMMIT, control)

    def _binary(self, cfg: config.Config):
        return placement.PLACEMENT_BUILD.binary(image.image_target_dir(cfg, placement.PLACEMENT_TARGET))

    def test_a_read_parse_is_the_row_the_figure_times(self):
        # `_script` builds the container line and `placement_argv` a host
        # argv; a flag moved in one alone reads a run no row measured.
        for jobs, command in [(1, "parse-jobs-1"), (2, "parse-jobs-2"), (None, shapes.PARALLEL_UNSTATED)]:
            with self.subTest(jobs=jobs):
                timed = shapes._script(command).split()
                self.assertEqual(timed[:2], ["time", "/pgdt"])
                timed = [w for w in timed[2:] if w != ">/dev/null"]
                self.assertEqual(placement.placement_argv(jobs, "/dump.sql", "/tmp/x.pgdt"), timed)
        with self.assertRaises(ValueError):
            placement.placement_argv(3, "/dump.sql", "/tmp/x.pgdt")

    def test_every_run_states_both_targets_and_keeps_its_log_in_the_sitting(self):
        cfg = config.Config()
        recipe = self._recipe(cfg)
        sitting = placement.sitting_dir(cfg, COMMIT)
        self.assertEqual(sitting, cfg.out_dir / f"placement-{COMMIT[:8]}")
        runs = [ln for ln in recipe.splitlines() if str(self._binary(cfg)) in ln and " 2>" in ln]
        warm = sum(len(counts) for _, counts in placement.WARM_LEGS)
        control = len(ARMS) * len(placement.CONTROL_JOBS)
        self.assertEqual(len(runs), (warm + 1 + control + 2 + 2) * placement.PLACEMENT_REPS)
        for line in runs:
            with self.subTest(line=line[-60:]):
                self.assertIn(f" env {placement.PLACEMENT_ENV} ", line)
                log = line.rsplit(" 2>", 1)[1]
                self.assertTrue(log.startswith(f"{sitting}/") and log.endswith(".log"), log)
        self.assertEqual(len({ln.rsplit(" 2>", 1)[1] for ln in runs}), len(runs))

    def test_the_legs_are_the_spec_s(self):
        # Reading 1: every reader shape at one, two and none, warm.
        legs = dict(placement.WARM_LEGS)
        self.assertEqual(set(legs), {"control", "insert_run", "control_xz"})
        for counts in legs.values():
            self.assertEqual(counts, (1, 2, None))
        recipe = self._recipe()
        # Reading 5: both runtimes' replays.
        self.assertEqual(recipe.count(" query --source "), placement.PLACEMENT_REPS)
        self.assertEqual(recipe.count(" sql "), placement.PLACEMENT_REPS)

    def test_the_equal_cpu_arms_differ_in_the_domain_count(self):
        arms = dict(ARMS)
        self.assertEqual(arms["two-one-l3"], {0, 1})
        self.assertEqual(arms["two-two-l3s"], {0, 3})
        self.assertEqual(arms["six-one-l3-smt"], {0, 1, 2, 12, 13, 14})
        self.assertEqual(arms["six-two-l3s"], {0, 1, 2, 3, 4, 5})
        self.assertEqual(CONTROL.dropped, ())
        with self.assertRaisesRegex(ValueError, "two L3 groups"):
            placement.control_arms(GROUPS[:1], cores_of)
        with self.assertRaisesRegex(ValueError, "cannot match"):
            # Two cores of two siblings in one group, one core in the other:
            # three cores cannot match the first group's four CPUs.
            smt = {0: [frozenset({0, 2}), frozenset({1, 3})], 4: [frozenset({4})]}
            placement.control_arms([frozenset(range(4)), frozenset({4})], lambda g: smt[min(g)])
        recipe = self._recipe()
        for name, cpus in ARMS:
            for jobs in placement.CONTROL_JOBS:
                with self.subTest(arm=name, jobs=jobs):
                    stem = f"parse-control-{name}-{'unstated' if jobs is None else jobs}-1.log"
                    (line,) = [ln for ln in recipe.splitlines() if ln.endswith(stem)]
                    self.assertIn(f" -- taskset -c {release.cpu_list(cpus)} env ", line)
                    self.assertEqual("--jobs" in line, jobs is not None)

    def test_a_pair_whose_arms_are_one_set_is_dropped_saying_why(self):
        # Without SMT one L3's CPUs are its cores: the second pair's arms
        # coincide, and run under two names they would read one placement
        # as two.
        groups = [frozenset(range(3 * g, 3 * g + 3)) for g in range(4)]
        control = placement.control_arms(groups, lambda g: [frozenset({cpu}) for cpu in sorted(g)])
        self.assertEqual(control.arms, (("two-one-l3", {0, 1}), ("two-two-l3s", {0, 3})))
        (why,) = control.dropped
        self.assertIn("six-one-l3-smt and six-two-l3s dropped: both are CPUs 0-2", why)
        lines = self._recipe(control=control).splitlines()
        self.assertIn(f"#    {why}", lines)
        self.assertFalse([ln for ln in lines if "-six-" in ln])
        self.assertEqual(len([ln for ln in lines if "-two-" in ln and ln.endswith("-1.log")]), 4)

    def test_the_toggle_reads_off_then_on_and_restores_what_was(self):
        cfg = config.Config()
        lines = self._recipe(cfg).splitlines()
        elevate = shlex.join(cfg.elevation)
        saved = lines.index(f"was=$({elevate} llc-read | sed -n 's/^enabled=//p')")
        off = lines.index(f"{elevate} llc-write 0")
        on = lines.index(f"{elevate} llc-write 1")
        restored = lines.index(f'{elevate} llc-write "$was"')
        self.assertLess(saved, off)
        self.assertLess(off, on)
        self.assertLess(on, restored)
        self.assertTrue(all("llc-off" in ln for ln in lines[off:on] if " 2>" in ln))
        self.assertTrue(all("llc-on" in ln for ln in lines[on:restored] if " 2>" in ln))

    def test_every_elevation_is_one_of_the_helper_s_actions(self):
        cfg = config.Config()
        recipe = self._recipe(cfg)
        elevate = shlex.join(cfg.elevation)
        elevations = [ln for ln in recipe.splitlines() if elevate in ln]
        self.assertEqual(len(elevations), placement.PLACEMENT_REPS + 4)
        for line in elevations:
            with self.subTest(line=line):
                action = line.split(elevate, 1)[1].split()[0]
                self.assertIn(action, ("drop-caches", "llc-read", "llc-write"))
        self.assertNotIn("sh -c", recipe.replace(f"{cfg.image} sh -c", ""))
        self.assertNotIn("sudo", recipe.replace(cfg.sudo, "").replace(cfg.container, ""))

    def test_the_cold_leg_reads_the_nvme_after_a_drop_caches_each_time(self):
        cfg = config.Config()
        lines = self._recipe(cfg).splitlines()
        cold = cfg.nvme_dir / inputs.input_file(placement.COLD_INPUT)
        self.assertIn(f"cp -n {cfg.cache_dir / inputs.input_file(placement.COLD_INPUT)} {cold}", lines)
        reads = [i for i, ln in enumerate(lines) if f"--source {cold} " in ln]
        self.assertEqual(len(reads), placement.PLACEMENT_REPS)
        for i in reads:
            self.assertEqual(lines[i - 1], f"{shlex.join(cfg.elevation)} drop-caches")
            self.assertNotIn("--jobs", lines[i])

    def test_the_join_reads_every_log_of_the_sitting(self):
        cfg = config.Config()
        sitting = placement.sitting_dir(cfg, COMMIT)
        self.assertIn(
            f"(cd scripts && uv run python -m measurement.placement {sitting}/*.log) >{sitting}/joined.txt",
            self._recipe(cfg),
        )

    def test_the_instrument_is_the_harness_s_and_runs_in_the_figure_s_container(self):
        cfg = config.Config()
        recipe = self._recipe(cfg)
        self.assertEqual(placement.PLACEMENT_BUILD.features, ("introspect",))
        self.assertIn(f"--target-dir {image.image_target_dir(cfg, 'introspect')})", recipe)
        c = profile.contained_prefix(cfg, shapes.PARALLEL_MEMORY)
        for line in recipe.splitlines():
            if str(self._binary(cfg)) in line:
                with self.subTest(line=line[:80]):
                    self.assertTrue(line.startswith(f"{c} "), line)


if __name__ == "__main__":
    unittest.main()
