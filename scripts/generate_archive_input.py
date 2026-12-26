#!/usr/bin/env python3
"""The custom archives the archive figure reads: a plain dump
`scripts/measure.py` already generates, loaded into a throwaway PostgreSQL
server and dumped again by `pg_dump --format=custom`.

**`pg_dump` writes them, and nothing here does**, since what a reader's speed
turns on is `pg_dump`'s to choose: a chunk's length differs by method
(`docs/design/postgres-invariants.md`, "I111"), and a writer of our own would
have the figure time our guess at it.

**The rows are held to the source's**: `pg_restore`'s text of the archive's
data is compared with the source's own `COPY` blocks, each statement and row in
order (`ROWS`), and an archive whose rows differ is refused. So an archive and a
compression of the same source hold one plaintext, which is what lets the figure
set the two side by side. **Of the floats only the text's whole length is held**: where two
shortest spellings of one lie equally near it, the server writes the even one
and `generate_perf_data.float_text` the other (`docs/status/deficiencies.md`'s
KD255), one value in as many bytes.

The load is one transaction, so that the server appends each row to a table the
same transaction made: outside one it fills an earlier page's free space, and
`pg_dump` then writes the rows in another order.

**The archive's creation time is overwritten** (`pin_created`): it is the one
thing in the file the clock decides, and a generated input is the same bytes
each time it is generated (`measure.py --verify-additive`). Every other byte is
`pg_dump`'s.

The server is the image's defaults but for what makes loading fast, none of
which reaches a dump: nothing is synced and nothing is vacuumed. It runs in a
container under a memory limit, its data in the container's own layer and gone
with it, on the runtime `PGDT_CONTAINER` names (`container_runtime.py`).

Generated, never committed. `scripts/measure.py` owns the paths; this script
owns the bytes.

    cd scripts
    uv run generate_archive_input.py --from-dump control.sql --method gzip out.dump
    uv run generate_archive_input.py --from-dump control.sql --method zstd out.dump
"""

from __future__ import annotations

import argparse
import os
import shlex
import subprocess
import time
from pathlib import Path

import container_runtime
import generate_perf_data as perf

#: The server and the `pg_dump` that write the archive, the newest major this
#: project reads. **Not `generate_fixtures.ROUTINE_VERSIONS`' pin**, though it
#: began as it: moving this one is a decision about which archive the figure is
#: taken on, and this file is what `measurement.inputs.input_stamp` hashes, so
#: moving it here regenerates the input.
IMAGE = "docker.io/library/postgres:18.7-trixie"

#: Each method and the byte an archive's header names it by
#: (`compression.h`'s `pg_compress_algorithm`), at `pg_dump`'s default level.
METHODS: dict[str, int] = {"gzip": 1, "zstd": 3}

#: What an archive this image's `pg_dump` writes opens with: the magic, the
#: archive's version 1.16.0, the widths of an integer and an offset, and the
#: custom format's number. The method's byte follows, then the creation time.
HEADER = b"PGDMP" + bytes([1, 16, 0, 4, 8, 1])

#: The creation time every archive is given, as `struct tm`'s seven fields in
#: the header's order: second, minute, hour, day, month from 0, year from 1900,
#: daylight saving. 2026-01-01, midnight.
CREATED: tuple[int, ...] = (0, 0, 0, 1, 0, 126, 0)

#: The container's memory. The load streams and the server's buffers are its
#: default, so this is room for page cache and guards the machine.
MEMORY = "4g"

#: The database the source is loaded into.
DATABASE = "bench"

#: The server's settings: a crash loses the container and nothing else.
SETTINGS: tuple[str, ...] = (
    "fsync=off",
    "synchronous_commit=off",
    "full_page_writes=off",
    "wal_level=minimal",
    "max_wal_senders=0",
    "max_wal_size=4GB",
    "autovacuum=off",
)

#: How long the image's entrypoint is given to initialize and end on its server.
READY_SECONDS = 120.0

#: The float columns' places in a row, from 1: the ones whose text the server
#: may spell otherwise than the source.
FLOAT_FIELDS = tuple(n for n, (_, kind) in enumerate(perf.COLUMNS, 1) if kind in ("real", "double precision"))

#: What a dump on standard input holds between each `COPY` and its end, in
#: order: a hash of it without the floats, then its length in bytes with them.
#: **Each command is a member of a pipeline**, so the shell waits for each and
#: `pipefail` sees it fail: a `>(…)` of `tee`'s is no child of the shell's, and
#: its `wait` returns before one has written. The hash comes first, `sha256sum`
#: holding the pipe `wc` reads open until it ends.
ROWS = (
    r"{ { LC_ALL=C sed -n '/^COPY .* FROM stdin;$/,/^\\\.$/p' | tee /dev/fd/3 "
    f"| cut --complement -f{','.join(map(str, FLOAT_FIELDS))} | sha256sum >&4; }} 3>&1 | wc -c; }} 4>&1"
)


