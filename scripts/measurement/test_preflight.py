"""Tests of `measurement.preflight`."""

from __future__ import annotations

import contained
import dataclasses
import os
import release
import inspect
import re
import shlex
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import emit
from measurement import machine_state
from measurement import parsing
from measurement import preflight
from measurement import test_support
from measurement import timing
from measurement.builds import image
from measurement.figures import register
from measurement.test_support import setUpModule, tearDownModule  # noqa: F401 -- stand-in locations
from test_container_runtime import DELEGATED, SYSTEMD_DEFAULT, manager_delegated


def pgdt_elevate_path() -> Path:
    return config.SCRIPTS / "pgdt_elevate.py"


class QuietPreflight(unittest.TestCase):
    """The quiet command and its undo: both or neither, each a program that is
    there, refused before anything runs."""

    def problems(self, quiet: str, unquiet: str) -> list[str]:
        return preflight.quiet_preflight(config.Config(quiet=quiet, unquiet=unquiet))

    def test_both_or_neither_is_no_problem(self):
        self.assertEqual(self.problems("", ""), [])
        self.assertEqual(self.problems("  ", ""), [])
        self.assertEqual(self.problems("true a", "true b"), [])

    def test_one_alone_is_refused_naming_which_is_missing(self):
        (problem,) = self.problems("true", "")
        self.assertIn("PGDT_MEASURE_QUIET is set and PGDT_MEASURE_UNQUIET is not", problem)
        (problem,) = self.problems(" ", "true")
        self.assertIn("PGDT_MEASURE_UNQUIET is set and PGDT_MEASURE_QUIET is not", problem)

    def test_a_command_that_could_not_start_is_refused(self):
        (problem,) = self.problems("true", "/nowhere/unquiet false")
        self.assertIn("PGDT_MEASURE_UNQUIET runs '/nowhere/unquiet'", problem)
        (problem,) = self.problems("true 'open", "true")
        self.assertIn("PGDT_MEASURE_QUIET does not split", problem)


class ApparatusPreflight(unittest.TestCase):
    """The pinned image is the release image's base, so a binary built
    anywhere else may not load in it: before the first reading, `pgdt
    --version` and `peak-rss` around `/bin/true` are started in it, and a
    sweep whose binary does not start there is refused, naming the pin and
    the build that does."""

    LOADER = "/pgdt: /usr/lib/libm.so.6: version `GLIBC_2.45' not found (required by /pgdt)\n"

    def _preflight(self, outcomes):
        """`apparatus_preflight` with each container start answered in turn."""
        started, logged = [], []

        def fake_run(argv, **_kwargs):
            started.append(list(argv))
            code, err = outcomes[len(started) - 1]
            return subprocess.CompletedProcess(argv, code, "", err)

        with unittest.mock.patch.object(subprocess, "run", fake_run), \
                unittest.mock.patch.object(
                    image, "ensure_peak_rss_binary", return_value=Path("/x/peak-rss")
                ):
            problems = preflight.apparatus_preflight(config.Config(), logged.append)
        return problems, started, logged

    def test_both_start_in_the_pinned_image(self):
        problems, started, logged = self._preflight([(0, ""), (0, "maxrss_kib=1024\n")])
        self.assertEqual(problems, [])
        cfg = config.Config()
        self.assertEqual([argv[-2:] for argv in started],
                         [["/pgdt", "--version"], [parsing.PEAK_RSS, "/bin/true"]])
        for argv in started:
            with self.subTest(argv=argv):
                self.assertIn(cfg.image, argv)
                self.assertIn(f"{cfg.bin_pgdt}:/pgdt:ro", argv)
                self.assertIn(f"/x/peak-rss:{parsing.PEAK_RSS}:ro", argv)
        # The floor is logged, and it is no reading of any figure.
        self.assertTrue(any("1.00 MiB" in line and "never published" in line for line in logged))

    def test_a_binary_the_image_cannot_load_is_refused_naming_the_pin(self):
        problems, _, _ = self._preflight([(127, self.LOADER), (0, "maxrss_kib=1024\n")])
        self.assertEqual(len(problems), 1)
        self.assertIn(config.Config().image, problems[0])
        self.assertIn("GLIBC_2.45", problems[0])
        self.assertIn("release image", problems[0])
        self.assertIn("PGDT_MEASURE_BIN", problems[0])

    def test_a_wrapper_that_reports_nothing_is_refused(self):
        problems, _, _ = self._preflight([(0, ""), (0, "")])
        self.assertEqual(len(problems), 1)
        self.assertIn("peak-rss", problems[0])

    def test_a_wrapper_that_cannot_be_built_is_a_problem_not_a_crash(self):
        refused = RuntimeError("the release image's build of peak-rss exited 101")
        with unittest.mock.patch.object(image, "ensure_peak_rss_binary", side_effect=refused):
            problems = preflight.apparatus_preflight(config.Config(), lambda _m: None)
        self.assertEqual(len(problems), 1)
        self.assertIn("exited 101", problems[0])

    def test_a_dry_run_starts_nothing(self):
        with unittest.mock.patch.object(subprocess, "run") as started:
            problems = preflight.apparatus_preflight(config.Config(dry_run=True), lambda _m: None)
        self.assertEqual(problems, [])
        started.assert_not_called()

    def test_the_sweep_refuses_before_its_first_reading(self):
        # Among the problems `emit` refuses on before anything is run.
        source = inspect.getsource(emit.emit)
        self.assertIn("problems += preflight.apparatus_preflight(cfg, log)", source)
        self.assertLess(
            source.index("apparatus_preflight(cfg, log)"), source.index("Session(cfg, stager")
        )


