# CLAUDE.md

Guidance for Claude Code in this repository. `README.md` is the project
overview. **The code is the ground truth**: read the module before its doc,
and the data (`runs/`, `measurements.md`'s tables, a profile) before a claim
about it. Docs here exist to locate ground truth quickly and to record
decisions the code cannot explain, nothing more.

## Commands

```sh
mise run check [--affected] [--rerun]             # the round's checks, once a tree: a pass is reused, a run in progress waited for; logs in `check/` under `runs/<machine>/`
cd scripts && uv run release.py run -- cargo check --workspace   # any cargo build or test: in the image, the tree mounted
cd scripts && uv run release.py run -- cargo nextest run -p <crate> [--test <target>] [<filter>]   # part of the suite; nextest pinned in mise.toml
cargo fmt                                         # config: rustfmt.toml
cd scripts && INSTA_UPDATE=always uv run release.py run -- cargo test -p <crate> --test <target>   # accept snapshots (no cargo-insta here)
python3 scripts/contained.py [--memory 4g] -- <binary> <args>   # any built binary, perf, heaptrack: the image, a limit
(cd scripts && uv run release.py build --features introspect --target-dir <own>)  # the instrument; never timed

cd scripts && uv run generate_fixtures.py [--version 13..18] [--skip-dumps] [--skip-oracle]
cd scripts && uv run measure.py --list|--stale|--check|--figure <id>|--all|--render <run-dir>|--count-pair <parent>[..<change>]|--count-span <base>..<tip>
cd scripts && uv run measure.py --koji-recipe [--wrap] | --profile-recipe | --heaptrack-recipe | --callgrind-recipe | --slot-recipe | --placement-recipe   # printed, never run
cd scripts && uv run release.py image|build|bench|suite|notices|run   # the release image; pgdt built in it, held to its glibc; a bench, the suite, the notices, one command there
python3 scripts/release_ci.py preflight|archive|smoke|checksums|draft|publish   # what the release workflows run beside release.py and release_container.py (build|push|smoke|tag: the GHCR image); and rpm.py (build|srpm|smoke|image): a user's own RPM of a published release, no part of one
python3 scripts/debian_window.py      # the image's Debian pin against the window a release allows; `/release`'s step
cd scripts && uv run citations.py     # every `<doc>.md`, "section" citation resolved
cd scripts && uv run deficiencies.py  # KD index vs the code marker carrying each detail, vs phase index
cd scripts && uv run upstream.py      # the upstream register vs the `upstream: UF<k>` marker at each site
cd scripts && uv run seam_register.py # the `S<k>` register vs the `seam: S<k>` marker at each site
cd scripts && uv run pg_refuses.py && uv run timescaledb_invariants.py && uv run xz_invariants.py  # each `pg-refuses: I<n>`, `timescaledb: TS<n>`, `xz: XZ<n>` marker vs its entry's "Relied on by"
cd scripts && uv run major_differences.py  # the `VD<n>` register, and no `VD<n>` cited outside it
cd scripts && uv run repoint.py       # the record's caps, and its growth since the last blind read; red means /repoint
cd scripts && uv run file_limits.py   # every .rs and every .py under scripts/ against the size limits (`docs/process.md`, "Seams"); red means /seams
cd scripts && uv run layering.py     # the crate graph (D68, D74) off `cargo metadata`, what an embedder may name, each root on `unsafe` (D27)
cd scripts && uv run module_graph.py [--design <doc>] [--docs]  # every module edge one-way, off rust-analyzer and the scripts' `ast`; a design's moves checked before a cut
cd scripts && uv run concepts.py     # every production .rs and script claimed by one concept in `docs/design/concepts.md`
cd scripts && uv run oracle_register.py && uv run floor_mapping.py && uv run oracle_differences.py
cd scripts && uv run emitter_register.py [--extract]   # --extract reads $POSTGRES_<major>_SOURCE_DIR; a doc or script names any upstream checkout by its variable, never a path (`CONTRIBUTING.md`, "Source checkouts")
cd scripts && uv run python -m unittest test_<script>   # one script's own tests; the harness's: discover -s measurement -t .
```

Every `scripts/*.py` has a `--help` and a `test_*.py`, `measure.py`'s beside its package's
modules; the harness's own rules are asserted there, not remembered here.

## Long-running processes

Anything over ~10 minutes (a `measure.py --all` sweep, a `pgdt` run on the koji
dump) launches detached with `setsid`, logging under `runs/<machine>/` (`PGDT_MACHINE`;
`runs/` where unset), and is watched (a `Monitor` until-loop, never a sleep) to its
**first timed reading** only: a preflight, staging or untimed-builder failure lands
before it, while someone can act. Past it, **never waited on or monitored** — that expires
the prompt cache. Then record the launch and its log in today's history entry. Stop it by process
group (`pkill -g <pgid>`); nothing else builds or tests while a sweep runs.
`measure.py --koji-recipe` prints the koji invocation with every path filled
in; its load-bearing details are asserted by `scripts/measurement/recipes/test_koji.py`.
Never edit a `runs/` orchestration script while it is running.

## Where things are, and when to read them

- `docs/design/concepts.md` — the concept map: each concept, the modules
  holding it in every crate, and why each crate holds its part. **Read it
  before deciding where new code goes**, grilling a phase, or a seams round.
- `docs/design/decisions.md` — the decisions the code cannot explain, one
  numbered `D<k>` entry each, bodies by topic under `decisions/`, this file
  the index: anticipatory shapes, chosen defaults, measured refusals, and the
  layering rules. **Read the topic file for a mechanism before changing it or
  proposing an optimization to it**; most obvious optimizations carry a refusal
  already. Cite an entry, never restate it; an entry is capped, the register metered.
- `docs/design/roadmap.md` — goals, "Standing rules", and the phase index.
  **Read "Standing rules" before a design decision a later phase inherits.**
  A phase is `P<k>`, allocated on discovery, never renumbered or reused; its
  spec is `docs/design/roadmap-P<k>-<slug>.md`, its inbox
  `…-inbox.md` (read and drained when the phase is grilled). The open
  phase is the index's `Current` row; the index's order says which is next,
  and a phase is grilled and specified before code is written.
- `docs/status/out-of-band.md` — work belonging to no phase. **Read it whole
  before allocating an `M<k>`** and before picking up unscheduled work.
- `docs/status/deficiencies.md` — the `KD<k>` register. **Read it before
  grilling or specifying a phase, admitting an `M<k>`, or proposing a change
  to a mechanism**; each entry's detail is at its code marker. Beside it,
  `seam-findings.md`, the `S<k>` register of antipatterns left for later.
- `docs/status/upstream.md` — the `UF<k>` register: dependency defects and
  limits we wait on upstream to fix. **Invoke `upstream-issue` before working
  around a dependency's defect, and `upgrade-deps` before any dependency
  upgrade**; the first holds the register's rules.
- `docs/design/postgres-invariants.md` (`I<n>`), `runtime-invariants.md`
  (`RT<n>`), `release-invariants.md` (`RL<n>`), `timescaledb-invariants.md` (`TS<n>`),
  `xz-invariants.md` (`XZ<n>`) — what decisions rely on in `pg_dump`'s output, the
  environment, where a release is published, TimescaleDB, and `.xz` and its decoders. **Add an entry when a decision
  starts depending on one; walk each at the triggers its header names.** A
  difference between majors nothing depends on yet is a `VD<n>` in `postgres-major-differences.md`:
  **file one when you find it, and read the file before adding an invariant about a major.**
- `docs/design/measurements.md` — every performance figure, with the command
  that reproduces it; "The apparatus" holds the rules for taking one. **Read
  before any performance claim.** `scripts/measure.py` takes the figures and
  emits the tables; **a table is never hand-edited** and a re-take is
  `--figure <id>`, never a one-off script. **Run `measure.py --stale` before
  reasoning from a figure**, and re-take a red one first. Red is otherwise
  the resting state: no commit owes an acknowledgement, no wrap a sweep.
- The `evidence` skill governs what a reading may be concluded to mean.
  **Invoke it before concluding anything from a benchmark, profile or RSS
  reading, or fitting a model.** Which instrument to reach for is
  `roadmap.md`, "Attribution is introspective; only the gate is blind".
- `docs/design/threading.md` — why work runs on the threads it does: the threading `D<k>`s' ADR.
  **Read it before changing a reader's threading or proposing affinity or a pool.**
- `docs/design/pg-dump-compatibility.md` — which `pg_dump` variants are tested, untested, unsupported.
- `docs/manual/` — user-facing; no design rationale.
- `docs/process.md` — the development process. **Don't read it directly:
  invoke the `process` skill** before implementing or wrapping a phase or
  slice, writing a spec, repointing, or updating `STATUS.md`. It holds the
  rules for the deficiency register (`KD<k>`), "Decisions worth another
  look", inboxes, repointing, and the keystone.
- `docs/status/STATUS.md` — what is built. `docs/status/history/YYYY-MM-DD.md`
  — only what a future session must pick up and discoveries that changed the
  plan, written as settled facts; rules in `docs/status/history/README.md`.

A citation names a document and a section; `citations.py` resolves every one: run it after rewriting a heading.

## Standing rules

- **Pre-1.0**: no backwards-compatibility or API-stability guarantee. No shims, no migration caveats.
- **The library never replaces cache data automatically** — see `decisions.md`'s cache entry before touching a cache path.
- **Every cargo build or test, and every reading, runs in a memory-limited container**: one on the host is unbounded
  and can take the machine with it. A build is `mise run check` or `cd scripts && uv run release.py run -- cargo …`,
  a reading `scripts/contained.py`, whose hook refuses either outside. None on an `introspect` build is timed.
- **Find code with `rg`; settle callers, references and impls with `LSP`**, and
  confirm with `rg` where it cannot see ([`.claude/CLAUDE.md`](.claude/CLAUDE.md)).
- **Document what _is_, not what _was_**, inside `docs/status/history/` too. A
  fact is stated once, in one place, and cited everywhere else; a number is
  stated only in `measurements.md`. If something is worth keeping as history,
  the maintainer will ask.
- **We do not make design decisions based on implementation cost** — we
  shouldn't reinvent available wheels, but the elegance and correctness of our
  final 1.0 design is all that matters.
- **Claude Code's auto-memory (`~/.claude/projects/…/memory/`) is not used
  here**: it is machine-local, and development may move machines. A lesson
  goes into the repo, in the doc or skill that governs it, proposed to the
  maintainer first if it adds a rule.
- **Commit completed work without waiting for the maintainer's approval**: a commit can always be amended.
- **Push only when asked, unless `CLAUDE.local.md` says when** (`CONTRIBUTING.md`, "Working from more than one machine").
- **What the user must know goes in the turn's last message.** Text before a
  tool call, past a sentence or two, reaches them only as another model's
  paraphrase: write one short sentence there, and repeat at the end any answer
  given before acting. In `grilling`, a `Stop` hook (`condensed.py`) checks it.
- **The session scratchpad is not a home.** Before a session or round reports,
  what a later one needs moves to `runs/<machine>/` or a data directory
  `CLAUDE.local.md` names, and the record (notes doc, history entry, handoff
  doc) says where; the rest is deleted, a `SessionEnd` hook the backstop.
  Nothing expected past ~100 MiB — another commit's build or target dir, a
  generated dump — is written there even briefly.
