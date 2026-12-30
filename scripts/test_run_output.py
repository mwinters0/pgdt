"""Tests of `run_output`."""

from __future__ import annotations

import os
import subprocess
import sys
import unittest
from pathlib import Path

import run_output

SCRIPTS = Path(__file__).resolve().parent


class RunsDir(unittest.TestCase):
    def test_a_named_machine_writes_in_its_own_directory(self):
        self.assertEqual(run_output.runs_dir("he"), Path("runs/he"))

    def test_an_unnamed_one_writes_in_runs_itself(self):
        self.assertEqual(run_output.runs_dir(""), Path("runs"))

    def test_a_name_that_is_no_directory_of_runs_is_refused(self):
        for name in ("..", ".hidden", "a/b", "/tmp", "-x", "a b", "he\n"):
            with self.subTest(name=name), self.assertRaises(SystemExit):
                run_output.runs_dir(name)


class Readers(unittest.TestCase):
    """What the variable moves, each read in a process of its own, since each
    is settled at import."""

    def _read(self, expression: str, module: str, **environ: str) -> str:
        env = {k: v for k, v in os.environ.items() if k not in ("PGDT_MACHINE", "PGDT_MEASURE_OUT_DIR")}
        ran = subprocess.run(
            [sys.executable, "-c", f"import {module} as m; print({expression})"],
            cwd=SCRIPTS, env={**env, **environ}, capture_output=True, text=True,
        )  # fmt: skip
        self.assertEqual(ran.returncode, 0, ran.stderr)
        return ran.stdout.strip()

    def test_the_checks_records_and_lock_are_the_machine_s(self):
        for environ, runs in (({}, "runs"), ({"PGDT_MACHINE": "he"}, "runs/he")):
            with self.subTest(environ=environ):
                read = self._read("m.RUNS, m.LOCK, sep='|'", "check", **environ)
                self.assertEqual(read, f"{runs}/check|{runs}/check/lock")

    def test_the_harness_writes_in_the_machine_s_directory(self):
        repo = SCRIPTS.parent
        out = "m.Config().out_dir"
        self.assertEqual(self._read(out, "measurement.config"), str(repo / "runs"))
        self.assertEqual(
            self._read(out, "measurement.config", PGDT_MACHINE="he"), str(repo / "runs" / "he")
        )

    def test_a_stated_directory_of_the_harness_s_stands(self):
        read = self._read(
            "m.Config().out_dir", "measurement.config", PGDT_MACHINE="he", PGDT_MEASURE_OUT_DIR="/x"
        )
        self.assertEqual(read, "/x")


if __name__ == "__main__":
    unittest.main()
