"""The command shapes: every named shape's in-container shell (`_script`), the parameters each
family's shapes are built from, and the checks holding every shape to the harness's rules -- a
stated worker count, a stated statistics level, a pinned budget."""

from __future__ import annotations

import math
import re
from fractions import Fraction
from typing import Mapping

import generate_perf_data as perf

import generate_long_lines as long_lines
import generate_split_tables as split_tables

from measurement import config
from measurement import inputs
from measurement import memory_model
from measurement import parsing


#: The perf table's columns, split the way the generator writes them: the 16
#: scalars, then the two arrays under `--arrays`, then the composite under
#: `--composite`. Taken from the generator so a rename there reaches the
#: projections below.
_PERF_SCALARS = tuple(name for name, _ in perf.COLUMNS)

_PERF_ARRAYS = tuple(name for name, _ in perf.ARRAY_COLUMNS)

_PERF_COMPOSITE = tuple(name for name, _ in perf.COMPOSITE_COLUMNS)

#: The five projection widths `projection-widths` is taken at, over the
#: `--arrays --composite` file's 19 columns. Every list is a *subsequence* of
#: the file's own column order, so no row introduces a reordering as a second
#: variable, and each is a superset of the row above it -- which is what makes
#: the difference between two adjacent rows the cost of exactly the columns
#: they differ by.
#:
#: Each key is that width's column count, and a test is what holds it so.
#: Writing `len(_PERF_SCALARS)` as the key instead would keep the mapping
#: consistent with itself while quietly renaming the rows the doc's table
#: carries.
PROJECTION_WIDTHS: dict[int, tuple[str, ...]] = {
    0: (),
    1: ("v_smallint",),
    16: _PERF_SCALARS,
    17: _PERF_SCALARS + _PERF_COMPOSITE,
    19: _PERF_SCALARS + _PERF_ARRAYS + _PERF_COMPOSITE,
}


def projection_flags(width: int) -> str:
    """The `pgdt query` flags that ask for one width.

    Zero columns is `--no-columns` rather than an empty repetition of
    `--column`, which is the CLI this phase specifies; every other width
    repeats `--column`, because a comma-separated list cannot express a column
    name containing a comma."""
    if width not in PROJECTION_WIDTHS:
        raise ValueError(f"no projection registered at width {width}")
    names = PROJECTION_WIDTHS[width]
    if not names:
        return "--no-columns"
    return " ".join(f"--column {name}" for name in names)

#: The predicate shapes `predicate-terms` is taken at: a column of the control
#: file, and how many terms are asked against it.
#:
#: **Every term is false for every row, and the terms are OR'd.** `Or`
#: evaluates its children until one is `True`, so an all-false disjunction
#: evaluates every one of them on every row -- and no row survives, so the
#: decode, the Arrow build and the render are identically absent from every
#: row of the table. That is what makes the difference between two rows here
#: the predicate and nothing else. A conjunction would do the opposite: `And`
#: stops at the first non-`True` conjunct, so an N-term one costs what a
#: 1-term one does.
#:
#: **Two depths, because what a shared split would remove is the walk.**
#: `ResolvedTerm::eval` takes its field through the row's shared `RowSplit`,
#: which walks from the front of the row once, as far as the deepest term
#: asks -- so terms against the control's thirteenth column walk thirteen
#: fields and terms against its first walk one, whatever their count. `v_bool` is the deep column rather than the last one because the two
#: depths must differ by the walk and not by what decoding the field costs,
#: and its values are one byte; `v_escaped` and `v_long_text` are the two the
#: row order otherwise recommends and both are the wrong shape for that.
PREDICATE_SHAPES: dict[str, tuple[str, int]] = {
    "deep-1": ("v_bool", 1),
    "deep-2": ("v_bool", 2),
    "deep-3": ("v_bool", 3),
    "deep-5": ("v_bool", 5),
    "shallow-5": ("id", 5),
    "shallow-1": ("id", 1),
}


def predicate_expr(shape: str) -> str:
    """The `--where` expression one shape asks for.

    Distinct literals rather than one repeated, so the tree really is N terms:
    nothing folds two terms (`decisions.md`, "Predicates"), but a table
    whose rows differ only in how often one term is repeated invites the
    reader to wonder."""
    if shape not in PREDICATE_SHAPES:
        raise ValueError(f"no predicate registered as {shape!r}")
    column, terms = PREDICATE_SHAPES[shape]
    if terms < 1:
        raise ValueError(f"predicate {shape!r} asks for no terms")
    return " OR ".join(f"{column}=zzz{i}" for i in range(1, terms + 1))

#: The read chunk sizes `chunk-size` is taken at, in bytes, smallest first.
#: `1 << 20` is the shipped default (`pgdt_io::SCAN_CHUNK_DEFAULT_SIZE_BYTES`) and every
#: other row is read against it.
#:
#: **The range brackets the read path's own buffer-pool ceiling.** 8 MiB is
#: the largest buffer `source::pool::BufferPool::give` keeps for a length nobody
#: announced; a read loop announces its chunk size, so a 16 MiB chunk is
#: pooled like the rest. The 16 MiB row is in the table on purpose either way:
#: a sweep that stopped at the ceiling would leave a reader to assume the curve
#: continues, and this row is what says whether it does.
CHUNK_SIZES: tuple[int, ...] = (64 << 10, 256 << 10, 1 << 20, 4 << 20, 8 << 20, 16 << 20)

#: The worker counts `xz-decode-scaling` is taken at, and the row order of its
#: table. One is the probe this figure replaces; 24 is every hardware thread on
#: the recorded apparatus; 12 is its physical cores, which is where SMT stops
#: adding a core and starts sharing one.
DECODE_WORKERS: tuple[int, ...] = (1, 2, 4, 8, 12, 16, 24)

#: The `inflate-throughput` figure's command family: one serial inflate of a
#: whole gzip member by the `gzip-inflate` instrument, a shape a backend.
INFLATE_FAMILY = "inflate-"

#: The deflate backends that figure is taken over, in its table's row order,
#: each spelled as the instrument's `--backend` spells it, zlib-ng first as
#: the reference `pgdt-gzip-seek`'s throughput floor is stated against
#: (`docs/design/decisions.md`, "D127").
INFLATE_BACKENDS: tuple[str, ...] = ("zlib-ng", "zlib-rs", "miniz-oxide")

#: Every inflate shape, `INFLATE_FAMILY` and a backend.
INFLATE_SHAPES: tuple[str, ...] = tuple(f"{INFLATE_FAMILY}{b}" for b in INFLATE_BACKENDS)

#: The `gzseek-backend` figure's command family: `pgdt-gzip-seek`'s `gz_read`
#: example over one gzip member, a shape a stage and an engine.
GZSEEK_FAMILY = "gzseek-"

#: The engines `pgdt-gzip-seek` builds over, each spelled as the crate's feature, in
#: the table's row order, **the crate's default first** — `crates/pgdt-gzip-seek/
#: Cargo.toml`'s `default`, which a test holds this to.
GZSEEK_ENGINES: tuple[str, ...] = ("zlib-rs", "zlib-ng", "zlib")

#: The instrument's `--shape`s: the checkpointing first pass alone, and that
#: pass followed by every pallet decoded alone from its checkpoint.
# M404: the shape "units" here is a pallet's, kept until `gzseek-backend`'s next sitting renames it.
GZSEEK_STAGES: tuple[str, ...] = ("forward", "units")

#: Every `pgdt-gzip-seek` shape, `GZSEEK_FAMILY`, a stage and an engine.
GZSEEK_SHAPES: tuple[str, ...] = tuple(
    f"{GZSEEK_FAMILY}{stage}-{engine}" for engine in GZSEEK_ENGINES for stage in GZSEEK_STAGES
)

#: The checkpoint spacing the backend figure reads every engine at. **Not the
#: spacing that ships**, which `gzseek-spacing` set on the engine this one
#: picked (`docs/design/decisions.md`, "D113"): one within xz's block sizes,
#: so each engine's per-pallet fixed cost is in its `units` rows at a count the
#: shipped spacing could give, and the decoder stops at every block's end
#: whatever the spacing (`crates/pgdt-gzip-seek/src/forward.rs`).
GZSEEK_SPACING = 32 * config.MIB

#: The `gzseek-spacing` figure's command family: `pgdt-gzip-seek`'s `gz_read`
#: example on the engine that ships, a shape a stage and a spacing in MiB.
GZSPACING_FAMILY = "gzspacing-"

#: Its `--shape`s: the first pass alone; that pass and every pallet begun and
#: brought to its first plaintext byte, whose excess over the first is a
#: resume's fixed cost times the pallet count; and that pass and every pallet
#: decoded whole.
# M404: the shape "units" here is a pallet's, kept until `gzseek-spacing`'s next sitting renames it.
GZSPACING_STAGES: tuple[str, ...] = ("forward", "starts", "units")

#: The candidate spacings, in MiB of plaintext, and the table's row order:
#: powers of two across xz's block sizes — from the 1 MiB floor of `xz -T`'s
#: default block (three times the dictionary, at least 1 MiB: `xz(1)`,
#: `--block-size`) through the 24 and 128 MiB blocks the xz figures read —
#: since the spacing also sets the pallet a decode begins at, the parcel a
#: slot holds and the partition grain (`docs/design/decisions.md`, "D113"). The smallest is
#: where a resume's fixed cost is multiplied most, so it is the row that
#: resolves it.
GZSPACING_MIB: tuple[int, ...] = (1, 2, 4, 8, 16, 32, 64, 128)

#: Every spacing shape, `GZSPACING_FAMILY`, a stage and a spacing.
GZSPACING_SHAPES: tuple[str, ...] = tuple(
    f"{GZSPACING_FAMILY}{stage}-{mib}" for mib in GZSPACING_MIB for stage in GZSPACING_STAGES
)

#: The `xzseek-*` figures' command family: `pgdt-xz-seek-harness`'s `bench`,
#: its `read-all` shape — every byte of one `.xz` file through `read_at`, one
#: thread — at a backend the shape names, `--backend` spelled as the binary
#: spells it. Which check implementation and decoder lifetime a leg runs is
#: its build's (`measurement.builds.image.XZSEEK_BUILDS`), never its argv.
XZSEEK_FAMILY = "xzseek-read-all-"

#: The backends a `read-all` names, `pgdt-xz-seek`'s default first
#: (`docs/design/decisions.md`, "D227").
XZSEEK_BACKENDS: tuple[str, ...] = ("liblzma", "xz4rust")

#: Every `bench` shape, `XZSEEK_FAMILY` and a backend.
XZSEEK_SHAPES: tuple[str, ...] = tuple(f"{XZSEEK_FAMILY}{b}" for b in XZSEEK_BACKENDS)

#: The `gzip-first-pass` figure's command family: `pgdt parse` of a single
#: gzip member, its first pass, at a worker count its own axis carries
#: (`GZPASS_JOBS`) under `GZPASS_BUDGET`. **Not a `JOBS_AXIS` family**, whose
#: counts and budget are the `parallel-*` figures': exempted from `SWEEP_JOBS`
#: by its own prefix, as the decode instrument's is, and still stating its
#: count.
GZPASS_FAMILY = "parse-gzpass-jobs-"

#: The `frame-first-pass` figure's command: `pgdt parse` of a zstd or lz4
#: frame, its first pass, at `SWEEP_JOBS`, the one worker a frame recommends,
#: under `GZPASS_BUDGET`. That allowance is the `first-pass-thread` record's,
#: so each cell is that record's reader's-thread leg at one worker; a count past
#: one times the same serial pass (`docs/design/decisions.md`, "D295").
FRAME_PASS = "parse-frame"

#: The `first-parse-readers` figure's command family, `<family><jobs>`: `pgdt
#: parse` of a dump no cache precedes, gathering statistics as a default parse
#: does (`GATHER_STATISTICS`), at a count of `FIRST_PARSE_JOBS` under
#: `GZPASS_BUDGET`. `GZPASS_FAMILY`'s shape but for the statistics, which are
#: what a second reader has to share: a scan gathering none is one reader's
#: work. Exempted from `SWEEP_JOBS` by its own prefix, as that is.
FIRST_PARSE_FAMILY = "parse-first-jobs-"

#: The `gzip-resident` figure's command family: `pgdt parse` of a gzip file
#: under the peak-resident wrapper, at a count its own axis carries
#: (`GZIP_RSS_JOBS`) under `GZPASS_BUDGET`. `parallel-peak-rss`'s shape over
#: gzip, but for the budget, which is why it is a family of its own rather
#: than that figure's `JOBS_AXIS` rows: exempted from `SWEEP_JOBS` by its own
#: prefix, as `GZPASS_FAMILY` is.
GZRSS_FAMILY = "parse-gzrss-jobs-"

#: `GZRSS_FAMILY`'s first pass gathering statistics, as a default parse does:
#: `FIRST_PARSE_FAMILY`'s shape under the peak-resident wrapper, at
#: `GZIP_RSS_JOBS`. Exempted from `SWEEP_JOBS` as that is.
GZRSS_DATA = "parse-gzrss-data-jobs-"

#: `gzip-resident`'s third family, `<family><jobs>`: a strict parse over the
#: complete cache an untimed metadata-level parse of the member wrote ahead of
#: it, `ZRSS_PARCEL`'s shape over gzip at `GZIP_RSS_JOBS`, so a read over a
#: finished index where `GZRSS_FAMILY`'s of one member is its first pass.
#: Exempted from `SWEEP_JOBS` as that is.
GZRSS_PARCEL = "parse-gzrss-parcel-"

#: The `zstd-resident` figure's command families, under the peak-resident
#: wrapper: `ZRSS_PASS`, a frame's first pass at one worker, what a frame's
#: `parse` is with no cache; `ZRSS_PARCEL`, `<family><jobs>`, a strict parse
#: over the cache an untimed metadata-level parse wrote ahead of it, the parcel path
#: (`backfill-reread`'s shape), at `ZRSS_PARCEL_JOBS`; `ZRSS_SHARE`, the same
#: over a cache placed within `ZRSS_BINDING_SHARE`; and `ZRSS_LONG`, the same
#: at `ZRSS_LONG_JOBS`; each under `GZPASS_BUDGET`. Each its own prefix, the
#: last three exempted from `SWEEP_JOBS` as `GZRSS_FAMILY` is.
ZRSS_PASS = "parse-zrss-pass"

#: `zstd-resident`'s first pass gathering statistics, as a default parse does,
#: `<family><jobs>`: `GZRSS_DATA`'s shape at `ZRSS_DATA_JOBS`. A family beside
#: `ZRSS_PASS`, whose pass gathers nothing and so is one reader's at any count.
#: Exempted from `SWEEP_JOBS` as `GZRSS_FAMILY` is.
ZRSS_DATA = "parse-zrss-data-jobs-"

#: `zstd-resident`'s resumed pass: `ZRSS_PASS` timed over the cache
#: `ZRSS_STOPPED` untimed builders of the same `parse` left, each stopped past
#: the first window it placed itself (`stopped_builder`) and the next resuming
#: it, so the timed run resumes a first pass inside the frame, a closed pallet
#: at least between the one its scan restarts in and its frontier.
ZRSS_RESUMED = "parse-zrss-resumed"

#: How many stopped builders run before the resumed pass, so the checkpoint it
#: resumes at, at least: each places one window or more past the checkpoint
#: it began at. One resumed earlier had a builder stopped before it placed
#: any, which the figure refuses (`zstd_resident.cell_problems`).
ZRSS_STOPPED = 2

#: `zstd-resident`'s cold query: `pgdt query` of the `long` frame's first
#: table with no cache before it, at `SWEEP_JOBS`, under `GZPASS_BUDGET`, its
#: plan reading one narrow field (`projection_flags(1)`). The settle stops at
#: the table's end with a table still ahead, so the replay reads the table's
#: pallets behind the pass's frontier, moving between pallets there as the resumed
#: pass alone does besides.
#: **One field read**, so its
#: reader holds a batch's lines against the span it is billed
#: (`docs/design/decisions.md`, "D84"), which a plan reading none never holds;
#: every row fits its chunk, so no line is billed past it ("D160").
ZRSS_COLD = "query-zrss-cold"

ZRSS_PARCEL = "parse-zrss-parcel-"

ZRSS_SHARE = "parse-zrss-share-"

ZRSS_LONG = "parse-zrss-long-"

#: The checkpoint budget `ZRSS_SHARE`'s cache is placed within: one a default
#: zstd frame's windows are well past (`cache-written`), so its pallets run
#: past a parcel, which `zstd_resident.binding_problem` holds the sitting's
#: own placement to. Low enough that a pallet runs past two, so a reader starts
#: in its middle: nothing checks that, `runs/p55.6-probe-2pct/` having read it.
#: Any share that binds tests that a charge does not turn on the share, so none
#: need bind at the default's.
ZRSS_BINDING_SHARE = "2%"

#: The `long-line-resident` figure's command family, `<family><pass>-<jobs>`:
#: one pass over a cluster of long lines under the peak-resident wrapper, at a
#: count of `LONG_LINE_JOBS`, under `long_line_allowance`. Its own
#: prefix, exempted from `SWEEP_JOBS` as `GZRSS_FAMILY` is, its counts being
#: its axis; a gathering family (`GATHERING_FAMILIES`), a default parse being
#: one of its passes.
LONG_RSS_FAMILY = "long-rss-"

