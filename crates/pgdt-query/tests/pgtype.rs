//! Type resolution against real `pg_dump` output — `fixtures/*/types/default.sql`
//! (`docs/design/decisions.md`, "Type resolution and decoders"). Unlike
//! `crates/pgdt-codec/src/pgtype.rs`'s and `resolve.rs`'s unit tests (hand-written
//! `TypeDef`s), this exercises the whole "declared type string, as `pg_dump`
//! actually wrote it, resolved against that same dump's `CREATE TYPE` list"
//! path end to end, the same evidence `tests/preamble.rs` pins the DDL
//! grammar against.

use pgdt_io::ByteRangeSource;
use std::path::Path;
use std::sync::Arc;

use arrow::datatypes::{DataType, Field, Fields};
use pgdt_codec::UnrepresentableMode;
use pgdt_codec::pgtype::NestedPlan;
use pgdt_codec::{ColumnResolution, SchemaMode, resolve_columns};
use pgdt_dump::ScanOptions;
use pgdt_fixtures::build_index;
use pgdt_io::LocalFileSource;
use pgdt_model::{DumpMetadata, TableName};
use pgdt_query::QueryOptions;

mod common;
use common::{all_fixtures, mapped, multidb_fixture, sweep_request, types_fixture};
use pgdt_dump::ReadOptions;
use pgdt_fixtures::arranged;
use tokio_util::sync::CancellationToken;

async fn metadata(path: &Path) -> DumpMetadata {
    let source = LocalFileSource::open(path).unwrap();
    let index = build_index(&source, &ScanOptions::default()).await.unwrap();
    std::sync::Arc::unwrap_or_clone(index.metadata.expect("build_index always populates metadata"))
}

/// Resolve every declared column of `qualified`, in DDL order, as though a
/// `COPY` header named each — a generated column included, which a real
/// header omits.
fn resolve_table(meta: &DumpMetadata, qualified: &str) -> pgdt_codec::ResolvedSchema {
    let db = meta.databases.first().unwrap();
    let cols: Vec<String> =
        db.tables.get(qualified).unwrap().columns.iter().map(|c| c.name.clone()).collect();
    // No census: this file pins what the *DDL alone* resolves to, which is
    // the optimistic type every array column starts from
    // (`docs/design/decisions.md`, "D35" — consuming
    // one is `tests/census.rs`'s subject).
    resolve_columns(qualified, &cols, Some(meta), db.name.as_deref(), SchemaMode::Typed, &[])
}

/// Just the resolutions, for a terse per-table assertion.
fn resolutions(meta: &DumpMetadata, qualified: &str) -> Vec<ColumnResolution> {
    resolve_table(meta, qualified).columns().iter().map(|c| c.resolution().clone()).collect()
}

fn list_of(child: DataType) -> DataType {
    DataType::List(Arc::new(Field::new("item", child, true)))
}

/// The five-field range struct as `crate::pgtype` builds it — restated here
/// rather than exported, so a change to the field names or nullability has to
/// be made in two places deliberately.
fn range_struct(bound: DataType) -> DataType {
    DataType::Struct(Fields::from(vec![
        Field::new("lower", bound.clone(), true),
        Field::new("upper", bound, true),
        Field::new("lower_inclusive", DataType::Boolean, false),
        Field::new("upper_inclusive", DataType::Boolean, false),
        Field::new("empty", DataType::Boolean, false),
    ]))
}

