"""Tests for pgdt_elevate.py: every action and every refusal, run as the
user against a stand-in for `/` (`fake_root`), never as root, and the file
held to running as root does: by path, under `-I`, the standard library
alone. `fake_elevation` is the argv the harness's own tests elevate through,
this helper against such a root."""

from __future__ import annotations

import hashlib
import io
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import pgdt_elevate as pe
import release

SCRIPTS = Path(__file__).resolve().parent
HELPER = SCRIPTS / "pgdt_elevate.py"


def fake_root(root: Path, governors: dict[int, str] | None = None, offered: str = "performance powersave",
              llc: dict[str, str] | None = None) -> Path:  # fmt: skip
    """`root` laid out as the helper's paths under `/`: `drop_caches`, a
    cpufreq policy for each CPU of `governors` reading its value and offering
    `offered`, and the llc_balancing knobs of `llc` where it is not `None`."""
    under = lambda p: root / p.relative_to("/")  # noqa: E731
    under(pe.DROP_CACHES).parent.mkdir(parents=True, exist_ok=True)
    under(pe.DROP_CACHES).write_text("0\n")
    for n, value in (governors or {}).items():
        d = under(pe.CPU_SYSFS) / f"cpu{n}" / "cpufreq"
        d.mkdir(parents=True)
        (d / "scaling_governor").write_text(value + "\n")
        (d / "scaling_available_governors").write_text(offered + "\n")
    if llc is not None:
        d = under(pe.LLC_BALANCING)
        d.mkdir(parents=True)
        for name, value in llc.items():
            (d / name).write_text(value + "\n")
    return root


def fake_elevation(root: Path) -> list[str]:
    """The argv a harness elevation starts with, its action after it: this
    helper's `main`, in a process of its own, against `root` for `/`."""
    code = (
        f"import sys; sys.path.insert(0, {str(SCRIPTS)!r}); import pgdt_elevate; "
        "from pathlib import Path; sys.exit(pgdt_elevate.main(sys.argv[2:], root=Path(sys.argv[1])))"
    )
    return [sys.executable, "-c", code, str(root)]


class Actions(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.root)

    def run_(self, *argv: str) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with unittest.mock.patch.object(sys, "stderr", err):
            code = pe.main(list(argv), root=self.root, out=out)
        return code, out.getvalue(), err.getvalue()

    def under(self, path: Path) -> Path:
        return self.root / path.relative_to("/")

    def test_identity_is_this_file_s_sha256(self):
        code, out, _ = self.run_("identity")
        self.assertEqual(code, 0)
        self.assertEqual(out.strip(), "sha256:" + hashlib.sha256(HELPER.read_bytes()).hexdigest())
        self.assertEqual(out.strip(), pe.identity())

    def test_drop_caches_syncs_then_writes_3(self):
        fake_root(self.root)
        with unittest.mock.patch.object(pe.os, "sync") as sync:
            self.assertEqual(self.run_("drop-caches")[0], 0)
        sync.assert_called_once()
        self.assertEqual(self.under(pe.DROP_CACHES).read_text(), "3")

    def test_governor_writes_each_listed_cpu_and_no_other(self):
        fake_root(self.root, {n: "powersave" for n in range(6)})
        self.assertEqual(self.run_("governor", "performance", "0-1,4")[0], 0)
        got = [(self.under(pe.CPU_SYSFS) / f"cpu{n}/cpufreq/scaling_governor").read_text().strip() for n in range(6)]
        self.assertEqual(got, ["performance", "performance", "powersave", "powersave", "performance", "powersave"])

    def test_llc_read_prints_each_knob_by_name(self):
        fake_root(self.root, llc={"enabled": "1", "imb_pct": "20"})
        (self.under(pe.LLC_BALANCING) / "nested").mkdir()
        code, out, _ = self.run_("llc-read")
        self.assertEqual((code, out), (0, "enabled=1\nimb_pct=20\n"))

    def test_llc_read_and_write_exit_3_where_the_directory_is_not_there(self):
        fake_root(self.root)
        self.assertEqual(self.run_("llc-read")[0], pe.LLC_ABSENT)
        self.assertEqual(self.run_("llc-write", "0")[0], pe.LLC_ABSENT)

    def test_llc_write_writes_enabled(self):
        fake_root(self.root, llc={"enabled": "1"})
        for value in ("0", "1"):
            with self.subTest(value=value):
                self.assertEqual(self.run_("llc-write", value)[0], 0)
                self.assertEqual((self.under(pe.LLC_BALANCING) / "enabled").read_text(), value)

    def test_every_refusal_exits_2_with_the_usage_line_and_writes_nothing(self):
        fake_root(self.root, {0: "powersave", 1: "powersave"}, llc={"enabled": "1"})
        refused = {
            "no action": (),
            "an unknown action": ("sh", "-c", "id"),
            "a path": ("/bin/sh",),
            "identity with an argument": ("identity", "x"),
            "drop-caches with an argument": ("drop-caches", "/proc/sys/vm/drop_caches"),
            "a governor the kernel does not offer": ("governor", "ondemand", "0"),
            "a governor that is shell": ("governor", "performance; id", "0"),
            "a CPU that does not exist": ("governor", "performance", "0-2"),
            "a CPU that is not a number": ("governor", "performance", "cpu0"),
            "a CPU list that is a path": ("governor", "performance", "../../x"),
            "a backwards range": ("governor", "performance", "1-0"),
            "an empty CPU list": ("governor", "performance", ""),
            "a governor without CPUs": ("governor", "performance"),
            "a governor with extra arguments": ("governor", "performance", "0", "1"),
            "llc-read with an argument": ("llc-read", "enabled"),
            "an llc value other than 0 or 1": ("llc-write", "2"),
            "an llc value that is shell": ("llc-write", "1; id"),
            "llc-write without a value": ("llc-write",),
            "llc-write with extra arguments": ("llc-write", "0", "1"),
        }
        for why, argv in refused.items():
            with self.subTest(why):
                code, out, err = self.run_(*argv)
                self.assertEqual(code, pe.REFUSED)
                self.assertEqual(out, "")
                self.assertIn(pe.USAGE, err)
        governors = self.under(pe.CPU_SYSFS).glob("cpu*/cpufreq/scaling_governor")
        self.assertEqual({p.read_text() for p in governors}, {"powersave\n"})
        self.assertEqual((self.under(pe.LLC_BALANCING) / "enabled").read_text(), "1\n")
        self.assertEqual(self.under(pe.DROP_CACHES).read_text(), "0\n")

    def test_a_range_past_the_machine_is_refused_at_its_first_missing_cpu(self):
        fake_root(self.root, {0: "powersave"})
        code, _, err = self.run_("governor", "performance", f"0-{10**15}")
        self.assertEqual(code, pe.REFUSED)
        self.assertIn("no CPU 1 ", err)

    def test_a_cpu_without_a_governor_list_is_refused(self):
        fake_root(self.root, {0: "powersave"})
        (self.under(pe.CPU_SYSFS) / "cpu0/cpufreq/scaling_available_governors").unlink()
        self.assertEqual(self.run_("governor", "performance", "0")[0], pe.REFUSED)

    def test_the_paths_are_the_ones_the_harness_reads(self):
        self.assertEqual(pe.CPU_SYSFS, release.CPU_SYSFS)
        self.assertEqual(
            (pe.DROP_CACHES, pe.LLC_BALANCING),
            (Path("/proc/sys/vm/drop_caches"), Path("/sys/kernel/debug/sched/llc_balancing")),
        )


