# The compressed source and the cache

Part of the decision register, [`../decisions.md`](../decisions.md), whose rules are `docs/process.md`, "The decision
register"; an entry is cited by its `D<k>` against that index. Reading a dump through a compression layer, and
remembering what a scan found: recognition, the `.xz`, gzip, lz4 and zstd sources and their seek structures, the first
pass that gives a gzip, lz4 or zstd file one, and the cache file — its identity checks, what it persists and when it is
refused. `pgdt-io`'s `source/compressed` and its use of `pgdt-xz-seek`, `pgdt-gzip-seek`, `pgdt-zstd-seek` and
`pgdt-lz4-seek`, and `pgdt-dump`'s `cache`.

### D14 Recognition sniffs content; the `.xz` layer is a leaf crate of ours, changed where it falls short
Recognition compares a file's first bytes, or an lz4 or zstd file's behind its leading skippable frames, with each
format's magic, never its name, outside the source trait, told them by `Origin`'s probe (`CompressedFileSource::open`,
opened alone, reads its own), which also answers D20's stored size, so nothing settled before a source exists assumes a
local file. Rejected: extension dispatch. `pgdt-xz-seek` is a member beneath `pgdt-io`, kept extractable (`roadmap.md`,
"A leaf crate stays extractable"): a defect or a missing seam is fixed in it, never bridged in `pgdt-io`, as its sans-IO
walk and block handle were for a fetched source. Rejected: a vendored copy of a repository of its own, a shape this
architecture conforms to rather than one it owns, and outside what the seams tooling reads; a path dependency on a
sibling checkout, failing `cargo check` without it. Code: `crates/pgdt-xz-seek/`; its own decisions are "The `.xz`
addressing layer".

### D15 A read decodes parcels and retains them; reading one in pieces is the fallback
A read decodes parcels and retains them (D322, D323), dropped in D342's order, where the caller's budget affords one
reader and the retention list beside it, from file-wide inputs (`StreamCharge::affordable`). Rejected: a fixed refusal
line; keying on block count. Below that line a read goes through one live forward pallet, the local arm's behind a mutex
and the fetched arm's taken by its read, kept across reads so a forward scan continues, advising one partition (`KD35`)
charged its chunk and its decode, the fetched arm's window in it, not booked unpooled. Both arms are written once over a
`dyn Codec` and their own `Positioned` read, never one body branching on the provider. Rejected: a source per codec and
transport; generic arms or an enum, holders being `dyn` (D6) and the codec chosen at open; one body for both, a reader's
thread held on the network (D280) or a local read made async (D281). Evidence: `reserve`.

### D18 The seek table is persisted and identity is three-state
A many-stream `.xz` file costs a footer read per stream, so a save persists the compression index and an open hands it
to the source, which walks nothing (`CompressedFileSource::with_index`); a local BGZF file's walk is persisted alike, as
its gzip index (D116). `KnownCompression` is three-state, not an `Option`, because a claim of plain is one the file's
magic can contradict; a contradiction is `Recognized::Mismatch` and condemns the span index too, both written by one
save of one file.

### D19 A budget decline is a `PlanNote`; a non-seekable file is warned, not refused
A budget decline is a `PlanNote`, a property of the file *and this run's budget*; a `Diagnostic` is a finding about the
file alone. A file with few places to start a read at opens and is warned (`NonSeekableCompressedSource`), only its user
able to judge decoding a pallet from its start, by whose doing it is: its writer's, at one `.xz` block, or past twice the
shipped spacing by a zstd window (D286) or a run no decode resumes inside (D118, D286, D290), whatever a budget left
out; else a budget's that left out as many places as it kept (D319). A decline over several pallets is noted where
neither is said. A gzip first pass is a note, making the file seekable. A statistics skip is noted at zero where
statistics were consulted, a narrowed span (D84) where the plan charged less than stated. Rejected: warning of one place
left out of many, or of the budget where the writer's spacing is the cause; omitting a zero; counting only believed
filtered columns. Reopens: a puzzling zero. Code: `CompressionIndex::few_places`.

### D112 `pgdt-gzip-seek` inflates through zlib-rs, by `libz-rs-sys`'s zlib C API
Of the engines exporting what an index needs through the zlib API, zlib-rs is the fastest at both of `pgdt-gzip-seek`'s
costs, a first pass and a pallet resumed from its checkpoint, and the only one built with no C toolchain; why its C API
rather than its safe one is UF4's. zlib-ng and stock zlib stay features, the figure's legs. Rejected: zlib-ng and stock
zlib, slower at both; the system's `libz.so.1`, a dependency a release does not promise (D104); ISA-L, its block stops
only in rapidgzip's fork, its resume priming undocumented state. Reopens: another engine ahead at either cost in a
re-take, at a bump of any engine's pin. Code: `crates/pgdt-gzip-seek/Cargo.toml`'s features, `src/zlib.rs`. Evidence:
`gzseek-backend`; RT23.

### D113 gzip's checkpoint spacing is the block `xz -T0` writes by default
A shipped constant, never derived from the file. Across xz's block sizes a spacing moves only gzip's windows and
index size (`gzseek-spacing`), so it is chosen by what a parcel shares with xz: a gzip parcel is an ordinary `.xz` block
to D3's default-budget line and to the resident bounds read at that block, its inflater billed no term above xz's
decoder. Rejected: finer, more windows and index for nothing; coarser, past the block sizes the bounds were read at,
toward the one whose legs overran `MEMORY_RESERVE`; a power of two for its own sake, a pallet always running past its
multiple to a boundary. Reopens: a resume's fixed cost not small at it; a gzip resident reading overrunning
`MEMORY_UNPOOLED_BOUND`. Code: `CHECKPOINT_SPACING`. Evidence: `gzseek-spacing`, `gzip-resident`, `reserve`.

### D114 The cache's file is the store of its windows, each written once, and its map beside it until a parse finishes
Each gzip, lz4 or zstd window is one zstd frame at level 1, appended as its pass places it and read back whole before
its decode, its CRC-32 checked. No save moves one: the map and each stream's index, naming where its windows are, are in
a journal beside the file (D318) until a parse's last save writes them inside it, synced, and removes the journal. The
later of the two is the map, the one inside cut off only once the journal holds the map without it and is synced, so a
kill at any step leaves a save; an id pairs the files, an unmatched pair being unusable (D20).
It slows a zstd first pass past small, accepted. Rejected: compressing on another thread, a second core at `--jobs 1`; a
faster level, no quicker on rows; windows raw, or in the head, resident at open, or copied at each save or the end; one
checksum, all read at open. Reopens: a finish's sync being waited on. Code: `CacheStore`, `window/stored.rs`. Evidence:
`a_kill_at_any_step_leaves_a_cache_that_loads`, `a_window_is_written_once`.

