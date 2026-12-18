"""Tests of `measurement.figures.cache_written`."""

from __future__ import annotations

import json
import re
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

#: One parse's trace as `strace` 6.13 writes it: the cache begun and a first
#: save in its journal ahead of any window, two windows, a save after them, and
#: the last save, inside.
TRACE = """\
write(2<pipe:[305]>, ""..., 181)   = 181
ftruncate(9</tmp/x.pgdt>, 0)       = 0
pwrite64(10</tmp/x.pgdt.head>, ""..., 28, 0) = 28
statx(10</tmp/x.pgdt.head>, "", AT_STATX_SYNC_AS_STAT|AT_EMPTY_PATH, STATX_BASIC_STATS, {...}) = 0
pwrite64(9</tmp/x.pgdt>, ""..., 21, 0) = 21
statx(AT_FDCWD</tmp>, "/tmp/x.pgdt.head", AT_STATX_SYNC_AS_STAT, STATX_BASIC_STATS, {...}) = 0
pwrite64(10</tmp/x.pgdt.head>, ""..., 40, 28) = 40
+++ exited with 0 +++
write(4<anon_inode:[eventfd]>, ""..., 8) = 8
pwrite64(10</tmp/x.pgdt>, ""..., 1000, 21) = 1000
pwrite64(10</tmp/x.pgdt>, ""..., 1000, 1021) = 500
pwrite64(10</tmp/x.pgdt>, ""..., 500, 1521) = -1 EINTR (Interrupted system call)
pwrite64(10</tmp/x.pgdt>, ""..., 500, 1521) = 500
statx(AT_FDCWD, "/tmp/x.pgdt", AT_STATX_SYNC_AS_STAT, STATX_BASIC_STATS, {...}) = 0
statx(AT_FDCWD, "/tmp/x.pgdt.head", AT_STATX_SYNC_AS_STAT, STATX_BASIC_STATS, {...}) = 0
pwrite64(11</tmp/x.pgdt.head>, ""..., 44, 68) = 44
pwrite64(11</tmp/x.pgdt.head>, ""..., 8, 69) = 8
ftruncate(9</tmp/x.pgdt>, 2021)    = 0
pwrite64(9</tmp/x.pgdt>, ""..., 90, 2021) = 90
pwrite64(9</tmp/x.pgdt>, ""..., 1, 20) = 1
+++ exited with 0 +++
"""