#: `long-line-resident`'s instrument legs, `<family><pass>`: a query or filter
#: pass of `LONG_LINE_PLANNED` on the introspection build, once at
#: `SWEEP_JOBS`, stating no allowance, read for the factor its plan settled
#: (`planned_factor`, `crates/pgdt/src/introspect.rs`) and never for a
#: resident. A gathering family as `LONG_RSS_FAMILY` is, its builder the same.
LONG_FACTOR_FAMILY = "long-factor-"

#: The passes, in the table's column order, each with what its column is
#: called: a parse at the data level, the request stated as every gathering
#: figure states it (`GATHER_STATISTICS`); the same parse told to check every
#: field (`--postgres-invalid-values strict`); a query decoding every value,
#: the provider's (`long_line_invocation`); and `pgdt query`'s ordering filter
#: over the long column, whose key only the library's semantics hold, the
#: provider comparing as DataFusion does (`long_line_filter`).
LONG_LINE_PASSES: tuple[tuple[str, str], ...] = (
    ("parse", "default parse"),
    ("strict", "strict parse"),
    ("query", "query"),
    ("filter", "ordering filter"),
)

#: The passes a query's factor is planned by, each read off the instrument
#: (`LONG_FACTOR_FAMILY`).
LONG_LINE_PLANNED: tuple[str, ...] = ("query", "filter")

#: The counts each pass is read at: the serial path and the optimization
#: baseline (`roadmap.md`, "Four workers is the optimization baseline;
#: twenty-four is the guard"), as the phase's spec names them.
LONG_LINE_JOBS: tuple[int, ...] = (1, 4)

#: The figure's container. **Headroom, not a contract**: a held
#: line draws on the ledger (`docs/design/decisions.md`, "D157"), whose room
#: `long_line_allowance` states wide enough that none waits, and no leg is held
#: to that allowance or has a gate twin. **Held under
#: `contained.MAX_FRACTION` of the machine** (`memory_preflight`), the one
#: ceiling every leg's resident set must fit.
LONG_LINE_MEMORY = "15g"

#: What a `long-line-resident` timed leg's shape states for `--memory` and
#: `pgdump.memory`, replaced by its spec's own allowance as it runs
#: (`RunSpec.allowance`): the number is the sitting's, sized from the factors
#: its instrument legs read (`long_line_allowance`), so no shape restates one.
ALLOWANCE_SLOT = "@allowance@"


def long_line_passes(kind: str) -> tuple[str, ...]:
    """The passes `kind` is read by: the two parses and the query, or for a
    term's kind (`LONG_LINE_TERM_KINDS`) the one holding its term — the
    provider's query over an array, the ordering filter over `jsonb`."""
    if kind not in long_lines.KINDS:
        raise ValueError(f"{kind!r} is no value kind of long-line-resident")
    if kind == "jsonb":
        return ("filter",)
    if kind in inputs.LONG_LINE_TERM_KINDS:
        return ("query",)
    return ("parse", "strict", "query")


def long_line_jobs(kind: str, length: str) -> tuple[int, ...]:
    """The counts a line of `length` is read at: `LONG_LINE_JOBS`, or one
    alone for a length in `LONG_LINE_SERIAL_ONLY` or a term's kind
    (`LONG_LINE_TERM_KINDS`)."""
    if length not in inputs.long_line_lengths(kind):
        raise ValueError(f"{length!r} is no line length of long-line-resident's {kind}")
    if length in inputs.LONG_LINE_SERIAL_ONLY or kind in inputs.LONG_LINE_TERM_KINDS:
        return (1,)
    return LONG_LINE_JOBS


#: The most an `INSERT` run's row is, as a multiple of its tuple, which a
#: held unit's row is charged at beside it (`pgdt_dump`'s `RUN_ROW_FACTOR`;
#: `docs/design/decisions.md`, "D187").
RUN_ROW_FACTOR = 2


def long_line_allowance(factors: Mapping[str, Fraction]) -> int:
    """The `--memory` and `pgdump.memory` every `long-line-resident` timed leg
    states: `PARALLEL_BUDGET`'s readers, plus the widest leg's lines held at
    once at its charge — a line a worker, at every length and count the figure
    reads its kind at.

    **A charge is the ledger's** (`docs/design/decisions.md`, "D154",
    "D158"): a query's or a filter's its line once plus its kind's factor,
    `factors` holding each planned kind's as its instrument leg read it
    (`LONG_FACTOR_FAMILY`); a parse's at most its line — over a `COPY` kind it
    streams its line and draws only for the scalar text it collects. An
    `INSERT` run's unit is charged whole, as a line ("D164", "D173"), with
    its row at `RUN_ROW_FACTOR` times it, read as the line is: a parse's
    alone, a query's at one plus its factor ("D187"). So **it is sized from
    the largest factor, read rather than restated**.

    **Sized off the cluster so that it never binds on the lines.** An
    allowance with nothing for the lines — `PARALLEL_BUDGET`'s alone — leaves
    four 512 MiB lines past what its carve leaves, and the figure would price
    waiting and parking, which the floor's tests and the acceptance's hand run
    own, rather than the charge factors. **One allowance for every leg, stated
    on both takes**, so the two differ by the code alone where the factors do
    not move, and two lengths of one pass differ by the line alone."""
    held = Fraction(0)
    for kind in long_lines.KINDS:
        for name in long_line_passes(kind):
            if name in LONG_LINE_PLANNED and kind not in factors:
                raise ValueError(f"no factor was read for {kind}'s {name}")
            charge = 1 + factors[kind] if name in LONG_LINE_PLANNED else Fraction(1)
            if kind == "insert":
                charge = 1 + RUN_ROW_FACTOR * charge
            for length in inputs.long_line_lengths(kind):
                for jobs in long_line_jobs(kind, length):
                    held = max(held, jobs * charge * inputs.long_line_bytes(length))
    return memory_model.stated_allowance(PARALLEL_BUDGET + math.ceil(held))

#: This machine's hardware threads and physical cores, which the figure's
#: rows are named by and `gzpass_topology_problem` holds the machine to
#: before a reading: written down rather than read, so a table names the
#: counts it was taken at, and refused on any other machine rather than
#: retaken at counts that mean something else there.
GZPASS_LOGICAL = 24

GZPASS_PHYSICAL = 12

#: The `--jobs` the figure is taken at, and its table's row order: the serial
#: pass, the optimization baseline (`roadmap.md`, "Four workers is the
#: optimization baseline; twenty-four is the guard"), the physical count, the
#: logical count less one and the logical count. **The upper two are the
#: challengers the default, the physical count, is read against**
#: (`gzpass_outcome`), and the lower of them the falsifier naming the cost they add
#: (`docs/design/decisions.md`, "D2"): `--jobs` counts the
#: frontier and not the scan's thread, so at the logical count less one the
#: process runs no more threads than there are CPUs.
GZPASS_JOBS: tuple[int, ...] = (1, 4, GZPASS_PHYSICAL, GZPASS_LOGICAL - 1, GZPASS_LOGICAL)

#: The `--jobs` `first-parse-readers` is taken at, and its table's row order:
#: one reader, the optimization baseline, the physical count, a gzip first
#: pass's recommendation, and the guard, every hardware thread.
FIRST_PARSE_JOBS: tuple[int, ...] = (1, 4, GZPASS_PHYSICAL, GZPASS_LOGICAL)

#: The read-buffer budget every leg of `gzip-first-pass`, `gzip-resident` and
#: `first-parse-readers` states (`stated_allowance`), and so a first pass's
#: allowance: one that affords the widest row what a gzip first pass gathering
#: statistics holds, its tasks beside its parcels, at either reach length under
#: `margin_allowance` as well as under the budget, which `PARALLEL_BUDGET` does
#: not. A row whose run resolves another count refuses its figure.
GZPASS_BUDGET = 5 << 30

#: The `--jobs` values the two `parallel-*` figures are taken at, and the row
#: order of their tables.
#:
#: **The same counts as `DECODE_WORKERS`, deliberately.** The decode figure is
#: the floor these two are read against — it says what the decoder alone does
#: with N workers — so a row of one that has no counterpart in the other would
#: be a comparison nobody can make. The endpoints carry the same meaning here:
#: 1 is the serial path this project ships, 12 is the machine's physical cores,
#: 24 is every hardware thread.
#:
#: **A `parse` leg's leader runs no more readers than `PARSE_READER_CAP`
#: states** for its input, where it states any, so the rows above it keep that
#: arrangement in the table. A plain leg's chunk pool seats each reader it
#: announces, `POOL_DEPTH` the floor, and the interior split grants `MayWait`,
#: so a reader waits only for a slot the budget does not afford
#: (`docs/design/decisions.md`, "D4", "D5").
PARALLEL_JOBS: tuple[int, ...] = (1, 2, 4, 8, 12, 16, 24)

#: The row every other parallel row is a ratio against: `--jobs 1`, which the
#: CLI turns into `Parallelism::Serial` — the serial code path this project
#: ships, not a pool of one.
PARALLEL_BASELINE = 1

#: `parallel-scan-throughput`'s row stating no `--jobs` in a `parse` column:
#: a `parse-jobs-<n>` row's argv with `--jobs` left out and `--memory` kept,
#: so the count is the source's recommendation — over a plain file a ceiling
#: its mapping pass probes up to, over a compressed one D2's count
#: (`docs/design/decisions.md`, "D2", "D201"). **It states no count on
#: purpose**: its reading is what the default reads a block at, which a
#: stated count would replace. `worker_count_problems` and
#: `pinned_count_problems` exempt it by name (`_UNSTATED_JOBS`), and
#: `unstated_jobs_problems` holds it to stating the allowance and no count.
PARALLEL_UNSTATED = "parse-unstated-jobs"

#: `parallel-scan-throughput`'s row stating no `target_partitions` in a
#: provider column: `PARALLEL_SCAN_PREBUILT`'s query, the allowance kept, so
#: the count is the session's own, the CPUs DataFusion is given, which the
#: provider asks for on any device (`KD112`). **It states no count on
#: purpose**, as `PARALLEL_UNSTATED` does, and is exempt beside it
#: (`_UNSTATED_JOBS`); the count it ran at is read back outside the timer,
#: from a fresh session's `SHOW` in the same container under the same
#: environment (`TARGET_PARTITIONS_ANSWER`), never computed by the harness.
PARALLEL_SCAN_UNSTATED = "dfcli-query-typed-prebuilt-unstated-partitions"

#: The command-shape families whose worker count is a figure's **axis** rather
#: than the apparatus's constant, spelled as the prefixes `_script` dispatches
#: on. Each but the prebuilt provider's is an existing shape's name with
#: `-jobs-<n>` appended, so the shape a parallel row measures is nameable as
#: "the warm throughput table's row, under N workers"; the prebuilt one names
#: the provider's query over a cache built for it.
#:
#: Declared as a constant because three things read it and a fourth would
#: otherwise have to guess: `_script` dispatches on it, `command_shapes`
#: enumerates it, and `pinned_count_problems` exempts it from `SWEEP_JOBS` —
#: beside the decode instrument's `decode-` shapes, the reserve figure's two
#: stated families (`RESERVE_JOBS`) and its flagless one, each by its own
#: prefix. A family added to `_script` and not here states a count nothing
#: reconciles.
#:
#: **The provider families' count is `target_partitions`, not `--jobs`**
#: (`PARALLEL_SCAN`, `PARALLEL_SCAN_PREBUILT`): their rows run `pgdt sql`, and
#: the `--jobs` their untimed builder states is `SWEEP_JOBS` on every row.
JOBS_AXIS: tuple[str, ...] = (
    "parse-jobs-",
    "parse-rss-jobs-",
    "dfcli-query-typed-jobs-",
    "dfcli-query-typed-prebuilt-jobs-",
)

#: The provider family's shape, `JOBS_AXIS`' third prefix less its `-jobs-`.
#: **Unsuffixed, it is a shape of its own**: the same query at `SWEEP_JOBS`
#: partitions, stating no allowance, as `parse` is `parse-jobs-<n>` at the
#: apparatus's count (`typed_scan_invocation`).
PARALLEL_SCAN = "dfcli-query-typed"

#: The same query over a cache built **in a container of its own** ahead of the
#: sweep (`Session.prebuild`), `JOBS_AXIS`' fourth prefix less its `-jobs-`:
#: the timed container mounts that cache read-only where `--source` looks for it
#: and runs no builder.
#:
#: **A cold leg cannot build its cache in the timed container**, as
#: `PARALLEL_SCAN` does: the regime drops the page cache before the container
#: starts, and a builder there reads the whole dump back in before the timer,
#: so the query would read it warm under a cold heading. Built once a sitting
#: rather than once a rep, so each rep's drop leaves both the dump and the
#: cache to come off the device. What stands in for the `&&` that keeps a
#: failed builder from timing a cold map is the provider itself: `pgdt sql`
#: refuses a dump with no complete cache beside it rather than mapping it.
#:
#: *Rejected: evicting the dump inside the container after the builder*, by
#: `posix_fadvise(DONTNEED)` (`dd iflag=nocache`): it is a second eviction
#: mechanism beside the regime's `drop_caches`, scoped to the files it names,
#: so whatever else the builder pulled in stays warm and nothing says so.
PARALLEL_SCAN_PREBUILT = "dfcli-query-typed-prebuilt"

#: The **read-buffer budget** every row of both `parallel-*` figures runs at,
#: stated as the `--memory` allowance that leaves it (`stated_allowance`).
#:
#: **One value for every row, because the axis is the worker count.** A budget
#: that grew with `--jobs` would make each row a different apparatus, and the
#: table's ratios would be over two variables at once.
#:
#: **2 GiB, because it must admit the widest row's partitions over 24 MiB
#: blocks.** A parcel-decoding `CompressedFileSource` charges each reader its parcel, the
#: chunk buffer and the decoder's own retention
#: (`pgdt_xz_seek::Reader::decode_footprint`, 9,471,776 B on this shape's 8 MiB
#: dictionary), and the readers together the parcel pool's retention list,
#: `(POOL_DEPTH.max(workers) − 1)` parcels (`WorkerMemory`) — so 24 workers over
#: 24 MiB blocks want `24 x 34.03 + 23 x 24 MiB` = 1.34 GiB, and 24 over 128 MiB
#: blocks want 6.1 GiB, past this; the 128 MiB leg
#: is bound by its own block size and says so, which is the whole point of
#: taking `parallel-peak-rss` at two of them. Below this the widest rows would be silently clamped by
#: `worker_count`, and a clamped row is a lower count wearing a higher label.
#:
#: **`--jobs 1` states it too**: `Parallelism::workers(1, _)` is `Serial`
#: carrying the budget, so the baseline row runs one parcel-decoding reader at
#: this budget rather than the streaming fallback, and a speedup is a speedup
#: over that. Each table says so.
#:
#: **A budget clamp and a library ceiling are not the same kind of thing,
#: which is why the table would annotate one and sizes around the other.**
#: Both deliver fewer workers than a row's label asks for; no pool's depth
#: clamps a row today, a plain chunk pool seating every reader it announces
#: (`docs/design/decisions.md`, "D4"). The difference is whose ceiling it is.
#: `POOL_DEPTH` is the shipped library's own, so a reader of the published
#: figure meets it too and the annotated row states a real property of the
#: thing measured. This constant is the *harness's* choice; a row clamped by it
#: publishes an apparatus decision wearing a library ceiling's clothes, and
#: nothing in the table distinguishes the two. So the annotation that suffices
#: for `POOL_DEPTH` does not discharge a budget clamp — the budget is sized so
#: that the clamp does not happen, and where it does in
#: `parallel-scan-throughput`, the cell states the readers it ran and the run
#: is held to them.
#:
#: **It does in one row there**, a `parse` of `control_xz` at twenty-four
#: (`PARSE_READER_CAP`): the margin's ceiling under this allowance seats
#: twenty-four parcel readers and is short of the read chunk a parse is billed
#: besides. `parallel-peak-rss` runs that row at the same count, its cell
#: saying nothing. *Rejected:* a budget that holds it, which moves every other
#: row of both figures, and every figure stating this one, for one reader.
PARALLEL_BUDGET = 2 << 30

#: The readers the leader actually runs on a `parse` leg of
#: `parallel-scan-throughput`, keyed by input — `pgdt_mapping`'s
#: `interior::arrange`, `worker_count` over the source's advice — **where it
#: runs fewer than the row asks for inside `PARALLEL_JOBS`**; a leg absent
#: from this dict is never cut short there. The row states it per cell, as
#: `figures.parallel.QUERY_SUBSTREAM_CAP`'s do, and **each row's last rep is
#: held to it** (`figures.parallel.parse_reader_problems`): a row above the cap must
#: say `scan arrangement` at the cap, and every other row of a `parse` leg
#: must say nothing.
#:
#: **Hand-computed, for `QUERY_SUBSTREAM_CAP`'s reason**, and here rather
#: than beside it so a dry run's stand-in reports it (`figures.stand_ins`),
#: against the arithmetic it names:
#:  plain:   the source's advice bills a reader the one read chunk it
#:           holds, apart from the piece its window is cut in ("D8") — `1 MiB`
#:           at the shipped chunk — solved against the stated budget
#:           (`docs/design/decisions.md`, "D83"), far past the top of
#:           the axis, so no entry. A `COPY` block's interior and an `INSERT`
#:           run's are both cut by `arrange` (`docs/design/decisions.md`,
#:           "D199"), so both plain inputs are read alike.
#:  `.xz`:   solved against the stated allowance as `QUERY_SUBSTREAM_CAP`'s
#:           is, and billed once, besides, the last line of a piece out past
#:           the width (`docs/design/decisions.md`, "D340"), a read chunk:
#:           `24 x 34.03 + 23 x 24 + 1 MiB` = `1,369.8 MiB` against
#:           `1,369.6`, so twenty-three are seated where twenty-four are
#:           asked for (`figures.test_parallel.ParseReaders`).
PARSE_READER_CAP: dict[str, int] = {"control_xz": 23}