### D318 An unfinished cache's map is a journal of frames, read as far as its last whole save
A save appends what changed since the last, each frame keyed by its place in the map and chained by CRC-32, its small
state ending it: so a save costs what closed, not the map, a kill leaves every save before it, and frames come in any
order. A replay stops at the first frame not whole, or naming a window the cache's file lacks, a window's sync being
ordered by nothing; none whole, the cache is refused as damaged (D20), or is none yet where only cut short. What changed
is told from the map (`Mark`, a `Weak` on each record), no pass saying. Over a finished cache the frames go over its
head. Rejected: the head rewritten at each save; spans keyed by offset, an archive's unplaced sharing one; passes
marking changes, one forgotten a block lost; windows synced at each save. Reopens: an archive's entries, rewritten whole
as one is placed, costing a save. Code: `Journal`, `Written`, `Found`. Evidence: `per-block-quadratic`,
`a_parse_stopped_over_and_over_saves_the_map_it_holds`, `the_frames_of_a_save_may_come_in_any_order`.

### D115 A first pass keeps its windows in the cache's file, or in one with no name where it has none
Each window is offered to the run's cache, which takes it where this run holds its lock (D317), asked for at the
first; with no cache, or one another run writes, it goes to a file with no name (RT24) in the cache's directory, else
the OS temp directory. None is resident in any cache mode, and no name exists that a check does not cover. `open`'s
caller hands over the store, so `pgdt-io` chooses no cache. Rejected: the windows in memory, unbilled, or billed by a
`WorkerMemory` term that bounds nothing; the temp directory always, a tmpfs charged to the run's cgroup; a disabled
cache's would-be directory, beside a dump often on a read-only mount. Reopens: a directory for them named apart from the
cache's. Code: `WindowStore`, `CacheWriter::windows`. Evidence: `a_pass_keeps_itself_what_its_store_s_keeper_does_not`,
`a_first_pass_s_own_file_is_made_beside_its_cache_or_in_the_temp_directory`.

### D319 A stream's checkpoints are kept while their windows fit a share of its stored bytes, whatever the codec
One the spacing owes is kept where the windows so far, as stored, with its own fit the share of the compressed bytes
before it, else withdrawn, another judged at the next multiple, or sooner where one needs no window. The index records
the share, the bytes taken and the count left out, a resumed pass going on at it, so file and share have one index
(D128). Why: what lies beside a dump is judged against it; the default, a tenth, is a ceiling some zstd dumps meet, one
left out costing a seek alone (D322). Rejected: a wider one, level 19's dumps passing it; a share of the plaintext,
unknown to the pass; judging each block past one left out, a window compressed at each, where a parallel gzip pass
cannot stop (D118); a window's length foretold; a long one's stored form held whole, unbilled; a flag re-placing a
begun index. Reopens: windows holding only what the next pallet reads. Code: `CheckpointBudget`, `PassWindows::place`,
each `withdraw`. Evidence: `cache-written`, `a_pass_places_its_checkpoints_within_its_budget`.

### D320 Every parcel has its own start, its offsets and CRC-32; a checkpoint is a decode's start and its window
A place the budget withdraws (D319) stays as its parcel start, a pallet being a run of parcels, each compared as a
decode passes its end. Every parcel has one, a pallet's first too, and a checkpoint no check, so a withdrawal drops a
checkpoint and its window alone, windows and a tail (D318) keyed by checkpoint. gzip's are held to plaintext and CRC-32
alone, often a static block's symbol (D118). A seek table's parcel and whole BGZF members carry none. Rejected: a
pallet's first check on its checkpoint, branching wherever a check is placed or read; a checkpoint flagged windowless,
windows renumbered; a gzip parcel start held to its bit, its kind persisted, refusing only our pass's defect; one CRC-32
a pallet, rows out before a changed byte is found (D128). Reopens: a decode placed by a gzip parcel start's bit. Code:
`ParcelStart`, `Forward::withdraw`, `PalletRead`, a leaf crate each but `.xz`'s. Evidence:
`a_withdrawn_checkpoint_leaves_its_pallet_running_on`, `a_parcel_changed_since_its_pass_fails_its_own_crc`.

### D321 A pallet's decode stops at each parcel's end, lz4's and zstd's at the next parcel start's compressed offset
Every read of a pallet decode stops where its parcel ends, that parcel checked, and the next read goes on with the same
decoder, so a caller hands on a parcel once the decode says it is checked. lz4 and zstd stop where the decode rests at
the next parcel start's compressed offset, a frame's end mark and checksum read inside the parcel they end; gzip as its
plaintext reaches the parcel's end (D320). Rejected: a parcel method beside a read running on, two contracts for one
decode; lz4 and zstd stopping at the plaintext end, the next parcel's decode then reading bytes before its start's
offset. Reopens: a gzip stop placed by a parcel start's bit (D320). Code: `PalletRead::read`, a leaf crate each but `.xz`'s.
Evidence: `a_parcel_changed_since_its_pass_fails_its_own_crc`,
`a_pallet_of_several_parcels_is_checked_parcel_by_parcel`.

### D322 A local reader decodes a pallet a parcel at a time, a decoder standing between its parcels
A local reader's slot is the file's largest parcel. A pallet of one is decoded whole; a parcel of one of several by the
decoder standing furthest into its pallet before it, or one begun at the pallet's start, the parcels between checked and
dropped (D321), it then standing at the next, found by where it stands. Those standing are trimmed to the readers
reading less every decode in hand, a pallet of one's too, the readers those of every run registered (D324). A decode's
input is charged capped by the file, an `.xz`'s by its largest block. Why: what a reader holds stays put as a share
leaves checkpoints out, its decoder already charged. Rejected: a decoder held by each reader's `BlockingRead`, which an
async read lacks and a neighbour cannot reach; landing the parcels passed, evicting what readers hold; input capped by
the widest pallet, which a share widens. Reopens: reads behind a wide pallet's retained parcels. Code: `Standing`,
`Parcels`. Evidence: `a_files_charge_is_the_same_at_any_share`, `standing/tests.rs`.

