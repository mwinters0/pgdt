"""Tests for container_runtime.py: what a runtime's `--version` says it is,
which runtimes are rootless, and what a run, a user and an `exec` are given on
each. No test asks a real runtime: each answers through a fake `subprocess.run`
or by its own name (`by_name`).

A test module that builds a container run imports `setUpModule` and
`tearDownModule` from here, so every runtime it names is taken for what its
name says rather than asked, and the one it reads unnamed is `docker`: the
suite reads the same on a host whose `docker` is podman's shim, or whose
`PGDT_CONTAINER` names another, as on one with Docker's.
"""

from __future__ import annotations

import contextlib
import io
import os
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import container_runtime as cr

SCRIPTS = Path(__file__).resolve().parent

#: The probe itself, held before `setUpModule` stands in for it.
PROBE = cr.probe

#: The variables the one variable replaced, spelled so this file names neither.
RETIRED = tuple(f"PGDT_{part}_CONTAINER" for part in ("RELEASE", "MEASURE"))


def by_name(command: tuple[str, ...]) -> cr.Runtime:
    """The runtime `command` is, as its last word names it, run by a user
    other than root: `docker` Docker's, `podman` podman's."""
    return cr.identify(command, f"{os.path.basename(command[-1])} version 0", 1000)


_STANDING: list[unittest.mock._patch] = []


def setUpModule() -> None:
    """Stand in for `probe` with `by_name`, and for the machine's runtime with
    `docker`, while a module runs."""
    for patch in (
        unittest.mock.patch.object(cr, "probe", by_name),
        unittest.mock.patch.object(cr, "CONTAINER", "docker"),
    ):
        patch.start()
        _STANDING.append(patch)


def tearDownModule() -> None:
    while _STANDING:
        _STANDING.pop().stop()


@contextlib.contextmanager
def answering(stdout: str = "", returncode: int = 0, raises: BaseException | None = None):
    """`subprocess.run` answering every call so, the calls recorded, and the
    probe's cache empty either side."""
    calls: list[list[str]] = []

    def fake(argv, **_kwargs):
        calls.append(list(argv))
        if raises is not None:
            raise raises
        return subprocess.CompletedProcess(argv, returncode, stdout=stdout, stderr="")

    PROBE.cache_clear()
    try:
        with unittest.mock.patch.object(cr.subprocess, "run", fake):
            yield calls
    finally:
        PROBE.cache_clear()


class Identify(unittest.TestCase):
    def test_each_runtime_is_read_off_its_version_line(self):
        for version, engine in (
            ("podman version 6.2.1\n", "podman"),
            ("Docker version 27.3.1, build ce12230\n", "docker"),
            ("nerdctl version 2.0.0\n", "nerdctl"),
            ("", None),
            ("ctr github.com/containerd/containerd v2.0.0\n", None),
        ):
            with self.subTest(version=version):
                self.assertEqual(cr.identify(["x"], version, 1000).engine, engine)

    def test_a_docker_that_answers_podman_is_podman(self):
        self.assertEqual(cr.identify(["docker"], "podman version 6.2.1\n", 1000), cr.Runtime("podman", True))

    def test_podman_or_nerdctl_run_by_the_user_unelevated_is_rootless_and_nothing_else_is(self):
        cases = [
            (["podman"], "podman", 1000, True),
            (["/usr/bin/podman"], "podman", 1000, True),
            (["nerdctl"], "nerdctl", 1000, True),
            (["podman"], "podman", 0, False),
            (["sudo", "podman"], "podman", 1000, False),
            (["sudo", "nerdctl"], "nerdctl", 1000, False),
            (["/usr/bin/sudo", "-n", "nerdctl"], "nerdctl", 1000, False),
            (["docker"], "Docker", 1000, False),
            (["docker"], "", 1000, False),
        ]
        for command, name, euid, rootless in cases:
            with self.subTest(command=command, euid=euid):
                self.assertEqual(cr.identify(command, f"{name} version 1", euid).rootless, rootless)


class Probe(unittest.TestCase):
    def test_it_asks_the_version_once_a_command_line(self):
        with answering("podman version 6.2.1\n") as calls:
            self.assertEqual(PROBE(("docker",)).engine, "podman")
            self.assertEqual(PROBE(("docker",)).engine, "podman")
            PROBE(("sudo", "nerdctl"))
        self.assertEqual(calls, [["docker", "--version"], ["sudo", "nerdctl", "--version"]])

    def test_a_runtime_that_does_not_answer_is_none_and_rootful(self):
        for kwargs in ({"returncode": 1, "stdout": "podman version 6.2.1\n"},
                       {"raises": FileNotFoundError("docker")},
                       {"raises": subprocess.TimeoutExpired("docker", 1)}):  # fmt: skip
            with self.subTest(**{k: repr(v) for k, v in kwargs.items()}), answering(**kwargs):
                self.assertEqual(PROBE(("docker",)), cr.Runtime(None, False))

    def test_nothing_is_asked_at_import(self):
        ran = subprocess.run(
            [sys.executable, "-c", "import sys, subprocess\n"
             "subprocess.run = lambda *a, **k: sys.exit('asked')\n"
             "import container_runtime"],
            cwd=SCRIPTS, capture_output=True, text=True,
        )  # fmt: skip
        self.assertEqual(ran.returncode, 0, ran.stderr)


