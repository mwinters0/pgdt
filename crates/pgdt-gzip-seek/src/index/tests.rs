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
    let starts = index.parcel_starts().to_vec();
    let checked = |checkpoints, starts, members: u64, end: Option<End>| {
        matches!(
            Index::from_parts(Framing::Gzip, s, checkpoints, starts, members, end),
            Err(Error::InvalidIndex { .. })
        )
    };
    let counted = |checkpoints: Vec<Checkpoint>, members: u64, end: Option<End>| {
        checked(checkpoints, starts.clone(), members, end)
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
    let mut unchecked = starts.clone();
    let at = unchecked.iter().position(|s| s.bit == good[i].bit).unwrap();
    unchecked[at].check = None;
    assert!(checked(good.clone(), unchecked, members, end));
    assert!(checked(good.clone(), starts[1..].to_vec(), members, end));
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
        let checkpoints = vec![Checkpoint::member(0, 0), second];
        let starts = checkpoints
            .iter()
            .map(|c| ParcelStart { plaintext: c.plaintext, bit: c.bit, check })
            .collect();
        Index::from_parts(framing, spacing(1000), checkpoints, starts, members, end)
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
    let closed: Vec<_> =
        index.parcel_starts().iter().copied().filter(|s| s.bit < checkpoints[3].bit).collect();
    let partial =
        Index::from_parts(Framing::Gzip, spacing(40_000), checkpoints.clone(), closed, 1, None)
            .unwrap();
    assert_eq!(partial.size(), Size::Open { at_least: checkpoints[3].plaintext });
    assert_eq!(partial.pallet_count(), 3);
    assert!(partial.pallet(3).is_none());
    let (part, whole) = (partial.pallet(2).unwrap(), index.pallet(2).unwrap());
    assert_eq!(part.checkpoint(), whole.checkpoint());
    assert_eq!(part.parcel_starts(), whole.parcel_starts());
    assert_eq!(part.compressed_range(), whole.compressed_range());
    assert_eq!(part.plaintext_range(), whole.plaintext_range());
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

/// A parcel start opens each decodable pallet at its checkpoint, and the rest
/// lie inside one that records checks, in file order, each with its parcel's
/// checks; a pallet's task holds its own parcel starts alone, its first at its
/// checkpoint.
#[test]
fn an_index_s_parcel_starts_lie_inside_its_pallets() {
    let end = Some(End { plaintext: 5000, compressed: 1000 });
    let check = Some(Check { crc: 1, adler: None });
    let (first, second) = (Checkpoint::member(0, 0), Checkpoint::block(2000, 4000, 2000));
    let start = |plaintext, bit| ParcelStart { plaintext, bit, check };
    let at = |checkpoints: Vec<Checkpoint>, parcel_starts: Vec<ParcelStart>, end| {
        Index::from_parts(Framing::Gzip, spacing(1000), checkpoints, parcel_starts, 1, end)
    };
    let refused = |reason| Err(Error::InvalidIndex { reason });
    let two = vec![first, second];
    let with = |inside: Vec<ParcelStart>, end: Option<End>| {
        let mut starts = vec![start(0, 0)];
        if end.is_some() {
            starts.push(start(2000, 4000));
        }
        starts.extend(inside);
        starts.sort_by_key(|s| s.bit);
        at(two.clone(), starts, end)
    };
    let index = with(vec![start(1000, 2000), start(3000, 6000)], end).unwrap();
    let parcel_starts = |pallet| {
        index.pallet(pallet).unwrap().parcel_starts().iter().map(|s| s.bit).collect::<Vec<_>>()
    };
    assert_eq!((parcel_starts(0), parcel_starts(1)), (vec![0, 2000], vec![4000, 6000]));
    assert_eq!(
        at(two.clone(), vec![start(0, 0), start(1000, 2000), start(900, 3000)], end),
        refused("parcel starts are not in file order")
    );
    assert_eq!(
        with(vec![start(1500, 4000)], None),
        refused("a parcel start at a checkpoint's bit elsewhere in plaintext")
    );
    assert_eq!(
        at(two.clone(), vec![start(0, 0), start(1500, 5000)], end),
        refused("a parcel start before its pallet's checkpoint")
    );
    assert_eq!(with(vec![start(2500, 3000)], end), refused("a parcel start past its pallet's end"));
    assert_eq!(with(vec![start(3000, 8000)], end), refused("a parcel start past its pallet's end"));
    assert_eq!(
        with(vec![start(3000, 6000)], None),
        refused("a parcel start past its pallet's end")
    );
    assert_eq!(
        at(two.clone(), vec![start(0, 0)], end),
        refused("a decodable pallet with no parcel start at its checkpoint")
    );
    let unchecked = ParcelStart { check: None, ..start(1000, 2000) };
    assert_eq!(with(vec![unchecked], end), refused("a parcel start carries no checks"));
    let whole = vec![Checkpoint::member(0, 0)];
    let bare = ParcelStart { check: None, ..start(0, 0) };
    assert!(at(whole.clone(), vec![bare], end).is_ok(), "whole members, checked by trailers");
    assert_eq!(
        at(whole, vec![bare, start(1000, 2000)], end),
        refused("a parcel start inside a pallet of whole members")
    );
    let unchecked_block = ParcelStart { check: None, ..start(2000, 4000) };
    assert_eq!(
        at(two, vec![start(0, 0), unchecked_block], end),
        refused("a pallet that is not whole members carries no CRC-32")
    );
}
