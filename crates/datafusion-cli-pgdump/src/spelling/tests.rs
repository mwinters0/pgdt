use std::path::PathBuf;

use pgdt_core::{Position, Unusable};
use pgdt_model::PostgresInvalidValues;

use super::*;

fn pass(postgres_invalid_values: PostgresInvalidValues) -> MappingPass {
    MappingPass { location: "/d/koji.dump".to_string(), cache_path: None, postgres_invalid_values }
}

fn metadata_level(postgres_invalid_values: PostgresInvalidValues, tables: &[&str]) -> Refusal {
    Refusal::MetadataLevel {
        refused: Box::new(pgdt_core::Error::TableAtMetadataLevel { table: "public.meta".into() }),
        pass: pass(postgres_invalid_values),
        tables: tables
            .iter()
            .map(|table| TableName {
                database: None,
                schema: Some("public".to_string()),
                table: table.to_string(),
            })
            .collect(),
    }
}

/// **Each refusal names its remedy in the grammar that registered its
/// dump**: a `--source`'s suffix or a statement's `pgdump.` option, and under
/// either a `SET` or a `pgdt` command where the remedy is one. Which variants have a
/// spelling is an exhaustive match, so the compiler pins the coverage and
/// this test pins the words — one case per refusal the shell spells, its
/// spelling under each grammar, `None` where that grammar has none.
#[test]
fn each_refusal_is_spelled_in_its_registration_s_grammar() {
    let lib = |err: pgdt_core::Error| Refusal::Library(err);
    let cache = || PathBuf::from("koji.dump.pgdt");
    let cases: Vec<(Refusal, Option<&str>, Option<&str>)> = vec![
        (
            Refusal::CacheNotComplete {
                pass: pass(PostgresInvalidValues::Default),
                why: "there is no cache".into(),
            },
            Some("`pgdt parse --source /d/koji.dump`"),
            Some("`pgdt parse --source /d/koji.dump`"),
        ),
        // Opened to go past what PostgreSQL refuses, the parse goes past
        // them too, where the default parse would fail at the first.
        (
            Refusal::CacheNotComplete {
                pass: MappingPass {
                    cache_path: Some(cache()),
                    ..pass(PostgresInvalidValues::Ignore)
                },
                why: "there is no cache".into(),
            },
            Some(
                "`pgdt parse --source /d/koji.dump --cache koji.dump.pgdt \
                 --postgres-invalid-values ignore`",
            ),
            Some(
                "`pgdt parse --source /d/koji.dump --cache koji.dump.pgdt \
                 --postgres-invalid-values ignore`",
            ),
        ),
        (
            metadata_level(PostgresInvalidValues::Default, &["meta"]),
            Some(
                "`pgdt parse --source /d/koji.dump --statistics-level metadata,public.meta=data`; \
                 `:strings`",
            ),
            Some(
                "`pgdt parse --source /d/koji.dump --statistics-level metadata,public.meta=data`; \
                 `'pgdump.schema_mode' 'strings'`",
            ),
        ),
        (
            metadata_level(PostgresInvalidValues::Ignore, &["meta"]),
            Some(
                "`pgdt parse --source /d/koji.dump --postgres-invalid-values ignore \
                 --statistics-level metadata,public.meta=data`; `:strings`",
            ),
            Some(
                "`pgdt parse --source /d/koji.dump --postgres-invalid-values ignore \
                 --statistics-level metadata,public.meta=data`; \
                 `'pgdump.schema_mode' 'strings'`",
            ),
        ),
        // Several are every table at the metadata level, so none is named.
        (
            metadata_level(PostgresInvalidValues::Default, &["meta", "more"]),
            Some("`pgdt parse --source /d/koji.dump --statistics-level data`; `:strings`"),
            Some(
                "`pgdt parse --source /d/koji.dump --statistics-level data`; \
                 `'pgdump.schema_mode' 'strings'`",
            ),
        ),
        (
            Refusal::CatalogNameNeeded { origin: "/d/koji.dump".into() },
            Some("`--source NAME=SOURCE`"),
            None,
        ),
        (
            Refusal::CatalogNameRefused {
                origin: "/d/all.dump".into(),
                databases: 2,
                name: "shop".into(),
            },
            Some("`--source SOURCE`, without `NAME=`"),
            None,
        ),
        (Refusal::DatabaseUnnamed { origin: "/d/all.dump".into() }, None, None),
        (Refusal::Table("/d/koji.dump holds no table `x`".into()), None, None),
        (
            lib(pgdt_core::Error::SourceChangedWhileRead { differences: "its size moved".into() }),
            Some("`:strict-identity=none`"),
            Some("`'pgdump.strict_identity' 'none'`"),
        ),
        (
            lib(pgdt_core::Error::SourceUncheckable { why: "no entity tag".into() }),
            Some("`:strict-identity=none`"),
            Some("`'pgdump.strict_identity' 'none'`"),
        ),
        (
            lib(pgdt_core::Error::StrictIdentityUnmet {
                path: cache(),
                term: "time",
                unmet: "the modification time moved".into(),
            }),
            Some("`pgdt parse`; `:strict-identity=` without `time`"),
            Some("`pgdt parse`; `'pgdump.strict_identity'` without `time`"),
        ),
        (
            lib(pgdt_core::Error::CacheUnusable {
                path: cache(),
                unusable: Unusable::SourceChanged { cached_stored_size: 10, live_stored_size: 11 },
            }),
            Some("`pgdt parse --overwrite-unusable-cache`"),
            Some("`pgdt parse --overwrite-unusable-cache`"),
        ),
        (
            lib(pgdt_core::Error::CacheUnusable { path: cache(), unusable: Unusable::NotACache }),
            None,
            None,
        ),
        (
            lib(pgdt_core::Error::CacheUnusable { path: cache(), unusable: Unusable::NotAHead }),
            None,
            None,
        ),
        (lib(pgdt_core::Error::CacheWindowDamaged { path: cache() }), None, None),
        (lib(pgdt_core::Error::ArchiveRefused(pgdt_core::ArchiveRefusal::Remote)), None, None),
        (
            lib(pgdt_core::Error::CachedBlockChanged {
                path: Some(cache()),
                header_offset: Position::in_file(4096),
            }),
            Some("`pgdt parse`"),
            Some("`pgdt parse`"),
        ),
        (
            lib(pgdt_core::Error::BlocksNotRead { table: "public.t".into(), blocks: 2 }),
            Some("`pgdt parse`"),
            Some("`pgdt parse`"),
        ),
        (
            lib(pgdt_core::Error::MetadataNotScanned { database: Some("shop".into()) }),
            Some("`pgdt parse`; `:strings`"),
            Some("`pgdt parse`; `'pgdump.schema_mode' 'strings'`"),
        ),
        (
            lib(pgdt_core::Error::FieldDecode {
                table: "public.t".into(),
                column: "a".into(),
                line_offset: Position::in_file(7),
                declared_type: "integer".into(),
                value: "abc".into(),
            }),
            Some("`:strings`"),
            Some("`'pgdump.schema_mode' 'strings'`"),
        ),
        (
            lib(pgdt_core::Error::TableAtMetadataLevel { table: "public.meta".into() }),
            Some("`pgdt parse --statistics-level` naming it `data`; `:strings`"),
            Some(
                "`pgdt parse --statistics-level` naming it `data`; \
                 `'pgdump.schema_mode' 'strings'`",
            ),
        ),
        (
            lib(pgdt_core::Error::Unrepresentable {
                table: "public.t".into(),
                column: "d".into(),
                declared_type: "date".into(),
                values: 1,
            }),
            Some("`:unrepresentable=null`; `:unrepresentable=text`"),
            Some("`'pgdump.unrepresentable' 'null'`; `'pgdump.unrepresentable' 'text'`"),
        ),
        (
            lib(pgdt_core::Error::TestNeedsDeclaredType { column: "d".into(), op: "<" }),
            Some("`--source` without `:strings`"),
            Some("`'pgdump.schema_mode' 'typed'`"),
        ),
        (
            lib(pgdt_core::Error::LineOutgrowsMemory {
                offset: Position::in_file(4096),
                needs: 1 << 30,
                holds: 64 << 20,
                beside: 0,
                allowance: 512 << 20,
                holding: pgdt_core::Holding::Line,
                from: pgdt_core::AllowanceFrom::Stated,
                least: Some(2 << 30),
            }),
            Some("`SET pgdump.memory`"),
            Some("`SET pgdump.memory`"),
        ),
        (
            lib(pgdt_core::Error::LineOutgrowsMemory {
                offset: Position::in_file(4096),
                needs: 1 << 30,
                holds: 64 << 20,
                beside: 0,
                allowance: 512 << 20,
                holding: pgdt_core::Holding::Line,
                from: pgdt_core::AllowanceFrom::Limit,
                least: Some(2 << 30),
            }),
            None,
            None,
        ),
        (
            lib(pgdt_core::Error::AmbiguousTable {
                name: "t".into(),
                candidates: vec!["a.t".into(), "b.t".into()],
            }),
            None,
            Some("`'pgdump.schema'`; `'pgdump.database'`"),
        ),
        (
            lib(pgdt_core::Error::PredicateValueDecode {
                column: "mood".into(),
                op: "=",
                value: "meh".into(),
                declared_type: "public.mood".into(),
                accepted: "one of `happy`".into(),
                unlisted: 30,
            }),
            Some("`pgdt info --detail`"),
            Some("`pgdt info --detail`"),
        ),
        (
            lib(pgdt_core::Error::PartitionThroughRoot {
                table: "public.t_1".into(),
                root: "public.t".into(),
                header_offsets: vec![Position::in_file(4096)],
                inheritance_only: true,
            }),
            Some("`:inheritance=descendants`"),
            Some("`'pgdump.inheritance' 'descendants'`"),
        ),
        (
            lib(pgdt_core::Error::PartitionThroughRoot {
                table: "public.t_1".into(),
                root: "public.t".into(),
                header_offsets: vec![Position::in_file(4096)],
                inheritance_only: false,
            }),
            None,
            None,
        ),
        (
            lib(pgdt_core::Error::InsertStatementUnread {
                table: "public.t".into(),
                line: 7,
                offset: Position::in_file(4096),
                construct: "an escape string's `\\v`".into(),
                floor: Some(17),
            }),
            Some("`:restoring-major-floor=17`"),
            Some("`'pgdump.restoring_major_floor' '17'`"),
        ),
        (
            lib(pgdt_core::Error::InsertStatementUnread {
                table: "public.t".into(),
                line: 7,
                offset: Position::in_file(4096),
                construct: "a cast or a typed literal".into(),
                floor: None,
            }),
            None,
            None,
        ),
        (lib(pgdt_core::Error::CacheDisabled { operation: "open" }), None, None),
    ];
    for (refused, source, statement) in cases {
        assert_eq!(spelling(Grammar::Source, &refused).as_deref(), source, "{refused}");
        assert_eq!(spelling(Grammar::Statement, &refused).as_deref(), statement, "{refused}");
        // The library's sentence, and the provider's own, name no flag or
        // command of the shell's.
        let said = refused.to_string();
        for spelled in ["pgdt parse", "--", ":strings", "'pgdump."] {
            assert!(!said.contains(spelled), "{said}");
        }
    }
}
