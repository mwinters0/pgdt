"""What a figure declares (`Figure`), what a dry run of its legs reports (`StandIn`), the cache its
legs read built ahead of them (`Prebuilt`), the setting its legs choose (`Setting`, `Part`), and the
library paths its `depends` names."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Callable, Mapping, Sequence
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from measurement.runspec import RunSpec, Shared, Subtraction


@dataclass(frozen=True)
class StandIn:
    """What one dry-run leg reports in place of a run (`Figure.stand_in`)."""

    #: The key-value lines the leg's own streams would carry, which the
    #: session keeps as `Session.reported`.
    reported: Mapping[str, str]
    #: The keys an instrument leg's report carries beyond the session's
    #: generic stand-in report; read only where the spec declares the
    #: instrument.
    instrument: Mapping[str, str] = field(default_factory=dict)
    #: The laps a probed leg's run would say (`parsing.parse_windows`),
    #: kept as `Session.windows` where the leg runs under `parsing.PROBE_ENV`.
    windows: Sequence[Mapping[str, object]] = ()
    #: What a probed leg's pass would say it chose
    #: (`parsing.parse_probe_status`), kept as `Session.statuses` beside its
    #: laps.
    status: Mapping[str, int] = field(default_factory=dict)


@dataclass(frozen=True)
class Prebuilt:
    """A cache some of a figure's legs read, built by `Session.prebuild` in a
    container of its own, untimed, once a sitting for each input and regime
    those legs read, and mounted read-only beside the dump in their timed
    containers (`Figure.prebuilt`)."""

    #: The command-shape prefixes of the legs that read it, as
    #: `str.startswith` takes them.
    reads: tuple[str, ...]
    #: The builder's whole script, writing the cache to `{cache}`, which the
    #: session fills with a path in the directory it mounts writable.
    builder: str


@dataclass(frozen=True)
class Part:
    """One place a setting lives (`Setting.parts`): a whole file or directory, or the part of one
    file holding it where the file holds more, named by `name` as the file's kind names a part —
    a `const` item in a `.rs`, a dotted table or key in a TOML manifest, a package in
    `Cargo.lock`. A named part moves where its value differs between a range's base and the
    tree (`setting_parts.moved`); a whole one wherever the range changes a file under it."""

    #: Repo-relative, matched by prefix as `depends` is where `name` is empty, and exactly
    #: otherwise.
    path: str
    #: The part of `path`, or empty for all of it.
    name: str = ""


def part_paths(parts: Sequence[Part]) -> tuple[str, ...]:
    """The files and directories `parts` lie in, each once, as `depends` declares them."""
    return tuple(dict.fromkeys(p.path for p in parts))


@dataclass(frozen=True)
class Setting:
    """What a figure choosing a setting declares (`Figure.setting`): one whose legs vary
    something the shipped build fixes — an allocator, a profile, a delay, a size, an engine —
    so that a gate takes it only where a change moves that setting (`measurements.md`, "The
    apparatus", "A gate holds every cell to the change"; `stale.gated`). **A setting names
    values, not files**: where a file holds more than the setting, a part names what in it does.

    **A named part is the whole of its value**, which `test_register.SettingFigures` holds: a
    dependency entry inheriting from the workspace (`workspace = true`) beside the root
    manifest's `workspace.dependencies.<n>`, a requirement short of an exact `=` pin beside the
    lock file's package, a dependency beside every package the lock file resolves beneath it
    that can be an engine, since no manifest names one pulled in transitively, and a `const`
    whose initializer is literals and operators, under no attribute but its doc, since
    `setting_parts.value` reads neither another item nor a `cfg`. *Rejected:* `value` resolving
    `workspace = true` itself, which a range changing the root's entry alone would never ask.

    **Every path the figure declares is one of four things**, which
    `test_register.SettingFigures` holds: wholly the setting's, the apparatus's, one a figure in
    `shipped_by` declares too — so a change moving the shipped binary under such a figure
    reaches a figure the gate does take — or a manifest or the lock file, whose rest declares
    the build's dependencies, which reach the gate through the workload figures declaring them
    or not at all (`upgrade-deps`'s step 6). *Rejected:* the manifests and lock file declared
    on every workload figure timing the binary, the question that step answers; and the rest
    taking the setting figure, whose legs time its setting over its shapes, not the change.
    A figure whose legs time a configuration nothing else times is a workload figure for it and
    declares none (`register`, `xzseek-checks`)."""

    #: Where the setting and its shipped value live, each inside a path the figure declares.
    parts: tuple[Part, ...]
    #: The workload figures timing the shipped leg — the shipped value, over this figure's
    #: shapes — none of them choosing a setting.
    shipped_by: tuple[str, ...]
    #: The declared paths the shipped binary does not build: an instrument, its harness, an
    #: input only this figure's instrument reads.
    apparatus: tuple[str, ...] = ()


@dataclass
class Figure:
    id: str
    #: A human label for the measurements.md section this table belongs under.
    #: **Not an address**: the doc addresses a figure by its `<!-- figure: id -->`
    #: marker, so a heading may quote a number and may be rewritten when the
    #: number moves without losing its table. The label is what a sitting
    #: renders as that heading, so `--check` holds it to begin with the heading
    #: its marker sits under (`section_label_problems`): a heading rewritten
    #: takes its label with it. Not read from the heading instead: `--list`,
    #: the sweep log and a sitting's grouping print it without the doc.
    section: str
    #: The regimes this figure is taken in, `+`-separated — every token a key
    #: of `REGIMES`, or one of `NON_REGIME_STAGES` for a figure that reads no
    #: staged input. `--stage` selects on it, and `registered_regimes` is what
    #: the harness's regime vocabulary is reconciled against, so a token here
    #: that nothing declares is an error rather than a silent extra regime.
    stage: str
    #: Repo-relative paths whose change invalidates this figure. `--stale`
    #: intersects these with a diff. A figure that cannot say what invalidates
    #: it is one nobody has thought about.
    depends: tuple[str, ...]
    #: Caption for this figure's table, when its section holds more than one.
    #: The cold and warm throughput tables share a section on purpose: the
    #: `INSERT` path's per-byte CPU is then a division within one place rather
    #: than across two regimes, which is the defect that allocated the warm
    #: table in the first place.
    table_label: str = ""
    cold_inputs: tuple[str, ...] = ()
    warm_inputs: tuple[str, ...] = ()
    #: A figure whose warm set outgrows `warm_bound`, split: each group is
    #: staged and swept on its own, in this order, so `Session.sweep` runs a
    #: spec only beside the specs over its own group. Inputs share a group
    #: wherever a declared `Subtraction` pairs them, and an input two groups'
    #: subtractions both need is measured in each (`RunSpec.sweep`). Empty is
    #: one sweep over `warm_inputs`.
    warm_groups: tuple[tuple[str, ...], ...] = ()
    #: Inputs this figure reads cold off the NVMe. A third list rather than a
    #: flag on `cold_inputs`, because the two name different *devices* and a
    #: figure is free to want both -- which is what the throughput section
    #: does, one table per regime over the same three files.
    nvme_inputs: tuple[str, ...] = ()
    #: Inputs this figure reads cold off the HDD, a fourth device, for the
    #: same reason.
    hdd_inputs: tuple[str, ...] = ()
    #: Readings this figure takes from another rather than measuring them.
    #: The borrow graph, declared: `requires` and `sharing_closure` are both
    #: read off it, and `share_readings` writes the table's provenance
    #: paragraph from it.
    shares: tuple[Shared, ...] = ()
    #: The cross-input readings this figure reads, its own reps' or another
    #: figure's.
    subtracts: tuple[Subtraction, ...] = ()
    #: The container memory limit this figure's runs are given, where the
    #: register's (`config.REGISTER_MEMORY`) is not what it needs. It is an
    #: **apparatus** departure, so a figure that sets it says so in its own
    #: table: the register's one line names its container
    #: (`measurements.md`, "The apparatus"), and a figure stating a budget the
    #: size of that container cannot be one of them. Held under
    #: `contained.MAX_FRACTION` of the machine (`memory_preflight`).
    memory: str | None = None
    #: Every container limit a leg of this figure states for itself
    #: (`RunSpec.memory`). **Declared because a leg is built only as its
    #: figure runs**, too late for a preflight: `memory_preflight` holds each
    #: under the same ceiling before the first reading, and `Session.time_run`
    #: refuses a leg stating one not declared here, which a dry run of every
    #: figure (`test_stand_ins`) reaches.
    leg_memory: tuple[str, ...] = ()
    #: Consumers that repeat this figure's numbers **without naming it** — the
    #: residue the scan cannot find. `depends` is the edge into a figure; the
    #: edge out is `consumers()`, computed from who spells the figure's id, and
    #: declaring it beside each figure is what left every tuple pointing at a
    #: document a retarget had already replaced. What stays here is a document
    #: stating the claim and no figure id, so nothing in its text can be
    #: matched against one: the manual and the README, whose reader will never
    #: see an id, and a design doc that leaves it out.
    also_quoted_by: tuple[str, ...] = ()
    #: Whether every `pgdt` leg of this figure runs under the instruction
    #: counter (`COUNT_INSTRUCTIONS`), its count kept beside the wall clock
    #: (`Session.instructions`). A figure declaring it declares
    #: `COUNTER_INSTRUMENT` too, and its containers carry
    #: `COUNT_INSTRUCTIONS_CAPS`; `emit` refuses it before the first reading
    #: where the counter does not count (`counter_preflight`).
    counts_instructions: bool = False
    #: What a dry run of a leg reports in place of the run's own report, given
    #: the spec and the rep's pseudo-random bytes (`figures.stand_ins`): a
    #: renderer refusing a leg whose report it cannot read, a dry run must
    #: reach every division it performs, as `test_stand_ins` holds every
    #: selectable figure's to. `None` reports nothing.
    stand_in: Callable[[RunSpec, bytes], StandIn] | None = None
    #: The cache this figure's legs read built ahead of the sweep, its
    #: build being no part of what a leg times.
    prebuilt: Prebuilt | None = None
    #: The setting this figure's legs choose, where they vary one the shipped build fixes;
    #: `None` for a workload figure, which a gate takes wherever a change moves a path it
    #: declares.
    setting: Setting | None = None

    @property
    def requires(self) -> tuple[str, ...]:
        """The figures whose readings this one uses, pulled in automatically.

        Derived from `shares` rather than declared beside it: two lists of the
        same fact drift, and the one that drifts is the one no run function
        reads."""
        return tuple(dict.fromkeys(s.source for s in self.shares))

    @property
    def staging_groups(self) -> tuple[tuple[str, ...], ...]:
        """The warm sets this figure stages one at a time: its `warm_groups`,
        or its whole warm set as one, or none."""
        if self.warm_groups:
            return self.warm_groups
        return (self.warm_inputs,) if self.warm_inputs else ()

    @property
    def sweeps(self) -> tuple[tuple[str, ...], ...]:
        """The input sets this figure measures together: its `warm_groups`, or
        every input it reads as one sweep."""
        if self.warm_groups:
            return self.warm_groups
        return (self.read_inputs,)

    @property
    def read_inputs(self) -> tuple[str, ...]:
        """Every input this figure reads, off any device, each once."""
        return tuple(
            dict.fromkeys((*self.warm_inputs, *self.cold_inputs, *self.nvme_inputs, *self.hdd_inputs))
        )

#: The paths behind each mechanism a figure can depend on. Declared narrowly
#: on purpose: a blanket `crates/` would mark every figure stale on
#: every commit, which is a `--stale` nobody reads. The cost of narrowness is
#: that a file missing from the mechanism running it moves a figure unannounced —
#: which is why the doc carries a session stamp as well, so "are these figures
#: from before or after my change" has a second answer. A file in no mechanism at
#: all is refused: it is in one, or in `UNTIMED` with its reason.
#: The streams: the mapping pass and the back-fill, `pgdt-mapping`'s, a cold
#: query's table settled over it and planned, and the replay, a module of one
#: file a concern, each named, since a declared path is matched by prefix and
#: `stream.rs` is not a prefix of `stream/`; their tests are not declared.
#: Beside them, the recorder a mapping pass feeds each row, and the summary a
#: replay's partitions take their order from.
STREAM = (
    *(
        f"crates/pgdt-mapping/src/{name}.rs"
        for name in (
            "backfill",
            "backfill/places",
            "backfill/run",
            "backfill/unread",
            "context",
            "forward",
            "forward/save",
            "whole_file",
        )
    ),
    "crates/pgdt-model/src/recorder.rs",
    "crates/pgdt-query/src/dump.rs",
    "crates/pgdt-query/src/dump/descendants.rs",
    "crates/pgdt-query/src/dump/hypertables.rs",
    "crates/pgdt-query/src/dump/settle.rs",
    "crates/pgdt-query/src/summary.rs",
    "crates/pgdt-query/src/stream.rs",
    *(
        f"crates/pgdt-query/src/stream/{name}.rs"
        for name in (
            "merge",
            "note",
            "partitions",
            "replay",
            "replay/dynamic",
            "replay/partition",
            "replay/plan",
            "replay/segment",
            "resume",
            "table",
        )
    ),
)

#: The interior split: a block's interior scanned in pieces and folded, and
#: the scheduler handing them out.
INTERIOR = (
    "crates/pgdt-mapping/src/interior.rs",
    "crates/pgdt-mapping/src/interior/run.rs",
    "crates/pgdt-dump/src/scan/piece.rs",
    "crates/pgdt-dump/src/scan/chunked/piece.rs",
)

SCAN = (
    "crates/pgdt-dump/src/scan.rs",
    "crates/pgdt-dump/src/scan/chunked.rs",
    "crates/pgdt-dump/src/scan/chunked/line.rs",
    "crates/pgdt-dump/src/scan/chunked/options.rs",
    "crates/pgdt-dump/src/scan/chunked/streamed.rs",
    "crates/pgdt-dump/src/scan/measure.rs",
    "crates/pgdt-core/src/copy.rs",
    "crates/pgdt-core/src/identifier.rs",
    "crates/pgdt-dump/src/lex.rs",
    "crates/pgdt-dump/src/insert/statement.rs",
    *STREAM,
)

#: Every figure that times a `pgdt` run over a file reads its bytes through
#: this one crate, whatever else the figure is about, so it is its own
#: mechanism rather than part of `SCAN`: `nested-end-to-end` and
#: `cross-file-floor` declare no scanner path but `MAP`'s and are still moved by it.
#: The read path was undeclared until the buffer pool landed, which made a
#: change to the largest single term in a warm `parse`'s user time read green
#: against every table it moved. The thread a reader keeps, which every reader
#: reads and scans a chunk on, and the ledger its draw between them awaits
#: (`kept`, `ledger`) are here too: a gate takes its figures off these paths one
#: by one. Their tests are not declared.
READ = tuple(
    f"crates/pgdt-io/src/{name}.rs"
    for name in (
        "arrangement",
        "kept",
        "kept/reader",
        "ledger",
        "ledger/floor",
        "ledger/park",
        "lib",
        "memory",
        "parallelism",
        "parallelism/worker_memory",
        "partition",
        "source",
        "source/hold",
        "source/holdings",
        "source/holdings/division",
        "source/holdings/dump",
        "source/holdings/dump/streams",
        "source/holdings/owned",
        "source/identity",
        "source/local",
        "source/local/file",
        "source/origin",
        "source/pool",
        "source/positioned",
        "source/remote",
        "source/runs",
        "source/compressed",
        "source/compressed/charge",
        "source/compressed/parcels",
        "source/compressed/parcels/standing",
        "source/compressed/parcels/stream",
        "source/compressed/fetched",
        "source/compressed/file",
        "source/compressed/index",
        "source/compressed/xz",
        "source/compressed/xz/table",
    )
)

#: An `INSERT` run's read, past the statement end `SCAN` holds: the run's
#: state in the scanner, and the tuple reader and transcoder writing each
#: tuple's row, which a figure over a run reads and a `COPY` input never
#: reaches (`KD9`); and the classes each column's bare numbers and bit strings
#: are assigned by. Their tests are not declared.
INSERT_RUN = (
    "crates/pgdt-core/src/bare_number.rs",
    "crates/pgdt-core/src/bit_string.rs",
    "crates/pgdt-codec/src/bare_number.rs",
    "crates/pgdt-codec/src/bit_string.rs",
    "crates/pgdt-dump/src/scan/run.rs",
    *(
        f"crates/pgdt-dump/src/{name}.rs"
        for name in ("insert", "insert/columns", "insert/number", "insert/read", "insert/transcode")
    ),
)

#: The map: its builder, the header and the position each block is held by, the
#: spans, the file's findings, and TimescaleDB's catalog, which every finished
#: map is asked for.
MAP = (
    "crates/pgdt-core/src/header.rs",
    "crates/pgdt-core/src/position.rs",
    "crates/pgdt-dump/src/map.rs",
    "crates/pgdt-dump/src/map/line.rs",
    "crates/pgdt-dump/src/insert/statement.rs",
    "crates/pgdt-dump/src/map/tiling.rs",
    "crates/pgdt-dump/src/map/toc.rs",
    "crates/pgdt-model/src/diagnostic.rs",
    "crates/pgdt-model/src/span.rs",
    "crates/pgdt-model/src/persisted/span.rs",
    "crates/pgdt-model/src/timescaledb.rs",
    *(
        f"crates/pgdt-model/src/timescaledb/{name}.rs"
        for name in ("catalog", "findings", "recipe", "recorded", "version")
    ),
)

#: The map's own per-block cost is two modules, not one: `map::Builder` hands
#: over the spans a block's close completes and `forward::splice` appends them
#: to the index. A figure that prices the map declares both, or a change to the
#: second reads green against a table it just moved.
MAP_BUILD = (*MAP, *STREAM)

#: Where a filter term is resolved and evaluated, and the ordering keys it
#: compares by: the key's dispatch, and each family's key type beside its
#: reader (which `DECODE` declares too). Its own mechanism because
#: until `predicate-terms` no registered figure passed a filter at all, so
#: nothing in the register was moved by this file and nothing declared it --
#: which is the same shape of blindness the read path had before `READ`.
PREDICATE = (
    "crates/pgdt-query/src/predicate.rs",
    *(
        f"crates/pgdt-query/src/predicate/{name}.rs"
        for name in ("eval", "notes", "resolve", "truths")
    ),
    "crates/pgdt-codec/src/key.rs",
    *(
        f"crates/pgdt-codec/src/key/{name}.rs"
        for name in ("emitted", "equality", "factor", "form", "order", "relate", "runs")
    ),
    "crates/pgdt-codec/src/value.rs",
    "crates/pgdt-codec/src/value/datetime.rs",
    "crates/pgdt-codec/src/value/datetime/grammar.rs",
    "crates/pgdt-codec/src/value/factor.rs",
    "crates/pgdt-codec/src/value/int.rs",
    "crates/pgdt-codec/src/value/json.rs",
    "crates/pgdt-codec/src/value/json/order.rs",
    "crates/pgdt-codec/src/value/json/walk.rs",
    "crates/pgdt-codec/src/value/nested/key.rs",
    "crates/pgdt-codec/src/value/nested/key/field.rs",
    "crates/pgdt-codec/src/value/nested/key/multirange.rs",
    "crates/pgdt-codec/src/value/network.rs",
    "crates/pgdt-codec/src/value/numeric.rs",
)

#: Per-type scalar decode and render-back. Its own mechanism rather than part
#: of `NESTED`, because the figures it moves are not the ones `NESTED` moves:
#: every figure that runs a *typed* query pays it on every scalar column,
#: including `projection-widths`, whose narrow rows have no nested column in
#: them at all. Undeclared until the scalar decoders lost their per-field
#: allocations, which is the third instance of the blindness `READ` and
#: `PREDICATE` record: a file nothing declared because no slice had yet
#: touched it.
DECODE = (
    "crates/pgdt-codec/src/decode.rs",
    "crates/pgdt-codec/src/value.rs",
    "crates/pgdt-codec/src/value/bit.rs",
    "crates/pgdt-codec/src/value/bool.rs",
    "crates/pgdt-codec/src/value/bytea.rs",
    "crates/pgdt-codec/src/value/datetime.rs",
    "crates/pgdt-codec/src/value/datetime/grammar.rs",
    "crates/pgdt-codec/src/value/digits.rs",
    "crates/pgdt-codec/src/value/float.rs",
    "crates/pgdt-codec/src/value/geometric.rs",
    "crates/pgdt-codec/src/value/geometric/walk.rs",
    "crates/pgdt-codec/src/value/int.rs",
    "crates/pgdt-codec/src/value/json.rs",
    "crates/pgdt-codec/src/value/json/walk.rs",
    "crates/pgdt-codec/src/value/libc.rs",
    "crates/pgdt-codec/src/value/network.rs",
    "crates/pgdt-codec/src/value/numeric.rs",
    "crates/pgdt-codec/src/value/text.rs",
    "crates/pgdt-codec/src/value/uuid.rs",
)

CACHE = (
    "crates/pgdt-dump/src/cache.rs",
    "crates/pgdt-dump/src/cache/",
)

#: The type register, the comparison register its built-in table answers
#: beside it, the declared type's catalog walk both read, and the input
#: grammar the comparison register's unordered positions carry, with what a
#: field is fed to it as.
PGTYPE = (
    "crates/pgdt-codec/src/pgtype.rs",
    "crates/pgdt-codec/src/declared.rs",
    "crates/pgdt-codec/src/compare.rs",
    "crates/pgdt-codec/src/compare/walk.rs",
    "crates/pgdt-codec/src/grammar.rs",
    "crates/pgdt-codec/src/grammar/check.rs",
    "crates/pgdt-codec/src/grammar/input.rs",
    "crates/pgdt-codec/src/grammar/walk.rs",
    "crates/pgdt-codec/src/value/source.rs",
)

#: The unrepresentable count, which every data-level mapping pass takes beside
#: the census (`docs/design/decisions.md`, "D96"), and the fold of a row into
#: both, in `block.rs`, beside the count's persisted shape.
UNREPRESENTABLE = (
    "crates/pgdt-codec/src/unrepresentable.rs",
    "crates/pgdt-model/src/block.rs",
    "crates/pgdt-model/src/persisted/block.rs",
)

#: The nested literal codec, and the batch it is built into and read back
#: from: what a query asks for, the batcher, its column builders and retained
#: chunks, and the render back to text; their tests are not declared.
NESTED = (
    "crates/pgdt-codec/src/value/nested.rs",
    *(
        f"crates/pgdt-codec/src/value/nested/{name}.rs"
        for name in (
            "output",
            "output/walk",
            "input",
            "input/array",
            "input/int2vector",
            "input/quoted",
            "input/range",
            "input/record",
        )
    ),
    *(
        f"crates/pgdt-query/src/{name}.rs"
        for name in (
            "batch",
            "batch/builder",
            "batch/builder/factor",
            "batch/bytea",
            "batch/chunks",
            "options",
            "render",
        )
    ),
)

PREAMBLE = (
    "crates/pgdt-dump/src/preamble.rs",
    "crates/pgdt-dump/src/ddl.rs",
    "crates/pgdt-dump/src/ddl/column.rs",
    "crates/pgdt-dump/src/ddl/database.rs",
    "crates/pgdt-dump/src/ddl/metadata.rs",
    "crates/pgdt-dump/src/ddl/refs.rs",
    "crates/pgdt-dump/src/ddl/syntax.rs",
    "crates/pgdt-dump/src/ddl/table.rs",
    "crates/pgdt-dump/src/ddl/types.rs",
    "crates/pgdt-dump/src/lex.rs",
    "crates/pgdt-model/src/catalog.rs",
    "crates/pgdt-model/src/persisted/catalog.rs",
)

#: A query figure also reads through the CLI's own row rendering. The whole
#: `src/` directory rather than `main.rs`: a declared path is matched by
#: prefix, so naming the one file leaves every other module in that crate as a
#: staleness edge nobody declared -- and the crate is a module a subcommand,
#: the rendering in `query.rs`. Beside it, the amount `--memory` and
#: `--chunk-size` are parsed as.
QUERY_CLI = ("crates/pgdt/src/", "crates/pgdt-core/src/amount.rs")

#: The resident-set instrument every resident figure reads through
#: (`PEAK_RSS`): a figure running a shape under it declares it, since a change
#: to what it reads moves every such reading.
RSS_INSTRUMENT = ("crates/peak-rss/src/",)

#: The instruction counter a counted figure reads through
#: (`COUNT_INSTRUCTIONS`), declared by it for `RSS_INSTRUMENT`'s reason.
COUNTER_INSTRUMENT = ("crates/count-instructions/src/",)

#: What an `xzseek-*` figure runs and reads, beside the counter: the library,
#: the harness whose `bench` drives it, the bench corpus's builder and the
#: script copying a fixture out, and the lock file, which pins `liblzma`,
#: `xz4rust` and the check crates each build links.
XZSEEK = (
    "crates/pgdt-xz-seek/src/",
    "crates/pgdt-xz-seek/Cargo.toml",
    "crates/pgdt-xz-seek-harness/src/",
    "crates/pgdt-xz-seek-harness/Cargo.toml",
    "crates/pgdt-xz-seek-fixtures/src/",
    "crates/pgdt-xz-seek-fixtures/Cargo.toml",
    "scripts/generate_xzseek_bench.py",
    "Cargo.lock",
    *COUNTER_INSTRUMENT,
)

GEN_PERF = ("scripts/generate_perf_data.py",)

GEN_BLOCKS = ("scripts/generate_block_count_bench.py",)

GEN_SHAPES = (
    "scripts/generate_perf_data.py",
    "scripts/generate_large_object_bench.py",
    "scripts/generate_insert_run_bench.py",
)

#: The pruning input's generator, and the perf generator whose rows it writes.
GEN_PRUNING = ("scripts/generate_pruning_bench.py", *GEN_PERF)

#: The dynamic-filter input's generator, and the perf generator likewise.
GEN_DYNFILTER = ("scripts/generate_dynamic_filter_bench.py", *GEN_PERF)

#: `pgdt sql`: the provider it reads the dump through, and DataFusion's CLI
#: around it, the library `pgdt` calls.
DATAFUSION = ("crates/datafusion-pgdump/src/", "crates/datafusion-cli-pgdump/src/")

#: Where statistics are gathered, stored and read back. `pgdt-mapping`'s
#: `statistics` is the gathering, `model/persisted/statistics.rs` what is
#: stored and `model/statistics.rs` how it is read;
#: `PGTYPE`, `resolve.rs` and `PREDICATE` are the comparison a bound is
#: keyed and ordered under.
STATISTICS = (
    "crates/pgdt-mapping/src/statistics.rs",
    *(
        f"crates/pgdt-mapping/src/statistics/{name}.rs"
        for name in (
            "account",
            "density",
            "gather",
            "gather/block",
            "gather/bounds",
            "gather/charge",
            "gather/checking",
            "gather/clip",
            "gather/column",
            "gather/gatherer",
            "gather/order",
            "gather/piece",
            "gather/read",
            "gather/strict",
            "request",
            "stored",
        )
    ),
    "crates/pgdt-model/src/statistics.rs",
    "crates/pgdt-model/src/persisted/statistics.rs",
    *PGTYPE,
    "crates/pgdt-codec/src/resolve.rs",
    *PREDICATE,
)

#: What a query figure's reading carries beyond its rows, its query timed over
#: a data-level cache (`DATA_LEVEL_QUERIES`): the cache, decoded whole inside
#: the timer, and the census and statistics the untimed builder left in it.
#: Merged into a figure's own paths with `_declare`, which drops a repeat.
CACHED_QUERY = (*MAP, *CACHE, *STATISTICS)

#: What a crate's root, or a module like one, holds, which
#: `test_register.Tree` keeps true of each file given it.
REEXPORTS = "modules, re-exports, an alias or a constant: nothing a run executes"

#: The production files no figure declares, each path, or directory of them,
#: with why no figure need declare it. **Every other
#: production file under `crates/*/src/` is in some figure's `depends`**, which
#: `test_register.Tree` holds, so a new one is placed in the change that adds
#: it. That holds a file to *some* figure and never to the right ones, which is
#: the reviewer's to say.
UNTIMED: Mapping[str, str] = {
    **dict.fromkeys(
        (
            "crates/pgdt-codec/src/lib.rs",
            "crates/pgdt-codec/src/nested.rs",
            "crates/pgdt-core/src/lib.rs",
            "crates/pgdt-dump/src/lib.rs",
            "crates/pgdt-mapping/src/lib.rs",
            "crates/pgdt-model/src/lib.rs",
            "crates/pgdt-model/src/persisted.rs",
            "crates/pgdt-query/src/lib.rs",
        ),
        REEXPORTS,
    ),
    **dict.fromkeys(
        (
            "crates/pgdt-core/src/error.rs",
            "crates/pgdt-core/src/error/archive.rs",
            "crates/pgdt-core/src/error/memory.rs",
            "crates/pgdt-core/src/repeated.rs",
            "crates/pgdt-model/src/insert.rs",
        ),
        "what a refused run says, and no figure takes one; an error's size, which every "
        "`Result` carries, is held by its own test",
    ),
    # But for the two whose report a figure reads, each declared by it:
    # `behind.rs`, `zstd-resident`'s counts, and `factor.rs`, the factor
    # `long-line-resident` and `purge-delay-resident` size their legs by.
    **dict.fromkeys(
        (
            "crates/pgdt-core/src/instrument.rs",
            *(
                f"crates/pgdt-core/src/instrument/{name}.rs"
                for name in ("decode", "evaluation", "lines", "placement", "slots", "statistics")
            ),
        ),
        "what an introspection build says of itself and no figure reads, compiled out of every timed one",
    ),
    **dict.fromkeys(
        (
            "crates/pgdt-io/src/source/compressed/index/held.rs",
            "crates/pgdt-io/src/source/pool/census.rs",
        ),
        "built for tests alone, under `test-support`",
    ),
    "crates/pgdt-fixtures/src/": "the tests' vocabulary, which no binary links",
    "crates/pgdt-xz-seek-cli/src/": "`xz-seek`'s own command line, which no figure runs",
    "crates/namespace-init/src/": "what a binary does as a PID namespace's init, once a run and off its work",
}


def _declare(*paths: str) -> tuple[str, ...]:
    """`paths` in order, each once: a path declared twice is printed twice by
    `--list`."""
    return tuple(dict.fromkeys(paths))
