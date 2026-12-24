"""`xzseek-backend`, `xzseek-checks` and `xzseek-decoder-reuse`: `pgdt-xz-seek`'s own costs,
each a pair of `bench` arms differing in one thing, read in `instructions:u` beside the wall
clock."""

from __future__ import annotations

from typing import Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import inputs
from measurement import runspec
from measurement import shapes
from measurement.builds import image
from measurement.figures import prose

if TYPE_CHECKING:
    from measurement.timing import Session


#: The checks and reuse figures' shape: `xz4rust`, the one backend every
#: build of theirs carries.
_PURE_SHAPE = f"{shapes.XZSEEK_FAMILY}xz4rust"

#: What each check leg's input is called in the table, by input.
_CHECK_NAMES: dict[str, str] = {
    "xzseek_check_none": "none",
    "xzseek_check_crc32": "CRC32",
    "xzseek_hub": "CRC64",
    "xzseek_check_sha256": "SHA-256",
}

#: The control every check's per-byte cost is read against: the same content
#: and geometry with no check to compute, on which both implementations do the
#: same work, so its ratio is the figure's own zero.
CHECK_CONTROL = inputs.XZSEEK_INPUTS[0][0]

#: The checks figure's two builds, `check::fast` first (`image.XZSEEK_BUILDS`).
CHECK_LEGS: tuple[str, str] = ("pure-fast", "pure")

#: The reuse figure's two builds, the shipped per-block decoder first.
REUSE_LEGS: tuple[str, str] = ("pure", "pure-reuse")

_INSTRUMENT_NOTE = (
    "The instrument is `crates/pgdt-xz-seek-harness/src/bin/bench.rs`'s `read-all`: every "
    "byte of the file through `read_at` in 1 MiB steps, one thread, each block's check "
    "verified. Each count is the whole process's, every thread's, from its `exec` to its exit, "
    "taken by `count-instructions` in the run its wall clock is: user space only, never scaled. "
    "What the count holds beyond the read — the process's start and exit, the open and the walk "
    "of the file's index — is the same work in both arms of a pair but for the walk's own "
    "CRC32s, which go through the build's check implementation as a block's check does "
    "(`docs/design/decisions.md`, \"D269\")."
)


def _hold_to_build(session: Session, figure: str, specs: Sequence[runspec.RunSpec]) -> int:
    """Every leg's report held to its build and to a whole read of its file,
    and the plaintext the figure's rates are per: the hub's, which every leg
    of the figure reads the same of.

    A leg whose build lost a feature or its `cfg` runs and delivers every
    byte, and would make a pair one build timed twice
    (`image.xzseek_build_problem`); a leg that delivered less than its file
    holds read a different workload from its pair."""
    plaintext: set[int] = set()
    for spec in specs:
        reported = session.reported.get(spec.key(figure), {})
        leg = spec.binary.removeprefix("xzseek:")
        problem = image.xzseek_build_problem(leg, reported)
        if problem is not None and not session.cfg.dry_run:
            raise RuntimeError(f"{spec.label}: {problem}")
        asked = spec.command.removeprefix(shapes.XZSEEK_FAMILY)
        if reported.get("backend") != asked:
            raise RuntimeError(f"{spec.label} asked for `{asked}` and decoded through `{reported.get('backend')}`")
        delivered, holds = int(reported.get("bytes", -1)), int(reported.get("uncompressed", -2))
        if delivered != holds:
            raise RuntimeError(
                f"{spec.label} delivered {delivered} bytes of the {holds} its file holds: "
                "not a whole read of it"
            )
        plaintext.add(holds)
    if len(plaintext) != 1:
        raise RuntimeError(
            f"{figure}'s legs read files of {sorted(plaintext)} plaintext bytes: every bench "
            "fixture holds the same, so a leg read something else"
        )
    return plaintext.pop()