#: The fixed room the two `parallel-*` figures' containers hold *above* the
#: budget they state: the decoder dictionaries, the batches in flight and the
#: allocator's retention, none of which the stated budget covers.
#:
#: **It is a constant, and that is the whole principle.** What is refused is
#: sizing this off the `--jobs` axis, because what sits above a stated budget is
#: nothing the library states: the terms no charge bills and the allocator's
#: retention, which on the platform allocator is glibc seeding an arena for
#: every thread that allocates (`docs/status/history/2026-09-09.md`, "`M76`: the arena cap is not the
#: runtime's") — a number picked from the allocator on the machine that took
#: the figure rather than from anything the library asks for, and
#: `measurements.md`'s contract is that a figure carries the command that
#: re-takes it. Sizing off the *budget* is the opposite case: the budget is a
#: number the library is handed and promises to bound its pools by, so
#: `budget + headroom` states the library's own contract and travels to any
#: machine.
PARALLEL_HEADROOM = 2 << 30

#: What the two `parallel-*` figures' containers are given, against the
#: register's (`config.REGISTER_MEMORY`), which their stated budget alone fills
#: — an apparatus departure, and each figure's own table says so. **Derived,
#: never typed**: it is the stated budget plus `PARALLEL_HEADROOM`, so raising
#: the budget cannot leave the container behind.
#:
#: **Never a literal.** A literal `3g` is this rule against a 1 GiB budget —
#: budget plus 2 GiB — and nothing recomputes it when the budget moves: raising
#: the budget to 2 GiB under it halved the headroom instead of moving the
#: container. The parcel pool's slot ceiling is
#: `clamp((budget - chunk_held) / parcel, 1, POOL_DEPTH.max(jobs))`, a function of
#: the *budget* and the announced count rather than of the readers delivered
#: (`KD21`), so at `control_xz128`'s 128 MiB parcel it went from seven slots to
#: fifteen: `parallel-peak-rss`'s widest row measured 2110 MiB at 1 GiB and
#: **3067 MiB at 2 GiB**, five megabytes under a 3072 MiB limit ([`../../docs/status/history/2026-09-10.md`](../../docs/status/history/2026-09-10.md),
#: "The container was sized off a number that moved"). The 24 MiB leg rose
#: 89 MiB over the same step, being depth-bound rather than budget-bound, which
#: is why the shared constant hid it.
PARALLEL_MEMORY = f"{(PARALLEL_BUDGET + PARALLEL_HEADROOM) // config.GIB}g"

#: `gzip-first-pass`'s, `gzip-resident`'s and `first-parse-readers`' container: their budget plus
#: `PARALLEL_HEADROOM`, sized as `PARALLEL_MEMORY` is and for its reason.
GZPASS_MEMORY = f"{(GZPASS_BUDGET + PARALLEL_HEADROOM) // config.GIB}g"

#: The worker count every `pgdt` invocation this harness makes states, and the
#: one every registered figure is taken at **except the six whose axis it is**
#: (`parallel-scan-throughput`, `parallel-peak-rss`, `gzip-resident`,
#: `gzip-first-pass`, `first-parse-readers`, `xz-decode-scaling`) **and
#: `reserve`**, whose stated legs hold `RESERVE_JOBS` and whose flagless legs
#: state nothing, **and `long-line-resident`'s** legs at `LONG_LINE_JOBS`,
#: **and `zstd-resident`'s parcel cells** at `ZRSS_PARCEL_JOBS` and
#: `ZRSS_LONG_JOBS` and its gathering first pass at `ZRSS_DATA_JOBS`, **and `archive-entries`'** at `ARCHIVE_JOBS`, **and the legs stating none** of `backfill-reread` and
#: `held-unit-join`, **and the purge-delay pair's**, which run other figures'.
#:
#: **The exemption is by axis, and it is what `JOBS_AXIS` names.** A figure
#: measuring what the second worker buys cannot state one count for every row —
#: its rows *are* the counts — so it states `PARALLEL_JOBS` instead, exactly as
#: the decode instrument states `DECODE_WORKERS` in its own vocabulary. What the
#: exemption is not is a licence to inherit: every one of those shapes still
#: states a count, `worker_count_problems` still refuses a shape that pins none,
#: and `pinned_count_problems` refuses a shape that pins something *other* than
#: this constant without declaring itself an axis. So the failure this whole
#: reconciliation exists against — a shape whose count moved because a default
#: did — is closed on both sides rather than opened by the exemption.
#:
#: **A worker count is apparatus, on the same argument the allocator is.** A
#: shape that states nothing measures whatever the CLI's `--jobs` defaults to
#: that day — and that default has moved underneath the published figures
#: more than once and now depends on the source, a ceiling a parse probes up
#: to on a plain file and `available_parallelism()` on an `.xz` one, without a
#: single shape changing, which is a figure whose apparatus nothing in the
#: document can name. Nothing about this constant follows the flag. So no
#: invocation
#: here inherits it: `_script` states it, `profile_argv` states it, the koji
#: recipe takes it as a parameter, and `--check` refuses a shape that pins no
#: count (`measurements.md`, "The apparatus").
#:
#: **It is 1 because that is the arrangement the published sitting measured**,
#: not because serial is preferred: every published shape outside the declared
#: exemptions — the `JOBS_AXIS` families, the decode instrument's `decode-`
#: shapes, the reserve's two stated families at `RESERVE_JOBS` and its flagless
#: legs, `archive-entries`' resident leg at `ARCHIVE_JOBS`, the gzip figures' and `first-parse-readers`' families,
#: `zstd-resident`'s parcel and gathering families,
#: `LONG_LINE_JOBS`'s and the unstated rows
#: (`_UNSTATED_JOBS`) — states `--jobs 1`, so a re-take at this value reproduces that
#: apparatus rather than replacing it. Raising it is an apparatus change
#: and obliges a re-sweep, exactly as changing the allocator would.
SWEEP_JOBS = 1

#: **Every `pgdt parse` this harness runs gathers no statistics**, outside the
#: figures whose subject is the gathering or what it buys (`GATHER_STATISTICS`). `parse`
#: records at the data level by default, reading every value of every column,
#: so a shape that inherited the default would re-time what its figure
#: measures the day the default moved — the failure `SWEEP_JOBS` is stated
#: against. `statistics_flag_problems` refuses a shape that runs `parse`
#: without it; `--preamble-only` reads no row and takes no statistics flag, so
#: it states none. The metadata level records no census either, so a query
#: over a cache it wrote reads its table once more for one, and no figure
#: queries such a cache.
NO_STATISTICS = "--statistics-level metadata"

#: `pgdt_mapping::statistics::ROW_GROUP_DEFAULT_SIZE_BYTES`, mirrored, and
#: held to the library's by a test.
ROW_GROUP_SIZE = 1 << 20

#: **What the statistics figures state instead, where they gather**, and the
#: untimed builders of the dynamic-filter figures and the query figures
#: (`DATA_LEVEL_QUERIES`) with them. Their subject is the
#: data level the rule above keeps out of every other figure, what its
#: statistics buy a query, or a query over the cache it writes, so they are its one exemption, and they state the request rather
#: than inherit it for the rule's own reason: the selection and the group size
#: are both defaults that can move, and a shape inheriting either would re-time
#: its figure the day one did. The size stated is the default's base size, and a
#: stated size is gathered exactly, so what is priced is gathering at a
#: mebibyte, which a flagless `parse` coarsens where rows are wide.
GATHER_STATISTICS = f"--statistics-level data --row-group-size {ROW_GROUP_SIZE}"

#: **What ends every untimed builder ahead of a timed run** (`builder`): its
#: stdout dropped, then, only once it has succeeded, `parsing.BUILDER_DONE` on
#: stderr, then `&&` into what follows. A leg's readings are taken off the
#: stderr after the last marker (`parsing.timed_stderr`), so a timed run
#: printing no status line of its own records none rather than its builder's;
#: the builder's log is kept whole, and one that fails stops the script before
#: the marker with its error. Rejected: quieting each builder's log, which each
#: must remember and which silences one level alone.
BUILDER_END = f" >/dev/null && {parsing.BUILDER_DONE_ECHO} && "


def builder(command: str) -> str:
    """`command` as an untimed builder ahead of a timed run (`BUILDER_END`)."""
    return f"{command}{BUILDER_END}"


#: How many bytes the cache a stopped builder writes held before it began, `$b`,
#: or its header's 21 where it held fewer: an unfinished cache's file is its
#: header and its windows, its map being beside it
#: (`crates/pgdt-dump/src/cache/file/layout.rs`), and the header may be written
#: by a save ahead of any window.
BEFORE = (
    "b=$(stat -c %s /tmp/x.pgdt 2>/dev/null || echo 0); [ $b -gt 21 ] || b=21; "
)

#: The wait for a builder backgrounded as `$p` to place a first pass's window,
#: one only a checkpoint past a frame's start carries: until the cache's file
#: holds more than it did (`BEFORE`), a pass appending each there as it places
#: it and a resumed one's going past those it resumed over. It ends too where
#: the builder has exited, `kill -0` answering a zombie, so its state is read
#: instead.
PLACED = (
    "alive() { local s; read -r _ _ s _ < /proc/$p/stat 2>/dev/null && [ \"$s\" != Z ]; }; "
    "placed() { [ $(stat -c %s /tmp/x.pgdt 2>/dev/null || echo 0) -gt $b ]; }; "
    "while alive && ! placed; do sleep 0.05; done; "
)

#: What ends a stopped builder's group, and so is its status: the builder sent
#: `SIGTERM` and waited on, and true only where it exited `128 + 15`, as `pgdt`
#: does once it has saved what the signal interrupted
#: (`crates/pgdt/src/interrupt.rs`) — so a builder that finished first, or
#: failed, stops the script before the timed run.
STOPPED_GATE = (
    "kill -TERM $p 2>/dev/null; wait $p; s=$?; "
    f"[ $s -eq {128 + 15} ] || {{ echo \"the builder exited $s, not stopped by SIGTERM past a "
    "window\" >&2; false; }"
)


def stopped_builder(command: str) -> str:
    """`command` as an untimed builder stopped once its first pass has placed
    a window (`PLACED`, `STOPPED_GATE`): one `{ …; }` group, whose status is
    the gate's, ended as `builder` ends one. `command` writes
    `/tmp/x.pgdt`."""
    return builder(f"{{ {BEFORE}{command} >/dev/null & p=$!; {PLACED}{STOPPED_GATE}; }}")


def split_builder(script: str) -> tuple[str, str]:
    """`script`'s builders, the last one's command without `BUILDER_END`, and
    what runs after them; `""` and `script` whole where it runs none."""
    built, _, rest = script.rpartition(BUILDER_END)
    return built, rest

#: **The query figures query a data-level cache one untimed `parse` wrote in
#: the same container**, as `statistics-pruning` does, stating `--statistics
#: none` so no pruning enters the reading. A query over no cache
#: (`--cache none`) maps inside the timer, timing the census
#: and the count with the rows, and one over a metadata-level cache reads its
#: table once more for a census, inside the timer (`NO_STATISTICS`). These are the
#: prefixes `_script` dispatches on. `query-nomatch*` is not here: it times
#: the map and its saves, which a built cache would leave nothing of.
#:
#: **Every row of a figure reads one cache**: the builder states `SWEEP_JOBS`
#: whatever its query states, as `PARALLEL_SCAN`'s does on every row of its
#: axis. **Builder and query are joined by `&&`**, as every shape's untimed
#: builder joins its timed command (`BUILDER_END`; `test_shapes.py`, `Scripts`): a builder
#: that failed would leave the query to map the table cold and save it inside
#: the timer, published as a read over a cache. What the
#: query reads carries decoding the whole cache, statistics included
#: (`PRUNING_LEGS`), which a query after a default `parse` pays too, and the
#: builder discovers its statistics allowance from the figure's container
#: (D85), so the container sizes the cache the query decodes.
DATA_LEVEL_QUERIES: tuple[str, ...] = (
    "query-typed",
    "query-strings",
    "query-project-",
    "query-where-",
)

#: That builder, ahead of the timer.
DATA_LEVEL_BUILDER = builder(
    f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt --jobs {SWEEP_JOBS} {GATHER_STATISTICS}"
)

#: What the timed query states: the builder's cache, and no use of its
#: statistics.
DATA_LEVEL_QUERY = "--cache /tmp/x.pgdt --statistics none"

#: `statistics-gathering`'s shapes: one whole-file `parse` under the resident
#: wrapper, at the metadata level and at the data level, `<family><leg>-rss`.
#: **The figure prices the data level whole**: the census, the unrepresentable
#: count and the statistics together, the only two levels a `parse` offers
#: (`docs/design/decisions.md`, "D77"), and which of the three costs what is
#: an attribution, read off a profile of the `data` leg (`PROFILE_SHAPES`).
#: That is the shipped default `parse`, which no scan figure times. **No leg
#: states a column override** (`metadata,<table>.<column>=data`): it censuses
#: and counts the whole table with one column's statistics, so subtracted from
#: these it would difference the census back out, which `D35` retired for
#: the profile. The id stays
#: `statistics-gathering`, `data` being a value of `--statistics-level`.
#: **The `metadata` leg's argv is `parse-rss`'s.** Over `control` it is
#: `peak-rss`'s run, both in the register's container, so it is borrowed as
#: that shape (`register.STATISTICS_CONTROL_SHARE`), standing the figure in
#: that figure's closure; over every other input it is this family's own, an
#: input `peak-rss` does not read.
STATISTICS_FAMILY = "parse-statistics-"

#: The two legs, in the table's column order, each with the flags it states.
STATISTICS_LEGS: tuple[tuple[str, str], ...] = (
    ("metadata", NO_STATISTICS),
    ("data", GATHER_STATISTICS),
)

#: The strict parse `--count-pair` counts: the data level's unwrapped `parse`
#: (`STATISTICS_FAMILY`'s `data`) told to check every field, as
#: `long-line-resident`'s strict pass is, so the strict check's path is a row
#: of its own. No figure times it.
STRICT_PARSE = "parse-strict"

#: What it states beside the data level's request.
STRICT_FLAG = "--postgres-invalid-values strict"

#: `backfill-reread`'s shapes, `<family><leg>`: a strict parse timed over a
#: complete cache an untimed default parse wrote in the same container ahead of
#: it (`BACKFILL_BUILDER`), so what it reads is the check of the blocks no
#: strict parse checked — a block's back-fill re-read, or the interior split
#: where that check takes it (`pgdt_mapping`'s `backfill.rs`) — beside the
#: cache's load and saves. **The builder runs ahead of every rep**: a strict
#: parse records each block it checked in the cache it read, so a second rep
#: over that cache would check nothing. Both state `GATHER_STATISTICS`, so the
#: strict parse finds no block lacking and re-gathers none, and the allowance
#: every `parallel-scan-throughput` row states, so the default reads its width
#: under the budget the other figures' do.
BACKFILL_FAMILY = "parse-backfill-"

#: Its legs, in the table's column order: `--jobs 1`, where a `COPY` block's
#: check declines the interior split, and no `--jobs`, the default, its count
#: the source's recommendation as `PARALLEL_UNSTATED`'s is; an `INSERT` run's
#: check re-reads the run at both.
BACKFILL_LEGS: tuple[str, ...] = ("1", "unstated")

#: The leg stating no count (`_UNSTATED_JOBS`).
BACKFILL_UNSTATED = f"{BACKFILL_FAMILY}unstated"

#: The allowance both of its parses state.
BACKFILL_MEMORY = f"--memory {memory_model.stated_allowance(PARALLEL_BUDGET)}"

#: That builder, ahead of the timer: the default request, at `SWEEP_JOBS`
#: whichever leg follows, so every leg checks one cache. The timed strict
#: parse prints no `scan started`, so a leg records no arrangement
#: (`BUILDER_END`).
BACKFILL_BUILDER = builder(
    f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt --jobs {SWEEP_JOBS} "
    f"{BACKFILL_MEMORY} {GATHER_STATISTICS}"
)

#: `statistics-pruning`'s shapes, `<family><filter>-<leg>`: a `pgdt query`
#: timed against a cache one untimed gathering `parse` wrote in the same
#: container, as `info-cache-rss` builds its own — so the cache is by
#: construction this input's, and the two legs differ by `--statistics` alone.
PRUNING_FAMILY = "query-pruning-"

#: The filters, in the table's row order: the `--where` each states and what
#: the row calls it. **The range is a selective range on a sorted column**,
#: which statistics answer twice over — groups wholly
#: outside it are skipped by their bounds, and the block's ascending order stops
#: the read at the first row past its upper bound. **The equality is answered by
#: a dictionary alone**, `v_category` being text under no stated collation, so
#: `pgdt`'s semantics reads no bounds for it (`generate_pruning_bench.py`). Both select 3,000 rows of the
#: 3.00 GiB input: one run of `id`, and three runs of one label spread across
#: the file — which is what the table's rows-returned column reads back.
#: **The third is one its statistics cannot narrow** (`PRUNING_UNNARROWED`):
#: `v_smallint` is drawn uniformly per row, so each group's few hundred values
#: have bounds spanning the column's range, holding the midrange `0`, and more
#: distinct values than a dictionary keeps. Every group's bounds are read and
#: none is skipped, so its legs differ by what consulting them costs. A
#: `smallint` rather than a wider integer so the filter still returns rows:
#: 13 of the 3.00 GiB input's, where one value of a `bigint` would match none.
PRUNING_FILTERS: dict[str, tuple[str, str]] = {
    "range": ("id > 400000 AND id <= 403000", "Range on the sorted `id`"),
    "dictionary": ("v_category=category-200", "Equality on the low-cardinality `v_category`"),
    "unnarrowed": ("v_smallint=0", "Equality on the uniformly drawn `v_smallint`"),
}

