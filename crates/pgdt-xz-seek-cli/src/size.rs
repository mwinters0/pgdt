//! The size-suffix grammar this tool's numeric arguments share: a strict
//! superset of `xz`'s own `str_to_uint64` (`src/xz/util.c`), which every
//! size-valued option in `xz` — `--block-size`, `--memlimit`, `--threads`, all
//! of them — is parsed through.
//!
//! See `docs/design/xz-invariants.md`, XZ20, for the upstream grammar and
//! its proof, and `docs/design/decisions.md`, "D259", for why this tool
//! widens it: `xz`'s grammar stops at `g`/`G`, so an offset in the last third
//! of the koji dump cannot be written with any suffix `xz` accepts at all.

/// What a size string parsed to.
///
/// The literal `max` is not a magnitude by itself — it means different things
/// to different arguments, or nothing at all — so it is its own variant rather
/// than a sentinel `u64`. `START`, `STOP` and the plain size arguments each
/// decide what to do with it; see `crate::cli`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Magnitude {
    /// A concrete byte count.
    Value(u64),
    /// The literal `max`.
    Max,
}

/// Parse one size-valued argument.
///
/// Grammar, matching `str_to_uint64` exactly except for the two added
/// suffixes: optional leading spaces or tabs, then either the literal `max`
/// or one or more decimal digits followed by an optional suffix. The suffix's
/// first letter is one of `k`/`K` (2^10), `m`/`M` (2^20), `g`/`G` (2^30),
/// `t`/`T` (2^40), or `p`/`P` (2^50) — case-insensitive in that letter only —
/// and may be followed by exactly `i`, `iB`, or `B`, case-sensitively: `1KiB`,
/// `1KB` and `1Ki` all mean 1024, `1kb` and `1KIB` are both refused. `t`/`T`
/// and `p`/`P` are this tool's own extension; `xz`'s own grammar stops at
/// `g`/`G`.
///
/// The error strings are this tool's own wording, not `xz`'s — nothing here
/// promises to reproduce `xz`'s messages, only its accept/reject boundary.
pub fn parse_magnitude(input: &str) -> Result<Magnitude, String> {
    // xz: XZ20 — `str_to_uint64`'s grammar is base-2 and stops at `g`/`G`, so
    // this one is a strict superset of it.
    let trimmed = input.trim_start_matches([' ', '\t']);
    if trimmed == "max" {
        return Ok(Magnitude::Max);
    }

    let bytes = trimmed.as_bytes();
    let mut digits_end = 0;
    while digits_end < bytes.len() && bytes[digits_end].is_ascii_digit() {
        digits_end += 1;
    }
    if digits_end == 0 {
        return Err(format!("{input}: value is not a non-negative decimal integer"));
    }

    let mut value: u128 = 0;
    for &b in &bytes[..digits_end] {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u128::from(b - b'0')))
            .ok_or_else(|| format!("{input}: value out of range"))?;
    }

    let rest = &trimmed[digits_end..];
    if !rest.is_empty() {
        let mut chars = rest.chars();
        // `rest` is non-empty, so the first character always exists.
        let suffix = chars.next().expect("rest is non-empty");
        let multiplier: u128 = match suffix.to_ascii_lowercase() {
            'k' => 1 << 10,
            'm' => 1 << 20,
            'g' => 1 << 30,
            't' => 1 << 40,
            'p' => 1 << 50,
            _ => return Err(format!("{input}: invalid multiplier suffix")),
        };
        let tail = chars.as_str();
        if !(tail.is_empty() || tail == "i" || tail == "iB" || tail == "B") {
            return Err(format!("{input}: invalid multiplier suffix"));
        }
        value =
            value.checked_mul(multiplier).ok_or_else(|| format!("{input}: value out of range"))?;
    }

    u64::try_from(value).map(Magnitude::Value).map_err(|_| format!("{input}: value out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_digits() {
        assert_eq!(parse_magnitude("0"), Ok(Magnitude::Value(0)));
        assert_eq!(parse_magnitude("5"), Ok(Magnitude::Value(5)));
    }

    #[test]
    fn base_2_suffixes() {
        assert_eq!(parse_magnitude("1k"), Ok(Magnitude::Value(1 << 10)));
        assert_eq!(parse_magnitude("1Ki"), Ok(Magnitude::Value(1 << 10)));
        assert_eq!(parse_magnitude("1KiB"), Ok(Magnitude::Value(1 << 10)));
        assert_eq!(parse_magnitude("1KB"), Ok(Magnitude::Value(1 << 10)));
        assert_eq!(parse_magnitude("1M"), Ok(Magnitude::Value(1 << 20)));
        assert_eq!(parse_magnitude("1G"), Ok(Magnitude::Value(1 << 30)));
        // `1kB` is 1024, not 1000 — base-2 throughout, deliberately.
        assert_eq!(parse_magnitude("1kB"), Ok(Magnitude::Value(1024)));
    }

    #[test]
    fn the_added_suffixes() {
        assert_eq!(parse_magnitude("1T"), Ok(Magnitude::Value(1u64 << 40)));
        assert_eq!(parse_magnitude("1TiB"), Ok(Magnitude::Value(1u64 << 40)));
        assert_eq!(parse_magnitude("1P"), Ok(Magnitude::Value(1u64 << 50)));
        assert_eq!(parse_magnitude("1PiB"), Ok(Magnitude::Value(1u64 << 50)));
    }

    #[test]
    fn max_is_its_own_thing() {
        assert_eq!(parse_magnitude("max"), Ok(Magnitude::Max));
        assert!(parse_magnitude("MAX").is_err());
        assert!(parse_magnitude("max9").is_err());
    }

    #[test]
    fn tail_case_sensitivity_matches_str_to_uint64() {
        // Observed against the real `xz` binary: the tail after the suffix
        // letter must be exactly "i", "iB" or "B" — case-sensitively.
        assert!(parse_magnitude("1KIB").is_err());
        assert!(parse_magnitude("1Kib").is_err());
        assert!(parse_magnitude("1kb").is_err());
        assert_eq!(parse_magnitude("1ki"), Ok(Magnitude::Value(1024)));
    }

    #[test]
    fn rejected_forms() {
        assert!(parse_magnitude("").is_err());
        assert!(parse_magnitude("+5").is_err());
        assert!(parse_magnitude("-5").is_err());
        assert!(parse_magnitude("5.0").is_err());
        assert!(parse_magnitude("0x5").is_err());
        assert!(parse_magnitude("5 ").is_err());
    }

    #[test]
    fn leading_blanks_are_skipped() {
        assert_eq!(parse_magnitude(" 5"), Ok(Magnitude::Value(5)));
        assert_eq!(parse_magnitude("\t5"), Ok(Magnitude::Value(5)));
    }

    #[test]
    fn the_full_u64_range_is_reachable() {
        assert_eq!(parse_magnitude("18446744073709551615"), Ok(Magnitude::Value(u64::MAX)));
        assert!(parse_magnitude("18446744073709551616").is_err());
    }

    #[test]
    fn overflow_is_refused_not_a_panic() {
        // A digit run long enough to overflow even the `u128` accumulator, so
        // this is a check on the `checked_mul`/`checked_add` path rather than
        // on any realistic input.
        let absurd = "9".repeat(60);
        assert!(parse_magnitude(&absurd).is_err());
    }
}