def _counts(session: Session, figure: str, spec: runspec.RunSpec) -> list[int]:
    """One leg's `instructions:u`, which every leg of these figures takes."""
    got = session.get_instructions(figure, spec)
    if not got:
        raise RuntimeError(f"{spec.label} took no `instructions:u`, and the figure counts every leg")
    return got


def _pair_cells(
    session: Session, figure: str, num: runspec.RunSpec, den: runspec.RunSpec
) -> tuple[str, str]:
    """`num` over `den` in wall clock and in `instructions:u`, each **resolved**
    where the two legs' readings do not meet."""
    cells = []
    for read in (session.get, lambda f, s: _counts(session, f, s)):
        a, b = read(figure, num), read(figure, den)
        ratio = formatting.median(a) / formatting.median(b)
        resolved = formatting.resolved_above(a, b) or formatting.resolved_above(b, a)
        cells.append(f"**{ratio:.3f}×**, {'resolved' if resolved else 'unresolved'}")
    return cells[0], cells[1]


def _per_rep_counts(session: Session, figure: str, specs: Sequence[runspec.RunSpec]) -> str:
    """The per-rep counts, beside `_per_rep`'s seconds, in its rep order."""
    lines = [
        f"- {spec.label}: " + ", ".join(f"{v / 1e9:.4f}" for v in _counts(session, figure, spec))
        for spec in specs
    ]
    return "\nPer-rep `instructions:u` (G):\n" + "\n".join(lines) + "\n"


def _leg_row(session: Session, figure: str, spec: runspec.RunSpec, plaintext: int) -> list[str]:
    walls = session.get(figure, spec)
    return [
        spec.label,
        f"{formatting.fmt_median_spread(walls)} · {formatting.fmt_rate(plaintext, formatting.median(walls))}",
        formatting.fmt_instructions(_counts(session, figure, spec)),
    ]


# -- the backend ---------------------------------------------------------------


def _backend_specs() -> list[runspec.RunSpec]:
    return [
        runspec.RunSpec("xzseek:both", "xzseek_hub", f"{shapes.XZSEEK_FAMILY}{b}", "warm", f"`{b}`")
        for b in shapes.XZSEEK_BACKENDS
    ]


def run_xzseek_backend(session: Session) -> str:
    """`xz4rust` against `liblzma`, one build carrying both, over the hub.

    What it decides (`docs/design/decisions.md`, "D227"): which backend
    `pgdt-xz-seek` decodes through by default. **Two runs of one binary**, the
    backend named at run time (D229), so the check implementation, the
    compiler and the file are one across the pair and the ratio is the
    decoder's. **The claim is `xz4rust` over `liblzma`**, what the pure-Rust
    decoder costs a caller who chooses it, read in `instructions:u` and in
    wall clock both, the two having said different things before (the
    backends' IPC differs).

    **Warm alone, five reps**, as `gzseek-backend`: a decode's rate is the
    CPU's. Each leg is held to its build and to a whole read of the hub
    (`_hold_to_build`)."""
    figure = "xzseek-backend"
    specs = _backend_specs()
    session.sweep(figure, specs, session.cfg.reps(5), lambda legs: _hold_to_build(session, figure, legs))
    plaintext = _hold_to_build(session, figure, specs)
    rows = [_leg_row(session, figure, spec, plaintext) for spec in specs]
    base, other = specs
    rows.append([f"{other.label} over {base.label}", *_pair_cells(session, figure, other, base)])
    table = formatting.md_table(["Backend", "Wall clock", "`instructions:u`"], rows)
    compressed = session.input_size("xzseek_hub", "warm")
    notes = (
        "\n\nEach wall-clock cell is the median, its spread and the rate it implies per "
        "plaintext byte; a ratio is resolved where no reading of one leg meets the other's. "
        f"{_INSTRUMENT_NOTE} One binary, {image.XZSEEK_BUILDS['both'].describes}, the backend "
        "named by `--backend`.\n\n"
        f"- `xzseek_hub`, the bench corpus's hub: {formatting._fmt_bytes(compressed)} compressed, "
        f"{formatting._fmt_bytes(plaintext)} of plaintext, 24 MiB blocks, an 8 MiB dictionary, CRC64\n"
    )
    return table + notes + "\n" + prose._per_rep(figure, session, specs) + _per_rep_counts(session, figure, specs)


