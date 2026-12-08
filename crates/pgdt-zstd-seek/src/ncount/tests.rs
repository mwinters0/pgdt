use super::{Described, describe, measure};
use crate::entropy::{LITERAL_LENGTHS, MATCH_LENGTHS, OFFSETS};

/// Every predefined distribution, written, measures as the table it is.
#[test]
fn a_predefined_distribution_measures_as_written() {
    for kind in [LITERAL_LENGTHS, OFFSETS, MATCH_LENGTHS] {
        let bytes = describe(kind.predefined, kind.predefined_log);
        let read = measure(&bytes, kind.max_symbol, kind.max_log);
        assert_eq!(
            read,
            Some(Described {
                len: bytes.len(),
                accuracy_log: kind.predefined_log,
                max_symbol: kind.predefined.len() - 1,
            }),
        );
    }
}

/// Runs of zeros past one repeat flag and past eight, a "less than one" and
/// a symbol after the last zero run all read back, and the bytes after a
/// description are not its.
#[test]
fn zero_runs_and_less_than_one_measure_as_written() {
    let mut norm = vec![0i16; 40];
    norm[0] = 10;
    norm[5] = -1;
    norm[33] = 20;
    norm[39] = 1;
    let bytes = describe(&norm, 5);
    let mut followed = bytes.clone();
    followed.extend_from_slice(&[0xFF; 8]);
    let read = measure(&followed, 52, 9).unwrap();
    assert_eq!(read, Described { len: bytes.len(), accuracy_log: 5, max_symbol: 39 });
}

/// A description stating a larger accuracy log, or a larger symbol, than its
/// table admits is not one.
#[test]
fn a_description_past_its_table_is_refused() {
    let bytes = describe(MATCH_LENGTHS.predefined, MATCH_LENGTHS.predefined_log);
    assert_eq!(measure(&bytes, 31, 9), None);
    assert_eq!(measure(&bytes, 52, 5), None);
    assert_eq!(measure(&bytes[..bytes.len() - 1], 52, 9), None);
}