class CpusetPreflight(unittest.TestCase):
    """A sitting pinning legs is refused before its first reading where the
    runtime cannot honour `--cpuset-cpus`, and one pinning none never asks."""

    def test_a_pinning_sitting_on_a_rootless_runtime_without_cpuset_is_refused(self):
        for pin in ("on", "alternate"):
            with self.subTest(pin=pin), manager_delegated(SYSTEMD_DEFAULT):
                (problem,) = preflight.cpuset_preflight(config.Config(container="podman", pin_cpus=pin))
                self.assertIn(f"--pin-cpus {pin}", problem)
                self.assertIn("python3 scripts/machine_setup.py apply", problem)

    def test_a_runtime_that_honours_one_or_a_sitting_pinning_nothing_passes(self):
        with manager_delegated(DELEGATED):
            self.assertEqual(preflight.cpuset_preflight(config.Config(container="podman", pin_cpus="on")), [])
        with manager_delegated(SYSTEMD_DEFAULT):
            self.assertEqual(preflight.cpuset_preflight(config.Config(container="sudo nerdctl", pin_cpus="on")), [])
            self.assertEqual(preflight.cpuset_preflight(config.Config(container="podman", pin_cpus="off")), [])

    def test_a_build_the_release_image_refuses_is_a_problem_not_a_crash(self):
        refused = release.ReleaseError("the run is not started: it leaves the host 1 physical core(s)")
        with unittest.mock.patch.object(image, "ensure_peak_rss_binary", side_effect=refused):
            (problem,) = preflight.apparatus_preflight(config.Config(), lambda _m: None)
        self.assertIn("not started", problem)
        with unittest.mock.patch.object(image, "ensure_count_instructions_binary", side_effect=refused):
            (problem,) = preflight.counter_preflight(config.Config(), lambda _m: None)
        self.assertIn("not started", problem)

    def test_the_sweep_refuses_before_its_first_reading(self):
        source = inspect.getsource(emit.emit)
        self.assertIn("problems += preflight.cpuset_preflight(cfg)", source)
        self.assertLess(source.index("cpuset_preflight(cfg)"), source.index("Session(cfg, stager"))