# -- the check implementation --------------------------------------------------


def _checks_specs() -> list[runspec.RunSpec]:
    return [
        runspec.RunSpec(
            f"xzseek:{leg}",
            name,
            _PURE_SHAPE,
            "warm",
            f"{_CHECK_NAMES[name]}, `check::{image.XZSEEK_BUILDS[leg].checks}`",
        )
        for name, _ in inputs.XZSEEK_INPUTS
        for leg in CHECK_LEGS
    ]


def run_xzseek_checks(session: Session) -> str:
    """`check::safe` against `check::fast`, both decoding through `xz4rust`,
    over one hub-shaped file per check algorithm and a `none` control.

    What it decides (`docs/design/decisions.md`, "D269"): that the default
    build checks through the fast crates and not `crc`. **Two builds**, the
    implementation being chosen by `fast-checks`' absence (D267), and both
    `xz4rust`'s, so the claim is what the delivered unsafe-free configuration
    pays and the pair differs in the check alone. **`none` is the control**:
    both implementations do the same work on a block with no check, so its
    ratio is the figure's own zero, and one far from 1 says the builds differ
    somewhere else, which every other row then measures too.

    **The transferable half is the per-byte cost**: each check's count less
    the control's under the same build, over the plaintext — what the check
    costs a byte at that implementation, whatever the decode around it costs
    (`Figure.subtracts`, the four files one sweep). In `instructions:u`, which
    is what resolves it; the wall clock is in the per-rep readings.

    **Warm alone, five reps.** Each leg is held to its build and to a whole
    read of its file (`_hold_to_build`)."""
    figure = "xzseek-checks"
    specs = _checks_specs()
    session.sweep(figure, specs, session.cfg.reps(5), lambda legs: _hold_to_build(session, figure, legs))
    plaintext = _hold_to_build(session, figure, specs)

    def leg(name: str, which: str) -> runspec.RunSpec:
        return next(s for s in specs if s.input == name and s.binary == f"xzseek:{which}")

    def count(name: str, which: str) -> float:
        return formatting.median(_counts(session, figure, leg(name, which)))

    rows = []
    for name, _ in inputs.XZSEEK_INPUTS:
        fast, safe = (leg(name, which) for which in CHECK_LEGS)
        per_byte = [
            "—"
            if name == CHECK_CONTROL
            else f"{(count(name, which) - count(CHECK_CONTROL, which)) / plaintext:.3f}"
            for which in CHECK_LEGS
        ]
        rows.append([
            _CHECK_NAMES[name],
            formatting.fmt_instructions(_counts(session, figure, fast)),
            formatting.fmt_instructions(_counts(session, figure, safe)),
            _pair_cells(session, figure, safe, fast)[1],
            *per_byte,
        ])
    table = formatting.md_table(
        [
            "Check",
            "`check::fast`",
            "`check::safe`",
            "`safe` over `fast`",
            "Per plaintext byte, `fast`",
            "Per plaintext byte, `safe`",
        ],
        rows,
    )
    notes = (
        "\n\nEach count is the median and spread of the leg's `instructions:u`; a ratio is "
        "resolved where no reading of one leg meets the other's. A per-byte cell is that "
        f"check's count less the `none` control's under the same build, over the "
        f"{formatting._fmt_bytes(plaintext)} of plaintext every file holds: the instructions "
        f"the check costs a byte. {_INSTRUMENT_NOTE} The builds: "
        + "; ".join(f"`{leg_}`, {image.XZSEEK_BUILDS[leg_].describes}" for leg_ in CHECK_LEGS)
        + ".\n\n"
        + "".join(
            f"- `{name}`: the hub's content and geometry, its check {_CHECK_NAMES[name]}, "
            f"{formatting._fmt_bytes(session.input_size(name, 'warm'))} compressed\n"
            for name, _ in inputs.XZSEEK_INPUTS
        )
    )
    return table + notes + "\n" + prose._per_rep(figure, session, specs) + _per_rep_counts(session, figure, specs)


