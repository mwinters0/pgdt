"""The harness's configuration: where everything is on this machine (`Config`), and the image
every binary the harness builds is run in.

**What only a machine can name has no default** (`LOCATIONS`): the input cache, the NVMe and HDD
staging areas, the build root and the koji sample are each a variable a machine sets, usually in
`mise.local.toml`, listed in `CONTRIBUTING.md`, "Measurement locations". A sitting, a count pair or
a printed recipe needing one that is unset, or a koji file that is not there, is refused before
anything runs or prints (`location_problems`): a recipe is printed with every path filled in, and
one it cannot fill is no recipe. A directory that is not there is created, parents included, by the
harness (`make_directories`) or by the recipe's first line (`mkdir_line`). The apparatus's own
settings -- the size, the memory limit, the arms -- keep the defaults that make them the recorded
apparatus."""

from __future__ import annotations

import os
import shlex
import sys
from dataclasses import dataclass, field
from pathlib import Path

import container_runtime
import release
import run_output

from measurement import machine_state


REPO = Path(__file__).resolve().parent.parent.parent

SCRIPTS = REPO / "scripts"

GIB = 1024**3

MIB = 1024**2

#: The only path the release build of `pgdt` writes, in the release image, for
#: the host's target (`release.Build`). It is a constant rather than a literal
#: inside `Config` because `ensure_pgdt_binary` reads it back: the harness may
#: claim to have built `cfg.bin_pgdt` only when the two are the same file.
REGISTER_BIN = release.Build().binary(release.STATE / "target")

#: The register's container limit: every figure's runs but those of a figure
#: declaring its own (`Figure.memory`), and every count pair's. **Chosen from
#: the shipped build's carve**: a flagless run in it resolves the library's
#: default read budget and room for statistics, where 512 MB resolved neither
#: once the allocator's retention was billed beside the arrangement
#: (`docs/design/decisions.md`, "D165"), and an `INSERT` run's reader term has
#: a floor to draw from ("D191"). One allowance with what statistics gather in,
#: so no figure departs from it to gather them. *Rejected:* 512 MB kept as a
#: small deployment, a carve no reasonable deployment runs; `--memory` stated
#: on every invocation, the apparatus rule moved into each command.
REGISTER_MEMORY = "2g"


def register_image() -> str:
    """The image every binary the harness builds is run in, a `cargo bench`
    running in the release image itself: the release image's base, by the digest `release/Dockerfile` pins (`release.pinned_base`).

    **One pin names the build's glibc and the runtime's**, so the binary a
    figure times runs under the glibc it was linked against, which is the
    floor a release promises (`docs/design/decisions.md`, "D104"). No
    variable moves it: a second image would be a second pin."""
    return release.pinned_base(release.DOCKERFILE.read_text())


def _env(name: str, default: str) -> str:
    return os.environ.get(name, default)


@dataclass(frozen=True)
class Location:
    """A file or directory only a machine can name: the variable naming it,
    and what it must be."""

    var: str
    kind: str  # "directory" or "file"
    holds: str


#: Where generated inputs live and are kept between sittings. Cold figures
#: read them in place, so it is a disk, not tmpfs.
CACHE = Location("PGDT_MEASURE_CACHE_DIR", "directory", "the input cache, on the disk the cold figures read")
#: The cold-NVMe figures' staging area: a second *device*, not a second cache.
NVME = Location("PGDT_MEASURE_NVME_DIR", "directory", "the cold-NVMe staging area, on an NVMe device")
#: The cold-HDD legs' staging area: a third device, rotational, where a split
#: read's seeks between its pieces can lose to one reader.
HDD = Location("PGDT_MEASURE_HDD_DIR", "directory", "the cold-HDD staging area, on a rotational disk")
#: Where the legs, the instrument and the recipes' builds keep their cargo
#: target dirs (`image.image_target_dir`).
ALLOC_BUILDS = Location(
    "PGDT_MEASURE_ALLOC_BUILD_ROOT", "directory", "the root of the harness's own cargo target dirs"
)
#: The koji sample, plain format, which the koji recipe scans.
KOJI_DUMP = Location("PGDT_KOJI_DUMP", "file", "the koji sample, a plain-format dump")
#: The koji sample's upstream `.xz` download, one block a stream, which the
#: `koji_xz` input is cut from (`inputs.KOJI_XZ`).
KOJI_XZ = Location("PGDT_KOJI_XZ", "file", "the koji sample's multistream .xz download")

