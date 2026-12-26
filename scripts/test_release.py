#!/usr/bin/env python3
"""Unit tests for release.py, run with `uv run python -m unittest test_release`.

The floor check is held to `readelf` text of the shape a real binary prints,
and `ThisRepo` holds the committed Dockerfile, toolchain pin and suite to what
`docs/design/decisions.md`, "D104", commits them to.
"""

from __future__ import annotations

import contextlib
import fcntl
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
import unittest.mock
from pathlib import Path
from typing import Sequence

import check
import memory_limits
import release
from test_container_runtime import DELEGATED, SYSTEMD_DEFAULT, manager_delegated
from test_container_runtime import setUpModule, tearDownModule  # noqa: F401 -- runtimes by name, never asked

#: The round's nextest run, which the release suite starts with.
NEXTEST: tuple[str, ...] = next(c.argv for c in check.CHECKS if c.name == "nextest")

# The version-needs section and two symbol lines, as `readelf --version-info
# --dyn-syms --wide` prints them for a host build of `pgdt`.
READELF = """\
Symbol table '.dynsym' contains 3 entries:
   Num:    Value          Size Type    Bind   Vis      Ndx Name
    59: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND atan2f@GLIBC_2.43 (10)
    60: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND cosh@GLIBC_2.44 (12)
    61: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND read@GLIBC_2.2.5 (3)
    62: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND _Unwind_Resume@GCC_3.0 (4)

Version symbols section '.gnu.version' contains 3 entries:
 Addr: 0x0000000000001000  Offset: 0x00001000  Link: 7 (.dynsym)
  000:   0 (*local*)       2 (GLIBC_2.34)

Version needs section '.gnu.version_r' contains 3 entries:
 Addr: 0x0000000000001ca4  Offset: 0x00001ca4  Link: 8 (.dynstr)
  000000: Version: 1  File: libgcc_s.so.1  Cnt: 1
  0x0040:   Name: GCC_3.0  Flags: none  Version: 4
  0x0010: Version: 1  File: libm.so.6  Cnt: 3
  0x0070:   Name: GLIBC_2.2.5  Flags: none  Version: 9
  0x00a0:   Name: GLIBC_2.43  Flags: none  Version: 10
  0x00b0:   Name: GLIBC_2.44  Flags: none  Version: 12
  0x0020: Version: 1  File: libc.so.6  Cnt: 2
  0x00c0:   Name: GLIBC_2.2.5  Flags: none  Version: 3
  0x01e0:   Name: GLIBC_2.34  Flags: none  Version: 2

"""


def with_needs(*names: str, file: str = "libc.so.6") -> str:
    lines = [
        "Version needs section '.gnu.version_r' contains 1 entries:",
        f"  000000: Version: 1  File: {file}  Cnt: {len(names)}",
        *(f"  0x0010:   Name: {n}  Flags: none  Version: 2" for n in names),
        "",
    ]
    return "\n".join(lines)


class Needs(unittest.TestCase):
    def test_every_glibc_need_is_read_with_its_library(self):
        needs = release.glibc_needs(READELF)
        self.assertEqual(
            needs,
            [
                release.Need("libm.so.6", "GLIBC_2.2.5"),
                release.Need("libm.so.6", "GLIBC_2.43"),
                release.Need("libm.so.6", "GLIBC_2.44"),
                release.Need("libc.so.6", "GLIBC_2.2.5"),
                release.Need("libc.so.6", "GLIBC_2.34"),
            ],
        )

    def test_another_librarys_versions_are_not_glibcs(self):
        self.assertNotIn("GCC_3.0", [n.name for n in release.glibc_needs(READELF)])

    def test_the_version_symbols_section_is_not_read_as_needs(self):
        # `.gnu.version` names GLIBC_2.34 too, outside the needs section.
        text = READELF.split("Version needs section")[0]
        self.assertEqual(release.glibc_needs(text), [])

    def test_a_release_is_compared_numerically(self):
        self.assertEqual(release.Need("libc.so.6", "GLIBC_2.2.5").version, (2, 2, 5))
        self.assertLess(
            release.Need("libc.so.6", "GLIBC_2.9").version,
            release.Need("libc.so.6", "GLIBC_2.10").version,
        )
        self.assertIsNone(release.Need("libc.so.6", "GLIBC_PRIVATE").version)

    def test_symbols_are_grouped_by_version(self):
        syms = release.symbols_by_version(READELF)
        self.assertEqual(syms["GLIBC_2.43"], ["atan2f"])
        self.assertEqual(syms["GLIBC_2.44"], ["cosh"])
        self.assertNotIn("GCC_3.0", syms)


class Floor(unittest.TestCase):
    def test_a_binary_at_or_below_the_floor_passes(self):
        ok, lines = release.check_floor(READELF, (2, 44))
        self.assertTrue(ok)
        self.assertEqual(lines, ["needs GLIBC_2.44 at most (libm.so.6); floor glibc 2.44: ok"])

    def test_a_need_past_the_floor_fails_naming_its_symbols(self):
        ok, lines = release.check_floor(READELF, (2, 41))
        self.assertFalse(ok)
        self.assertEqual(
            lines,
            [
                "needs past the floor glibc 2.41:",
                "  GLIBC_2.43 (libm.so.6): atan2f",
                "  GLIBC_2.44 (libm.so.6): cosh",
            ],
        )

    def test_glibc_private_fails_at_any_floor(self):
        ok, lines = release.check_floor(with_needs("GLIBC_2.2.5", "GLIBC_PRIVATE"), (9, 99))
        self.assertFalse(ok)
        self.assertIn("GLIBC_PRIVATE", lines[1])

    def test_a_binary_with_no_glibc_needs_fails(self):
        # A static binary, or text that is not readelf's: the check proves
        # nothing about it, so it does not pass it.
        ok, lines = release.check_floor("Symbol table '.dynsym' contains 0 entries:\n", (2, 41))
        self.assertFalse(ok)
        self.assertIn("not a dynamically linked glibc binary", lines[0])

    def test_a_debian_package_version_names_its_glibc(self):
        self.assertEqual(release.deb_glibc("2.41-12+deb13u4"), (2, 41))
        self.assertEqual(release.deb_glibc("2.41-11cross1"), (2, 41))
        self.assertEqual(release.deb_glibc("1:2.36-9\n"), (2, 36))
        with self.assertRaises(release.ReleaseError):
            release.deb_glibc("unknown")

    def test_a_stated_floor_is_a_release(self):
        self.assertEqual(release.parse_floor("2.41"), (2, 41))
        for bad in ("2", "2.41a", "trixie"):
            with self.assertRaises(release.ReleaseError):
                release.parse_floor(bad)

    @unittest.skipUnless(shutil.which("readelf"), "readelf is not installed")
    def test_readelf_is_read_as_it_prints(self):
        # Whatever this interpreter links, its needs parse and it passes a
        # floor of its own glibc's release or later.
        import os

        binary = Path(os.path.realpath(shutil.which("python3") or "/bin/sh"))
        text = release.readelf_of(binary)
        needs = release.glibc_needs(text)
        self.assertTrue(needs, "a dynamically linked binary names a GLIBC_ version")
        top = max(n.version for n in needs if n.version)
        self.assertTrue(release.check_floor(text, top)[0])


