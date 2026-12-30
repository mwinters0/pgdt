use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use thiserror::Error as ThisError;

use crate::Position;

mod archive;
mod memory;

pub use self::archive::{ArchiveRefusal, NotWhole};
pub use self::memory::{AllowanceFrom, Holding};

/// A dependency's error, carried opaquely: the library's failures are its own
/// vocabulary, so no variant names a dependency's type, and a caller wanting
/// the cause downcasts it (`docs/design/decisions.md`, "D74").
pub type Cause = Box<dyn std::error::Error + Send + Sync + 'static>;

/// What the library refuses. A sentence naming a remedy names it in the
/// library's own terms, never a front end's flag, which each front end adds
/// when it reports one (`docs/design/decisions.md`, "D107").
///
/// **A variant carrying a cause displays it and never chains it**: no variant
/// has a [`source`](std::error::Error::source), so a reporter walking the
/// chain prints each message once, and one printing `Display` alone — as
/// DataFusion's `External` does — still prints it whole. A typed cause is
/// reached through the variant's field ([`Error::codec_cause`])
/// (`docs/design/decisions.md`, "D129").
#[derive(Debug, ThisError)]
pub enum Error {
    /// An I/O failure on no file a user named: a source's own refusal worded
    /// as one, or a read through something that does not know its path. One
    /// on a named file is [`Error::File`].
    #[error("io error: {0}")]
    Io(std::io::Error),
    /// An I/O failure on a file the user named — the dump, the cache, or a
    /// file written beside the cache — naming its path and what was being
    /// done to it, `doing` a phrase ending in the word the path follows:
    /// `open the dump at`. Raised at every open, `stat` and plain read of a
    /// local source, every read a decode makes of a local compressed one or
    /// of a cache's checkpoint windows — carried in an `io::Error`
    /// ([`Error::into_io`]) through `pgdt_xz_seek` for an `.xz` read, a gzip read
    /// being ours throughout — every open, read and write of a cache
    /// and of the file a save writes beside it, and where a first pass
    /// cannot make, write or read back the file it holds its windows in,
    /// naming its directory ([`Error::file`]).
    ///
    /// The `io::Error` is reached as the `cause` field; it is not called
    /// `source`, which `thiserror` reads as an error cause.
    #[error("cannot {doing} {}: {cause}", path.display())]
    File { doing: &'static str, path: PathBuf, cause: std::io::Error },
    /// A background task panicked or was cancelled; the cause is tokio's
    /// `JoinError`, or a kept thread's own report of the panic
    /// ([`Error::join`]).
    #[error("background task failed: {0}")]
    Join(Cause),
    #[error("COPY block at offset {header_offset} has no terminating `\\.` line")]
    UnterminatedCopyBlock { header_offset: Position },
    /// **A `\.` line ending the file with no LF after it**, which a restore
    /// refuses (I91): psql finds the marker only as `\.` LF or `\.` CR LF, and
    /// the server refuses `\.` alone as corrupt, and `\.` CR as mismatched in a
    /// block whose rows end in LF and as corrupt in one whose rows end in CR LF. `offset` is the marker's, and
    /// `table` the block's where its reader knows one. Not
    /// [`Error::UnterminatedCopyBlock`], whose message denies the marker is
    /// there.
    #[error(
        "the `\\.` line at offset {offset}{} ends the file with no line ending after it, so psql does not read it as the end of the COPY and the server refuses it — restoring this dump fails there, and so does this read",
        in_copy(table.as_deref())
    )]
    UnendedCopyTerminator { offset: Position, table: Option<String> },
    #[error("large-object data region at offset {start_offset} has no terminating `COMMIT;` line")]
    UnterminatedLargeObjectRegion { start_offset: Position },
    /// **A line longer than PostgreSQL writes or reads**: past `bound`, its
    /// terminator included — `LINE_BOUND`, I71's
    /// (`docs/design/postgres-invariants.md`), in every build but a test's —
    /// so no `pg_dump` wrote it and no restore reads it; or an `INSERT`
    /// run's unit held to the end of a line past it, a statement longer than
    /// a restore sends (I96). `offset` is the line's or the unit's start, and
    /// `table` what it is part of where its reader knows ([`LineOf`],
    /// [`Error::in_copy_of`]). An invalid dump, never a matter of memory.
    #[error("{}", too_long(offset, table.as_ref(), *bound))]
    LineTooLong { offset: Position, table: Option<LineOf>, bound: usize },
    /// **A line, a run's rows, or a decode, one reader could not hold**: its
    /// charge passes what the allowance leaves one reader, whatever the
    /// worker count, so no wait and no other line giving its room up would
    /// admit it (`pgdt_io::Floor`, `docs/design/decisions.md`, "D161").
    /// Raised by a reader's draw on its run's ledger, `offset` where what it
    /// holds begins — the line, the field of a streamed row it holds whole,
    /// or the `INSERT` statement whose rows it draws for ([`Holding`]) — by a
    /// read over mapped blocks before it reads a byte, `offset` where its
    /// dearest line or run is, and by `pgdt_io::Arrangement::resolve` where
    /// one decode of the source passes what the allowance leaves one reader
    /// ([`Holding::Decoder`], "D288"), or by a zstd first pass reaching a
    /// frame whose decode passes it, `offset` that frame's, an archive's entry's
    /// where the pass is over one ("D289", "D306"). `beside` is what came off `holds` as staying beside the line:
    /// the statistics the run keeps, other live scans' line charges and what
    /// the allocator retains.
    ///
    /// **It ends in the least allowance that reads it**, `least`, carved as
    /// this one was with the run's other holdings fixed, `None` where no
    /// doubling of it does; worded by where the allowance came from, `from`, which a front
    /// end reads to spell a remedy only where the allowance was stated
    /// (`docs/design/decisions.md`, "D211").
    #[error(
        "{}",
        memory::Outgrows {
            offset,
            needs: *needs,
            holds: *holds,
            beside: *beside,
            allowance: *allowance,
            holding,
            from: *from,
            least: *least,
        }
        .sentence()
    )]
    LineOutgrowsMemory {
        offset: Position,
        needs: u64,
        holds: u64,
        beside: u64,
        allowance: u64,
        holding: Holding,
        from: AllowanceFrom,
        least: Option<u64>,
    },
    #[error("scan cancelled at byte {scanned_through}")]
    ScanCancelled { scanned_through: u64 },
    #[error("value is not valid UTF-8 (valid up to byte {valid_up_to})")]
    InvalidUtf8 { valid_up_to: usize },
    #[error(
        "row at offset {row_offset} (COPY block at {header_offset}) has {found} column(s), expected {expected}"
    )]
    ColumnCountMismatch {
        header_offset: Position,
        row_offset: Position,
        expected: usize,
        found: usize,
    },
    /// Arrow refused something; the cause is its `ArrowError`
    /// ([`Error::arrow`]).
    #[error("arrow error: {0}")]
    Arrow(Cause),
    /// A `--source` argument names something this build does not read: a URL
    /// scheme it speaks nothing for, a `file:` URL naming another machine, a
    /// URL carrying a credential it would have to send, or a place whose kind
    /// the opener it reached does not serve, or a file
    /// `pgdt_io::CompressedFileSource::open` is handed that is not one it
    /// opens. Raised by `pgdt_io::Origin`'s constructors and by the per-place
    /// openers below `pgdt_io::open`, before anything is fetched, and by
    /// `CompressedFileSource::open` after its leading bytes, or a BGZF file's
    /// member walk, or a zstd file's seek table.
    ///
    /// **It refuses by name**: `origin` is the argument as the user wrote it
    /// and `why` says which rule it met, so a mistyped scheme is a sentence
    /// rather than a fall-through to "no such file". The field is not called
    /// `source`, which `thiserror` reads as an error cause.
    #[error("{origin} cannot be read: {why}")]
    SourceNotReadable { origin: String, why: String },
    /// A request to a remote source failed: a refusal the server made, or a
    /// transport failure the client's own retries could not ride out. Nobody
    /// asked for it, so it is an error rather than a cancellation — treating
    /// one as a cancellation would make `parse` report partial success on a
    /// dump it could not read.
    ///
    /// **No progress is lost that was not already at risk.** The save throttle
    /// means the cache on disk holds the scan to its last save and a re-run
    /// resumes from it, so a network failure costs one throttle interval
    /// rather than the scan (`docs/design/decisions.md`, "D62"). What this
    /// variant owes is the naming: the URL, and the
    /// underlying failure rather than the backend's wording alone.
    #[error("{url}: {message}")]
    Remote { url: String, message: String },
    /// From a codec's crate: an index build, a seek, or a pallet decode failed
    /// against a compressed source — for `.xz`, `pgdt_xz_seek`
    /// (`docs/design/decisions.md`, "The compressed source and the cache").
    /// The codec's own error carries the position; this variant names the
    /// codec and wraps and displays the cause ([`Error::codec`]).
    #[error("{codec} error: {cause}")]
    Codec {
        /// The codec's name, as a message says it: `xz`.
        codec: &'static str,
        cause: Cause,
    },
    /// The cache did not encode; the cause is bincode's `EncodeError`
    /// ([`Error::cache_encode`]).
    #[error("failed to encode structure cache: {0}")]
    CacheEncode(Cause),
    /// An operation needing a cache file asked of a cache mode that is
    /// disabled (`pgdt_dump::cache::CacheMode::require_enabled`).
    #[error("`{operation}` requires a cache file, and the cache is disabled — name one")]
    CacheDisabled { operation: &'static str },
    /// A scan was asked to build forward from a cache it cannot use — one
    /// that is not a pgdt cache, is damaged, is another build's, describes
    /// another file, counted under another calendar, is not one cache with
    /// the file beside it, or has a file beside it pgdt did not write — so it
    /// refuses rather than starting cold and overwriting
    /// it (`docs/design/decisions.md`, "D20"). Raised by an open through the
    /// cache (`pgdt_dump::cache::CacheMode::open`), which every scan entry
    /// point — `pgdt_mapping::map_file`, `pgdt_query::Table::settle` and
    /// `pgdt_dump::preamble_only` — reads, before any byte of the dump is
    /// read past its magic wherever the origin's probe answered (one that
    /// failed and then answered the open has an `.xz` walked first, and a fetched
    /// zstd file's seek table is read ahead of its index), through
    /// `pgdt_dump::cache::CacheMode::refusal`, which answers none where the
    /// mode may overwrite the cache instead; and by
    /// `pgdt_dump::cache::CacheMode::open_source`, over the source its caller
    /// built — and by `pgdt info`'s cache-only read, over a cache it cannot
    /// use.
    #[error("{}", cache_unusable(path, unusable))]
    CacheUnusable { path: PathBuf, unusable: Unusable },
    /// Another run writes the cache this one exists to write, or wrote it
    /// since this one opened it, `other` being which, so this one is refused
    /// rather than replace what that one saves (`docs/design/decisions.md`,
    /// "D317"). Raised by an open of a mode that claims the cache
    /// (`pgdt_dump::cache::CacheMode::with_claim_at_open`), and otherwise as
    /// `pgdt_mapping::map_file` or `pgdt_dump::preamble_only` begins, before
    /// the dump is read past what the open read. A query is never refused it:
    /// it goes on and saves nothing.
    #[error("{}", cache_written_elsewhere(path, *other))]
    CacheWrittenElsewhere { path: PathBuf, other: OtherWriter },
    /// A checkpoint window the cache at `path` holds is not the bytes its
    /// CRC-32 was taken over, found as a decode reads it: the cache's damage,
    /// in a cache the open accepted. **Its remedies leave out a scan
    /// replacing the cache**, the open of a re-run accepting it again, so it
    /// is no [`Unusable`], which only an open answers; an open that reads the
    /// window itself, resuming a first pass on it, answers
    /// [`Unusable::Unreadable`] (`docs/design/decisions.md`, "D20", "D114").
    #[error(
        "the cache at {} is damaged: a window it holds failed its check partway through this read — remove it or name a different cache path",
        path.display()
    )]
    CacheWindowDamaged { path: PathBuf },
    /// The source changed while this run was reading it, so every byte the
    /// run has already read is suspect and a map or row set built from them
    /// could mix two versions of the file. Raised by a remote source whose
    /// server refuses a request's precondition, and by
    /// `pgdt_dump::cache::SourceWatch` — at a cache save, as each pass and
    /// each sub-stream of a replay finishes, and in place of a failure met while reading, which the
    /// change often is (`pgdt_dump::cache::SourceWatch::attribute`) — and an
    /// abort rather than a diagnostic on every provider,
    /// `pgdt_dump::cache::StrictIdentity::NONE` being the only opt-out.
    ///
    /// **Nothing is saved from then on and nothing is removed**: the check says when the
    /// change was *detected*, never when it happened, so this run's partial
    /// map and statistics are dropped, and the cache already on disk — this
    /// run's last save included, which its own check preceded — is left exactly
    /// as it is
    /// (`docs/design/decisions.md`, "D20").
    #[error(
        "the dump changed while it was being read — {differences} — so nothing more was saved and no cache was removed; re-run against a file nothing is rewriting, or read it anyway binding no identity signal"
    )]
    SourceChangedWhileRead { differences: String },
    /// A run that binds the in-flight identity — every
    /// `pgdt_dump::cache::StrictIdentity` but `NONE` — over a source nothing can
    /// check during it: a remote server stating neither a strong entity tag
    /// nor a `Last-Modified`, so no read can be pinned and the source's size
    /// and modification time are the probe's. Raised by
    /// `pgdt_dump::cache::SourceWatch::require_checkable` where a read begins,
    /// or where the DataFusion provider registers the dump, before anything but
    /// what an open reads to address the file (`KD51`), since the
    /// promise [`Error::SourceChangedWhileRead`] makes would otherwise be
    /// stated and not kept (`docs/design/decisions.md`, "D21"). `why` is the
    /// source's own sentence (`pgdt_io::Identity::in_flight_unchecked`).
    #[error(
        "nothing can tell whether the dump changes while it is being read — {why} — so the run was refused before reading it; read it anyway binding no identity signal"
    )]
    SourceUncheckable { why: String },
    /// A weak identity signal the caller asked to *bind* does not hold, or
    /// cannot be had at all. Raised by a load through `pgdt_dump::cache::CacheMode` under
    /// `pgdt_dump::cache::StrictIdentity::time` or `location`, where an advisory
    /// diagnostic would otherwise be. Under `time` a missing modification
    /// signal fails too, silence being what strict identity exists to refuse,
    /// and so do equal entity tags either of which is weak, which confirm
    /// nothing; under `location` two sources fetched from nowhere agree.
    ///
    /// `term` is which selector was not met — `time` or `location` — and
    /// `unmet` names what was compared, not only the verdict, so the refusal
    /// can be checked against the file without a second run:
    /// `pgdt_dump::cache::WeakIdentity` and `pgdt_dump::cache::OriginMatch` carry the
    /// evidence out of their comparisons for it.
    #[error(
        "the cache at {} cannot be trusted with `{term}` bound: {unmet} — map the file again, or leave `{term}` unbound to treat that signal as advisory",
        path.display()
    )]
    StrictIdentityUnmet { path: PathBuf, term: &'static str, unmet: String },
    /// A block re-read — for the statistics it lacks, a strict parse's check or a
    /// typed query's array census — or an `INSERT` run replayed did not read as
    /// the map records it, so the source was rewritten at the same stored
    /// size — which the cache's identity check cannot see
    /// (`docs/design/decisions.md`, "D21") — or is cut short of that end, and
    /// what was read would describe other bytes than the map does. A re-read raises
    /// it before what it gathered is used (`pgdt_mapping`'s `reread_rows`), never worked around
    /// (`docs/design/decisions.md`, "D20").
    ///
    /// `path` is the cache the map was loaded from, named as
    /// [`Error::CacheUnusable`] names it, so a caller whose cache is not
    /// beside the dump knows which file to remove. `pgdt_mapping::map_file`'s
    /// back-fill has one under an enabled cache; the per-block entry point is handed a map
    /// with no cache attached, and leaves it `None`, as a replay does.
    #[error("{}", cached_block_changed(.path.as_deref(), .header_offset))]
    CachedBlockChanged { path: Option<PathBuf>, header_offset: Position },
    #[error("predicate column `{column}` not found in COPY block at offset {header_offset}")]
    UnknownPredicateColumn { header_offset: Position, column: String },
    #[error(
        "`{op}` on column `{column}` in the COPY block at offset {header_offset}: {reason}; use `=` or `!=` for a text comparison"
    )]
    UnorderedPredicateColumn {
        header_offset: Position,
        column: String,
        op: &'static str,
        /// Why the column has no order — one of `pgdt_query::predicate`'s three
        /// static sentences, or, for a nested column whose *shape* compares
        /// here, one naming the position beneath it that does not.
        reason: String,
    },
    /// **Every** operator refused, `=` and `!=` included — a different fault
    /// from the one above, which ends by offering the text comparison that is
    /// unavailable here. Raised where the file *states* that the server's
    /// equality is not a comparison of the text it holds
    /// (`pgdt_codec::compare::UnanswerableReason`), so answering bytewise would be
    /// a wrong answer rather than a weaker one — and for any nested column
    /// under DataFusion's semantics.
    #[error(
        "`{op}` on column `{column}` in the COPY block at offset {header_offset}: {reason}; no operator can be answered for this column, `=` and `!=` included"
    )]
    UncomparablePredicateColumn {
        header_offset: Position,
        column: String,
        op: &'static str,
        /// Which of `pgdt_codec::compare::UnanswerableReason`'s cases it is, or
        /// the nested-under-DataFusion refusal, worded beside the comparison it
        /// is about.
        reason: String,
    },
    #[error(
        "filter value `{value}` for `{column} {op} ...` does not parse as the column's declared type `{declared_type}`, which is written {accepted}{}",
        unlisted_labels(*.unlisted)
    )]
    PredicateValueDecode {
        column: String,
        op: &'static str,
        value: String,
        declared_type: String,
        /// The form the column's comparison actually reads, so the sentence is
        /// about this build's grammar rather than about the type: a `boolean`
        /// is refused `true` because it is written `t` or `f`, not because
        /// `boolean` has no such value. Supplied by
        /// `pgdt_codec::internal::accepted_form`, or for a nested column its
        /// `nested_accepted_form`, beside the literal reader whose grammar it
        /// describes. A `String` because an arm may answer with the column's own
        /// comparison payload — an enum's declared labels, a `numeric(p,s)`'s
        /// scale, an integer's width.
        accepted: String,
        /// How many of an enum's declared labels `accepted` leaves unlisted,
        /// zero where it lists the whole form: the rest are in the type's
        /// declaration, which a front end names its own way of printing
        /// (`docs/design/decisions.md`, "D107"). From
        /// `pgdt_codec::internal::unlisted_labels`.
        unlisted: usize,
    },
    #[error("projected column `{column}` not found in COPY block at offset {header_offset}")]
    UnknownProjectionColumn { header_offset: Position, column: String },
    #[error("projection names column `{column}` more than once")]
    DuplicateProjectionColumn { column: String },
    #[error(
        "resume token belongs to a different query — a token resumes only the query that issued it"
    )]
    ResumeQueryMismatch,
    #[error(
        "table `{name}` is ambiguous: matches {}; qualify the name or name its database",
        candidates.join(", ")
    )]
    AmbiguousTable { name: String, candidates: Vec<String> },
    /// Two of the blocks a table reads — its own, or a descendant's —
    /// name different sets of its columns, so no one schema holds both
    /// without stating values the dump never held. The order they name them
    /// in may differ, and a descendant may name columns of its own besides;
    /// the set of the table's may not.
    #[error(
        "table `{table}` is read from blocks naming different columns of it — the block at offset {header_offset} and the one at offset {other_offset}; every block a table reads, its descendants' included, must name the same columns of it"
    )]
    TableColumnsDisagree { table: String, header_offset: Position, other_offset: Position },
    /// A table read by its own name whose rows, or a descendant's, the dump
    /// writes through their partition root (`--load-via-partition-root`), in
    /// blocks naming the root: a restore routes each row to the partition
    /// whose bound admits it, which is not read here, so the table's rows are
    /// not told from its siblings'. The root, read with its descendants,
    /// holds them whole. `inheritance_only` says the read was of the table's
    /// own rows alone, `pgdt_query::Inheritance::Only`, so the remedy names
    /// the descendants mode for the root's read. Raised by
    /// `pgdt_query::Table`'s `plan`, `schema`, `summary` and `divergences`
    /// before a byte is read.
    #[error(
        "table `{table}` has rows written through its partition root `{root}`, in the blocks at offsets {}, and which partition a row belongs to is not read — read `{root}`{}, which holds them with its other partitions' rows",
        offsets(header_offsets),
        if *inheritance_only { " in the descendants inheritance mode" } else { "" }
    )]
    PartitionThroughRoot {
        table: String,
        root: String,
        header_offsets: Vec<Position>,
        inheritance_only: bool,
    },
    /// A table whose rows, or a descendant's, include a TimescaleDB chunk's
    /// that its catalog marks compressed or partially compressed (status bits
    /// 1 and 8): a restore holds the compressed rows as codec batches in
    /// another relation, which are not decoded here, so its rows are short of
    /// the restore's. `chunks` names each, in the order its parent's
    /// descendants are walked; the table is one of them where it is read by
    /// its own name, which refuses read alone too. Each compressed relation
    /// stays readable as its batches. Raised by `pgdt_query::Table`'s `plan`,
    /// `schema`, `summary` and `divergences` before a byte is read.
    #[error(
        "table `{table}` reads rows TimescaleDB holds compressed, of {}, and compressed rows are not decoded — each chunk not compressed reads under its own name, and each compressed relation as its batches",
        chunk_list(chunks)
    )]
    CompressedChunks { table: String, chunks: Vec<String> },
    /// A table read with its descendants that may be a TimescaleDB hypertable
    /// — one with a descendant, its database's catalog naming it one or,
    /// where even that does not read, any — whose catalog cannot be read by
    /// the recipe its release decides: `missing` names the columns that
    /// recipe needs and the catalog lacks, `malformed` the fields that do not
    /// read, each `table.column`. Which descendants are chunks, and which of
    /// them are compressed, is then unknown. Each reads under its own name,
    /// and the table alone. Raised where [`Error::CompressedChunks`] is.
    #[error(
        "table `{table}` may be a TimescaleDB hypertable, and its database's catalog {} — which of its descendants are compressed chunks is not known, so it is not read with them; each reads under its own name, and the table alone",
        catalog_fault(missing, malformed)
    )]
    TimescaleCatalogUnreadable { table: String, missing: Vec<String>, malformed: Vec<String> },
    /// A table whose rows, or a descendant's, an `INSERT` run holds whose
    /// statement beginning on file line `line`, at byte `offset`, a read
    /// cannot take as written: `construct` says what in it, at the first
    /// token that did — past the literal rule's ceiling, a value whose
    /// meaning is the restoring server's, or one the server refuses
    /// (`docs/design/decisions.md`, "D177"). The run's first such statement
    /// is named, of the first such run a read reaches. Read alone, a table
    /// refuses only on a run holding its own rows. `floor` is the lowest
    /// floor on the restoring major a read takes the statement under, where
    /// one does — an escape string's `\v`, at 17 — and the read's own was
    /// below it (`docs/design/decisions.md`, "D186"). Raised where
    /// [`Error::CompressedChunks`] is.
    #[error(
        "table `{table}` has rows in an INSERT statement this build does not read as written, beginning on line {line} at offset {offset}: {construct}{}",
        floor_reading(*floor)
    )]
    InsertStatementUnread {
        table: String,
        line: u64,
        offset: Position,
        construct: String,
        floor: Option<u32>,
    },
    /// A dump read through its map was handed one that stops short of the
    /// source's end, or none, so a table's blocks past that point would be
    /// missing from its rows and its schema without anything saying so. Raised
    /// by `pgdt_query::Dump`'s constructors before a byte is read; building
    /// the rest of the map is a mapping pass's, the dump never scans.
    /// `size` is `None` where the source's end is not known yet.
    #[error(
        "the map covers {scanned_through} of {}; a dump read through its map needs one that reaches the end of the file",
        map_total(*.size)
    )]
    MapIncomplete { scanned_through: u64, size: Option<u64> },
    /// A table read through a map that lists `blocks` blocks no pass has read
    /// whose rows the read needs: its own, a descendant's, or those of its
    /// database's TimescaleDB catalog, which say which of its descendants
    /// hold compressed rows. Raised where [`Error::CompressedChunks`] is;
    /// reading them is a mapping pass's, a plan never reads a byte
    /// (`docs/design/decisions.md`, "D302").
    #[error(
        "table `{table}` needs {blocks} block(s) the map lists and no pass has read — map the dump again, which reads them"
    )]
    BlocksNotRead { table: String, blocks: usize },
    /// A `pg_dump` archive this build does not read, where it is, as it was
    /// written, or at all ([`ArchiveRefusal`]).
    #[error("{0}")]
    ArchiveRefused(ArchiveRefusal),
    /// A typed plan over a dump's complete map was handed a table that map
    /// holds at the metadata level, which records no census of its rows, so
    /// no schema can be settled for it (`docs/design/decisions.md`, "D35").
    /// Raised by `pgdt_query::Table`'s `plan`, `schema`, `summary` and
    /// `divergences` before a byte is read; a query that maps for itself
    /// under the typed schema mode reads the rows again instead, one settled
    /// under the strings mode and planned typed raising it.
    #[error(
        "table `{table}` is mapped at the metadata level, which records nothing drawn from its rows, and a typed query over a map it does not build needs the data level's census — map it again at the data level, or read it in the strings schema mode"
    )]
    TableAtMetadataLevel { table: String },
    #[error(
        "metadata for database {} was not scanned — map it first, or read it in the strings schema mode",
        database.as_deref().unwrap_or("(unnamed)")
    )]
    MetadataNotScanned { database: Option<String> },
    /// **A plain file holding a `pg_dump` invocation's output with no
    /// `\connect` beside another's**, which neither `pg_dump` nor `pg_dumpall`
    /// writes: nothing names the database that invocation's blocks are of
    /// (`docs/design/decisions.md`, "D328"). `offset` is where its version
    /// header lies (I9); ahead of the first `\connect`, the first header there,
    /// or the first data where none lies there. Raised by a
    /// mapping pass before it opens a block past it, or at the file's end.
    #[error(
        "the `pg_dump` output at offset {offset} names no database by a `\\connect`, and this file holds another dump's output beside it, so which database its rows are of cannot be told — dump each database to a file of its own, or each with `pg_dump --create`, or the cluster with `pg_dumpall`"
    )]
    InvocationWithoutConnect { offset: Position },
    /// A field a query decodes that does not parse as its column's mapped
    /// type. The line is named by its position alone: a query
    /// reading from a kept row group or a parallel partition starts mid-block,
    /// with no count of the rows before it to number the line by. `value`
    /// is quoted as [`Self::FieldRefused`]'s is, its first 100 bytes and
    /// `...` where longer (I94).
    #[error(
        "{table}.{column}: the line at offset {line_offset} holds `{value}`, which does not parse as its mapped type `{declared_type}` — read this column verbatim in the strings schema mode"
    )]
    FieldDecode {
        table: String,
        column: String,
        line_offset: Position,
        declared_type: String,
        value: String,
    },
    /// A field its declared type's `*_in` refuses, met by a pass decoding it
    /// — a parse gathering statistics, or a back-fill re-reading a block for
    /// them — under any `pgdt_model::PostgresInvalidValues` but `Ignore`, which
    /// fails at the first, as a restore under `ON_ERROR_STOP`
    /// fails the table's `COPY` (`docs/design/roadmap.md`, "A literal is
    /// guaranteed in `*_out`'s form and never read past `*_in`'s"). The line
    /// is named as the restore's own error names it — `line` is `COPY`'s
    /// count from the block's first data line (`copyfrom.c`'s
    /// `CopyFromErrorCallback`), a text row being one line — and by its
    /// position beside it, which is what a plain dump this size is
    /// seeked by. `value` is quoted as that error quotes it, its first 100
    /// bytes and `...` where longer (I94). `declared_type` is boxed, as
    /// [`Self::InsertFieldRefused`]'s is, so neither widens every `Result`
    /// this crate's.
    #[error(
        "COPY {table}, line {line}, column {column}: `{value}` is refused by PostgreSQL as a `{declared_type}` value — restoring this dump fails this table's COPY there, and so does this read; the line is at offset {line_offset}"
    )]
    FieldRefused {
        table: String,
        column: String,
        declared_type: Box<str>,
        line: u64,
        line_offset: Position,
        value: String,
    },
    /// A `COPY` row ending otherwise than its block's first row, which a
    /// restore refuses (I91) — wherever a pass enters the block at its header,
    /// the field's `--postgres-invalid-values` aside, the row being framing
    /// rather than a value. `line` is `COPY`'s count, as
    /// [`Self::FieldRefused`]'s is.
    #[error(
        "COPY {table}, line {line}: {refusal} — its block's first row ends otherwise, and restoring this dump fails this table's COPY there, and so does this read; the line is at offset {line_offset}"
    )]
    RowEndingRefused { table: String, line: u64, line_offset: Position, refusal: RowEndingRefusal },
    /// A NULL in a column its declaration makes `NOT NULL` — on the column, at
    /// the table, through a parent or through a domain — which a restore
    /// refuses (I76): [`Self::FieldRefused`]'s counterpart, met wherever such
    /// a field is read but under `pgdt_model::PostgresInvalidValues::Ignore`.
    /// `line` is `COPY`'s count where a pass numbers it, as
    /// [`Self::FieldRefused`]'s is, and `None` for a query, which names the
    /// line by its offset alone, as [`Self::FieldDecode`] does.
    #[error("{}", null_refused(table, column, *line, line_offset))]
    NullRefused { table: String, column: String, line: Option<u64>, line_offset: Position },
    /// [`Self::FieldRefused`] and [`Self::NullRefused`] in an `INSERT` run,
    /// raised as the statement holding it closes, as a restore under
    /// `ON_ERROR_STOP` fails that statement (`docs/design/decisions.md`,
    /// "D183"). Named as a restore's psql names it:
    /// `line` is its number for the line holding the statement's `;`, the
    /// last it read of it (`psql:<file>:<line>`, I102); `tuple` the tuple's
    /// place in its statement, from 1; and `field_offset` the field's byte
    /// offset. `value` is quoted as [`Self::FieldRefused`]'s is, and `None`
    /// for a NULL its column's `NOT NULL` refuses.
    #[error("{}", insert_refused(table, column, declared_type, (*line, *tuple, field_offset), value.as_deref()))]
    InsertFieldRefused {
        table: String,
        column: String,
        declared_type: Box<str>,
        line: u64,
        tuple: u64,
        field_offset: Position,
        value: Option<Box<str>>,
    },
    /// [`Self::FieldRefused`], read from the cache rather than the dump: a
    /// parse under `pgdt_model::PostgresInvalidValues::Default` whose cache
    /// records a field an earlier parse ignoring such fields went past
    /// (`pgdt_model::BlockRecord::ignored_refusals`) fails with the first it
    /// records in a column its request tracks, before reading anything — the
    /// verdict being the dump's, not that of whichever run gathered the cache.
    /// `refused` is that refusal as a read of the dump would have raised it.
    #[error(
        "{refused}. An earlier parse that went past the values PostgreSQL refuses recorded it in the cache {}, and nothing was re-read",
        cache.display()
    )]
    FieldRefusedRecorded { refused: Box<Error>, cache: Box<std::path::Path> },
    /// A column the query materializes holds values PostgreSQL accepts for
    /// its declared type and the query's front end cannot hold — past its
    /// Arrow type or, where the front end counts it, the calendar DataFusion
    /// displays — and the query is
    /// under `pgdt_codec::UnrepresentableMode::Refuse`: refused at planning,
    /// before a row is read, wherever the map counts one in the table, not
    /// only in the groups a filter keeps. `values` is the map's count in the
    /// tiers the query's front end cannot hold (`docs/design/decisions.md`,
    /// "D99"). The remedy is a mode, which the
    /// sentence names in the library's words.
    #[error(
        "{table}.{column} holds {values} `{declared_type}` value(s) this query cannot represent, and it refuses a column holding one — read them in the null mode, as NULL, or in the text mode, the column as its text, or leave the column unmaterialized, read only by a filter the library answers"
    )]
    Unrepresentable { table: String, column: String, declared_type: String, values: u64 },
    /// A filter term that reads its column's declared type, in a query under
    /// `pgdt_codec::SchemaMode::Strings`, which resolves none: `IS [NOT]
    /// UNREPRESENTABLE`, every value being text its column holds and no NULL
    /// made of one, so there is nothing for the test to tell apart
    /// (`docs/design/decisions.md`, "D101"); and an ordering operator in
    /// PostgreSQL's semantics, which orders as the declared type does. One
    /// cause and one remedy, the typed schema mode. Raised at planning,
    /// before a row is read, and only once every term's column is in the
    /// block — a misspelled one is [`Self::UnknownPredicateColumn`].
    #[error(
        "`{column} {op}` reads the column's declared type — the values it accepts, or its order — and this query reads every column as its text, resolving no declared type; ask it of a query in the typed schema mode"
    )]
    TestNeedsDeclaredType { column: String, op: &'static str },
    /// [`Self::FieldDecode`]'s mirror, met on the way **out**: an Arrow array
    /// holds a value no PostgreSQL text form spells, so `render_field`
    /// refuses rather than writing something the file could not have held
    /// (`docs/design/decisions.md`, "D45").
    ///
    /// It names the Arrow value rather than a table, column and row offset
    /// because nothing a scan fills can reach it — every typed column a query
    /// fills comes from a `decode_*`, whose range is what its `render_*` can
    /// write back. Only an array a caller built itself carries one, and such
    /// an array has no dump position to name. Five cases reach it:
    /// `interval`, Arrow's `Interval(MonthDayNano)` counting nanoseconds where
    /// PostgreSQL's field counts microseconds; an `int2vector` holding a NULL
    /// element and a multirange a NULL member, which neither text form has an
    /// encoding for; a multidimensional array ragged at one depth or holding a
    /// NULL sub-array, which no PostgreSQL array is; and a `date`, `time` or
    /// timestamp outside the range its `*_in` reads.
    #[error("this Arrow value has no `{declared_type}` text form: {reason}")]
    FieldRender { declared_type: &'static str, reason: String },
}

/// [`Error::NullRefused`]'s sentence: worded as [`Error::FieldRefused`]'s
/// where the line is numbered, and as [`Error::FieldDecode`]'s where it is
/// named by its offset alone.
fn null_refused(table: &str, column: &str, line: Option<u64>, line_offset: &Position) -> String {
    const REFUSED: &str = "a NULL, which PostgreSQL refuses in a column declared `NOT NULL` — \
                           restoring this dump fails this table's COPY there, and so does this read";
    match line {
        Some(line) => format!(
            "COPY {table}, line {line}, column {column}: {REFUSED}; the line is at offset {line_offset}"
        ),
        None => format!("{table}.{column}: the line at offset {line_offset} holds {REFUSED}"),
    }
}

/// [`Error::InsertFieldRefused`]'s sentence: the field, its value or its
/// NULL, then the statement a restore fails.
fn insert_refused(
    table: &str,
    column: &str,
    declared_type: &str,
    (line, tuple, field_offset): (u64, u64, &Position),
    value: Option<&str>,
) -> String {
    let refused = match value {
        Some(value) => format!("`{value}` is refused by PostgreSQL as a `{declared_type}` value"),
        None => "a NULL, which PostgreSQL refuses in a column declared `NOT NULL`".to_owned(),
    };
    format!(
        "INSERT INTO {table}, line {line}, tuple {tuple}, column {column}: {refused} — restoring this dump fails the statement ending on that line, and so does this read; the field is at offset {field_offset}"
    )
}

/// [`Error::InsertStatementUnread`]'s closing clause: the floor on the
/// restoring major that reads the statement, where one does.
fn floor_reading(floor: Option<u32>) -> String {
    match floor {
        Some(floor) => {
            format!(
                "; a read stating that the dump is restored on PostgreSQL {floor} or later reads it"
            )
        }
        None => String::new(),
    }
}

/// [`Error::MapIncomplete`]'s total: the source's size, or that its end is
/// not known yet.
fn map_total(size: Option<u64>) -> String {
    match size {
        Some(size) => format!("the source's {size} byte(s)"),
        None => "a source whose end has not been read yet".to_owned(),
    }
}

/// The blocks [`Error::PartitionThroughRoot`] names, by their headers'
/// offsets.
fn offsets(header_offsets: &[Position]) -> String {
    header_offsets.iter().map(Position::to_string).collect::<Vec<_>>().join(", ")
}

/// The chunks [`Error::CompressedChunks`] names, or a TimescaleDB finding
/// does: the first, and how many more.
pub fn chunk_list(chunks: &[String]) -> String {
    match chunks {
        [] => "no chunk".to_owned(),
        [one] => format!("chunk `{one}`"),
        [first, rest @ ..] => format!("chunk `{first}` and {} more", rest.len()),
    }
}

/// What [`Error::TimescaleCatalogUnreadable`]'s catalog lacks or holds
/// unread, and a TimescaleDB finding's.
pub fn catalog_fault(missing: &[String], malformed: &[String]) -> String {
    let list = |names: &[String]| {
        names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ")
    };
    match (missing.is_empty(), malformed.is_empty()) {
        (false, _) => format!("lacks {}", list(missing)),
        (true, false) => format!("holds fields that do not read in {}", list(malformed)),
        (true, true) => "cannot be read".to_owned(),
    }
}

/// [`Error::PredicateValueDecode`]'s closing clause: where the rest of an
/// enum's labels are, when the accepted form stopped short of them.
fn unlisted_labels(unlisted: usize) -> String {
    match unlisted {
        0 => String::new(),
        n => format!(", and {n} more, which the type's declaration lists"),
    }
}

/// [`Error::UnendedCopyTerminator`]'s table, where its reader knew one.
fn in_copy(table: Option<&str>) -> String {
    table.map_or_else(String::new, |table| format!(" (`COPY {table}`)"))
}

/// **What a line past the bound is part of**, where its reader knows: a
/// `COPY` block's row, or the statement of an `INSERT` run holding the unit
/// it holds ([`Error::LineTooLong`]), each by its table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineOf {
    Copy(String),
    Insert(String),
}

