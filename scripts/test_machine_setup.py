"""Tests for machine_setup.py: each item read off a fake cgroup tree and a
runtime taken by its name (`test_container_runtime.setUpModule`), or off a
stand-in install path with sudo's answers faked, and `apply` and `undo` held
to printing before they run, through `sudo`, and skipping what is in place;
and the committed templates of a machine's `mise.local.toml` and
`CLAUDE.local.md` held to their names and to the variables the code reads.
Nothing here runs a command, `sudo` least of all, or reads the host's cgroup
tree."""

from __future__ import annotations

import ast
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
import unittest.mock
from pathlib import Path

import container_runtime as cr
import machine_setup as ms
import source_dirs as sd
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
            item = ms.items(cr.container(), os.getuid())[0]
        self.assertEqual(item.name, "cpuset-delegation")
        self.assertIsNone(item.needed())


class Elevation(unittest.TestCase):
    """The helper's root-owned copy and the sudoers rule naming it: needed
    where sudo asks for a password, read as the user, and the rule held to
    `visudo` before it is installed. `sudo` itself is never run here."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.installed = self.tmp / "libexec" / "pgdt-elevate"
        self.dropin = self.tmp / "sudoers.d" / "pgdt-elevate"

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def helper(self, unrestricted=False, restorecon=False):
        return ms.elevate_helper(lambda: unrestricted, restorecon, installed=self.installed)

    def sudoers(self, unrestricted=False, granted=False, restorecon=False):
        """The rule's item, what it asks sudo recorded in `self.asked`."""
        self.asked = []

        def grants(argv):
            self.asked.append(list(argv))
            return granted

        return ms.elevate_sudoers("someone", lambda: unrestricted, grants, restorecon,
                                  installed=self.installed, dropin=self.dropin)  # fmt: skip

    def test_needed_only_where_sudo_asks_for_a_password(self):
        for unrestricted in (False, True):
            with self.subTest(unrestricted=unrestricted):
                for item in (self.helper(unrestricted), self.sudoers(unrestricted)):
                    self.assertEqual(item.needed() is None, unrestricted)
        self.assertIn("sudo -n -k true", self.helper().needed())

    def test_unrestricted_is_sudo_n_k_true(self):
        asked = []
        self.assertTrue(ms.sudo_unrestricted(lambda argv: asked.append(argv) or True))
        self.assertEqual(asked, [["sudo", "-n", "-k", "true"]])
        self.assertFalse(ms.sudo_unrestricted(lambda _argv: False))

    def test_the_copy_is_missing_until_it_is_the_committed_file(self):
        ok, said = self.helper().state()
        self.assertFalse(ok)
        self.assertIn("not installed", said)
        self.installed.parent.mkdir()
        self.installed.write_bytes(ms.ELEVATE_SOURCE.read_bytes() + b"# stale\n")
        ok, said = self.helper().state()
        self.assertFalse(ok)
        self.assertIn("is not the committed pgdt_elevate.py", said)

    def test_a_copy_the_user_owns_is_not_in_place(self):
        # Here the copy is the user's: byte for byte the committed file, and
        # still not one a sudoers rule may name.
        self.installed.parent.mkdir()
        shutil.copyfile(ms.ELEVATE_SOURCE, self.installed)
        self.installed.chmod(0o755)
        ok, said = self.helper().state()
        self.assertEqual((ok, said), (False, f"{self.installed} is not root:root 0755"))
        with unittest.mock.patch.object(Path, "stat", lambda _p: os.stat_result((0o100755, 0, 0, 1, 0, 0, 1, 0, 0, 0))):
            self.assertTrue(self.helper().state()[0])

    def test_the_copy_is_installed_root_owned_0755_then_relabelled(self):
        install, relabel = self.helper(restorecon=True).make()
        self.assertEqual(
            install.argv,
            ["install", "-D", "-o", "root", "-g", "root", "-m", "0755", str(ms.ELEVATE_SOURCE), str(self.installed)],
        )
        self.assertEqual(relabel, ms.Command(["restorecon", str(self.installed)]))
        self.assertEqual(len(self.helper(restorecon=False).make()), 1)

    def test_the_rule_names_the_installed_copy_alone(self):
        self.assertEqual(
            ms.sudoers_rule("someone"), "someone ALL=(root) NOPASSWD: /usr/local/libexec/pgdt-elevate\n"
        )

    def test_the_rule_is_validated_by_visudo_before_it_is_installed(self):
        validate, install, relabel = self.sudoers(restorecon=True).make()
        rule = ms.sudoers_rule("someone", self.installed)
        self.assertEqual(validate, ms.Command(["visudo", "-cf", "-"], rule))
        self.assertEqual(
            install,
            ms.Command(["install", "-o", "root", "-g", "root", "-m", "0440", "/dev/stdin", str(self.dropin)], rule),
        )
        self.assertEqual(relabel, ms.Command(["restorecon", str(self.dropin)]))

    def test_the_rule_is_in_place_where_sudo_runs_the_copy_unasked(self):
        # The question is whether that exact command runs without a password,
        # never `sudo -l`: listing needs none once any rule is NOPASSWD
        # (`listpw=any`), and lists a command allowed only with one.
        item = self.sudoers(granted=True)
        self.assertTrue(item.state()[0])
        self.assertEqual(self.asked, [["sudo", "-n", "-k", str(self.installed), "identity"]])
        ok, said = self.sudoers(granted=False).state()
        self.assertFalse(ok)
        self.assertIn("does not run", said)

    def test_undo_removes_the_rule_then_the_copy_where_installed(self):
        self.assertEqual(self.helper().undo(), [])
        self.assertEqual(self.sudoers().undo(), [])
        self.installed.parent.mkdir()
        self.installed.write_text("x")
        self.assertEqual(self.sudoers().undo(), [ms.Command(["rm", "-f", str(self.dropin)])])
        self.assertEqual(self.helper().undo(), [ms.Command(["rm", "-f", str(self.installed)])])
        # Undo reads the copy alone: the probe runs it, so it is never asked.
        self.assertEqual(self.asked, [])

    def test_apply_prints_every_command_and_runs_none_on_no(self):
        run = recording()
        out = io.StringIO()
        found = [self.helper(restorecon=True), self.sudoers(restorecon=True)]
        self.assertEqual(ms.apply(found, run, ask=lambda _p: "n", out=out), 0)
        self.assertEqual(run.calls, [])
        said = out.getvalue()
        for command in ("sudo install -D -o root -g root -m 0755", "sudo visudo -cf -",
                        f"sudo install -o root -g root -m 0440 /dev/stdin {self.dropin}",
                        f"sudo restorecon {self.installed}", f"sudo restorecon {self.dropin}"):  # fmt: skip
            self.assertIn(command, said)

    def test_the_items_are_the_helper_before_its_rule(self):
        with unittest.mock.patch.object(cr, "CONTAINER", "sudo nerdctl"):
            names = [item.name for item in ms.items(cr.container(), os.getuid())]
        self.assertEqual(names, ["cpuset-delegation", "elevate-helper", "elevate-sudoers"])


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


