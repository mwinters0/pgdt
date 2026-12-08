"""Tests of `measurement.placement`."""

from __future__ import annotations

import contextlib
import io
import tempfile
import unittest
from pathlib import Path

from measurement import placement

#: Two L3 domains of three CPUs, as `pgdt` says them.
DOMAINS = '2026-12-04T10:00:00.000000001Z DEBUG cache domains l3="0-2 3-5"'


def chunk(at: str, reader: str, write: tuple[int, int], scan: tuple[int, int], **over) -> str:
    """One `chunk` line as `pgdt`'s status output writes it, stamped `at`."""
    fields = {
        "reader": f'"{reader}"',
        "offset": 0,
        "len": 1048576,
        "scan_tid": 11,
        "scan_began": scan[0],
        "scan_ended": scan[1],
        "scan_nanos": 1000,
        "wrote": '"read"',
        "write_tid": 12,
        "write_began": write[0],
        "write_ended": write[1],
        "released": write[0],
        "waited_nanos": 50,
        **over,
    }
    return f"2026-12-04T10:00:{at}Z DEBUG chunk " + " ".join(f"{k}={v}" for k, v in fields.items())


def window(at: str, nanos: int, width: int = 2, shape: str = "rows") -> str:
    """One `scan window` line, stamped `at`, begun `nanos` before."""
    return (
        f'2026-12-04T10:00:{at}Z DEBUG scan window shape="{shape}" width={width} pieces={width} '
        f"bytes=8000000 nanos={nanos} closes=false"
    )


class ParseLog(unittest.TestCase):
    def test_every_event_is_read_with_its_stamp(self):
        log = placement.parse_log(
            "\n".join(
                [
                    "2026-12-04T10:00:00.5Z  INFO scan started bytes=1",
                    DOMAINS,
                    chunk("01.000000002", "rows", (0, 1), (2, 2)),
                    window("01.5", 1_000_000_000),
                ]
            )
        )
        self.assertEqual(log.domains, [frozenset({0, 1, 2}), frozenset({3, 4, 5})])
        (c,) = log.chunks
        self.assertEqual((c["reader"], c["wrote"], c["scan_began"]), ("rows", "read", 2))
        self.assertEqual(c["at"] % 1_000_000_000, 2)
        (w,) = log.windows
        self.assertEqual((w.shape, w.width, w.nanos), ("rows", 2, 1_000_000_000))
        self.assertEqual(w.ended - w.began, 1_000_000_000)

    def test_an_event_inside_a_span_is_read_past_its_context(self):
        # `tracing` writes each span from the root, `name{fields}:`, then a
        # space, before the message; a quoted field may hold `}` or `:`.
        context = 'mapping{held_bytes=0}:piece{name="a}: b" n=2}:inner: '
        bare = [DOMAINS, chunk("01.000000002", "rows", (0, 1), (3, 3)), window("01.5", 1_000_000_000)]
        spanned = [line.replace(" DEBUG ", f" DEBUG {context}", 1) for line in bare]
        self.assertNotEqual(bare, spanned)
        read, spanned_read = placement.parse_log("\n".join(bare)), placement.parse_log("\n".join(spanned))
        self.assertEqual(spanned_read.domains, read.domains)
        self.assertEqual(spanned_read.chunks, read.chunks)
        self.assertEqual(spanned_read.windows, read.windows)
        self.assertEqual(len(spanned_read.chunks), 1)
        self.assertEqual(len(spanned_read.windows), 1)

    def test_a_line_missing_a_field_is_refused(self):
        line = chunk("01", "rows", (0, 0), (0, 0)).replace(" waited_nanos=50", "")
        with self.assertRaisesRegex(ValueError, "waited_nanos"):
            placement.parse_log("\n".join([DOMAINS, line]))
        with self.assertRaisesRegex(ValueError, "nanos"):
            placement.parse_log(window("01", 5).replace(" nanos=5", ""))

    def test_chunks_without_domains_are_refused(self):
        with self.assertRaisesRegex(ValueError, "cache domains"):
            placement.parse_log(chunk("01", "rows", (0, 0), (0, 0)))


