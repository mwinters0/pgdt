---
name: grilling
description: Grill the user relentlessly about a plan, decision, or idea. Use when the user wants to stress-test their thinking, or uses any 'grill' trigger phrases.
hooks:
  Stop:
    - hooks:
        - type: command
          command: python3 "${CLAUDE_PROJECT_DIR:-.}/scripts/condensed.py" --hook
          timeout: 10000
---

Interview the user relentlessly until you reach a shared understanding. Map this as a **design tree**: every decision branches into the decisions that hang off it.

Work the tree in **rounds**. The **frontier** is every decision whose prerequisites are already settled: the questions you can ask _now_ without guessing at answers you haven't heard yet. Ask from the frontier in one round: number each question and give your recommended answer. Then wait for the user's answers before the next round.

**Ask at most 3 questions per round.** When the frontier is wider than that, ask the three whose answers unblock the most of the rest, and hold the others for a later round.

Format a round like so:

```
❓ **Q1** - **<question title>**: <question body, might be multiple paragraphs, including multiple choices>

➡️ <your recommended answer>

---

❓ **Q2** - **<question title>**: <question body, might be multiple paragraphs, including multiple choices>

➡️ <your recommended answer>
```

Each round the user answers reshapes the tree: settled decisions push the frontier outward and unblock questions that depended on them. Recompute the frontier and ask the next round. A question whose answer depends on another question still open in this round belongs to a _later_ round, not this one.

**Write the settled decisions into the docs after every round, before asking the next one.** A decision that lives only in the conversation is a decision that dies with the context window: record it where it belongs — the plan doc, the design doc, whatever the project's conventions say — as soon as the user settles it. Also record the *facts* you found while grilling, not just the conclusions they led to. This is not a wrap-up step at the end of the session; a session that gets interrupted mid-tree should leave every answer so far already written down.

**Record every specific the user gives you, not only the answers to your questions.** When they hand you a concrete rule, threshold, name, constraint, or account of how their system actually behaves, it goes into the documents in the same turn — do not carry it in conversation and do not batch it for the end. That is what makes the session checkpointable: the user can stop at any point, and can circle back to an earlier answer's implications against a written record rather than a memory of what was said. State briefly what you recorded and where.

If an answer invalidates something already written, amend it in the same turn and say what changed.

**A round is the message that ends its turn, and it stands alone.** The user may be shown only a paraphrase of anything longer written before a tool call (`CLAUDE.md`, "Standing rules"), so your answer to what they asked, a recommendation you withdrew and why, and every fact a question rests on are in the round itself, given again if you said them before recording. Run `python3 scripts/condensed.py --scan` before the first round: red means the hook that catches a slip is blind, and you say so to the user.

Finding _facts_ is your job, never the user's. When a frontier question needs a fact from the environment (filesystem, tools, upstream source), dispatch a sub-agent to find it — don't ask the user for anything you could look up yourself. **Don't block on it**: a running exploration is an unsettled prerequisite, so only the questions downstream of it wait for the sub-agent to report — ask the rest of the frontier now. The _decisions_ are the user's; put each to them and wait.

The session is done when the frontier is empty: every branch of the design tree visited, nothing left silently assumed.

**Once the frontier is empty, audit what the user was told, before committing**, where the session wrote or changed a spec; a stand-in's grilling (`/gm`) skips it, no one having been told. You remember saying what may never have arrived, so you are not the one to judge it, and neither is a fork.

1. `python3 scripts/condensed.py --prose > <scratchpad>/prose.txt`, and a diff of the docs the session changed beside it.
2. One fresh `general-purpose` agent, `model: "sonnet"`, gets the two files and nothing from you about what was agreed. It sorts each decision, default, tradeoff, scope line and rejected alternative the diff adds into: the user agreed; was told and did not object; was told something different; was never told. It quotes the spec's words, and the conversation's where there are any, and reports the last two groups alone. A paraphrase counts for what it says and no more.
3. Check each finding against both files and drop the false ones.
4. A finding is **substantial** if the user might have decided otherwise knowing it: a scope, a behaviour a person meets, a cost, a tradeoff, something told one way and written another. Put those to them as one last round, and commit after their answers. With none, commit without asking, and name the small ones in your closing message.

**Once the frontier is empty, commit what the session recorded without asking.** Run the repo's consistency checks, then commit the docs you wrote and nothing else. The user's answers were the go-ahead, so a session never ends on "everything is done, should I commit?". If a skill invoked this one and has its own commit rule (`/dwal`'s step 6, `/repoint`'s review of its findings, "do not commit" under `/gm`), that rule governs instead. If the session ends with the frontier not empty, commit nothing, and say which decisions are open.

Committing the record is not acting on it. Do not implement the plan until the user confirms you have reached a shared understanding.
