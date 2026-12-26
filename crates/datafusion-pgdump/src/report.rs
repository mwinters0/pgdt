//! What registration and planning report to the caller's sink.
//!
//! **What a dump or a table is, is reported when it is registered**, a table
//! to the sink it is built with: the file-level channel once per
//! registration of the dump ([`PgDump::report`] for a table had alone), and each table's per-column findings and its columns'
//! divergence from PostgreSQL in the semantics every scan asks for — or, for
//! the tables a catalog does not list, one [`RefusedTables`] per ground they
//! share and registration, after the catalogs' tables — save the columns
//! on their database's collation, or on `C` in its encoding, which are one
//! [`UncollatedColumns`] finding per collation or encoding and registration,
//! after the rest. **What a scan's plan settled is reported when it is planned**, from `scan()`, to
//! that sink. Each but those two is [`Located`]. A query raises nothing
//! on the comparison channel here — a pushed filter is one the library answers
//! as DataFusion does, so that channel is empty
//! (`pgdt_query::Table::divergences` said it already, per column) — and what
//! a scan finds while reading is a plan metric, not a finding
//! ([`crate::exec`]). **A plan note quoting a budget is wrapped in a
//! [`BudgetedPlanNote`]**, which says where that budget came from.
//!
//! The sink is the caller's because DataFusion 55 offers a provider no
//! non-error channel — a `Diagnostic` rides only on an error — and `log`
//! below `error` is hidden at `datafusion-cli`'s default level, which no test here checks. *Rejected: reporting what a
//! query raised after its statement*, which would mean owning
//! `datafusion-cli`'s REPL loop; *a scan's counts drained per partition as
//! `Info` findings*, which a stderr sink never prints, where a metric is what
//! Parquet's pruning already is.

use std::any::Any;
use std::collections::BTreeSet;
use std::sync::Arc;

use pgdt_codec::compare::ComparisonDivergence;
use pgdt_io::Allowance;
use pgdt_model::{DiagnosticSink, Finding, Severity, TableName};
use pgdt_query::{ComparisonNote, PlanLever, PlanNote};

use crate::budget::BudgetAccount;
use crate::dump::PgDump;
use crate::error::{Error, Refusal, spelled};

/// **A finding with what it is about**: the dump, or a table as SQL names it,
/// beside the library's own finding, which names a column at most
/// (`pgdt_codec::ResolvedColumn`, `pgdt_query::ComparisonNote`) — one sink
/// hearing every table of every registered dump. Its sentence is the
/// finding's, the subject in front.
///
/// [`Finding::as_any`] is this, so a structured sink downcasts to it, reads
/// [`Located::subject`], and downcasts [`Located::finding`] to the library's
/// record — a plan note quoting a budget to its [`BudgetedPlanNote`]. Every
/// finding the adapter reports is one, but a registration's [`RefusedTables`]
/// and [`UncollatedColumns`], each naming its own subject.
#[derive(Debug)]
pub struct Located {
    /// What the finding is about: the dump's origin, or the table as SQL
    /// reaches it.
    pub subject: String,
    /// The finding itself.
    pub finding: Box<dyn Finding>,
}

impl Located {
    fn new(subject: &str, finding: impl Finding + 'static) -> Self {
        Self { subject: subject.to_string(), finding: Box::new(finding) }
    }
}

impl Finding for Located {
    fn severity(&self) -> Severity {
        self.finding.severity()
    }