#[tokio::test]
async fn every_column_family_resolves_as_the_mapping_table_says() {
    use ColumnResolution::Mapped;
    for version in [13, 16, 18] {
        let meta = metadata(&types_fixture(version, "default")).await;
        let m = |table: &str| resolutions(&meta, table);
        let v = version;

        // Integers, floats, numeric, text, date/time, uuid, bytea, json,
        // net -- every column here should be `Mapped` (id included).
        for table in [
            "public.t_int",
            "public.t_float",
            "public.t_text",
            "public.t_date",
            "public.t_time",
            "public.t_timestamp",
            // Every spelling `format_type` writes around a typmod, and its
            // `bpchar`: read as the grammar reads them, never `UnknownType`.
            "public.t_type_spelling",
            "public.t_uuid",
            "public.t_bytea",
        ] {
            assert!(m(table).iter().all(|r| *r == Mapped), "pg_dump {v}: {table} = {:?}", m(table));
        }

        // `numeric` picks Decimal128/256 by precision, Utf8View past 76 or
        // with no typmod at all -- all still `Mapped`, never `UnknownType`.
        assert!(m("public.t_numeric").iter().all(|r| *r == Mapped), "pg_dump {v}");

        // `json`/`jsonb`, `inet`/`cidr`/`macaddr`/`macaddr8` map to
        // `Utf8View` deliberately -- still `Mapped`, not `UnknownType`.
        assert!(m("public.t_json").iter().all(|r| *r == Mapped), "pg_dump {v}");
        assert!(m("public.t_net").iter().all(|r| *r == Mapped), "pg_dump {v}");

        // `interval` maps too, to its `MonthDayNano` struct.
        assert!(m("public.t_interval").iter().all(|r| *r == Mapped), "pg_dump {v}");

        // Arrays: every array column maps to a `List` of its element type,
        // whatever that element is (I21 — the declared type never says how
        // many dimensions the values have; that is the decoder's problem, not
        // resolution's).
        let array_res = m("public.t_array");
        assert!(array_res.iter().all(|r| *r == Mapped), "pg_dump {v}: t_array = {array_res:?}");

        // A built-in range type (`int4range`, no dot) resolves through the
        // hardcoded subtype table, since PostgreSQL keeps a built-in's
        // subtype in the catalog rather than in DDL text.
        let range_res = m("public.t_range");
        assert!(range_res.iter().all(|r| *r == Mapped), "pg_dump {v}: t_range = {range_res:?}");

        // A range over a text subtype maps the same way a numeric one does —
        // the subtype decides the bound type, not whether it resolves.
        assert_eq!(m("public.t_text_range")[1], Mapped, "pg_dump {v}: t_text_range.v_textrange");

        // Every column of the array-shape table maps from the declared type
        // alone — `integer[][]`, a column whose rows disagree about
        // dimensionality, and one carrying an `[lb:ub]=` prefix are
        // indistinguishable here (I21). Only the data separates them: the
        // block's census, which resolution reads once it has one (D43).
        let shape_res = m("public.t_array_shape");
        assert!(shape_res.iter().all(|r| *r == Mapped), "pg_dump {v}: t_array_shape");

        // Every spelling collapsed to `integer[]` before the file was
        // written (I28), so by the time resolution sees them there is nothing
        // left to tell apart — which is the point of the table, and the
        // reason the spellings need a unit test rather than a fixture.
        let spelling_res = m("public.t_array_spelling");
        assert!(
            spelling_res.iter().all(|r| *r == Mapped),
            "pg_dump {v}: t_array_spelling = {spelling_res:?}"
        );

        // A composite, an array *of* that composite, a composite with an
        // array *field*, and a zero-field composite (I23) — the recursion
        // composes in both nesting orders and bottoms out on an empty field
        // list without special-casing it.
        let composite_res = m("public.t_composite");
        assert!(composite_res.iter().all(|r| *r == Mapped), "pg_dump {v}: {composite_res:?}");

        // `mybase` is opaque on its own account; `mybase[]` is refused for
        // its *element*, and the two are told apart so `pgdt info` can say
        // which happened.
        let base_res = m("public.t_base_type");
        assert_eq!(base_res[1], ColumnResolution::OpaqueBaseType, "pg_dump {v}: v_mybase");
        assert_eq!(
            base_res[2],
            ColumnResolution::OpaqueElementType,
            "pg_dump {v}: t_base_type.v_mybase_array"
        );

        // The delimiter trap wearing a domain (I22). Resolution unwraps
        // `public.box_domain` to `box`, which this build's table has no entry
        // for, so the scalar is `UnknownType`. The array is refused for its
        // element — and the refusal has to survive the domain indirection,
        // since a domain's own DDL records nothing about the `;` separator it
        // inherited. Getting this wrong yields `List<Utf8View>` and a
        // literal split on the wrong character, which round-trips exactly and
        // is wrong.
        let delim_res = m("public.t_delimiter");
        assert_eq!(delim_res[0], Mapped, "pg_dump {v}: t_delimiter.id");
        assert_eq!(
            delim_res[1],
            ColumnResolution::UnknownType,
            "pg_dump {v}: t_delimiter.v_box_domain (domain over box)"
        );
        assert_eq!(
            delim_res[2],
            ColumnResolution::OpaqueElementType,
            "pg_dump {v}: t_delimiter.v_box_domain_array"
        );

        // Enum and domain-over-domain columns both resolve `Mapped` -- the
        // enum via `Dictionary`, the domain transitively through its base.
        // A label-less enum is the one `CREATE TYPE ... AS ENUM` form with
        // nothing to map to.
        let enum_domain_res = m("public.t_enum_domain");
        assert_eq!(
            enum_domain_res,
            [Mapped, Mapped, Mapped, ColumnResolution::EmptyEnum],
            "pg_dump {v}: t_enum_domain"
        );

        // An array whose element type is itself an array, through a domain
        // (I26): refused, and told apart from the opaque-element refusal
        // above because `integer[]` is understood, not opaque. Every other
        // column of this table is a shape that composes two mechanisms and
        // maps -- including the composite whose `arr` *field* carries the
        // refused type, which is a `Utf8View` field inside a mapped `Struct`
        // rather than a refusal of the whole column.
        let nested_res = m("public.t_nested_array");
        assert_eq!(
            nested_res,
            [
                Mapped,
                ColumnResolution::NestedArrayElement,
                Mapped,
                Mapped,
                Mapped,
                Mapped,
                Mapped,
                Mapped
            ],
            "pg_dump {v}: t_nested_array"
        );
    }
}