class Image(unittest.TestCase):
    INPUTS = {"Dockerfile": b"FROM x\n", "rust-toolchain.toml": b"a", "mise.toml": b"b"}

    def test_the_tag_moves_with_each_input(self):
        tag = release.image_tag(self.INPUTS)
        self.assertRegex(tag, r"^pgdt-release:[0-9a-f]{16}$")
        self.assertEqual(release.image_tag(dict(self.INPUTS)), tag)
        for name in self.INPUTS:
            moved = dict(self.INPUTS, **{name: self.INPUTS[name] + b"\n"})
            self.assertNotEqual(release.image_tag(moved), tag, name)

    def test_two_files_cannot_trade_bytes_for_one_tag(self):
        a = {"Dockerfile": b"ab", "mise.toml": b""}
        b = {"Dockerfile": b"a", "mise.toml": b"b"}
        self.assertNotEqual(release.image_tag(a), release.image_tag(b))

    def test_the_base_must_be_pinned_by_digest(self):
        pinned = "debian:trixie@sha256:" + "0" * 64
        self.assertEqual(release.pinned_base(f"# c\nFROM {pinned}\nRUN x\n"), pinned)
        for bad in ("FROM debian:trixie\n", f"FROM {pinned}\nFROM {pinned}\n", "RUN x\n"):
            with self.assertRaises(release.ReleaseError):
                release.pinned_base(bad)

    def test_a_step_runs_as_the_user_under_a_limit_with_state_of_its_own(self):
        with tempfile.TemporaryDirectory() as tmp:
            argv = release.run_in_image(
                ["docker"], "pgdt-release:x", ["suite"], state=Path(tmp), memory="8g", uid=1000, gid=100
            )
        joined = " ".join(argv)
        self.assertEqual(argv[:3], ["docker", "run", "--rm"])
        self.assertIn("-m 8g --memory-swap 8g", joined)
        self.assertIn("--user 1000:100", joined)
        self.assertIn(f"-v {release.REPO}:/work", joined)
        self.assertIn(f"-v {Path(tmp).resolve()}/target:/state/target", joined)
        self.assertIn("-e CARGO_TARGET_DIR=/state/target", joined)
        self.assertIn("-e UV_PROJECT_ENVIRONMENT=/state/uv/venv", joined)
        self.assertEqual(argv[-5:], ["pgdt-release:x", "python3", "scripts/release.py", "suite", "--inside"])

    def test_a_step_is_killed_before_the_session(self):
        with tempfile.TemporaryDirectory() as tmp:
            argv = release.run_in_image(["docker"], "t", ["suite"], state=Path(tmp))
        self.assertEqual(argv[argv.index("--oom-score-adj") + 1], str(memory_limits.OOM_SCORE_ADJ))

    def test_the_host_names_nothing_to_a_step_but_what_it_is_asked_to(self):
        with tempfile.TemporaryDirectory() as tmp:
            bare = release.run_in_image(["docker"], "t", ["build"], state=Path(tmp))
            named = release.run_in_image(
                ["docker"], "t", ["build"], state=Path(tmp), env={release.RELEASE_VARIABLE: "0.1.0"}
            )
        self.assertNotIn(release.RELEASE_VARIABLE, " ".join(bare))
        self.assertIn(f"-e {release.RELEASE_VARIABLE}=0.1.0", " ".join(named))
        self.assertEqual(named[-5:], bare[-5:], "the step is the same, and still last")

    def test_a_step_may_unshare_and_reads_the_git_view_it_is_given(self):
        with tempfile.TemporaryDirectory() as tmp:
            plain = release.run_in_image(["docker"], "t", ["suite"], state=Path(tmp))
            viewed = release.run_in_image(
                ["docker"], "t", ["suite"], state=Path(tmp), git=Path(tmp) / "git"
            )
        self.assertIn("--security-opt seccomp=unconfined", " ".join(plain))
        self.assertNotIn("/work/.git", " ".join(plain))
        self.assertIn(f"-v {Path(tmp).resolve()}/git:/work/.git", " ".join(viewed))

    def test_another_checkout_is_mounted_where_the_tree_would_be(self):
        with tempfile.TemporaryDirectory() as tmp:
            argv = release.run_in_image(
                ["docker"], "t", ["build"], state=Path(tmp), tree=Path(tmp) / "worktree"
            )
        joined = " ".join(argv)
        self.assertIn(f"-v {Path(tmp) / 'worktree'}:/work", joined)
        self.assertNotIn(f"-v {release.REPO}:/work", joined)
        self.assertEqual(argv[-5:], ["t", "python3", "scripts/release.py", "build", "--inside"])

    def test_cpu_lists_round_trip(self):
        self.assertEqual(release.parse_cpu_list("0-2,12-14"), frozenset({0, 1, 2, 12, 13, 14}))
        self.assertEqual(release.parse_cpu_list("5"), frozenset({5}))
        self.assertEqual(release.cpu_list({3, 4, 5, 15, 16, 17}), "3-5,15-17")
        self.assertEqual(release.cpu_list({1, 3}), "1,3")

    @staticmethod
    def smt_sysfs(root: Path, cores: int) -> frozenset[int]:
        """A sysfs of `cores` two-thread cores, siblings `n` and `n + cores`,
        as this machine's are."""
        for core in range(cores):
            for cpu in (core, core + cores):
                topology = root / f"cpu{cpu}" / "topology"
                topology.mkdir(parents=True)
                (topology / "thread_siblings_list").write_text(f"{core},{core + cores}\n")
        return frozenset(range(2 * cores))

    def test_a_run_leaves_the_last_physical_core_whole(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cpus = self.smt_sysfs(root, 12)
            self.assertEqual(release.physical_cores(cpus, root)[-1], frozenset({11, 23}))
            given = release.run_cpus(1, cpus, root)
        self.assertEqual(release.cpu_list(given), "0-10,12-22")
        self.assertEqual(release.run_cpus(0, cpus, root), None, "a timed run is given every CPU")

    def test_a_reserve_leaving_no_core_gives_every_cpu(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cpus = self.smt_sysfs(root, 1)
            self.assertEqual(release.run_cpus(1, cpus, root), None)
            self.assertEqual(release.run_cpus(1, frozenset({0, 1}), root / "absent"), frozenset({0}))

    def test_a_reserve_is_a_cpuset_and_none_is_no_cpuset(self):
        with tempfile.TemporaryDirectory() as tmp:
            reserved = release.run_in_image(["docker"], "t", ["suite"], state=Path(tmp), reserve=1)
            timed = release.run_in_image(["docker"], "t", ["suite"], state=Path(tmp), reserve=0)
        self.assertNotIn("--cpuset-cpus", timed)
        given = release.run_cpus(1)
        if given is None:
            self.assertNotIn("--cpuset-cpus", reserved)
        else:
            at = reserved.index("--cpuset-cpus")
            self.assertEqual(reserved[at + 1], release.cpu_list(given))
        self.assertEqual(reserved[-5:], timed[-5:], "the step is the same, and still last")

    @staticmethod
    def reserving(reserve: int, *a, **k) -> frozenset[int] | None:
        """`run_cpus` on a host of two cores: a reserve leaves one."""
        return frozenset({0, 2}) if reserve > 0 else None

    def test_a_cpuset_a_rootless_runtime_cannot_honour_is_refused_before_the_run(self):
        with tempfile.TemporaryDirectory() as tmp, \
                unittest.mock.patch.object(release, "run_cpus", self.reserving):
            with manager_delegated(SYSTEMD_DEFAULT):
                with self.assertRaisesRegex(release.ReleaseError, "not started: it leaves the host 1 physical core .*"
                                            "delegated cpu io memory pids, not cpuset.*machine_setup.py apply"):
                    release.run_in_image(["podman"], "t", ["suite"], state=Path(tmp), reserve=1)
                timed = release.run_in_image(["podman"], "t", ["suite"], state=Path(tmp), reserve=0)
                rootful = release.run_in_image(["sudo", "nerdctl"], "t", ["suite"], state=Path(tmp), reserve=1)
            with manager_delegated(DELEGATED):
                delegated = release.run_in_image(["podman"], "t", ["suite"], state=Path(tmp), reserve=1)
        self.assertNotIn("--cpuset-cpus", timed)
        for argv in (rootful, delegated):
            self.assertEqual(argv[argv.index("--cpuset-cpus") + 1], "0,2")

    def test_main_refuses_the_cpuset_before_the_image_is_built(self):
        ran: list[list[str]] = []

        def status(reserve: int, args: list[str]) -> tuple[int, str]:
            err = io.StringIO()
            with unittest.mock.patch.object(release.container_runtime, "CONTAINER", "podman"), \
                    unittest.mock.patch.object(release, "RESERVE_CORES", reserve), \
                    unittest.mock.patch.object(release, "run_cpus", self.reserving), \
                    unittest.mock.patch.object(release, "ensure_image", lambda c: ran.append(["image"]) or "t"), \
                    unittest.mock.patch.object(release, "prepare_state"), \
                    unittest.mock.patch.object(release, "git_view", return_value=None), \
                    unittest.mock.patch.object(
                        release.subprocess, "run", lambda argv, **_: ran.append(argv) or unittest.mock.Mock(returncode=0)
                    ), \
                    manager_delegated(SYSTEMD_DEFAULT), contextlib.redirect_stderr(err):  # fmt: skip
                return release.main(args), err.getvalue()

        for args in (["run", "--", "true"], ["suite"], ["build"]):
            with self.subTest(args=args):
                code, said = status(1, args)
                self.assertEqual(code, 2)
                self.assertIn("python3 scripts/machine_setup.py apply", said)
                self.assertEqual(ran, [])
        # A CI runner reserves nothing, and a bench takes every core: neither passes a cpuset.
        self.assertEqual(status(0, ["run", "--", "true"])[0], 0)
        self.assertEqual(status(1, ["bench", "--package", "p", "--bench", "b"])[0], 0)

    def test_a_target_dir_of_its_own_replaces_the_state_s_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            own = Path(tmp) / "legs" / "system"
            argv = release.run_in_image(
                ["docker"], "t", ["build"], state=Path(tmp) / "state", target=own
            )
        joined = " ".join(argv)
        self.assertIn(f"-v {own.resolve()}:/state/target", joined)
        self.assertNotIn(f"{(Path(tmp) / 'state').resolve()}/target:", joined)
        self.assertIn(f"-v {(Path(tmp) / 'state').resolve()}/cargo-home:/state/cargo-home", joined)

    def test_the_git_view_drops_only_an_unreadable_extension(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, state = Path(tmp) / "repo", Path(tmp) / "state"
            subprocess.run(["git", "init", "-q", str(repo)], check=True)
            self.assertIsNone(release.git_view(state, repo))
            config = repo / ".git" / "config"
            subprocess.run(
                ["git", "config", "--file", str(config), "extensions.relativeworktrees", "true"],
                check=True,
            )
            before = config.read_text()
            view = release.git_view(state, repo)
            self.assertEqual(view.parent, state)
            self.assertTrue(view.name.startswith("git-"))
            # Each run has its own: one started beside another removes nothing of its.
            other = release.git_view(state, repo)
            self.assertNotEqual(other, view)
            self.assertTrue((view / "config").is_file())
            self.assertEqual(config.read_text(), before, "the original is never touched")
            got = lambda key, f: subprocess.run(
                ["git", "config", "--file", str(f), "--get", key], capture_output=True, text=True
            ).stdout.strip()  # noqa: E731
            self.assertEqual(got("extensions.relativeworktrees", view / "config"), "")
            self.assertEqual(got("core.bare", view / "config"), got("core.bare", config))
            self.assertTrue((view / "HEAD").is_file())

    def test_inside_refuses_an_image_built_from_other_pins(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo, copies = Path(tmp) / "repo", Path(tmp) / "copies"
            (repo / "release").mkdir(parents=True)
            copies.mkdir()
            for name in release.CONTEXT_FILES:
                (repo / name).write_text(name)
                (copies / name).write_text(name)
            (repo / "release" / "Dockerfile").write_text("FROM x")
            (copies / "Dockerfile").write_text("FROM x")
            release.check_inside(copies, repo)
            (copies / "Dockerfile").write_text("FROM y")
            with self.assertRaisesRegex(release.ReleaseError, "another Dockerfile"):
                release.check_inside(copies, repo)
            (copies / "Dockerfile").write_text("FROM x")
            (copies / "mise.toml").write_text("moved")
            with self.assertRaisesRegex(release.ReleaseError, "another mise.toml"):
                release.check_inside(copies, repo)
            (copies / "mise.toml").unlink()
            with self.assertRaisesRegex(release.ReleaseError, "not the release image"):
                release.check_inside(copies, repo)


BASE = "FROM debian:trixie@sha256:" + "0" * 64 + "\n"
RUSTC = "rustc 1.98.0 (88d9e12ae 2026-08-18)\nrelease: 1.98.0\nLLVM version: 22.1.8\n"


def key(**moved) -> str:
    """An image's key, each input but those `moved` names fixed."""
    inputs = {
        "dockerfile": BASE,
        "rustc": RUSTC,
        "components": "rustc-x86_64-unknown-linux-gnu\nrust-std-x86_64-unknown-linux-gnu\n",
        "compilers": {"cc": "cc (Debian 14.2.0-19) 14.2.0"},
        "libcs": {"libc6-dev": "2.41-12+deb13u4"},
    }
    return release.image_key(**{**inputs, **moved})


def keyed(target: Path, key: str) -> None:
    """`release.key_target`, its lock released as a step's exit releases it:
    a second call in one process would otherwise wait on the first's."""
    os.close(release.key_target(target, key))


class TargetKey(unittest.TestCase):
    """The target directory held to what compiles objects in the image
    (`docs/design/decisions.md`, "D104")."""

    def test_the_key_moves_with_each_input_and_only_with_one(self):
        moves = {
            "dockerfile": BASE.replace("0" * 64, "1" * 64),
            "rustc": RUSTC.replace("22.1.8", "22.1.9"),
            "components": "rustc-x86_64-unknown-linux-gnu\nrust-std-x86_64-unknown-linux-gnu\nrust-src\n",
            "compilers": {"cc": "cc (Debian 14.2.0-20) 14.2.0"},
            "libcs": {"libc6-dev": "2.41-12+deb13u5"},
            "clock": release.CLOCK + 1,
        }
        for name, value in moves.items():
            with self.subTest(moved=name):
                self.assertNotEqual(key(**{name: value}), key())
        # The sysroot's listing order is not an input.
        self.assertEqual(
            key(components="rust-std-x86_64-unknown-linux-gnu rustc-x86_64-unknown-linux-gnu"), key()
        )
        with self.assertRaises(release.ReleaseError):
            key(dockerfile="FROM debian:trixie\n")

    def test_an_unkeyed_empty_directory_is_keyed_and_nothing_said(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stderr(io.StringIO()) as err:
            target = Path(tmp) / "target"
            keyed(target, key())
            self.assertEqual((target / release.TARGET_KEY).read_text(), key())
        self.assertEqual(err.getvalue(), "")

    def test_a_directory_under_its_own_key_is_kept(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stderr(io.StringIO()) as err:
            target = Path(tmp)
            keyed(target, key())
            (target / "release").mkdir()
            (target / "release" / "obj.rlib").write_text("x")
            keyed(target, key())
            self.assertTrue((target / "release" / "obj.rlib").is_file())
        self.assertEqual(err.getvalue(), "")

    def test_a_directory_under_another_key_is_cleared_and_what_moved_said(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stderr(io.StringIO()) as err:
            target = Path(tmp)
            keyed(target, key())
            (target / "release").mkdir()
            (target / "release" / "obj.rlib").write_text("x")
            (target / "CACHEDIR.TAG").write_text("x")
            moved = key(compilers={"cc": "cc (Debian 14.2.0-20) 14.2.0"})
            keyed(target, moved)
            self.assertEqual(
                sorted(p.name for p in target.iterdir()), sorted([release.TARGET_KEY, release.TARGET_LOCK])
            )
            self.assertEqual((target / release.TARGET_KEY).read_text(), moved)
        said = err.getvalue()
        self.assertIn("cleared", said)
        self.assertIn("2 entries", said)
        self.assertIn("  - compiler cc: cc (Debian 14.2.0-19) 14.2.0", said)
        self.assertIn("  + compiler cc: cc (Debian 14.2.0-20) 14.2.0", said)
        self.assertNotIn("base", said)

    def test_a_filled_directory_naming_no_image_is_cleared(self):
        # The state every target directory was in before it was keyed.
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stderr(io.StringIO()) as err:
            target = Path(tmp)
            (target / "debug").mkdir()
            keyed(target, key())
            self.assertFalse((target / "debug").exists())
        self.assertIn("it named no image", err.getvalue())

    def test_the_lock_is_held_shared_while_the_step_runs(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp)
            fd = release.key_target(target, key())
            other = os.open(target / release.TARGET_LOCK, os.O_RDWR)
            try:
                fcntl.flock(other, fcntl.LOCK_SH | fcntl.LOCK_NB)
                fcntl.flock(other, fcntl.LOCK_UN)
                with self.assertRaises(BlockingIOError):
                    fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
            finally:
                os.close(other)
                os.close(fd)

    def test_the_image_s_key_is_read_off_its_own_record_and_what_it_has(self):
        def fake(argv, **_):
            out = {
                ("rustc", "-vV"): RUSTC,
                ("rustc", "--print", "sysroot"): str(sysroot) + "\n",
                ("cc", "--version"): "cc (Debian 14.2.0-19) 14.2.0\nCopyright\n",
                ("dpkg-query", "-W", "-f", "${Version}", "libc6-dev"): "2.41-12+deb13u4",
            }.get(tuple(argv))
            return subprocess.CompletedProcess(argv, 0 if out is not None else 1, stdout=out or "", stderr="")

        with tempfile.TemporaryDirectory() as tmp:
            sysroot = Path(tmp) / "sysroot"
            (sysroot / "lib" / "rustlib").mkdir(parents=True)
            (sysroot / "lib" / "rustlib" / "components").write_text(
                "rustc-x86_64-unknown-linux-gnu\nrust-std-x86_64-unknown-linux-gnu\n"
            )
            dockerfile = Path(tmp) / "Dockerfile"
            dockerfile.write_text(BASE)
            cross = f"CC_{release.CROSS_TARGET.replace('-', '_')}"
            # An image without the cross compiler or its libc keys on what it has.
            with unittest.mock.patch.object(release.subprocess, "run", fake), \
                    unittest.mock.patch.object(release.shutil, "which", lambda n: n if n == "cc" else None), \
                    unittest.mock.patch.dict(release.os.environ, {cross: "aarch64-linux-gnu-gcc"}):
                self.assertEqual(release.read_image_key(dockerfile), key())
            with self.assertRaisesRegex(release.ReleaseError, "rebuild"):
                release.read_image_key(Path(tmp) / "absent")

    def test_a_step_inside_keys_the_directory_cargo_target_dir_names(self):
        seen = []
        with unittest.mock.patch.object(release, "check_inside"), \
                unittest.mock.patch.object(release, "read_image_key", return_value="k"), \
                unittest.mock.patch.object(release, "key_target", lambda d, k: seen.append((d, k)) or 0):
            with unittest.mock.patch.dict(release.os.environ, {"CARGO_TARGET_DIR": "/state/target"}):
                release.ready_inside()
            self.assertEqual(seen, [(Path("/state/target"), "k")])
            env = {k: v for k, v in release.os.environ.items() if k != "CARGO_TARGET_DIR"}
            with unittest.mock.patch.dict(release.os.environ, env, clear=True):
                with self.assertRaisesRegex(release.ReleaseError, "CARGO_TARGET_DIR"):
                    release.ready_inside()

    def test_a_step_inside_builds_under_the_one_clock_whatever_it_was_handed(self):
        # The clock reaches every command the step runs, and the key names it.
        for handed in ({}, {release.CLOCK_VARIABLE: "1"}):
            with self.subTest(handed=handed), \
                    unittest.mock.patch.object(release, "check_inside"), \
                    unittest.mock.patch.object(release, "read_image_key", return_value="k"), \
                    unittest.mock.patch.object(release, "key_target", return_value=0), \
                    unittest.mock.patch.dict(release.os.environ, {**handed, "CARGO_TARGET_DIR": "/state/target"}):
                release.ready_inside()
                self.assertEqual(release.os.environ[release.CLOCK_VARIABLE], str(release.CLOCK))
        self.assertIn(f"clock SOURCE_DATE_EPOCH={release.CLOCK}\n", key())


def about(*licenses: tuple[str, str, list[tuple[str, str]]], crates: Sequence[dict] = ()) -> dict:
    """`cargo-about`'s JSON, as much of it as the notices read: each licence
    text with its id and the crates it was reproduced for."""
    return {
        "licenses": [
            {"id": id_, "text": text, "used_by": [{"crate": {"name": n, "version": v}} for n, v in users]}
            for id_, text, users in licenses
        ],
        "crates": list(crates),
    }


def package(name: str, version: str, manifest: str = "/x/Cargo.toml", **extra) -> dict:
    return {"package": {"name": name, "version": version, "manifest_path": manifest, **extra}}


C = release.Crate


def build_script(package_id: str, out_dir: Path) -> str:
    return json.dumps({
        "reason": "build-script-executed",
        "package_id": package_id,
        "out_dir": str(out_dir),
    })  # fmt: skip


#: A workspace member's ID, as cargo's JSON messages print one.
WORKSPACE = "path+file:///work/crates/"


def artifact(package_id: str, name: str, kind: str, executable: str | None) -> str:
    return json.dumps({
        "reason": "compiler-artifact",
        "package_id": package_id,
        "target": {"name": name, "kind": [kind]},
        "executable": executable,
    })  # fmt: skip


#: What `Build()`'s cargo prints of the binary it wrote.
PGDT_BUILT = artifact(f"{WORKSPACE}pgdt#0.1.0", "pgdt", "bin", "/t/release/pgdt")


class CMake(unittest.TestCase):
    """`docs/design/decisions.md`, "D111": a build is refused where a crate
    the shipped package depends on ran CMake, and only there."""

    def test_a_package_id_names_its_crate(self):
        for spec, crate in (
            ("registry+https://github.com/rust-lang/crates.io-index#aws-lc-sys@0.45.0", C("aws-lc-sys", "0.45.0")),
            ("registry+https://github.com/rust-lang/crates.io-index#zstd-sys@2.1.0+zstd.1.5.7",
             C("zstd-sys", "2.1.0+zstd.1.5.7")),
            ("path+file:///work/crates/pgdt-io#0.2.0", C("pgdt-io", "0.2.0")),
            ("path+file:///work/vendor/seek#xz-seek@0.1.0", C("xz-seek", "0.1.0")),
            ("git+https://github.com/o/thing?rev=abc#1.2.3", C("thing", "1.2.3")),
        ):  # fmt: skip
            self.assertEqual(release.package_of(spec), crate, spec)
        with self.assertRaises(release.ReleaseError):
            release.package_of("aws-lc-sys 0.45.0 (registry+https://github.com/rust-lang/crates.io-index)")

    def test_a_cache_counts_only_in_the_out_dir_of_a_crate_the_shipped_package_depends_on(self):
        registry = "registry+https://github.com/rust-lang/crates.io-index#"
        with tempfile.TemporaryDirectory() as tmp:
            dirs = {name: Path(tmp, name, "out") for name in ("aws-lc-sys", "libz-ng-sys", "zstd-sys", "stale")}
            for name in ("aws-lc-sys", "libz-ng-sys", "stale"):
                (dirs[name] / "build").mkdir(parents=True)
                (dirs[name] / "build" / release.CMAKE_CACHE).write_text("")
            dirs["zstd-sys"].mkdir(parents=True)
            messages = "\n".join([
                build_script(f"{registry}aws-lc-sys@0.45.0", dirs["aws-lc-sys"]),
                build_script(f"{registry}libz-ng-sys@1.1.22", dirs["libz-ng-sys"]),
                build_script(f"{registry}zstd-sys@2.1.0+zstd.1.5.7", dirs["zstd-sys"]),
                json.dumps({"reason": "compiler-artifact", "package_id": f"{registry}aws-lc-sys@0.45.0"}),
                json.dumps(["not", "a", "message"]),
                "not json",
            ])  # fmt: skip
            closure = {C("aws-lc-sys", "0.45.0"), C("zstd-sys", "2.1.0+zstd.1.5.7"), C("stale", "1.0.0")}
            self.assertEqual(
                release.cmake_caches(messages, closure),
                [(C("aws-lc-sys", "0.45.0"), dirs["aws-lc-sys"] / "build" / release.CMAKE_CACHE)],
            )

    def test_a_build_reads_cargo_s_messages_and_is_refused_where_cmake_ran(self):
        build = release.Build()
        runs = []
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp, "out")
            out.mkdir()
            messages = "\n".join([
                build_script("registry+https://github.com/rust-lang/crates.io-index#aws-lc-sys@0.45.0", out),
                PGDT_BUILT,
            ])  # fmt: skip

            def fake_run(argv, **_kwargs):
                runs.append(list(argv))
                return subprocess.CompletedProcess(argv, 0, stdout=messages)

            for cached, status in ((False, 0), (True, 1)):
                if cached:
                    (out / release.CMAKE_CACHE).write_text("")
                runs.clear()
                stdout = io.StringIO()
                with unittest.mock.patch.object(release.subprocess, "run", fake_run), \
                        unittest.mock.patch.object(
                            release, "shipped_tree", return_value={C("aws-lc-sys", "0.45.0")}
                        ) as tree, \
                        unittest.mock.patch.object(release, "readelf_of", return_value=with_needs("GLIBC_2.34")), \
                        unittest.mock.patch.object(release, "image_floor", return_value=(2, 41)), \
                        contextlib.redirect_stdout(stdout), \
                        contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(release.step_build([build]), status)
                self.assertEqual(runs, [[*build.cargo_argv(), "--message-format=json-render-diagnostics"]])
                tree.assert_called_once_with(build.target, "normal", offline=False)
                self.assertEqual("built under CMake" in stdout.getvalue(), cached)


class Notices(unittest.TestCase):
    def test_the_closure_is_read_out_of_cargo_tree(self):
        tree = "pgdt v0.1.0 (/work/pgdt)\nserde v1.0.229\nserde v1.0.229 (*)\nzstd-sys v2.1.0+zstd.1.5.7\n\n"
        self.assertEqual(
            release.parse_tree(tree),
            {C("pgdt", "0.1.0"), C("serde", "1.0.229"), C("zstd-sys", "2.1.0+zstd.1.5.7")},
        )

    def test_texts_are_cut_to_the_closure_and_kept_once_each(self):
        reading = about(
            ("Apache-2.0", "ATTRIBUTION", [("aws-lc-sys", "0.45.0")]),
            ("ISC", "ATTRIBUTION", [("aws-lc-sys", "0.45.0")]),
            ("MIT", "MIT TEXT", [("a", "1.0.0"), ("macro", "1.0.0")]),
            ("MIT", "ONLY A MACRO", [("macro", "1.0.0")]),
        )
        closure = {C("aws-lc-sys", "0.45.0"), C("a", "1.0.0")}
        texts, licences = release.licence_texts(reading, closure)
        self.assertEqual([(t.text, t.licenses, t.crates) for t in texts], [
            ("ATTRIBUTION", {"Apache-2.0", "ISC"}, {C("aws-lc-sys", "0.45.0")}),
            ("MIT TEXT", {"MIT"}, {C("a", "1.0.0")}),
        ])  # fmt: skip
        self.assertEqual(licences, {C("aws-lc-sys", "0.45.0"): {"Apache-2.0", "ISC"}, C("a", "1.0.0"): {"MIT"}})

    def test_a_linked_crate_with_no_text_is_refused(self):
        reading = about(("MIT", "MIT TEXT", [("a", "1.0.0")]))
        with self.assertRaisesRegex(release.ReleaseError, r"b 2\.0\.0"):
            release.licence_texts(reading, {C("a", "1.0.0"), C("b", "2.0.0")})

    def test_every_notice_at_a_linked_crate_s_root_is_kept_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            dirs = {}
            for name, files in (
                ("arrow", {"NOTICE.txt": "ASF", "LICENSE.txt": "L"}),
                ("arrow-array", {"NOTICE.txt": "ASF"}),
                ("object_store", {"notice": "OBJ"}),
                ("unlinked", {"NOTICE": "NOT SHIPPED"}),
            ):
                root = Path(tmp) / name
                root.mkdir()
                for file, text in files.items():
                    (root / file).write_text(text)
                dirs[C(name, "1.0.0")] = root
            closure = {C("arrow", "1.0.0"), C("arrow-array", "1.0.0"), C("object_store", "1.0.0")}
            got = release.notice_texts(dirs, closure)
        self.assertEqual([(t.text, t.crates) for t in got], [
            ("ASF", {C("arrow", "1.0.0"), C("arrow-array", "1.0.0")}),
            ("OBJ", {C("object_store", "1.0.0")}),
        ])  # fmt: skip

    def test_a_source_pointer_names_each_crate_under_a_licence_asking_for_one(self):
        reading = about(crates=[package("option-ext", "0.2.0", repository="https://example.org/oe")])
        licences = {C("option-ext", "0.2.0"): {"MPL-2.0"}, C("a", "1.0.0"): {"MIT"}}
        self.assertEqual(
            release.source_pointers(reading, licences),
            ["option-ext 0.2.0 (MPL-2.0): https://crates.io/crates/option-ext/0.2.0, repository https://example.org/oe"],
        )

    def test_an_election_for_a_crate_no_longer_linked_is_refused(self):
        self.assertEqual(release.elections({C("zstd-sys", "2.1.0")}), [release.ELECTIONS["zstd-sys"]])
        with self.assertRaisesRegex(release.ReleaseError, "zstd-sys"):
            release.elections({C("a", "1.0.0")})

    def test_the_notices_carry_every_section_inside_the_width(self):
        texts = [release.Text("MIT TEXT", {"MIT"}, {C(f"crate-{i}", "1.0.0") for i in range(30)})]
        notices = [release.Text("ASF NOTICE", set(), {C("arrow", "59.2.0")})]
        out = release.render_notices(
            "0.1.0", "x86_64-unknown-linux-gnu", {C("arrow", "59.2.0"): {"Apache-2.0", "MIT"}},
            texts, notices, ["option-ext 0.2.0 (MPL-2.0): https://crates.io/crates/option-ext/0.2.0"],
            [release.ELECTIONS["zstd-sys"]],
        )  # fmt: skip
        self.assertTrue(out.startswith("Third-party notices for pgdt 0.1.0, x86_64-unknown-linux-gnu\n"))
        for section in ("Components", "Elections", "Source code", "Licence texts", "NOTICE files"):
            self.assertIn(f"\n{section}\n", out)
        self.assertIn("arrow 59.2.0: Apache-2.0 AND MIT", out)
        self.assertIn("MIT TEXT", out)
        self.assertIn("ASF NOTICE", out)
        self.assertIn("BSD-3-Clause, not GPL-2.0-only", out.replace("\n", " "))
        # Every line but a crates.io URL wraps; the texts are the crates' own.
        long = [line for line in out.splitlines() if len(line) > release.WIDTH and "https://" not in line]
        self.assertEqual(long, [])

    def test_a_clarified_file_missing_from_the_notices_is_refused(self):
        # `cargo-about` drops a clarification whose checksum moved with only a
        # warning, falling back to the declared licence: the 0BSD text goes.
        crate = C("liblzma-sys", "0.4.8")
        config = {"liblzma-sys": {"clarify": {"files": [
            {"path": "LICENSE-APACHE", "license": "Apache-2.0"},
            {"path": "xz/COPYING.0BSD", "license": "0BSD"},
        ]}}}  # fmt: skip
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "xz").mkdir()
            (root / "LICENSE-APACHE").write_text("APACHE")
            (root / "xz" / "COPYING.0BSD").write_text("ZERO BSD")
            dirs = {crate: root, C("other", "1.0.0"): root}
            whole = [release.Text("APACHE", {"Apache-2.0"}, {crate}), release.Text("ZERO BSD", {"0BSD"}, {crate})]
            release.check_clarified(config, dirs, whole)
            with self.assertRaisesRegex(release.ReleaseError, r"liblzma-sys 0\.4\.8's xz/COPYING\.0BSD"):
                release.check_clarified(config, dirs, whole[:1])
            # Another crate's copy of the text is not this crate's.
            elsewhere = [whole[0], release.Text("ZERO BSD", {"0BSD"}, {C("other", "1.0.0")})]
            with self.assertRaises(release.ReleaseError):
                release.check_clarified(config, dirs, elsewhere)
            config["liblzma-sys"]["clarify"]["files"][0]["start"] = "APA"
            with self.assertRaisesRegex(release.ReleaseError, "whole files"):
                release.check_clarified(config, dirs, whole)

    def test_every_file_this_repo_clarifies_names_a_checksum_and_no_cut(self):
        config = tomllib.loads(release.ABOUT_CONFIG.read_text())
        clarified = {name: t["clarify"] for name, t in config.items() if isinstance(t, dict) and "clarify" in t}
        self.assertEqual(sorted(clarified), ["aws-lc-sys", "liblzma-sys", "ring"])
        for name, clarify in clarified.items():
            for file in clarify["files"]:
                self.assertRegex(file["checksum"], r"^[0-9a-f]{64}$", name)
                self.assertFalse({"start", "end"} & file.keys(), name)

    def test_the_notices_are_written_beside_the_binary(self):
        self.assertEqual(
            release.notices_path(release.NATIVE_TARGET, Path("/t")),
            release.Build().binary(Path("/t")).parent / "THIRD-PARTY-NOTICES",
        )

    def test_a_notices_step_round_trips_through_the_command_line(self):
        seen = []
        with unittest.mock.patch.object(release, "ready_inside"), \
                unittest.mock.patch.object(release, "step_notices", lambda t: seen.append(t) or 0):
            self.assertEqual(release.main(["notices", "--inside"]), 0)
            self.assertEqual(release.main(["notices", "--target", release.NATIVE_TARGET, "--inside"]), 0)
        self.assertEqual(seen, [list(release.TARGETS), [release.NATIVE_TARGET]])


#: Licences whose terms reach past attribution: none may be accepted for every
#: crate, so a second crate under one stops a release until it is read.
COPYLEFT = re.compile(r"^(A?GPL|LGPL|MPL|EPL|CDDL|EUPL|OSL|CC-BY-SA)")


class ThisRepo(unittest.TestCase):
    def test_no_copyleft_licence_is_accepted_for_every_crate(self):
        config = tomllib.loads(release.ABOUT_CONFIG.read_text())
        self.assertEqual([lic for lic in config["accepted"] if COPYLEFT.match(lic)], [])
        self.assertEqual(config["option-ext"]["accepted"], ["MPL-2.0"])

    def test_every_mise_tool_is_pinned_exactly_and_is_what_the_image_links(self):
        tools = tomllib.loads((release.REPO / "mise.toml").read_text())["tools"]
        for tool, version in tools.items():
            self.assertRegex(version, r"^\d+\.\d+\.\d+$", tool)
        linked = re.search(r"for tool in ([^;]*);", release.DOCKERFILE.read_text())
        self.assertIsNotNone(linked)
        # A tool's binary is its name's last segment; `uv` ships `uvx` beside it.
        binaries = {re.split(r"[:/]", tool)[-1] for tool in tools}
        self.assertEqual(set(linked.group(1).split()), binaries | {"uvx"})

    def test_every_member_is_apache_but_the_seek_leaves_and_unpublishable(self):
        root = tomllib.loads((release.REPO / "Cargo.toml").read_text())
        self.assertEqual(root["workspace"]["package"]["license"], "Apache-2.0")
        self.assertIs(root["workspace"]["package"]["publish"], False)
        members = [
            str(path.relative_to(release.REPO))
            for m in root["workspace"]["members"]
            for path in sorted(release.REPO.glob(m))
        ]
        names = {Path(member).name for member in members}
        # The extractable leaves, licensed as the general-purpose crates they
        # may become, each by its own manifest (the root manifest's comment).
        licensed_apart = {
            "pgdt-gzip-seek",
            "pgdt-xz-seek",
            "pgdt-xz-seek-cli",
            "pgdt-xz-seek-fixtures",
            "pgdt-xz-seek-harness",
            "pgdt-zstd-seek",
            "pgdt-lz4-seek",
        }
        self.assertLessEqual(licensed_apart, names)
        for member in members:
            manifest = tomllib.loads((release.REPO / member / "Cargo.toml").read_text())
            licence = (
                "MIT OR Apache-2.0" if Path(member).name in licensed_apart else {"workspace": True}
            )
            self.assertEqual(manifest["package"]["license"], licence, member)
            self.assertEqual(manifest["package"]["publish"], {"workspace": True}, member)
            for table in ("dependencies", "dev-dependencies", "build-dependencies"):
                for dep, spec in manifest.get(table, {}).items():
                    if isinstance(spec, dict) and "path" in spec and dep in names:
                        self.assertNotIn("version", spec, f"{member}'s {table}.{dep}")
        self.assertIn("Apache License\n", (release.REPO / "LICENSE").read_text())

    def test_the_apparatus_the_suite_leaves_out_is_a_dependency_of_no_member(self):
        manifests = {
            path.parent.name: tomllib.loads(path.read_text())
            for path in sorted(release.REPO.glob("crates/*/Cargo.toml"))
        }
        apparatus = {
            name
            for name, m in manifests.items()
            if m.get("package", {}).get("metadata", {}).get("pgdt", {}).get("apparatus") is True
        }
        self.assertTrue(apparatus)
        self.assertNotIn(release.SHIPPED, apparatus)
        for name, m in manifests.items():
            for table in ("dependencies", "dev-dependencies", "build-dependencies"):
                self.assertFalse(apparatus & set(m.get(table, {})), f"{name}'s {table}")

    def test_the_notices_read_the_shipped_package_s_own_manifest(self):
        manifest = tomllib.loads(release.SHIPPED_MANIFEST.read_text())
        self.assertEqual(manifest["package"]["name"], release.SHIPPED)

    def test_the_dockerfile_builds_from_one_debian_digest(self):
        base = release.pinned_base(release.DOCKERFILE.read_text())
        self.assertTrue(base.startswith("debian:trixie@sha256:"), base)

    def test_the_dockerfile_copies_exactly_the_tagged_inputs(self):
        # Itself among them, the image's record of its base (`read_image_key`).
        copied = re.findall(r"^COPY\s+(\S+)\s+(\S+)$", release.DOCKERFILE.read_text(), re.MULTILINE)
        self.assertEqual(sorted(name for name, _ in copied), sorted(release.image_inputs()))
        for name, at in copied:
            self.assertEqual(Path(at), release.IN_IMAGE_COPIES / name)
        self.assertEqual(release.IN_IMAGE_DOCKERFILE, release.IN_IMAGE_COPIES / "Dockerfile")

    def test_every_target_has_its_cross_package_installed(self):
        text = release.DOCKERFILE.read_text()
        for package in release.TARGETS.values():
            self.assertRegex(text, rf"(?<![\w-]){re.escape(package)}(?![\w-])")

    def test_the_toolchain_is_an_exact_release_carrying_every_cross_target(self):
        tc = tomllib.loads((release.REPO / "rust-toolchain.toml").read_text())["toolchain"]
        self.assertRegex(tc["channel"], r"^\d+\.\d+\.\d+$")
        for target in release.TARGETS:
            if target != release.NATIVE_TARGET:
                self.assertIn(target, tc["targets"])

    def test_the_suite_is_the_rounds_its_doctests_run_only_for_a_library_holding_one(self):
        lib = [check.Package("base", "base", frozenset(), (check.Target("base", "lib", ("lib.rs",)),))]
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "lib.rs").write_text("/// A function.\npub fn f() {}\n")
            self.assertEqual(release.suite(Path(tmp), lambda _: lib), [NEXTEST])
            Path(tmp, "lib.rs").write_text("/// ```\n/// assert!(true);\n/// ```\npub fn f() {}\n")
            self.assertEqual(
                release.suite(Path(tmp), lambda _: lib),
                [NEXTEST, check.doctest_check(["base"]).argv],
            )
        names = {c.argv: c.name for c in check.CHECKS}
        self.assertEqual(names[NEXTEST], "nextest")

    def test_the_suite_leaves_out_the_measurement_apparatus(self):
        def lib(name: str, apparatus: bool) -> check.Package:
            target = check.Target(name, "lib", (f"{name}.rs",))
            return check.Package(name, name, frozenset(), (target,), apparatus=apparatus)

        packages = [lib("base", False), lib("meter", True), lib("gauge", True)]
        with tempfile.TemporaryDirectory() as tmp:
            for name in ("base", "meter", "gauge"):
                Path(tmp, f"{name}.rs").write_text("/// ```\n/// assert!(true);\n/// ```\npub fn f() {}\n")
            self.assertEqual(
                release.suite(Path(tmp), lambda _: packages),
                [
                    (*NEXTEST, "--exclude", "meter", "--exclude", "gauge"),
                    check.doctest_check(["base"]).argv,
                ],
            )

    def test_the_build_is_locked_and_per_target(self):
        argv = release.Build("aarch64-unknown-linux-gnu").cargo_argv()
        self.assertIn("--locked", argv)
        self.assertEqual(argv[argv.index("--target") + 1], "aarch64-unknown-linux-gnu")

    def test_a_variant_is_the_release_build_with_its_features_changed(self):
        shipped = release.Build().cargo_argv()
        leg = release.Build(features=("system",), default_features=False).cargo_argv()
        self.assertEqual(leg[: len(shipped)], shipped)
        self.assertEqual(leg[len(shipped):], ["--no-default-features", "--features", "system"])
        example = release.Build(package="pgdt-io", example="xz_decode")
        self.assertIn("--example", example.cargo_argv())
        self.assertEqual(
            example.binary(Path("/t")),
            Path(f"/t/{release.NATIVE_TARGET}/release/examples/xz_decode"),
        )
        self.assertEqual(release.Build().binary(Path("/t")), Path(f"/t/{release.NATIVE_TARGET}/release/pgdt"))

    def test_one_binary_of_a_package_with_several_is_built_and_found_by_its_name(self):
        bench = release.Build(package="pgdt-xz-seek-harness", bin="bench", rustflags="--cfg x")
        argv = bench.cargo_argv()
        self.assertEqual(argv[argv.index("--bin") + 1], "bench")
        self.assertEqual(
            bench.binary(Path("/t")), Path(f"/t/{release.NATIVE_TARGET}/release/bench")
        )
        # The step's own flags carry it into the image, where `main` rebuilds the
        # `Build` from them.
        self.assertIn("--bin=bench", bench.options())
        self.assertNotIn("--bin", release.Build().cargo_argv())

    def test_a_build_checks_what_cargo_says_it_built_not_the_package_s_name(self):
        cli, harness = f"{WORKSPACE}pgdt-xz-seek-cli#0.1.0", f"{WORKSPACE}pgdt-xz-seek-harness#0.1.0"
        messages = "\n".join([
            artifact(f"{WORKSPACE}pgdt-xz-seek#0.1.0", "pgdt_xz_seek", "lib", None),
            artifact(f"{WORKSPACE}pgdt-xz-seek-fixtures#0.1.0", "pgdt-xz-seek-fixtures", "bin", "/t/fixtures"),
            artifact(cli, "xz-seek", "bin", "/t/release/xz-seek"),
            artifact(harness, "bench", "bin", "/t/release/bench"),
            artifact(harness, "sweep", "bin", "/t/release/sweep"),
            artifact(f"{WORKSPACE}pgdt-io#0.1.0", "xz_decode", "example", "/t/release/examples/xz_decode"),
            json.dumps({"reason": "build-finished", "success": True}),
            "not json",
        ])  # fmt: skip
        for build, built in (
            (release.Build(package="pgdt-xz-seek-cli"), ["/t/release/xz-seek"]),
            (release.Build(package="pgdt-xz-seek-harness"), ["/t/release/bench", "/t/release/sweep"]),
            (release.Build(package="pgdt-xz-seek-harness", bin="sweep"), ["/t/release/sweep"]),
            (release.Build(package="pgdt-io", example="xz_decode"), ["/t/release/examples/xz_decode"]),
            (release.Build(package="pgdt-io"), []),
        ):
            with self.subTest(build=build.options()):
                self.assertEqual(build.executables(messages), [Path(b) for b in built])

        checked = []

        def readelf(binary):
            checked.append(binary)
            return with_needs("GLIBC_2.34")

        with unittest.mock.patch.object(
            release.subprocess, "run", lambda argv, **_: subprocess.CompletedProcess(argv, 0, stdout=messages)
        ), \
                unittest.mock.patch.object(release, "shipped_tree", lambda *a, **k: set()), \
                unittest.mock.patch.object(release, "readelf_of", readelf), \
                unittest.mock.patch.object(release, "image_floor", lambda t: (2, 41)), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(release.step_build([release.Build(package="pgdt-xz-seek-cli")]), 0)
            self.assertEqual(checked, [Path("/t/release/xz-seek")])
            with self.assertRaisesRegex(release.ReleaseError, "no executable for --package=pgdt-io"):
                release.step_build([release.Build(package="pgdt-io")])

    def test_a_profile_leg_is_the_release_build_under_another_profile(self):
        # Cargo refuses `--release` beside `--profile`, so the one replaces the
        # other and nothing else moves; the binary lands in the profile's own
        # directory, which is where `measurement.builds.leg_binaries.ensure_profile_binary` copies from.
        shipped = release.Build().cargo_argv()
        leg = release.Build(profile="release-fat").cargo_argv()
        at = shipped.index("--release")
        self.assertEqual(leg, [*shipped[:at], "--profile", "release-fat", *shipped[at + 1:]])
        self.assertEqual(
            release.Build(profile="release-fat").binary(Path("/t")),
            Path(f"/t/{release.NATIVE_TARGET}/release-fat/pgdt"),
        )
        self.assertNotIn("--profile=release", release.build_step([release.Build()]))

    def test_a_build_step_round_trips_through_the_command_line(self):
        for build in (
            release.Build(features=("introspect",)),
            release.Build(profile="release-thin"),
            release.Build(profile="profiling", rustflags="-C force-frame-pointers=yes"),
        ):
            with self.subTest(build=build):
                step = release.build_step([build])
                seen = []
                with unittest.mock.patch.object(release, "ready_inside"), \
                        unittest.mock.patch.object(release, "step_build", lambda b: seen.extend(b) or 0):
                    self.assertEqual(release.main([*step, "--inside"]), 0)
                self.assertEqual(seen, [build])

    def test_rustflags_reach_cargo_alone_and_only_beside_a_target_dir_of_their_own(self):
        # The flags fingerprint every crate, so in the release state's target
        # directory they would rebuild the shipped binary under other flags.
        build = release.Build(profile="profiling", rustflags="-C force-frame-pointers=yes")
        self.assertEqual(build.cargo_argv(), release.Build(profile="profiling").cargo_argv())
        seen = []

        def fake(argv, **kw):
            seen.append((kw.get("env") or {}).get("RUSTFLAGS"))
            return subprocess.CompletedProcess(argv, 0, stdout=PGDT_BUILT)

        with unittest.mock.patch.object(release.subprocess, "run", fake), \
                unittest.mock.patch.object(release, "shipped_tree", lambda *a, **k: set()), \
                unittest.mock.patch.object(release, "readelf_of", lambda b: ""), \
                unittest.mock.patch.object(release, "image_floor", lambda t: (2, 41)), \
                unittest.mock.patch.object(release, "check_floor", lambda *a: (True, [])), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            for each in (build, release.Build(release.CROSS_TARGET), release.Build()):
                self.assertEqual(release.step_build([each]), 0)
        self.assertEqual(
            seen, ["-C force-frame-pointers=yes", release.TARGET_RUSTFLAGS[release.CROSS_TARGET], None]
        )
        with contextlib.redirect_stderr(io.StringIO()) as err:
            code = release.main(["build", "--profile=profiling", "--rustflags=-C force-frame-pointers=yes"])
        self.assertEqual(code, 2)
        self.assertIn("--target-dir", err.getvalue())

    def test_one_step_runs_one_build_per_target(self):
        both = [release.Build(t) for t in release.TARGETS]
        self.assertEqual(release.build_step(both)[1:3], [f"--target={t}" for t in release.TARGETS])
        with self.assertRaises(release.ReleaseError):
            release.build_step([release.Build(), release.Build(features=("system",))])

    def test_a_build_naming_no_target_builds_the_native_one_alone(self):
        """arm64's fat link takes as long as the native one, and a round has
        no use for it, so it is only ever built by name."""
        seen = []
        with unittest.mock.patch.object(release, "ready_inside"), \
                unittest.mock.patch.object(
                    release, "step_build", lambda b: seen.append([x.target for x in b]) or 0
                ):
            self.assertEqual(release.main(["build", "--inside"]), 0)
            self.assertEqual(
                release.main(["build", *(f"--target={t}" for t in release.TARGETS), "--inside"]), 0
            )
        self.assertEqual(seen, [[release.NATIVE_TARGET], list(release.TARGETS)])

    @staticmethod
    def limit(builds: list[release.Build]) -> str:
        """The limit `build_run` gives `builds`, on a host with room."""
        with tempfile.TemporaryDirectory() as tmp, \
                unittest.mock.patch.object(memory_limits, "host_room", return_value=1024**4):
            argv = release.build_run(["docker"], "t", builds, target=Path(tmp))
        return argv[argv.index("-m") + 1]

    def test_a_build_for_either_target_runs_under_the_limit_a_fat_link_needs(self):
        native, cross = release.Build(), release.Build(release.CROSS_TARGET)
        for builds in ([native], [cross], [native, cross], [release.Build(package="gzip-inflate")]):
            with self.subTest(builds=builds):
                self.assertEqual(self.limit(builds), memory_limits.BUILD_MEMORY)

    def test_arm64_s_link_leaves_out_the_pass_that_holds_every_function(self):
        # The limit above is a reading of an arm64 link without the outliner.
        never = "-C llvm-args=-enable-machine-outliner=never"
        self.assertEqual(release.Build().rustc_flags(), "")
        self.assertEqual(release.Build(rustflags="--cfg x").rustc_flags(), "--cfg x")
        self.assertEqual(release.Build(release.CROSS_TARGET).rustc_flags(), never)
        self.assertEqual(release.Build(release.CROSS_TARGET, rustflags="--cfg x").rustc_flags(), f"{never} --cfg x")

    def test_a_profile_with_debug_information_keeps_the_larger_limit(self):
        # Its x86-64 link has peaked past what the shipped profile's is given.
        profiles = tomllib.loads((release.REPO / "Cargo.toml").read_text())["profile"]
        released = {name: p for name, p in profiles.items() if name == "release" or p.get("inherits") == "release"}
        self.assertGreater(len(released), 1)
        self.assertEqual([name for name, p in released.items() if p.get("debug")], [release.DEBUG_PROFILE])
        self.assertEqual(self.limit([release.Build(profile=release.DEBUG_PROFILE)]), release.MEMORY)
        self.assertEqual(self.limit([release.Build(profile="release-fat")]), memory_limits.BUILD_MEMORY)

    def test_a_build_the_host_has_no_room_for_is_refused_before_it_starts(self):
        needs = memory_limits.size_bytes(release.Build().memory())
        release.refuse_short(release.Build().memory(), 1, room=needs)
        with self.assertRaisesRegex(release.ReleaseError, "not started: its limit of .* GiB past the "):
            release.refuse_short(release.Build().memory(), 1, room=needs - 1)
        # A host that is the build's alone, a CI runner, has no session to spare.
        release.refuse_short(release.Build().memory(), 0, room=0)

        ran: list[list[str]] = []

        def status(args: list[str]) -> int:
            with unittest.mock.patch.object(release, "ensure_image", return_value="t"), \
                    unittest.mock.patch.object(release, "prepare_state"), \
                    unittest.mock.patch.object(release, "git_view", return_value=None), \
                    unittest.mock.patch.object(release, "RESERVE_CORES", 1), \
                    unittest.mock.patch.object(memory_limits, "host_room", return_value=needs - 1), \
                    unittest.mock.patch.object(
                        release.subprocess, "run", lambda argv, **_: ran.append(argv) or unittest.mock.Mock(returncode=0)
                    ), \
                    contextlib.redirect_stderr(io.StringIO()):
                return release.main(args)

        self.assertEqual(status(["build"]), 2)
        self.assertEqual(ran, [])
        # A check's, a session's or the suite's limit is no reading of its need: none is refused.
        self.assertEqual((status(["suite"]), status(["run", "--", "cargo", "test"])), (0, 0))
        self.assertEqual(len(ran), 2)

    def test_a_script_s_build_in_the_image_is_refused_where_the_host_lacks_its_own_limit(self):
        needs = memory_limits.size_bytes("3g")
        with tempfile.TemporaryDirectory() as tmp, \
                unittest.mock.patch.object(release, "STATE", Path(tmp)), \
                unittest.mock.patch.object(release, "RESERVE_CORES", 1):
            with unittest.mock.patch.object(memory_limits, "host_room", return_value=needs - 1):
                with self.assertRaisesRegex(release.ReleaseError, "^the build is not started: its limit of 3g "):
                    release.command_run(["docker"], "t", ["cargo", "build"], memory="3g")
            with unittest.mock.patch.object(memory_limits, "host_room", return_value=needs):
                argv = release.command_run(["docker"], "t", ["cargo", "build"], memory="3g")
            with unittest.mock.patch.object(release, "RESERVE_CORES", 0), \
                    unittest.mock.patch.object(memory_limits, "host_room", return_value=0):
                release.command_run(["docker"], "t", ["cargo", "build"], memory="3g")
        self.assertEqual(argv[argv.index("-m") + 1], "3g")
        self.assertEqual(argv[argv.index("t"):], ["t", "python3", "scripts/release.py", "run", "--cwd=.", "--inside",
                                                  "--", "cargo", "build"])

    def test_the_rehearsal_builds_every_target_by_name(self):
        skill = (release.REPO / ".claude/skills/release/SKILL.md").read_text()
        (build,) = re.findall(r"release\.py build --release((?:[^&]|\\\n)*)&&", skill)
        self.assertEqual(sorted(re.findall(r"--target=(\S+)", build)), sorted(release.TARGETS))

    def test_a_bench_is_built_and_run_as_the_release_build_is(self):
        bench = release.Bench("pgdt-codec", "decoders", "nested")
        argv = bench.cargo_argv()
        self.assertEqual(argv[:2], ["cargo", "bench"])
        self.assertIn("--locked", argv)
        self.assertEqual(argv[argv.index("--target") + 1], release.NATIVE_TARGET)
        # criterion's filter goes to the harness, after cargo's own flags.
        self.assertEqual(argv[-2:], ["--", "nested"])
        built = bench.cargo_argv(no_run=True)
        self.assertEqual(built[: argv.index("--")], argv[: argv.index("--")])
        self.assertIn("--no-run", built)
        self.assertNotIn("nested", built)
        self.assertEqual(bench.criterion_root(Path("/t")), Path("/t/criterion"))

    def test_a_bench_step_round_trips_through_the_command_line(self):
        for bench in (release.Bench("pgdt-codec", "decoders", "nested"),
                      release.Bench("pgdt-query", "whole_file"),
                      release.Bench("pgdt-codec", "resumable", "resumable",
                                    "-C llvm-args=-align-all-functions=6")):
            seen = []
            with unittest.mock.patch.object(release, "ready_inside"), \
                    unittest.mock.patch.object(release, "step_bench", lambda b: seen.append(b) or 0):
                self.assertEqual(release.main([*bench.step(), "--inside"]), 0)
            self.assertEqual(seen, [bench])

    def test_a_bench_s_rustflags_reach_both_cargo_runs_and_only_beside_a_target_dir_of_their_own(self):
        bench = release.Bench("pgdt-codec", "resumable", "resumable", "-C llvm-args=-align-all-functions=6")
        self.assertEqual(
            bench.cargo_argv(), release.Bench("pgdt-codec", "resumable", "resumable").cargo_argv()
        )
        built = json.dumps({
            "reason": "compiler-artifact",
            "target": {"name": "resumable", "kind": ["bench"]},
            "executable": "/t/resumable-0a1b",
        })  # fmt: skip
        flags = []

        def fake(argv, **kw):
            flags.append((kw.get("env") or {}).get("RUSTFLAGS"))
            return subprocess.CompletedProcess(argv, 0, stdout=built)

        with unittest.mock.patch.object(release.subprocess, "run", fake), \
                unittest.mock.patch.object(release, "readelf_of", lambda b: ""), \
                unittest.mock.patch.object(release, "image_floor", lambda t: (2, 41)), \
                unittest.mock.patch.object(release, "check_floor", lambda *a: (True, [])), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(release.step_bench(bench), 0)
        self.assertEqual(flags, [bench.rustflags, bench.rustflags])
        with contextlib.redirect_stderr(io.StringIO()) as err:
            code = release.main([*bench.step()])
        self.assertEqual(code, 2)
        self.assertIn("--target-dir", err.getvalue())

    def test_a_bench_s_executable_is_read_out_of_cargo_s_messages(self):
        def artifact(name, kind, executable):
            return json.dumps({
                "reason": "compiler-artifact",
                "target": {"name": name, "kind": [kind]},
                "executable": executable,
            })  # fmt: skip

        messages = "\n".join([
            artifact("pgdt_codec", "lib", None),
            artifact("decoders", "bench", "/t/x/release/deps/decoders-0a1b"),
            artifact("whole_file", "bench", "/t/x/release/deps/whole_file-2c3d"),
            json.dumps({"reason": "build-finished", "success": True}),
            "not json",
        ])  # fmt: skip
        self.assertEqual(
            release.bench_executables(messages, "decoders"),
            [Path("/t/x/release/deps/decoders-0a1b")],
        )
        self.assertEqual(release.bench_executables(messages, "absent"), [])

    def test_a_bench_past_the_floor_is_not_run(self):
        bench = release.Bench("pgdt-codec", "decoders", "nested")
        built = json.dumps({
            "reason": "compiler-artifact",
            "target": {"name": "decoders", "kind": ["bench"]},
            "executable": "/t/decoders-0a1b",
        })  # fmt: skip
        runs = []

        def fake_run(argv, **_kwargs):
            runs.append(list(argv))
            return subprocess.CompletedProcess(argv, 0, stdout=built)

        for floor, status, ran in (((2, 41), 0, 2), ((2, 33), 1, 1)):
            runs.clear()
            with unittest.mock.patch.object(release.subprocess, "run", fake_run), \
                    unittest.mock.patch.object(
                        release, "readelf_of", return_value=with_needs("GLIBC_2.2.5", "GLIBC_2.34")
                    ), \
                    unittest.mock.patch.object(release, "image_floor", return_value=floor), \
                    contextlib.redirect_stdout(io.StringIO()), \
                    contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(release.step_bench(bench), status)
            self.assertEqual(len(runs), ran)
            self.assertIn("--no-run", runs[0])
        self.assertEqual(runs[0], bench.cargo_argv(no_run=True))

    def test_a_release_build_hands_the_container_the_workspace_version_and_no_other_does(self):
        ran: list[list[str]] = []

        def host(args: list[str]) -> list[str]:
            ran.clear()
            with tempfile.TemporaryDirectory() as tmp, \
                    unittest.mock.patch.object(release, "ensure_image", return_value="t"), \
                    unittest.mock.patch.object(release, "prepare_state"), \
                    unittest.mock.patch.object(release, "git_view", return_value=None), \
                    unittest.mock.patch.object(release, "STATE", Path(tmp)), \
                    unittest.mock.patch.object(memory_limits, "host_room", return_value=1024**4), \
                    unittest.mock.patch.object(
                        release.subprocess, "run", lambda argv, **_: ran.append(argv) or unittest.mock.Mock(returncode=0)
                    ):
                self.assertEqual(release.main(args), 0)
            return ran[0]

        manifest = tomllib.loads((release.REPO / "Cargo.toml").read_text())["workspace"]["package"]["version"]
        self.assertEqual(release.workspace_version(), manifest)
        self.assertIn(f"{release.RELEASE_VARIABLE}={manifest}", host(["build", "--release"]))
        self.assertNotIn(release.RELEASE_VARIABLE, " ".join(host(["build"])))
        self.assertNotIn(release.RELEASE_VARIABLE, " ".join(host(["suite"])))
        self.assertEqual(release.main(["build", "--release", "--inside"]), 2)

    def test_the_suite_is_one_step_and_the_command_line_takes_no_archive(self):
        seen = []
        with unittest.mock.patch.object(release, "ready_inside"), \
                unittest.mock.patch.object(release, "step_suite", lambda: seen.append(1) or 0):
            self.assertEqual(release.main(["suite", "--inside"]), 0)
        self.assertEqual(seen, [1])
        for argv in (["suite", "--archived"], ["suite-archive"]):
            with self.assertRaises(SystemExit):
                release.main(argv)

    def test_a_run_step_runs_its_command_where_it_names_with_only_the_colours_passed(self):
        ran: list[list[str]] = []
        with tempfile.TemporaryDirectory() as tmp, \
                unittest.mock.patch.dict(release.os.environ, {"NO_COLOR": "1", "SECRET": "x"}), \
                unittest.mock.patch.object(release, "RUN_PASSES_PREFIX", "PGDT_NOTHING_"), \
                unittest.mock.patch.object(release, "ensure_image", return_value="t"), \
                unittest.mock.patch.object(release, "prepare_state"), \
                unittest.mock.patch.object(release, "git_view", return_value=None), \
                unittest.mock.patch.object(release, "STATE", Path(tmp)), \
                unittest.mock.patch.object(
                    release.subprocess, "run", lambda argv, **_: ran.append(argv) or unittest.mock.Mock(returncode=0)
                ):  # fmt: skip
            self.assertEqual(release.main(["run", "--cwd=scripts", "--", "uv", "run", "x.py", "--inside"]), 0)
        (argv,) = ran
        self.assertEqual(
            argv[argv.index("t"):],
            ["t", "python3", "scripts/release.py", "run", "--cwd=scripts", "--inside",
             "--", "uv", "run", "x.py", "--inside"],
        )  # fmt: skip
        self.assertIn("-e NO_COLOR=1", " ".join(argv))
        self.assertNotIn("SECRET", " ".join(argv))
        self.assertNotIn("--network", argv)
        seen = []
        with unittest.mock.patch.object(release, "ready_inside"), \
                unittest.mock.patch.object(release, "step_run", lambda c, cwd: seen.append((c, cwd)) or 0):
            self.assertEqual(release.main(argv[argv.index("scripts/release.py") + 1 :]), 0)
        self.assertEqual(seen, [(["uv", "run", "x.py", "--inside"], "scripts")])
        self.assertEqual(release.main(["run", "--"]), 2)

    def test_a_run_step_ends_on_its_container_s_counters_and_keeps_its_command_s_status(self):
        said = io.StringIO()
        with contextlib.redirect_stderr(said), \
                unittest.mock.patch.object(memory_limits, "events_line", return_value="the counters"):
            self.assertEqual(release.step_run([sys.executable, "-c", "raise SystemExit(7)"], "scripts"), 7)
        self.assertEqual(said.getvalue(), "the counters\n")

    def test_a_test_run_is_handed_insta_s_and_the_conformance_variables_and_the_host_s_network(self):
        url = "http://127.0.0.1:8091/fixtures/16/edge_cases/default.sql"
        host = {
            "INSTA_UPDATE": "always", "INSTA_FORCE_PASS": "1", "PGDT_HTTP_CONFORMANCE_URL": url,
            "PGDT_HTTP_CONFORMANCE_XZ_URL": "http://127.0.0.1:8091/default.sql.xz", "PGDT_KOJI_XZ": "/x", "HOME": "/h",
        }  # fmt: skip
        passed = release.run_env(host)
        self.assertEqual(set(passed), set(host) - {"PGDT_KOJI_XZ", "HOME"})
        self.assertTrue(release.run_network(passed))
        self.assertFalse(release.run_network({"INSTA_UPDATE": "always"}))
        self.assertFalse(release.run_network({"PGDT_HTTP_CONFORMANCE_URL": " "}), "unset, as the test reads it")
        # The test's own names, so a variable it gains is one this passes.
        source = (release.REPO / "crates/pgdt/tests/http_conformance.rs").read_text()
        names = set(re.findall(r'"(PGDT_HTTP_CONFORMANCE_[A-Z_]+)"', source))
        self.assertEqual(names, {"PGDT_HTTP_CONFORMANCE_URL", "PGDT_HTTP_CONFORMANCE_XZ_URL"})
        self.assertTrue(all(n.startswith(release.RUN_PASSES_PREFIX) for n in names))

        ran: list[list[str]] = []
        with tempfile.TemporaryDirectory() as tmp, \
                unittest.mock.patch.dict(release.os.environ, {"PGDT_HTTP_CONFORMANCE_URL": url}), \
                unittest.mock.patch.object(release, "ensure_image", return_value="t"), \
                unittest.mock.patch.object(release, "prepare_state"), \
                unittest.mock.patch.object(release, "git_view", return_value=None), \
                unittest.mock.patch.object(release, "STATE", Path(tmp)), \
                unittest.mock.patch.object(
                    release.subprocess, "run", lambda argv, **_: ran.append(argv) or unittest.mock.Mock(returncode=0)
                ):  # fmt: skip
            self.assertEqual(release.main(["run", "--", "cargo", "test", "--test", "http_conformance"]), 0)
        (argv,) = ran
        self.assertEqual(argv[argv.index("--network") + 1], "host")
        self.assertIn(f"PGDT_HTTP_CONFORMANCE_URL={url}", argv)
        self.assertLess(argv.index("--network"), argv.index("t"), "a runtime's option, before the image")

    def test_a_target_dir_is_the_host_s(self):
        self.assertEqual(release.main(["build", "--target-dir", "/x", "--inside"]), 2)

    def test_help_runs(self):
        out = subprocess.run(
            ["python3", "release.py", "--help"],
            cwd=Path(__file__).parent, capture_output=True, text=True, check=True,
        ).stdout  # fmt: skip
        self.assertIn("floor", out)


if __name__ == "__main__":
    unittest.main()