/// [`Error::LineTooLong`]'s sentence.
fn too_long(offset: &Position, of: Option<&LineOf>, bound: usize) -> String {
    let copy = match of {
        Some(LineOf::Insert(table)) => {
            return format!(
                "the `INSERT INTO {table}` statement holds more than {bound} bytes from offset {offset} to the end of a line — longer than a restore sends as one statement, so this dump does not restore"
            );
        }
        Some(LineOf::Copy(table)) => Some(table.as_str()),
        None => None,
    };
    format!(
        "the line at offset {offset}{} is longer than {bound} bytes, its terminator included — the longest PostgreSQL writes or reads in one `COPY` line, so this dump does not restore",
        in_copy(copy)
    )
}

/// [`Error::CachedBlockChanged`]'s sentence: the cache named where there is
/// one, with the remedy on it, and the map alone where there is not.
fn cached_block_changed(path: Option<&Path>, header_offset: &Position) -> String {
    match path {
        Some(path) => format!(
            "the COPY block the cache at {} records at offset {header_offset} no longer ends where that cache says, so the file changed since it was scanned — remove that cache and map the file again",
            path.display()
        ),
        None => format!(
            "the COPY block the map records at offset {header_offset} no longer ends where that map says, so the file changed since it was scanned"
        ),
    }
}

