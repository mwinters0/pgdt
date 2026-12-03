"""Tests of `measurement.figures.xzseek` and the `bench` builds it times."""

from __future__ import annotations

import tempfile
import tomllib
import unittest
import unittest.mock
from pathlib import Path

import release

from measurement import borrowing
from measurement import config
from measurement import inputs
from measurement import parsing
from measurement import shapes
from measurement.builds import image
from measurement.figures import declaration
from measurement.figures import register
from measurement.figures import xzseek
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations

FIGURES = ("xzseek-backend", "xzseek-checks", "xzseek-decoder-reuse")

BENCH = config.REPO / "crates/pgdt-xz-seek-harness/src/bin/bench.rs"


class Declarations(unittest.TestCase):
    """The three figures, each taken in a sitting of its own."""

    def test_each_is_taken_and_borrows_nothing(self):
        # Sharing nothing is what lets each be published outside the sweep,
        # its marker naming its own commit (`measurements.md`, "A figure may
        # be published outside the sweep").
        for fid in FIGURES:
            with self.subTest(figure=fid):
                fig = register.SELECTABLE_BY_ID[fid]
                self.assertIn(fig, register.FIGURES)
                self.assertEqual(fig.shares, ())
                self.assertEqual(borrowing.entangled_with(fid), [])
                self.assertEqual(fig.stage, "warm")

    def test_each_counts_and_declares_what_can_move_it(self):
        for fid in FIGURES:
            with self.subTest(figure=fid):
                fig = register.SELECTABLE_BY_ID[fid]
                self.assertTrue(fig.counts_instructions)
                self.assertLessEqual(set(declaration.COUNTER_INSTRUMENT), set(fig.depends))
                self.assertEqual(fig.depends, declaration.XZSEEK)
                for path in inputs.XZSEEK_SOURCES:
                    self.assertIn(path, fig.depends)

    def test_the_checks_figure_declares_each_check_against_the_control(self):
        fig = register.SELECTABLE_BY_ID["xzseek-checks"]
        self.assertEqual(fig.warm_inputs, tuple(name for name, _ in inputs.XZSEEK_INPUTS))
        pairs = {frozenset(s.inputs) for s in fig.subtracts}
        self.assertEqual(
            pairs,
            {frozenset((xzseek.CHECK_CONTROL, name)) for name, _ in inputs.XZSEEK_INPUTS[1:]},
        )
        self.assertEqual(inputs.XZSEEK_INPUTS[0][1], "check-none.xz")

    def test_the_backend_and_reuse_figures_read_the_hub_alone(self):
        for fid in ("xzseek-backend", "xzseek-decoder-reuse"):
            with self.subTest(figure=fid):
                self.assertEqual(register.SELECTABLE_BY_ID[fid].warm_inputs, ("xzseek_hub",))
        self.assertEqual(dict(inputs.XZSEEK_INPUTS)["xzseek_hub"], "ratio-19.xz")


class Shapes(unittest.TestCase):
    def test_every_shape_reads_the_whole_file_at_its_backend(self):
        for backend in shapes.XZSEEK_BACKENDS:
            with self.subTest(backend=backend):
                script = shapes._script(f"{shapes.XZSEEK_FAMILY}{backend}")
                self.assertEqual(script, f"time /pgdt read-all --file /dump.sql --backend {backend}")
        with self.assertRaises(ValueError):
            shapes._script(f"{shapes.XZSEEK_FAMILY}zstd")

    def test_the_backends_are_the_crates_features_its_default_first(self):
        manifest = tomllib.loads((config.REPO / "crates/pgdt-xz-seek/Cargo.toml").read_text())
        self.assertEqual(manifest["features"]["default"][0], shapes.XZSEEK_BACKENDS[0])
        self.assertLessEqual(set(shapes.XZSEEK_BACKENDS), set(manifest["features"]))

    def test_the_instrument_spells_what_the_harness_reads(self):
        source = BENCH.read_text()
        self.assertIn('"read-all" => Shape::ReadAll', source)
        for backend in shapes.XZSEEK_BACKENDS:
            self.assertIn(f'"{backend}" => Ok(Backend::', source)
        # Every key the session reads off its stderr is one it writes.
        keys = parsing.BENCH_REPORT_RE.pattern.split("(", 1)[1].split(")", 1)[0].split("|")
        self.assertIn("decoder", keys)
        for key in keys:
            with self.subTest(key=key):
                self.assertIn(f"{key}: ", source)