#: The filter whose pruned leg must consult statistics and skip nothing, where
#: the others' must skip.
PRUNING_UNNARROWED = "unnarrowed"

#: The legs, in the table's column order: what `query --statistics` states.
PRUNING_LEGS = ("none", "all")

#: **No leg prices carrying statistics.** The cache is decoded whole whatever
#: the query states (`cache::file::read_cache_file`), so every leg pays the
#: statistics' decode, and no `parse` writes a cache that holds its table's
#: census without its statistics: a metadata-level one leaves the query to
#: re-read the table for its census inside the timer. A column override's
#: cache, carrying one column's statistics, would time nearly the subtraction
#: the retired leg took, whose reading the spreads left unresolved; what would
#: resolve it is the query timing its own cache load, which no decision asks
#: for. The pruned legs bound the decode from above, each decoding the whole
#: cache inside its wall, and the figure's prose states that bound.

#: The parse `cache-written` sizes and traces, and its repeat query's untimed
#: builder: what a default `parse` gathers, so the cache is the one a person
#: has, stated (`GATHER_STATISTICS`).
CACHE_PARSE = (
    f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt --jobs {SWEEP_JOBS} {GATHER_STATISTICS}"
)


def cache_parse(share: str | None) -> str:
    """`CACHE_PARSE` placing its checkpoints within `share` of the dump's bytes,
    or the default budget where it states none."""
    return CACHE_PARSE if share is None else f"{CACHE_PARSE} --checkpoint-budget {share}"


#: `cache-written`'s repeat query: rows far apart in the dump's large table
#: asked for by `id` over a cache that parse wrote, pruned to a row group
#: each, so what it costs is decoding the pallets those groups lie in, each from
#: its checkpoint's window.
REPEAT_QUERY = "query-repeat"

#: It over a cache placed within each share of the dump's bytes the figure reads,
#: by shape: the default's, which this zstd dump's windows fit with little
#: room; one just short of them, leaving out a few; one they are well past,
#: whose pallets are wider; and one leaving out most, whose pallets are wider
#: still.
REPEAT_SHARES: dict[str, str | None] = {
    REPEAT_QUERY: None,
    f"{REPEAT_QUERY}-8": "8%",
    f"{REPEAT_QUERY}-5": "5%",
    f"{REPEAT_QUERY}-2": "2%",
}

#: The ids it asks for. **Far apart, and off the round thousands a pallet's
#: start could follow**: eight evenly spaced over the 407,000 rows the
#: register's 3.00 GiB leaves the table (`generate_split_tables.py`), about
#: eight pallets of a default zstd frame between two, so each stays a pallet of
#: its own until pallets are several times as wide, and the query's cost
#: follows a pallet's width.
REPEAT_IDS: tuple[int, ...] = tuple(25_013 + 50_000 * n for n in range(8))

#: DataFusion's CLI, as the binary the figures time carries it: `pgdt`'s
#: `sql`, run after a `pgdt parse` that builds the cache it reads.
SQL_SHELL = "/pgdt sql"

#: The catalog `--source` registers the input under: a generated dump names no
#: database, so one is given.
DFCLI_CATALOG = "bench"

#: **The worker count, stated as `datafusion-cli` takes it**: the session's
#: `target_partitions`, which is what the provider plans a scan's partitions
#: against, set from the environment `ConfigOptions::from_env` reads. Stated at
#: `SWEEP_JOBS` on every run of the binary, for that constant's reason, and
#: held there by `worker_count_problems` and `pinned_count_problems` — but
#: where a figure's axis or a stated leg sets another (`JOBS_AXIS`,
#: `LONG_LINE_JOBS`) and on a row stating none (`_UNSTATED_JOBS`).
DFCLI_PARTITIONS = "DATAFUSION_EXECUTION_TARGET_PARTITIONS"

#: `dynamic-filter-join` and `dynamic-filter-topk`'s shapes,
#: `<family><figure>-<query>-<leg>`: one untimed `pgdt parse` stating
#: `GATHER_STATISTICS` writes the cache where `--source` looks for it, beside
#: the dump, and the timed `pgdt sql -c` runs one query under
#: one of `DYNFILTER_LEGS`. What the query returned is hashed outside the
#: timer, so the three legs are held to one answer.
#:
#: **One binary, two levers, three legs**: DataFusion's own producer flag
#: (`optimizer.enable_{join,topk}_dynamic_filter_pushdown`) and the
#: provider's `pgdump.dynamic_filter_rows`, stated by a `SET` run ahead of the
#: query in the same process. So each table prices what ships — the filter on
#: against off — and what the setting buys and costs — rows evaluated against
#: the filter on, which `decisions.md`, "D93" reads.
DYNFILTER_FAMILY = "dfcli-dynamic-filter-"

#: Each figure's queries, in its table's row order: the SQL and what the row
#: calls it. **Every join counts one payload column over the probe's rows it
#: matched**, so a row the filter would drop is one whose `v_text` need not be
#: decoded, and the output is one line however many rows matched. The build
#: side is the small table, which is what the planner collects from the
#: provider's row counts (`generate_dynamic_filter_bench.py`):
#:
#: - **`clustered`** joins the ascending `id` against a run of consecutive ids:
#:   the bounds rule out every group but the run's, where group pruning pays.
#: - **`unclustered`** joins `u_key`, a bijection of `id`, against as many
#:   scattered values: no group's bounds narrow anything, and only a row-level
#:   check drops a row.
#: - **`costing`** joins `bucket` against every value it holds, the largest
#:   `IN` list a join publishes: the filter rejects no row, and what checking
#:   it costs is pure overhead.
#:
#: **A join answers `count(*)` first, and `count(p.v_text)` beside it**: the
#: first is the rows it matched, which its table reports; the second keeps the
#: payload decoded, what row-level evaluation exists to skip, and is not that
#: count, `v_text` being nullable.
#:
#: **The TopK orders by the unsorted `u_key`**, projecting a payload column
#: beside it; `u_key` has no ties, so the answer is one answer.
DYNFILTER_QUERIES: dict[str, dict[str, tuple[str, str]]] = {
    "join": {
        "clustered": (
            f"SELECT count(*), count(p.v_text) FROM {DFCLI_CATALOG}.public.perf p "
            f"JOIN {DFCLI_CATALOG}.public.near b ON p.id = b.k",
            "A selective join on the clustered `id`",
        ),
        "unclustered": (
            f"SELECT count(*), count(p.v_text) FROM {DFCLI_CATALOG}.public.perf p "
            f"JOIN {DFCLI_CATALOG}.public.scattered b ON p.u_key = b.k",
            "A selective join on the unclustered `u_key`",
        ),
        "costing": (
            f"SELECT count(*), count(p.v_text) FROM {DFCLI_CATALOG}.public.perf p "
            f"JOIN {DFCLI_CATALOG}.public.every b ON p.bucket = b.k",
            "A join on `bucket` rejecting no row",
        ),
    },
    "topk": {
        "unsorted": (
            f"SELECT p.u_key, p.v_text FROM {DFCLI_CATALOG}.public.perf p "
            "ORDER BY p.u_key LIMIT 10",
            "`ORDER BY` the unsorted `u_key`, `LIMIT 10`",
        ),
    },
}

#: The producer flag each figure's legs state, as `ConfigOptions::from_env`
#: reads `optimizer.enable_{join,topk}_dynamic_filter_pushdown`.
DYNFILTER_FLAGS = {
    "join": "DATAFUSION_OPTIMIZER_ENABLE_JOIN_DYNAMIC_FILTER_PUSHDOWN",
    "topk": "DATAFUSION_OPTIMIZER_ENABLE_TOPK_DYNAMIC_FILTER_PUSHDOWN",
}

#: The legs, in the table's column order, and the producer flag's value in
#: each: `off`, the filter off; `on`, the filter on at the provider's default;
#: `rows`, on with `DYNFILTER_ROWS_SQL` run first.
DYNFILTER_LEGS = {"off": "false", "on": "true", "rows": "true"}

#: The leg stating the setting, and the statement it runs ahead of its query:
#: its own `-c`, which prints nothing under `--format csv`, so the answer
#: read back is the query's alone.
DYNFILTER_ROWS_LEG = "rows"

DYNFILTER_ROWS_SQL = "SET pgdump.dynamic_filter_rows = true"

#: **The startup leg**: the builder as every leg runs it, then
#: `pgdt sql` registering the dump and answering `STARTUP_SQL`
#: under the timer, so what loading the program, its runtime and the
#: registration cost a leg — and how much that varies — sits in each table
#: beside the legs it is inside. Taken in each figure's own interleave rather
#: than borrowed between the two.
DYNFILTER_STARTUP = f"{DYNFILTER_FAMILY}startup"

STARTUP_SQL = "SELECT 1"


def dfcli_invocation(figure: str, name: str, leg: str, dump: str) -> tuple[list[str], list[str]]:
    """The environment and the arguments one run of `SQL_SHELL` over a
    dynamic-filter shape states, over the dump at `dump`, its SQL last.

    One function for the figure (`_script`) and for the account's
    instruments (`profile_recipe`), so a profiled or introspected leg is the
    timed one by construction: a flag moved in one and not the other would
    profile something no figure measures."""
    if name not in DYNFILTER_QUERIES.get(figure, {}) or leg not in DYNFILTER_LEGS:
        raise ValueError(f"unknown dynamic-filter shape {figure}-{name}-{leg}")
    env = [
        f"{DFCLI_PARTITIONS}={SWEEP_JOBS}",
        f"{DYNFILTER_FLAGS[figure]}={DYNFILTER_LEGS[leg]}",
    ]
    argv = ["--source", f"{DFCLI_CATALOG}={dump}", "--format", "csv", "-q"]
    if leg == DYNFILTER_ROWS_LEG:
        argv += ["-c", DYNFILTER_ROWS_SQL]
    return env, [*argv, "-c", DYNFILTER_QUERIES[figure][name][0]]


def dfcli_shell(env: list[str], program: str, argv: list[str]) -> str:
    """`dfcli_invocation`'s run as one shell line, each statement
    single-quoted."""
    words = (f"'{a}'" if " " in a else a for a in argv)
    return f"{' '.join(env)} {program} {' '.join(words)}"

#: What a timed run of `SQL_SHELL` answered, read back off `/tmp/result.csv`
#: outside the timer as `key=value` lines `parse_reported` takes: its rows
#: under the header, its first row's first field, and a digest of those rows.
#: **The header is outside the digest**: DataFusion names a column by the
#: relation it was selected from, so two queries returning one row may head it
#: differently (`PARALLEL_SCAN_SQL`, `ENTRIES_SQL`).
DFCLI_ANSWER = (
    "echo result_rows=$(($(wc -l </tmp/result.csv) - 1)) && "
    "echo result_first=$(sed -n 2p /tmp/result.csv | cut -d, -f1) && "
    "echo result_digest=$(tail -n +2 /tmp/result.csv | sha256sum | cut -d' ' -f1)"
)

#: The `target_partitions` a session stating none runs at, read back outside
#: the timer as a `key=value` line `parse_reported` takes: `SQL_SHELL`'s own
#: `SHOW`, in the container the timed run had and under its environment, so
#: the count is DataFusion's answer rather than the harness's reading of the
#: CPUs (`PARALLEL_SCAN_UNSTATED`).
TARGET_PARTITIONS_ANSWER = (
    f"echo target_partitions=$({SQL_SHELL} --format csv -q "
    "-c 'SHOW datafusion.execution.target_partitions' | sed -n 2p | cut -d, -f2)"
)

#: `parallel-scan-throughput`'s provider legs' query: every column of the
#: control's table counted, under a filter every row passes.
#:
#: **Every column, so every column is decoded typed**, as the `pgdt query`
#: legs it replaced decoded them (`KD57` is why it replaced them); **one row
#: out**, so no printing serializes what the partitions decode in parallel.
#: **The filter is what keeps the counts from being answered**: unfiltered,
#: the plan node's exact NULL counts answer every `count(<column>)` with no
#: row read, where a pushed filter hands them over as estimates
#: (`docs/design/decisions.md`, "D89"). `id IS NOT NULL` keeps every row,
#: since the generator writes an `id` on each, so its statistics prune
#: nothing.
PARALLEL_SCAN_SQL = (
    f"SELECT {', '.join(f'count({name})' for name, _ in perf.COLUMNS)} "
    f"FROM {DFCLI_CATALOG}.{perf.TABLE} WHERE id IS NOT NULL"
)


def parallel_scan_invocation(
    partitions: int | None, dump: str, sql: str = PARALLEL_SCAN_SQL
) -> tuple[list[str], list[str]]:
    """The environment and the arguments one provider leg of
    `parallel-scan-throughput` states over the dump at `dump`, at
    `partitions` as its session's `target_partitions`, or at the session's
    own where it is `None` (`PARALLEL_SCAN_UNSTATED`). `sql` is the query,
    that figure's own unless a leg reads other tables (`ENTRIES_RSS`).

    **The allowance is the `pgdt` legs' own**, stated by a `SET` ahead of the
    query in the same process, so each column of the table runs under one
    stated allowance (`PARALLEL_BUDGET`)."""
    if partitions is not None and partitions not in PARALLEL_JOBS:
        raise ValueError(f"{partitions} is a partition count the figure does not carry")
    env = [] if partitions is None else [f"{DFCLI_PARTITIONS}={partitions}"]
    argv = [
        "--source", f"{DFCLI_CATALOG}={dump}", "--format", "csv", "-q",
        "-c", f"SET pgdump.memory = {memory_model.stated_allowance(PARALLEL_BUDGET)}",
        "-c", sql,
    ]
    return env, argv


def typed_scan_invocation(dump: str) -> tuple[list[str], list[str]]:
    """The environment and the arguments of `PARALLEL_SCAN` unsuffixed:
    `PARALLEL_SCAN_SQL` over the dump at `dump`, at `SWEEP_JOBS` partitions.

    **No allowance is stated**, so the provider carves the container's limit
    as the `pgdt query` shapes beside it in `release-profile` do; that figure's
    shapes run in one container, which a stated `PARALLEL_BUDGET` would
    overrun."""
    env = [f"{DFCLI_PARTITIONS}={SWEEP_JOBS}"]
    argv = ["--source", f"{DFCLI_CATALOG}={dump}", "--format", "csv", "-q", "-c", PARALLEL_SCAN_SQL]
    return env, argv

#: The untimed builder every `PARALLEL_SCAN` shape but the prebuilt one runs
#: ahead of its query: the cache, written beside the dump where `--source`
#: looks, at `SWEEP_JOBS` whatever partition count the query states, so every
#: row of a figure reads one cache.
PROVIDER_BUILDER = builder(
    f"/pgdt parse --source /dump.sql --cache /dump.sql.pgdt --jobs {SWEEP_JOBS} {GATHER_STATISTICS}"
)

#: The count every `archive-entries` leg states: `--jobs` of a parse,
#: `target_partitions` of a query. Four, the arrangement the project's
#: optimizing is read at (`docs/design/roadmap.md`, "Standing rules").
ARCHIVE_JOBS = 4

#: `archive-entries`' timed shapes, `parallel-scan-throughput`'s own rows at
#: `ARCHIVE_JOBS`: a first parse, and the repeat typed query over a cache
#: `Session.prebuild` wrote.
ARCHIVE_PARSE = f"{JOBS_AXIS[0]}{ARCHIVE_JOBS}"
ARCHIVE_QUERY = f"{PARALLEL_SCAN_PREBUILT}-jobs-{ARCHIVE_JOBS}"

#: Its resident leg: one query reading every table of `split` over a cache
#: `Session.prebuild` wrote, under the peak-resident wrapper.
ENTRIES_RSS = "dfcli-rss-entries-prebuilt"

#: That query: `PARALLEL_SCAN_SQL`'s counts and filter over every table at
#: once. **DataFusion polls a union's inputs together**, so each table's scan
#: is live beside the others and all draw on the one allowance; and since the
#: tables hold `control`'s rows, its answer is the timed queries' own.
ENTRIES_SQL = (
    f"SELECT {', '.join(f'count({name})' for name, _ in perf.COLUMNS)} FROM ("
    + " UNION ALL ".join(
        f"SELECT * FROM {DFCLI_CATALOG}.{split_tables.table_name(at).decode()}"
        for at in range(inputs.SPLIT_TABLES)
    )
    + ") AS entries WHERE id IS NOT NULL"
)

#: `PARALLEL_SCAN_PREBUILT`'s builder (`Prebuilt`): `PROVIDER_BUILDER`'s
#: flags, writing to `{cache}` in a directory the session mounts writable
#: rather than beside the read-only dump. Untimed and run once a sitting, so
#: it is not a command shape; `figures/test_parallel.py` holds it to the warm
#: builder's flags.
PREBUILT_BUILDER = (
    f"/pgdt parse --source /dump.sql --cache {{cache}} "
    f"--jobs {SWEEP_JOBS} {GATHER_STATISTICS} >/dev/null"
)

