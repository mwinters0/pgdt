"""Paragraphs several figures' tables print: the per-rep readings, the cached query's note, the container."""

from __future__ import annotations

from typing import Sequence
from typing import TYPE_CHECKING

from measurement import formatting
from measurement import shapes

if TYPE_CHECKING:
    from measurement.runspec import RunSpec
    from measurement.timing import Session


# -- nested end to end ------------------------------------------------------


def _cached_query_note(subject: str) -> str:
    """What a query figure's notes say of the cache `subject` reads: the parse's
    flag read from the shape (`shapes.GATHER_STATISTICS`), the rest fixed text."""
    return (
        f"{subject} reads a cache one untimed `pgdt parse` stating `{shapes.GATHER_STATISTICS}` "
        "wrote in the same container, and states `--statistics none`, so no row group is "
        "skipped: its reading carries decoding that cache whole, statistics included, and "
        "no mapping pass.\n"
    )


def container(session: Session, why: str = "") -> str:
    """The figure's container in words: `a 2g container, the register's`, or
    `a 4g container, an apparatus departure from the register's 2g, <why>`.

    Read off the session (`Session.container`) and compared with the
    register's (`Config.memory`) rather than printed from a `shapes`
    constant, so a re-render names the container the sitting's runs were
    given and says whether it departed by the sitting's own register. `why`
    is said only of a departure."""
    memory = session.container()
    if memory == session.cfg.memory:
        return f"a {memory} container, the register's"
    return f"a {memory} container, an apparatus departure from the register's {session.cfg.memory}" + (
        f", {why}" if why else ""
    )


def _per_rep(figure: str, session: Session, specs: Sequence[RunSpec]) -> str:
    lines = [
        f"- {spec.label}: {formatting.fmt_readings(session.get(figure, spec))}" for spec in specs
    ]
    return "Per-rep readings (s):\n" + "\n".join(lines) + "\n"
