"""Tests for memory_limits.py: a limit read as bytes, the host's memory, and the
one place each is stated."""

from __future__ import annotations

import contextlib
import io
import tempfile
import unittest
from pathlib import Path

import check
import contained
import memory_limits
import release

MEMINFO = "MemTotal:       32773288 kB\nMemFree:         1000000 kB\nMemAvailable:   25288012 kB\n"


class Sizes(unittest.TestCase):
    def test_a_limit_reads_as_a_container_runtime_reads_it(self):
        self.assertEqual(memory_limits.size_bytes("512m"), 512 * 1024**2)
        self.assertEqual(memory_limits.size_bytes("4g"), 4 * 1024**3)
        self.assertEqual(memory_limits.size_bytes("20G"), 20 * 1024**3)
        self.assertEqual(memory_limits.size_bytes("3gb"), 3 * 1024**3)
        self.assertEqual(memory_limits.size_bytes("1073741824"), 1024**3)
        self.assertEqual(memory_limits.size_bytes("64k"), 64 * 1024)
        for bad in ("lots", "4 g", "-1g", ""):
            with self.assertRaises(ValueError, msg=bad):
                memory_limits.size_bytes(bad)

    def test_the_default_limit_is_a_size(self):
        self.assertGreater(memory_limits.size_bytes(memory_limits.MEMORY), 0)


class Host(unittest.TestCase):
    def test_total_and_available_read_their_own_lines(self):
        with tempfile.TemporaryDirectory() as tmp:
            meminfo = Path(tmp) / "meminfo"
            meminfo.write_text(MEMINFO)
            self.assertEqual(memory_limits.machine_bytes(meminfo), 32773288 * 1024)
            self.assertEqual(memory_limits.available_bytes(meminfo), 25288012 * 1024)
            meminfo.write_text("MemTotal: 1 kB\n")
            with self.assertRaisesRegex(ValueError, "no MemAvailable"):
                memory_limits.available_bytes(meminfo)

    def test_this_host_has_memory_and_some_of_it_available(self):
        total = memory_limits.machine_bytes()
        self.assertGreater(total, 0)
        self.assertLessEqual(memory_limits.available_bytes(), total)

    def test_the_room_is_what_is_available_less_the_margin(self):
        with tempfile.TemporaryDirectory() as tmp:
            meminfo = Path(tmp) / "meminfo"
            meminfo.write_text(MEMINFO)
            margin = memory_limits.size_bytes(memory_limits.HOST_MARGIN)
            self.assertEqual(memory_limits.host_room(meminfo), 25288012 * 1024 - margin)

    def test_a_shortfall_says_what_is_short_and_a_fit_says_nothing(self):
        gib = 1024**3
        self.assertIsNone(memory_limits.shortfall("14g", 14 * gib))
        self.assertIn("limit of 14g is 2.5 GiB past the 11.5 GiB", memory_limits.shortfall("14g", 23 * gib // 2))
        self.assertIn("is 15.0 GiB past the 0.0 GiB", memory_limits.shortfall("14g", -gib))

    def test_every_container_is_killed_before_a_login_session_s_processes(self):
        # systemd gives a user's own services 200 and Chromium its renderers
        # 300; the kernel's ceiling is 1000.
        self.assertGreater(memory_limits.OOM_SCORE_ADJ, 300)
        self.assertLessEqual(memory_limits.OOM_SCORE_ADJ, 1000)

    def test_run_it_prints_each_fact(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(memory_limits.main([]), 0)
        self.assertEqual(
            [line.split()[0] for line in out.getvalue().splitlines()],
            ["MEMORY", "X86_64_BUILD_MEMORY", "HOST_MARGIN", "OOM_SCORE_ADJ", "MemTotal", "MemAvailable"],
        )


class OnePlace(unittest.TestCase):
    def test_the_scripts_reading_a_fact_import_it_rather_than_copy_it(self):
        self.assertIs(release.MEMORY, memory_limits.MEMORY)
        self.assertIs(contained.size_bytes, memory_limits.size_bytes)
        self.assertIs(contained.machine_bytes, memory_limits.machine_bytes)
        for module in (check, contained, release):
            self.assertFalse(hasattr(module, "_SIZE_RE"), module.__name__)
        for name in ("size_bytes", "host_bytes", "host_room", "IMAGE_MEMORY", "MEMORY", "HOST_MARGIN"):
            self.assertFalse(hasattr(check, name), name)


if __name__ == "__main__":
    unittest.main()
