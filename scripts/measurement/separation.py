"""Two builds in one sitting: the baseline a sitting names (`--baseline`), refused unless the
comparison can be read, what the sitting records of its two builds, and `--separation`, which
cells of the tree's build every rep of which is slower than every rep of the baseline's.

**A comparison gating a change between two builds is two legs in one sitting**
(`measurements.md`, "The apparatus"): reps are exchangeable within an
interleave and not across sittings, so the baseline is built from its commit and
timed beside the tree's build, rep by rep (`Config.arms`), never read off an
earlier sitting. **A cell is a leg's wall on the shipped binary**: a `dd` floor
no build moves, and a cell derived from walls has no range of its own, so
neither is read. **A cell separates when every tree rep is slower than every
baseline rep**, which reps exchangeable inside an interleave do by chance one
time in `C(m + n, n)`; a separated cell's figure is re-taken once, interleaved
again, and a cell separating in both sittings is the verdict."""

from __future__ import annotations

import json
import math
from pathlib import Path
from typing import Callable, Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import gating
from measurement import git
from measurement import machine_state
from measurement.builds import checkout
from measurement.builds import leg_binaries
from measurement.staleness import stale

if TYPE_CHECKING:
    from measurement.config import Config
    from measurement.figures.declaration import Figure


def baseline_problem(rev: str) -> tuple[str, str | None]:
    """`rev`'s commit, and why it cannot be a sitting's baseline, or `None`.

    **An ancestor of the tree, built in its image** (`.claude/skills/evidence/SKILL.md`,
    rule 7): a comparison prices everything between its two commits, so a
    baseline off the tree's history prices a branch nobody named, and one built
    under another toolchain prices the compiler (`checkout.image_refusal`).
    Which commits between the two move a figure's paths is recorded, not
    refused (`builds_record`): which of them a comparison may price is its
    reader's to say."""
    commit = git.resolve_commit(rev)
    if commit is None:
        return "", f"{rev!r} names no commit"
    if not git.is_ancestor(commit, "HEAD"):
        return commit, (
            f"{rev} is {commit[:10]}, no ancestor of HEAD: a baseline off the tree's history "
            "prices a branch nobody named"
        )
    return commit, checkout.image_refusal(commit)


def moved_paths(figures: Sequence[Figure], baseline: str) -> dict[str, list[str]]:
    """Per figure, the commits in `baseline..HEAD` that touched a path it
    declares, and the uncommitted paths it declares as `dirty: <path>`: what
    the tree's build differs from the baseline's by, on that figure's paths."""
    dirty = sorted(git.dirty_paths())
    out = {}
    for fig in figures:
        commits = git.commits_touching(fig.depends, baseline)
        moved = sorted({c for cs in commits.values() for c in cs})
        moved += [f"dirty: {p}" for p in stale.declared_hits(fig, dirty)]
        out[fig.id] = moved
    return out


def builds_record(cfg: Config, figures: Sequence[Figure], log: Callable[[str], None]) -> dict:
    """What `raw.json` records of a two-build sitting's builds, asked of each
    binary and of git before the first reading, and logged: each build's
    commit, digest, allocator and profile, whether the two are one file's
    bytes, and what moved each figure's paths between them (`moved_paths`)."""
    assert cfg.baseline is not None
    base = checkout.ensure_baseline_binary(cfg, log)
    moved = moved_paths(figures, cfg.baseline)
    if cfg.dry_run:
        builds = {"tree": {}, "baseline": {"commit": cfg.baseline}}
    else:
        builds = {
            name: {
                "sha256": checkout.sha256(path),
                "allocator": leg_binaries.binary_allocator(path),
                "profile": leg_binaries.binary_profile(path),
            }
            for name, path in (("tree", cfg.bin_pgdt), ("baseline", base))
        }
        builds["baseline"]["commit"] = cfg.baseline
    same = "sha256" in builds["tree"] and builds["tree"]["sha256"] == builds["baseline"].get("sha256")
    log(
        f"two builds: the tree's and {cfg.baseline[:10]}'s"
        + ("" if cfg.dry_run else (", one file's bytes" if same else ", differing bytes"))
    )
    for fid, commits in moved.items():
        log(
            f"  {fid}: "
            + (f"{len(commits)} change(s) on its paths since the baseline: {', '.join(c[:10] for c in commits)}"
               if commits else "nothing on its paths since the baseline")
        )
    return {**builds, "identical": same, "moved": moved}


# -- reading a two-build sitting ----------------------------------------------


def chance(tree: int, baseline: int) -> float:
    """How often reps exchangeable inside an interleave put every one of
    `tree` above every one of `baseline`: one ordering of `C(m + n, n)`."""
    return 1 / math.comb(tree + baseline, baseline)


