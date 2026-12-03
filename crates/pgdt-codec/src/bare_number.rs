//! Which [`BareNumber`] class a declared type is: what its column makes of a
//! bare number an `INSERT` assigns it, read off `pg_cast`'s assignment and
//! implicit casts from `int4`, `int8` and `numeric`, which no supported major
//! differs in, and the automatic I/O cast to a string type
//! (`docs/design/decisions.md`, "D205"). What a
//! declared type is to any assignment ([`assignee`]) is shared with a
//! bit-string constant's class ([`crate::bit_string`]).

use std::borrow::Cow;

use pgdt_core::internal::BareNumber;
use pgdt_model::{TypeDef, TypeKind};

use crate::declared::{
    Visits, array_element, builtin_name, companion_range, find_type, split_typmod,
};

/// **What a column declared so is to an assignment from a constant**,
/// through domains to their base, an assignment coercing to the base before
/// the domain's checks.
pub(crate) enum Assignee {
    /// A name with no `.`, so no qualification, named as [`builtin_name`]
    /// spells it: a built-in, or a name no built-in has, which the class
    /// reads `Unread`. A qualified one, `pg_catalog`'s included, is a
    /// definition's or `Unread`.
    Builtin(Cow<'static, str>),
    /// An array, an enum, a composite or a range, which no cast from a
    /// constant's type reaches.
    Refused,
    /// A base type or a shell, whose casts are its `CREATE CAST`s, which the
    /// preamble does not read; an extension's type found by its schema, or
    /// one this dump never declares.
    Unread,
}

/// What a column declared `declared` is to an assignment, in a database
/// whose `CREATE TYPE`/`CREATE DOMAIN` list is `types`.
pub(crate) fn assignee(declared: &str, types: &[TypeDef]) -> Assignee {
    walk(declared, types, Visits::over(types))
}

fn walk(declared: &str, types: &[TypeDef], visits: Visits) -> Assignee {
    let declared = declared.trim();
    if array_element(declared).is_some() {
        return Assignee::Refused;
    }
    let (base, _) = split_typmod(declared);
    if base.contains('.') {
        let Some(visits) = visits.spend() else { return Assignee::Unread };
        return match find_type(base, types).map(|t| &t.kind) {
            Some(TypeKind::Domain { base_type, .. }) => walk(base_type, types, visits),
            Some(TypeKind::Enum { .. } | TypeKind::Composite { .. } | TypeKind::Range { .. }) => {
                Assignee::Refused
            }
            Some(TypeKind::Base { .. } | TypeKind::Shell) => Assignee::Unread,
            None if companion_range(base, types).is_some() => Assignee::Refused,
            // deficiency: KD206 — an extension's domain lands here, the dump
            // declaring none of its members, yet `pg_dump` writes its base
            // type's bare number or `B''` string into its column, the
            // server's row description naming a domain by its base type
            // (`printtup.c`, `getBaseTypeAndTypmod`), so the table's read
            // is refused over `pg_dump`'s own output. **(c) unowned**: the
            // definition is the extension version's, which no dump states;
            // promoted by an extension whose domain a user's column holds.
            // `information_schema`'s five are found (I104).
            None => Assignee::Unread,
        };
    }
    Assignee::Builtin(builtin_name(declared).0)
}

/// The class of a column declared `declared` in a database whose
/// `CREATE TYPE`/`CREATE DOMAIN` list is `types`: a domain's is its base
/// type's.
pub fn bare_number(declared: &str, types: &[TypeDef]) -> BareNumber {
    let name = match assignee(declared, types) {
        Assignee::Builtin(name) => name,
        Assignee::Refused => return BareNumber::Refused,
        Assignee::Unread => return BareNumber::Unread,
    };
    match &*name {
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
        // `"char"`, `bit`, `boolean` and, from 18, `bytea` by an explicit
        // cast alone, the rest by none.
        // deficiency: KD192 — on 13 and 14 `"char"` is a string-category
        // type, so the automatic I/O cast reaches it from `int8`, `numeric`
        // and `bit`, which `pg_cast` gives no row: a restore stores the
        // constant's first byte, or a bit string's first digit, where this
        // class and `bit_string`'s refuse the field. `pg_dump` quotes every
        // `"char"` value. **(c) unowned**; promoted by a hand-written run
        // reaching a user.
        // deficiency: KD185 — a dump's own `CREATE CAST … AS ASSIGNMENT`
        // (or `AS IMPLICIT`) from `int4`, `int8`, `numeric` or `bit` to one of
        // these, or to an enum, a composite or a range above, reaches it on
        // the restoring server, which then takes the value its function
        // makes of the constant; the preamble reads no `CREATE CAST`, so
        // such a field is refused by this class or `bit_string`'s, failing a
        // parse over SQL a restore reads. `pg_dump` writes no bare number
        // or bit string into such a column. **(c) unowned**: reading
        // `CREATE CAST` would name the cast, whose function this build
        // cannot run, so the class would become `Unread`.
        name if REFUSING.contains(&name) => BareNumber::Refused,
        // A name no supported major gives a built-in, or a built-in neither
        // list names.
        _ => BareNumber::Unread,
    }
}

/// The other built-in types a column is declared, as [`builtin_name`]
/// spells them: no assignment or implicit cast reaches one from `int4`,
/// `int8` or `numeric` (`pg_cast.dat`, 13 through 18). The internal ones a
/// column can still be declared — `pg_node_tree`, `gtsvector`, a catalog's
/// row type and the like — are not listed, and read `Unread`.
pub(crate) const REFUSING: [&str; 52] = [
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
