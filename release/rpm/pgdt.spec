# `pgdt` as an RPM, built from a published release's source by Fedora's own
# compilers. `scripts/rpm.py` builds it in a container (`docs/manual/installing.md`,
# "Building an RPM"); the SRPM that makes holds every crate, so a build of it by
# `mock` or a COPR fetches none.
#
# **Another binary than the release's** (`docs/design/decisions.md`, "D104"):
# Fedora's Rust and not `rust-toolchain.toml`'s, its hardening flags and frame
# pointers, and its glibc. No published figure was taken on it. Every crate and
# the C each compiles are bundled at `Cargo.lock`'s versions, as in every other
# build of ours: Fedora packages only some of them.

# Thin LTO, which links in the memory a standard COPR builder has. The
# release's own profile, fat LTO (`docs/design/decisions.md`, "D105"), is
# `--with fat_lto`: beside debug information its link needs more than the
# limit `scripts/rpm.py` builds under (`MEMORY`).
%bcond fat_lto 0

# Line tables and no variables or types, in place of Fedora's full debug
# information, which the link holds in memory: a backtrace still names its
# lines.
%global rustflags_debuginfo 1

%ifarch aarch64
# Without this the fat link holds about twice what x86-64's does
# (`docs/status/upstream.md`, "UF10").
%global build_rustflags %{build_rustflags} -Cllvm-args=-enable-machine-outliner=never
%endif

Name:           pgdt
# The last published release, whose tag `Source0` is: moved with the docs that
# name it, once the next is out (`.claude/skills/release/SKILL.md`, step 6).
Version:        0.5.0
Release:        1%{?dist}
Summary:        Inspect Postgres dumps and query them like parquet

# Every licence among the crates linked on Linux, as each states it, and 0BSD
# for the liblzma that `liblzma-sys` compiles in. LICENSE.dependencies lists
# them crate by crate.
License:        %{shrink:
    Apache-2.0 AND
    (0BSD OR MIT OR Apache-2.0) AND
    (Apache-2.0 OR BSL-1.0) AND
    (Apache-2.0 OR ISC) AND
    (Apache-2.0 OR ISC OR MIT) AND
    (Apache-2.0 OR ISC OR MIT-0) AND
    (Apache-2.0 OR MIT) AND
    (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT) AND
    (BSD-2-Clause OR Apache-2.0 OR MIT) AND
    (BSD-3-Clause OR MIT) AND
    (CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception) AND
    (CC0-1.0 OR MIT-0 OR Apache-2.0) AND
    (MIT OR Zlib OR Apache-2.0) AND
    (Unlicense OR MIT) AND
    0BSD AND
    BSD-3-Clause AND
    ISC AND
    MIT AND
    MPL-2.0 AND
    Unicode-3.0 AND
    Zlib AND
    bzip2-1.0.6
}
URL:            https://github.com/mwinters0/pgdt
Source0:        %{url}/archive/refs/tags/v%{version}/%{name}-%{version}.tar.gz
# `cargo vendor` over Source0's `Cargo.lock`, which holds each crate to its
# checksum: `scripts/rpm.py srpm` makes it.
Source1:        %{name}-%{version}-vendor.tar.xz

# What a release is built for.
ExclusiveArch:  x86_64 aarch64

# 26 has `%%cargo_prep -v`, keeping `Cargo.lock` over vendored crates.
BuildRequires:  cargo-rpm-macros >= 26
BuildRequires:  gcc

%description
pgdt reads a PostgreSQL dump where it lies, with no server and nothing
restored: it lists what the dump holds, prints a table's rows, and runs SQL
over its tables with DataFusion. It takes what pg_dump and pg_dumpall write,
plain or compressed.

%prep
%autosetup -a1
# Some crates ship sources marked executable, and a Rust file opening `#![`
# then reads as a script with a bad interpreter once it is a debug source.
find . -name '*.rs' -executable -exec chmod -x {} +
%cargo_prep -v vendor

%build
%if %{without fat_lto}
export CARGO_PROFILE_RPM_LTO=thin
%endif
%cargo_build -- --locked --package pgdt
%{cargo_license_summary}
# Braced: unbraced, the macro takes the redirection as its own arguments.
%{cargo_license} > LICENSE.dependencies
%{cargo_vendor_manifest}

%install
install -Dpm0755 target/rpm/pgdt -t %{buildroot}%{_bindir}

%check
# The binary run, as a release's is before it ships. The suite is not: it
# needs tools a build root has none of, and has passed on the release's commit.
%{buildroot}%{_bindir}/pgdt --version | grep -F 'pgdt %{version} '
mkdir smoke && cp -p fixtures/16/edge_cases/default.sql smoke/
%{buildroot}%{_bindir}/pgdt parse --source smoke/default.sql | grep -F 'public.widgets (5 rows)'
%{buildroot}%{_bindir}/pgdt query --source smoke/default.sql --table public.widgets | grep -F 'empty name above'

%files
%license LICENSE LICENSE.dependencies cargo-vendor.txt
%doc README.md docs/manual
%{_bindir}/pgdt

%changelog
* Sun Dec 27 2026 Michael Winters <1688867+mwinters0@users.noreply.github.com> - 0.5.0-1
- First RPM
