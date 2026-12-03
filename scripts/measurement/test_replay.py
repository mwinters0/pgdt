"""Tests of `measurement.replay`."""

from __future__ import annotations

import contextlib
import dataclasses
import inspect
import io
import json
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import emit
from measurement import replay
from measurement import runspec
from measurement import staging
from measurement import timing
from measurement.figures import prose
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations


class Render(unittest.TestCase):
    """`--render` rebuilds a sitting's tables from its `raw.json`, measuring
    nothing — which is how a presentation-only renderer change is folded in."""

    def test_a_replay_session_refuses_to_measure(self):
        with tempfile.TemporaryDirectory() as tmp:
            raw = {"readings": {}, "input_sizes": {}, "runs": []}
            session = replay.ReplaySession(
                config.Config(), raw, Path(tmp), lambda _m: None
            )
            spec = runspec.RunSpec(
                binary="pgdt", input="control", command="parse", regime="warm", label="x"
            )
            with self.assertRaises(AssertionError):
                session.take(spec, 0)
            with self.assertRaises(AssertionError):
                session.drop_caches()
            # A sweep is a no-op rather than an error: a renderer calls it, and
            # the readings it would take are already loaded.
            self.assertIsNone(session.sweep("f", [spec], 5))

    def test_a_staged_input_is_a_sparse_file_of_the_recorded_size(self):
        with tempfile.TemporaryDirectory() as tmp:
            raw = {"readings": {}, "input_sizes": {"control": 4096}, "runs": []}
            session = replay.ReplaySession(
                config.Config(), raw, Path(tmp), lambda _m: None
            )
            path = session.input_path("control", "warm")
            self.assertEqual(path.stat().st_size, 4096)
            self.assertEqual(
                staging.file_size(config.Config(), path, "control"), 4096
            )

    def test_an_input_the_sitting_never_sized_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(
                config.Config(), {"readings": {}, "input_sizes": {}, "runs": []},
                Path(tmp), lambda _m: None,
            )
            with self.assertRaises(KeyError):
                session.input_path("control", "warm")

    def test_a_sitting_without_the_recorded_fields_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            run_dir = Path(tmp)
            (run_dir / "raw.json").write_text(json.dumps({"figures": [], "commit": "abc"}))
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                rc = emit.render(config.Config(), run_dir)
            self.assertEqual(rc, 2)
            self.assertIn("predates --render", err.getvalue())

    def test_a_missing_raw_json_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                rc = emit.render(config.Config(), Path(tmp))
            self.assertEqual(rc, 2)

    def test_a_sitting_records_what_a_render_needs(self):
        # The fields `render` reads must be the fields `emit` writes. Both
        # lists live in the source, so a field added to one and not the other
        # is caught here rather than at the next fold-in.
        source = inspect.getsource(emit.emit)
        for field in (
            "allocator",
            "glibc",
            "figure_glibc",
            "whole_sweep",
            "header",
            "input_sizes",
            "rss",
            "reported",
            "config",
            "runs",
        ):
            self.assertIn(f'"{field}"', source, f"emit does not record {field}")

    def test_a_render_skips_the_figures_the_sitting_failed(self):
        """A failed figure took no readings, so replaying it raises rather than
        rebuilding a table — and the sitting's own record says which those
        were."""
        with tempfile.TemporaryDirectory() as tmp:
            run_dir = Path(tmp)
            (run_dir / "raw.json").write_text(
                json.dumps(
                    {
                        "commit": "abcdef1",
                        "figures": ["per-block-quadratic"],
                        "failures": [["per-block-quadratic", "before one_block exited 2"]],
                        "whole_sweep": False,
                        "header": ["# measure.py output"],
                        "allocator": None,
                        "input_sizes": {},
                        "readings": {},
                        "rss": {},
                        "reported": {},
                        "config": {"memory": "2g", "reps_override": "None"},
                        "runs": [],
                    }
                )
            )
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                rc = emit.render(config.Config(), run_dir)
            self.assertEqual(rc, 0)
            self.assertIn("0 figure(s)", out.getvalue())


