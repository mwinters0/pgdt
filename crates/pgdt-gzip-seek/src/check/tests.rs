use super::*;
use crate::test_support::payload;

/// RFC 1950's Adler-32, as its section 9 defines it: two sums modulo 65521.
fn adler32_by_definition(bytes: &[u8]) -> u32 {
    let (a, b) = bytes.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65_521;
        (a, (b + a) % 65_521)
    });
    b << 16 | a
}

/// **Two runs' checks make the whole's, wherever it is cut**, an empty run
/// on either side included, and the Adler-32 is the RFC's.
#[test]
fn a_run_s_checks_are_its_parts_combined() {
    let bytes = payload(200_000, 107);
    let of = |framing, bytes: &[u8]| {
        let mut check = Check::empty(framing);
        check.update(bytes);
        check
    };
    let mut crc = flate2::Crc::new();
    crc.update(&bytes);
    let whole = of(Framing::Zlib, &bytes);
    assert_eq!(whole, Check { crc: crc.sum(), adler: Some(adler32_by_definition(&bytes)) });
    assert_eq!(of(Framing::Gzip, &bytes), Check::gzip(crc.sum()));
    for cut in [0, 1, 5551, 65_521, 131_042, bytes.len() - 1, bytes.len()] {
        for framing in [Framing::Gzip, Framing::Zlib] {
            let (first, second) = (of(framing, &bytes[..cut]), of(framing, &bytes[cut..]));
            let combined = first.then(second, (bytes.len() - cut) as u64);
            assert_eq!(combined, of(framing, &bytes), "{framing:?} cut at {cut}");
        }
    }
}