### D323 A fetched reader fetches a parcel's compressed extent, a decoder standing between its parcels
The fetched arm's parcel path is the local one's (D322) with a fetch between parcels: a decoder, standing or begun at
its pallet's start, is fed one parcel's window at a time, from where it stands to the parcel's end, and so is the
piecewise arm's kept decode. Either piecewise arm leaves a pallet at the parcel it is in, checked where any of it was
read, its last completing the pallet. The charge is the widest parcel's extent, gzip's reaching back over what a decode
stopped by its plaintext may still read. Why: a fetched reader's hold stays put as a share leaves checkpoints out and a
run's outcome is the parcel path's at any budget. Rejected: a pallet's window; a gzip extent from its start's byte, a
decode standing behind it; checking parcels past those read. Reopens: a gzip stop placed by its start's bit (D320).
Code: `by_standing`, `LivePallet::leave`, `Parcels::compressed`, `STOP_LAG`. Evidence:
`a_fetched_files_charge_is_the_same_at_any_share`, `a_local_piecewise_read_checks_the_parcels_it_reads`.

### D116 A forward pass coalesces BGZF members as the walk does, so a fetched BGZF file is read by a first pass
A fetched source recommends one reader (D2), so a member walk would download the object for parallelism the run does not
take, before the scan downloads it again; the first pass reads it once and coalesces members as the walk does, so a file
has one index whichever arm reads it, a broken chain included. Each member is decided by its own header and the pallet it
would join, never by a stated length, which a resumed pass cannot know. Rejected: the walk on both arms, two downloads;
the coalesced run ending for good at the first plain header; a BGZF mode the caller states or recognition sets, a broken
file then indexed per arm. Reopens: a fetched source recommending more than one reader (D2). Code: `pgdt-gzip-seek`'s
`placement.rs`; `open_remote`. Evidence: `a_remote_bgzf_file_is_read_once_by_a_first_pass_that_builds_the_walk_s_index`.

### D117 A parallel first pass speculates with a decoder of `pgdt-gzip-seek`'s own, and hands out only the engine's plaintext
No zlib-API engine decodes from unknown history, so a speculation finds a reach's bounds and ending history natively, by
decoding it or off its BGZF headers; the engine decodes from there, and the frontier takes a decode only standing at its
start with that history, so the index is the serial pass's. Its decoder decides who decodes a byte, never what it is: a
member's only check is its trailer, so a defect in ours would reach a caller unchecked till the member ends. Rejected:
native plaintext handed out, saving the engine's share of the CPU; the frontier waiting on its own reach's speculation,
slower than serial; per-task fetches. Reopens: the second decode keeping the pass from lifting the inflate. Code:
`pgdt_gzip_seek::Parallel`. Evidence: `runs/gzip-resident-20261025-1721/jobs-probe/`, the wait's.

### D118 A checkpoint inside a static block is placed by walking its codes beside the engine
A writer whose static block crosses a spacing is checkpointed as any other, with no inflater of our own: the engine
walks a static block's codes on the native decoder's tables, writing nothing, and caps its own output at the symbol
(D117). Rejected: `Z_TREES`'s header stop for a block's type (RT23); a taken reach's decode walking its static blocks,
which needs marks only the frontier holds; holding a pallet ending at a symbol to its compressed end, a second walk on
every read to refuse a pallet sooner than the next pallet's CRC-32 does; a bound on the bytes consumed, catching only a
misplacement past the lookahead. Reopens: a consumer acting on `IndexMismatch` apart from `PalletCheck`; a profile
giving the walk more than the engine's inflate of the same symbols. Code: `native/walk.rs`. Evidence:
`a_checkpoint_moved_inside_a_static_block_is_refused`.

### D120 A parallel first pass gives decodes a room of their own, and places its speculations a lead ahead
A decode begins only once the frontier anchors the chain before its reach, and the frontier waits for most of one begun
just ahead of it. So `Ahead::top_up` hands decodes out under `DECODES_A_TASK` a task, apart from the speculations and
guesses it holds under `GUESSES_A_TASK`, and a speculation is placed `Reaches::lead` reaches past where it would land
just ahead of the frontier, where the bound allows (`Parallel::set_lead`). Rejected: one room for both, guesses held
keeping a worker from a decode; one run of guesses in flight at a time; a worker kept for decodes; the frontier
running another queued decode while it waits. Reopens: the second decode removed (D117). Code: `ahead.rs`. Evidence:
`a_speculation_is_placed_its_lead_past_where_it_lands`, `decodes_and_speculations_are_handed_out_and_counted_apart`,
`runs/p15.17.4/`, the rejected.

### D121 A parallel first pass cuts its file into reaches of rapidgzip's length, four input chunks
`Reaches::SHIPPED`'s reach is four of the input chunks a local gzip decode pulls, rapidgzip's length: at the default
count the input chunk beats it on no file and is beaten on one or more level-6 writers'. Every task is charged it twice,
as its reach and its feed, which the figure, affording every count its memory, does not price. Rejected: the input chunk
(`gzip-1mib-reach`), the limit held, which a local task reads in one positioned read. Reopens: a re-take at the default
count on which the input chunk beats the shipped one on two of the three level-6 writers' files and is beaten on none.
Code: `ahead.rs` (`REACH_BYTES`). Evidence: `gzip-first-pass`.

### D122 A speculation's guess is cut at a bound on its events and on its bytes past its reach, and continued
The limit counts plaintext, and an empty fixed block is ten bits of none, so a run of them grows a speculation's input
and the events a taken reach's decode records without bound. So a guess is cut at the last boundary it met past
`EVENTS_A_GUESS` events or the limit's worth of compressed bytes past its reach, and continued from its stop as a
limit-cut guess is; its sinks grow to the limit's room and no further. Rejected: charging them instead, a cost on every
worker for writers zlib is not; the count a parameter a test sets small, the shipped one untested. Reopens: a writer
whose guesses the count cuts often. Code: `speculate.rs` (`EVENTS_A_GUESS`, `bound_past`), `native/sink.rs`
(`Held::new`). Evidence: `a_run_of_empty_blocks_inside_a_reach_is_cut_at_the_event_bound`,
`a_marked_run_grows_its_sink_no_further_than_the_limit_asks`.

