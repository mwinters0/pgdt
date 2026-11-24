#!/usr/bin/env python3
"""Generate a synthetic pg_dump --inserts-shaped data region.

Backs docs/design/measurements.md ("Scan throughput by input shape"): the
large-object region gets a scanner-level fast path (lines skipped unread)
while an `INSERT` run is read at the scanner, every line of it lexed and
tokenized by the tuple reader. This generator produces the input that turns
that asymmetry into a number.

Like generate_large_object_bench.py and generate_perf_data.py, and unlike
generate_fixtures.py, this is *not* a correctness fixture: its output is never
checked against real pg_dump, only shaped closely enough to satisfy this
codebase's own grammar (one `INSERT INTO <table> VALUES (...);` per line,
under an ordinary TOC comment) to measure throughput. Correctness for real
`--inserts` output lives in fixtures/*/edge_cases/inserts.sql, which pg_dump
itself produces.

`--held-every` puts a tuple held past a read chunk among them: every Nth
row's `v_long_text` is a literal of `--held-bytes` made of short lines, so the
scanner holds that tuple from its `(` across every one of them, joining what it
reads a line at a time once the unit passes its chunk
(docs/design/decisions.md, "D173"). Off by default, the default output byte
for byte what it was, so the scan-throughput figures' input is unmoved.

Generated, never committed: point --out somewhere outside the repo (the SSD
volume -- see CLAUDE.local.md) for a real measurement run, or under the
gitignored runs/ directory for routine use.
"""

from __future__ import annotations

import argparse
import random
import uuid as uuid_mod
from datetime import date, datetime, timedelta
from pathlib import Path

TABLE = "public.bench_inserts"

COLUMNS: list[tuple[str, str]] = [
    ("id", "integer"),
    ("v_bigint", "bigint"),
    ("v_numeric", "numeric(20,6)"),
    ("v_date", "date"),
    ("v_timestamp", "timestamp without time zone"),
    ("v_uuid", "uuid"),
    ("v_bool", "boolean"),
    ("v_text", "text"),
    ("v_long_text", "text"),
]

LOREM_WORDS = (
    "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod "
    "tempor incididunt ut labore et dolore magna aliqua enim ad minim veniam "
    "quis nostrud exercitation ullamco laboris nisi aliquip ex ea commodo "
    "consequat duis aute irure in reprehenderit voluptate velit esse cillum "
    "eu fugiat nulla pariatur excepteur sint occaecat cupidatat non proident"
).split()


def lorem(rng: random.Random, n_words: int) -> str:
    return " ".join(rng.choice(LOREM_WORDS) for _ in range(n_words))


def quote(value: str) -> str:
    """pg_dump --inserts emits standard-conforming strings: a single quote is
    doubled, everything else is literal. An apostrophe every so often is the
    point -- it is what the statement accumulator's quote tracker has to
    follow."""
    return "'" + value.replace("'", "''") + "'"


#: How long a held unit's lines are, its newline included: short, so the
#: line-at-a-time join a unit past its chunk takes is crossed as often as a
#: text literal of real prose would cross it.
HELD_LINE_BYTES = 64

#: How many distinct lines a held literal is drawn from: drawn whole rather
#: than word by word, so a gibibyte of them generates in seconds.
HELD_LINE_POOL = 4096


def held_line_pool(rng: random.Random) -> list[str]:
    """`HELD_LINE_POOL` lorem lines, each `HELD_LINE_BYTES` long with its
    newline and holding no quote, so a literal of them is written as is."""
    pool = []
    for _ in range(HELD_LINE_POOL):
        line = lorem(rng, 16)[: HELD_LINE_BYTES - 1].ljust(HELD_LINE_BYTES - 1, ".")
        pool.append(line + "\n")
    return pool


