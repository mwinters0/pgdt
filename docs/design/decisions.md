# Decisions

The decisions the code cannot explain: shapes kept for a deliverable not yet built, defaults chosen over an alternative,
and obvious changes measured or argued and refused. Nothing here says how the code works (the named module does) or
quotes a number (`measurements.md` does, by figure id, as the invariant registers do by `I<n>`/`RT<n>`). Each entry lives
in its topic's file under `decisions/`, which opens with what the topic is and is read on its own; this file is the
index and the citation target: cite as `docs/design/decisions.md`, "D12". The rules, the caps and the meter included,
are `docs/process.md`, "The decision register".

<!-- decision-watermark: D349 -->

## I/O, memory and parallelism
[`decisions/io.md`](decisions/io.md)
- **D1** The library never spawns threads by surprise
- **D2** A local plain file, and a local stream still being indexed, recommend a ceiling, of the CPU quota at most; an indexed one that quota as a count
- **D336** An archive with a compressed entry recommends what a dump compressed so does, by the widest of its streams
- **D201** A ceiling is probed from one, a wider width kept only past the margin over the width kept
- **D202** The probe's margin is read once off its lap table, and judged by every sitting after
- **D203** A provider's replay takes the session's `target_partitions` as stated, on any device
- **D337** The pgdump scans of one DataFusion session draw from one budget, each from planning until its plan and streams drop
- **D3** The memory constants, and what each one is
- **D83** `--memory` states what the process may hold; one carving serves stated and discovered
- **D157** A run's held lines draw from one ledger its arrangement carves, waiting in file order
- **D160** A read over mapped blocks carves its longest line at its query's factor, then plans under that arrangement
- **D161** A line one reader cannot hold is refused at the floor, whatever the count, a mapped read before its first byte
- **D211** A memory refusal ends in the least allowance its own carve admits it at, and names where it came from
- **D187** A held tuple's row is mapped past its chunk and charged at twice the unit, read as its reader's line
- **D188** A run's largest row excess is recorded, and a query carves it beside its block's longest line
- **D189** A row past twice its tuple is sized at its `)`, its reader stopped at its `(` to draw the excess first
- **D190** A run's reader is charged its line's rows at twice its chunk, carved by a query for each reader
- **D191** A run's reader draws its line's rows at each chunk it reads a run in, stopping at a run's opening line
- **D162** A parked reader's pool share is given back as it parks; the budget and the arm stand
- **D324** A run registers its readers with its dump's owner, which sums the runs reading
- **D327** An opened dump's sources read into its owner's pools, one a read unit, and travel paired with it
- **D332** Every compressed source of a dump draws from its owner's one decode budget
- **D342** A fold tells its source how far it has come, and a compressed one keeps the parcels still wanted
- **D330** What a dump is, is asked of the opened dump, its indexes by stream with it, a source answering for reads alone
- **D163** Lines and statistics past the room park the latest readers; a line alone is admitted once they have
- **D4** A budget is solved against a source's cost, never divided by it
- **D344** A first pass is billed once, its parcels ahead with it, and each worker beside it a parcel and a read
- **D5** A wait is a permission the read loop grants
- **D6** `ByteRangeSource` mirrors `object_store` and is dyn-compatible
- **D280** A source's synchronous read is optional, one body with its async read; a fetched source declines
- **D281** One thread reads and scans a chunk: a reader's synchronous stretches are jobs on a thread it keeps
- **D7** `partitions()` says where and at what cost, never whether
- **D8** The cut is one pallet wide, sized apart from the charge
- **D325** Each read of a piece's own rows ends where the parcel it begins in does, so a piece holds the parcel it is in
- **D343** A piece read by chunks holds the parcel it is in from one to the next, by a read its reader asks for
- **D10** mmap, `fadvise` and double-buffered readahead are refused
- **D11** Limit discovery takes a root; the seam is crate-private
- **D12** Workers are `spawn_blocking`; no runtime flavour is imposed
- **D13** The allocator is the binary's choice; the one binary composes DataFusion's CLI and links mimalloc
- **D166** `pgdt` sets mimalloc's purge delay first in `main`, a default the environment overrides
- **D165** What the allocator keeps of what it frees is one bound the binary states, held beside every arrangement

