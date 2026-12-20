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
time in `C(m + n, n)`; a counted cell's figure is re-taken once, interleaved
again, and a cell separating the same way in both sittings is the verdict.
Counted is slower alone, but where the two builds are one file's bytes, an A/A,
either way (`counted`).

**One slow baseline rep keeps a cell from separating, whatever the rest say**, so
beside the verdict every cell's reps are read in their pairs (`paired`): the
median change, how many pairs are slower, and a mark on a cell slower past
small. The mark is for a person to weigh: it is no verdict and moves no exit."""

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
from measurement import runspec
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
    bytes, whether both were built aligned (`Config.aligned`), which commands
    the tree's build takes alone (`Config.tree_alone`), and what moved
    each figure's paths between them (`moved_paths`)."""
    assert cfg.baseline is not None
    base = checkout.ensure_baseline_binary(cfg, log)
    tree = checkout.ensure_tree_binary(cfg, log)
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
            for name, path in (("tree", tree), ("baseline", base))
        }
        builds["baseline"]["commit"] = cfg.baseline
    same = "sha256" in builds["tree"] and builds["tree"]["sha256"] == builds["baseline"].get("sha256")
    log(
        f"two builds: the tree's and {cfg.baseline[:10]}'s"
        + (", both aligned" if cfg.aligned else "")
        + ("" if cfg.dry_run else (", one file's bytes" if same else ", differing bytes"))
    )
    if cfg.tree_alone:
        log(f"  on the tree's build alone: {', '.join(cfg.tree_alone)}")
    for fid, commits in moved.items():
        log(
            f"  {fid}: "
            + (f"{len(commits)} change(s) on its paths since the baseline: {', '.join(c[:10] for c in commits)}"
               if commits else "nothing on its paths since the baseline")
        )
    return {
        **builds,
        "identical": same,
        "aligned": cfg.aligned,
        "tree_alone": list(cfg.tree_alone),
        "moved": moved,
    }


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


SLOWER = "slower"
FASTER = "faster"


def separated(raw: dict) -> tuple[dict[str, str], float]:
    """Each cell whose every tree rep is slower than every baseline rep, or
    whose every one is faster, with which, and how many cells reps
    exchangeable inside the interleave would separate one given way by
    chance."""
    every = cells(raw)
    out = {}
    for key, (tree, base) in every.items():
        if formatting.resolved_above(tree, base):
            out[key] = SLOWER
        elif formatting.resolved_above(base, tree):
            out[key] = FASTER
    expected = sum(chance(len(t), len(b)) for t, b in every.values())
    return out, expected


def is_a_a(raw: dict) -> bool:
    """Whether the sitting timed one file's bytes under both labels, which
    makes the labels arbitrary (`builds.identical`)."""
    return bool(raw["builds"].get("identical"))


def counted(raw: dict) -> dict[str, str]:
    """The separated cells the reading counts: **slower alone, but in an A/A,
    either way** (`docs/design/measurements.md`, "The apparatus"). A gate stops a
    change on a slower cell alone; an A/A asks whether reps are exchangeable
    inside an interleave, and a direction between two labels on one binary
    means nothing, so either doubts it alike."""
    every, _ = separated(raw)
    return {k: d for k, d in every.items() if d == SLOWER or is_a_a(raw)}


def same_builds(raw: dict, retake: dict) -> bool:
    """Whether `retake` timed the two builds `raw` did, byte for byte."""
    return (retake["commit"], retake["builds"]["baseline"]["commit"]) == (
        raw["commit"], raw["builds"]["baseline"]["commit"]
    ) and all(
        retake["builds"][name].get("sha256") == raw["builds"][name].get("sha256")
        for name in ("tree", "baseline")
    )


def twice(raw: dict, retake: dict) -> list[str]:
    """The counted cells (`counted`) separating the same way in `retake`, a
    second sitting of the same two builds: the verdict. Refused where the
    re-take timed other builds, or holds no reading of a counted cell."""
    if not same_builds(raw, retake):
        raise ValueError("the re-take timed other builds than the sitting it re-takes")
    count = counted(raw)
    held = cells(retake)
    if missing := sorted(k for k in count if k not in held):
        figures = sorted({k.split("/")[0] for k in missing})
        raise ValueError(
            f"the re-take holds no reading of {', '.join(missing)}, which this sitting counts: "
            f"re-take {', '.join(figures)}"
        )
    retaken, _ = separated(retake)
    return sorted(k for k, d in count.items() if retaken.get(k) == d)


def paired(raw: dict) -> dict[str, list[float]]:
    """Each cell's paired changes, rep by rep: the tree's wall over the
    baseline's in the same rep, less one. A rep's two runs are adjacent, so a
    pair shares what drifts between reps. A cell a run of which was killed is
    left out: a kill leaves no reading, so later reps no longer line up."""
    killed = {
        runspec.RunSpec(**r["spec"]).key(r["figure"]) for r in raw.get("runs", []) if r.get("killed")
    }
    return {
        key: [t / b - 1 for t, b in zip(tree, base)]
        for key, (tree, base) in cells(raw).items()
        if key not in killed
    }


def past_small(changes: Sequence[float]) -> bool:
    """Whether a cell's median paired change is slower past small
    (`formatting.SMALL`)."""
    return formatting.median(changes) >= formatting.SMALL