class Builds(unittest.TestCase):
    def setUp(self):
        image._XZSEEK_BUILT.clear()

    def test_each_pair_differs_in_the_one_thing_its_figure_prices(self):
        builds = image.XZSEEK_BUILDS
        fast, safe = (builds[leg] for leg in xzseek.CHECK_LEGS)
        self.assertEqual(set(fast.features) - set(safe.features), {"pgdt-xz-seek/fast-checks"})
        self.assertEqual(set(safe.features) - set(fast.features), set())
        self.assertEqual((fast.checks, safe.checks), ("fast", "safe"))
        self.assertEqual(fast.rustflags, safe.rustflags)
        shipped, reused = (builds[leg] for leg in xzseek.REUSE_LEGS)
        self.assertEqual(shipped.features, reused.features)
        self.assertEqual((shipped.rustflags, reused.rustflags), ("", "--cfg pgdt_xz_seek_decoder_reuse"))
        self.assertEqual((shipped.decoder, reused.decoder), ("per-block", "reused"))
        self.assertEqual(set(builds["both"].backends), set(shapes.XZSEEK_BACKENDS))

    def test_the_reuse_cfg_is_the_one_the_workspace_declares(self):
        manifest = (config.REPO / "Cargo.toml").read_text()
        cfg = image.XZSEEK_BUILDS["pure-reuse"].rustflags.removeprefix("--cfg ")
        self.assertIn(f"cfg({cfg})", manifest)
        self.assertIn(f"cfg!({cfg})", BENCH.read_text())

    def test_a_leg_is_held_to_its_build(self):
        good = {"checks": "safe", "decoder": "per-block", "backend": "xz4rust"}
        self.assertIsNone(image.xzseek_build_problem("pure", good))
        self.assertIn("checks", image.xzseek_build_problem("pure", {**good, "checks": "fast"}))
        # A reuse leg built without its `cfg` runs, and reads as the shipped one.
        self.assertIn("decoder", image.xzseek_build_problem("pure-reuse", good))
        self.assertIn("liblzma", image.xzseek_build_problem("pure", {**good, "backend": "liblzma"}))

    def test_each_leg_builds_into_a_target_dir_of_its_own(self):
        cfg = config.Config(dry_run=True)
        dirs = {image.image_target_dir(cfg, f"xzseek-{leg}") for leg in image.XZSEEK_BUILDS}
        self.assertEqual(len(dirs), len(image.XZSEEK_BUILDS))

    def test_a_build_is_the_bench_binary_interrogated_under_each_backend(self):
        builds: list[tuple[release.Build, Path]] = []
        asked: list[str] = []

        def build_in_image(cfg, build, target_dir=None):
            builds.append((build, target_dir))
            built = Path(tmp) / "built"
            built.write_bytes(b"")
            return built

        def report(binary, probe, backend):
            asked.append(backend)
            return {"checks": "fast", "decoder": "per-block", "backend": backend}

        with tempfile.TemporaryDirectory() as tmp:
            cfg = config.Config(out_dir=Path(tmp) / "runs", alloc_build_root=Path(tmp) / "builds")
            with (
                unittest.mock.patch.object(image, "build_in_image", build_in_image),
                unittest.mock.patch.object(image, "_xzseek_report", report),
                unittest.mock.patch.object(image, "_xzseek_probe", lambda cfg: Path(tmp) / "probe.xz"),
            ):
                out = image.ensure_xzseek_binary(cfg, "both", lambda _m: None)
                image.ensure_xzseek_binary(cfg, "both", lambda _m: None)
            self.assertTrue(out.exists())
        self.assertEqual(len(builds), 1)
        build, target = builds[0]
        self.assertEqual((build.package, build.bin), ("pgdt-xz-seek-harness", "bench"))
        self.assertEqual(build.features, image.XZSEEK_BUILDS["both"].features)
        self.assertEqual(target, image.image_target_dir(cfg, "xzseek-both"))
        self.assertEqual(asked, list(image.XZSEEK_BUILDS["both"].backends))

    def test_a_build_that_did_not_take_its_cfg_is_refused_and_removed(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = config.Config(out_dir=Path(tmp) / "runs", alloc_build_root=Path(tmp) / "builds")

            def build_in_image(cfg, build, target_dir=None):
                built = Path(tmp) / "built"
                built.write_bytes(b"")
                return built

            with (
                unittest.mock.patch.object(image, "build_in_image", build_in_image),
                unittest.mock.patch.object(
                    image,
                    "_xzseek_report",
                    lambda b, p, backend: {"checks": "safe", "decoder": "per-block", "backend": backend},
                ),
                unittest.mock.patch.object(image, "_xzseek_probe", lambda cfg: Path(tmp) / "probe.xz"),
            ):
                with self.assertRaises(RuntimeError):
                    image.ensure_xzseek_binary(cfg, "pure-reuse", lambda _m: None)
            self.assertFalse((cfg.out_dir / "pgdt-xzseek-pure-reuse").exists())
        self.assertNotIn("pure-reuse", image._XZSEEK_BUILT)


if __name__ == "__main__":
    unittest.main()
