"""The register: every figure's declaration, in run order -- a figure that shares a reading comes
after the figure that takes it -- and the queries over it by id."""

from __future__ import annotations

from generate_gzip_input import (
    GNU_GZIP_VERSION,
    ZLIB_VERSION,
    ZLIBNG_COMPAT_VERSION,
    ZLIBNG_VERSION,
)

import generate_long_lines as long_lines

from measurement import inputs
from measurement import runspec
from measurement import shapes
from measurement.figures import declaration
from measurement.figures import stand_ins


def subtraction_sweep(source: str, a: str, b: str) -> int:
    """The sweep of `source` in which a reading across `a` and `b` is taken:
    the one group holding both, for a pair some figure declares.

    **An undeclared pair is refused**, and so is a declared one no single
    group holds: either is a difference whose two sides may come from two
    sweeps, which is a session's drift published as a between-file one."""
    pair = {a, b}
    if not any(
        s.source == source and set(s.inputs) == pair
        for fig in EVERY_FIGURE
        for s in fig.subtracts
    ):
        raise ValueError(
            f"no figure declares a subtraction of {a!r} and {b!r} over {source}'s reps "
            "(`Figure.subtracts`)"
        )
    homes = [gi for gi, group in enumerate(EVERY_BY_ID[source].sweeps) if pair <= set(group)]
    if len(homes) != 1:
        raise ValueError(
            f"{source} measures {a!r} and {b!r} together in {len(homes)} sweeps, not one"
        )
    return homes[0]

#: The figure's two sweeps: each nested file with a control of its own, since
#: two of them and a control do not fit `warm_bound` and every reading across
#: files is against control (`Figure.subtracts`). The first sweep's control is
#: the one `cross-file-floor` and the allocator table read.
_NESTED_SWEEPS: tuple[tuple[str, str], ...] = (("control", "composite"), ("control", "arrays"))

# -- the per-block series ---------------------------------------------------

_BLOCK_COUNTS = (500, 1000, 2000, 4000)

#: The series, and the control that makes it readable as one: the same byte
#: count in **one** `COPY` block. Without it the table shows a cost rising with
#: block count and cannot say how much of the cost *is* block count — the
#: one-block run is what the 4000-block figure is a multiple of. A control the
#: harness does not run is a control that goes stale silently.
_QUADRATIC_ROWS: tuple[tuple[str, str], ...] = (
    ("one_block", "1 (control)"),
    *tuple((f"blocks{n}", f"{n}") for n in _BLOCK_COUNTS),
)

# -- what a scan holds resident ---------------------------------------------

#: The four rows of `peak-rss`, in table order: an input and what it varies.
#:
#: **Three readings, two controlled comparisons, one pivot.** `one_block` is
#: the pivot; `control` is the *same generator, same seed, same shape* at 1536x
#: the bytes, so the first two rows differ in bytes and nothing else; and the
#: block-count rows multiply the block count by 500 and 4000 in no more bytes
#: than the pivot's. That is what lets one table answer both halves
#: of the claim it carries -- nothing accumulates per byte, nothing accumulates
#: per block -- which is precisely what koji, at 74 blocks over 784 GB, cannot:
#: a cost that scales with block count cannot express itself in it at all.
_RSS_ROWS: tuple[str, ...] = ("one_block", "control", "blocks500", "blocks4000")

#: The pivot every subtraction in this table is taken against.
_RSS_PIVOT = "one_block"

# -- what that growth is made of --------------------------------------------

#: The two block counts every leg of `rss-attribution` is taken at.
#:
#: **Two, not one.** A single absolute at 4,000 blocks folds in a baseline that
#: differs by 110 MiB between allocators, and jemalloc would read as
#: catastrophic on absolutes when its *slope* is within 35% of glibc's. Both
#: are `generate_block_count_bench.py` outputs, so the pair differs in block
#: count and in nothing else, and each reading the table publishes is a slope
#: in blocks rather than one number with a fixed baseline inside it.
_ATTRIBUTION_INPUTS: tuple[str, str] = ("blocks500", "blocks4000")

#: The nine legs, in table order: what the table calls the leg, which binary
#: runs it, and which command shape it is.
#:
#: **The two allocators besides the shipped one are named, never
#: re-specified.** What a leg's
#: binary *is* -- `--no-default-features`, its own target dir, `--version` read
#: back -- is the `allocator` figure's apparatus rule, so this figure calls
#: `ensure_allocator_binary` rather than carrying a second recipe for the same
#: builds, which is how two recipes for one binary come to differ. What is
#: genuinely this figure's own is its shapes, the preamble prepass and `info`
#: over a finished cache among them, which are what separate a cost paid per
#: *table* from one paid per `COPY` block.
_ATTRIBUTION_LEGS: tuple[tuple[str, str, str], ...] = (
    ("`parse` — the `peak-rss` row", "pgdt", "parse-rss"),
    ("`parse`, system", "alloc:system", "parse-rss"),
    ("`parse`, jemalloc", "alloc:jemalloc", "parse-rss"),
    ("`parse --preamble-only`", "pgdt", "parse-preamble-rss"),
    ("`info --cache` over the finished cache", "pgdt", "info-cache-rss"),
    ("`query` (no match), cached", "pgdt", "query-nomatch-cached-rss"),
    ("`query` (no match), `--cache none`", "pgdt", "query-nomatch-rss"),
    ("`query` (no match), `--cache none`, system", "alloc:system", "query-nomatch-rss"),
    ("`query` (no match), `--cache none`, jemalloc", "alloc:jemalloc", "query-nomatch-rss"),
)


def _attribution_specs() -> list[tuple[str, runspec.RunSpec, runspec.RunSpec]]:
    """Each leg's label and its two specs, small block count first.

    A leg is identified by binary *and* shape, never by its label: `RunSpec.key`
    carries neither the label nor anything else, so two legs differing only in
    the words the table prints would silently share one reading. A test holds
    the nine apart."""
    return [
        (
            label,
            *(
                runspec.RunSpec(binary, name, command, "warm", f"{label} — {name}")
                for name in _ATTRIBUTION_INPUTS
            ),
        )
        for label, binary, command in _ATTRIBUTION_LEGS
    ]

# -- the allocator ----------------------------------------------------------

#: The three headline shapes, over the control file, warm, each paired with
#: the figure whose reading of it is shared rather than retaken, in the
#: register's container as its legs are (`test_borrowing.py` holds every edge
#: to one).
#:
#: These are the shapes the phase's baseline table quotes and the shapes the
#: profile was taken on: `parse` is discovery, and the two `query` modes are
#: row extraction with and without typing. Nothing narrower would answer the
#: question, because the allocator's share of each is different -- the
#: allocator is ~8% of a `typed` query's user time and does not appear in
#: `parse`'s profile at all, and it is `parse` where the answer turned out to
#: be decided.
_ALLOCATOR_SHAPES: tuple[tuple[str, str, str], ...] = (
    ("parse", "`pgdt parse` — structure discovery", "scan-throughput-warm"),
    (
        "query-strings",
        "`query --schema-mode strings` — zero-copy extraction",
        "nested-end-to-end",
    ),
    ("query-typed", "`query --schema-mode typed`", "nested-end-to-end"),
)

#: The same three shapes as a borrow graph the register can read. Built from
#: `_ALLOCATOR_SHAPES` rather than written out again, so a shape added there
#: cannot be one the harness forgets to share.
ALLOCATOR_SHARES: tuple[runspec.Shared, ...] = tuple(
    runspec.Shared(
        source,
        f"the reference column's `{command}` row",
        (runspec.RunSpec("pgdt", "control", command, "warm", ""),),
    )
    for command, _, source in _ALLOCATOR_SHAPES
)

#: Where mimalloc's purge delay is decided: the default and the shim naming it
#: (`src/alloc.rs`, `src/alloc/purge.c`), the build compiling the shim, the
#: manifest's entries linking mimalloc and the root's its entry inherits, and
#: the lock file's pinning its version. The `purge-delay` figures' setting
#: (`declaration.Setting`).
PURGE_DELAY_SETTING: tuple[declaration.Part, ...] = (
    declaration.Part("crates/pgdt/src/alloc.rs"),
    declaration.Part("crates/pgdt/src/alloc/"),
    declaration.Part("crates/pgdt/build.rs"),
    *(
        declaration.Part("crates/pgdt/Cargo.toml", key)
        for key in ("features.mimalloc", "dependencies.mimalloc", "dependencies.libmimalloc-sys")
    ),
    declaration.Part("Cargo.toml", "workspace.dependencies.mimalloc"),
    *(declaration.Part("Cargo.lock", name) for name in ("mimalloc", "libmimalloc-sys")),
)

#: The shipped checkpoint spacing, which `gzseek-spacing`'s legs vary.
SPACING = "crates/pgdt-io/src/source/compressed/spacing.rs"

