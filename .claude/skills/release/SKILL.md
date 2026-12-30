---
name: release
description: Prepare a `pgdt` release on the maintainer's machine — check the tree and the Debian pin, bump the version and commit, rehearse what the release workflows run, and stop with the commands the maintainer runs; once it is published, move the docs to the new version. Use when the user invokes /release, or asks to cut, prepare or rehearse a release.
---

A release is cut in three hands: **this skill makes one commit and a
rehearsal, and once the release is published the docs' commit naming it
(step 6); the maintainer pushes, dispatches the build, attaches the arm64
archive and tags; CI owns the x86-64 bytes, and the rehearsal the arm64 ones**
(`scripts/release_ci.py`, "Build first, tag second";
`docs/design/decisions.md`, "D109"). **Nothing before publication leaves the machine** — no
`git push`, no `gh workflow run`, no `release_ci.py attach`, no tag — since a
draft is visible to anyone with access to the repository and a tag is a
`releases.atom` entry at once. It asks the maintainer one
question, in step 2.

## 1. Refuse

Stop, saying which, on any of:

- `git status --porcelain` printing anything.
- `mise run check` not ending green (the whole check, not `--affected`).
- `python3 scripts/debian_window.py` exiting non-zero: it reads the Dockerfile's
  Debian pin against Debian's release days and refuses a codename under six
  months old and a predecessor kept twelve months past its successor's
  release. Its `ok:` line, where the pin may move but need not, goes to the
  maintainer in step 5.

## 2. Say what is being released

`V` is `[workspace.package] version` in the root `Cargo.toml`. It is released
when `git ls-remote --tags origin refs/tags/v<V>` names a tag, and not
otherwise; read it from the remote, a local tag proving nothing, and a
`git ls-remote` that fails is a stop, not an empty answer.

- **`V` unreleased** (the first release, or one whose bump already landed):
  `V` is the next version. Cut it as it stands unless the maintainer asks to
  move it.
- **`V` released**: show `git log --oneline v<V>..HEAD` and ask which kind of
  release this is. **Pre-1.0 the minor moves at every release (`0.N.x` →
  `0.(N+1).0`), the patch only for a release whose changes are all fixes** —
  say which commits are not fixes if the maintainer picks the patch.

## 3. Bump and commit

Skip when `V` is cut as it stands. Otherwise edit that one `version = "…"` line,
then `cd scripts && uv run release.py run -- cargo check --workspace` to move
`Cargo.lock`'s member entries, the tree mounted in the image. `git diff`
must show those two files and nothing else; anything more is a mistake to
revert, not a release. Then `git add Cargo.toml Cargo.lock` and commit as
`Release v<V>`.

The rehearsal comes after the commit, since it reads the manifest's version and
the commit's time, so it builds what the SHA step 5 prints will build; an
unpushed commit is as reversible as an edit.

## 4. Rehearse

The workflows' own commands, run for both targets at once rather than a job a
target, with the scripts' tests beside them and without `preflight` and
`draft`, which reach GitHub: the image, both targets' release builds, both `THIRD-PARTY-NOTICES` under the allow-list, the
x86-64 suite, the archives, the smoke run of the x86-64 one, the checksums,
and the container image built from both archives and its amd64 platform run.
arm64 is a build only: this host runs no arm64 code. The arm64 archive in
`dist/` is the one step 5 attaches, so nothing touches `dist/` after it.

**It runs long**, so per `CLAUDE.md`, "Long-running processes": detached and
logging under `runs/<machine>/`. Unlike a sweep it is watched, by the maintainer's
choice: the release is the whole of the session's work and step 5 is owed as
soon as it ends. The log's last line is `REHEARSAL OK <ID>` or
`REHEARSAL FAILED <ID>`, so its end is read from the log, never from a process.

```sh
V=<the version>; R=runs${PGDT_MACHINE:+/$PGDT_MACHINE}/release-v$V; mkdir -p $R
ID=$(git rev-parse HEAD)
setsid bash -c "set -euo pipefail
trap 'echo REHEARSAL FAILED $ID' EXIT
(cd scripts && uv run release.py image \
  && uv run release.py build --release --target=x86_64-unknown-linux-gnu --target=aarch64-unknown-linux-gnu \
  && uv run release.py notices && uv run release.py suite \
  && uv run python -m unittest test_release test_release_ci test_release_container test_debian_window)
python3 scripts/release_ci.py archive
python3 scripts/release_ci.py smoke --target=x86_64-unknown-linux-gnu
python3 scripts/release_ci.py checksums
python3 scripts/release_container.py build
python3 scripts/release_container.py smoke
trap - EXIT
echo REHEARSAL OK $ID" > $R/rehearsal.log 2>&1 < /dev/null &
```

Then `CronCreate` a recurring job every 30 minutes, on off-minutes
(`17,47 * * * *`), whose prompt names the log, `V` and `ID` and says: read the
log's last line; on `REHEARSAL OK <ID>`, `CronDelete` this job and do
`/release`'s step 5; on `REHEARSAL FAILED <ID>`, `CronDelete` it and report the
failing step from the log's tail; otherwise report one line of progress and
stop. Print the log's path and the job's ID, and end the turn: the job carries
the release from here. It lives only as long as the session, so **on a later
run,
with `V`, `R` and `ID` computed as above, step 4 is done if
`$R/rehearsal.log` ends with `REHEARSAL OK <ID>`**; a log
without it, or for another commit, is a failure to read or a rehearsal to
launch again. **A failed rehearsal keeps the `Release v<V>` commit**: the next
run finds `V` unreleased, skips step 3 and rehearses `HEAD` again, so a fix
lands as a commit after it and is what step 5 names. Only to abandon the
release, with that commit still at `HEAD` and unpushed, `git reset --keep
HEAD~1` undoes it.