#: The committed templates of a machine's two gitignored files, beside them.
MISE_TEMPLATE = SCRIPTS.parent / "mise.local.toml.example"
CLAUDE_TEMPLATE = SCRIPTS.parent / "CLAUDE.local.md.example"
#: A variable line of the template, commented out: `# NAME = "value"`.
TEMPLATE_VARIABLE = re.compile(r"^# ([A-Z][A-Z0-9_]*) = (.*)$")
#: What the template may name that no script reads: a variable only the
#: workspace's Rust reads, each found as a literal under `crates/`, and a
#: tool's or a skill's own, each found in the file naming it.
RUST_READ = ("PGDT_HTTP_CONFORMANCE_URL", "PGDT_HTTP_CONFORMANCE_XZ_URL", "XZ_SEEK_BENCH_DIR")
TOOL_READ = {"NEXTEST_TEST_THREADS": "mise.toml", "PGDT_GRILLING_DIR": ".claude/skills/gm/SKILL.md"}


def template_env() -> dict[str, str]:
    """The template's `[env]`, every variable line uncommented."""
    lines = []
    for line in MISE_TEMPLATE.read_text().splitlines():
        found = TEMPLATE_VARIABLE.match(line)
        lines.append(f"{found[1]} = {found[2]}" if found else line)
    return tomllib.loads("\n".join(lines))["env"]


def is_environ(node: ast.expr) -> bool:
    return isinstance(node, ast.Attribute) and node.attr == "environ"