class AsInstalled(unittest.TestCase):
    """What running as root relies on, held where it can be: run by path."""

    def test_it_is_executable_and_runs_under_the_system_python_isolated(self):
        self.assertTrue(HELPER.stat().st_mode & stat.S_IXUSR)
        self.assertEqual(HELPER.read_text().splitlines()[0], "#!/usr/bin/python3 -I")

    def test_it_imports_the_standard_library_alone(self):
        ours = {path.stem for path in SCRIPTS.glob("*.py")} | {"measurement"}
        imported = set()
        for line in HELPER.read_text().splitlines():
            words = line.split()
            if words[:1] in (["import"], ["from"]):
                imported.add(words[1].split(".")[0])
        self.assertEqual(imported & ours, set())
        self.assertTrue(imported <= set(sys.stdlib_module_names) | {"__future__"}, imported)

    def test_run_by_path_it_takes_nothing_from_the_command_line_but_an_action(self):
        env = {k: v for k, v in os.environ.items() if k != "PYTHONPATH"}
        ran = subprocess.run([sys.executable, "-I", str(HELPER), "identity"], capture_output=True, text=True, env=env)
        self.assertEqual((ran.returncode, ran.stdout.strip()), (0, pe.identity()))
        ran = subprocess.run([sys.executable, "-I", str(HELPER), "--help"], capture_output=True, text=True, env=env)
        self.assertEqual(ran.returncode, 0)
        self.assertIn(pe.USAGE.removeprefix("usage: "), ran.stdout)
        ran = subprocess.run([sys.executable, "-I", str(HELPER), "sh", "-c", "id"], capture_output=True, text=True)
        self.assertEqual(ran.returncode, pe.REFUSED)

    def test_the_fake_elevation_runs_it_against_its_root(self):
        with tempfile.TemporaryDirectory() as tmp:
            fake_root(Path(tmp), llc={"enabled": "0"})
            ran = subprocess.run([*fake_elevation(Path(tmp)), "llc-read"], capture_output=True, text=True)
        self.assertEqual((ran.returncode, ran.stdout), (0, "enabled=0\n"))


if __name__ == "__main__":
    unittest.main()
