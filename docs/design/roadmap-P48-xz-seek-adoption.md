# P48 — The `.xz` addressing layer is ours

**`xz-seek` moves into this workspace as `crates/pgdt-xz-seek`**, retiring the
vendored copy under `vendor/xz-seek/`, `scripts/vendor_xz_seek.py`,
`XZ_SEEK_SOURCE_DIR` and the protocol of requesting its changes of another
agent. The aim is that every later phase — P47's decode on the caller's thread,
P18's codecs, every seams round — meets the layer as ours to conform to this
architecture, rather than a shape this architecture conforms to. The record
already said so ([2026-12-01](../status/history/2026-12-01.md)) while the tree
said the reverse ([`decisions.md`](decisions.md), "D14"), and the seams tooling
cannot see `vendor/`: `concepts.py` claims only `crates/<crate>/src/`.

**Its first two slices harvest a record and land no code**; the move is
mechanical once they have decided ("Slices"). Grilled with the maintainer
([2026-12-02](../status/history/2026-12-02.md), "P48 allocated, grilled and
sliced").

## Decisions

- **A phase, first in the index**, ahead of P47: P47's fix may change this
  crate's decode path, and P18 inherits the layer after it. Rejected: an
  out-of-band item (it reverses D14 and the P18 inbox's publication call); P48
  after P47, or beside it (not disjoint mechanisms).
- **Imported as a snapshot**: one commit adds the crate at `xz-seek`'s
  `28bfc22`, naming it. The local checkout is the archive of its history,
  kept for reference and read by nothing; the maintainer deletes the GitHub
  repository, never published, once this phase lands, so no manifest or
  document here names it.
  Rejected: importing its 181 commits, whose messages cite its own `D<k>`, `P<k>`
  and slice numbers, a second meaning for each here, and most of which touch
  docs this phase deletes.
- **Its record is harvested, keystone-style**: each entry read against the
  code; what still binds re-allocated in this repo's registers above their
  watermarks; mechanism description and spent rejections cut; its STATUS,
  roadmap, ledger and history deleted, the archive holding them. Rejected: its
  record kept whole under its own prefixes (a second authority); dropped
  (its rejected alternatives exist nowhere else).
- **Extractability is preserved** (the maintainer's statement; roadmap.md,
  "A leaf crate stays extractable"): everything in `xz-seek` that serves it as a
  general-purpose crate survives the move — the mechanism is free, and it need
  not sit in the development hot path.
- **All four packages come, as flat sibling members**: `crates/pgdt-xz-seek`
  (library `pgdt_xz_seek`), `pgdt-xz-seek-harness`, `pgdt-xz-seek-fixtures` and
  `pgdt-xz-seek-cli`, the CLI `publish = false` and outside the release
  workflow; the one `cfg` becomes `pgdt_xz_seek_decoder_reuse`. Their tests run
  in the ordinary suite and in a whole round, `--affected` keeping them off a
  round that touches neither the crate nor what it depends on; the koji corpus
  pass stays a manual, detached run. Rejected: nested under one directory (the
  tooling reads `crates/<crate>/src/`); the harness folded into the library and
  the CLI left in the archive (both serve the general-purpose crate).
- **Both `-seek` crates are licensed `MIT OR Apache-2.0`**, `pgdt-gzip-seek`
  included, by a per-package override of the workspace's `Apache-2.0`, the root
  manifest's comment naming the exception: a leaf crate meant to be extractable
  is licensed as the general-purpose crate it may become.
- **Its invariants become a register here, `xz-invariants.md`, sigil `XZ<n>`**,
  each marked `xz: XZ<n>` at the site relying on it and checked against its
  "Relied on by" by a `scripts/xz_invariants.py` modelled on
  `timescaledb_invariants.py`; each entry harvested against the code, its
  "Relied on by" rewritten to the new `D<k>`s. Rejected: `runtime-invariants.md`
  (the environment, not a file format); prose inside the decisions.
- **Its figures cited by a decision are ported, the rest retired**: `F0`, `F2`,
  `F3` and `F4` become named figures of `scripts/measure.py`, its `bench` binary
  kept in the harness crate as their instrument and each re-taken in the
  container, the harvested entries citing the new ids; `F1` and `F5` retire
  unless the harvest finds a decision resting on them; its `measure.py` is
  deleted. Rejected: its apparatus kept beside the crate (a second home for a
  number); all retired (the crate's numbers then unreproducible).
- **The unsafe-free configuration stays a checked claim**: `unsafe_free.py` and
  its test move to `scripts/`, retargeted at `pgdt-xz-seek`, run by `check.py`,
  and `--no-default-features --features xz4rust` joins `check.py`'s feature
  builds, tested and linted, as `pgdt-gzip-seek`'s engines are. Its
  `citations`, `deficiencies`, `repoint` and `measure` scripts are dropped, this
  repo's own covering them.
- **Nothing reads the old checkout**: `XZ_SEEK_SOURCE_DIR` leaves
  `source_dirs.py`, `CONTRIBUTING.md`, `mise.local.toml` and the `upgrade-deps`
  skill; `CLAUDE.local.md`'s section shrinks to the archive's path, and the
  protocol of requesting changes of an `@xz-seek` agent is struck.
- **Its `initial.md` comes in frozen**, as
  `docs/design/historical/xz-seek-initial.md`, the citation of a requirement's
  origin, never of a live decision.
- **Its `P5` splits by what it is**: the format fact — a tar member resolves
  only by walking headers through the decompressed stream, so a member index is
  persisted — goes to P42's inbox, bearing on a tar archive read through `.xz`;
  the CLI's member addressing becomes a "Future — wanted, unscheduled" item,
  carrying its inbox's three CLI entries (`-t` is `xz`'s `--test`, the
  positional arity, the sidecar envelope).
- **Placement** (the concept map, `layering.py`):
  - `pgdt-xz-seek` sits under "The byte sources", beside `pgdt-gzip-seek`: a
    leaf beneath io, naming no `pg_dump`, depending on no member. `pgdt-io`
    depends on it, and `pgdt-query`'s tests as a dev-dependency.
  - `-harness`'s sweep and corpus pass sit under a new concept, "Agreement with
    `xz`", the counterpart of "Agreement with PostgreSQL". Its `bench` binary
    sits under "Self-measurement", an instrument as `gzip-inflate` is.
  - `-fixtures` sits under "The fixture vocabulary".
  - `-cli` is a concept of its own, "The `xz-seek` CLI".
  - The harness may depend on the fixtures and the library; the CLI on the
    library, the other two as dev-dependencies only. No `pgdt` crate depends on
    any of the three. `layering.py`'s name bans move from `xz_seek` to
    `pgdt_xz_seek`.
- **The harvest precedes the move**:
  - It runs as no-code slices against `vendor/xz-seek/src/`, byte-identical to
    `28bfc22`.
  - Each entry is read blind against the code, as a repoint reads: a reader
    given only the code and the entry returns what the code does not bear out.
    What binds is kept, mechanism description and spent rejections are cut, and
    an entry overlapping one of ours is folded into ours.
  - Its output is a mapping table in the slice's notes, old handle to new or
    struck:
    - decisions take `D212` onward, in a topic file of their own under
      `decisions/`, "The `.xz` addressing layer";
    - live `KD<k>`s take `KD208` onward;
    - invariants keep their numbers, `I<n>` becoming `XZ<n>`.
  - The move then lands the crate, the registers' entries and every retagged
    comment and marker in one change, so no check reads a foreign handle as one
    of ours.
  - Rejected: moving first with the foreign handles made inert, which leaves
    comments citing what resolves nowhere, and binds the judgement of the
    harvest to the mechanics of the move in one review.
- **The READMEs carry what leaves with the crate**:
  - The library's `README.md` becomes `crates/pgdt-xz-seek/README.md`, with a
    section stating what an extraction moves: the four directories, the
    licence, and the two documents their comments and markers cite,
    `docs/design/decisions/xz.md` and `docs/design/xz-invariants.md`. It cites
    no archive, the name being an extraction's to decide.
  - The CLI's manual, `docs/manual/xz-seek.md`, becomes
    `crates/pgdt-xz-seek-cli/README.md`, `docs/manual/` being `pgdt`'s users'.
  - The manifests drop `repository` and `rust-version`, no member here carrying
    one and the toolchain pin standing for the second. They keep
    `description`, `keywords`, `categories` and `include`.
  - `pgdt-gzip-seek` gains its README at its extraction, not here.
- **The corpus is written inside its own crate**,
  `crates/pgdt-xz-seek-fixtures/generated/`, gitignored, so the crate extracts
  as it stands. Rejected: the target directory (a symlink here, and cleared by
  `cargo clean --profile dev` at every wrap); the root `fixtures/` (`pgdt`'s,
  read by `--affected` by path literal).
- **An unattended run settles the harvest whole**: every strike, fold and
  retired figure is listed in its slice's notes with its reason, the archive
  holding the original text, and the maintainer reviews it after the fact; no
  stop between the harvest and the move. Rejected: a stop for approval of the
  mapping before 48.3; the strikes as "Decisions worth another look" (capped at
  five).

## Facts the decisions rest on

- **The crate**: `src/` 12.3k lines with inline tests, `tests/` 5.3k; beside
  it `harness` (4.8k, five binaries), `fixtures-gen` (1.6k, no dependencies) and
  `xz-seek-cli` (1.7k + 1.1k tests, the `xz-seek` binary, nothing depends on it).
  No file is past `file_limits.py`'s limits. `src/lib.rs` already
  `forbid`s `unsafe`.
- **Its corpus directory is the workspace root's `fixtures/generated/`**
  (`fixtures-gen/src/lib.rs`, `corpus_dir`, the manifest's parent), which here
  would be `crates/fixtures/`, under the members glob; this repo's root
  `fixtures/` holds `pgdt`'s generated dumps. The release image mounts the
  checkout writable.
- **Its source cites its own handles**: `D<k>`, `I<n>`, `F<k>` in comments and
  `deficiency: KD<k>` markers, each a different meaning here.
- **Its oracle shells out**, as `pgdt`'s own tests already do (`xz_source.rs`,
  `remote.rs`, `line_bound.rs`), the release image installing `xz-utils`: the
  fixture corpus is built at test time by
  `fixtures_gen::ensure_corpus()` with the `xz` binary, into a gitignored
  directory stamped by its source; the sweep compares with `xz -dc | dd` under
  `sh`, the corpus pass with `cmp`, the table oracle is `xz --list -vv --robot`.
  `pgdt-gzip-seek`'s oracle is crates (`flate2`, `noodles-bgzf`), no tool.
- **Manifest differences**: `MIT OR Apache-2.0` against the workspace's
  `Apache-2.0`; `rust-version = "1.98"`; no `lints.workspace` (layering.py
  requires it of every member); `[lints.rust]` declaring
  `cfg(xz_seek_decoder_reuse)`; `[profile.dev] opt-level = 1`, which the
  workspace's dev profile already sets (dependencies at 2); features `liblzma`
  (default), `xz4rust`, `fast-checks` (default), `serde`, each linted by
  `check.py` once a member.
- **Its record**: `D1`–`D71` (one file, bodies ~510 characters, all under
  `ENTRY_CHARS`); `I1`–`I26` in `xz-invariants.md`; `KD1`–`KD12`, eight live,
  index in its STATUS, markers in `src/`; figures `F0`–`F5`, taken on the host,
  not in a container, of which `D<k>`s cite `F0` (D47), `F2` (D54), `F3` (D69)
  and `F4` (D19, D39, D69), and its STATUS `F1`, `F2`, `F5` as costs; phases to `P9` with `P5` (tar member addressing)
  sketched; `M1`–`M29`. Every sigil collides with one here; no `XZ<n>` sigil
  exists here.
- **`members = ["crates/*"]`** takes a new crate in by directory. No member
  sets `repository` or `rust-version`; `rust-toolchain.toml` pins 1.98.0.
  `pgdt-gzip-seek` has no README. `pgdt-query`
  reaches the crate too, as a dev-dependency of its tests; `layering.py`'s
  `GRAPH` lists no edge onto it today, it not being a member.
- **Nothing here depends on it being external** but D14, the root
  `Cargo.toml`'s comments and `exclude`, `concepts.md`, `vendor_xz_seek.py`,
  `source_dirs.py`, `CONTRIBUTING.md`, `release/about.toml`, the `upgrade-deps`
  skill, layering.py's name bans, and the P18 inbox; no `UF<k>` or `KD<k>`
  stance does.

## Slices

Review-sized, the judgement before the mechanics.

1. **48.1 — The decisions harvested.** `D1`–`D71` and its roadmap's
   "Standing decisions" read blind against `vendor/xz-seek/src/`; the notes carry the mapping — kept as `D212` onward,
   folded into an entry of ours, or struck, each with its reason — and every
   kept entry's text ready to land. No code.
2. **48.2 — The rest of the record harvested.** `I1`–`I26` to `XZ<n>`, kept or
   struck, "Relied on by" rewritten to the new `D<k>`s; the eight live
   `KD<k>`s to `KD208` onward; `F0`–`F5` to named figure ids or retired, and
   its measurements' other sections ("Correctness at scale", the koji pass, the
   machine-local observations) kept where a figure or an entry needs them;
   `P5` split. Notes only.
3. **48.3 — The move.** The four flat crates, renamed; both `-seek` crates
   dual-licensed; `lints.workspace`, the renamed `cfg`, the corpus directory;
   `vendor/` and `vendor_xz_seek.py` deleted; `layering.py`, `concepts.md`,
   `check.py`'s feature builds, `unsafe_free.py`; the harvested entries written
   into the new topic file under `decisions/`, `xz-invariants.md` with `xz_invariants.py`, and
   `deficiencies.md`, every comment and marker retagged — one change, so no
   check reads a foreign handle as ours. No byte a cache persists changes, and
   a cache's round trip says so.
4. **48.4 — The external framing retired from the prose.** D14 and D127
   rewritten; the P47 spec, `threading.md`, the `upgrade-deps` skill,
   `source_dirs.py`, `CONTRIBUTING.md`, `release/about.toml`,
   `CLAUDE.local.md` and `mise.local.toml`; `initial.md` imported frozen;
   `P5` into P42's inbox and "Future"; the two READMEs.
5. **48.5 — The figures ported.** `F0`, `F2`, `F3`, `F4` (and any the harvest
   kept) declared in `measure.py`, `bench` their instrument, `F4`'s `cfg` leg
   built in a target dir of its own.
6. **48.6 — The figures taken**, in the container on an idle machine, so the
   rows the harvested entries cite resolve to readings.
7. **48.7 — `pgdt-xz-seek`'s modules one-way**, admitted after 48.3 found its
   thirteen-module cycle (`module_graph.py`'s `OWED`): a seams round designs
   the crate's module tree, its moves checked by `--design`, and cuts toward
   it, leaving no `OWED` entry. Run before 48.6, whose figures read the crate's
   source. Rejected: owing it to P47, whose fix is unspecified and which the
   phase order puts after a layer already ours; keeping the archive's shape
   in `ACCEPTED` ([2026-12-02](../status/history/2026-12-02.md), "Decisions
   reviewed: the `.xz` layer's module cycle").