class ElevationPreflight(unittest.TestCase):
    """The helper's `identity`, run as every elevation is before the first
    reading: refused where it does not run only if a selected regime drops
    the page cache, and refused as a stale copy wherever it runs. The helper
    runs here as the user, `PGDT_MEASURE_SUDO` this interpreter; a failing
    elevation is `PGDT_MEASURE_SUDO=false`, as `sudo -n` asking for a
    password fails."""

    FAILING = dict(sudo="false", elevate=pgdt_elevate_path())

    def cfg(self, helper: Path = pgdt_elevate_path(), **kw) -> config.Config:
        return config.Config(sudo=shlex.quote(sys.executable), elevate=helper, **kw)

    @staticmethod
    def selection(drops: bool) -> list:
        """Every registered figure whose regimes do, or all do not, drop the
        page cache."""
        found = [fig for fig in register.FIGURES if preflight.drops_caches([fig]) == drops]
        assert found, drops
        return found

    def test_the_committed_helper_passes_and_is_named(self):
        for required in (True, False):
            logged = []
            self.assertEqual(preflight.elevation_preflight(self.cfg(), logged.append, required), [])
            self.assertIn("the committed helper", logged[-1])

    def test_a_stale_installed_copy_is_refused_naming_apply_required_or_not(self):
        with tempfile.TemporaryDirectory() as tmp:
            stale = Path(tmp) / "pgdt-elevate"
            stale.write_text(pgdt_elevate_path().read_text() + "# an older copy\n")
            for required in (True, False):
                with self.subTest(required=required):
                    (problem,) = preflight.elevation_preflight(self.cfg(stale), lambda _m: None, required)
                    self.assertIn(f"{stale} is not the committed scripts/pgdt_elevate.py", problem)
                    self.assertIn("python3 scripts/machine_setup.py apply", problem)

    def test_a_cold_selection_whose_elevation_fails_is_refused_naming_the_kit(self):
        figures = self.selection(drops=True)
        self.assertIn("cold", {token for fig in figures for token in fig.stage.split("+")})
        cfg = config.Config(**self.FAILING)
        (problem,) = preflight.elevation_preflight(cfg, lambda _m: None, preflight.drops_caches(figures))
        self.assertIn("identity` failed (exit 1", problem)
        self.assertIn("python3 scripts/machine_setup.py apply", problem)
        self.assertIn("PGDT_MEASURE_ELEVATE=/usr/local/libexec/pgdt-elevate", problem)

    def test_a_warm_selection_whose_elevation_fails_goes_on_its_knobs_not_read(self):
        # As the 2026-12-24 sitting did: warm figures under a `sudo -n` that
        # asks for a password, the knobs recorded as not read.
        figures = self.selection(drops=False)
        cfg = config.Config(**self.FAILING)
        logged = []
        self.assertEqual(preflight.elevation_preflight(cfg, logged.append, preflight.drops_caches(figures)), [])
        self.assertIn("the sitting goes on", logged[-1])
        state = machine_state.llc_balancing(cfg.elevation)
        self.assertEqual(state["knobs"], {})
        self.assertIn("not read", state["error"])

    def test_a_helper_that_is_not_there_is_refused_only_where_required(self):
        cfg = config.Config(sudo="", elevate=Path("/nonexistent/pgdt-elevate"))
        (problem,) = preflight.elevation_preflight(cfg, lambda _m: None, True)
        self.assertIn("did not start", problem)
        self.assertEqual(preflight.elevation_preflight(cfg, lambda _m: None, False), [])

    def test_only_a_regime_dropping_the_page_cache_requires_it(self):
        for fig in register.FIGURES:
            regimes = [t for t in fig.stage.split("+") if t not in machine_state.NON_REGIME_STAGES]
            with self.subTest(figure=fig.id):
                self.assertEqual(
                    preflight.drops_caches([fig]),
                    any(machine_state.regime_spec(t).drops_caches for t in regimes),
                )
        self.assertFalse(preflight.drops_caches([]))

    def test_a_dry_run_elevates_nothing_and_says_what_it_would_run(self):
        logged = []
        with unittest.mock.patch.object(subprocess, "run") as started:
            problems = preflight.elevation_preflight(config.Config(dry_run=True), logged.append, True)
        self.assertEqual(problems, [])
        started.assert_not_called()
        self.assertIn(f"`{shlex.join([*config.Config().elevation, 'identity'])}` not run", logged[0])

    def test_the_sweep_refuses_before_its_first_reading_on_what_it_selected(self):
        source = inspect.getsource(emit.emit)
        self.assertIn(
            "problems += preflight.elevation_preflight(cfg, log, preflight.drops_caches(figures))", source
        )
        self.assertLess(source.index("elevation_preflight(cfg, log"), source.index("Session(cfg, stager"))