LOCATIONS: tuple[Location, ...] = (CACHE, NVME, HDD, ALLOC_BUILDS, KOJI_DUMP, KOJI_XZ)

#: Where a reader finds the list, cited by every message naming one.
LISTED_AT = 'CONTRIBUTING.md, "Measurement locations"'


def from_env(loc: Location) -> Path | None:
    """What `loc`'s variable names, unchecked, or `None` when it is unset."""
    value = os.environ.get(loc.var)
    return Path(value) if value else None


def mountinfo() -> str:
    """This process's mounts, one a line (`proc_pid_mountinfo(5)`)."""
    try:
        return Path("/proc/self/mountinfo").read_text()
    except OSError:
        return ""


def privately_mounted(path: Path, mounts: str) -> bool:
    """Whether `path` is on a `/tmp` or `/var/tmp` systemd made for this
    process's unit alone (`PrivateTmp=`), by the root of the last mount in
    `mounts` holding it. The container runtime, outside the unit, mounts the
    machine's directory at that path, so what is staged here no run reads."""
    path = path.resolve()
    at, root = Path("/"), "/"
    for line in mounts.splitlines():
        source, point = line.split()[3:5]
        if path.is_relative_to(point) and Path(point).is_relative_to(at):
            at, root = Path(point), source
    return "/systemd-private-" in root


def location_problem(loc: Location, value: Path | None) -> str | None:
    """Why `value` cannot stand for `loc`, or `None` when it can: a directory
    not there yet can, and is created (`Config.make_directories`)."""
    if value is None:
        return f"{loc.var} is unset; it names {loc.holds}. Set it ({LISTED_AT})"
    if privately_mounted(value, mountinfo()):
        return (
            f"{loc.var} is {str(value)!r}, private to this session's systemd unit (`PrivateTmp=`), "
            "where a container sees the machine's instead: run from a session outside the unit"
        )
    is_kind = value.is_dir() or not value.exists() if loc.kind == "directory" else value.is_file()
    if not is_kind:
        return f"{loc.var} is {str(value)!r}, which is not a {loc.kind}; it names {loc.holds}"
    return None


def placeholder(loc: Location) -> Path:
    """The variable itself, standing in an argv built at import for a value
    no sitting reaches unset (`measure.sitting_location_problems`)."""
    return Path(f"${loc.var}")


def refused(problems: list[str], what: str) -> bool:
    """Print each problem as `what`'s refusal; whether there was any."""
    for problem in problems:
        print(f"{what} refused: {problem}.", file=sys.stderr)
    return bool(problems)


