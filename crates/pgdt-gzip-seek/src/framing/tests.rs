use super::*;

/// **The headers zlib's `deflateInit` writes are read**, at each level and
/// each window it takes, **and every other pair of bytes is refused**: the
/// pairs read are RFC 1950's, counted.
#[test]
fn a_header_is_read_where_the_rfc_has_it_one() {
    for header in [[0x78, 0x01], [0x78, 0x5e], [0x78, 0x9c], [0x78, 0xda], [0x18, 0x95]] {
        assert_eq!(zlib_header(header), Ok(()), "{header:02x?}");
    }
    let read = (0..=u16::MAX).filter(|pair| zlib_header(pair.to_be_bytes()).is_ok()).count();
    // Eight windows, four levels, and the one or two check values of the 32
    // that make each a multiple of 31.
    let by_the_rfc = (0..8u32)
        .flat_map(|window| (0..4u32).map(move |level| (window << 12 | 8 << 8 | level << 6) % 31))
        .map(|rest| (0..32).filter(|check| (rest + check) % 31 == 0).count())
        .sum::<usize>();
    assert_eq!(read, by_the_rfc);
}

#[test]
fn a_header_no_stream_has_is_refused_by_what_is_wrong() {
    let reason = |header| match zlib_header(header) {
        Err(Error::ZlibHeader { reason }) => reason,
        other => panic!("{header:02x?}: {other:?}"),
    };
    for header in [[0x1f, 0x8b], [0x79, 0x9c], [0x88, 0x1c], [0x78, 0x9d], [0, 0]] {
        assert_eq!(reason(header), "not a zlib stream", "{header:02x?}");
    }
    assert_eq!(reason([0x78, 0xbb]), "a zlib stream needing a preset dictionary");
}
