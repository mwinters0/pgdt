//! What one table query asks for — its projection and its filter beside the
//! batching knobs — and how far a cold query's mapping pass walks
//! (`docs/design/decisions.md`, "Batches, streams and the leader").

use pgdt_codec::compare::ComparisonSemantics;
use pgdt_codec::{SchemaMode, UnrepresentableMode};
use pgdt_core::{Error, Result};
use pgdt_model::{Construct, PostgresInvalidValues, StatisticsView, UnrepresentableTier};

use crate::predicate::Expr;

/// What one table query asks for, and how its batches are cut — but for the
/// rows a batch holds, which each of a plan's streams is asked for
/// ([`TablePartitions::stream`](crate::TablePartitions::stream)).
///
/// Both halves of a query live here — the projection and the filter terms
/// beside the batching knobs — rather than the query half arriving as
/// positional arguments
/// (`docs/design/decisions.md`, "Batches, streams and the leader").
#[derive(Debug, Clone)]
pub struct QueryOptions {
    /// Which columns to materialize, by name, in the order given. `None`
    /// projects every column of the table, in its order; `Some(vec![])` projects none,
    /// which is the `COUNT(*)` shape — every batch then carries a row count
    /// and no arrays. Names are matched against the table's columns
    /// exactly as [`crate::predicate::Predicate::column`] is, so a name the
    /// table does not carry — a descendant's own column among them
    /// (`docs/design/decisions.md`, "D131") — is
    /// `Error::UnknownProjectionColumn` and a
    /// repeated name is `Error::DuplicateProjectionColumn`
    /// (`docs/design/decisions.md`, "D119").
    pub projection: Option<Vec<String>>,
    /// Post-parse row filter (`docs/design/decisions.md`, "D54"),
    /// as a boolean **expression** over single-column terms: a row is kept
    /// only if the root evaluates `Truth::True`. The default is the empty
    /// conjunction, which yields every row, so "no filter" needs no separate
    /// spelling.
    ///
    /// A term may name a column the projection does not: the projection
    /// decides what is *built*, never what may be tested.
    pub filter: Expr,
    /// Which order `filter`'s comparisons answer in: PostgreSQL's, by
    /// default, or DataFusion's order of the value each column emits, which a
    /// comparison this build cannot make that way refuses
    /// ([`ComparisonSemantics`]). Statistics prune a query in either, read
    /// only where they were gathered in its order.
    pub semantics: ComparisonSemantics,
    /// Optional cap on a batch's total field-byte count — counting only the
    /// fields a projection actually builds, since those are the bytes the
    /// batch holds. Whichever of this or the stream's row count is hit first
    /// flushes the batch.
    pub max_bytes: Option<usize>,
    /// Cap on the source byte span an in-flight batch covers — the distance
    /// from the start of its first selected row to the end of its latest, and
    /// the one trigger that bounds what a batch **pins** on a chunk-shaped
    /// source: the zero-copy `Utf8View` path holds a clone of every chunk it
    /// views, which the emitted batch keeps for its consumer
    /// (`docs/design/decisions.md`, "D46").
    /// Defaults to 64 MiB, which no ordinary query reaches; `None` leaves a
    /// batch's span unbounded. What it bounds is the span rounded out to the
    /// retained unit, so on a parcel-path source, whose pallet can exceed the
    /// cap, this is a batch-size knob and not the bound.
    ///
    /// **It is a ceiling, not the span a partitioned replay uses.**
    /// [`Table::plan`](crate::Table::plan) derives the span it charges from the
    /// read-buffer budget and the requested worker count, so `jobs` readers
    /// are bought at the cost of batch size rather than declined
    /// (`docs/design/decisions.md`, "D84"). The derivation only moves down,
    /// and never narrows past **one announced read chunk**
    /// ([`pgdt_dump::ReadOptions::chunk_size_bytes`], which is what a
    /// chunk-shaped source retains) — a span stated below that floor is left
    /// where it was, the floor bounding the derivation rather than the
    /// result; a serial resume ([`TablePartitions::resume`](crate::TablePartitions::resume))
    /// reads under the span the plan derived.
    pub max_source_span: Option<usize>,
    /// Whether to resolve column types against the dump's DDL
    /// (`docs/design/decisions.md`, "D46"). Every `RecordBatch` this build
    /// produces carries the same schema as its query's
    /// [`pgdt_codec::ResolvedSchema`] — a column this build has no
    /// mapping for stays `Utf8View`, as `SchemaMode::Strings` maps every
    /// column.
    pub schema_mode: SchemaMode,
    /// How a value PostgreSQL accepts for a column's declared type and the
    /// column's Arrow type cannot hold is read ([`UnrepresentableMode`]):
    /// NULL, by default, its column read as its text, or refused. Which values those are is the
    /// semantics' to say — Arrow's format spec under PostgreSQL's, and past
    /// the engine's calendar too under DataFusion's
    /// (`docs/design/decisions.md`, "D98"). Moot under
    /// [`SchemaMode::Strings`], which reads every value as its text.
    pub unrepresentable: UnrepresentableMode,
    /// What a read does with a field its type's `*_in` refuses: fails on it,
    /// by default, or reads it as the decoders do, which only a float past
    /// its type's range, a `varchar(n)` or `char(n)` value past its length and
    /// a NULL in a `NOT NULL` column, or beneath it where a `NOT NULL` domain
    /// refuses one, are ([`PostgresInvalidValues`]). The
    /// typed read and every filter reading the field take it alike; a
    /// filter's literal is read as before.
    pub postgres_invalid_values: PostgresInvalidValues,
    /// Whether the replay skips the row groups whose statistics — gathered by
    /// a mapping pass ([`pgdt_mapping::map_file`]) — prove no row satisfies
    /// `filter`, and stops reading a block sorted on a column `filter` bounds
    /// at its first row past the bound. On by default; the rows are the same
    /// either way, and `false` reads every row of every block, which is also
    /// how a value it would not read still raises its decode failure
    /// (`docs/design/decisions.md`, "D54"). What was skipped is a
    /// [`crate::stream::PlanNoteKind::StatisticsPruned`]; a stop is found only
    /// as rows are read, so what it left unread is reported after the fact
    /// ([`crate::stream::TableStream::early_stops`]).
    pub use_statistics: bool,
    /// Whose rows a read of a table reads: its own and every descendant's,
    /// by default, as `SELECT … FROM` reads them on the server, or its own
    /// alone, as `SELECT … FROM ONLY` does ([`Inheritance`]).
    pub inheritance: Inheritance,
    /// The oldest major the dump is restored on, which a read reads a
    /// spelling majors read differently by ([`MajorFloor`]): every supported
    /// major, by default, under which an `INSERT` statement holding an
    /// escape string's `\v` refuses its table, and from 17 on, read as a
    /// vertical tab.
    pub restoring_major_floor: MajorFloor,
}

