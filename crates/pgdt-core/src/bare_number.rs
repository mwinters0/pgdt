//! What a column makes of a bare number an `INSERT` holds, and the storage
//! format's bounds every such constant is held to: the codec names a declared
//! type's class and the `INSERT` reader assigns by it, so it sits below both.

/// **How a column takes a bare number**: the constant `scan.l` and
/// `make_const` make of it — an `int4`, an `int8` or a `numeric` — put
/// through the column's assignment cast, as a restore puts it
/// (`docs/design/roadmap-P8-inserts.md`, "Which statements are read").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BareNumber {
    /// `smallint`, `integer`, `bigint`: an integer as its value, a `numeric`
    /// constant rounded half away from zero, as the cast rounds it; past its
    /// type's range the column's input refuses it.
    Integer,
    /// `numeric`: as spelled, which its input reads to the constant's value.
    Numeric,
    /// `real`, `double precision`: as spelled but for a zero's sign, which no
    /// constant carries.
    Float,
    /// `oid` and the object identifier types, `regclass` and its siblings,
    /// whose casts are `oid`'s and whose input reads a digit string as that
    /// OID: an integer from `-2^31` through `2^32 - 1`, a negative one
    /// wrapped as an `int4`'s binary coercion wraps it; no cast reaches one
    /// from a `numeric` constant.
    Oid,
    /// `text`, `character varying`, `character`, `name`: the constant's
    /// output, the automatic I/O cast to a string type.
    Text,
    /// A type no assignment cast reaches from `int4`, `int8` or `numeric`:
    /// the server refuses the statement, which is a refused field.
    Refused,
    /// A type whose value from the constant is the restoring server's to
    /// give, or that this build cannot say: our shortfall.
    Unread,
}

/// `NUMERIC_DSCALE_MAX`: the most digits `numeric_in` stores after the point,
/// a trailing zero counting (I63).
pub const NUMERIC_DSCALE_MAX: usize = 16383;

/// The most digits `numeric_in` stores before the point, a leading zero not
/// counting: `NUMERIC_WEIGHT_MAX`, `i16::MAX`, base-10000 digits past the
/// first (I63).
pub const NUMERIC_INTEGER_DIGITS_MAX: usize = 4 * (i16::MAX as usize + 1);
