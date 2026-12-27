"""Tests of `measurement.parsing`."""

from __future__ import annotations

import json
import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import memory_limits

from measurement import parsing
from measurement import shapes


class BashTime(unittest.TestCase):
    def test_reads_the_real_line(self):
        self.assertAlmostEqual(
            parsing.parse_bash_time("real\t0m0.570s\nuser\t0m0.4s\nsys\t0m0.1s"), 0.570
        )

    def test_minutes_are_added(self):
        self.assertAlmostEqual(parsing.parse_bash_time("real\t1m2.003s\n"), 62.003)

    def test_dd_s_own_chatter_is_not_mistaken_for_a_timing(self):
        text = (
            "3221225472 bytes (3.2 GB, 3.0 GiB) copied, 5.73374 s, 562 MB/s\n"
            "real\t0m5.734s\nuser\t0m0.0s\n"
        )
        self.assertAlmostEqual(parsing.parse_bash_time(text), 5.734)

    def test_no_timing_is_an_error_not_a_zero(self):
        # A labelled run with no number under it is exactly what redirecting
        # stderr inside a timed command produces.
        with self.assertRaises(ValueError):
            parsing.parse_bash_time("some output but no timing\n")

    def test_two_timings_are_an_error(self):
        with self.assertRaises(ValueError):
            parsing.parse_bash_time("real\t0m1.0s\nreal\t0m2.0s\n")


