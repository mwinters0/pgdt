use super::{Backward, DTable, Sums, decode, repeat};
use crate::walk::Fault;

/// A backward bitstream is read from just below its closing bit, each field
/// the bits below the last, and the stream's start is its floor.
#[test]
fn a_backward_bitstream_reads_down_from_its_closing_bit() {
    // The closing bit, then fields 0b1, 0b101, 0b01 and 0b10: 1_1_101_01_10.
    let mut bits = Backward::new(&[0b1101_0110, 0b0000_0001][..]).unwrap();
    assert_eq!(bits.at, 8);
    assert_eq!(bits.read(1).unwrap(), 1);
    assert_eq!(bits.read(3).unwrap(), 0b101);
    assert_eq!(bits.read(2).unwrap(), 0b01);
    assert_eq!(bits.read(0).unwrap(), 0);
    assert_eq!(bits.read(2).unwrap(), 0b10);
    assert!(bits.read(1).is_err());
    assert!(Backward::new(&[1, 0]).is_err());
    assert!(Backward::new(&[]).is_err());
}

/// The repeat offsets move as RFC 8878's §3.1.1.5 has them: a new offset
/// shifts them, a repeat code names one after literals and the next after
/// none, and the last code after none is the first less one.
#[test]
fn the_repeat_offsets_move_as_the_format_says() {
    let start = [10, 20, 30];
    let moved = |value, no_literals| {
        let mut reps = start;
        repeat(&mut reps, value, no_literals).map(|()| reps)
    };
    assert_eq!(moved(4, false), Ok([1, 10, 20]));
    assert_eq!(moved(1, false), Ok([10, 20, 30]));
    assert_eq!(moved(2, false), Ok([20, 10, 30]));
    assert_eq!(moved(3, false), Ok([30, 10, 20]));
    assert_eq!(moved(1, true), Ok([20, 10, 30]));
    assert_eq!(moved(2, true), Ok([30, 10, 20]));
    assert_eq!(moved(3, true), Ok([9, 10, 20]));
    let mut one = [1, 4, 8];
    assert_eq!(repeat(&mut one, 3, true), Err(Fault::Malformed("a repeat offset of zero")));
}

/// Under RLE tables a sequence's fields are its extra bits alone: one
/// offset of code 2 with no extra bits set, three-byte matches, ten literals.
#[test]
fn sequences_under_rle_tables_read_only_their_extra_bits() {
    let (mut ll, mut of, mut ml) = (DTable::default(), DTable::default(), DTable::default());
    ll.rle(10);
    of.rle(2);
    ml.rle(0);
    let mut reps = [1, 4, 8];
    let sums = decode(&[0b0000_0100], 1, [&ll, &of, &ml], &mut reps).unwrap();
    assert_eq!(sums, Sums { literals: 10, matches: 3 });
    assert_eq!(reps, [1, 1, 4]);
    // Bits left unread are refused.
    assert!(decode(&[0b0000_1000], 1, [&ll, &of, &ml], &mut [1, 4, 8]).is_err());
}

/// A distribution's table is spread as libzstd spreads it: every state used,
/// each symbol holding as many as its probability, a "less than one" symbol
/// one state at the table's end read with every bit.
#[test]
fn a_table_holds_each_symbol_by_its_probability() {
    let mut table = DTable::default();
    table.build(
        &[
            4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1,
            1, 1, 1, -1, -1, -1, -1,
        ],
        6,
    );
    assert_eq!(table.cells.len(), 64);
    assert_eq!(table.cells.iter().filter(|c| c.symbol == 0).count(), 4);
    assert_eq!(table.cells.iter().filter(|c| c.symbol == 25).count(), 3);
    assert_eq!(
        (table.cells[63].symbol, table.cells[63].bits, table.cells[63].baseline),
        (32, 6, 0)
    );
    assert_eq!(table.cells[60].symbol, 35);
}
