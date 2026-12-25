"""Tests for machine_setup.py: each item read off a fake cgroup tree and a
runtime taken by its name (`test_container_runtime.setUpModule`), and `apply`
and `undo` held to printing before they run, through `sudo`, and skipping what
is in place. Nothing here runs a command or reads the host's cgroup tree."""

from __future__ import annotations

import io
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import container_runtime as cr
import machine_setup as ms
from test_container_runtime import DELEGATED, SYSTEMD_DEFAULT, cgroup_tree
from test_container_runtime import setUpModule, tearDownModule  # noqa: F401 -- runtimes by name, never asked

SCRIPTS = Path(__file__).resolve().parent


def recording():
    """A runner recording every argv, each answered with success."""
    calls: list[list[str]] = []

    def run(argv, **_kw):
        calls.append(list(argv))
        return subprocess.CompletedProcess(argv, 0, stdout="")

    run.calls = calls  # type: ignore[attr-defined]
    return run


class Delegation(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.root = self.tmp / "cgroup"
        self.dropin = self.tmp / "etc" / "pgdt-delegate.conf"

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def item(self, controllers: str | None, container: tuple[str, ...] = ("podman",)):
        cgroup_tree(self.root, controllers, uid=1000)
        return ms.cpuset_delegation(list(container), 1000, root=self.root, dropin=self.dropin)

    def test_missing_where_the_manager_lacks_cpuset(self):
        item = self.item(SYSTEMD_DEFAULT)
        self.assertIn(cr.VARIABLE, item.needed())
        ok, said = item.state()
        self.assertFalse(ok)
        self.assertIn("delegated cpu io memory pids, not cpuset", said)

    def test_missing_where_the_user_has_no_manager(self):
        ok, said = self.item(None).state()
        self.assertFalse(ok)
        self.assertIn("no cgroup of its own", said)

    def test_in_place_where_the_manager_has_it(self):
        self.assertEqual(self.item(DELEGATED).state()[0], True)

    def test_installed_but_not_yet_logged_in_says_so(self):
        item = self.item(SYSTEMD_DEFAULT)
        self.dropin.parent.mkdir(parents=True)
        self.dropin.write_text(ms.DELEGATE_TEXT)
        ok, said = item.state()
        self.assertFalse(ok)
        self.assertIn("log in again", said)

    def test_needed_under_a_rootless_runtime_alone(self):
        for container, needed in ((("podman",), True), (("nerdctl",), True), (("sudo", "nerdctl"), False),
                                  (("sudo", "podman"), False), (("docker",), False)):  # fmt: skip
            with self.subTest(container=container):
                self.assertEqual(self.item(SYSTEMD_DEFAULT, container).needed() is not None, needed)

    def test_a_docker_that_is_podman_s_shim_needs_it(self):
        with unittest.mock.patch.object(cr, "probe", lambda c: cr.identify(c, "podman version 5.7.0", 1000)):
            self.assertIsNotNone(self.item(SYSTEMD_DEFAULT, ("docker",)).needed())

    def test_it_installs_the_dropin_as_root_and_reloads(self):
        install, reload = self.item(SYSTEMD_DEFAULT).make()
        self.assertEqual(install.argv[:2], ["install", "-D"])
        self.assertEqual(install.argv[-2:], ["/dev/stdin", str(self.dropin)])
        self.assertEqual(install.stdin, ms.DELEGATE_TEXT)
        self.assertEqual(reload, ms.Command(["systemctl", "daemon-reload"]))

    def test_the_dropin_keeps_systemds_own_controllers(self):
        self.assertEqual(set(ms.DELEGATE_TEXT.split("Delegate=")[1].split()), set(DELEGATED.split()))

    def test_undo_removes_only_what_is_there(self):
        item = self.item(SYSTEMD_DEFAULT)
        self.assertEqual(item.undo(), [])
        self.dropin.parent.mkdir(parents=True)
        self.dropin.write_text(ms.DELEGATE_TEXT)
        self.assertEqual(
            item.undo(), [ms.Command(["rm", "-f", str(self.dropin)]), ms.Command(["systemctl", "daemon-reload"])]
        )

    def test_the_items_run_on_the_runtime_pgdt_container_names(self):
        with unittest.mock.patch.object(cr, "CONTAINER", "sudo nerdctl"):
            (item,) = ms.items(cr.container(), 1000)
        self.assertIsNone(item.needed())


def fake_item(needed=True, ok=False, make=(("touch", "/x"),), undo=(("rm", "-f", "/x"),)):
    return ms.Item(
        name="fake",
        why="for the test",
        needed=lambda: "because" if needed else None,
        state=lambda: (ok, "in place" if ok else "absent"),
        make=lambda: [ms.Command(list(c)) for c in make],
        undo=lambda: [ms.Command(list(c)) for c in undo],
        after="log in again",
    )


class Actions(unittest.TestCase):
    def test_check_is_1_only_where_a_needed_item_is_missing(self):
        out = io.StringIO()
        self.assertEqual(ms.check([fake_item()], out=out), 1)
        self.assertIn("MISSING", out.getvalue())
        self.assertEqual(ms.check([fake_item(ok=True), fake_item(needed=False)], out=io.StringIO()), 0)

    def test_apply_prints_then_runs_each_command_through_sudo(self):
        run = recording()
        out = io.StringIO()
        self.assertEqual(ms.apply([fake_item()], run, yes=True, out=out), 0)
        self.assertEqual(run.calls, [["sudo", "touch", "/x"]])
        self.assertIn("sudo touch /x", out.getvalue())
        self.assertIn("log in again", out.getvalue())

    def test_apply_asks_and_runs_nothing_on_no(self):
        run = recording()
        ms.apply([fake_item()], run, ask=lambda _p: "n", out=io.StringIO())
        self.assertEqual(run.calls, [])

    def test_apply_skips_what_is_in_place_or_not_needed(self):
        run = recording()
        ms.apply([fake_item(ok=True), fake_item(needed=False)], run, yes=True, out=io.StringIO())
        self.assertEqual(run.calls, [])

    def test_apply_stops_at_a_failed_command(self):
        def failing(argv, **_kw):
            return subprocess.CompletedProcess(argv, 1)

        item = fake_item(make=(("false",), ("touch", "/y")))
        self.assertEqual(ms.apply([item], failing, yes=True, out=io.StringIO()), 1)

    def test_undo_runs_each_items_undo_through_sudo(self):
        run = recording()
        self.assertEqual(ms.undo([fake_item()], run, yes=True, out=io.StringIO()), 0)
        self.assertEqual(run.calls, [["sudo", "rm", "-f", "/x"]])

    def test_it_refuses_to_run_as_root(self):
        with unittest.mock.patch.object(ms.os, "getuid", return_value=0):
            self.assertEqual(ms.main(["check"]), 2)


class Standalone(unittest.TestCase):
    def test_it_runs_by_path_from_the_repository_root(self):
        ran = subprocess.run(
            [sys.executable, "scripts/machine_setup.py", "--help"],
            cwd=SCRIPTS.parent, capture_output=True, text=True,
            env={k: v for k, v in os.environ.items() if k != "PYTHONPATH"},
        )  # fmt: skip
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertIn("machine_setup.py", ran.stdout)

    def test_it_imports_nothing_of_ours_but_the_runtime_module(self):
        ours = {path.stem for path in SCRIPTS.glob("*.py")} | {"measurement"}
        imported = set()
        for line in (SCRIPTS / "machine_setup.py").read_text().splitlines():
            words = line.split()
            if words[:1] == ["import"] or words[:1] == ["from"]:
                imported.add(words[1].split(".")[0])
        self.assertEqual(imported & ours, {"container_runtime"})


if __name__ == "__main__":
    unittest.main()