    fn message(&self) -> String {
        format!("{}: {}", self.subject, self.finding.message())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Hand `finding` to `sink`, about `subject`.
pub(crate) fn report_located(
    sink: &dyn DiagnosticSink,
    subject: &str,
    finding: impl Finding + 'static,
) {
    sink.report(&Located::new(subject, finding));
}

impl PgDump {
    /// Hand what the file-level channel says about this dump and its cache
    /// to `sink`, each finding about the dump's origin.
    pub fn report(&self, sink: &dyn DiagnosticSink) {
        for finding in self.diagnostics() {
            report_located(sink, self.origin(), finding.clone());
        }
    }
}

/// Where a table's findings and its scans' plan notes go: the name SQL
/// reaches it by, and the sink it was built with.
pub(crate) struct Reporting {
    pub(crate) subject: String,
    pub(crate) sink: Arc<dyn DiagnosticSink>,
}

impl Reporting {
    /// Hand `finding` to the sink, about this table.
    pub(crate) fn report(&self, finding: impl Finding + 'static) {
        report_located(self.sink.as_ref(), &self.subject, finding);
    }
}

/// A table of the dump its catalog does not list, because the library's plan
/// of it refuses — its `COPY` blocks naming different columns, say — with
/// that refusal: one of a [`RefusedTables`].
#[derive(Debug)]
pub struct RefusedTable {
    /// The table as SQL would reach it, were it listed.
    pub name: String,
    /// The table, as the dump names it.
    pub table: TableName,
    /// What planning it raised.
    pub error: Error,
}

/// **The tables one registration leaves unlisted on one ground**, as one
/// finding: every table with blocks no pass has read, say. A table refused for
/// what is its own alone is a finding of one
/// (`docs/design/decisions.md`, "D339"). It is what [`crate::register_dump`]
/// hands the sink in place of the tables' findings, every catalog's tables in
/// it, and the only place their refusals are said: a query naming one finds no
/// such table (`crate::catalog::PgDumpCatalog`).
///
/// Its message counts the tables and says the first one's refusal; a caller
/// wanting each table's reads the fields by downcasting ([`Finding::as_any`]).
#[derive(Debug)]
pub struct RefusedTables {
    /// What the registration is named by: the dump's origin.
    pub subject: String,
    /// Each table, by catalog, schema and name; never none.
    pub tables: Vec<RefusedTable>,
    /// The front end's words for the remedy of them all, where it has any:
    /// its spelling of the first's refusal, or of one naming every table
    /// where the remedy does ([`Refusal::MetadataLevel`]).
    pub spelling: Option<String>,
}

impl Finding for RefusedTables {
    /// An error: the dump holds rows no query of this session can reach.
    fn severity(&self) -> Severity {
        Severity::Error
    }

    fn message(&self) -> String {
        let RefusedTable { name, error, .. } = &self.tables[0];
        let refusal = spelled(error.refusal(), self.spelling.as_deref());
        match self.tables.len() {
            1 => format!("{name}: not listed, since no query of it can be planned: {refusal}"),
            count => format!(
                "{}: {count} tables are not listed, since no query of them can be planned, all \
                 for the same reason; the first, {name}: {refusal}",
                self.subject
            ),
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What a refusal turns on, and its remedy with it, where a dump's other
/// tables can share it: what is left of the refusal once the table and the
/// places it names are taken out.
#[derive(Debug, PartialEq, Eq)]
enum Ground {
    MetadataLevel,
    BlocksNotRead,
    CompressedChunks,
    ThroughRoot { database: Option<String>, root: String },
    CatalogUnreadable { missing: Vec<String>, malformed: Vec<String> },
    StatementUnread { construct: String },
}

impl Ground {
    /// The ground `refused` refuses `table` on, `None` where it is the
    /// table's own, which any refusal not named here is taken to be: said
    /// apart, none is lost.
    fn of(table: &TableName, refused: &Refusal) -> Option<Self> {
        use pgdt_core::Error as Lib;
        Some(match refused {
            Refusal::MetadataLevel { .. } => Self::MetadataLevel,
            Refusal::Library(Lib::BlocksNotRead { .. }) => Self::BlocksNotRead,
            Refusal::Library(Lib::CompressedChunks { .. }) => Self::CompressedChunks,
            Refusal::Library(Lib::PartitionThroughRoot { root, .. }) => {
                Self::ThroughRoot { database: table.database.clone(), root: root.clone() }
            }
            Refusal::Library(Lib::TimescaleCatalogUnreadable { missing, malformed, .. }) => {
                Self::CatalogUnreadable { missing: missing.clone(), malformed: malformed.clone() }
            }
            Refusal::Library(Lib::InsertStatementUnread { construct, .. }) => {
                Self::StatementUnread { construct: construct.clone() }
            }
            _ => return None,
        })
    }
}

/// A registration's [`RefusedTables`], gathered as its catalogs are built and
/// reported after them.
#[derive(Default)]
pub(crate) struct Unlisted {
    /// The tables of each ground met, in the order first met.
    grounds: Vec<(Option<Ground>, Vec<RefusedTable>)>,
}

impl Unlisted {
    /// Count `refused` among the tables sharing its ground.
    pub(crate) fn add(&mut self, refused: RefusedTable) {
        let ground = Ground::of(&refused.table, refused.error.refusal());
        let held = self.grounds.iter_mut().find(|(held, _)| ground.is_some() && *held == ground);
        match held {
            Some((_, tables)) => tables.push(refused),
            None => self.grounds.push((ground, vec![refused])),
        }
    }

    /// Hand `sink` each ground's finding, about `dump` and spelled as it spells.
    pub(crate) fn report(self, dump: &PgDump, sink: &dyn DiagnosticSink) {
        for (_, tables) in self.grounds {
            let first = &tables[0];
            let spelling = match first.error.refusal() {
                Refusal::MetadataLevel { pass, .. } if tables.len() > 1 => {
                    let table = first.table.qualified_name();
                    let all = Refusal::MetadataLevel {
                        refused: Box::new(pgdt_core::Error::TableAtMetadataLevel { table }),
                        pass: pass.clone(),
                        tables: tables.iter().map(|refused| refused.table.clone()).collect(),
                    };
                    dump.speller().error(all).spelling().map(str::to_owned)
                }
                _ => first.error.spelling().map(str::to_owned),
            };
            let subject = dump.origin().to_string();
            sink.report(&RefusedTables { subject, tables, spelling });
        }
    }
}

/// **The columns one registration compares bytewise though their database's
/// collation orders them**, as one finding in place of a [`ComparisonNote`] a
/// column: every column of a collatable type declaring no `COLLATE` and not
/// bytewise by its type or its database's stated collation, of every table
/// whose database's collation the dump does not record
/// ([`ComparisonDivergence::UnknownCollation`]), or records alike
/// ([`ComparisonDivergence::DatabaseCollation`]) — so a dump of two databases
/// on two collations has two — or every column on `C` in a database whose
/// encoding orders otherwise than UTF-8, the same sentence whatever put it there
/// ([`ComparisonDivergence::DatabaseEncoding`]). [`crate::register_dump`] reports
/// them for the dump, every catalog's tables in them, and [`crate::PgDump::table`] for its
/// table — the factory's registration of a statement's table. None is reported
/// where no column is one.
///
/// Its message is the one sentence for them all, counting columns and tables;
/// a caller wanting its own reads the fields by downcasting
/// ([`Finding::as_any`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncollatedColumns {
    /// What the registration is named by: the dump's origin, or the table as
    /// the statement registering it names it.
    pub subject: String,
    /// `(table, column)`, each table as SQL reaches it; a nested column
    /// diverging at several positions is one column.
    pub columns: BTreeSet<(String, String)>,
    /// Why each is compared bytewise, the library's own clause
    /// ([`ComparisonNote::bytewise_reason`]).
    pub reason: String,
}

impl Finding for UncollatedColumns {
    /// A warning, as each column's note would have been.
    fn severity(&self) -> Severity {
        Severity::Warning
    }

    fn message(&self) -> String {
        let tables = self.columns.iter().map(|(table, _)| table).collect::<BTreeSet<_>>().len();
        format!(
            "{}: {} column(s) in {tables} table(s) are each compared bytewise: {}",
            self.subject,
            self.columns.len(),
            self.reason
        )
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A registration's [`UncollatedColumns`], gathered as its tables are built
/// and reported after them.
pub(crate) struct Uncollated {
    subject: String,
    /// One per reason met, in the order first met.
    findings: Vec<UncollatedColumns>,
}

impl Uncollated {
    /// None yet, of the registration named `subject`.
    pub(crate) fn of(subject: &str) -> Self {
        Self { subject: subject.to_string(), findings: Vec::new() }
    }

    /// Count `note` under `table` if what it says is of its database's
    /// collation or encoding, saying whether it was.
    pub(crate) fn count(&mut self, table: &str, note: &ComparisonNote) -> bool {
        if !matches!(
            note.divergence,
            ComparisonDivergence::UnknownCollation
                | ComparisonDivergence::DatabaseCollation(_)
                | ComparisonDivergence::DatabaseEncoding(_)
        ) {
            return false;
        }
        let reason = note.bytewise_reason().unwrap_or_default();
        let held = self.findings.iter().position(|finding| finding.reason == reason);
        let at = held.unwrap_or_else(|| {
            self.findings.push(UncollatedColumns {
                subject: self.subject.clone(),
                columns: BTreeSet::new(),
                reason: reason.into_owned(),
            });
            self.findings.len() - 1
        });
        self.findings[at].columns.insert((table.to_string(), note.column.clone()));
        true
    }

    /// Hand each to `sink`.
    pub(crate) fn report(&self, sink: &dyn DiagnosticSink) {
        for finding in &self.findings {
            sink.report(finding);
        }
    }
}

/// A plan note quoting a budget ([`PlanNote::budget_bytes`]), with the
/// account of what that budget was carved from. The library states a budget and never where it
/// came from (`docs/design/decisions.md`, "D64"), so this is the provider's
/// half, as `pgdt`'s `plan_note_origin` is `pgdt`'s.
///
/// **Its message is the note's followed by one clause**: the allowance and
/// its origin and the holdings that came off it — or, where no
/// allowance was found, the library's default the budget was drawn from and
/// what the live scans drew of it — and the settings that
/// would move what the note reports — each a key a user types as it stands,
/// and one for each lever the note lists ([`PlanNote::levers`]), so a key
/// inert for this source and budget is never offered: `pgdump.memory` for a
/// larger allowance, with `datafusion.runtime.memory_limit` beside it where
/// the session's pool states a limit the allowance lost; `pgdump.chunk_size`
/// for a smaller read chunk; `datafusion.execution.target_partitions` for
/// fewer sub-streams. The levers are the library's, computed where the
/// budget is carved and the reader sized, so nothing here re-derives either.
/// What live scans drew is named and has no key (`KD38`). A caller wanting
/// its own words reads [`BudgetedPlanNote::note`] and
/// [`BudgetedPlanNote::account`] by downcasting ([`Finding::as_any`]).
///
/// *Rejected: an English clause appended in `report_plan`*, leaving an
/// embedder to parse prose; *the binary's sink wording it*, which has no
/// account to read; *every key on every note*, which tells the reader nothing
/// about this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetedPlanNote {
    /// The library's note, as its plan settled it.
    pub note: PlanNote,
    /// What the scan's budget was carved from, when the scan drew it.
    pub account: BudgetAccount,
}

impl Finding for BudgetedPlanNote {
    fn severity(&self) -> Severity {
        self.note.severity()
    }

    fn message(&self) -> String {
        format!("{} — {}", self.note.message(), self.clause())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl BudgetedPlanNote {
    /// Where the budget came from, and what moves it.
    fn clause(&self) -> String {
        let BudgetAccount { allowance, pool_limit, resident, drawn, lines, retained } =
            &self.account;
        let origin = match allowance {
            Allowance::Setting(_) => Some("stated by pgdump.memory".to_string()),
            Allowance::Stated(_) => Some("stated when the session's budget was built".to_string()),
            Allowance::Limit(limit) => {
                Some(format!("the limit {} states", limit.read_from.display()))
            }
            Allowance::HalfAvailable(_) => Some(
                "half of what the machine reports available, no memory limit being found"
                    .to_string(),
            ),
            Allowance::NoneFound => None,
        };
        let carved = match (allowance.bytes(), origin) {
            (Some(allowance), Some(origin)) => {
                let pool = match pool_limit {
                    0 => "the session's memory pool states no limit".to_string(),
                    bytes => format!("the session's memory pool is granted {bytes} byte(s)"),
                };
                let retention = match retained {
                    0 => String::new(),
                    bytes => format!(
                        ", the allocator is billed {bytes} byte(s) for what it keeps of what it frees"
                    ),
                };
                format!(
                    "that budget was carved from an allowance of {allowance} resident byte(s), \
                     {origin}, against which {pool}{retention}, the attached dumps' statistics \
                     hold {resident} byte(s) and the scans still running had drawn {drawn} \
                     byte(s) and carved {lines} byte(s) for their longest lines and their \
                     readers' rows"
                )
            }
            _ => format!(
                "no allowance was found — no memory limit, and the machine's available memory \
                 could not be read — so that budget was drawn from the library's default of \
                 {} byte(s), of which the scans still running had drawn {drawn} byte(s)",
                pgdt_io::DEFAULT_MEMORY_BUDGET
            ),
        };
        let mut keys = Vec::new();
        for lever in &self.note.levers {
            match lever {
                PlanLever::LargerAllowance => {
                    keys.push("pgdump.memory (the allowance)");
                    if allowance.bytes().is_some() && *pool_limit > 0 {
                        keys.push("datafusion.runtime.memory_limit (the pool's grant)");
                    }
                }
                PlanLever::SmallerReadChunk => keys.push("pgdump.chunk_size (the read chunk)"),
                PlanLever::FewerSubStreams => {
                    keys.push("datafusion.execution.target_partitions (the sub-streams asked for)");
                }
            }
        }
        match keys.as_slice() {
            [] => format!("{carved}; no setting moves it for this source and budget"),
            keys => format!("{carved}; the settings that move it: {}", keys.join(", ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pgdt_query::PlanNoteKind;

    use super::*;

    fn account(allowance: Allowance, pool_limit: u64) -> BudgetAccount {
        BudgetAccount { allowance, pool_limit, resident: 7, drawn: 11, lines: 13, retained: 0 }
    }

    fn note(kind: PlanNoteKind, levers: &[PlanLever]) -> PlanNote {
        PlanNote { kind, levers: levers.to_vec() }
    }

    const ALLOWANCE: &str = "pgdump.memory";
    const POOL: &str = "datafusion.runtime.memory_limit";
    const CHUNK: &str = "pgdump.chunk_size";
    const COUNT: &str = "datafusion.execution.target_partitions";

    /// The keys the clause's list names, the origin's own words aside.
    fn keys(message: &str) -> Vec<&'static str> {
        let listed = message.split_once("the settings that move it: ").map_or("", |(_, list)| list);
        [ALLOWANCE, POOL, CHUNK, COUNT].into_iter().filter(|key| listed.contains(key)).collect()
    }

    /// **Tables share a ground where what refuses them, and its remedy, is
    /// one**, the table and the places it names aside: one root of one
    /// database, one catalog's fault, one construct. A refusal that is the
    /// table's own is never shared, two alike among them.
    #[test]
    fn tables_share_a_ground_by_what_refuses_them() {
        use pgdt_core::{Error as Lib, Position};
        let table = || "public.t".to_string();
        let through = |root: &str| Lib::PartitionThroughRoot {
            table: table(),
            root: root.to_string(),
            header_offsets: Vec::new(),
            inheritance_only: false,
        };
        let catalog = |missing: &str| Lib::TimescaleCatalogUnreadable {
            table: table(),
            missing: vec![missing.to_string()],
            malformed: Vec::new(),
        };
        let statement = |line, construct: &str| Lib::InsertStatementUnread {
            table: table(),
            line,
            offset: Position::in_file(line),
            construct: construct.to_string(),
            floor: None,
        };
        let disagree = || Lib::TableColumnsDisagree {
            table: table(),
            header_offset: Position::in_file(0),
            other_offset: Position::in_file(9),
        };
        let mut unlisted = Unlisted::default();
        for (database, refused) in [
            ("a", Lib::BlocksNotRead { table: table(), blocks: 1 }),
            ("a", through("public.r")),
            ("b", Lib::BlocksNotRead { table: table(), blocks: 2 }),
            ("b", through("public.r")),
            ("a", through("public.s")),
            ("a", through("public.r")),
            ("a", Lib::CompressedChunks { table: table(), chunks: vec!["c".into()] }),
            ("a", Lib::CompressedChunks { table: table(), chunks: vec!["d".into()] }),
            ("a", catalog("chunk.id")),
            ("a", catalog("chunk.status")),
            ("a", catalog("chunk.id")),
            ("a", statement(1, "a cast")),
            ("a", statement(2, "a vertical tab")),
            ("a", statement(3, "a cast")),
            ("a", disagree()),
            ("a", disagree()),
        ] {
            let table = TableName {
                database: Some(database.to_string()),
                schema: Some("public".to_string()),
                table: "t".to_string(),
            };
            unlisted.add(RefusedTable { name: String::new(), table, error: refused.into() });
        }
        let counts: Vec<_> = unlisted.grounds.iter().map(|(_, tables)| tables.len()).collect();
        assert_eq!(counts, [2, 2, 1, 1, 2, 2, 1, 2, 1, 1, 1]);
    }

    /// **The note's sentence, then one clause**: the allowance and where it
    /// came from, every holding by its number — the allocator's retention
    /// only where it is billed — and a key for each lever the
    /// note lists and no other — the pool's beside the allowance's only where
    /// it states a limit.
    #[test]
    fn the_clause_names_the_account_and_the_keys_that_move_it() {
        let floor = note(
            PlanNoteKind::AllocationBelowFloor { unit_bytes: 8, memory_bytes: 0 },
            &[PlanLever::LargerAllowance],
        );
        let read_from = PathBuf::from("/sys/fs/cgroup/memory.max");
        let limit = Allowance::Limit(pgdt_io::MemoryLimit { bytes: 4 << 30, read_from });
        let wrapped = BudgetedPlanNote { note: floor.clone(), account: account(limit, 1 << 20) };
        let message = wrapped.message();
        assert!(message.starts_with(&format!("{} — ", floor.message())), "{message}");
        for term in [
            "an allowance of 4294967296 resident byte(s), the limit /sys/fs/cgroup/memory.max states",
            "the session's memory pool is granted 1048576 byte(s)",
            "statistics hold 7 byte(s)",
            "had drawn 11 byte(s)",
            "carved 13 byte(s) for their longest lines and their readers' rows",
        ] {
            assert!(message.contains(term), "{term}: {message}");
        }
        assert_eq!(keys(&message), [ALLOWANCE, POOL], "{message}");
        assert_eq!(wrapped.severity(), floor.severity());

        let limited = BudgetedPlanNote {
            note: note(
                PlanNoteKind::ParallelismBudgetLimited {
                    requested: 4,
                    planned: 1,
                    footprint: 8,
                    max_source_span: None,
                    memory_bytes: 8,
                },
                &[PlanLever::LargerAllowance, PlanLever::SmallerReadChunk],
            ),
            account: account(Allowance::Setting(4 << 30), 0),
        };
        let message = limited.message();
        for term in ["stated by pgdump.memory", "the session's memory pool states no limit"] {
            assert!(message.contains(term), "{term}: {message}");
        }
        assert!(!message.contains("the allocator"), "none retained, none named: {message}");
        assert_eq!(keys(&message), [ALLOWANCE, CHUNK], "{message}");
        let retaining = BudgetedPlanNote {
            account: BudgetAccount { retained: 17, ..limited.account.clone() },
            ..limited
        };
        let message = retaining.message();
        let term = "the allocator is billed 17 byte(s) for what it keeps of what it frees";
        assert!(message.contains(term), "{message}");

        let narrowed = BudgetedPlanNote {
            note: note(
                PlanNoteKind::BatchSpanNarrowed {
                    stated_bytes: 16,
                    planned_bytes: 8,
                    workers: 2,
                    memory_bytes: 8,
                },
                &[PlanLever::SmallerReadChunk, PlanLever::FewerSubStreams],
            ),
            account: account(Allowance::HalfAvailable(4 << 30), 1 << 20),
        };
        let message = narrowed.message();
        assert!(message.contains("half of what the machine reports available"), "{message}");
        assert_eq!(keys(&message), [CHUNK, COUNT], "no allowance key, so no pool key: {message}");

        let unfound = BudgetedPlanNote {
            note: floor,
            account: BudgetAccount {
                allowance: Allowance::NoneFound,
                pool_limit: 1 << 20,
                resident: 0,
                drawn: 16 << 20,
                lines: 0,
                retained: 0,
            },
        };
        let message = unfound.message();
        assert!(message.contains("no allowance was found"), "{message}");
        let shared = format!("default of {} byte(s)", pgdt_io::DEFAULT_MEMORY_BUDGET);
        assert!(message.contains(&shared), "{message}");
        assert!(message.contains(&format!("had drawn {} byte(s)", 16 << 20)), "{message}");
        assert_eq!(keys(&message), [ALLOWANCE], "{message}");
    }

    /// **A plain source's floor at `DEFAULT_MEMORY_BUDGET` offers the chunk
    /// alone**: no allowance raises that budget, so neither `pgdump.memory`
    /// nor the pool's key is named.
    #[test]
    fn a_floor_no_allowance_raises_names_only_the_chunk() {
        let capped = BudgetedPlanNote {
            note: note(
                PlanNoteKind::AllocationBelowFloor {
                    unit_bytes: 128 << 20,
                    memory_bytes: pgdt_io::DEFAULT_MEMORY_BUDGET,
                },
                &[PlanLever::SmallerReadChunk],
            ),
            account: account(Allowance::Setting(4 << 30), 1 << 20),
        };
        let message = capped.message();
        assert_eq!(keys(&message), [CHUNK], "{message}");
        let unmoved = BudgetedPlanNote {
            note: note(capped.note.kind.clone(), &[]),
            account: capped.account.clone(),
        };
        assert!(unmoved.message().ends_with("no setting moves it for this source and budget"));
    }
}
