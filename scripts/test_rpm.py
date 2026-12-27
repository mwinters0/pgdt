"""Unit tests for rpm.py, run with `uv run python -m unittest test_rpm`.

The commands each step runs, against a stand-in for the container runtime, and
the spec's agreement with what else names a release. What the spec builds is
`rpm.py build`'s to show, which needs a network and most of an hour's CPU.
"""

from __future__ import annotations

import contextlib
import io
import re
import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import release
import release_ci
import rpm
from release import ReleaseError
from test_container_runtime import setUpModule, tearDownModule  # noqa: F401 -- runtimes by name, never asked

SPEC = rpm.SPEC.read_text()


def step(**kwargs) -> list[str]:
    given = dict(version="1.2.3", memory="20g", state=Path("/s"), network=False, reserve=0) | kwargs
    return rpm.step_argv(["docker"], "tag", "script", **given)


class Spec(unittest.TestCase):
    def test_it_builds_the_release_the_manual_installs(self):
        manual = (rpm.REPO / "docs" / "manual" / "installing.md").read_text()
        self.assertEqual(re.findall(r"^v=(\S+) ", manual, re.MULTILINE), [rpm.spec_version(SPEC)])

    def test_its_newest_change_is_its_version(self):
        newest = re.search(r"^%changelog\n\* .* - (\S+)-\d+$", SPEC, re.MULTILINE)
        self.assertEqual(newest and newest[1], rpm.spec_version(SPEC))

    def test_one_version_is_read_and_no_other_count(self):
        self.assertEqual(rpm.spec_version("Name: x\nVersion:   1.2.3\n"), "1.2.3")
        for text in ("Name: x\n", "Version: 1\nVersion: 2\n"):
            with self.subTest(text=text), self.assertRaises(ReleaseError):
                rpm.spec_version(text)

    def test_it_builds_for_the_architectures_a_release_does(self):
        arches = re.search(r"^ExclusiveArch:\s+(.*)$", SPEC, re.MULTILINE)
        self.assertEqual(set(arches[1].split()), {t.split("-")[0] for t in release.TARGETS})

    def test_arm64_is_told_what_a_release_s_build_tells_it(self):
        """In rustc's spelling without the space, since the flags are quoted
        once in the macro that runs cargo."""
        (flags,) = release.TARGET_RUSTFLAGS.values()
        block = SPEC.split("%ifarch aarch64\n", 1)[1].split("%endif", 1)[0]
        self.assertIn(flags.replace("-C ", "-C"), block)

    def test_its_check_reads_what_a_release_s_smoke_run_does(self):
        check = SPEC.split("\n%check\n", 1)[1].split("\n%files\n", 1)[0]
        for wanted in (str(release_ci.SMOKE_FIXTURE), release_ci.SMOKE_TABLE, release_ci.SMOKE_PARSE_LINE):
            self.assertIn(wanted, check)