def created_field(value: int) -> bytes:
    """One integer as an archive writes it: a sign byte, then its magnitude,
    low byte first (`WriteInt`, `pg_backup_archiver.c`)."""
    return bytes([value < 0]) + abs(value).to_bytes(4, "little")


def pin_created(path: Path, method: str) -> None:
    """Overwrite the creation time of the archive at `path` with `CREATED`,
    refused where the file does not open as `pg_dump` opens an archive of
    `method`, the time then lying elsewhere."""
    opening = HEADER + bytes([METHODS[method]])
    with path.open("r+b") as archive:
        if (got := archive.read(len(opening))) != opening:
            raise SystemExit(f"{path} opens {got.hex()}, where {IMAGE}'s {method} archive opens {opening.hex()}")
        archive.write(b"".join(map(created_field, CREATED)))


class Server:
    """A PostgreSQL server in a container of its own, removed on the way out,
    seeing the source read-only and the output's directory writable."""

    def __init__(self, source: Path, out: Path) -> None:
        self.runtime = container_runtime.container()
        self.name = f"pgdt-archive-input-{os.getpid()}"
        self.mounts = ("-v", f"{source}:/source.sql:ro", "-v", f"{out}:/out")

    def __enter__(self) -> Server:
        settings = [word for setting in SETTINGS for word in ("-c", setting)]
        try:
            subprocess.run(
                [
                    *container_runtime.run_argv(self.runtime), "-d", "--name", self.name, "--network", "none",
                    "--memory", MEMORY, "--memory-swap", MEMORY,
                    "-e", "POSTGRES_HOST_AUTH_METHOD=trust", "-e", f"POSTGRES_DB={DATABASE}",
                    *self.mounts, IMAGE, "postgres", *settings,
                ],
                check=True,
                stdout=subprocess.DEVNULL,
            )  # fmt: skip
            self._wait()
        except BaseException:
            self.remove()
            raise
        return self

    def __exit__(self, *_: object) -> None:
        self.remove()

    def remove(self) -> None:
        subprocess.run([*self.runtime, "rm", "-f", "-v", self.name], capture_output=True)

    def _wait(self) -> None:
        """Until process 1 is the server: the entrypoint initializes under a
        temporary one, which a connection made too early dies with."""
        probe = 'test "$(cat /proc/1/comm)" = postgres && pg_isready -q -U postgres'
        deadline = time.monotonic() + READY_SECONDS
        while time.monotonic() < deadline:
            if subprocess.run([*self.runtime, "exec", self.name, "sh", "-c", probe], capture_output=True).returncode == 0:
                return
            time.sleep(0.5)
        raise SystemExit(f"{IMAGE} did not become ready in {READY_SECONDS:g}s")

    def run(self, script: str) -> str:
        """`script` in the container, as this process's user
        (`container_runtime.exec_user`), so that what it writes is the user's:
        its standard output, or the end of the run where any command of it
        fails."""
        ran = subprocess.run(
            [
                *self.runtime, "exec", "--user", container_runtime.exec_user(self.runtime), "-e", "PGUSER=postgres",
                self.name, "bash", "-c", f"set -euo pipefail; {script}",
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )  # fmt: skip
        if ran.returncode != 0:
            raise SystemExit(f"{IMAGE}: `{script}` exited {ran.returncode}: {ran.stderr.strip()[-2000:]}")
        return ran.stdout


def archive(source: Path, out: Path, method: str) -> None:
    """`source` loaded and dumped as a custom archive of `method` at `out`,
    beside it first and moved into place once its rows are the source's."""
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(out.name + ".partial")
    inside = shlex.quote(f"/out/{tmp.name}")
    try:
        with Server(source.resolve(), out.parent.resolve()) as server:
            server.run(f"psql -X -q --single-transaction -v ON_ERROR_STOP=1 -d {DATABASE} -f /source.sql")
            server.run(f"pg_dump --format=custom --compress={method} --file={inside} {DATABASE}")
            want = server.run(f"cat /source.sql | {ROWS}")
            got = server.run(f"pg_restore --data-only --file=- {inside} | {ROWS}")
        if got != want:
            raise SystemExit(f"the rows of {source}'s archive are not its own: {got.split()}, not {want.split()}")
        pin_created(tmp, method)
        tmp.replace(out)
    finally:
        tmp.unlink(missing_ok=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument(
        "--from-dump",
        type=Path,
        required=True,
        metavar="SOURCE",
        help="the plain dump whose rows are archived, generate_perf_data.py's or generate_split_tables.py's",
    )
    parser.add_argument("--method", choices=sorted(METHODS), required=True, help="pg_dump's --compress")
    parser.add_argument("out", type=Path, help="where the archive goes")
    args = parser.parse_args(argv)
    archive(args.from_dump, args.out, args.method)
    print(f"{args.out}: {args.out.stat().st_size} bytes, {args.method}, by {IMAGE}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
