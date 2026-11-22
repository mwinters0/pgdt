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

#[test]
fn a_built_in_is_classed_by_its_casts_from_int4_int8_and_numeric() {
    for (declared, class) in [
        ("smallint", BareNumber::Integer),
        ("integer", BareNumber::Integer),
        ("INTEGER", BareNumber::Integer),
        ("int8", BareNumber::Integer),
        ("numeric(10,2)", BareNumber::Numeric),
        ("decimal", BareNumber::Numeric),
        ("real", BareNumber::Float),
        ("float(24)", BareNumber::Float),
        ("double precision", BareNumber::Float),
        ("oid", BareNumber::Oid),
        ("text", BareNumber::Text),
        ("character varying(5)", BareNumber::Text),
        ("character(3)", BareNumber::Text),
        ("bpchar", BareNumber::Text),
        ("name", BareNumber::Text),
        ("\"char\"", BareNumber::Refused),
        ("bit(3)", BareNumber::Refused),
        ("boolean", BareNumber::Refused),
        ("date", BareNumber::Refused),
        ("json", BareNumber::Refused),
        ("timestamp(3) with time zone", BareNumber::Refused),
        ("interval year to month", BareNumber::Refused),
        ("int4range", BareNumber::Refused),
        ("money", BareNumber::Unread),
        ("regclass", BareNumber::Oid),
        ("regcollation", BareNumber::Oid),
        ("regconfig", BareNumber::Oid),
        ("regdictionary", BareNumber::Oid),
        ("regnamespace", BareNumber::Oid),
        ("regoper", BareNumber::Oid),
        ("regoperator", BareNumber::Oid),
        ("regproc", BareNumber::Oid),
        ("regprocedure", BareNumber::Oid),
        ("regrole", BareNumber::Oid),
        ("REGTYPE", BareNumber::Oid),
        // v19's, which no supported major gives a built-in.
        ("regdatabase", BareNumber::Unread),
        ("integer[]", BareNumber::Refused),
        ("text ARRAY", BareNumber::Refused),
        ("citext", BareNumber::Unread),
    ] {
        assert_eq!(bare_number(declared, &[]), class, "{declared}");
    }
}

#[test]
fn a_user_type_is_classed_by_its_kind_and_a_domain_by_its_base() {
    let types = [
        domain("public.positive", "integer"),
        domain("public.label", "public.short"),
        domain("public.short", "character varying(8)"),
        domain("public.tags", "text[]"),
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
        domain("public.loop_a", "public.loop_b"),
        domain("public.loop_b", "public.loop_a"),
    ];
    for (declared, class) in [
        ("public.positive", BareNumber::Integer),
        ("public.label", BareNumber::Text),
        ("public.tags", BareNumber::Refused),
        ("public.mood", BareNumber::Refused),
        ("public.pair", BareNumber::Refused),
        ("public.span", BareNumber::Refused),
        ("public.spans", BareNumber::Refused),
        ("public.opaque", BareNumber::Unread),
        ("public.later", BareNumber::Unread),
        ("public.unknown", BareNumber::Unread),
        ("public.loop_a", BareNumber::Unread),
    ] {
        assert_eq!(bare_number(declared, &types), class, "{declared}");
    }
}
