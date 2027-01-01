# Out-of-band work

The ledger of work that belongs to no phase. It sits beside
[`roadmap.md`](../design/roadmap.md)'s phase index rather than inside it because it grows
monotonically between keystones: a register read only as far as somebody's
window reaches is one that reissues a number already spoken for, and the rows
here are a work queue as well as a record. The rule it implements is
[`../process.md`](../process.md), "Out-of-band work".

An item is the kind of change that fits one session and answers to no phase's
intent: a CLI ergonomics change, a defect fix that changes no decision. It gets
a number `M<k>` and **one terse ledger line** — date, what changed, whether it
blocks the open phase, and the history entry that says why — in the table
below the watermark, started again by the first item admitted after a
keystone. Nothing else: no spec (there was no intent doc to write), and no notes doc,
because the history entry *is* the notes. If out-of-band work turns up a fact
an unspecified phase needs, that fact goes in that phase's inbox, as always.

**A number is allocated on admission, not on landing.** An item queued for
later takes its `M<k>` and its row when it is admitted, with the Date column
empty until it lands — or naming the day it was withdrawn, where it never
will — so a queued item can be cited by number, and so this
table stays the authority on which numbers are spent. Row order is allocation
order, which is why a queued row may sit above one that landed before it.

**The admitting session sets the Blocks column, because only it knows.** An
item admitted while a phase is open is either in the way of that phase's
remaining slices or it is not, and the session that just finished grilling the
decision can say which; a session picking the row up weeks later cannot, and
guesses. `Blocks` names the open phase when that phase's remaining slices
should not be landed around it, and is empty otherwise. It is read by the
unattended loop — [`.claude/skills/go/SKILL.md`](../../.claude/skills/go/SKILL.md)
takes a blocking row ahead of the next unticked slice, and with no phase open
takes every row in allocation order — and cleared when the
item lands, at the same time the Date is filled in.

**Admission rule.** An item is out-of-band only if it changes no decision any
spec records **and** fits one session. Anything that changes a decision goes
back through grilling → spec amendment → a numbered slice; that rule is what
keeps this ledger from becoming where design work goes to avoid review. **A
row is a commitment to build**, the unattended loop taking the lowest undated
one: a gap nobody has decided to close is a `KD<k>` **(c) unowned**, and one
that is no gap is rescinded, its number spent.

