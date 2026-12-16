"""Tests of `measurement.figures.cache_written`."""

from __future__ import annotations

import tempfile
import unittest
import unittest.mock
from pathlib import Path

import contained
import generate_frame_input
import generate_split_tables

from measurement import config
from measurement import inputs
from measurement import replay
from measurement import shapes
from measurement import staging
from measurement.figures import cache_written as cw
from measurement.figures import declaration
from measurement.figures import register
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations

#: One parse's trace as `strace` 6.13 writes it: a first save ahead of any
#: window, two windows spilled, then a save of both.
TRACE = """\
write(2<pipe:[305]>, ""..., 181)   = 181
write(10</tmp/x.pgdt.11-0.tmp>, ""..., 40) = 40
rename("/tmp/x.pgdt.11-0.tmp", "/tmp/x.pgdt") = 0
+++ exited with 0 +++
write(4<anon_inode:[eventfd]>, ""..., 8) = 8
pwrite64(10</tmp/#90856872>(deleted), ""..., 1000, 0) = 1000
pwrite64(10</tmp/#90856872>(deleted), ""..., 1000, 1000) = 500
pwrite64(10</tmp/#90856872>(deleted), ""..., 500, 1500) = -1 EINTR (Interrupted system call)
pwrite64(10</tmp/#90856872>(deleted), ""..., 500, 1500) = 500
write(11</tmp/x.pgdt.11-1.tmp>, ""..., 60) = 60
writev(11</tmp/x.pgdt.11-1.tmp>, [...], 2) = 2000
renameat2(AT_FDCWD</tmp>, "/tmp/x.pgdt.11-1.tmp", AT_FDCWD</tmp>, "/tmp/x.pgdt", 0) = 0
+++ exited with 0 +++
"""


class Trace(unittest.TestCase):
    """Every byte written in the cache's directory, and the refusals that keep
    the sum whole."""

    def test_windows_and_saves_are_counted_apart(self):
        got = cw.parse_trace(TRACE, 2060)
        self.assertEqual(got, cw.CacheWrites(size=2060, spilled=2000, saved=2100, saves=2))
        self.assertEqual(got.written, 4100)

    def test_a_cache_no_save_accounts_for_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, "no save wrote that many"):
            cw.parse_trace(TRACE, 2061)

    def test_a_write_to_any_other_file_beside_the_cache_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, "no save renamed: /tmp/x.pgdt.journal"):
            cw.parse_trace(TRACE + 'write(12</tmp/x.pgdt.journal>, ""..., 5) = 5\n', 2060)

    def test_a_copy_is_refused_and_one_moving_nothing_is_not(self):
        copy = "copy_file_range(10</tmp/#9>(deleted), NULL, 11</tmp/x.pgdt.11-1.tmp>, NULL, 9, 0) = "
        cw.parse_trace(TRACE + copy + "0\n", 2060)
        with self.assertRaisesRegex(RuntimeError, "does not count"):
            cw.parse_trace(TRACE + copy + "9\n", 2060)

    def test_a_parse_that_saved_nothing_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, "saved no cache"):
            cw.parse_trace("+++ exited with 0 +++\n", 0)

    def test_the_traced_parse_is_the_query_s_builder_in_the_register_s_container(self):
        cfg = config.Config()
        real = contained.argv
        with unittest.mock.patch.object(
            contained, "argv", lambda *a, **k: real(*a, **{**k, "image": "pgdt-release:test"})
        ):
            argv = cw.trace_argv(cfg, Path("/b/pgdt"), Path("/d/split.zst"), Path("/o"))
        self.assertEqual(argv[argv.index("-m") + 1], cfg.memory)
        script = argv[-1]
        parse = shapes.CACHE_PARSE.removeprefix("/pgdt ").replace("/dump.sql", "/d/split.zst")
        self.assertIn(f"/b/pgdt {parse} ", script)
        self.assertIn(shapes.CACHE_PARSE, shapes._script(shapes.REPEAT_QUERY))
        self.assertIn(f"--cache {cw.CACHE} ", shapes.CACHE_PARSE)
        # One file a thread, so no call is split across two lines.
        self.assertIn("strace -ff -y ", script)


