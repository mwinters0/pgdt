"""Tests for container_runtime.py: what a runtime's `--version` says it is,
which runtimes are rootless, what a run, a user and an `exec` are given on
each, that every image the scripts and the Dockerfiles name but
`EXEMPT_UNTIL_P53`'s is named in full, and that no script starts a container
another way. No test asks a real runtime: each answers through a fake
`subprocess.run` or by its own name (`by_name`).

Nor does any read the host's cgroup tree: `honours_cpuset` reads a fake one,
written under a temporary directory (`cgroup_tree`).

A test module that builds a container run imports `setUpModule` and
`tearDownModule` from here, so every runtime it names is taken for what its
name says rather than asked, the one it reads unnamed is `docker`, and the
invoking user's manager is delegated `cpuset`: the suite reads the same on a
host whose `docker` is podman's shim, whose `PGDT_CONTAINER` names another, or
whose rootless runtime is refused a cpuset, as on one with Docker's.
"""

from __future__ import annotations

import ast
import contextlib
import io
import os
import re
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import container_runtime as cr
import memory_limits

SCRIPTS = Path(__file__).resolve().parent

#: A string literal that is a pulled image's reference: an image name of
#: ours, then a tag with a digit in it, a digest, or both. A bare name or a
#: tag without a digit is not read, so neither the `postgres` user nor
#: `postgres:postgres`, an owner, is taken for one.
IMAGE_LITERAL = re.compile(
    r"^(?:[a-z0-9.:-]+/)*(?:postgres|debian|fedora|ubuntu|alpine|busybox|timescaledb[a-z-]*|buildkit)"
    r"(?::[A-Za-z0-9._-]*[0-9][A-Za-z0-9._-]*(?:@sha256:[0-9a-f]{64})?|@sha256:[0-9a-f]{64})$"
)

#: Exempt until P53's sitting, with `config.register_image()`, which reads
#: `release/Dockerfile`'s base: each sitting before it builds its baseline from
#: 4a9aa2d5, and `checkout.image_refusal` refuses a baseline whose
#: `release/Dockerfile` differs from the tree's by a byte. The container's base
#: is read by the same pattern (`release_container.check_codenames`), so the two
#: FROM lines move together, then.
EXEMPT_UNTIL_P53 = frozenset({"release/Dockerfile", "release/container/Dockerfile"})

#: The probe itself, held before `setUpModule` stands in for it.
PROBE = cr.probe

#: The variables the one variable replaced, spelled so this file names neither.
RETIRED = tuple(f"PGDT_{part}_CONTAINER" for part in ("RELEASE", "MEASURE"))


def by_name(command: tuple[str, ...]) -> cr.Runtime:
    """The runtime `command` is, as its last word names it, run by a user
    other than root: `docker` Docker's, `podman` podman's."""
    return cr.identify(command, f"{os.path.basename(command[-1])} version 0", 1000)


#: What `run_argv` gives every run, on any runtime.
SCORE = ["--oom-score-adj", str(memory_limits.OOM_SCORE_ADJ)]

#: A delegation holding no `cpuset`, as systemd's own default holds none.
SYSTEMD_DEFAULT = "cpu io memory pids"
#: What the drop-in delegates.
DELEGATED = "cpuset cpu io memory pids"


def cgroup_tree(root: Path, controllers: str | None, uid: int | None = None) -> Path:
    """A cgroup hierarchy under `root` whose user `uid` (the invoking one
    unless named) has a manager delegated `controllers`, or none at all where
    `None`."""
    if controllers is not None:
        uid = os.getuid() if uid is None else uid
        manager = root / "user.slice" / f"user-{uid}.slice" / f"user@{uid}.service"
        manager.mkdir(parents=True, exist_ok=True)
        (manager / "cgroup.controllers").write_text(controllers + "\n")
    return root


_STANDING: list[unittest.mock._patch] = []
_TREES: list[tempfile.TemporaryDirectory] = []