class Elevation(unittest.TestCase):
    """Every elevation is `PGDT_MEASURE_SUDO`, then `PGDT_MEASURE_ELEVATE`,
    then one of the helper's actions: none is shell text."""

    def test_the_default_is_the_committed_helper_through_sudo(self):
        env = {k: v for k, v in os.environ.items() if k not in ("PGDT_MEASURE_SUDO", "PGDT_MEASURE_ELEVATE")}
        ran = subprocess.run(
            [sys.executable, "-c", "from measurement import config; print(config.Config().elevation)"],
            cwd=config.SCRIPTS, env=env, capture_output=True, text=True,
        )  # fmt: skip
        self.assertEqual(ran.stdout.strip(), repr(["sudo", str(pgdt_elevate_path())]), ran.stderr)

    def test_the_prefix_is_split_and_the_helper_follows_it(self):
        cfg = config.Config(sudo="sudo -n", elevate=Path("/usr/local/libexec/pgdt-elevate"))
        self.assertEqual(cfg.elevation, ["sudo", "-n", "/usr/local/libexec/pgdt-elevate"])

    def test_a_dry_run_drop_caches_names_the_action(self):
        cfg = config.Config(dry_run=True)
        logged = []
        session = timing.Session.__new__(timing.Session)
        session.cfg, session.log = cfg, logged.append
        session.drop_caches()
        self.assertEqual(logged, ["  [dry-run] " + shlex.join([*cfg.elevation, "drop-caches"])])

    def test_no_harness_module_elevates_through_a_shell(self):
        for module in test_support.harness_modules():
            source = inspect.getsource(module)
            with self.subTest(module=module.__name__):
                self.assertNotIn("drop_caches'", source)
                self.assertNotIn("sudo) +", source)
                self.assertNotIn("cfg.sudo}", source)
                self.assertNotIn("cfg.sudo)", source)


class MemoryPreflight(unittest.TestCase):
    """Each container a figure's legs run in is held to the ceiling
    `contained.py` holds its own `--memory` to, before the first reading."""

    #: The machine the register is taken on: `MemTotal`, 31.26 GiB.
    HOST = 32_773_996 * 1024

    def _figure(self, memory):
        return dataclasses.replace(register.FIGURES_BY_ID["long-line-resident"], memory=memory)

    def test_a_figure_s_container_past_half_the_machine_is_refused_by_name(self):
        problems = preflight.memory_preflight(config.Config(), [self._figure("16g")], self.HOST)
        self.assertEqual(len(problems), 1)
        self.assertIn("long-line-resident's container 16g", problems[0])
        self.assertIn(f"{contained.MAX_FRACTION:.0%}", problems[0])

    def test_one_under_half_passes(self):
        self.assertEqual(
            preflight.memory_preflight(config.Config(), [self._figure("15g")], self.HOST), []
        )

    def test_the_sweep_s_own_container_is_held_too(self):
        problems = preflight.memory_preflight(
            config.Config(memory="20g"), [self._figure(None)], self.HOST
        )
        self.assertEqual(len(problems), 1)
        self.assertIn("PGDT_MEASURE_MEMORY", problems[0])

    def test_a_leg_s_own_container_past_half_the_machine_is_refused_by_name(self):
        figure = dataclasses.replace(register.FIGURES_BY_ID["reserve"], leg_memory=("1g", "17g"))
        problems = preflight.memory_preflight(config.Config(), [figure], self.HOST)
        self.assertEqual(len(problems), 1)
        self.assertIn("a reserve leg's own container 17g", problems[0])

    def test_every_figure_fits_the_register_s_machine(self):
        # Every container a figure or one of its legs states runs on the machine its table is
        # taken on; `long-line-resident`'s is the largest.
        self.assertEqual(
            preflight.memory_preflight(config.Config(), register.EVERY_FIGURE, self.HOST), []
        )

    def test_the_sweep_refuses_before_its_first_reading(self):
        source = inspect.getsource(emit.emit)
        self.assertIn("problems += preflight.memory_preflight(cfg, figures, contained.machine_bytes())", source)
        self.assertLess(
            source.index("memory_preflight(cfg, figures"), source.index("Session(cfg, stager")
        )


