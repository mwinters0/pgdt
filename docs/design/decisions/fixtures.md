# Fixtures and tests (`scripts/`, `fixtures/`)

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. How the suite knows it agrees with PostgreSQL: real
`pg_dump` fixtures on a pinned image, oracles and registers generated out of their producers, round trips, the
unrepresentable extremes, and how a hot-path change is priced. `scripts/`, `fixtures/`, each crate's `tests/`.

### D69 Fixtures are real `pg_dump` output on a pinned glibc image family
`postgres:<major>.<minor>-trixie`, exact minor, never `-alpine`: musl's `strcoll` is `strcmp`, so every text answer
would be the `C` answer. Five things move on regeneration (`\restrict`, `now()`, `--verbose` timestamps, an archive's
creation time, OID drift) and nothing may assert on them. An archive, of any format, is held to a plain dump of its own
load, its **twin**, by every table's bytes as it is written (`twin_problems`) and in the suite after, so a pair off two
loads whose rows hold a time or an OID is refused. Rejected: a `pg_restore` of it as the twin, two readings of one
writer. Evidence: `test_each_table_is_its_plain_twin_s_byte_for_byte`.

### D71 Agreement with PostgreSQL and `pg_dump`'s forms are generated checks, read out of their producers and joined by existence
"Agrees with PostgreSQL" is the fixture servers' own answers, committed per major (`comparison_oracle.py`,
`value_oracle.py`), never written by hand; one semantics, the newest major's, serves all (I35). A register is read out
of its producer's source, a `match` being no data and the upstream checkouts machine-local (`emitter_register.py
--extract` commits what the join reads), and joined by existence, an arm in an oracle case, a literal in a fixture of
its major, never by branch coverage. An exemption names what the check resolves, never "not read", the map tiling every
byte; a fixture exposing a `KD<k>` is held failing until its fix (`known_failures.rs`). Rejected: a C parser; a cross
product of session settings; a `DO` block testing the version in place of a sidecar file.

### D73 Round trips, asserted shapes, and a signal tripped at a chosen point
`Typed` against `Strings` over a fixture and `encode(decode(raw))` against on-disk bytes hold that render inverts
decode; that decode is right is the value oracle's (`value_oracle.rs`). Boundary values are unit tests;
`v_box_domain_array` (I22), where the round trip is blind, is pinned directly. A shape under test is asserted
(`is_seekable()`, a stated `--jobs`), never assumed. No test races a signal or a scheduler: it trips or sequences the
event at a chosen point (`CancelsPast`, `a_lifted_frontier_takes_the_reaches_its_tasks_decoded`), and koji covers the
real scale.

### D102 The unrepresentable category is read off hand-written extremes through DataFusion's own path, never listed
Which values an Arrow type cannot hold is read, never listed: `types`' `t_extremes` and `t_extremes_nested` hold
PostgreSQL's least, greatest and special values of each arm mapping to a type other than `Utf8View`, by hand, PostgreSQL
keeping no catalog of them; each is held to what DataFusion's own `arrow-cast` formats and, a binary type or one with no
cast to `Utf8` aside, strictly casts, the rest recorded by tier and held to D96's count, so an upgrade moving the
calendar fails. `floor_mapping.py` forces a newly typed arm's column in `t_extremes`, not its values (D38). Rejected:
the list kept by review; a bound per type (the list again); a decoder's refusal as the test (it took `24:00:00`). Code:
`arrow_holds`, `extremes_problems`. Evidence: `every_extreme_is_held_by_arrow_or_recorded`.

### D108 A hot-path change is priced by `--count-pair`, and a rise it resolves is placed by callgrind, then reworked or accepted
A hot-path change is priced in `instructions:u` on the shipped build at parent and change, against its own pair's
spread, never as a re-taken figure. A resolved rise is placed by callgrind's `Ir` on the two legs, layout only where
callgrind does not reproduce it or no changed code sits above, then reworked into a shape as clean or accepted. A phase
adopts the refusal by its spec. Rejected: one count a leg; determinized shapes (a workload never shipped); a sampled
profile placing it (line tables move the code); a materiality floor; rework resting on codegen, among them
`ChunkEvents::end_pass`, a moved test spelled back as the parent had it (`FieldCount::tier`'s `Held`), an `#[inline]`
and a call site removed so a callee inlines (`ends_run`); a new row for a rise placed off its row's code (the row owns
it). Code: `cmd_count_pair`, `callgrind_recipe`. Evidence: `scripts/measurement/test_count_pair.py`'s `CountPair` and
`recipes/test_callgrind.py`'s `CallgrindRecipe`.