## The compressed source and the cache
[`decisions/compressed.md`](decisions/compressed.md)
- **D14** Recognition sniffs content; the `.xz` layer is a leaf crate of ours, changed where it falls short
- **D15** A read decodes parcels and retains them; reading one in pieces is the fallback
- **D18** The seek table is persisted and identity is three-state
- **D19** A budget decline is a `PlanNote`; a non-seekable file is warned, not refused
- **D112** `pgdt-gzip-seek` inflates through zlib-rs, by `libz-rs-sys`'s zlib C API
- **D113** gzip's checkpoint spacing is the block `xz -T0` writes by default
- **D114** The cache's file is the store of its windows, each written once, and its map beside it until a parse finishes
- **D318** An unfinished cache's map is a journal of frames, read as far as its last whole save
- **D115** A first pass keeps its windows in the cache's file, or in one with no name where it has none
- **D319** A stream's checkpoints are kept while their windows fit a share of its stored bytes, whatever the codec
- **D320** Every parcel has its own start, its offsets and CRC-32; a checkpoint is a decode's start and its window
- **D321** A pallet's decode stops at each parcel's end, lz4's and zstd's at the next parcel start's compressed offset
- **D322** A local reader decodes a pallet a parcel at a time, a decoder standing between its parcels
- **D323** A fetched reader fetches a parcel's compressed extent, a decoder standing between its parcels
- **D116** A forward pass coalesces BGZF members as the walk does, so a fetched BGZF file is read by a first pass
- **D117** A parallel first pass speculates with a decoder of `pgdt-gzip-seek`'s own, and hands out only the engine's plaintext
- **D118** A checkpoint inside a static block is placed by walking its codes beside the engine
- **D120** A parallel first pass gives decodes a room of their own, and places its speculations a lead ahead
- **D121** A parallel first pass cuts its file into reaches of rapidgzip's length, four input chunks
- **D122** A speculation's guess is cut at a bound on its events and on its bytes past its reach, and continued
- **D123** A taken reach's decode records a BGZF member as its start, header and end, three events a chain read counts
- **D124** A gzip first pass charges a task what `pgdt-gzip-seek` bounds it to write, and frees no decode buffer while it runs
- **D125** A parallel first pass hands out no speculation from when one finds nothing until its frontier crosses a block or member start
- **D126** A local gzip first pass's async reads keep its frontier on one blocking thread from read to read
- **D127** `pgdt-gzip-seek` is a leaf crate of this workspace: a gzip index of our own over a bought inflater
- **D128** A gzip index is one checkpoint list, the first full pass's by-product, each parcel checked by its own CRC-32
- **D283** A zstd checkpoint resumes through stock libzstd as a dictionary, a repeated RLE table restated
- **D284** An lz4 index is D128's checkpoint list over frames and blocks, every compressed block `lz4_flex`'s
- **D285** An lz4 pallet decode is charged the file's largest frame, its first pass the legacy frame's bound
- **D286** A zstd index is D128's checkpoint list over frames and block boundaries, its state walked beside libzstd
- **D287** A zstd decode is charged the three declared windows it writes, a first pass its first frame's at open, a pallet decode the widest
- **D288** A zstd window is refused past libzstd's largest; a decode one reader's floor cannot hold refuses the run
- **D289** A zstd first pass refuses a later frame whose decode its run's floor cannot hold, at that frame's header
- **D290** A seekable zstd file's index is read from its seek table, every frame's header read for its window
- **D291** A local seekable zstd file opens from its table, heads read by the chunk; a table not holding leaves a pass
- **D292** A fetched seekable zstd file's pass is held to its table, read at open where it lists checksums
- **D295** A first pass decodes ahead of its readers where their rows are gathered or checked, and inside its reader's read elsewhere
- **D345** A stream still being indexed is cut as its pass files it, a parcel a piece, and the leader waits for the cut
- **D346** A gzip file's tasks and the readers of what they decode divide one count, a thread taken as it is wanted
- **D347** A gzip task's text is copied into its parcel, a parcel being one slot whoever fills it
- **D296** Each codec's positioned read is a leaf crate of its own, its adapter the one production module of `pgdt-io` naming it
- **D326** Every codec's first pass is one pass, generic over what each adapter reads of its leaf crate
- **D331** A stream's end is told or met, and the pass over it keeps which
- **D305** A zlib stream is read as a gzip file of one member, each parcel's Adler-32 beside its CRC-32
- **D297** A writer's checks are verified where a decode reads them whole, and `pgdt info` names no file's checks
- **D20** The library never replaces cache data automatically
- **D21** Identity is `stored_size()` plus weak signals, in an opaque enum
- **D87** A remote cache is named from the URL, and the origin it records is advisory
- **D90** The DataFusion provider reads only a complete cache, never maps
- **D310** A directory archive's identity is each file's, `toc.dat`'s and each table's, the watch widened once they are named
- **D317** One run writes a cache at a time, by the kernel's lock on its file, and a run it stops saves nothing
- **D22** `Held` is its own type and `CACHE_FORMAT_VERSION` is bumped freely