def setUpModule() -> None:
    """Stand in for `probe` with `by_name`, for the machine's runtime with
    `docker`, for the cgroup tree with one delegating `cpuset`, and for the
    host's room with a tebibyte (`memory_limits.host_room`), while a module
    runs."""
    tree = tempfile.TemporaryDirectory()
    _TREES.append(tree)
    for patch in (
        unittest.mock.patch.object(cr, "probe", by_name),
        unittest.mock.patch.object(cr, "CONTAINER", "docker"),
        unittest.mock.patch.object(cr, "CGROUP_ROOT", cgroup_tree(Path(tree.name), DELEGATED)),
        unittest.mock.patch.object(memory_limits, "host_room", return_value=1024**4),
    ):
        patch.start()
        _STANDING.append(patch)


def tearDownModule() -> None:
    while _STANDING:
        _STANDING.pop().stop()
    while _TREES:
        _TREES.pop().cleanup()


@contextlib.contextmanager
def manager_delegated(controllers: str | None):
    """The invoking user's manager delegated `controllers` (none where
    `None`) for the block: a fake tree standing in for `CGROUP_ROOT`."""
    with tempfile.TemporaryDirectory() as tmp, \
            unittest.mock.patch.object(cr, "CGROUP_ROOT", cgroup_tree(Path(tmp), controllers)):
        yield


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

    def test_a_runtime_that_does_not_answer_is_none_and_rootful_and_said_so_once(self):
        missing = FileNotFoundError(2, "No such file or directory", "docker")
        for kwargs, why in (({"returncode": 125, "stdout": "podman version 6.2.1\n"}, "exited 125"),
                            ({"raises": missing}, "could not be run (No such file or directory)"),
                            ({"raises": subprocess.TimeoutExpired("docker", 1)},
                             f"did not answer in {cr.PROBE_SECONDS}s")):  # fmt: skip
            err = io.StringIO()
            with self.subTest(why), answering(**kwargs), contextlib.redirect_stderr(err):
                self.assertEqual(PROBE(("sudo", "docker")), cr.Runtime(None, False))
                self.assertEqual(PROBE(("sudo", "docker")), cr.Runtime(None, False))
                self.assertEqual(
                    err.getvalue(),
                    f"container_runtime: `sudo docker --version` {why}; the runtime is taken"
                    " as rootful and given no arguments of its own\n",
                )

    def test_a_runtime_that_answers_is_not_remarked_on(self):
        err = io.StringIO()
        with answering("podman version 6.2.1\n"), contextlib.redirect_stderr(err):
            PROBE(("podman",))
        self.assertEqual(err.getvalue(), "")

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
        unlabelled = ["--security-opt", "label=disable"]
        self.assertEqual(cr.run_argv(["podman"]), ["podman", "run", *unlabelled, *SCORE])
        self.assertEqual(cr.run_argv(["sudo", "podman"]), ["sudo", "podman", "run", *unlabelled, *SCORE])
        self.assertEqual(cr.run_argv(["docker"]), ["docker", "run", *SCORE])
        self.assertEqual(cr.run_argv(["nerdctl"]), ["nerdctl", "run", *SCORE])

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
            self.assertEqual(cr.run_argv(["sudo", "nerdctl"]), ["sudo", "nerdctl", "run", *SCORE])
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
                self.assertEqual(argv[:6], cr.run_argv(["podman"]))
                self.assertEqual(argv.count("--oom-score-adj"), 1)
                if "--user" in argv:
                    self.assertIn("--userns=keep-id", argv)


