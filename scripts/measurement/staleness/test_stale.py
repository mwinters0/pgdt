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

    def test_a_workload_figure_is_taken_wherever_it_is_stale(self):
        fig = register.ALL_BY_ID["scan-throughput-warm"]
        self.assertTrue(stale.gated(fig, self.hits(fig.id, "crates/pgdt-dump/src/map.rs")))

    def test_a_setting_figure_is_left_out_where_its_setting_is_unmoved(self):
        fig = register.ALL_BY_ID["allocator"]
        self.assertFalse(stale.gated(fig, self.hits(fig.id, "crates/pgdt-dump/src/map.rs")))

    def test_a_setting_figure_is_taken_where_its_setting_moves(self):
        for figure, path in (
            ("allocator", "crates/pgdt/src/alloc.rs"),
            ("purge-delay", "crates/pgdt/src/alloc/purge.c"),
            ("release-profile", "Cargo.toml"),
            ("chunk-size", "crates/pgdt-io/src/source.rs"),
            ("gzseek-spacing", register.SPACING),
            ("xzseek-backend", "crates/pgdt-xz-seek/src/backend/seam.rs"),
        ):
            with self.subTest(figure=figure, path=path):
                fig = register.ALL_BY_ID[figure]
                self.assertTrue(stale.gated(fig, self.hits(figure, path)))

    def test_a_change_beside_the_setting_leaves_it_out_and_takes_its_shipped_leg(self):
        path = "crates/pgdt-xz-seek/src/decode.rs"
        fig = register.ALL_BY_ID["xzseek-backend"]
        self.assertFalse(stale.gated(fig, self.hits(fig.id, path)))
        touched = [f.id for f, _ in stale.figures_touched([path])]
        self.assertTrue(set(fig.setting.shipped_by) <= set(touched))

    def test_the_report_names_what_it_takes_and_what_it_leaves_out(self):
        path = "crates/pgdt-dump/src/map.rs"
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            stale.report_gate(stale.figures_touched([path]))
        text = out.getvalue()
        taken = next(line for line in text.splitlines() if line.startswith("  --figure "))
        self.assertIn("scan-throughput-warm", taken.split()[1].split(","))
        self.assertNotIn("allocator", taken.split()[1].split(","))
        self.assertNotIn("session-drift", text)
        self.assertRegex(text, r"\n  allocator +scan-throughput-warm, nested-end-to-end\n")


if __name__ == "__main__":
    unittest.main()
