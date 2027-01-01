# Contributing

Setting a machine up to work on `pgdump_query`. What each command *does* is
[`CLAUDE.md`](CLAUDE.md)'s command reference, which this file does not repeat;
the decisions the code cannot explain are [`docs/design/decisions.md`](docs/design/decisions.md); the code is the ground truth for the rest.

## Building and testing

A Rust toolchain and `cargo test --workspace` are the whole story for the
library and the CLI, under the Rust release `rust-toolchain.toml` pins, which
`rustup` installs on first use. `cargo nextest run --workspace`, the one `mise.toml` pins,
runs the same tests a process each and several at once, and leaves the
doctests to `cargo test --workspace --doc`. The Python-side checks under `scripts/` — the fixture
generator, the oracles, the measurement harness — run under `uv`, from that
directory. [`CLAUDE.md`](CLAUDE.md) lists every one of them with its purpose.

**Plain `cargo` on the host is for a contributor with no container runtime.**
This project's own Claude sessions never build or test on the host: a build
there is unbounded in memory, and a whole-workspace one can take the machine
with it. Each runs in the release image under a limit instead — `mise run
check`, or `cd scripts && uv run release.py run -- cargo …`, the tree mounted
and written in place — and a hook refuses a host one
([`CLAUDE.md`](CLAUDE.md), "Standing rules"). With a runtime, that is the way
to run them by hand too.

**`mise run check`, the round's checks, needs a container runtime as well**:
it runs its cargo checks in the release image, `release/Dockerfile`, under a
memory limit (`scripts/check.py`), so the runtime must build and run that
image — `docker` unless `PGDT_CONTAINER` names another, such as `sudo nerdctl`
or `podman`. It names the runtime of every container the scripts start, the
fixtures' and the generators' too, and must run without asking for a password;
what a run is given on it is `scripts/container_runtime.py`'s.

**Taking a figure needs one thing more** of that runtime: that it run the
release image's base, which every figure runs in, beside the image itself, in
which the harness builds every binary it times and the static resident-set
helper `peak-rss` and instruction counter `count-instructions`. A sweep's
preflight builds the helper and starts it and `pgdt` in the pinned image
before the first reading, refusing where either cannot be built or run; a
sweep taking `release-profile` also counts `/bin/true` there under
`CAP_PERFMON`, refusing where the kernel or the runtime will not let the
counter open. **And root, for a few named actions**: dropping the page cache,
reading and toggling the scheduler's cache-aware knobs, pinning governors —
`scripts/pgdt_elevate.py`'s, run through `sudo`, held to the committed file
before the first reading; only a cold regime's needs it to run
("System changes" below).

**One test file is opt-in**, and it is the only thing a full run leaves
unexercised: `crates/pgdt/tests/http_conformance.rs` reads a dump over HTTP from a
**real** static origin rather than from the misbehaving one the other remote
tests build in-process, which is what says whether that in-process server
encodes our own misreading of HTTP. Serve `fixtures/` from any static server
that answers **ranged GETs** — `nginx`, `caddy file-server`, an object store's
public URL — and point the run at the one object it reads:

```sh
PGDT_HTTP_CONFORMANCE_URL=http://127.0.0.1:8091/fixtures/16/edge_cases/default.sql \
  cargo test -p pgdt --test http_conformance
```

Unset, those tests pass having done nothing, which is why CI and every other
checkout need no server. Set, nothing is skipped: an unreachable URL, an object
that is not that fixture byte for byte, and a server that ignores `Range` each
fail by name. Python's `http.server` is one of the last — it answers `200` to a
`Range` request and serves the whole file.

**A second variable reaches a compressed object**, whose footer walk is a
backward chain of very small ranged GETs down one connection — the request
cadence the in-process oracle can least stand in for, since it closes every
connection it answers. There is no committed `.xz` to point at and there cannot
be one: `xz` output is not reproducible across versions, so what the tests
compare is the **plaintext** the reader hands back, and the object is one you
make. It must decompress to that same fixture and be more than one stream of
more than one block, which is what gives the walk a per-stream cost and the
reader something to seek in:

```sh
f=fixtures/16/edge_cases/default.sql
half=$(( $(wc -c < "$f") / 2 ))
{ head -c "$half" "$f" | xz --block-size=512 -c
  tail -c +$((half + 1)) "$f" | xz --block-size=512 -c
} > /srv/www/default.sql.xz     # wherever the server serves from

PGDT_HTTP_CONFORMANCE_XZ_URL=http://127.0.0.1:8091/default.sql.xz \
  cargo test -p pgdt --test http_conformance
```

The two variables are independent: either, both or neither may be set, and
each turns on the tests that need it. An object under the compressed one that
is not `.xz`, holds another dump, or has only one stream or one block fails by
name like everything else here.

**In the release image the same URLs work**:
`cd scripts && PGDT_HTTP_CONFORMANCE_URL=… uv run release.py run -- cargo test -p pgdt --test http_conformance`.
`release.py run` hands the container every `PGDT_HTTP_CONFORMANCE_*` variable
set on the host and, where one names a URL, the host's network
(`--network host`, `release.run_network`), so a server on the host's
`127.0.0.1` answers there at the same address.

## Cutting a release

`/release` (`.claude/skills/release/SKILL.md`) prepares one on the maintainer's
machine and stops before anything leaves it; the push, the `release-build`
dispatch and the annotated tag are the maintainer's own. It needs what taking a
figure does — a container runtime that can build the release image — and
network access: `scripts/debian_window.py` fetches Debian's release days to
check the image's pin is inside the window a release allows, and `gh`,
authenticated for the repository, dispatches the build and watches for the
draft. A release is verified from outside as a user does it
([installing](docs/manual/installing.md), "Verify").

## Profiling

**Every profile, recording and probe runs in the release image under a memory
limit** (`scripts/contained.py`, [`measurements.md`](docs/design/measurements.md),
"The apparatus"), and the image carries what one needs: `perf`, `heaptrack`,
`strace`, and `libc6-dbg`, which apt holds to the image's own libc. So nothing
is installed on the host. **Those symbols are a requirement, not a nicety**:
without them roughly half of a warm `parse` profile arrives as bare addresses
inside `libc.so.6`, and those are `__memmove_avx_unaligned_erms` and
`__memset_avx2_unaligned_erms`, exactly the two functions the performance work
exists to look at. A report read outside the image, against another libc,
resolves none of them and still looks plausible.

The binary profiled is built in the image too (`release.py build`), so it runs
on the libc its symbols describe; a host build may need a newer glibc than the
image's. `perf` needs no sysctl where `perf_event_paranoid` is 2 or less: that
permits user-space sampling of one's own processes, which the container's
unconfined seccomp lets through.

### Taking a profile

`cd scripts && uv run measure.py --profile-recipe` prints the whole sequence
with every path filled in, and runs none of it. Read
[`CLAUDE.md`](CLAUDE.md)'s "A profile is not a figure" before treating anything
it produces as a measurement.

## Machine-specific setup

Paths, volumes, sample datasets and local services differ per machine and are
deliberately not in this file or in `CLAUDE.md`. They live in two gitignored
files: `mise.local.toml`, the environment every script reads, and
`CLAUDE.local.md`, the machine described for a session. On a new machine, copy
[`mise.local.toml.example`](mise.local.toml.example) and
[`CLAUDE.local.md.example`](CLAUDE.local.md.example) to those names, fill each
in, and run `mise exec -- python3 scripts/machine_setup.py check`. Neither
template is loaded as it stands, by mise or by Claude Code.

### Working from more than one machine

Several machines work on this tree at once, each with its own Claude sessions,
under these rules. A machine's own part of them, its branch and when it pushes,
is in its `CLAUDE.local.md`.

- **One machine owns `main`**, `cid` today: it alone commits there, and pushes
  it whenever `mise run check` passes on what is pushed.
- **Every other machine works on a branch named for it** (`he`), which it alone
  commits to and pushes, `--force-with-lease` after a rebase. **It is rebased onto
  `origin/main` and never merged, in either direction**: the owner reviews each
  commit and cherry-picks it. After a pick is pushed, `git rebase --onto
  origin/main <the last commit picked>` drops what landed, whose copies on
  `main` carry more than it did.
- **A branch's commit is one item, green under `mise run check` there**, its
  message holding its evidence and `id: TBD`. The check is of the commit's own
  tree, so no untracked file sits in the checkout while it runs.