def bare_starts(source: str) -> list[int]:
    """The lines of `source` starting a container without `run_argv`: an argv
    whose `run` or `create` follows a runtime unpacked or joined ahead of it,
    and a string, no docstring, in which a runtime's own name is followed by
    either, or one formatted in by either and an option or a value."""
    tree = ast.parse(source)
    documents = {id(node.value) for node in ast.walk(tree) if isinstance(node, ast.Expr)}
    starts = ("run", "create")

    def is_start(node: ast.expr) -> bool:
        return isinstance(node, ast.Constant) and node.value in starts

    found = set()
    for node in ast.walk(tree):
        if isinstance(node, (ast.List, ast.Tuple)):
            for before, word in zip(node.elts, node.elts[1:]):
                named = isinstance(before, ast.Constant) and before.value in cr.ENGINES
                if is_start(word) and (named or isinstance(before, ast.Starred)):
                    found.add(word.lineno)
        elif isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
            if isinstance(node.right, (ast.List, ast.Tuple)) and node.right.elts and is_start(node.right.elts[0]):
                found.add(node.right.lineno)
        elif isinstance(node, ast.JoinedStr):
            for before, word in zip(node.values, node.values[1:]):
                if isinstance(before, ast.FormattedValue) and isinstance(word, ast.Constant) \
                        and re.match(r" (?:run|create) (?:-|$)", word.value):
                    found.add(word.lineno)
        elif isinstance(node, ast.Constant) and isinstance(node.value, str) and id(node) not in documents:
            if re.search(rf"\b(?:{'|'.join(sorted(cr.ENGINES))}) (?:run|create) ", node.value):
                found.add(node.lineno)
    return sorted(found)


class Score(unittest.TestCase):
    """Every container the scripts start states the score that has it killed
    before the session (`docs/design/decisions.md`, "D329"): `run_argv` gives
    it, and nothing starts one without `run_argv`. No script is exempt."""

    def test_a_start_without_run_argv_is_found_however_it_is_spelled(self):
        for line in (
            '[*container, "run", "--rm"]',
            '[*self.cfg.container_argv(), "create", "img"]',
            'RUNTIME + ["run", "-d"]',
            '["sudo", "nerdctl", "run", "img"]',
            'f"{runtime} run --rm {image}"',
            'f"{runtime} run {image}"',
            'x = "sudo nerdctl run --rm img"',
        ):
            with self.subTest(line=line):
                self.assertEqual(bare_starts(line), [1])

    def test_what_starts_no_container_of_ours_is_passed(self):
        for line in (
            '[*container_runtime.run_argv(container), "--rm"]',
            '["uv", "run", "x.py"]',
            '[*container, "exec", name]',
            '[*container, "buildx", "create", "--name", "b"]',
            'run_in_image(container, tag, ["run", "--cwd=."])',
            'f"{runtime} inspect {name}"',
            'f"{names} run after the suite"',
            '"""`docker run --rm` is how."""',
        ):
            with self.subTest(line=line):
                self.assertEqual(bare_starts(line), [])

    def test_no_script_starts_a_container_without_it(self):
        found = {}
        for path in SCRIPTS.rglob("*.py"):
            if ".venv" in path.parts or path.name.startswith("test_"):
                continue
            if lines := bare_starts(path.read_text()):
                found[path.relative_to(SCRIPTS).as_posix()] = len(lines)
        self.assertEqual(found, {"container_runtime.py": 1}, "`run_argv` alone starts one")


class Images(unittest.TestCase):
    """Every image a run pulls is named in full, but for
    `EXEMPT_UNTIL_P53`'s (the module docstring)."""

    def test_a_name_is_qualified_where_its_first_component_is_a_host(self):
        for image, full in (
            ("docker.io/library/postgres:18.7-trixie", True),
            ("docker.io/timescale/timescaledb-ha:pg18.6-ts2.31.0", True),
            ("ghcr.io/owner/pgdt@sha256:" + "0" * 64, True),
            ("localhost:5000/pgdt", True),
            ("localhost/pgdt-release:abc", True),
            ("postgres:18.7-trixie", False),
            ("library/postgres:18.7-trixie", False),
            ("timescale/timescaledb-ha:pg18.6-ts2.31.0", False),
            ("debian:trixie@sha256:" + "0" * 64, False),
        ):
            with self.subTest(image=image):
                self.assertEqual(cr.qualified(image), full)

    def test_every_image_the_scripts_and_dockerfiles_name_is_named_in_full(self):
        import generate_archive_input
        import generate_fixtures
        import generate_gzip_input
        import release
        import release_container
        from measurement import config

        tree = SCRIPTS.parent
        named = {
            "generate_archive_input.IMAGE": generate_archive_input.IMAGE,
            "generate_gzip_input.FEDORA_IMAGE": generate_gzip_input.FEDORA_IMAGE,
            "release_container.BUILDKIT": release_container.BUILDKIT,
            **{f"generate_fixtures.ROUTINE_VERSIONS[{m}]": i for m, i in generate_fixtures.ROUTINE_VERSIONS.items()},
            **{f"generate_fixtures.TIMESCALEDB_PINS[{m}]": p.image for m, p in generate_fixtures.TIMESCALEDB_PINS.items()},
        }
        if "release/Dockerfile" not in EXEMPT_UNTIL_P53:
            named["config.register_image()"] = config.register_image()
        for dockerfile in (tree / "release").rglob("Dockerfile*"):
            if dockerfile.relative_to(tree).as_posix() in EXEMPT_UNTIL_P53:
                continue
            for i, ref in enumerate(re.findall(r"(?m)^FROM\s+(\S+)", dockerfile.read_text())):
                named[f"{dockerfile.relative_to(tree)} FROM {i}"] = ref
        for path in SCRIPTS.rglob("*.py"):
            if ".venv" in path.parts or path.name.startswith("test_"):
                continue
            for node in ast.walk(ast.parse(path.read_text(), str(path))):
                if isinstance(node, ast.Constant) and isinstance(node.value, str) and IMAGE_LITERAL.match(node.value):
                    named[f"{path.relative_to(tree)}:{node.lineno}"] = node.value
        self.assertGreater(len(named), 15)
        short = {where: image for where, image in named.items() if not cr.qualified(image)}
        self.assertEqual(short, {})