class Arguments(unittest.TestCase):
    """Each runtime by its name (`setUpModule`), unless a test says otherwise."""

    def test_a_run_on_podman_is_unlabelled_and_on_nothing_else(self):
        self.assertEqual(cr.run_argv(["podman"]), ["podman", "run", "--security-opt", "label=disable"])
        self.assertEqual(
            cr.run_argv(["sudo", "podman"]), ["sudo", "podman", "run", "--security-opt", "label=disable"]
        )
        self.assertEqual(cr.run_argv(["docker"]), ["docker", "run"])
        self.assertEqual(cr.run_argv(["nerdctl"]), ["nerdctl", "run"])

    def test_a_rootless_podman_keeps_the_user_s_id_and_no_other_runtime_is_told_to(self):
        self.assertEqual(cr.user_args(["podman"], 1000, 100), ["--user", "1000:100", "--userns=keep-id"])
        self.assertEqual(cr.user_args(["/usr/bin/podman"], 1000, 100)[-1], "--userns=keep-id")
        for rootful in (["docker"], ["sudo", "nerdctl"], ["sudo", "podman"], ["nerdctl"]):
            with self.subTest(rootful=rootful):
                self.assertEqual(cr.user_args(rootful, 1000, 100), ["--user", "1000:100"])
        with unittest.mock.patch.object(cr, "probe", lambda c: cr.identify(c, "podman version 6", 0)):
            self.assertEqual(cr.user_args(["podman"], 0, 0), ["--user", "0:0"])

    def test_an_exec_is_container_root_under_a_rootless_runtime_and_the_user_elsewhere(self):
        self.assertEqual(cr.exec_user(["podman"], 1000, 100), "0:0")
        self.assertEqual(cr.exec_user(["nerdctl"], 1000, 100), "0:0")
        for rootful in (["docker"], ["sudo", "nerdctl"], ["sudo", "podman"]):
            with self.subTest(rootful=rootful):
                self.assertEqual(cr.exec_user(rootful, 1000, 100), "1000:100")
        self.assertEqual(cr.exec_user(["docker"]), f"{os.getuid()}:{os.getgid()}")

    def test_sudo_nerdctl_is_given_what_it_was_before_the_probe(self):
        with answering("nerdctl version 2.0.0\n"), unittest.mock.patch.object(cr, "probe", PROBE):
            self.assertEqual(cr.run_argv(["sudo", "nerdctl"]), ["sudo", "nerdctl", "run"])
            self.assertEqual(cr.user_args(["sudo", "nerdctl"], 1000, 100), ["--user", "1000:100"])
            self.assertEqual(cr.exec_user(["sudo", "nerdctl"], 1000, 100), "1000:100")

    def test_every_run_the_scripts_build_takes_the_runtime_s_arguments(self):
        import contained
        import release
        import release_ci
        import release_container
        from measurement import config

        with tempfile.TemporaryDirectory() as tmp:
            runs = {
                "release.run_in_image": release.run_in_image(["podman"], "t", ["suite"], state=Path(tmp)),
                "contained.argv": contained.argv(["true"], image="img", container=["podman"]),
                "release_ci.smoke_argv": release_ci.smoke_argv(
                    ["podman"], "base", 1000, 100, Path("/b"), Path("/d"), ["parse"]
                ),
                "release_container.smoke_image_argv": release_container.smoke_image_argv(
                    ["podman"], "amd64", "img", 1000, 100, Path("/d"), ["parse"]
                ),
                "Config.run_argv": config.Config(container="podman").run_argv(),
            }
        for name, argv in runs.items():
            with self.subTest(name):
                self.assertEqual(argv[:4], ["podman", "run", "--security-opt", "label=disable"])
                if "--user" in argv:
                    self.assertIn("--userns=keep-id", argv)


class Variable(unittest.TestCase):
    def read(self, env: dict[str, str]) -> str:
        clean = {k: v for k, v in os.environ.items() if k != cr.VARIABLE and k not in RETIRED}
        ran = subprocess.run(
            [sys.executable, "-c", "import container_runtime; print(container_runtime.CONTAINER)"],
            cwd=SCRIPTS, env={**clean, **env}, capture_output=True, text=True, check=True,
        )  # fmt: skip
        return ran.stdout.strip()

    def test_one_variable_names_the_runtime_and_docker_is_its_default(self):
        self.assertEqual(self.read({}), "docker")
        self.assertEqual(self.read({cr.VARIABLE: "sudo nerdctl"}), "sudo nerdctl")
        self.assertEqual(cr.container(), cr.CONTAINER.split())

    def test_the_retired_variables_are_read_nowhere(self):
        self.assertEqual(self.read(dict.fromkeys(RETIRED, "podman")), "docker")
        tree = SCRIPTS.parent
        named = [
            str(path.relative_to(tree))
            for path in [*SCRIPTS.rglob("*.py"), *(tree / ".github").rglob("*.yml"), tree / "CONTRIBUTING.md"]
            if ".venv" not in path.parts and any(name in path.read_text() for name in RETIRED)
        ]
        self.assertEqual(named, [])


class Main(unittest.TestCase):
    def test_it_prints_the_runtime_and_what_a_run_is_given(self):
        out = io.StringIO()
        with unittest.mock.patch.object(cr, "probe", by_name), \
                unittest.mock.patch.object(cr, "CONTAINER", "podman"), contextlib.redirect_stdout(out):
            self.assertEqual(cr.main([]), 0)
        text = out.getvalue()
        self.assertIn("engine podman, rootless\n", text)
        self.assertIn("run podman run --security-opt label=disable\n", text)
        self.assertIn("exec --user 0:0\n", text)


if __name__ == "__main__":
    unittest.main()
