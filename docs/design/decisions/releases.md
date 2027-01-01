# Releases (`release/`, `scripts/release.py`, `scripts/release_ci.py`, `scripts/debian_window.py`)

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. What a release is and how it is built, attested and
tested: the pinned Debian image and the glibc floor, the fat-LTO profile, arm64's archive, the release suite, CMake's
place, and the containers the round's suite is built and run in. `release/`, `scripts/release.py`,
`scripts/release_ci.py`.

### D104 A release is `pgdt` for Linux, linked against one digest-pinned Debian-stable image that also builds what the register times
Two targets, Linux on x86-64 and arm64; macOS waits on P34, Windows on an I/O layer that is `std::os::unix`. glibc, not
static musl: the shipped binary is the timed one (D13). The floor follows Debian stable: at least six months' grace for
a new stable, moved by twelve (`debian_window.py`). One digest-pinned `debian:trixie` image builds both targets and
every binary the register times, so one pin names the build's glibc, the floor and every figure's runtime, as
`rust-toolchain.toml` names one compiler; a target directory it fills is cleared once what compiles there moves
(`key_target`). Rejected: `cargo zigbuild` (zig's clang for every C dependency); a build runner per architecture (arm64
rehearsed nowhere locally); cargo-dist (no glibc floor); the Rust pin in the image alone; keying it on the image's tag
(moved by tools compiling nothing).

### D105 The shipped build is fat LTO in one codegen unit, the leg retiring the fewest instructions on the typed query
`[profile.release]` restates `release-fat`, the leg retiring the fewest `instructions:u` on every query row, `pgdt sql`
first (`release-profile`). The count ranks profiles because wall clock cannot: which leg leads in time moves with the
tree, and a profile outlives every tree. Nothing else is ranked by count, and the default leg is held to fat by the
roadmap's downstream-build rule. Fat is DataFusion's own profile (D13). Rejected: Cargo's default (more retired on every
row); thin LTO (more than fat on every query row; its quicker build our cost, not a user's); user time (as
layout-exposed). Reopens: thin's or the default's count at or below fat's on `pgdt sql`, or ahead in wall clock at
successive trees; DataFusion moving its profile. Code: `test_the_shipped_profile_is_the_fat_leg_restated`.

