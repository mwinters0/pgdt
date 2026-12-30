"""A machine's background work, stopped while a sitting runs and started again after it: the
command that quiets it, the one that undoes that, and the marker saying it is still quieted."""

from __future__ import annotations

import atexit
import json
import os
import shlex
import subprocess
import time
from pathlib import Path
from typing import Callable, Sequence

#: The variables naming the two commands (`Config.quiet`, `Config.unquiet`).
QUIET_VAR = "PGDT_MEASURE_QUIET"

UNQUIET_VAR = "PGDT_MEASURE_UNQUIET"

#: The file in `Config.out_dir` that is there while a sitting has the machine
#: quieted: which sitting, since when, and the command that undoes it.
MARKER = "quieted.json"


def failure(argv: Sequence[str]) -> str | None:
    """`argv` run without a shell: why it did not succeed, its output
    included, or `None` where it did."""
    try:
        proc = subprocess.run(
            list(argv),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            errors="replace",
        )
    except OSError as exc:
        return f"`{shlex.join(argv)}` did not start: {exc}"
    if proc.returncode == 0:
        return None
    return f"`{shlex.join(argv)}` exited {proc.returncode}: {proc.stdout.strip() or 'it printed nothing'}"


class Quieting:
    """Run the machine's quiet command for the duration of a sitting, and its
    undo afterwards; nothing where neither is set.

    **The undo runs once, on every exit the interpreter runs**, as
    `machine_state.GovernorPin`'s restore does: `__exit__` on the normal way
    out, and the `atexit` hook, registered before the quiet command, on an
    exception or a stop under `machine_state.ExitOnSignals`. SIGKILL runs
    neither, so `MARKER` is written before the command and removed only once
    the undo has succeeded: the next sitting that finds it says so, whatever
    process wrote it.

    **A quiet command that fails is undone and leaves `ok` false**, and the
    sitting takes no reading: the machine asked for quiet and did not get it.
    An undo that fails is logged loudly, with the command to run by hand.

    The commands are split already checked (`preflight.quiet_preflight`)."""

    def __init__(
        self, quiet: str, unquiet: str, out_dir: Path, sitting: Path, log: Callable[[str], None] = print
    ) -> None:
        self.quiet = shlex.split(quiet)
        self.unquiet = shlex.split(unquiet)
        self.marker = out_dir / MARKER
        self.sitting = sitting
        self.log = log
        self.pending = False
        #: Whether the quiet command succeeded, still true once undone.
        self.quieted = False
        self.error: str | None = None

    @property
    def ok(self) -> bool:
        return self.error is None

    @property
    def record(self) -> dict:
        """What `raw.json` says of it: the command asked for, `None` where the
        machine sets none, and whether the readings were taken under it."""
        return {"requested": shlex.join(self.quiet) if self.quiet else None, "quieted": self.quieted}

    def describe(self) -> None:
        """What a dry run says in place of running either."""
        if self.quiet:
            self.log(
                f"quiet: `{shlex.join(self.quiet)}` before the first reading and `{shlex.join(self.unquiet)}` "
                "after the last not run: a dry run runs neither"
            )

    def _report_leftover(self) -> None:
        """Say that an earlier sitting ended without undoing its quiet command,
        where its marker is still there, and who undoes it now."""
        try:
            text = self.marker.read_text()
        except FileNotFoundError:
            return
        try:
            left = json.loads(text)
            sitting, since, undo = left["sitting"], left["since"], left["undo"]
        except (ValueError, KeyError, TypeError):
            sitting, since, undo = "unknown", "an unknown time", None
        self.log(
            f"!! an earlier sitting ended without undoing its quiet command, so the machine may have been "
            f"quieted since {since} ({self.marker}, left by {sitting})"
        )
        if self.unquiet and undo in (None, shlex.join(self.unquiet)):
            self.log("!!   this sitting undoes it at its own end")
        else:
            self.log(f"!!   this sitting does not run what undoes it; run it by hand: {undo or 'not recorded'}")

    def _mark(self) -> None:
        # Synced, since a pause may outlast a power cut as the marker must.
        with self.marker.open("w") as out:
            json.dump(
                {
                    "sitting": str(self.sitting),
                    "since": time.strftime("%Y-%m-%dT%H:%M:%S"),
                    "undo": shlex.join(self.unquiet),
                },
                out,
            )
            out.flush()
            os.fsync(out.fileno())

    def __enter__(self) -> "Quieting":
        self._report_leftover()
        if not self.quiet:
            return self
        self.log(f"quieting the machine: `{shlex.join(self.quiet)}`")
        # Before the marker and the command, so a stop inside either undoes it.
        self.pending = True
        atexit.register(self.undo)
        try:
            self._mark()
        except OSError as exc:
            self.error = f"{self.marker} could not be written: {exc}"
        else:
            self.error = failure(self.quiet)
        if self.error is not None:
            self.log(f"!! MACHINE NOT QUIETED: {self.error}")
            self.undo()
            return self
        self.quieted = True
        return self

    def undo(self) -> None:
        if not self.pending:
            return
        why = failure(self.unquiet)
        # Cleared only once the command has ended: a stop interrupting it
        # leaves it to the `atexit` hook, which runs it again.
        self.pending = False
        if why is not None:
            self.log(f"!! MACHINE LEFT QUIETED ({why}) — undo it by hand:")
            self.log(f"     {shlex.join(self.unquiet)}")
            return
        try:
            self.marker.unlink(missing_ok=True)
        except OSError as exc:
            self.log(f"!! the machine is no longer quieted, but {self.marker} could not be removed: {exc}")
        self.log(f"quiet undone: `{shlex.join(self.unquiet)}`")

    def __exit__(self, *exc_info: object) -> None:
        self.undo()