class CacheWritten(unittest.TestCase):
    """The figure: its legs, its inputs and its table."""

    N = 6

    def test_it_is_built_and_borrows_nothing(self):
        # Waiting on a commit to name (`register.UNTAKEN`); taken, it moves
        # to `FIGURES`.
        fig = register.SELECTABLE_BY_ID[cw.FIGURE]
        self.assertIn(fig, register.UNTAKEN)
        self.assertEqual((fig.shares, fig.subtracts, fig.memory), ((), (), None))
        self.assertEqual(fig.warm_inputs, tuple(name for name, _ in inputs.SPLIT_INPUTS))
        cfg = config.Config()
        self.assertLessEqual(
            sum(staging.nominal_size(cfg, name) for name in fig.warm_inputs), staging.warm_bound(cfg)
        )
        from measurement.figures import runners

        self.assertIs(runners.RUNS[cw.FIGURE], cw.run_cache_written)

    def test_what_can_move_it_is_declared(self):
        fig = register.SELECTABLE_BY_ID[cw.FIGURE]
        for path in (
            *register.GZIP_READ,
            *register.FRAME_READ,
            "crates/pgdt-dump/src/cache/",
            "crates/pgdt-model/src/persisted/",
            *declaration.STATISTICS,
            "scripts/generate_split_tables.py",
        ):
            with self.subTest(path=path):
                self.assertIn(path, fig.depends)
        # The save's throttle is the mapping pass's.
        self.assertIn("crates/pgdt-mapping/src/forward/save.rs", fig.depends)

    def test_each_file_is_the_split_dump_as_pg_dump_compresses_it(self):
        self.assertEqual(inputs.INPUTS["split"].derives_from, "control")
        self.assertEqual(inputs.INPUTS["split"].args[-1], str(inputs.SPLIT_TABLES))
        self.assertGreater(inputs.SPLIT_TABLES, 2)
        for name, _ in inputs.SPLIT_INPUTS:
            spec = inputs.INPUTS[name]
            with self.subTest(name=name):
                self.assertEqual(spec.derives_from, "split")
                if spec.generator == "generate_gzip_input.py":
                    self.assertEqual(spec.args, inputs.INPUTS["control_gz"].args)
                else:
                    codec = spec.args[-1]
                    self.assertIn(codec, generate_frame_input.PG_DUMP_HEADERS)
                    self.assertEqual(spec.suffix, generate_frame_input.SUFFIXES[codec])

    def test_the_query_asks_the_large_table_for_rows_it_holds_far_apart(self):
        script = shapes._script(shapes.REPEAT_QUERY)
        self.assertIn(f"--table {generate_split_tables.table_name(0).decode()} ", script)
        ids = shapes.REPEAT_IDS
        self.assertEqual({b - a for a, b in zip(ids, ids[1:])}, {50_000})
        # `control` holds 814,362 rows at the register's size, and the first
        # table half its bytes.
        self.assertLess(ids[-1], 814_362 // 2)

    # -- the renderer ------------------------------------------------------

    def _raw(self, report=None, saves=(6, 6, 5)):
        reported = {cw.QUERY.key(cw.FIGURE): report or {"rows_returned": "8", "groups": "10", "skipped_groups": "2"}}
        for name, _ in inputs.SPLIT_INPUTS:
            for n in range(cw.TRACES):
                reported[f"{cw.FIGURE}/writes/{name}/{n}"] = {
                    "size": str(100 << 20),
                    "spilled": str(90 << 20),
                    "saved": str(saves[n] * (50 << 20)),
                    "saves": str(saves[n]),
                }
        return {
            "readings": {cw.QUERY.key(cw.FIGURE): [0.7] * self.N},
            "reported": reported,
            "input_sizes": {name: 1000 << 20 for name, _ in inputs.SPLIT_INPUTS},
            "runs": [],
        }

    def _render(self, raw):
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            session.figure_id = cw.FIGURE
            return cw.run_cache_written(session)

    def test_a_row_a_file_and_its_writes_over_its_cache(self):
        body = self._render(self._raw())
        for _, label in inputs.SPLIT_INPUTS:
            (row,) = [line for line in body.splitlines() if line.startswith(f"| {label} |")]
            # 100 MiB of 1000; 90 spilled; six saves of 50 and one trace of
            # five; 390 written over 100.
            self.assertIn("| 100.0 MiB | 10.0% | 90.0 MiB | 6 (5–6) |", row)
            self.assertIn("| 390.0 MiB (340.0 MiB–390.0 MiB) | **3.9×** |", row)
        self.assertIn("**0.700 s**", body)
        self.assertIn("skipping 2 of 10 row groups", body)

    def test_a_query_that_returned_other_rows_or_pruned_nothing_is_refused(self):
        for report, why in (
            ({"rows_returned": "7", "groups": "10", "skipped_groups": "2"}, "returned 7 row"),
            ({"rows_returned": "8"}, "skipped no row group"),
        ):
            with self.subTest(why=why), self.assertRaisesRegex(RuntimeError, why):
                self._render(self._raw(report))

    def test_a_render_traces_nothing(self):
        raw = self._raw()
        del raw["reported"][f"{cw.FIGURE}/writes/split_lz4/2"]
        with unittest.mock.patch.object(cw, "trace_writes", lambda *_a: self.fail("a render traced")):
            with self.assertRaisesRegex(KeyError, "trace 2 of 'split_lz4'"):
                self._render(raw)


if __name__ == "__main__":
    unittest.main()
