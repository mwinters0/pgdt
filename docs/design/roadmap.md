# Roadmap

Where this project is going. Each phase that has been specified gets its own
doc, `roadmap-P<N>-<slug>.md`; the sections below are the index. Phases
still sketched here are at a level sufficient to keep current work from
painting us into a corner — **each gets its own full grilling session when it
becomes current**, and the resulting spec becomes its own doc.

**`P<k>` is an identifier, not a position** (`../process.md`, "Phase identity
is `P<k>`"). Phases are discovered work: they are allocated numbers in the
order they are *found*, run in the order that suits, and sometimes run two at a
time. **The order is this table, top to bottom** — never the numbers, and never
the slug beside them, which is a caption rather than a name. Numbers are never
reused, including a struck phase's.

| Phase | State | Where it is |
|---|---|---|
| P1–P20, P25, P27–P31, P33, P35, P36, P38, P41, P42, P43, P47, P48, P54, P55, P56 | **Struck** at a keystone review | [`decisions.md`](decisions.md); git holds the specs |
| P50 — an archive's large entries read again by index | Complete | [spec](roadmap-P50-indexed-entries.md), [notes](../status/roadmap-P50-indexed-entries-notes.md) |
| P51 — a first parse shared among readers | Sketched; not grilled | this file, below; [inbox](roadmap-P51-first-parse-inbox.md) |
| P52 — an archive's entries read beside one another | Sketched; not grilled | this file, below; [inbox](roadmap-P52-entries-abreast-inbox.md) |
| P53 — an archive read wherever a dump is | Sketched; not grilled | this file, below; [inbox](roadmap-P53-archive-reach-inbox.md) |
| P57 — readings compared across sittings, so a few figures can be sat routinely | Specified; grilled again when taken up | [roadmap-P57-routine-sittings.md](roadmap-P57-routine-sittings.md), "Open" — after P53 |
| P58 — the shape read against what it costs | Sketched; not grilled | this file, below; [inbox](roadmap-P58-cost-of-shape-inbox.md) — after P57 |
| P59 — a Fedora COPR | Sketched; not grilled | this file, below; [inbox](roadmap-P59-fedora-copr-inbox.md) — after the next versioned release; the maintainer sets its order |
| P49 — PostgreSQL 19 | Sketched; not grilled | this file, below — after every dump format and codec is at production level, by the maintainer's order |
| P32 — the schema model: every object and property a dump declares | Sketched; not grilled | this file, below; [inbox](roadmap-P32-schema-model-inbox.md) — the maintainer sets its order |
| P34 — macOS | Sketched; not grilled | this file, below; [inbox](roadmap-P34-macos-inbox.md) — the maintainer sets its order |
| P37 — Parquet export as a Parquet-native writer leaves it | Sketched; not grilled | this file, below; [inbox](roadmap-P37-parquet-export-inbox.md) — the maintainer sets its order |
| P22 — the third tunable | Sketched; not grilled | this file, below |
| P21 — statistics gathered by a query | Sketched; not grilled | this file, below; [inbox](roadmap-P21-query-statistics-inbox.md) |
| P23 — statistics coverage and the resident reserve | Sketched; not grilled | this file, below; [inbox](roadmap-P23-resident-reserve-inbox.md) |
| P26 — statistics refused on their cost, reconsidered | Sketched; not grilled | this file, below |
| P44 — one embedder protocol, in the library | Sketched; not grilled | this file, below — before P24, whose grilling settles the surface it moves |
| P24 — Python bindings | Sketched; not grilled | this file, below; [inbox](roadmap-P24-python-inbox.md) |
| P45 — one resolved PostgreSQL type | Sketched; not grilled | this file, below — before P39, which reads a type with no Arrow |
| P39 — PostgreSQL as a front end | Sketched; not grilled | this file, below; [inbox](roadmap-P39-postgres-extension-inbox.md) |
| P40 — every reader streams | Sketched; not grilled | this file, below; [inbox](roadmap-P40-every-reader-streams-inbox.md) — the maintainer sets its order |
| P46 — one major per dump | Sketched; not grilled | this file, below; [inbox](roadmap-P46-major-alignment-inbox.md) — the set of majors it replaces is built (D186, `KD224`); the maintainer sets its order |

**A row's state is one of `Sketched`, `Specified`, `Current`, `Complete` or
`Struck`**, and the prose after it is a caption. Two of them are set in the same
change as a `STATUS.md` edit: **`Current` when the phase is sliced**, in the
change that writes its checklist, and **`Complete` at the wrap**, in the change
that deletes it. A phase carrying a checklist is `Current` and a `Current` phase
carries one — so a transition that half happened is visible from either side,
and this table can say a phase ran and finished long after the checklist is
gone, with the keystone that would strike it years later. That matters beyond
bookkeeping: `scripts/deficiencies.py` reads this column. It holds the
checklist pairing both ways — a checklist under a row that is not `Current`
fails, and so does a `Current` row with no checklist — and a known deficiency
owned by a phase that is `Complete`, `Struck`, or absent from this table has no
destination, so it drops to `(c) unowned` unless another phase absorbs it
(`../status/deficiencies.md`, "Known deficiencies").

The struck phases' decisions are in
[`decisions.md`](decisions.md), not by phase; their specs and notes went
at a keystone review (`../process.md`, "The keystone: striking the
centering"). In git, a notes doc and the out-of-band ledger are under
`docs/design/` up to `4efe1768` (2026-12-03) and `docs/status/` after it. **Phase numbering continues from `P59`** — nothing at or below it
is reused, whether it was struck, sketched, or never specified.

Two standing-constraint docs cut across everything below.
[`decisions.md`](decisions.md), "D68" and "D74", assign each module to one of
seven crates, fix the direction dependencies may point, and pre-answer the
cross-crate phases below: what statistics may persist and how they parse a
value is settled there, and the remote source, as the gzip, zstd and lz4 ones are, is io's. [`postgres-invariants.md`](postgres-invariants.md)
is the evidence layer: every `pg_dump` behaviour a decision treats as
guaranteed, with its proof and its re-verification command.

## Pre-1.0: no compatibility obligations

Everything in this roadmap happens before 1.0, and **nothing here carries a
backwards-compatibility or API-stability guarantee**. Public types, the CLI
surface, the cache format, and the Arrow schema a given table resolves to are
all free to change in any release until 1.0. We are iterating, not publishing
contracts.

This is a standing decision, not a question to reopen each phase: don't design
around hypothetical downstream breakage, don't add compatibility shims, and
don't caveat a proposal with migration concerns. The cache's `format_version`
envelope exists so that a stale cache is *detected* rather than misread — not
as a promise to keep reading old ones.

**From 1.0, the embedder surface changes only compatibly**, and a breaking
change to it is 2.0. That surface is what the embedder test in
`pgdt-query/tests/` names, together with every type those items' signatures
reach, in whichever crate it is defined. A facade holding a stable surface is
not ruled out, after 1.0 above all, but none is assumed necessary. The aim is
a design in which our concepts and an embedder's are expressed so clearly and
aligned so closely that the surface need never change. Every other `pub` item
promises nothing: a library's
"internal public" surface may break in any release, with no announcement and
no provision for compatibility with the previous commit, and anyone using it
besides this project should expect that. **Every surface is designed by the
same principles** (`decisions.md`, "D106"), even one drawn only for our own
code's clarity; what differs is the promise.

The one place this genuinely costs something is the Arrow schema drifting as
type coverage grows (a column that resolves to `Utf8View` today may
resolve to `Int32` after the next release, invalidating a downstream query
plan). The Future item "caller-supplied type mapping" below is the answer for
anyone who needs a schema pinned; until 1.0 it is the only one.

## Project goals

Three things distinguish this project from existing `pg_dump` tooling
(`pgdumplib` and friends), and all three shape the phase ordering below:

- **Embeddable as a query data source**, not just a dump reader — Arrow-native
  output, and a DataFusion `TableProvider`.
- **Parquet export as a Parquet-native writer such as Spark leaves it**: the
  files ordered and annotated as such a writer orders and annotates them, at
  the speed the scan holds. P37 is where it is built.
- **High performance is a core goal, not a later optimization**, specifically
  for the local-file reader. Dumps are routinely hundreds of gigabytes; the
  difference between a saturated-device scan and a merely-correct one is the
  difference between a usable tool and an overnight job. Concretely: the
  local-file path should stay device-bound, not CPU-bound, on hardware from
  HDD through NVMe, at flat memory. Where it currently stands is
  [`measurements.md`](measurements.md), "Scan throughput by input shape", and
  the rest of the figures are beside it.

  **Flat memory is a property of block-level structures**: resident that does
  not grow with the rows streamed is what shows a scan streams rather than
  retains. What is drawn from row values — statistics above all — varies with
  their widths, so no flat check holds for it except over rows of uniform width.

  This targets the `COPY`-block/bulk-row path specifically. Preamble and other
  non-data DDL scanning is bounded by schema size, not file
  size — a few thousand lines even for a multi-hundred-GB dump — and isn't
  held to the same device-bound target.

## Standing rules

Decisions that apply to all work below, not to any one phase. They are here
rather than in a phase doc because they outlived the phases that produced them.

### Four workers is the optimization baseline; twenty-four is the guard

**Tune the parallel paths against four workers, and check twenty-four has not
been made worse per worker.** Four is the count that survives moving between
machines — it is `POOL_DEPTH`, the floor of every pool's depth, what the koji
verification ran its parallel leg at, and a plausible allocation almost
anywhere — so it is the target a future optimization pass aims at. A dev
machine with twenty-four hardware threads is not something later work may
assume.

The guard is the other half and it is what stops the baseline becoming a
ceiling: an optimization that helps at four and makes twenty-four slower *per
worker* has over-fitted to the baseline. `parallel-scan-throughput`'s wide
`--jobs` axis is kept for exactly that reading — a compressed parse keeps
scaling well past four (`measurements.md`, `parallel-scan-throughput`) — so the wide numbers keep being
gathered wherever the machine can give them, and are read as a guard rather
than as the target.

### A default runs as fast as the allocation permits

**Where a caller states nothing, the defaults are read from what the
environment actually allows — the CPU quota, the memory limit — rather than
from a constant chosen to be portable.** The posture to match is `xz -T0`. The
deployment case is what settles it: under an orchestrator the process is
*given* an allocation, is the only party that knows it, and cannot be asked to
have it restated on a command line.

**The expected deployment is a container, so the discovered-limit path is the
normal one and the unlimited path is an anomaly.** pgdt is built assuming it
runs with an allocation somebody chose for it. That is why filling a discovered
limit is the default rather than an option — and why "no limit found" is not a
second supported mode to tune for, but a state in which nothing has said what
pgdt may take while it shares the host with whatever else runs there. The
status output reports which case applied, so an operator who expected a
container and reads `no memory limit found: nothing is enforcing one on this
process` has learned their allocation is not being enforced.

**An allocation stated is permission; a machine merely observed is not.** A
cgroup limit is somebody telling pgdt what it may have, so taking it is what
they asked for. A host with *no* limit has told us nothing — it is a shared
machine until proved otherwise, and pgdt is not the only process on it. So the
two cases are not symmetric and must not be written as one: **where a limit is
discovered the default fills it, and where none is, the default takes what the
source recommends, capped at half of what the machine reports available.**
Reading physical RAM to fill an unlimited host is refused — total memory is not
*our* memory.

Four bounds, and they are what keep this from being "take everything":

- **A stated flag wins outright**, in both directions. This governs the absence
  of a flag, never its presence.
- **The library's own default stays `Serial`.** What this rule sets is what the
  *CLI* resolves and what a *source* recommends for itself; an embedder is
  handed the mechanism and takes it deliberately.
- **We do not take an allocation we cannot show we use, and the bound has two
  halves.** Never allocate more memory than the workers can use, and never
  allocate workers there is no memory for. The pair has to settle consistently
  on machines of *different shape* — a wide host with little memory per core
  and a narrow one with a great deal — so neither number may be chosen without
  the other. `pgdt_io`'s `BufferPool::slots`' clamp and `worker_count` are the
  two halves in code: resident saturates at `WorkerMemory::at` of the
  announced count — its readers' own terms plus the parcel pool's retention
  list — and what no pool holds, plus what `at` does not bill (`KD24`'s chunk
  free list, `KD111`'s parcel), so budget above that is taken by nothing.
  Below it the bound is not the budget: where a stated `--jobs` outruns what
  the budget affords, the parcel pool's slot ceiling follows the announced count
  and resident passes the stated number (`KD21`). The first half is
  what a source's own recommendation owes — a count the file cannot supply
  work for must not be multiplied into a budget request.
- **Unstated is not unlimited.** Absent a discovered limit the charge a source
  recommends is capped at half of what the machine reports available, because
  the alternative is sizing pgdt's appetite from hardware nobody said it could
  have. That cap
  costs no speed where there is room — resident saturates at the worker count
  regardless — and binds wherever the recommended count costs more than half of
  what the host has free, which on a large-block file is a large machine too.

**Each source answers for its own defaults, worker count and budget alike.**
That is why `ByteRangeSource::default_workers` is a trait method rather than a
test for `.xz`: the gzip, zstd/lz4 and archive-format phases each add a source
whose right default is its own, and a conditional written against the one
compressed source in the tree would be reopened by every one of them. A source
that recommends a worker count also says what **one of those workers** needs,
since a count nothing can afford is not a recommendation.

**Per worker rather than as a total, because a total is a total for some
count.** The only count a source knows is its own, so a caller that replaced it
with a stated `--jobs` could not recover the per-worker cost without dividing by
a number that is no longer in play. Stated per worker the answer is independent
of every count, and multiplying is the composition's — which is also what lets
the composition hand back a *pair*, the count an allowance affords beside the
budget that many workers spend.

### Two tunables fit pgdt to hardware: memory and parallelism

**A person fits pgdt to their hardware by stating a memory allowance and a
worker count, and needs to state nothing else.** The implementation interprets
those two however it must — a pool's depth, a statistic's granularity, whether
a path is afforded at all — and no new flag is added whose purpose is fitting
the process to a machine. This is for the user's simplicity: an operator sizing
a container knows what memory and how many cores it has, and nothing about
chunk sizes or row groups.

**The memory number means resident**, the number a person gives the
container: a stated one is treated exactly as a discovered limit, and whatever
pgdt holds — pools, statistics, the reserve for everything unbilled — is carved
from it.

**It governs what a person needs to state, not what exists.** A flag stating
*intent* — `--statistics-level <levels>`, what to record of which tables and
columns — is not a
hardware knob, and neither is a threshold of the input contract. An expert
override already shipped, `--chunk-size`, may
stay; what the rule refuses is a default that is only right once a third knob
is turned. **P22 reopens exactly this clause** — not the rule's purpose, which
stands, but whether one number can be right for the four consumers it now fans
out into.

**Reasonable defaults are promised for reasonable data only.** A shape the
defaults cannot fit — a table of a thousand wide text columns under a small
allocation — is fitted by raising memory or narrowing intent, and the defaults
are not bent to reach it. A long dump of ordinary rows is not such a shape.

**The check.** A CLI test lists every flag taking a byte count or a count
against an allowlist classifying each as hardware, intent or expert override,
and fails on a flag nobody has classified — so a third
hardware knob is a decision somebody wrote down, not one that arrived quietly
(`crates/pgdt/src/tests.rs`, `every_numeric_flag_is_classified`). **It skips `pgdt
sql` alone**, whose flags are the DataFusion CLI's as upstream ships it — its
`--memory-limit` sizing DataFusion's pool, which the provider bills against its
allowance — bar `--source` and `--strict-identity`, ours and taking no number; a
test pins the exemption to that one subcommand
(`the_two_tunables_rule_skips_sql_alone`).

### A parse does all the work a later query could use

**A parse carries the intent to do every piece of work that accelerates a later
query, so its default does all of it** — `pgdt parse` and the library's mapping
pass alike. A caller who wants less done issues cold queries instead; stating
less is an opt-out, never the default. **What it spends doing that is a separate
question**: workers and memory keep the defaults "A default runs as fast as the
allocation permits" sets, the library's conservative.

### Where a setting trades one workload for another, the typed DataFusion query wins

**A setting that favors one workload over another by a small margin is decided
in this order: a typed DataFusion query — `pgdt sql`, or the library under an
embedder's session — then `pgdt parse`, then `pgdt query`; `--schema-mode
strings` comes last wherever it is reached from.** The typed DataFusion query
is the primary use case through v1.x: exploring a dump interactively is where
a wait is felt. A parse exists to pre-pay that query's cost ("A parse does all
the work a later query could use"), so it ranks below what it accelerates.
`pgdt query` mostly serves batch jobs over shapes the user already knows.
Strings mode is an escape hatch: no performance is left on the floor there for
nothing, but it is traded for any mode above it.

**Small is under 3%.** Where a figure's own noise is wider than that, a gap it
does not resolve is small too ([`measurements.md`](measurements.md), "A move
smaller than the apparatus resolves is not a finding"). A larger trade is
decided on its own figures, not by this order.

### A downstream build is within 3% of ours

**An embedder compiles our crates under their own profile, and Cargo's default
release profile is the one to assume** — no cross-crate LTO, sixteen codegen
units. Our `[profile.release]` never reaches their build, and across a crate
boundary a function that is neither generic, `#[inline]`, nor small enough for
rustc's automatic cross-crate inlining is not inlined without LTO. So **the
shipped profile buys at most 3% over Cargo's default in wall clock**, the wait
the embedder's user feels, on each workload the order above ranks, the
first-ranked first — 3% being the order's "small", so a gap the figure does not
resolve passes ("Where a setting trades one workload for another, the typed
DataFusion query wins"). A wider gap is closed in the code — `#[inline]` on a
hot cross-crate call, or a call that no longer crosses — never left to the
profile. The `release-profile` figure's `release-default` leg is that build,
and its gap to the shipped leg is this rule's check.

**A failure is attributed before it is remedied.** A workload failing the
gate owes the remedy only where the default leg retires more `instructions:u`
than the shipped leg by a margin the count's own spread across the sitting's
reps resolves, the two legs' counts not meeting — no second fixed threshold.
Lost inlining moves retired instructions and `#[inline]` closes it; a gap in
cycles with the counts level is layout ([`measurements.md`](measurements.md),
"Two builds of one source can differ by layout"), which it cannot close, so it
is recorded in the figure's prose and owes nothing. The calls a remedy names
are those hot in the default leg alone, out of line there and not in the
shipped leg — the two legs of that sitting profiled on the failing workload
and set side by side (`measure.py --profile-recipe`, which prints the
differential) — and the next sitting is the check. The figure counts
each leg in the run its wall clock is, and prints this rule's verdict for
every workload.

### Coverage increases monotonically

**A later change may subdivide a span or attach detail to it, never reduce
coverage.** Specificity increases; the tiling property does not degrade.
Splitting the one large-object span into one span per object is the intended
shape of "more specific"; introducing a span kind that leaves bytes
unaccounted for is not.

The rule is only real because something checks it. `every_fixture_tiles_exactly`
asserts tiling over every fixture, and the cases that matter most are the
degenerate ones: `--data-only` (no DDL), `--schema-only` (no data),
`--inserts` (no `COPY` blocks at all), and the concatenated multi-database
shape. Absent that test, "spans sum to file size" decays into an aspiration the
first time a span kind is added.

### The input contract is valid PostgreSQL, not `pg_dump`'s output

**pgdt reads plain SQL that a PostgreSQL server would accept, whoever wrote
it.** `pg_dump` is the producer we verify against because it is the one we can
run six versions of, not the boundary of what we accept. A file that is
hand-written, hand-edited, or emitted by another `pg_dump`-compatible tool is
in scope, and a wrong answer on one is a defect like any other.

Two consequences, and the second is what the rule is really for:

- **A declared type is read the way PostgreSQL's own type system reads it**,
  because that is the type the values in the `COPY` block were written by.
  `resolve_declared_type` is nothing but this — `int4` → `Int32`, a typmod
  wherever it falls, the domain walk — so a spelling read *more literally*
  than the server reads it is the anomaly, not the interpretation.
- **A resolution outcome states only what the DDL supports.** Refusing a
  column is always available; refusing it under a label that makes a false
  claim about the column is not.

When another producer is identified, its output is incorporated into the
fixture generators the same way `pg_dump`'s is — the rule below is about the
method, not about `pg_dump`.

### A literal is guaranteed in `*_out`'s form and never read past `*_in`'s

**A filter literal is read on its type's `*_out` form at least and its `*_in`
grammar at most.** `*_out` is the 1.0 floor and target: it is how a value
copied from the dump is spelled, and reading it is the guarantee. `*_in` is the
ceiling: a literal PostgreSQL refuses is refused here too, never given a
meaning the server would not give it. Between the two, effort is minimized. An
`*_in` spelling is read where that is free or makes the code simpler or
faster, no runtime is spent refusing one, and one not read is a shortfall, not
a defect. **The ceiling outranks the floor, and binds a field too**: a spelling
`pg_dump` writes that `*_in` refuses, which a restore would refuse, is refused
here — I57's float rounded past its largest finite value is the known case,
and the manual says so, since it reads as a fault and is not one. **A field is
refused loudly, at parse**: the parse reading one fails at the first, naming
its table, column, line — numbered as the restore's `COPY` error context
numbers it, its byte offset beside — and value, and aborts, as a restore under
`ON_ERROR_STOP` fails; a query mapping the block itself fails the same way.
A parse refuses what it decodes, and decodes no field for the check alone, so a
nested leaf, a declined block's rows and a metadata-level column are caught when
a query decodes them. `--postgres-invalid-values`, on every surface the
unrepresentable mode has (D103), is `default` for that; `strict` has the parse
check every field against what PostgreSQL refuses by the field and its column's
declaration alone — its type's `*_in`, its typmod, a `NOT NULL` on the column,
the table or a domain — for every type whose input is decided there and that
pgdt has a reader of, a built-in type it holds as its text having its grammar
ported. Outside it, and named by the manual: a `CHECK` (an expression), an
input the restoring server decides (`xml`, `money`, the `reg*` types and
`aclitem`, a user base type, a user range's `canonical`), a built-in type pgdt
has no reader of (`tsvector`, `pg_lsn`, `jsonpath`), outside by scope though
its input is the field's, a partition's bound, the table's declaration as a
`CHECK` is, and a post-data constraint. A clean restore is not the promise, being out of reach; `ignore`
opts a dump's fields out with no contract, the decoders reading them as they
read them. A literal has no opt-out, rewriting it being its remedy. A hand-written dump is in scope (the rule above), so any field `*_in`
refuses counts, not only the spellings `pg_dump` writes. The mechanism is
`decisions.md`, "D55".

**The ceiling is the server's reading of `col op 'lit'`**: the literal is
coerced to the column's base type by its `*_in`, the typmod not applied, so
`'12345678901'` against a `numeric(10,2)` compares, as it does in the server,
while `'70000'` against a `smallint` is refused. **The `*_in` is the newest
supported major's**, an `*_in` widening at a new major but in the
exceptions below, so a literal an older dump's
server would refuse is read as a newer one reads it, never with a meaning no
server gives. **`oidin` is an exception**, an `*_in` a major narrowed:
v16 reads base 0 where v15 read base 10 (I66), so no major's reading holds
every other's. An `oid` field or literal is refused only where every supported
major refuses it, and a spelling two majors read differently is read in
decimal, as v13–v15 read it (KD84). `line_in`'s two-point form is another:
v14 rebuilt its arithmetic, narrowing it as well as widening it, and a
`line` is refused only where every supported major refuses it (I74). So are
`xidin`, `xid8in` and `cidin`, which v16 narrowed from reading anything
(I79), so a field of one is refused nowhere, `numeric_in`, whose
exponent v16 stopped reading by `strtol` (I82), and the date, time and
`interval` inputs, which v16, v17 and v18 each narrowed (I83, I84). **A
reader may declare a floor on the restoring major**, the oldest it is
restored on, on every surface the value modes have (`decisions.md`,
"D186"): the majors this rule reads over are then those from it, a spelling
refused where every one of them refuses it, read where those reading it give
it one meaning, and our shortfall where they disagree. An escape string's
`\v` in an `INSERT` statement, which v17 reads as a vertical tab and
v13–v16 as `v` (I97), is our shortfall under none and read from 17; every
other spelling above keeps its own reading. **That set of majors is what is
built, not what is intended** (`KD224`): a dump is to be read as one major
reads it, its server's by default (`decisions.md`, "D282"), its `*_in` in place
of the newest's and of the exceptions above, which P46 builds. **What
the restoring server's settings decide is read at its most permissive**: a
date or time is refused only where no `DateStyle`, session zone or zone the
server could hold reads it — any word no keyword names being a zone
abbreviation it could hold, and a keyword one only where a file PostgreSQL
ships names it — and an `interval` where no `IntervalStyle` does.
**Every behaviour differing between
supported majors is in the manual with the reading chosen for it**
([`../manual/type-handling.md`](../manual/type-handling.md), "Where
PostgreSQL majors differ"), the comparison oracle asking each row at every
major and failing a transition no row records (D71); walking the
invariants at a new major is what finds a new one. **The literal ceiling governs the PostgreSQL semantics only**:
under DataFusion's a literal is DataFusion's value, compared as DataFusion
compares the emitted column.

**Each refusal on PostgreSQL's terms carries a `pg-refuses: I<n>` marker**, and
the invariant it names lists the site under "Relied on by", so walking the
invariants at a new major finds every refusal that release may have lifted;
`scripts/pg_refuses.py` resolves each and says what counts. Unrepresentable is
not one of these: it is our front end's limit (D96).

### Expand the generated fixtures freely; verify objectively wherever possible

**When a decision depends on the exact bytes some producer writes for a shape,
put that shape in `scripts/fixture_schema_*.sql` and regenerate, rather than
reasoning out what the output must be.** This is closed, and the bias is
deliberately lopsided: a fixture column costs one generator run across six
majors and a few lines of schema, while a wrong inference costs a design built
on it. We have paid the second price more than once.

- 4.1 specified the array and composite fixture shapes by reasoning about
  `array_out`; two values it did not know it needed surfaced only afterwards
  and earned 4.1.1 — an array over a domain whose base is `box`, whose
  separator is `;` and which therefore walks straight through a refusal written
  against the declared spelling (I22), and a zero-field composite (I23).
- 4.4 typed `d[]` where `d` is a domain over an array as `List<List<T>>` by
  composing the mapping rules. No such column exists in the fixtures, so six
  majors of round-trip tests passed over a column no value can fill; the real
  literal is one brace deep (I26), and finding that cost a slice (4.4.2).
- The sweep that found it also found five shapes that worked and were pinned
  by nothing at all — domain over composite, array of that, composite inside
  composite, array of a user range, domain over a range. 4.4.2's
  `t_nested_array` holds all five.

The corollary is the part that is easy to skip: **a shape observed to work is
not covered until a fixture holds it.** "The recursion handles it" is the
reasoning that failed above, and it will keep failing, because the recursion is
right about the type and says nothing about the bytes.

**Half the rule is mechanical.**
`tests/pgtype.rs::every_resolution_outcome_is_produced_by_a_real_fixture_column`
requires each `ColumnResolution` variant to have a real fixture column behind
it, and the list it reads is also its exhaustive match: a new variant is a
compile error until it is listed, so a new refusal cannot land without the
`pg_dump` output that reaches it. **The one exemption is an outcome no scan can
produce**, a property of how much of the file was read rather than of a
declared type: `MetadataNotScanned`, listed apart in the same list, pinned by
`crates/pgdt/tests/partial_reporting.rs` against a hand-built cache, and failing the
test should a fixture ever reach it. The other half, a shape that resolves to
an existing outcome and merely works, stays a judgement call; naming that limit
beats a check implying coverage it does not have.

The cost is real and bounded — regeneration needs Docker and the six
PostgreSQL images (`CLAUDE.md`), and added columns widen literals other tests
read. Pay it. The alternative is discovering the shape from a user's dump.

**Where a fixture is impossible, the invariant proving it impossible stands in
for one.** Some behaviour is reachable only from input a producer we can run
provably never emits — `integer[][]` survives no round trip through
`format_type` (I21), so no generator input makes `pg_dump` write it. That is
not an exemption from the rule but a case of satisfying it: the objective
evidence exists, it is in the invariants register, and it is stronger than a
fixture would be. Such behaviour is pinned by unit test over a hand-built
`TypeDef` list, and the entry it rests on is cited at the test. The rule's
target is *guessing*, and a verified invariant is the opposite of a guess.

**The citation is the check.** A test claiming this carve-out names its `I<n>`
at the test site, or it is not covered by it — which puts the behaviour inside
the register's own ritual, where every entry carries a re-verify command that
gets walked at each new PostgreSQL major. That is a stronger guarantee than a
second enforcement mechanism would be, and it is what stops the carve-out from
becoming a way to skip a fixture that was perfectly possible.

**The check.** Every standing rule here carries one, and this rule's is
partial by nature: a test walks every fixture, resolves every column of every
block, and asserts that **each `ColumnResolution` variant but the exemption
above is produced by at least one real fixture column**. Adding a resolution
outcome without a fixture that reaches it then fails a test instead of relying
on discipline — which is exactly what 4.4 would have hit. It lands with 4.4.2, reusing the fixture-walk
helper `tests/map.rs` already has.

What it does *not* check is the other half: a shape that resolves to an
existing outcome and merely works — the five the sweep found — is still a
judgement call. That gap is named rather than papered over, because a check
claiming more coverage than it has is worse than one that states its limit.

### Refactor when the shape stops fitting

**A refactor that would survive the roadmap — or at least its next several
phases — and that reduces complexity or increases flexibility is taken when it
is noticed, not deferred to a tidying pass that never comes.** The 1.0
architecture is meant to be as clean and elegant as we can make it, and rushing
to a done state without periodic refactoring is how a codebase turns to
spaghetti.

The rule is a tie-breaker, not a licence. It applies when the alternative is
choosing between two acceptable placements of the same logic, or when a slice
has just added the second special case to something that wanted one. It does
not license rewriting a mechanism whose shape is merely unfamiliar, and it
never widens a slice's behaviour: a refactor taken under this rule is
behaviour-preserving, and anything that changes what the code *does* is a
decision, so it needs the ordinary treatment — grill it, amend the spec, give
it a slice number.

**The check.** A refactor taken under this rule names, at the point it lands,
which later phases it expects to survive and what it made simpler. If neither
can be stated, the rule did not apply and the change is a preference.

### The public surfaces lead; the architecture follows

**What the project delivers is its public surfaces**: each library crate's
API, `datafusion-pgdump`'s, and the CLIs. The module tree and the crate graph
exist to serve them. So a phase may make any change that keeps the design
coherent under the seams discipline ([`../process.md`](../process.md),
"Seams"; [`concepts.md`](concepts.md)). That includes splitting or merging a
crate, or moving a concept's part to another crate, when a surface needs it.
**A change made to improve a surface carries through into the structure
underneath it.** A spec does not fence itself off from architectural change.
It is bounded by what its surfaces need and by the seams, and every structural
change goes through the same grilling and concept-map placement as any other.

### A slice row that commits to a measurement names its instrument

**A slice row promising a figure says what will take it.** Not the number, not
the threshold — the instrument: a microbenchmark, an end-to-end run under a
named command, a comparison against a named control. A row that names only the
deliverable leaves the instrument to whoever implements it, and the implementer
will pick the cheapest one that can be argued to satisfy the words.

This is narrow on purpose. It binds rows that commit to a *measurement*, where
the instrument is the part most likely to be under-determined and where two
instruments can differ by an order of magnitude in cost while both answering to
the same sentence. Everywhere else the ordinary spec discipline is enough.

**A named instrument is satisfied by whatever it resolves — including a
bound.** The row commits to running the instrument, not to the answer coming
back above its floor. A null or negative reading is a result, and the
instrument's own floor is part of the deliverable: state it beside the figure,
and name the sharper instrument without building one. A row is unsatisfied
only if the instrument it named was not built or not run. This is the second
failure of the same row-shape, and it points the other way from the first:
4.6.1 named its instrument, ran it, and got the composite column's share back
*below* what differencing two generated files can resolve. Rescuing that with
an unbudgeted second instrument is scope growth arriving through a measurement
row — the hazard an unattended session is most likely to walk into, since
building something looks more like finishing than reporting a bound does.
Reasoning: [`../status/history/2026-08-27.md`](../status/history/2026-08-27.md),
"The review of the six measurement decisions".

**Why it is a rule rather than a note.** 4.6's row asked for two figures. For
one it named both instruments — "a `decoders.rs` micro **and** `pgdt query
--schema-mode typed` against `strings`" — and got both. For the other it named
only "composite decode throughput", got a micro, and earned **4.6.1** at
review to supply the end-to-end half. Same row, same author, same slice: the
half that named its instrument was delivered whole. Every phase from here is
measurement-heavy — one of them was an entire performance campaign — so the
hazard is live for the unwritten specs. Reasoning:
[`../status/history/2026-08-27.md`](../status/history/2026-08-27.md), "4.6.1
is earned, and the spec row's ambiguity is why".

### Attribution is introspective; only the gate is blind

**A reading that decides whether the shipped thing works stays black-box; a
reading that says *why* asks the process itself.** Those are two deliverables
and they have been taking one instrument, which is how this project came to
plan sitting after sitting differencing whole runs to attribute a term the
process could have printed.

**What forces the split is what a high-water mark is.** `getrusage`'s
`ru_maxrss` is one scalar with no decomposition and no time axis, so the only
way to take it apart is to vary something and subtract — and every subtraction
is another sitting, carries both legs' spreads, and confounds whatever else
moved with it. Resident is at least three terms:

```
RSS = what the program asked for and still holds
    + what the allocator obtained and has not returned
    + what is neither heap nor ours — thread stacks, the binary, mapped files
```

A peak-RSS leg measures their sum and nothing else. Every question asked about
memory here is a question about *one* term — is a fixed term live structure or
arena retention, does a pool ceiling bind, what does an evicted-but-viewed
block cost — and no number of subtractions between sums answers one of them as
well as a process printing its own.

**The rule.** A slice row whose deliverable is an **attribution** names an
introspective instrument: something inside the process reporting the term
directly — a counter, the allocator's own statistics, a profile attributing to
call stacks. Differencing whole runs is the **fallback**, and a row that
chooses it says which introspective instrument was considered and why it cannot
answer. Where no such instrument exists yet, **building one is the slice**, and
it comes before the sitting rather than after the sitting fails.

That last clause is the whole of what this rule adds. The preference was
already written — `.claude/skills/evidence/SKILL.md`, "Before planning a slice
whose deliverable is a reading" — and it changed nothing, because a preference between instruments
is inert when only one of them exists. What a session actually chooses between
is a harness leg it can add in an afternoon and an instrument nobody has built,
and it will choose the leg every time and be able to defend it.

**The gate is the exception, and it is genuinely blind.** What kills a process
is resident bytes under a real limit, not live heap, so a pass/fail reading
against a cgroup is taken on the shipped build, under the shipped allocator, in
the container, exactly as [`measurements.md`](measurements.md)'s apparatus says.
The rule above does not weaken it — it protects it, by keeping diagnosis from
being smuggled into the one reading that has to be taken on the thing that
ships.

**The apparatus rules govern figures, not diagnosis, and reading them wider is
the specific mistake.** "The allocator is part of the apparatus" and "a figure
is taken with the default glibc build" bind what may be **published**. A
diagnostic sitting already does what a figure may not: `--alone` marks a whole
run NOT PUBLISHABLE, and the plain path's account ran against a scratch build
with a lifted `POOL_DEPTH`. So an instrumented build, a counting allocator or a
profiling one has been available for attribution all along, and a spec refusing
one *for a figure's reasons* has applied the wrong rule to it.

**It is not a rule about memory.** The same split holds for time — a sampling
profile attributes per function where a subtraction of medians attributes per
run, which is why the profile recipe sits beside the sweep — and for anything
else a run can be asked about itself: bytes read, blocks decoded, workers
admitted. A resolved count read off the run's own `scan started` line is this
rule already being followed. Where the process can count a thing, counting it
beats subtracting around it.

Reasoning: [`../status/history/2026-09-11.md`](../status/history/2026-09-11.md),
"Attribution was being done with the gate's instrument".

### A test may assume the tools `mise` pins

**A test that needs a pinned tool asserts its presence; it does not skip
itself.** `mise.toml` is the project's declaration of what a checkout has, and
`mise install` is one command — which is the point of using `mise` at all: a
CI run is one step away from every tool the suite needs. So a missing pinned
tool is a misconfigured environment, and the honest report is a failure naming
`mise install`, not a green run with a printed skip.

**Why it is a rule.** A conditional skip is invisible in a passing suite, and
the test most likely to carry one is a test nothing else covers — which is
exactly when its silent absence costs the most.
`crates/pgdt/tests/perf_generator_fidelity.rs` is the whole example: its first test, the
suite's only guard against `scripts/generate_perf_data.py` drifting away from
what `pg_dump` writes, and it skipped itself when `uv` was absent. Three
infidelities had already survived in that generator for want of any guard at
all.

**The check.** A test that reaches for an external tool either asserts it is
present, or is gated behind an env var that defaults to *enforcing* — never a
silent skip. A genuinely machine-local resource, which `mise` cannot pin, is
the exception and gates the other way: unset by default, absent in every other
checkout, per `CLAUDE.local.md`'s rule for the koji replica.

### A leaf crate stays extractable

**Once the architecture is settled the maintainer may spin the leaf crates —
`pgdt-xz-seek`, `pgdt-gzip-seek`, and any codec layer like them — off as
general-purpose crates**, so what serves one as a general-purpose crate is
kept: an interface naming no `pg_dump`, its configurations, its own oracle. The
mechanism is free, and it need not sit in the development hot path. The
dependency direction is `layering.py`'s (D127).

### Arrow follows DataFusion

**The workspace's `arrow` pin is the one the targeted DataFusion release
depends on, and the two move together.** A crate here that builds DataFusion
plans hands DataFusion `arrow` types, so a second `arrow` major anywhere in the
workspace is a build that does not link; the library does not keep a pin of
its own. So an `arrow` upgrade waits for a DataFusion release that takes it,
and a DataFusion upgrade takes its `arrow` in the same change.

### Four decisions that keep later phases additive

These four choices are what made the scan-performance work
additive and are what make the archive phases additive rather than a rewrite, and they are cheap to hold to — so hold to them, even
where the work in front of you would not require them.

- **The COPY TEXT decoder stays independent of where its bytes came from.**
  `copy.rs` operates on a caller-owned slice and never assumes "a file at
  offset N". Every dump format stores table data as this same COPY TEXT
  payload, so this decoder is the one component every archive format reuses verbatim.
- **Structure discovery is a separate concern from row decoding.** `scan.rs`
  finds `COPY` blocks and `INSERT` runs in a plain file, writing a run's rows
  as `COPY` text; an archive reads them from a TOC.
  Keeping "what entries exist and where are their bytes" apart from "decode
  these bytes into rows" is what lets a container layer slot in later.
- **The cache format is versioned and records what produced it.** The cache
  file carries a format-version field and a container-kind tag beside the
  serialized `DumpIndex`, so
  an archive's index, its offsets an entry's, is a variant rather
  than a breaking change. A cache whose version is not recognised is refused
  as another build's, and one whose kind is not as damaged, until `--overwrite-unusable-cache` or a deletion
  replaces it (`decisions.md`, "D20" and "D22").
- **`ResumeToken` exposes no fields, ever.** Its contents include a
  position, which came to name an archive's entry beside its offset
  (`decisions.md`, "D298"). Opaque means the representation can change
  without an API break.

A fifth already binds: the batch layer builds `Utf8View` arrays over the
scanner's existing chunk buffer instead of copying field bytes out of it, and
the read path pools that buffer so it outlives the pass that scans it
([`decisions.md`](decisions.md), "D46"
and "I/O, memory and parallelism").

### Permanent non-goals

- **Writing or modifying dump files.**
- **A full SQL/DDL parser** — only enough recognition to locate `COPY` blocks,
  classify statements into spans, and extract columns and types from
  `CREATE TABLE`.
Note that CSV-format `COPY` blocks are **not** on this list. They are a Future
item; see below.

## P50 — An archive's large entries read again by index

Specified in [`roadmap-P50-indexed-entries.md`](roadmap-P50-indexed-entries.md), and complete, its notes
[`../status/roadmap-P50-indexed-entries-notes.md`](../status/roadmap-P50-indexed-entries-notes.md).

An archive is read correctly by one model ([`decisions.md`](decisions.md), "D298" to "D316"), and made fast in four
phases, each shipping alone, on a cache written once ("D114", "D318") and one owner of what a run's readers hold
("D327"): P50 a read of an entry already read, P51 the first read of one stream, P52 a run over many entries, P53 an
archive over HTTP or compressed twice.

**The arc, P56 to P53, ends at a design an outside reader can follow**: query engine reviewers read the tree once P53
wraps, so a cleaner shape is preferred to a few percent of speed. **The arc is the refactoring**, by the maintainer's
word: "Refactor when the shape stops fitting" guards against refactorings between agents and does not fence it.
Correctness came first and speed comes after, an order of priorities and no timeline: the tree is scrubbed before it is
polished, and each phase states what it joins and removes first, its speed lines guards. **What a phase of the arc takes
on is bounded by evidence**, a named finding of the shape failing a reader, in whatever crate. **Until then a slice that removes a mechanism or a
duplicate may slow any one figure by less than small with nothing owed**, no attribution, repair or review ("Where a
setting trades one workload for another, the typed DataFusion query wins"). Each phase reads its figures
against what they were before P56, and one slower by 5% or more comes to the maintainer. Time alone is traded: no
run's bill rises for a cleaner shape.

**A phase of the arc ends on two slices ahead of its wrap, so that what its figures say is still its own to mend.** The
first takes the phase's sitting and writes its reading, settling nothing: each cell slower by 5% or more, each archive
cell slower than its plain twin, and each must-pass line a cell misses, with what the last phase's sitting read there
beside it, a cell one phase slowed reading slower against the commit before P56 in every phase after. The second is the
maintainer's, taken by no unattended round and answered by no stand-in
([`go`](../../.claude/skills/go/SKILL.md), "Pick the work"): each of those cells is reworked or accepted. Rework is
slices admitted then, and these two again after them over the figures they move. The wrap follows once every cell is
settled, and sits none. *Rejected:* the sitting at the wrap, which reads a phase's figures when nothing is left of it
to rework them; the cells left to a stand-in, no record saying what a cleaner shape is worth.

**That sitting is part of the gate, and P53's the whole** ([`measurements.md`](measurements.md), "The
apparatus", "A gate holds every cell to the change"). A phase's two-build sitting against the commit before P56 takes
each gated figure whose last two-build sitting ran fifteen minutes or less, and each longer one its phase's spec names
against its own must-pass lines, named at its grilling. By P56's wrap sitting the longer ones are `long-line-resident`,
`parallel-scan-throughput`, `zstd-resident`, `parallel-peak-rss`, `gzip-first-pass` and `backfill-reread`, and three
setting figures, `purge-delay-resident`, `purge-delay` and `chunk-size`, each taken only over a range moving its
setting's parts; a figure no two-build sitting has timed is longer until one has. P53's sits every gated figure, before the release,
so each cell is read against that commit once. A longer figure found slower there is attributed by two-build sittings of
it alone at each phase's last commit. The exception ends with the arc: what a phase sits after it is P57's to settle.
**What the maintainer accepts is filed for P58**, by the slice that settles it: each cell slower by 5% or more, and
each archive cell slower than its plain twin
([`roadmap-P58-cost-of-shape-inbox.md`](roadmap-P58-cost-of-shape-inbox.md)). *Rejected:* the whole gate in every phase,
nine hours or more each; a spec naming all of its sitting's figures by judgement; a budget of hours filled cheapest first,
which moves the cut with every figure added; a one-build re-take of what is red after each unattended loop, which holds
the machine for tables the next phase's sitting publishes.

**A forecast of the tree as the arc ends is [`arc-shape-forecast.md`](arc-shape-forecast.md)**, which nothing is held to
and each phase's grilling redraws; **each wrap sits the blind read it states**, read against the first. **A name meaning
two things is renamed in the phase that touches its file**, and the house terms stay ("P53"). **A doc comment in a file
a slice touches opens by saying what its item does** ([`../process.md`](../process.md), "The decision register"), and
P53's last slice before its sitting holds the reviewers' path to it, the provider down to the line the byte sources are read through.

## P51 — A first parse shared among readers

**Inbox:** [`roadmap-P51-first-parse-inbox.md`](roadmap-P51-first-parse-inbox.md) — facts earlier phases filed for this one. Drain it when grilling this phase.

**The first read of one compressed stream, an archive's entry or a plain dump through gzip, zstd or lz4, is scanned by
several readers** while one decode goes forward, folded in file order as a plain block's pieces are ("D52"). **It owns
`KD252`**, the wait at each window's end: its fold is cut in the loop that waits (`run_region`), one scheduler for
both, which P52's pieces of several entries are to fit. A gzip entry's decode running ahead of its frontier as a gzip file's does ("D117", "D120") is its last slice,
taken only where the line below fails without it. The statistics gathered of the rows are the floor, not the inflate. **It undoes nothing D281 and D126 settled**: a stream's text is shared only where its
rows are gathered, it crosses threads once at most, the decode's state stays on one, and the metadata level, whose scan
a crossing about doubles, keeps its one reader. **A prototype is measured first**, against today's one reader at
both levels, before the design is fixed: a gzip task ahead scanning the chunk it inflated is tried first, crossing
nothing. D295 reopens at the data level, the sitting under it having read the metadata one. *Must pass*: a gzip archive of one large table parses first no slower than its `.gz` twin, past the
figure's noise and 3%; the metadata level's first passes no slower than they were; a plain dump pays nothing.

## P52 — An archive's entries read beside one another

**Inbox:** [`roadmap-P52-entries-abreast-inbox.md`](roadmap-P52-entries-abreast-inbox.md) — facts earlier phases filed for this one. Drain it when grilling this phase.

**A run spreads its readers across entries under one allowance**, work handed out in file order, each entry saved as it
closes. Unstated, a compressed archive recommends a count and an uncompressed one a probed ceiling ("D2"). Where offsets
are unset, the walk runs ahead of the readers. *Rejected*: one entry at a time, under which a zstd or lz4 archive's
first parse is one core's decode ("D295"). *Must pass*: a zstd archive of many tables gains from one worker to four,
twenty-four no worse a worker; resident stays inside the charge with thousands of entries; a plain dump pays nothing.

## P53 — An archive read wherever a dump is

**Inbox:** [`roadmap-P53-archive-reach-inbox.md`](roadmap-P53-archive-reach-inbox.md) — facts earlier phases filed for this one. Drain it when grilling this phase.

**An archive over HTTP, and one of compressed entries inside a whole-file compression**, held to the answers of a local
one, the archive layer reading its file through `ByteRangeSource`. The second, `pg_dump -Fc | gzip`, holds two decoders
a reader; one of uncompressed entries is read ("D316"). Both are sources composed, no arm added for either
([`roadmap-P50-indexed-entries.md`](roadmap-P50-indexed-entries.md), "Settled"), this phase lifting their refusals. No
figure is owed: a local unwrapped archive alone has one.

**Its last slice before its sitting is the page an outside reader starts from**, `docs/design/overview.md`: the layers from bytes to
batches, one diagram, each house term beside the field's, the compressed arms named as one decode under two drivers
("D15"), and pointers into the concept map and the register. It is held to a blind read, a reader given the page alone
saying where three features would go, and kept true by repoints. *Rejected*: the house terms renamed, each of the
field's meaning another thing in the tree; the README, the concept map and the code handed over as they are.

## P57 — Readings compared across sittings, so a few figures can be sat routinely

Specified in [`roadmap-P57-routine-sittings.md`](roadmap-P57-routine-sittings.md), taken up after P53 and grilled again
then, on what its "Open" lists.

**A sitting's readings are compared with an earlier sitting's on the same machine**, a loss past its regime's drift sat
again with two builds interleaved, so a few figures can be sat routinely and the two-build sitting is kept for the
figures that comparison flags.

## P58 — The shape read against what it costs

**Inbox:** [`roadmap-P58-cost-of-shape-inbox.md`](roadmap-P58-cost-of-shape-inbox.md) — facts earlier phases filed for this one. Drain it when grilling this phase.

**The cost of the shape the archive arc leaves is found, attributed, then closed or kept by a decision.** It opens with
what the arc filed, each cell accepted slower and each archive cell slower than its plain twin, attributing each
with an instrument, a profile pair or an instruction count, before any sitting ("Attribution is introspective; only the
gate is blind"). It then searches each workload by profile, over koji's plain dump and its archives, for what no sitting
of the arc could show: a cost already in the code before P56, or one an archive shares with its plain twin. A cause in the shape is
reworked at whatever size it has, no design being decided on what it costs to build; a cost that is kept is a `D<k>`, or
a `KD<k>` at its mechanism. It follows P57, whose routine sittings read what it changes. *Rejected:* the filed cells
alone, which hold only what moved against the commit before P56; each accepted cell an unowned `KD<k>`, which has no
mechanism to be marked at while its cause is unknown; each left in its phase's notes, where no later session is sent.

## P59 — A Fedora COPR

**Inbox:** [`roadmap-P59-fedora-copr-inbox.md`](roadmap-P59-fedora-copr-inbox.md) — facts earlier phases filed for this one. Drain it when grilling this phase.

**`pgdt` installed and updated by `dnf`, from a COPR built for x86-64 and arm64**, and then by Packit's COPR builds from
the repository. The build is Fedora's: its compiler, its glibc, its flags, crates from a vendored archive with no
network. So it is a second binary beside the one a release ships and the register times
([`decisions.md`](decisions.md), "D104"), and the phase decides what is promised of it, the profile it is built under
("D105") and the tests it runs. **The spec file is written to Fedora's packaging guidelines**, so that a package in
Fedora itself stays open; that package is not this phase's. It opens with one build in a Fedora container under a
standard builder's memory, which settles whether the profile fits. Sketched to corner-avoidance depth.

## P49 — PostgreSQL 19

**19 joins the supported majors.** Every invariant walked at it, its `*_in`
changes and the escapes of `COPY` text read against the codec and the manual's
"Where PostgreSQL majors differ", the oracle and the fixtures' routine set
extended, and `MajorFloor::NEWEST` moved, closing `KD223`. Until then a dump
from a 19 server is read as the newest supported major reads it
([`decisions.md`](decisions.md), "D282"). Sketched to corner-avoidance depth.

## P32 — The schema model: every object and property a dump declares

**pgdt's aim is to capture every object and property a dump declares**, not
the subset a typed read needs today. The preamble holds columns, types,
collations and extensions, and of a table its `INHERITS` parents, `OF` type,
`NOT NULL`s, `CHECK`s and partition bound; the map's TOC enrichment and
census name the rest without reading them ([`decisions.md`](decisions.md), "D31" and "D36").
Every valid statement — table constraints, `ALTER TABLE` in each of its forms,
indexes, `ATTACH PARTITION` — folded into one model of each object's state at
the end of the file, so a reader that wants a property finds it held. Sketched
to corner-avoidance depth; the emitter register ([`decisions.md`](decisions.md),
"D71") enumerates the same emitters, and is the candidate completeness
criterion. The facts are in [its inbox](roadmap-P32-schema-model-inbox.md).

## P34 — macOS

Shipping `pgdt` for macOS on x86-64 and arm64, which a release does not yet
([`decisions.md`](decisions.md), "D104"). **A
flagless run on macOS must size itself from what the host allows**, as on
Linux ("A default runs as fast as the allocation permits"): discovery reads
`/proc` and the cgroup tree only, so today it finds nothing there and falls to
the fixed default. The phase owns what "available memory" means on a host with
compressed memory and no cgroups, the `RT<n>` entries that rest on it, running
the suite on a Mac, and the Apple build of the C dependencies. Sketched to
corner-avoidance depth. The facts are in [its inbox](roadmap-P34-macos-inbox.md).

## P37 — Parquet export as a Parquet-native writer leaves it

**A table exported to Parquet keeps every order the dump gives it, and says
so in the files**: the dump's row order within each file, each order the parse
proved recorded as the row groups' `sorting_columns`, at the speed the scan
holds ("Project goals"). Sketched to corner-avoidance depth.

What it inherits, read off the code:

- **DataFusion's `COPY` keeps the dump's order only from one scan
  partition.** Its sink requires a single input partition (datafusion-datasource
  55.1, `sink.rs`, `DataSinkExec`), so a parallel scan's partitions merge in
  arrival order, and its demux round-robins batches across
  `minimum_parallel_output_files` open files (`write/demux.rs`,
  `row_count_demuxer`). Order costs that path the scan's
  parallelism.
- **The library already merges a parallel scan back into file order**
  (`TablePartitions::in_file_order`), which `pgdt query` reads and the
  provider does not.
- **`sorting_columns` is written only under an `ORDER BY`**
  (datafusion-datasource-parquet 55.1, `file_format.rs`,
  `create_writer_physical_plan`), and the provider declares an order only for a
  column ordered in every block and holding no NULL (`summary.rs`,
  `column_order`). So a `COPY` with no `ORDER BY` records nothing, and a sorted
  column holding NULLs cannot be recorded through it at all (`KD146`).

What it must decide:

- **The writer**: DataFusion's `COPY`, or pgdt's own over `in_file_order` and
  the `parquet` crate's writer. Decided by whether `COPY` from one partition
  is device-bound on koji, and by whether it can record what the files need.
- **Which order a file is in**: the dump's, or a key's as Spark's
  `sortWithinPartitions` leaves it; and what Spark and the other writers
  record of it — `sorting_columns`, or a table format's sort order — which is
  not yet established.
- **The orders the parse misses**, each a `KD<k>` owned here once an order
  check against the dump names it; the koji replica's heap holds another
  order (the inbox).
- **The layout** — hive partitions by month or key range, file size and naming —
  as a parameter or a convention, and where the phase sits on the concept map.

## P22 — The third tunable

**One number fans out into four consumers and has to be right for all of
them**: the worker count, the read-buffer budget, a query's batch span and now
the statistics allowance. Each of those terms has been re-fitted on its own —
`M111` the span, `M112` its floor, the allowance last — which is the tell that
the number, not any one derivation, is what is overloaded. Sketched to
corner-avoidance depth. The model as it stands was never measured or gated, so
this phase inherits an unpriced constant rather than a freshly fitted one, and
P23 is where that constant is read.

**It revises [this file](roadmap.md), "Two tunables fit pgdt to hardware:
memory and parallelism"** — that section's last clause, and nothing else about
its purpose. Until this phase is specified the rule stands as written and the
code keeps describing what is built.

What it inherits:

- **The two bands** (`crates/pgdt-io/src/memory.rs`, `margin_room`), for a
  source recommending a per-worker cost (a local one, plain or compressed): below
  `5 × (MEMORY_RESERVE − MEMORY_UNPOOLED_BOUND)`, and above the allowance whose
  ceiling is nothing, the cap binds and statistics have a floor; at and above it the ceiling binds and statistics get only the
  slack one worker's step leaves, so a **wide** host at a high `--jobs` is the
  starving case. **That band is priced** — the reading, and what it says about
  shrinking this phase, is
  [`roadmap-P22-third-tunable-inbox.md`](roadmap-P22-third-tunable-inbox.md).
- **`decisions.md`, "D83"** (the typed number bounds the process, the budget
  the pools) and **"D3"** (the reserve is a subtraction, not a fraction).

What it must decide: whether the new number is statistics-only or a second
allowance the other consumers also read; and what an unset one derives, given
that today's derivation is what every figure was taken against.

## P21 — Statistics gathered by a query

A query gathers statistics for what it already reads — the columns its filter
evaluates — where today only a parse gathers. Sketched to corner-avoidance
depth, and after the pruning consumer, which is what makes a partial gather
worth having. What it inherits:

- **Presence per group**: a pruned or stopped query reads part of a block, so a
  statistic must tell "not yet gathered" from "none available" — an all-NULL
  column's bounds — per group, where a parse gather needs it per block and column.
- **A term is not evaluated on every row** (`decisions.md`, "D54"), so a filter
  column is observed completely only where every row's field is read anyway.
- **Block sortedness and back-fill are whole-block facts**; a partly
  gathered block settles neither.
- **The replay never saves the cache**; the mapping pass does, and a
  partitioned replay saving meets "D20" and the save gate ("D62").

## P23 — Statistics coverage and the resident reserve

**Statistics stop where the account fills, and the reserve does not cover what
a run holds.** What statistics may hold resident is bounded
([`decisions.md`](decisions.md), "D85"); what is not delivered is usable
statistics for a long dump, or a price for the constant the bound is carved
from. Both gaps are measured rather than supposed — `KD33` and `KD34` — and
both were left rather than fixed because the architecture they answer to is
still moving: P21 changes who gathers, P22 changes what the number they answer
to means. Sketched to corner-avoidance depth, and after both.

What it inherits:

- **The coverage flaw is cumulative, not per-block** (`KD33`). Nothing releases
  `Term::Retained` while the pass gathers forward, so a long dump fills its
  allowance partway through and every block after it declines — statistics become a prefix, and a
  query prunes nothing over the tail. How much of a dump is covered depends on
  the box, which is the part a user cannot predict.
- **Granularity derived from the dump's length is the remedy that survives
  `D85`.** That entry rejects *coarsening to fit* because a cache would then
  depend on its container; a group size chosen from the file's size, known
  before a byte is gathered, is deterministic — the same dump yields the same
  cache on every machine — so the refusal does not reach it. The decline stays
  as the backstop for shapes the estimate gets wrong.
- **The reserve is under-covering by a measured margin** (`KD34`). The
  2026-09-16 attribution sitting read a worst remainder of 544 MiB above charge
  plus account, against `MEMORY_RESERVE`'s 384 MiB, in
  `runs/20.8-reserve-attribution-20260916-1857/readings.json`
  ([`../status/history/2026-09-16.md`](../status/history/2026-09-16.md)).
  Those readings are the platform allocator's, and the shipped binary links
  mimalloc ([`decisions.md`](decisions.md), "D13"), so this phase re-takes
  them under mimalloc on the rebuilt instrument. Its reports carry two heaps,
  mimalloc's for Rust and glibc's for C, and `run_reserve` prints each heap's
  readings but withholds its one-heap account from such a report rather than
  subtract the Rust heap from C's (`scripts/measure.py`), so the two-heap
  account is this phase's to draw. So is the fate of `reserve`'s
  `MALLOC_ARENA_MAX` mechanism leg: it was registered to read glibc's mmap
  threshold retaining block buffers, and those are mimalloc's now, the cap
  reaching only what C allocates. Both sittings taken on the shipped build
  fault the inner constant: `reserve`'s 128 MiB-block legs at four and five
  readers land over `MEMORY_UNPOOLED_BOUND`, where their `system` twins in the
  same sitting do not, and the worse leaves less of its allocation than
  `MEMORY_MARGIN_PERCENT` promises; the second, on the release image's build,
  puts each leg's worst rep over `MEMORY_RESERVE` too, in the `rule` band
  (`measurements.md`, `reserve`). A third, at `5629ecfa` and unpublished,
  holds every leg inside all three (`runs/measure-20261021T151351/`). The shortfall blocks nothing, the
  allocator's gate reading a kill alone (`measurements.md`, "The apparatus"),
  so the pallet mimalloc keeps there is this phase's, as is setting the bound
  under mimalloc; the diagnostic sitting attributed it to mimalloc
  and left its mechanism unconfirmed (`roadmap-P23-resident-reserve-inbox.md`,
  "The pallet mimalloc keeps of a 128 MiB block"). Part of that overrun was not
  the allocator's: the program held a pallet above its charge from two readers
  up on both builds, and now holds one at five readers on 128 MiB blocks alone
  (`KD111`), which this phase bills or removes.
- **A branch already taken**: a remainder growing with the statistics volume
  is billed to the query rather than reserved — `pgdt query`'s mapping pass
  carves its workers around the statistics a loaded cache holds, and its
  replay, carved once that pass has settled the table, around the settled
  table's, which the table and its plan keep (D85). Its instrument is kept —
  `instrument::statistics::statistics_loaded`, the heap a cache load hands a
  pass, which reads the first of those terms alone. It is filed for P22 as
  well, being a fourth consumer of the one number, and whichever phase runs first settles
  whether it stays billed.
- **The figures owed.** `reserve`, `rss-attribution`, `statistics-gathering`
  and `statistics-pruning` were taken on the shipped mimalloc build and
  against the reserve as it stands, so a settled constant re-takes them. `reserve`'s stated axis — a
  typed `--jobs 24` under `--memory` — is where the margin lowers only the
  budget, and on the shipped build its worst rep holds less than
  `MEMORY_RESERVE` above the resolved budget, though more than the margin
  leaves (`measurements.md`, `reserve`; `KD34`). Both statistics
  figures' inputs are owed a change as well: bare `text` is bounded bytewise
  now, so `statistics-gathering`'s control (`v_text`, `v_long_text`,
  `v_escaped`) should grow, every retained column carrying one more
  `Option<ColumnBounds>` the account charges; and `statistics-pruning`'s
  `v_category` carries bounds its fidelity guard no longer asserts absent,
  `pgdt query` still reading only its dictionary. Since `542fdfb` a
  summed column keeps an `i128` a group and every tracked column a `u64` of
  text bytes (D91).
  `statistics-gathering` now prices the whole data level, census and
  unrepresentable count beside the statistics, and what the statistics alone
  cost is a profile's share ([`measurements.md`](measurements.md), "What the
  data level costs a parse"), not a difference against an earlier sitting.
- **A default `parse` on NVMe may be CPU-bound, which is D10's reopen
  condition.** Every `scan-throughput-*` and `chunk-size` run gathers
  nothing, where the shipped `parse` gathers, and
  `statistics-gathering`'s warm data-level leg takes several times what the
  NVMe needs to deliver the same bytes (`measurements.md`,
  `statistics-gathering`, `scan-throughput-nvme`); no cold figure measures the
  default. A cold-NVMe figure of the default `parse` is this phase's first
  evidence, before D10 is re-read. The `INSERT` path meets the same condition
  at any statistics setting (`KD9`).
- **A strict parse's check holds a comparison plan per column that no account
  charges** (`gather::checker`).

## P26 — Statistics refused on their cost, reconsidered

**Statistics a gather could keep in the pass it already runs, refused because
of what keeping them costs** — CPU, memory under the statistics account
([`decisions.md`](decisions.md), "D85"; [`measurements.md`](measurements.md),
"What the data level costs a parse") or cache volume — reconsidered
together, against what each would let a query skip or answer. Sketched to
corner-avoidance depth. What it starts from:

- **A per-group bloom filter**, for equality and `IN` on an unsorted column of
  many distinct values — the one shape measured to prune nothing today
  ([`measurements.md`](measurements.md), `statistics-pruning`, the `v_smallint`
  row), and the membership a hash join's dynamic filter would test: past the
  `IN` list's limit (`hash_lookup`) or on several keys (`struct(…) IN`) a join
  prunes by its bounds alone, and an `IN` over a column with no dictionary by
  nothing.
- **A per-block distinct-count sketch**, refused as a gathered count by "D79";
  "D89" derives an exact count from complete dictionaries instead, so what is
  left is the estimate for columns whose dictionaries overflow.
- **Every other refusal the register grounds in gathering cost** — "D76"'s
  clipped head in place of a key for a bytewise value is one — swept from
  `decisions.md` when this phase is grilled.

## P44 — One embedder protocol, in the library

**The library exposes the right facts, but each front end writes its own
sequence for using them**, so P24 and P39 would make four copies. Sketched to
corner-avoidance depth. It runs before P24, whose grilling settles the
embedder surface both bindings stand on. It runs after the archive phases, so
the open it moves covers their sources. What is written twice today:

- **Planning is five calls that nothing ties together.** Each front end calls
  `Table::line_charge(read, &options)`, `Table::reader_charge(read,
  &options)` and `Table::span_charge(read, &options)`, resolves an
  `Arrangement` with the answers, then calls
  `Table::plan(read, options, &arrangement)` (`crates/pgdt/src/query.rs`,
  `crates/datafusion-pgdump/src/table.rs`). Nothing binds the first calls'
  options to the last's, and leaving out the
  first still compiles. The sequence also repeats work. `line_charge`,
  `reader_charge` and `plan` each run `plan_table` and `prune_blocks`, `held_line` prunes a fourth
  time under an allowance, and `schema`, `summary` and `divergences` each plan
  again. The candidate is a planned-query value that answers all of these from
  one resolution and is finished into `TablePartitions` by an arrangement.
  That makes D160's order a type rather than a convention.
- **Opening a complete cache, or refusing.** `Dump::opened`'s `MapIncomplete`
  drops the cache's path and whether the cache was missing or short. So
  `PgDump::open` matches `Held` itself first to word its refusal
  (`crates/datafusion-pgdump/src/dump.rs`), and then `Dump::opened` matches it
  again. P39 reads a complete cache as the provider does (D90), so it would
  copy this.
- **The session budget.** `ScanBudget`'s hold, draw and account name only
  `pgdt_io` and `pgdt_core`'s error; only `of`, `pool_limit` and `session_budget` read DataFusion
  (`crates/datafusion-pgdump/src/budget.rs`). Any embedder that runs two
  scans in one process needs the rest of it.
- **A knob has a value type but no name.** Each mode enum owns `ALL`,
  `Display` and `FromStr`. The knob's name is spelled by hand on each surface
  (flag, struct field, `pgdump.` key, `--source` suffix, remedy text), and the
  spellings have drifted. `:strings` is the only bare suffix. `use_statistics`
  has no SQL setting. A zero chunk size is refused in two different wordings
  and accepted by `ReadOptions::with_chunk_size`. A library-side name per knob
  is narrower than the `Remedy` D107 rejects, and does not reopen it.
- **The note channels' adapters.** There are six channels, deliberately
  (D59). The provider adapts them to a `DiagnosticSink` through the `Finding`s
  in `report.rs`, and `pgdt` uses the four `announce_*` functions in
  `query.rs`. These adapters
  are what a third embedder would copy.

What it must also decide:

- **Who owns the runtime.** The opens, `Table::settle` and `map_file` are
  `async`, and the last two, with a source's `hint_cancellation`, take a `tokio_util` `CancellationToken`. The
  only synchronous offering, `BlockingTableIter`, builds a runtime per
  iterator, covers the stream but not the open, and has one test as its only
  user. A `pgrx` backend is one thread, and `pyo3` needs an answer too. P24's
  inbox holds cancellation and lifetimes, but not this.
- **What the embedder test pins.** It defines the 1.0 surface ("Pre-1.0: no
  compatibility obligations"), yet it touches no `Table::settle`,
  `TablePartitions::under`, plan's or column's notes, `divergences` or non-default mode.
  Setting a mode names `pgdt_codec` and `pgdt_model` types that `pgdt_query`
  does not re-export, so an embedder doing so names seven crates.

## P24 — Python bindings

Python bindings over the library, likely through `pyo3`, as a new workspace
member, sketched to corner-avoidance depth: the surface the library presents
an embedder, which `datafusion-pgdump` is the first to use, is what this phase
presents, and what concerns Python alone is in [its
inbox](roadmap-P24-python-inbox.md).

## P45 — One resolved PostgreSQL type

**A declared type is resolved into parallel projections, and each consumer
dispatches on a different one.** Decode and render dispatch on
`(NestedPlan, DataType)`, order keys on `CompareKind`, and the strict parse on
`ComparisonPlan` or else a text grammar. The unrepresentable test dispatches
on a private `Leaf` recovered from the Arrow type and the plan (`unrepresentable.rs`,
`Leaf::of`), which falls to `Leaf::Held` for any type it does not list. Seven
walks re-read the declared string — `resolve_walk`, `comparison_walk`,
`extension_for`, `text_grammar`, `unread`/`domains_beneath`,
`domain_not_null`/`typdelim`, `bare_number`'s — and comments keep them in step. Adding a scalar
type touches a match arm in each consumer. Sketched to corner-avoidance depth.

**Why it is a phase, and why it comes before P39.** The Future item
"caller-supplied type mapping" breaks "the Arrow type implies the PostgreSQL
type" at the batch builder and at `Leaf::of`. P39 wants a column's type and
its comparison with no Arrow at all. Today the only place that joins column,
DDL and comparison is `resolve_columns`, which always builds an Arrow schema.
The candidate is one walk producing one resolved type, from which the Arrow
type, the comparison plan, the literal form and the strict grammar are each
read. `CompareKind` is most of that value already.

What it inherits:

- **D40 and D43 rule on the projections, not on a value both are read from.**
  D40 fuses `builtin_scalar`'s two answers, and D43 refuses widening its tuple.
  The grilling reads both before choosing a shape.
- **The row path stays a closed-enum match**, with no dynamic dispatch added,
  and `field_key`, the slice reader the order key and the row filter read
  with (P40), keeps a monomorphic entry. Scalar keying has six entry points for two
  real parameters (`order_key`, `field_key`, `read_key`, `literal_key`,
  `special_order_key`, `ValueKey`), and only `nested_key` and `ValueKey`'s
  private `read` take a `Side`. They
  are collapsed only as far as `--count-pair` allows (D108).
- **Three codec duplications it removes.** `json` is identified by
  `ComparisonDivergence::AsText` at six sites, so a second type given that
  divergence would be strict-parsed as JSON. `nested_key`
  (`value/nested/key.rs`) and `checked_key` (`grammar/walk.rs`) are one
  recursion, differing in error type and leaf call and in what each does at an
  array's delimiter and at a position with no comparison. And the names a
  newcomer trips on: `ResolvedColumn::plan()` returns a `NestedPlan` with a
  `Scalar` variant, three unrelated types are named `ArrayShape`, and
  `ComparisonPlan::Nested(NestedCompare)` sits beside `NestedPlan`.

## P39 — PostgreSQL as a front end

A PostgreSQL extension, built with `pgrx` as a new workspace member, that lets
the server query a parsed dump's tables and plan with the map's statistics, as
`datafusion-pgdump` lets DataFusion. Sketched to corner-avoidance depth. The
likely shape is a foreign data wrapper, whose callbacks the DataFusion
adapter's parts map onto: `IMPORT FOREIGN SCHEMA` the catalog, the size and
path estimates the statistics, pushed-down quals the filter, an upper-relation
path an aggregate the statistics answer, a parallel-aware scan the partitioned
replay. It reads a complete cache and never maps, as the provider does
([`decisions.md`](decisions.md), "D90"). It follows P24, whose grilling settles
the embedder surface both bindings stand on.

What makes it more than a third adapter is that its front end is the dump's
source. The comparison semantics is PostgreSQL's, so a pruned block is rows
the server would have kept unless the library proves otherwise; a field's text
is the input to the type's own `*_in`, so values need not pass through Arrow
("A literal is guaranteed in `*_out`'s form and never read past `*_in`'s");
and a backend is one thread, which alone may call the server. Its crate is an
`unsafe` root (D27), and its artifact a library per PostgreSQL major beside
D104's binary. What current work could foreclose is in [its
inbox](roadmap-P39-postgres-extension-inbox.md).

## P40 — Every reader streams

**A parse holds nothing that grows with any field**, in every spelling
PostgreSQL's `*_in` reads, so a parse runs under a `--memory` below a long
line whose long field is a scalar an order key or a query's batch reads: a
number, a datetime, an `interval`, a network address, or a container of one,
and a cold query's census holds no counted container of a column it never
reads. A parse streams only the types a dump's long fields hold and collects
such a scalar's text, and such a container's field, whole, drawing it from the
ledger ([`decisions.md`](decisions.md), "D138", "D144"). It is wanted only when a dump needs it, and what
that dump is decides its scope. Its first question is the hot path's: a push
machine in place of the slice reader `field_key` and the batch's `append_typed` read with was
measured to cost every short value. Sketched to corner-avoidance depth. The
facts are in [its inbox](roadmap-P40-every-reader-streams-inbox.md).

## P46 — One major per dump

**A dump is read as one major reads it**: its server's, the newest supported
where that is unknown or newer, or one the reader names
([`decisions.md`](decisions.md), "D282"). What is built reads over a set of
majors instead, every supported one or those from a floor (D186), the floor
deciding an escape string's `\v` alone and every other spelling two majors read
differently decided on its own (`KD224`). This phase replaces the set with the
one major — the option and its surfaces, the field inputs, the strict check,
the literal ceiling, the manual's "Where PostgreSQL majors differ" — and settles
what a map and its cache keep when two majors read one run differently.
Sketched to corner-avoidance depth. The instances are in
[its inbox](roadmap-P46-major-alignment-inbox.md).

## Out-of-band work

Not every change is a phase. Work that belongs to none — a CLI ergonomics
change, a defect fix that changes no decision — takes an `M<k>` and a row in
the standing ledger, **[`out-of-band.md`](../status/out-of-band.md)**, which holds the
admission rule, the allocation rules, the watermark saying which numbers are
spent, and the rows still outstanding. `M<k>` numbers work like `P<k>`:
allocated on discovery, never reused, and struck at each keystone.

**It is its own file rather than a section here.** The ledger grows
monotonically between keystones while this index does not, and a register read
only as far as somebody's window reaches is one that reissues a number already
spoken for — which is the one failure the allocation rules cannot absorb. The
rows are also a work queue, read by the unattended loop
([`.claude/skills/go/SKILL.md`](../../.claude/skills/go/SKILL.md)), so an
unread tail is unstarted work as well as a spent number.

## Future — wanted, unscheduled

Work we intend to do without committing it to a phase. An item moves out of
this section when it acquires a phase number, not when it acquires a design.

**This section is iterated through once the product is feature-complete**, so
it is where an option surfaced mid-phase and deliberately not taken belongs —
including a *cheaper alternative* to an item already here, which is recorded
inside that item rather than as a second one. It survives a keystone untouched:
no phase doc holds it, and nothing but acquiring a phase number takes an item
out. An option left only in a phase spec or a slice notes doc does not survive,
which is what makes the difference worth minding at the moment one is found.

- **A parcel cache whose retention floor tracks the reader count.**
  `BufferPool::slots` clamps the parcel pool at `POOL_DEPTH` or the readers still reading, whichever is more, so the
  cache holds up to four *parcels* however few readers there are — at 128 MiB
  blocks that is roughly 512 MiB a compressed scan must be charged before it
  may decode a block at all, which is most of a small container and is what
  sends such a scan through the streaming decoder there (`decisions.md`, "I/O, memory and parallelism"). A floor that followed the count instead would charge far less at
  one and two readers. Reworking a pool's sizing rule needs evidence the
  charge's account does not produce. **The charge bills the pool honestly
  already** — a reader holds one parcel and the pool retains
  `(POOL_DEPTH.max(jobs) − 1) × parcel` beside it, which no per-reader term
  carries ([2026-09-12](../status/history/2026-09-12.md), "The charge
  over-bills the pool floor at every count"), and `pgdt_io::WorkerMemory` is the
  shape that bills it ([`decisions.md`](decisions.md), "I/O, memory and parallelism").
  That charge is not this item: the item is whether the floor should follow the
  count at all — and billing it is what makes the question answerable, the
  decline it widens now being the honest one. The cheap half of it — whether the
  floor buys anything at all below `POOL_DEPTH` readers — is a reading, not a
  design, and one probe bears on it without answering it. At a 512 MiB limit on
  koji's block size, a `runs/` probe swept the reader count by varying the
  reserve alone: four readers was 1.66× the streaming fallback and three 1.31×,
  but two readers was 6% slower than declining and one reader 3% slower
  ([2026-09-11](../status/history/2026-09-11.md), "`19.16` lands: 384 MiB").
  **It timed an arrangement that no longer ships**: there a one-reader parcel path
  held about 63 MiB, its budget leaving the parcel pool two slots, where the
  shipped charge counts all four ([`measurements.md`](measurements.md),
  "What a scan holds above the budget it was given"), and no reading times the
  shipped arrangement. One file, one limit and a probe rather than a figure; what
  is left is whether a count-tracking floor would put a third reader inside
  allocations that today get none.

- **A finished cache made smaller in place.** A cache is made at its share, and lowering `--checkpoint-budget`
  after shrinks nothing, a smaller one being another parse ([`decisions.md`](decisions.md), "D319"). A checkpoint
  left out stays in the index as its parcel start ("D320"), which is all that would remain of a kept one whose window
  was dropped, so a command thinning a cache is possible. Nothing of it is designed. What it needs grilling for:
  whether the index left is one a pass at the lower share would have made ("D128"), and how the bytes are reclaimed,
  windows being written once and none moved ("D114"). The maintainer finds it of interest and has scheduled none of it.

- **A "safe mode" that deliberately under-fills a stated allocation.** The
  defaults fill a discovered cgroup limit, on the reasoning that a limit is
  somebody saying what pgdt may have. That is wrong for an operator who knows
  they *share* the cgroup — a sidecar in the same pod, two pgdt invocations in
  one container — and who would rather take a fraction of the allocation than
  all of it. The obvious shape is a flag taking the same half-of-available
  fraction the no-limit path already caps at and applying it to the discovered
  limit instead. What needs grilling before it is written is what it composes
  with rather than the number: `--memory` stated explicitly, the
  reserve, and the below-floor path, which is where a fraction of a small
  allocation lands immediately. Reasoning:
  [2026-09-09](../status/history/2026-09-09.md), "Fast by default, and the
  no-limit cap".

- **The `POOL_MAX_BYTES` cap on the plain partition product, lifted, so a
  raised `--chunk-size` keeps its multiple.** `interior::scan_partition` reads a
  plain piece a chunk at a time (`pgdt_io::PartitionRead`), so the plain source is
  single-unit, every chunk-sized buffer a worker takes is pooled, and no partition-length
  buffer is allocated for an arena to retain — a probe on the build that
  introduced the chunked read put that at 9.4 MiB at `--jobs 24` against 209.2
  ([`decisions.md`](decisions.md), "D52"). What is left is
  the cap. Its reason was to bound the allocation a raised `--chunk-size` would
  make, and no such allocation exists;
  with the cap still in place a partition is one chunk at `--chunk-size 8m` and
  above, which hands back the 100% tail re-read `source::local::PLAIN_PARTITION_CHUNKS`
  exists to cap. Lifting it is one expression, and it is here rather than taken
  along with the read shape because it widens the *cut* at large stated chunks
  and nothing has measured that — a wider cut was measured to cost throughput
  at the compressed default
  ([`../status/history/2026-09-11.md`](../status/history/2026-09-11.md),
  "`19.20`: the cut width stays at one unit"), which is a different mechanism
  but the same question asked of the same number
  ([`decisions.md`](decisions.md), "D8"). It wants a reading at `--chunk-size 2m`/`4m`/`8m`
  before it lands, not a spec. **It moves no charge**: a plain reader is
  billed the one chunk it holds, sized apart from the piece (same entry).

- **TOC attribution across an intervening statement, so `--disable-triggers`
  dumps stay attributed.** I31 puts `ALTER TABLE … DISABLE TRIGGER ALL;` — and
  a `SET SESSION AUTHORIZATION DEFAULT;` ahead of the first entry — between a
  `-- Data for Name:` block and its data, and no data span in such a file
  carries a TOC entry as a result (deficiency `KD1`). Not a
  correctness hazard and opt-in, which is why it is here rather than scheduled.
  Three coordinated changes: the `Data for` comment must absorb into
  `Mode::Statement`, `push_statement_span`'s `Framing` veto must not eat an
  owned `toc`, and `on_copy_start`'s `Mode::Idle` arm must inherit
  `governing_toc`. The third is why this is a graded slice rather than
  out-of-band work — `decisions.md` states `governing_toc`'s inheritance as
  a decision. The fixture half is there, `edge_cases`' `disable-triggers` (`--data-only
  --disable-triggers`), which by I31's scope limit is the only combination that
  emits anything.

- **Collation-aware comparison: the `S`-irrelevant set widened, then the
  remainder deferred to an environment.** Call the server that wrote the dump
  `S` and the environment pgdt runs in `E`. A column that states a collation
  other than `C`/`POSIX`, or whose database does, is ordered bytewise today, so `<`/`>` can return a row set
  the server would not (deficiency `KD7`). The partition that shapes the fix is
  exhaustive, which is why it is two increments and not a queue of collations:

  **The `S`-irrelevant half is exact and needs no environment.** A collation
  whose ordering reduces to `memcmp` is right on every server, whatever its
  libc, ICU, platform or major (I43). Today the register resolves two stated
  names, `C` and `POSIX` — plus `name`, which reaches the same verdict through
  its type's default rather than through a clause — where I43's set also holds
  `ucs_basic`, anything the file declares under the **builtin** provider,
  whose provider `pg_dump` writes verbatim (I42), and a database created on it, whose
  provider is read (I114). Widening it is a parser over `CREATE COLLATION` and a
  register arm — no FFI, no environment, no conditional — and each column it
  reaches moves from an advisory divergence to an exact answer. This is where
  the increment starts, and it is worth landing even if the second half never
  is.

  **The `S`-relevant remainder cannot be closed from the file, at any price.**
  A plain dump carries a collation's name and never its version (I32, I42), and
  the ordering *is* a function of that version — measured, not supposed: ICU 70
  → 76 moves 3.0% of a broad Unicode corpus, and the same locale name under ICU
  versus glibc moves 5,796 of 5,998 strings. So bundling rules for `en_US.utf8`
  is not a cheaper approximation of this work, it is a different and wrong
  answer: it would be a snapshot of one glibc's tables presented with no sign
  that it is one. There is no third source. Either pgdt answers bytewise and
  registers the divergence, as it does now, or it **delegates to a provider in
  `E`** — the same libc and ICU the server would call — and states which one it
  used.

  **Deferral makes the conditional the user's to discharge, which is the whole
  move.** pgdt cannot know `S`'s provider version; a user who owns `S` usually
  can, and can run pgdt in an environment that matches it. That is a recourse
  they can execute — matching an *image* is cheap where restoring the dump into
  a real server is exactly the cost pgdt exists to avoid — and it is the same
  shape as `--database` resolving an ambiguity this build refuses to guess.
  It transitively reaches every collation, ICU included, without pgdt carrying
  a single collation rule. What it does not do is close `KD7` absolutely: the
  verdict such a comparison earns is *agrees with a server*, conditional on the
  provider matching, never the unqualified *agrees, on every server* that the
  `S`-irrelevant set earns. Two things make that honest rather than hopeful —
  `ucol_getVersion()` reproduces `pg_collation.collversion` exactly, so pgdt can
  report the version it computed under, and pgdt can name what a user must
  match.

  **The feasibility is demonstrated, not assumed**, by a spike outside this
  repo (`pgcollate`; see `CLAUDE.local.md` for the path). A zero-dependency Rust
  binary, built once, reproduced real `ORDER BY` byte for byte across seven
  container environments — PG 13–18, glibc and musl, ICU 70/76/78 — over a
  5,998-string corpus for six collations each, with zero mismatches. Its
  constraints, which any spec here inherits: ICU must be `dlopen`'d and its
  symbols are version-suffixed, so the `postgres` binary's own ELF `DT_NEEDED`
  is what names the right soname; a fully static build is foreclosed, which
  costs this project nothing since it already ships glibc-only; the `varstr_cmp`
  tie-break is load-bearing; and `=` is not `cmp() == 0`, since `texteq` never
  consults the collation for a deterministic collation.

  **Unscheduled, and additive to what exists.** Nothing in the current register
  is shaped against this — new arms split
  `ComparisonDivergence::NonBytewiseCollation` and `DatabaseCollation` additively, and a collator would
  ride in `ComparisonPlan`, which is already per-column and already carries two
  per-column facts. Its **prerequisite is already met**: nothing can defer to a
  collation it has not read out of the preamble, and the declared collation is
  read ([`decisions.md`](decisions.md), "D36" and "D301"). It acquires a phase number when it acquires a design, and that
  grilling is unblocked. Reasoning and evidence:
  [`../status/history/2026-09-01.md`](../status/history/2026-09-01.md),
  "Collation splits by whether the answer depends on the source server".

- **CSV-format `COPY` blocks, as part of alternate-format support, post-1.0.**
  `pg_dump` has no CSV mode at all (I13), but `psql` writes `COPY ... WITH
  (FORMAT csv)` and that is valid PostgreSQL, so it is inside the input
  contract — just not built. What it costs is a second field decoder with its
  own quoting rules, plus the fixtures to pin it, and `copy.rs`'s independence
  from its byte source ("Four decisions that keep later phases additive") is
  what makes it a variant rather than a rework. Not to be confused with
  `--format`, which names the archive container.

- **A dump in an encoding other than UTF-8.** A plain dump's `SET
  client_encoding` may name any server encoding, and such a file is valid
  PostgreSQL; field decoding validates UTF-8 and fails loudly on anything else
  (the compatibility matrix,
  [`pg-dump-compatibility.md`](pg-dump-compatibility.md)). Reading one means transcoding every field, or teaching
  every decoder an encoding, so it is its own work rather than the `INSERT`
  reader's.

- **Views read as DataFusion views.** A dump's `CREATE VIEW` registered so
  the view is queried under its name: a PostgreSQL SQL body read by
  DataFusion's planner, with what it calls — `time_bucket` and the other
  functions a TimescaleDB continuous aggregate's view names — reached or
  refused. pgdt reads a continuous aggregate's rows only as
  its materialization hypertable's and identifies the aggregate in
  `pgdt info`.

- **Compressed TimescaleDB chunks, decoded from a clean room.** A compressed
  chunk's rows are base64 codec batches in another relation, and pgdt refuses
  them (D137). The codecs are Timescale License source (`tsl/src/compression/`), so a
  decoder in this Apache-2.0 tree is written only in a clean room: its spec
  from the TimescaleDB binary's observed output — fixtures generated under the
  TSL's internal use — and published papers, its implementer never reading
  `tsl/`, and Timescale's US 10,936,562 cleared before the item takes a phase.
  The survey behind D137, machine-local at
  `runs/p38-timescaledb-survey/report.md`, read `tsl/` and is no spec for it.
  Its oracle is D130's: the restored server decompresses.

- **Rows routed to their partitions.** A `--load-via-partition-root` dump
  writes each partition's rows through its root, and a restore routes each to
  the partition whose bound admits it, comparing the partition key under its
  operator classes and collations (I86). Evaluating bounds so would let a
  partition read under its own name, and a partitioned table below the root
  read with its descendants, which pgdt refuses (`KD158`).

- **Caller-supplied type mapping.** Let a caller override the
  PostgreSQL-type→Arrow-type resolution: per column, per declared type, or
  wholesale. Two uses, and the second is the important one. It lets a caller who
  distrusts our mapping substitute their own; and it lets a caller **pin a
  schema** against the drift that progressive type coverage otherwise causes, by mapping everything to a string type and getting the unparsed
  values, CSV-style. That makes it the mitigation named under "Pre-1.0" above.
  `SchemaMode::Strings` is the crude version of this that ships today.

- **The shape-general array representation, as a selectable alternative.**
  `Struct{dims: List<Int32>, lbounds: List<Int32>, elements: List<T>}` is
  lossless for every array PostgreSQL can produce — any dimensionality, any
  lower bound, varying freely from row to row — where the `List<T>` that ships
  today, nested to a column's one depth, covers only the uniform case and degrades the
  rest to `Utf8View`
  ([`decisions.md`](decisions.md), "D35"). `List<T>` was chosen on koji-shaped evidence: short,
  uniform, one-dimensional arrays, where the struct costs +16 bytes per row and
  the loss of `List` as the signal every generic Arrow consumer reads as "this
  is an array". **A schema of matrices or scientific data inverts that
  arithmetic**, and those users should get the struct rather than a string. So
  this is a *knob*, not a replacement: the caller selects which representation
  an array column resolves to. It belongs beside **caller-supplied type
  mapping** above, which is the same knob at a different granularity, and
  adding it breaks nothing — it only ever changes columns that are `Utf8View`
  today, or a shape the caller has told us to represent differently.

- **A built-in type with no reader, read by its own grammar.** `tsvector`,
  `tsquery`, `pg_lsn`, `jsonpath`, `tid`, `oidvector`, `pg_snapshot` and
  `txid_snapshot` are held as no type, so a `strict` parse checks nothing of
  them although each `*_in` reads the field alone; the strict promise excludes
  them by scope ("A literal is guaranteed in `*_out`'s form and never read past
  `*_in`'s"). Each leaves the exclusion by a port of its `*_in` and an
  invariant, as `json`, `bit` and the geometric types did, and a reader of its
  own is what a filter on it would need besides. Reasoning:
  [2026-10-04](../status/history/2026-10-04.md), "A built-in type with no
  reader is outside the strict promise by scope".

- **A diagnostic for a brace run past `MAXDIM`.** `array_out` cannot emit more
  than 6 leading braces (I25), so a longer run means the file is not `pg_dump`
  output — hand-edited, concatenated, or damaged. The census records it and
  resolution deliberately declines to treat it as evidence, so the column keeps
  its optimistic type and the row surfaces when something reads it, as an
  ordinary `Error::FieldDecode`, the decoder reading no deeper than `MAXDIM`.
  Nothing reports it at *scan* time, so a file nobody queries that column of
  stays silently damaged. The file-level `Diagnostic`
  channel is where this belongs; it is unscheduled because no fixture produces
  the shape.

- **A per-path shape census, so nested arrays get the same treatment as
  top-level ones.** The census records a shape per *column*, which fixes
  a top-level array column's dimensionality exactly and leaves an array
  *inside* a composite (or inside another array's element type) on the
  optimistic path permanently: its shape has nowhere to be recorded, so a
  multi-dimensional or `[lb:ub]`-decorated value there stays a hard
  `FieldDecode` even after `pgdt parse`
  ([`decisions.md`](decisions.md), "D35"). Keying the census by a *path* within the column
  rather than by the column closes that, at the cost of a bigger cache record
  and a per-path walk. Deferred on frequency — a composite with a
  multi-dimensional array field is rare even by that phase's standards — and it
  is purely additive whenever it lands: it only ever converts a hard error into
  a resolved type, so nothing that works before it works differently after.

- **Let a live scan emit rows again, by carrying the map in the resume token.**
  Map-building is separate from row emission
  ([`decisions.md`](decisions.md), "D48"), which costs a second read of the queried block: once to find its extent, once to emit its rows. The
  interleaved form can be recovered without reintroducing the unmapped hole
  that motivated the split, because `ResumeToken` is opaque and valid only
  within the producing process — so it can carry the live segment's in-flight
  spans and its open `CopyStart`, and a resumed stream can splice them in
  rather than re-deriving them. Deliberately deferred: it is an optimization
  over a query path still being iterated on, and it should be revisited once
  the feature set is settled rather than designed around now.

- **A public-surface sweep at feature-completeness.** The library's public
  surface is tightened once, when the feature set is complete, rather than piecemeal as each
  phase finds something it does not use. Known candidates:
  `TableStream::batch_position`, which exists for a merge into file
  order; whether an embedder may implement a source at all, `Ownerless`
  and `wrap` being its doors to an `OwnedSource` and `ByteRangeSource` unsealed
  until then, every type the trait's signatures name becoming a promise with
  it, and closing the door later breaking an embedder where opening it does
  not; and if it may, whether `pgdt-io` re-exports `bytes::Bytes`,
  which `ByteRangeSource::read_range` names in its signature so that an
  embedder implementing a source must depend on `bytes` in step with us.

- **One pass over CLI output, help text included.** Taken as a whole rather
  than fixed page by page. No candidate is known at present.

- **Attach-time parse in `pgdt sql`.** Building a missing cache from inside
  the SQL shell instead of refusing and naming `pgdt parse`. It wants `pgdt`'s
  parse configuration — parallelism and memory discovery, the interrupt guard,
  the status output — moved into the library first, so that `parse` and `sql`
  parse alike (`decisions.md`, "D90").

- **An allocator-contention figure for a capped arena count.** Parallel `.xz` throughput under `MALLOC_ARENA_MAX=2` against uncapped — the price no figure takes, and what would reopen the in-binary cap `decisions.md`, "D13" refuses.

- **Group sizing from the header for a table of fixed-width columns.** Where
  every column's text form has a bounded width, the `COPY` header bounds a
  row's width before the first row, so a block could be sized without waiting
  for its end — its in-flight statistics at the final size from the start. The
  general rule sizes by rows per group at a block's end
  (`crates/pgdt-mapping/src/statistics/density.rs`), because `varchar` and its
  kin leave a header silent on width; this is the cheaper case beside it.

- **`RESET` for a provider's session settings, upstream.** It waits on
  DataFusion ([`../status/upstream.md`](../status/upstream.md), "UF3"), and is
  taken at the pin that carries the fix, beside `SET pgdump.memory = 0` rather
  than in place of it.

- **Column opt-in at the data level, reconsidered.** `--statistics-level`
  keeps `metadata,<table>.<column>=data`, which censuses and counts the whole
  table while gathering one column's statistics, because it serves wide
  tables; whether it earns its place against "data means every column" is
  weighed before 1.0. The evidence it wants is a data-level `parse` of a wide
  table with one column opted in against every column, read as a gate for that
  choice, never subtracted to price the census. It is also a user's lever on the
  statistics volume P23 bounds.

- **The `xz-seek` CLI addressing a tar member by name.** `xz-seek FILE START
  [STOP]` with a member path, the range relative to the member's bytes, and a
  member index persisted beside the seek table in the sidecar. Three things
  are settled ahead of it: `-t` and `-l` are `xz`'s `--test` and `--list`, so
  under the flags-follow-`xz` rule ([`decisions.md`](decisions.md), "D259")
  the member path takes another letter or none; the positional arity is fixed
  at three, so the path arrives as an option with a value and never competes
  with `STOP`, and a mode taking no range refuses one rather than ignoring it;
  and the sidecar is the CLI's flat envelope (same file, "D262"), so a member
  index is one more top-level key and a version bump, an old reader erroring
  on it and a present but unusable index never silently re-walked. A member
  index is per member, so its JSON cost is its own arithmetic, not the seek
  table's. Its oracle is `tar -x`, not `xz -dc`.