## The `.xz` addressing layer
[`decisions/xz.md`](decisions/xz.md)
- **D212** `CompressedSource` is `&self`, fill-or-EOF, `io::Error`, and asks for no auto trait
- **D213** A source may lend its bytes, and declining is always correct
- **D214** The window is in the file's coordinates, refuses what it lacks, and validates nothing
- **D215** The window's backing is generic, and its impl adds no capability to it
- **D216** The walk's floor is one round trip a boundary, met by one refill policy, and no stride beats it
- **D217** The walk's failures are three, and the lines between them
- **D218** The crate fetches nothing: a sourceless `Layout` and a footer walk the caller drives
- **D219** The file's end is the walk's, and its panics name only a fault outside the file
- **D220** The seek table is a plain value with public fields, its serde form an installed base
- **D221** Every table field is an `xz --list -vv --robot` column, or one derivation from them
- **D222** The filter chain is not in the table
- **D223** `first_block_dict_size` is a fact about one header, and `Option` spells the one absence
- **D224** `validate` asks "could a walk have produced this", and re-injection reads nothing else
- **D225** The reader's table is shared, not cloned: one `Arc<SeekTable>` aliased both ways
- **D226** Shape and cost are queries on the table; the reader forwards only `Layout`'s
- **D227** The backend is `liblzma` by default, and `xz4rust` is the unsafe-free build's
- **D228** The seam holds no container knowledge, and buildability is declared there
- **D229** Both backends compile and are chosen at run time; the choice resolves before the walk
- **D230** The `xz4rust` arm synthesizes a one-block stream, and that fixes its features
- **D231** `PayloadDecoder::new` stays fallible, and the `xz4rust` arm earns it by parsing eagerly
- **D232** Decoder reuse is a `--cfg`, and exists only to be measured against
- **D233** The seam takes either slice empty, and the `xz4rust` arm pays for it
- **D234** A fault is classed by phase, and in the trailer by position
- **D235** `BlockDecode` holds no source, and a loan sits beside the owned buffer
- **D236** The memory limit is checked from our own parse, in dictionary bytes, before any backend object
- **D237** The reader owns its decode state, behind `&mut self`
- **D238** `read_at` fills the buffer or the stream ended, and so does a range read
- **D239** `Layout` is a value the reader holds, and the reader keeps every forwarding method
- **D240** What one decode holds is one number, its terms reachable apart, and `memlimit` is neither
- **D241** Verification streams with the block, `Verify::Full` by default, and a seek away completes the check
- **D242** Continuing or restarting is arithmetic, pinnable without bytes
- **D243** `Builder::new()` is the only configured entry point
- **D244** One `#[non_exhaustive]` `Error`, one coordinate space, and `compressed_offset()` an `Option`
- **D245** `BlockDataError` means the block did not decode, not that the coder derailed
- **D246** A panic names no offset in a file and is reachable by no correct caller
- **D247** The pieces are a second product, and a task carries its block's *resolved* check
- **D248** A block handle is rooted on its task, completed by an explicit call, and forward-only
- **D249** Advancing a handle past its own block is a refusal placed in the uncompressed space
- **D250** `decode_into` fills the caller's slice or refuses it
- **D251** A range is clamped, never refused, and its handle borrows nothing
- **D252** A range read has two bounds, neither defaulted, whichever binds first — and a clamp, never a refusal
- **D253** Every size in a plan is the range's own, dictionary included
- **D254** One fetch policy at every worker count, and two spare windows above one
- **D255** The pool is `std` alone: one ascending fetcher, one shared queue
- **D256** Exactly N slots: a worker takes its slot before it takes work
- **D257** `Drop` is the only cancellation, and a pool that will not spawn is a serial read
- **D258** The slot and the copy are the price of ordered, verified delivery
- **D259** The command line follows `xz` first: flags, arity, and the size grammar
- **D260** Three exit codes, and `-q` and `-Q` independent
- **D261** The binary reads through `read_range`, and finds the unsupported check itself
- **D262** The sidecar is a flat JSON envelope the binary owns, and a bad one is never silently re-walked
- **D263** A fixed default budget, and a ceiling reported beside the footprint
- **D264** The binary publishes no figure; its evidence crosses a process boundary
- **D265** The harness is its own member, and the dev-dependency cycle it makes is kept
- **D266** No edge names a backend but the library's dev-dependency on itself
- **D267** Two check implementations, chosen by `cfg`, and no `safe-checks` feature
- **D268** The unsafe-free build is reached by absence, not by features, and its SHA-256 is written here
- **D269** Every check is this crate's, and every structural CRC32 routes through the same swap
- **D270** `xz` is the oracle, and it answers at two levels
- **D271** What the sweep is, and a harness binary the build's features change names those it ran under
- **D272** The gate's cost is the constructed corpus's, and four cuts are refused
- **D273** `bulk-blocks.xz` is out of the byte differentials, and in the block-level ones
- **D274** The walk is gated on a call count, never on a clock
- **D275** A decode has two width axes, and the block-level check varies the input one
- **D276** The corpus is generated, not committed, from synthesized input, and answers to two things only
- **D277** Chosen ranges for the bulk read, and claims about the pool's own state
- **D278** The footprint's oracle is the kernel, and the bound is two-sided
- **D279** The request sequence is gated by five fetch policies and a derivation, not by the machine against itself