/// An `io::Error` as the library's: [`Error::Io`], unless its payload is
/// one of ours ([`Error::into_io`]), which is handed back as itself.
impl From<std::io::Error> for Error {
    fn from(cause: std::io::Error) -> Self {
        if cause.get_ref().is_some_and(|payload| payload.is::<Error>()) {
            let payload = cause.into_inner().expect("a payload was just read");
            return *payload.downcast::<Error>().expect("its type was just read");
        }
        Error::Io(cause)
    }
}

impl Error {
    /// This error, a [`Error::LineTooLong`] its reader raised knowing no
    /// table naming `table`, the `COPY` block its line is a row of; any
    /// other error as it is.
    pub fn in_copy_of(self, table: impl FnOnce() -> String) -> Self {
        match self {
            Error::LineTooLong { offset, table: None, bound } => {
                Error::LineTooLong { offset, table: Some(LineOf::Copy(table())), bound }
            }
            other => other,
        }
    }

    /// This error, a [`Error::LineOutgrowsMemory`] refusing the rows of a
    /// run its reader knew no table of, naming `table`, the table of the run
    /// it reads, where that is known; any other error as it is.
    pub fn in_run_of(self, table: impl FnOnce() -> Option<String>) -> Self {
        match self {
            Error::LineOutgrowsMemory {
                holding: Holding::Rows { table: None },
                offset,
                needs,
                holds,
                beside,
                allowance,
                from,
                least,
            } => {
                let holding = Holding::Rows { table: table() };
                Error::LineOutgrowsMemory {
                    offset,
                    needs,
                    holds,
                    beside,
                    allowance,
                    holding,
                    from,
                    least,
                }
            }
            other => other,
        }
    }

