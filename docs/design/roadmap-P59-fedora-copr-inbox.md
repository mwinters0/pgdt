# P59 inbox — facts filed for its grilling

Evidence P59 (a Fedora COPR) will need. **This is a queue, not a document**: when P59 is
grilled, walk every entry, fold it into the spec or discard it as stale, and
delete this file. See `docs/process.md`, "Inboxes: facts filed by destination".

The first entry is what was built and run on 2026-12-27; the rest is Fedora's state on 2026-12-24, read and not built
but where an entry says otherwise. Read each source again rather than trusting an entry that has aged.

---

## A spec file that builds locally stands, and is where the phase starts

**Fact.** `release/rpm/pgdt.spec` builds v0.5.0 for x86-64 on Fedora 45 with its Rust 1.100.1, offline, from the tag's
source and a `cargo vendor` archive; `scripts/rpm.py` makes the source RPM, the RPM in a memory-limited container, and a
run of what installs, and `mock` takes the same source RPM. It answers, for a user's own build and not yet for a COPR:

- **The profile is Cargo's `rpm` under thin LTO, with line tables** (`%rustflags_debuginfo` at 1). At six jobs its
  processes hold 7.1 GiB at the peak, so it fits a standard builder's 8 GB, and the peak goes with the crates compiling
  at once rather than the link: 9.4 GiB at nine jobs, 10.9 at fourteen. `rpm.py` gives each job a share of the limit for
  that reason; a builder's own 4 CPUs need none.
- **"D105"'s fat LTO is `--with fat_lto`**, and its link beside those line tables holds 19.2 GiB. No speed was read: what
  thin costs is `measurements.md`'s "What link-time optimization buys the shipped build", read on another compiler and
  without Fedora's flags.
- **The readings** are `runs/rpm-20261227/README.txt`, on the machine `he` is worked on.
- **`%check` runs the binary, not the suite**: `--version`, a `parse` and a `query` of a committed fixture.
- **The licence tag is the crates linked on Linux**, each as it states its own. `%cargo_license_summary` names four
  more, of crates only another platform links and of `unicode-ident`, which only the compiler runs, so the two are
  compared by hand when the version moves. The package carries
  Fedora's list of crates and licences, not the licence texts a release's `THIRD-PARTY-NOTICES` reproduces: whether a
  binary a COPR distributes owes them is open.
- **`pgdt --version` says `(unreleased)`**, `PGDT_RELEASE_VERSION` being left to the release's own build
  (`crates/pgdt/src/version.rs`), and `(profile: unknown)`: Cargo 1.100 builds a script's output into
  `<profile>/build/<package>/<hash>/out`, a level `crates/pgdt/build.rs` does not look past. `M426` meets the same, its
  test failing there as meant.

Not done: arm64, where the outliner flag is in the spec and no build has been made; a Fedora other than 45; an update of
one installed version by another; the C libraries the crates compile in, declared by their crates alone
(`bundled(crate(zstd-sys))`, no `bundled(zstd)`); a man page.

**Why P59 cares.** What is left of the phase is the COPR itself: its builders' memory, arm64, who makes the source RPM
there, and what is promised of the binary.

**Origin.** `M463`, the maintainer's request for a spec file anyone can build from, 2026-12-27.

---

## The shipped profile does not fit a standard COPR builder, and an RPM build makes it larger

**Fact.** A standard COPR builder has 8 GB and 4 vCPUs. The shipped fat link peaks past that on both architectures
(`runs/m422-build-peaks/peaks.txt`, `runs/m421-arm64-link/README.txt`), and on arm64 at twice x86-64's unless rustc is
told `-C llvm-args=-enable-machine-outliner=never`, which `scripts/release.py` says and a spec file would have to
([`../status/upstream.md`](../status/upstream.md), "UF10"). Fedora's `%cargo_prep` writes a profile
`rpm` that inherits `release`, so its fat LTO, and adds full debuginfo and one codegen unit
(`runs/fedora-packaging-20261224/macros.cargo`); on x86-64 line tables alone took the same link to 16.4–17 GB. The
x86-64 `release-thin` and `release-default` builds peaked at 5.3 and 6.5 GB, without debuginfo, and perhaps with
dependencies already compiled, so neither shows the RPM build fits.

