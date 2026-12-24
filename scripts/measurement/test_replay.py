"""Tests of `measurement.replay`."""

from __future__ import annotations

import contextlib
import dataclasses
import inspect
import io
import json
import os
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import emit
from measurement import host
from measurement import replay
from measurement import runspec
from measurement import shapes
from measurement import staging
from measurement import timing
from measurement.builds import leg_binaries
from measurement.figures import allocator
from measurement.figures import blocks
from measurement.figures import dynfilter
from measurement.figures import gathering
from measurement.figures import nested
from measurement.figures import prose
from measurement.figures import runners
from measurement.figures import query
from measurement.figures import register
from measurement.figures import release_profile
from measurement.figures import xz_decode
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
            # Asked twice, it is the same stand-in, not a second creation.
            self.assertEqual(session.input_path("control", "warm"), path)

    @unittest.skipIf(os.geteuid() == 0, "root opens a file whatever its mode")
    def test_a_stand_in_can_be_sized_and_not_opened(self):
        with tempfile.TemporaryDirectory() as tmp:
            raw = {"readings": {}, "input_sizes": {"control": 4096}, "runs": []}
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            path = session.input_path("control", "warm")
            with self.assertRaises(PermissionError):
                path.open("rb")
            # So a renderer opening an input fails here rather than reading
            # zeros; the first `COPY` header's offset is served from the sitting.
            with self.assertRaises(PermissionError):
                path.read_bytes()

    def test_a_render_s_stager_refuses_every_call(self):
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(
                config.Config(), {"readings": {}, "runs": []}, Path(tmp), lambda _m: None
            )
            for name in ("profile", "warm_path", "cold_path", "ensure_generated", "cfg"):
                with self.subTest(name=name), self.assertRaisesRegex(AssertionError, name):
                    getattr(session.stager, name)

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
        # The fields `render` reads must be ones `emit` writes: this holds the
        # list below to `emit`'s source, so a field `emit` stops writing is
        # caught here rather than at the next fold-in; one a reader starts
        # reading is not.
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

    def _render(self, run_dir: Path, figures: list[str], failed: list[str]) -> tuple[int, str]:
        """A render of a sitting that took `figures` and lost `failed`, each
        table a stand-in: its exit code and what it said."""
        (run_dir / "raw.json").write_text(
            json.dumps(
                {
                    "commit": "abcdef1",
                    "figures": figures,
                    "failures": [[fid, "its legs answered differently"] for fid in failed],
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
        (run_dir / "tables.md").write_text("as the sitting left it\n")

        def table(session: replay.ReplaySession) -> str:
            self.assertNotIn(session.figure_id, failed)
            return "| the table |"

        said = io.StringIO()
        with (
            unittest.mock.patch.dict(runners.RUNS, dict.fromkeys(figures, table)),
            contextlib.redirect_stdout(said),
            contextlib.redirect_stderr(said),
        ):
            return emit.render(config.Config(), run_dir), said.getvalue()

    def test_a_render_skips_the_figures_the_sitting_failed(self):
        """A failed figure has no table to rebuild, and the sitting's own
        record says which those were."""
        with tempfile.TemporaryDirectory() as tmp:
            rc, said = self._render(Path(tmp), ["per-block-quadratic", "map-only"], ["per-block-quadratic"])
            self.assertEqual(rc, 0)
            self.assertIn("1 figure(s)", said)
            self.assertIn("| the table |", (Path(tmp) / "tables.md").read_text())

    def test_a_sitting_with_no_table_to_render_is_refused_and_its_tables_kept(self):
        """One whose every figure failed, a figure its own check refused after
        every reading among them: rendered, its `tables.md`, which says why it
        holds no table, was written over by an empty one."""
        with tempfile.TemporaryDirectory() as tmp:
            rc, said = self._render(Path(tmp), ["map-only"], ["map-only"])
            self.assertEqual(rc, 2)
            self.assertIn("map-only failed: its legs answered differently", said)
            self.assertEqual((Path(tmp) / "tables.md").read_text(), "as the sitting left it\n")


class ContentFacts(unittest.TestCase):
    """What a sweep reads off an input's contents — `count_saves`'s pair, the
    first `COPY` header's offset and a per-row figure's rows and columns — goes
    into `raw.json`, and a render serves it rather than reading a stand-in."""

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

    def test_a_sweep_keeps_the_profile_in_reported_and_profiles_once(self):
        cfg = config.Config()
        session = self._session(cfg)
        calls: list[str] = []

        def profiled(_stager, name):
            calls.append(name)
            return {"stamp": "s", "rows": 1000, "columns": 16}

        with unittest.mock.patch.object(staging.Stager, "profile", profiled):
            self.assertEqual(session.profile("predicate-terms", "control"), {"rows": 1000, "columns": 16})
            self.assertEqual(session.profile("predicate-terms", "control"), {"rows": 1000, "columns": 16})
        self.assertEqual(calls, ["control"])
        self.assertEqual(
            session.reported["predicate-terms/profile/control"], {"rows": "1000", "columns": "16"}
        )

    def test_a_render_serves_the_sitting_s_profile(self):
        raw = {
            "readings": {},
            "input_sizes": {},
            "runs": [],
            "reported": {"predicate-terms/profile/control": {"rows": "999", "columns": "12"}},
        }
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            self.assertEqual(session.profile("predicate-terms", "control"), {"rows": 999, "columns": 12})
            with self.assertRaisesRegex(KeyError, "row count for 'control'"):
                session.profile("projection-widths", "control")

    def test_every_per_row_renderer_asks_the_session_not_the_stager(self):
        for module in (query, nested, dynfilter, gathering):
            with self.subTest(module=module.__name__):
                src = inspect.getsource(module)
                self.assertIn("session.profile(figure, ", src)
                self.assertNotIn("stager.profile", src)

    def test_a_sitting_that_recorded_neither_is_refused(self):
        raw = {"readings": {}, "input_sizes": {"blocks4000": 4096}, "runs": []}
        with tempfile.TemporaryDirectory() as tmp:
            session = replay.ReplaySession(config.Config(), raw, Path(tmp), lambda _m: None)
            with self.assertRaisesRegex(KeyError, "save count"):
                session.save_count("per-block-quadratic", "blocks4000")
            with self.assertRaisesRegex(KeyError, "first `COPY` header"):
                session.first_copy_offset("preamble-prepass", "blocks4000")


class LegBinaries(unittest.TestCase):
    """What a renderer prints of a leg binary -- the allocator or profile its
    `--version` names -- is kept in `reported` (`Session.recorded`), and a
    render builds, runs and asks nothing: `build_before_sweep` is a no-op and
    `ReplaySession.recorded` serves the sitting's answer or refuses."""

    def _render(self, runner, figure: str, specs, reported: dict, **raw) -> str:
        raw = {
            "readings": {s.key(figure): [1.0] * 5 for s in specs},
            "reported": reported,
            "runs": [],
            "input_sizes": {},
            **raw,
        }
        refused = unittest.mock.Mock(side_effect=AssertionError("a render built or asked a binary"))
        with tempfile.TemporaryDirectory() as tmp, \
                unittest.mock.patch.object(timing.Session, "binary_path", refused), \
                unittest.mock.patch.object(leg_binaries, "binary_allocator", refused), \
                unittest.mock.patch.object(leg_binaries, "binary_profile", refused), \
                unittest.mock.patch.object(host, "run", refused):
            # A render needs no build root (`CONTRIBUTING.md`, "Measurement locations").
            cfg = dataclasses.replace(config.Config(), alloc_build_root=None)
            session = replay.ReplaySession(cfg, raw, Path(tmp), lambda _m: None)
            session.figure_id = figure
            return runner(session)

    def _allocator(self, reported: dict) -> str:
        specs = allocator._allocator_specs(leg_binaries.ALLOCATOR_LEGS[0])
        return self._render(allocator.run_allocator, "allocator", specs, reported)

    def test_a_sweep_asks_each_leg_once_and_keeps_the_answer(self):
        cfg = config.Config()
        session = timing.Session(cfg, staging.Stager(cfg, lambda _m: None), lambda _m: None)
        asked: list[Path] = []
        with unittest.mock.patch.object(
            timing.Session, "binary_path", lambda _s, which: Path(f"/{which}")
        ), unittest.mock.patch.object(
            leg_binaries, "binary_allocator", lambda binary: asked.append(binary) or "system"
        ):
            self.assertEqual(allocator._linked(session, "alloc:system"), "system")
            self.assertEqual(allocator._linked(session, "alloc:system"), "system")
        self.assertEqual(asked, [Path("/alloc:system")])
        self.assertEqual(session.reported["allocator/linked/alloc:system"], {"allocator": "system"})

    def test_allocator_renders_what_each_leg_named(self):
        reported = {
            f"allocator/linked/{allocator._leg_binary(leg, leg_binaries.ALLOCATOR_LEGS[0])}": {"allocator": leg}
            for leg in leg_binaries.ALLOCATOR_LEGS
        }
        body = self._allocator(reported)
        self.assertIn("Every leg was asked what it links against", body)
        self.assertIn(", ".join(f"`{leg}`" for leg in leg_binaries.ALLOCATOR_LEGS), body)
        with self.assertRaisesRegex(KeyError, "allocator for `pgdt`"):
            self._allocator({})

    def test_release_profile_renders_what_each_leg_named(self):
        figure = "release-profile"
        specs = release_profile._release_profile_specs()
        answers = {
            s.key(figure): {"result_rows": "1", "result_first": "100", "result_digest": "ab"}
            for s in specs
            if s.command == shapes.PARALLEL_SCAN
        }
        named = {
            f"{figure}/built-under/{leg}": {"profile": leg} for leg, _ in leg_binaries.PROFILE_LEGS
        }
        body = self._render(release_profile.run_release_profile, figure, specs, {**answers, **named})
        self.assertIn(", ".join(f"`{leg}`" for leg, _ in leg_binaries.PROFILE_LEGS), body)
        with self.assertRaisesRegex(KeyError, "profile for `profile:"):
            self._render(release_profile.run_release_profile, figure, specs, answers)

    def test_rss_attribution_and_xz_decode_build_nothing(self):
        legs = register._attribution_specs()
        specs = [spec for _, small, big in legs for spec in (small, big)]
        rss = {s.key("rss-attribution"): [1024.0] * 3 for s in specs}
        body = self._render(blocks.run_rss_attribution, "rss-attribution", specs, {}, rss=rss)
        self.assertIn("Per block", body)
        specs = xz_decode._decode_specs()
        body = self._render(
            xz_decode.run_xz_decode_scaling,
            "xz-decode-scaling",
            specs,
            {s.key("xz-decode-scaling"): {"delivered": "4096"} for s in specs},
            input_sizes={leg: 1024 for leg, _ in xz_decode.DECODE_LEGS},
        )
        self.assertIn("4.00×", body)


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
