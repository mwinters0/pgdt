"""Tests of `measurement.figures.parallel`."""

from __future__ import annotations

import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import inputs
from measurement import machine_state
from measurement import memory_model
from measurement import parsing
from measurement import replay
from measurement import shapes
from measurement import staging
from measurement import timing
from measurement.figures import parallel
from measurement.figures import register
from measurement.figures import stand_ins
from measurement.figures import throughput
from measurement.test_support import margin_ceiling
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class ParallelFigures(unittest.TestCase):
    """The two `parallel-*` figures: the first in the register whose axis is
    `pgdt`'s own `--jobs`.

    Every assertion here is a way to get a plausible table of the wrong thing,
    which is the family this module already covers for the allocator legs.
    Three of them matter most, and each fails silently
    without a test. A **clamped row** — a stated count the library quietly
    reduces because the budget cannot hold that many partitions — is a lower
    count wearing a higher label, and the resulting table is monotone and wrong.
    A **shape drifting off `SWEEP_JOBS`** puts a second worker count in the
    register with nothing saying so, which is the defect the worker-count
    apparatus rule closed one level up. And a **leg whose rate is per compressed byte** reads five times too
    slow under a heading that looks like the plain leg's.
    """

    def test_both_figures_are_taken_and_no_longer_untaken(self):
        # Both are in `FIGURES`, where the doc-side checks apply.
        untaken = [f.id for f in register.UNTAKEN]
        self.assertNotIn("parallel-scan-throughput", untaken)
        self.assertNotIn("parallel-peak-rss", untaken)
        taken = [f.id for f in register.FIGURES]
        self.assertIn("parallel-scan-throughput", taken)
        self.assertIn("parallel-peak-rss", taken)

    def test_every_registered_job_count_has_a_shape_in_every_family(self):
        # The provider family's count is its `target_partitions`; the `--jobs`
        # it states is its untimed builder's.
        for family in shapes.JOBS_AXIS:
            for jobs in shapes.PARALLEL_JOBS:
                with self.subTest(family=family, jobs=jobs):
                    script = shapes._script(f"{family}{jobs}")
                    if family.startswith(shapes.PARALLEL_SCAN):
                        self.assertEqual(shapes._dfcli_partitions(script), {str(jobs)})
                    else:
                        self.assertIn(f"--jobs {jobs} ", script)
                    self.assertEqual(script.count("time "), 1)

    def test_a_job_count_the_figures_do_not_carry_is_an_error(self):
        # The shape is parsed rather than matched, so an unregistered count has
        # to be refused explicitly or it would run at whatever was typed and be
        # read as a row of the table.
        for command in ("parse-jobs-3", "parse-jobs-", "parse-jobs-all",
                        "dfcli-query-typed-jobs-7", "parse-rss-jobs-x"):
            with self.subTest(command=command):
                with self.assertRaises(ValueError):
                    shapes._script(command)

    def test_a_family_declared_but_not_built_is_an_error(self):
        # `JOBS_AXIS` is what `_script` dispatches on and what `command_shapes`
        # enumerates, so a prefix added to it with no branch behind it would
        # otherwise produce a shape the reconciliation counts and the builder
        # cannot make.
        with unittest.mock.patch.object(
            shapes, "JOBS_AXIS", (*shapes.JOBS_AXIS, "query-strings-jobs-")
        ):
            with self.assertRaises(ValueError):
                shapes._script("query-strings-jobs-4")

    def test_every_row_states_the_same_budget(self):
        # The axis is the worker count; a budget that moved with it would make
        # each row a different apparatus and the ratios a comparison of two
        # variables.
        # A provider leg states it as the setting `pgdt --memory` is the flag
        # for, ahead of its query in the same process.
        allowance = memory_model.stated_allowance(shapes.PARALLEL_BUDGET)
        for family in shapes.JOBS_AXIS:
            for jobs in shapes.PARALLEL_JOBS:
                with self.subTest(family=family, jobs=jobs):
                    stated = (
                        f"'SET pgdump.memory = {allowance}'"
                        if family.startswith(shapes.PARALLEL_SCAN)
                        else f"--memory {allowance}"
                    )
                    self.assertIn(stated, shapes._script(f"{family}{jobs}"))

    def test_the_budget_admits_the_widest_row_on_the_coarser_leg(self):
        # A parcel-decoding source charges each reader its parcel, the chunk
        # buffer and the decoder's own retention, and the readers together the
        # parcel pool's retention list — `WorkerMemory::at`, which
        # `worker_count` solves the stated bytes against. A budget below that
        # at the widest row clamps the top rows silently, which 1 GiB would.
        parcel = 24 * config.MIB
        # `pgdt_xz_seek::Reader::decode_footprint` on this shape: an 8 MiB LZMA2
        # dictionary, the 1 MiB input chunk, and `liblzma`'s 34,592 B of state.
        decoder = 8 * config.MIB + throughput.CHUNK_DEFAULT + 34_592
        jobs = shapes.PARALLEL_JOBS[-1]
        want = jobs * (parcel + throughput.CHUNK_DEFAULT + decoder) + (
            max(memory_model.LIBRARY_POOL_DEPTH, jobs) - 1
        ) * parcel
        self.assertGreaterEqual(shapes.PARALLEL_BUDGET, want)
        self.assertLess(1 << 30, want, "1 GiB would clamp the widest row")

    def test_the_container_is_the_budget_plus_a_fixed_headroom(self):
        # `container > budget` holds against a literal `3g` whatever the budget
        # does: raising the budget 1 GiB -> 2 GiB under it halved the headroom
        # and still passed. Parcel-pool retention is a function of the budget,
        # so the widest `control_xz128` row went from 2110 MiB to 3067 MiB
        # against a 3072 MiB limit. Pin the rule, not the inequality.
        self.assertTrue(shapes.PARALLEL_MEMORY.endswith("g"))
        self.assertEqual(
            int(shapes.PARALLEL_MEMORY[:-1]) * config.GIB,
            shapes.PARALLEL_BUDGET + shapes.PARALLEL_HEADROOM,
        )
        self.assertNotEqual(shapes.PARALLEL_MEMORY, config.Config().memory)

    def test_the_headroom_clears_the_widest_measured_row(self):
        # The reading that forced the rule: `control_xz128` at `--jobs 24` and a
        # 2 GiB budget peaked at 3067 MiB, of which 2 GiB is the budget itself.
        # A headroom below what the unbudgeted terms actually cost buys an OOM
        # an hour into a sweep rather than a reading.
        measured_above_budget = 3067 * config.MIB - (2 << 30)
        self.assertGreater(shapes.PARALLEL_HEADROOM, measured_above_budget)

    def test_both_figures_declare_that_departure(self):
        for fid in ("parallel-scan-throughput", "parallel-peak-rss"):
            with self.subTest(figure=fid):
                self.assertEqual(
                    register.SELECTABLE_BY_ID[fid].memory, shapes.PARALLEL_MEMORY
                )

    def test_the_baseline_row_is_one_job(self):
        # `--jobs 1` is `Parallelism::Serial` — the serial code path this
        # project ships, which is what a speedup is a speedup over.
        self.assertEqual(shapes.PARALLEL_BASELINE, 1)
        self.assertEqual(shapes.PARALLEL_JOBS[0], shapes.PARALLEL_BASELINE)

    def test_the_range_runs_past_the_plain_path_ceiling(self):
        # Four is `POOL_DEPTH`, the plain chunk pool's floor and the count the
        # parallel paths are tuned against; a table stopping there would leave
        # a reader to infer the scan stopped scaling.
        self.assertGreater(shapes.PARALLEL_JOBS[-1], 4)
        self.assertIn(4, shapes.PARALLEL_JOBS)

    def test_the_counts_match_the_decode_figures(self):
        # `xz-decode-scaling` is the floor these are read against: it says what
        # the decoder alone does with N workers, and a row with no counterpart
        # there is a comparison nobody can make.
        self.assertEqual(shapes.PARALLEL_JOBS, shapes.DECODE_WORKERS)

    def test_a_compressed_legs_rate_is_per_plaintext_byte(self):
        # `control_xz` is a compression of `control`, so the plaintext volume is
        # a registered input's own size. Dividing by the compressed size would
        # state a rate five times too low under a heading that reads like the
        # plain leg's.
        for inp, _, _ in parallel.PARALLEL_LEGS:
            with self.subTest(input=inp):
                plaintext = parallel.PARALLEL_PLAINTEXT[inp]
                self.assertIn(plaintext, inputs.INPUTS)
                self.assertEqual(inputs.INPUTS[plaintext].suffix, ".sql")
        self.assertEqual(parallel.PARALLEL_PLAINTEXT["control_xz"], "control")

    def test_a_compressed_leg_derives_from_the_plaintext_it_is_divided_by(self):
        # Not merely "some plain input of the same nominal size": the two must
        # be the same bytes, or the rate is per a volume the run never decoded.
        for inp, _, _ in parallel.PARALLEL_LEGS:
            spec = inputs.INPUTS[inp]
            if spec.suffix == ".xz":
                with self.subTest(input=inp):
                    self.assertEqual(spec.derives_from, parallel.PARALLEL_PLAINTEXT[inp])

    def test_both_axes_are_crossed_in_the_throughput_legs(self):
        # Plain against `.xz` is whether a decoder is in front of the scan;
        # `parse` against a typed `query` is discovery against extraction. The
        # phase's rule is one line over those two, and a table missing a column
        # would confirm whichever half it kept.
        self.assertEqual(
            sorted({(inp, cmd) for inp, cmd, _ in parallel.PARALLEL_LEGS}),
            sorted(
                (inp, cmd)
                for inp in ("control", "control_xz")
                for cmd in ("parse", shapes.PARALLEL_SCAN)
            ),
        )

    def test_the_rss_legs_differ_only_in_block_size(self):
        # The figure's whole content is that a compressed reader's per-worker
        # footprint is one decoded block, so a second variable between the legs
        # would make the two columns incomparable.
        legs = [inputs.INPUTS[leg] for leg, _ in parallel.PARALLEL_RSS_LEGS]
        self.assertEqual({s.derives_from for s in legs}, {"control"})
        self.assertEqual({s.generator for s in legs}, {"generate_xz_input.py"})
        sizes = {
            s.args[s.args.index("--block-size") + 1] if "--block-size" in s.args else "24MiB"
            for s in legs
        }
        self.assertEqual(sizes, {"24MiB", "128MiB"})

    def test_the_second_block_size_is_one_the_generator_admits(self):
        # The generator refuses a size no figure asks for, so a typo here is an
        # error rather than a valid `.xz` whose table row describes a shape
        # nobody registered.
        import generate_xz_input

        spec = inputs.INPUTS["control_xz128"]
        self.assertIn(
            spec.args[spec.args.index("--block-size") + 1], generate_xz_input.BLOCK_SIZES
        )

    def test_the_compressed_inputs_have_their_own_nominal_size(self):
        cfg = config.Config()
        for leg, _ in parallel.PARALLEL_RSS_LEGS:
            with self.subTest(leg=leg):
                self.assertLess(staging.nominal_size(cfg, leg), cfg.size_gib * config.GIB)

    def test_both_figures_read_the_parallel_gate(self):
        # `warm-parallel` gates on steal alone: a reading that occupies every
        # hardware thread is busy by construction, so `warm`'s row would discard
        # every rep of both these figures. The throughput figure's cold legs
        # read a device each, every one of which gates the same way.
        stages = {
            "parallel-scan-throughput": [
                "cold-hdd-parallel", "cold-nvme-parallel", "cold-parallel", "warm-parallel"
            ],
            "parallel-peak-rss": ["warm-parallel"],
        }
        for fid, want in stages.items():
            with self.subTest(figure=fid):
                self.assertEqual(sorted(register.SELECTABLE_BY_ID[fid].stage.split("+")), want)
                for regime in want:
                    self.assertEqual(machine_state.CONTENTION_LIMITS[regime], {"cpu_steal_pct": 2.0})

    def test_the_declared_paths_carry_the_leader_and_the_decoder(self):
        # These are the two mechanisms `--jobs` newly reaches; a figure about
        # them that declared neither would read green across the work that moves
        # it most.
        for fid in ("parallel-scan-throughput", "parallel-peak-rss"):
            with self.subTest(figure=fid):
                depends = register.SELECTABLE_BY_ID[fid].depends
                self.assertIn("crates/pgdt-mapping/src/interior.rs", depends)
                self.assertIn("crates/pgdt-xz-seek/src/", depends)
                self.assertIn("crates/pgdt-io/src/source/compressed/xz.rs", depends)

    def test_a_stage_selection_does_not_reach_them(self):
        for fid in ("parallel-scan-throughput", "parallel-peak-rss"):
            with self.subTest(figure=fid):
                self.assertNotIn(
                    "warm", register.SELECTABLE_BY_ID[fid].stage.split("+")
                )


