//! Which [`BitString`] class a declared type is: what its column makes of an
//! `X''` or a `B''` string an `INSERT` assigns it, read off `pg_cast`'s
//! assignment and implicit casts from `bit`, which no supported major differs
//! in, and the automatic I/O cast to a string type (I103;
//! `docs/design/decisions.md`, "D206").

use pgdt_core::internal::BitString;
use pgdt_model::TypeDef;

use crate::bare_number::{Assignee, REFUSING, assignee};

/// The class of a column declared `declared` in a database whose
/// `CREATE TYPE`/`CREATE DOMAIN` list is `types`: a domain's is its base
/// type's. `"char"` refuses one as it refuses a bare number (`KD192`), and a
/// dump's own cast from `bit` goes unread as one from a number does
/// (`KD185`), both filed at [`crate::internal::bare_number`].
pub fn bit_string(declared: &str, types: &[TypeDef]) -> BitString {
    let name = match assignee(declared, types) {
        Assignee::Builtin(name) => name,
        Assignee::Refused => return BitString::Refused,
        Assignee::Unread => return BitString::Unread,
    };
    match &*name {
        // `bit` to `varbit` implicitly, and each to itself by its length
        // coercion.
        "bit" | "bit varying" => BitString::Digits,
        "text" | "character varying" | "character" | "name" => BitString::Digits,
        // `bit` to `int4` and `int8` by an explicit cast alone; no cast
        // reaches the rest.
        "smallint" | "integer" | "bigint" | "numeric" | "real" | "double precision" | "money"
        | "oid" | "regclass" | "regcollation" | "regconfig" | "regdictionary" | "regnamespace"
        | "regoper" | "regoperator" | "regproc" | "regprocedure" | "regrole" | "regtype" => {
            BitString::Refused
        }
        name if REFUSING.contains(&name) => BitString::Refused,
        // A name no supported major gives a built-in, or a built-in no list
        // names.
        _ => BitString::Unread,
    }
}

#[cfg(test)]
mod tests;