/// The Arrow types and [`NestedPlan`]s the four container families resolve
/// to, against real `pg_dump` output rather than hand-built `TypeDef`s — the
/// mapping table's own statement, one level down from
/// `every_column_family_resolves_as_the_mapping_table_says`'s outcomes.
#[tokio::test]
async fn the_container_families_resolve_to_the_arrow_types_the_mapping_table_names() {
    for version in [13, 16, 18] {
        let meta = metadata(&types_fixture(version, "default")).await;
        let v = version;

        let arrays = resolve_table(&meta, "public.t_array");
        let field = |r: &pgdt_codec::ResolvedSchema, name: &str| {
            let i = r.schema().index_of(name).unwrap();
            (r.schema().field(i).data_type().clone(), r.columns()[i].plan().clone())
        };
        let flat = NestedPlan::array(NestedPlan::Scalar);
        assert_eq!(
            field(&arrays, "v_empty"),
            (list_of(DataType::Int32), flat.clone()),
            "pg_dump {v}: integer[]"
        );
        assert_eq!(
            field(&arrays, "v_text_special"),
            (list_of(DataType::Utf8View), flat.clone()),
            "pg_dump {v}: text[]"
        );
        assert_eq!(
            field(&arrays, "v_enum_array"),
            (
                list_of(DataType::Dictionary(Box::new(DataType::Int32), Box::new(DataType::Utf8))),
                flat.clone()
            ),
            "pg_dump {v}: an enum element keeps its dictionary inside the list"
        );

        // A composite is a `Struct` in declaration order; an array of one and
        // a composite with an array field are the same recursion, two ways up.
        let composites = resolve_table(&meta, "public.t_composite");
        let point2d = DataType::Struct(Fields::from(vec![
            Field::new("x", DataType::Int32, true),
            Field::new("y", DataType::Utf8View, true),
        ]));
        let point_plan = NestedPlan::record(vec![NestedPlan::Scalar, NestedPlan::Scalar]);
        assert_eq!(
            field(&composites, "v_point"),
            (point2d.clone(), point_plan.clone()),
            "pg_dump {v}: public.point2d"
        );
        assert_eq!(
            field(&composites, "v_points"),
            (list_of(point2d), NestedPlan::array(point_plan)),
            "pg_dump {v}: public.point2d[]"
        );
        assert_eq!(
            field(&composites, "v_tagged"),
            (
                DataType::Struct(Fields::from(vec![
                    Field::new("label", DataType::Utf8View, true),
                    Field::new("tags", list_of(DataType::Utf8View), true),
                ])),
                NestedPlan::record(vec![NestedPlan::Scalar, flat.clone()])
            ),
            "pg_dump {v}: a composite with a text[] field"
        );
        // A zero-field composite is a zero-field `Struct` (I23), not a
        // refusal — the analogy with `EmptyEnum` does not hold, because `()`
        // is a real value that round-trips.
        assert_eq!(
            field(&composites, "v_empty_comp"),
            (DataType::Struct(Fields::empty()), NestedPlan::record([])),
            "pg_dump {v}: CREATE TYPE ... AS ()"
        );

        // A built-in range's subtype is hardcoded; a user-defined one's comes
        // from its own DDL.
        let bound_plan = NestedPlan::Range(Box::new(NestedPlan::Scalar));
        assert_eq!(
            field(&resolve_table(&meta, "public.t_range"), "v_range"),
            (range_struct(DataType::Int32), bound_plan.clone()),
            "pg_dump {v}: int4range"
        );
        assert_eq!(
            field(&resolve_table(&meta, "public.t_user_range"), "v_myrange"),
            (range_struct(DataType::Float64), bound_plan.clone()),
            "pg_dump {v}: CREATE TYPE ... AS RANGE (subtype = double precision)"
        );
        assert_eq!(
            field(&resolve_table(&meta, "public.t_text_range"), "v_textrange"),
            (range_struct(DataType::Utf8View), bound_plan),
            "pg_dump {v}: a range over text"
        );

        // Multiranges are PG14+ (I10). The companion of a user range has no
        // `CREATE TYPE` of its own anywhere in the file, so its bound type
        // can only come from the range that names it.
        if version >= 14 {
            let multi = resolve_table(&meta, "public.t_multirange");
            assert_eq!(
                field(&multi, "v_int4multirange"),
                (
                    list_of(range_struct(DataType::Int32)),
                    NestedPlan::Multirange(Box::new(NestedPlan::Scalar))
                ),
                "pg_dump {v}: int4multirange"
            );
            assert_eq!(
                field(&multi, "v_myrange_multi"),
                (
                    list_of(range_struct(DataType::Float64)),
                    NestedPlan::Multirange(Box::new(NestedPlan::Scalar))
                ),
                "pg_dump {v}: public.myrange_multi"
            );
        }

        // The two refusals stay `Utf8View`, with nothing nested behind them.
        for (table, column) in
            [("public.t_base_type", "v_mybase_array"), ("public.t_delimiter", "v_box_domain_array")]
        {
            let resolved = resolve_table(&meta, table);
            assert_eq!(
                field(&resolved, column),
                (DataType::Utf8View, NestedPlan::Scalar),
                "pg_dump {v}: {table}.{column}"
            );
        }
    }
}

