"""Tests of `measurement.figures.zstd_resident` and the charge it mirrors, `measurement.frame_charge`."""

from __future__ import annotations

import shlex
import subprocess
import tempfile
import time
import unittest
import unittest.mock
from pathlib import Path

import contained
import generate_frame_input

from measurement import config
from measurement import frame_charge
from measurement import gzip_charge
from measurement import inputs
from measurement import memory_model
from measurement import parsing
from measurement import runspec
from measurement import shapes
from measurement.figures import declaration
from measurement.figures import register
from measurement.figures import stand_ins
from measurement.figures import zstd_resident


class ZstdResident(unittest.TestCase):
    """zstd's and lz4's resident against its charge: each file's first pass
    at one worker, and its parcel path, a strict parse over its builder's
    cache, at each count its file is read at."""

    FIGURE = "zstd-resident"

    #: What each leg's run said it billed, read by hand off trial runs of
    #: `pgdt parse` built at `c1dd5634` on 2026-12-10
    #: (`runs/p18.7.4-probe/trial.sh`, its output beside it): a first pass's
    #: `scan started` and a strict parse's `resolved the arrangement`, every
    #: run resolving its row's count; the lz4 file's parcel cells are theirs,
    #: every parcel solving to its spacing exactly. The resumed pass's is
    #: `runs/p54.4-resume-probe/out-2.txt`'s, over the generated input,
    #: resumed at checkpoint 2. The cold query's are `runs/p18.7.6-probe/`'s
    #: `trial-control_zst_long_tail.txt`, its settle's `scan started` and its
    #: replay's `resolved the arrangement`, over `COLD_INPUT` as its generator
    #: writes it. The zstd files' parcel cells, the binding share's (`share`)
    #: among them, are `runs/p55.6-probe/out.txt`'s, built at `27daa3ec` over
    #: the generated inputs, the `long` frame's parcel 24 MiB exactly, and the
    #: binding share's `runs/p55.6-probe-2pct/out.txt`'s, of the same build:
    #: every bill at 2% the default's. The passes gathering statistics are
    #: `runs/51.7.1-one-pass/c.sql.{zst,lz4}.data.log`'s, over files of the same
    #: windows, an lz4 pass being charged one decode whatever its blocks.
    STATED_BILLS: dict[tuple[str, str, int], int] = {
        ("control_zst", "pass", 1): 20_780_530,
        ("control_zst", "data", 4): 201_135_602,
        ("control_zst", "data", 24): 809_309_682,
        ("control_zst", "parcel", 1): 112_069_369,
        ("control_zst", "parcel", 4): 221_785_060,
        ("control_zst", "parcel", 24): 1_456_539_480,
        ("control_zst", "share", 1): 112_069_369,
        ("control_zst", "share", 4): 221_785_060,
        ("control_zst", "share", 24): 1_456_539_480,
        ("control_zst_long", "pass", 1): 1_077_745_138,
        ("control_zst_long", "resumed", 1): 1_077_745_138,
        ("control_zst_long", "parcel", 1): 640_551_673,
        ("control_zst_long", "parcel", 3): 1_770_660_075,
        ("control_lz4_cli", "pass", 1): 36_176_168,
        ("control_lz4_cli", "data", 4): 216_531_240,
        ("control_lz4_cli", "data", 24): 824_705_320,
        ("control_lz4_cli", "parcel", 1): 111_280_132,
        ("control_lz4_cli", "parcel", 4): 218_628_112,
        ("control_lz4_cli", "parcel", 24): 1_437_597_792,
        ("control_zst_long_tail", "settle", 1): 1_077_745_138,
        ("control_zst_long_tail", "cold", 1): 1_144_854_002,
    }

    def test_it_is_taken_and_borrows_nothing(self):
        # Standing in no sharing edge is what lets it publish from its own
        # commit, outside a sweep; taken, it is in `FIGURES`, where the
        # doc-side checks apply.
        fig = register.SELECTABLE_BY_ID[self.FIGURE]
        self.assertIn(fig, register.FIGURES)
        self.assertNotIn(fig, register.UNTAKEN)
        self.assertEqual(fig.shares, ())
        self.assertEqual(fig.subtracts, ())
        self.assertEqual(fig.stage, "warm-parallel")
        self.assertEqual(
            fig.warm_inputs, ("control_zst", "control_zst_long", "control_lz4_cli", zstd_resident.COLD_INPUT)
        )
        self.assertEqual(fig.warm_groups, tuple((name,) for name in fig.warm_inputs))
        self.assertEqual(fig.memory, shapes.GZPASS_MEMORY)
        self.assertEqual(fig.leg_memory, ())

    def test_what_can_move_it_is_declared_and_exists(self):
        fig = register.SELECTABLE_BY_ID[self.FIGURE]
        for path in (
            *register.FIRST_PASS_SHELL,
            *register.FRAME_READ,
            *declaration.READ,
            *declaration.STREAM,
            "crates/pgdt-core/src/instrument/behind.rs",
            *declaration.RSS_INSTRUMENT,
            "crates/pgdt-mapping/src/backfill/run.rs",
            "scripts/generate_frame_input.py",
            *declaration.GEN_PERF,
            "crates/pgdt/Cargo.toml",
        ):
            with self.subTest(path=path):
                self.assertIn(path, fig.depends)
                self.assertTrue((config.REPO / path).exists(), path)

    # -- the inputs -----------------------------------------------------------

    def test_each_file_is_a_frame_of_a_plaintext_the_register_generates(self):
        for name, frame, source in (
            ("control_zst", "zstd", "control"),
            ("control_zst_long", "zstd-long", "control_long"),
            ("control_lz4_cli", "lz4-cli", "control"),
        ):
            with self.subTest(input=name):
                spec = inputs.INPUTS[name]
                self.assertEqual(spec.generator, "generate_frame_input.py")
                self.assertEqual(spec.args, ("--from-dump", "@SOURCE@", "--codec", frame))
                self.assertEqual(spec.derives_from, source)
                self.assertEqual(zstd_resident.frame_of(name), frame)
                self.assertEqual(inputs.input_file(name), name + generate_frame_input.SUFFIXES[frame])
        self.assertEqual(inputs.INPUTS["control_long"].args[:2], inputs.INPUTS["control"].args[:2])

    def test_the_cold_querys_file_is_controls_long_frame_with_a_table_behind(self):
        spec = inputs.INPUTS[zstd_resident.COLD_INPUT]
        self.assertEqual(spec.generator, "generate_frame_input.py")
        self.assertEqual(
            spec.args,
            ("--from-dump", "@SOURCE@", "--codec", "zstd-long", "--trailing-table", str(inputs.COLD_TRAILING_MIB)),
        )
        self.assertEqual(spec.derives_from, "control")
        self.assertEqual(zstd_resident.frame_of(zstd_resident.COLD_INPUT), "zstd-long")
        # Past the one read chunk a settled pass may have decoded beyond its
        # table's end.
        self.assertGreater(inputs.COLD_TRAILING_MIB * config.MIB, memory_model.LIBRARY_CHUNK_BYTES)
        self.assertNotIn(zstd_resident.COLD_INPUT, dict(shapes.ZRSS_FILES))

    def test_the_cold_querys_table_holds_a_whole_pallet(self):
        spacing = frame_charge.frame_terms("zstd-long").pallet
        # `control` at the register's default size holds two and a part.
        self.assertIsNone(zstd_resident.cold_pallets_problem(3 * config.GIB))
        self.assertEqual(zstd_resident.cold_crossings(3 * config.GIB), 2)
        self.assertIsNone(zstd_resident.cold_pallets_problem(spacing))
        self.assertEqual(zstd_resident.cold_crossings(spacing), 1)
        self.assertIn("state a larger register size", zstd_resident.cold_pallets_problem(spacing - 1))
        self.assertEqual(zstd_resident.cold_crossings(spacing - 1), 0)
        # The trial's `control.sql`, 2,318 bytes past two pallets, crossed two.
        self.assertEqual(zstd_resident.cold_crossings(3_221_227_790), 2)

    def test_the_long_plaintext_holds_every_parcel_the_widest_pool_bills_and_the_resumed_pass(self):
        terms = frame_charge.frame_terms("zstd-long")
        # A `long` frame's parcels are D113's; its pallets twelve of its windows.
        self.assertEqual(terms.parcel, gzip_charge.LIBRARY_GZIP_SPACING)
        self.assertEqual(terms.pallet, inputs.ZSTD_LONG_PALLET_MIB * config.MIB)
        nominal = inputs.INPUTS["control_long"].nominal_bytes
        self.assertEqual(nominal, inputs.ZSTD_LONG_MIB * config.MIB)
        self.assertIsNone(zstd_resident.long_parcels_problem(nominal))
        # The generator's length past the last whole pallet is its slack: a
        # sixth of a pallet short still holds every one.
        self.assertIsNone(zstd_resident.long_parcels_problem(nominal - terms.pallet // 6))
        # Short of a pallet past the stopped builders', or of the pool's
        # parcels, it is refused.
        short = zstd_resident.long_parcels_problem((shapes.ZRSS_STOPPED + 1) * terms.pallet - 1)
        self.assertIn("builders place a checkpoint each", short)
        need = max(shapes.ZRSS_LONG_JOBS) + memory_model.LIBRARY_POOL_DEPTH - 1
        self.assertIn("pool bills", zstd_resident.long_parcels_problem(need * terms.parcel - 1))
        self.assertGreater(inputs.ZSTD_LONG_PALLETS, shapes.ZRSS_STOPPED)

    def test_a_share_that_left_nothing_out_is_refused(self):
        placed = {"budget": "500", "pallets": "65", "parcels": "129", "passed_over": "64"}
        self.assertIsNone(zstd_resident.binding_problem(placed))
        for change in ({"passed_over": "0"}, {"pallets": "129"}):
            with self.subTest(change=change):
                self.assertIn(
                    "move `shapes.ZRSS_BINDING_SHARE`", zstd_resident.binding_problem({**placed, **change})
                )
        # The share is one `--checkpoint-budget` takes, under the default.
        self.assertRegex(shapes.ZRSS_BINDING_SHARE, r"^\d+%$")
        self.assertIn(shapes.ZRSS_BINDING_SHARE, shapes.REPEAT_SHARES.values())
        self.assertEqual(zstd_resident.SHARE_INPUT, shapes.ZRSS_FILES[0][0])

    def test_the_binding_placement_is_asked_once_and_served_in_a_render(self):
        asked = []

        class Session:
            cfg = config.Config(dry_run=True)
            reported: dict = {}
            stager = unittest.mock.Mock()

            def binary_path(self, which):
                return Path("/b/pgdt")

            def log(self, line):
                asked.append(line)

            def recorded(self, key, what, ask):
                if key not in self.reported:
                    self.reported[key] = ask()
                return self.reported[key]

        session = Session()
        got = zstd_resident.binding_placement(session)
        self.assertIsNone(zstd_resident.binding_problem(got))
        self.assertEqual(zstd_resident.binding_placement(session), got)
        self.assertEqual(len(asked), 1)
        self.assertEqual(
            list(session.reported), [f"{self.FIGURE}/placed/{zstd_resident.SHARE_INPUT}@{shapes.ZRSS_BINDING_SHARE}"]
        )

    def test_the_long_allowance_holds_the_widest_count(self):
        self.assertIsNone(zstd_resident.long_allowance_problem())
        # A count past what the margin under the figure's budget holds is refused.
        with unittest.mock.patch.object(shapes, "ZRSS_LONG_JOBS", (1, 7)):
            self.assertIn("ZRSS_LONG_JOBS", zstd_resident.long_allowance_problem())

    # -- the legs -------------------------------------------------------------

    def test_every_leg_is_a_first_pass_or_a_parcel_cell(self):
        specs = zstd_resident.zstd_rss_specs()
        self.assertEqual(
            len(specs),
            len(shapes.ZRSS_FILES) * 1
            + len(shapes.ZRSS_DATA_FILES) * len(shapes.ZRSS_DATA_JOBS)
            + 1
            + 3 * len(shapes.ZRSS_PARCEL_JOBS)
            + len(shapes.ZRSS_LONG_JOBS)
            + 1,
        )
        gathering = [s for s in specs if s.command.startswith(shapes.ZRSS_DATA)]
        self.assertEqual(
            [(s.input, zstd_resident.jobs_of(s)) for s in gathering],
            [(name, jobs) for name in shapes.ZRSS_DATA_FILES for jobs in shapes.ZRSS_DATA_JOBS],
        )
        share = [s for s in specs if s.command.startswith(shapes.ZRSS_SHARE)]
        self.assertEqual({s.input for s in share}, {zstd_resident.SHARE_INPUT})
        self.assertEqual([zstd_resident.jobs_of(s) for s in share], list(shapes.ZRSS_PARCEL_JOBS))
        cold = [s for s in specs if s.command == shapes.ZRSS_COLD]
        self.assertEqual(cold, [zstd_resident.cold_spec()])
        self.assertEqual(cold[0].input, zstd_resident.COLD_INPUT)
        self.assertEqual(zstd_resident.jobs_of(cold[0]), shapes.SWEEP_JOBS)
        resumed = [s for s in specs if s.command == shapes.ZRSS_RESUMED]
        self.assertEqual([s.input for s in resumed], [zstd_resident.LONG_INPUT])
        self.assertEqual(resumed[0].memory, None)
        self.assertEqual(zstd_resident.jobs_of(resumed[0]), shapes.SWEEP_JOBS)
        self.assertEqual(len({s.label for s in specs}), len(specs))
        self.assertEqual({s.regime for s in specs}, {zstd_resident.REGIME})
        self.assertEqual({s.binary for s in specs}, {"pgdt"})
        for spec in specs:
            with self.subTest(spec=spec.label):
                self.assertIn(spec.command, shapes.command_shapes())
                long_cell = spec.command.startswith(shapes.ZRSS_LONG)
                self.assertEqual(
                    long_cell,
                    spec.input == zstd_resident.LONG_INPUT and not zstd_resident.is_first_pass(spec),
                )
                self.assertIsNone(spec.memory)
                self.assertNotIn("block path", spec.label)

    def test_the_cold_query_is_a_query_with_no_cache_before_it_reading_one_narrow_field(self):
        script = shapes._script(shapes.ZRSS_COLD)
        self.assertNotIn(parsing.BUILDER_DONE_ECHO, script)
        self.assertEqual(
            script,
            f"time {parsing.PEAK_RSS} /pgdt query --source /dump.sql --cache /tmp/x.pgdt "
            f"--table public.perf --jobs {shapes.SWEEP_JOBS} "
            f"--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)} --column v_smallint >/dev/null",
        )
        # The generator's table behind is another table than the one queried.
        self.assertNotEqual(generate_frame_input.TRAILING_TABLE, b"public.perf")

    def test_the_count_is_the_cold_query_on_the_introspection_build(self):
        timed, counted = zstd_resident.cold_spec(), zstd_resident.cold_instrument_spec()
        self.assertEqual((counted.binary, counted.instrument), ("introspect", True))
        self.assertEqual(timed.binary, "pgdt")
        self.assertEqual(
            (counted.input, counted.command, counted.regime, counted.memory),
            (timed.input, timed.command, timed.regime, timed.memory),
        )
        self.assertNotEqual(counted.key(self.FIGURE), timed.key(self.FIGURE))
        self.assertNotIn(counted, zstd_resident.zstd_rss_specs())

    def test_the_resumed_count_is_the_resumed_pass_on_the_introspection_build(self):
        timed, counted = zstd_resident.resumed_spec(), zstd_resident.resumed_instrument_spec()
        self.assertEqual((counted.binary, counted.instrument), ("introspect", True))
        self.assertEqual(timed.binary, "pgdt")
        self.assertEqual(
            (counted.input, counted.command, counted.regime, counted.memory),
            (timed.input, timed.command, timed.regime, timed.memory),
        )
        self.assertNotEqual(counted.key(self.FIGURE), timed.key(self.FIGURE))
        self.assertIn(timed, zstd_resident.zstd_rss_specs())
        self.assertNotIn(counted, zstd_resident.zstd_rss_specs())

    def test_the_counts_refuse_a_third_decode_or_too_few_crossings(self):
        begun, holding = zstd_resident.BEGUN_KEY, zstd_resident.HOLDING_KEY
        crossed = zstd_resident.CROSSED_KEY
        count = lambda c, h, b="4": {crossed: c, holding: h, begun: b}  # noqa: E731
        # `runs/p18.12-probe/`: the cold query crossed `control`'s two pallet
        # ends of four decodes begun; `runs/p54.4-resume-probe/`: the
        # resumed pass, at checkpoint 2, one of two.
        self.assertIsNone(zstd_resident.cold_count_problem([count("2", "0")], 2))
        self.assertIsNone(zstd_resident.cold_count_problem([count("3", "0")], 2))
        self.assertIsNone(zstd_resident.resumed_count_problem([count("1", "0", "2")]))
        # The decodes begun are no floor: a run beginning many and crossing
        # too few is refused.
        self.assertIsNotNone(zstd_resident.cold_count_problem([count("1", "0", "9")], 2))
        self.assertIsNotNone(zstd_resident.resumed_count_problem([count("0", "0", "9")]))
        for problem in (
            zstd_resident.cold_count_problem([count("2", "3")], 2),
            zstd_resident.resumed_count_problem([count("1", "1")]),
            zstd_resident.cold_count_problem([count("2", "0"), count("2", "1")], 2),
        ):
            with self.subTest(problem=problem):
                self.assertIn("while the one it left was held", problem)
        for problem, need in (
            (zstd_resident.cold_count_problem([count("1", "0")], 2), "geometry crosses 2"),
            (zstd_resident.cold_count_problem([count("2", "0")], 3), "geometry crosses 3"),
            (zstd_resident.resumed_count_problem([count("0", "0")]), "into pallet 1 crosses 1"),
            (zstd_resident.resumed_count_problem([count("1", "0"), count("0", "0")]), "crosses 1"),
        ):
            with self.subTest(problem=problem):
                self.assertIn(need, problem)
        self.assertIn(
            f"names no `{holding}`", zstd_resident.cold_count_problem([{begun: "4", crossed: "2"}], 2)
        )
        self.assertIn(
            f"names no `{begun}`", zstd_resident.resumed_count_problem([{holding: "0", crossed: "1"}])
        )
        self.assertIn(
            f"names no `{crossed}`", zstd_resident.resumed_count_problem([{holding: "0", begun: "2"}])
        )
        self.assertIn("reported nothing", zstd_resident.cold_count_problem([], 2))
        self.assertIn("reported nothing", zstd_resident.resumed_count_problem([]))
        # What is rendered: each run's crossings, its decodes begun beside them.
        self.assertEqual(
            zstd_resident.counts_text([count("2", "0"), count("1", "0", "2")]),
            "2 (of 4 begun), 1 (of 2 begun)",
        )
        # The keys the build writes.
        report = (config.REPO / "crates/pgdt/src/introspect.rs").read_text()
        self.assertIn(f"{begun}={{}}", report)
        self.assertIn(holding, report)
        self.assertIn(f"{crossed}={{}}", report)

    def test_a_first_pass_is_a_parse_with_no_cache_before_it(self):
        script = shapes._script(shapes.ZRSS_PASS)
        self.assertNotIn(parsing.BUILDER_DONE_ECHO, script)
        self.assertIn(f"/peak-rss /pgdt parse --source /dump.sql --cache /tmp/x.pgdt --jobs {shapes.SWEEP_JOBS} ", script)
        self.assertIn(f"--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)} ", script)
        self.assertNotIn(shapes.STRICT_FLAG, script)

    def test_a_pass_gathering_statistics_is_a_default_parse_with_no_cache_before_it(self):
        self.assertLessEqual(set(shapes.ZRSS_DATA_FILES), {name for name, _ in shapes.ZRSS_FILES})
        for family, counts in ((shapes.ZRSS_DATA, shapes.ZRSS_DATA_JOBS), (shapes.GZRSS_DATA, shapes.GZIP_RSS_JOBS)):
            for jobs in counts:
                with self.subTest(command=f"{family}{jobs}"):
                    self.assertIn(f"{family}{jobs}", shapes.command_shapes())
                    self.assertEqual(
                        shapes._script(f"{family}{jobs}"),
                        shapes._script(shapes.ZRSS_PASS)
                        .replace(f"--jobs {shapes.SWEEP_JOBS} ", f"--jobs {jobs} ")
                        .replace(shapes.NO_STATISTICS, shapes.GATHER_STATISTICS),
                    )
            with self.assertRaises(ValueError):
                shapes._script(f"{family}2")

    def test_a_pass_gathering_statistics_affords_its_widest_count(self):
        for name in shapes.ZRSS_DATA_FILES:
            with self.subTest(input=name):
                terms = frame_charge.frame_terms(zstd_resident.frame_of(name))
                billed = frame_charge.frame_first_pass_charge(max(shapes.ZRSS_DATA_JOBS), terms.pass_bytes, True)
                self.assertLess(billed, shapes.GZPASS_BUDGET)

    def test_a_pass_is_billed_once_and_its_parcels_where_it_gathers(self):
        mib = 1 << 20
        charge = frame_charge.frame_first_pass_charge
        for gathers in (False, True):
            self.assertEqual(charge(1, 20 * mib, gathers), 20 * mib)
        self.assertEqual([charge(j, 20 * mib) // mib for j in (4, 24)], [23, 43])
        self.assertEqual([charge(j, 20 * mib, True) // mib for j in (2, 4, 24)], [134, 192, 772])

    def test_a_resumed_pass_is_the_first_pass_over_the_cache_its_stopped_builders_left(self):
        script = shapes._script(shapes.ZRSS_RESUMED)
        built, timed = shapes.split_builder(script)
        parse = (
            f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt --jobs {shapes.SWEEP_JOBS} "
            f"--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)} {shapes.NO_STATISTICS}"
        )
        # Each builder is the timed pass unwrapped, backgrounded, waited on
        # past its first window, sent `SIGTERM`, and admitted only by the
        # status a run the signal stopped exits with.
        stopped = (
            f"{{ {shapes.BEFORE}{parse} >/dev/null & p=$!; {shapes.PLACED}{shapes.STOPPED_GATE}; }}"
        )
        self.assertEqual(built.split(shapes.BUILDER_END), [stopped] * shapes.ZRSS_STOPPED)
        self.assertIn("kill -TERM $p", shapes.STOPPED_GATE)
        self.assertIn("[ $s -eq 143 ] || {", shapes.STOPPED_GATE)
        self.assertEqual(timed, f"time {parsing.PEAK_RSS} {parse} >/dev/null")
        self.assertNotIn(shapes.STRICT_FLAG, script)
        self.assertEqual(
            parsing.timed_stderr(script, f"builder\n{parsing.BUILDER_DONE}\n" * 2 + "timed\n"), "timed\n"
        )

    def test_as_many_builders_are_stopped_as_the_scan_s_crossing_needs(self):
        # A pass resumed at checkpoint `k` crosses `k` − 1 ends behind it.
        self.assertEqual(shapes.ZRSS_STOPPED - 1, zstd_resident.RESUMED_CROSSED)
        # The timed pass still has a window of its own to place.
        self.assertLess(shapes.ZRSS_STOPPED, inputs.ZSTD_LONG_PALLETS)

    def _window_wait(self, writer: str, held: bytes | None = None) -> tuple[str, float]:
        """What the stopped builder's wait and gate say of `writer`, a Python
        program run as the builder over a cache holding `held`, its path
        `cache`, and how long they waited."""
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp) / "x.pgdt"
            if held is not None:
                cache.write_bytes(held)
            writer = f"import time\ncache = {str(cache)!r}\n{writer}"
            script = (
                f"{shapes.BEFORE}python3 -c {shlex.quote(writer)} & p=$!; "
                f"{shapes.PLACED}{shapes.STOPPED_GATE} && echo stopped"
            ).replace("/tmp/x.pgdt", shlex.quote(str(cache)))
            start = time.monotonic()
            out = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=30)
            return out.stdout.strip(), time.monotonic() - start

    def test_the_builder_is_stopped_once_its_cache_holds_a_window_more(self):
        # A cache's header, or the one a builder before left, and a window
        # appended after a pause: the wait outlasts the pause, then stops the
        # builder.
        writer = (
            "f = open(cache, 'ab', 0)\n"
            "f.write(b'h' * max(0, 21 - f.tell()))\n"
            "time.sleep(0.5)\n"
            "f.write(b'window')\n"
            "time.sleep(60)\n"
        )
        for held in (None, b"h" * 21 + b"an earlier window"):
            with self.subTest(held=held):
                status, waited = self._window_wait(writer, held)
                self.assertEqual(status, "stopped")
                self.assertGreaterEqual(waited, 0.5)
                self.assertLess(waited, 30)

    def test_a_builder_that_ends_first_ends_the_wait_with_its_own_status(self):
        # Its exit leaves a zombie `kill -0` would still answer; the wait
        # reads its state instead, and the gate refuses the builder's status.
        status, _ = self._window_wait("time.sleep(0.2)")
        self.assertEqual(status, "")

    def test_a_parcel_cell_is_a_strict_parse_over_its_builders_cache(self):
        memory = f"--memory {memory_model.stated_allowance(shapes.GZPASS_BUDGET)}"
        share = f"--checkpoint-budget {shapes.ZRSS_BINDING_SHARE}"
        for family, counts in (
            (shapes.ZRSS_PARCEL, shapes.ZRSS_PARCEL_JOBS),
            (shapes.ZRSS_SHARE, shapes.ZRSS_PARCEL_JOBS),
            (shapes.ZRSS_LONG, shapes.ZRSS_LONG_JOBS),
        ):
            for jobs in counts:
                with self.subTest(command=f"{family}{jobs}"):
                    built, timed = shapes.split_builder(shapes._script(f"{family}{jobs}"))
                    self.assertNotIn(shapes.BUILDER_END, built)
                    self.assertIn(f"--jobs {shapes.SWEEP_JOBS} {memory} ", built)
                    self.assertNotIn("peak-rss", built)
                    self.assertNotIn(shapes.STRICT_FLAG, built)
                    self.assertIn("/peak-rss /pgdt parse", timed)
                    self.assertIn(f"--jobs {jobs} {memory} ", timed)
                    self.assertIn(shapes.STRICT_FLAG, timed)
                    # The builder places its cache within the share, and the
                    # strict parse states it too; the default's states none.
                    self.assertEqual(share in built, family == shapes.ZRSS_SHARE)
                    self.assertEqual(share in timed, family == shapes.ZRSS_SHARE)
                    # The two families differ by the share alone.
                    if family == shapes.ZRSS_SHARE:
                        self.assertEqual(
                            shapes._script(f"{family}{jobs}").replace(f" {share}", ""),
                            shapes._script(f"{shapes.ZRSS_PARCEL}{jobs}"),
                        )
            for command in (f"{family}2", family, f"{family}all"):
                with self.subTest(command=command), self.assertRaises(ValueError):
                    shapes._script(command)

    def test_the_counts_straddle_the_pools_depth(self):
        jobs = shapes.ZRSS_PARCEL_JOBS
        self.assertEqual(jobs, shapes.GZIP_RSS_JOBS)
        self.assertLessEqual(jobs[1], memory_model.LIBRARY_POOL_DEPTH)
        self.assertGreater(jobs[-1], memory_model.LIBRARY_POOL_DEPTH)
        self.assertEqual(shapes.ZRSS_LONG_JOBS, (1, 3))

    # -- the charge -------------------------------------------------------------

    def test_the_mirrored_constants_are_the_librarys_own(self):
        # Hand-copied on `QUERY_SUBSTREAM_CAP`'s argument, so checked here: a
        # term that moved in the library and not here bills a cell wrongly,
        # which the run's own stated bill then refuses at the sitting.
        repo = config.REPO
        zstd_seek = repo / "crates/pgdt-zstd-seek/src"
        frame = (zstd_seek / "frame.rs").read_text()
        for line in (
            "pub(crate) const BLOCK_SIZE_MAX: u64 = 128 * 1024;",
            "pub(crate) const CONTEXT_BYTES: u64 = 256 * 1024;",
            "const BLOCK_HELD: u64 = BLOCK_SIZE_MAX + HEADER_LEN as u64;",
            "const LIBZSTD_PAST_WINDOW: u64 = 2 * BLOCK_SIZE_MAX + 2 * 32;",
            "pub const WINDOWS_A_PALLET: u64 = 12;",
            "        .saturating_mul(3)\n"
            "        .saturating_add(3 * BLOCK_HELD)\n"
            "        .saturating_add(LIBZSTD_PAST_WINDOW)\n"
            "        .saturating_add(2 * ENTROPY_MAX as u64)\n"
            "        .saturating_add(CONTEXT_BYTES)",
            "    window.saturating_add(ENTROPY_MAX as u64)",
        ):
            self.assertIn(line, frame)
        self.assertIn("pub(crate) const HEADER_LEN: usize = 3;", (zstd_seek / "block.rs").read_text())
        self.assertIn(
            "pub(crate) const ENTROPY_MAX: usize = 12 + 1 + 128 + 3 * (2 + 255);",
            (zstd_seek / "carried.rs").read_text(),
        )
        compressed = repo / "crates/pgdt-io/src/source/compressed"
        zstd = (compressed / "zstd.rs").read_text()
        self.assertIn(
            "pgdt_zstd_seek::decoder_bytes(window) + pgdt_zstd_seek::window_bytes(window)", zstd
        )
        self.assertIn("self.lending_footprint() + self.input_chunk()", zstd)
        zstd_pass = (compressed / "zstd/first_pass/codec.rs").read_text()
        self.assertIn(
            "pgdt_zstd_seek::decoder_bytes(window) + pgdt_zstd_seek::window_bytes(window) + INPUT_CHUNK",
            zstd_pass,
        )
        self.assertIn("pass_bytes: 2 * decode + SKIP_SCRATCH as u64,", (compressed / "zstd/first_pass.rs").read_text())
        lz4_seek = (repo / "crates/pgdt-lz4-seek/src/frame.rs").read_text()
        for line in (
            "pub const LEGACY_BLOCK: u32 = 8 << 20;",
            "pub(crate) const LEGACY_BOUND: u32 = LEGACY_BLOCK + LEGACY_BLOCK / 255 + 16;",
            "pub const WINDOW_SIZE: usize = 64 * 1024;",
            "self.stored_max() as usize + 4\n",
            "self.gathered_max() as u64 + u64::from(self.block_max) + WINDOW_SIZE as u64",
            "LEGACY_BOUND as u64 + 4 + LEGACY_BLOCK as u64 + WINDOW_SIZE as u64;",
        ):
            self.assertIn(line, lz4_seek)
        lz4 = (compressed / "lz4.rs").read_text()
        self.assertIn("largest.decoder_bytes() + pgdt_lz4_seek::WINDOW_SIZE as u64", lz4)
        self.assertIn("self.lending_footprint() + self.input_chunk()", lz4)
        lz4_first = (compressed / "lz4/first_pass.rs").read_text()
        self.assertIn(
            "pgdt_lz4_seek::DECODER_BYTES_MAX + 2 * pgdt_lz4_seek::WINDOW_SIZE as u64 + INPUT_CHUNK;",
            lz4_first,
        )
        self.assertIn("const PASS_BYTES: u64 = 2 * DECODE_BYTES + SKIP_SCRATCH as u64;", lz4_first)
        self.assertIn(
            f"pub(crate) const SKIP_SCRATCH: usize = {frame_charge.FRAME_SKIP_SCRATCH >> 10} * 1024;",
            (compressed / "first_pass/pass.rs").read_text(),
        )
        self.assertIn(
            f"max_source_span: Some({frame_charge.QUERY_SOURCE_SPAN >> 20} << 20),",
            (repo / "crates/pgdt-query/src/options.rs").read_text(),
        )
        worker_memory = (repo / "crates/pgdt-io/src/parallelism/worker_memory.rs").read_text()
        self.assertIn(f"const PARCELS_AHEAD: usize = {frame_charge.PARCELS_AHEAD};", worker_memory)
        overrun = frame_charge.FIRST_PASS_PARCEL_SLOT - gzip_charge.LIBRARY_GZIP_SPACING
        filing = (compressed / "first_pass/filing.rs").read_text()
        self.assertIn(f"const OVERRUN: u64 = {overrun >> 20} << 20;", filing)
        self.assertEqual(frame_charge.FRAME_SKIP_SCRATCH, gzip_charge.GZIP_SKIP_SCRATCH)

    def test_the_headers_state_the_windows_and_blocks_the_spec_names(self):
        self.assertEqual(frame_charge.zstd_header_window(generate_frame_input.HEADERS["zstd"]), 2 << 20)
        self.assertEqual(frame_charge.zstd_header_window(generate_frame_input.HEADERS["zstd-long"]), 128 << 20)
        self.assertEqual(frame_charge.lz4_header_block_max(generate_frame_input.HEADERS["lz4"]), 64 << 10)
        self.assertEqual(frame_charge.lz4_header_block_max(generate_frame_input.HEADERS["lz4-cli"]), 4 << 20)
        # Every frame's parcels are D113's; a default-level frame's pallets too,
        # and a `long` one's twelve of its windows, 1.5 GiB.
        for frame in ("zstd", "zstd-long", "lz4", "lz4-cli"):
            self.assertEqual(frame_charge.frame_terms(frame).parcel, gzip_charge.LIBRARY_GZIP_SPACING)
        self.assertEqual(frame_charge.frame_terms("zstd").pallet, gzip_charge.LIBRARY_GZIP_SPACING)
        self.assertEqual(frame_charge.frame_terms("zstd-long").pallet, 1536 << 20)
        with self.assertRaises(ValueError):
            frame_charge.zstd_header_window(generate_frame_input.HEADERS["lz4"])
        with self.assertRaises(ValueError):
            frame_charge.frame_terms("gzip")

    def test_the_charges_are_the_bills_a_run_stated(self):
        self.assertTrue(self.STATED_BILLS)
        solved: dict[str, dict[int, float]] = {}
        for (name, kind, jobs), stated in self.STATED_BILLS.items():
            terms = frame_charge.frame_terms(zstd_resident.frame_of(name))
            with self.subTest(input=name, kind=kind, jobs=jobs):
                if kind in ("pass", "resumed", "settle", "data"):
                    billed = frame_charge.frame_first_pass_charge(jobs, terms.pass_bytes, kind == "data")
                    self.assertEqual(billed, stated)
                elif kind == "cold":
                    self.assertEqual(frame_charge.frame_cold_query_charge(terms.pass_bytes), stated)
                else:
                    solved.setdefault(name, {})[jobs] = frame_charge.solved_parcel(stated, jobs, terms.pallet_decode)
        for name, by_jobs in solved.items():
            with self.subTest(input=name):
                spacing = frame_charge.frame_terms(zstd_resident.frame_of(name)).parcel
                self.assertIsNone(frame_charge.parcel_problem(by_jobs, spacing, zstd_resident.codec_of(name)))
                self.assertEqual(set(by_jobs.values()), {spacing})

    def test_a_long_count_the_allowance_lowers_is_refused(self):
        # `--jobs 4` over the `long` trial file resolved three readers: the
        # CLI's line names the stated count beside three readers' bill, and
        # the leader says it ran three (`runs/p18.7.4-probe/trial-long.txt`).
        # A `--jobs 3` lowered to two reads the same way, and either half
        # refuses it.
        spec = runspec.RunSpec(
            "pgdt", zstd_resident.LONG_INPUT, f"{shapes.ZRSS_LONG}3", zstd_resident.REGIME, "long, 3j"
        )
        terms = frame_charge.frame_terms("zstd-long")
        two = frame_charge.frame_parcel_charge(terms.parcel, terms.pallet_decode, 2)
        lowered = {"cli_resolved_jobs": "3", "cli_resolved_budget": str(two), "checked_blocks": "1"}
        problems = zstd_resident.cell_problems([spec], {spec: lowered})
        self.assertTrue(any("`control_zst_long`'s parcel path" in p for p in problems), problems)
        problems = zstd_resident.cell_problems(
            [spec],
            {spec: {**lowered, "arranged_jobs": "2", "arranged_asked": "3"}},
        )
        self.assertTrue(any("the pool it was billed went unheld" in p for p in problems), problems)
        # Its own bill at three passes.
        good = {**lowered, "cli_resolved_budget": str(self.STATED_BILLS[("control_zst_long", "parcel", 3)])}
        self.assertEqual(zstd_resident.cell_problems([spec], {spec: good}), [])

    def test_a_drifted_decode_term_solves_to_different_parcels(self):
        terms = frame_charge.frame_terms("zstd")
        parcel = terms.parcel + 3 * frame_charge.ZSTD_BLOCK_SIZE_MAX
        bills = {j: frame_charge.frame_parcel_charge(parcel, terms.pallet_decode, j) for j in (1, 4, 24)}
        right = {j: frame_charge.solved_parcel(b, j, terms.pallet_decode) for j, b in bills.items()}
        self.assertEqual(set(right.values()), {parcel})
        self.assertIsNone(frame_charge.parcel_problem(right, terms.parcel, "zstd"))
        for drift in (1, 64 << 10, -(1 << 20)):
            with self.subTest(drift=drift):
                wrong = {j: frame_charge.solved_parcel(b, j, terms.pallet_decode + drift) for j, b in bills.items()}
                self.assertIn("not the library's", frame_charge.parcel_problem(wrong, terms.parcel, "zstd"))
        # A parcel short of the spacing, or far past it, is no parcel start's.
        for off in (terms.parcel - 1, terms.parcel + frame_charge.PARCEL_PAST_SPACING["zstd"] + 1):
            with self.subTest(parcel=off):
                self.assertIn("outside", frame_charge.parcel_problem({1: float(off)}, terms.parcel, "zstd"))

    # -- the refusals -------------------------------------------------------------

    def _good(self) -> dict[runspec.RunSpec, dict[str, str]]:
        return {spec: dict(stand_ins.zstd_resident(spec, b"\0" * 8).reported) for spec in zstd_resident.zstd_rss_specs()}

    def test_the_stand_ins_reports_pass_every_check(self):
        specs = zstd_resident.zstd_rss_specs()
        self.assertEqual(zstd_resident.cell_problems(specs, self._good()), [])
        cold = stand_ins.zstd_resident(zstd_resident.cold_instrument_spec(), b"\0" * 8).instrument
        # At the register's default size, as a dry run's nominal `control`.
        crossings = zstd_resident.cold_crossings(3 * config.GIB)
        self.assertIsNone(zstd_resident.cold_count_problem([cold], crossings))
        resumed = stand_ins.zstd_resident(zstd_resident.resumed_instrument_spec(), b"\0" * 8).instrument
        self.assertIsNone(zstd_resident.resumed_count_problem([resumed]))

    def test_each_fault_a_run_can_report_refuses_its_leg(self):
        specs = zstd_resident.zstd_rss_specs()
        first = next(s for s in specs if s.command == shapes.ZRSS_PASS)
        resumed = next(s for s in specs if s.command == shapes.ZRSS_RESUMED)
        parcel = next(s for s in specs if s.command.startswith(shapes.ZRSS_PARCEL))
        gathering = next(s for s in specs if s.command.startswith(shapes.ZRSS_DATA))
        cold = zstd_resident.cold_spec()
        share = next(s for s in specs if s.command.startswith(shapes.ZRSS_SHARE))
        long_terms = frame_charge.frame_terms("zstd-long")
        through_index = frame_charge.frame_parcel_charge(long_terms.parcel, long_terms.pallet_decode, 1)
        for spec, change, words in (
            (first, {"first_pass_checkpoint": "2"}, "resumed a pass at checkpoint 2"),
            (resumed, {"first_pass_checkpoint": None}, "resumed no first pass"),
            (resumed, {"first_pass_checkpoint": "0"}, "resumed at checkpoint 0, where its 2 builders"),
            (resumed, {"first_pass_checkpoint": "1"}, "resumed at checkpoint 1, where its 2 builders"),
            (resumed, {"resolved_budget": "1"}, "the mirror is not the library's charge"),
            (first, {"resolved_jobs": "2"}, "resolved 2 worker(s)"),
            (first, {"resolved_budget": "1"}, "the mirror is not the library's charge"),
            (first, {"first_pass_workers": None}, "opened no serial first pass"),
            (gathering, {"first_pass_checkpoint": "2"}, "resumed a pass at checkpoint 2"),
            (gathering, {"resolved_jobs": "1"}, "resolved 1 worker(s) where the row states 4"),
            (gathering, {"resolved_budget": "1"}, "the mirror is not the library's charge"),
            (parcel, {"cli_resolved_jobs": "3"}, "resolved 3 reader(s)"),
            (parcel, {"first_pass_workers": "1"}, "opened a first pass"),
            (parcel, {"checked_blocks": None}, "checked no block"),
            (parcel, {"arranged_jobs": "2", "arranged_asked": "1"}, "the pool it was billed went unheld"),
            (parcel, {"cli_resolved_budget": None}, "stated no budget"),
            (parcel, {"cli_resolved_budget": "1"}, "not the library's"),
            (share, {"cli_resolved_budget": "1"}, "what a reader holds moved with the share"),
            (share, {"cli_resolved_budget": None}, "the run billed nothing"),
            (cold, {"resolved_budget": "1"}, "the settle billed 1 byte(s)"),
            (cold, {"first_pass_workers": None}, "opened no serial first pass"),
            (cold, {"first_pass_checkpoint": "1"}, "opened no serial first pass from the frame's start"),
            # A pass completed inside the settle: the replay is the parcel path.
            (cold, {"cli_resolved_budget": str(through_index)}, "read no table behind the frontier"),
            (cold, {"cli_resolved_jobs": "2"}, "at 2 reader(s)"),
        ):
            with self.subTest(spec=spec.label, change=change):
                reported = self._good()
                for key, value in change.items():
                    if value is None:
                        reported[spec].pop(key, None)
                    else:
                        reported[spec][key] = value
                problems = zstd_resident.cell_problems(specs, reported)
                self.assertTrue(any(words in p for p in problems), problems)

    def test_a_bill_names_the_pool_its_parcel_solves_to(self):
        for spec, report in self._good().items():
            with self.subTest(spec=spec.label):
                billed, pool = zstd_resident.leg_bill(spec, report)
                if zstd_resident.is_first_pass(spec):
                    self.assertEqual(pool, 0)
                    self.assertEqual(billed, int(report["resolved_budget"]))
                elif spec.command == shapes.ZRSS_COLD:
                    self.assertEqual(pool, 0)
                    self.assertEqual(billed, int(report["cli_resolved_budget"]))
                else:
                    spacing = frame_charge.frame_terms(zstd_resident.frame_of(spec.input)).parcel
                    self.assertEqual(billed, int(report["cli_resolved_budget"]))
                    self.assertEqual(pool, memory_model.pool_bytes(spacing, zstd_resident.jobs_of(spec)))

    # -- the CLI's line ------------------------------------------------------------

    def test_a_strict_parse_states_its_arrangement_on_the_clis_line(self):
        log = (
            "2026-12-10T21:00:00Z  INFO resolved the arrangement jobs=4 (stated) "
            "memory_bytes=221785060 (stated: --memory allows 4697620480 resident byte(s)) "
            "statistics_bytes=1\n"
            "2026-12-10T21:00:00Z  INFO check of blocks no strict parse checked started blocks=1\n"
        )
        self.assertEqual(
            parsing.parse_cli_resolution(log),
            {"cli_resolved_jobs": "4", "cli_resolved_budget": "221785060"},
        )
        self.assertEqual(parsing.parse_resolution(log), {})
        self.assertEqual(parsing.parse_cli_resolution("real 0m1.000s\n"), {})

    def test_a_resumed_pass_names_its_checkpoint_on_its_started_line(self):
        # `runs/p18.7.5-probe/trial.txt`'s timed run.
        log = (
            "2026-12-10T22:25:08.174627218Z  INFO first pass started, resuming from a saved "
            "checkpoint and decoding serially while it builds the index source=/dump.sql "
            "codec=zstd checkpoint=1 plaintext=1610612736\n"
        )
        self.assertEqual(
            parsing.parse_first_pass(log), {"first_pass_workers": "1", "first_pass_checkpoint": "1"}
        )
        fresh = log.replace("resuming from a saved checkpoint and ", "").replace(
            " checkpoint=1 plaintext=1610612736", ""
        )
        self.assertEqual(parsing.parse_first_pass(fresh), {"first_pass_workers": "1"})

    def test_the_line_it_reads_still_carries_that_pair_in_that_order(self):
        src = (config.REPO / "crates/pgdt/src/parallel.rs").read_text()
        event = src[: src.index('"resolved the arrangement"')]
        event = event[event.rindex("tracing::info!(") :]
        self.assertLess(event.index("%jobs"), event.index("%memory_bytes"))


if __name__ == "__main__":
    unittest.main()
