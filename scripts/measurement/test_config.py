"""Tests of `measurement.config`."""

from __future__ import annotations

import io
import os
import unittest
import unittest.mock
from pathlib import Path
from tempfile import TemporaryDirectory

import measure
from measurement import config
from measurement import inputs
from measurement.figures import register
from measurement.recipes import callgrind, heaptrack, koji, profile
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class Apparatus(unittest.TestCase):
    def test_the_recorded_apparatus_is_publishable(self):
        self.assertTrue(config.Config().publishable)
        self.assertIsNone(config.Config().unpublishable_reason)

    def test_a_smaller_input_is_not(self):
        self.assertFalse(config.Config(size_gib=0.05).publishable)

    def test_an_overridden_rep_count_is_not(self):
        self.assertFalse(config.Config(reps_override=1).publishable)

    def test_a_diagnostic_sitting_is_not(self):
        # `--alone` is not an apparatus change; it is a selection that leaves a
        # shared reading measured by the figure that borrows it, which is the
        # same table the publication refusal declines to let a sitting take.
        self.assertFalse(config.Config(alone=True).publishable)

    def test_each_reason_says_which_departure_it_is(self):
        # One sentence per departure, because the log line and the banner over
        # the tables both print it and a reader has to know which run this was.
        self.assertIn("--alone", config.Config(alone=True).unpublishable_reason)
        self.assertIn("--dry-run", config.Config(dry_run=True).unpublishable_reason)
        self.assertIn(
            "overrode the recorded apparatus",
            config.Config(reps_override=1).unpublishable_reason,
        )

    def test_size_scales_the_generator_argument(self):
        cfg = config.Config(size_gib=0.5)
        argv = inputs.INPUTS["control"].argv(cfg, Path("/tmp/out.sql"))
        self.assertIn("512", argv)
        self.assertIn("--size-mb", argv)

    def test_block_inputs_do_not_scale(self):
        cfg = config.Config(size_gib=0.5)
        argv = inputs.INPUTS["blocks500"].argv(cfg, Path("/tmp/out.sql"))
        self.assertEqual(argv[-4:], ["--blocks", "500", "--out", "/tmp/out.sql"])

    def test_the_output_path_is_the_last_argument(self):
        cfg = config.Config()
        for spec in inputs.INPUTS.values():
            with self.subTest(input=spec.name):
                self.assertEqual(spec.argv(cfg, Path("/tmp/out.sql"))[-1], "/tmp/out.sql")