### D123 A taken reach's decode records a BGZF member as its start, header and end, three events a chain read counts
Inside a BGZF member the placement owes nothing but its start (D116, D118), so a taken reach's decode records, in one
whose header it reads, no static block, no block's end but its stop and one piece a member, and a chain read counts
three events a member against `EVENTS_A_GUESS`, cut and continued as D122's guesses are: a reach of members of empty
blocks is bounded by construction. Rejected: handing back nothing past an event bound, which wastes the decode; cutting
it at its last boundary under the bound, as `cut_at_static` does, a cut where nothing need be recorded. Reopens: a
checkpoint owed inside a BGZF member. Code: `reach.rs` (`Running::event`), `speculate/members.rs` (`EVENTS_A_MEMBER`).
Evidence: `a_decode_through_bgzf_members_records_only_their_starts_headers_and_ends`,
`a_chain_the_event_count_cuts_is_continued`.

### D124 A gzip first pass charges a task what `pgdt-gzip-seek` bounds it to write, and frees no decode buffer while it runs
`Reaches::task_bytes` sums bounds the crate states beside its code (`ReachTask::speculation_bytes`, `decode_bytes`,
`GUESS_BYTES`), counting what is written. A decode's plaintext buffer, made for the limit, is kept and lent the next
decode handed out, never outnumbering the decodes charged (but `KD153`). Rejected: counting capacity, pages no write
touches; the larger sink alone, which a member begun inside a marked decode passes; a freed buffer charged, a fit to
what allocators keep; a mapping a buffer, zeroing a limit each decode. Reopens: `gzip-resident` under-billing. Code:
`Reaches::task_bytes`; `most_held` in `speculate.rs` and `reach.rs`; `parallel/chain.rs`. Evidence:
`a_speculation_s_sinks_fill_together_within_its_bound`, `a_decode_of_a_guess_the_count_cut_records_within_its_bound`,
`a_decode_s_plaintext_buffer_is_lent_the_next`.

### D125 A parallel first pass hands out no speculation from when one finds nothing until its frontier crosses a block or member start
A speculation finds a reach's start by a block's header, so over a member whose writer ends no block before its last
every one finds nothing, and the searches slow the frontier past the serial pass. The frontier's own block and member
starts are the signal: a pause lasts one block over a writer ending blocks often, and the member's rest over one ending
none. Rejected: a run of empty speculations before pausing, a constant to choose; recognising such a file and reading it
serially, a second rule beside speculation. Reopens: `gzip-first-pass` reading a writer ending blocks often slower than
before it. Code: `Parallel::speculation_through`. Evidence:
`a_member_ending_no_block_is_speculated_on_until_one_finds_nothing`,
`a_speculation_finding_nothing_pauses_speculation_until_the_next_block_start`.

### D126 A local gzip first pass's async reads keep its frontier on one blocking thread from read to read
A `spawn_blocking` a read wakes the idle blocking thread the condvar picks, the longest idle in `pgdt`, so once the
tasks ahead leave threads idle the frontier changes thread and core at every read, unlike a serial pass's. An async
read's job, and the decode ahead of readers (D295), run in order on one `spawn_blocking`, ended at the hand-over, on
drop, or by its runtime's shutdown, dropping the task holding its channel's sender (RT28); a reader with a thread of its
own reads there (D280). Rejected: a thread of our own (D12); pinning to a core, the operator's; keeping the fetched
arm's (D15); a kept thread only where tasks run ahead, a second path; an idle timeout, a value nothing anchors;
whichever thread calls. Reopens: `gzip-first-pass` reading a default count no faster than before it. Code: `pgdt-io`'s
`kept.rs`. Evidence: `every_job_runs_on_one_thread_while_other_blocking_threads_idle`,
`a_runtime_shuts_down_at_once_with_a_pass_left_unretired`, `gzip-first-pass`.

### D127 `pgdt-gzip-seek` is a leaf crate of this workspace: a gzip index of our own over a bought inflater
A container's positioned read names no `pg_dump`, so it is a crate below `pgdt-io`, as `pgdt-xz-seek` is, its size
contract its own: open until a pass ends, where xz's footer states it. It is a leaf of this workspace beside the codec
trait it serves, kept extractable as `pgdt-xz-seek` is (D14); its first pass is held to zlib-ng's serial inflate.
Rejected: `rapidgzip`, which holds every window resident in each reader, checks no pallet, reads a truncated file as
whole, cuts its index by a chunk its thread count moves, runs a pool of its own (D1, D12) and fails a release link;
`rusty-rapidgzip`, a whole-file decoder with no index; a module of `pgdt-io`; a repo of its own from the start. Code:
`crates/pgdt-gzip-seek/`. Evidence: `inflate-throughput`, `gzseek-backend`.

### D128 A gzip index is one checkpoint list, the first full pass's by-product, each parcel checked by its own CRC-32
A checkpoint is a plaintext offset, a bit and a window, empty at a member start, so a single member, concatenated
members and BGZF are one layout, a pallet a checkpoint; only BGZF's is found otherwise, by its walk (D18). A single member
states nothing of its interior, so the decode places them by a rule of the file, and its budget (D319), alone, and a
resumed pass or any `--jobs` builds one index. A member's CRC-32 covers it all, so the pass records each parcel's
(D320) and a pallet decode compares each, but where whole BGZF members' trailers do. Rejected: a variant per shape,
members wider than the spacing fitting none; an indexing pass, two cold decodes; checkpoints where reads land; trusting
pallets after a checked pass, a flipped bit then wrong rows; a `.gzi` sidecar, a file no identity check covers. Code:
`GzipIndex`, `pgdt_gzip_seek::placement`. Evidence: `determinism.rs`'s gzip tests.

