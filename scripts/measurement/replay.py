"""`--render`: a sitting's tables rebuilt from its `raw.json`, measuring nothing."""

from __future__ import annotations

import dataclasses
import os
from pathlib import Path
from typing import Callable, Sequence
from typing import TYPE_CHECKING

from measurement import inputs
from measurement import machine_state
from measurement import staging
from measurement import timing
from measurement.builds import leg_binaries

if TYPE_CHECKING:
    from measurement.config import Config
    from measurement.runspec import RunSpec


def sitting_config(cfg: Config, raw: dict, warn: Callable[[str], None]) -> Config:
    """`cfg` carrying the sitting's apparatus where a renderer prints it: its
    container (`memory`) and its `reps_override`, from `raw.json`'s `config`.

    **Not its paths**, which a render never reads. A sitting recording no
    `config` renders under `cfg` as given, and `warn` says so: today's
    register is then what its tables name."""
    recorded = raw.get("config")
    if recorded is None:
        warn(
            "this sitting recorded no `config`, so it renders under today's register "
            f"(container {cfg.memory}, reps as each figure declares)"
        )
        return cfg
    reps = recorded.get("reps_override", "None")
    return dataclasses.replace(
        cfg,
        memory=recorded.get("memory", cfg.memory),
        reps_override=None if reps == "None" else int(reps),
    )


def figure_container(records: Sequence[dict], figure: str) -> str | None:
    """The container `figure`'s runs stating no limit of their own were given,
    read off each run's recorded argv (`-m`), or `None` where none ran in one.

    A sweep sets `Session.memory` from the figure's declaration; a render sets
    it from what ran, so a declaration that moved since names the container
    the readings were taken in rather than today's. **More than one is
    refused**: choosing which runs a table describes is not a render's to do."""
    seen: list[str] = []
    for record in records:
        if record.get("figure") != figure or (record.get("spec") or {}).get("memory"):
            continue
        argv = record.get("argv") or []
        if "-m" in argv:
            memory = argv[argv.index("-m") + 1]
            if memory not in seen:
                seen.append(memory)
    if len(seen) > 1:
        raise ValueError(
            f"{figure}'s runs were given more than one container ({', '.join(seen)}), "
            "so no one container describes its table"
        )
    return seen[0] if seen else None


class _NoStager:
    """A render's `Stager`: every attribute refused. A past sitting's inputs
    are its recorded sizes and facts, and asking the stager anything --
    staging, generating, profiling -- would answer from today's."""

    def __getattr__(self, name: str) -> object:
        if name.startswith("__"):
            raise AttributeError(name)
        raise AssertionError(f"--render must read no input, but the stager was asked for {name!r}")