    /// [`Error::File`]: `cause`, met doing `doing` to the file at `path`.
    pub fn file(doing: &'static str, path: impl Into<PathBuf>, cause: std::io::Error) -> Self {
        Error::File { doing, path: path.into(), cause }
    }

    /// This error as an `io::Error`, for a read behind a trait that answers
    /// one: [`Error::Io`]'s own, or one whose payload is this error, of its
    /// cause's kind for [`Error::File`]. `From<io::Error>` hands the payload
    /// back, and through a codec's error, which displays the `io::Error`, its
    /// message is this error's — so a file named here is named whoever carries
    /// it.
    pub fn into_io(self) -> std::io::Error {
        let kind = match self {
            Error::Io(cause) => return cause,
            Error::File { ref cause, .. } => cause.kind(),
            _ => std::io::ErrorKind::Other,
        };
        std::io::Error::new(kind, self)
    }

    /// [`Error::Arrow`] carrying `cause`, an `ArrowError`.
    pub fn arrow(cause: impl std::error::Error + Send + Sync + 'static) -> Self {
        Error::Arrow(Box::new(cause))
    }

    /// [`Error::Codec`] naming `codec` and carrying `cause`, its crate's
    /// error.
    pub fn codec(
        codec: &'static str,
        cause: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Error::Codec { codec, cause: Box::new(cause) }
    }