### D109 arm64's archive is built on the maintainer's machine and attested by its release alone; x86-64's is CI's, with build provenance
The arm64 archive is built in the pinned image on the maintainer's machine and attached to CI's draft: its fat link
(D105) passed what CI's runner holds until `TARGET_RUSTFLAGS`. The runner now holds it and makes the same bytes
(`runs/m455-arm64-ci/`), so this is reopened, and stands until the move to CI is grilled. Its one attestation is the
immutable release's, which `verify-asset` and mise's `github:` backend accept alone (RL1, RL2). Every in-image build
shares one constant `SOURCE_DATE_EPOCH`, keyed too, so a rehearsal makes CI's x86-64 archive and `attach` refuses
another. Rejected: the commit's time (a C object keeps its first); swap on the runner (a fat link paging);
`ubuntu-24.04-arm`, or a paid or self-hosted runner; an arm64-only profile (reopens D105); a keyless signature as the
maintainer (mise's backend fails it); `actions/attest` over the local build (provenance verifying and false). Reopens:
RL1 or RL2 failing. Code: `step_attach`, `CLOCK`.

### D110 The release suite is the round's, less the never-shipped measurement apparatus
`release.py suite` leaves out each member whose manifest sets `[package.metadata.pgdt] apparatus`; `mise run check`
still tests it. An attested build tests what ships: performance and its apparatus are verified on the maintainer's
machine before a cut, and the apparatus needs facilities a runner need not have (GitHub's x86-64 runner opened no
counter). Rejected: lowering the runner's `perf_event_paranoid` (no counter behind it); a counting test that skips where
the counter does not open (a broken counter passing here too); the apparatus listed in `release.py` (a new instrument
tested on the runner until someone edits it). Reopens: an instrument shipping, or a shipped member needing a facility a
runner lacks. Evidence: `test_the_apparatus_the_suite_leaves_out_is_a_dependency_of_no_member`.

### D111 CMake is a `mise.toml` pin for the apparatus, and a build is refused where a crate `pgdt` depends on ran it
CMake is a `mise.toml` pin, so the image has it, for the apparatus: zlib-ng's `libz-ng-sys` builds under nothing else.
The shipped build must not build `aws-lc-sys` under its CMake builder, whose compilation options are not its `cc`
builder's; while no shipped crate needs CMake, `release.py build` refuses any crate of `pgdt`'s normal-dependency
closure that left a `CMakeCache.txt`. Rejected: CMake absent (zlib-ng unbuildable where every figure's binary is built);
`AWS_LC_SYS_CMAKE_BUILDER=0` in the image (one crate guarded by name, another's fallback onto CMake unseen); Debian's
`cmake` (a version no checkout shares). Reopens: a shipped dependency built by CMake, the check then narrowed to
`aws-lc-sys`. Code: `cmake_caches`. Evidence: `test_release.py`'s `CMake`.

### D171 The GHCR image is the two archives on slim Debian, run on each architecture and tagged before the Release publishes
The image is each archive's files on `debian:<codename>-slim`, pinned by digest on the build image's codename (D104),
copied and never compiled, so one runner builds both platforms unemulated. The tag's workflow pushes it untagged from
the draft's archives, holds each platform's `pgdt` to its archive, runs it on that architecture, and tags `<version>`,
`<major>.<minor>` and `latest` before the publication, which waits on it. Only amd64 is attested (D109). Root by
default; the manual passes `--user`. Rejected: a build from source (other bytes than the release's); a push after the
publication (a release out with no image); provenance on the index (vouching for arm64's binary as CI's); a fixed
unprivileged user (no write into a mounted directory it does not own); BuildKit's own provenance (an `unknown/unknown`
manifest per platform). Reopens: D109 reopening. Code: `release_container.py`.

### D294 The round's suite is built and run in two containers, and each check beside it starts once it fits what the host has available
`check.py` builds the suite under the image's limit and runs it in a second container under `SUITE_MEMORY`. From the
build's exit each check in `BESIDE` starts, in order, once its limit fits with the run's and those still running, inside
`MemAvailable` at the round's start less `HOST_MARGIN`; one that never does runs after the suite. Why: linking takes far
more than the run, so a container at the build's limit leaves nothing beside it. Rejected: all beside or none (one too
large keeps every other after it); a lower limit to fit the sum (each is a measured peak); reading `MemAvailable` again
mid-run (it counts the running containers twice); lowering a live container's limit as its build ends (one runtime's
feature); a reserve off `MemTotal` (blind to the host's load); `check.py` stating the build's limit (a copy of
`MEMORY`). Reopens: what a run cannot give back nearing `SUITE_MEMORY` (its `anon`, not its `memory.peak`: RT9). Code:
`suite_check`, `Beside`, `host_room`. Evidence: `test_check`'s beside tests.

### D338 The `tested` check builds into a target directory of its own, inside the suite's
Neither build can reach the other's binary, in whatever order and beside whatever they run. Why: a binary's path names
no feature, so in one directory the instrument's `pgdt` and the suite's replace each other while the other's tests run
it, and a suite left testing the instrument fails nothing. The harness keeps each feature leg apart for the same reason
(`builds/leg_binaries.py`). Rejected: one directory with `tested` always after the suite (right only while nothing runs
beside it, and the overlap given up on every host); sharing the compiled objects alone, `build.build-dir` (a test's
`CARGO_BIN_EXE_` path is compiled in and cargo rebuilds none whose path moved, so one hand run of the set in the suite's
directory brings the fault back unseen). Reopens: cargo naming a binary by its features. Code: `tested_target`.
Evidence: `test_check`'s test of it.

### D349 The unit tests only a feature compiles are found by listing both builds and running the difference
`select_gated` lists the workspace's unit tests without the set and with it, and runs what the second alone holds, with
the set's `halves`. Why: what the compiler left out is the gate itself, however it is written, so a test added under the
feature is run with nobody naming it. Rejected: a list of names (every later session owes it an addition); reading the
`cfg`s off the source (a second reader of Rust's gates, a test it misreads passed over unseen); every unit test under
the feature (nearly all the suite's again, on its cores); the suite's own directory for the listing without the set
(D338's fault: it replaces the `pgdt` under the running suite). `halves` are named, nothing in the build marking a test
compiled in both that asserts something else in each; one gone, or no gated test found, fails the check. Costs: the
workspace's unit-test binaries built again beside the suite. Reopens: nextest or cargo naming a test's gate. Code:
`select_gated`, `gated_filter`. Evidence: `test_check`'s test of a gated set.

### D329 A host short of memory loses a container of ours, never the session, and refuses a build it has no room for
Every container a script starts states an `oom_score_adj` above any a login session's processes carry (RT38), CI's too.
The score is what protects: a check at the start sees nothing launched after it. A `build` is refused as well where its
limit is past `host_room`, so that limit is what a fat link needs; a profile with line tables keeps `MEMORY`. Rejected:
a figure's leg spared, the harness reading it dying first; refusing a check or the suite so (the suite's build fills
whatever limit it has with cache the kernel takes back, so its limit says nothing of its need, and a round would stop
where it now passes), or having it wait (on load nobody unattended ends); `MEMORY` for every build (refusing one for
want of room it never takes); a refusal on a host reserving no core (a CI runner, the build's alone). Reopens: a build's
`memory.peak` nearing its limit; a reading of what the suite's build cannot give back. Code: `run_argv`, `Build.memory`,
`refuse_short`. Evidence: `test_release`'s refusal test.
