"""Tests of `measurement.figures.archive_entries`."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

import generate_archive_input
import generate_perf_data as perf
import generate_split_tables

from measurement import config
from measurement import inputs
from measurement import memory_model
from measurement import replay
from measurement import shapes
from measurement import staging
from measurement.figures import archive_entries as ae
from measurement.figures import declaration
from measurement.figures import register
from measurement.figures import runners
from measurement.figures import stand_ins
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class ArchiveEntries(unittest.TestCase):
    """A custom archive's parse and query beside its plain twin's, and one
    query over many entries."""

    FIGURE = ae.FIGURE

    def setUp(self):
        self.fig = register.FIGURES_BY_ID[self.FIGURE]

    def test_it_is_taken_borrows_nothing_and_is_bound_to_its_run(self):
        self.assertNotIn(self.fig, register.UNTAKEN)
        self.assertEqual(self.fig.shares, ())
        self.assertEqual(self.fig.memory, shapes.PARALLEL_MEMORY)
        self.assertEqual(self.fig.stage, ae.REGIME)
        self.assertIs(runners.RUNS[self.FIGURE], ae.run_archive_entries)

    def test_every_file_is_staged_beside_the_others(self):
        # One sweep, so an archive and its twin are read rep beside rep.
        self.assertEqual(len(self.fig.staging_groups), 1)
        self.assertEqual(set(self.fig.staging_groups[0]), {s.input for s in ae.archive_specs()})
        cfg = config.Config()
        self.assertLessEqual(
            sum(staging.nominal_size(cfg, name) for name in self.fig.staging_groups[0]), staging.warm_bound(cfg)
        )
        self.assertEqual(
            {frozenset(s.inputs) for s in self.fig.subtracts},
            {frozenset(files) for _, *files in inputs.ARCHIVE_TWINS},
        )

    def test_what_can_move_it_is_declared_and_exists(self):
        for path in (
            *register.GZIP_READ,
            *register.FRAME_READ,
            *declaration.DATAFUSION,
            "crates/pgdt-dump/src/archive/",
            "crates/pgdt-io/src/source/entry/",
            "scripts/generate_archive_input.py",
        ):
            with self.subTest(path=path):
                self.assertIn(path, self.fig.depends)
                self.assertTrue((config.REPO / path).exists(), path)

    def test_each_archive_holds_its_twin_s_rows(self):
        for method, archive, twin in inputs.ARCHIVE_TWINS:
            with self.subTest(method=method):
                self.assertEqual(inputs.INPUTS[archive].derives_from, inputs.INPUTS[twin].derives_from)
                self.assertEqual(inputs.INPUTS[archive].args, ("--from-dump", "@SOURCE@", "--method", method))
        self.assertEqual({method for method, _, _ in inputs.ARCHIVE_TWINS}, set(generate_archive_input.METHODS))
        self.assertEqual(inputs.INPUTS[inputs.ARCHIVE_SPLIT].derives_from, "split")

    # -- the legs ------------------------------------------------------------

    def test_eight_timed_cells_and_one_resident_leg(self):
        specs = ae.archive_specs()
        self.assertEqual(len(specs), 9)
        self.assertEqual(specs[-1], ae.RESIDENT)
        self.assertEqual(len({s.key(self.FIGURE) for s in specs}), len(specs))
        self.assertEqual(len({s.label for s in specs}), len(specs))
        for _, _, archive, twin in ae.pairs():
            self.assertEqual((archive.command, archive.binary), (twin.command, twin.binary))

    def test_every_leg_states_four_workers_and_one_allowance(self):
        allowance = str(memory_model.stated_allowance(shapes.PARALLEL_BUDGET))
        for shape in {s.command for s in ae.archive_specs()}:
            with self.subTest(shape=shape):
                self.assertEqual(shapes.stated_threads(shape), shapes.ARCHIVE_JOBS)
                self.assertIn(allowance, shapes._script(shape))

    def test_every_query_leg_reads_a_prebuilt_cache_and_no_parse_does(self):
        for spec in ae.archive_specs():
            self.assertEqual(spec.command.startswith(self.fig.prebuilt.reads), spec.binary == "dfcli")
            if spec.binary == "dfcli":
                self.assertNotIn("/pgdt parse", shapes._script(spec.command))

    def test_the_resident_query_reads_every_table_once(self):
        for at in range(inputs.SPLIT_TABLES):
            name = generate_split_tables.table_name(at).decode()
            reads = shapes.ENTRIES_SQL.count(f" FROM {shapes.DFCLI_CATALOG}.{name} ")
            last = shapes.ENTRIES_SQL.count(f" FROM {shapes.DFCLI_CATALOG}.{name})")
            self.assertEqual(reads + last, 1, name)
        for column, _ in perf.COLUMNS:
            self.assertIn(f"count({column})", shapes.ENTRIES_SQL)

    # -- the renderer ----------------------------------------------------------

    def _raw(self, seconds=None, held=400 << 10, reported=None):
        """A sitting whose every leg reads two seconds, every rep alike, each
        run reporting what the figure's own runs did (`stand_ins.archive_entries`)."""
        readings, reports, rss = {}, {}, {}
        for spec in ae.archive_specs():
            key = spec.key(self.FIGURE)
            readings[key] = [(seconds or {}).get((spec.input, spec.binary), 2.0)] * ae.REPS
            reports[key] = stand_ins.archive_entries(spec, bytes(32)).reported | (reported or {}).get(
                (spec.input, spec.binary), {}
            )
        rss[ae.RESIDENT.key(self.FIGURE)] = [held] * ae.REPS
        return {
            "readings": readings,
            "rss": rss,
            "killed": {},
            "reported": reports,
            "input_sizes": {name: 1 << 30 for name in inputs.INPUTS},
            "runs": [],
        }

    def _render(self, raw):
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            session.figure_id = self.FIGURE
            return ae.run_archive_entries(session)

    def test_a_row_a_read_and_method(self):
        body = self._render(self._raw(seconds={("control_fc_gz", "dfcli"): 3.0, ("control_fc_zst", "pgdt"): 1.0}))
        rows = {ln.split(" | ")[0]: ln for ln in body.splitlines() if ln.startswith(("| first", "| repeat"))}
        self.assertEqual(len(rows), 4)
        self.assertIn("1.50× | **slower** |", rows["| repeat typed query, gzip"])
        self.assertIn("0.50× | faster |", rows["| first parse, zstd"])
        self.assertIn("1.00× | level |", rows["| first parse, gzip"])

    def test_a_gap_under_the_margin_is_level(self):
        self.assertEqual(ae.beside_twin([2.04] * 5, [2.0] * 5), "level")
        self.assertEqual(ae.beside_twin([2.1] * 5, [2.0] * 5), "**slower**")

    def test_the_resident_leg_is_read_against_its_allowance(self):
        allowance = memory_model.stated_allowance(shapes.PARALLEL_BUDGET)
        self.assertIn("stayed inside the allowance", self._render(self._raw()))
        past = self._render(self._raw(held=allowance // 1024 + 1024))
        self.assertIn("past the allowance it stated", past)

    def test_an_answer_of_its_own_refuses_the_figure(self):
        for name in ("control_fc_gz", inputs.ARCHIVE_SPLIT):
            raw = self._raw(reported={(name, "dfcli"): {"result_digest": "other"}})
            with self.subTest(name=name), self.assertRaisesRegex(RuntimeError, "answered differently"):
                self._render(raw)

    def test_a_parse_at_another_count_refuses_the_figure(self):
        # An archive's parse says its count on the CLI's line alone.
        for name in ("control_gz", "control_fc_gz"):
            raw = self._raw(reported={(name, "pgdt"): {"cli_resolved_jobs": "2"}})
            with self.subTest(name=name), self.assertRaisesRegex(RuntimeError, "resolved 2 worker"):
                self._render(raw)

    def test_a_parse_that_states_no_count_refuses_the_figure(self):
        raw = self._raw()
        for spec in ae.archive_specs():
            if spec.binary == "pgdt":
                del raw["reported"][spec.key(self.FIGURE)]["cli_resolved_jobs"]
        with self.assertRaisesRegex(RuntimeError, "resolved no worker"):
            self._render(raw)


if __name__ == "__main__":
    unittest.main()