## The scanner
[`decisions/scanner.md`](decisions/scanner.md)
- **D23** The scanner owns no row it scans but a run's, and only the whole `COPY` grammar is structural
- **D138** A row its reader holds no byte of is streamed once a whole chunk passes inside it
- **D139** A line past its chunk grows in a mapping of its own, by `mremap`, in huge-page steps
- **D158** A reader draws what its carry will hold before absorbing a chunk, dropping that chunk while it waits
- **D164** A line is held to I71's bound, a constant measured before each read is absorbed
- **D172** The scanner ends a statement at psql's `;`, and where the map's fallbacks close one left without it
- **D173** A unit held across lines is carried with the lines after it, joined a line at a time past its chunk term
- **D174** A `TABLE DATA` entry no statement follows is a run of no rows, listed where the DDL declares its table
- **D175** A run's row is written by the scanner as the reader closes its tuple, lent by the scanner, not the event
- **D192** A statement restating the header and width of the one before keeps the layout that one settled
- **D193** A run whose reader reads no row has each tuple checked, its row not written
- **D194** A run's piece answers relative to where it was entered, and its pieces fold in file order
- **D195** A tuple straddling a piece's limit is the piece's own, and its exit is the read at the limit and the place it stands in
- **D196** A run's piece is cut at a cut line, guessed from it, and numbers its lines from the line it is handed
- **D198** A run's piece read from a source reads under its entry's state and draws as the serial read, what it holds first
- **D204** A run reads what `pg_dump` writes and SQL constants, never an expression; a statement past them refuses its table
- **D208** A run has the columns a `COPY` of its table lists; a plain run through its root reads in the root's order
- **D209** A tuple is transcoded to one `COPY`-text row, the one row form inside
- **D25** Parallelize what is CPU-bound
- **D26** Cancellation is `map_file`'s argument, polled per chunk, closed block or leader piece by the mapping passes alone
- **D27** UTF-8 is validated once per chunk; `unsafe` is denied everywhere and allowed at the site that needs it
- **D28** One row split, shared unconditionally
- **D29** Refused micro-optimizations on the row path

