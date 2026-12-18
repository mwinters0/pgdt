use super::*;
use crate::test_support::{forward, gzip, gzip_members, payload, spacing};

fn pass_index() -> Index {
    let a = payload(500_000, 83);
    forward(&gzip_members(&[&a, &a[..1000]], 6), 40_000, 1 << 20, 1 << 20).unwrap().index
}

#[test]
fn an_index_rebuilt_from_its_parts_is_the_same_index() {
    let index = pass_index();
    let rebuilt = Index::from_parts(
        Framing::Gzip,
        index.spacing(),
        index.checkpoints().to_vec(),
        index.parcel_starts().to_vec(),
        index.member_count(),
        index.end(),
    )
    .unwrap();
    assert_eq!(rebuilt, index);
    let clone = index.clone();
    assert!(Arc::ptr_eq(&clone.inner, &index.inner), "a clone shares, never copies");
}

#[test]
fn parts_no_pass_builds_are_refused() {
    let index = pass_index();
    let (s, members, end) = (index.spacing(), index.member_count(), index.end());
    let good = index.checkpoints().to_vec();
    let counted = |checkpoints: Vec<Checkpoint>, members: u64, end: Option<End>| {
        matches!(
            Index::from_parts(Framing::Gzip, s, checkpoints, vec![], members, end),
            Err(Error::InvalidIndex { .. })
        )
    };
    let refused =
        |checkpoints: Vec<Checkpoint>, end: Option<End>| counted(checkpoints, members, end);
    assert!(refused(Vec::new(), None));
    let mut late = good.clone();
    late[0].bit = 8;
    assert!(refused(late, end));
    let mut backward = good.clone();
    backward.swap(2, 3);
    assert!(refused(backward, end));
    let mut window = good.clone();
    let i = window.iter().position(|c| matches!(c.start, Start::Block { .. })).unwrap();
    window[i].start = Start::Block { window: 7 };
    assert!(refused(window, end));
    let mut unchecked = good.clone();
    unchecked[i].check = None;
    assert!(refused(unchecked, end));
    let early = End { plaintext: good.last().unwrap().plaintext - 1, ..end.unwrap() };
    assert!(refused(good.clone(), Some(early)));
    assert!(counted(good.clone(), 1, end));
    assert!(counted(good.clone(), 1, None));
    let mut inside = good;
    let m = inside.iter().rposition(|c| c.start == Start::Member).unwrap();
    inside[m].bit += 3;
    assert!(refused(inside, end));
}

/// **An index states one framing's checks**: a zlib stream's pallets each carry
/// an Adler-32 and are one member's, a gzip file's none.
#[test]
fn an_adler_32_is_a_zlib_stream_s_alone() {
    let end = Some(End { plaintext: 2000, compressed: 1000 });
    let block = Checkpoint::block(1000, 4000, 1000);
    let index = |framing, adler, members, second: Checkpoint| {
        let check = Some(Check { crc: 1, adler });
        let checkpoints =
            vec![Checkpoint { check, ..Checkpoint::member(0, 0) }, Checkpoint { check, ..second }];
        Index::from_parts(framing, spacing(1000), checkpoints, vec![], members, end)
    };
    assert!(index(Framing::Gzip, None, 1, block).is_ok());
    assert!(index(Framing::Zlib, Some(1), 1, block).is_ok());
    let member = Checkpoint::member(1000, 500);
    assert!(index(Framing::Gzip, None, 2, member).is_ok());
    for refused in [
        index(Framing::Gzip, Some(1), 1, block),
        index(Framing::Zlib, None, 1, block),
        index(Framing::Zlib, Some(1), 2, block),
        index(Framing::Zlib, Some(1), 2, member),
    ] {
        assert!(matches!(refused, Err(Error::InvalidIndex { .. })), "{refused:?}");
    }
}

