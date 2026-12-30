"""Tests of `measurement.quieting`; a sitting's use of it is `test_emit.py`'s."""

from __future__ import annotations

import json
import shlex
import signal
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from measurement import config
from measurement import quieting
from measurement.test_support import appending


class Quieted(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.ran = self.dir / "ran"
        self.ran.touch()
        self.marker = self.dir / quieting.MARKER
        self.said: list[str] = []

    def quieting(self, quiet: str | None = None, undo: str | None = None) -> quieting.Quieting:
        return quieting.Quieting(
            appending(self.ran, "quiet") if quiet is None else quiet,
            appending(self.ran, "undo") if undo is None else undo,
            self.dir,
            self.dir / "measure-now",
            self.said.append,
        )

    def test_neither_set_runs_writes_and_says_nothing(self):
        with self.quieting("", "") as q:
            self.assertTrue(q.ok)
            self.assertFalse(self.marker.exists())
        self.assertEqual(self.said, [])

    def test_the_marker_stands_exactly_while_the_machine_is_quieted(self):
        with self.quieting() as q:
            self.assertEqual(self.ran.read_text(), "quiet ")
            left = json.loads(self.marker.read_text())
            self.assertEqual(left["undo"], appending(self.ran, "undo"))
            self.assertEqual(left["sitting"], str(self.dir / "measure-now"))
        self.assertFalse(self.marker.exists())
        # The `atexit` hook's call after `__exit__`'s.
        q.undo()
        self.assertEqual(self.ran.read_text(), "quiet undo ")

    def test_no_shell_reads_either_command(self):
        with self.quieting(f"{appending(self.ran, 'quiet')} ; touch {self.dir}/shell $HOME"):
            pass
        self.assertFalse((self.dir / "shell").exists())

    def test_an_undo_that_fails_is_loud_and_leaves_the_marker(self):
        undo = appending(self.ran, "undo", status=4)
        with self.quieting(undo=undo) as q:
            pass
        q.undo()
        self.assertEqual(self.ran.read_text(), "quiet undo ")
        self.assertIn("!! MACHINE LEFT QUIETED", self.said[-2])
        self.assertIn("exited 4: undo said", self.said[-2])
        self.assertEqual(self.said[-1].strip(), undo)
        self.assertTrue(self.marker.exists())

    def test_an_undo_stopped_midway_is_run_again(self):
        q = self.quieting()
        q.__enter__()
        with unittest.mock.patch.object(quieting, "failure", side_effect=SystemExit(143)):
            with self.assertRaises(SystemExit):
                q.undo()
        self.assertTrue(self.marker.exists())
        q.undo()
        self.assertEqual(self.ran.read_text(), "quiet undo ")
        self.assertFalse(self.marker.exists())

    def test_a_leftover_marker_is_reported_then_cleared_by_this_sittings_undo(self):
        self.quieting()._mark()
        with self.quieting():
            self.assertIn("an earlier sitting ended without undoing", self.said[0])
            self.assertIn(str(self.dir / "measure-now"), self.said[0])
            self.assertIn("this sitting undoes it at its own end", self.said[1])
        self.assertEqual(self.ran.read_text(), "quiet undo ")
        self.assertFalse(self.marker.exists())

    def test_a_leftover_this_sitting_will_not_undo_names_its_command(self):
        self.quieting(undo="old --undo")._mark()
        for quiet, undo in (("", ""), (None, None)):
            with self.subTest(quiet=quiet):
                self.said.clear()
                self.quieting(quiet, undo)._report_leftover()
                self.assertIn("run it by hand: old --undo", self.said[1])

    def test_an_unreadable_marker_is_still_reported(self):
        self.marker.write_text("{")
        with self.quieting():
            self.assertIn("an earlier sitting ended without undoing", self.said[0])
        self.assertFalse(self.marker.exists())


class Stopped(unittest.TestCase):
    """The undo in a process of its own, ended each way the interpreter sees."""

    CHILD = (
        "import sys, time\n"
        "from pathlib import Path\n"
        "from measurement import machine_state, quieting\n"
        "quiet, undo, out, how = sys.argv[1:]\n"
        "machine_state.ExitOnSignals().__enter__()\n"
        "quieting.Quieting(quiet, undo, Path(out), Path(out), lambda _m: None).__enter__()\n"
        "print('quieted', flush=True)\n"
        "if how == 'raise': raise RuntimeError('boom')\n"
        # Short sleeps, for `test_machine_state.Stops`' reason.
        "while True: time.sleep(0.05)\n"
    )

    def end(self, how: str, quiet_waits: bool = False) -> tuple[int, str, bool]:
        """The child's exit, what ran, and whether the marker is left."""
        with tempfile.TemporaryDirectory() as tmp:
            ran = Path(tmp) / "ran"
            quiet = appending(ran, "quiet")
            if quiet_waits:
                code = f"import time; open({str(ran)!r}, 'a').write('quiet '); time.sleep(60)"
                quiet = shlex.join([sys.executable, "-c", code])
            proc = subprocess.Popen(
                [sys.executable, "-c", self.CHILD, quiet, appending(ran, "undo"), tmp, how],
                cwd=config.REPO / "scripts",
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
            )
            try:
                if quiet_waits:
                    while not (ran.exists() and ran.read_text()):
                        self.assertIsNone(proc.poll())
                else:
                    self.assertEqual(proc.stdout.readline().strip(), "quieted")
                if how != "raise":
                    proc.send_signal(signal.Signals[how])
                status = proc.wait(timeout=30)
            finally:
                proc.kill()
                proc.wait()
                proc.stdout.close()
            return status, ran.read_text(), (Path(tmp) / quieting.MARKER).exists()

    def test_sigterm_undoes_it(self):
        self.assertEqual(self.end("SIGTERM"), (128 + signal.SIGTERM, "quiet undo ", False))

    def test_sigterm_inside_the_quiet_command_undoes_it(self):
        self.assertEqual(self.end("SIGTERM", quiet_waits=True), (128 + signal.SIGTERM, "quiet undo ", False))

    def test_an_exception_undoes_it(self):
        self.assertEqual(self.end("raise"), (1, "quiet undo ", False))

    def test_sigkill_leaves_the_marker(self):
        self.assertEqual(self.end("SIGKILL"), (-signal.SIGKILL, "quiet ", True))


if __name__ == "__main__":
    unittest.main()
