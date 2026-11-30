//! What a column makes of a bit-string constant an `INSERT` holds: the codec
//! names a declared type's class and the `INSERT` reader assigns by it, so it
//! sits below both, beside [`crate::internal::BareNumber`].

/// **How a column takes a bit-string constant**: the `bit` `make_const`
/// makes of an `X''` or a `B''` string through `bit_in`, put through the
/// column's assignment cast from `bit`, as a restore puts it (I103;
/// `docs/design/roadmap-P8-inserts.md`, "Which statements are read").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitString {
    /// `bit` and `bit varying`, by their casts, and `text`, `character
    /// varying`, `character` and `name`, by the automatic I/O cast to a
    /// string type: `bit_out`'s digits, its column's input holding them to
    /// its typmod.
    Digits,
    /// A type no assignment cast reaches from `bit`: the server refuses the
    /// statement, which is a refused field.
    Refused,
    /// A type whose casts are the dump's own, which this build cannot say:
    /// our shortfall.
    Unread,
}