class Locations(unittest.TestCase):
    """What only a machine can name has no default, and a sitting, a count
    pair or a recipe needing one unnamed is refused before anything runs."""

    UNSET = {loc.var: "" for loc in config.LOCATIONS}

    def test_no_location_has_a_default(self):
        with unittest.mock.patch.dict(os.environ, self.UNSET):
            cfg = config.Config()
        self.assertEqual(
            (cfg.cache_dir, cfg.nvme_dir, cfg.hdd_dir, cfg.alloc_build_root), (None, None, None, None)
        )

    def test_unset_and_the_wrong_kind_are_each_named(self):
        with TemporaryDirectory() as tmp:
            self.assertIn("is unset", config.location_problem(config.CACHE, None))
            (Path(tmp) / "file").touch()
            self.assertIn("not a directory", config.location_problem(config.CACHE, Path(tmp) / "file"))
            self.assertIsNone(config.location_problem(config.CACHE, Path(tmp) / "gone"))
            self.assertIn("not a file", config.location_problem(config.KOJI_DUMP, Path(tmp)))
            self.assertIsNone(config.location_problem(config.CACHE, Path(tmp)))

    def test_a_missing_directory_is_created_with_its_parents_but_by_no_dry_run(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            dirs = {
                name: root / name / "deep"
                for name in ("cache_dir", "nvme_dir", "hdd_dir", "alloc_build_root")
            }
            self.assertEqual(config.Config(dry_run=True, **dirs).make_directories(nvme=True, hdd=True), [])
            self.assertEqual(list(root.iterdir()), [])
            cfg = config.Config(**dirs)
            self.assertEqual(cfg.location_problems(nvme=True, hdd=True), [])
            self.assertEqual(cfg.make_directories(nvme=True), [])
            self.assertTrue(all(dirs[n].is_dir() for n in ("cache_dir", "nvme_dir", "alloc_build_root")))
            self.assertFalse(dirs["hdd_dir"].exists())
            (root / "file").touch()
            cfg = config.Config(**{**dirs, "nvme_dir": root / "file" / "deep"})
            (problem,) = cfg.make_directories(nvme=True)
            self.assertIn(config.NVME.var, problem)

    def test_a_directory_private_to_the_session_s_unit_is_refused(self):
        private = "/var/tmp/systemd-private-0a-sshd.service-x/tmp"
        mounts = (
            "1 0 0:35 / / rw shared:25 - btrfs /dev/a rw\n"
            "2 1 0:39 / /tmp rw shared:43 - tmpfs tmpfs rw\n"
            f"3 1 0:35 {private} /var/tmp rw,relatime shared:44 - btrfs /dev/a rw\n"
            "4 2 0:39 /systemd-private-0a-sshd.service-y/tmp /tmp rw shared:45 - tmpfs tmpfs rw\n"
            "5 3 0:40 / /var/tmp/disk rw shared:46 - ext4 /dev/b rw\n"
        )
        for path, is_private in (
            ("/var/tmp/pgdt/measure", True), ("/tmp/x", True), ("/var/tmp/disk/x", False),
            ("/var/tmpfile", False), ("/srv/x", False),
        ):
            with self.subTest(path=path):
                self.assertIs(config.privately_mounted(Path(path), mounts), is_private)
        with unittest.mock.patch.object(config, "mountinfo", return_value=mounts):
            problem = config.location_problem(config.NVME, Path("/var/tmp/pgdt/measure"))
        self.assertIn("outside the unit", problem)

    def test_a_sitting_needs_the_cache_and_the_build_root_and_a_device_area_only_when_read(self):
        with unittest.mock.patch.dict(os.environ, self.UNSET):
            cfg = config.Config()
        named = lambda problems: {p.split()[0] for p in problems}  # noqa: E731
        both = {config.CACHE.var, config.ALLOC_BUILDS.var}
        self.assertEqual(named(cfg.location_problems()), both)
        self.assertEqual(named(cfg.location_problems(nvme=True)), both | {config.NVME.var})
        self.assertEqual(named(cfg.location_problems(hdd=True)), both | {config.HDD.var})
        hdd = [f for f in register.FIGURES if f.hdd_inputs]
        self.assertTrue(hdd)
        with unittest.mock.patch.dict(os.environ, self.UNSET):
            got = named(measure.sitting_location_problems(config.Config(), hdd))
        self.assertIn(config.HDD.var, got)

    def test_a_figure_reading_the_koji_download_needs_it(self):
        readers = [f for f in register.FIGURES if "koji_xz" in (*f.cold_inputs, *f.warm_inputs)]
        others = [f for f in register.FIGURES if f not in readers and not f.nvme_inputs]
        self.assertTrue(readers)
        with unittest.mock.patch.dict(os.environ, {config.KOJI_XZ.var: ""}):
            cfg = config.Config()
            self.assertEqual(measure.sitting_location_problems(cfg, others[:1]), [])
            (problem,) = measure.sitting_location_problems(cfg, readers)
        self.assertIn(config.KOJI_XZ.var, problem)

    def test_a_recipe_needing_an_unnamed_location_prints_nothing_and_fails(self):
        commands = {
            "profile": profile.cmd_profile,
            "heaptrack": heaptrack.cmd_heaptrack,
            "callgrind": callgrind.cmd_callgrind,
            "koji": lambda: koji.cmd_koji(False, 8),
        }
        for name, command in commands.items():
            with (
                self.subTest(recipe=name),
                unittest.mock.patch.dict(os.environ, self.UNSET),
                unittest.mock.patch("sys.stdout", io.StringIO()) as out,
                unittest.mock.patch("sys.stderr", io.StringIO()) as err,
            ):
                self.assertEqual(command(), 2)
                self.assertEqual(out.getvalue(), "")
                self.assertIn("refused", err.getvalue())

if __name__ == "__main__":
    unittest.main()
