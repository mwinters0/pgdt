#!/usr/bin/env python3
"""Catch what a session wrote to the user and the user was never shown.

**Text written before a tool call reaches the user as another model's paraphrase
of it, once it is longer than a sentence or two**, the original kept nowhere; the
message that ends a turn arrives whole. So a session believes it has told the
user what it has not, and neither can see it. The rule is `CLAUDE.md`'s, under
"Standing rules"; this is its check. Both halves are observed, not documented,
and so is the trace it reads in Claude Code's transcript: a message whose first
thinking block is empty, as every one is here, followed by a thinking block that
is not, which is the paraphrase, and no text block (`paraphrase`).

`--hook` is the check: a Claude Code `Stop` hook the `grilling` skill declares
(`.claude/skills/grilling/SKILL.md`), so it runs from that skill's first use in
a session to the session's end, and in no session without it. It reads the turn
that is ending and, where it holds such a message, keeps the session from
stopping once, quoting each paraphrase, so that it says what was lost while it
still holds the original. It never stops a session twice running.

`--scan` asks whether the trace is still there to be read: over this project's
recent transcripts, a version of Claude Code at a time, how many messages that
call a tool were paraphrased and how many kept a long text. It exits 1 where the
newest version with enough of them shows neither, the hook then being blind.

`--prose` prints what the user and the session said to each other, as the user
was shown it, a paraphrase marked as one and a question put by the question
dialog with its answer, every other tool call left out: what the grilling
skill's audit holds a spec to.

Usage:

    python3 scripts/condensed.py --hook < event.json
    python3 scripts/condensed.py --scan [--days 14] [--transcripts DIR]
    python3 scripts/condensed.py --prose [SESSION]      # this session's by default
    cd scripts && uv run python -m unittest test_condensed
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Iterable, Iterator, Sequence

REPO = Path(__file__).resolve().parent.parent

#: A text before a tool call longer than this is one that is paraphrased,
#: nearly every one kept being shorter: what `--scan` counts as a long one kept.
LONG = 400

#: The fewest messages calling a tool that a version is judged by. About one in
#: sixty was paraphrased where this was written, so a version with this many and
#: none is no accident.
ENOUGH = 500

REASON = """\
Text you wrote before a tool call this turn was replaced by a paraphrase on its way to the user \
(`CLAUDE.md`, "Standing rules"). What they were shown instead:

{shown}

You still hold the original. If it carried anything they need and your last message does not say it -- an answer, \
a finding, a tradeoff, a correction, a caveat -- say it now, whole and on its own, with no tool call after it. \
If nothing was lost, reply with one short line saying so."""

BLIND = "scripts/condensed.py: {why}, so nothing says whether text was lost on its way to you this turn"


@dataclass
class Message:
    """One message of the model's, its blocks gathered from the records each is
    written as."""

    version: str = ""
    blocks: list[dict] = field(default_factory=list)

    @property
    def calls_tool(self) -> bool:
        return any(b.get("type") == "tool_use" for b in self.blocks)

    @property
    def text(self) -> str:
        return "".join(b.get("text") or "" for b in self.blocks if b.get("type") == "text")


def records(path: Path) -> Iterator[dict]:
    """Each record of the transcript at `path`, a line that is none passed over:
    the last may be half written."""
    with path.open(errors="replace") as lines:
        for line in lines:
            try:
                record = json.loads(line)
            except json.JSONDecodeError:
                continue
            if isinstance(record, dict):
                yield record


def _content(record: dict) -> object:
    message = record.get("message")
    return message.get("content") if isinstance(message, dict) else None


def is_prompt(record: dict) -> bool:
    """Whether `record` opens a turn: the user's, or what woke the session, and
    neither a tool's result nor what the harness adds to a turn. A scheduled
    prompt is marked the harness's too, and its `turnOrigin` tells it apart."""
    if record.get("type") != "user" or (record.get("isMeta") and not record.get("turnOrigin")):
        return False
    content = _content(record)
    if isinstance(content, str):
        return True
    return isinstance(content, list) and not any(b.get("type") == "tool_result" for b in content)