class Steps(unittest.TestCase):
    def test_a_step_is_limited_and_off_the_network_unless_it_fetches(self):
        argv = step()
        self.assertEqual(argv[argv.index("-m") + 1], "20g")
        self.assertEqual(argv[argv.index("--memory-swap") + 1], "20g")
        self.assertEqual(argv[argv.index("--network") + 1], "none")
        self.assertNotIn("--network", step(network=True))

    def test_the_spec_is_read_only_and_the_state_is_not(self):
        argv = step()
        self.assertIn(f"{rpm.SPEC.parent}:/spec:ro", argv)
        self.assertIn("/s:/state", argv)

    def test_a_core_is_left_only_where_the_runtime_can_leave_one(self):
        with unittest.mock.patch.object(release, "run_cpus", return_value=frozenset({0, 1, 2})):
            for honoured, want in ((True, ["--cpuset-cpus", "0-2"]), (False, [])):
                with unittest.mock.patch.object(rpm.container_runtime, "honours_cpuset", return_value=honoured):
                    self.assertEqual(rpm.cpuset_args(["podman"], 1), want)

    def test_the_jobs_are_what_the_memory_holds_and_no_more_than_the_cpus(self):
        for memory, cpus, want in (("8g", 14, 6), ("12g", 14, 9), ("12g", 4, 4), ("512m", 4, 1)):
            with self.subTest(memory=memory, cpus=cpus):
                self.assertEqual(rpm.jobs(memory, cpus), want)

    def test_a_limit_or_a_fedora_that_is_none_is_refused_before_anything_runs(self):
        for argv in (["build", "--memory", "lots"], ["build", "--fedora", "rawhide"]):
            with self.subTest(argv=argv), contextlib.redirect_stderr(io.StringIO()) as err:
                with self.assertRaises(SystemExit):
                    rpm.build_parser().parse_args(argv)
                self.assertIn(repr(argv[-1]), err.getvalue())

    def test_the_image_moves_with_its_fedora_and_either_file(self):
        base = rpm.image_tag("45", (b"a", b"b"))
        self.assertEqual(base, rpm.image_tag("45", (b"a", b"b")))
        others = {rpm.image_tag("46", (b"a", b"b")), rpm.image_tag("45", (b"ab", b"")), rpm.image_tag("45", (b"a", b"c"))}
        self.assertEqual(len(others | {base}), 4)

    def test_a_build_takes_the_source_rpm_and_the_conditions(self):
        with tempfile.TemporaryDirectory() as tmp, unittest.mock.patch.object(rpm, "run") as ran:
            state = Path(tmp)
            (state / "RPMS").mkdir()
            (state / "RPMS" / "stale.rpm").touch()
            args = rpm.build_parser().parse_args(["build", "--without", "fat_lto", "--with", "x"])
            srpm = state / "SRPMS" / "pgdt-1.2.3-1.src.rpm"
            with unittest.mock.patch.object(release, "refuse_short") as room:
                made = rpm.step_build(["docker"], "tag", "1.2.3", srpm, memory="9g", bconds=args.bconds, state=state)
            room.assert_called_once_with("9g", release.RESERVE_CORES)
            self.assertRegex(ran.call_args.args[0][-5], r"^export RPM_BUILD_NCPUS=[1-6]\n")
            self.assertEqual(made, [], "an earlier build's RPM is not this one's")
            self.assertEqual(ran.call_args.args[0][-3:], ["--without=fat_lto", "--with=x", f"/state/SRPMS/{srpm.name}"])


class Smoke(unittest.TestCase):
    GOOD = "\n".join(("pgdt 1.2.3 (unreleased) (x)", release_ci.SMOKE_PARSE_LINE, *release_ci.SMOKE_QUERY_ROWS))

    def smoke(self, stdout: str, code: int = 0, rpms=("pgdt-1.2.3-1.fc45.x86_64.rpm",)) -> str:
        with tempfile.TemporaryDirectory() as tmp:
            arch = Path(tmp) / "RPMS" / "x86_64"
            arch.mkdir(parents=True)
            for name in (*rpms, "pgdt-debuginfo-1.2.3-1.fc45.x86_64.rpm"):
                (arch / name).touch()
            done = subprocess.CompletedProcess([], code, stdout=stdout)
            out = io.StringIO()
            with (
                unittest.mock.patch.object(rpm.subprocess, "run", return_value=done),
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()),
            ):  # fmt: skip
                rpm.step_smoke(["docker"], "45", "1.2.3", Path(tmp))
            return out.getvalue()

    def test_an_rpm_that_installs_and_reads_a_dump_passes(self):
        self.assertIn("pgdt-1.2.3-1.fc45.x86_64.rpm installed and ran", self.smoke(self.GOOD))

    def test_another_version_a_missing_row_a_failure_or_no_rpm_is_refused(self):
        for case in (
            dict(stdout=self.GOOD.replace("1.2.3", "1.2.4")),
            dict(stdout=self.GOOD.replace(release_ci.SMOKE_QUERY_ROWS[1], "")),
            dict(stdout=self.GOOD, code=1),
            dict(stdout=self.GOOD, rpms=()),
        ):
            with self.subTest(case=case), self.assertRaises(ReleaseError):
                self.smoke(**case)


if __name__ == "__main__":
    unittest.main()