    /// [`Error::CacheEncode`] carrying `cause`, bincode's `EncodeError`.
    pub fn cache_encode(cause: impl std::error::Error + Send + Sync + 'static) -> Self {
        Error::CacheEncode(Box::new(cause))
    }

    /// [`Error::Join`] carrying `cause`, tokio's `JoinError` or a kept
    /// thread's own report.
    pub fn join(cause: impl std::error::Error + Send + Sync + 'static) -> Self {
        Error::Join(Box::new(cause))
    }

    /// The cause an [`Error::Codec`] carries, as the type it is — what a
    /// caller telling one codec failure from another matches on, an
    /// `pgdt_xz_seek::Error` for `.xz` — one told to several readers
    /// (`crate::repeated`) among them.
    pub fn codec_cause<E: std::error::Error + 'static>(&self) -> Option<&E> {
        let Error::Codec { cause, .. } = self else { return None };
        match cause.downcast_ref::<Shared>() {
            Some(shared) => shared.0.codec_cause(),
            None => cause.downcast_ref(),
        }
    }
}

/// Why a cache at a path cannot be used — carried whole by `pgdt_dump::cache::CacheStatus`,
/// `pgdt_dump::cache::Held` and [`Error::CacheUnusable`], so a caller
/// that reports it and one that refuses on it name the same reason
/// (`docs/design/decisions.md`, "D22").
///
/// **Every reason but two is recognisably ours**, and those are what
/// `pgdt_dump::cache::CacheMode::with_overwrite_unusable` may replace; a file pgdt did not
/// write is refused whatever is asked ([`Unusable::overwritable`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// The file does not open with the cache header's magic: something else is at this
    /// path. **Never overwritten.**
    NotACache,
    /// The file beside the cache's, `<cache>.head`, where a cache's map is
    /// while no parse has finished it, is no file pgdt wrote, whatever is at the
    /// cache's path. **Never overwritten.**
    NotAHead,
    /// The cache header's magic, over a rest this build cannot read as a
    /// cache whole — a file cut short or damaged.
    Unreadable,
    /// The cache's file and the file beside it holding its map, `<cache>.head`,
    /// which it has while no parse has finished it, are not one cache's, and
    /// how.
    Unpaired(Unpaired),
    /// Another build's cache: `found` is the format version its header
    /// states, where this build reads `pgdt_model::CACHE_FORMAT_VERSION`; nothing
    /// migrates (`docs/design/roadmap.md`, "Pre-1.0").
    UnsupportedVersion { found: u32 },
    /// A readable cache whose recorded *stored* size disagrees with the live
    /// source's, so every byte offset in it could be wrong — the staleness
    /// check reads `pgdt_io::Identity::stored_size`, not the addressable
    /// length (`docs/design/decisions.md`, "D21"). Both stored sizes are
    /// carried: they are the evidence a refusal states.
    SourceChanged { cached_stored_size: u64, live_stored_size: u64 },
    /// A readable cache one of whose recorded files is not the live directory
    /// archive's, or whose source and the live one are not both directories.
    /// `found` is the evidence, naming the file.
    DirectoryChanged { found: String },
    /// A cache whose compression layer is not the live source's — one says
    /// compressed and the other not, the two indexes differ, or no first pass
    /// can resume where the cache's index ends — at the same
    /// stored size, so it was written for another file
    /// (`docs/design/decisions.md`, "D18"). Recognition reaches it first
    /// (`pgdt_io::Recognized::Mismatch`) wherever the cache's claim was handed
    /// to it; a load against the live source answers it for a source opened without one.
    CompressionContradicted,
    /// A cache whose unrepresentable counts were taken under a calendar
    /// ending on another day than this build's — `pgdt_model::calendar_end`,
    /// each a `Date32` day count — so a count of what a DataFusion query
    /// cannot display may be wrong either way (`docs/design/decisions.md`,
    /// "D96"). Never read as current and never replaced unasked: a `parse`
    /// told it may overwrite the cache counts again.
    CalendarChanged { counted_under: i32, build: i32 },
}