#: What the `gzseek-*` figures run that `pgdt` does not build: the example
#: driving the crate, and the inflate instrument behind the reference rows.
GZSEEK_APPARATUS: tuple[str, ...] = (
    "crates/pgdt-gzip-seek/examples/gz_read.rs",
    "crates/gzip-inflate/src/",
    "crates/gzip-inflate/Cargo.toml",
)

#: The one reading this figure does not take on the budget axis: the shipped
#: serial arrangement, at the library's own `DEFAULT_MEMORY_BUDGET`.
#:
#: **It is `peak-rss`'s `control` row's argv, and not that run**: it runs in
#: this figure's container, `peak-rss`'s in the register's, and a borrow
#: crosses only between figures in one container. A plain source's serial
#: budget is the library's default in either (`Parallelism::fit`), so the
#: reserve this row subtracts is the same quantity; `run_reserve` reads the
#: budget back off the run and refuses the figure where it is not.
#:
#: *Rejected:* this spec alone in the register's container, borrowed — an edge
#: manufactured to drop a number the container already makes a second
#: measurement, confining the figure to a stamped sweep; and the stated axis in
#: the register's container, below what `PARALLEL_HEADROOM` sizes its
#: largest budget at.
_RESERVE_BASELINE = runspec.RunSpec("pgdt", "control", "parse-rss", "warm", "plain, serial default")

#: The first pass every codec's serial or speculating pass runs through: the
#: shell drawn out of `deflate/`, which a gzip, zstd or lz4 first pass reads
#: by, the budget its checkpoints are placed within, and the window store it
#: compresses each window into.
FIRST_PASS_SHELL = (
    "crates/pgdt-io/src/source/compressed/budget.rs",
    "crates/pgdt-io/src/source/compressed/first_pass.rs",
    "crates/pgdt-io/src/source/compressed/first_pass/",
    "crates/pgdt-io/src/source/compressed/window.rs",
    "crates/pgdt-io/src/source/compressed/window/",
)

#: The read path a gzip `parse` adds to `READ`: the deflate adapter, its first
#: pass and walk, and the crate beneath them. Kept apart from `READ` so a
#: change here leaves the `.xz` and plain figures current.
GZIP_READ = (
    *FIRST_PASS_SHELL,
    "crates/pgdt-io/src/source/compressed/deflate.rs",
    "crates/pgdt-io/src/source/compressed/deflate/",
    "crates/pgdt-gzip-seek/src/",
    "crates/pgdt-gzip-seek/Cargo.toml",
)

#: The read path a zstd or lz4 `parse` adds to `READ`, the shell aside: each
#: adapter and its pass, the spacings they size pallets and parcels by, and
#: the crates beneath them.
FRAME_READ = (
    *(
        f"crates/pgdt-io/src/source/compressed/{name}"
        for name in ("zstd.rs", "zstd/", "lz4.rs", "lz4/", "codec.rs", "spacing.rs")
    ),
    "crates/pgdt-zstd-seek/src/",
    "crates/pgdt-zstd-seek/Cargo.toml",
    "crates/pgdt-lz4-seek/src/",
    "crates/pgdt-lz4-seek/Cargo.toml",
)

#: The read path a `parse` of an archive adds: its contents, the block source
#: each table's data is reached by, an entry's stream and first pass, and what
#: its reader is charged. A directory's and a tar's are here with the custom
#: archive's, the one format a figure reads.
ARCHIVE_READ = (
    "crates/pgdt-dump/src/archive.rs",
    "crates/pgdt-dump/src/archive/",
    "crates/pgdt-dump/src/block_source.rs",
    "crates/pgdt-dump/src/block_source/",
    "crates/pgdt-io/src/source/entry.rs",
    "crates/pgdt-io/src/source/entry/",
    "crates/pgdt-io/src/source/directory.rs",
    "crates/pgdt-io/src/source/directory/",
    "crates/pgdt-io/src/source/tar.rs",
    "crates/pgdt-io/src/source/tar/",
    "crates/pgdt-io/src/source/holdings/dump/charge.rs",
    "crates/pgdt-io/src/source/compressed/entry.rs",
    "crates/pgdt-io/src/source/compressed/stream.rs",
    "crates/pgdt-model/src/archive.rs",
    "crates/pgdt-mapping/src/forward.rs",
)

# -- what a parallel gzip first pass buys -----------------------------------

#: `gzip-first-pass`'s single members, in its table's column order: the
#: registered input, the writer that wrote it, and what that file is to a
#: reader. **Every one is `control`**, so a leg's plaintext and its rate's
#: denominator are one file's and the legs differ by their writer's blocks
#: alone, which is what a speculation finds a reach's start by.
GZPASS_WRITERS: tuple[tuple[str, str, str], ...] = (
    ("control_gz", f"zlib {ZLIB_VERSION}, level 6", "`pg_dump -Z` over stock zlib"),
    (
        "control_gz_ng",
        f"zlib-ng-compat {ZLIBNG_COMPAT_VERSION}, level 6",
        "`pg_dump -Z` on Fedora 44, whose zlib is zlib-ng's compatibility build",
    ),
    ("control_gz_gnu", f"GNU gzip {GNU_GZIP_VERSION}, level 6", "`pg_dump | gzip`"),
    (
        "control_gz_quick",
        f"zlib-ng {ZLIBNG_VERSION}, level 1",
        "a writer ending no block before its last, whose first pass the frontier carries alone",
    ),
)

# -- what the data level costs, and what its statistics buy ----------------

#: `statistics-gathering`'s inputs, in the table's row order: the three
#: scan-throughput inputs, and the `--arrays --composite` file. **The control
#: and the arrays file bracket the census**: a control row holds no array, so
#: the census reads only its counted columns, and every arrays row holds three
#: nested values it inspects as well, so the two rows' profiles of the `data`
#: leg attribute the census on the shape most dumps have and on the one it
#: exists for. **Two of the inputs hold no `COPY` row**, and a data-level
#: `parse` over them observes nothing: their rows are what the level costs
#: where it records nothing, which is the control's row read from the other
#: side.
_STATISTICS_ROWS: tuple[tuple[str, str], ...] = (
    ("control", "`COPY` block"),
    ("arrays", "`COPY` block, arrays in every row"),
    ("large_object", "Large-object region"),
    ("insert_run", "`INSERT` run"),
)

#: `statistics-gathering`'s `control` metadata leg: `peak-rss`'s `control`
#: run, its wall clock and resident set both republished. **One number per
#: measurement**: the binary, argv, input and container are that run's, so a leg
#: of its own would put a second number for it in the doc. The cost is that the
#: figure stands in `peak-rss`'s closure, publishing only from a stamped sweep,
#: and that the row's Δ reads that figure's interleave against this one's data
#: leg, where every other row reads one interleaved pair.
#:
#: *Rejected:* the borrow reversed, `peak-rss` reading `control` from here —
#: the cross-sweep difference then lands on `peak-rss`'s per-byte slope, and
#: both figures are confined all the same.
STATISTICS_CONTROL_SHARE = runspec.Shared(
    "peak-rss",
    "the `COPY` block row's metadata level, its wall clock and resident set, "
    "its Δ read across that figure's interleave and this one's",
    (runspec.RunSpec("pgdt", "control", "parse-rss", "warm", ""),),
)


def long_line_groups(kind: str) -> tuple[tuple[str, ...], tuple[str, ...]]:
    """`kind`'s sweeps, as the lengths' tokens: every length but the bound,
    which the secant and its residuals subtract; then the lengths read at one
    worker alone beside the secant's longer end, their anchor.

    **Two sweeps because the bound's cluster outgrows the tmpfs room beside
    the ladder** (`warm_bound`): an anchor of the secant's longer end, measured
    in each, lets the bound's residual subtract within its own sweep and take
    from the other only the secant, a per-byte rate, never a reading
    (`Subtraction`)."""
    ladder = tuple(
        length for length in inputs.long_line_lengths(kind) if length not in inputs.LONG_LINE_SERIAL_ONLY
    )
    return ladder, (inputs.LONG_LINE_SECANT[1], *inputs.LONG_LINE_SERIAL_ONLY)


def long_line_warm_groups() -> tuple[tuple[str, ...], ...]:
    """Every sweep, in order: each kind's (`long_line_groups`)."""
    return tuple(
        tuple(inputs.long_line_input(kind, length) for length in group)
        for kind in long_lines.KINDS
        for group in long_line_groups(kind)
    )


# -- what each purge delay leaves resident -----------------------------------


def purge_delay_resident_groups() -> tuple[tuple[str, ...], ...]:
    """`purge-delay-resident`'s sweeps: each kind's ladder, as
    `long-line-resident` stages it, then its lines at the bound alone. No
    anchor beside the bound: nothing here subtracts across the two."""
    return tuple(
        tuple(inputs.long_line_input(kind, length) for length in group)
        for kind in long_lines.KINDS
        for group in (long_line_groups(kind)[0], inputs.LONG_LINE_SERIAL_ONLY)
    )