@dataclass
class Config:
    # Where generated inputs live and are kept between sessions (`CACHE`).
    # `None` until a machine names it.
    cache_dir: Path | None = field(default_factory=lambda: from_env(CACHE))
    # tmpfs, for every warm figure.
    warm_dir: Path = Path(_env("PGDT_MEASURE_WARM_DIR", "/dev/shm/pgdt"))
    # A second *device*, not a second cache: the `cold-nvme` regime exists to
    # read the same bytes off a disk fast enough that the parse is not hidden
    # behind it, so what this path names has to be NVMe and not the SSD
    # `cache_dir` points at. Inputs are copied here from that cache and kept,
    # exactly as they are kept there -- it is disk, not RAM.
    nvme_dir: Path | None = field(default_factory=lambda: from_env(NVME))
    # The rotational device, copied to and kept as the NVMe area is.
    hdd_dir: Path | None = field(default_factory=lambda: from_env(HDD))
    # A cap on how much of the tmpfs the harness may fill, below the bound
    # `warm_bound` sets by design. It only ever lowers that bound: the room
    # is not grown (`docs/design/measurements.md`, "The apparatus").
    warm_budget: float | None = (
        float(os.environ["PGDT_MEASURE_TMPFS_BUDGET_GIB"])
        if "PGDT_MEASURE_TMPFS_BUDGET_GIB" in os.environ
        else None
    )
    out_dir: Path = Path(_env("PGDT_MEASURE_OUT_DIR", str(REPO / run_output.RUNS)))

    container: str = field(default_factory=lambda: container_runtime.CONTAINER)
    # **The one image every binary the harness builds is run in**, the release image's base
    # (`register_image`), so every binary the release image builds runs under
    # the glibc it linked against (`measurements.md`, "The apparatus").
    # **Pinned by digest**, the tag before it being for a reader only: what a
    # figure names is the glibc the image answers (`glibc_of`) rather than a
    # tag's. A digest the machine lacks is pulled by the first run.
    image: str = field(default_factory=register_image)
    memory: str = _env("PGDT_MEASURE_MEMORY", REGISTER_MEMORY)
    # Every elevation is one of `pgdt_elevate.py`'s named actions, run as
    # `sudo` then `elevate` (`elevation`): by default the committed helper
    # through plain `sudo`, which a machine whose sudo is unrestricted needs
    # nothing more for; where sudo asks for a password, `sudo -n` and the
    # root-owned copy `machine_setup.py` installs and a sudoers rule names
    # (`CONTRIBUTING.md`, "System changes"). Either is held to the committed
    # file before the first reading, and to running at all only where a cold
    # regime drops the page cache (`preflight.elevation_preflight`).
    sudo: str = _env("PGDT_MEASURE_SUDO", "sudo")
    elevate: Path = Path(_env("PGDT_MEASURE_ELEVATE", str(SCRIPTS / "pgdt_elevate.py")))

    bin_pgdt: Path = Path(_env("PGDT_MEASURE_BIN", str(REGISTER_BIN)))
    # The `allocator` figure's three legs, the `release-profile` figure's
    # three, the instrument, and the builds the printed recipes make.
    # Each is a full cargo target dir, so it goes on scratch rather than
    # under `runs/`, which holds logs and small binaries; the binaries
    # themselves are copied into `runs/`. A separate
    # target dir per leg is not tidiness: a `--features` build writes the
    # shipped build's output path, so building a leg in the shipped build's
    # dir would silently replace `bin_pgdt` and every other figure in the same
    # sweep would be timed under the wrong allocator (`image_target_dir`).
    alloc_build_root: Path | None = field(default_factory=lambda: from_env(ALLOC_BUILDS))

    # The size of the inputs that scale. 3.00 GiB is the recorded apparatus;
    # anything else marks the run unpublishable.
    size_gib: float = float(_env("PGDT_MEASURE_SIZE_GIB", "3.0"))
    # Pin every CPU to SWEEP_GOVERNOR for the sweep. Off by default -- see
    # that constant for the measurement that says why.
    pin_governor: bool = _env("PGDT_MEASURE_PIN_GOVERNOR", "") not in ("", "0", "no")
    # A command run before a sitting's first reading, to stop the machine's own
    # background work, and the one undoing it after the last (`quieting.Quieting`);
    # both or neither (`preflight.quiet_preflight`). A sitting's alone.
    quiet: str = _env("PGDT_MEASURE_QUIET", "")
    unquiet: str = _env("PGDT_MEASURE_UNQUIET", "")
    # Place each leg on one or two L3 groups by the threads it states, and the
    # harness on the other die (`PIN_CHOICES`). Off: `M178`'s sittings refuted
    # it, and anything else marks the run unpublishable.
    pin_cpus: str = _env("PGDT_MEASURE_PIN_CPUS", "off")
    # Mount the timed binaries from tmpfs, a copy made for each run and read
    # once untimed before it (`Session.stage_binary`). On: it is the recorded apparatus, in every
    # regime, and anything else marks the run unpublishable.
    stage_binaries: str = _env("PGDT_MEASURE_STAGE_BINARIES", "on")
    # `--baseline`: the commit whose shipped build every leg of the shipped
    # binary is also taken under, beside the tree's, interleaved rep by rep
    # (`machine_state.BASELINE_BUILD`). The tree's arm is a figure's as a
    # sitting of one build's is, each table and marker naming the build it was
    # set beside (`machine_state.beside_build`); the baseline's arm is
    # `--separation`'s alone, never a table's.
    baseline: str | None = None
    # `--aligned`: both of `baseline`'s two builds made with every function
    # aligned (`image.ALIGN_FUNCTIONS`), each in a target dir of its own
    # (`checkout.ensure_tree_binary`), so a cell separating on layout alone
    # can be told from one separating on cost. A build that never ships, so
    # such a sitting attributes and is never a figure.
    aligned: bool = False
    # `--tree-alone`: the command shapes `baseline`'s build does not take
    # (`Session._takes`). A baseline may refuse a leg the tree runs, an
    # allowance it carves otherwise say, and a refused leg ends its figure.
    # **Stated rather than caught**: a leg the baseline fails for a reason
    # nobody named must still end the figure, so each is named by whoever
    # read the refusal, and `--separation` says which were.
    tree_alone: tuple[str, ...] = ()
    # Rep-count override, for smoke runs only. None means each figure's own.
    reps_override: int | None = None
    dry_run: bool = False
    keep_warm: bool = False
    # `--alone`: take exactly the figures named, adding none they borrow from. It is a
    # property of the *run* rather than of the selection because of what it
    # makes the tables -- see `unpublishable_reason`.
    alone: bool = False

    def _directories(self, nvme: bool, hdd: bool) -> list[tuple[Location, Path | None]]:
        """The directories a sitting writes to: the cache and the build root
        always, the NVMe and HDD staging areas when a figure reads from them."""
        wanted = [(CACHE, self.cache_dir), (ALLOC_BUILDS, self.alloc_build_root)]
        if nvme:
            wanted.append((NVME, self.nvme_dir))
        if hdd:
            wanted.append((HDD, self.hdd_dir))
        return wanted

    def location_problems(self, nvme: bool = False, hdd: bool = False) -> list[str]:
        """Why this config cannot take a sitting reading those areas."""
        return [p for loc, value in self._directories(nvme, hdd) if (p := location_problem(loc, value))]

    def make_directories(self, nvme: bool = False, hdd: bool = False) -> list[str]:
        """Create each of those directories, parents included, and why one
        could not be; a dry run creates none. Called once `location_problems`
        finds none, before anything is built or staged."""
        problems: list[str] = []
        for loc, value in self._directories(nvme, hdd) if not self.dry_run else ():
            assert value is not None, loc.var
            try:
                value.mkdir(parents=True, exist_ok=True)
            except OSError as exc:
                problems.append(f"{loc.var} could not be created: {exc}")
        return problems

    def mkdir_line(self, nvme: bool = False) -> str:
        """A printed recipe's first line, creating what it reads and builds in."""
        return shlex.join(["mkdir", "-p", *(str(value) for _, value in self._directories(nvme, hdd=False))])

    @property
    def unpublishable_reason(self) -> str | None:
        """Why this run's tables must not be pasted into the doc, or `None`.

        Most are the apparatus departing from the recorded one. One is not an
        apparatus change at all: `--alone` takes exactly
        the figures named, so a figure that shares a reading publishes one it
        measured for itself rather than the run its table is set beside — which
        is precisely what the publication refusal declines to let a sitting
        take. Marking the *run* rather than exempting the flag is what keeps
        that refusal one rule: it is already guarded on publishability, so it
        stops firing for a diagnostic sitting by construction instead of by a
        clause naming a flag. What `--alone` is for survives intact — run one
        figure without the hour its borrowed sources cost, to see whether a
        change moved it.

        **A baseline alone is no departure**: the tree's arm is the shipped
        build under the recorded placement, timed as a sitting of one build
        times it, and is what every table renders, so a two-build sitting
        publishes it, the refusal still keeping a figure that shares a reading
        out short of a sweep. `--aligned` is a departure, its tree arm a build
        that never ships.

        A sentence rather than a boolean because every reader of it says why:
        the log line, and the banner over the emitted tables."""
        if self.dry_run:
            return (
                "This run measured nothing — `--dry-run` prints what a sitting would do. "
                "It proves the harness runs; it is not a figure."
            )
        if abs(self.size_gib - 3.0) >= 1e-9 or self.reps_override is not None:
            return (
                "This run overrode the recorded apparatus "
                f"(inputs {self.size_gib} GiB, reps {self.reps_override or 'as declared'}). "
                "It proves the harness runs; it is not a figure."
            )
        if self.alone:
            return (
                "`--alone` took exactly the figures named, borrowing nothing, so any table "
                "below that republishes a shared reading measured it here for itself. "
                "It says whether a change moved a figure; it is not a table to fold in."
            )
        if self.baseline is not None and self.aligned:
            return (
                f"This run timed every leg of the shipped binary twice, as `--baseline "
                f"{self.baseline[:10]}`'s build and as the tree's, interleaved, both built with "
                "every function aligned, which the shipped build never is. It is the layout "
                "test's sitting, read with `--separation`; it is not a figure."
            )
        if {arm.tree for arm in self.arms} != {machine_state.Arm()}:
            return (
                f"This run placed its legs under an apparatus not adopted "
                f"(`--pin-cpus {self.pin_cpus}`, `--stage-binaries {self.stage_binaries}`). "
                "It is an experiment's sitting, read with `--arms` and `--drift`; "
                "it is not a figure."
            )
        return None

    @property
    def arms(self) -> tuple["machine_state.Arm", ...]:
        """The arrangements every leg of this run is taken under, the first
        being the one `readings` and every table carry (`Arm`): the tree's
        build, and `baseline`'s beside it under each placement where one is
        named."""
        pins = machine_state.arm_values(self.pin_cpus, "--pin-cpus", machine_state.Arm().pinned)
        stages = machine_state.arm_values(self.stage_binaries, "--stage-binaries", machine_state.Arm().staged)
        builds = (machine_state.TREE_BUILD,) + (
            (machine_state.BASELINE_BUILD,) if self.baseline is not None else ()
        )
        return tuple(
            machine_state.Arm(pinned=p, staged=s, build=b) for p in pins for s in stages for b in builds
        )

    @property
    def publishable(self) -> bool:
        """Whether this run's tables may be pasted into the doc: not one
        `unpublishable_reason` names. It reads neither the memory limit
        (`PGDT_MEASURE_MEMORY`) nor the governor, so a sitting that changed
        either is the sitter's to keep out."""
        return self.unpublishable_reason is None

    @property
    def elevation(self) -> list[str]:
        """The argv every elevation starts with, its action and arguments
        after it: `PGDT_MEASURE_SUDO`'s words, then the helper."""
        return [*shlex.split(self.sudo), str(self.elevate)]

    def container_argv(self) -> list[str]:
        return shlex.split(self.container)

    def run_argv(self) -> list[str]:
        """A container run on the runtime, with what every run on it takes
        (`container_runtime.run_argv`)."""
        return container_runtime.run_argv(self.container_argv())

    def reps(self, declared: int) -> int:
        return self.reps_override if self.reps_override is not None else declared