class Criterion(unittest.TestCase):
    def _bench(self, root: Path, directory: str, full_id: str, median_ns: float, which="new"):
        d = root / directory / which
        d.mkdir(parents=True)
        (d / "benchmark.json").write_text(json.dumps({"full_id": full_id}))
        (d / "estimates.json").write_text(
            json.dumps({"median": {"point_estimate": median_ns}, "mean": {"point_estimate": 0}})
        )

    def test_median_comes_from_the_new_estimates(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._bench(root, "array_4_decode", "nested/array_4/decode", 265.1)
            self.assertAlmostEqual(
                parsing.criterion_median_ns(root, "nested/array_4/decode"), 265.1
            )

    def test_the_previous_run_is_not_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._bench(root, "array_4_decode", "nested/array_4/decode", 265.1)
            self._bench(root, "array_4_decode", "nested/array_4/decode", 999.9, which="base")
            self.assertAlmostEqual(
                parsing.criterion_median_ns(root, "nested/array_4/decode"), 265.1
            )

    def test_a_missing_bench_is_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(FileNotFoundError):
                parsing.criterion_median_ns(Path(tmp), "nested/array_4/decode")


class Reported(unittest.TestCase):
    """`key=value` lines a timed binary prints about its own run."""

    def test_it_reads_the_keys_it_is_given(self):
        got = parsing.parse_reported("workers=8\nplaintext=3221225472\ndelivered=3221225472\n")
        self.assertEqual(got["workers"], "8")
        self.assertEqual(got["delivered"], "3221225472")

    def test_anything_else_is_ignored_rather_than_refused(self):
        # A binary is free to print whatever else it likes; a parser that
        # refused would couple every instrument's output to this one's shape.
        self.assertEqual(parsing.parse_reported("hello\nworkers=2\n= \n"), {"workers": "2"})

    def test_no_report_is_an_empty_report(self):
        self.assertEqual(parsing.parse_reported(""), {})


class BenchReport(unittest.TestCase):
    STDERR = (
        "shape: read-all\nfile: /dump.sql\nbackend: xz4rust\nchecks: safe\ndecoder: per-block\n"
        "uncompressed: 268435456\nbytes: 268435456\ncalls: 256\nsink: 12\ngated: no\n"
    )

    def test_it_reads_what_the_build_ran_and_what_it_delivered(self):
        got = parsing.parse_bench_report(self.STDERR)
        self.assertEqual(got["backend"], "xz4rust")
        self.assertEqual(got["checks"], "safe")
        self.assertEqual(got["decoder"], "per-block")
        self.assertEqual(got["bytes"], got["uncompressed"])
        self.assertEqual(got["gated"], "no")

    def test_only_its_own_keys_are_read(self):
        got = parsing.parse_bench_report(self.STDERR + "warning: something\ninstructions_u=5\n")
        self.assertEqual(set(got), {"shape", "backend", "checks", "decoder", "uncompressed", "bytes", "gated"})
        self.assertEqual(parsing.parse_bench_report("bench: no such file\n"), {})


class Arrangement(unittest.TestCase):
    """The interior split's `scan arrangement` line, which prints only where
    the leader ran fewer readers than asked."""

    # The line as `tracing`'s formatter prints it: the message, then the
    # fields in declaration order (a 2026-10-29 log's, under `runs/m255/`).
    LINE = (
        '2026-10-29T23:46:16.401Z  INFO scan arrangement jobs=8 asked=12 '
        'bound_by="budget" would_hold_bytes=100663296\n'
    )

    def test_it_reads_the_readers_run_and_the_count_asked(self):
        self.assertEqual(
            parsing.parse_arrangement("INFO scan started jobs=12\n" + self.LINE),
            {"arranged_jobs": "8", "arranged_asked": "12"},
        )

    def test_silence_is_an_empty_report(self):
        # Every reader asked for was dispatched, or nothing was cut: a table
        # holds silence to its own count rather than reading one off it.
        self.assertEqual(parsing.parse_arrangement("INFO scan started jobs=4\n"), {})


class Windows(unittest.TestCase):
    """The probe's laps, off the status output `PROBE_ENV` raises: one a
    `scan lap` line, past its timestamp and any span prefix."""

    LINE = (
        "2026-11-30T12:00:00.123456Z DEBUG mapping{held_bytes=0}: scan lap "
        'shape="run" width=4 pieces=3 bytes=147 nanos=321969 closes=true'
    )

    def test_it_reads_each_field_typed(self):
        text = f"INFO scan started jobs=4\n{self.LINE}\n{self.LINE.replace('closes=true', 'closes=false')}\n"
        self.assertEqual(
            parsing.parse_windows(text),
            [
                {"shape": "run", "width": 4, "pieces": 3, "bytes": 147, "nanos": 321969, "closes": True},
                {"shape": "run", "width": 4, "pieces": 3, "bytes": 147, "nanos": 321969, "closes": False},
            ],
        )

    def test_a_build_saying_a_window_for_a_lap_is_read_alike(self):
        older = self.LINE.replace("scan lap", "scan window")
        self.assertEqual(parsing.parse_windows(older), parsing.parse_windows(self.LINE))

    def test_a_run_saying_none_reads_as_none(self):
        self.assertEqual(parsing.parse_windows("INFO scan complete\nreal\t0m1.0s\n"), [])

    def test_a_line_missing_a_field_is_refused(self):
        with self.assertRaises(ValueError):
            parsing.parse_windows(self.LINE.replace(" nanos=321969", ""))

    def test_the_environment_raises_the_probe_s_target_alone(self):
        name, _, directives = parsing.PROBE_ENV.partition("=")
        self.assertEqual((name, directives), ("PGDT_LOG", "pgdt::probe=debug"))


class ProbeStatus(unittest.TestCase):
    """What a probed pass says it chose: its ceiling on `scan arrangement`,
    the widths it settled at on `scan complete` (the manual's form, "Status
    on stderr")."""

    PROBED = (
        "2026-07-23T14:03:36.912771904Z  INFO scan arrangement ceiling=12\n"
        "2026-07-23T14:21:09.380114627Z  INFO scan complete bytes=52613349376 "
        "reached_eof=true copy_width=1 insert_width=4\n"
    )

    def test_it_reads_the_ceiling_and_each_settled_width(self):
        self.assertEqual(
            parsing.parse_probe_status(self.PROBED),
            {"ceiling": 12, "copy_width": 1, "insert_width": 4},
        )

    def test_a_short_probed_pass_still_says_its_ceiling(self):
        text = "INFO scan arrangement ceiling=8 asked=24 bound_by=budget would_hold_bytes=9\n"
        self.assertEqual(parsing.parse_probe_status(text), {"ceiling": 8})

    def test_a_shape_it_never_probed_says_no_width(self):
        text = self.PROBED.replace(" copy_width=1", "")
        self.assertEqual(parsing.parse_probe_status(text), {"ceiling": 12, "insert_width": 4})

    def test_a_fixed_pass_says_none(self):
        # A stated count's shortfall is `parse_arrangement`'s, not this.
        text = (
            "INFO scan arrangement jobs=8 asked=12 bound_by=budget\n"
            "INFO scan complete bytes=9 reached_eof=true\n"
        )
        self.assertEqual(parsing.parse_probe_status(text), {})
        self.assertEqual(parsing.parse_arrangement(self.PROBED), {})


class Backfill(unittest.TestCase):
    """What a parse's back-fill says it did, off its closing lines
    (`pgdt_mapping`'s `backfill.rs`): a strict parse over a complete cache's,
    as `runs/p47.13-placement/` logged them."""

    STRICT = (
        "2026-12-06T00:48:39.882431295Z  INFO check of blocks no strict parse checked started blocks=1\n"
        "2026-12-06T00:48:42.013439685Z  INFO check of blocks no strict parse checked complete blocks=1\n"
    )

    def test_it_reads_the_blocks_a_check_completed(self):
        self.assertEqual(parsing.parse_backfill(self.STRICT), {"checked_blocks": "1"})

    def test_it_reads_a_statistics_back_fill_beside_it(self):
        text = (
            "INFO statistics back-fill started blocks=3\n"
            "INFO statistics back-fill complete blocks=2\n" + self.STRICT
        )
        self.assertEqual(
            parsing.parse_backfill(text), {"checked_blocks": "1", "regathered_blocks": "2"}
        )

    def test_a_check_that_never_completed_says_nothing(self):
        started = self.STRICT.splitlines()[0]
        self.assertEqual(parsing.parse_backfill(started), {})


class TimedStderr(unittest.TestCase):
    """A leg's readings are taken off what follows its builders' marker."""

    SAID = "INFO scan started jobs=8 memory_bytes=100\n"

    def _bash(self, script: str) -> str:
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True).stderr

    def test_a_script_running_no_builder_is_read_whole(self):
        self.assertEqual(parsing.timed_stderr("time /pgdt parse >/dev/null", self.SAID), self.SAID)

    def test_what_a_builder_said_is_cut_and_what_followed_it_kept(self):
        script = shapes.builder("sh -c 'echo built >&2'") + "echo timed >&2"
        self.assertEqual(parsing.timed_stderr(script, self._bash(script)), "timed\n")

    def test_the_last_marker_bounds_it(self):
        script = (
            shapes.builder("sh -c 'echo first >&2'")
            + shapes.builder("sh -c 'echo second >&2'")
            + "echo timed >&2"
        )
        self.assertEqual(parsing.timed_stderr(script, self._bash(script)), "timed\n")

    def test_a_builder_that_failed_leaves_nothing_the_timed_run_said(self):
        script = shapes.builder("sh -c 'echo failed >&2; exit 1'") + "echo timed >&2"
        text = self._bash(script)
        self.assertEqual(text, "failed\n")
        self.assertEqual(parsing.timed_stderr(script, text), "")

    def test_a_marker_inside_a_line_is_no_boundary(self):
        script = shapes.builder("/pgdt parse") + "time /pgdt info"
        text = f"{parsing.BUILDER_DONE}\nsaid {parsing.BUILDER_DONE}\n{self.SAID}"
        self.assertEqual(parsing.timed_stderr(script, text), f"said {parsing.BUILDER_DONE}\n{self.SAID}")


