# The CLI

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. `pgdt`'s commands: what `info` never does, the save
throttle and interrupt handling, how `--jobs` and `--memory` are announced, byte-identical output, and `--json`'s shape.
`crates/pgdt`.

### D61 `info` never scans
The surprise is that a scan happened at all; `parse` scans ahead, a `query` maps only what the cache lacks (D48), and
`--preamble-only` hangs off `parse`. It reports the cache through `CacheMode::open`, or `OfflineCache` with no source,
never a `pgdt_query::Dump`, which holds no partial map, container or envelope. Rejected: a scanning fallback;
`--no-scan`; a `Dump` where the cache is complete, a second path for one cache.

### D62 The save throttle is a ratio, and the map is appended to whatever it says
A save is skipped until `K` times the last one's duration has passed since: a ratio bounds overhead everywhere, with no
interval to tune. The map is apart: each `COPY` block's or `INSERT` run's close appends the spans it completed
(`forward::splice`), so mapping goes as the block count, cached or not, and an interrupt banks every block closed, bar
one where the file ends or may. A close at the file's end appends and saves nothing: a map reaching it is complete, and
the end-of-file path alone makes one, its text attached and the watch finished. Rejected: a save every N seconds or
bytes; the map rebuilt whole from the builder's spans where the gate opens, a gate a cheap save, or none under `--cache
none`, leaves open at nearly every block, so quadratic; rebuilds on their own throttle, the quadratic kept and a second
gate. Evidence: `per-block-quadratic`, `map-only`, `an_interrupt_banks_every_block_that_closed`,
`the_map_tiles_after_every_close`, `a_read_dropped_past_a_close_ending_the_file_leaves_the_map_short_of_it`.

### D63 The interrupt flag is read at both extremes; resume is the default
Per chunk and at every completed block, since neither alone bounds the response. A resumed scan is span-identical to a
straight-through one, which is what makes an interrupted `parse` saved work. Rejected: `select!` over `ctrl_c` (drops
the map); a `--restart` flag.

### D64 An omitted `--jobs` asks the source; provenance is the CLI's fact
Absence recommends (the source's `default_workers`), a stated count is never lowered at resolution, zero is refused;
whether a count was typed or found rides the `Arrangement` (`recommended_jobs`), never `Parallelism`, which every pool
reads. The CLI announces flags and limit before the open, the arrangement after; a pass says what it did as it does it.
An index build is announced by its source: at `info` where its cost is the scan's, at `warn` before one beyond it (a
fetched `.xz` walk). `scan arrangement` corrects the count, a ceiling never as `jobs=`,
by what is the run's: the budget, where some budget seats another reader the stream has a piece for, else the source;
and the run's bill at a count typed (`Arrangement::most_budget`). What is one table's goes unsaid: an entry's few
pieces, rows a gathering run passes, a first read past the run's own first pass. A probe's widths are `scan
complete`'s (D201). Rejected: the source named for a block the budget does not hold; a line a table; `pgdt` saying a
pass's lines.

### D66 Typed output is what `pg_dump` writes under UTC, `hex` and `extra_float_digits = 3`, byte for byte, but for a value its type cannot hold
Every value renders back to its `*_out` text under those settings, which is what `pg_dump` wrote under them (I4) and
what strings mode prints — a hand-written spelling `*_out` never writes rendering as `*_out` would — but one its type
cannot hold, NULL in the null mode (D98), and a float a halfway case spells otherwise (`KD255`, `KD277`). Under others
it is the same value respelled: a `timestamptz` its instant at `+00`, Arrow's keeping no offset; an `escape` `bytea`
`hex` (I56), which `byteain` reads alike; a float its shortest spelling. One contradicting its type is `FieldDecode`
naming the strings schema mode, never a null. Rejected: Arrow's display; a `bytea`'s form or a `timestamptz`'s offset
kept per database or flagged, read by no comparison.

### D67 `--json` is the internal struct; a flag's help is its doc comment
The cache file, keyed by block, no version of its own, compact and streamed: a script sums its own rollup, a table
spanning blocks (I2) with no merge rule but statistics' sums, the listing's alone. `--detail` adds what grows with the
data and few scripts read: group statistics, run checkpoints, archive entries' places, the compression index. Without it
their keys are absent, `null` being the cache's "none". Coverage is one line at the top, nothing below qualified. No
`help` attributes but `sql`'s, upstream's style; a page is held to its width, its indent and a help for each flag.
`sql --source`'s value name is `[NAME=]SOURCE[:SUFFIX]...`, its paragraph naming each suffix, as `query --filter`'s
keeps its grammar. Rejected: a snapshot of each page, a tautology; `null` for what is left out; `long_help` per flag; a
rollup; a value name spelling every suffix (past the page: an embedder's `Args` without `next_line_help` prints help a
word to a line); `OPTION` for `SUFFIX`, which `STORED AS PGDUMP`'s `OPTIONS` means.

### D200 `PGDT_LOG` filters the status output by target; the probe's laps are read through it
The status output admits `tracing_subscriber`'s `Targets` directives from `PGDT_LOG` over `INFO`, a default level it
states replacing it, so one variable raises or lowers a directive's targets, or all; the interior split's probe says
each lap it reads (D201) at `debug` under `pgdt::probe`: its width, pieces, bytes, duration and whether it closes its
block. So the shipped build, the one a figure times, measures what a width delivers a lap at a time, and a dependency's
events are a directive away. Rejected: an `introspect` build's count, never timed; timing from the harness, which sees
whole runs and no lap; the events at `info`, a line a lap on every parse; a variable naming the probe alone, a switch
per instrument; a hidden flag, which a wrapper owning a run's environment and not its argv cannot reach; refusing a
stated default, so it only raises. A verbosity flag stays unallocated. Code: `pgdt`'s `status_filter`,
`interior/width.rs`. Evidence: `status_output.rs`, `pgdt-mapping`'s `tests/probe.rs`.