class Trace(unittest.TestCase):
    """Every byte written in the cache's directory, and the refusals that keep
    the sum whole."""

    def test_the_cache_and_what_is_written_beside_it_are_counted_apart(self):
        got = cw.parse_trace(TRACE, 2111)
        self.assertEqual(got, cw.CacheWrites(size=2111, windows=2000, kept=2112, beside=120, saves=2))
        self.assertEqual(got.written, 2232)

    def test_the_header_is_as_long_as_the_cache_s(self):
        layout = Path(__file__).resolve().parents[3] / "crates/pgdt-dump/src/cache/file/layout.rs"
        (stated,) = re.findall(r"const HEADER_LEN: u64 = ([\d +]+);", layout.read_text())
        self.assertEqual(sum(int(part) for part in stated.split("+")), cw.HEADER_LEN)

    def test_a_cache_a_byte_of_which_was_written_twice_is_refused(self):
        again = 'pwrite64(9</tmp/x.pgdt>, ""..., 500, 21) = 500\n'
        for trace, size in ((TRACE, 2112), (TRACE + again, 2111)):
            with self.subTest(size=size), self.assertRaisesRegex(RuntimeError, "written twice"):
                cw.parse_trace(trace, size)

    def test_a_window_kept_outside_the_cache_is_refused(self):
        spilled = 'pwrite64(10</tmp/#90856872>(deleted), ""..., 1000, 0) = 1000\n'
        with self.assertRaisesRegex(RuntimeError, "outside its cache"):
            cw.parse_trace(TRACE + spilled, 2111)

    def test_a_write_to_any_other_file_beside_the_cache_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, "no cache's: /tmp/x.pgdt.journal"):
            cw.parse_trace(TRACE + 'write(12</tmp/x.pgdt.journal>, ""..., 5) = 5\n', 2111)

    def test_a_copy_is_refused_and_one_moving_nothing_is_not(self):
        copy = "copy_file_range(10</tmp/#9>(deleted), NULL, 11</tmp/x.pgdt.head>, NULL, 9, 0) = "
        cw.parse_trace(TRACE + copy + "0\n", 2111)
        with self.assertRaisesRegex(RuntimeError, "does not count"):
            cw.parse_trace(TRACE + copy + "9\n", 2111)

    def test_a_journal_no_save_is_seen_to_write_is_refused(self):
        unasked = "\n".join(line for line in TRACE.splitlines() if "AT_FDCWD" not in line)
        with self.assertRaisesRegex(RuntimeError, "no call this reads"):
            cw.parse_trace(unasked, 2111)

    def test_a_parse_that_finished_no_cache_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, "finished no cache"):
            cw.parse_trace("+++ exited with 0 +++\n", 0)

    def test_the_placing_parse_is_the_traced_one_untraced(self):
        cfg = config.Config()
        real = contained.argv
        with unittest.mock.patch.object(
            contained, "argv", lambda *a, **k: real(*a, **{**k, "image": "pgdt-release:test"})
        ):
            traced = cw.trace_argv(cfg, Path("/b/pgdt"), Path("/d/split.zst"), Path("/o"), "5%")
            placed = cw.placement_argv(cfg, Path("/b/pgdt"), Path("/d/split.zst"), Path("/o"), "5%")
        self.assertEqual(placed[:-1], traced[:-1])
        parse = shapes.cache_parse("5%").removeprefix("/pgdt ").replace("/dump.sql", "/d/split.zst")
        self.assertEqual(
            placed[-1],
            f"set -e; /b/pgdt {parse} >/dev/null; "
            f"/b/pgdt info --cache {cw.CACHE} --json --detail >/o/{cw.INFO_FILE}",
        )
        self.assertNotIn("strace", placed[-1])
        # `out` is named only by a redirection, which no mount reads off the
        # script: each line mounts it by name, as a real `out` shows.
        with tempfile.TemporaryDirectory() as tmp, unittest.mock.patch.object(
            contained, "argv", lambda *a, **k: real(*a, **{**k, "image": "pgdt-release:test"})
        ):
            out = Path(tmp).resolve()
            for argv in (
                cw.trace_argv(cfg, Path("/b/pgdt"), Path("/d/split.zst"), out, "5%"),
                cw.placement_argv(cfg, Path("/b/pgdt"), Path("/d/split.zst"), out, "5%"),
            ):
                self.assertIn(f"{out}:{out}", argv)
        # A dry run's stand-in leaves places out, as a binding share does.
        got = cw.placement(config.Config(dry_run=True), Path("/b/pgdt"), Path("/d/split.zst"), "5%")
        self.assertEqual(set(got), set(cw.PLACES))
        self.assertLess(int(got["pallets"]), int(got["parcels"]))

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
        self.assertIn(f"/b/pgdt info --cache {cw.CACHE} --json --detail >/o/{cw.INFO_FILE}", script)
        for shape, share in shapes.REPEAT_SHARES.items():
            self.assertIn(f"{shapes.cache_parse(share)} >", shapes._script(shape))
            stated = "" if share is None else f" --checkpoint-budget {share}"
            self.assertEqual(shapes.cache_parse(share), shapes.CACHE_PARSE + stated)
        self.assertIn(f"--cache {cw.CACHE} ", shapes.CACHE_PARSE)
        # One file a thread, so no call is split across two lines.
        self.assertIn("strace -ff -y ", script)