- **Ids are allocated, and the record written, on `main` alone**: an `M<k>`,
  `KD<k>` or any other register's number, a ledger row, `STATUS.md`, a history
  entry. Two branches allocating would spend one number twice. What a branch's
  machine must remember before then, a run it launched among it, goes under its
  own directory of `runs/`.
- **A machine writes under `runs/<machine>/` alone**, the name `PGDT_MACHINE`
  gives in its `mise.local.toml` (`scripts/run_output.py`): `mise run check`,
  the harness and its recipes write there, and a job directory made by hand goes
  there too. The rest of `runs/` it only reads: what was written before the rule
  stays where documents cite it, and another machine's directory is a copy.
  `runs/` is shared by syncthing from `cid`, whose untracked `runs/.stignore`
  is the one line `#include shared.stignore`; a machine receiving it names in
  its own what it wrote outside its directory, which a revert deletes otherwise.
  A sitting pauses it where the machine names the commands that do
  (`docs/design/measurements.md`, "The apparatus"), its disk and CPU use moving
  readings otherwise.
- **Work is claimed on `main` before it is started elsewhere**: its checklist
  line or ledger row names the machine that has it, and a session on another
  leaves it.
- **A branch prefixed with a machine's name** (`he-p53-images`) is pushed only
  where nothing else will do, and is temporary: an item on `main` names it and
  what resolves it, and whoever lands that deletes it.
- **The published figures are `main`'s owner's** until readings carry the
  machine they were taken on
  ([`docs/design/roadmap-P57-routine-sittings.md`](docs/design/roadmap-P57-routine-sittings.md)).

### System changes

Some machines need a change outside the repository before the scripts run
there. `scripts/machine_setup.py` makes each one: run it as yourself, never
under `sudo`, with the environment `mise.local.toml` sets (`mise exec --`).
`check` changes nothing and names what is missing; `apply` prints each
missing change's commands, asks, and runs them through `sudo`, so it is safe
to run again; `undo` removes what `apply` installed.

```sh
mise exec -- python3 scripts/machine_setup.py check
mise exec -- python3 scripts/machine_setup.py apply
```

Every change it makes, for making it by hand instead:

| Change | Needed where | What it is |
|---|---|---|
| `cpuset-delegation` | the container runtime `PGDT_CONTAINER` names runs rootless (podman, or nerdctl, as a user) | `/etc/systemd/system/user@.service.d/pgdt-delegate.conf` holding `[Service]` and `Delegate=cpu cpuset io memory pids`, then `systemctl daemon-reload`. systemd then delegates the `cpuset` controller to each user's manager, so `--cpuset-cpus` is honoured: `release.py`'s reserved cores (`PGDT_RELEASE_RESERVE_CORES`) and the harness's pinned legs (`--pin-cpus`), each refused before its container starts where it is not. It takes effect at the user's next login, once every session of theirs has ended. |
| `elevate-helper` | your sudo asks for a password (`sudo -n -k true` fails) | `scripts/pgdt_elevate.py` copied to `/usr/local/libexec/pgdt-elevate` by `install -D -o root -g root -m 0755`, then `restorecon` on it where SELinux's tools are installed. A sudoers rule naming a file in the checkout would be root for anyone who can write the checkout, so the rule below names this root-owned copy. It is in place while it is the committed file byte for byte, root's and mode 0755: re-run `apply` after a commit changes the helper, which a sitting refuses to start without. |
| `elevate-sudoers` | the same | `/etc/sudoers.d/pgdt-elevate`, mode 0440 root:root, holding the one line `<you> ALL=(root) NOPASSWD: /usr/local/libexec/pgdt-elevate`, checked by `visudo -cf -` before it is installed, then `restorecon` on it likewise. It lets you run that copy, and nothing else, as root without a password, so a sitting runs unattended. The file is root's alone to read, so it is in place where `sudo -n -k /usr/local/libexec/pgdt-elevate identity` runs, which only prints the copy's hash; never where `sudo -l` lists it, which by sudoers' default `listpw=any` needs no password once any one of your rules is NOPASSWD, and succeeds for a command allowed only with one. Then set `PGDT_MEASURE_SUDO="sudo -n"` and `PGDT_MEASURE_ELEVATE=/usr/local/libexec/pgdt-elevate` in `mise.local.toml`. |