## The file map and the preamble
[`decisions/map.md`](decisions/map.md)
- **D30** A span is classified by the grammar; the TOC anchors and enriches, never required
- **D31** `Span::toc` is "belongs to", vetoed after classification; boundary rules that read as bugs
- **D33** Bulk regions are one span kind; the scanner skips large objects and reads `INSERT` runs
- **D34** `DumpIndex` stores no fact twice but sortedness, `metadata`, `scanned_through`, roles, tablespaces, a block's row count, a follow-on's header and an archive's names and places; whole-file facts need `is_complete`
- **D35** The census is type-blind, records both dimension bounds, and runs at the data level
- **D96** The unrepresentable count rides the census, typed by the DDL, in two tiers, under a recorded calendar
- **D36** The preamble grammar dispatches on fixed keywords and never guesses
- **D328** A plain file holding a dump that names no database by `\connect` beside another is refused, at its version header
- **D133** TimescaleDB's catalog rows are recorded as text on their own blocks, on the leader's loop, at every level
- **D140** A block's longest line is recorded in the map, its start and length, by every pass mapping it
- **D167** A block's identity is derived from its address, ordered in dump order, and never persisted
- **D298** A position is an offset and the archive entry it counts in, one type the errors, the ledger and a block's identity hold
- **D299** A block is read through its own source, resolved in one place, and its positions come from its address
- **D300** A statement the schema is folded from is a type apart from what tiles a file, and the fold is told its cut-off
- **D301** A database's collation and encoding are its `CREATE DATABASE`'s options, folded as a statement and judged by name
- **D302** A block the map lists and no pass has read is a type of its own, read as a pass maps one before any back-fill
- **D303** An archive's map is built whole at its open from its table of contents, its data listed and not read
- **D304** An uncompressed custom entry is read through a source de-framing the file's, a cold query its table's alone
- **D306** An archive entry's checks are met before what its rows say is kept, and its readers' charge is the file's to carve
- **D307** An archive stating no place is walked as far as a read needs, each place found its map's
- **D308** How an entry is compressed is the entry's to state, the header's method decoding nothing
- **D309** A directory archive's files are laid end to end in its map and found as `pg_restore` finds them, and no read goes through the offsets
- **D311** A directory's entry is read through its own file, advised as a plain file and recommended as its archive
- **D312** A directory's file not whole condemns its entry alone, and its large objects are answered for by a `stat`
- **D313** A directory's compressed file is read as a compressed dump is, its stream the whole file, and ending inside it is a cut
- **D333** An entry's index is the dump's once a read has finished the entry, and what a reader is charged covers either read
- **D334** A custom archive's compressed entry is read by position through its chunks, entered where its first pass found its parcels
- **D335** An uncompressed custom entry is cut at a chunk every checkpoint's spacing, kept by its first read, each reader keeping its own place
- **D314** A tar's entry is read through its member, hopped to from where the last ended, its large objects one span where it ends whole
- **D315** An archive's map over a file of no known length ends where the file is shown to run, and grows as reads show more
- **D316** An archive under a local whole-file compression is met by the preamble scan, which reads its map as an open does
- **D168** A block is its header, its address and its record, the record shared and copied on write
- **D169** One recorder takes a block's rows, a held row split once, and a piece observes rows alone
- **D170** A block is opened in one place under its pass's policy, and a back-fill's re-read merged by the record's one rule
- **D176** The map records the `standard_conforming_strings` stated at its frontier, which a pass resuming there lexes under
- **D177** A run's record holds the line of its first statement a read cannot take, and apart, of its first holding a `\v`
- **D179** A run's tag records the `standard_conforming_strings` it opened under, and every resume states its setting
- **D180** The map records the line psql numbers each block's header and its frontier on, which every pass counts from
- **D181** A run's checkpoints are the first tuple in each window of its data, each with its statement's head
- **D182** A run's rows reach a recorder at its first written row; one a read could contradict keeps only its refusals, a `\v` one all
- **D183** A run's refused field is raised as its statement closes, named by its `;` line, its tuple's place and offset
- **D184** A back-fill re-reads a run whole from its first statement, keeping every checkpoint either read placed
- **D197** A run's piece records its first statement apart, ended as the piece is folded, and holds a later one's refusal

## Type resolution and decoders
[`decisions/types.md`](decisions/types.md)
- **D37** The bar: the dump alone determines the value
- **D38** The ADBC driver's shipped release is a floor, swept from the catalog
- **D40** The comparison is decided per declared type, in the same arm
- **D43** `NestedPlan` travels beside the `DataType`; the census speaks after the DDL and moves the pair
- **D45** Strict decoders apart from permissive parsers; decode and render allocate only what they return
- **D143** An input grammar is a walk, read a part at a time
- **D144** A long field's reader is a push machine fed its runs, looking at no byte past its run
- **D145** A whitespace run whose end decides it is fed on into the part and rewound, never held
- **D146** A grammar asking of a byte it has not read reads on as each answer; a number never reads ahead
- **D156** `Unescape` hands a field's text on a stretch at a time, an escape read whole where its run holds it
- **D205** A bare number is the constant the server makes of it, assigned as its column's cast assigns it
- **D206** A bit-string constant is the `bit` the server makes of it, assigned as its column's cast assigns it
- **D207** `information_schema`'s five domains are their base types; an extension's undeclared domain is our shortfall