#: `long-line-resident`'s query: every value of the table built, one row out.
#: **The provider's scan, not `pgdt query`'s**, whose printing
#: renders each value back into a buffer of its own — a CLI's term, which a
#: charge set for the library must not carry (`measurements.md`, "The
#: apparatus", on a CLI number sizing no library change), and the reason
#: `parallel-scan-throughput`'s query legs are the provider's.
#: **The filter is what keeps the count from being answered**, as
#: `PARALLEL_SCAN_SQL`'s is: unfiltered, the plan node's exact NULL count
#: answers `count(v)` with no row read (`docs/design/decisions.md`, "D89"),
#: and every row holds an `id`. It holds only while `id` is nullable, a
#: `NOT NULL` column letting the filter be simplified away
#: (`test_generate_long_lines.py`'s `test_the_id_is_nullable_and_every_row_holds_one`).
#: A count rather than a length, DataFusion measuring no `Binary` value.
LONG_LINE_SQL = (
    f"SELECT count(v) FROM {DFCLI_CATALOG}.{long_lines.TABLE} WHERE id IS NOT NULL"
)

#: The untimed builder of `long-line-resident`'s query legs: `PROVIDER_BUILDER`
#: over the figure's cluster.
LONG_LINE_BUILDER = builder(
    f"/pgdt parse --source /dump.sql --cache /dump.sql.pgdt --jobs {SWEEP_JOBS} {GATHER_STATISTICS}"
)


def long_line_invocation(
    partitions: int, dump: str, allowance: str | None = ALLOWANCE_SLOT
) -> tuple[list[str], list[str]]:
    """The environment and arguments one query leg of `long-line-resident`
    states over the dump at `dump`, at `partitions` as its session's
    `target_partitions`: the `pgdt` legs' allowance, a `SET` ahead of the
    query in the same process — no allowance for an
    instrument leg reading the plan's factor, which no allowance moves
    (`LONG_FACTOR_FAMILY`)."""
    if partitions not in LONG_LINE_JOBS:
        raise ValueError(f"{partitions} is a partition count the figure does not carry")
    env = [f"{DFCLI_PARTITIONS}={partitions}"]
    argv = [
        "--source", f"{DFCLI_CATALOG}={dump}", "--format", "csv", "-q",
        *(("-c", f"SET pgdump.memory = {allowance}") if allowance is not None else ()),
        "-c", LONG_LINE_SQL,
    ]  # fmt: skip
    return env, argv

#: `long-line-resident`'s ordering filter: the long `jsonb` column ordered
#: against an empty object, which every row's object passes, a pair or more
#: being greater than none (I41's `compareJsonbContainers`), so it keeps every
#: row and reads every field's key. Only `id` is projected, so the batch
#: decodes nothing the key's term does not.
LONG_LINE_FILTER = "v>{}"


def long_line_filter(jobs: int, allowance: str | None = ALLOWANCE_SLOT) -> str:
    """`pgdt query`'s ordering filter over the cluster at `jobs`, under the
    figure's allowance, over the cache the untimed builder
    wrote; no allowance for an instrument leg (`long_line_invocation`).

    **`pgdt query`'s, not the provider's**: a pushed filter compares as
    DataFusion does over the emitted value (`docs/design/decisions.md`,
    "D88"), `jsonb` as its text, so only the library's semantics hold a
    `jsonb` key. Its printing renders `id` alone."""
    if jobs not in LONG_LINE_JOBS:
        raise ValueError(f"{jobs} is a job count the figure does not carry")
    memory = f"--memory {allowance} " if allowance is not None else ""
    return (
        f"/pgdt query --source /dump.sql --cache /dump.sql.pgdt --table {long_lines.TABLE} "
        f"--column id --filter '{LONG_LINE_FILTER}' --jobs {jobs} {memory}>/dev/null"
    )


#: The stated budgets `reserve` reads a resident set across: its one axis.
#:
#: **Four, doubling from the library's own `DEFAULT_MEMORY_BUDGET`**, because the quantity this axis publishes is a
#: *difference* from the number stated and one reading of it cannot say whether
#: the difference is a constant or a fraction
#: (`docs/design/decisions.md`, "I/O, memory and parallelism").
#:
#: **What the axis shows needs all four.** A plain source reads flat across
#: them, the budget binding almost nothing there; a parcel-decoding `.xz` rises
#: with the reader count each budget affords at `RESERVE_JOBS`, since what a
#: stated budget buys there is readers. One reading could have said neither.
RESERVE_BUDGETS: tuple[int, ...] = (64 << 20, 128 << 20, 256 << 20, 512 << 20)

#: The worker count every reserve reading states.
#:
#: The top of `PARALLEL_JOBS`, which is this machine's `available_parallelism()`
#: and so the count an `.xz` source recommends here (`default_workers`): the
#: stated legs pin that count and vary only the budget.
#:
#: **This is a declared axis for `pinned_count_problems`, not an inherited
#: count.** The family states it on every shape; what makes it exempt from
#: `SWEEP_JOBS` is that the figure holds the count fixed and varies the budget,
#: which is the same exemption `JOBS_AXIS` takes with the two swapped.
RESERVE_JOBS = PARALLEL_JOBS[-1]

#: The two arena settings each budget is read at: token, `MALLOC_ARENA_MAX`
#: value (empty = set nothing), and what the table calls the leg.
#:
#: **Two.** `unset` is the operator who capped nothing, which is the case that
#: kills the process and the arrangement `MEMORY_RESERVE` was chosen under.
#: `two` is the tightest value an operator would plausibly set — the floor the
#: manual publishes and what the koji probes used — so it bounds how much of the
#: resident set is arena retention at all, which the uncapped leg cannot say on
#: its own. **Neither can be dropped**: a one-leg figure cannot report a null,
#: and an arena claim here has more than once outlived the build it was
#: measured on.
#:
#: **No leg caps at the worker count plus one.** A cap at or above the arena
#: count cannot bind, but the arena count is not the worker count: the
#: instrument reads `readers + 2` arenas, or one more, at every limit that resolved
#: two readers or more, so a `readers + 1` cap sits below it there. At one reader it reads 2
#: arenas, where a cap of 2 is already inert. No reading prices such a cap; the leg is left out as one not
#: worth a sitting, not as one inert by construction.
RESERVE_ARENAS: tuple[tuple[str, str, str], ...] = (
    ("unset", "", "arenas uncapped"),
    ("two", "2", "`MALLOC_ARENA_MAX=2`"),
)

#: The two sources each leg is read over, and what the table calls each.
#:
#: **Both, because the rule states one reserve for every source.** The budget
#: binds the pools on a parcel-decoding `.xz` and barely binds anything on a
#: plain source, so that one number has to be read against the shape where it
#: is loosest as well as the one where it is tightest.
RESERVE_INPUTS: tuple[tuple[str, str], ...] = (
    ("control_xz", "`.xz`"),
    ("control", "plain"),
)

#: The command-shape prefix the reserve family answers to. It carries `rss`
#: because `Session.time_run` reads the wrapper's report only for a shape whose
#: name says it has one.
RESERVE_FAMILY = "parse-rss-reserve-"

#: The command-shape prefix of the legs that state **nothing** — no `--jobs`,
#: no `--memory` — so that the arrangement under test is the one a
#: flagless invocation resolves for itself.
#:
#: **This is the one family in the register that states neither flag, and it
#: is declared at both ends rather than slipping past the reconciliation.**
#: `worker_count_problems` and `pinned_count_problems` skip it by this prefix,
#: and a test asserts that what it states is *neither* flag — the exemption is
#: from stating a count, never a licence to pin one quietly. What earns it is
#: that the count is the **reading**: under discovery `Discovered::resolve`
#: lowers the source's recommendation to what the allocation affords, so the
#: `jobs=` a run reports is the reader count its resident set is a resident set
#: *for*, and a shape that pinned one would measure an arrangement the shipped
#: default never produces.
#:
#: **It does not reopen the figure the register refuses** (`measurements.md`,
#: "The apparatus"): a *throughput* table off unpinned shapes, each count's
#: throughput being already measured at a stated count by
#: `parallel-scan-throughput`, whose one unstated row is held to those
#: (`PARALLEL_UNSTATED`). This is a resident reading of an arrangement no
#: stated shape can express, and the count it runs at is recorded per leg from
#: the run's own report rather than assumed.
RESERVE_FLAGLESS = "parse-rss-discover-"

#: The command-shape prefix of the **path step**: the same `parse` at a stated
#: budget either side of what one parcel-decoding reader costs, so that parcel
#: decode is afforded on one leg and declined on the other
#: (`StreamCharge::affordable`).
#:
#: A family of its own rather than two more entries in `RESERVE_BUDGETS`, whose
#: four values are crossed with both arena settings and both sources: the step's
#: two budgets are neither whole mebibytes nor an axis anything else is read
#: across, and adding them there would multiply eight legs out of a pair.
RESERVE_STEP_FAMILY = "parse-rss-step-"

#: The two compressed inputs the flagless axis is read over: the registered
#: input, what the table calls it, and its block size.
#:
#: **Both block sizes, because the charge is a multiple of the parcel**, an
#: `.xz` block being one. A parcel-shaped error in that charge is multiplied by
#: the reader count, and a fit taken at one block size cannot tell a term that
#: scales with the parcel from one that does not.
#:
#: The block size is declared here rather than read off the file because it is
#: what `reader_bytes` and `pool_bytes` are functions of, and the renderer
#: needs it to say which legs took the parcel path at all — `parse` emits no
#: decline note, that being a `PlanNote` on a query's `TableStream`, so
#: `parcel_path_afforded` over the run's own reported budget is what answers it.
RESERVE_FLAGLESS_INPUTS: tuple[tuple[str, str, int], ...] = (
    ("control_xz", "24 MiB blocks", 24 << 20),
    ("control_xz128", "128 MiB blocks", 128 << 20),
)

#: The container limits the flagless axis is read at: the `-m` value and the
#: bytes it states.
#:
#: **The limit is the axis, because under discovery it is the only input.** A
#: flagless run reads `limit − MEMORY_RESERVE`, and the margin's ceiling less the
#: allocator's `RETAINED_BOUND` on the shipped build (D165), fits the source's
#: recommended count inside the lesser and spends exactly what that many readers cost, so one
#: number decides both terms of the arrangement — which is why these legs carry
#: a **per-spec** container limit where every other figure takes its own.
#:
#: **The limits were chosen for counts the stored sitting reads, at
#: `3a34f062`, before `RETAINED_BOUND` was billed**, and each one's intent is
#: below. On the shipped build since, `512m` and `544m` are refused at planning
#: for both inputs, a decode being a charge the floor cannot hold, and a refusal
#: is not a kill, so a sitting stops there; the others resolve fewer readers,
#: and the 128 MiB family fewer distinct counts than `RESERVE_FIT_MIN_COUNTS`.
#: Re-deriving the axis is P23's (`roadmap-P23-resident-reserve-inbox.md`,
#: "The `reserve` axis runs into the floor").
#:
#: **512 MiB is the bottom of the range**, where the rule's own worst headroom
#: is: the 128 MiB leg read the streaming fallback there and the 24 MiB leg the
#: parcel path at one reader, which each cell says for itself
#: (`parcel_path_afforded`). A fallback leg is still a leg the allocation has to
#: hold. 1 GiB and 1.5 GiB put the middle of the curve in the fit rather than
#: only its worst end; and 2 GiB is where the 24 MiB leg's count saturates at
#: the source's own recommendation, which is what separates "the allowance ran
#: out" from "the recommendation did".
#:
#: **544 MiB and 1088 MiB are there for the side of the charge below
#: `POOL_DEPTH`**, where the retention list is a constant `(POOL_DEPTH − 1)`
#: parcels rather than growing with the count: `544m` for a below-depth count of
#: 24 MiB blocks no other limit gave that family, `1088m` for a second cell of
#: the 128 MiB family's one-reader arrangement. That family's below-depth regime
#: is one distinct count, and a line through it alone would be an intercept
#: asserted as a measurement; the family's fit is over all its counts, which is
#: what `RESERVE_FIT_MIN_COUNTS` holds.
#:
#: **Additive, so nothing already read moves**: `512m` keeps the axis's worst
#: headroom and the other three keep theirs. `544m` is also close to the
#: smallest arrangement the mechanism has, which is where a fit over the 24 MiB
#: family is checked rather than extrapolated
#: (`.claude/skills/evidence/SKILL.md`, rule 2).
#:
#: **A leg may be OOM-killed, and that is a reading rather than an apparatus
#: failure** — see `KILL_TOLERANT`, which is where that licence is granted and
#: bounded. The rule aims resident at the limit by construction, so every
#: flagless leg that takes the parcel path sits close to its own ceiling.
RESERVE_LIMITS: tuple[tuple[str, int], ...] = (
    ("512m", 512 << 20),
    ("544m", 544 << 20),
    ("1g", 1 << 30),
    ("1088m", 1088 << 20),
    ("1536m", 1536 << 20),
    ("2g", 2 << 30),
)

RESERVE_MECHANISM_INPUT = "control_xz"

#: The block size of the input the mechanism legs run over, read out of
#: `RESERVE_FLAGLESS_INPUTS` rather than written again, so the parcel the step's
#: budgets are computed from and the parcel the flagless table prints cannot
#: disagree.
RESERVE_MECHANISM_PARCEL = next(
    parcel for name, _, parcel in RESERVE_FLAGLESS_INPUTS if name == RESERVE_MECHANISM_INPUT
)

#: The path step's two stated budgets: exactly what one parcel-decoding reader of
#: that file costs the budget rule, and **one byte less**.
#:
#: `parcel_path_afforded` is the comparison, so the pair straddles it and nothing
#: else differs between the two runs — which is what makes the difference
#: between them the whole parcel path against the streaming fallback rather than
#: a budget change with a path change inside it.
#:
#: **It is `charge_bytes(parcel, 1)` and not `reader_bytes(parcel)`**:
#: `StreamCharge::affordable` charges that one reader's share of the retention
#: list, so a pair straddling the per-reader term alone would run the streaming
#: decoder on *both* legs and publish their difference as the cost of a path
#: neither took.
#:
#: It earns its place whatever the attribution finds: it is what an operator
#: needs in order to decide whether `--memory` is worth setting, and no
#: figure states it.
RESERVE_STEP_BUDGETS: tuple[int, ...] = (
    memory_model.charge_bytes(RESERVE_MECHANISM_PARCEL, 1),
    memory_model.charge_bytes(RESERVE_MECHANISM_PARCEL, 1) - 1,
)

#: How many distinct reader counts a two-term fit must cover before its
#: **intercept** is published.
#:
#: **Three, because the model has two terms.** `resident = fixed + readers ×
#: per_reader` passes exactly through two points, so at two distinct counts the
#: residual the table prints is **`±0 MiB` by construction** and cannot be told
#: from a two-term model that happens to describe the mechanism. Three is the
#: smallest number of points at which the residual is a reading.
#:
#: **It is a property of the model, not of one family.** Every reader of a
#: fitted line here is reading `_least_squares`' two terms, so the guard lives
#: at that boundary — `_fit_or_secant`, which all three call sites cross — and
#: not in whichever renderer happened to notice it first.
#:
#: **Below it the slope survives and the intercept does not.** Both traps the
#: rule exists for (`.claude/skills/evidence/SKILL.md`, rule 2) are statements
#: about the intercept: curvature outside the window folds into it, and a
#: clamped term reads as a constant of the process. A difference between two
#: distinct reader counts is a measured **secant** and carries no model claim,
#: so it is published — named endpoints, no intercept, no residual — where
#: refusing the whole line would withhold a number that is sound and silently
#: withdraw the instrument's comparison against `reader_bytes` in a censored
#: sitting.
#:
#: `_least_squares` keeps its own floor of two, which is where the arithmetic
#: stops being defined; this is the *publication* rule above it, and it is the
#: one a reader of the table is relying on.
RESERVE_FIT_MIN_COUNTS = 3

#: Where a shape that writes its cache out of the container's own layer writes
#: it: `Session.time_run` mounts the sitting's warm directory here for every
#: shape in `CACHE_OUT_SHAPES`, and for no other.
CACHE_OUT_MOUNT = "/out"

#: The shapes writing their cache under `CACHE_OUT_MOUNT`.
CACHE_OUT_SHAPES: tuple[str, ...] = ("parse-cache-out",)


