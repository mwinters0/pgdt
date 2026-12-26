//! The shell's spelling of each refusal's remedy, in the grammar of whatever
//! registered the dump: a `--source`'s suffixes, or a `STORED AS PGDUMP`
//! statement's options; and `pgdt`'s own commands where the remedy is a
//! parse (`docs/design/decisions.md`, "D107").

use datafusion_pgdump::{MappingPass, Refusal, Spelling};
use pgdt_core::AllowanceFrom;
use pgdt_model::TableName;

/// Which of the shell's two grammars a dump was registered in, and so which
/// one spells its refusals: the provider is handed one at construction, so a
/// refusal carries its spelling in its message wherever DataFusion's CLI
/// prints it, the REPL and `-f` included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grammar {
    /// `--source [NAME=]SOURCE[:SUFFIX]…`.
    Source,
    /// `CREATE EXTERNAL TABLE … STORED AS PGDUMP … OPTIONS ('pgdump.…' …)`.
    Statement,
}

impl Spelling for Grammar {
    fn spell(&self, refused: &Refusal) -> Option<String> {
        spelling(*self, refused)
    }
}

/// **The shell's words for the remedy `refused` names**, in the library's
/// order, or `None` where it has none.
///
/// **Exhaustive over the provider's variants and the library's**, as `pgdt`'s
/// own `refusal::spelling` is: whether a remedy has a spelling here is a
/// property of each variant, so one added to either does not compile until
/// it has been spelled or said to need none.
pub(crate) fn spelling(grammar: Grammar, refused: &Refusal) -> Option<String> {
    let option = |key: &str, value: &str| format!("`'pgdump.{key}' '{value}'`");
    let spelled = match (refused, grammar) {
        (Refusal::Library(refused), _) => return library(grammar, refused),
        (Refusal::CacheNotComplete { pass, .. }, _) => format!("`{}`", parse(pass, &[])),
        (Refusal::MetadataLevel { pass, tables, .. }, Grammar::Source) => {
            format!("`{}`; `:strings`", parse(pass, tables))
        }
        (Refusal::MetadataLevel { pass, tables, .. }, Grammar::Statement) => {
            format!("`{}`; {}", parse(pass, tables), option("schema_mode", "strings"))
        }
        (Refusal::CatalogNameNeeded { .. }, Grammar::Source) => "`--source NAME=SOURCE`".to_string(),
        (Refusal::CatalogNameRefused { .. }, Grammar::Source) => {
            "`--source SOURCE`, without `NAME=`".to_string()
        }
        // A statement registers one table, never a catalog.
        (Refusal::CatalogNameNeeded { .. } | Refusal::CatalogNameRefused { .. }, Grammar::Statement)
        // No name can be given, and none taken from the file.
        | (Refusal::DatabaseUnnamed { .. }, _)
        // The table asked for is not there: the user's own act.
        | (Refusal::Table(_), _) => return None,
    };
    Some(spelled)
}