#[tokio::test]
async fn enum_column_maps_to_a_dictionary_and_domain_to_its_base_type() {
    for version in [13, 16, 18] {
        let meta = metadata(&types_fixture(version, "default")).await;
        let db = meta.databases.first().unwrap();
        let cols = vec!["v_mood".to_string(), "v_domain".to_string()];
        let resolved = resolve_columns(
            "public.t_enum_domain",
            &cols,
            Some(&meta),
            db.name.as_deref(),
            SchemaMode::Typed,
            &[],
        );
        assert_eq!(
            resolved.schema().field(0).data_type(),
            &DataType::Dictionary(Box::new(DataType::Int32), Box::new(DataType::Utf8)),
            "pg_dump {version}"
        );
        // `derived_domain` is a domain over `base_domain`, itself a domain
        // over `integer` -- transitive resolution must reach `Int32`.
        assert_eq!(resolved.schema().field(1).data_type(), &DataType::Int32, "pg_dump {version}");
        assert!(db.tables.contains_key("public.t_enum_domain"), "pg_dump {version}");
    }
}

/// `oid` against real `pg_dump` output, at the boundary a signed reading gets
/// wrong: `UInt32`, and the file holding 2147483648 and 4294967295 as plain
/// unsigned digits.
#[tokio::test]
async fn an_oid_column_resolves_unsigned() {
    for version in [13, 16, 18] {
        let meta = metadata(&types_fixture(version, "default")).await;
        let resolved = resolve_table(&meta, "public.t_oid");
        assert_eq!(resolved.schema().field(1).name(), "v_oid", "pg_dump {version}");
        assert_eq!(resolved.schema().field(1).data_type(), &DataType::UInt32, "pg_dump {version}");
    }
}

