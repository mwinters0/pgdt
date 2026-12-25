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
nothing current, so every fixture after a sitting's first costs an image build
that finds nothing to do and a run of the builder finding its corpus current,
then a copy. What
regenerates the copy is `measurement.inputs.input_stamp`, which folds the
crate's sources in (`InputSpec.sources`).

**The builder is built and run in the release image**: built there under its
own memory limit (`BUILD_MEMORY`), as a build on the host is unbounded and can
take the machine with it, and run there under `contained.py`'s limit
(`BUILDER_MEMORY`), the corpus's directory mounted at its own path. So the
image's `xz` writes the corpus, and the corpus's stamp names it. No figure
times the builder, and `xz -T4` given an explicit block size writes the same
bytes however its threads are scheduled (`docs/design/xz-invariants.md`, XZ6).

Generated, never committed. `scripts/measure.py` owns the paths; this script
owns the choice of file.

    cd scripts
    uv run generate_xzseek_bench.py --fixture ratio-19.xz out.xz
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
from collections.abc import Callable, Sequence
from pathlib import Path

import contained
import container_runtime
import release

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


#: The builder's container limit: a fixture's 256 MiB of input and its
#: output held at once, beside `xz -T4`'s four encoders. An estimate, not a
#: measured peak, unlike `BUILD_MEMORY`.
BUILDER_MEMORY = "8g"

#: The builder's build limit: its cold build's `memory.peak` in the image, most
#: of it page cache, with room; refused where the host lacks it
#: (`release.refuse_short`).
BUILD_MEMORY = "1g"

#: Where the image's build of the builder lands, under the state directory
#: `release.run_in_image` mounts.
BUILT = release.STATE / "target" / "release" / PACKAGE


def build_argv(container: Sequence[str], tag: str) -> list[str]:
    """The image run building the crate's builder into `BUILT` under
    `BUILD_MEMORY`, refused where the host lacks it (`release.command_run`)."""
    cargo = ["cargo", "build", "--release", "--locked", "-q", "-p", PACKAGE]
    return release.command_run(container, tag, cargo, memory=BUILD_MEMORY)


def builder_argv(corpus: Path, container: Sequence[str], tag: str) -> list[str]:
    """The crate's builder, run in the image, writing the whole corpus into
    `corpus`."""
    return contained.argv(
        [str(BUILT), "bench", str(corpus)], BUILDER_MEMORY, image=tag, cwd=REPO, container=container
    )


def generate(
    fixture: str,
    out: Path,
    run: Callable[..., object] = subprocess.run,
    container: Sequence[str] | None = None,
    tag: str | None = None,
) -> Path:
    """`fixture` copied to `out`, the corpus built or found current beside it
    first; the copy lands under its own name only once whole. `tag` is the
    release image's, built first when `None` (`release.ensure_image`)."""
    if fixture not in FIXTURES:
        raise ValueError(f"{fixture!r} is no fixture a figure reads: one of {', '.join(FIXTURES)}")
    container = container_runtime.container() if container is None else list(container)
    tag = release.ensure_image(container) if tag is None else tag
    corpus = out.parent / CORPUS_DIR
    # Both exist before a run names them, so the runtime creates neither as root.
    release.prepare_state()
    corpus.mkdir(parents=True, exist_ok=True)
    run(build_argv(container, tag), cwd=REPO, check=True)
    run(builder_argv(corpus, container, tag), cwd=REPO, check=True)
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