impl Default for QueryOptions {
    fn default() -> Self {
        Self {
            projection: None,
            filter: Expr::default(),
            semantics: ComparisonSemantics::default(),
            max_bytes: None,
            max_source_span: Some(64 << 20),
            schema_mode: SchemaMode::default(),
            unrepresentable: UnrepresentableMode::default(),
            postgres_invalid_values: PostgresInvalidValues::default(),
            use_statistics: true,
            inheritance: Inheritance::default(),
            restoring_major_floor: MajorFloor::default(),
        }
    }
}

impl QueryOptions {
    /// What is refused of the request itself rather than of any file, so a
    /// caller may ask it before a byte is read and whether or not the table
    /// turns up: a projection naming a column twice
    /// ([`Error::DuplicateProjectionColumn`]). Planning asks it too
    /// ([`Table::plan`](crate::Table::plan)).
    pub fn validate(&self) -> Result<()> {
        if let Some(columns) = self.projection.as_deref() {
            for (i, name) in columns.iter().enumerate() {
                if columns[..i].contains(name) {
                    return Err(Error::DuplicateProjectionColumn { column: name.clone() });
                }
            }
        }
        Ok(())
    }

    /// **How this query's statistics are read where a column holds a value
    /// its type cannot**, as its reads and its filter take one: as NULL under
    /// [`UnrepresentableMode::Null`], in the tiers its semantics cannot hold
    /// (`Self::unrepresentable_reach`), and otherwise every value in
    /// PostgreSQL's order — under the refuse mode; under the untyped mode,
    /// whose columns holding one are text and compare in that order in
    /// PostgreSQL's semantics, and read no bounds in DataFusion's; and under
    /// [`SchemaMode::Strings`], whose text holds every value
    /// (`docs/design/decisions.md`, "D97", "D98").
    pub fn statistics_view(&self) -> StatisticsView {
        match (self.schema_mode, self.unrepresentable, self.unrepresentable_reach()) {
            (SchemaMode::Typed, UnrepresentableMode::Null, UnrepresentableTier::Format) => {
                StatisticsView::Representable
            }
            (SchemaMode::Typed, UnrepresentableMode::Null, UnrepresentableTier::Engine) => {
                StatisticsView::Displayable
            }
            _ => StatisticsView::Every,
        }
    }