class ContentFacts(unittest.TestCase):
    """What a sweep reads off an input's contents — `count_saves`'s pair and
    the first `COPY` header's offset — goes into `raw.json`, and a render
    serves it rather than reading a sparse stand-in."""

    def _session(self, cfg: config.Config) -> timing.Session:
        return timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)

    def test_a_sweep_keeps_the_save_count_in_reported_and_traces_once(self):
        cfg = config.Config()
        session = self._session(cfg)
        calls: list[Path] = []

        def traced(_cfg, _binary, dump, _log):
            calls.append(dump)
            return (7, 4096)

        with tempfile.TemporaryDirectory() as tmp, unittest.mock.patch.object(
            timing.leg_binaries, "count_saves", traced
        ), unittest.mock.patch.object(
            timing.Session, "input_path", lambda _s, name, _r: Path(tmp) / name
        ):
            self.assertEqual(session.save_count("per-block-quadratic", "blocks1000"), (7, 4096))
            self.assertEqual(session.save_count("per-block-quadratic", "blocks1000"), (7, 4096))
        self.assertEqual(len(calls), 1)
        self.assertEqual(
            session.reported["per-block-quadratic/saves/blocks1000"],
            {"saves": "7", "cache_size": "4096"},
        )

    def test_a_sweep_keeps_the_first_copy_offset_in_reported(self):
        cfg = config.Config()
        session = self._session(cfg)
        with tempfile.TemporaryDirectory() as tmp:
            dump = Path(tmp) / "dump.sql"
            preamble = b"SET client_encoding = 'UTF8';\nCREATE TABLE t (a int);\n"
            dump.write_bytes(preamble + b"COPY public.t (a) FROM stdin;\n1\n\\.\n")
            with unittest.mock.patch.object(timing.Session, "input_path", lambda _s, _n, _r: dump):
                got = session.first_copy_offset("preamble-prepass", "blocks4000")
        self.assertEqual(got, len(preamble))
        self.assertEqual(
            session.reported["preamble-prepass/first-copy/blocks4000"], {"first_copy": str(len(preamble))}
        )

    def test_a_file_with_no_copy_header_has_offset_zero(self):
        with tempfile.TemporaryDirectory() as tmp:
            dump = Path(tmp) / "dump.sql"
            dump.write_bytes(b"CREATE TABLE t (a int);\n")
            self.assertEqual(staging.first_copy_offset(dump), 0)
            self.assertEqual(staging.first_copy_offset(Path(tmp) / "absent"), 0)

    def test_a_render_serves_the_sitting_s_facts(self):
        raw = {
            "readings": {},
            "input_sizes": {},
            "runs": [],
            "reported": {
                "per-block-quadratic/saves/blocks1000": {"saves": "3", "cache_size": "123"},
                "preamble-prepass/first-copy/blocks4000": {"first_copy": "980996"},
            },
        }
        with tempfile.TemporaryDirectory() as tmp, unittest.mock.patch.object(
            timing.leg_binaries, "count_saves", lambda *_a: self.fail("a render traced a parse")
        ):
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            self.assertEqual(session.save_count("per-block-quadratic", "blocks1000"), (3, 123))
            self.assertEqual(session.first_copy_offset("preamble-prepass", "blocks4000"), 980996)

    def test_a_sitting_that_recorded_neither_is_refused(self):
        raw = {"readings": {}, "input_sizes": {"blocks4000": 4096}, "runs": []}
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            with self.assertRaisesRegex(KeyError, "save count"):
                session.save_count("per-block-quadratic", "blocks4000")
            with self.assertRaisesRegex(KeyError, "first `COPY` header"):
                session.first_copy_offset("preamble-prepass", "blocks4000")


def _run(figure: str, memory: str, spec_memory: str | None = None) -> dict:
    """One run's record as `raw.json` holds it: the spec's own limit, and the
    argv the container was started with."""
    return {
        "figure": figure,
        "spec": {"memory": spec_memory},
        "argv": ["sudo", "nerdctl", "run", "--rm", "-m", memory, "--memory-swap", memory, "image"],
    }