class OomKillOracle(unittest.TestCase):
    """Telling an OOM kill from any other failure.

    The exit code cannot: `peak-rss` exits `128 + n` for a death by signal `n`,
    but a `SIGKILL` does not say who sent it, and `--rm` has destroyed the
    container before `nerdctl inspect` could be asked. So the oracle is the container's own `memory.events`, read inside it
    after the timed command — and the three things that make that sound are
    asserted here, because each fails by returning a plausible answer about
    something else.
    """

    EVENTS = "low 0\nhigh 0\nmax 41\noom 2\noom_kill 1\noom_group_kill 0\n"

    SAID = "maxrss_kib=68228\n\nreal\t0m1.000s\nuser\t0m0.008s\nsys\t0m0.004s\n"

    def test_the_counters_are_read_from_among_the_run_s_own_lines(self):
        self.assertEqual(
            memory_limits.parse_events(self.SAID + self.EVENTS), memory_limits.Events(oom=2, oom_kill=1)
        )

    def test_an_unreadable_counter_is_not_zero(self):
        # The distinction the whole oracle exists for: "nothing was killed" and
        # "the harness cannot tell" are different answers, and reading the
        # second as the first is how a kill becomes a silent apparatus failure.
        self.assertIsNone(memory_limits.parse_events(self.SAID))

    def test_the_oracle_runs_after_the_timed_command_and_preserves_its_status(self):
        # Inside the timer it would be part of the reading; without the saved
        # status the container would exit on `cat`'s success and every failure
        # would read as a pass.
        self.assertTrue(parsing.OOM_ORACLE.startswith("; __st=$?;"))
        self.assertTrue(parsing.OOM_ORACLE.rstrip().endswith("exit $__st"))
        self.assertIn("/sys/fs/cgroup/memory.events", parsing.OOM_ORACLE)

    def test_it_writes_to_stderr_beside_the_other_two_reports(self):
        # `parse_reported` reads a binary's *stdout*; sending the counter there
        # would put `oom_kill 0` in front of it as a `key=value` line.
        self.assertIn(">&2", parsing.OOM_ORACLE)

    def test_it_is_not_part_of_any_command_shape(self):
        # What a figure records as its shape must be exactly what was measured.
        for command in shapes.command_shapes():
            with self.subTest(command=command):
                self.assertNotIn("memory.events", shapes._script(command))

    def test_the_oracle_adds_a_command_but_never_a_timer(self):
        # `parse_bash_time` refuses more than one `real` line, so a shape that
        # acquired a second timed command would lose its figure — and a shape
        # whose timer count the oracle changed is exactly that.
        self.assertNotIn("time ", parsing.OOM_ORACLE)
        for command in shapes.command_shapes():
            with self.subTest(command=command):
                bare = shapes._script(command)
                self.assertEqual((bare + parsing.OOM_ORACLE).count("time "), bare.count("time "))


if __name__ == "__main__":
    unittest.main()