    /// **The tiers of value this query's front end cannot hold**, named by the
    /// wider: every layer holds a value to Arrow's format spec, and DataFusion
    /// — whose comparison [`ComparisonSemantics::DataFusion`] is — cannot display
    /// a `date` or timestamp past [`pgdt_model::calendar_end`] either
    /// (`docs/design/decisions.md`, "D98").
    pub(crate) fn unrepresentable_reach(&self) -> UnrepresentableTier {
        match self.semantics {
            ComparisonSemantics::Postgres => UnrepresentableTier::Format,
            ComparisonSemantics::DataFusion => UnrepresentableTier::Engine,
        }
    }
}

/// **Whose rows a read of a table reads** — [`QueryOptions::inheritance`],
/// named for `pg_inherits`, which records partitions and `INHERITS` children
/// alike. A table read either way keeps its columns, the ones a read with
/// its descendants reports; what the mode moves is the rows, the statistics
/// over them, what refuses, and what a column's type is settled from the
/// rows read — an array's dimensions, a column read as its text for a value
/// its type cannot hold (`docs/design/decisions.md`, "D131", "D132").
///
/// **One mode, per dump, `Descendants` everywhere by default**, the library
/// included: the same name means the same rows in every front end, the
/// library's conservative defaults being for resources, not meaning. Not a
/// `--no-timescaledb`, the escape being from PostgreSQL's semantics, which a
/// partitioned dump needs as much; not a boolean `--only`, against the front
/// ends' mode convention; and not per table in SQL, DataFusion's SQL parsing
/// no `FROM ONLY` — one dump registered twice, once in each mode, reads both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Inheritance {
    /// Its own rows and every descendant's, at any depth, each projected to
    /// its columns. The default, in every front end.
    #[default]
    Descendants,
    /// Its own rows alone: the blocks naming it, none of its descendants'.
    /// A partitioned table reads none, a partition root's blocks holding its
    /// partitions' rows written through it included.
    Only,
}

impl Inheritance {
    /// Every mode, in the order a front end lists them.
    pub const ALL: [Self; 2] = [Self::Descendants, Self::Only];
}

/// A mode's word, which every front end writes and reads it by.
impl std::fmt::Display for Inheritance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Descendants => "descendants",
            Self::Only => "only",
        })
    }
}

/// A mode by its word ([`Display`](std::fmt::Display)'s), in any case.
impl std::str::FromStr for Inheritance {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, String> {
        Self::ALL.into_iter().find(|mode| mode.to_string().eq_ignore_ascii_case(text)).ok_or_else(
            || {
                let words: Vec<String> = Self::ALL.iter().map(|mode| format!("`{mode}`")).collect();
                format!("`{text}` is not one of {}", words.join(", "))
            },
        )
    }
}

/// **A floor on the major a dump is restored on** —
/// [`QueryOptions::restoring_major_floor`]. The literal rule reads a spelling
/// over a set of majors: refused where every one refuses it, read where those
/// reading it give it one meaning, and our shortfall where they disagree
/// (`docs/design/roadmap.md`, "A literal is guaranteed in `*_out`'s form and
/// never read past `*_in`'s"). The set is every supported major by default,
/// [`Self::OLDEST`], and those from the floor under another, so a floor opts
/// into what the majors from it read. Only an escape string's `\v` in an
/// `INSERT` statement reads otherwise under one today ([`Self::reading`]).
///
/// **One per dump, fixed where it is opened**, on every surface the value
/// modes have (`docs/design/decisions.md`, "D103", "D186"); the map is
/// neutral to it, so one cache serves every floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MajorFloor(u32);