impl Unusable {
    /// Whether `pgdt_dump::cache::CacheMode::with_overwrite_unusable` may replace a cache
    /// found in this state: every one that is recognisably a pgdt cache, a
    /// damaged one of this build's header included (`docs/design/decisions.md`, "D20").
    pub fn overwritable(&self) -> bool {
        !matches!(self, Unusable::NotACache | Unusable::NotAHead)
    }
}

/// How a cache's file and its map's, `<cache>.head`, are not one cache's
/// ([`Unusable::Unpaired`]), each shape having its own file to remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unpaired {
    /// A map beside no cache: no file at the cache's path, or an empty one. The
    /// map's goes. *Rejected:* reading it as no cache, which loses a partial
    /// parse at the first save; reading it as the cache where it names no
    /// window, which resumes for whoever deleted the cache to start over.
    NoCache,
    /// An unfinished cache whose map is gone. The cache's file goes.
    NoMap,
    /// A cache holding its own map, beside one that is not its. **That one
    /// alone goes**, the cache being whole without it.
    StrayMap,
    /// An unfinished cache beside a map that is not its. Both go.
    AnothersMap,
}

/// What another run is to a cache this one would write
/// ([`Error::CacheWrittenElsewhere`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherWriter {
    /// It is writing the cache now.
    Writing,
    /// It wrote the cache after this run read it, and has finished.
    Wrote,
}

