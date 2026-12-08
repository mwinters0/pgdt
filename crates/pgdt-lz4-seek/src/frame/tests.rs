use super::{DECODER_BYTES_MAX, Descriptor, FRAME_MAGIC, LEGACY_BOUND, Magic};
use crate::error::Error;

/// A header over `flg` and `bd`, its optional fields and a checksum that
/// matches.
fn header(flg: u8, bd: u8, content_size: Option<u64>, dictionary: Option<u32>) -> Vec<u8> {
    let mut bytes = FRAME_MAGIC.to_le_bytes().to_vec();
    bytes.extend([flg, bd]);
    if let Some(size) = content_size {
        bytes.extend(size.to_le_bytes());
    }
    if let Some(id) = dictionary {
        bytes.extend(id.to_le_bytes());
    }
    bytes.push((twox_hash::XxHash32::oneshot(0, &bytes[4..]) >> 8) as u8);
    bytes
}

/// Every flag a header can state is read, and every block size it names.
#[test]
fn a_header_states_its_blocks_checks_and_size() {
    let plain = Descriptor::read(&header(0b0100_0000, 0x40, None, None), 0).unwrap();
    assert_eq!(
        plain,
        Descriptor {
            legacy: false,
            linked: true,
            block_checksums: false,
            content_checksum: false,
            block_max: 64 << 10,
            content_size: None,
        }
    );
    let all = Descriptor::read(&header(0b0111_1100, 0x70, Some(12345), None), 0).unwrap();
    assert_eq!(
        all,
        Descriptor {
            legacy: false,
            linked: false,
            block_checksums: true,
            content_checksum: true,
            block_max: 4 << 20,
            content_size: Some(12345),
        }
    );
    for (bd, max) in [(0x40, 64 << 10), (0x50, 256 << 10), (0x60, 1 << 20), (0x70, 4 << 20)] {
        assert_eq!(Descriptor::read(&header(0x40, bd, None, None), 0).unwrap().block_max, max);
    }
    assert_eq!(Descriptor::header_len(0b0100_1001), 19);
}

/// What a header cannot be, each refused naming the frame's offset.
#[test]
fn a_header_the_format_does_not_allow_is_refused() {
    let refused = |bytes: &[u8]| Descriptor::read(bytes, 7).unwrap_err();
    let reason = |bytes: &[u8]| match refused(bytes) {
        Error::Header { offset: 7, reason } => reason,
        other => panic!("{other:?}"),
    };
    assert_eq!(reason(&header(0b1000_0000, 0x40, None, None)), "a version other than 01");
    assert_eq!(reason(&header(0b0100_0010, 0x40, None, None)), "a reserved bit is set");
    assert_eq!(reason(&header(0b0100_0000, 0x41, None, None)), "a reserved bit is set");
    assert_eq!(
        reason(&header(0b0100_0000, 0x30, None, None)),
        "a block size the format does not name"
    );
    let mut bad_checksum = header(0x40, 0x40, None, None);
    *bad_checksum.last_mut().unwrap() ^= 1;
    assert_eq!(reason(&bad_checksum), "the header checksum does not match");
    assert_eq!(
        refused(&header(0b0100_0001, 0x40, None, Some(0xDEAD_BEEF))),
        Error::Dictionary { offset: 7, id: 0xDEAD_BEEF }
    );
    assert_eq!(refused(&[0x04, 0x22, 0x4D, 0x19, 0x40, 0x40, 0]), Error::NotLz4 { offset: 7 });
    let whole = header(0b0100_1000, 0x40, Some(1), None);
    assert_eq!(refused(&whole[..10]), Error::Truncated { offset: 17 });
}

/// The magics the format names, and nothing else.
#[test]
fn a_magic_names_its_kind_of_frame() {
    assert_eq!(Magic::of(FRAME_MAGIC.to_le_bytes()), Some(Magic::Frame));
    assert_eq!(Magic::of([0x02, 0x21, 0x4C, 0x18]), Some(Magic::Legacy));
    assert_eq!(Magic::of([0x50, 0x2A, 0x4D, 0x18]), Some(Magic::Skippable));
    assert_eq!(Magic::of([0x5F, 0x2A, 0x4D, 0x18]), Some(Magic::Skippable));
    assert_eq!(Magic::of([0x60, 0x2A, 0x4D, 0x18]), None);
    assert_eq!(Magic::of(*b"COPY"), None);
}

/// Every magic exceeds the largest legacy block, which is what ends a legacy
/// frame at the next one; and a legacy frame's decode is the most any holds.
#[test]
fn a_magic_is_no_legacy_block_length() {
    let least_magic = [FRAME_MAGIC, super::LEGACY_MAGIC, *super::SKIPPABLE_MAGIC.start()]
        .into_iter()
        .min()
        .unwrap();
    assert!(least_magic > LEGACY_BOUND);
    assert_eq!(Descriptor::LEGACY.decoder_bytes(), DECODER_BYTES_MAX);
    let largest = Descriptor { legacy: false, block_max: 4 << 20, ..Descriptor::LEGACY };
    assert!(largest.decoder_bytes() < DECODER_BYTES_MAX);
}