/// The two canonical extension names, on the fields of real columns
/// (`docs/design/decisions.md`, "D37"). What a consumer reads
/// is the metadata, so that is what is asserted — and `arrow.json`'s empty
/// metadata value is part of the spelling, not an accident.
///
/// The `id` column beside each is the negative half: a name is a claim about
/// the column it sits on, so an `Int32` must carry none.
#[tokio::test]
async fn the_canonical_extension_names_land_on_the_columns_that_claim_them() {
    const NAME: &str = "ARROW:extension:name";
    for version in [13, 16, 18] {
        let meta = metadata(&types_fixture(version, "default")).await;

        let uuid = resolve_table(&meta, "public.t_uuid");
        assert_eq!(uuid.schema().field(0).metadata().get(NAME), None, "pg_dump {version}: id");
        assert_eq!(
            uuid.schema().field(1).metadata().get(NAME).map(String::as_str),
            Some("arrow.uuid"),
            "pg_dump {version}: v_uuid"
        );

        let json = resolve_table(&meta, "public.t_json");
        for column in [1, 2] {
            let field = json.schema().field(column);
            assert_eq!(
                field.metadata().get(NAME).map(String::as_str),
                Some("arrow.json"),
                "pg_dump {version}: {}",
                field.name()
            );
            assert_eq!(
                field.metadata().get("ARROW:extension:metadata").map(String::as_str),
                Some(""),
                "pg_dump {version}: {}",
                field.name()
            );
        }

        // A `text` column reaches the same `Utf8View` and claims nothing.
        let text = resolve_table(&meta, "public.t_text");
        assert!(text.schema().fields().iter().all(|f| f.metadata().get(NAME).is_none()));
    }
}

