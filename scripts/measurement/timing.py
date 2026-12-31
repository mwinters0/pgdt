"""The session: every timed command a sitting runs (`Session.time_run`), the sweeps that interleave
them, and the readings, resident sets, instruction counts and kills it keeps."""

from __future__ import annotations

import contextlib
import dataclasses
import hashlib
import os
import re
import shlex
import shutil
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Callable, Iterator, Sequence
from typing import TYPE_CHECKING

import container_runtime
import memory_limits
import release

from measurement import config
from measurement import contention
from measurement import formatting
from measurement import gating
from measurement import host
from measurement import inputs
from measurement import machine_state
from measurement import parsing
from measurement import shapes
from measurement import staging
from measurement.builds import checkout
from measurement.builds import image
from measurement.builds import leg_binaries
from measurement.figures import register

if TYPE_CHECKING:
    from measurement.config import Config
    from measurement.figures.declaration import Prebuilt
    from measurement.runspec import RunSpec, Shared
    from measurement.staging import Stager

#: A figure's check of what its runs reported: called with the legs read so
#: far, it raises where one did not run what its row names (`Session.sweep`).
LegCheck = Callable[[Sequence["RunSpec"]], None]


def with_allowance(script: str, spec: RunSpec) -> str:
    """`script`, `spec`'s shape, with its `ALLOWANCE_SLOT` replaced by the
    spec's allowance. **Refused where the two disagree**: a shape leaving its
    allowance to a spec stating none would run with the slot as its argument,
    and a spec stating one over a shape with no slot would be keyed by an
    allowance nothing ran under."""
    if (shapes.ALLOWANCE_SLOT in script) != (spec.allowance is not None):
        raise ValueError(
            f"{spec.label or spec.command}: its shape "
            + ("leaves" if shapes.ALLOWANCE_SLOT in script else "leaves no")
            + f" allowance to the sitting, and the spec states {spec.allowance}"
        )
    return script if spec.allowance is None else script.replace(shapes.ALLOWANCE_SLOT, str(spec.allowance))

#: Where `Session.prebuild`'s container sees the directory its cache is
#: written to.
PREBUILT_MOUNT = "/out"

#: The command-shape prefixes whose legs may be OOM-killed without the sitting
#: dying: a kill there is a **censored reading**, recorded and reported, and the
#: figure carrying it is barred from publication.
#:
#: **Why a licence at all.** The flagless family's whole subject is a rule that
#: aims resident *at* the allocation, so a leg sitting against its own ceiling
#: is the arrangement under test rather than a mis-set apparatus. Failing fast
#: on the first one loses every leg behind it — which is what happened: an
#: `--alone` sitting died on its sixth leg and published no account at all, the
#: five it had run thrown away and the mechanism legs, the path step and the
#: whole stated-budget axis never reached.
#:
#: **Why it is per family and never harness-wide.** Everywhere else a kill *is*
#: the apparatus failing, and being loud about it is what caught the one that
#: mattered: `parallel-peak-rss` once measured within a few MiB of its
#: container's limit (`shapes.PARALLEL_MEMORY`), and a licence written across
#: the harness would have swallowed it into a footnote. A shape outside this
#: tuple that is killed still raises, and says so in those words, which the exit
#: code cannot. **So it is granted here, in the session whose verdict on a kill
#: it changes**, never on a figure's declaration: one site keeps widening it a
#: visible change, where a field would let any figure set it.
#:
#: **A censored cell is not a number.** The reading is a lower bound on a peak
#: the process never reached, so it enters neither a fit nor a headroom column;
#: the renderer states the kill instead. What it is *evidence of* is the thing
#: the constant is being chosen against, which is why it is recorded rather than
#: discarded.
#:
#: **The licence is a leg's own ceiling's.** A kill for want of the host's
#: memory (`memory_limits.Events.host_kill`) says nothing of the rule, and ends
#: this family's figure as it ends any other's (`Session._time_run`).
KILL_TOLERANT: tuple[str, ...] = (shapes.RESERVE_FLAGLESS,)


def kill_tolerant(command: str) -> bool:
    """Whether an OOM kill of this command shape at its container's limit is a
    reading rather than an apparatus failure (`KILL_TOLERANT`)."""
    return command.startswith(KILL_TOLERANT)