### D283 A zstd checkpoint resumes through stock libzstd as a dictionary, a repeated RLE table restated
A checkpoint's window, Huffman description, three sequence tables and repeat offsets become a zstd-format dictionary
libzstd loads (RT31), the blocks after it fed behind a frame header of our own, so every plaintext byte is libzstd's; no
libzstd API seeds or hands back a decode's tables or offsets. An RLE table reads its state with no bits, a dictionary's
with five or more, so one is written as the predefined table and the first block after the checkpoint carrying sequences
restates each repeat of it as RLE of its symbol; libzstd's encoder repeats one only in the sub-blocks
`ZSTD_c_targetCBlockSize` cuts, klauspost/compress's (`approxSize`) never. Rejected: a fork of `ruzstd`, slower by its
README; the frame warned non-seekable (D19), every read decoded from its start; a one-symbol distribution; no checkpoint
before such a repeat, a pallet as wide as a writer's run of them. Reopens: a libzstd API seeding a decode's entropy.
Code: `pgdt_zstd_seek::Resume`. Evidence: `crates/pgdt-zstd-seek/tests/resume.rs`.

### D284 An lz4 index is D128's checkpoint list over frames and blocks, every compressed block `lz4_flex`'s
An lz4 block needs only its frame's descriptor and, where linked, the window before it, so a checkpoint is a frame's
start, before the skippable frames ahead of it, or a data block's header with descriptor and window, placed by D128's
rule, each parcel's CRC-32 recorded: `pg_dump` writes no block or content check, and XXH32 of a part says nothing of
the whole, so a content checksum binds only a decode reading its frame from the header. A legacy block is a checkpoint,
with no window, where the spacing owes one. Its block decoder is the bounds-checked `unsafe` one (RT32). Rejected:
`lz4_flex`'s frame reader, stopping at no block and resuming nowhere; a checkpoint at every legacy block, pallets a
third of the spacing D113 sets by what a pallet shares with `.xz`, which no window's absence moves; trusting a frame's
own checks where it carries them; `safe-decode`, which moves arrow's decoder too. Reopens: an lz4 seek table a writer
ships. Code: `pgdt_lz4_seek::Forward`. Evidence: `crates/pgdt-lz4-seek/tests/index.rs`.