## 5. Stop

`SHA=$(git rev-parse HEAD)` and print, for the maintainer to run:

```sh
git push origin main
gh workflow run release-build -f ref=<SHA>
# once the draft exists (gh release view v<V>), from this clean checkout of <SHA>:
python3 scripts/release_ci.py attach
# the message is the Release body; either, so a Markdown heading survives:
git tag -a v<V> <SHA> -F <R>/notes.md --cleanup=whitespace
git -c core.commentChar=';' tag -a v<V> <SHA>             # or pasted into the editor
git push origin v<V>
```

**Both forms are needed because a heading is a comment to git**: `git tag`'s
default cleanup strips every line opening with `#`, from the editor and from
`-F` alike, and no config key sets a tag's cleanup. In the editor,
`--cleanup=whitespace` would keep git's own `#` template lines, so the comment
character moves instead, and a line opening with `;` is what is lost.

`attach` uploads the rehearsal's arm64 archive and a `SHA256SUMS` over both
archives, refusing a dirty tree, a draft of another commit, and CI's x86-64
archive unless it is the rehearsal's byte for byte (D109). **A refusal there
is a build input the two did not share**, found before anything is attached:
relay it and stop, the release waiting on that input being found. The tag's
workflow runs the draft's arm64 archive on real arm64 before it publishes,
and pushes, runs and tags the container image from both archives
(`scripts/release_container.py`). **GHCR makes a new package private**
(`release-invariants.md`, "RL4"): while
`gh api users/<owner>/packages/container/<repo> --jq .visibility` says
`private` (a token without `read:packages` reads it as not found), tell the
maintainer to make it public in the package's settings once the workflow has
pushed.

and the path of the release notes drafted below, which the maintainer edits
before tagging: **the text is theirs, the draft an aid to it**. **The tag must
be annotated**: the publish workflow refuses a
lightweight one, and a draft built from another commit. Say that
**publishing makes the release immutable**, so a mistake in it is a new
version, and that [`docs/manual/installing.md`](../../../docs/manual/installing.md)
is how it is verified from outside. Relay step 1's `ok:` line if the Debian pin
is in its six-to-twelve-month band. A rehearsal, an `attach` or a publication
meeting something unexpected of GitHub or of an installer is a walk of
[`docs/design/release-invariants.md`](../../../docs/design/release-invariants.md)
before anything is worked around.

## 6. Name the release in the docs

Once `gh release view v<V> --json isDraft` says `false`, the docs move to it:
never before, since a doc naming an unpublished version is an install that
404s. **A run finding `V` released does this first** where the docs still
name an earlier one, and a session carrying the release does it at
publication.

Search `README.md` and `docs/manual/` with `rg` for every earlier release's
version and minor line (`git tag -l 'v*'`), not only the last one's, since a
site skipped once falls further behind. A hit naming a `pgdt` release a user
installs (an archive's version, an image's tag, an example of either) moves
to `V` or its minor line; a dependency's version or a figure's decimal stays.
`release/rpm/pgdt.spec` moves with them, its source being the tag's: `Version`,
a `%changelog` entry, and `License` where a crate linked on Linux brings a
licence it lacks (the RPM's `LICENSE.dependencies` lists every crate's).
`python3 scripts/rpm.py build`, once the tag is out, shows that it builds.
`git diff` must touch those files alone; commit as `Docs name v<V>`. Its push
is the maintainer's, printed as `git push origin main`, unless the maintainer
has handed the session the release to finish, when it pushes.

## The release notes

Draft them into `$R/notes.md` (step 4's `R`) from
[`notes-template.md`](notes-template.md), off `git log v<previous>..<SHA>`,
before printing step 5. The maintainer's edit of v0.3.0's
(`https://github.com/mwinters0/pgdt/releases/tag/v0.3.0`) is the reference
for tone and length.

- **The opening sentence is the five-second summary**: what a user gets, and
  that something breaks if it does — "Support for gzip, and some breaking
  renames for uniformity." It may grow further paragraphs, as a commit's
  subject grows a body, only when one sentence truly cannot carry what a user
  must know before the lists.
- **Sections in the template's order, each left out when empty.** ⚠️ CAUTION
  holds the template's cache line when `CACHE_FORMAT_VERSION` differs from
  the previous tag's, which pre-1.0 is nearly always.
- **💥 Breaking changes is every change that needs a user to act**: a renamed
  command, flag or file, an output a script parses changing shape — whatever
  makes a script calling `pgdt` or a user's habit stop working. Each item says
  what to do where the rename alone does not ("…so you should simply
  `rm *.dtcache`").
- **🚀 Features takes `feat`; 🔧 Fixes takes `fix` and `perf`.** A commit no
  user can observe — docs, tests, harness, refactors — is left out.
- **An item is one or two short sentences of user-visible effect**, prefixed
  `<kind>(<scope>):`, never the mechanism or a docs link unless a user needs it
  to act, and ends with `( <URL> )`, one
  `https://github.com/mwinters0/pgdt/commit/<full SHA>` per commit it covers,
  space-separated.