/// `--quote-all-identifiers` quotes every built-in `format_type` does not
/// spell as a keyword (I8), and quoting changes no type: every column of the
/// `types` schema resolves to the Arrow field, the outcome, the literal form
/// and the ordering verdict it does unquoted, at every major.
#[tokio::test]
async fn every_column_resolves_alike_with_every_identifier_quoted() {
    for version in common::VERSIONS {
        let quoted = metadata(&types_fixture(version, "quote-all-identifiers")).await;
        let bare = metadata(&types_fixture(version, "default")).await;
        let tables = &bare.databases.first().unwrap().tables;
        assert!(!tables.is_empty(), "pg_dump {version}: no tables");
        for table in tables.keys() {
            let (q, b) = (resolve_table(&quoted, table), resolve_table(&bare, table));
            let orders = |r: &pgdt_codec::ResolvedSchema| {
                r.columns().iter().map(|c| c.comparison().orders()).collect::<Vec<_>>()
            };
            assert_eq!(q.schema(), b.schema(), "pg_dump {version}: {table}");
            let resolutions = |r: &pgdt_codec::ResolvedSchema| {
                r.columns()
                    .iter()
                    .map(|c| (c.resolution().clone(), c.plan().clone()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(resolutions(&q), resolutions(&b), "pg_dump {version}: {table}");
            assert_eq!(orders(&q), orders(&b), "pg_dump {version}: {table}");
        }
    }
}

/// **A bit string's length is read off the spelling `format_type` writes**
/// (I8): a column declared `bit` written `bit(1)`, one with no typmod written
/// `"bit"`, and `bit varying` with a length and without, at every major and
/// in every flag set declaring the table and writing its rows as `COPY`. A
/// strict parse reads `t_bit`, whose values are each as long as their column
/// admits, and checks every column of it; one bit more or fewer in a column
/// with a length is refused there, as `bit_in` and `varbit_in` refuse it,
/// and a digit no bit string holds is refused in `"bit"`, which reads any
/// length.
#[tokio::test]
async fn a_bit_string_s_length_is_read_off_the_spelling_pg_dump_writes() {
    use pgdt_core::Error;
    use pgdt_dump::cache::CacheMode;
    use pgdt_mapping::statistics::StatisticsRequest;
    use pgdt_mapping::{map_file, strict_unchecked};
    use pgdt_model::PostgresInvalidValues;
    let strict = PostgresInvalidValues::Strict;
    let spelled = [
        ("id", "integer"),
        ("v_bit", "bit(1)"),
        ("v_bit3", "bit(3)"),
        ("v_varbit", "bit varying"),
        ("v_varbit5", "bit varying(5)"),
        ("v_bit_any", "\"bit\""),
    ];
    for version in common::VERSIONS {
        let dir = types_fixture(version, "default").parent().unwrap().to_path_buf();
        let mut flag_sets = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "sql")
                || common::refused_field(&path).is_some()
                || common::holds_inserts(&path)
            {
                continue;
            }
            flag_sets += 1;
            let label = format!("pg_dump {version} {}", path.display());
            let local_file = LocalFileSource::open(&path).unwrap();
            let holdings = local_file.holdings().clone();
            let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
            let run = map_file(
                CacheMode::DISABLED.open_source(Arc::clone(&source), &holdings).await.unwrap(),
                ReadOptions::default(),
                &arranged(1),
                strict,
                &StatisticsRequest::DATA,
                &CancellationToken::new(),
            )
            .await
            .unwrap_or_else(|e| panic!("{label}: a strict parse refused: {e}"));
            let block = run.index.blocks().find(|b| b.header.matches("public.t_bit"));
            let block = block.unwrap_or_else(|| panic!("{label}: no `t_bit` block"));
            let Some(meta) = run.index.metadata.as_deref() else { panic!("{label}") };
            let db = meta.databases.first().unwrap();
            if !db.tables.contains_key("public.t_bit") {
                assert!(path.ends_with("data-only.sql"), "{label}");
                continue;
            }
            let declared: Vec<(&str, &str)> = db
                .declared_columns("public.t_bit")
                .iter()
                .map(|c| (c.name.as_str(), c.declared_type.as_str()))
                .collect();
            assert_eq!(declared, spelled, "{label}");
            assert!(block.record.checked_in_full, "{label}");
            let unchecked = strict_unchecked(
                pgdt_model::ListedBlock::Read(block),
                Some(meta),
                db.name.as_deref(),
            );
            assert!(unchecked.is_empty(), "{label}: {unchecked:?}");
        }
        assert!(flag_sets > 2, "pg_dump {version}: {flag_sets} flag sets");
    }

    let tmp = tempfile::tempdir().unwrap();
    let row = "\n1\t1\t101\t\t10101\t1100110011\n";
    for version in common::VERSIONS {
        let text = std::fs::read_to_string(types_fixture(version, "default")).unwrap();
        assert_eq!(text.matches(row).count(), 1, "pg_dump {version}");
        for (column, declared, field) in [
            ("v_bit", "bit(1)", "10"),
            ("v_bit", "bit(1)", ""),
            ("v_bit3", "bit(3)", "1010"),
            ("v_bit3", "bit(3)", "10"),
            ("v_varbit5", "bit varying(5)", "101010"),
            ("v_varbit", "bit varying", "102"),
            ("v_bit_any", "\"bit\"", "12"),
        ] {
            let at = spelled.iter().position(|(name, _)| *name == column).unwrap();
            let mut cells: Vec<&str> = row.trim_matches('\n').split('\t').collect();
            cells[at] = field;
            let mutated = format!("\n{}\n", cells.join("\t"));
            let path = tmp.path().join(format!("{version}-{column}-{field}.sql"));
            std::fs::write(&path, text.replace(row, &mutated)).unwrap();
            let label = format!("pg_dump {version}: {column} `{field}`");
            let local_file = LocalFileSource::open(&path).unwrap();
            let holdings = local_file.holdings().clone();
            let source: Arc<dyn ByteRangeSource> = Arc::new(local_file);
            match map_file(
                CacheMode::DISABLED.open_source(Arc::clone(&source), &holdings).await.unwrap(),
                ReadOptions::default(),
                &arranged(1),
                strict,
                &StatisticsRequest::DATA,
                &CancellationToken::new(),
            )
            .await
            {
                Err(Error::FieldRefused { column: named, declared_type, line, value, .. }) => {
                    assert_eq!(
                        (named.as_str(), &*declared_type, line, value.as_str()),
                        (column, declared, 1, field),
                        "{label}"
                    );
                }
                other => panic!("{label}: expected a strict parse to refuse it, got {other:?}"),
            }
        }
    }
}

/// I29's own dump, as `pg_dump 16.14` wrote it: every type name needs quoting,
/// and each column resolves to the type it names, the arrays included — the
/// definition and the declaration compared in one spelling.
#[tokio::test]
async fn a_type_name_needing_quotes_resolves_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quoted.sql");
    std::fs::write(
        &path,
        [
            "CREATE SCHEMA s;",
            r#"CREATE DOMAIN s."d[3]" AS integer;"#,
            r#"CREATE DOMAIN s."my type" AS integer;"#,
            r#"CREATE TYPE s."weird[]" AS ENUM ("#,
            "    'a',",
            "    'b'",
            ");",
            r#"CREATE DOMAIN s."x ARRAY" AS integer;"#,
            "CREATE TABLE s.t (",
            r#"    a s."weird[]","#,
            r#"    b s."my type","#,
            r#"    c s."x ARRAY","#,
            r#"    d s."d[3]","#,
            r#"    e s."weird[]"[],"#,
            r#"    f s."my type"[],"#,
            r#"    g s."x ARRAY"[]"#,
            ");",
            "COPY s.t (a, b, c, d, e, f, g) FROM stdin;",
            "a\t1\t2\t3\t{b}\t{4}\t{5}",
            "\\.",
            "",
        ]
        .join("\n"),
    )
    .unwrap();
    let meta = metadata(&path).await;
    let resolved = resolve_table(&meta, "s.t");
    assert!(
        resolved.columns().iter().all(|r| *r.resolution() == ColumnResolution::Mapped),
        "{resolved:?}"
    );
    let label = DataType::Dictionary(Box::new(DataType::Int32), Box::new(DataType::Utf8));
    let types: Vec<&DataType> = resolved.schema().fields().iter().map(|f| f.data_type()).collect();
    assert_eq!(
        types,
        [
            &label,
            &DataType::Int32,
            &DataType::Int32,
            &DataType::Int32,
            &list_of(label.clone()),
            &list_of(DataType::Int32),
            &list_of(DataType::Int32),
        ]
    );
}