class SubstreamAnnotation(unittest.TestCase):
    """The sub-stream count belongs to the two provider legs and no other.

    It is stated per cell rather than footnoted once, so a cell that carries it
    is making a claim about *that* leg. The count was once hand-applied to a
    pasted table and landed one column left of the leg it described — on
    `.xz`, `parse`, which plans no sub-streams at all — which is why the
    mapping is asserted here rather than read off the table by eye.
    """

    def test_only_provider_legs_are_annotated(self):
        scan = shapes.PARALLEL_SCAN
        annotated = {
            (inp, family) for inp, family, _ in parallel.PARALLEL_LEGS if family == scan
        }
        self.assertEqual(annotated, {("control", scan), ("control_xz", scan)})
        for inp, family, label in parallel.PARALLEL_LEGS:
            if family != scan:
                self.assertNotIn(
                    "provider", label, f"{label} is not a provider leg but reads like one"
                )

    def test_a_cap_belongs_to_a_provider_leg(self):
        # A cap for a leg nothing annotates is dead weight that reads as a
        # claim about the table. The dict may legitimately be empty — no leg's
        # count falls inside the axis at the budget stated today — so what is
        # asserted is the membership, not that anything is in it.
        typed = {
            inp for inp, family, _ in parallel.PARALLEL_LEGS if family == shapes.PARALLEL_SCAN
        }
        self.assertLessEqual(set(parallel.QUERY_SUBSTREAM_CAP), typed)

    def test_an_empty_cap_says_so_in_the_prose(self):
        # The paragraph is emitted from the dict, so the two cannot disagree:
        # empty means the note says neither leg is clamped, and an entry means
        # it names the count. The dict is empty at today's carving, so the
        # clamped branch is reached by patching one in.
        with unittest.mock.patch.object(parallel, "QUERY_SUBSTREAM_CAP", {}):
            empty = parallel._substream_note()
        self.assertIn("neither provider leg reaches it", empty)
        self.assertNotIn("state the count they actually", empty)
        with unittest.mock.patch.object(parallel, "QUERY_SUBSTREAM_CAP", {"control": 14}):
            clamped = parallel._substream_note()
        self.assertIn("`14` on plain", clamped)
        self.assertNotIn("neither provider leg reaches it", clamped)

    def test_a_cap_is_never_above_the_largest_job_count(self):
        # A cap at or above the largest `--jobs` would annotate every row with
        # its own label and say nothing — which is why a leg the budget never
        # clamps inside the axis carries no entry at all rather than a number
        # past the top of it.
        for inp, cap in parallel.QUERY_SUBSTREAM_CAP.items():
            self.assertLess(cap, shapes.PARALLEL_JOBS[-1], inp)

    def test_no_leg_carries_a_cap_at_this_budget(self):
        # `plan_partitions` charges the held batch's span only where the source
        # retains by the read chunk, and a parcel-decoding `CompressedFileSource` retains by
        # the partition — so the `.xz` leg is charged what one reader holds,
        # `34.03 MiB`, plus a 24 MiB parcel of the pool's retention list for each
        # reader past the first, and affords twenty-four against the margin ceiling
        # less the allocator's retention, the top of the axis. The plain leg recommends a 1 MiB chunk a
        # reader (`D8`), its count fitted to the stated allowance's cap and
        # margin (`D83`), spent on readers first and on
        # the span with what is left (`D84`), which clears the 1 MiB floor at
        # every count up to thirty-two. The table's own paragraph is emitted
        # from this dict so it cannot disagree with it.
        chunk = throughput.CHUNK_DEFAULT
        top = shapes.PARALLEL_JOBS[-1]
        self.assertGreaterEqual((memory_model.LIBRARY_DEFAULT_BUDGET - top * chunk) // top, chunk)
        self.assertEqual(parallel.QUERY_SUBSTREAM_CAP, {})


class ParallelScanThroughputColdNvme(unittest.TestCase):
    """`parallel-scan-throughput`'s cold-NVMe provider leg: the plain typed
    provider scan again, every rep cold off the NVMe, over a cache built in a
    container of its own.

    What every check here is against is a reading of the wrong thing that
    still looks like a cold one: a builder in the timed container reading the
    dump back into page cache after the drop, a cache an earlier sitting's
    binary left on the device, or a leg read off tmpfs under a cold heading."""

    FIGURE = "parallel-scan-throughput"
    PREFIX = f"{shapes.PARALLEL_SCAN_PREBUILT}-jobs-"

    def _cold(self):
        return [
            s
            for s in parallel._parallel_specs()
            if s.regime == "cold-nvme-parallel" and s.binary == "dfcli"
        ]

    def _session(self, tmp):
        logged = []
        cfg = config.Config(
            dry_run=True,
            cache_dir=Path(tmp) / "ssd",
            nvme_dir=Path(tmp) / "nvme",
            hdd_dir=Path(tmp) / "hdd",
            warm_dir=Path(tmp) / "shm",
            warm_budget=8,
        )
        session = timing.Session(cfg, staging.Stager(cfg, logged.append), logged.append)
        session.figure_id = self.FIGURE
        return session, logged

    def test_the_leg_is_the_plain_provider_scan_at_the_admitted_counts(self):
        specs = self._cold()
        self.assertEqual(
            [s.command for s in specs], [f"{self.PREFIX}{n}" for n in parallel.PARALLEL_COLD_JOBS]
        )
        self.assertEqual({(s.binary, s.input) for s in specs}, {("dfcli", "control")})
        self.assertEqual(
            parallel.PARALLEL_COLD_JOBS,
            shapes.PARALLEL_JOBS[: len(parallel.PARALLEL_COLD_JOBS)],
        )
        self.assertEqual(parallel.PARALLEL_COLD_JOBS[-1], 4)
        self.assertEqual(
            register.FIGURES_BY_ID[self.FIGURE].nvme_inputs, ("control", "insert_run")
        )

    def test_the_regime_drops_the_page_cache_and_reads_the_nvme(self):
        self.assertEqual(
            machine_state.REGIMES["cold-nvme-parallel"], machine_state.Regime(area="nvme", drops_caches=True)
        )
        with tempfile.TemporaryDirectory() as tmp:
            session, _ = self._session(tmp)
            self.assertEqual(
                session.input_path("control", "cold-nvme-parallel").parent,
                session.cfg.nvme_dir,
            )

    def test_the_timed_container_runs_no_builder(self):
        # A `parse` after the drop reads the dump back into page cache before
        # the timer, so the query would read it warm.
        for jobs in parallel.PARALLEL_COLD_JOBS:
            with self.subTest(jobs=jobs):
                script = shapes._script(f"{self.PREFIX}{jobs}")
                warm = shapes._script(f"{shapes.PARALLEL_SCAN}-jobs-{jobs}")
                self.assertNotIn("/pgdt parse", script)
                self.assertEqual(script.count("time "), 1)
                self.assertTrue(script.startswith("time "))
                # The same timed query as the warm leg's, word for word.
                self.assertEqual(shapes.split_builder(warm)[1], script)

    def test_the_builder_is_the_warm_legs_but_for_where_it_writes(self):
        warm = shapes.split_builder(shapes._script(f"{shapes.PARALLEL_SCAN}-jobs-1"))[0] + " >/dev/null"
        prebuilt = register.FIGURES_BY_ID[self.FIGURE].prebuilt
        self.assertEqual(prebuilt.reads, (self.PREFIX, shapes.PARALLEL_SCAN_UNSTATED))
        built = prebuilt.builder.format(cache=f"{timing.PREBUILT_MOUNT}/dump.sql.pgdt")
        self.assertEqual(
            built.replace(f"{timing.PREBUILT_MOUNT}/dump.sql.pgdt", "/dump.sql.pgdt"),
            warm,
        )
        self.assertNotIn("time ", built)
        self.assertIn(f"--jobs {shapes.SWEEP_JOBS} ", built)
        self.assertIn(shapes.GATHER_STATISTICS, built)

    def test_a_cache_this_sitting_did_not_build_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            session, _ = self._session(tmp)
            with self.assertRaises(RuntimeError):
                session.time_run(self._cold()[0])

    def test_the_cache_is_built_once_and_mounted_read_only_beside_the_dump(self):
        with tempfile.TemporaryDirectory() as tmp:
            session, logged = self._session(tmp)
            session.prebuild(parallel._parallel_specs())
            dump = session.input_path("control", "cold-nvme-parallel")
            builds = [
                m for m in logged if "--cache /out/control.sql.pgdt" in m and f"{dump}:/dump.sql:ro" in m
            ]
            self.assertEqual(len(builds), 1, logged)
            self.assertNotIn("time ", builds[0])
            self.assertIn(f"{dump.parent}:/out ", builds[0])
            logged.clear()
            session.time_run(self._cold()[0])
            cache = dump.with_name(dump.name + ".pgdt")
            self.assertTrue(any(f"{cache}:/dump.sql.pgdt:ro" in m for m in logged), logged)
            self.assertTrue(any(m.endswith(" drop-caches") for m in logged), logged)

    def test_a_warm_leg_is_given_no_built_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            session, logged = self._session(tmp)
            session.prebuild(parallel._parallel_specs())
            warm = [s for s in parallel._parallel_specs() if s.binary == "dfcli"][0]
            logged.clear()
            session.time_run(warm)
            self.assertFalse(any(".pgdt:/dump.sql.pgdt" in m for m in logged), logged)

    def test_the_columns_stop_where_the_regime_test_does(self):
        body = render(parallel._parallel_specs())
        rows = axis_rows(body)
        cold = [label for _, _, label, _ in parallel.PARALLEL_COLD_LEGS]
        self.assertTrue(rows[0].rstrip().endswith(f"| {' | '.join(cold)} |"))
        for row in rows[2:]:
            cells = [c.strip() for c in row.strip("|").split("|")]
            jobs = int(cells[0].split()[0])
            for (inp, family, label, regime), cell in zip(
                parallel.PARALLEL_COLD_LEGS, cells[-len(cold):]
            ):
                with self.subTest(jobs=jobs, column=label):
                    if jobs in parallel.cold_jobs(inp, family, regime):
                        self.assertIn("MB/s", cell)
                    else:
                        self.assertEqual(cell, "—")

    def test_only_the_nvme_s_insert_column_reads_every_count(self):
        # Its warm column climbs past four, so its best stated row must be a
        # width the probe can reach; every other cold column stops at four.
        self.assertEqual(
            parallel.PARALLEL_COLD_EVERY_COUNT, (("insert_run", "parse", "cold-nvme-parallel"),)
        )
        for inp, family, label, regime in parallel.PARALLEL_COLD_LEGS:
            with self.subTest(column=label):
                every = (inp, family, regime) in parallel.PARALLEL_COLD_EVERY_COUNT
                self.assertEqual(
                    parallel.cold_jobs(inp, family, regime),
                    shapes.PARALLEL_JOBS if every else parallel.PARALLEL_COLD_JOBS,
                )
        self.assertIn('"`INSERT` run, `parse`, cold on the NVMe", read at every count', render(
            parallel._parallel_specs()
        ))


class ParallelScanThroughputColdHddProvider(unittest.TestCase):
    """`parallel-scan-throughput`'s plain typed provider scan cold on the HDD,
    `KD112`'s reading: its stated counts and the session's own
    `target_partitions`, beside the column's `dd` floor.

    What each check is against is a reading of the default that is not one:
    a row stating a count after all, one whose count the table states from
    the harness's guess rather than the session's answer, or one reading a
    cache built on another device or by nobody this sitting."""

    FIGURE = parallel.FIGURE
    REGIME = "cold-hdd-parallel"

    def _specs(self):
        return [
            s for s in parallel._parallel_specs() if s.regime == self.REGIME and s.binary == "dfcli"
        ]

    def _unstated(self):
        return next(s for s in self._specs() if s.command == shapes.PARALLEL_SCAN_UNSTATED)

    def test_it_reads_the_stated_counts_and_the_session_s_own(self):
        self.assertEqual(
            [s.command for s in self._specs()],
            [f"{shapes.PARALLEL_SCAN_PREBUILT}-jobs-{n}" for n in parallel.PARALLEL_COLD_JOBS]
            + [shapes.PARALLEL_SCAN_UNSTATED],
        )
        self.assertEqual({s.input for s in self._specs()}, {"control"})
        self.assertIsNone(self._unstated().env)

    def test_only_the_hdd_s_provider_column_has_an_unstated_row(self):
        self.assertEqual(parallel.PROVIDER_UNSTATED, (("control", self.REGIME),))
        self.assertEqual(
            [s.regime for s in parallel._parallel_specs() if s.command == shapes.PARALLEL_SCAN_UNSTATED],
            [self.REGIME],
        )

    def test_the_unstated_row_is_a_stated_row_less_its_count(self):
        # The timed query word for word but its environment, and the count
        # asked of the same session's `SHOW` after the timer.
        stated = shapes._script(f"{shapes.PARALLEL_SCAN_PREBUILT}-jobs-4")
        script = shapes._script(shapes.PARALLEL_SCAN_UNSTATED)
        self.assertEqual(
            script,
            f"{stated.replace(f'{shapes.DFCLI_PARTITIONS}=4 ', '')} && {shapes.TARGET_PARTITIONS_ANSWER}",
        )
        timed = script.partition(">/tmp/result.csv")[0]
        self.assertNotIn(shapes.DFCLI_PARTITIONS, script)
        self.assertNotIn("SHOW", timed)
        self.assertNotIn("/pgdt parse", script)
        self.assertIn(shapes.PARALLEL_SCAN_UNSTATED, shapes._UNSTATED_JOBS)
        self.assertIsNone(shapes.stated_threads(shapes.PARALLEL_SCAN_UNSTATED))

    def test_every_row_reads_a_cache_built_this_sitting_on_the_hdd(self):
        with tempfile.TemporaryDirectory() as tmp:
            session, logged = ParallelScanThroughputColdNvme()._session(tmp)
            dump = session.input_path("control", self.REGIME)
            self.assertEqual(dump.parent, Path(tmp) / "hdd")
            with self.assertRaises(RuntimeError):
                session.time_run(self._unstated())
            session.prebuild(parallel._parallel_specs())
            self.assertEqual(
                len([m for m in logged if "--cache /out/control.sql.pgdt" in m and f"{dump}:/dump.sql:ro" in m]),
                1,
                logged,
            )
            cache = dump.with_name(dump.name + ".pgdt")
            for spec in self._specs():
                with self.subTest(spec=spec.label):
                    logged.clear()
                    session.time_run(spec)
                    self.assertTrue(any(f"{cache}:/dump.sql.pgdt:ro" in m for m in logged), logged)
                    self.assertTrue(any(m.endswith(" drop-caches") for m in logged), logged)

    def test_a_row_that_did_not_say_its_count_is_refused(self):
        spec = self._unstated()
        key = spec.key(self.FIGURE)
        said = dict(stand_ins.parallel_scan(spec, bytes(8)).reported)
        self.assertEqual(parallel.provider_unstated_problems([spec], {key: said}), [])
        for count in (None, "", "0", "?"):
            with self.subTest(count=count):
                reported = {k: v for k, v in said.items() if k != "target_partitions"}
                if count is not None:
                    reported["target_partitions"] = count
                problems = parallel.provider_unstated_problems([spec], {key: reported})
                self.assertEqual(len(problems), 1, problems)
                self.assertIn(spec.label, problems[0])
        with self.assertRaises(RuntimeError) as caught:
            answer = {"result_rows": "1", "result_first": "814362", "result_digest": "ab"}
            render(parallel._parallel_specs(), reported={key: {**answer, "target_partitions": ""}})
        self.assertIn("unstated rows did not read the default", str(caught.exception))

    def test_its_cell_is_held_to_its_best_stated_row(self):
        spec = self._unstated()
        body = render(parallel._parallel_specs(), readings={spec.key(self.FIGURE): [2.0] * 5})
        header = [c.strip() for c in axis_rows(body)[0].strip("|").split("|")]
        cell = dict(zip(header, unstated_row(body)))["Plain, typed provider scan, cold on the HDD"]
        self.assertIn("**slower than 1p's range**, 2.00× its median", cell)
        self.assertIn("**The HDD's provider column has an `unstated` row too**", body)


class ParallelScanThroughputColdInsert(unittest.TestCase):
    """`parallel-scan-throughput`'s cold `INSERT` legs: a run's `parse` read
    in pieces off the NVMe, the SATA SSD and the HDD, each column beside its
    device's `dd` floor of the same file in the same sitting.

    What each check is against is a cold column read off the wrong device, or
    set against a floor that is not its own: another file's, another device's,
    or another sitting's, where on the HDD the file's layout is part of what
    the floor is."""

    FIGURE = "parallel-scan-throughput"
    DEVICES = {"cold-nvme-parallel": "nvme", "cold-parallel": "ssd", "cold-hdd-parallel": "hdd"}

    INPUT = "insert_run"

    def _parses(self, regime):
        return [
            s
            for s in stated_specs()
            if s.regime == regime and s.binary == "pgdt" and s.input == self.INPUT
        ]

    def test_each_device_reads_the_run_at_the_admitted_counts(self):
        # The regime test admits the `INSERT` run's `parse` at the provider's
        # counts, and on the NVMe at every count; it reads the dump alone, so
        # no builder and no cache.
        for regime in self.DEVICES:
            specs = self._parses(regime)
            every = (self.INPUT, "parse", regime) in parallel.PARALLEL_COLD_EVERY_COUNT
            counts = shapes.PARALLEL_JOBS if every else parallel.PARALLEL_COLD_JOBS
            with self.subTest(regime=regime):
                self.assertEqual([s.command for s in specs], [f"parse-jobs-{n}" for n in counts])
                for spec in specs:
                    script = shapes._script(spec.command)
                    self.assertTrue(script.startswith("time /pgdt parse "))
                    self.assertNotIn("&&", script)

    def test_each_regime_drops_the_page_cache_and_reads_its_own_device(self):
        fig = register.FIGURES_BY_ID[self.FIGURE]
        self.assertIn(self.INPUT, fig.cold_inputs)
        self.assertIn(self.INPUT, fig.nvme_inputs)
        self.assertIn(self.INPUT, fig.hdd_inputs)
        with tempfile.TemporaryDirectory() as tmp:
            session, _ = ParallelScanThroughputColdNvme()._session(tmp)
            for regime, device in self.DEVICES.items():
                with self.subTest(regime=regime):
                    self.assertTrue(machine_state.REGIMES[regime].drops_caches)
                    self.assertEqual(
                        session.input_path(self.INPUT, regime).parent, Path(tmp) / device
                    )

    def test_every_cold_column_has_its_own_floor_and_nothing_else_does(self):
        floors = [s for s in parallel._parallel_specs() if s.command == "dd"]
        self.assertEqual(
            sorted((s.input, s.regime) for s in floors),
            sorted({(inp, regime) for inp, _, _, regime in parallel.PARALLEL_COLD_LEGS}),
        )
        for spec in floors:
            with self.subTest(floor=spec.label):
                self.assertEqual(spec.binary, "none")
                self.assertNotEqual(machine_state.regime_spec(spec.regime).area, "warm")
                self.assertIn(parallel.DEVICES[spec.regime], spec.label)

    def test_a_floor_is_swept_beside_the_column_it_floors(self):
        # Each floor is swept in the group staging its input warm, as its
        # column's reps are, so the two share a sweep's interleave.
        fig = register.FIGURES_BY_ID[self.FIGURE]
        parts = dict(staging.split_specs(fig.id, parallel._parallel_specs(), fig.staging_groups))
        for gi, part in parts.items():
            legs = {(s.input, s.regime) for s in part if s.command != "dd"}
            for floor in (s for s in part if s.command == "dd"):
                with self.subTest(floor=floor.label):
                    self.assertIn((floor.input, floor.regime), legs)

    def test_the_floors_render_beneath_the_axis(self):
        body = render(parallel._parallel_specs())
        floors = [s for s in parallel._parallel_specs() if s.command == "dd"]
        table = body.split("Each cold column's device floor, this sitting", 1)[1]
        for spec in floors:
            with self.subTest(floor=spec.label):
                row = next(r for r in table.splitlines() if r.startswith(f"| {spec.label} |"))
                self.assertIn("MB/s", row)
        self.assertNotIn("dd", "".join(axis_rows(body)))


class ParallelScanThroughputColdCopy(ParallelScanThroughputColdInsert):
    """`parallel-scan-throughput`'s cold `COPY` `parse` legs: past every
    device's floor at one worker, read on each for the probe's laps, each
    beside its device's floor as the `INSERT` legs are."""

    INPUT = "control"

    def test_each_device_reads_both_plain_parses_and_no_xz(self):
        for regime in self.DEVICES:
            with self.subTest(regime=regime):
                self.assertEqual(
                    {s.input for s in parallel._parallel_specs() if s.regime == regime and s.binary == "pgdt"},
                    {"control", "insert_run"},
                )


class ProbeWindows(unittest.TestCase):
    """Each plain `parse` leg's laps, kept per rep and read at the width
    its `--jobs` states: the instrument the probe's margin and span are
    read off.

    What each check is against is a table of the wrong laps that still
    looks like one: a leg the environment never reached, read as a width
    saying nothing; a probe that steered, its laps filed under a count it
    left; a serial rep's laps; a lap opening or closing a block read as
    the width's rate; or a step pairing two blocks, or folding a drift into
    noise."""

    def test_the_plain_parse_legs_alone_are_probed(self):
        for spec in parallel._parallel_specs():
            probed = (
                spec.command.startswith("parse-jobs-") and spec.input in ("control", "insert_run")
            ) or spec.command == shapes.PARALLEL_UNSTATED
            with self.subTest(spec=spec.label):
                self.assertEqual(spec.env, parsing.PROBE_ENV if probed else None)
        self.assertEqual(parallel.PROBED_INPUTS, tuple(parallel.PROBED_SHAPES))
        # The environment is part of the reading's key, as a flag's argv is.
        spec = next(s for s in parallel._parallel_specs() if s.env)
        self.assertTrue(spec.key(parallel.FIGURE).endswith(f"/env={parsing.PROBE_ENV}"))

    def test_every_probed_column_has_a_row_at_each_width_above_one(self):
        body = render(parallel._parallel_specs())
        table = body.split("Spans of 4, later over earlier, p10–p90 |", 1)[1]
        for spec in stated_specs():
            jobs = int(spec.command.rpartition("-")[2]) if spec.command != "dd" else 0
            row = f"| {spec.label.rpartition(', ')[0]} | {jobs} |"
            with self.subTest(spec=spec.label):
                if spec.env and jobs > 1:
                    self.assertIn(row, table)
                else:
                    self.assertNotIn(row, table)

    def _problems(self, spec, reps):
        return parallel.probe_problems([spec], {spec.key(parallel.FIGURE): reps})

    def _spec(self, jobs, inp="control"):
        return next(
            s
            for s in parallel._parallel_specs()
            if s.env and s.input == inp and s.command == f"parse-jobs-{jobs}" and s.regime == "warm-parallel"
        )

    def test_a_leg_whose_windows_are_its_probe_s_passes(self):
        for jobs, inp in ((1, "control"), (2, "control"), (24, "insert_run")):
            spec = self._spec(jobs, inp)
            reps = [stand_ins._windows(spec, jobs, bytes([i] * 8)) for i in range(5)]
            with self.subTest(spec=spec.label):
                self.assertEqual(self._problems(spec, reps), [])

    def test_windows_that_are_not_its_probe_s_are_refused(self):
        two, serial = self._spec(2), self._spec(1)
        good = stand_ins._windows(two, 2, bytes(8))
        for spec, reps in (
            (two, None),
            (two, [good, []]),
            (two, [good, [{**good[0], "width": 4}]]),
            (two, [good, [{**good[0], "shape": "run"}]]),
            (serial, [[], good]),
        ):
            with self.subTest(spec=spec.label, reps=reps and [len(r) for r in reps]):
                problems = self._problems(spec, reps)
                self.assertEqual(len(problems), 1, problems)
                self.assertIn(spec.label, problems[0])

    def test_unkept_windows_refuse_the_figure(self):
        specs = parallel._parallel_specs()
        with self.assertRaises(RuntimeError) as caught:
            render(specs, windows={})
        self.assertIn("laps are not its probe's", str(caught.exception))

    @staticmethod
    def _window(nanos, closes=False, shape="rows", width=2):
        return {"shape": shape, "width": width, "pieces": width, "bytes": 1000, "nanos": nanos, "closes": closes}

    def test_opening_and_closing_windows_are_counted_apart_and_a_rep_s_level_is_no_dispersion(self):
        w = self._window
        # Two reps at levels a factor of two apart, each even within itself
        # past its opening lap: no dispersion between laps, and every
        # step alike. The fast rep opens at twice its level, the slow at it.
        fast = [w(50)] + [w(100)] * 8 + [w(1, closes=True)]
        slow = [w(200)] * 8
        row = parallel.window_rows("leg", 2, [fast, slow])
        self.assertEqual(row[2], "15 (+2 opening, +1 closing)")
        self.assertEqual(row[5], "1.00–1.00")
        self.assertEqual(row[6], "1.00–2.00 (2)")
        self.assertEqual(row[7:], ["1.00–1.00× (13)", "1.00–1.00× (5)", "1.00–1.00× (1)"])

    def test_a_span_reads_its_bytes_over_its_time_later_over_earlier(self):
        # Alternating laps: each against the next reads half or twice, so
        # the step keeps both; a span of two, its bytes over its time, not at
        # all.
        rep = [self._window(n, shape="run", width=4) for n in (100,) + (100, 200) * 4]
        row = parallel.window_rows("leg", 4, [rep])
        self.assertEqual(row[7:], ["0.50–2.00× (7)", "1.00–1.00× (3)", "1.00–1.00× (1)"])
        # 1000 bytes in 100 ns and in 200 ns: 10 and 5 GB/s, their median 7.5.
        self.assertEqual(row[4], "~7500 MB/s")
        self.assertEqual(row[6], "1.33–1.33 (1)")

    def test_a_drift_along_a_block_reads_in_one_direction(self):
        # Each lap a tenth slower than the one before: every step below
        # one, where the larger over the smaller would read it as noise above.
        rep = [self._window(100)] + [self._window(round(100 * 1.1**i)) for i in range(9)]
        row = parallel.window_rows("leg", 2, [rep])
        self.assertEqual(row[7], "0.91–0.91× (8)")

    def test_no_span_pairs_two_blocks(self):
        w = self._window
        # Two blocks of one rep, the second at half the first's rate: within
        # each block every step is one, and no pair crosses the boundary.
        rep = [w(10), w(100), w(100), w(1, closes=True), w(10), w(200), w(200), w(1, closes=True)]
        row = parallel.window_rows("leg", 2, [rep])
        self.assertEqual(row[2], "4 (+2 opening, +2 closing)")
        self.assertEqual(row[7:], ["1.00–1.00× (2)", "—", "—"])

    def test_a_width_with_no_steady_window_says_so(self):
        for rep, counted in (
            ([self._window(5, closes=True)], "0 (+0 opening, +1 closing)"),
            ([self._window(5), self._window(5, closes=True)], "0 (+1 opening, +1 closing)"),
        ):
            with self.subTest(counted=counted):
                row = parallel.window_rows("leg", 2, [rep])
                self.assertEqual(row[2], counted)
                self.assertEqual(set(row[3:]), {"—"})

    # -- the margin, judged ----------------------------------------------

    def test_the_mirrored_span_and_margin_are_the_probe_s_own(self):
        # The judgment is the constant's, so a margin re-read in the library
        # and not here would judge every later sitting against a number the
        # probe no longer keeps (`docs/design/decisions.md`, "D202").
        src = (config.REPO / "crates/pgdt-mapping/src/interior/width.rs").read_text()
        self.assertIn(f"pub(crate) const PROBE_SPAN: usize = {parallel.PROBE_SPAN};", src)
        self.assertIn(f"pub(crate) const PROBE_MARGIN: f64 = {parallel.PROBE_MARGIN};", src)
        self.assertIn(parallel.PROBE_SPAN, parallel.PROBE_SPANS)

    def _spans(self, earlier, later, width=2, shape="rows"):
        """One rep of one block: an opening lap, then a span of
        `PROBE_SPAN` laps at `earlier` nanoseconds each and one at
        `later`, so its one step reads `earlier / later`."""
        w = lambda n: self._window(n, shape=shape, width=width)  # noqa: E731
        return [w(1)] + [w(earlier)] * parallel.PROBE_SPAN + [w(later)] * parallel.PROBE_SPAN

    def _judge(self, windows):
        return parallel.margin_judgment(windows, parallel._parallel_specs())

    def test_each_column_s_widest_p90_over_its_widths_is_judged_as_the_table_states_it(self):
        warm = {jobs: self._spec(jobs).key(parallel.FIGURE) for jobs in (2, 4)}
        run = self._spec(2, "insert_run").key(parallel.FIGURE)
        windows = {
            # Plain warm: 1.20× at two, 1.334× at four, which the table
            # states as 1.33 — at the margin, not over it.
            warm[2]: [self._spans(120, 100)],
            warm[4]: [self._spans(1334, 1000, width=4)],
            # The run: 1.34×, over.
            run: [self._spans(134, 100, shape="run")],
        }
        rows, over, unpaired = self._judge(windows)
        by_label = {row[0]: row[1:] for row in rows}
        self.assertEqual(by_label["Plain, `parse`"], ["1.33×", "4", "at or under"])
        self.assertEqual(by_label["`INSERT` run, `parse`"], ["1.34×", "2", "**over**"])
        self.assertEqual(over, ["`INSERT` run, `parse`"])
        # Every other probed column read no pair, and says so.
        self.assertEqual(by_label["Plain, `parse`, cold on the HDD"], ["—", "—", "no pair of spans"])
        self.assertIn("Plain, `parse`, cold on the HDD", unpaired)
        self.assertNotIn("Plain, `parse`", unpaired)
        # One row a column, the lap table's columns in its order.
        columns = list(dict.fromkeys(label for label, _, _ in parallel._probed_widths(parallel._parallel_specs())))
        self.assertEqual([row[0] for row in rows], columns)

    def test_a_span_shorter_than_the_probe_s_is_not_what_is_judged(self):
        # Laps alternating fast and slow read 2× at spans of one and two,
        # and nothing at spans of four, whose two spans are alike.
        key = self._spec(2).key(parallel.FIGURE)
        rep = [self._window(1)] + [self._window(n) for n in (100, 100, 200, 200) * 2]
        self.assertEqual(parallel.span_steps([rep], 1)[:3], [1.0, 0.5, 1.0])
        rows, over, _ = self._judge({key: [rep]})
        self.assertEqual(rows[0][1:], ["1.00×", "2", "at or under"])
        self.assertEqual(over, [])

    def test_the_figure_says_where_the_margin_is_owed_its_re_read(self):
        specs = parallel._parallel_specs()
        key = self._spec(2).key(parallel.FIGURE)
        for later, says, refused in (
            (100, "`PROBE_MARGIN` is owed its re-read", "stands"),
            (130, "so `PROBE_MARGIN` stands", "owed its re-read"),
        ):
            session = unittest.mock.Mock(windows={key: [self._spans(134, later)]})
            with self.subTest(later=later):
                text = parallel.margin_table(session, specs)
                self.assertIn(f"spans of {parallel.PROBE_SPAN}", text)
                verdict = text.rpartition("\n\n")[2]
                self.assertIn(says, verdict)
                self.assertNotIn(refused, verdict)
                self.assertIn('"Plain, `parse`, cold on the HDD", ', verdict)
                self.assertIn("so the margin is not judged there", verdict)

    def test_the_rendered_figure_judges_the_margin_after_the_window_table(self):
        body = render(parallel._parallel_specs())
        window, _, judged = body.partition("**The probe's margin, judged by this sitting**")
        self.assertIn("Spans of 4, later over earlier, p10–p90 |", window)
        self.assertIn(f"| Widest p90, spans of {parallel.PROBE_SPAN} |", judged)


def axis_rows(body: str) -> list[str]:
    """The worker-count table's rows, header and separator first: the rows
    above the floor table."""
    rows = []
    for line in body.splitlines():
        if line.startswith("|"):
            rows.append(line)
        elif rows:
            break
    return [r for r in rows if r.startswith("| ") and not r.startswith("| unstated |")]


def unstated_row(body: str) -> list[str]:
    """The worker-count table's `unstated` row, its cells stripped."""
    row = next(line for line in body.splitlines() if line.startswith("| unstated |"))
    return [c.strip() for c in row.strip("|").split("|")]


def stated_specs():
    """`parallel-scan-throughput`'s specs but its unstated rows."""
    return [s for s in parallel._parallel_specs() if s.command not in parallel.UNSTATED_FAMILIES]


def stated(spec, cap=None) -> dict[str, str]:
    """What a `parse` leg's run says of its arrangement where it ran the
    readers `cap` (`PARSE_READER_CAP` by default) states."""
    cap = shapes.PARSE_READER_CAP if cap is None else cap
    if spec.command == "dd" or spec.command in parallel.UNSTATED_FAMILIES:
        return {}
    jobs = int(spec.command.rpartition("-")[2])
    if jobs <= cap.get(spec.input, jobs):
        return {}
    return {"arranged_jobs": str(cap[spec.input]), "arranged_asked": str(jobs)}


def render(specs, reported=None, windows=None, statuses=None, readings=None) -> str:
    """`parallel-scan-throughput`'s table over synthetic readings, one per rep
    of every spec unless `readings` says otherwise: each provider leg one
    answer, each `parse` leg reporting the readers its cells state unless
    `reported` says otherwise, each probed one the stand-in's laps unless
    `windows` says otherwise, and each unstated row the stand-in's status
    and report unless `statuses` and `reported` say otherwise."""
    figure = parallel.FIGURE
    answer = {"result_rows": "1", "result_first": "814362", "result_digest": "ab"}
    said = {
        s.key(figure): answer if s.binary == "dfcli" else stated(s) for s in specs
    }
    for s in specs:
        if s.command in parallel.UNSTATED_FAMILIES:
            # A provider row's answer the others', beside the count it said.
            said[s.key(figure)] = dict(stand_ins.parallel_scan(s, bytes(8)).reported) | (
                answer if s.binary == "dfcli" else {}
            )
    said.update(reported or {})
    stand = {
        s.key(figure): [stand_ins.parallel_scan(s, bytes([rep] * 8)) for rep in range(5)]
        for s in specs
        if s.env == parsing.PROBE_ENV
    }
    raw = {
        "readings": {s.key(figure): [1.0] * 5 for s in specs} | (readings or {}),
        "reported": said,
        "windows": (
            {key: [list(si.windows) for si in reps] for key, reps in stand.items()}
            if windows is None
            else windows
        ),
        "statuses": (
            {key: [dict(si.status) for si in reps] for key, reps in stand.items()}
            if statuses is None
            else statuses
        ),
        "input_sizes": {
            "control": 3221227790, "control_xz": 591190020, "insert_run": 3221226318,
        },
        "runs": [],
    }  # fmt: skip
    with tempfile.TemporaryDirectory() as tmp:
        session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
        session.figure_id = figure
        return parallel.run_parallel_scan_throughput(session)


class ParseReaders(unittest.TestCase):
    """A `parse` leg's readers where its budget seats fewer than its row asks
    for: the rows above `PARSE_READER_CAP`
    run fewer than they are labelled. The cells state it, and every run is
    held to it by what its own `scan arrangement` line said.

    **The cap is supplied to the renderer's tests of a plain leg rather than
    read off the shipped constant**, which caps none at today's bill, for
    `SubstreamAnnotationLandsOnTheRightColumn`'s reason."""

    CAP = {"control": 8, "insert_run": 8}

    def _capped(self, cap=None):
        return unittest.mock.patch.object(
            shapes, "PARSE_READER_CAP", self.CAP if cap is None else cap
        )

    def test_no_plain_leg_is_capped_at_the_default_budget_over_a_plain_readers_bill(self):
        # `LocalFileSource` recommends a reader the one chunk it holds (`D8`),
        # fitted to the stated allowance (`D83`): 1 MiB at the shipped chunk,
        # so even `DEFAULT_MEMORY_BUDGET` would seat sixty-four, past the top
        # of the axis.
        reader = throughput.CHUNK_DEFAULT
        self.assertGreater(memory_model.LIBRARY_DEFAULT_BUDGET // reader, shapes.PARALLEL_JOBS[-1])
        for inp in shapes.PARSE_READER_CAP:
            self.assertNotEqual(inputs.INPUTS[inp].suffix, ".sql")
        for cap in self.CAP.values():
            self.assertIn(cap, shapes.PARALLEL_JOBS)
            self.assertLess(cap, shapes.PARALLEL_JOBS[-1])

    def test_the_xz_cap_is_what_the_stated_allowance_seats(self):
        # The most readers whose charge the budget and the margin's ceiling
        # both hold, off the mirrored bill, so a term that moves fails here
        # and not at a sitting's top row. The line a parse is billed besides
        # ("D340") is what the last reader is short of: a provider's scan,
        # billed none, is seated at the top of the axis.
        parcel, top = 24 * config.MIB, shapes.PARALLEL_JOBS[-1]
        ceiling = min(
            shapes.PARALLEL_BUDGET,
            margin_ceiling(memory_model.stated_allowance(shapes.PARALLEL_BUDGET)),
        )
        self.assertEqual(
            shapes.PARSE_READER_CAP, {"control_xz": memory_model.afforded_readers(parcel, ceiling)}
        )
        self.assertLess(shapes.PARSE_READER_CAP["control_xz"], top)
        self.assertLessEqual(
            memory_model.charge_bytes(parcel, top) - memory_model.line_bytes(top), ceiling
        )

    def test_an_uncapped_axis_states_no_readers(self):
        with self._capped({}):
            body = render(parallel._parallel_specs())
        for row in axis_rows(body)[2:]:
            self.assertNotIn("readers", row)
        self.assertIn("A plain leg's count is what is asked for", body)
        self.assertNotIn("than the stated allowance seats", body)

    def test_the_shipped_cap_is_stated_in_the_xz_parse_columns_top_row_alone(self):
        body = render(parallel._parallel_specs())
        rows = axis_rows(body)
        header = [c.strip() for c in rows[0].strip("|").split("|")]
        stating = {
            (int(cells[0].split()[0]), header[i], cell.rpartition(" · ")[2])
            for cells in ([c.strip() for c in row.strip("|").split("|")] for row in rows[2:])
            for i, cell in enumerate(cells)
            if "readers" in cell
        }
        self.assertEqual(stating, {(24, "`.xz`, `parse`", "23 readers")})
        self.assertIn("A plain leg's count is what is asked for", body)
        self.assertIn("the readers its leader ran**: `23` over `control_xz`", body)

    def test_the_insert_leg_is_a_plain_parse_at_every_count(self):
        inp, family, _ = parallel.PARALLEL_INSERT_LEG
        self.assertEqual((inp, family), ("insert_run", "parse"))
        self.assertEqual(inputs.INPUTS[inp].suffix, ".sql")
        self.assertEqual(parallel.PARALLEL_PLAINTEXT[inp], inp)
        warm = [
            s.command
            for s in stated_specs()
            if s.input == inp and s.regime == "warm-parallel"
        ]
        self.assertEqual(warm, [f"parse-jobs-{n}" for n in shapes.PARALLEL_JOBS])

    def test_its_warm_sweep_is_its_own(self):
        # Two plaintexts and the `.xz` do not fit the tmpfs budget together;
        # no cell is read across the two sweeps, and each cold leg is swept
        # beside its own input's warm one.
        fig = register.FIGURES_BY_ID[parallel.FIGURE]
        self.assertEqual(fig.warm_groups, (("control", "control_xz"), ("insert_run",)))
        parts = dict(staging.split_specs(fig.id, parallel._parallel_specs(), fig.staging_groups))
        self.assertEqual({s.input for s in parts[0]}, {"control", "control_xz"})
        self.assertEqual({s.input for s in parts[1]}, {"insert_run"})
        self.assertEqual(
            {s.regime for s in parts[1]},
            {"warm-parallel", "cold-nvme-parallel", "cold-parallel", "cold-hdd-parallel"},
        )

    def test_the_rows_above_the_cap_state_it_and_no_others(self):
        with self._capped():
            body = render(parallel._parallel_specs())
        rows = axis_rows(body)
        header = [c.strip() for c in rows[0].strip("|").split("|")]
        # The warm plain columns, and the one cold column read past four.
        capped = {
            i
            for i, c in enumerate(header)
            if "`parse`" in c
            and "`.xz`" not in c
            and ("cold" not in c or c == "`INSERT` run, `parse`, cold on the NVMe")
        }
        self.assertEqual(len(capped), 3, header)
        for row in rows[2:]:
            cells = [c.strip() for c in row.strip("|").split("|")]
            jobs = int(cells[0].split()[0])
            for i, cell in enumerate(cells):
                with self.subTest(jobs=jobs, column=header[i]):
                    if i in capped and jobs > 8:
                        self.assertIn("· 8 readers", cell)
                    else:
                        self.assertNotIn("readers", cell)
        self.assertIn("`8` over `insert_run`", body)

    def test_a_run_that_ran_other_readers_is_refused(self):
        specs = parallel._parallel_specs()
        insert = [s for s in stated_specs() if s.input == "insert_run" and s.regime == "warm-parallel"]
        top, low = insert[-1], insert[1]
        for spec, said in (
            # Above the cap, silence: every reader asked for ran.
            (top, {}),
            # Above the cap, another count.
            (top, {"arranged_jobs": "4", "arranged_asked": "24"}),
            # Below it, a shortfall the cells do not state.
            (low, {"arranged_jobs": "1", "arranged_asked": "2"}),
        ):
            with self.subTest(spec=spec.label, said=said), self._capped():
                with self.assertRaises(RuntimeError) as caught:
                    render(specs, {spec.key(parallel.FIGURE): said})
                self.assertIn(spec.label, str(caught.exception))

    def test_an_xz_parse_row_is_held_to_its_cap_and_to_silence_below_it(self):
        def problems(jobs, *arranged):
            spec = next(
                s
                for s in parallel._parallel_specs()
                if s.input == "control_xz" and s.command == f"parse-jobs-{jobs}"
            )
            said = dict(zip(("arranged_jobs", "arranged_asked"), arranged))
            return parallel.parse_reader_problems([spec], {spec.key(parallel.FIGURE): said})

        self.assertEqual(problems(24, "23", "24"), [])
        self.assertEqual(problems(16), [])
        for bad in (problems(24), problems(24, "20", "24"), problems(16, "15", "16")):
            self.assertEqual(len(bad), 1, bad)


class UnstatedRow(unittest.TestCase):
    """Each `parse` column's row stating no `--jobs`: the default a parse
    reads a block at, held to its column's best stated row
    (`measurements.md`, "The apparatus").

    What each check is against is a reading of the default that is not one:
    a row that stated a count after all, a plain pass that never probed or
    climbed past its ceiling, a compressed pass that probed, or a cell held
    to a row the record does not name — the HDD's to its best rather than
    its one-worker row."""

    FIGURE = parallel.FIGURE

    def _unstated(self):
        return [s for s in parallel._parallel_specs() if s.command == shapes.PARALLEL_UNSTATED]

    def _spec(self, inp, regime="warm-parallel"):
        return next(s for s in self._unstated() if s.input == inp and s.regime == regime)

    def test_every_parse_column_and_no_other_has_one(self):
        columns = [(*leg, parallel.WARM) for leg in parallel.PARALLEL_WARM_LEGS]
        columns += list(parallel.PARALLEL_COLD_LEGS)
        self.assertEqual(
            sorted((s.input, s.regime) for s in self._unstated()),
            sorted((inp, regime) for inp, family, _, regime in columns if family == "parse"),
        )
        self.assertIn(("control_xz", parallel.WARM), {(s.input, s.regime) for s in self._unstated()})
        for spec in self._unstated():
            with self.subTest(spec=spec.label):
                self.assertEqual(spec.binary, "pgdt")
                self.assertEqual(spec.env, parsing.PROBE_ENV)
                self.assertNotIn("--jobs", shapes._script(spec.command))

    def test_it_is_swept_beside_its_column(self):
        fig = register.FIGURES_BY_ID[self.FIGURE]
        parts = dict(staging.split_specs(fig.id, parallel._parallel_specs(), fig.staging_groups))
        for part in parts.values():
            legs = {(s.input, s.regime) for s in part if s.command.startswith("parse-jobs-")}
            for spec in (s for s in part if s.command == shapes.PARALLEL_UNSTATED):
                with self.subTest(spec=spec.label):
                    self.assertIn((spec.input, spec.regime), legs)

    def test_it_renders_in_the_parse_columns_alone_saying_what_each_chose(self):
        body = render(parallel._parallel_specs())
        header = [c.strip() for c in axis_rows(body)[0].strip("|").split("|")]
        cells = unstated_row(body)
        self.assertEqual(len(cells), len(header))
        for name, cell in zip(header[1:], cells[1:]):
            with self.subTest(column=name):
                if name == "Plain, typed provider scan, cold on the HDD":
                    self.assertIn(f"· {shapes.PARALLEL_JOBS[-1]}p, the session's ·", cell)
                    self.assertIn("within 1p's range", cell)
                    continue
                if "`parse`" not in name:
                    self.assertEqual(cell, "—")
                    continue
                self.assertIn("MB/s", cell)
                self.assertIn("within 1j's range", cell)
                if "`.xz`" in name:
                    self.assertIn("· 12j recommended ·", cell)
                else:
                    self.assertIn(f"· ceiling {shapes.PARALLEL_JOBS[-1]}, settled at 4 ·", cell)
        self.assertIn("The `unstated` row is each `parse` column's argv", body)

    def test_each_rep_s_width_is_said_where_they_differ(self):
        spec = self._spec("insert_run")
        reps = [{"ceiling": 24, "insert_width": w} for w in (4, 2, 4, 8, 4)]
        body = render(parallel._parallel_specs(), statuses=None)
        self.assertNotIn("settled at 4/2", body)
        statuses = {
            s.key(self.FIGURE): [dict(stand_ins.parallel_scan(s, bytes(8)).status)] * 5
            for s in parallel._parallel_specs()
            if s.env == parsing.PROBE_ENV
        }
        statuses[spec.key(self.FIGURE)] = reps
        body = render(parallel._parallel_specs(), statuses=statuses)
        self.assertIn("ceiling 24, settled at 4/2/4/8/4", body)

    def _problems(self, spec, reps, windows=None):
        key = spec.key(self.FIGURE)
        return parallel.unstated_problems([spec], {key: reps}, {key: windows or [[]] * len(reps)})

    def test_a_probed_plain_pass_and_an_unprobed_compressed_one_pass(self):
        for inp in ("control", "insert_run", "control_xz"):
            spec = self._spec(inp)
            stand = [stand_ins.parallel_scan(spec, bytes([i] * 8)) for i in range(5)]
            with self.subTest(spec=spec.label):
                self.assertEqual(
                    self._problems(spec, [dict(s.status) for s in stand], [list(s.windows) for s in stand]),
                    [],
                )

    def test_a_pass_that_did_not_read_the_default_is_refused(self):
        plain, run, xz = self._spec("control"), self._spec("insert_run"), self._spec("control_xz")
        window = {"shape": "rows", "width": 4, "pieces": 4, "bytes": 1, "nanos": 1, "closes": False}
        for spec, reps, windows in (
            # No ceiling: a fixed count under a row saying the default.
            (plain, [{}], None),
            # No width settled for its shape, or one past its ceiling.
            (plain, [{"ceiling": 24, "insert_width": 4}], None),
            (run, [{"ceiling": 8, "insert_width": 12}], None),
            # A lap wider than its ceiling, or of another shape.
            (plain, [{"ceiling": 2, "copy_width": 2}], [[window]]),
            (run, [{"ceiling": 24, "insert_width": 4}], [[window]]),
            # A compressed source's pass probing.
            (xz, [{"ceiling": 24}], None),
        ):
            with self.subTest(spec=spec.label, reps=reps):
                problems = self._problems(spec, reps, windows)
                self.assertEqual(len(problems), 1, problems)
                self.assertIn(spec.label, problems[0])
        self.assertEqual(len(parallel.unstated_problems([plain], {}, {})), 1)

    def test_an_unkept_status_refuses_the_figure(self):
        with self.assertRaises(RuntimeError) as caught:
            render(parallel._parallel_specs(), statuses={})
        self.assertIn("unstated rows did not read the default", str(caught.exception))

    def test_a_cell_is_held_to_its_column_s_best_stated_row(self):
        stated = {1: [10.0, 10.5, 11.0], 2: [6.0, 6.2, 6.5], 4: [5.0, 5.1, 5.4], 8: [5.3, 5.5, 5.6]}
        self.assertEqual(parallel.held_to(stated, [5.2, 5.3, 5.3]), "within 4j's range")
        # A tie on the median is the fewer workers'.
        self.assertIn("2j", parallel.held_to({1: [2.0], 2: [1.0], 4: [1.0]}, [1.0]))

    def test_a_cell_is_held_one_way(self):
        # Slower than the best row's range is the one verdict against the
        # default; faster is said, unbolded, and is none.
        stated = {1: [10.0, 10.5, 11.0], 2: [6.0, 6.2, 6.5], 4: [5.0, 5.1, 5.4], 8: [5.3, 5.5, 5.6]}
        self.assertEqual(
            parallel.held_to(stated, [6.1, 6.2, 6.3]), "**slower than 4j's range**, 1.22× its median"
        )
        self.assertEqual(
            parallel.held_to(stated, [4.0, 4.1, 4.2]), "faster than 4j's range, 0.80× its median"
        )
        self.assertNotIn("**", parallel.held_to(stated, [4.0, 4.1, 4.2]))

    def test_every_column_is_held_to_its_best_stated_row_the_hdd_s_included(self):
        # The HDD's one-worker row is no reference of its own: a split
        # beating it there is the best row.
        self.assertFalse(hasattr(parallel, "ONE_WORKER_REGIMES"))
        stated = {1: [10.0, 10.5, 11.0], 2: [9.0, 9.2, 9.4], 4: [12.0, 12.5, 13.0]}
        self.assertEqual(
            parallel.held_to(stated, [10.4, 10.6, 10.6]), "**slower than 2j's range**, 1.15× its median"
        )

    def test_a_cell_outside_its_range_renders_rather_than_refusing(self):
        spec = self._spec("insert_run", "cold-hdd-parallel")
        body = render(parallel._parallel_specs(), readings={spec.key(self.FIGURE): [2.0] * 5})
        header = [c.strip() for c in axis_rows(body)[0].strip("|").split("|")]
        cells = dict(zip(header, unstated_row(body)))
        self.assertIn(
            "**slower than 1j's range**, 2.00× its median", cells["`INSERT` run, `parse`, cold on the HDD"]
        )


class SubstreamAnnotationLandsOnTheRightColumn(unittest.TestCase):
    """The renderer itself, over synthetic readings.

    The classes above assert the *mapping*; this one asserts the table. The
    defect this pins put the `.xz` sub-stream counts in the `.xz`, `parse`
    column — every number correct, attached to the wrong leg — which no
    assertion about `PARALLEL_LEGS` alone would have caught.

    **The cap is supplied here rather than read off the shipped constant**,
    which is empty at today's budget: a renderer asserted only against the
    arrangement that prints nothing would stop covering the placement the
    moment it stopped mattering, which is exactly when a later constant brings
    it back.
    """

    CAP = {"control": 14}

    def _render(self, cap=None):
        with unittest.mock.patch.object(
            parallel, "QUERY_SUBSTREAM_CAP", self.CAP if cap is None else cap
        ):
            return render(parallel._parallel_specs())

    def test_a_cap_annotates_the_plain_provider_leg(self):
        # A plain provider leg clamped to a count states it in every one of
        # its annotated cells, and no other column does. The shipped dict is
        # empty and annotates nothing at all, which is what a leg no budget
        # clamps inside the axis gets.
        body = self._render()
        cells = axis_rows(body)
        self.assertTrue(cells)
        annotated = [r for r in cells if "sub-stream" in r]
        self.assertTrue(annotated, "the supplied cap annotates nothing")
        for row in annotated:
            self.assertEqual(row.count("sub-stream"), 1, row)
            jobs = int(row.strip("| ").split()[0])
            self.assertIn(f"{min(jobs, self.CAP['control'])} sub-streams", row)
        self.assertTrue(any("14 sub-streams" in r for r in annotated), annotated)
        empty = self._render(cap=parallel.QUERY_SUBSTREAM_CAP)
        for row in (r for r in empty.splitlines() if r.startswith("| ")):
            self.assertNotIn("sub-stream", row)

    def test_the_annotation_is_in_the_provider_columns_only(self):
        body = self._render()
        rows = axis_rows(body)
        header = [c.strip() for c in rows[0].strip("|").split("|")]
        # The cold legs' rows stop at four (`PARALLEL_COLD_JOBS`), below any
        # clamp, so it is no column an annotation may land in.
        typed = {i for i, c in enumerate(header) if "provider" in c and "cold" not in c}
        self.assertEqual(len(typed), 2, header)
        # Only the legs a budget clamp actually reaches are annotated, and
        # which those are is `QUERY_SUBSTREAM_CAP`'s to say.
        capped = {
            i
            for i in typed
            if ("control_xz" if "`.xz`" in header[i] else "control") in self.CAP
        }
        self.assertTrue(capped, "no provider leg is capped, so this asserts nothing")

        annotated_columns = set()
        for row in rows[2:]:  # skip header and the |---| separator
            cells = [c.strip() for c in row.strip("|").split("|")]
            for i, cell in enumerate(cells):
                if "sub-stream" in cell:
                    annotated_columns.add(i)
        self.assertEqual(
            annotated_columns,
            capped,
            "the sub-stream count must appear in the capped provider columns and no others",
        )

    def test_rows_at_or_below_four_carry_no_annotation(self):
        body = self._render()
        for row in body.splitlines():
            if row.startswith("| 1 ") or row.startswith("| 2 ") or row.startswith("| 4 "):
                self.assertNotIn("sub-stream", row)

    def test_an_annotated_cell_states_the_lesser_of_jobs_and_the_cap(self):
        body = self._render()
        header = None
        for row in body.splitlines():
            if not row.startswith("| "):
                continue
            cells = [c.strip() for c in row.strip("|").split("|")]
            if header is None:
                header = cells
                continue
            if cells[0].startswith("-") or not cells[0][0].isdigit():
                continue
            jobs = int(cells[0].split()[0])
            for i, cell in enumerate(cells):
                if "sub-stream" in cell:
                    inp = "control_xz" if "`.xz`" in header[i] else "control"
                    want = min(jobs, self.CAP[inp])
                    self.assertIn(f"· {want} sub-stream", cell)


if __name__ == "__main__":
    unittest.main()