impl MajorFloor {
    /// The oldest supported major: every supported one, so no floor at all.
    // deficiency: KD224 — a read is over a set of majors, every supported one
    // by default or those from a floor, where a dump is to be read as one
    // major: its server's, the newest supported where that is unknown or
    // newer, or one the reader names (D282). So a spelling the set reads
    // otherwise than the dump's own major does is misread or refused, or read
    // where that major refuses it, and no surface can name an exact major.
    pub const OLDEST: Self = Self(13);
    /// The newest supported major.
    // deficiency: KD223 — 19's new types, `oid8` and `regdatabase`, are read
    // as ones this build does not know: as text, compared by its bytes, an
    // ordering under PostgreSQL's semantics refused. The invariants before
    // I98, which a reading at 19 rests on, are not yet read there.
    pub const NEWEST: Self = Self(19);

    /// The floor at `major`, which names a supported major.
    pub fn new(major: u32) -> std::result::Result<Self, String> {
        let floor = Self(major);
        match (Self::OLDEST..=Self::NEWEST).contains(&floor) {
            true => Ok(floor),
            false => Err(format!(
                "`{major}` is not a supported PostgreSQL major, {} to {}",
                Self::OLDEST,
                Self::NEWEST
            )),
        }
    }

    /// The major it names.
    pub fn major(self) -> u32 {
        self.0
    }

    /// **The lowest floor under which a read takes a statement `construct`
    /// stops**, or `None` where no floor reads it: an escape string's `\v`,
    /// which 17 reads as a vertical tab and 13 to 16 as `v` (I97), is read
    /// from 17, as the scanner writes its row.
    pub fn reading(construct: Construct) -> Option<Self> {
        match construct {
            Construct::VerticalTab => Some(Self(17)),
            _ => None,
        }
    }

    /// Whether a read under this floor takes a statement `construct` stops
    /// ([`Self::reading`]).
    pub fn reads(self, construct: Construct) -> bool {
        Self::reading(construct).is_some_and(|floor| self >= floor)
    }
}

/// [`MajorFloor::OLDEST`]: no floor.
impl Default for MajorFloor {
    fn default() -> Self {
        Self::OLDEST
    }
}

/// The major's number, which every front end writes and reads it by.
impl std::fmt::Display for MajorFloor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A floor by its major's number ([`MajorFloor::new`]).
impl std::str::FromStr for MajorFloor {
    type Err = String;

    fn from_str(text: &str) -> std::result::Result<Self, String> {
        let major = text.trim().parse().map_err(|_| format!("`{text}` is not a major's number"))?;
        Self::new(major)
    }
}

/// How far a cold query's mapping pass walks ([`Table::settle`](crate::Table::settle);
/// `docs/design/decisions.md`, "D48"). Rows are always replayed from blocks the map
/// already holds, so this controls how much of the file a query pays to map
/// before any row comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScanExtent {
    /// Stop as soon as the queried table is settled: at least one matching
    /// block has closed, none of the matching blocks carried a partition-root
    /// marker (I2 — a marked block's name owns further blocks that are *not*
    /// adjacent, so only EOF enumerates them), and the map holds no
    /// `\connect`, after which a name can be defined again. A table with a
    /// declared descendant, or with an ancestor in a TimescaleDB database,
    /// never stops early (`docs/design/decisions.md`, "D131", "D134"). This is what
    /// keeps a query against an early table in a huge dump from costing a
    /// full scan.
    ///
    /// What it gives up: a second, conflicting candidate past the stopping
    /// point is never seen, so `Error::AmbiguousTable` reports only what the
    /// scan reached. A file whose *first* segment has no `\connect` is the
    /// case with no early signal at all.
    ///
    /// Deficiency register: `deficiency: KD6` — so a second, conflicting
    /// table past the stopping point is never seen, `Error::AmbiguousTable` is
    /// not raised for it, and the query answers with the candidate it found;
    /// nor is a second dump writing no `\connect`, which a pass reaching it
    /// refuses (`docs/design/decisions.md`, "D328").
    /// **(c) unowned**; promoted by a concatenated or `pg_dumpall`-style file
    /// reaching a user through a cold query. [`Self::Full`], or a query after
    /// `pgdt parse`, gives exact detection today, which is why the DataFusion
    /// provider, reading only a complete map, never shows it; closing it by
    /// default means giving up the early stop.
    #[default]
    UntilTargetSettled,
    /// Map the whole file before returning anything. Costs a full scan and
    /// gives exact ambiguity detection and a complete, reusable cache — the
    /// same map `pgdt parse` builds.
    Full,
}

#[cfg(test)]
mod tests;