#[test]
fn pallets_are_found_by_plaintext() {
    let index = pass_index();
    let total = match index.size() {
        Size::Exact(n) => n,
        Size::Open { .. } => panic!("a finished pass"),
    };
    for pallet in 0..index.pallet_count() {
        let range = index.pallet(pallet).unwrap().plaintext_range();
        if range.is_empty() {
            continue;
        }
        assert_eq!(index.pallet_at(range.start), Some(pallet));
        assert_eq!(index.pallet_at(range.end - 1), Some(pallet));
    }
    assert_eq!(index.pallet_at(total), None);
    assert_eq!(index.pallet(index.pallet_count()), None);
}

#[test]
fn an_unfinished_index_is_open_and_its_last_pallet_undecodable() {
    let index = pass_index();
    let checkpoints = index.checkpoints()[..4].to_vec();
    let mut open = checkpoints.clone();
    open[3].check = None;
    let partial = Index::from_parts(Framing::Gzip, spacing(40_000), open, vec![], 1, None).unwrap();
    assert_eq!(partial.size(), Size::Open { at_least: checkpoints[3].plaintext });
    assert_eq!(partial.pallet_count(), 3);
    assert!(partial.pallet(3).is_none());
    assert_eq!(partial.pallet(2), index.pallet(2));
}

#[test]
fn a_pallet_s_compressed_range_reaches_the_byte_holding_its_last_bit() {
    let file = gzip(&payload(300_000, 89), 6);
    let index = forward(&file, 20_000, 1 << 20, 1 << 20).unwrap().index;
    for pallet in 0..index.pallet_count() {
        let task = index.pallet(pallet).unwrap();
        let range = task.compressed_range();
        assert_eq!(range.start, task.checkpoint().bit / 8);
        match index.checkpoints().get(pallet + 1) {
            Some(next) => assert_eq!(range.end, next.bit.div_ceil(8)),
            None => assert_eq!(range.end, file.len() as u64),
        }
    }
}

/// A parcel start lies strictly inside a decodable pallet that records checks, in
/// file order, with its parcel's checks; a pallet's task holds its own parcel
/// starts alone.
#[test]
fn an_index_s_parcel_starts_lie_inside_its_pallets() {
    let end = Some(End { plaintext: 5000, compressed: 1000 });
    let check = Some(Check { crc: 1, adler: None });
    let first = Checkpoint { check, ..Checkpoint::member(0, 0) };
    let second = Checkpoint { check, ..Checkpoint::block(2000, 4000, 2000) };
    let start = |plaintext, bit| ParcelStart { plaintext, bit, check };
    let at = |checkpoints: Vec<Checkpoint>, parcel_starts: Vec<ParcelStart>, end| {
        Index::from_parts(Framing::Gzip, spacing(1000), checkpoints, parcel_starts, 1, end)
    };
    let refused = |reason| Err(Error::InvalidIndex { reason });
    let index = at(vec![first, second], vec![start(1000, 2000), start(3000, 6000)], end).unwrap();
    let parcel_starts = |pallet| {
        index.pallet(pallet).unwrap().parcel_starts().iter().map(|s| s.bit).collect::<Vec<_>>()
    };
    assert_eq!((parcel_starts(0), parcel_starts(1)), (vec![2000], vec![6000]));
    let two = vec![first, second];
    assert_eq!(
        at(two.clone(), vec![start(3000, 6000), start(1000, 2000)], end),
        refused("parcel starts are not in file order")
    );
    assert_eq!(
        at(two.clone(), vec![start(2000, 4000)], end),
        refused("a parcel start at or before its pallet's checkpoint")
    );
    assert_eq!(
        at(two.clone(), vec![start(2500, 3000)], end),
        refused("a parcel start past its pallet's end")
    );
    assert_eq!(
        at(two.clone(), vec![start(3000, 8000)], end),
        refused("a parcel start past its pallet's end")
    );
    assert_eq!(
        at(two.clone(), vec![start(3000, 6000)], None),
        refused("a parcel start past its pallet's end")
    );
    let unchecked = ParcelStart { check: None, ..start(1000, 2000) };
    assert_eq!(at(two, vec![unchecked], end), refused("a parcel start carries no checks"));
    let whole = vec![Checkpoint::member(0, 0)];
    assert_eq!(
        at(whole, vec![start(1000, 2000)], end),
        refused("a parcel start in a pallet of whole members")
    );
}