def held_text(rng: random.Random, pool: list[str], held_bytes: int) -> str:
    """A literal's text of about `held_bytes`, whole lines of `pool`: the
    last ends the value without its newline, so the tuple closes on it."""
    lines = rng.choices(pool, k=max(1, held_bytes // HELD_LINE_BYTES))
    return "".join(lines)[:-1]


def random_row(rng: random.Random, row_id: int, long_text: str | None = None) -> str:
    ts = datetime(2000, 1, 1) + timedelta(seconds=rng.randint(0, 60 * 60 * 24 * 365 * 30))
    text = lorem(rng, rng.randint(3, 12))
    if rng.random() < 0.15:
        # An embedded apostrophe, doubled the way pg_dump would.
        text = text.replace(" ", "'s ", 1)
    values = [
        str(row_id),
        str(rng.randint(-(2**63), 2**63 - 1)),
        f"{rng.uniform(-1e12, 1e12):.6f}",
        quote((date(2000, 1, 1) + timedelta(days=rng.randint(0, 365 * 30))).isoformat()),
        quote(ts.strftime("%Y-%m-%d %H:%M:%S.%f")),
        quote(str(uuid_mod.UUID(int=rng.getrandbits(128)))),
        "true" if rng.random() < 0.5 else "false",
        quote(text),
        "NULL" if rng.random() < 0.02 else quote(lorem(rng, rng.randint(15, 40))),
    ]
    if long_text is not None:
        values[-1] = quote(long_text)
    return f"INSERT INTO {TABLE} VALUES ({', '.join(values)});\n"


def generate(
    out: Path, size_bytes: int, seed: int | None, held_every: int = 0, held_bytes: int = 0
) -> None:
    """Write the dump. `held_every` > 0 makes every `held_every`th row's
    `v_long_text` a held unit of `held_bytes` (`held_text`), its lines drawn
    from a pool of their own RNG, so the rows between are the default
    output's own."""
    rng = random.Random(seed)
    held_rng = random.Random(None if seed is None else seed + 1)
    pool = held_line_pool(held_rng) if held_every > 0 else []
    col_decl = ",\n    ".join(f"{name} {typ}" for name, typ in COLUMNS)
    table_name = TABLE.split(".", 1)[1]

    with out.open("w") as f:
        f.write("--\n-- PostgreSQL database dump\n--\n\n")
        f.write("-- Dumped from database version 16.14\n")
        f.write("-- Dumped by pg_dump version 16.14\n\n")
        f.write("SET statement_timeout = 0;\n")
        f.write("SET client_encoding = 'UTF8';\n\n")
        f.write(
            f"--\n-- Name: {table_name}; Type: TABLE; Schema: public; Owner: postgres\n--\n\n"
        )
        f.write(f"CREATE TABLE {TABLE} (\n    {col_decl}\n);\n\n")
        f.write(
            f"--\n-- Data for Name: {table_name}; Type: TABLE DATA; "
            "Schema: public; Owner: postgres\n--\n\n"
        )

        written = 0
        row_id = 0
        while written < size_bytes:
            row_id += 1
            held = held_every > 0 and row_id % held_every == 0
            line = random_row(
                rng, row_id, held_text(held_rng, pool, held_bytes) if held else None
            )
            f.write(line)
            written += len(line)

        # A trailing object past the run, so a scan that lost the run's
        # boundary would still have to find its way back out to classify this.
        f.write("\n--\n-- Name: post_insert_marker; Type: TABLE; Schema: public; Owner: postgres\n--\n\n")
        f.write("CREATE TABLE public.post_insert_marker (id integer);\n")
    print(f"rows: {row_id}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="Output path for the generated dump")
    parser.add_argument(
        "--size-gb",
        type=float,
        default=3.0,
        help="Approximate output size in GiB (default: 3.0, matching the large-object bench)",
    )
    parser.add_argument(
        "--seed", type=int, default=None, help="RNG seed; a seeded run is byte-for-byte reproducible"
    )
    parser.add_argument(
        "--held-every",
        type=int,
        default=0,
        help="Make every Nth row's v_long_text a held unit of --held-bytes of short lines (default: 0, none)",
    )
    parser.add_argument(
        "--held-bytes",
        type=int,
        default=4 * 1024 * 1024,
        help="A held unit's literal length in bytes, past a read chunk (default: 4 MiB)",
    )
    args = parser.parse_args()
    if args.held_every < 0:
        parser.error("--held-every is a row count, 0 for none")

    args.out.parent.mkdir(parents=True, exist_ok=True)
    generate(
        args.out, int(args.size_gb * 1024 * 1024 * 1024), args.seed, args.held_every, args.held_bytes
    )
    print(f"wrote {args.out} ({args.out.stat().st_size / (1024**3):.2f} GiB)")


if __name__ == "__main__":
    main()