/// The library's refusal, as [`spelling`] spells it.
fn library(grammar: Grammar, refused: &pgdt_core::Error) -> Option<String> {
    use pgdt_core::Error as Lib;
    let (source, statement) = match refused {
        Lib::SourceChangedWhileRead { .. } | Lib::SourceUncheckable { .. } => {
            ("`:strict-identity=none`", "`'pgdump.strict_identity' 'none'`".to_string())
        }
        Lib::StrictIdentityUnmet { term, .. } => {
            return Some(match grammar {
                Grammar::Source => format!("`pgdt parse`; `:strict-identity=` without `{term}`"),
                Grammar::Statement => {
                    format!("`pgdt parse`; `'pgdump.strict_identity'` without `{term}`")
                }
            });
        }
        // The shell names no cache path, so of the three ways out it spells
        // the scan replacing it; a file pgdt did not write no scan
        // replaces (`docs/design/decisions.md`, "D20").
        Lib::CacheUnusable { unusable, .. } if unusable.overwritable() => {
            return Some("`pgdt parse --overwrite-unusable-cache`".to_string());
        }
        Lib::CachedBlockChanged { path: Some(_), .. } | Lib::BlocksNotRead { .. } => {
            return Some("`pgdt parse`".to_string());
        }
        Lib::MetadataNotScanned { .. } => {
            ("`pgdt parse`; `:strings`", "`pgdt parse`; `'pgdump.schema_mode' 'strings'`".into())
        }
        Lib::FieldDecode { .. } => ("`:strings`", "`'pgdump.schema_mode' 'strings'`".to_string()),
        Lib::TableAtMetadataLevel { .. } => (
            "`pgdt parse --statistics-level` naming it `data`; `:strings`",
            "`pgdt parse --statistics-level` naming it `data`; `'pgdump.schema_mode' 'strings'`"
                .to_string(),
        ),
        Lib::Unrepresentable { .. } => (
            "`:unrepresentable=null`; `:unrepresentable=text`",
            "`'pgdump.unrepresentable' 'null'`; `'pgdump.unrepresentable' 'text'`".to_string(),
        ),
        Lib::TestNeedsDeclaredType { .. } => {
            ("`--source` without `:strings`", "`'pgdump.schema_mode' 'typed'`".to_string())
        }
        // A session's setting, whichever grammar registered the dump, where
        // the allowance was stated: a discovered one is raised where it was
        // found, which the sentence names (`docs/design/decisions.md`, "D211").
        Lib::LineOutgrowsMemory {
            from: AllowanceFrom::Stated | AllowanceFrom::Setting, ..
        } => {
            return Some("`SET pgdump.memory`".to_string());
        }
        Lib::PartitionThroughRoot { inheritance_only: true, .. } => {
            ("`:inheritance=descendants`", "`'pgdump.inheritance' 'descendants'`".to_string())
        }
        Lib::InsertStatementUnread { floor: Some(floor), .. } => {
            return Some(match grammar {
                Grammar::Source => format!("`:restoring-major-floor={floor}`"),
                Grammar::Statement => format!("`'pgdump.restoring_major_floor' '{floor}'`"),
            });
        }
        // Only a statement names a table by a selector that can match two.
        Lib::AmbiguousTable { .. } => match grammar {
            Grammar::Source => return None,
            Grammar::Statement => return Some("`'pgdump.schema'`; `'pgdump.database'`".into()),
        },
        // The rest of an enum's labels are in its declaration, which `info
        // --detail` prints.
        Lib::PredicateValueDecode { unlisted, .. } if *unlisted > 0 => {
            return Some("`pgdt info --detail`".to_string());
        }
        // No remedy, or none the shell has words for: the condition alone, a
        // remedy that is the user's own act, one the sentence states beside
        // the request it refuses, or one the provider never meets — it
        // always names a cache, never resumes, never maps and never writes.
        Lib::CacheUnusable { .. }
        | Lib::CacheWrittenElsewhere { .. }
        | Lib::CacheWindowDamaged { .. }
        | Lib::CachedBlockChanged { path: None, .. }
        | Lib::CacheDisabled { .. }
        | Lib::LineOutgrowsMemory {
            from: AllowanceFrom::Limit | AllowanceFrom::HalfAvailable,
            ..
        }
        | Lib::Io(_)
        | Lib::File { .. }
        | Lib::Join(_)
        | Lib::UnterminatedCopyBlock { .. }
        | Lib::UnendedCopyTerminator { .. }
        | Lib::UnterminatedLargeObjectRegion { .. }
        | Lib::LineTooLong { .. }
        | Lib::ScanCancelled { .. }
        | Lib::InvalidUtf8 { .. }
        | Lib::ColumnCountMismatch { .. }
        | Lib::Arrow(_)
        | Lib::SourceNotReadable { .. }
        | Lib::Remote { .. }
        | Lib::Codec { .. }
        | Lib::CacheEncode(_)
        | Lib::UnknownPredicateColumn { .. }
        | Lib::UnorderedPredicateColumn { .. }
        | Lib::UncomparablePredicateColumn { .. }
        | Lib::PredicateValueDecode { .. }
        | Lib::UnknownProjectionColumn { .. }
        | Lib::DuplicateProjectionColumn { .. }
        | Lib::ResumeQueryMismatch
        | Lib::TableColumnsDisagree { .. }
        | Lib::PartitionThroughRoot { inheritance_only: false, .. }
        | Lib::CompressedChunks { .. }
        | Lib::InsertStatementUnread { floor: None, .. }
        | Lib::TimescaleCatalogUnreadable { .. }
        | Lib::MapIncomplete { .. }
        | Lib::ArchiveRefused(_)
        | Lib::InvocationWithoutConnect { .. }
        | Lib::FieldRefused { .. }
        | Lib::RowEndingRefused { .. }
        | Lib::NullRefused { .. }
        | Lib::InsertFieldRefused { .. }
        | Lib::FieldRefusedRecorded { .. }
        | Lib::FieldRender { .. } => return None,
    };
    Some(match grammar {
        Grammar::Source => source.to_string(),
        Grammar::Statement => statement,
    })
}

/// The `pgdt parse` that runs `pass`, putting `data_level` at the data level
/// and keeping every other table's level but a table of its schema and name
/// in another database's, a parse never recording less than a cache holds.
/// Several are every table the dump refuses at the metadata level
/// ([`Refusal::MetadataLevel`]), so the level is stated of all and none named.
fn parse(pass: &MappingPass, data_level: &[TableName]) -> String {
    let mut parse = format!("pgdt parse --source {}", pass.location);
    if let Some(path) = &pass.cache_path {
        parse.push_str(&format!(" --cache {}", path.display()));
    }
    if pass.goes_past_refused_values() {
        parse.push_str(" --postgres-invalid-values ignore");
    }
    match data_level {
        [] => {}
        [table] => {
            let table = table.qualified_name();
            parse.push_str(&format!(" --statistics-level metadata,{table}=data"));
        }
        _ => parse.push_str(" --statistics-level data"),
    }
    parse
}

#[cfg(test)]
mod tests;