def environment_reads(tree: ast.Module) -> set[str]:
    """Each name a module reads from its environment by a constant: through
    `os.environ` (`.get`, a subscript, `in`), the harness's `_env`, or a
    `Location` the harness resolves, a module-level string constant followed."""
    constants = {
        target.id: node.value.value
        for node in tree.body
        if isinstance(node, ast.Assign) and isinstance(node.value, ast.Constant) and isinstance(node.value.value, str)
        for target in node.targets
        if isinstance(target, ast.Name)
    }  # fmt: skip

    def named(arg: ast.expr) -> str | None:
        if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
            return arg.value
        return constants.get(arg.id) if isinstance(arg, ast.Name) else None

    read: list[str | None] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and node.args:
            func = node.func
            name = func.attr if isinstance(func, ast.Attribute) else getattr(func, "id", None)
            if (name == "get" and is_environ(func.value)) or name in ("_env", "Location"):
                read.append(named(node.args[0]))
        elif isinstance(node, ast.Subscript) and isinstance(node.ctx, ast.Load) and is_environ(node.value):
            read.append(named(node.slice))
        elif isinstance(node, ast.Compare) and isinstance(node.ops[0], ast.In) and is_environ(node.comparators[0]):
            read.append(named(node.left))
    return {r for r in read if r is not None}


def scripts_read() -> set[str]:
    """Every `PGDT_*` a production script reads (`environment_reads`)."""
    found: set[str] = set()
    for path in SCRIPTS.rglob("*.py"):
        if ".venv" in path.parts or path.name.startswith("test_"):
            continue
        found |= environment_reads(ast.parse(path.read_text(), str(path)))
    return {name for name in found if name.startswith("PGDT_")}


class Templates(unittest.TestCase):
    """The templates of `mise.local.toml` and `CLAUDE.local.md` (`CONTRIBUTING.md`,
    "Machine-specific setup"): named so neither mise nor Claude Code loads them,
    and the mise one held to what the code reads."""

    def test_the_reader_finds_what_it_must(self):
        read = scripts_read()
        for name in ("PGDT_CONTAINER", "PGDT_MEASURE_SUDO", "PGDT_MEASURE_CACHE_DIR", "PGDT_KOJI_XZ_OFFSET"):
            self.assertIn(name, read)

    def test_every_variable_a_script_reads_is_in_the_mise_template(self):
        self.assertEqual(scripts_read() - set(template_env()), set())

    def test_every_source_checkout_is_in_the_mise_template(self):
        self.assertEqual({s.var for s in sd.REGISTER} - set(template_env()), set())

    def test_the_mise_template_names_nothing_the_code_does_not_read(self):
        known = scripts_read() | {s.var for s in sd.REGISTER} | set(RUST_READ) | set(TOOL_READ)
        self.assertEqual(set(template_env()) - known, set())

    def test_each_variable_only_rust_or_a_tool_reads_is_read_there(self):
        rust = "\n".join(p.read_text() for p in (SCRIPTS.parent / "crates").rglob("*.rs"))
        for name in RUST_READ:
            self.assertIn(f'"{name}"', rust)
        for name, where in TOOL_READ.items():
            self.assertIn(name, (SCRIPTS.parent / where).read_text())

    def test_every_variable_is_commented_out_under_a_description(self):
        lines = MISE_TEMPLATE.read_text().splitlines()
        for i, line in enumerate(lines):
            with self.subTest(line=line):
                self.assertNotRegex(line, r"^\s*[A-Za-z][A-Za-z0-9_]* *=")
                if TEMPLATE_VARIABLE.match(line):
                    above = next(lines[j] for j in range(i - 1, -1, -1) if not TEMPLATE_VARIABLE.match(lines[j]))
                    self.assertRegex(above, r"^# \S")

    def test_no_template_has_a_name_mise_or_claude_code_loads(self):
        # mise loads only `.toml` names (and `.tool-versions`); Claude Code only
        # `CLAUDE.md` and `CLAUDE.local.md`.
        self.assertNotEqual(MISE_TEMPLATE.suffix, ".toml")
        self.assertNotIn(CLAUDE_TEMPLATE.name, ("CLAUDE.md", "CLAUDE.local.md"))

    def test_contributing_cites_both(self):
        text = (SCRIPTS.parent / "CONTRIBUTING.md").read_text()
        section = text[text.index("## Machine-specific setup") : text.index("### System changes")]
        for template in (MISE_TEMPLATE, CLAUDE_TEMPLATE):
            self.assertIn(f"[`{template.name}`]({template.name})", section)


if __name__ == "__main__":
    unittest.main()
