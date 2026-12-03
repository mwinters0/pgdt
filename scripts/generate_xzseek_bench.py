#!/usr/bin/env python3
"""One fixture of `pgdt-xz-seek`'s bench corpus, the `.xz` file an `xzseek-*`
figure of `scripts/measure.py` reads.

**The bytes are the crate's, not this script's.** The corpus is
`pgdt-xz-seek-fixtures bench`'s (`crates/pgdt-xz-seek-fixtures/src/bench.rs`):
256 MiB of synthesized text a fixture, compressed by the system `xz` at a
declared ratio the builder refuses a file for missing, every fixture differing
from the hub in one declared parameter. A second recipe here would be a second
authority on what a figure's input is, so this script runs the crate's builder
and copies out the one file asked for.

**Built once into a directory beside the output, and kept** (`CORPUS_DIR`):
the builder stamps it by its own source and the `xz` that wrote it and rebuilds
nothing current, so every fixture after a sitting's first costs a `cargo run`
of the builder finding its corpus current, then a copy. What
regenerates the copy is `measurement.inputs.input_stamp`, which folds the
crate's sources in (`InputSpec.sources`).

**The builder runs on the host**, as every generator does: no figure times it,
and `xz -T4` given an explicit block size writes the same bytes however its
threads are scheduled (`docs/design/xz-invariants.md`, XZ6).

Generated, never committed. `scripts/measure.py` owns the paths; this script
owns the choice of file.

    cd scripts
    uv run generate_xzseek_bench.py --fixture ratio-19.xz out.xz
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
from collections.abc import Callable
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

#: The package whose `bench` subcommand builds the corpus.
PACKAGE = "pgdt-xz-seek-fixtures"

#: The corpus's directory, beside the output: one per directory the harness
#: generates into, so two input caches never share a stamp.
CORPUS_DIR = "xzseek-bench"

#: The fixtures a figure reads, by the names the crate's `BENCH_FIXTURES`
#: gives them: the hub, and the check axis's other three arms. The block-size
#: and content arms are built beside them and read by no figure; they serve a
#: hand run of the bench's `read-at` shape.
FIXTURES: tuple[str, ...] = ("ratio-19.xz", "check-none.xz", "check-crc32.xz", "check-sha256.xz")


def builder_argv(corpus: Path) -> list[str]:
    """The crate's builder, writing the whole corpus into `corpus`."""
    return ["cargo", "run", "--release", "--locked", "-q", "-p", PACKAGE, "--", "bench", str(corpus)]


def generate(fixture: str, out: Path, run: Callable[..., object] = subprocess.run) -> Path:
    """`fixture` copied to `out`, the corpus built or found current beside it
    first; the copy lands under its own name only once whole."""
    if fixture not in FIXTURES:
        raise ValueError(f"{fixture!r} is no fixture a figure reads: one of {', '.join(FIXTURES)}")
    corpus = out.parent / CORPUS_DIR
    run(builder_argv(corpus), cwd=REPO, check=True)
    partial = out.with_name(out.name + ".partial")
    shutil.copyfile(corpus / fixture, partial)
    partial.replace(out)
    return out


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--fixture", required=True, choices=FIXTURES, help="the bench fixture to copy out")
    parser.add_argument("out", type=Path, help="where the .xz file goes")
    args = parser.parse_args(argv)
    generate(args.fixture, args.out)
    print(f"{args.out}: {args.out.stat().st_size} bytes, the bench corpus's {args.fixture}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
