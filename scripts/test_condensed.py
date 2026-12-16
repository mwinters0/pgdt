"""`condensed.py` held to transcripts of the shapes Claude Code writes: what was
paraphrased on its way to the user is found, in the turn that is ending alone,
and what looks like it is not."""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

import condensed


def thinking(text: str = "") -> dict:
    return {"type": "thinking", "thinking": text, "signature": "x"}


def text(said: str) -> dict:
    return {"type": "text", "text": said}


TOOL = {"type": "tool_use", "id": "t", "name": "Bash", "input": {}}


def said(id: str, *blocks: dict, version: str = "2.1.345") -> list[dict]:
    """One message, a record a block as the transcript holds it."""
    return [
        {"type": "assistant", "version": version, "message": {"id": id, "role": "assistant", "content": [block]}}
        for block in blocks
    ]


def prompt(words: str, **fields) -> dict:
    return {"type": "user", "message": {"role": "user", "content": words}, **fields}


RESULT = {"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content": "ok"}]}}
LOST = said("m1", thinking(), thinking("Option (b) is the one to use."), TOOL)
WHOLE = said("m2", thinking(), text("Done."))


class Paraphrased(unittest.TestCase):
    def one(self, *blocks: dict) -> str | None:
        [message] = condensed.messages(said("m", *blocks))
        return condensed.paraphrase(message)

    def test_a_second_thinking_block_with_words_is_one(self):
        self.assertEqual(self.one(thinking(), thinking("Shown instead.\n"), TOOL), "Shown instead.")

    def test_what_was_shown_as_written_is_none(self):
        for blocks in (
            (thinking(), text("I'll look."), TOOL),
            (thinking(), TOOL),
            (TOOL,),
            (text("All of it."),),
            # Thinking shown because a user asked to see it.
            (thinking("Considering the options."), TOOL),
            (thinking(), thinking(), TOOL),
        ):
            with self.subTest(blocks=blocks):
                self.assertIsNone(self.one(*blocks))


class Hook(unittest.TestCase):
    def answer(self, transcript: list[dict], **fields) -> dict | None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory, "session.jsonl")
            path.write_text("".join(json.dumps(r) + "\n" for r in transcript) + '{"type": "assis')
            return condensed.hook(json.dumps({"transcript_path": str(path), **fields}))

    def test_a_turn_that_lost_text_is_kept_from_stopping_and_told_what_was_shown(self):
        answer = self.answer([prompt("Thoughts?"), *LOST, RESULT, *WHOLE])
        self.assertEqual(answer["decision"], "block")
        self.assertIn("> Option (b) is the one to use.", answer["reason"])

    def test_it_is_kept_from_stopping_once(self):
        self.assertIsNone(self.answer([prompt("Thoughts?"), *LOST, RESULT, *WHOLE], stop_hook_active=True))

    def test_an_earlier_turn_s_loss_is_that_turn_s(self):
        self.assertIsNone(self.answer([prompt("Thoughts?"), *LOST, RESULT, *WHOLE, prompt("Go on."), *WHOLE]))

    def test_neither_a_tool_s_result_nor_the_harness_opens_a_turn(self):
        added = prompt("Base directory for this skill", isMeta=True)
        self.assertIsNotNone(self.answer([prompt("Thoughts?"), *LOST, RESULT, added, *WHOLE]))

    def test_a_scheduled_prompt_opens_a_turn(self):
        fired = prompt("Check the job.", isMeta=True, turnOrigin="scheduled")
        self.assertIsNone(self.answer([prompt("Thoughts?"), *LOST, RESULT, *WHOLE, fired, *WHOLE]))
        self.assertIsNotNone(self.answer([prompt("Thoughts?"), *WHOLE, fired, *LOST, RESULT, *WHOLE]))

    def test_one_that_cannot_look_says_so(self):
        for stdin in ("not json", "{}", json.dumps({"transcript_path": "/nowhere.jsonl"})):
            with self.subTest(stdin=stdin):
                self.assertIn("nothing says whether", condensed.hook(stdin)["systemMessage"])

    def test_the_grilling_skill_alone_runs_this_hook_as_a_turn_ends(self):
        skill = (condensed.REPO / ".claude/skills/grilling/SKILL.md").read_text()
        _, frontmatter, _ = skill.split("---\n", 2)
        self.assertRegex(frontmatter, r"(?m)^hooks:\n  Stop:\n(    .*\n)*? +command: .*scripts/condensed\.py\S* --hook$")
        self.assertNotIn("condensed.py", (condensed.REPO / ".claude/settings.json").read_text())