## Batches, streams and the leader
[`decisions/batches.md`](decisions/batches.md)
- **D46** Zero-copy views are top-level `Utf8View` only, and `max_source_span` alone bounds a batch in flight's pins
- **D141** A long value is decoded once beside its line: a `bytea` into its column, an escaped text as its own block
- **D153** A nested value is decoded into its builders as the output grammars' walk reads it, its tier tested by a walk of its own
- **D154** A decode factor is what a column's reserved builders and walk hold per text byte; a query's, its largest
- **D159** A query's drawn line ends its batch, and a replay returns every draw before it yields
- **D84** The batch span is carved with the readers, at its floor, and spent before the count is cut
- **D48** Mapping and replay are separate passes, and `splice` owns the seam
- **D49** One target per query, the early stop conservative, and `ResumeToken` opaque, fingerprinting the query
- **D131** A table reads its blocks and every descendant's, projected to its columns; a parent's cold pass runs to the end
- **D132** Whose rows a table holds is chosen per read and stated per dump; a cold pass learns no mode
- **D134** A compressed chunk refuses wherever the DDL's walk reaches it; a chunk's cold pass runs to the end
- **D135** A hypertable's findings are the file's diagnostics and each read's notes both
- **D136** What refuses a read is one finding of the file per root or hypertable, and no read's note
- **D178** The partition-order finding is `pg_dump`'s, keyed on its comments, its plain run told by its columns
- **D137** TimescaleDB is read from its Apache source alone, its catalog by column name at any release; no chunk is decoded
- **D51** A segment's offsets are search bounds, and a resync is a real read
- **D185** A replay enters an `INSERT` run at its first statement or a checkpoint, its written rows copied into its batch
- **D52** The worker is fused, a block's pieces fold as they finish, and the earliest failing piece is the error
- **D340** A piece counts against the width until its own rows are read, over a source cut at its pallets
- **D348** A piece past its own rows draws on the run's ledger for a decode it makes there, with its line
- **D341** A block is widened by one piece a fold, entered at the width where its end is stated, or left to its reader
- **D199** A run is offered whole at its start, read alone until a statement keeps its layout, then folded as a block is
- **D93** A dynamic filter's rows are evaluated only under `pgdump.dynamic_filter_rows`, off by default; its state is read at each group entered and each chunk
- **D95** A dynamic filter enters by `TablePartitions::under` alone, and the byte cut is made once per handle, at the first poll
- **D98** The typed mode nulls what its front end cannot hold, tested before decode where the block's count says it holds one
- **D99** The refuse mode refuses at planning, per materialized column, from the map's count over every block
- **D100** The untyped mode widens a column per table from the map's count, and compares it in each semantics
- **D103** The value modes are one option each for every column, fixed where a dump is opened, apart from the schema mode
- **D186** The restoring-major floor is a supported major per dump, the oldest meaning none, settled per read
- **D282** A dump is read as its server's major reads it, the newest supported where that is unknown or newer
- **D119** A projection is the request's names, each once, in its order; the CLI repeats `--column`

## Predicates
[`decisions/predicates.md`](decisions/predicates.md)
- **D53** The operator set is closed but for membership and the unrepresentable test
- **D54** One tree, no planner yet, short-circuit defined against the root
- **D55** A literal is read in the type's `*_out` form at least and its `*_in` grammar at most
- **D56** Special values are a rank in the key; equality has three canonicalizations, by injectivity of `*_out`
- **D59** Divergence is per position on its own channel: per term, and per column at registration
- **D60** `--where` is a second flag and the tokenizer defines the refusal set
- **D88** A pushed filter is `Exact` where the plan resolves it; a literal is the renderer's text
- **D101** The unrepresentable test reads the text against the declared type; DataFusion's is a scan's alone
- **D94** A dynamic filter is translated loosened into the library's tree, never read through `PruningPredicate`
- **D150** A filter term reads an escaped field off its bytes; a list collects it no further than its longest literal
- **D151** A nested term orders its field as the output grammars' walk reads it, a part at a time, none kept
- **D152** A normalized type's order holds its pairs' and members' positions, each keyed again as compared