class SittingApparatus(unittest.TestCase):
    """A render prints the sitting's apparatus, not today's: its register's
    container and rep override from `config`, and each figure's container
    from what its runs were given."""

    def test_the_sitting_s_container_and_reps_are_restored(self):
        raw = {"config": {"memory": "512m", "reps_override": "3", "cache_dir": "/elsewhere"}}
        cfg = replay.sitting_config(config.Config(), raw, self.fail)
        self.assertEqual(cfg.memory, "512m")
        self.assertEqual(cfg.reps_override, 3)
        # Its paths are not: a render never reads one.
        self.assertEqual(cfg.cache_dir, config.Config().cache_dir)

    def test_a_sitting_overriding_no_reps_restores_none(self):
        raw = {"config": {"memory": "2g", "reps_override": "None"}}
        self.assertIsNone(replay.sitting_config(config.Config(), raw, self.fail).reps_override)

    def test_a_sitting_with_no_config_renders_under_the_default_and_says_so(self):
        said: list[str] = []
        cfg = replay.sitting_config(config.Config(), {}, said.append)
        self.assertEqual(cfg, config.Config())
        self.assertEqual(len(said), 1)
        self.assertIn("today's register", said[0])

    def test_a_figure_s_container_is_its_runs_own(self):
        runs = [_run("xz-decode-scaling", "2g"), _run("peak-rss", "512m")]
        self.assertEqual(replay.figure_container(runs, "xz-decode-scaling"), "2g")
        self.assertEqual(replay.figure_container(runs, "peak-rss"), "512m")

    def test_a_run_stating_its_own_limit_names_no_figure_container(self):
        # `reserve`'s stated-container axis: each leg's own `spec.memory`.
        runs = [_run("reserve", "4g"), _run("reserve", "1g", spec_memory="1g")]
        self.assertEqual(replay.figure_container(runs, "reserve"), "4g")

    def test_a_figure_with_no_containered_run_names_none(self):
        runs = [{"figure": "nested-decode-micro", "spec": {"memory": None}, "argv": ["cargo", "bench"]}]
        self.assertIsNone(replay.figure_container(runs, "nested-decode-micro"))

    def test_a_figure_given_two_containers_is_refused(self):
        runs = [_run("peak-rss", "512m"), _run("peak-rss", "2g")]
        with self.assertRaisesRegex(ValueError, "512m, 2g"):
            replay.figure_container(runs, "peak-rss")

    def test_a_render_refuses_a_figure_given_two_containers(self):
        with tempfile.TemporaryDirectory() as tmp:
            run_dir = Path(tmp)
            (run_dir / "raw.json").write_text(
                json.dumps(
                    {
                        "commit": "abcdef1",
                        "figures": ["peak-rss"],
                        "failures": [],
                        "header": ["# measure.py output"],
                        "input_sizes": {},
                        "readings": {},
                        "config": {"memory": "512m", "reps_override": "None"},
                        "runs": [_run("peak-rss", "512m"), _run("peak-rss", "2g")],
                    }
                )
            )
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                rc = emit.render(config.Config(), run_dir)
            self.assertEqual(rc, 2)
            self.assertIn("more than one container", err.getvalue())
            self.assertFalse((run_dir / "tables.md").exists())

    def test_a_renderer_names_the_session_s_container_against_the_register(self):
        cfg = dataclasses.replace(config.Config(), memory="512m")
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        self.assertEqual(prose.container(session, "why"), "a 512m container, the register's")
        # What a render sets from the runs, and a sweep from the declaration.
        session.memory = "2g"
        self.assertEqual(
            prose.container(session, "which it outgrows"),
            "a 2g container, an apparatus departure from the register's 512m, which it outgrows",
        )
        self.assertEqual(session.container(), "2g")


if __name__ == "__main__":
    unittest.main()