def _script(command: str) -> str:
    """The in-container shell for one command shape.

    The timer is a bash builtin inside the container. Nothing redirects stderr
    inside a timed command -- some shells route `time`'s own report through the
    timed command's redirection, which deletes the figure and leaves a labelled
    run with no number under it.

    **Every `pgdt` shape states its worker count**, because a shape that
    inherits the CLI's default measures whatever that default is on the day --
    see `SWEEP_JOBS`. `--check` refuses a shape that pins none, but for the
    two exemptions that read the default on purpose (`_NO_FLAGS`,
    `_UNSTATED_JOBS`)."""
    q = "time /pgdt"
    j = f"--jobs {SWEEP_JOBS}"
    ns = NO_STATISTICS
    if command == "parse":
        return f"{q} parse --source /dump.sql --cache /tmp/x.pgdt {j} {ns} >/dev/null"
    if command == "parse-rss":
        # The same `parse` as above, wrapped so the run reports its own peak
        # resident set as well as its wall clock. The redirection is outside
        # the wrapper and takes pgdt's stdout with it; the reading goes to
        # stderr, where bash's `time` report already goes.
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql "
            f"--cache /tmp/x.pgdt {j} {ns} >/dev/null"
        )
    if command == "parse-preamble":
        return (
            f"{q} parse --preamble-only --source /dump.sql --cache /tmp/x.pgdt "
            f"{j} >/dev/null"
        )
    if command == "parse-preamble-rss":
        # `rss-attribution`'s per-*table* leg: the same prepass as above,
        # wrapped so what it holds resident is the reading. It stops at the end
        # of the schema section, before a data block is read, which is what
        # separates a cost paid per table from one paid per `COPY` block --
        # `peak-rss`'s own inputs cannot, since `blocks4000` gives every table
        # exactly one block and the two coincide in it.
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse --preamble-only "
            f"--source /dump.sql --cache /tmp/x.pgdt {j} >/dev/null"
        )
    if command == "info-cache-rss":
        # An index *deserialized* rather than built: the second route to the
        # per-table structures, with no scanner, no census and no splice
        # anywhere in the timed process.
        #
        # **The cache is built in the same container, outside the timer and
        # outside the wrapper.** A prebuilt one mounted from the host would
        # have to be staged per input and kept in step with the input's own
        # stamp; built here it is by construction this input's cache. `time`
        # and the wrapper both sit on the `info` alone, so `parse_bash_time`
        # and `parse_maxrss_kib` each still see exactly one report -- and the
        # wrapper is a fresh process, so its `RUSAGE_CHILDREN` cannot carry the
        # builder's peak.
        #
        # **The worker count is stated on the builder, and `info` states
        # none**: `info` takes no `--jobs` because it starts no workers, so
        # there is no default for it to inherit.
        return (
            builder(f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt {j} {ns}")
            + f"time {parsing.PEAK_RSS} /pgdt info --cache /tmp/x.pgdt >/dev/null"
        )
    if command in ("query-nomatch-cached-rss", "query-nomatch-rss"):
        # The pair that isolates the saves, one flag apart. A table that
        # never matches maps to EOF and renders no row, so what differs
        # between them is the cache's saves and nothing else, the map being
        # appended to a block at a time under both (D62).
        #
        # `query` rather than `parse` because `parse` refuses `--cache none`
        # outright -- "cache is disabled, but `parse` requires a cache file" --
        # so the shape that saves nothing is reachable only through `query`.
        cache = "/tmp/x.pgdt" if command.endswith("cached-rss") else "none"
        return (
            f"time {parsing.PEAK_RSS} /pgdt query --source /dump.sql "
            f"--table public.nosuchtable --cache {cache} {j} >/dev/null"
        )
    if command == "parse-cache-out":
        # The cache goes to the mounted tmpfs, not the container's own layer,
        # and the removal is outside the timer.
        cache = f"{CACHE_OUT_MOUNT}/measure.pgdt"
        return f"rm -f {cache}; {q} parse --source /dump.sql --cache {cache} {j} {ns} >/dev/null"
    if command in ("query-typed", "query-strings"):
        # Over a data-level cache built ahead of the timer (`DATA_LEVEL_QUERIES`).
        mode = command.split("-")[1]
        return (
            f"{DATA_LEVEL_BUILDER}{q} query --source /dump.sql --table public.perf "
            f"{DATA_LEVEL_QUERY} --schema-mode {mode} {j} >/dev/null"
        )
    if command.startswith("query-project-"):
        # Typed, always: the figure is about what building a column costs, and
        # `strings` builds every column the same cheap way.
        width = command.rpartition("-")[2]
        if not width.isdigit():
            raise ValueError(f"unknown command shape {command!r}")
        return (
            f"{DATA_LEVEL_BUILDER}{q} query --source /dump.sql --table public.perf "
            f"{DATA_LEVEL_QUERY} --schema-mode typed {projection_flags(int(width))} {j} "
            ">/dev/null"
        )
    if command.startswith("query-where-"):
        # `strings`, always, for two reasons that agree. The typed `=` decodes
        # the literal once against the column's own type, so `zzz1` on an
        # `integer` column is `Error::PredicateValueDecode` before the first
        # row; and the zero-copy path is the one this lever is read against,
        # since `strings` is where the field split and the walk are most of
        # what the library does (`decisions.md`, "D29", whose split-and-walk and decode rows do not move with the
        # mode).
        expr = predicate_expr(command.removeprefix("query-where-"))
        return (
            f"{DATA_LEVEL_BUILDER}{q} query --source /dump.sql --table public.perf "
            f"{DATA_LEVEL_QUERY} --schema-mode strings --where '{expr}' {j} >/dev/null"
        )
    if command == "query-nomatch":
        # Maps to EOF (the table never matches) and never saves.
        return (
            f"{q} query --source /dump.sql --table public.nosuchtable --cache none "
            f"{j} >/dev/null"
        )
    if command.startswith(STATISTICS_FAMILY):
        # `statistics-gathering`: the same wrapped `parse` as `parse-rss`, its
        # level stated by the leg. Unsuffixed, the same `parse` unwrapped,
        # which is what `--count-pair` counts: the counter must sit directly
        # around the timed `/pgdt` (`counted_script`).
        leg, _, suffix = command.removeprefix(STATISTICS_FAMILY).partition("-")
        flags = dict(STATISTICS_LEGS)
        if leg not in flags or suffix not in ("rss", ""):
            raise ValueError(f"unknown command shape {command!r}")
        if not suffix:
            return (
                f"{q} parse --source /dump.sql --cache /tmp/x.pgdt {j} {flags[leg]} "
                ">/dev/null"
            )
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql "
            f"--cache /tmp/x.pgdt {j} {flags[leg]} >/dev/null"
        )
    if command == STRICT_PARSE:
        # `--count-pair`'s strict row: the unwrapped data-level `parse` above,
        # checking every field.
        return (
            f"{q} parse --source /dump.sql --cache /tmp/x.pgdt {j} {GATHER_STATISTICS} "
            f"{STRICT_FLAG} >/dev/null"
        )
    if command.startswith(BACKFILL_FAMILY):
        # `backfill-reread`: the strict parse over its builder's cache, at the
        # leg's count or none, under the allowance either way.
        leg = command.removeprefix(BACKFILL_FAMILY)
        if leg not in BACKFILL_LEGS:
            raise ValueError(f"{command!r} names a leg the figure does not carry")
        jobs = "" if command == BACKFILL_UNSTATED else f"--jobs {leg} "
        return (
            f"{BACKFILL_BUILDER}{q} parse --source /dump.sql --cache /tmp/x.pgdt {jobs}"
            f"{BACKFILL_MEMORY} {GATHER_STATISTICS} {STRICT_FLAG} >/dev/null"
        )
    if command.startswith(PRUNING_FAMILY):
        # `statistics-pruning`. The builder is outside the timer and states the
        # gathering request; the timed `query` states which use it makes of it.
        # `typed`, stated: the range compares `id` as an integer.
        name, _, leg = command.removeprefix(PRUNING_FAMILY).rpartition("-")
        if name not in PRUNING_FILTERS or leg not in PRUNING_LEGS:
            raise ValueError(f"unknown command shape {command!r}")
        expr = PRUNING_FILTERS[name][0]
        return (
            builder(f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt {j} {GATHER_STATISTICS}")
            + f"{q} query --source /dump.sql --table public.perf --cache /tmp/x.pgdt "
            f"--schema-mode typed --where '{expr}' --statistics {leg} {j} >/dev/null"
        )
    if command in REPEAT_SHARES:
        # `cache-written`. Pruning on, what a person's query does.
        ids = ", ".join(map(str, REPEAT_IDS))
        return (
            builder(cache_parse(REPEAT_SHARES[command]))
            + f"{q} query --source /dump.sql --table public.perf --cache /tmp/x.pgdt "
            f"--schema-mode typed --where 'id in ({ids})' --statistics all {j} >/dev/null"
        )
    if command == DYNFILTER_STARTUP:
        # The builder and the registration exactly as a leg has them, and a
        # query whose answer is read back outside the timer, so a startup that
        # did not answer is refused rather than timed.
        env = [f"{DFCLI_PARTITIONS}={SWEEP_JOBS}"]
        argv = ["--source", f"{DFCLI_CATALOG}=/dump.sql", "--format", "csv", "-q", "-c", STARTUP_SQL]
        return (
            builder(f"/pgdt parse --source /dump.sql --cache /dump.sql.pgdt {j} {GATHER_STATISTICS}")
            + f"time {dfcli_shell(env, SQL_SHELL, argv)} "
            ">/tmp/result.csv && "
            "echo startup_answer=$(sed -n 2p /tmp/result.csv)"
        )
    if command.startswith(DYNFILTER_FAMILY):
        # `dynamic-filter-join` and `-topk`. The builder is outside the timer,
        # as `statistics-pruning`'s is, and writes the cache beside the dump,
        # where `--source` looks — the root of the container's own layer, since
        # the dump is mounted read-only. The answer is read back outside the
        # timer too, as `key=value` lines `parse_reported` takes.
        figure, _, rest = command.removeprefix(DYNFILTER_FAMILY).partition("-")
        name, _, leg = rest.rpartition("-")
        if name not in DYNFILTER_QUERIES.get(figure, {}) or leg not in DYNFILTER_LEGS:
            raise ValueError(f"unknown command shape {command!r}")
        env, argv = dfcli_invocation(figure, name, leg, "/dump.sql")
        return (
            builder(f"/pgdt parse --source /dump.sql --cache /dump.sql.pgdt {j} {GATHER_STATISTICS}")
            + f"time {dfcli_shell(env, SQL_SHELL, argv)} "
            f">/tmp/result.csv && {DFCLI_ANSWER}"
        )
    if command.startswith("parse-chunk-"):
        # The read chunk, the one lever of the three I/O defaults that is a
        # value rather than a scheme. `parse` rather than `query`: this is
        # about the bytes arriving, and the row machinery above it is what the
        # rest of the register measures.
        size = command.rpartition("-")[2]
        if not size.isdigit():
            raise ValueError(f"unknown command shape {command!r}")
        if int(size) not in CHUNK_SIZES:
            raise ValueError(f"{command!r} names a chunk size the figure does not carry")
        return (
            f"{q} parse --source /dump.sql --cache /tmp/x.pgdt "
            f"--chunk-size {size} {j} {ns} >/dev/null"
        )
    if command.startswith(RESERVE_FAMILY):
        # The reserve family: one stated budget, one stated worker count, and
        # an arena setting in front of the wrapper rather than on `nerdctl
        # run`, so the whole leg is visible in the recorded argv the way every
        # other apparatus choice is.
        #
        # **The assignment goes before `peak-rss`, not before `/pgdt`.** The
        # wrapper starts its arguments with its own environment, so the child
        # inherits it; an assignment written on the inner command would be a
        # further argument to `peak-rss` and would set nothing.
        token, _, budget = command.removeprefix(RESERVE_FAMILY).rpartition("-")
        arenas = {name: value for name, value, _ in RESERVE_ARENAS}
        if token not in arenas:
            raise ValueError(f"{command!r} names an arena setting the figure does not carry")
        if not budget.isdigit() or int(budget) not in RESERVE_BUDGETS:
            raise ValueError(f"{command!r} names a budget the figure does not carry")
        arena = f"MALLOC_ARENA_MAX={arenas[token]} " if arenas[token] else ""
        return (
            f"time {arena}{parsing.PEAK_RSS} /pgdt parse "
            f"--source /dump.sql --cache /tmp/x.pgdt "
            f"--jobs {RESERVE_JOBS} --memory {memory_model.stated_allowance(int(budget))} {ns} >/dev/null"
        )
    if command.startswith(RESERVE_FLAGLESS):
        # The flagless family: the same `parse` under the same wrapper, with
        # **neither** flag, so what runs is what `Discovered::resolve`
        # resolves from the container's own limit. The arena setting is still a
        # token, because the arena-cap mechanism leg is this shape with
        # `MALLOC_ARENA_MAX` set and nothing else changed.
        #
        # **The container limit is not here**, and it cannot be: it is a
        # `nerdctl run` argument rather than an argv one, so it rides on the
        # `RunSpec` instead (`RunSpec.memory`) and is what two legs of this
        # family differ by.
        token = command.removeprefix(RESERVE_FLAGLESS)
        arenas = {name: value for name, value, _ in RESERVE_ARENAS}
        if token not in arenas:
            raise ValueError(f"{command!r} names an arena setting the figure does not carry")
        arena = f"MALLOC_ARENA_MAX={arenas[token]} " if arenas[token] else ""
        return (
            f"time {arena}{parsing.PEAK_RSS} /pgdt parse "
            f"--source /dump.sql --cache /tmp/x.pgdt {ns} >/dev/null"
        )
    if command.startswith(RESERVE_STEP_FAMILY):
        # The path step: a stated budget either side of `charge_bytes(parcel, 1)`
        # — what `StreamCharge::affordable` charges one reader, pool list
        # included, and not `reader_bytes` alone — one byte
        # apart, so the two runs differ by whether `StreamCharge::affordable`
        # admits a parcel-decoding reader and by nothing else.
        budget = command.removeprefix(RESERVE_STEP_FAMILY)
        if not budget.isdigit() or int(budget) not in RESERVE_STEP_BUDGETS:
            raise ValueError(f"{command!r} names a budget the figure does not carry")
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse "
            f"--source /dump.sql --cache /tmp/x.pgdt "
            f"--jobs {RESERVE_JOBS} --memory {memory_model.stated_allowance(int(budget))} {ns} >/dev/null"
        )
    if command == PARALLEL_SCAN:
        # The provider's typed scan at the apparatus's count, read as
        # `PARALLEL_SCAN`'s axis rows are read (`typed_scan_invocation`).
        env, argv = typed_scan_invocation("/dump.sql")
        return (
            f"{PROVIDER_BUILDER}time {dfcli_shell(env, SQL_SHELL, argv)} "
            f">/tmp/result.csv && {DFCLI_ANSWER}"
        )
    if command.startswith(GZPASS_FAMILY):
        # A gzip first pass at a count `gzip-first-pass` carries, and the plain
        # `parse` it falls toward at one, the shape `parallel-scan-throughput`'s
        # `parse` rows are under the figure's own budget.
        jobs = command.removeprefix(GZPASS_FAMILY)
        if not jobs.isdigit() or int(jobs) not in GZPASS_JOBS:
            raise ValueError(f"{command!r} names a job count the figure does not carry")
        return (
            f"{q} parse --source /dump.sql --cache /tmp/x.pgdt --jobs {jobs} "
            f"--memory {memory_model.stated_allowance(GZPASS_BUDGET)} {ns} >/dev/null"
        )
    if command.startswith(FIRST_PARSE_FAMILY):
        # `GZPASS_FAMILY`'s shape gathering statistics, over any of
        # `first-parse-readers`' files at its counts.
        jobs = command.removeprefix(FIRST_PARSE_FAMILY)
        if not jobs.isdigit() or int(jobs) not in FIRST_PARSE_JOBS:
            raise ValueError(f"{command!r} names a job count the figure does not carry")
        return (
            f"{q} parse --source /dump.sql --cache /tmp/x.pgdt --jobs {jobs} "
            f"--memory {memory_model.stated_allowance(GZPASS_BUDGET)} {GATHER_STATISTICS} >/dev/null"
        )
    if command == FRAME_PASS:
        # A zstd or lz4 first pass, and the plain `parse` it falls toward,
        # `GZPASS_FAMILY`'s shape and budget at the apparatus's count.
        return (
            f"{q} parse --source /dump.sql --cache /tmp/x.pgdt --jobs {SWEEP_JOBS} "
            f"--memory {memory_model.stated_allowance(GZPASS_BUDGET)} {ns} >/dev/null"
        )
    if command.startswith(GZRSS_FAMILY):
        # `parse-rss-jobs-<n>` over a gzip file under `gzip-resident`'s
        # budget, which affords its widest row a first pass's task each.
        jobs = command.removeprefix(GZRSS_FAMILY)
        if not jobs.isdigit() or int(jobs) not in GZIP_RSS_JOBS:
            raise ValueError(f"{command!r} names a job count the figure does not carry")
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql --cache /tmp/x.pgdt "
            f"--jobs {jobs} --memory {memory_model.stated_allowance(GZPASS_BUDGET)} {ns} >/dev/null"
        )
    if command.startswith((GZRSS_DATA, ZRSS_DATA)):
        # The two resident figures' first pass gathering statistics.
        family, counts = (
            (GZRSS_DATA, GZIP_RSS_JOBS) if command.startswith(GZRSS_DATA) else (ZRSS_DATA, ZRSS_DATA_JOBS)
        )
        jobs = command.removeprefix(family)
        if not jobs.isdigit() or int(jobs) not in counts:
            raise ValueError(f"{command!r} names a job count the figure does not carry")
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql --cache /tmp/x.pgdt --jobs {jobs} "
            f"--memory {memory_model.stated_allowance(GZPASS_BUDGET)} {GATHER_STATISTICS} >/dev/null"
        )
    if command == ZRSS_PASS:
        # `zstd-resident`'s first pass: no cache precedes it, so the `parse` is
        # the pass, at the one worker a frame recommends.
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql --cache /tmp/x.pgdt "
            f"{j} --memory {memory_model.stated_allowance(GZPASS_BUDGET)} {ns} >/dev/null"
        )
    if command == ZRSS_RESUMED:
        # The same pass, each builder stopped past its own first window and
        # the timed run resuming the last.
        parse = (
            f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt {j} "
            f"--memory {memory_model.stated_allowance(GZPASS_BUDGET)} {ns}"
        )
        return ZRSS_STOPPED * stopped_builder(parse) + f"time {parsing.PEAK_RSS} {parse} >/dev/null"
    if command == ZRSS_COLD:
        # A query with no cache before it: the settle is the first pass, and
        # the replay reads behind its frontier.
        return (
            f"time {parsing.PEAK_RSS} /pgdt query --source /dump.sql --cache /tmp/x.pgdt "
            f"--table public.perf {j} --memory {memory_model.stated_allowance(GZPASS_BUDGET)} "
            f"{projection_flags(1)} >/dev/null"
        )
    if command.startswith((GZRSS_PARCEL, ZRSS_PARCEL, ZRSS_SHARE, ZRSS_LONG)):
        # `gzip-resident`'s and `zstd-resident`'s parcel path: the strict parse over its builder's
        # cache at the leg's count, the builder at the apparatus's, both under
        # the figure's allowance, and the share's family within its budget. A
        # complete index opens the file indexed, so the strict parse re-reads
        # every parcel through the parcel cache.
        family, counts = next(
            (family, counts)
            for family, counts in (
                (GZRSS_PARCEL, GZIP_RSS_JOBS),
                (ZRSS_PARCEL, ZRSS_PARCEL_JOBS),
                (ZRSS_SHARE, ZRSS_PARCEL_JOBS),
                (ZRSS_LONG, ZRSS_LONG_JOBS),
            )
            if command.startswith(family)
        )
        jobs = command.removeprefix(family)
        if not jobs.isdigit() or int(jobs) not in counts:
            raise ValueError(f"{command!r} names a job count the figure does not carry")
        memory = f"--memory {memory_model.stated_allowance(GZPASS_BUDGET)}"
        share = f" --checkpoint-budget {ZRSS_BINDING_SHARE}" if family == ZRSS_SHARE else ""
        return (
            builder(f"/pgdt parse --source /dump.sql --cache /tmp/x.pgdt {j} {memory} {ns}{share}")
            + f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql --cache /tmp/x.pgdt "
            f"--jobs {jobs} {memory} {ns} {STRICT_FLAG}{share} >/dev/null"
        )
    if command.startswith(LONG_RSS_FAMILY):
        # `long-line-resident`: one pass at one count under the wrapper, every
        # leg stating its sitting's allowance (`ALLOWANCE_SLOT`). A query's or filter's builder is outside the
        # timer and the wrapper, a process of its own, so neither reads its peak.
        name, _, jobs = command.removeprefix(LONG_RSS_FAMILY).rpartition("-")
        if name not in dict(LONG_LINE_PASSES) or not jobs.isdigit():
            raise ValueError(f"unknown command shape {command!r}")
        if int(jobs) not in LONG_LINE_JOBS:
            raise ValueError(f"{command!r} names a job count the figure does not carry")
        if name == "query":
            env, argv = long_line_invocation(int(jobs), "/dump.sql")
            return (
                f"{LONG_LINE_BUILDER}time {dfcli_shell(env, f'{parsing.PEAK_RSS} {SQL_SHELL}', argv)} "
                f">/tmp/result.csv && {DFCLI_ANSWER}"
            )
        if name == "filter":
            return f"{LONG_LINE_BUILDER}time {parsing.PEAK_RSS} {long_line_filter(int(jobs))}"
        strict = f" {STRICT_FLAG}" if name == "strict" else ""
        return (
            f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql --cache /tmp/x.pgdt "
            f"--jobs {jobs} --memory {ALLOWANCE_SLOT} {GATHER_STATISTICS}{strict} >/dev/null"
        )
    if command.startswith(LONG_FACTOR_FAMILY):
        # `long-line-resident`'s instrument legs: the timed legs' query or
        # filter at `SWEEP_JOBS`, under no wrapper and no allowance, for the
        # report its process writes at exit.
        name = command.removeprefix(LONG_FACTOR_FAMILY)
        if name == "query":
            env, argv = long_line_invocation(SWEEP_JOBS, "/dump.sql", None)
            return (
                f"{LONG_LINE_BUILDER}time {dfcli_shell(env, SQL_SHELL, argv)} "
                f">/tmp/result.csv && {DFCLI_ANSWER}"
            )
        if name == "filter":
            return f"{LONG_LINE_BUILDER}time {long_line_filter(SWEEP_JOBS, None)}"
        raise ValueError(f"unknown command shape {command!r}")
    if command == PARALLEL_UNSTATED:
        # A `parse-jobs-<n>` row less its `--jobs`: the allowance every row
        # states, and the count the source recommends.
        return (
            f"{q} parse --source /dump.sql --cache /tmp/x.pgdt "
            f"--memory {memory_model.stated_allowance(PARALLEL_BUDGET)} {ns} >/dev/null"
        )
    if command == PARALLEL_SCAN_UNSTATED:
        # A `PARALLEL_SCAN_PREBUILT` row less its `target_partitions`: the
        # allowance every row states, the count the session's own, and that
        # count asked of the session after the timer.
        env, argv = parallel_scan_invocation(None, "/dump.sql")
        return (
            f"time {dfcli_shell(env, SQL_SHELL, argv).lstrip()} "
            f">/tmp/result.csv && {DFCLI_ANSWER} && {TARGET_PARTITIONS_ANSWER}"
        )
    if command == ENTRIES_RSS:
        # The wrapper stands ahead of the shell and hands it its environment.
        env, argv = parallel_scan_invocation(ARCHIVE_JOBS, "/dump.sql", ENTRIES_SQL)
        return (
            f"time {dfcli_shell(env, f'{parsing.PEAK_RSS} {SQL_SHELL}', argv)} "
            f">/tmp/result.csv && {DFCLI_ANSWER}"
        )
    if command.startswith(JOBS_AXIS):
        # The shapes whose worker count is a figure's axis rather than the
        # apparatus's constant (`JOBS_AXIS`). Each `pgdt` one is otherwise the shape it is
        # named after, so a `parse` row of `parallel-scan-throughput` and the
        # corresponding row of `scan-throughput-warm` differ in `--jobs` and
        # `--memory` and nothing else.
        #
        # **The budget is stated on every row, including the first**: `--jobs 1`
        # is `Parallelism::Serial` carrying the budget carved from it
        # (`Arrangement::resolve`), so the baseline is the serial path at the
        # same allowance as every other row, and the argv stays one shape.
        shape, _, jobs = command.rpartition("-jobs-")
        if not jobs.isdigit():
            raise ValueError(f"unknown command shape {command!r}")
        if int(jobs) not in PARALLEL_JOBS:
            raise ValueError(f"{command!r} names a job count the figure does not carry")
        p = f"--jobs {jobs} --memory {memory_model.stated_allowance(PARALLEL_BUDGET)}"
        if shape == "parse":
            return f"{q} parse --source /dump.sql --cache /tmp/x.pgdt {p} {ns} >/dev/null"
        if shape == "parse-rss":
            return (
                f"time {parsing.PEAK_RSS} /pgdt parse --source /dump.sql "
                f"--cache /tmp/x.pgdt {p} {ns} >/dev/null"
            )
        if shape == PARALLEL_SCAN:
            # The dynamic-filter figures' builder and read-back around
            # `PARALLEL_SCAN_SQL`: the builder states `SWEEP_JOBS`, not the
            # row's count, so every row reads one cache, written beside the
            # dump where `--source` looks; the count is the provider's
            # `target_partitions`, and `--memory` its `SET pgdump.memory`.
            env, argv = parallel_scan_invocation(int(jobs), "/dump.sql")
            return (
                f"{PROVIDER_BUILDER}time {dfcli_shell(env, SQL_SHELL, argv)} "
                f">/tmp/result.csv && {DFCLI_ANSWER}"
            )
        if shape == PARALLEL_SCAN_PREBUILT:
            # The same query with no builder: `Session.prebuild` wrote the
            # cache in its own container (`PREBUILT_BUILDER`) and `time_run`
            # mounts it read-only beside the dump (`PARALLEL_SCAN_PREBUILT`).
            env, argv = parallel_scan_invocation(int(jobs), "/dump.sql")
            return (
                f"time {dfcli_shell(env, SQL_SHELL, argv)} "
                f">/tmp/result.csv && {DFCLI_ANSWER}"
            )
        raise ValueError(f"unknown command shape {command!r}")
    if command.startswith("decode-"):
        # The `xz_decode` example, not `pgdt`: this figure reads the decoder
        # alone, so it reaches the decoder's own bulk entry point directly.
        # `/pgdt` is the harness's fixed mount point for whichever binary a
        # spec names, and `/dump.sql` its fixed mount point
        # for the input, whatever that input actually is.
        #
        # **Nothing is redirected.** The instrument's stdout is where the
        # decoded byte count and the admitted worker count come back, which is
        # what the table's rate is computed from and what says the worker count
        # was not clamped.
        workers = command.rpartition("-")[2]
        if not workers.isdigit():
            raise ValueError(f"unknown command shape {command!r}")
        if int(workers) not in DECODE_WORKERS:
            raise ValueError(f"{command!r} names a worker count the figure does not carry")
        return f"time /pgdt --source /dump.sql --workers {workers}"
    if command.startswith(INFLATE_FAMILY):
        # The `gzip-inflate` instrument, mounted where every figure's binary is:
        # one serial inflate of the whole member. **Nothing is redirected**,
        # for the decode instrument's reason — its stdout is where the
        # plaintext it delivered comes back.
        backend = command.removeprefix(INFLATE_FAMILY)
        if backend not in INFLATE_BACKENDS:
            raise ValueError(f"{command!r} names a backend the figure does not carry")
        return f"time /pgdt --source /dump.sql --backend {backend}"
    if command.startswith(GZSEEK_FAMILY):
        # `pgdt-gzip-seek`'s `gz_read` example, one build an engine, mounted where
        # every figure's binary is. **Nothing is redirected**, for the inflate
        # instrument's reason.
        stage, _, engine = command.removeprefix(GZSEEK_FAMILY).partition("-")
        if stage not in GZSEEK_STAGES or engine not in GZSEEK_ENGINES:
            raise ValueError(f"{command!r} names a stage or engine the figure does not carry")
        return f"time /pgdt --source /dump.sql --spacing {GZSEEK_SPACING} --shape {stage}"
    if command.startswith(GZSPACING_FAMILY):
        # The same example, the shipped engine's build, at one candidate
        # spacing. **Nothing is redirected**, for the inflate instrument's
        # reason.
        stage, _, mib = command.removeprefix(GZSPACING_FAMILY).partition("-")
        if stage not in GZSPACING_STAGES or not mib.isdigit() or int(mib) not in GZSPACING_MIB:
            raise ValueError(f"{command!r} names a stage or spacing the figure does not carry")
        return f"time /pgdt --source /dump.sql --spacing {int(mib) * config.MIB} --shape {stage}"
    if command.startswith(XZSEEK_FAMILY):
        # `pgdt-xz-seek-harness`'s `bench`, one build a leg, mounted where
        # every figure's binary is. **Nothing is redirected**: its report is
        # on stderr, which is where the harness reads what it ran
        # (`parsing.parse_bench_report`).
        backend = command.removeprefix(XZSEEK_FAMILY)
        if backend not in XZSEEK_BACKENDS:
            raise ValueError(f"{command!r} names a backend the figures do not carry")
        return f"time /pgdt read-all --file /dump.sql --backend {backend}"
    if command == "dd":
        return "time dd if=/dump.sql of=/dev/null bs=4M"
    raise ValueError(f"unknown command shape {command!r}")


