use super::*;

/// **A parcel is found by its number, an empty one never where a read
/// begins**: two pallets, the first of three parcels the second of them
/// empty, the second of one, which a read across them covers in order.
#[test]
fn parcels_are_numbered_across_pallets_an_empty_one_never_first() {
    let parcels = Parcels::of([(0..300, vec![0, 100, 100]), (300..400, vec![300])].into_iter());
    assert_eq!((parcels.count(), parcels.largest()), (4, 200));
    assert_eq!(parcels.plaintext(1), Some(100..100));
    assert_eq!(parcels.plaintext(2), Some(100..300));
    assert_eq!(parcels.plaintext(4), None);
    assert_eq!(parcels.within(100..101), 2..3, "the empty parcel is passed over");
    assert_eq!(parcels.within(50..350), 0..4);
    assert_eq!(parcels.within(400..401), 4..4, "past the end");
    assert_eq!([0, 1, 2, 3].map(|n| parcels.place(n)), [(0, 0), (0, 1), (0, 2), (1, 0)]);
    assert_eq!([0, 1, 2].map(|p| parcels.in_pallet(p)), [3, 1, 0]);
}
