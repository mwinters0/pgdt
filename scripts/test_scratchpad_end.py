"""Tests of the `SessionEnd` hook, `.claude/helpers/scratchpad-end.sh`.

The hook deletes under `/tmp/claude-<uid>`, so each test gives it a uid nobody
has, through an `id` first on its `PATH`, and a tree of its own there.
"""

import json
import os
import random
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HOOK = Path(__file__).resolve().parent.parent / ".claude/helpers/scratchpad-end.sh"
FIRST = "08601ddc-19b6-4d7c-bbcd-a4235be33814"
SECOND = "ff9aea81-dbca-443f-871f-d1b5f599f158"
OTHER = "3c41c1ea-6d66-4b95-a44d-127c2558944c"
PADS = {FIRST: "008326304872", SECOND: "442489406185", OTHER: "241559693562"}


class ScratchpadEnd(unittest.TestCase):
    def setUp(self):
        uid = random.randrange(3 * 10**9, 4 * 10**9)
        self.root = Path(f"/tmp/claude-{uid}")
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root)
        stubs = tempfile.TemporaryDirectory()
        self.addCleanup(stubs.cleanup)
        stub = Path(stubs.name) / "id"
        stub.write_text(f"#!/bin/sh\necho {uid}\n")
        stub.chmod(0o755)
        self.path = f"{stubs.name}:{os.environ['PATH']}"
        self.project = self.root / "-a-project"
        for sid, pad in PADS.items():
            (self.project / sid / "tasks").mkdir(parents=True)
            (self.root / "s" / pad / "scratchpad").mkdir(parents=True)

    def pad(self, sid):
        return f"{self.root}/s/{PADS[sid]}/scratchpad"

    def end(self, sid, reason="prompt_input_exit", pid="4242", **fields):
        event = {"session_id": sid, "reason": reason, "scratchpad_dir": self.pad(FIRST), **fields}
        env = {"PATH": self.path, "CLAUDE_PROJECT_DIR": "/a/project"}
        if pid is not None:
            env["CLAUDE_PID"] = pid
        done = subprocess.run(["sh", HOOK], input=json.dumps(event), env=env, capture_output=True, text=True, timeout=10)
        self.assertEqual((done.returncode, done.stderr), (0, ""))

    def left(self):
        """Each session still holding its `tasks/`, and each still holding its scratchpad."""
        return (
            {sid for sid in PADS if (self.project / sid / "tasks").is_dir()},
            {sid for sid in PADS if Path(self.pad(sid)).is_dir()},
        )

    def test_an_exit_removes_the_session_s_two_directories_and_no_other_s(self):
        self.end(FIRST)
        self.assertEqual(self.left(), ({SECOND, OTHER}, {SECOND, OTHER}))
        self.assertFalse((self.root / "s" / PADS[FIRST]).exists())

    def test_a_clear_or_a_resume_removes_nothing(self):
        for reason in ("clear", "resume"):
            with self.subTest(reason):
                self.end(FIRST, reason)
                self.assertEqual(self.left(), (set(PADS), set(PADS)))

    def test_the_exit_after_a_clear_removes_every_session_of_the_process(self):
        self.end(FIRST, "clear")
        self.end(SECOND, scratchpad_dir=self.pad(SECOND))
        self.assertEqual(self.left(), ({OTHER}, {OTHER}))
        self.assertEqual({p.name for p in self.project.iterdir()}, {OTHER})

    def test_another_process_s_exit_leaves_what_a_clear_noted(self):
        self.end(FIRST, "clear", pid="4242")
        self.end(SECOND, pid="4343", scratchpad_dir=self.pad(SECOND))
        self.assertEqual(self.left(), ({FIRST, OTHER}, {FIRST, OTHER}))

    def test_without_a_process_id_an_exit_still_removes_its_own(self):
        self.end(FIRST, "clear", pid=None)
        self.end(SECOND, pid=None, scratchpad_dir=self.pad(SECOND))
        self.assertEqual(self.left(), ({FIRST, OTHER}, {FIRST, OTHER}))

    def test_a_malformed_session_id_removes_nothing(self):
        for sid in ("", "..", "*", f"../{self.project.name}/{FIRST}", f"{FIRST[:-1]}/", FIRST.upper(), None, 7, [FIRST]):
            with self.subTest(sid):
                self.end(sid)
                self.assertEqual(self.left(), (set(PADS), set(PADS)))

    def test_a_malformed_scratchpad_removes_no_scratchpad(self):
        root = self.root
        for pad in (
            None,
            "",
            f"{root}/s",
            f"{root}/s//scratchpad",
            f"{root}/s/*/scratchpad",
            f"{root}/s/????????????/scratchpad",
            f"{root}/s/../s/scratchpad",
            f"{root}/s/{PADS[OTHER]}",
            f"{root}/s/{PADS[OTHER]}/scratchpad/",
            f"{root}/s/{PADS[OTHER]}/scratchpad/..",
            f"{root}/s/{PADS[OTHER]}\n/scratchpad",
            f"{root}/s/{PADS[OTHER]}/scratchpad\n{OTHER} {PADS[OTHER]}",
            f"{root}/s/{PADS[OTHER][1:]}/scratchpad",
            f"/elsewhere/s/{PADS[OTHER]}/scratchpad",
        ):
            with self.subTest(pad):
                self.end(FIRST, "clear", scratchpad_dir=pad)
                self.end(FIRST, scratchpad_dir=pad)
                self.assertEqual(self.left(), ({SECOND, OTHER}, set(PADS)))

    def test_a_note_is_held_to_the_same_forms(self):
        (self.project / "ended-by-4242").write_text(f"../s {PADS[OTHER]}\n.. ..\n\n{SECOND} *\n{SECOND} ../s\n")
        self.end(FIRST)
        self.assertEqual(self.left(), ({OTHER}, {SECOND, OTHER}))


if __name__ == "__main__":
    unittest.main()
