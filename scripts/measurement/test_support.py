"""What the harness's tests share.

Stdlib `unittest`, no dependency added to a repo that has none. What is tested
is where a silent error would be worst: the median, the spread, the table
formatting and the parsing of another tool's output. A wrong median produces a
*confidently wrong* table, which is the failure the harness exists to prevent —
whereas a broken container invocation fails loudly, on the first run, and needs
root and a container runtime to exercise at all.

The structural tests are the other half: they hold the register itself to the
rules that make selection safe — every figure declares what invalidates it, and
a figure that borrows a reading runs after the figure that takes it.

Run them all with `cd scripts && uv run python -m unittest discover -s
measurement -t .`, or one module's with `uv run python -m unittest
measurement.test_<module>`.
"""

from __future__ import annotations

import contained
import importlib
import pkgutil
import re
import release
import shlex
import sys
import tempfile
import test_container_runtime as runtimes
import unittest
import unittest.mock
from pathlib import Path
from types import ModuleType

import measurement
from measurement import config
from measurement import memory_model
from measurement import runspec
from measurement.builds import image
from measurement.figures import declaration
from measurement.figures import register


#: A module's stand-in locations, while it runs (`setUpModule`).
_LOCATIONS: list[tuple[tempfile.TemporaryDirectory, list]] = []


def appending(path: Path, word: str, status: int = 0) -> str:
    """A command line appending `word` to `path`, then exiting `status`."""
    code = f"open({str(path)!r}, 'a').write({word + ' '!r}); print({word + ' said'!r}); raise SystemExit({status})"
    return shlex.join([sys.executable, "-c", code])


def setUpModule() -> None:
    """Stand in for the machine's locations (`config.LOCATIONS`) with a
    directory or file of each kind under one temporary root, so a test's
    `Config()` reads these and never the developer's: the suite runs the same
    where nothing is named. Each container runtime is taken for what its name
    says, never asked, and the user's manager is delegated `cpuset` in a fake
    cgroup tree (`test_container_runtime.setUpModule`). A module imports this
    and `tearDownModule`."""
    runtimes.setUpModule()
    root = tempfile.TemporaryDirectory(prefix="pgdt-test-locations-")
    env = {}
    for loc in config.LOCATIONS:
        path = Path(root.name) / loc.var.lower()
        if loc.kind == "directory":
            path.mkdir()
        else:
            path.touch()
        env[loc.var] = str(path)
    # The stand-ins are on a `/tmp` that may be this session's own, which a
    # location is refused for: no mount is private while a module runs.
    patches = [
        unittest.mock.patch.dict("os.environ", env),
        unittest.mock.patch.object(config, "mountinfo", return_value=""),
    ]
    for patch in patches:
        patch.start()
    _LOCATIONS.append((root, patches))


def tearDownModule() -> None:
    root, patches = _LOCATIONS.pop()
    for patch in patches:
        patch.stop()
    root.cleanup()
    runtimes.tearDownModule()


def harness_modules() -> list[ModuleType]:
    """Every production module of the harness: the package's, its tests left
    out, and the command line beside it."""
    found = [importlib.import_module("measure")]
    for info in pkgutil.walk_packages(measurement.__path__, "measurement."):
        if not info.name.rpartition(".")[2].startswith("test_"):
            found.append(importlib.import_module(info.name))
    return found


def harness_has(name: str) -> bool:
    """Whether any module of the harness defines `name`."""
    return any(hasattr(module, name) for module in harness_modules())


def harness_source() -> str:
    """The harness's production source, every module's in turn."""
    return "\n".join(Path(module.__file__).read_text() for module in harness_modules())


def read_path_source() -> str:
    """The read path's production source, every file `declaration.READ` declares:
    what a check reading the library's own constants and arithmetic off the
    source reads, whichever of the module's files holds the line."""
    return "\n".join((config.REPO / path).read_text() for path in declaration.READ)


def margin_ceiling(allowance: int) -> int:
    """The most a shipped run stating `allowance` may bill its readers:
    `margin_allowance` less the shipped allocator's `RETAINED_BOUND`, which
    `Parallelism::fit` solves a count against beside the budget. Mirrored for a
    test asking whether a registered count is seated, `RETAINED_BOUND` held to
    the source's own here."""
    retained = 320 << 20
    line = f"pub const RETAINED_BOUND: u64 = {retained >> 20} << 20;"
    if line not in (config.REPO / "crates/pgdt/src/alloc.rs").read_text():
        raise AssertionError(f"`alloc.rs` states another bound than `{line}`")
    return (
        (allowance // 100) * (100 - memory_model.LIBRARY_MEMORY_MARGIN_PERCENT)
        - memory_model.LIBRARY_MEMORY_UNPOOLED_BOUND
        - retained
    )


def without_the_release_image(test: unittest.TestCase) -> None:
    """Patch the release image away for one test, so a build in it is the
    container run the test's `fake_run` sees and nothing is built or made."""
    test.enterContext(
        unittest.mock.patch.object(release, "ensure_image", return_value="pgdt-release:t")
    )
    test.enterContext(unittest.mock.patch.object(release, "prepare_state"))


def leg_binary(cfg: "config.Config", leg: str) -> Path:
    """Where the image's build of one allocator leg lands on the host."""
    build = release.Build(features=(leg,), default_features=False)
    return build.binary(image.image_target_dir(cfg, leg))


def profile_leg_binary(cfg: "config.Config", leg: str) -> Path:
    """Where the image's build of one `release-profile` leg lands on the host."""
    return release.Build(profile=leg).binary(image.image_target_dir(cfg, leg))


def _peak_rss_specs() -> list:
    """`peak-rss`'s specs, without running the figure."""
    return [
        runspec.RunSpec("pgdt", name, "parse-rss", "warm", name) for name in register._RSS_ROWS
    ]


def recipe_uncontained(recipe: str) -> list[str]:
    """Each command of a printed recipe, continuations joined and comments
    dropped, that runs a reading outside a container or builds with cargo on
    the host, by the hook's own classifiers (`contained.uncontained`,
    `contained.host_cargo`)."""
    joined = re.sub(r"\\\n", " ", recipe)
    found = []
    for line in joined.splitlines():
        if line.strip() and not line.lstrip().startswith("#"):
            refused = contained.uncontained(line) or contained.host_cargo(line)
            if refused is not None:
                found.append(refused)
    return found