**The measurement harness's only work as root is the helper's named
actions** (`scripts/pgdt_elevate.py`: `identity`, `drop-caches`, `governor
<governor> <cpu-list>`, `llc-read`, `llc-write 0|1`), each run as
`$PGDT_MEASURE_SUDO $PGDT_MEASURE_ELEVATE <action>`; it takes no path and no
shell text. `PGDT_MEASURE_SUDO` is the prefix, `sudo` unless set;
`PGDT_MEASURE_ELEVATE` the helper, the committed file unless set. Where sudo
asks for no password, the defaults need nothing installed; where it does, the
two items above and the two variables. Before a sitting's first reading its
preflight runs `identity` that way, and refuses a helper that is not the
committed file, naming `apply`. One that does not run is refused only where a
selected figure drops the page cache (a cold regime, or `--count-cells` over
such a cell); elsewhere the sitting goes on, the scheduler's knobs recorded
as not read and a `--pin-governor` left unpinned and unpublishable. A dry run
runs none of it.

### Source checkouts

An upstream source tree a script or a doc reads is named by an environment
variable, never by its path: a doc's command writes `"$POSTGRES_18_SOURCE_DIR"`,
and a script reads the variable and refuses to guess. Set the ones you need in
`mise.local.toml` (gitignored), which mise loads into every shell and task here:

```toml
[env]
POSTGRES_18_SOURCE_DIR = "/path/to/postgres/release-v18.7"
TIMESCALEDB_SOURCE_DIR = "/path/to/timescaledb"
```

| Variable | Points at | Read by |
|---|---|---|
| `POSTGRES_13_SOURCE_DIR` … `POSTGRES_19_SOURCE_DIR` | a Postgres source tree of that major, at the minor `scripts/generate_fixtures.py`'s `ROUTINE_VERSIONS` pins there (19, which it does not pin yet: the newest release) | `emitter_register.py --extract`; the `Re-verify` commands in `docs/design/postgres-invariants.md` and `postgres-major-differences.md` |
| `TIMESCALEDB_SOURCE_DIR` | a TimescaleDB clone holding every release tag | the sources `docs/design/timescaledb-invariants.md` cites |

None is needed to build, test or run `mise run check`. A script that needs one
stops and names it; one that can do part of its work without it — `emitter_register.py
--extract` over every major — warns loudly about what it skipped and does the
rest. `cd scripts && uv run source_dirs.py` reports each variable's state.

A checkout read at a version gets one variable a version rather than a root
with a layout assumed under it. A new variable is added to
`scripts/source_dirs.py`'s `REGISTER` and to this table together, which
`scripts/test_source_dirs.py` holds, along with every `*_SOURCE_DIR` a
checked-in file names but a dated history entry or a phase doc.

### Measurement locations

`scripts/measure.py` reads and writes outside the repo in places only a machine
can name, and records no default for any of them. Set them in
`mise.local.toml` as above:

| Variable | Names | Needed by |
|---|---|---|
| `PGDT_MEASURE_CACHE_DIR` | a directory for the generated inputs, kept between sittings; the cold figures read them in place, so a disk, not tmpfs | every sitting, `--count-pair`, `--count-span`, and the profile, heaptrack and callgrind recipes |
| `PGDT_MEASURE_ALLOC_BUILD_ROOT` | a directory for the harness's own cargo target dirs (the legs, the instrument, a `--baseline` commit's build, the recipes' builds), each a full build | the same |
| `PGDT_MEASURE_NVME_DIR` | a directory on an NVMe device, the cold-NVMe figures' staging area | a sitting taking a cold-NVMe figure |
| `PGDT_MEASURE_HDD_DIR` | a directory on a rotational disk, the cold-HDD legs' staging area | a sitting taking a figure with a cold-HDD leg |
| `PGDT_KOJI_DUMP` | the koji sample: a plain-format `pg_dump` of Fedora's Koji database | `--koji-recipe` |
| `PGDT_KOJI_XZ` | the koji sample's `.xz` download, one block a stream | a sitting taking the figure that reads `koji_xz` |

A directory that does not exist is created, parents included. A sitting, a
count pair or a recipe is refused before anything runs or prints where one it
needs is unset, is a koji file that is not there, or is on a `/tmp` or `/var/tmp`
private to the session, which no container sees; `--list`, `--stale`, `--check`
and `--render` need none. The koji sample here is whatever dump you hold: the
project's own readings were taken on one dump held unchanged, and a newer one
differs in size, version and content.
