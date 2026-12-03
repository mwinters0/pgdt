//! **A byte amount as a user writes it and reads it**: the one parser every
//! byte amount typed to `pgdt` reads through — `pgdt --memory` and
//! `--chunk-size`, `SET pgdump.memory` and `pgdump.chunk_size`, and `pgdt
//! sql`'s `--memory-limit` and `--disk-limit` — and the binary units a refusal
//! states one in. `SET datafusion.runtime.memory_limit` alone keeps
//! DataFusion's own grammar: taking over that `SET` would own upstream's
//! runtime settings for a letter's case.
//!
//! **Every unit is binary, whatever it is spelled**: `m`, `mb` and `mib` are
//! each 2^20 bytes, as upstream `datafusion-cli`'s `--memory-limit` read `m`
//! and `mb` — every string it took reads here at the same value — and a
//! refusal prints `MiB` for the same number, so what one states is what the
//! other reads back. **A fraction is taken under a unit of a KiB or more**,
//! `1.5g`, because a refusal's guidance is printed to two significant figures
//! and has to be typed back as printed — up to 15 EiB, past which it prints as
//! `16 EiB`, more than a `u64` counts, a guidance no dump's line or rows can
//! reach; its bytes are rounded down, which a guidance rounded up still covers.

use std::fmt::Write as _;

/// The units, smallest first, each 1024 times the one before it.
const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

/// Each spelling a suffix may take, case aside, and its power of 1024.
const SUFFIXES: [(&str, u32); 19] = [
    ("b", 0),
    ("k", 1),
    ("kb", 1),
    ("kib", 1),
    ("m", 2),
    ("mb", 2),
    ("mib", 2),
    ("g", 3),
    ("gb", 3),
    ("gib", 3),
    ("t", 4),
    ("tb", 4),
    ("tib", 4),
    ("p", 5),
    ("pb", 5),
    ("pib", 5),
    ("e", 6),
    ("eb", 6),
    ("eib", 6),
];

/// **`text` as a byte count**: a whole number, or a number with a fraction
/// under a unit of a KiB or more, then an optional binary unit — `536870912`, `512m`, `1.5G`,
/// `2 GiB` — `label` naming what is being stated where it is refused. Zero is
/// returned as zero, each caller saying what it means.
pub fn parse_bytes(text: &str, label: &str) -> Result<u64, String> {
    let refused = || {
        format!(
            "{label} is a number of bytes, with an optional binary unit such as `k`, `m` or `g` \
             — `512m`, `1.5g` — not `{text}`"
        )
    };
    let trimmed = text.trim();
    let digits_end =
        trimmed.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(trimmed.len());
    let (number, suffix) = trimmed.split_at(digits_end);
    let suffix = suffix.trim_start().to_ascii_lowercase();
    let power = match suffix.as_str() {
        "" => 0,
        suffix => SUFFIXES.iter().find(|(s, _)| *s == suffix).ok_or_else(refused)?.1,
    };
    let (whole, fraction) = match number.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (number, ""),
    };
    if whole.is_empty() || fraction.contains('.') || (number.contains('.') && fraction.is_empty()) {
        return Err(refused());
    }
    if !fraction.is_empty() && power == 0 {
        return Err(format!("{label} is a whole number of bytes, not `{text}`"));
    }
    let too_large = || format!("{label} of `{text}` is more bytes than this platform counts");
    let unit = 1u128 << (10 * power);
    let whole: u128 = whole.parse().map_err(|_| too_large())?;
    // A fraction's bytes, rounded down, read off its first twenty digits:
    // those cut are worth under a byte even of an EiB, so from a GiB up an
    // amount at or just past a whole byte can read one byte under it, never
    // over, and only past twenty typed decimals.
    let fraction = &fraction[..fraction.len().min(20)];
    let scale = 10u128.pow(fraction.len() as u32);
    let part = match fraction {
        "" => 0,
        digits => digits.parse::<u128>().map_err(|_| refused())? * unit / scale,
    };
    let bytes = whole.checked_mul(unit).and_then(|bytes| bytes.checked_add(part));
    bytes.and_then(|bytes| u64::try_from(bytes).ok()).ok_or_else(too_large)
}

/// **`bytes` in the largest binary unit keeping it at least 1, to three
/// significant figures, rounded to nearest** — an amount a refusal explains
/// itself by. Under a KiB, the bytes exactly.
pub(crate) fn nearest(bytes: u64) -> String {
    figures(bytes, 3, Rounding::Nearest)
}

/// **`bytes` in the largest binary unit keeping it at least 1, to two
/// significant figures, rounded up**, so an amount said to be the least that
/// suffices never reads as less than it is. Under a KiB, the bytes exactly.
pub(crate) fn at_least(bytes: u64) -> String {
    figures(bytes, 2, Rounding::Up)
}

#[derive(Clone, Copy)]
enum Rounding {
    Nearest,
    Up,
}

/// `bytes` to `significant` figures in its largest unit, rounded as `rounding` says.
fn figures(bytes: u64, significant: u32, rounding: Rounding) -> String {
    let power = (0..UNITS.len()).rev().find(|&p| bytes >> (10 * p) > 0).unwrap_or(0);
    if power == 0 {
        return format!("{bytes} B");
    }
    let unit = 1u128 << (10 * power);
    let bytes = u128::from(bytes);
    let integer_digits = (bytes / unit).to_string().len() as u32;
    // The step the figures round to, as a power of ten of the unit: a
    // negative one is a count of decimals.
    let decimals = significant.saturating_sub(integer_digits);
    let step_up = integer_digits.saturating_sub(significant);
    let (numerator, denominator) = (bytes * 10u128.pow(decimals), unit * 10u128.pow(step_up));
    let steps = match rounding {
        Rounding::Nearest => (2 * numerator + denominator) / (2 * denominator),
        Rounding::Up => numerator.div_ceil(denominator),
    };
    let value = steps * 10u128.pow(step_up);
    let mut text = match decimals {
        0 => value.to_string(),
        d => {
            let scale = 10u128.pow(d);
            let fraction = format!("{:0width$}", value % scale, width = d as usize);
            let fraction = fraction.trim_end_matches('0');
            match fraction {
                "" => (value / scale).to_string(),
                fraction => format!("{}.{fraction}", value / scale),
            }
        }
    };
    let _ = write!(text, " {}", UNITS[power]);
    text
}

#[cfg(test)]
mod tests;