### D285 An lz4 pallet decode is charged the file's largest frame, its first pass the legacy frame's bound
A pallet decode is charged, beside the window it reads, the `decoder_bytes` of the largest descriptor a complete index
states, which the first pass records at every frame header and the cache persists; a first pass's decoders are charged
`pgdt_lz4_seek::DECODER_BYTES_MAX`, fixed at open. Why: a frame has one descriptor, so the file's largest never
understates a pallet decode (unlike `.xz`'s, KD214), while the bound is many times what `pg_dump`'s frames make one hold
and would dominate a worker's charge under a budget that binds; the pass is serial, so re-charging it as larger frames
appear moves a number nothing re-plans. Rejected: the bound for every decode; the first header's descriptor, which a
later frame's larger blocks outgrow; the largest a complete index's block checkpoints state, which misses a frame no
checkpoint sits inside. Reopens: a parallel lz4 first pass. Code: `pgdt_io`'s lz4 adapter, `decoder_bytes` and
`DECODE_BYTES`; `Index::largest_descriptor`. Evidence: `Descriptor::decoder_bytes`.

### D286 A zstd index is D128's checkpoint list over frames and block boundaries, its state walked beside libzstd
A checkpoint is a frame's start or a block boundary with its frame's descriptor and the state it carries, placed by
D128's rule at the larger of the caller's spacing and twelve declared windows, level 3's ratio to D113's, a parcel
start (D320) at the caller's between. Our walker reads that state, never plaintext, libzstd fed block by block
(RT33). A boundary holding an RLE table is a place only where the next block settles its resume (D283): carrying
sequences that fit restated, or its frame's last. Rejected: D113's spacing for checkpoints, a `long` one 5 pallets of
window, or thinned by the budget alone (D319), judging dozens of places per kept one; one spacing, a `long` parcel
twelve windows; holding a run of blocks carrying no sequences until the block settling it, unstated at open, or one
per run, a long run's pallet no narrower; a spacing per frame. Reopens: a libzstd API handing back a decode's entropy.
Code: `pgdt_zstd_seek::Forward`, `Spacing`. Evidence: `crates/pgdt-zstd-seek/tests/index.rs`; I105, RT34.

### D287 A zstd decode is charged the three declared windows it writes, a first pass its first frame's at open, a pallet decode the widest
`pgdt_zstd_seek::decoder_bytes` charges what one decode writes, as D124 does: three windows and its blocks, besides the
window its caller reads, libzstd's copy in its place when resumed. A first pass is charged its first frame's window, or
a resumed index's widest where larger, fixed at open, an archive entry's its readers' (D333); a pallet decode the
widest a complete index states. Why: a pass is serial, so re-charging it per wider frame re-plans nothing (D285), and
libzstd's largest window would swamp every charge. Rejected: that bound for all; the first frame's for a pallet decode,
which a later outgrows; `ZSTD_sizeof_DCtx`, known only once a frame sizes it; libzstd's input buffer, which a
whole-block feed never writes (RT36), or a buffer's capacity past its window; a resumed decode's fourth window, the
caller's twice. Reopens: a parallel first pass; a caller feeding libzstd a block in pieces. Code: `decoder_bytes`,
`pgdt_io`'s zstd `sizing`. Evidence: `a_pass_is_spaced_and_charged_by_its_first_frames_window`.

### D288 A zstd window is refused past libzstd's largest; a decode one reader's floor cannot hold refuses the run
`WINDOW_MAX`, libzstd's largest, is checked from our header parse before any decoder, as D236 checks an `.xz`
dictionary. Every codec's one decode, a `lending_footprint` or a first pass's frontier decode, is
`WorkerMemory::decoder`: `Parallelism::fit` never clamps it, it comes off one reader's floor before a line (D161), and
`Arrangement::resolve` refuses a run whose floor cannot hold it, naming `Holding::Decoder`, before a pass reads a byte.
Why: a decoder sizes itself from the file, so a clamp breaks `--memory` (D83); `zstd --long=31` declares `WINDOW_MAX`
over a size unknown or no less (`FIO_compressZstdFrame`). Rejected: libzstd's default `windowLogMax`; refusing every run
below one reader; refusing at a reader's first draw; `pgdt`'s retention billed off the decode's floor alone, a second
floor beside D165's; the decode checked against the cap; its floor the cap's route alone, under what the ledger lends
(D161). Code: `Arrangement::resolve`. Evidence: `a_decode_one_reader_cannot_hold_refuses_the_run`.

### D289 A zstd first pass refuses a later frame whose decode its run's floor cannot hold, at that frame's header
A source hears its run's floor before the first read (`ByteRangeSource::hint_floor`, a `RunFloor`: `map_file`, a cold
query's settle, each replay stream). A zstd first pass, charged at open (D287), limits its forward decodes
(`Forward::limit_window`) to the widest window whose decode adds to the charged one no more than the floor holds; a
frame past it is refused at its header, before libzstd's context or the history ring grows, as `Holding::Decoder`: the
frame's whole decode, the floor before the charged one, and the least allowance whose floor holds the difference. Why: a
later frame's decode is sized by the file as the first's is, and nothing re-plans a serial pass (D287), so the floor is
the one check left. Rejected: decoding it past its charge, the file then breaking `--memory` (D83); re-planning the run
at the wider window. Code: `Zstd::ceiling` in `pgdt_io`'s zstd first pass. Evidence:
`a_later_wider_frame_past_the_runs_floor_is_refused_at_its_header`.

### D290 A seekable zstd file's index is read from its seek table, every frame's header read for its window
A file ending in the seekable format's footer (RT35) is indexed from its table: frames coalesced into pallets at the first
frame start at or after each multiple of D113's spacing, a pallet's window its entries, each frame held to its entry by
its decode, lengths and any listed checksum. Every frame's header is read too, persisted as
D18's walks are, for the widest window a pallet decode is charged (D287). Why: a table states no window, and libzstd sizes
a sizeless frame's decode by its window; a pallet begins at a frame, storing no history; the reads run once a file (D216).
Rejected: twelve windows apart, a pass's (D286), its ratio bounding nothing here but the pallet's width; the first frame's
window, a wider frame then refusing a valid file; a pallet a frame, or the entries in the index, unbilled (`KD26`); a
CRC-32 a pallet, which only a decode records. Reopens: a writer whose frames outgrow the spacing. Code:
`pgdt_zstd_seek::SeekTable`. Evidence: `crates/pgdt-zstd-seek/tests/seekable.rs`; RT35.

### D291 A local seekable zstd file opens from its table, heads read by the chunk; a table not holding leaves a pass
A local zstd file ending in RT35's footer is indexed at open by D290, no pass run, its table serving windows (D114), its
heads read a chunk at a time. A table not holding is set aside, warned, checksums and all, for a first pass; a frame
header the pass would refuse is refused at open, whatever length its entry lists. A fetched file is read by its pass
(D116). Why: D216's floor of one read a boundary; a table is believed or set aside at open, nothing resting on it yet, a
decode's contradiction a fault; the pass's certain refusals made before a row. Rejected: a read a head; a chunk read
from each head; refusing a file whose table fails, its frames readable; a dictionary alone refused; a head ended at its
entry, a length no pass reads deciding; judging heads past a contradiction, at a refuted table's offsets. Reopens: a
fetched source recommending readers (D2). Code: `pgdt_io`'s `zstd/seekable.rs`. Evidence:
`a_table_that_does_not_hold_is_left_to_a_first_pass`, `a_frame_header_a_pass_would_refuse_is_refused_at_open`.

### D292 A fetched seekable zstd file's pass is held to its table, read at open where it lists checksums
A fetched zstd file's open reads its last bytes for RT35's footer and, where it flags checksums, the table, before the
pass, which holds each frame to its entry: a failed checksum a fault as the pass ends the frame, a place or length
contradicted setting the table aside (D291's sort). A local pass, its table broken, takes none. Why: a frame checked as
it ends, not after every row, a resumed pass alike; a round trip or two against a whole download. Rejected: meeting it
at the end, the download reading it free: every check after the rows, a resumed pass's earlier frames none unless the
cache kept their XXH64s; fetching it beside the pass, a pending state to save one round trip; a table listing no
checksum read, its lengths able only to warn; every head read, a round trip each. Reopens: a fetched source recommending
several readers, D291's open serving it. Code: `pgdt_zstd_seek::Forward::check_against`, `pgdt_io`'s `fetch_table`.
Evidence: `a_remote_seekable_zstd_file_s_pass_is_held_to_the_checksums_its_table_lists`.

### D295 A first pass decodes ahead of its readers where their rows are gathered or checked, and inside its reader's read elsewhere
Where rows are gathered or checked, the pass has a thread, the budget its bill (D344), the frontier decodes on the kept
thread (D126) or a read there first, parcel by parcel into the parcel cache (D332), at most three unread; a fetched
one's as a task its reads await. Why: a thread there shortens every codec's wall. Rejected: one elsewhere, winning no
cell; fewer unread, slower in a cell; a depth off the allowance, moving where statistics are lost (D85); its own queue;
a thread held on the network; speculating as gzip (D125), failing at a reused table; a read across parcels pooled,
waiting on itself (D5). Accepted, against "A default runs as fast as the allocation permits": a default gzip parse in a
gibibyte seats two workers, one ahead three, in two fifths less wall. Reopens: elsewhere, a cheaper zstd decode (D286)
or dearer scan; the depth, P22 changing who is carved first. Code: `first_pass/ahead.rs`. Evidence: `first-pass-thread`,
`frame-first-pass`, `runs/51.8.2-{parcels-ahead,review}/`, `runs/51.10-review/`.

### D345 A stream still being indexed is cut as its pass files it, a parcel a piece, and the leader waits for the cut
Where a first pass runs ahead (D295), its advice places a leader's pieces (`Placing`), each ending where the parcel it
begins in does or, begun in none, where the next begins; with the pass at rest and none out, as an archive's entry
begins (D333), one is a read alone. The leader waits for the next beside the pieces out, on no thread. `N` workers seat
`N - 1` readers, the decode the other's (D344), a gzip pass's tasks sharing their threads (D346). A block's first piece
reads what its leader read in step from a copy the pass keeps, the read its bill holds. A failed frontier answers what
lies before it, and what stopped it to each read past, a piece dropped perhaps the first. Why: a parcel filed is
decoded, so a cut inside a pallet costs none. Rejected: a method on the source; pieces cut past what is filed, a reader
held waiting each; the leader's text decoded again, its pallet with it. Code: `partition.rs`, `first_pass/ahead.rs`,
`run_region`. Evidence: `tests/first_pass_ahead.rs`, `first_pass/tests/ahead.rs`.

### D346 A gzip file's tasks and the readers of what they decode divide one count, a thread taken as it is wanted
The frontier keeps one thread of the count, and the rest are its tasks' and the fold's pieces' (`Division`, the dump
owner's). A piece takes one as it is cut, those whose own rows are read by then holding none; a task takes a free one
until it is done; a piece refused is given the next. Why: the best split moves with the count and the rows' cost. What
they hold is billed apart (D344), so the division is of threads alone. Rejected: a fixed split; a task scanning the
text it inflated, which crosses no thread, and read slower at every count for more CPU and memory; the readers seated
taken off, which leaves the tasks none; a thread given back between cuts, level in every reading; a method on the source,
a tar's member being read through another (D327). Code: `holdings/division.rs`, `run_region`, `Ahead::top_up`. Evidence:
`a_gzip_file_s_tasks_and_readers_divide_the_count`, `runs/51.9-gzip-fold/`, `runs/51.9.2-gzip-entry/`,
`runs/p51-proto/`.

### D347 A gzip task's text is copied into its parcel, a parcel being one slot whoever fills it
The frontier copies what tasks decoded into the slot of the parcel it files. Why: a slot's
length is what a parcel holds in memory, so a bill states it. Rejected: the parcel left as stretches of the tasks'
buffers, a few percent faster over one wide block at many workers, where a buffer lent again keeps the pages its longest
text touched (D124), so short texts hold long buffers and no bill can say how much; short texts copied and long ones
lent, a second form of parcel for that gain; the reader copying, slot and buffers held at once; lending where the
allowance is ample, the bound still missing (D295); a parcel ending where a task's text does, no extent of the index's,
so dropped at the hand-over; a task decoding into the slot, its end known only once decoded. Reopens: the copy holding
back a run by clearly more, with a bound a bill can state. Code: `Filling`. Evidence: `runs/51.9.1-stretches/`.

### D296 Each codec's positioned read is a leaf crate of its own, its adapter the one production module of `pgdt-io` naming it
`pgdt-zstd-seek` and `pgdt-lz4-seek` sit beside `pgdt-gzip-seek` and `pgdt-xz-seek` beneath `pgdt-io`, by D127's rule,
each with its own index and oracle, and each decoding the bytes it is fed and reading no file, so an archive entry's
de-framed bytes feed it as a file's do. What the codecs share is a shape, a checkpoint being two offsets and a state,
and the state is the part each owns. The first pass's codec-neutral shell is `pgdt-io`'s, over a trait each codec's
adapter implements, and the openers dispatch on the recognised format, never on a codec's name. Rejected: one crate for
zstd and lz4, an extraction nobody would want; gzip's checkpoint list drawn into a crate every codec builds on, generic
over the one part each owns; a module of `pgdt-io` (D127); the shell left in `deflate/`, a new codec's pass reaching
into gzip's. Reopens: two codecs whose checkpoint state is one. Code: `crates/pgdt-zstd-seek/`,
`crates/pgdt-lz4-seek/`, `pgdt_io`'s `PassCodec`. Evidence: `scripts/layering.py`.

### D326 Every codec's first pass is one pass, generic over what each adapter reads of its leaf crate
The frontier, the decode behind it, which of them serves a read and the feed each steps over are written once, over a
trait each adapter implements. zstd's window refusal (D289) and its warning on a seek table set aside (D292) are hooks
the others answer with nothing. A gzip file's frontier hands its tasks out and takes them back within its own step
(D125), so the pass knows only that a step may need no input, or wait. Why: the codecs' names put aside, the passes were
one. Rejected: a gzip file's pass apart, a second copy of the decode behind; an entry's pass (D331) as the parallel one
with no task, one more framing where members are searched for; a trait in a crate beneath the leaf crates, each licensed
apart (D296). Reopens: tasks that place or serve what the frontier's step does not see. Code: `pgdt_io`'s `PassCodec`,
`ForwardDecode::lift`. Evidence: each adapter's tests; `a_lifted_frontier_takes_the_reaches_its_tasks_decoded`.

### D331 A stream's end is told or met, and the pass over it keeps which
A decode pulls its stream's bytes through a positioned read stating a length or none. A serial first pass keeps where
the stream ends: the length told at its open, a read short of which is refused, or the offset where a read of its
frontier, or of the decode behind it, first fell short, which every later read is held to. A resumed pass is always
told, no index being saved of an entry unfinished, and so is gzip's of a file, whose length cuts its reaches. Why: a
custom archive's entry states no compressed length, ending at a zero chunk length (I109). Rejected: the pass asking
the stream for the end it met, which one told its length never meets; the entry's chunks hopped for
its length before the pass reads them, each visited twice. Reopens: a pass cut into reaches over a stream stating no
length. Code: `pgdt_io`'s `Positioned`, `Pass`. Evidence: `first_pass/tests/unmet.rs`.

### D305 A zlib stream is read as a gzip file of one member, each parcel's Adler-32 beside its CRC-32
A custom archive's gzip entry is a zlib stream (I112): the same deflate data in other framing. So the decode, its walk
of a static block and the placement rule are gzip's, an index states, and a cache saves, which framing it is of, and
its first checkpoint is the stream's header. No CRC-32 gives an Adler-32, so each parcel records both and a resumed
decode combines them to compare the trailer (D297); a pallet decode compares the CRC-32. Bytes after the stream are
refused. The BGZF walk and the parallel pass read gzip's framing alone. Rejected: recognising the framing by its first
bytes, which the caller is told; the inflater's own zlib mode, whose check is its state and cannot be seeded at a
resume; the Adler-32 in place of the CRC-32, the weaker check of a parcel. Reopens: an entry inflated ahead. Code:
`pgdt_gzip_seek::Framing`, `Check`. Evidence: `a_resumed_pass_compares_the_whole_stream_s_adler`,
`a_stream_is_indexed_as_a_member_of_the_same_data_is`.

### D297 A writer's checks are verified where a decode reads them whole, and `pgdt info` names no file's checks
A first pass verifies each check its writer left, a zstd frame's content checksum, lz4's content and block checksums and
a seek table's per-frame ones, but a whole frame's where it resumes inside, and records each parcel's CRC-32 besides,
but whole BGZF members' (D128), which every later decode compares. A frame with none, as every `pg_dump` one, has its
first pass trusted, as a plain dump's is, and no codec's checks are a line of `pgdt info`; the manual says what each
codec checks. Why: no persisted fact says whether a one-pallet file's frame carried a check, a frame-start checkpoint
holding no descriptor, and a line flagging zstd or lz4 alone would leave xz's `--check=none`, which verifies nothing,
unremarked. Rejected: `info` calling it unchecked, a strict parse's word; a line naming each codec's, nothing a user
acts on that the manual does not say. Reopens: a user needing a file's checks. Code: `pgdt_zstd_seek::Forward`,
`pgdt_lz4_seek::Forward`. Evidence: the leaves' `tests/refusals.rs`, zstd's `seekable.rs`.

### D20 The library never replaces cache data automatically
A cache not ours, damaged (its CRC-32, no save left whole, D318), another build's or another file's (stored size, or a
compression layer the source contradicts) is mostly a wrong path or changed file: every open refuses it
(`CacheMode::refusal`), before the dump is read past its magic, or a fetched zstd's seek table, where the probe answers;
a damaged window as a decode reads it (D114), no flag named, a re-run accepting the cache unless it resumes there.
`--overwrite-unusable-cache` starts cold over one recognisably ours, for a file replaced under its name; bytes not ours,
there or at its `.head`, never. Rejected: the flag starting cold mid-run (rows may have streamed); a cold start (a
silent re-scan after a typo or upgrade, or a lone map lost); the guard in the save (an embedder cannot override it);
keeping a damaged one from the flag (nothing readable lost); `load` checking size alone (a claimless open gets another
file's map); damage as only what fails to decode (a window's resumes a pass into wrong rows).

### D21 Identity is `stored_size()` plus weak signals, in an opaque enum
`stored_size()` keeps the staleness check a `stat` where `extent()` needs a decompressing source opened first.
`SourceIdentity` is opaque, read through signal accessors, so a local and a fetched file compare rather than refuse; a
directory is compared by its files (D310). Between runs a weak signal — modification, origin (D87) — is advisory, warned
and never persisted, binding only under its own `StrictIdentity` term, absence included. During a run a change is an
error, checked where asking is cheap: locally at the save's cadence (D62), at run end and before a failure is reported
(the failure is often the change); remotely by a precondition on every ranged GET. A source nothing can pin is refused
unless `NONE`. Rejected: a check per chunk (rows still reach a caller first); an unpinned run merely warned of.

### D87 A remote cache is named from the URL, and the origin it records is advisory
Default `./<last URL segment>.pgdt`; no last segment is refused by name. Another origin is a diagnostic, the stored
size still refusing (D20), so same-named dumps of equal size from two hosts in one directory read each other's map with
a warning. A local cache records none, its default sitting beside the dump. The origin is the URL without its query,
fragment and userinfo, a presigned URL's query being its credential and another at each signing; requests keep it whole,
and messages show the origin, `?…` marking a query left out. So objects only a query tells apart are one origin, as they
share a default cache path. Rejected: a canonical path as a local origin, advisory after every move; leaving out the
signature parameters known, which leaks one unknown; a digest of the query, new at each signing. Code:
`source/remote.rs` (`recorded_origin`, `shown_origin`).

### D90 The DataFusion provider reads only a complete cache, never maps
`PgDump::open` believes only a cache reaching the file's end whose identity checks pass, and refuses anything short
naming the mapping pass that builds it; `pgdt sql` never parses, a parse wanting `pgdt`'s discovery, interrupt guard,
status lines and cache rules. So every block a table owns is seen (`KD6` is the cold query's), a schema is stated from
every block's census, no database's DDL is unread, the partitioned replay is always available, and there is no partial
map for a dropped stream to keep (D26). Rejected: falling back to a cold query's early-stopping map, which brings each
of those back. Code: `datafusion_pgdump::PgDump::open`.

### D310 A directory archive's identity is each file's, `toc.dat`'s and each table's, the watch widened once they are named
A file of another size, name or presence refuses the cache, naming it; a time that moved warns (D21), a copy's all being
new, and binds under `time`. During a run the same `stat`s are made at the save's cadence (D62), a time alone an error.
They are named by the table of contents, read after the watch is taken, or by the cache's map: `SourceWatch::widen`
takes the rest into the baseline, `toc.dat` held to what it was. Large objects' files and listings are in none, a `stat`
each for bytes no row rests on; so the extent is what the map laid, not what lies there now. The cache is `<dir>.pgdt`
beside the directory, a path ending in no name resolved first. Rejected: the sizes' sum and the newest time, the same
`stat`s naming no file; a descriptor held a file, as many as tables. Code: `cache/identity.rs`, `cache/open.rs`.
Evidence: `a_cache_is_refused_by_the_file_that_changed`.

### D317 One run writes a cache at a time, by the kernel's lock on its file, and a run it stops saves nothing
Held by `flock` (RT37) on the cache's file from a writer's claim to its end. A `parse` claims at its open, before it
reads the cache, and is refused, as is a scan of the preamble alone, before it reads the dump; any other run asks at
its first write, so one writing nothing never asks, and goes on unsaved, warned once. It asks on the file it read: a
map saved there since, told by its count of saves and its end, is the later, kept. A cache not yet written is claimed
by an empty file, read as no cache and gone with its lock where the run saved nothing. A filesystem refusing locks is
written without, warned. No row rests on the lock. Rejected: `fcntl`'s POSIX lock, the process's, so a second open
passes it and either's close drops it; a lock in memory, unseen by another process; a lock file, a second file left;
waiting, a `parse` hung on another; a query asking before it reads, refusing a `parse` for nothing. Code: `CacheWriter`.
Evidence: `tests/cache_writer.rs`.

### D22 `Held` is its own type and `CACHE_FORMAT_VERSION` is bumped freely
`Held` is its own type: an incomplete cache is usable, `Disabled` is about the caller and `Replacing` carries its reason
to every caller. `CACHE_FORMAT_VERSION` bumps on any persisted reshape, a parse fix changing what a span or the metadata
holds included, and the bump is recorded nowhere: an older cache is refused until replaced by the flag or deleted (D20),
which is what a user hears of first. Rejected: an unbumped parse fix, its cache answering as the old parse did. Code:
`pgdt_model::CACHE_FORMAT_VERSION`.