def last_turn(transcript: Iterable[dict]) -> list[dict]:
    """The records from the last prompt on."""
    turn: list[dict] = []
    for record in transcript:
        if is_prompt(record):
            turn = []
        turn.append(record)
    return turn


def messages(transcript: Iterable[dict]) -> list[Message]:
    """The model's messages, in order."""
    found: dict[str, Message] = {}
    for record in transcript:
        content = _content(record)
        if record.get("type") != "assistant" or not isinstance(content, list):
            continue
        message = found.setdefault(record["message"].get("id") or str(len(found)), Message())
        message.version = record.get("version") or ""
        message.blocks.extend(b for b in content if isinstance(b, dict))
    return list(found.values())


def paraphrase(message: Message) -> str | None:
    """What the user was shown in place of what `message` said, or `None` where
    it was shown as written."""
    if message.text:
        return None
    for before, block in zip(message.blocks, message.blocks[1:]):
        if before.get("type") == block.get("type") == "thinking" and not before.get("thinking"):
            if shown := (block.get("thinking") or "").strip():
                return shown
    return None


def hook(stdin: str) -> dict | None:
    """What a `Stop` event is answered, or `None` to let the session stop."""
    try:
        event = json.loads(stdin)
    except json.JSONDecodeError:
        return {"systemMessage": BLIND.format(why="its event does not read")}
    if event.get("stop_hook_active"):
        return None
    path = event.get("transcript_path")
    if not path or not Path(path).is_file():
        return {"systemMessage": BLIND.format(why=f"no transcript at {path}")}
    shown = [p for m in messages(last_turn(records(Path(path)))) if (p := paraphrase(m))]
    if not shown:
        return None
    quoted = "\n\n".join(f"> {' '.join(p.split())}" for p in shown)
    return {"decision": "block", "reason": REASON.format(shown=quoted)}


def _asked(record: dict) -> dict[str, list[str]]:
    """The question dialogs `record` opens, each its questions and options."""
    content = _content(record)
    found = {}
    for block in content if isinstance(content, list) else []:
        if block.get("type") == "tool_use" and block.get("name") == "AskUserQuestion":
            found[block.get("id")] = [
                "\n".join([q.get("question") or "", *(f"- {o.get('label')}: {o.get('description')}" for o in q.get("options") or [])])
                for q in (block.get("input") or {}).get("questions") or []
            ]
    return found


def _answered(record: dict, asked: set[str]) -> str:
    """What the user answered a dialog of `asked`, where `record` holds it."""
    content = _content(record)
    said = []
    for block in content if isinstance(content, list) else []:
        if block.get("type") == "tool_result" and block.get("tool_use_id") in asked:
            result = block.get("content")
            parts = result if isinstance(result, list) else [{"text": result}]
            said.extend(part.get("text") or "" for part in parts)
    return "\n".join(said)


def prose(transcript: Iterable[dict]) -> str:
    """What each side said, in order, as the user was shown it."""
    said: list[tuple[str, str]] = []
    asked: set[str] = set()
    transcript = list(transcript)
    by_id: dict[str, list[dict]] = {}
    for record in transcript:
        if record.get("type") == "assistant" and isinstance(_content(record), list):
            by_id.setdefault(record["message"].get("id"), []).append(record)
    for record in transcript:
        content = _content(record)
        if is_prompt(record):
            if record.get("isMeta") or (record.get("origin") or {}).get("kind", "human") != "human":
                continue
            words = content if isinstance(content, str) else "\n".join(b.get("text") or "" for b in content)
            if not words.startswith(("<command-", "<local-command-")):
                said.append(("USER", words))
        elif record.get("type") == "user":
            if answer := _answered(record, asked):
                said.append(("USER, answering the dialog", answer))
        elif written := by_id.pop((record.get("message") or {}).get("id"), []):
            [message] = messages(written)
            if message.text:
                said.append(("SESSION", message.text))
            elif shown := paraphrase(message):
                said.append(("SESSION, shown to the user only as this paraphrase", shown))
            for part in written:
                for id, questions in _asked(part).items():
                    asked.add(id)
                    said.append(("SESSION, in the question dialog", "\n\n".join(questions)))
    return "\n\n".join(f"=== {who}\n{words.strip()}" for who, words in said)