/// Real-shape smoke test for `resolve_columns` against genuine multi-database
/// `DumpMetadata` (as opposed to `resolve.rs`'s hand-built
/// `database_selects_by_attributed_name_not_by_first_match`, which proves
/// exact-name selection with deliberately differing types): resolution must
/// not error or degrade just because `metadata.databases` has more than one
/// entry, and selecting each database explicitly by name must reach that
/// same database's own declared types.
#[tokio::test]
async fn resolution_still_works_against_metadata_with_more_than_one_database() {
    use ColumnResolution::Mapped;
    for version in [13, 16, 18] {
        let (_dir, path) = multidb_fixture(version);
        let meta = metadata(&path).await;
        assert_eq!(meta.databases.len(), 2, "pg_dump {version}");

        for db in &meta.databases {
            let cols: Vec<String> = db
                .tables
                .get("public.widgets")
                .unwrap()
                .columns
                .iter()
                .map(|c| c.name.clone())
                .collect();
            let resolved = resolve_columns(
                "public.widgets",
                &cols,
                Some(&meta),
                db.name.as_deref(),
                SchemaMode::Typed,
                &[],
            );
            assert!(
                resolved.columns().iter().all(|r| *r.resolution() == Mapped),
                "pg_dump {version}, database {:?}: {:?}",
                db.name,
                resolved.columns()
            );
        }
    }
}

/// **Every [`ColumnResolution`] variant, written once**, either as an outcome a
/// fixture column must produce or as the written exemption, and from that one
/// list: `outcome_name`, whose match has no wildcard arm and denies an
/// unreachable one, so a new variant stops this file compiling until it is
/// placed, and a variant placed twice does too; `EVERY_OUTCOME`, the outcomes
/// a fixture must produce; and `EXEMPT`, those it cannot.
macro_rules! resolution_outcomes {
    (fixture: [$($covered:ident),* $(,)?], exempt: [$($exempt:ident),* $(,)?] $(,)?) => {
        /// One resolution outcome's name.
        #[deny(unreachable_patterns)]
        fn outcome_name(resolution: &ColumnResolution) -> &'static str {
            match resolution {
                $(ColumnResolution::$covered => stringify!($covered),)*
                $(ColumnResolution::$exempt => stringify!($exempt),)*
            }
        }

        /// Every outcome that must have a fixture column behind it.
        const EVERY_OUTCOME: &[ColumnResolution] = &[$(ColumnResolution::$covered),*];

        /// The outcomes no fixture can produce, which the test below holds to.
        const EXEMPT: &[ColumnResolution] = &[$(ColumnResolution::$exempt),*];
    };
}

resolution_outcomes! {
    fixture: [
        Mapped,
        UnknownType,
        NotDeclared,
        OpaqueElementType,
        NestedArrayElement,
        VaryingArrayShape,
        OpaqueBaseType,
        EmptyEnum,
        UnrepresentableValues,
    ],
    exempt: [MetadataNotScanned],
}