class Session:
    def __init__(
        self,
        cfg: Config,
        stager: Stager,
        log: Callable[[str], None],
        out_root: Path | None = None,
    ) -> None:
        self.cfg = cfg
        self.stager = stager
        self.log = log
        #: This sitting's output directory, which is where an instrument leg's
        #: reports are kept — beside `raw.json`, because they are that
        #: sitting's readings and not a scratch artifact. `None` falls back to
        #: `runs/`, which is what a test constructing a bare `Session` gets.
        self.out_root = out_root or cfg.out_dir
        self.readings: dict[str, list[float]] = {}
        #: Peak resident set, in KiB, under the same keys as `readings`. A
        #: second dict rather than a second number per reading: only the runs
        #: whose command shape carries the RSS wrapper have one, and a figure
        #: that wants it wants it *instead of* the wall clock, not beside it.
        self.rss: dict[str, list[float]] = {}
        #: User-space instructions retired, under the same keys, for a counted
        #: figure's legs (`Figure.counts_instructions`): `rss`'s shape, kept
        #: beside the wall clock rather than instead of it.
        self.instructions: dict[str, list[int]] = {}
        self.records: list[dict] = []
        #: The stager's step this sitting is at (`Stager.plan`): the figure in
        #: hand, or the group of a split figure being swept.
        self.step = 0
        self.figure_id = ""
        #: The container memory limit in force, which `emit` sets per figure:
        #: a sweep from the figure's declaration (`Figure.memory`), a render
        #: from the sitting's runs (`replay.figure_container`). `None` means
        #: the register's (`Config.memory`).
        self.memory: str | None = None
        #: The key-value lines the last run carried on stdout
        #: (`parsing.REPORTED_RE`), and what its stderr's status lines say; a figure that wants one wants it
        #: *beside* the wall clock rather than instead of it, which is why it
        #: is neither a second reading nor part of the RSS dict.
        self._last_stdout: dict[str, str] = {}
        #: Those lines, kept per reading key, so a figure can compute a rate
        #: from what the binary said it decoded rather than from a file size a
        #: second mechanism would have to agree with.
        self.reported: dict[str, dict[str, str]] = {}
        #: The instrument build's own report, **one dict per rep**, under the
        #: same keys as `rss`. A second dict rather than more entries in
        #: `reported`: that one is keyed per spec and holds facts identical
        #: across reps, of which only the last is kept, and `live_peak_bytes`
        #: and the `mallinfo_*` fields are not that — they are readings, and a
        #: spread of them is the thing an attribution reads.
        self.instrument: dict[str, list[dict[str, str]]] = {}
        #: How many reports this sitting has written, which names the next
        #: file. A plain counter rather than the reading key: a rep discarded
        #: by the contention gate is re-taken, and two runs must not write the
        #: same file.
        self._instrument_reports = 0
        #: The report the last run wrote, or `{}` where the leg declared none.
        self._last_instrument: dict[str, str] = {}
        #: The laps the probe measured, **one list per rep**, under the same
        #: keys as `rss`, for each leg run under `parsing.PROBE_ENV`: `instrument`'s
        #: shape, a rep's laps being readings rather than a fact alike
        #: across reps, and a rep that said none — a serial one — kept as an
        #: empty list, so a rep's laps stay beside its reading.
        self.windows: dict[str, list[list[dict]]] = {}
        #: The laps the last run said (`parsing.parse_windows`).
        self._last_windows: list[dict] = []
        #: What a probed pass said it chose, **one dict per rep**, under the
        #: same keys and for the same legs as `windows`: its ceiling and the
        #: width each shape settled at (`parsing.parse_probe_status`), a
        #: rep's widths being readings, and a rep that said none kept as an
        #: empty dict.
        self.statuses: dict[str, list[dict[str, int]]] = {}
        #: What the last run said it chose (`parsing.parse_probe_status`).
        self._last_status: dict[str, int] = {}
        #: How many of each key's reps the kernel OOM-killed. A censored
        #: reading: it is in neither `readings` nor `rss`, because the peak it
        #: reports is a bound the process never got past rather than the peak
        #: the arrangement holds — see `KILL_TOLERANT`. The key is present with
        #: a count where a kill of the recorded arm happened and absent
        #: everywhere else (another arm's kill is in `records` alone), so a
        #: renderer asks one question rather than comparing rep counts.
        self.killed: dict[str, int] = {}
        #: The caches `prebuild` wrote this sitting, by the input path each
        #: was built over and the build that wrote it. `time_run` mounts only
        #: these, so a cache an earlier sitting's binary left on the device, or
        #: the other build's, is never read.
        self._prebuilt: dict[tuple[Path, str], Path] = {}
        self._dry_reps: dict[str, int] = {}
        self._last_telemetry: dict[str, float] = {}
        self._last_rss: float | None = None
        self._last_instructions: int | None = None
        #: Whether the run just taken was OOM-killed under a family that
        #: tolerates it. Read by `sweep`, which files the rep as censored
        #: instead of as a reading.
        self._last_killed = False
        #: The run just taken's out-of-memory counters: `None` where
        #: `memory.events` was unreadable. Read by `_gate_twin_of_kill`, which
        #: must say whether its twin was killed at its limit or failed some
        #: other way.
        self._last_events: memory_limits.Events | None = None
        self.sampler = contention.Sampler()
        #: Every reading's telemetry, in the order taken, so a sweep can be
        #: audited after the fact even where the gate let a reading through.
        self.telemetry: list[dict] = []
        #: The images each figure's programs ran in — the register's, or the
        #: release image a bench runs in — and the glibc each answered, which
        #: is what a figure's marker names where the stamp does not speak for
        #: it (`marker_glibc`).
        self.places: dict[str, set[str]] = {}
        self.glibcs: dict[str, str] = {}
        #: The arrangements every leg is taken under, and the one in force.
        #: The first is the one `readings` and every table carry.
        self.arms = cfg.arms
        self.arm = self.arms[0]
        #: How many legs taken under several arms at an odd rep count the
        #: sitting has swept, whose parity says which arm the next one's
        #: surplus rep goes first to (`_arm_offset`).
        self._odd_legs = 0
        #: Every arm's readings under the same keys as `readings`, kept only
        #: where there is more than one arm (`raw.json`'s `arms`).
        self.arm_readings: dict[str, dict[str, list[float]]] = {}
        #: The machine's L3 groups, read only where a leg may be pinned.
        self.groups: list[frozenset[int]] = (
            machine_state.l3_groups() if any(a.pinned for a in self.arms) else []
        )
        #: Where the harness was allowed to run when it started, which is
        #: where it goes back to beside an unpinned leg.
        self._harness_home = frozenset(os.sched_getaffinity(0))
        self._harness_at: frozenset[int] | None = None
        #: Each staged binary's modification time and size at its first copy,
        #: which every later copy is held to (`stage_binary`).
        self._staged_from: dict[Path, tuple[int, int]] = {}
        #: Whether every leg's timed command is counted, whatever its figure
        #: declares: `--count-cells`, counting a separated cell's command on
        #: both builds (`cell_count`), never a sitting.
        self.count_every_leg = False

    def container(self) -> str:
        """The container the figure in hand runs a leg stating no limit of its
        own in: what a renderer names, so a re-render names the sitting's
        rather than today's declaration."""
        return self.memory or self.cfg.memory

    # -- placement ------------------------------------------------------------

    def leg_cpus(self, spec: RunSpec) -> frozenset[int] | None:
        """The CPUs this leg is pinned to under the arm in force, or `None`."""
        if not self.arm.pinned:
            return None
        return machine_state.placement(shapes.stated_threads(spec.command), self.groups)

    def place_harness(self, cpus: frozenset[int]) -> None:
        """Move every thread of this process — the sampler's included — and so
        whatever it launches next, onto `cpus`. `sched_setaffinity` moves one
        thread, so each is moved by its own id."""
        if cpus == self._harness_at or self.cfg.dry_run:
            return
        for tid in os.listdir("/proc/self/task"):
            try:
                os.sched_setaffinity(int(tid), cpus)
            except (ProcessLookupError, PermissionError):
                continue
        self._harness_at = cpus

    @contextlib.contextmanager
    def run_copies(self) -> Iterator[Path]:
        """The tmpfs directory one run's binaries are staged in
        (`stage_binary`), named for that run alone and removed with them
        however the run ends; a dry run's is a name."""
        root = self.cfg.warm_dir / staging.STAGED_BIN_DIR
        if self.cfg.dry_run:
            yield root / "run"
            return
        root.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="run-", dir=root) as made:
            yield Path(made)

    def stage_binary(self, src: Path, into: Path) -> Path:
        """A copy of `src` in `into`, one run's tmpfs directory
        (`run_copies`), which a staged leg mounts in its place.

        **Made again for every run**: where a copy's pages land gives it a
        speed of its own, which one copy a sitting puts in every rep and no
        number of reps shows (`measurements.md`, "The apparatus"). On tmpfs
        because a `drop_caches` evicts a binary read off disk, so an unstaged
        cold leg loads it inside the timer, and shmem it does not evict.
        Outside the warm budget, one run's copies against the tmpfs's slack.

        **Refused where `src` is no longer the file the sitting first
        copied**: a build finishing under a sitting would otherwise put two
        programs in one leg's reps."""
        dst = into / src.name
        if self.cfg.dry_run:
            return dst
        stat = src.stat()
        now = (stat.st_mtime_ns, stat.st_size)
        if self._staged_from.setdefault(src, now) != now:
            raise RuntimeError(
                f"{src} was rewritten since this sitting first copied it, so its reps would time "
                "two builds; nothing else builds while a sitting runs"
            )
        shutil.copy2(src, dst)
        return dst

    def ran_in(self, figure: str, where: str) -> None:
        """Record that `figure`'s program runs in `where`, asking that place
        for its glibc the first time — before the run, so a place that is no
        glibc refuses the figure rather than a sitting's last table."""
        self.places.setdefault(figure, set()).add(where)
        if not self.cfg.dry_run and where not in self.glibcs:
            self.glibcs[where] = leg_binaries.glibc_of(self.cfg, where)

    def recorded(self, key: str, what: str, ask: Callable[[], dict[str, str]]) -> dict[str, str]:
        """What `ask` answers -- a leg binary's `--version`, a bench's
        estimates -- asked once a sitting and kept in `reported` under `key`, a
        key no spec takes, so `raw.json` carries it and a render serves the
        sitting's answer rather than building or running anything
        (`ReplaySession.recorded`). `what` names it in a render's refusal."""
        if key not in self.reported:
            self.reported[key] = ask()
        return self.reported[key]

    def purge_delay(self, figure: str, delay: int | None) -> int | None:
        """The purge delay `figure`'s `delay` leg runs under, asked of the
        shipped binary once a sitting (`binary_purge_delay`) and kept in
        `reported` under a key no spec takes, so `raw.json` carries it and a
        render names what the sitting asked rather than asking today's."""
        key = f"{figure}/purge-delay/{leg_binaries.purge_delay_caption(delay)}"
        if key not in self.reported:
            got = leg_binaries.binary_purge_delay(self.cfg, self.cfg.bin_pgdt, delay)
            self.log(f"  {figure}'s {leg_binaries.purge_delay_caption(delay)} leg runs under a {got} ms purge delay")
            self.reported[key] = {"purge_delay": str(got)}
        return int(self.reported[key]["purge_delay"])

    def save_count(self, figure: str, name: str) -> tuple[int, int]:
        """How many times one untimed `parse` of input `name` saved its cache,
        and the final cache's size (`leg_binaries.count_saves`), kept in
        `reported` under a key no spec takes, so `raw.json` carries the pair a
        table publishes and a render serves it rather than tracing a stand-in."""
        key = f"{figure}/saves/{name}"
        if key not in self.reported:
            saves, size = leg_binaries.count_saves(
                self.cfg, self.binary_path("pgdt"), self.input_path(name, "warm"), self.log
            )
            self.reported[key] = {"saves": str(saves), "cache_size": str(size)}
        got = self.reported[key]
        return int(got["saves"]), int(got["cache_size"])

    def first_copy_offset(self, figure: str, name: str) -> int:
        """Where input `name`'s first `COPY` header sits (`staging.first_copy_offset`),
        kept in `reported` as `save_count`'s pair is, for the same reason."""
        key = f"{figure}/first-copy/{name}"
        if key not in self.reported:
            offset = staging.first_copy_offset(self.input_path(name, "warm"))
            self.reported[key] = {"first_copy": str(offset)}
        return int(self.reported[key]["first_copy"])

    def profile(self, figure: str, name: str) -> dict[str, int]:
        """Input `name`'s `rows` and `columns` (`Stager.profile`), the divisor
        under `figure`'s per-row cells, kept in `reported` as `save_count`'s
        pair is: a render divides the sitting's readings by the sitting's rows,
        never by today's profile of an input regenerated since."""
        key = f"{figure}/profile/{name}"
        if key not in self.reported:
            got = self.stager.profile(name)
            self.reported[key] = {"rows": str(got["rows"]), "columns": str(got["columns"])}
        got = self.reported[key]
        return {"rows": int(got["rows"]), "columns": int(got["columns"])}

    # -- one timed run ----------------------------------------------------

    def binary_path(self, which: str, build: str | None = None) -> Path:
        """The binary a `RunSpec.binary` names: the shipped one under `build`,
        the arm in force's unless named — the tree's, or the baseline's in a
        two-build sitting, each aligned where it asks — and every other build
        as itself."""
        if which in gating.SHIPPED_BINARIES:
            if (build or self.arm.build) == machine_state.BASELINE_BUILD:
                return checkout.ensure_baseline_binary(self.cfg, self.log)
            return checkout.ensure_tree_binary(self.cfg, self.log)
        if which == "xzdecode":
            return image.ensure_xz_decode_binary(self.cfg, self.log)
        if which == "gzinflate":
            return image.ensure_gzip_inflate_binary(self.cfg, self.log)
        if which.startswith("gzseek:"):
            return image.ensure_gzseek_binary(self.cfg, which.removeprefix("gzseek:"), self.log)
        if which.startswith("xzseek:"):
            return image.ensure_xzseek_binary(self.cfg, which.removeprefix("xzseek:"), self.log)
        if which.startswith("alloc:"):
            return leg_binaries.ensure_allocator_binary(self.cfg, which.removeprefix("alloc:"), self.log)
        if which.startswith("profile:"):
            return leg_binaries.ensure_profile_binary(self.cfg, which.removeprefix("profile:"), self.log)
        if which == leg_binaries.GZPASS_REACH_BINARY:
            return leg_binaries.ensure_reach_binary(self.cfg, leg_binaries.GZPASS_REACH_LEG, self.log)
        if which == "introspect":
            return leg_binaries.ensure_instrument_binary(self.cfg, self.log)
        raise ValueError(f"unknown binary {which!r}")

    def input_path(self, name: str, regime: str) -> Path:
        """Where this regime's copy of that input lives.

        Resolved through `REGIMES`, which raises on a name it does not carry.
        The branch below has no fallback for the same reason: an unrecognised
        regime must not resolve to a path, because a reading off the wrong
        device is a table nobody can tell from a right one.
        """
        area = machine_state.regime_spec(regime).area
        if area == "cold":
            return self.stager.cold_path(name)
        if area == "nvme":
            return self.stager.nvme_path(name)
        if area == "hdd":
            return self.stager.hdd_path(name)
        if area == "warm":
            return self.stager.warm_path(name, self.step)
        raise ValueError(f"regime {regime!r} names an unknown staging area {area!r}")

    def input_size(self, name: str, regime: str) -> int:
        """That input's size, which is what a rate is per.

        A warm input is sized off the SSD copy it is staged from -- the same
        bytes -- so a renderer asking after a split figure's sweeps does not
        stage back an input eviction has taken off tmpfs."""
        if machine_state.regime_spec(regime).area == "warm":
            return staging.file_size(self.cfg, self.cfg.cache_dir / inputs.input_file(name), name)
        return staging.file_size(self.cfg, self.input_path(name, regime), name)

    def generated_size(self, name: str) -> int:
        """That input's size, generating it first where its stamp is stale:
        what a figure asserts of a file before the sweep that would stage it,
        a split figure's later group's input included, or the plaintext it
        derives from."""
        return staging.file_size(self.cfg, self.stager.ensure_generated(name), name)

    def stage(self, figure: str, group: int) -> None:
        """Move to that figure's group's step and stage the group, evicting
        what no later step wants first."""
        self.step = self.stager.step_of(figure, group)
        fig = register.EVERY_BY_ID.get(figure)
        groups = fig.staging_groups if fig else ()
        for name in groups[group] if group < len(groups) else ():
            self.stager.warm_path(name, self.step)

    def drop_caches(self) -> None:
        argv = [*self.cfg.elevation, "drop-caches"]
        if self.cfg.dry_run:
            self.log("  [dry-run] " + shlex.join(argv))
            return
        host.run(argv)

    def _read_instrument(self, spec: RunSpec, path: Path) -> dict[str, str]:
        """The instrument build's report, off the file it wrote.

        **A missing or empty file is an error, not an empty report.** The leg
        declared `instrument`, so the report is part of what this rep was
        taken for, and there are exactly three ways it can be absent from a run
        that did not die: the binary was built without the feature, the leg was
        pointed at the default binary, or the write failed and said so on
        stderr. All three are apparatus faults, all three used to read as `{}`,
        and an empty column an hour later is what that looks like.

        A leg the kernel killed never reaches this — the report is written at
        exit, so its absence there is the kill (`KILL_TOLERANT`)."""
        text = path.read_text() if path.exists() else ""
        report = parsing.parse_reported(text)
        if not report:
            raise RuntimeError(
                f"{spec.label}: this leg declares the instrument, and no report reached "
                f"{path}. Either the binary was built without `--features introspect`, "
                f"or the leg is pointed at the default binary, or the write failed — "
                f"`pgdt --version` names the instrument when it is there, and a failed "
                f"write says so on stderr."
            )
        return report

    def instrument_report_path(self, spec: RunSpec) -> Path:
        """Where this run's instrument report will land, on the host.

        One file per rep, numbered in the order the sitting took them, under
        the sitting's own output directory. The name carries the reading key so
        a report can be read back by eye without `raw.json`, and the number is
        what keeps a re-take from overwriting the rep it replaced."""
        self._instrument_reports += 1
        slug = re.sub(r"[^A-Za-z0-9]+", "-", spec.key(self.figure_id)).strip("-")
        return (
            self.out_root
            / parsing.INSTRUMENT_DIR
            / f"{self._instrument_reports:04d}-{slug}.txt"
        )

    def build_before_sweep(self, specs: Sequence[RunSpec]) -> None:
        """Build every leg binary `specs` run that this process builds, before
        the first reading rather than lazily at the rep that first wants one: a
        `cargo` build across this machine's cores moves the very number the
        next rep takes (`run_allocator`). The instruments a shape runs under are
        ensured at the leg (`time_run`)."""
        for which in dict.fromkeys(s.binary for s in specs):
            if which not in ("none", *gating.SHIPPED_BINARIES):
                self.binary_path(which)

    def prebuild(self, specs: Sequence[RunSpec]) -> None:
        """Build the cache the figure in hand declares its legs read
        (`Figure.prebuilt`) for each such leg among `specs`, once for each
        input and regime, in a container of its own and outside any timer.

        **Removed and built again every sitting**, beside the input on the
        device the regime reads, because a cache is its build's: one an earlier
        binary wrote is refused or, worse, read. So a two-build sitting builds
        one for each build, the baseline's beside the tree's under a name of
        its own. The container is the figure's,
        the builder discovering its statistics allowance from it (D85), so the
        cache is the one the figure's in-container builder writes."""
        prebuilt = self._prebuilt_reads()
        if prebuilt is None:
            return
        builds = dict.fromkeys(a.build for a in self.arms)
        for spec, build in ((spec, build) for spec in specs for build in builds):
            if not spec.command.startswith(prebuilt.reads):
                continue
            if build != machine_state.TREE_BUILD and spec.binary not in gating.SHIPPED_BINARIES:
                continue
            dump = self.input_path(spec.input, spec.regime)
            if (dump, build) in self._prebuilt:
                continue
            suffix = ".pgdt" if build == machine_state.TREE_BUILD else f".{build}.pgdt"
            cache = dump.with_name(dump.name + suffix)
            memory = self.container()
            argv = [
                *self.cfg.run_argv(), "--rm",
                "-m", memory, "--memory-swap", memory,
                "-v", f"{self.binary_path(spec.binary, build)}:/pgdt:ro",
                "-v", f"{dump}:/dump.sql:ro",
                "-v", f"{cache.parent}:{PREBUILT_MOUNT}",
                self.cfg.image, "bash", "-c", prebuilt.builder.format(cache=f"{PREBUILT_MOUNT}/{cache.name}"),
            ]
            if self.cfg.dry_run:
                self.log("  [dry-run] " + " ".join(shlex.quote(a) for a in argv))
            else:
                cache.unlink(missing_ok=True)
                self.log(f"  building {cache}, untimed")
                proc = subprocess.run(argv, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                if proc.returncode != 0 or not cache.exists():
                    raise RuntimeError(
                        f"the untimed builder of {cache} exited {proc.returncode}"
                        f"\n{proc.stderr[-2000:]}"
                    )
            self._prebuilt[(dump, build)] = cache

    def _prebuilt_reads(self) -> Prebuilt | None:
        """The cache the figure in hand declares its legs read, if any."""
        fig = register.EVERY_BY_ID.get(self.figure_id)
        return fig.prebuilt if fig else None

    def _gate_twin_of_kill(self, spec: RunSpec) -> str:
        """The gate's reading of a kill outside `KILL_TOLERANT`: the same leg
        run once now on `GATE_BINARY`, and what it did, as a sentence for the
        error the kill raises.

        **Once, and only on a kill.** Everywhere outside the four figures that
        sweep a gate twin, the gate's reading is whether the leg was killed,
        and a leg that was not needs no second reading to say so; reading every
        figure twice — or `parallel-scan-throughput` alone, which shares
        `PARALLEL_MEMORY` but reads no resident set — would lengthen the sweep
        to learn nothing a pass did not already say. One run because the
        figure is ending (`emit` goes on to the next): the twin classifies the
        failure, which is all a kill there is evidence of."""
        twin = gating.gate_twin(spec)
        head = f"\n\nIts gate twin, `{twin.label}`, run once now on the `{gating.GATE_LEG}` build,"
        # Cleared first, so a twin that fails before its container starts —
        # its build, say — is not read as killed off the shipped leg's count.
        self._last_events = None
        try:
            self.time_run(twin)
        except Exception as err:  # the kill being raised is the error that matters
            events = self._last_events
            if events is not None and events.oom_kill and not events.host_kill:
                return (
                    f"{head} was OOM-killed too: a kill on both legs is not the allocator's, "
                    "and is filed against the reserve (`KD34`) or as a deficiency of its own."
                )
            return f"{head} failed another way, so the kill is not classified: {str(err).splitlines()[0] if str(err) else type(err).__name__}"
        rss = f" at {formatting.fmt_mib(self._last_rss)}" if self._last_rss is not None else ""
        return (
            f"{head} survived{rss}: a kill on the shipped build alone is the allocator's, "
            "attributed on the instrument build before a remedy is chosen; it reopens D13 "
            "(`docs/design/decisions.md`) only where that entry's Reopens line says."
        )

    def time_run(self, spec: RunSpec) -> float:
        """One run of `spec`, its binaries staged where the arm stages them,
        outside the timer, and their copies removed after it."""
        with self.run_copies() if self.arm.staged else contextlib.nullcontext() as copies:
            return self._time_run(spec, copies)

    def _time_run(self, spec: RunSpec, copies: Path | None) -> float:
        """`time_run`'s run, its binaries copied into `copies`, or mounted
        where cargo left them where there is none."""
        self._last_killed = False
        self._last_instrument = {}
        self._last_windows = []
        self._last_status = {}
        probed = spec.env == parsing.PROBE_ENV
        dump = self.input_path(spec.input, spec.regime)
        script = with_allowance(shapes._script(spec.command), spec)
        counted = self.counted(spec)
        if counted:
            script = parsing.counted_script(script)
        bins: list[tuple[Path, str]] = []
        if spec.binary != "none":
            bins = [(self.binary_path(spec.binary), "/pgdt")]
        # The instrument beside the program where the shape runs under it,
        # staged with it where the arm stages, so neither loads inside the timer.
        if parsing.PEAK_RSS in script.split():
            bins.append((image.ensure_peak_rss_binary(self.cfg, self.log), parsing.PEAK_RSS))
        if counted:
            bins.append((image.ensure_count_instructions_binary(self.cfg, self.log), parsing.COUNT_INSTRUCTIONS))
        mounts = [
            f"{path if copies is None else self.stage_binary(path, copies)}:{at}:ro"
            for path, at in bins
        ]
        mounts.append(f"{dump}:/dump.sql:ro")
        prebuilt = self._prebuilt_reads()
        if prebuilt is not None and spec.command.startswith(prebuilt.reads):
            # Where `--source` looks for it, and only one this sitting built
            # with the build in force.
            if (dump, self.arm.build) not in self._prebuilt:
                raise RuntimeError(
                    f"{spec.label} reads a cache `Session.prebuild` did not build this sitting "
                    f"with the {self.arm.build}'s build"
                )
            mounts.append(f"{self._prebuilt[(dump, self.arm.build)]}:/dump.sql.pgdt:ro")
        # A staged leg reads its binaries once before the timer, inside the
        # container and off the path it will run them from.
        preread = (
            f"cat {' '.join(at for _, at in bins)} >/dev/null; "
            if copies is not None and bins
            else ""
        )
        cpus = self.leg_cpus(spec)
        if spec.command in shapes.CACHE_OUT_SHAPES:
            mounts.append(f"{self.cfg.warm_dir}:{shapes.CACHE_OUT_MOUNT}")
        # The instrument writes to a file rather than to a stream, so the leg
        # needs somewhere to put it and a variable saying where. Both go on
        # the container's argv, never the command shape: the shape a figure
        # records is the shape that ran (`RunSpec.instrument`).
        report_path = None
        env_argv: list[str] = []
        if spec.instrument:
            report_path = self.instrument_report_path(spec)
            if not self.cfg.dry_run:
                report_path.parent.mkdir(parents=True, exist_ok=True)
            mounts.append(f"{report_path.parent}:{parsing.INSTRUMENT_MOUNT}")
            env_argv = [
                "-e",
                f"{parsing.INSTRUMENT_OUT_VAR}={parsing.INSTRUMENT_MOUNT}/{report_path.name}",
            ]
        # The spec's own limit first: a flagless leg's container limit is the
        # axis it is read across, so it overrides the figure's one container.
        # Only one its figure declares, which preflight held to the ceiling.
        if spec.memory is not None:
            figure = register.EVERY_BY_ID.get(self.figure_id)
            if figure is None or spec.memory not in figure.leg_memory:
                raise RuntimeError(
                    f"{spec.label} states a container of {spec.memory} that "
                    f"{self.figure_id or 'no figure'}'s `leg_memory` does not declare, "
                    "so no preflight held it to `contained.MAX_FRACTION`"
                )
        memory = spec.memory or self.container()
        argv = [
            *self.cfg.run_argv(),
            "--rm",
            "-m",
            memory,
            "--memory-swap",
            memory,
        ]
        if cpus is not None:
            # `preflight.cpuset_preflight` refuses this before a sweep's first
            # reading; a sitting taken without it is refused here, at the leg.
            refusal = container_runtime.cpuset_refusal(self.cfg.container_argv())
            if refusal is not None:
                raise RuntimeError(f"{spec.label} is pinned by `--cpuset-cpus`; {refusal}")
            argv += ["--cpuset-cpus", release.cpu_list(cpus)]
        if counted:
            argv += [a for cap in parsing.COUNT_INSTRUCTIONS_CAPS for a in ("--cap-add", cap)]
        for m in mounts:
            argv += ["-v", m]
        argv += env_argv
        # The leg's own variable, outside the shape for the instrument's
        # reason: the shape recorded is the shape that ran, under it.
        if spec.env is not None:
            argv += ["-e", spec.env]
        # The command shape, then the harness's own question about how it
        # ended. `OOM_ORACLE` is appended here rather than written into
        # `_script` so that what a figure records as its shape is exactly what
        # was measured, and so the oracle covers every shape by construction
        # rather than by thirty branches remembering to carry it.
        # The report's format and a staged leg's untimed read go in front of
        # it on the same terms: outside the shape, so neither is recorded as
        # part of what was measured.
        argv += [
            self.cfg.image, "bash", "-c", parsing.TIME_FORMAT + preread + script + parsing.OOM_ORACLE
        ]
        # The harness beside a pinned leg goes to the other die, and back
        # beside an unpinned one, before anything it launches for this run.
        if self.groups:
            self.place_harness(machine_state.harness_cpus(self.groups) if cpus else self._harness_home)

        # Whether the cache is dropped is the regime's own declaration, not a
        # prefix on its name: the name and the staging area are two facts, and
        # a regime that read the second off the first would drop caches for
        # anything called `cold-*` however it was staged.
        if machine_state.regime_spec(spec.regime).drops_caches:
            self.drop_caches()
        if self.cfg.dry_run:
            self.log("  [dry-run] " + " ".join(shlex.quote(a) for a in argv))
            # A deterministic pseudo-reading, so a dry run exercises the median,
            # the spread and every table this figure formats. Never a figure:
            # `--dry-run` marks its output unpublishable like any other
            # apparatus override.
            key = spec.key("dry")
            rep = self._dry_reps.get(key, 0)
            self._dry_reps[key] = rep + 1
            digest = hashlib.sha256(f"{key}/{rep}".encode()).digest()
            self._last_rss = 6000 + digest[1] / 255 * 500 if "rss" in spec.command else None
            self._last_instructions = 3_000_000_000 + digest[3] * 1_000_000 if counted else None
            # The figure's stand-in report, for the same reason the reading is
            # plausible: a dry run must exercise every division a table performs
            # rather than stopping at the first missing key.
            fig = register.EVERY_BY_ID.get(self.figure_id)
            stand_in = fig.stand_in(spec, digest) if fig and fig.stand_in else None
            self._last_stdout = dict(stand_in.reported) if stand_in else {}
            self._last_windows = [dict(w) for w in stand_in.windows] if stand_in else []
            self._last_status = dict(stand_in.status) if stand_in else {}
            if spec.instrument:
                # A stand-in report, so a dry run reaches whatever an
                # attribution computes from these rather than stopping at the
                # first missing key. Varied by rep, because they are per-rep
                # readings and a renderer that collapsed a spread would look
                # correct against a constant.
                self._last_instrument = {
                    "instrument": "counting-allocator",
                    "live_scope": "rust-global-alloc",
                    "live_bytes": str(64 << 10),
                    "live_peak_bytes": str(200 * config.MIB + digest[2] * config.MIB // 255),
                    "mimalloc_scope": "rust-heap",
                    "mimalloc_committed_bytes": str(96 * config.MIB),
                    "mimalloc_committed_peak_bytes": str(320 * config.MIB),
                    "mimalloc_reserved_bytes": str(1024 * config.MIB),
                    "mimalloc_reserved_peak_bytes": str(1024 * config.MIB),
                    "glibc_scope": "c-malloc",
                    "mallinfo_arena": str(130 * config.MIB),
                    "mallinfo_hblkhd": "0",
                    "mallinfo_uordblks": str(66 * config.MIB),
                    "mallinfo_fordblks": str(64 * config.MIB),
                    "malloc_heaps": "6",
                    "malloc_system_current": str(130 * config.MIB),
                    "malloc_system_max": str(350 * config.MIB),
                    **(stand_in.instrument if stand_in else {}),
                }
            return 0.4 + digest[0] / 255 * 5.0
        # The counters bracket the run as tightly as possible: two procfile
        # reads, outside the timer, either side of the subprocess. Their
        # difference is what the machine did *during this rep* -- which is the
        # only window that means anything for a reading half a second long.
        started = time.time()
        before, mono_start = contention.Counters.read(), time.monotonic()
        proc = subprocess.run(argv, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        mono_end, after = time.monotonic(), contention.Counters.read()
        # The container's count, a builder's kill included: the oracle reads
        # the whole cgroup. Every other reading is the timed run's alone.
        events = memory_limits.parse_events(proc.stderr)
        self._last_events = events
        oom = None if events is None else events.oom_kill
        # Ahead of the licence, the gate's twin and the exit status: the host
        # ran out, so nothing here is a reading of the leg, killed or not.
        if events is not None and events.host_kill:
            raise RuntimeError(
                f"{spec.label} exited {proc.returncode} — the apparatus failing, not a reading: "
                f"{memory_limits.kills(events, memory, 'its container')}"
                f"\n{proc.stdout[-2000:]}\n{proc.stderr[-2000:]}"
            )
        timed = parsing.timed_stderr(script, proc.stderr)
        if proc.returncode != 0:
            # What killed it, said in those words: an exit status of 137 is a
            # `SIGKILL`, and only the oracle says whether the reaper sent it.
            if oom is None:
                why = (
                    " — and the container's `memory.events` was unreadable, so whether the "
                    "kernel killed it cannot be told from here"
                )
            elif oom > 0:
                why = f" — OOM-killed ({oom} process(es), by the container's own `memory.events`)"
            else:
                why = " — not an OOM kill: the container's `memory.events` counted none"
            if oom and kill_tolerant(spec.command):
                # A censored reading. Recorded with everything that could still
                # be read off it, so `raw.json` carries the kill and `--render`
                # reproduces the cell; the sitting goes on to the next leg.
                self._last_killed = True
                self._last_rss = None
                self._last_instructions = None
                self._last_stdout = parsing.parse_resolution(timed)
                # The instrument reports at exit and this process never got
                # there, so its absence is the kill rather than an apparatus
                # fault — the one legitimate absence `RunSpec.instrument`
                # exempts.
                self._last_instrument = {}
                # What the run still said about itself, under names that cannot
                # be read as readings. Both are **lower bounds**: the wrapper
                # reports the peak the process had reached when the kernel
                # reaped it, and the timer the seconds it had run for. Kept
                # because they are evidence of the very thing the constant is
                # being chosen against; named apart because a fit or a headroom
                # column that picked them up would describe a run that stopped.
                def _bound(read: Callable[[str], float]) -> float | None:
                    try:
                        return read(timed)
                    except ValueError:
                        return None

                self.records.append(
                    {
                        "figure": self.figure_id,
                        "spec": dataclasses.asdict(spec),
                        "seconds": None,
                        "maxrss_kib": None,
                        "killed": True,
                        "maxrss_bound_kib": _bound(parsing.parse_maxrss_kib),
                        "seconds_to_kill": _bound(parsing.parse_bash_time),
                        # What a probed pass said before it was killed.
                        "windows": parsing.parse_windows(timed) if probed else None,
                        "probe_status": parsing.parse_probe_status(timed) if probed else None,
                        "oom_kill": oom,
                        "exit": proc.returncode,
                        **self._arm_record(cpus),
                        "wall_including_container": round(time.time() - started, 3),
                        "telemetry": {},
                        "reported": self._last_stdout,
                        "argv": argv,
                    }
                )
                return 0.0
            # A kill is a gate reading wherever it lands, so the shipped
            # build's is read on `GATE_BINARY` before its figure fails on it.
            # The twin is the tree's `system` build, so only the tree's leg
            # has one: a baseline leg's kill is raised as it is.
            twin = (
                self._gate_twin_of_kill(spec)
                if oom
                and spec.binary in gating.SHIPPED_BINARIES
                and self.arm.build == machine_state.TREE_BUILD
                else ""
            )
            raise RuntimeError(
                f"{spec.label} exited {proc.returncode}{why}{twin}"
                f"\n{proc.stdout[-2000:]}\n{proc.stderr[-2000:]}"
            )
        seconds = parsing.parse_bash_time(timed)
        self._last_rss = parsing.parse_maxrss_kib(timed) if "rss" in spec.command else None
        self._last_instructions = parsing.parse_instructions(timed) if counted else None
        # What the run said about itself on its own streams: the decode
        # example's counts on stdout, and, for a scan, the arrangement its
        # `scan started` line and the CLI's name and the readers its leader
        # ran short of it (`scan arrangement`). One dict, all of it identical
        # across reps.
        # The introspection build's report is **not** here — it is per-rep, and
        # it arrives in a file of its own (`_read_instrument`).
        self._last_stdout = {
            **parsing.parse_reported(proc.stdout),
            **parsing.parse_resolution(timed),
            **parsing.parse_cli_resolution(timed),
            **parsing.parse_arrangement(timed),
            **parsing.parse_first_pass(timed),
            **parsing.parse_backfill(timed),
            **parsing.parse_query_notes(timed),
            **(parsing.parse_bench_report(timed) if spec.binary.startswith("xzseek:") else {}),
        }
        if report_path is not None:
            self._last_instrument = self._read_instrument(spec, report_path)
        self._last_windows = parsing.parse_windows(timed)
        self._last_status = parsing.parse_probe_status(timed)
        telemetry = contention.counter_delta(before, after)
        telemetry.update(self.sampler.window(mono_start, mono_end))
        self.records.append(
            {
                # The figure this reading was taken for. Recorded rather than
                # re-derived, because `--render` splits the records per figure
                # to rebuild each apparatus line, and a spec that two figures
                # share would otherwise be attributed by guess.
                "figure": self.figure_id,
                "spec": dataclasses.asdict(spec),
                "seconds": seconds,
                "maxrss_kib": self._last_rss,
                # `None` on a leg its figure does not count.
                "instructions_u": self._last_instructions,
                # A probed leg's laps and the widths it settled at, under
                # either arm, as its count is (`windows`, `statuses` keep the
                # first arm's alone, for its tables); `None` on a leg not run
                # under `parsing.PROBE_ENV`.
                "windows": self._last_windows if probed else None,
                "probe_status": self._last_status if probed else None,
                # Zero where the container answered and nothing was killed;
                # `None` where `memory.events` could not be read, which is a
                # different answer and stays one (`parsing.OOM_ORACLE`).
                "oom_kill": oom,
                # The CPU the timed command spent, beside its wall clock.
                "cpu_seconds": parsing.parse_bash_cpu(timed),
                **self._arm_record(cpus),
                "wall_including_container": round(time.time() - started, 3),
                "telemetry": telemetry,
                "reported": self._last_stdout,
                # The instrument's own readings, per rep, and the file they
                # came out of — kept in the record as well as in `instrument`
                # so `--render` can rebuild a per-rep column and a reader can
                # find the `malloc_info` XML the summary does not carry.
                "instrument": self._last_instrument,
                "instrument_report": (
                    str(report_path.relative_to(self.out_root)) if report_path else None
                ),
                "argv": argv,
            }
        )
        self.telemetry.append({"key": spec.key(self.figure_id), **telemetry})
        self._last_telemetry = telemetry
        return seconds

    def _arm_record(self, cpus: frozenset[int] | None) -> dict:
        """What a run's record says about the arrangement it was taken under.

        `secondary_arm` marks a reading no table renders, so a reader of
        `runs` — `censored_bounds` — takes only the first arm's."""
        return {
            "arm": self.arm.name,
            "secondary_arm": self.arm != self.arms[0],
            "cpuset": release.cpu_list(cpus) if cpus is not None else None,
        }

    # -- sweeps -----------------------------------------------------------

    def sweep(
        self, figure: str, specs: Sequence[RunSpec], reps: int, check: LegCheck | None = None
    ) -> None:
        """`_sweep_one` over `specs` -- or, for a figure split into
        `warm_groups`, over each group's specs in turn, that group staged
        first, so a group's inputs are measured only beside each other.

        **`check` is read once each group's first rep is in**, over that
        group's legs and the earlier groups', and a refusal stops the sweep
        there rather than at the last rep, which reads the same fault. A figure
        checking what its runs reported passes its check here and calls it
        again over every leg after the sweep, which a render, sweeping
        nothing, does too; a check of the reps themselves, their count say, is
        that second call's alone. It reads what a table does, the first arm's
        reports (`test_timing.AFigureIsRefusedAtItsFirstRep`)."""
        fig = register.EVERY_BY_ID.get(figure)
        groups = fig.staging_groups if fig else ()
        if len(groups) < 2:
            if named := [s.label or s.command for s in specs if s.sweep is not None]:
                raise ValueError(f"{figure} is one sweep, and {named} name a warm group")
            self._sweep_one(figure, specs, reps, check)
            return
        earlier: list[RunSpec] = []
        for gi, part in staging.split_specs(figure, specs, groups):
            self.stage(figure, gi)
            self._sweep_one(figure, part, reps, check, earlier)
            earlier += part

    def _takes(self, spec: RunSpec, arm: machine_state.Arm) -> bool:
        """Whether `spec` is taken under `arm`: a floor or another build is
        one program under either build, so the baseline does not take it
        again (`Arm`), and a command it refuses to run is the tree's alone
        (`Config.tree_alone`)."""
        return arm.build == machine_state.TREE_BUILD or (
            spec.binary in gating.SHIPPED_BINARIES and spec.command not in self.cfg.tree_alone
        )

    def _arm_order(self, turn: int) -> tuple[machine_state.Arm, ...]:
        """The arms in the order a leg takes them at `turn`: the recorded one
        first at an even turn, last at an odd one."""
        return self.arms if turn % 2 == 0 else tuple(reversed(self.arms))

    def _arm_offset(self, spec: RunSpec, reps: int) -> int:
        """Where a leg's turns start, so **neither arm goes first more than
        once more over a sitting**. A leg's arm going first alternates rep by rep, which
        at an odd rep count leaves one arm first once more; each such leg
        taken under several arms hands that rep to the other arm than the
        sitting's last one did, so the surplus alternates leg by leg."""
        if sum(self._takes(spec, a) for a in self.arms) < 2 or reps % 2 == 0:
            return 0
        offset = self._odd_legs % 2
        self._odd_legs += 1
        return offset

    def _sweep_one(
        self,
        figure: str,
        specs: Sequence[RunSpec],
        reps: int,
        check: LegCheck | None = None,
        earlier: Sequence[RunSpec] = (),
    ) -> None:
        """One interleaved sweep: every rep runs every spec in turn, and the
        second half of the reps runs them in the opposite order; each spec
        under every arm in turn, which goes first alternating rep by rep
        (`_arm_offset`).

        All three matter. Interleaving keeps a session's slow upward drift
        off whichever file went first; reversing keeps the pair's own warming
        off whichever binary went first; alternating keeps it off whichever
        arm went first.

        `check` is called once the first rep is in under every arm, with
        `earlier`, the legs swept before these, and `specs`."""
        keys = [s.key(figure) for s in specs]
        for k in keys:
            self.readings.setdefault(k, [])
        # Where the figure's programs run, and so which glibc it names. A `dd`
        # floor is a reading of `dd` rather than of the program, so it names
        # nothing.
        for spec in specs:
            if spec.binary != "none":
                self.ran_in(figure, self.cfg.image)
        offsets = {id(spec): self._arm_offset(spec, reps) for spec in specs}
        for rep in range(reps):
            order = list(specs) if rep < (reps + 1) // 2 else list(reversed(specs))
            for spec, arm in ((spec, arm) for spec in order for arm in self._arm_order(rep + offsets[id(spec)])):
                if not self._takes(spec, arm):
                    continue
                self.arm = arm
                seconds = self.take(spec, rep)
                if len(self.arms) > 1 and not self._last_killed:
                    self.arm_readings.setdefault(arm.name, {}).setdefault(
                        spec.key(figure), []
                    ).append(seconds)
                if arm != self.arms[0]:
                    # A second arm's reading is `arm_readings`' alone: every
                    # table renders the first arm.
                    continue
                if self._last_killed:
                    # Censored: recorded as a kill, never as a number. The RSS
                    # key is opened here so a leg whose every rep was killed
                    # still resolves — an absent key means "this shape carries
                    # no RSS wrapper", which is a different fact.
                    key = spec.key(figure)
                    self.killed[key] = self.killed.get(key, 0) + 1
                    if "rss" in spec.command:
                        self.rss.setdefault(key, [])
                    if self.counted(spec):
                        self.instructions.setdefault(key, [])
                    if spec.instrument:
                        # Opened for the reason the RSS key is: an absent key
                        # means "this leg carries no instrument", which is a
                        # different fact from "every rep of it was killed".
                        self.instrument.setdefault(key, [])
                    if self._last_stdout:
                        self.reported[key] = self._last_stdout
                    continue
                self.readings[spec.key(figure)].append(seconds)
                # Only the accepted reading's RSS is kept: a rep the gate
                # discarded is discarded whole, never half-kept because the
                # quantity it carries is one the machine's load cannot move.
                if self._last_rss is not None:
                    self.rss.setdefault(spec.key(figure), []).append(self._last_rss)
                if self._last_instructions is not None:
                    self.instructions.setdefault(spec.key(figure), []).append(
                        self._last_instructions
                    )
                # What the leg printed about itself (`reported`) is a property
                # of the *input and the flags*, identical across reps, so the
                # last one stands for all of them rather than accumulating a
                # list of one repeated answer.
                if self._last_stdout:
                    self.reported[spec.key(figure)] = self._last_stdout
                # The introspection build's numbers are the other shape: a
                # reading per rep, kept as a list beside `rss` for the same
                # reason that one is a list. Collapsing them into `reported`
                # would publish one rep's high-water as the leg's.
                if self._last_instrument:
                    self.instrument.setdefault(spec.key(figure), []).append(
                        self._last_instrument
                    )
                if spec.env == parsing.PROBE_ENV:
                    self.windows.setdefault(spec.key(figure), []).append(self._last_windows)
                    self.statuses.setdefault(spec.key(figure), []).append(self._last_status)
            if rep == 0 and check is not None:
                self.arm = self.arms[0]
                try:
                    check([*earlier, *specs])
                except Exception:
                    self.log(f"  {figure}: refused by its check after rep1 of {reps}, its sweep stopped there")
                    raise
        # Back to the recorded arm, so whatever a runner asks after its sweep
        # — a save count, a leg's `--version` — asks the tree's build.
        self.arm = self.arms[0]

    def take(self, spec: RunSpec, rep: int) -> float:
        """One reading, retaken while the machine says it was contended.

        A contended reading is **discarded, not corrected** -- see the
        telemetry section's "witness, not divisor". Retaking is the same
        remedy `drop_caches` applies to a dirty page cache, and it is bounded:
        a machine that cannot produce a quiet reading in `GATE_RETRIES`
        attempts is not a machine this figure can be taken on, and saying so
        beats emitting a number nobody can defend.

        Limits are per regime, because a cold reading stalls on I/O by
        construction and a warm one does not -- see `CONTENTION_LIMITS`.
        """
        for attempt in range(1, machine_state.GATE_RETRIES + 1):
            seconds = self.time_run(spec)
            label = spec.label if len(self.arms) == 1 else f"{spec.label} [{self.arm.name}]"
            if self._last_killed:
                # A killed run is not a timing reading at all, so the
                # contention gate has nothing to judge and retaking it would
                # spend `GATE_RETRIES` runs reproducing the kill.
                self.log(f"  rep{rep + 1} {label}: **OOM-killed** — recorded, censored")
                return seconds
            verdict = machine_state.contention_verdict(self._last_telemetry, spec.regime)
            if verdict is None:
                self.log(f"  rep{rep + 1} {label}: {seconds:.6f} s")
                return seconds
            self.log(
                f"  rep{rep + 1} {label}: {seconds:.6f} s — DISCARDED, "
                f"machine contended ({verdict}); attempt {attempt}/{machine_state.GATE_RETRIES}"
            )
        raise RuntimeError(
            f"{spec.label}: {machine_state.GATE_RETRIES} consecutive readings were taken under contention "
            f"({machine_state.contention_verdict(self._last_telemetry, spec.regime)}) — "
            "the machine is too busy to measure on"
        )

    def get(self, figure: str, spec: RunSpec) -> list[float]:
        return self.readings[spec.key(figure)]

    def counted(self, spec: RunSpec) -> bool:
        """Whether this run's timed command goes under the instruction counter:
        every leg running a `pgdt` of a figure declaring
        `Figure.counts_instructions`, or of any figure where the session
        counts every leg (`count_every_leg`), and no co-measured floor."""
        fig = register.EVERY_BY_ID.get(self.figure_id)
        counts = self.count_every_leg or bool(fig and fig.counts_instructions)
        return counts and spec.binary != "none"

    def get_instructions(self, figure: str, spec: RunSpec) -> list[int] | None:
        """The user-space instructions of one spec's accepted reps, or `None`
        where the sitting took none: a counted leg of a sitting from before
        the figure counted, which renders as uncounted rather than failing."""
        return self.instructions.get(spec.key(figure))

    def get_rss(self, figure: str, spec: RunSpec) -> list[float]:
        """The peak resident sets, in KiB, of one spec's accepted reps.

        A leg every rep of which was OOM-killed answers `[]`, not a KeyError:
        the key exists because the shape carries the wrapper, and it is empty
        because every reading it took was censored (`kills`)."""
        return self.rss[spec.key(figure)]

    def instrument_reports(self, figure: str, spec: RunSpec) -> list[dict[str, str]]:
        """This spec's instrument reports, one per surviving rep.

        `[]` for a leg every rep of which was OOM-killed, and a `KeyError` for
        a leg that never declared the instrument — the same split `get_rss`
        makes, and for the same reason: a renderer must be able to tell "this
        shape carries no instrument" from "every reading it took was
        censored"."""
        return self.instrument[spec.key(figure)]

    def kills(self, figure: str, spec: RunSpec) -> int:
        """How many of this spec's reps the kernel OOM-killed.

        Zero for every spec outside `KILL_TOLERANT`, which cannot reach this
        state — a kill there raises and the figure is lost, which is the whole
        of what the licence is narrow for."""
        return self.killed.get(spec.key(figure), 0)

    def figure_kills(self, figure: str) -> dict[str, int]:
        """Every killed leg of one figure, by reading key."""
        prefix = f"{figure}/"
        return {k: n for k, n in self.killed.items() if k.startswith(prefix)}

    def censored_bounds(self, figure: str, spec: RunSpec) -> list[tuple[float | None, float | None]]:
        """What each OOM-killed rep of this spec still reported: the peak
        resident set the wrapper had reached when the kernel reaped it, in KiB,
        and the seconds it had run for.

        **Both are lower bounds, and the pair is one rep's** — a renderer that
        maxed the two columns separately would report a peak from one rep and a
        duration from another. They are what `time_run`'s kill branch kept
        (`maxrss_bound_kib`, `seconds_to_kill`), named apart from `rss` and
        `readings` precisely so that no fit or headroom column picks them up.

        Read off `records` rather than off a fourth dict, because that is where
        the kill branch already puts them and `ReplaySession` already loads
        them — so `--render` reproduces a constraint line without the sitting
        having recorded anything new. A leg with no killed rep answers `[]`, and
        so does a sitting taken before the kill branch existed: an empty list
        means *nothing is known*, which is what the caller prints."""
        want = dataclasses.asdict(spec)
        return [
            (r.get("maxrss_bound_kib"), r.get("seconds_to_kill"))
            for r in self.records
            if r.get("killed")
            and not r.get("secondary_arm")
            and r.get("figure") == figure
            and r.get("spec") == want
        ]

    def has(self, figure: str, spec: RunSpec) -> bool:
        return spec.key(figure) in self.readings

    def borrow(self, figure: str, shared: Shared) -> list[RunSpec]:
        """Copy the readings one declared `Shared` names into `figure`'s keys.

        A reading another figure already took. The allocator table's reference
        `query` rows *are* the nested table's control rows -- re-measuring them
        would put two different numbers in the doc for one measurement.

        Returns the specs that were satisfied, which is empty when the source
        figure was not in this sitting. What is *not* satisfied is left absent
        rather than faked, so the figure's own sweep measures it and the note
        says so.

        **A run's resident set crosses the share with its wall clock.** The
        borrow copied `readings` alone while every figure standing in one
        published a duration; the two resident figures that will share
        `peak-rss`'s runs publish a *peak RSS* off exactly the same reps, and a
        borrow that left `rss` behind would satisfy the spec — `has` reads
        `readings` — and then fail in the renderer with a `KeyError` on a key
        the sitting believes it holds. The key is copied whenever the source has
        one, **empty list included**: an *absent* `rss` key means "this shape
        carries no RSS wrapper" and an empty one means "every rep of it was
        killed", which is the distinction `sweep` opens the key to preserve.

        The other channels are deliberately not copied. `reported`,
        `instrument`, `windows` and `statuses` are read by the run function of the figure
        that *declared* them — `RunSpec.instrument` and `parsing.PROBE_ENV` are
        declarations of what the harness must find, not properties of the run —
        and no republished spec is such a leg, which a test holds. Copying them would hand a borrower a report it
        never asked the harness to look for."""
        got = []
        for spec in shared.republished:
            source_key = spec.key(shared.source)
            readings = self.readings.get(source_key)
            if readings:
                self.readings[spec.key(figure)] = list(readings)
                if (rss := self.rss.get(source_key)) is not None:
                    self.rss[spec.key(figure)] = list(rss)
                got.append(spec)
        return got