def dynfilter_shapes(figure: str | None = None) -> tuple[str, ...]:
    """The dynamic-filter figures' command shapes, or one figure's, in its
    table's order: each query, in `DYNFILTER_LEGS`' order."""
    return tuple(
        f"{DYNFILTER_FAMILY}{fig}-{name}-{leg}"
        for fig, queries in DYNFILTER_QUERIES.items()
        if figure in (None, fig)
        for name in queries
        for leg in DYNFILTER_LEGS
    )


def command_shapes() -> tuple[str, ...]:
    """Every command shape `_script` builds, enumerated.

    `_script` parses its argument rather than matching it, so the
    parameterized families are expanded from the registries that define them
    — one list, not two. What this exists for is the worker-count
    reconciliation below, which has to iterate the shapes to check them;
    `test_shapes.py` holds it against `_script`'s own branches, so a shape
    added there and not here is an error rather than a silent exemption."""
    return (
        "parse",
        "parse-rss",
        "parse-preamble",
        "parse-preamble-rss",
        "info-cache-rss",
        "parse-cache-out",
        "query-typed",
        "query-strings",
        "query-nomatch",
        "query-nomatch-cached-rss",
        "query-nomatch-rss",
        *(f"query-project-{w}" for w in PROJECTION_WIDTHS),
        *(f"query-where-{s}" for s in PREDICATE_SHAPES),
        *(f"parse-chunk-{n}" for n in CHUNK_SIZES),
        *(f"{STATISTICS_FAMILY}{leg}{rss}" for leg, _ in STATISTICS_LEGS for rss in ("-rss", "")),
        STRICT_PARSE,
        *(f"{BACKFILL_FAMILY}{leg}" for leg in BACKFILL_LEGS),
        *(f"{PRUNING_FAMILY}{name}-{leg}" for name in PRUNING_FILTERS for leg in PRUNING_LEGS),
        *REPEAT_SHARES,
        *dynfilter_shapes(),
        DYNFILTER_STARTUP,
        PARALLEL_SCAN,
        *(f"{family}{n}" for family in JOBS_AXIS for n in PARALLEL_JOBS),
        PARALLEL_UNSTATED,
        PARALLEL_SCAN_UNSTATED,
        ENTRIES_RSS,
        *(f"{GZPASS_FAMILY}{n}" for n in GZPASS_JOBS),
        *(f"{FIRST_PARSE_FAMILY}{n}" for n in FIRST_PARSE_JOBS),
        FRAME_PASS,
        *(f"{GZRSS_FAMILY}{n}" for n in GZIP_RSS_JOBS),
        *(f"{GZRSS_DATA}{n}" for n in GZIP_RSS_JOBS),
        *(f"{GZRSS_PARCEL}{n}" for n in GZIP_RSS_JOBS),
        ZRSS_PASS,
        *(f"{ZRSS_DATA}{n}" for n in ZRSS_DATA_JOBS),
        ZRSS_RESUMED,
        ZRSS_COLD,
        *(f"{ZRSS_PARCEL}{n}" for n in ZRSS_PARCEL_JOBS),
        *(f"{ZRSS_SHARE}{n}" for n in ZRSS_PARCEL_JOBS),
        *(f"{ZRSS_LONG}{n}" for n in ZRSS_LONG_JOBS),
        *(f"{LONG_RSS_FAMILY}{name}-{n}" for name, _ in LONG_LINE_PASSES for n in LONG_LINE_JOBS),
        *(f"{LONG_FACTOR_FAMILY}{name}" for name in LONG_LINE_PLANNED),
        *(
            f"{RESERVE_FAMILY}{token}-{budget}"
            for token, _, _ in RESERVE_ARENAS
            for budget in RESERVE_BUDGETS
        ),
        *(f"{RESERVE_FLAGLESS}{token}" for token, _, _ in RESERVE_ARENAS),
        *(f"{RESERVE_STEP_FAMILY}{budget}" for budget in RESERVE_STEP_BUDGETS),
        *(f"decode-{w}" for w in DECODE_WORKERS),
        *INFLATE_SHAPES,
        *GZSEEK_SHAPES,
        *GZSPACING_SHAPES,
        *XZSEEK_SHAPES,
        "dd",
    )

#: A worker count stated on a command line: `pgdt`'s `--jobs`, or the decode
#: instrument's own `--workers`. Either spelling pins the count; what fails is
#: a shape carrying neither.
_WORKER_COUNT = re.compile(r"--(?:jobs|workers) \d+")

#: The shapes that state no worker count and are right not to, being no run
#: of `pgdt`: `dd`, the device floor, and the inflate, `pgdt-gzip-seek` and
#: `pgdt-xz-seek` instruments', each of which has one thread by construction
#: and no default a count could be inherited from. Named rather than inferred,
#: so another non-`pgdt` shape has to be admitted here on purpose.
_NO_WORKERS = ("dd", *INFLATE_SHAPES, *GZSEEK_SHAPES, *GZSPACING_SHAPES, *XZSEEK_SHAPES)

#: The one `pgdt` family that states neither a worker count nor an allowance
#: and is right not to: the reserve figure's flagless legs, whose reading *is*
#: the count a flagless run resolves. Declared as its own prefix rather than appended to `_NO_WORKERS`
#: above, because that tuple's rule is "no run of `pgdt`" and this is the
#: opposite — it is exactly a run of `pgdt`, stating nothing on purpose
#: (`RESERVE_FLAGLESS`).
_NO_FLAGS = (RESERVE_FLAGLESS,)

#: The `pgdt` shapes stating an allowance and no worker count, and right not
#: to: `parallel-scan-throughput`'s unstated rows, whose reading is the count
#: the source recommends under a stated `--memory` (`PARALLEL_UNSTATED`), or
#: the session's own `target_partitions` under a stated `pgdump.memory`
#: (`PARALLEL_SCAN_UNSTATED`), and `backfill-reread`'s, a strict parse's check
#: at the count its source recommends (`BACKFILL_UNSTATED`).
#: Apart from `_NO_FLAGS`, which states neither flag, so each exemption is
#: held to its own half (`unstated_jobs_problems`, `flagless_flag_problems`).
_UNSTATED_JOBS = (PARALLEL_UNSTATED, PARALLEL_SCAN_UNSTATED, BACKFILL_UNSTATED)