/// **`roadmap.md`'s fixture rule, made mechanical.** "A shape observed to work
/// is not covered until a fixture holds it" is a rule with nothing enforcing
/// it, so: resolve every column of every `COPY` block of every generated
/// fixture, and require each `ColumnResolution` variant to be produced by at
/// least one of them.
///
/// The census is the block's own, so an outcome only the census can produce
/// (`VaryingArrayShape`) is reachable here — this walk sees the same evidence
/// `pgdt info` does on a fully scanned file. So is the count: each table is
/// also resolved as a query in the untyped mode resolves it
/// ([`table_schema`]), the one reader of the outcome only that mode produces
/// (`UnrepresentableValues`).
///
/// **The check is partial and says so.** A shape that resolves to an outcome
/// already covered and merely *works* still passes without a fixture; that
/// half stays a judgement call, and naming the limit beats a check that
/// implies coverage it does not have.
///
/// **An outcome no fixture *can* produce is listed under `EXEMPT`, and that is
/// the only legitimate exemption.** It applies to an outcome that is a
/// property of how much of the file was read rather than of a declared type.
/// `ColumnResolution::MetadataNotScanned` is the one instance: no mapping scan
/// leaves a banked block whose database's DDL it never read (the variant's
/// own docs), so no fixture reaches it, and `crates/pgdt/tests/partial_reporting.rs`
/// pins it against a hand-built truncated cache instead.
/// `resolution_outcomes!` forces the exemption to be written down, and a
/// fixture column producing an exempt outcome fails the test, the exemption's
/// premise then being false.
#[tokio::test]
async fn every_resolution_outcome_is_produced_by_a_real_fixture_column() {
    use std::collections::BTreeMap;

    let mut witnesses: BTreeMap<&'static str, String> = BTreeMap::new();
    for path in all_fixtures() {
        let source = Arc::new(LocalFileSource::open(&path).unwrap());
        let dump = mapped(source, &sweep_request(&path)).await;
        let index = dump.index();
        for (database, block) in index.blocks_with_database() {
            if block.header.columns.is_empty() {
                continue;
            }
            let qualified = block.header.qualified_name();
            let resolved = resolve_columns(
                &qualified,
                &block.header.columns,
                index.metadata.as_deref(),
                database,
                SchemaMode::Typed,
                block.record.array_shapes().unwrap_or_default(),
            );
            let untyped = QueryOptions {
                unrepresentable: UnrepresentableMode::Text,
                ..QueryOptions::default()
            };
            let table =
                dump.table(&TableName::of(database, &block.header).into()).unwrap().unwrap();
            // A TimescaleDB chunk whose rows are compressed refuses, and so
            // does every table reading one (`KD159`), and a table with
            // descendants whose catalog does not read — a plain run's,
            // naming `column<N>` (`docs/design/decisions.md`, "D137").
            let queried = match table.schema(&untyped) {
                Err(
                    pgdt_core::Error::CompressedChunks { .. }
                    | pgdt_core::Error::TimescaleCatalogUnreadable { .. },
                ) => continue,
                queried => queried.unwrap(),
            };
            for column in resolved.columns().iter().chain(queried.columns()) {
                witnesses.entry(outcome_name(column.resolution())).or_insert_with(|| {
                    format!("{}: {qualified}.{}", path.display(), column.name())
                });
            }
        }
    }

    let missing: Vec<&str> = EVERY_OUTCOME
        .iter()
        .map(outcome_name)
        .filter(|name| !witnesses.contains_key(name))
        .collect();
    assert!(
        missing.is_empty(),
        "no fixture column produces {missing:?} — add one to scripts/fixture_schema_*.sql and \
         regenerate, rather than exempting the outcome (docs/design/roadmap.md, \"Expand the \
         generated fixtures freely\").\nCovered: {witnesses:#?}"
    );
    let reached: Vec<(&str, &String)> = EXEMPT
        .iter()
        .map(outcome_name)
        .filter_map(|name| witnesses.get(name).map(|witness| (name, witness)))
        .collect();
    assert!(
        reached.is_empty(),
        "an exempt outcome has a fixture column, so is not exempt: {reached:?}"
    );
}
