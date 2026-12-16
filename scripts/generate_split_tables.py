#!/usr/bin/env python3
"""The plaintext the cache's figure reads: an input `scripts/measure.py`
already generates, its one table's rows dealt in file order into several, the
first holding half of them.

**What it is for is a parse that saves its cache more than once.** A mapping
pass saves as a block closes (`docs/design/decisions.md`, "D62"), so over
`control`, one `COPY` block, a compressed file's windows are saved at its end
alone, and what a save partway through a dump copies never shows. A real dump
holds many tables, so `cache-written`'s inputs do.

**The first table keeps the source's name and half its rows**, its repeat
query's table: long enough that the ids the query asks for lie units apart,
which its cost follows. **The rest are equal**, each a save's chance.

**No row is changed, and none is moved**, so every file compressed from this
packs as `control`'s does. Each table is the source's `CREATE TABLE` again under
another name, all of them ahead of the first `COPY` block, where `pg_dump`
writes them.

Generated, never committed. `scripts/measure.py` owns the paths; this script
owns the bytes.

    cd scripts
    uv run generate_split_tables.py --from-dump control.sql --tables 32 out.sql
"""

from __future__ import annotations

import argparse
from collections.abc import Iterable, Iterator
from pathlib import Path

from generate_perf_data import TABLE

#: The source's table as its statements spell it, and what ends a block.
NAME = TABLE.encode()
COPY_OPEN = b"COPY " + NAME + b" "
COPY_END = b"\\.\n"


def table_name(at: int) -> bytes:
    """The `at`th table's name: the source's, then numbered ones."""
    return NAME if at == 0 else NAME + b"_%02d" % at


def split_lines(lines: Iterable[bytes], size: int, tables: int) -> Iterator[bytes]:
    """`lines`, a dump of one `COPY` block of `TABLE` and about `size` bytes,
    as a dump of `tables` tables: the first filled to half of `size`, each
    other to an equal share of the rest, the last taking what is left."""
    if tables < 2:
        raise ValueError(f"{tables} table(s) split nothing")
    lines = iter(lines)
    preamble: list[bytes] = []
    for line in lines:
        if line.startswith(COPY_OPEN):
            copy = line
            break
        preamble.append(line)
    else:
        raise SystemExit(f"the source holds no COPY block of {TABLE}")
    create = b"".join(preamble)
    if create.count(b"CREATE TABLE " + NAME + b" (") != 1 or create.count(b"CREATE ") != 1:
        raise SystemExit(f"the source declares something beside its one table {TABLE}")

    def named(text: bytes, at: int) -> bytes:
        return text.replace(NAME + b" ", table_name(at) + b" ", 1)

    for at in range(tables):
        yield named(create, at)
    share = size // 2 // (tables - 1)
    at, room = 0, size // 2
    yield copy
    for line in lines:
        if line == COPY_END:
            break
        if room <= 0 and at < tables - 1:
            at, room = at + 1, share
            yield COPY_END + b"\n" + named(copy, at)
        yield line
        room -= len(line)
    else:
        raise SystemExit("the source's COPY block never ends")
    if at != tables - 1:
        raise SystemExit(f"the source's rows fill {at + 1} of {tables} tables")
    if any(line.strip() for line in lines):
        raise SystemExit("the source holds something behind its one COPY block")
    yield COPY_END


def split(source: Path, out: Path, tables: int) -> None:
    """`source` split (`split_lines`) at `out`, beside it first and moved into
    place once whole."""
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(out.name + ".partial")
    with source.open("rb") as src, tmp.open("wb") as dst:
        dst.writelines(split_lines(src, source.stat().st_size, tables))
    tmp.replace(out)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument(
        "--from-dump",
        type=Path,
        required=True,
        metavar="SOURCE",
        help="the plain dump of one table whose rows are dealt out, generate_perf_data.py's",
    )
    parser.add_argument("--tables", type=int, required=True, metavar="N", help="how many tables")
    parser.add_argument("out", type=Path, help="where the dump goes")
    args = parser.parse_args(argv)
    split(args.from_dump, args.out, args.tables)
    print(f"{args.out}: {args.out.stat().st_size} bytes, {args.tables} tables")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