## Statistics
[`decisions/statistics.md`](decisions/statistics.md)
- **D75** Pruning takes only what each operator family proves
- **D76** Gathering never keys a bytewise value; a bound past the cap is a prefix and a successor
- **D142** A long escaped field is gathered and checked off its bytes, never unescaped whole
- **D77** The statistics request is the mapping pass's argument, and the metadata level is a selection
- **D78** Statistics share the cache file, its identity and its `CACHE_FORMAT_VERSION`
- **D79** Bounds go in each order a semantics compares by exactly, a dictionary where it equates exactly
- **D81** The statistics account sums allocation sizes as they change; an instrument scope checks it
- **D82** A block merges pairwise, exactly, between its minimum and its maximum, a piece merged up as it joins
- **D85** Statistics are billed against the margin, and a block that cannot fit declines
- **D89** Statistics reach DataFusion on a leaf plan node, and `Exact` means the bound is the value
- **D91** A sum is kept wrapped and handed over as `SUM` wraps; a byte size is the text's length
- **D97** A group keeps a view per tier only where it holds such a value, the values its type holds the base

## The CLI
[`decisions/cli.md`](decisions/cli.md)
- **D61** `info` never scans
- **D62** The save throttle is a ratio, and the map is appended to whatever it says
- **D63** The interrupt flag is read at both extremes; resume is the default
- **D64** An omitted `--jobs` asks the source; provenance is the CLI's fact
- **D66** Typed output is what `pg_dump` writes under UTC, `hex` and `extra_float_digits = 3`, byte for byte, but for a value its type cannot hold
- **D67** `--json` is the internal struct; a flag's help is its doc comment
- **D200** `PGDT_LOG` filters the status output by target; the probe's laps are read through it

## Layering
[`decisions/layering.md`](decisions/layering.md)
- **D68** Seven crates, the module assignment Cargo enforces
- **D74** Below the codec no Arrow, the codec pure, and the core's error naming no dependency
- **D106** A crate's API is a designed surface, and what a boundary forces public that is not API is `internal`'s
- **D107** A library refusal names its remedy in the library's terms, and each embedder spells it after the sentence
- **D339** A registration's unlisted tables are one finding for each ground they share, said by the first one's refusal
- **D129** A core error displays its cause and never chains it

## Fixtures and tests (`scripts/`, `fixtures/`)
[`decisions/fixtures.md`](decisions/fixtures.md)
- **D69** Fixtures are real `pg_dump` output on a pinned glibc image family
- **D71** Agreement with PostgreSQL and `pg_dump`'s forms are generated checks, read out of their producers and joined by existence
- **D73** Round trips, asserted shapes, and a signal tripped at a chosen point
- **D102** The unrepresentable category is read off hand-written extremes through DataFusion's own path, never listed
- **D108** A hot-path change is priced by `--count-pair`, and a rise it resolves is placed by callgrind, then reworked or accepted
- **D155** A run of landed commits is counted as an account by a flag of its own, never priced
- **D130** A table read with its descendants is checked against the server's answers over a restore of its dump
- **D210** An `INSERT` dump reads identically to its `COPY` dump, but where a restore answers otherwise
- **D293** An every-fixture test runs its fixtures on a pool inside the one test, its width declared to nextest

## Releases (`release/`, `scripts/release.py`, `scripts/release_ci.py`, `scripts/debian_window.py`)
[`decisions/releases.md`](decisions/releases.md)
- **D104** A release is `pgdt` for Linux, linked against one digest-pinned Debian-stable image that also builds what the register times
- **D105** The shipped build is fat LTO in one codegen unit, the leg retiring the fewest instructions on the typed query
- **D109** arm64's archive is built on the maintainer's machine and attested by its release alone; x86-64's is CI's, with build provenance
- **D110** The release suite is the round's, less the never-shipped measurement apparatus
- **D111** CMake is a `mise.toml` pin for the apparatus, and a build is refused where a crate `pgdt` depends on ran it
- **D171** The GHCR image is the two archives on slim Debian, run on each architecture and tagged before the Release publishes
- **D294** The round's suite is built and run in two containers, and each check beside it starts once it fits what the host has available
- **D338** The `tested` check builds into a target directory of its own, inside the suite's
- **D349** The unit tests only a feature compiles are found by listing both builds and running the difference
- **D329** A host short of memory loses a container of ours, never the session, and refuses a build it has no room for