/// What a run refused a cache another writes says, then what the user can do.
fn cache_written_elsewhere(path: &Path, other: OtherWriter) -> String {
    let path = path.display();
    match other {
        OtherWriter::Writing => format!(
            "another run is writing the cache at {path} — wait for it to finish, or name a \
             different cache path"
        ),
        OtherWriter::Wrote => format!(
            "another run wrote the cache at {path} after this one read it — start this one again, \
             or name a different cache path"
        ),
    }
}

/// A `Date32` day count as the date it names, for a refusal to state.
fn calendar_day(days: i32) -> String {
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).expect("the Unix epoch is a date");
    epoch.checked_add_signed(chrono::TimeDelta::days(i64::from(days))).map_or_else(
        || format!("day {days} from 1970"),
        |day| {
            use chrono::Datelike;
            format!("{}-{:02}-{:02}", day.year(), day.month(), day.day())
        },
    )
}

/// What a user can do about a cache that is recognisably ours and cannot be
/// used, in the words every such refusal but [`Unusable::Unpaired`]'s ends
/// with, which names the file to remove — [`Error::CacheUnusable`],
/// which `pgdt info` prints too (`docs/design/decisions.md`, "D20").
pub const OVERWRITE_WAYS_OUT: &str =
    " — remove it, name a different cache path, or have a scan replace it";