class CacheWritten(unittest.TestCase):
    """The figure: its legs, its inputs and its table."""

    N = 6

    def test_it_is_taken_and_borrows_nothing(self):
        fig = register.FIGURES_BY_ID[cw.FIGURE]
        self.assertNotIn(fig, register.UNTAKEN)
        self.assertEqual((fig.shares, fig.subtracts, fig.memory), ((), (), None))
        self.assertEqual(fig.warm_inputs, tuple(name for name, _ in inputs.SPLIT_INPUTS))
        cfg = config.Config()
        self.assertLessEqual(
            sum(staging.nominal_size(cfg, name) for name in fig.warm_inputs), staging.warm_bound(cfg)
        )
        from measurement.figures import runners

        self.assertIs(runners.RUNS[cw.FIGURE], cw.run_cache_written)

    def test_what_can_move_it_is_declared(self):
        fig = register.FIGURES_BY_ID[cw.FIGURE]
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

    def test_a_cache_s_places_are_read_off_its_index(self):
        def doc(spend):
            return json.dumps(
                {"compression": {"pallets": 5, "parcels": 7}, "compression_index": {"Zstd": {"spend": spend}}}
            )

        got = cw.parse_info(doc({"budget": 1500, "stored": 900, "passed_over": 2}))
        self.assertEqual(got, cw.Placed(budget=1500, pallets=5, parcels=7, stored=900, passed_over=2))
        with self.assertRaisesRegex(RuntimeError, "no first pass"):
            cw.parse_info(doc(None))

    # -- the renderer ------------------------------------------------------

    def _raw(self, report=None, saves=(6, 6, 5), passed_over=0):
        pruned = {"rows_returned": "8", "groups": "10", "skipped_groups": "2"}
        reported = {query.key(cw.FIGURE): pruned for query in cw.QUERIES.values()}
        reported[cw.QUERY.key(cw.FIGURE)] = report or pruned
        names = [(name, None) for name, _ in inputs.SPLIT_INPUTS]
        for name, share in names + [(f"{cw.SHARED}@{share}", share) for share in cw.QUERIES if share]:
            for n in range(cw.TRACES):
                reported[f"{cw.FIGURE}/writes/{name}/{n}"] = {
                    "budget": "1500" if share is None else str(int(share.removesuffix("%")) * 100),
                    "pallets": "65" if share == "5%" else "129",
                    "parcels": "129",
                    "passed_over": "64" if share == "5%" else str(passed_over),
                    "size": str(100 << 20),
                    "windows": str(90 << 20),
                    "kept": str(100 << 20),
                    "beside": str(saves[n] * (50 << 20)),
                    "saves": str(saves[n]),
                }
        return {
            "readings": {query.key(cw.FIGURE): [0.7] * self.N for query in cw.QUERIES.values()},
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
            # 100 MiB of 1000; 90 of windows; six saves of 50 and one trace of
            # five; 400 written over 100.
            self.assertIn("| 100.0 MiB | 10.0% | 90.0 MiB | 6 (5–6) |", row)
            self.assertIn("| 400.0 MiB (350.0 MiB–400.0 MiB) | **4.0×** |", row)
        self.assertIn("| 15%, the default | 100.0 MiB | 90.0 MiB | 9.00% | 129 | 129 | 0 | **0.700 s**", body)
        self.assertIn("| 10% | 100.0 MiB | 90.0 MiB | 9.00% | 129 | 129 | 0 |", body)
        self.assertIn("| 8% | 100.0 MiB | 90.0 MiB | 9.00% | 129 | 129 | 0 |", body)
        self.assertIn("| 5% | 100.0 MiB | 90.0 MiB | 9.00% | 65 | 129 | 64 |", body)
        self.assertIn("| 2% | 100.0 MiB | 90.0 MiB | 9.00% | 129 | 129 | 0 |", body)
        self.assertIn("| Budget | Finished cache | Its windows | Of the dump | Pallets | Parcels |", body)
        self.assertIn("skipping 2 of 10 row groups", body)

    def test_a_query_that_returned_other_rows_or_pruned_nothing_is_refused(self):
        for report, why in (
            ({"rows_returned": "7", "groups": "10", "skipped_groups": "2"}, "returned 7 row"),
            ({"rows_returned": "8"}, "skipped no row group"),
        ):
            with self.subTest(why=why), self.assertRaisesRegex(RuntimeError, why):
                self._render(self._raw(report))

    def test_a_default_leaving_a_place_out_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, "passes over 3 place"):
            self._render(self._raw(passed_over=3))

    def test_traces_placing_different_checkpoints_are_refused(self):
        raw = self._raw()
        raw["reported"][f"{cw.FIGURE}/writes/{cw.SHARED}@5%/1"]["pallets"] = "66"
        with self.assertRaisesRegex(RuntimeError, "different checkpoints"):
            self._render(raw)

    def test_a_render_traces_nothing(self):
        raw = self._raw()
        del raw["reported"][f"{cw.FIGURE}/writes/split_lz4/2"]
        with unittest.mock.patch.object(cw, "trace_writes", lambda *_a: self.fail("a render traced")):
            with self.assertRaisesRegex(KeyError, "trace 2 of 'split_lz4'"):
                self._render(raw)


if __name__ == "__main__":
    unittest.main()
