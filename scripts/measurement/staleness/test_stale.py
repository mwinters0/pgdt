"""Tests of `measurement.staleness.stale`."""

from __future__ import annotations

import contextlib
import io
import unittest
import unittest.mock

from measurement.figures import register
from measurement.staleness import stale


class Staleness(unittest.TestCase):
    def test_a_file_under_a_declared_directory_counts(self):
        touched = dict(
            (f.id, hits) for f, hits in stale.figures_touched(["crates/pgdt-dump/src/map.rs"])
        )
        self.assertIn("scan-throughput-warm", touched)
        self.assertIn("statistics-gathering", touched)

    def test_an_unrelated_path_touches_nothing(self):
        self.assertEqual(stale.figures_touched(["README.md"]), [])

    def test_a_generator_change_reaches_the_figures_taken_on_its_output(self):
        touched = [f.id for f, _ in stale.figures_touched(["scripts/generate_perf_data.py"])]
        self.assertIn("nested-end-to-end", touched)
        self.assertIn("scan-throughput-cold", touched)

    def test_the_bench_source_reaches_the_micro(self):
        touched = [
            f.id for f, _ in stale.figures_touched(["crates/pgdt-codec/benches/decoders.rs"])
        ]
        self.assertEqual(touched, ["nested-decode-micro"])


class Gate(unittest.TestCase):
    """What a gate takes of the stale figures (`stale.gated`, `stale.report_gate`)."""

    def hits(self, figure: str, path: str) -> list[str]:
        return dict((f.id, h) for f, h in stale.figures_touched([path]))[figure]

    @staticmethod
    def moving(*names: str):
        """A `moved` saying the named parts moved and no other did."""
        return lambda part: part.name in names

    def test_a_workload_figure_is_taken_wherever_it_is_stale(self):
        fig = register.ALL_BY_ID["scan-throughput-warm"]
        self.assertTrue(stale.gated(fig, self.hits(fig.id, "crates/pgdt-dump/src/map.rs"), self.moving()))

    def test_a_setting_figure_is_left_out_where_its_setting_is_unmoved(self):
        fig = register.ALL_BY_ID["allocator"]
        self.assertFalse(stale.gated(fig, self.hits(fig.id, "crates/pgdt-dump/src/map.rs"), self.moving()))

    def test_a_setting_figure_is_taken_where_a_whole_part_moves(self):
        for figure, path in (
            ("allocator", "crates/pgdt/src/alloc.rs"),
            ("purge-delay", "crates/pgdt/src/alloc/purge.c"),
            ("release-profile", "crates/pgdt/build.rs"),
            ("gzseek-spacing", register.SPACING),
            ("xzseek-backend", "crates/pgdt-xz-seek/src/backend/seam.rs"),
        ):
            with self.subTest(figure=figure, path=path):
                fig = register.ALL_BY_ID[figure]
                self.assertTrue(stale.gated(fig, self.hits(figure, path), self.moving()))

    def test_a_named_part_is_taken_only_where_its_value_moved(self):
        for figure, path, name in (
            ("chunk-size", "crates/pgdt-io/src/source.rs", "SCAN_CHUNK_DEFAULT_SIZE_BYTES"),
            ("chunk-size", "crates/pgdt-io/src/source/pool.rs", "POOL_MAX_BYTES"),
            ("release-profile", "Cargo.toml", "profile.release"),
            ("allocator", "crates/pgdt/Cargo.toml", "features.default"),
            ("purge-delay", "Cargo.lock", "mimalloc"),
            ("xzseek-backend", "Cargo.lock", "liblzma"),
        ):
            with self.subTest(figure=figure, path=path, part=name):
                fig = register.ALL_BY_ID[figure]
                hits = self.hits(figure, path)
                self.assertTrue(stale.gated(fig, hits, self.moving(name)))
                self.assertFalse(stale.gated(fig, hits, self.moving()))

    def test_a_named_part_of_another_file_is_not_asked(self):
        # `POOL_MAX_BYTES` moving says nothing of a range that changed only
        # `source.rs`: a named part is matched against its own file.
        fig = register.ALL_BY_ID["chunk-size"]
        hits = self.hits(fig.id, "crates/pgdt-io/src/source.rs")
        self.assertFalse(stale.gated(fig, hits, self.moving("POOL_MAX_BYTES")))

    def test_a_change_beside_the_setting_leaves_it_out_and_takes_its_shipped_leg(self):
        path = "crates/pgdt-xz-seek/src/decode.rs"
        fig = register.ALL_BY_ID["xzseek-backend"]
        self.assertFalse(stale.gated(fig, self.hits(fig.id, path), self.moving()))
        touched = [f.id for f, _ in stale.figures_touched([path])]
        self.assertTrue(set(fig.setting.shipped_by) <= set(touched))

    def test_the_report_names_what_it_takes_and_what_it_leaves_out(self):
        path = "crates/pgdt-dump/src/map.rs"
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            stale.report_gate(stale.figures_touched([path]), lambda fig, part: True)
        text = out.getvalue()
        taken = next(line for line in text.splitlines() if line.startswith("  --figure "))
        self.assertIn("scan-throughput-warm", taken.split()[1].split(","))
        self.assertNotIn("allocator", taken.split()[1].split(","))
        self.assertNotIn("session-drift", text)
        self.assertRegex(text, r"\n  allocator +scan-throughput-warm, nested-end-to-end\n")

    def test_the_report_asks_each_figure_of_its_own_parts(self):
        asked: list[tuple[str, str]] = []

        def moved(fig, part):
            asked.append((fig.id, part.name))
            return fig.id == "chunk-size"

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            stale.report_gate(stale.figures_touched(["crates/pgdt-io/src/source/pool.rs"]), moved)
        taken = next(line for line in out.getvalue().splitlines() if line.startswith("  --figure "))
        self.assertIn("chunk-size", taken.split()[1].split(","))
        self.assertIn(("chunk-size", "POOL_MAX_BYTES"), asked)
        self.assertNotIn(("chunk-size", "SCAN_CHUNK_DEFAULT_SIZE_BYTES"), asked)


if __name__ == "__main__":
    unittest.main()