# -- decoder reuse ---------------------------------------------------------------


def _reuse_specs() -> list[runspec.RunSpec]:
    return [
        runspec.RunSpec(
            f"xzseek:{leg}",
            "xzseek_hub",
            _PURE_SHAPE,
            "warm",
            "A decoder a block" if leg == REUSE_LEGS[0] else "One decoder, reset across blocks",
        )
        for leg in REUSE_LEGS
    ]


def run_xzseek_decoder_reuse(session: Session) -> str:
    """The shipped per-block `xz4rust` decoder against one parked and reset
    across blocks, over the hub.

    What it decides (`docs/design/decisions.md`, "D232"; XZ19): whether reuse
    is worth shipping. **Two builds differing in one `cfg`**, each in a target
    dir of its own (`image.ensure_xzseek_binary`), so the pair is the
    decoder's lifetime and nothing else. **The claim is a difference, not a
    ratio**: what a per-block decoder pays is a dictionary's zeroing per
    construction a reuse skips, a small share of the read, which
    `instructions:u` resolves and a wall clock may not. So the table states
    reuse less per-block in counts, its share of the per-block read, and
    whether the two legs' readings meet. **It is the zeroing's user-space half
    alone**: `bench` allocates through glibc, whose dynamic mmap threshold
    decides whether a dictionary is zeroed in user space or by the kernel, out
    of `instructions:u`'s sight (D232), and the notes say so.

    **Warm alone, five reps.** Each leg is held to its build — the reuse leg
    to `decoder: reused` — and to a whole read of the hub
    (`_hold_to_build`)."""
    figure = "xzseek-decoder-reuse"
    specs = _reuse_specs()
    session.sweep(figure, specs, session.cfg.reps(5), lambda legs: _hold_to_build(session, figure, legs))
    plaintext = _hold_to_build(session, figure, specs)
    rows = [_leg_row(session, figure, spec, plaintext) for spec in specs]
    per_block, reused = specs
    a, b = _counts(session, figure, reused), _counts(session, figure, per_block)
    diff = formatting.median(a) - formatting.median(b)
    resolved = formatting.resolved_above(a, b) or formatting.resolved_above(b, a)
    rows.append([
        f"{reused.label}, less {per_block.label.lower()}",
        _pair_cells(session, figure, reused, per_block)[0],
        f"**{diff / 1e6:+.3f} M**, {diff / formatting.median(b):+.4%} of the per-block read, "
        f"{'resolved' if resolved else 'unresolved'}",
    ])
    table = formatting.md_table(["Decoder", "Wall clock", "`instructions:u`"], rows)
    notes = (
        "\n\nEach wall-clock cell is the median, its spread and the rate it implies per "
        "plaintext byte; the last row's is reuse over per-block, and its count the difference "
        "of the two medians. Resolved is where no reading of one leg meets the other's. "
        "The difference is the user-space half of the per-block allocation, never its whole "
        "price: glibc's dynamic mmap threshold decides whether a dictionary is zeroed in user "
        "space or by the kernel, which `instructions:u` does not see "
        "([`decisions.md`](decisions.md), \"D232\"). "
        f"{_INSTRUMENT_NOTE} The builds: "
        + "; ".join(f"`{leg}`, {image.XZSEEK_BUILDS[leg].describes}" for leg in REUSE_LEGS)
        + f", under `RUSTFLAGS={image.XZSEEK_BUILDS[REUSE_LEGS[1]].rustflags}`.\n"
    )
    return table + notes + "\n" + prose._per_rep(figure, session, specs) + _per_rep_counts(session, figure, specs)