class MountPreflight(unittest.TestCase):
    """A container reads its mounts from the runtime's mount namespace, not
    the harness's, so before the first reading a nonce is written into each
    staging directory and read back inside a container: a directory whose
    probe the container does not see is refused, naming it."""

    def _preflight(self, dirs, hidden=(), code=0):
        """`mount_preflight` over `dirs`, the container answering by reading
        each mounted probe off the host — except under `hidden`, which it
        sees as another namespace's copy would: without the probe."""
        started = []

        def fake_run(argv, **_kwargs):
            started.append(list(argv))
            mounts = [a.split(":")[0] for a, prev in zip(argv[1:], argv) if prev == "-v"]
            name = re.search(r"cat /probe/0/(\S+)", argv[-1]).group(1)
            lines = [
                "" if Path(m) in hidden else (Path(m) / name).read_text() for m in mounts
            ]
            return subprocess.CompletedProcess(argv, code, "\n".join(lines) + "\n", "no such image")

        with unittest.mock.patch.object(subprocess, "run", fake_run):
            problems = preflight.mount_preflight(config.Config(), dirs)
        return problems, started

    def test_directories_the_container_sees_pass_and_keep_no_probe(self):
        with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
            dirs = [Path(a), Path(b), Path(a)]
            problems, started = self._preflight(dirs)
            self.assertEqual(problems, [])
            self.assertEqual(len(started), 1, "one container start for every directory")
            self.assertIn(config.Config().image, started[0])
            self.assertEqual(sum(arg == "-v" for arg in started[0]), 2, "each directory once")
            self.assertEqual(list(Path(a).iterdir()) + list(Path(b).iterdir()), [])

    def test_a_directory_the_container_sees_another_copy_of_is_refused(self):
        with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
            problems, _ = self._preflight([Path(a), Path(b)], hidden={Path(b)})
            self.assertEqual(len(problems), 1)
            self.assertIn(b, problems[0])
            self.assertIn("private /tmp or /var/tmp", problems[0])
            self.assertEqual(list(Path(b).iterdir()), [], "the probe is removed either way")

    def test_a_probe_that_cannot_start_is_one_problem(self):
        with tempfile.TemporaryDirectory() as a:
            problems, _ = self._preflight([Path(a)], code=125)
            self.assertEqual(len(problems), 1)
            self.assertIn("exit 125", problems[0])

    def test_a_dry_run_starts_nothing(self):
        with unittest.mock.patch.object(subprocess, "run") as started:
            problems = preflight.mount_preflight(config.Config(dry_run=True), [Path("/nonexistent")])
        self.assertEqual(problems, [])
        started.assert_not_called()

    def test_the_sweep_probes_every_staging_area_before_its_first_reading(self):
        source = inspect.getsource(emit.emit)
        for area in ("cfg.cache_dir", "cfg.warm_dir", "cfg.nvme_dir"):
            self.assertIn(area, source[source.index("mount_preflight("):])
        self.assertLess(source.index("mount_preflight("), source.index("Session(cfg, stager"))


if __name__ == "__main__":
    unittest.main()