**Ledger lines stay one line each.** The file is read as an index, never as an
account — the detail lives in the dated history entry it points at. It grows
until a keystone, which strikes it along with the phase docs and leaves a
watermark saying which numbers are spent (`../process.md`, "The out-of-band
ledger is struck too").

**M1–M446 are spent**, and nothing at or below `M446` is reused; those the
table below carries are outstanding, and the rest are struck. That is a
high-water mark rather than a claim that every one of them landed: some were
absorbed into a neighbour, folded into a phase slice or withdrawn, and their
numbers are spent all the same. What each struck item decided is filed by kind —
[`decisions.md`](../design/decisions.md) for a mechanism, or the code's own comment where
the call is local to one item,
[`measurements.md`](../design/measurements.md) for an apparatus change,
[`postgres-invariants.md`](../design/postgres-invariants.md) and
[`runtime-invariants.md`](../design/runtime-invariants.md) for an external fact,
[`../status/deficiencies.md`](deficiencies.md) for a limit left open,
[`../manual/`](../manual/) for a flag,
[`decisions.md`](../design/decisions.md), [`../process.md`](../process.md) and
[`.claude/skills/`](../../.claude/skills/) for a rule — and why it was done is
in the dated history entry it was filed under.

## The ledger

**The table below carries what is still outstanding**, and is written on by
the next item admitted. A landed row is provenance and went with the rest of
the centering; a row whose Date is still empty is a live obligation and stays,
since a number is allocated on admission and the unattended loop reads this
table as a work queue.

| Item | Date | What changed | Blocks | Why |
|---|---|---|---|---|
| M404 | 2026-12-18 | The harness says "parcel" for the parcel path and the parcel cache's pool, and "pallet" for a pallet: at once wherever no stored sitting looks the name up (its comments and identifiers, `measurements.md`'s hand prose), and at a figure's next sitting wherever one does — its reading keys, commands, an instrument's shapes and printed keys, rendered labels and id (`reserve`, `parallel-peak-rss`, `parallel-scan-throughput`, `gzip-resident`, `zstd-resident`, `gzseek-backend`, `gzseek-spacing`, `cache-written`), a marker at each such site until then. `gzip-first-pass`'s leg key, a gzip task's reach, is renamed for 51.13's sitting | | [2026-12-18](history/2026-12-18.md), "`M403`'s stopping point reviewed", "`M404`'s list reviewed", "`M404` landed: the harness's parcel and pallet" |
| M416 | 2026-12-26 | `ScanBudget`'s doc opens by saying what it is, the comment rule's first use (`../process.md`, "The decision register"), its rejected alternatives in "D337", and what it rests on of DataFusion's memory pool, covering no data source and finding no memory limit, is `RT39`, which `upgrade-deps` walks | | [2026-12-26](history/2026-12-26.md), "`M416` landed: the session budget's doc" |
| M419 | 2026-12-26 | `gzseek-backend`'s setting names the lock file's `zlib-rs`, the engine `libz-rs-sys` pulls in by a requirement short of an exact pin, and the figure declares `Cargo.lock` (`scripts/measurement/figures/register.py`); `test_register.SettingFigures` holds every setting to the engines the lock file resolves beneath a dependency it names | | [2026-12-26](history/2026-12-26.md), "`M419` landed: a setting names the engine beneath its dependency" |
| M421 | 2026-12-26 | arm64's fat link is held by its container again, under the limit x86-64's has: `release.py` leaves LLVM's machine outliner out of an arm64 build (`TARGET_RUSTFLAGS`, "UF10"), a pass holding the whole program's machine code to outline from a few cold functions | | [2026-12-26](history/2026-12-26.md), "`M421` landed: arm64's link held by its container" |
| M423 | 2026-12-26 | An image check in which the kernel killed a process says so in its summary, and which limit was hit, the container's or the host's memory, so far as its `memory.events` bears that out; one leaving no counter says *unknown* (RT9), and nothing is concluded of the tree | | [2026-12-26](history/2026-12-26.md), "`M423` landed: a check says what the kernel killed in it" |
| M425 | 2026-12-26 | Every container the scripts start is killed before the session, CI's too (`container_runtime.run_argv`, D329), a test refusing one started any other way; and a run the kernel killed for the host's want of memory, `oom` at 0 in its `memory.events`, ends its figure as the apparatus failing, `reserve`'s flagless family included | | [2026-12-26](history/2026-12-26.md), "`M425` landed: every container killed before the session" |
| M426 | | The Rust pin moves off 1.98.0, whose compiler can write a null function pointer into a trait object's vtable, to the stable release of the day (`upgrade-deps`); **not before P53's sitting is over**, and due before the next release | | [2026-12-24](history/2026-12-24.md), "P59 sketched, `M426` admitted"; what 1.100.1 changes, [2026-12-27](history/2026-12-27.md), "`M463` landed: a user's own RPM of a release" |
| M428 | 2026-12-27 | A lone reader's batch span over a plain dump is narrowed to what its budget leaves, as several readers' are, so a scan planned with nothing left holds the floor's batch and not the ceiling's; one over any other source keeps the ceiling (`KD220`, "D84"), and the narrowing note offers fewer sub-streams only where more than one was asked for | | [2026-12-27](history/2026-12-27.md), "`M428`'s call reviewed: a lone reader is narrowed over a plain dump alone", "`M428` landed: a lone reader narrowed over a plain dump" |
| M441 | | `release/`'s two Dockerfiles name their bases in full, `docker.io/library/debian:…`, and the scripts reading them hold them to it; written, `80c71f60` on branch `he-p53-images`, which is deleted once it lands; **not before P53's sitting is over** | | [2026-12-25](history/2026-12-25.md), "No cargo on the host, and root by named actions: `M435` to `M440`" |
| M442 | 2026-12-26 | The statistics account and the live statistics heap agree within the registered tolerance in every leg of `crates/pgdt/tests/statistics_account.rs`, and the `tested` check runs it with the instrument's other test targets (`KD257`) | | [2026-12-26](history/2026-12-26.md), "`M442` landed: the statistics account's test holds, and a check runs it" |
| M447 | 2026-12-26 | A pass or a refusal of the scripts' checks is the tree's alone: `generate_archive_input.ROWS` reads its byte count once `wc` has written it, and the containment hook takes the installed `pgdt-elevate` for no build of ours (`contained.BUILT_RE`) | | [2026-12-26](history/2026-12-26.md), "`M447` landed: the scripts' checks are the tree's alone" |
| M448 | 2026-12-26 | A map is saved as complete only once the text of its spans is attached and its watch finished: a block or run closing at the file's end leaves that save to the end-of-file path, which puts the map back at the close before it where either fails, and a file holding no block has its watch finished before the preamble's save | | [2026-12-26](history/2026-12-26.md), "`M448` landed: a complete map is a finished one" |
| M449 | 2026-12-26 | A `pgdt-xz-seek` block read that failed answers its failure again, never an end, and a range read whose decoders did not start, or one of whose panicked, ends: the first falls back to one worker, the second fails at that block | | [2026-12-26](history/2026-12-26.md), "`M449` landed: a failed xz read says so again, and its pool ends" |
| M450 | 2026-12-26 | Two caches that cannot be used are read as what they are: a zstd index whose last window no decode loads, as one not describing the file, and a cache no save had finished into, cut short by a kill as a run begins over it or removes it, as no cache | | [2026-12-26](history/2026-12-26.md), "`M450` landed: two unusable caches read as what they are" |
| M451 | 2026-12-26 | A registration reports the tables it leaves unlisted as one finding for each ground they share, as it does uncollated columns, so `pgdt sql` over an archive partly read opens on a line and not one a table; several at the metadata level are spelled one `pgdt parse` | | [2026-12-26](history/2026-12-26.md), "`M451` landed: unlisted tables said once a ground" |
| M452 | 2026-12-26 | `pgdt info --json` leaves out the places an archive's entries are entered at unless `--detail` asks | | [2026-12-26](history/2026-12-26.md), "`M452` landed: an archive's places are `--detail`'s" |
| M453 | | `pgdt query` writes its rows a batch at a time, each line on stderr and each error after the rows before it (`KD256`); **not before P53's sitting is over** | | [2026-12-26](history/2026-12-26.md), "The hygiene pass before P51: `M447` to `M454` admitted" |
| M454 | | A float halfway between its two shortest spellings is rendered as the server rounds it, to even, and one whose shortest spelling is halfway between two floats as the server spells it, in the codec and in `generate_perf_data.float_text` together (`KD255`, `KD277`); **not before P53's sitting is over** | | [2026-12-26](history/2026-12-26.md), "The hygiene pass before P51: `M447` to `M454` admitted" |
| M455 | 2026-12-26 | CI's x86-64 runner builds arm64's archive under the build's limit, and its bytes are those built here from the same commit: a trial from a temporary branch, since deleted, which "D109" now states | | [2026-12-26](history/2026-12-26.md), "`M455` landed: CI's runner builds arm64's archive" |
| M456 | 2026-12-26 | Each check that may run beside the suite starts once its limit fits with the suite's and those still running, where all started or none did (`check.py`, `Beside`; "D294"), what they cost the suite by running beside it read first | | [2026-12-26](history/2026-12-26.md), "The checks beside the suite reviewed: `M456` admitted", "`M456` landed: each check beside the suite starts as it fits" |
| M457 | 2026-12-26 | A local gzip, zstd or lz4 dump whose text ends with no newline, a whole number of read chunks past where its scan began, keeps its last line, and a cut-off final `COPY` block there is refused as at any other length | | [2026-12-26](history/2026-12-26.md), "`M457` landed: a compressed dump keeps its last line" |
| M458 | 2026-12-26 | What a statistics observer is freeing is in flight in the pass's account, as growth charged ahead is, at each update and at the account's peak, and `crates/pgdt/tests/statistics_account.rs` has a leg whose pieces decline | | [2026-12-26](history/2026-12-26.md), "`M458` landed: statistics being freed are in flight" |
| M459 | 2026-12-26 | The statistics account's peak is judged over the live heap less only what is being freed, in every leg of `crates/pgdt/tests/statistics_account.rs`, growth charged ahead no longer set aside there, and the test wants nothing left in flight at return ("D81") | | [2026-12-26](history/2026-12-26.md), "The statistics account's peak reviewed: `M459` admitted", "`M459` landed: the peak less only what is being freed" |
| M460 | 2026-12-26 | The `SessionEnd` hook deletes a process's sessions' scratchpads, where the event names them, with their `tasks/`, at the process's exit and not at a `/clear` or a `/resume` | | [2026-12-26](history/2026-12-26.md), "The scratchpad hook misses the scratchpad: `M460` admitted", "`M460` landed: the session hook removes the scratchpad where it is" |
| M461 | 2026-12-27 | Each growth the statistics account charges ahead is held to what its own thread allocated for it, exactly, in every leg of `crates/pgdt/tests/statistics_account.rs`, and the account's peak is no longer judged over the live heap ("D81") | | [2026-12-27](history/2026-12-27.md), "How the statistics account's test catches an over-charged growth reviewed: `M461` admitted", "`M461` landed: each growth held to its own allocation" |
| M462 | 2026-12-27 | The leader holds no view of a parcel while a block's pieces or a run's are out, its chunk let go once the split is arranged, and a test holds the parcels alive, those viewed among them, to what `WorkerMemory` bills at two readers and more; a parcel evicted from the cache is dropped under its lock | | [2026-12-27](history/2026-12-27.md), "51.3.1's resident reviewed: `M462` admitted", "`M462` landed: a split holds the parcels it is billed" |
| M463 | 2026-12-27 | A user builds a published release's RPM: `release/rpm/pgdt.spec`, by Fedora's own compilers and off the network, and `scripts/rpm.py`, which makes and runs it | | [2026-12-27](history/2026-12-27.md), "`M463` landed: a user's own RPM of a release" |
| M464 | 2026-12-31 | The refusal of a directory's short file says it ends before the end of its rows is marked, which one cut between its `\.` and the newline after it does, and a test queries a directory holding such a file | | [2026-12-28](history/2026-12-28.md), "A file cut after its `\.` reviewed: `M464` admitted"; [2026-12-31](history/2026-12-31.md), "`M464` landed: a short file's refusal true of every cut" |
| M465 | 2026-12-30 | `PARSE_READER_CAP` (`scripts/measurement/shapes.py`) states the 23 readers a `parse` of `control_xz` runs at 24 jobs, a test holding it to the bill, and `parallel-scan-throughput` says so in that row's cell and its prose | | [2026-12-30](history/2026-12-30.md), "`M465` landed: the readers a parse of `control_xz` runs at 24 jobs" |
| M466 | 2026-12-30 | The figures declare twelve modules their declarations left out, each split from one they declare (`ledger/floor.rs`, `backfill/{places,run,unread}.rs`, the codec's `nested/output/walk` and `nested/input/{array,int2vector,quoted,range,record}`, `batch/bytea` and `batch/builder/factor`; `scripts/measurement/figures/declaration.py`), and a test holds each such split declared for the modules it names | | [2026-12-30](history/2026-12-30.md), "`M466` landed: twelve modules declared, and those still in no figure" |
| M467 | 2026-12-31 | `pgdt query`'s note on a quoted identifier names `--where` beside `--filter`, whose terms strip quoting alike | | [2026-12-30](history/2026-12-30.md), "What the read admitted: `M465` to `M469`"; [2026-12-31](history/2026-12-31.md), "`M467` landed: the quoted-name note names both term flags" |
| M468 | 2026-12-31 | A test fails two pieces of one split `COPY` block, both out, the later first, and holds that a `parse` names the earlier ("D52"): `the_lowest_offset_error_is_the_one_a_split_region_raises`, which had one piece out | | [2026-12-30](history/2026-12-30.md), "What the read admitted: `M465` to `M469`"; [2026-12-31](history/2026-12-31.md), "`M468` landed: two pieces' failures out of order" |
| M469 | 2026-12-31 | Each claim the 2026-12-30 read could not decide without a run is run, or cut where the run is worth less than the sentence | | [2026-12-30](history/2026-12-30.md), "What no reading here decides: each claim and where it waits"; [2026-12-31](history/2026-12-31.md), "`M469` landed: the claims a reading could not decide" |
| M470 | 2026-12-30 | What a machine writes under `runs/` goes to `runs/$PGDT_MACHINE/` where that is set (`scripts/run_output.py`): the harness's `out_dir`, `check.py`'s records and lock, the koji recipe's and the release skill's paths, and the docs and skills that say where to write | | [2026-12-30](history/2026-12-30.md), "Sharing `runs/` between `cid` and `he`: `M470` landed" |
| M471 | 2026-12-30 | Every production `.rs` under `crates/*/src/` is declared by some figure or named untimed with its reason, a check holding the whole tree to it, and `READ` takes in `KEPT` (`scripts/measurement/figures/declaration.py`) | | [2026-12-30](history/2026-12-30.md), "Undeclared modules reviewed: `M471` admitted", "`M471` landed: every production file declared or untimed" |
| M472 | 2026-12-30 | A sitting stops the machine's own background work while it runs and starts it again, by the two commands `PGDT_MEASURE_QUIET` and `PGDT_MEASURE_UNQUIET` name (`scripts/measurement/quieting.py`), and takes no reading where the first fails | | [2026-12-30](history/2026-12-30.md), "A sitting quiets the machine: `M472` landed" |
| M473 | 2026-12-31 | A `.xz` block whose payload fills its stated sizes and never ends is refused as the file's under either backend in any build, `xz4rust`'s trailer offering its first byte in a call of its own ("D234") | | [2026-12-30](history/2026-12-30.md), "Decisions reviewed: the repoint's findings"; [2026-12-31](history/2026-12-31.md), "`M473` landed: a payload that never ends is the file's" |
| M474 | 2026-12-31 | A container column counting unrepresentable values tests the tier of a field past `LONG_CONTAINER` off its bytes, as the census does, and reads the rest as a long field's runs, unescaping none whole; a shorter one is unescaped as before ("D142"), and what a record's one long part still copies is `KD273` | | [2026-12-30](history/2026-12-30.md), "Decisions reviewed: the repoint's findings"; [2026-12-31](history/2026-12-31.md), "`M474` landed: a long container's tier tested off its bytes" |
| M475 | | `every_fixture_s_blocks_read_from_a_listing_are_the_pass_s`, which ends every whole suite, starts first by a `priority` in `.config/nextest.toml` ("D293"), and the next whole check's `junit.xml` is read for what that saves | | [2026-12-30](history/2026-12-30.md), "Decisions reviewed: the repoint's findings" |
| M476 | | `release/Dockerfile`'s three comments and `mise.toml`'s say what is: a figure's legs run in the image's base, the layer named last is second to last, `trixie` itself states no `Valid-Until`, and a check's records are under `runs/<machine>/check/`; with the next change that moves the image, an edit to either moving its key | | [2026-12-30](history/2026-12-30.md), "Decisions reviewed: the repoint's findings" |
| M477 | | `long-line-resident` and `purge-delay-resident` declare `pgdt-core`'s `instrument/factor.rs`, whose planned factor sizes their legs, the paths the two share in one tuple (`scripts/measurement/figures/register.py`), and `declaration.UNTIMED` gives it up, its other instruments' reason saying no figure reads their report | | [2026-12-30](history/2026-12-30.md), "The instrument's files and tests reviewed: `M477` and `M478` admitted" |
| M478 | | A check runs every unit test only the `introspect` build compiles, picked by its gate and by no list of names, and under that build three the suite runs without it: `the_instrument_build_resolves_what_the_default_build_resolves`, `the_instrument_marker_is_present_exactly_when_the_feature_is` and `the_version_string_names_this_build_s_allocator`; the check's memory limit read over a cold build first; and the comments of `instrument/behind.rs` and `crates/pgdt-mapping/tests/placement.rs` on what runs them say what is | | [2026-12-30](history/2026-12-30.md), "The instrument's files and tests reviewed: `M477` and `M478` admitted" |
| M479 | | The `.xz` warning (`DiagnosticKind::NonSeekableCompressedSource`) names its one block's size, `largest_pallet`, as each other container's names its largest pallet's, with the test of its text and the manual's copy of it | | [2026-12-31](history/2026-12-31.md), "What `scan arrangement` says for a whole run, reviewed: 51.10.6 and `M479` admitted" |
| M480 | | The census hands the gatherer each field's tier with the field's last bytes (`RowObserver::fold`), the gatherer's own test and `LONG_CONTAINER` going and a long container read as a long text's runs are ("D142", "D169"); lands after 51.14, whose re-takes it would move | | [2027-01-01](history/2027-01-01.md), "Decisions reviewed: a container's tier is tested once" |
| M481 | | The walk of an escaped field (`FieldText`) reads the stretch before each backslash in place, kept only if a reading shows a gain and otherwise left as it is, the reading recorded ("D153"); after `M480` | | [2027-01-01](history/2027-01-01.md), "Decisions reviewed: a container's tier is tested once" |