class ReplaySession(timing.Session):
    """A `Session` that measures nothing and serves a past sitting's readings.

    `--render` exists because a renderer's *presentation* is code, and code
    changes after the readings are taken. Before it, folding such a change in
    meant hand-editing the table already pasted into `measurements.md` -- and a
    hand-edit has no oracle, so a table could come to disagree with the harness
    that claims to produce it (the sub-stream annotation landed one column left
    of the leg it described, and nothing caught it).

    So: the readings are the sitting's, and everything derived from them is
    recomputed by the same renderer that would run during a sweep.

    **A staged input is replaced by a sparse file of the recorded size**, one
    a renderer can `stat` and not open. A renderer asks a session's input for
    its size and never for its contents -- the size is what a rate is per -- so
    a stand-in of the right length reproduces the byte counts exactly while
    needing no cache, no tmpfs and no disk, and a renderer opening it is refused
    by the kernel rather than handed a run of zeros (`grep` over it finds no
    header, so `first_copy_offset` is served from the sitting). **What a sweep reads off an
    input's contents is the sitting's**: `count_saves`'s pair, the first `COPY`
    header's offset and each per-row figure's `rows` and `columns` are kept in
    `reported` (`Session.save_count`, `Session.first_copy_offset`,
    `Session.profile`) and served from it here, a sitting that recorded none
    being refused as an input it never sized is. **The `Stager` refuses every
    call** (`_NoStager`), so nothing a render asks reaches the input cache or
    tmpfs.

    **Nothing a renderer prints is asked of a binary now**: what a leg's
    `--version` named and a bench's criterion estimates are kept in `reported`
    (`Session.recorded`) and served from it here, a sitting that recorded none
    being refused as an input it never sized is, and `build_before_sweep`
    builds nothing. **One step a render still runs**: `run_nested_decode_micro`
    runs `cargo bench` in today's release image, so a re-render's fold-in takes
    its section from the sitting's own `tables-as-taken.md`, or from a re-take.
    """

    def __init__(self, cfg: Config, raw: dict, sizes_dir: Path, log: Callable[[str], None]) -> None:
        super().__init__(cfg, _NoStager(), log)
        self.readings = raw["readings"]
        self.rss = raw.get("rss", {})
        #: Absent from every sitting taken before a figure counted.
        self.instructions = raw.get("instructions", {})
        self.killed = raw.get("killed", {})
        self.reported = raw.get("reported", {})
        #: Absent from every sitting taken before the report was a file, which
        #: renders as a figure that carries no instrument rather than as one
        #: whose reports went missing.
        self.instrument = raw.get("instrument", {})
        #: Absent from every sitting taken before the harness kept the
        #: probe's windows (`Session.windows`).
        self.windows = raw.get("windows", {})
        #: Absent from every sitting taken before the harness kept what a
        #: probed pass said it chose (`Session.statuses`).
        self.statuses = raw.get("statuses", {})
        self.telemetry = raw.get("telemetry", [])
        self.records = raw.get("runs", [])
        self._sizes = raw.get("input_sizes", {})
        self._sizes_dir = sizes_dir

    def sweep(
        self, figure: str, specs: Sequence[RunSpec], reps: int, check: timing.LegCheck | None = None
    ) -> None:
        """A no-op: every reading this sitting holds is already loaded, and
        its figure's check is called over them all once this returns."""

    def build_before_sweep(self, specs: Sequence[RunSpec]) -> None:
        """A no-op: nothing is run, so nothing is built."""

    def prebuild(self, specs: Sequence[RunSpec]) -> None:
        """A no-op: no leg reads a cache, so none is built."""

    def ran_in(self, figure: str, where: str) -> None:
        """A no-op: which glibc each figure ran under is the sitting's own
        record (`figure_glibc`), and asking a place now would name today's."""

    def purge_delay(self, figure: str, delay: int | None) -> int | None:
        """What the sitting asked (`Session.purge_delay`), or `None` where it
        asked nothing: asking the binary now would name today's."""
        key = f"{figure}/purge-delay/{leg_binaries.purge_delay_caption(delay)}"
        return int(self.reported[key]["purge_delay"]) if key in self.reported else None

    def save_count(self, figure: str, name: str) -> tuple[int, int]:
        """The sitting's pair (`Session.save_count`): tracing a stand-in now
        would count a parse of a sparse file."""
        got = self._recorded(f"{figure}/saves/{name}", f"{figure}'s save count for {name!r}")
        return int(got["saves"]), int(got["cache_size"])

    def first_copy_offset(self, figure: str, name: str) -> int:
        """The sitting's offset (`Session.first_copy_offset`): a stand-in holds
        no header to find."""
        key = f"{figure}/first-copy/{name}"
        return int(self._recorded(key, f"{figure}'s first `COPY` header in {name!r}")["first_copy"])

    def profile(self, figure: str, name: str) -> dict[str, int]:
        """The sitting's rows and columns (`Session.profile`): profiling now
        would read today's input, which need not be the sitting's."""
        got = self._recorded(f"{figure}/profile/{name}", f"{figure}'s row count for {name!r}")
        return {"rows": int(got["rows"]), "columns": int(got["columns"])}

    def recorded(self, key: str, what: str, ask: Callable[[], dict[str, str]]) -> dict[str, str]:
        """The sitting's answer (`Session.recorded`), never `ask`'s: asking now
        would build or run today's binary."""
        return self._recorded(key, what)

    def _recorded(self, key: str, what: str) -> dict[str, str]:
        if key not in self.reported:
            raise KeyError(
                f"this sitting recorded no {what}, so its table cannot be re-rendered: "
                "sittings taken before the harness kept it carry none; re-take the figure "
                "to render it."
            )
        return self.reported[key]

    def take(self, spec: RunSpec, rep: int) -> float:
        raise AssertionError(f"--render must measure nothing, but {spec.label} was run")

    def drop_caches(self) -> None:
        raise AssertionError("--render must measure nothing, but the page cache was dropped")

    def input_path(self, name: str, regime: str) -> Path:
        # The regime decides nothing here -- every renderer asks an input for
        # its size and never for its device -- but it is still resolved, so a
        # renderer naming a regime nothing declares fails under `--render` as
        # it would under a sweep, at a second's cost instead of a sweep's.
        machine_state.regime_spec(regime)
        if name not in self._sizes:
            raise KeyError(
                f"this sitting recorded no size for input {name!r}, so its table cannot be "
                "re-rendered. Sittings taken before --render existed carry no `input_sizes`; "
                "re-take the figure to render it."
            )
        path = self._sizes_dir / inputs.input_file(name)
        if not path.exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            # Mode 000: the descriptor creating it writes, and no later open
            # does. Sparse, so it costs no blocks.
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0)
            try:
                os.ftruncate(fd, self._sizes[name])
            finally:
                os.close(fd)
        return path

    def input_size(self, name: str, regime: str) -> int:
        """The recorded size, whatever the regime: nothing is staged here."""
        return staging.file_size(self.cfg, self.input_path(name, regime), name)

    def generated_size(self, name: str) -> int:
        """The recorded size: nothing is generated here."""
        return self.input_size(name, "warm-parallel")

    def stage(self, figure: str, group: int) -> None:
        """A no-op: nothing is staged to serve a past sitting's readings."""
