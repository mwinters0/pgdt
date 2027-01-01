"""Tests of `measurement.recipes.recipes`."""

from __future__ import annotations

import inspect
import unittest
import unittest.mock

import machine_setup
from measurement import config
from measurement import staging
from measurement import test_support
from measurement.builds import leg_binaries
from measurement.recipes import callgrind
from measurement.recipes import heaptrack
from measurement.recipes import koji
from measurement.recipes import placement
from measurement.recipes import profile
from measurement.recipes import slots
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class ReadingsContained(unittest.TestCase):
    """Every run of a built binary the harness makes or prints is in a
    memory-limited container: its figures' own containers, `contained.argv`
    for what it starts besides, and every printed recipe line, held to the
    classifier the hook refuses by."""

    def test_every_recipe_runs_its_binaries_contained(self):
        cfg = config.Config()
        recipes = {
            "profile": profile.profile_recipe(cfg),
            "heaptrack": heaptrack.heaptrack_recipe(cfg),
            "callgrind": callgrind.callgrind_recipe(cfg),
            "slots": slots.slot_recipe(cfg, "0" * 40),
            "placement": placement.placement_recipe(cfg, "0" * 40, placement.ControlArms((("one", frozenset({0})),))),
            **{f"koji wrap={w}": koji.koji_recipe(cfg, "pgdt-koji", w, 8) for w in (False, True)},
        }
        for name, recipe in recipes.items():
            with self.subTest(recipe=name):
                self.assertEqual(test_support.recipe_uncontained(recipe), [])

    def test_a_recipe_creates_the_directories_it_stages_to_first(self):
        cfg = config.Config()
        first = f"mkdir -p {cfg.cache_dir} {cfg.alloc_build_root}"
        for name, recipe in (
            ("profile", profile.profile_recipe(cfg)),
            ("heaptrack", heaptrack.heaptrack_recipe(cfg)),
            ("callgrind", callgrind.callgrind_recipe(cfg)),
            ("slots", slots.slot_recipe(cfg, "0" * 40)),
        ):
            with self.subTest(recipe=name):
                self.assertEqual(recipe.splitlines()[0], first)
        recipe = placement.placement_recipe(cfg, "0" * 40, placement.ControlArms((("one", frozenset({0})),)))
        self.assertEqual(recipe.splitlines()[0], f"{first} {cfg.nvme_dir}")

    def test_a_recipe_elevating_by_the_installed_helper_is_let_through(self):
        # As a machine whose sudo asks for a password sets it, whatever this one does.
        cfg = config.Config(sudo="sudo -n", elevate=machine_setup.ELEVATE_INSTALLED)
        recipe = placement.placement_recipe(cfg, "0" * 40, placement.ControlArms((("one", frozenset({0})),)))
        self.assertIn(f"{machine_setup.ELEVATE_INSTALLED} drop-caches", recipe)
        self.assertEqual(test_support.recipe_uncontained(recipe), [])

    def test_the_untimed_runs_go_through_contained(self):
        for function in (staging.Stager.profile, leg_binaries.count_saves):
            with self.subTest(function=function.__name__):
                self.assertIn("contained.argv(", inspect.getsource(function))


if __name__ == "__main__":
    unittest.main()
