use pgdt_model::TypeKind;

use super::*;

fn ty(name: &str, kind: TypeKind) -> TypeDef {
    TypeDef { name: name.to_string(), kind }
}

fn domain(name: &str, base: &str) -> TypeDef {
    ty(
        name,
        TypeKind::Domain { base_type: base.into(), collation: None, not_null: false, check: false },
    )
}

/// **A built-in takes a bit string by its casts from `bit`**: `bit` and
/// `varbit` by theirs and a string type by the I/O cast, every other one
/// refusing it, `"char"` among them (`KD192`) and every number type, none
/// cast from `bit` by assignment: `int4` and `int8` explicitly, the rest not
/// at all (I103).
#[test]
fn a_built_in_is_classed_by_its_casts_from_bit() {
    for (declared, class) in [
        ("bit(3)", BitString::Digits),
        ("\"bit\"", BitString::Digits),
        ("bit varying(5)", BitString::Digits),
        ("varbit", BitString::Digits),
        ("text", BitString::Digits),
        ("character varying(5)", BitString::Digits),
        ("character(3)", BitString::Digits),
        ("bpchar", BitString::Digits),
        ("name", BitString::Digits),
        ("\"char\"", BitString::Refused),
        ("bytea", BitString::Refused),
        ("integer", BitString::Refused),
        ("bigint", BitString::Refused),
        ("smallint", BitString::Refused),
        ("numeric(10,2)", BitString::Refused),
        ("double precision", BitString::Refused),
        ("money", BitString::Refused),
        ("oid", BitString::Refused),
        ("regclass", BitString::Refused),
        ("boolean", BitString::Refused),
        ("json", BitString::Refused),
        ("uuid", BitString::Refused),
        ("int4range", BitString::Refused),
        ("bit(3)[]", BitString::Refused),
        ("text ARRAY", BitString::Refused),
        ("citext", BitString::Unread),
        ("regdatabase", BitString::Unread),
    ] {
        assert_eq!(bit_string(declared, &[]), class, "{declared}");
    }
}

/// **A user type is classed by its kind, and a domain by its base**, as a
/// bare number's class is.
#[test]
fn a_user_type_is_classed_by_its_kind_and_a_domain_by_its_base() {
    let types = [
        domain("public.flags", "bit varying(8)"),
        domain("public.label", "character varying(8)"),
        domain("public.blob", "bytea"),
        ty("public.mood", TypeKind::Enum { labels: vec!["sad".into()], exact: true }),
        ty("public.pair", TypeKind::Composite { fields: Some(Vec::new()) }),
        ty(
            "public.span",
            TypeKind::Range {
                subtype: Some("integer".into()),
                multirange_type_name: Some("public.spans".into()),
                canonical: None,
                collation: None,
            },
        ),
        ty("public.opaque", TypeKind::Base { delimiter: None }),
        ty("public.later", TypeKind::Shell),
    ];
    for (declared, class) in [
        ("public.flags", BitString::Digits),
        ("public.label", BitString::Digits),
        ("public.blob", BitString::Refused),
        ("public.mood", BitString::Refused),
        ("public.pair", BitString::Refused),
        ("public.span", BitString::Refused),
        ("public.spans", BitString::Refused),
        ("public.opaque", BitString::Unread),
        ("public.later", BitString::Unread),
        ("public.unknown", BitString::Unread),
    ] {
        assert_eq!(bit_string(declared, &types), class, "{declared}");
    }
}

/// **`information_schema`'s domains take a bit string as their bases do**
/// (I103, I104): the string ones its digits, `cardinal_number` and
/// `time_stamp` refusing it.
#[test]
fn an_information_schema_domain_is_classed_by_its_base() {
    for (declared, class) in [
        ("information_schema.cardinal_number", BitString::Refused),
        ("information_schema.character_data", BitString::Digits),
        ("information_schema.sql_identifier", BitString::Digits),
        ("information_schema.yes_or_no", BitString::Digits),
        ("information_schema.time_stamp", BitString::Refused),
        ("an_extension.flags", BitString::Unread),
    ] {
        assert_eq!(bit_string(declared, &[]), class, "{declared}");
    }
}
