"""The shipped build of another commit, made from a detached checkout of it: `--count-pair`'s
legs at a commit, and a two-build sitting's baseline (`--baseline`), each refused where the two
trees would build under different toolchains or images."""

from __future__ import annotations

import hashlib
import shutil
import subprocess
from pathlib import Path
from typing import Callable
from typing import TYPE_CHECKING

import release

from measurement import config
from measurement import host
from measurement.builds import image
from measurement.builds import leg_binaries

if TYPE_CHECKING:
    from measurement.config import Config


def image_inputs_at(rev: str) -> dict[str, bytes]:
    """`release.image_inputs` as `rev` has them, read out of git."""
    paths = {"Dockerfile": "release/Dockerfile", **{n: n for n in release.CONTEXT_FILES}}
    return {
        name: subprocess.run(
            ["git", "show", f"{rev}:{path}"], cwd=config.REPO, capture_output=True, check=True
        ).stdout
        for name, path in paths.items()
    }


def image_refusal(rev: str) -> str | None:
    """Why `rev` and the tree cannot be built in one image, or `None`.

    Every build here is made in the image `release.ensure_image` makes of the
    tree's toolchain files, and `rev`'s own `release.py --inside` refuses an
    image made from other copies than its checkout's. Asked first, so a change
    that moves the toolchain or the image is named as such before a build is
    spent: a compiler's difference is not a change's, and is priced by
    `release-profile`'s re-take on the new toolchain."""
    here, there = release.image_inputs(), image_inputs_at(rev)
    moved = sorted(name for name in here if here[name] != there.get(name))
    if not moved:
        return None
    return (
        f"{', '.join(moved)} differ(s) between {rev} and the tree, so the two builds would be "
        "made by different toolchains or images and what compares them would price that too"
    )


def checked_out(
    cfg: Config, commit: str, name: str, build: Callable[[Path], Path], log: Callable[[str], None]
) -> Path:
    """`build` run over a detached checkout of `commit` at `Config.out_dir /
    name`, added just before it and removed after it, whatever it raised.

    Its files are written then, so cargo, which reads a source file's mtime
    against its last build in a kept target directory, every checkout being
    mounted at one path in the image, never finds a build of another tree
    fresh. That holds only in a target directory no older files build in, so
    a caller building two commits gives each its own."""
    work = cfg.out_dir / name
    if cfg.dry_run:
        log(f"  [dry-run] would check {commit[:10]} out at {work}")
        return build(work)
    cfg.out_dir.mkdir(parents=True, exist_ok=True)
    if work.exists():
        host.run(["git", "worktree", "remove", "--force", str(work)], cwd=config.REPO, quiet=True)
    host.run(["git", "worktree", "add", "--detach", str(work), commit], cwd=config.REPO, quiet=True)
    try:
        return build(work)
    finally:
        host.run(["git", "worktree", "remove", "--force", str(work)], cwd=config.REPO, quiet=True)


# -- a two-build sitting's baseline -------------------------------------------

#: The cargo target directory the baseline is built in (`image_target_dir`):
#: its own, never the register's or a count pair's, for `checked_out`'s reason.
BASELINE_TARGET = "baseline"


def baseline_binary(cfg: Config) -> Path:
    """Where a sitting leaves its baseline's binary, overwritten by the next
    two-build sitting."""
    return cfg.out_dir / "pgdt-baseline"


#: The commit this process built the baseline from, for `_PGDT_BUILT`'s
#: reason: once a process, and never a file an earlier sitting left.
_BASELINE_BUILT: str | None = None

#: The commit a dry run has announced the baseline's build of, so it says so
#: once rather than at every leg (`_ALLOC_ANNOUNCED`).
_BASELINE_ANNOUNCED: str | None = None


def ensure_baseline_binary(cfg: Config, log: Callable[[str], None]) -> Path:
    """The shipped build of `Config.baseline`, made from a checkout of it in
    the release image, and asked what it is before anything times it.

    `ensure_allocator_binary`'s details, with the commit in the feature's
    place: **the default features at `release`**, as the tree's own build is,
    so the two legs differ by their source alone; **its own target dir**
    (`BASELINE_TARGET`); **`--version` read back**, naming `release` and the
    shipped allocator, and naming no instrument, or the build is refused; and
    **once per process**, never a file an earlier sitting left, which was
    built from whatever commit that sitting named."""
    global _BASELINE_BUILT, _BASELINE_ANNOUNCED
    commit = cfg.baseline
    if commit is None:
        raise ValueError("no baseline commit: this sitting times one build")
    out = baseline_binary(cfg)
    if _BASELINE_BUILT == commit or (cfg.dry_run and _BASELINE_ANNOUNCED == commit):
        return out
    target = image.image_target_dir(cfg, BASELINE_TARGET)

    def build(work: Path) -> Path:
        if cfg.dry_run:
            log(f"  [dry-run] would build the baseline {commit[:10]} from {work} into {target}")
            return out
        log(f"  building the baseline {commit[:10]} from {work} into {target}")
        built = image.build_in_image(cfg, release.Build(), target_dir=target, tree=work)
        shutil.copyfile(built, out)
        out.chmod(0o755)
        return out

    checked_out(cfg, commit, f"baseline-worktree-{commit[:10]}", build, log)
    if cfg.dry_run:
        _BASELINE_ANNOUNCED = commit
        return out
    profile, allocator = leg_binaries.binary_profile(out), leg_binaries.binary_allocator(out)
    if (profile, allocator) != ("release", leg_binaries.ALLOCATOR_LEGS[0]):
        out.unlink()
        raise RuntimeError(
            f"the baseline {commit[:10]} reports profile `{profile}` and allocator `{allocator}`: "
            f"a baseline is the shipped build, `release` at {leg_binaries.ALLOCATOR_LEGS[0]}, "
            "or timing it beside the tree's compares something else"
        )
    _BASELINE_BUILT = commit
    log(f"  {out.name}: {commit[:10]}, {profile}, {allocator}")
    return out


def sha256(path: Path) -> str:
    """A built binary's digest, so a sitting records whether its two builds
    are one file's bytes."""
    digest = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()