@dataclass
class Tally:
    calling: int = 0
    paraphrased: int = 0
    long_kept: int = 0


def tally(transcripts: Iterable[Path]) -> dict[str, Tally]:
    """Each version's messages that call a tool, over `transcripts`."""
    found: dict[str, Tally] = {}
    for path in transcripts:
        for message in messages(records(path)):
            if not message.calls_tool:
                continue
            counted = found.setdefault(message.version, Tally())
            counted.calling += 1
            counted.paraphrased += paraphrase(message) is not None
            counted.long_kept += len(message.text) > LONG
    return found


def _ordered(version: str) -> tuple[int, ...]:
    return tuple(int(n) for n in re.findall(r"\d+", version))


def verdict(found: dict[str, Tally]) -> tuple[bool, str]:
    """Whether the hook can still see, by the newest version with messages
    enough, and why."""
    enough = [v for v, counted in found.items() if counted.calling >= ENOUGH]
    if not enough:
        return True, f"no version with {ENOUGH} messages calling a tool to judge by"
    newest = max(enough, key=_ordered)
    counted = found[newest]
    if counted.long_kept > counted.paraphrased:
        return True, f"{newest} keeps long text before a tool call: the rule and the hook may have outlived their reason"
    if counted.paraphrased:
        return True, f"{newest} still leaves the trace the hook reads"
    return False, f"{newest} leaves neither a paraphrase nor a long text: the trace has changed, and the hook is blind"


def transcripts_dir() -> Path:
    """Where Claude Code keeps this repository's transcripts."""
    return Path.home() / ".claude" / "projects" / re.sub(r"[^A-Za-z0-9]", "-", str(REPO))


def scan(directory: Path, days: float) -> int:
    since = time.time() - days * 86400
    found = tally(p for p in sorted(directory.rglob("*.jsonl")) if p.stat().st_mtime >= since)
    for version in sorted(found, key=_ordered):
        counted = found[version]
        print(
            f"{version:12} {counted.calling:6} messages calling a tool, {counted.paraphrased:4} paraphrased, "
            f"{counted.long_kept:4} with a text past {LONG} characters kept"
        )
    sees, why = verdict(found)
    print(f"condensed: {why}")
    return 0 if sees else 1


def main(args: Sequence[str] | None = None) -> int:
    p = argparse.ArgumentParser(
        prog="condensed.py", description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--hook", action="store_true", help="answer a Stop event on stdin")
    mode.add_argument("--scan", action="store_true", help="whether the trace is still there to be read; 1 where not")
    mode.add_argument(
        "--prose",
        nargs="?",
        const=os.environ.get("CLAUDE_CODE_SESSION_ID", ""),
        metavar="SESSION",
        help="what a session and its user said, as shown: an ID or a transcript's path, this session's by default",
    )
    p.add_argument("--days", type=float, default=14, help="how far back --scan reads (default: 14)")
    p.add_argument("--transcripts", type=Path, default=None, help="where transcripts are, this project's by default")
    parsed = p.parse_args(args)
    directory = parsed.transcripts or transcripts_dir()
    if parsed.scan:
        return scan(directory, parsed.days)
    if parsed.prose is not None:
        path = Path(parsed.prose) if parsed.prose.endswith(".jsonl") else directory / f"{parsed.prose}.jsonl"
        if not path.is_file():
            print(f"condensed.py: no transcript at {path}", file=sys.stderr)
            return 2
        print(prose(records(path)))
        return 0
    if answer := hook(sys.stdin.read()):
        print(json.dumps(answer))
    return 0


if __name__ == "__main__":
    sys.exit(main())
