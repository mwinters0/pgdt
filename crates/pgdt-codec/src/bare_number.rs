//! Which [`BareNumber`] class a declared type is: what its column makes of a
//! bare number an `INSERT` assigns it, read off `pg_cast`'s assignment and
//! implicit casts from `int4`, `int8` and `numeric`, which no supported major
//! differs in, and the automatic I/O cast to a string type
//! (`docs/design/roadmap-P8-inserts.md`, "Which statements are read").

use pgdt_core::internal::BareNumber;
use pgdt_model::{TypeDef, TypeKind};

use crate::declared::{
    Visits, array_element, builtin_name, companion_range, find_type, split_typmod,
};

/// The class of a column declared `declared` in a database whose
/// `CREATE TYPE`/`CREATE DOMAIN` list is `types`: a domain's is its base
/// type's, an assignment coercing to the base before the domain's checks.
pub fn bare_number(declared: &str, types: &[TypeDef]) -> BareNumber {
    walk(declared, types, Visits::over(types))
}

fn walk(declared: &str, types: &[TypeDef], visits: Visits) -> BareNumber {
    let declared = declared.trim();
    // No cast reaches an array, of any element.
    if array_element(declared).is_some() {
        return BareNumber::Refused;
    }
    let (base, _) = split_typmod(declared);
    if base.contains('.') {
        let Some(visits) = visits.spend() else { return BareNumber::Unread };
        return match find_type(base, types).map(|t| &t.kind) {
            Some(TypeKind::Domain { base_type, .. }) => walk(base_type, types, visits),
            Some(TypeKind::Enum { .. } | TypeKind::Composite { .. } | TypeKind::Range { .. }) => {
                BareNumber::Refused
            }
            // A base type's casts are its `CREATE CAST`s, which the preamble
            // does not read.
            Some(TypeKind::Base { .. } | TypeKind::Shell) => BareNumber::Unread,
            None if companion_range(base, types).is_some() => BareNumber::Refused,
            // An extension's type, or one this dump never declares.
            None => BareNumber::Unread,
        };
    }
    match &*builtin_name(declared).0 {
        "smallint" | "integer" | "bigint" => BareNumber::Integer,
        "numeric" => BareNumber::Numeric,
        "real" | "double precision" => BareNumber::Float,
        // An object identifier type is cast as `oid` is, and its input reads
        // a digit string as that OID, so the value is every server's.
        "oid" | "regclass" | "regcollation" | "regconfig" | "regdictionary" | "regnamespace"
        | "regoper" | "regoperator" | "regproc" | "regprocedure" | "regrole" | "regtype" => {
            BareNumber::Oid
        }
        "text" | "character varying" | "character" | "name" => BareNumber::Text,
        // Cast from `int4`, `int8` and `numeric` by assignment, but scaled by
        // the restoring server's `frac_digits`, which no dump states.
        "money" => BareNumber::Unread,
        // `"char"` and `bit` by an explicit cast alone, the rest by none.
        // deficiency: KD192 — on 13 and 14 `"char"` is a string-category
        // type, so the automatic I/O cast reaches it from `int8` and
        // `numeric`, which `pg_cast` gives no row: a restore stores the
        // constant's first byte, where this class refuses the field. `pg_dump`
        // quotes every `"char"` value. **(c) unowned**; promoted by a
        // hand-written run reaching a user.
        // deficiency: KD185 — a dump's own `CREATE CAST … AS ASSIGNMENT`
        // (or `AS IMPLICIT`) from `int4`, `int8` or `numeric` to one of these,
        // or to an enum, a composite or a range above, reaches it on the
        // restoring server, which then takes the bare number its function
        // makes of the constant; the preamble reads no `CREATE CAST`, so
        // such a field is refused, failing a parse over SQL a restore reads.
        // `pg_dump` writes no bare number into such a column. **(c)
        // unowned**: reading `CREATE CAST` would name the cast, whose
        // function this build cannot run, so the class would become
        // `Unread`.
        name if REFUSING.contains(&name) => BareNumber::Refused,
        // A name no supported major gives a built-in, or a built-in neither
        // list names.
        _ => BareNumber::Unread,
    }
}

/// Every other built-in type a column is declared, as [`builtin_name`]
/// spells it: no assignment or implicit cast reaches one from `int4`, `int8`
/// or `numeric` (`pg_cast.dat`, 13 through 18).
const REFUSING: [&str; 52] = [
    "aclitem",
    "bit",
    "bit varying",
    "boolean",
    "box",
    "bytea",
    "char",
    "cid",
    "cidr",
    "circle",
    "date",
    "datemultirange",
    "daterange",
    "inet",
    "int2vector",
    "int4multirange",
    "int4range",
    "int8multirange",
    "int8range",
    "interval",
    "json",
    "jsonb",
    "jsonpath",
    "line",
    "lseg",
    "macaddr",
    "macaddr8",
    "nummultirange",
    "numrange",
    "oidvector",
    "path",
    "pg_lsn",
    "pg_snapshot",
    "point",
    "polygon",
    "refcursor",
    "tid",
    "time with time zone",
    "time without time zone",
    "timestamp with time zone",
    "timestamp without time zone",
    "tsmultirange",
    "tsquery",
    "tsrange",
    "tstzmultirange",
    "tstzrange",
    "tsvector",
    "txid_snapshot",
    "uuid",
    "xid",
    "xid8",
    "xml",
];

#[cfg(test)]
mod tests;