The way out the spec takes is thin LTO with `%rustflags_debuginfo` at 1; untried are LTO off and a high-performance
builder, given to a project on request, 64 GB on x86-64, arm64's size unread. COPR asks that those be left for builds a
standard one takes hours over.

**Why P59 cares.** It decides the profile, against "D105". What dropping LTO costs is `measurements.md`'s "What
link-time optimization buys the shipped build"; Fedora's frame pointers are a cost that figure does not hold.

**Origin.** The maintainer's question on a COPR, 2026-12-24. COPR's sizes:
<https://fedora-copr.github.io//posts/throwing-224-cores-to-rpmbuild>, and its documentation's "Builders in Fedora Copr
are too slow!"; a like case, <https://github.com/fedora-copr/copr/issues/4550>. *Contingent on* COPR's
builders.

---

## The build is Fedora's compiler, offline, and most of our tooling is not in it

**Fact.** Fedora 44, 45 and Rawhide carry Rust 1.100.1 and no `rustup`, so `rust-toolchain.toml` is ignored. An RPM
build takes its crates from a `cargo vendor` archive, 47 MB for v0.5.0's whole lock file, `Cargo.lock` kept under
`%cargo_prep -v`. Building `pgdt` needs neither `mise`, `uv`, CMake nor the release image. The suite does not carry over:
Fedora packages no `cargo-nextest`, some tests run `uv`, others `xz` or gibibyte dumps, and `check.py` runs it under more
memory than a standard builder has.

**Why P59 cares.** It decides which tests `%check` runs, and whether a compiler we do not pin is one we test on.

**Origin.** The same reading. *Contingent on* `M426`, which moves our own pin.

---

## Packit builds in COPR from the repository, and does not bring a package into Fedora

**Fact.** Packit is a GitHub App over a `.packit.yaml` and a spec file, its user holding a Fedora account; its
`copr_build` job runs on a pull request, a commit or a release. It handles one source archive by default, so the
vendored one is made and named by an action of ours (<https://packit.dev/docs/configuration/actions>). Its Fedora jobs
update a package that exists: a first one goes through a review, and a sponsor for someone not yet a packager.

**Why P59 cares.** It is the phase's second half, and the archive's action is most of its work.

**Origin.** The same reading.

---

## Two things `pgdt.spec` states that no reading here holds

**Fact.** That thin LTO fits a standard builder's memory is read for x86-64 alone, arm64 never built; and that
`cargo-rpm-macros` 26, the spec's floor, has `%cargo_prep -v` is stated and unread, the version it was built with being
later.

**Why P59 cares.** A COPR builds both architectures, and takes whatever macros its Fedora has.

**Origin.** The 2026-12-30 read of the spec file.

---

## What Fedora itself would ask, which a spec file should not foreclose

**Fact.** Of 389 third-party crates `pgdt` builds from, Rawhide packages a compatible version of at most 293, another
version of 27 and none of 69, DataFusion's 33 and the AWS SDK's 20 among them
(`runs/fedora-packaging-20261224/rawhide-crates.txt`). So a Fedora package would vendor, which the Rust guidelines
discourage, allow, and ask to be declared crate by crate; each crate's security fixes would be the packager's. Fedora
allows `aws-lc` through its Rust crates for rustls since August 2026 and left copies inside vendored archives unsettled
(<https://forge.fedoraproject.org/fesco/tickets/issues/3679>). The guidelines prefer the system's zstd, xz and mimalloc
to bundled ones. ppc64le and s390x are built too unless excluded with a reason, neither ever tried here, s390x
big-endian. A contribution largely taken from an AI tool says so.

**Why P59 cares.** The phase leaves that package open without doing it: `cargo_vendor_manifest`, the license tag and the
vendored archive cost little written in from the start.

**Origin.** The same reading; <https://docs.fedoraproject.org/en-US/packaging-guidelines/Rust/>.