class Prose(unittest.TestCase):
    def test_a_scheduled_prompt_is_not_the_user_s_words(self):
        fired = prompt("Check the job.", isMeta=True, turnOrigin="scheduled")
        self.assertNotIn("Check the job.", condensed.prose([prompt("Thoughts?"), fired, *WHOLE]))

    def test_each_side_is_there_as_shown_and_no_tool_call_is(self):
        question = {"question": "Which?", "options": [{"label": "A", "description": "the first"}]}
        dialog = {"type": "tool_use", "id": "q", "name": "AskUserQuestion", "input": {"questions": [question]}}
        answer = {"type": "tool_result", "tool_use_id": "q", "content": "Which? = A"}
        shown = condensed.prose(
            [
                prompt("Thoughts?", origin={"kind": "human"}),
                prompt("Base directory for this skill", isMeta=True),
                prompt("<command-name>/clear</command-name>"),
                *LOST,
                RESULT,
                *said("m4", dialog),
                {"type": "user", "message": {"role": "user", "content": [answer]}},
                prompt("<task-notification>done", origin={"kind": "task-notification"}),
                *WHOLE,
            ]
        )
        self.assertEqual(
            shown.split("\n\n"),
            [
                "=== USER\nThoughts?",
                "=== SESSION, shown to the user only as this paraphrase\nOption (b) is the one to use.",
                "=== SESSION, in the question dialog\nWhich?\n- A: the first",
                "=== USER, answering the dialog\nWhich? = A",
                "=== SESSION\nDone.",
            ],
        )

    def test_a_session_not_there_is_said(self):
        with contextlib.redirect_stderr(io.StringIO()) as err:
            self.assertEqual(condensed.main(["--prose", "nowhere", "--transcripts", "/nowhere"]), 2)
        self.assertIn("no transcript", err.getvalue())


class Scan(unittest.TestCase):
    def verdict(self, **versions: tuple[int, int, int]) -> tuple[bool, str]:
        return condensed.verdict({v.replace("_", "."): condensed.Tally(*n) for v, n in versions.items()})

    def test_the_newest_version_with_messages_enough_is_judged(self):
        self.assertTrue(self.verdict(v2_1_99=(900, 0, 0), v2_1_345=(900, 12, 0), v2_1_346=(3, 0, 0))[0])
        sees, why = self.verdict(v2_1_99=(900, 12, 0), v2_1_345=(900, 0, 0))
        self.assertFalse(sees)
        self.assertIn("2.1.345", why)

    def test_long_text_arriving_whole_is_the_reason_gone_and_not_a_blind_hook(self):
        sees, why = self.verdict(v2_1_400=(900, 0, 30))
        self.assertTrue(sees)
        self.assertIn("outlived", why)

    def test_too_few_messages_judge_nothing(self):
        self.assertTrue(self.verdict(v2_1_345=(3, 0, 0))[0])

    def test_transcripts_are_counted_by_version(self):
        kept = said("m3", text("x" * (condensed.LONG + 1)), TOOL, version="2.1.400")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory, "session.jsonl")
            path.write_text("".join(json.dumps(r) + "\n" for r in [*LOST, *WHOLE, *kept]))
            found = condensed.tally([path])
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(condensed.scan(Path(directory), days=1), 0)
        self.assertEqual(found, {"2.1.345": condensed.Tally(1, 1, 0), "2.1.400": condensed.Tally(1, 0, 1)})
        self.assertIn("2.1.400", out.getvalue())


if __name__ == "__main__":
    unittest.main()