def worker_count_problems() -> list[str]:
    """Command shapes that inherit a worker count instead of stating one.

    The mechanical half of "a worker count is apparatus" (`SWEEP_JOBS`): a
    shape that pins nothing measures whatever the CLI's `--jobs` defaults to
    that day, and no table can say which arrangement it read. That is how the
    default has moved underneath the published figures with no shape changing
    and nothing noticing.

    **The flagless family is exempt and declares itself** (`_NO_FLAGS`): its
    reading is the count a flagless run resolves, so a shape that pinned one
    would measure an arrangement the shipped default never produces. So is
    the unstated row (`_UNSTATED_JOBS`), held by `unstated_jobs_problems`.
    `flagless_flag_problems` is the other side of that exemption — it holds
    those shapes to stating *neither* flag, so the exemption cannot become a
    quiet pin.

    **A shape running the SQL shell states its count as its partitions**
    (`_dfcli_partitions`), and each `pgdt parse` beside it its own `--jobs`,
    so one running no builder — `PARALLEL_SCAN_PREBUILT`, whose builder runs
    outside it — needs no `--jobs` to pin it."""

    def inherits(script: str) -> bool:
        partitions = _dfcli_partitions(script)
        if partitions is None:
            return not _WORKER_COUNT.search(script)
        return partitions == set() or any(
            not _WORKER_COUNT.search(run) for run in _PARSE_RUN.findall(script)
        )

    return [
        command
        for command in command_shapes()
        if command not in _NO_WORKERS
        and command not in _UNSTATED_JOBS
        and not command.startswith(_NO_FLAGS)
        and inherits(_script(command))
    ]

#: The partition count a run of `SQL_SHELL` states: its session's
#: `target_partitions`, from the environment in front of it.
#: A shell under the peak-resident wrapper states its count ahead of the
#: wrapper, which hands its environment to the shell (`LONG_RSS_FAMILY`).
_DFCLI_PARTITIONS = re.compile(
    rf"\b{DFCLI_PARTITIONS}=(\d+) (?:\S+=\S+ )*(?:{re.escape(parsing.PEAK_RSS)} )?{re.escape(SQL_SHELL)} "
)


def _dfcli_partitions(script: str) -> set[str] | None:
    """The partition counts every run of `SQL_SHELL` in `script` states, `set()`
    where one of them states none, or `None` for a script that runs none.

    **A run of the SQL shell is held to its own count**, because the
    shapes that run it run `pgdt parse` too: the untimed builder's `--jobs` would
    otherwise satisfy `_WORKER_COUNT` for a timed run that inherits
    DataFusion's `target_partitions`, which defaults to the core count."""
    runs = script.count(f"{SQL_SHELL} ")
    if not runs:
        return None
    stated = _DFCLI_PARTITIONS.findall(script)
    return set(stated) if len(stated) == runs else set()


def stated_threads(command: str) -> int | None:
    """The most workers any program in a command shape states, which is what
    `--pin-cpus` places it by, or `None` where one of them discovers its own.

    Read off the script rather than declared beside the shape, so the count a
    leg is placed by is the count it runs at. `dd` and the inflate instrument
    state none and are one thread each; the flagless family states none on purpose and stays unpinned,
    its reading being what discovery resolves."""
    if command in _NO_WORKERS:
        return 1
    if command.startswith(_NO_FLAGS) or command in _UNSTATED_JOBS:
        return None
    script = _script(command)
    counts = [int(n) for n in re.findall(r"--(?:jobs|workers) (\d+)", script)]
    partitions = _dfcli_partitions(script)
    if partitions == set():
        return None
    counts += [int(n) for n in partitions or ()]
    return max(counts) if counts else None

#: One `pgdt parse` invocation inside a command shape's script, up to the next
#: command separator: a `;`, or the `&&` every builder is joined by.
_PARSE_RUN = re.compile(r"/pgdt parse (?:(?!&&)[^;])*")

#: The command-shape prefixes `statistics_flag_problems` lets state
#: `GATHER_STATISTICS`.
GATHERING_FAMILIES: tuple[str, ...] = (
    STATISTICS_FAMILY,
    STRICT_PARSE,
    BACKFILL_FAMILY,
    PRUNING_FAMILY,
    REPEAT_QUERY,
    DYNFILTER_FAMILY,
    PARALLEL_SCAN,
    *DATA_LEVEL_QUERIES,
    LONG_RSS_FAMILY,
    LONG_FACTOR_FAMILY,
    FIRST_PARSE_FAMILY,
    GZRSS_DATA,
    ZRSS_DATA,
)


def statistics_flag_problems() -> list[str]:
    """Command shapes running a `pgdt parse` that does not state
    `NO_STATISTICS`.

    `parse` gathers statistics unless told not to, so such a shape times the
    gathering default rather than the scan its figure names. `--preamble-only`
    stops before any row and refuses the flag, so it is exempt.

    **The families whose subject is the gathering or what it buys may state
    `GATHER_STATISTICS` instead**, and only that — the two statistics
    figures', the dynamic-filter figures', whose scans prune by what the
    untimed builder gathered, and the query figures', which read the cache it
    wrote (`DATA_LEVEL_QUERIES`, `PARALLEL_SCAN`), and `long-line-resident`'s, a default
    parse being one of its passes (`LONG_RSS_FAMILY`) and its instrument legs reading
    through its builder's cache (`LONG_FACTOR_FAMILY`), and `backfill-reread`'s, a
    strict check over a default parse's cache (`BACKFILL_FAMILY`), and
    `cache-written`'s, whose cache is a default parse's (`REPEAT_QUERY`), and
    the first parses read at a default parse's level (`FIRST_PARSE_FAMILY`,
    `GZRSS_DATA`, `ZRSS_DATA`) — and a `parse` of theirs that inherits
    the request is reported exactly as anyone else's is."""
    return [
        command
        for command in command_shapes()
        if any(
            NO_STATISTICS not in run
            and "--preamble-only" not in run
            and not (command.startswith(GATHERING_FAMILIES) and GATHER_STATISTICS in run)
            for run in _PARSE_RUN.findall(_script(command))
        )
    ]

#: A byte budget stated on a command line. The flagless family must carry
#: neither this nor a worker count.
_BUDGET_STATED = re.compile(r"--memory \d+")

#: A byte budget stated to the SQL shell's session, ahead of its query.
_SESSION_BUDGET_STATED = re.compile(r"SET pgdump\.memory = \d+")


def flagless_flag_problems() -> list[str]:
    """Shapes in the flagless family that state a flag after all.

    The exemption `_NO_FLAGS` opens is from *stating a count*, and its whole
    premise is that the arrangement under test is the one a run with no flags
    resolves for itself. A shape that quietly acquired `--jobs` or
    `--memory` would still pass `worker_count_problems` — it is exempt
    — and would publish a stated arrangement under a heading that says
    discovered, which is the failure the count reconciliation exists against
    seen from the far side."""
    bad = []
    for command in command_shapes():
        if not command.startswith(_NO_FLAGS):
            continue
        script = _script(command)
        stated = [*_WORKER_COUNT.findall(script), *_BUDGET_STATED.findall(script)]
        if stated:
            bad.append(f"{command} states {', '.join(sorted(stated))}")
    return bad


#: Where a script's timed command starts: the whole script, or after a `;` or
#: an `&&`, never a bare `time ` inside an argument (a `v_time` column).
_TIMER = re.compile(r"(?:\A|; |&& )(?=time )")


def _timed_run(script: str) -> str:
    """`script` from its timer on, or whole where it times nothing."""
    match = _TIMER.search(script)
    return script[match.end():] if match else script


def unstated_jobs_problems() -> list[str]:
    """Shapes exempt as stating no count (`_UNSTATED_JOBS`) that state one
    after all, or state no allowance.

    The other side of that exemption, as `flagless_flag_problems` is of
    `_NO_FLAGS`'s: a shape that acquired `--jobs` would publish a stated
    count under a row saying unstated, and one that dropped `--memory` would
    read another budget than the stated rows it is held to. A shape running
    the SQL shell is held to stating no `target_partitions` on any run of it
    and its allowance as a `SET pgdump.memory`, the provider's spelling.
    **Each is read from its timer on** (`_timed_run`), and an untimed
    builder ahead of it is held to `SWEEP_JOBS`, so every leg of its figure
    reads one cache."""
    bad = []
    for command in _UNSTATED_JOBS:
        whole = _script(command)
        script = _timed_run(whole)
        ahead = whole[: len(whole) - len(script)]
        if _PARSE_RUN.search(ahead) and set(_WORKER_COUNT.findall(ahead)) != {f"--jobs {SWEEP_JOBS}"}:
            bad.append(f"{command}'s builder states no `--jobs {SWEEP_JOBS}` alone")
        if stated := _WORKER_COUNT.findall(script):
            bad.append(f"{command} states {', '.join(sorted(stated))}")
        if partitions := _DFCLI_PARTITIONS.findall(script):
            bad.append(f"{command} states {DFCLI_PARTITIONS}={', '.join(sorted(partitions))}")
        if _dfcli_partitions(script) is None:
            if len(_BUDGET_STATED.findall(script)) != 1:
                bad.append(f"{command} states no single `--memory`")
        elif len(_SESSION_BUDGET_STATED.findall(script)) != 1:
            bad.append(f"{command} states no single `SET pgdump.memory`")
    return bad


def pinned_count_problems() -> list[str]:
    """Command shapes stating a worker count that is neither `SWEEP_JOBS` nor a
    declared axis.

    The other half of the exemption `JOBS_AXIS` opens. `worker_count_problems`
    catches a shape that pins *nothing*; this catches one that pins something
    else — a shape edited to `--jobs 4` because a sitting wanted it that day, or
    a shape moved into a parallel family without being declared one. Either
    produces a table whose apparatus line is wrong about it, which is the same
    defect from the other side and is the one no `--stale` can see.

    The decode instrument states `--workers`, not `--jobs`, and its counts are
    its own figure's axis; it is exempt for the same reason, by prefix, and so
    are `gzip-first-pass`'s, `first-parse-readers`', `gzip-resident`'s,
    `zstd-resident`'s parcel paths' and gathering first pass's and
    `long-line-resident`'s families (`GZPASS_FAMILY`, `FIRST_PARSE_FAMILY`,
    `GZRSS_FAMILY`, `GZRSS_DATA`, `GZRSS_PARCEL`, `ZRSS_DATA`, `ZRSS_PARCEL`,
    `ZRSS_SHARE`, `ZRSS_LONG`, `LONG_RSS_FAMILY`), and
    `archive-entries`' resident leg (`ENTRIES_RSS`). So are the reserve figure's two stated families, whose
    count is the figure's own constant (`RESERVE_JOBS`), and its flagless one,
    which states nothing and is held to that by `flagless_flag_problems`.
    """
    bad = []
    for command in command_shapes():
        if command in (*_NO_WORKERS, *_UNSTATED_JOBS) or command.startswith(
            ("decode-", GZPASS_FAMILY, FIRST_PARSE_FAMILY, GZRSS_FAMILY, GZRSS_DATA, GZRSS_PARCEL,
             ZRSS_DATA, ZRSS_PARCEL, ZRSS_SHARE, ZRSS_LONG, LONG_RSS_FAMILY, ENTRIES_RSS,
             RESERVE_FAMILY, RESERVE_STEP_FAMILY, *_NO_FLAGS, *JOBS_AXIS)
        ):
            continue
        stated = set(_WORKER_COUNT.findall(_script(command)))
        if stated != {f"--jobs {SWEEP_JOBS}"}:
            bad.append(f"{command} states {', '.join(sorted(stated)) or 'nothing'}")
        partitions = _dfcli_partitions(_script(command))
        if partitions is not None and partitions != {str(SWEEP_JOBS)}:
            bad.append(
                f"{command} states {DFCLI_PARTITIONS}="
                f"{', '.join(sorted(partitions)) or 'nothing'}"
            )
    return bad

#: The worker counts each leg is read at: the serial path, `POOL_DEPTH`, and
#: the machine's hardware threads. **Three counts, not two**: a
#: parcel-path leg's pool is a constant below `POOL_DEPTH` and grows a parcel a reader
#: above it, so a reading either side of the depth is what separates the two
#: regimes, and the top count is where a first pass runs the most tasks
#: ahead, which only a stated `--jobs` reaches, a first pass recommending its
#: physical cores. Each is a `PARALLEL_JOBS` row, so the shape is
#: `parallel-peak-rss`'s, over another file and under `GZPASS_BUDGET`
#: (`GZRSS_FAMILY`); the indexed leg's is `zstd-resident`'s (`GZRSS_PARCEL`).
GZIP_RSS_JOBS: tuple[int, ...] = (1, 4, 24)

#: `gzip-resident`'s legs: the registered input, what the table calls
#: it, and its kind, which is how its `parse` reads the file and so the family
#: it runs (`GZIP_RSS_FAMILIES`) and the charge it runs under
#: (`gzip_charge.gzip_leg_charge`, an indexed one's solved by
#: `gzip_resident.indexed_parcel`).
#:
#: **Two charges, because a gzip `parse` runs under two.** A single
#: member's first `parse` is its first pass, billed once with its tasks and
#: readers beside it and no pool (`gzip_first_pass_charge`); a BGZF file is walked at open, so its first
#: `parse` parcel-decodes as an `.xz` file's does (`gzip_parcel_charge`). Those
#: two are compressions of `control` at `pg_dump`'s level, so neither's
#: plaintext or zlib differs from the other's.
#:
#: **The second is the first pass's falsifier**: a member whose reaches fill
#: the speculation limit (`repeated_gz`) with room, so each fills the plaintext
#: terms most of a task's charge is (`gzip_task_bytes`), where `control_gz`'s
#: only about do: the one on which an added worker holding more than it was
#: charged would show (`docs/design/decisions.md`, "D124"). The same zlib, level
#: and length of plaintext as `control_gz`, packed tighter.
#:
#: **The fourth is the first leg's file read over its finished index**, each
#: pallet decoded from a stored window where a BGZF one begins at a member, so
#: `pg_dump`'s own gzip has its parcel path read, and timed
#: (`measure.py --separation`), beside its first pass.
#:
#: **The last two are the two single members' first passes gathering
#: statistics**, the first pass a default parse runs, billed the parcels the
#: pass files ahead, a parcel a reader and a line beside what the first two
#: are, for one task fewer: what several readers of one open pass hold is held to the bill here,
#: over text packing as `pg_dump`'s does and over text at the limit.
GZIP_RSS_LEGS: tuple[tuple[str, str, str], ...] = (
    ("control_gz", "single member, first pass", "pass"),
    ("repeated_gz", "single member at the limit, first pass", "pass"),
    ("control_bgzf", "BGZF, parcel path", "walked"),
    ("control_gz", "single member, indexed, parcel path", "indexed"),
    ("control_gz", "single member, first pass gathering", "gathering"),
    ("repeated_gz", "single member at the limit, first pass gathering", "gathering"),
)

#: The command family each kind of `GZIP_RSS_LEGS` runs: a first `parse`, which
#: over one member is its first pass and over BGZF reads an index walked at
#: open, a strict one over a cache holding the index, or a first `parse`
#: gathering statistics.
GZIP_RSS_FAMILIES: dict[str, str] = {
    "pass": GZRSS_FAMILY,
    "walked": GZRSS_FAMILY,
    "indexed": GZRSS_PARCEL,
    "gathering": GZRSS_DATA,
}

#: The kinds of `GZIP_RSS_LEGS` whose `parse` is a single member's first pass,
#: which must open one and is billed as one.
GZIP_PASS_KINDS: tuple[str, ...] = ("pass", "gathering")

#: `zstd-resident`'s parcel-path counts over a default-level frame and over the
#: lz4 CLI's: the serial path, `POOL_DEPTH` and the guard, either side of the
#: pool's bend, as `GZIP_RSS_JOBS` reads a BGZF file's. The lz4 file's at the
#: same counts: its secant from 4 to 24 holds twenty readers' charges, each a
#: 4 MiB block's stored bytes and plaintext, well past a peak's resolution.
#: The default-level frame's again within `ZRSS_BINDING_SHARE`, so each count
#: has a leg at either share.
ZRSS_PARCEL_JOBS: tuple[int, ...] = (1, 4, 24)

#: Its counts over a `long` frame: one and three readers, a secant over what a
#: reader holds, both under the pool's depth. A reader is charged four of
#: the frame's windows beside its parcel, so the margin under `GZPASS_BUDGET`
#: holds a few, and a sitting whose `--jobs 3` resolves lower is refused
#: rather than read (`zstd_resident.long_allowance_problem`).
ZRSS_LONG_JOBS: tuple[int, ...] = (1, 3)

#: The counts its first pass gathering statistics is read at: the baseline and
#: the guard, where several readers may share the one decode.
ZRSS_DATA_JOBS: tuple[int, ...] = (4, 24)

#: The files that pass is read over, of `ZRSS_FILES`: the default-level frame
#: and the lz4 CLI's. **Not the `long` frame's**: the parcels a pass keeps
#: ahead are as long whatever its window, so its cell would add the one frame's
#: parcels to the other's decodes, each held to its bill already.
ZRSS_DATA_FILES: tuple[str, ...] = ("control_zst", "control_lz4_cli")

#: `zstd-resident`'s files, in its tables' order: the registered input and
#: what the table calls it. A default-level zstd frame and the lz4 CLI's are
#: each read by their first pass, gathering statistics too at `ZRSS_DATA_JOBS`,
#: and by their parcel path at `ZRSS_PARCEL_JOBS`, the zstd one within
#: `ZRSS_BINDING_SHARE` too; the `long`
#: frame by its first pass and at `ZRSS_LONG_JOBS`.
ZRSS_FILES: tuple[tuple[str, str], ...] = (
    ("control_zst", "zstd, level 3"),
    ("control_zst_long", "zstd, level 3 `long`"),
    ("control_lz4_cli", "lz4 CLI, 4 MiB blocks"),
)

