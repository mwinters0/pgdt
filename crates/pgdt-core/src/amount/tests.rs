use super::*;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// **Every unit is binary whatever it is spelled, a fraction is taken under
/// one of a KiB or more and rounded down, and anything else is refused naming what was
/// stated**: a bare number is bytes, and zero is handed back for its caller
/// to read.
#[test]
fn an_amount_parses_in_binary_units() {
    for (text, bytes) in [
        ("536870912", 512 * MIB),
        ("0", 0),
        ("512m", 512 * MIB),
        ("512MB", 512 * MIB),
        ("512 MiB", 512 * MIB),
        (" 2g ", 2 * GIB),
        ("2GiB", 2 * GIB),
        ("1.5g", GIB + GIB / 2),
        ("1.3G", 1_395_864_371),
        ("64k", 64 << 10),
        ("1t", 1 << 40),
        ("10b", 10),
    ] {
        assert_eq!(parse_bytes(text, "--memory"), Ok(bytes), "{text}");
    }
    for text in ["", "g", "-1", "1.5", "1.5b", "1.g", ".5g", "1.2.3g", "4x", "1e9", "0x10"] {
        let refused = parse_bytes(text, "--memory").unwrap_err();
        assert!(refused.starts_with("--memory is a"), "{text}: {refused}");
        assert!(refused.ends_with(&format!("`{text}`")), "{text}: {refused}");
    }
    let refused = parse_bytes("16777216t", "--memory").unwrap_err();
    assert!(refused.contains("more bytes than this platform counts"), "{refused}");
}

/// **Every string upstream `datafusion-cli`'s `--memory-limit` and
/// `--disk-limit` took reads here at the value it read**, so `pgdt sql`
/// reading them through this parser breaks no input: digits, then one of its
/// suffixes in any case, each a power of 1024, bare digits being bytes.
#[test]
fn every_amount_upstreams_size_parser_took_reads_alike() {
    let upstream = [
        ("", 0),
        ("b", 0),
        ("k", 1),
        ("kb", 1),
        ("m", 2),
        ("mb", 2),
        ("g", 3),
        ("gb", 3),
        ("t", 4),
        ("tb", 4),
    ];
    for number in [0u64, 1, 10, 1023, 4096] {
        for (suffix, power) in upstream {
            for suffix in [suffix.to_string(), suffix.to_uppercase(), capitalized(suffix)] {
                let text = format!("{number}{suffix}");
                assert_eq!(
                    parse_bytes(&text, "--memory-limit"),
                    Ok(number << (10 * power)),
                    "{text}"
                );
            }
        }
    }
}

/// `suffix` with its first letter alone uppercase, `Kb` for `kb`.
fn capitalized(suffix: &str) -> String {
    let mut chars = suffix.chars();
    chars.next().map(|c| c.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
}

/// **What a refusal prints of an amount up to 15 EiB reads back as at least
/// that amount**: the least that suffices, printed rounded up, parses to no
/// less than it, under every unit; past 15 EiB it prints as `16 EiB`, which
/// no `u64` holds.
#[test]
fn an_amount_printed_at_least_parses_back_to_at_least_it() {
    for bytes in
        [1, 1023, 1024, 1025, 999 * MIB + 1, 1023 * MIB + 1, GIB + 1, 5 * GIB / 3, u64::MAX / 3]
    {
        let printed = at_least(bytes);
        let back = parse_bytes(&printed, "printed").unwrap();
        assert!(back >= bytes, "{bytes} printed as {printed} reads back as {back}");
    }
}

/// **The largest unit keeping an amount at least 1, an explanation's to
/// three figures rounded to nearest and the least that suffices to two
/// rounded up**, a whole value printed without a fraction.
#[test]
fn an_amount_prints_in_its_largest_unit() {
    for (bytes, nearest_is, at_least_is) in [
        (576, "576 B", "576 B"),
        (2 * MIB, "2 MiB", "2 MiB"),
        (512 * MIB, "512 MiB", "520 MiB"),
        (GIB + GIB / 4, "1.25 GiB", "1.3 GiB"),
        (GIB + GIB / 2, "1.5 GiB", "1.5 GiB"),
        (2 * MIB + 1, "2 MiB", "2.1 MiB"),
        (1023 * MIB + MIB / 2, "1020 MiB", "1100 MiB"),
        (10 * MIB - 1, "10 MiB", "10 MiB"),
    ] {
        assert_eq!((nearest(bytes).as_str(), at_least(bytes).as_str()), (nearest_is, at_least_is));
    }
}