def cells(raw: dict) -> dict[str, tuple[list[float], list[float]]]:
    """A two-build sitting's cells, each key's tree reps and baseline reps:
    every reading of the shipped binary both builds took under the first
    placement the sitting names, the recorded one where it took several."""
    arms = raw.get("arms") or {}
    names = arms.get("names", ())
    readings = arms.get("readings", {})
    baseline = next((n for n in names if n.endswith(f"+{machine_state.BASELINE_BUILD}")), None)
    if baseline is None or "builds" not in raw:
        raise ValueError(
            "this sitting timed one build: take it with `--baseline <commit>` to set two side by side"
        )
    tree = baseline.removesuffix(f"+{machine_state.BASELINE_BUILD}")
    out = {}
    for key, base_reps in readings.get(baseline, {}).items():
        tree_reps = readings.get(tree, {}).get(key)
        if key.split("/")[1] in gating.SHIPPED_BINARIES and tree_reps and base_reps:
            out[key] = (tree_reps, base_reps)
    return out


def separated(raw: dict) -> tuple[dict[str, tuple[list[float], list[float]]], list[str], float]:
    """The cells whose every tree rep is slower than every baseline rep, the
    cells whose every one is faster, and how many cells reps exchangeable
    inside the interleave would separate slower by chance."""
    every = cells(raw)
    slower = {k: v for k, v in every.items() if formatting.resolved_above(*v)}
    faster = sorted(k for k, (t, b) in every.items() if formatting.resolved_above(b, t))
    expected = sum(chance(len(t), len(b)) for t, b in every.values())
    return slower, faster, expected


def _range(values: Sequence[float]) -> str:
    lo, hi = formatting.spread(values)
    return f"{lo:.3f}–{hi:.3f} ({len(values)})"


def separation_table(raw: dict, retake: dict | None = None) -> tuple[str, bool]:
    """The cells a two-build sitting separates, and with `retake`, a second
    sitting of the same two builds, those separating in both: the verdict,
    and whether any cell gave it."""
    slower, faster, expected = separated(raw)
    every = cells(raw)
    rows = [
        [key.split("/")[0], f"`{'/'.join(key.split('/')[1:])}`", _range(t), _range(b), f"1 in {round(1 / chance(len(t), len(b)))}"]
        for key, (t, b) in sorted(slower.items())
    ]
    base = raw["builds"]["baseline"]["commit"]
    lines = [
        f"Tree `{raw['commit']}` against baseline `{base[:10]}`"
        + (", one file's bytes" if raw["builds"].get("identical") else "")
        + f": {len(every)} cells, **{len(slower)} separate slower**, "
        f"{expected:.2f} expected by chance; {len(faster)} separate faster.",
    ]
    if rows:
        lines += [
            "",
            formatting.md_table(
                ["Figure", "Reading", "tree, s (reps)", "baseline, s (reps)", "by chance"], rows
            ),
        ]
    again: list[str] = []
    if retake is not None:
        if (retake["commit"], retake["builds"]["baseline"]["commit"]) != (raw["commit"], base) or (
            retake["builds"]["tree"].get("sha256") != raw["builds"]["tree"].get("sha256")
            or retake["builds"]["baseline"].get("sha256") != raw["builds"]["baseline"].get("sha256")
        ):
            raise ValueError("the re-take timed other builds than the sitting it re-takes")
        retaken = separated(retake)
        again = sorted(set(slower) & set(retaken[0]))
        # The other direction, said and never the verdict: what an A/A
        # sitting, whose two labels are arbitrary, reads beside it.
        faster_again = sorted(set(faster) & set(retaken[1]))
        lines += [
            "",
            f"Re-taken: **{len(again)} cell(s) separate twice**"
            + (": " + ", ".join(f"`{k}`" for k in again) if again else "")
            + f"; {len(faster_again)} separate faster twice"
            + (": " + ", ".join(f"`{k}`" for k in faster_again) if faster_again else "")
            + ".",
        ]
    elif slower:
        figures = sorted({k.split("/")[0] for k in slower})
        lines += [
            "",
            "Re-take each once, interleaved again, then read both: `measure.py --alone "
            f"--baseline {base[:10]} --figure {','.join(figures)}`, and `--separation <this> <re-take>`.",
        ]
    return "\n".join(lines) + "\n", bool(again)


def cmd_separation(run_dirs: Sequence[str]) -> int:
    """`--separation <sitting> [<re-take>]`: 1 where a cell separates in both."""
    raws = [json.loads((Path(d) / "raw.json").read_text()) for d in run_dirs]
    text, stops = separation_table(raws[0], raws[1] if len(raws) > 1 else None)
    print(text)
    return 1 if stops else 0
