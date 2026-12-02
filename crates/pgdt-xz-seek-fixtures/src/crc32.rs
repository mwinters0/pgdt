//! CRC-32/ISO-HDLC, bitwise.
//!
//! The generator repairs the two CRC32s a stream header and footer carry when
//! it patches a stream's check id. That is twelve bytes of input per fixture
//! build, so a table is not worth the code, and keeping `pgdt-xz-seek-fixtures`
//! dependency-free is worth something: the corpus bytes are then a function of
//! this crate's source and the system `xz`, and of nothing in the lock file.

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::crc32;

    #[test]
    fn known_vectors() {
        assert_eq!(crc32(b""), 0x0000_0000);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b"The quick brown fox jumps over the lazy dog"), 0x414F_A339);
    }
}