FIGURES: list[declaration.Figure] = [
    declaration.Figure(
        id="scan-throughput-cold",
        also_quoted_by=(
            "docs/design/pg-dump-compatibility.md",
            "docs/design/roadmap.md",
        ),
        section="Scan throughput by input shape",
        table_label="Every run cold, on the SSD",
        stage="cold",
        depends=(
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.GEN_SHAPES,
        ),
        cold_inputs=("control", "large_object", "insert_run"),
    ),
    declaration.Figure(
        id="scan-throughput-warm",
        also_quoted_by=(
            "docs/design/pg-dump-compatibility.md",
            "docs/design/roadmap.md",
        ),
        section="Scan throughput by input shape",
        table_label="Every run warm, on tmpfs",
        stage="warm",
        depends=(
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.GEN_SHAPES,
        ),
        warm_inputs=("control", "large_object", "insert_run"),
        warm_groups=(("control",), ("large_object",), ("insert_run",)),
    ),
    # The third device class, and the only one that can price the I/O
    # defaults: on the HDD and the SATA SSD the device is the whole cost and
    # on tmpfs there is no device at all, so a readahead, `fadvise` or
    # chunk-size change has nowhere to show. Like the other two, it borrows
    # nothing: its `COPY` row is its own reading.
    declaration.Figure(
        id="scan-throughput-nvme",
        also_quoted_by=(
            "docs/design/pg-dump-compatibility.md",
        ),
        section="Scan throughput by input shape",
        table_label="Every run cold, on the NVMe",
        stage="cold-nvme",
        depends=(
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.GEN_SHAPES,
        ),
        nvme_inputs=("control", "large_object", "insert_run"),
    ),
    # The one of the three I/O defaults that is a value rather than a scheme,
    # and the only one that can be swept without a second build: `--chunk-size`
    # is a flag, so every row here is the same binary over the same file.
    # It borrows nothing -- the default row is a `parse` under a flag the
    # throughput tables do not pass, so it is its own reading even where the
    # number would look interchangeable with theirs.
    declaration.Figure(
        id="chunk-size",
        section="What the read chunk size is worth",
        stage="warm+cold+cold-nvme",
        depends=(*declaration.SCAN, *declaration.MAP, *declaration.READ, *declaration.QUERY_CLI, *declaration.GEN_PERF),
        warm_inputs=("control",),
        cold_inputs=("control",),
        nvme_inputs=("control",),
        # The default is `SCAN_CHUNK_DEFAULT_SIZE_BYTES`, and the throughput
        # tables read the control at it in all three regimes, as
        # `inflate-throughput`'s plain `parse` does under the CLI they leave
        # undeclared. The curve the default is chosen from also turns on the
        # pool's ceiling, which the legs bracket (`shapes.CHUNK_SIZES`), and on
        # the partition multiple the default sits on: `POOL_MAX_BYTES` in
        # `pool.rs`, `PLAIN_PARTITION_CHUNKS` in `local.rs`. The setting is
        # those three constants.
        setting=declaration.Setting(
            parts=(
                declaration.Part("crates/pgdt-io/src/source.rs", "SCAN_CHUNK_DEFAULT_SIZE_BYTES"),
                declaration.Part("crates/pgdt-io/src/source/pool.rs", "POOL_MAX_BYTES"),
                declaration.Part("crates/pgdt-io/src/source/local.rs", "PLAIN_PARTITION_CHUNKS"),
            ),
            shipped_by=(
                "scan-throughput-cold",
                "scan-throughput-warm",
                "scan-throughput-nvme",
                "inflate-throughput",
            ),
        ),
    ),
    declaration.Figure(
        id="nested-end-to-end",
        section="A typed query over nested columns costs 6.6 µs a row more than a string one",
        stage="warm",
        depends=declaration._declare(*declaration.NESTED, *declaration.DECODE, *declaration.MAP, *declaration.READ, *declaration.QUERY_CLI, *declaration.GEN_PERF, *declaration.CACHED_QUERY),
        warm_inputs=("control", "composite", "arrays"),
        warm_groups=_NESTED_SWEEPS,
        subtracts=(
            runspec.Subtraction(
                "nested-end-to-end", ("control", "arrays"), "the headline, paired per rep"
            ),
            *(
                runspec.Subtraction(
                    "nested-end-to-end",
                    ("control", nested),
                    "each nested file's `strings` leg against its control's",
                )
                for _, nested in _NESTED_SWEEPS
            ),
        ),
    ),
    declaration.Figure(
        id="cross-file-floor",
        section="The cross-file subtraction bottoms out at about half a microsecond a row",
        stage="warm",
        depends=declaration._declare(*declaration.NESTED, *declaration.DECODE, *declaration.READ, *declaration.QUERY_CLI, *declaration.GEN_PERF, *declaration.CACHED_QUERY),
        warm_inputs=("control", "control43"),
        shares=(
            #: Consumed, not republished: row 1 is `_per_row_diffs` over the
            #: nested sweep's own reps, which publishes a per-row difference
            #: rather than either of the readings it is taken from. So it
            #: orders the run and pulls the source in, and is not an edge of
            #: the sharing closure.
            runspec.Shared("nested-end-to-end", "row 1's per-rep differences"),
        ),
        subtracts=(
            runspec.Subtraction(
                "nested-end-to-end", ("control", "composite"), "row 1, the composite's share"
            ),
            runspec.Subtraction("cross-file-floor", ("control", "control43"), "row 2, the seed floor"),
        ),
    ),
    declaration.Figure(
        id="per-block-quadratic",
        section="Per-block cache saving goes as the block count",
        stage="warm",
        depends=(*declaration.MAP_BUILD, *declaration.READ, *declaration.CACHE, *declaration.GEN_BLOCKS, *declaration.GEN_PERF),
        warm_inputs=tuple(name for name, _ in _QUADRATIC_ROWS),
        #: The prose reads each block count's `parse` against the one-block
        #: control, of the widest row's bytes.
        subtracts=tuple(
            runspec.Subtraction(
                "per-block-quadratic",
                (_QUADRATIC_ROWS[0][0], name),
                "a block count against the control",
            )
            for name, _ in _QUADRATIC_ROWS[1:]
        ),
    ),
    # A figure whose reading is not a time. It is registered rather than left a
    # koji row because a claim outside the register has no `depends` edge to go
    # red when the read path moves, and koji's run captures no resident figure
    # a correction could come from. `depends` therefore carries the read path first — that is the
    # mechanism the claim is about — and the map and the cache, which are what
    # a per-block cost would accumulate in.
    declaration.Figure(
        id="peak-rss",
        also_quoted_by=(
            "docs/manual/dump-inspection.md",
            "README.md",
        ),
        #: The manual and the README state the *claim* this figure licenses to
        #: a reader who cannot check it against the code, and neither names the
        #: figure — which is what keeps them declared while the read path (`READ`), which
        #: quotes the reading and says `peak-rss` doing it, is computed.
        #:
        #: **Only half of the manual's sentence is this figure's.** "Does not
        #: grow with the size of the dump" is these rows; "grows with the
        #: number of tables, by roughly 10 KB each" is a per-*table* claim this
        #: figure's inputs cannot license, since `blocks4000` gives every table
        #: exactly one `COPY` block and the per-table and per-block axes
        #: coincide in it. That half is `rss-attribution`'s, which separates
        #: them by stopping a leg at the preamble.
        section="What a scan holds resident, per byte and per block",
        stage="warm",
        # `MAP` rather than `MAP_BUILD`: what the latter adds is `STREAM`,
        # which `SCAN` already names, and a path declared twice is printed
        # twice by `--list`.
        depends=(*declaration.RSS_INSTRUMENT, *declaration.READ, *declaration.SCAN, *declaration.MAP, *declaration.CACHE, *declaration.GEN_PERF, *declaration.GEN_BLOCKS),
        warm_inputs=_RSS_ROWS,
        subtracts=tuple(
            runspec.Subtraction("peak-rss", (_RSS_PIVOT, name), "a row against the pivot")
            for name in _RSS_ROWS
            if name != _RSS_PIVOT
        ),
    ),
    declaration.Figure(
        id="map-only",
        section="Per-block cache saving goes as the block count (the map alone)",
        stage="warm",
        depends=(*declaration.MAP_BUILD, *declaration.READ, *declaration.QUERY_CLI, *declaration.GEN_BLOCKS),
        warm_inputs=("blocks1000", "blocks2000", "blocks4000"),
        #: The prose reads the series' growth per doubling, row by row.
        subtracts=(
            runspec.Subtraction("map-only", ("blocks1000", "blocks2000"), "the first doubling"),
            runspec.Subtraction("map-only", ("blocks2000", "blocks4000"), "the second doubling"),
        ),
    ),
    declaration.Figure(
        id="preamble-prepass",
        section="The preamble prepass is bounded by the schema, not by the dump",
        stage="warm",
        depends=(*declaration.PREAMBLE, *declaration.MAP_BUILD, *declaration.READ, *declaration.CACHE, *declaration.GEN_BLOCKS),
        warm_inputs=("blocks4000",),
    ),
    declaration.Figure(
        id="nested-decode-micro",
        section="Nested decode costs what it copies, and an element is now a borrowed slice",
        stage="criterion",
        depends=(
            "crates/pgdt-codec/src/value/nested.rs",
            "crates/pgdt-codec/src/value/nested/output.rs",
            "crates/pgdt-codec/benches/decoders.rs",
        ),
    ),
    # Which form a resumable reader takes: one reader as today's pull walk, an
    # `async` walk and a hand-written push machine, over `nested-decode-micro`'s
    # literals and a scalar, one run and a run a byte.
    declaration.Figure(
        id="resumable-reader-micro",
        section="Which form a resumable reader takes",
        stage="criterion",
        depends=(
            "crates/pgdt-codec/benches/resumable/main.rs",
            "crates/pgdt-codec/benches/resumable/pull.rs",
            "crates/pgdt-codec/benches/resumable/walk.rs",
            "crates/pgdt-codec/benches/resumable/push.rs",
        ),
    ),
    # `depends` carries the scan path as well as the decode one: the zero-column row is an absolute reading of replay
    # with nothing decoded, so a change in what replay costs moves it directly
    # rather than cancelling out of a difference.
    declaration.Figure(
        id="projection-widths",
        section="What a column costs: five projection widths over one file",
        stage="warm",
        depends=declaration._declare(*declaration.SCAN, *declaration.NESTED, *declaration.DECODE, *declaration.READ, *declaration.QUERY_CLI, *declaration.GEN_PERF, *declaration.CACHED_QUERY),
        warm_inputs=("arrays",),
    ),
    # The figure whose subject is a filter's own cost, the others passing one to
    # price what it prunes or holds. `depends` carries the scan path for the same reason `projection-widths` does — every row is an
    # absolute reading of replay with nothing decoded — and `QUERY_CLI`
    # because `--where` is parsed there. `batch.rs` is deliberately absent:
    # no row survives any of these predicates, so `push_row` never runs.
    declaration.Figure(
        id="predicate-terms",
        section="What a filter term costs, and how much of it is the walk to its field",
        stage="warm",
        depends=declaration._declare(*declaration.PREDICATE, *declaration.SCAN, *declaration.READ, *declaration.QUERY_CLI, *declaration.GEN_PERF, *declaration.CACHED_QUERY),
        warm_inputs=("control",),
    ),
    # `depends` is the union of what moves the three shapes it times, because
    # a table of *ratios* between allocators is invalidated by a change in
    # what any of the three shapes allocates -- which is most of the row path.
    # The CLI's own manifest is in there too: that is where the legs are
    # declared and where the shipped default lives, so a change to it changes
    # what this figure is a figure of.
    declaration.Figure(
        id="allocator",
        section="Which allocator a figure was taken under",
        stage="warm",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.READ,
            *declaration.QUERY_CLI,
            *declaration.GEN_PERF,
            # Its two `query` shapes read a data-level cache (`CACHED_QUERY`).
            *declaration.CACHE,
            *declaration.STATISTICS,
            # Where the legs are declared and where the shipped default lives,
            # so a change to it changes what this figure is a figure of, and
            # where mimalloc's entry and each allocator's version resolve.
            # `src/alloc.rs` needs no line of its own: `QUERY_CLI` is the
            # directory.
            "crates/pgdt/Cargo.toml",
            "Cargo.toml",
            "Cargo.lock",
        ),
        warm_inputs=("control",),
        shares=ALLOCATOR_SHARES,
        # The shipped leg is the one it borrows.
        setting=declaration.Setting(
            parts=(
                *(
                    declaration.Part("crates/pgdt/Cargo.toml", key)
                    for key in (
                        "features.default",
                        "features.jemalloc",
                        "features.mimalloc",
                        "features.system",
                        "dependencies.mimalloc",
                        "dependencies.libmimalloc-sys",
                        "dependencies.tikv-jemallocator",
                    )
                ),
                declaration.Part("Cargo.toml", "workspace.dependencies.mimalloc"),
                # `tikv-jemalloc-sys` is the engine, which no manifest names.
                *(
                    declaration.Part("Cargo.lock", name)
                    for name in ("mimalloc", "libmimalloc-sys", "tikv-jemallocator", "tikv-jemalloc-sys")
                ),
                declaration.Part("crates/pgdt/src/alloc.rs"),
                declaration.Part("crates/pgdt/src/alloc/"),
            ),
            shipped_by=tuple(dict.fromkeys(source for _, _, source in _ALLOCATOR_SHAPES)),
        ),
    ),
    # What link-time optimization buys the shipped build, read once on the
    # one-crate tree and once on the split one. `depends` is `allocator`'s,
    # whose three shapes it times, plus where the legs are declared — the root
    # manifest's profiles — and `crates/pgdt/build.rs`, which names a leg's
    # profile, and what moves its fourth, the provider's typed scan: the
    # DataFusion crates, and the pruning its filter consults; and the counter
    # every leg runs under.
    declaration.Figure(
        id="release-profile",
        stand_in=stand_ins.parallel_scan,
        section="What link-time optimization buys the shipped build",
        stage="warm",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.READ,
            *declaration.QUERY_CLI,
            *declaration.GEN_PERF,
            *declaration.CACHE,
            *declaration.STATISTICS,
            "crates/pgdt-query/src/prune.rs",
            *declaration.DATAFUSION,
            "crates/pgdt/Cargo.toml",
            "crates/pgdt/build.rs",
            "Cargo.toml",
            "Cargo.lock",
            *declaration.COUNTER_INSTRUMENT,
        ),
        warm_inputs=("control",),
        counts_instructions=True,
        # Every figure times the shipped profile; these time its shapes.
        setting=declaration.Setting(
            parts=(
                *(
                    declaration.Part("Cargo.toml", f"profile.{name}")
                    for name in ("release", "release-default", "release-thin", "release-fat")
                ),
                declaration.Part("crates/pgdt/build.rs"),
            ),
            shipped_by=(
                *dict.fromkeys(source for _, _, source in _ALLOCATOR_SHAPES),
                "parallel-scan-throughput",
            ),
            apparatus=declaration.COUNTER_INSTRUMENT,
        ),
    ),
    declaration.Figure(
        id="xz-decode-scaling",
        stand_in=stand_ins.decode,
        section="What a second decode worker buys, and what the twenty-fourth does not",
        stage="warm-parallel",
        # In the register's container: at 24 workers over 24 MiB blocks the
        # decoder holds 24 decoded slots, 26 compressed windows and 24 LZMA2
        # dictionaries, around 950 MB on the generated leg.
        #
        # Not the library's read path: no `pgdt` runs here at all. What can move
        # this figure is the decoder, the instrument that drives it, and the
        # generators behind the two files — including the perf generator, which
        # the control leg's bytes are a compression of.
        depends=(
            "crates/pgdt-xz-seek/src/",
            "crates/pgdt-io/examples/xz_decode.rs",
            "scripts/generate_xz_input.py",
            *declaration.GEN_PERF,
        ),
        warm_inputs=("control_xz", "koji_xz"),
    ),
    # A first pass's serial inflate against the plain parse, on tmpfs, SSD and NVMe.
    # What can move it is the instrument and the backends it pins, the
    # generators behind both files, and everything the `parse` row runs
    # through — the scanner, the map, the read path and the CLI.
    declaration.Figure(
        id="inflate-throughput",
        section="What serial inflate costs against the plain parse",
        stage="warm+cold+cold-nvme",
        depends=declaration._declare(
            "crates/gzip-inflate/src/",
            "crates/gzip-inflate/Cargo.toml",
            "scripts/generate_gzip_input.py",
            *declaration.GEN_PERF,
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.QUERY_CLI,
        ),
        warm_inputs=("control", "control_gz"),
        cold_inputs=("control", "control_gz"),
        nvme_inputs=("control", "control_gz"),
        subtracts=(
            runspec.Subtraction(
                "inflate-throughput",
                ("control", "control_gz"),
                "each inflate row's time against the plain `parse`'s",
            ),
        ),
    ),
    # `pgdt-gzip-seek`'s first pass and resumed pallet decodes on each engine it builds
    # over. What can move it is the crate and its example, the engines its
    # manifest and the lock file pin, the inflate instrument behind the
    # reference rows, and the generators behind the file.
    declaration.Figure(
        id="gzseek-backend",
        section="Which engine `pgdt-gzip-seek` reads gzip through",
        stage="warm",
        depends=declaration._declare(
            "crates/pgdt-gzip-seek/src/",
            "crates/pgdt-gzip-seek/examples/gz_read.rs",
            "crates/pgdt-gzip-seek/Cargo.toml",
            "crates/gzip-inflate/src/",
            "crates/gzip-inflate/Cargo.toml",
            "scripts/generate_gzip_input.py",
            "Cargo.lock",
            *declaration.GEN_PERF,
        ),
        warm_inputs=("control_gz",),
        # The manifest names the engines and the default, the lock file the
        # version of `zlib-rs`, the engine under `libz-rs-sys`; `zlib.rs` is
        # what each is driven through.
        setting=declaration.Setting(
            parts=(
                *(
                    declaration.Part("crates/pgdt-gzip-seek/Cargo.toml", key)
                    for key in ("features", "dependencies.libz-rs-sys", "dependencies.libz-sys")
                ),
                declaration.Part("Cargo.lock", "zlib-rs"),
                declaration.Part("crates/pgdt-gzip-seek/src/zlib.rs"),
            ),
            shipped_by=("gzip-first-pass",),
            apparatus=GZSEEK_APPARATUS,
        ),
    ),
    # gzip's own costs at each candidate checkpoint spacing, on the engine
    # `pgdt-gzip-seek` ships. What can move it is the crate and its example, the
    # engine its manifest pins, the inflate instrument behind the reference
    # rows, and the generators behind the file.
    declaration.Figure(
        id="gzseek-spacing",
        stand_in=stand_ins.gzip_spacing,
        section="What a checkpoint's spacing costs gzip",
        stage="warm",
        depends=declaration._declare(
            "crates/pgdt-gzip-seek/src/",
            "crates/pgdt-gzip-seek/examples/gz_read.rs",
            "crates/pgdt-gzip-seek/Cargo.toml",
            "crates/gzip-inflate/src/",
            "crates/gzip-inflate/Cargo.toml",
            "scripts/generate_gzip_input.py",
            *declaration.GEN_PERF,
            # Where the shipped spacing is, which the example is told by flag.
            SPACING,
        ),
        warm_inputs=("control_gz",),
        setting=declaration.Setting(
            parts=(declaration.Part(SPACING),),
            shipped_by=("gzip-first-pass",),
            apparatus=GZSEEK_APPARATUS,
        ),
    ),
    # `pgdt-xz-seek`'s backend ratio, one build carrying both, over the hub.
    declaration.Figure(
        id="xzseek-backend",
        stand_in=stand_ins.xzseek,
        section="Which backend `pgdt-xz-seek` decodes through",
        stage="warm",
        depends=declaration.XZSEEK,
        warm_inputs=("xzseek_hub",),
        counts_instructions=True,
        # The manifest names the backends and the default, the lock file their
        # versions; the parallel scan reads `.xz` through the shipped one.
        setting=declaration.Setting(
            parts=(
                *(
                    declaration.Part("crates/pgdt-xz-seek/Cargo.toml", key)
                    for key in (
                        "features.default",
                        "features.liblzma",
                        "features.xz4rust",
                        "dependencies.liblzma",
                        "dependencies.xz4rust",
                    )
                ),
                declaration.Part("crates/pgdt-xz-seek/src/backend.rs"),
                declaration.Part("crates/pgdt-xz-seek/src/backend/"),
                *(declaration.Part("Cargo.lock", name) for name in ("liblzma", "liblzma-sys", "xz4rust")),
            ),
            shipped_by=("parallel-scan-throughput",),
            apparatus=(
                "crates/pgdt-xz-seek-harness/src/",
                "crates/pgdt-xz-seek-harness/Cargo.toml",
                "crates/pgdt-xz-seek-fixtures/src/",
                "crates/pgdt-xz-seek-fixtures/Cargo.toml",
                "scripts/generate_xzseek_bench.py",
                *declaration.COUNTER_INSTRUMENT,
            ),
        ),
    ),
    # `check::safe` against `check::fast` under `xz4rust`, a file a check and
    # the `none` control, each check's per-byte cost its count less the
    # control's, so the four files are one sweep.
    #
    # **No `setting`, here or on `xzseek-decoder-reuse`, though `fast` is the
    # check `pgdt` ships**: they are the only timing of the unsafe-free build
    # (`xz4rust`, `check::safe`), a configuration `pgdt-xz-seek` ships
    # (`docs/design/decisions.md`, "D268"), and `xzseek-backend` is gated on its
    # backend alone, so a gate takes them wherever the crate moves.
    declaration.Figure(
        id="xzseek-checks",
        stand_in=stand_ins.xzseek,
        section="What `pgdt-xz-seek`'s unsafe-free checks cost",
        stage="warm",
        depends=declaration.XZSEEK,
        warm_inputs=tuple(name for name, _ in inputs.XZSEEK_INPUTS),
        subtracts=tuple(
            runspec.Subtraction(
                "xzseek-checks",
                (inputs.XZSEEK_INPUTS[0][0], name),
                "each check's per-byte cost, its count less the `none` control's",
            )
            for name, _ in inputs.XZSEEK_INPUTS[1:]
        ),
        counts_instructions=True,
    ),
    # The shipped per-block `xz4rust` decoder against one reused across
    # blocks, two builds differing in one `cfg`, over the hub.
    declaration.Figure(
        id="xzseek-decoder-reuse",
        stand_in=stand_ins.xzseek,
        section="What a decoder reused across `.xz` blocks saves",
        stage="warm",
        depends=declaration.XZSEEK,
        warm_inputs=("xzseek_hub",),
        counts_instructions=True,
    ),
    # The parallel scan's throughput claim, and the first figure in the register
    # whose axis is the worker count of `pgdt` itself. `depends` is the union of
    # everything a parallel scan runs through — the scanner, the map, the read
    # path, the leader, the decoder, the CLI where `--jobs` is parsed, and the
    # provider its typed legs scan through, the run its `INSERT` legs read —
    # plus the generators behind its inputs. It is wide on purpose: this
    # figure is the one that would be quietly wrong if any of them changed.
    declaration.Figure(
        id="parallel-scan-throughput",
        stand_in=stand_ins.parallel_scan,
        prebuilt=declaration.Prebuilt(
            (f"{shapes.PARALLEL_SCAN_PREBUILT}-jobs-", shapes.PARALLEL_SCAN_UNSTATED),
            shapes.PREBUILT_BUILDER,
        ),
        section="What a second scan worker buys, and where the plain path stops",
        stage="warm-parallel+cold-nvme-parallel+cold-parallel+cold-hdd-parallel",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            "crates/pgdt-xz-seek/src/",
            "scripts/generate_xz_input.py",
            *declaration.GEN_PERF,
            # Its `INSERT` legs read a run, in pieces above one worker.
            *declaration.INSERT_RUN,
            "scripts/generate_insert_run_bench.py",
            # Its plain `parse` legs' laps are the probe's event, read
            # through the status output's filter (`crates/pgdt/src/`).
            "crates/pgdt-mapping/src/interior/width.rs",
            # Its unstated rows read the count a source recommends.
            "crates/pgdt-io/src/cores.rs",
            # Its provider legs read a data-level cache (`CACHED_QUERY`), and
            # prune by its statistics under their filter.
            *declaration.CACHE,
            *declaration.STATISTICS,
            "crates/pgdt-query/src/prune.rs",
            *declaration.DATAFUSION,
        ),
        warm_inputs=("control", "control_xz", "insert_run"),
        # Two plaintexts do not fit `warm_bound` beside the `.xz`, and no
        # cell is read across them; each cold leg is swept beside its input's
        # warm one (`staging.split_specs`).
        warm_groups=(("control", "control_xz"), ("insert_run",)),
        # The SATA SSD's cold legs read the input cache in place.
        cold_inputs=("control", "insert_run"),
        nvme_inputs=("control", "insert_run"),
        hdd_inputs=("control", "insert_run"),
        memory=shapes.PARALLEL_MEMORY,
    ),
    # The parallel scan's *memory* claim: one stated number bounds the read
    # path. `depends` is narrower than its sibling's — nothing here decodes a
    # field or renders a row, the shape being `parse` — but it carries the same
    # read path, leader and decoder, which is where a resident set is decided.
    declaration.Figure(
        id="parallel-peak-rss",
        section="What a parallel scan holds resident, at two block sizes",
        stage="warm-parallel",
        depends=(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            "crates/pgdt-xz-seek/src/",
            "scripts/generate_xz_input.py",
            *declaration.GEN_PERF,
            # The gate's twins are the `system` build, which these features
            # select (`GATE_LEG`).
            "crates/pgdt/Cargo.toml",
        ),
        # **The query path's sub-stream sizing does not reach this figure.** It
        # is in `stream::replay::partition::plan_partitions`, and every leg here is
        # `pgdt parse`, which reaches `worker_count` through
        # `pgdt_mapping`'s `scan_region` instead — so this figure is excused by
        # reachability where its sibling is not, though both declare the same
        # read path.
        warm_inputs=("control_xz", "control_xz128"),
        memory=shapes.PARALLEL_MEMORY,
    ),
    # The attribution's instrument.
    #
    # **It cannot be taken alone, and the `Shared` edge is what says so.** Its
    # `parse` reference row runs `peak-rss`'s `blocks500` and `blocks4000`
    # shapes — same binary, same command, same apparatus — and a reading is
    # keyed by figure *and* spec, so without the edge the two are separate
    # measurements of one run: the standalone readings and `peak-rss`'s
    # disagreed at 9.58/44.26 MiB against 9.73/43.78, two numbers for one
    # measurement a section apart. Standing in that share is also what confines
    # this figure to a stamped sweep (`sitting_problems`; `measurements.md`,
    # "A figure may be published outside the sweep").
    declaration.Figure(
        id="rss-attribution",
        #: The manual's per-*table* claim is declared here rather than on
        #: `peak-rss`, which cannot tell per-table from per-block on its own
        #: inputs: `blocks4000` gives every table exactly one `COPY` block, so
        #: the two coincide in it and only these legs separate them. The
        #: manual's sentence carries a second claim — that nothing accumulates
        #: per byte — which is `peak-rss`'s, so both figures declare that file.
        also_quoted_by=("docs/manual/dump-inspection.md",),
        section="What the per-block resident growth is made of",
        stage="warm",
        # `peak-rss`'s paths less `GEN_PERF`, whose inputs this figure does not
        # read, plus the two mechanisms only this figure's own legs reach: the preamble prepass, which is where the per-*table*
        # structure is paid, and the CLI's `query` path, which the four
        # no-match legs run. The CLI manifest is here for the reason the
        # `allocator` figure carries it — four of the nine legs run its builds,
        # and that file is where they are declared.
        depends=(
            *declaration.RSS_INSTRUMENT,
            *declaration.READ,
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.CACHE,
            *declaration.PREAMBLE,
            *declaration.QUERY_CLI,
            "crates/pgdt/Cargo.toml",
            *declaration.GEN_BLOCKS,
        ),
        #: Read off `_attribution_specs` rather than respelling the two
        #: `RunSpec`s: a leg is identified by its binary and shape, and a second
        #: spelling of one is what drifts.
        shares=(
            runspec.Shared(
                "peak-rss",
                "the `parse` reference row at both block counts",
                _attribution_specs()[0][1:],
            ),
        ),
        warm_inputs=_ATTRIBUTION_INPUTS,
        #: Every leg's slope, its `parse` row's over `peak-rss`'s reps where
        #: this sitting took that figure.
        subtracts=(
            runspec.Subtraction("rss-attribution", _ATTRIBUTION_INPUTS, "each leg's per-block slope"),
            runspec.Subtraction("peak-rss", _ATTRIBUTION_INPUTS, "the `parse` row's slope, borrowed"),
        ),
    ),
    # The budget rule's one number, the compressed path's account, and the third
    # resident-set instrument.
    #
    # **It stands in no edge.** Onto `peak-rss`: its serial-default row has
    # that figure's `control` argv but runs in this figure's container, so it
    # is this figure's own reading (`_RESERVE_BASELINE`). Onto
    # `rss-attribution`: that figure's every leg runs over
    # `blocks500`/`blocks4000`, the two block-count shapes whose axis it is,
    # where every leg here runs over `control`, `control_xz` or `control_xz128`,
    # so no two of their runs are the same run. *Rejected:* manufacturing an
    # edge by adding a block-count leg here — it would re-measure the plain path
    # on the compressed path's figure, to buy a borrow nothing reads.
    declaration.Figure(
        id="reserve",
        stand_in=stand_ins.reserve,
        # The manual's `--memory` guidance and its claim that a
        # flagless scan stays inside its allocation are read off this table
        # without naming it, so they are declared rather than computed.
        also_quoted_by=("docs/manual/dump-inspection.md",),
        section="What a scan holds above the budget it was given",
        # Two regimes: every axis here occupies every hardware thread and is
        # gated as `warm-parallel`, while the serial-default row is the shape
        # `peak-rss` takes and is gated as that figure gates it.
        stage="warm+warm-parallel",
        # What `parallel-peak-rss` declares, which is where a resident set
        # under a stated budget is decided, plus the cache — a per-block cost
        # accumulates in it and would read here as reserve.
        depends=(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.CACHE,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            "crates/pgdt-xz-seek/src/",
            "scripts/generate_xz_input.py",
            *declaration.GEN_PERF,
            # The gate's twins are the `system` build, which these features
            # select (`GATE_LEG`).
            "crates/pgdt/Cargo.toml",
        ),
        # Every family's inputs, deduplicated: the stated axis's two, the
        # flagless axis's two block sizes, and the baseline's — which is one of
        # the stated axis's already and is named anyway, since the day it is not,
        # a staging list built off `RESERVE_INPUTS` alone leaves that row's file
        # unstaged.
        warm_inputs=tuple(
            dict.fromkeys(
                (
                    *(name for name, _ in shapes.RESERVE_INPUTS),
                    *(name for name, _, _ in shapes.RESERVE_FLAGLESS_INPUTS),
                    _RESERVE_BASELINE.input,
                )
            )
        ),
        memory=shapes.PARALLEL_MEMORY,
        # The flagless axis, whose limit is what it is read across; the
        # mechanism, instrument, diagnostic and step legs each take one of its.
        leg_memory=tuple(token for token, _ in shapes.RESERVE_LIMITS),
    ),
    # The data level's two figures. The first stands in `peak-rss`'s closure,
    # its control metadata leg being that figure's run
    # (`STATISTICS_CONTROL_SHARE`); the second in no edge, so it publishes
    # outside a sweep from its own commit. The first runs in the
    # register's container, which holds what statistics gather: their
    # arithmetic's worst case — every one of a 3.00 GiB input's 3,072 groups
    # holding a full dictionary of 256-byte entries and two capped bounds on
    # each of the control's 16 columns — is about 800 MiB above the scan, and
    # the resident column reads the headroom left rather than assuming it. `depends` for the first is
    # what a data-level scan runs through — the census in the map, the count
    # beside it, the gathering — and what writes what it recorded; its
    # `metadata` leg is the scan-throughput shape and declares that figure's
    # paths.
    declaration.Figure(
        id="statistics-gathering",
        section="What the data level costs a parse",
        stage="warm",
        depends=(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            *declaration.QUERY_CLI,
            *declaration.GEN_SHAPES,
        ),
        warm_inputs=tuple(name for name, _ in _STATISTICS_ROWS),
        warm_groups=tuple((name,) for name, _ in _STATISTICS_ROWS),
        shares=(STATISTICS_CONTROL_SHARE,),
    ),
    # Everything the timed query reads through — the replay, the cache it
    # loads, the pruning plan, the filter, the typed decode and batch build of
    # the rows that pass — plus the gathering, which decides what the untimed
    # builder leaves for the query to prune with.
    declaration.Figure(
        id="statistics-pruning",
        stand_in=stand_ins.pruning,
        section="What row-group statistics buy a query",
        stage="warm",
        depends=(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            "crates/pgdt-query/src/prune.rs",
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.QUERY_CLI,
            *declaration.GEN_PRUNING,
        ),
        warm_inputs=("pruning",),
    ),
    # The spec's two figures for DataFusion's dynamic filters, each standing in
    # no sharing edge. Everything the timed query reads through — the provider
    # and the binary, the replay, the cache, the pruning plan, the filter, the
    # typed decode — plus the gathering, which decides what the untimed builder
    # leaves the scan to prune with.
    declaration.Figure(
        id="dynamic-filter-join",
        stand_in=stand_ins.dynamic_filter,
        section="What DataFusion's dynamic filters buy a query",
        table_label="A join's filter, over its probe table",
        stage="warm",
        depends=(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            "crates/pgdt-query/src/prune.rs",
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.DATAFUSION,
            # `pgdt sql` is `pgdt`'s: its dispatch and allocator are the binary's.
            *declaration.QUERY_CLI,
            *declaration.GEN_DYNFILTER,
        ),
        warm_inputs=("dynfilter",),
    ),
    declaration.Figure(
        id="dynamic-filter-topk",
        stand_in=stand_ins.dynamic_filter,
        section="What DataFusion's dynamic filters buy a query",
        table_label="A TopK's filter, over the table it sorts",
        stage="warm",
        depends=(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            "crates/pgdt-query/src/prune.rs",
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.DATAFUSION,
            # `pgdt sql` is `pgdt`'s: its dispatch and allocator are the binary's.
            *declaration.QUERY_CLI,
            *declaration.GEN_DYNFILTER,
        ),
        warm_inputs=("dynfilter",),
    ),
    # gzip's resident against its charge, at three worker counts over two
    # single members' first passes, one whose reaches fill the speculation
    # limit, a BGZF file's parcel path and a member's over its finished index. `depends` is
    # `parallel-peak-rss`'s read path with gzip's in place of xz's, plus the
    # map and the cache, where a per-block cost would read as remainder, and
    # `backfill-reread`'s strict check, which the indexed leg's reads are.
    declaration.Figure(
        id="gzip-resident",
        stand_in=stand_ins.gzip_resident,
        section="What a gzip scan holds against its charge",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *GZIP_READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            "crates/pgdt-mapping/src/open.rs",
            "scripts/generate_gzip_input.py",
            "scripts/generate_repeated_rows.py",
            *declaration.GEN_PERF,
            # The gate's twins are the `system` build, which these features
            # select (`GATE_LEG`).
            "crates/pgdt/Cargo.toml",
        ),
        warm_inputs=tuple(dict.fromkeys(leg for leg, _, _ in shapes.GZIP_RSS_LEGS)),
        memory=shapes.GZPASS_MEMORY,
    ),
    # A gzip first pass's wall clock against the worker count, over four
    # writers' single members, and at two reach lengths. `depends` is
    # `gzip-resident`'s read path less its resident instrument, plus the reach
    # leg's feature, declared in both manifests.
    declaration.Figure(
        id="gzip-first-pass",
        stand_in=stand_ins.gzip_first_pass,
        section="What a parallel gzip first pass buys",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *GZIP_READ,
            *declaration.CACHE,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            "scripts/generate_gzip_input.py",
            *declaration.GEN_PERF,
            "crates/pgdt/Cargo.toml",
            "crates/pgdt-io/Cargo.toml",
        ),
        warm_inputs=("control", *(leg for leg, _, _ in GZPASS_WRITERS)),
        warm_groups=tuple(("control", leg) for leg, _, _ in GZPASS_WRITERS),
        # The physical count read against the floor beside it, file by file.
        subtracts=tuple(
            runspec.Subtraction(
                "gzip-first-pass",
                ("control", leg),
                "the physical count's time over the plain `parse` read in its sweep",
            )
            for leg, _, _ in GZPASS_WRITERS
        ),
        memory=shapes.GZPASS_MEMORY,
    ),
    # What a pass holds while it holds a long line, or an `INSERT` run's long
    # unit, by value kind, length and count: the parse and its gathering, the
    # strict check, the provider's query and replay, which builds the column
    # it reads, and `pgdt query`'s ordering filter, each query's factor read
    # off its plan.
    declaration.Figure(
        id="long-line-resident",
        stand_in=stand_ins.long_line,
        section="What a held line holds resident",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.INTERIOR,
            *declaration.CACHE,
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            *declaration.DECODE,
            *declaration.NESTED,
            *declaration.DATAFUSION,
            # `pgdt sql` is `pgdt`'s: its dispatch and allocator are the binary's.
            *declaration.QUERY_CLI,
            "scripts/generate_long_lines.py",
        ),
        warm_inputs=inputs.LONG_LINE_INPUTS,
        # A kind's sweeps (`long_line_groups`), so the tmpfs holds one
        # kind's lengths at a time, and the bound's cluster beside the
        # secant's longer end alone.
        warm_groups=long_line_warm_groups(),
        # The secant, each other length's residual against its shorter end,
        # and the bound's against its longer end, measured beside it.
        subtracts=tuple(
            runspec.Subtraction(
                "long-line-resident",
                (inputs.long_line_input(kind, a), inputs.long_line_input(kind, b)),
                what,
            )
            for kind in long_lines.KINDS
            for a, b, what in (
                (*inputs.LONG_LINE_SECANT, "a pass's secant between two line lengths"),
                *(
                    (inputs.LONG_LINE_SECANT[0], length, "a pass's residual against its secant")
                    for length in long_line_groups(kind)[0]
                    if length not in inputs.LONG_LINE_SECANT
                ),
                *(
                    (inputs.LONG_LINE_SECANT[1], length, "a pass's residual at the bound, in its sweep")
                    for length in inputs.LONG_LINE_SERIAL_ONLY
                    if length in inputs.long_line_lengths(kind)
                ),
            )
        ),
        memory=shapes.LONG_LINE_MEMORY,
    ),
    # What each purge delay costs a scan in wall clock, the shipped binary
    # under each leg's environment: `release-profile`'s paths less the counter
    # it does not run under, the interior split its parallel rows add, and
    # where the allocator and its delay are decided — mimalloc's version is
    # the lock file's.
    declaration.Figure(
        id="purge-delay",
        stand_in=stand_ins.parallel_scan,
        section="What mimalloc's purge delay costs, and what it leaves resident",
        stage="warm+warm-parallel",
        table_label="Wall clock",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.READ,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            *declaration.GEN_PERF,
            *declaration.CACHE,
            *declaration.STATISTICS,
            "crates/pgdt-query/src/prune.rs",
            *declaration.DATAFUSION,
            *declaration.part_paths(PURGE_DELAY_SETTING),
        ),
        warm_inputs=("control",),
        # The parallel scan's rows run in that figure's container, the rest in
        # the register's.
        leg_memory=(shapes.PARALLEL_MEMORY,),
        setting=declaration.Setting(
            parts=PURGE_DELAY_SETTING,
            shipped_by=(
                *dict.fromkeys(source for _, _, source in _ALLOCATOR_SHAPES),
                "parallel-scan-throughput",
            ),
        ),
    ),
    # What each purge delay leaves resident over `long-line-resident`'s legs:
    # that figure's paths, and the allocator's as above.
    declaration.Figure(
        id="purge-delay-resident",
        stand_in=stand_ins.long_line,
        section="What mimalloc's purge delay costs, and what it leaves resident",
        stage="warm-parallel",
        table_label="Peak resident over `long-line-resident`'s legs",
        depends=declaration._declare(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.INTERIOR,
            *declaration.CACHE,
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            *declaration.DECODE,
            *declaration.NESTED,
            *declaration.DATAFUSION,
            *declaration.QUERY_CLI,
            "scripts/generate_long_lines.py",
            *declaration.part_paths(PURGE_DELAY_SETTING),
        ),
        warm_inputs=inputs.LONG_LINE_INPUTS,
        warm_groups=purge_delay_resident_groups(),
        memory=shapes.LONG_LINE_MEMORY,
        setting=declaration.Setting(parts=PURGE_DELAY_SETTING, shipped_by=("long-line-resident",)),
    ),
    # A strict parse's check over a default parse's cache, a back-fill's
    # re-read where the split declines it: what the timed parse reads — the
    # scanner, the run, the map, the read path, the kept thread and its
    # ledger, the split and its probe, the cache and the strict check's
    # statistics — and the generators behind its two inputs.
    declaration.Figure(
        id="backfill-reread",
        stand_in=stand_ins.backfill,
        section="What a strict parse's check of an unchecked cache costs",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            *declaration.INTERIOR,
            *declaration.QUERY_CLI,
            "crates/pgdt-mapping/src/open.rs",
            "crates/pgdt-mapping/src/interior/width.rs",
            "crates/pgdt-io/src/cores.rs",
            *declaration.GEN_PERF,
            "scripts/generate_insert_run_bench.py",
        ),
        warm_inputs=("control", "insert_run"),
        # No cell is read across the two.
        warm_groups=(("control",), ("insert_run",)),
        memory=shapes.PARALLEL_MEMORY,
    ),
    # A mapping pass over a run whose held units are joined a line at a time:
    # what the timed parse reads — the scanner, the run, the map, the read
    # path, the kept thread and the ledger each line's draw awaits on, the
    # pieces and the probe its unstated leg reads the run in — and the
    # generator behind its input. Its legs are `parallel-scan-throughput`'s
    # rows, so they report as that figure's stand-ins do.
    declaration.Figure(
        id="held-unit-join",
        stand_in=stand_ins.parallel_scan,
        section="What a held unit's join costs a mapping pass",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.INSERT_RUN,
            *declaration.MAP,
            *declaration.READ,
            *declaration.INTERIOR,
            *declaration.QUERY_CLI,
            "crates/pgdt-mapping/src/interior/width.rs",
            "crates/pgdt-io/src/cores.rs",
            "scripts/generate_insert_run_bench.py",
        ),
        warm_inputs=(inputs.INSERT_RUN_INPUTS[1],),
        memory=shapes.PARALLEL_MEMORY,
    ),
    # A zstd or lz4 first pass decoding on its reader's own thread
    # (`docs/design/decisions.md`, "D295"), at four devices, beside the plain
    # floor. `depends` is `gzip-first-pass`'s read path with zstd's and lz4's
    # in gzip's place.
    declaration.Figure(
        id="frame-first-pass",
        stand_in=stand_ins.frame_first_pass,
        section="What a zstd or lz4 first pass costs, by device",
        stage="warm-parallel+cold-nvme-parallel+cold-parallel+cold-hdd-parallel",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *FIRST_PASS_SHELL,
            *FRAME_READ,
            *declaration.CACHE,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            "scripts/generate_frame_input.py",
            *declaration.GEN_PERF,
        ),
        warm_inputs=("control", *(name for name, _ in inputs.FRAME_INPUTS)),
        # The SATA SSD's cold legs read the input cache in place.
        cold_inputs=tuple(name for name, _ in inputs.FRAME_INPUTS),
        nvme_inputs=tuple(name for name, _ in inputs.FRAME_INPUTS),
        hdd_inputs=tuple(name for name, _ in inputs.FRAME_INPUTS),
        memory=shapes.GZPASS_MEMORY,
    ),
    # zstd's and lz4's resident against its charge: each file's first pass at
    # one worker, and its parcel path, a strict parse over its builder's cache,
    # at each count its file is read at, the zstd one's at a share that binds
    # too. `depends` is `gzip-resident`'s with
    # zstd's and lz4's read path in gzip's place, plus `backfill-reread`'s
    # strict check, which the parcel cells' reads are.
    declaration.Figure(
        id="zstd-resident",
        stand_in=stand_ins.zstd_resident,
        section="What a zstd or lz4 scan holds against its charge",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *FIRST_PASS_SHELL,
            *FRAME_READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            "crates/pgdt-mapping/src/open.rs",
            # The cold query's count, on the introspection build.
            "crates/pgdt-core/src/instrument/behind.rs",
            "scripts/generate_frame_input.py",
            *declaration.GEN_PERF,
            # The gate's twins are the `system` build, which these features
            # select (`GATE_LEG`).
            "crates/pgdt/Cargo.toml",
        ),
        warm_inputs=(*(name for name, _ in shapes.ZRSS_FILES), "control_zst_long_tail"),
        # Each file alone on tmpfs: the `long` frame is most of the budget.
        warm_groups=(*((name,) for name, _ in shapes.ZRSS_FILES), ("control_zst_long_tail",)),
        memory=shapes.GZPASS_MEMORY,
    ),
    # A finished cache's size over a dump in each codec whose cache holds
    # windows, the bytes a parse writes to make it, and over the zstd one the
    # same within more than one checkpoint budget, and a repeat query over each. `depends` is the parse that makes the cache and the query
    # reading it: each codec's read path, the save's throttle in `SCAN`, the
    # cache's and the model's persisted shapes whole, every one of which is
    # bytes in the file, and the pruned query's decode.
    declaration.Figure(
        id="cache-written",
        stand_in=stand_ins.cache_written,
        section="What a cache holds, and what a parse writes to make it",
        stage="warm",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *GZIP_READ,
            *FRAME_READ,
            "crates/pgdt-dump/src/cache.rs",
            "crates/pgdt-dump/src/cache/",
            "crates/pgdt-model/src/persisted/",
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            "crates/pgdt-query/src/prune.rs",
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.QUERY_CLI,
            "scripts/generate_split_tables.py",
            "scripts/generate_gzip_input.py",
            "scripts/generate_frame_input.py",
            *declaration.GEN_PERF,
        ),
        warm_inputs=tuple(name for name, _ in inputs.SPLIT_INPUTS),
    ),
    # A custom archive read beside the plain compressed dump of its rows, and
    # one query over many of its entries. `depends` is a first parse's and a
    # cached typed query's over gzip and zstd, and the archive's own reading.
    declaration.Figure(
        id="archive-entries",
        stand_in=stand_ins.archive_entries,
        prebuilt=declaration.Prebuilt(
            (shapes.ARCHIVE_QUERY, shapes.ENTRIES_RSS), shapes.PREBUILT_BUILDER
        ),
        section="What a custom archive costs beside its plain dump",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.RSS_INSTRUMENT,
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *GZIP_READ,
            *FRAME_READ,
            *ARCHIVE_READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            "crates/pgdt-query/src/prune.rs",
            *declaration.NESTED,
            *declaration.DECODE,
            *declaration.QUERY_CLI,
            *declaration.INTERIOR,
            *declaration.DATAFUSION,
            "scripts/generate_archive_input.py",
            "scripts/generate_split_tables.py",
            "scripts/generate_gzip_input.py",
            "scripts/generate_frame_input.py",
            *declaration.GEN_PERF,
        ),
        warm_inputs=(*(name for _, *files in inputs.ARCHIVE_TWINS for name in files), inputs.ARCHIVE_SPLIT),
        subtracts=tuple(
            runspec.Subtraction("archive-entries", (archive, twin), "each archive over its plain twin")
            for _, archive, twin in inputs.ARCHIVE_TWINS
        ),
        memory=shapes.PARALLEL_MEMORY,
    ),
    # A default first parse by worker count, over each compressed stream and
    # each archive of `control`'s rows. `depends` is a parse's gathering
    # statistics, over every codec's read path and the archive's own.
    declaration.Figure(
        id="first-parse-readers",
        stand_in=stand_ins.first_parse_readers,
        section="What a first parse's readers buy over a compressed stream",
        stage="warm-parallel",
        depends=declaration._declare(
            *declaration.SCAN,
            *declaration.MAP,
            *declaration.READ,
            *GZIP_READ,
            *FRAME_READ,
            *ARCHIVE_READ,
            *declaration.CACHE,
            *declaration.STATISTICS,
            *declaration.UNREPRESENTABLE,
            *declaration.INTERIOR,
            "scripts/generate_archive_input.py",
            "scripts/generate_gzip_input.py",
            "scripts/generate_frame_input.py",
            *declaration.GEN_PERF,
        ),
        warm_inputs=("control_gz", "control_fc_gz", "control_zst", "control_fc_zst", "control_lz4", "control"),
        # The compressed files together, an archive read beside its twin; the
        # plain dump alone, no pair being read across the two.
        warm_groups=(
            ("control_gz", "control_fc_gz", "control_zst", "control_fc_zst", "control_lz4"),
            ("control",),
        ),
        subtracts=tuple(
            runspec.Subtraction("first-parse-readers", (archive, twin), "each archive over its plain twin")
            for _, archive, twin in inputs.ARCHIVE_TWINS
        ),
        memory=shapes.GZPASS_MEMORY,
    ),
]