### D155 A run of landed commits is counted as an account by a flag of its own, never priced
`--count-span <base>..<tip>` counts the shipped build at both ends of a run of landed commits as D108's pair counts
one change, refused unless `base` is on `tip`'s first-parent chain, and says it is an account: what the pairs on its
commits sum to, never a price, though a rise its residual places is reworked or accepted as a pair's is.
`--count-pair` refusing all but the first parent keeps a price one change's, so a span is a flag of its own.
Rejected: `--count-pair` relaxed, or given a span modifier (a pricing run handed a span by a typo); spans refused
(pairs summed with nothing checking they are the whole); a pair's refusal naming `--count-span` (a mistyped price
re-run as an account); a residual named and left unjudged (a cost accepted by nobody). Code: `count_span_named`,
`cmd_count_pair`. Evidence: `scripts/measurement/test_count_pair.py`'s `CountPair`.

### D130 A table read with its descendants is checked against the server's answers over a restore of its dump
Each plain flag set's dump of `inheritance`, `partitions` and `timescaledb` is restored into a fresh database, TimescaleDB's
between `timescaledb_pre_restore()` and `_post_restore()`, and every table but an extension's own is read through and
`ONLY`, and each hypertable's root `ONLY` with TimescaleDB's planner off (`held`), its rows in full or the server's error
committed as `<flag-set>.answers.tsv`. Why: short is measured against the server the dump restores to, where a hash
partition's rows are re-routed and an absent chunk holds none, and its root rows its reads leave out; rows in full
check a projection, not a count. Rejected: the source database's answers; counts alone; the server sorting (2.13
cannot). Reopens: a shape whose rows outgrow review. Code: `write_answers`. Evidence: TS8, TS10.

### D210 An `INSERT` dump reads identically to its `COPY` dump, but where a restore answers otherwise
Every generated schema is dumped at every routine major, TimescaleDB's at some of its pins, under `--inserts`,
`--column-inserts`, `--rows-per-insert` and `--on-conflict-do-nothing` (`INSERT_FLAG_SETS`), and each table, a zero-row
one included, reads as its `COPY` dump's does — batches, statistics, census, counts — but a plain run written through
its root in another order and a table TimescaleDB answers `SELECT … FROM ONLY` for otherwise than `COPY … TO` (TS5,
TS8), held to their restores' answers (D130), and a float's `-0` (D205). A reordered partition's refusal and its fitting
case are held both; hand-written fixtures hold each form past the floor and each refusal. Rejected: the `INSERT` sets
generated under a setting making the two agree, which no user's `pg_dump` runs with; holding the refusal alone, the
fitting case untested. Code: `generate_fixtures.py`. Evidence: `every_fixture_run_reads_its_copy_block_s_rows`,
`every_fixture_run_records_its_rows_as_its_copy_block_does`.

### D293 An every-fixture test runs its fixtures on a pool inside the one test, its width declared to nextest
A test tallying over the corpus for longer than seconds runs its fixtures on `per_fixture`'s pool, on the
`threads-required` `.config/nextest.toml` declares for it, or refuses; a random draw seeds each fixture by its path. A
test that can end the suite starts first, by `priority`, a one-thread one beside the leading pools; a pool the suite
outlasts takes one thread. Why: one test holds every tally, as long as its longest thread; the width, stated where
nextest reserves it, counts its threads. Rejected: a test a fixture (nothing holds the tallies); a thread a major (its
sum the test's length); widening a test the suite outlasts, or ranking every pool (nextest's queue waits at a wide one);
a width from the machine (nextest tells none); one width every pool (a wider one's threads idle); a fallback off nextest
(undeclared tests pass); a major's seed carried over (draws hang on order). Reopens: nextest telling a test its threads.
Code: `per_fixture`, `declared_width`. Evidence: `pool.rs`'s tests; a check's `junit.xml`.