/// What a scan refusing an unusable cache says: which way it cannot be used,
/// then what the user can do. **A cache recognisably ours names three ways
/// out, and a file pgdt did not write two**, the flag never replacing it
/// (`pgdt_dump::cache::Unusable::overwritable`).
fn cache_unusable(path: &Path, unusable: &Unusable) -> String {
    let path = path.display();
    let found = match unusable {
        Unusable::NotACache => {
            return format!(
                "{path} is not a pgdt cache, and no scan writes over a file it did not write — \
                 check the path, or name a different cache path"
            );
        }
        Unusable::NotAHead => {
            return format!(
                "{path}.head is not a pgdt file, and a cache at {path} keeps its map there until a \
                 parse finishes it — move that file, or name a different cache path"
            );
        }
        Unusable::Unreadable => format!("the cache at {path} is cut short or damaged"),
        // Its own ways out, naming the file that is in the way: removing the
        // other leaves this one refused, or loses a whole cache.
        Unusable::Unpaired(how) => return unpaired(&path, *how),
        Unusable::UnsupportedVersion { found } => {
            format!(
                "the cache at {path} was written by a different pgdt build (cache format {found})"
            )
        }
        Unusable::SourceChanged { cached_stored_size, live_stored_size } => format!(
            "the cache at {path} was written for a source of {cached_stored_size} byte(s), but \
             this source is {live_stored_size} byte(s), so it describes another file"
        ),
        Unusable::DirectoryChanged { found } => format!(
            "the cache at {path} was written for a source that is not this one now: {found}"
        ),
        Unusable::CompressionContradicted => format!(
            "the cache at {path} records compression details this source contradicts, so it was \
             written for another file"
        ),
        Unusable::CalendarChanged { counted_under, build } => format!(
            "the cache at {path} counted the values a query cannot display against a calendar \
             ending {}, where this build's ends {}, so a mapping pass must count them again",
            calendar_day(*counted_under),
            calendar_day(*build),
        ),
    };
    format!("{found}{}", OVERWRITE_WAYS_OUT)
}

/// [`cache_unusable`], of the cache at `path` whose two files are not a pair.
fn unpaired(path: &std::path::Display<'_>, how: Unpaired) -> String {
    let (found, remove, replace) = match how {
        Unpaired::NoCache => (
            format!(
                "no cache is at {path}, but the map of one no parse finished is at {path}.head, \
                 and is no use without it"
            ),
            format!("{path}.head"),
            "it",
        ),
        Unpaired::NoMap => (
            format!(
                "the cache at {path} is missing its map, which is at {path}.head until a parse \
                 finishes it"
            ),
            format!("{path}"),
            "it",
        ),
        Unpaired::StrayMap => (
            format!(
                "the cache at {path} holds its own map, and the one beside it, at {path}.head, is \
                 not this cache's"
            ),
            format!("{path}.head alone"),
            "both",
        ),
        Unpaired::AnothersMap => (
            format!(
                "the cache at {path} is missing its map, the one beside it, at {path}.head, not \
                 being this cache's"
            ),
            "both".to_string(),
            "them",
        ),
    };
    format!(
        "{found} — remove {remove}, name a different cache path, or have a scan replace {replace}"
    )
}

/// Why a restore refuses a row ending other than its block's first row does,
/// in `CopyReadLineText`'s words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowEndingRefusal {
    /// A raw CR in a block whose rows end in LF, or one not before the LF in a
    /// block whose rows end in CR LF.
    LiteralCarriageReturn,
    /// A row ending in a bare LF in a block whose rows end in CR LF.
    LiteralNewline,
}

impl std::fmt::Display for RowEndingRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::LiteralCarriageReturn => "literal carriage return found in data",
            Self::LiteralNewline => "literal newline found in data",
        })
    }
}

/// The cause of an error raised to several (`crate::repeated`), which each holds:
/// what its variant carries, or the error itself where it carries none.
#[derive(Debug)]
pub(crate) struct Shared(pub(crate) Arc<Error>);

impl Shared {
    fn cause(&self) -> &(dyn std::error::Error + 'static) {
        match &*self.0 {
            Error::Codec { cause, .. } | Error::Join(cause) => &**cause,
            Error::Io(cause) | Error::File { cause, .. } => cause,
            other => other,
        }
    }
}

impl fmt::Display for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.cause(), f)
    }
}

impl std::error::Error for Shared {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause().source()
    }
}

#[cfg(test)]
mod tests;