class Verdicts(unittest.TestCase):
    domains = [frozenset({0, 1, 2}), frozenset({3, 4, 5})]

    def _verdict(self, write, scan, **over) -> str:
        line = chunk("01", "rows", write, scan, **over)
        (c,) = placement.parse_log("\n".join([DOMAINS, line])).chunks
        return placement.verdict(c, self.domains)

    def test_each_verdict(self):
        self.assertEqual(self._verdict((0, 1), (2, 2)), "one L3")
        # Written in one domain, scanned from another.
        self.assertEqual(self._verdict((0, 1), (3, 3)), "crossed")
        # The write moved domain inside its own span, the scan beside its end.
        self.assertEqual(self._verdict((3, 1), (2, 2)), "moved")
        self.assertEqual(self._verdict((0, -1), (2, 2)), "unknown")
        self.assertEqual(self._verdict((0, 0), (2, 2), wrote='"unknown"'), "unknown")

    def test_a_release_elsewhere_is_read_against_the_write(self):
        line = chunk("01", "rows", (0, 0), (0, 0), released=4)
        (c,) = placement.parse_log("\n".join([DOMAINS, line])).chunks
        self.assertTrue(placement.released_crossed(c, self.domains))
        c["released"] = -1
        self.assertIsNone(placement.released_crossed(c, self.domains))


class Join(unittest.TestCase):
    def _log(self) -> placement.Log:
        return placement.parse_log(
            "\n".join(
                [
                    DOMAINS,
                    chunk("01.2", "rows", (0, 0), (1, 1)),
                    chunk("01.4", "rows", (0, 0), (4, 4)),
                    chunk("01.6", "run", (0, 0), (0, 0)),
                    chunk("01.7", "serial", (3, 3), (0, 0)),
                    chunk("03.0", "rows", (0, 0), (0, 0)),
                    window("01.5", 500_000_000),
                    window("02.5", 900_000_000, shape="run"),
                ]
            )
        )

    def test_a_chunk_joins_the_window_of_its_shape_holding_its_stamp(self):
        log = self._log()
        loose = placement.join(log)
        rows, run = log.windows
        self.assertEqual([c["scan_began"] for c in rows.chunks], [1, 4])
        self.assertEqual([c["reader"] for c in run.chunks], ["run"])
        # The serial loop's belongs to no window, and a `rows` chunk past
        # every `rows` window to none.
        self.assertEqual(sorted(c["reader"] for c in loose), ["rows", "serial"])

    def test_the_report_counts_each_window_and_each_loose_reader(self):
        text = placement.report(self._log())
        self.assertIn("cache domains: 0-2 3-5", text)
        self.assertIn("0 | rows | 2 | 16 | false | 2 | 1 | 1 | 0 | 0 | 0", text)
        self.assertIn("serial | 1 | 0 | 1 | 0 | 0", text)
        self.assertIn("rows | 2 | any crossed | 1 | 16", text)
        self.assertIn("run | 2 | all one L3 | 1 | 9", text)

    def test_main_reads_each_log_and_refuses_a_malformed_one(self):
        with tempfile.TemporaryDirectory() as tmp:
            good, bad = Path(tmp) / "good.log", Path(tmp) / "bad.log"
            good.write_text("\n".join([DOMAINS, chunk("01", "serial", (0, 0), (0, 0))]))
            bad.write_text(chunk("01", "serial", (0, 0), (0, 0)))
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                self.assertEqual(placement.main([str(good)]), 0)
                self.assertEqual(placement.main([str(bad)]), 1)
        self.assertIn(f"== {good}", out.getvalue())
        self.assertIn("refused: ", err.getvalue())


if __name__ == "__main__":
    unittest.main()