FIGURES_BY_ID = {f.id: f for f in FIGURES}

#: Instruments that are **built but whose figure has not been taken**.
#:
#: A sweep does not run these and the doc carries no table *of this harness's*
#: for them, which is why they sit outside `ALL_FIGURES`: the marker
#: reconciliation would otherwise demand a section with no numbers under it.
#: `--figure <id>` still selects one, which is how the reading gets taken — and
#: taking it moves the entry into `FIGURES`, where the doc-side checks start
#: applying.
#:
#: The distinction is worth a list rather than a comment because *built* and
#: *taken* fail differently. An instrument nobody built is work; an instrument
#: built and never run is a claim nobody checked, and it is invisible unless
#: something names it.
#:
#: **Empty is its resting state, not a disused mechanism.** A figure published
#: outside a stamped sweep declares inside its own
#: marker the commit it was taken at, and a sitting run from a working tree
#: carrying its own uncommitted apparatus has no such commit to name — so an
#: instrument built ahead of that commit waits here rather than in `FIGURES`.
#: *Rejected:* `composite-isolated`, which isolated one column by declaring it
#: two ways over byte-identical rows — `projection-widths` makes the same
#: isolation a subtraction between two adjacent rows of one table over one
#: file.
UNTAKEN: list[declaration.Figure] = []

#: A figure that no sweep produces, because it is computed *across* two of
#: them. It still gets a section, a marker and both declared edges — it is one
#: table like any other, and the register is what `--check` reconciles against
#: the doc.
DERIVED: list[declaration.Figure] = [
    declaration.Figure(
        id="session-drift",
        section="What a session's own drift costs, measured rather than asserted",
        stage="derived",
        # Nothing in the library invalidates this one: it measures the
        # apparatus, not the code. What can move it is the harness's own timing
        # path.
        depends=("scripts/measure.py", "scripts/measurement/"),
    )
]

ALL_FIGURES = FIGURES + DERIVED

ALL_BY_ID = {f.id: f for f in ALL_FIGURES}

#: Everything `--figure` may name: the sweep's figures plus the untaken
#: instruments. Not `ALL_FIGURES`, which is the set the *doc* must carry.
SELECTABLE = FIGURES + UNTAKEN

SELECTABLE_BY_ID = {f.id: f for f in SELECTABLE}

#: Every figure the register knows, whether or not a sweep takes it.
EVERY_FIGURE = FIGURES + UNTAKEN + DERIVED

EVERY_BY_ID = {f.id: f for f in EVERY_FIGURE}