class Cpuset(unittest.TestCase):
    """Each runtime by its name (`setUpModule`), each tree a fake."""

    def test_the_manager_s_controllers_are_read_off_its_cgroup(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = cgroup_tree(Path(tmp), SYSTEMD_DEFAULT, uid=1000)
            self.assertEqual(cr.manager_controllers(1000, root), frozenset(SYSTEMD_DEFAULT.split()))
            self.assertIsNone(cr.manager_controllers(1001, root), "a user with no manager")

    def test_a_rootless_runtime_honours_a_cpuset_only_where_its_manager_is_delegated_one(self):
        for controllers, honoured in ((DELEGATED, True), (SYSTEMD_DEFAULT, False), (None, False)):
            with self.subTest(controllers=controllers), manager_delegated(controllers):
                for rootless in (["podman"], ["nerdctl"]):
                    self.assertEqual(cr.honours_cpuset(rootless), honoured)

    def test_a_rootful_runtime_honours_one_without_its_tree_being_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            absent = Path(tmp) / "absent"
            for rootful in (["docker"], ["sudo", "nerdctl"], ["sudo", "podman"]):
                with self.subTest(rootful=rootful):
                    self.assertTrue(cr.honours_cpuset(rootful, root=absent))
                    self.assertIsNone(cr.cpuset_refusal(rootful, root=absent))

    def test_the_refusal_says_what_the_manager_has_and_names_the_fix(self):
        with manager_delegated(SYSTEMD_DEFAULT):
            said = cr.cpuset_refusal(["podman"])
        self.assertIn("`podman` runs rootless", said)
        self.assertIn("delegated cpu io memory pids, not cpuset", said)
        self.assertIn("python3 scripts/machine_setup.py apply", said)
        self.assertIn("log in again", said)
        with manager_delegated(None):
            self.assertIn("has no cgroup of its own", cr.cpuset_refusal(["podman"]))
        with manager_delegated(DELEGATED):
            self.assertIsNone(cr.cpuset_refusal(["podman"]))

    def test_the_tree_is_read_at_each_ask_never_at_import(self):
        ran = subprocess.run(
            [sys.executable, "-c", "import pathlib, sys\n"
             "pathlib.Path.read_text = lambda *a, **k: sys.exit('read')\n"
             "import container_runtime"],
            cwd=SCRIPTS, capture_output=True, text=True,
        )  # fmt: skip
        self.assertEqual(ran.returncode, 0, ran.stderr)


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
        self.assertIn(f"run podman run --security-opt label=disable {' '.join(SCORE)}\n", text)
        self.assertIn("exec --user 0:0\n", text)
        self.assertIn("cpuset honoured\n", text)


if __name__ == "__main__":
    unittest.main()