def paired_table(raw: dict, retake: dict | None = None) -> str:
    """Every cell's median paired change and how many of its pairs are slower,
    one slower past small marked, and the same of each the re-take holds."""
    sittings = [paired(raw)] + ([paired(retake)] if retake is not None else [])
    every = sorted(cells(raw))

    def read(changes: Sequence[float] | None) -> list[str]:
        if changes is None:
            return ["—", "—"]
        change = f"{formatting.median(changes) * 100:+.2f}%"
        slower = sum(c > 0 for c in changes)
        return [f"**{change}, past small**" if past_small(changes) else change, f"{slower} of {len(changes)}"]

    marked = [k for k in every if k in sittings[0] and past_small(sittings[0][k])]
    headers = ["median paired change", "pairs slower"]
    if retake is not None:
        headers += ["re-taken: median paired change", "re-taken: pairs slower"]
    table = formatting.md_table(
        ["Figure", "Reading", *headers],
        [
            [key.split("/")[0], f"`{'/'.join(key.split('/')[1:])}`", *(c for s in sittings for c in read(s.get(key)))]
            for key in every
        ],
    )
    return (
        f"Paired by rep, the tree against the baseline: **{len(marked)} of {len(every)} cells slower past "
        f"small**, a median change of {formatting.SMALL:.0%} or more, for a person to weigh and no verdict.\n\n{table}"
    )


def _range(values: Sequence[float]) -> str:
    lo, hi = formatting.spread(values)
    return f"{lo:.3f}–{hi:.3f} ({len(values)})"


def _keys(keys: Sequence[str]) -> str:
    return (": " + ", ".join(f"`{k}`" for k in keys)) if keys else ""


def separation_table(raw: dict, retake: dict | None = None) -> tuple[str, bool]:
    """The cells a two-build sitting separates, and with `retake`, a second
    sitting of the same two builds, those separating the same way in both:
    the verdict, and whether any cell gave it. Only a counted cell's
    "twice" is read (`counted`), and the re-take must hold every one. Every
    cell's paired change follows, outside the verdict (`paired_table`)."""
    every = cells(raw)
    split, expected = separated(raw)
    count = counted(raw)
    a_a = is_a_a(raw)
    faster = sorted(k for k, d in split.items() if d == FASTER)
    rows = [
        [key.split("/")[0], f"`{'/'.join(key.split('/')[1:])}`", way, _range(every[key][0]),
         _range(every[key][1]), f"1 in {round(1 / chance(len(every[key][0]), len(every[key][1])))}"]
        for key, way in sorted(count.items())
    ]
    base = raw["builds"]["baseline"]["commit"]
    head = f"Tree `{raw['commit']}` against baseline `{base[:10]}`"
    if raw["builds"].get("aligned"):
        head += ", both built with every function aligned"
    if a_a:
        n_slower = len(count) - len(faster)
        head += (
            f", one file's bytes, an A/A: {len(every)} cells, **{len(count)} separate either way** "
            f"({n_slower} slower, {len(faster)} faster), {2 * expected:.2f} expected by chance."
        )
    else:
        head += (
            f": {len(every)} cells, **{len(count)} separate slower**, "
            f"{expected:.2f} expected by chance; {len(faster)} separate faster."
        )
    if alone := raw["builds"].get("tree_alone"):
        head += (
            " **Taken on the tree's build alone, and no cell here**: "
            + ", ".join(f"`{c}`" for c in alone) + "."
        )
    lines = [head]
    if rows:
        lines += [
            "",
            formatting.md_table(
                ["Figure", "Reading", "separates", "tree, s (reps)", "baseline, s (reps)", "by chance"], rows
            ),
        ]
    again: list[str] = []
    if retake is not None:
        again = twice(raw, retake)
        held = cells(retake)
        retaken, _ = separated(retake)
        verdict = f"Re-taken: **{len(again)} cell(s) separate the same way twice**{_keys(again)}"
        if not a_a:
            # The other direction, said and never the verdict, over the
            # faster cells the re-take happens to hold: it re-takes the
            # slower cells' figures alone.
            reread = [k for k in faster if k in held]
            faster_again = [k for k in reread if retaken.get(k) == FASTER]
            verdict += (
                f"; of {len(faster)} faster, the re-take holds {len(reread)}, "
                f"{len(faster_again)} separating faster twice{_keys(faster_again)}"
            )
        lines += ["", verdict + "."]
        if again and not a_a and not raw["builds"].get("aligned"):
            # The layout test (`measurements.md`, "The apparatus").
            figures = sorted({k.split("/")[0] for k in again})
            lines += [
                "",
                "Count each on both builds, `measure.py --count-cells <this> <re-take>`, and sit "
                f"them once aligned, `measure.py --alone --baseline {base[:10]} --aligned --figure "
                f"{','.join(figures)}`: a cell counted alike and not separating aligned is a "
                "layout move.",
            ]
    elif count:
        figures = sorted({k.split("/")[0] for k in count})
        lines += [
            "",
            "Re-take each once, interleaved again, then read both: `measure.py --alone "
            f"--baseline {base[:10]} --figure {','.join(figures)}`, and `--separation <this> <re-take>`.",
        ]
    lines += ["", paired_table(raw, retake)]
    return "\n".join(lines) + "\n", bool(again)


def cmd_separation(run_dirs: Sequence[str]) -> int:
    """`--separation <sitting> [<re-take>]`: 1 where a counted cell separates
    the same way in both."""
    raws = [json.loads((Path(d) / "raw.json").read_text()) for d in run_dirs]
    text, stops = separation_table(raws[0], raws[1] if len(raws) > 1 else None)
    print(text)
    return 1 if stops else 0
