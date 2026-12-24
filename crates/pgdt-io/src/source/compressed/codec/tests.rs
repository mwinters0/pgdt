use super::*;

/// **A parcel is found by its number, an empty one never where a read
/// begins**: two pallets, the first of three parcels the second of them
/// empty, the second of one, which a read across them covers in order; each
/// parcel's compressed extent runs from its mark's `opens` to the next mark's
/// `closes`, or its pallet's end.
#[test]
fn parcels_are_numbered_across_pallets_an_empty_one_never_first() {
    let mark = |plaintext, opens, closes| ParcelMark { plaintext, opens, closes };
    let first = vec![ParcelMark::at(0, 10), mark(100, 38, 41), mark(100, 40, 42)];
    let parcels = Parcels::of(
        [(0..300, 90, first), (300..400, 120, vec![ParcelMark::at(300, 90)])].into_iter(),
    );
    assert_eq!((parcels.count(), parcels.slot()), (4, Some(200)));
    assert_eq!(parcels.plaintext(1), Some(100..100));
    assert_eq!(parcels.plaintext(2), Some(100..300));
    assert_eq!(parcels.plaintext(4), None);
    assert_eq!(parcels.within(100..101), 2..3, "the empty parcel is passed over");
    assert_eq!(parcels.within(50..350), 0..4);
    assert_eq!(parcels.within(400..401), 4..4, "past the end");
    assert_eq!(parcels.starts_inside(&(0..400)), [100, 100, 300], "the file's own start is none");
    assert_eq!(parcels.starts_inside(&(100..300)), [0u64; 0], "nor is either end of the range");
    assert_eq!(parcels.starts_inside(&(400..500)), [0u64; 0], "nor the file's end");
    assert_eq!([0, 1, 2, 3].map(|n| parcels.place(n)), [(0, 0), (0, 1), (0, 2), (1, 0)]);
    assert_eq!([0, 1, 2].map(|p| parcels.in_pallet(p)), [3, 1, 0]);
    assert_eq!([0, 1, 2].map(|p| parcels.of_pallet(p)), [0..3, 3..4, 0..0]);
    let extents = [0, 1, 2, 3, 4].map(|n| parcels.compressed(n));
    assert_eq!(extents, [Some(10..41), Some(38..42), Some(40..90), Some(90..120), None]);
    assert_eq!(parcels.widest_compressed(), 50);
}
