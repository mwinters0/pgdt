"""Tests of `measurement.builds.checkout`."""

from __future__ import annotations

import release
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import host
from measurement.builds import checkout
from measurement.builds import image
from measurement.builds import leg_binaries
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations

COMMIT = "c" * 40


class ImageRefusal(unittest.TestCase):
    def test_a_moved_toolchain_or_image_is_refused(self):
        here = {"Dockerfile": b"FROM x", "rust-toolchain.toml": b"1.90", "mise.toml": b"m"}
        with unittest.mock.patch.object(release, "image_inputs", return_value=here):
            with unittest.mock.patch.object(checkout, "image_inputs_at", return_value=dict(here)):
                self.assertIsNone(checkout.image_refusal(COMMIT))
            moved = {**here, "rust-toolchain.toml": b"1.89"}
            with unittest.mock.patch.object(checkout, "image_inputs_at", return_value=moved):
                self.assertIn("rust-toolchain.toml", checkout.image_refusal(COMMIT))

    def test_the_image_inputs_at_a_commit_are_the_ones_release_reads(self):
        at = checkout.image_inputs_at("HEAD")
        self.assertEqual(set(at), set(release.image_inputs()))


class CheckedOut(unittest.TestCase):
    def test_the_checkout_is_removed_whatever_the_build_raised(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = config.Config(out_dir=Path(tmp))
            git = []
            with unittest.mock.patch.object(host, "run", lambda argv, **_kw: git.append(argv) or ""):
                def fails(work):
                    raise RuntimeError("no build")

                with self.assertRaises(RuntimeError):
                    checkout.checked_out(cfg, COMMIT, "wt", fails, lambda _m: None)
        self.assertEqual([argv[2] for argv in git], ["add", "remove"])
        self.assertEqual(git[0][-2:], [str(Path(tmp) / "wt"), COMMIT])


class BaselineBinary(unittest.TestCase):
    def setUp(self):
        checkout._BASELINE_BUILT = None
        checkout._BASELINE_ANNOUNCED = None

    def _build(self, tmp, profile="release", allocator=leg_binaries.ALLOCATOR_LEGS[0]):
        cfg = config.Config(out_dir=Path(tmp), baseline=COMMIT)
        builds = []

        def built(_cfg, build, target_dir=None, tree=config.REPO):
            builds.append((build, target_dir, tree))
            out = Path(tmp) / "built"
            out.write_text("")
            return out

        with unittest.mock.patch.object(host, "run", lambda argv, **_kw: ""), \
             unittest.mock.patch.object(image, "build_in_image", built), \
             unittest.mock.patch.object(leg_binaries, "binary_profile", return_value=profile), \
             unittest.mock.patch.object(leg_binaries, "binary_allocator", return_value=allocator):
            out = checkout.ensure_baseline_binary(cfg, lambda _m: None)
            checkout.ensure_baseline_binary(cfg, lambda _m: None)
        return cfg, out, builds

    def test_the_baseline_is_the_shipped_build_of_its_checkout_once_a_process(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg, out, builds = self._build(tmp)
            self.assertEqual(out, checkout.baseline_binary(cfg))
            self.assertTrue(out.exists())
        self.assertEqual(
            builds,
            [(release.Build(), image.image_target_dir(cfg, checkout.BASELINE_TARGET),
              Path(tmp) / f"baseline-worktree-{COMMIT[:10]}")],
        )

    def test_a_baseline_naming_another_profile_or_allocator_is_refused(self):
        for kw in ({"profile": "release-thin"}, {"allocator": "system"}):
            with self.subTest(**kw), tempfile.TemporaryDirectory() as tmp:
                checkout._BASELINE_BUILT = None
                with self.assertRaises(RuntimeError):
                    self._build(tmp, **kw)
                self.assertFalse(checkout.baseline_binary(config.Config(out_dir=Path(tmp))).exists())

    def test_a_sitting_of_one_build_has_no_baseline(self):
        with self.assertRaises(ValueError):
            checkout.ensure_baseline_binary(config.Config(), lambda _m: None)


if __name__ == "__main__":
    unittest.main()
