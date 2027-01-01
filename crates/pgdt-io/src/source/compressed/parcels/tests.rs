use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::super::charge::{StreamCharge, StreamCost};
use super::super::{CompressionIndex, codec_over, zstd_indexed_in_memory};
use super::*;
use crate::test_support::{
    bare_holdings, xz_compress, xz_test_payload, zstd_frame, zstd_test_payload,
};
use crate::{CompressedFileSource, Parallelism, ReadingRun};

/// The parcel these tests decode, in bytes.
const PARCEL: usize = 4096;

/// A cache one run of one reader reads through.
fn cache() -> ParcelCache {
    let seats = Arc::<Seats>::default();
    seats.hear(ReadingRun::new(Parallelism::default()), true, || ());
    ParcelCache::over(seats)
}

/// An index of a stream of ten pallets, one parcel each, told from every other
/// by being itself.
fn index() -> Arc<dyn Codec> {
    let file = xz_compress(&xz_test_payload(), &["--block-size=2048"]);
    let codec = Arc::clone(&CompressedFileSource::open(file.path()).unwrap().codec);
    assert!((0..10).all(|pallet| codec.parcels().in_pallet(pallet) == 1));
    codec
}

/// **One slot count covers the retained blocks and the free ones
/// together**, so a parcel pool's ceiling is its stated budget rather than
/// twice it. Driven through the two calls the decode path makes — a slot,
/// then a retention — with the most recent block held live.
#[test]
fn a_parcel_pool_holds_one_slot_count_across_both_lists() {
    let (cache, stream) = (cache(), index());
    cache.pool.widen(PARCEL);
    cache.pool.set_limits(PARCEL * 3, POOL_DEPTH);
    assert_eq!(cache.pool.slots(), 3);

    let mut live = None;
    for index in 0..12 {
        let block = decode(&cache, &stream, index);
        live = Some(block);
        let retained = cache.retention.lock().unwrap().parcels.len();
        let free = cache.pool.free_len();
        assert!(
            retained + free <= cache.pool.slots(),
            "read {index}: {retained} retained + {free} free exceeds {} slots",
            cache.pool.slots(),
        );
    }
    drop(live);
}

/// Block `parcel` of `stream` decoded through the calls the decode path makes —
/// a claim, a slot, a landing — with nothing written into it.
fn decode(cache: &ParcelCache, stream: &Arc<dyn Codec>, parcel: usize) -> Arc<DecodedParcel> {
    decode_of(cache, stream, parcel, PARCEL)
}

/// [`decode`], the stream's largest parcel `len` bytes long.
fn decode_of(
    cache: &ParcelCache,
    stream: &Arc<dyn Codec>,
    parcel: usize,
    len: usize,
) -> Arc<DecodedParcel> {
    let Claim::Decode(decoding) = cache.claim(stream, parcel) else {
        panic!("block {parcel} is neither retained nor in flight");
    };
    decoding.land(DecodedParcel { slot: cache.slot(len), len })
}

/// **A read's parcels are at hand where a claim of each would decode none**:
/// retained, dropped and still viewed, or another's to decode now, and kept so while
/// they are held, no read counted by asking.
#[test]
fn a_parcel_at_hand_is_one_no_claim_would_decode() {
    let (cache, stream) = (deep(), index());
    let asked = |parcels| cache.at_hand(&stream, parcels);
    assert!(asked(0..1).is_none(), "never decoded");
    assert!(asked(3..3).is_some(), "a read of nothing decodes none");
    drop(decode(&cache, &stream, 0));
    assert!(asked(0..1).is_some() && asked(0..2).is_none(), "retained, and one that is not");

    let Claim::Decode(decoding) = cache.claim(&stream, 1) else { panic!("a miss decodes") };
    assert!(asked(0..2).is_some(), "another's to decode now");
    drop(decoding);
    assert!(asked(1..2).is_none(), "and given up by it");

    // Dropped from the list while it is held, and gone once it is not.
    let held = asked(0..1).expect("retained");
    let others = |from: usize| (from..from + 4).for_each(|at| drop(decode(&cache, &stream, at)));
    others(2);
    assert!(!retained(&cache, &stream).contains(&0), "dropped from the list");
    assert!(matches!(cache.claim(&stream, 0), Claim::Hit(_)), "no claim decodes it");
    drop(held);
    assert!(asked(0..1).is_none());
    // No slot taken since, so no drain has unlisted it.
    let Claim::Decode(decoding) = cache.claim(&stream, 0) else { panic!("a miss decodes") };
    assert!(asked(0..1).is_some(), "another's to decode again");
    drop(decoding);
    others(6);
    assert!(asked(0..1).is_none());
}

/// **A miss on a block another reader is decoding waits for that decode
/// rather than repeating it**, and is handed the very block the decoder
/// lands; once landed, the block is a retained hit.
#[test]
fn a_second_miss_on_a_block_in_flight_joins_its_decode() {
    let (cache, stream) = (cache(), index());
    let Claim::Decode(decoding) = cache.claim(&stream, 1) else { panic!("the first miss decodes") };
    let Claim::Wait(flight) = cache.claim(&stream, 1) else { panic!("the second miss waits") };
    assert!(
        matches!(cache.claim(&stream, 2), Claim::Decode(_)),
        "a different block is not held up by this one"
    );

    let landed = decoding.land(DecodedParcel { slot: cache.slot(PARCEL), len: PARCEL });
    let joined = flight.wait().expect("the decode landed");
    assert!(Arc::ptr_eq(&landed, &joined), "one decode, handed to both readers");
    let Claim::Hit(hit) = cache.claim(&stream, 1) else { panic!("a landed block is retained") };
    assert!(Arc::ptr_eq(&landed, &hit));
}

/// **A decode that never lands hands its block to the next claim**: its
/// waiters wake to an empty flight rather than waiting on a decode nobody is
/// running, and the block is claimable to decode again. A failed decode and
/// a cancelled fetched read both drop their claim this way.
#[test]
fn a_dropped_decode_hands_its_block_to_the_next_claim() {
    let (cache, stream) = (cache(), index());
    let Claim::Decode(decoding) = cache.claim(&stream, 0) else { panic!("the first miss decodes") };
    let Claim::Wait(flight) = cache.claim(&stream, 0) else { panic!("the second miss waits") };
    drop(decoding);
    assert!(flight.wait().is_none(), "the flight comes down empty");
    assert!(
        matches!(cache.claim(&stream, 0), Claim::Decode(_)),
        "and the block is anyone's to decode"
    );
    assert!(cache.retention.lock().unwrap().parcels.is_empty());
}

/// **However many threads miss on one block together, one decodes it** and
/// every other is handed the block it landed — the shape a fused worker's
/// tail read into its successor's block takes, raced rather than staged.
#[test]
fn concurrent_misses_on_one_block_decode_it_once() {
    const READERS: usize = 8;
    let (cache, stream) = (cache(), index());
    let decodes = std::sync::atomic::AtomicUsize::new(0);
    let start = std::sync::Barrier::new(READERS);
    let blocks: Vec<_> = std::thread::scope(|scope| {
        let readers: Vec<_> = (0..READERS)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    loop {
                        match cache.claim(&stream, 3) {
                            Claim::Hit(block) => return block,
                            Claim::Wait(flight) => {
                                if let Some(block) = flight.wait() {
                                    return block;
                                }
                            }
                            Claim::Decode(decoding) => {
                                decodes.fetch_add(1, Ordering::Relaxed);
                                // Long enough that the others arrive mid-decode.
                                std::thread::sleep(std::time::Duration::from_millis(20));
                                let slot = cache.slot(PARCEL);
                                return decoding.land(DecodedParcel { slot, len: PARCEL });
                            }
                        }
                    }
                })
            })
            .collect();
        readers.into_iter().map(|reader| reader.join().unwrap()).collect()
    });
    assert_eq!(decodes.load(Ordering::Relaxed), 1);
    assert!(blocks.iter().all(|block| Arc::ptr_eq(block, &blocks[0])));
}

/// **An evicted parcel is dropped under the lock it was evicted under**: out
/// of the list and alive, it would be one a sibling's drain cannot count, and
/// that sibling takes a buffer beside it. A drain stopped at the drop, the
/// pool's own lock held here, leaves no one reading a shortened list.
#[test]
fn an_evicted_parcel_is_never_seen_gone_and_alive() {
    let (cache, stream) = (cache(), index());
    cache.pool.widen(PARCEL);
    cache.pool.set_limits(PARCEL * POOL_DEPTH, POOL_DEPTH);
    for parcel in 0..POOL_DEPTH {
        decode(&cache, &stream, parcel);
    }
    std::thread::scope(|scope| {
        let stopped = cache.pool.stopped();
        let drain = scope.spawn(|| cache.give_back());
        // The drain holds the list from here until it is let through.
        let mut held = 0;
        while held < 50 {
            match cache.retention.try_lock() {
                Ok(retention) => assert_eq!(retention.parcels.len(), POOL_DEPTH),
                Err(_) => held += 1,
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        drop(stopped);
        drain.join().unwrap();
    });
    assert_eq!(cache.retention.lock().unwrap().parcels.len(), POOL_DEPTH - 1);
}

/// [`Flight::landed`] is woken by a landing that happens while it is
/// parked, which is the fetched source's wait.
#[tokio::test]
async fn an_awaiting_miss_is_woken_by_the_landing() {
    let (cache, stream) = (Arc::new(cache()), index());
    let Claim::Decode(decoding) = cache.claim(&stream, 2) else { panic!("the first miss decodes") };
    let Claim::Wait(flight) = cache.claim(&stream, 2) else { panic!("the second miss waits") };
    let waiter = tokio::spawn(async move { flight.landed().await });
    tokio::task::yield_now().await;
    let landed = decoding.land(DecodedParcel { slot: cache.slot(PARCEL), len: PARCEL });
    let joined = waiter.await.unwrap().expect("the decode landed");
    assert!(Arc::ptr_eq(&landed, &joined));
}

/// What `budget`'s parcel pool holds now: its retained blocks, and its free
/// buffers.
fn held(budget: &DecodeBudget) -> (usize, usize) {
    let cache = &budget.parcels;
    (cache.retention.lock().unwrap().parcels.len(), cache.pool.free_len())
}

/// The one budget of `owner`, its parcel pool's slot a [`PARCEL`] as a first
/// decode leaves it, and what a reader of a stream of them is charged.
fn budget_of(owner: &crate::Holdings) -> (Arc<DecodeBudget>, StreamCharge) {
    let budget = owner.decoding();
    budget.parcels.pool.widen(PARCEL);
    (Arc::clone(&budget), StreamCharge::over(budget, StreamCost::of(Some(PARCEL), 0, 0)))
}

/// `count` blocks of `stream` from `first` decoded through `budget`'s parcel
/// cache, one after another, none still viewed.
fn decode_through(budget: &DecodeBudget, stream: &Arc<dyn Codec>, first: usize, count: usize) {
    let blocks = first..first + count;
    blocks.for_each(|parcel| drop(decode(&budget.parcels, stream, parcel)));
}

/// **A reader that parks gives back its share of the retained blocks at
/// once, and takes it again as it resumes** (`docs/design/decisions.md`,
/// "D162"): above [`POOL_DEPTH`] readers the parcel pool's depth is the
/// readers still reading, and the list is drained to one below it as the
/// reader parks rather than at the next decode. Nothing else moves: the arm
/// a read takes and the cost of a reader stand.
#[test]
fn a_parked_reader_gives_back_its_retained_blocks_and_takes_them_again() {
    let (owner, stream) = (bare_holdings(), index());
    let (budget, charge) = budget_of(&owner);
    owner.set_read_size(1024);
    owner.hear(ReadingRun::new(Parallelism::workers(8, 1 << 20)), true);
    let cache = &budget.parcels;
    assert_eq!(cache.pool.slots(), 8, "one slot a reader, the budget affording them");
    let parcel_path = charge.parcel_path().is_some();
    let parcel_decode_bytes = charge.parcel_decode_bytes(1024);
    assert!(parcel_path);

    decode_through(&budget, &stream, 0, 12);
    assert_eq!(held(&budget), (8, 0), "a full list, the last decode landed in its last slot");

    (0..3).for_each(|_| owner.park(true));
    assert_eq!(cache.pool.slots(), 5, "the five readers still reading");
    let (retained, free) = held(&budget);
    assert_eq!(retained, 4, "drained to one below the slots as the readers park");
    assert!(retained + free <= 5, "{retained} retained and {free} free past five slots");
    assert_eq!(charge.parcel_path().is_some(), parcel_path, "the arm a read takes stands");
    assert_eq!(charge.parcel_decode_bytes(1024), parcel_decode_bytes, "and what a reader costs");

    decode_through(&budget, &stream, 12, 6);
    let (retained, free) = held(&budget);
    assert!(retained + free <= 5, "decoding while parked keeps to five slots");

    (0..3).for_each(|_| owner.park(false));
    assert_eq!(cache.pool.slots(), 8, "resumed, the depth is back");
    decode_through(&budget, &stream, 18, 12);
    assert_eq!(held(&budget), (8, 0), "and the list regrows as decodes land");
}

/// **At or below [`POOL_DEPTH`] readers a park keeps the depth and still
/// drains the list to one below it**, so a block is given back at the park
/// rather than at the next decode; a resume past every park is no resume.
#[test]
fn a_parked_reader_under_the_pool_depth_gives_back_its_last_block() {
    let (owner, stream) = (bare_holdings(), index());
    let (budget, _) = budget_of(&owner);
    owner.set_read_size(1024);
    owner.hear(ReadingRun::new(Parallelism::workers(2, 1 << 20)), true);
    let cache = &budget.parcels;
    assert_eq!(cache.pool.slots(), POOL_DEPTH);

    decode_through(&budget, &stream, 0, 8);
    assert_eq!(held(&budget), (POOL_DEPTH, 0));
    owner.park(true);
    assert_eq!(cache.pool.slots(), POOL_DEPTH, "the depth is the pool's own, not a reader's");
    assert_eq!(held(&budget).0, POOL_DEPTH - 1, "the parked reader's block given back");

    owner.park(false);
    owner.park(false);
    owner.park(true);
    assert_eq!(budget.seats.parked(), 1, "an unmatched resume counts nothing");
    assert_eq!(cache.pool.slots(), POOL_DEPTH);
}

/// **A reader with nothing to read yet lowers the slots and drops no parcel**
/// (`docs/design/decisions.md`, "D162"), however far under what is retained they
/// come: each is a sibling's, where a park's drain would take one from it.
#[test]
fn a_reader_not_seated_yet_gives_back_no_block() {
    let (owner, stream) = (bare_holdings(), index());
    let (budget, _) = budget_of(&owner);
    owner.set_read_size(1024);
    owner.hear(ReadingRun::new(Parallelism::workers(8, 1 << 20)), true);
    decode_through(&budget, &stream, 0, 8);
    assert_eq!(held(&budget), (8, 0));

    owner.unseat(0, 3);
    assert_eq!((budget.parcels.pool.slots(), budget.seats.parked()), (5, 3));
    assert_eq!(held(&budget), (8, 0), "kept past the slots of the readers seated");
    owner.park(true);
    assert_eq!(held(&budget).0, POOL_DEPTH - 1, "a park drops what is over");
    owner.unseat(3, 1);
    assert_eq!((budget.parcels.pool.slots(), budget.seats.parked()), (6, 2), "beside the parked");
    owner.park(false);
    owner.unseat(1, 0);
    assert_eq!((budget.parcels.pool.slots(), budget.seats.parked()), (8, 0));
}

/// **Two runs reading one source share its pools as one run of both would,
/// and take the arm the larger of their budgets affords**
/// (`docs/design/decisions.md`, "D324"): a run afforded no parcel reads by
/// parcels beside one that is, and in pieces again once that one has ended;
/// two afforded none by themselves are afforded none together. A run ending
/// drops at once the retained parcels over what the other keeps, and the last
/// all but [`POOL_DEPTH`] slots' worth.
#[test]
fn runs_at_once_share_the_pools_and_take_the_larger_s_arm() {
    let (owner, stream) = (bare_holdings(), index());
    let (budget, charge) = budget_of(&owner);
    owner.set_read_size(1024);
    let cache = &budget.parcels;
    let cost = charge.parcel_decode_bytes(1024).unwrap();
    let wide = ReadingRun::new(Parallelism::workers(8, 1 << 20));
    let other = ReadingRun::new(Parallelism::workers(6, 1 << 20));
    let [short, shorter] = [1, 2].map(|less| ReadingRun::new(Parallelism::workers(2, cost - less)));

    owner.hear(short, true);
    owner.hear(shorter, true);
    assert!(charge.parcel_path().is_none(), "neither affords a parcel, nor both");
    owner.hear(shorter, false);
    owner.hear(wide, true);
    assert!(charge.parcel_path().is_some(), "the larger's arm");
    owner.hear(wide, false);
    assert!(charge.parcel_path().is_none(), "its own again");
    owner.hear(short, false);

    owner.hear(wide, true);
    owner.hear(other, true);
    assert_eq!(cache.pool.slots(), 14, "a slot a reader of either");
    decode_through(&budget, &stream, 0, 20);
    assert_eq!(held(&budget), (14, 0));
    owner.hear(wide, false);
    assert_eq!(cache.pool.slots(), 6);
    let (retained, free) = held(&budget);
    assert_eq!(retained, 5, "one below the other's slots");
    assert!(retained + free <= 6, "{retained} retained and {free} free past six slots");
    owner.hear(other, false);
    let (retained, free) = held(&budget);
    assert!(retained + free <= POOL_DEPTH, "{retained} retained and {free} free past the last");
}

/// **One parcel number names a parcel of each stream**: two streams' first
/// blocks are two claims, each landed under its own index and answered by it
/// alone, and one stream's sources, sharing its index, share its parcels
/// (`docs/design/decisions.md`, "D332").
#[test]
fn two_streams_parcels_of_one_number_are_two_parcels() {
    let (cache, one, other) = (cache(), index(), index());
    let first = decode(&cache, &one, 0);
    let Claim::Decode(decoding) = cache.claim(&other, 0) else { panic!("another stream's") };
    let Claim::Hit(hit) = cache.claim(&one, 0) else { panic!("retained") };
    assert!(Arc::ptr_eq(&first, &hit), "the first stream's own");
    let second = decoding.land(DecodedParcel { slot: cache.slot(PARCEL), len: PARCEL });
    let Claim::Hit(hit) = cache.claim(&Arc::clone(&other), 0) else { panic!("retained") };
    assert!(Arc::ptr_eq(&second, &hit) && !Arc::ptr_eq(&second, &first));
    assert!(matches!(cache.claim(&one, 1), Claim::Decode(_)));
}

/// **Streams cut at several widths hold one budget between them**: the pool
/// counts its slots at the widest parcel decoded into it, so what it retains
/// and keeps free is inside what it was given whichever streams it is of, the
/// narrower buffers giving way to the wider rather than holding their slots
/// (`docs/design/decisions.md`, "D332").
#[test]
fn streams_of_two_widths_are_held_inside_one_budget() {
    let (cache, narrow, wide) = (cache(), index(), index());
    let budget = 5 * 4 * PARCEL;
    cache.pool.set_limits(budget, 8);
    let within = |what: &str| {
        let retention = cache.retention.lock().unwrap();
        let retained: usize =
            retention.parcels.iter().map(|held| held.what.slot.as_ref().len()).sum();
        let free = cache.pool.free_len() * cache.pool.slot_bytes();
        assert!(retained + free <= budget, "{what}: {retained} retained, {free} free");
        retention.parcels.len()
    };
    (0..12).for_each(|parcel| drop(decode(&cache, &narrow, parcel)));
    assert_eq!(within("narrow alone"), 8, "a slot a reader");
    drop(decode_of(&cache, &wide, 0, 4 * PARCEL));
    assert_eq!(cache.pool.slots(), 5, "counted at the wider");
    within("the wider beside them");
    (1..12).for_each(|parcel| drop(decode_of(&cache, &wide, parcel, 4 * PARCEL)));
    assert_eq!(within("the wider alone"), 5);
    let evicted = cache.retention.lock().unwrap().parcels[0].what.slot.as_ref().as_ptr();
    let last = decode_of(&cache, &wide, 12, 4 * PARCEL);
    assert_eq!(last.slot.as_ref().as_ptr(), evicted, "an evicted slot is decoded into");
    (12..24).for_each(|parcel| drop(decode(&cache, &narrow, parcel)));
    within("the narrower again");
}

/// The numbers `cache` retains of `stream`, in file order.
fn retained(cache: &ParcelCache, stream: &Arc<dyn Codec>) -> Vec<usize> {
    let retention = cache.retention.lock().unwrap();
    let of_stream = retention.parcels.iter().filter(|held| held.key.stream.is(&stream.into()));
    let mut numbers: Vec<_> = of_stream.map(|held| held.key.parcel).collect();
    numbers.sort_unstable();
    numbers
}

/// A cache of [`POOL_DEPTH`] slots, which keeps one fewer as it decodes.
fn deep() -> ParcelCache {
    let cache = cache();
    cache.pool.widen(PARCEL);
    cache.pool.set_limits(PARCEL * POOL_DEPTH, POOL_DEPTH);
    cache
}

/// `parcels` of `stream` read in turn, each decoded and let go.
fn read(cache: &ParcelCache, stream: &Arc<dyn Codec>, parcels: &[usize]) {
    parcels.iter().for_each(|parcel| drop(decode(cache, stream, *parcel)));
}

/// A fold over `stream` come to `past` bytes into parcel `parcel`.
fn fold_to(cache: &ParcelCache, stream: &Arc<dyn Codec>, parcel: usize, past: u64) {
    cache.folded(stream, Some(stream.parcels().plaintext(parcel).unwrap().start + past));
}

/// Another read come for a parcel `cache` retains.
fn read_again(cache: &ParcelCache, stream: &Arc<dyn Codec>, parcel: usize) {
    assert!(matches!(cache.claim(stream, parcel), Claim::Hit(_)), "{parcel} is retained");
}

/// **Of pallets of one parcel each, what a fold is still to come to is dropped
/// last, and the furthest of it first** (`docs/design/decisions.md`, "D342"): a
/// block ending in the parcel least recently used is read on from there out of
/// the ones kept, where dropping by use alone drops each just before it is
/// read. A drain takes the parcels behind the fold and another stream's before
/// any ahead of it, by use.
#[test]
fn a_fold_s_nearest_parcels_are_dropped_last() {
    let (cache, stream, other) = (deep(), index(), index());

    // Every piece read, none folded yet: the first has the parcel it begins in.
    fold_to(&cache, &stream, 0, 1);
    read(&cache, &stream, &[0, 1, 2, 3, 4]);
    assert_eq!(retained(&cache, &stream), [1, 2, 3, 4], "the one its piece has goes first");
    read(&cache, &stream, &[5]);
    assert_eq!(retained(&cache, &stream), [1, 2, 3, 5], "the furthest made room for the last");

    fold_to(&cache, &stream, 2, 0);
    read(&cache, &stream, &[4]);
    assert_eq!(retained(&cache, &stream), [2, 3, 4, 5], "one behind it goes first");
    read(&cache, &other, &[0]);
    assert_eq!((retained(&cache, &stream), retained(&cache, &other)), (vec![2, 3, 4], vec![0]));
    cache.folded(&other, None);
    read(&cache, &stream, &[5]);
    assert_eq!(retained(&cache, &stream), [2, 3, 4, 5], "another stream's before any ahead");

    // Its own end, and the drain is by use again: 2 is the least recently used.
    cache.folded(&stream, None);
    read(&cache, &other, &[1]);
    assert_eq!(retained(&cache, &stream), [3, 4, 5]);
}

/// **Of pallets of one parcel each, one that both its readers have come for is
/// kept as the others ahead are** (`docs/design/decisions.md`, "D342"): past a
/// block's end those readers' block is over, and the next block reads each
/// again, the nearest first, which is the order they would go in as gone by.
#[test]
fn a_pallet_s_only_parcel_outlives_both_its_readers() {
    let (cache, stream) = (deep(), index());
    fold_to(&cache, &stream, 1, 1);
    read(&cache, &stream, &[2, 3, 4, 5]);
    (2..=5).for_each(|parcel| read_again(&cache, &stream, parcel));

    // The block ends inside 2, and the next one begins there.
    fold_to(&cache, &stream, 2, 1);
    read_again(&cache, &stream, 2);
    read(&cache, &stream, &[6]);
    assert_eq!(retained(&cache, &stream), [3, 4, 5, 6], "only the one it stands in is gone by");
    read_again(&cache, &stream, 3);
    read(&cache, &stream, &[7]);
    assert_eq!(retained(&cache, &stream), [3, 4, 5, 7], "the furthest first");
}

/// An index of a stream cut into pallets of four parcels, 0, 4, 8 and so on
/// each a pallet's first.
fn fours() -> Arc<dyn Codec> {
    let file = zstd_frame(&zstd_test_payload());
    let index = CompressionIndex::Zstd(zstd_indexed_in_memory(&file, 1, 512 << 10));
    let codec = codec_over(index, file.len() as u64).unwrap();
    let nth = |parcel| codec.parcels().place(parcel).1;
    assert!(codec.parcels().count() > 17, "{} parcels", codec.parcels().count());
    assert!((0..=17).all(|parcel| nth(parcel) == parcel % 4), "pallets of four");
    codec
}

/// **Of pallets of several parcels, those a piece has gone by are dropped
/// before any pallet's first**, by use, and then the firsts, the furthest first
/// (`docs/design/decisions.md`, "D342"): a first is wanted by its own piece and
/// for the last line of the piece before. With no fold, use alone says.
#[test]
fn a_fold_s_pallets_firsts_outlive_the_parcels_gone_by() {
    let (cache, stream, other) = (deep(), fours(), index());
    fold_to(&cache, &stream, 1, 1);
    read(&cache, &stream, &[1, 4, 2, 8, 5]);
    assert_eq!(retained(&cache, &stream), [2, 4, 5, 8], "the one its piece has gone by");
    read(&cache, &stream, &[12]);
    assert_eq!(retained(&cache, &stream), [4, 5, 8, 12], "by use, and not the first before it");
    read(&cache, &other, &[0]);
    assert_eq!(retained(&cache, &stream), [4, 8, 12]);
    read(&cache, &stream, &[16]);
    assert_eq!(retained(&cache, &stream), [4, 8, 12, 16], "another stream's before any first");
    read(&cache, &stream, &[13]);
    assert_eq!(retained(&cache, &stream), [4, 8, 12, 13], "the furthest first");
    fold_to(&cache, &stream, 8, 1);
    read(&cache, &stream, &[14]);
    assert_eq!(retained(&cache, &stream), [8, 12, 13, 14], "one behind it before those gone by");

    cache.folded(&stream, None);
    read(&cache, &stream, &[15]);
    assert_eq!(retained(&cache, &stream), [12, 13, 14, 15], "by use alone");
}

/// **The first of a pallet of several that both its readers have come for goes
/// with the parcels gone by, once nobody views it** (`docs/design/decisions.md`,
/// "D342"): the firsts still wanted outlive it, where kept it would cost the
/// furthest of them. While it is viewed its drop frees no slot, and it is kept
/// as they are.
#[test]
fn a_pallet_s_first_both_its_readers_have_taken_goes_with_those_gone_by() {
    let (cache, stream) = (deep(), fours());
    fold_to(&cache, &stream, 1, 1);
    read(&cache, &stream, &[4, 8, 12]);
    let Claim::Hit(view) = cache.claim(&stream, 4) else { panic!("retained") };
    read(&cache, &stream, &[5, 9]);
    assert_eq!(retained(&cache, &stream), [4, 8, 9, 12], "viewed, and one gone by goes first");
    read_again(&cache, &stream, 9);
    drop(view);
    read(&cache, &stream, &[16]);
    assert_eq!(retained(&cache, &stream), [8, 9, 12, 16], "taken, unviewed and used before 9");

    // Viewed with nothing gone by beside it, it is the nearest of the wanted.
    let (cache, stream) = (deep(), fours());
    fold_to(&cache, &stream, 1, 1);
    read(&cache, &stream, &[4, 8, 12, 16]);
    let Claim::Hit(view) = cache.claim(&stream, 4) else { panic!("retained") };
    read(&cache, &stream, &[13]);
    assert_eq!(retained(&cache, &stream), [4, 8, 12, 13], "the furthest goes, not the one viewed");
    drop(view);
}

/// **A last line longer than a read can lose its neighbour that pallet's
/// first**: its reads come for the parcel twice, which is all a claim tells, so
/// the parcel goes as one both its readers have taken and its own piece decodes
/// it again. A decode more, and the parcel is the one that piece is handed.
#[test]
fn a_last_line_longer_than_a_read_can_lose_a_pallet_s_first_to_its_own_piece() {
    let (cache, stream) = (deep(), fours());
    fold_to(&cache, &stream, 1, 1);
    // The piece before 4's, its line two reads of it long, and no other's.
    read(&cache, &stream, &[4]);
    read_again(&cache, &stream, 4);
    read(&cache, &stream, &[8, 12, 16]);
    assert_eq!(retained(&cache, &stream), [4, 8, 12, 16]);
    read(&cache, &stream, &[13]);
    assert_eq!(retained(&cache, &stream), [8, 12, 13, 16], "gone before its own piece");
    let own = decode(&cache, &stream, 4);
    let Claim::Hit(hit) = cache.claim(&stream, 4) else { panic!("retained") };
    assert!(Arc::ptr_eq(&own, &hit));
}

/// **The parcel a fold stands in is dropped last until its next reader has
/// taken it, and as one gone by from then on** (`docs/design/decisions.md`,
/// "D342"), wherever in its pallet it lies.
#[test]
fn the_parcel_a_fold_stands_in_is_kept_until_it_is_taken() {
    // A block begins inside it, or ends inside it: whoever read it before, the
    // block's first piece, or whatever reads on past its end, has yet to.
    for (how, reads) in [("begins", 1), ("ends", 3)] {
        let (cache, stream) = (deep(), fours());
        read(&cache, &stream, &[1]);
        (1..reads).for_each(|_| read_again(&cache, &stream, 1));
        fold_to(&cache, &stream, 1, 1);
        read(&cache, &stream, &[4, 8, 12, 5]);
        assert_eq!(retained(&cache, &stream), [1, 4, 5, 8], "{how}: kept past the furthest");
        read_again(&cache, &stream, 1);
        read(&cache, &stream, &[6, 9]);
        assert_eq!(retained(&cache, &stream), [4, 6, 8, 9], "{how}: taken, and gone by");
    }

    // At its very start, its piece having it: read by that piece and for the
    // last line of the one before, together or in turn.
    for together in [false, true] {
        let (cache, stream) = (deep(), fours());
        let Claim::Decode(decoding) = cache.claim(&stream, 4) else { panic!("a miss") };
        if together {
            assert!(matches!(cache.claim(&stream, 4), Claim::Wait(_)));
        }
        drop(decoding.land(DecodedParcel { slot: cache.slot(PARCEL), len: PARCEL }));
        if !together {
            read_again(&cache, &stream, 4);
        }
        fold_to(&cache, &stream, 4, 0);
        read(&cache, &stream, &[5, 8, 12, 9]);
        assert_eq!(retained(&cache, &stream), [5, 8, 9, 12], "together: {together}");
    }

    // At its very start, its piece not cut yet: read for that last line alone.
    let (cache, stream) = (deep(), fours());
    read(&cache, &stream, &[4]);
    fold_to(&cache, &stream, 4, 0);
    read(&cache, &stream, &[8, 9, 12, 16, 13]);
    assert_eq!(retained(&cache, &stream), [4, 8, 12, 13], "kept until its piece claims it");
    read_again(&cache, &stream, 4);
    read(&cache, &stream, &[10, 11]);
    assert_eq!(retained(&cache, &stream), [8, 10, 11, 12], "taken");

    // And decoded where the fold stands in it already, it is that piece's.
    let (cache, stream) = (deep(), fours());
    fold_to(&cache, &stream, 4, 0);
    read(&cache, &stream, &[4, 8, 12, 5, 9]);
    assert_eq!(retained(&cache, &stream), [5, 8, 9, 12]);
}

/// **A parcel dropped while a reader views it is found, not decoded again**
/// into a second slot beside it, and is not retained by being found; once its
/// last view goes it is a miss.
#[test]
fn a_dropped_parcel_still_viewed_is_not_decoded_again() {
    let (cache, stream) = (cache(), index());
    cache.pool.widen(PARCEL);
    let view = decode(&cache, &stream, 0);
    (1..=POOL_DEPTH).for_each(|parcel| drop(decode(&cache, &stream, parcel)));
    assert!(!retained(&cache, &stream).contains(&0));
    let Claim::Hit(found) = cache.claim(&stream, 0) else { panic!("the parcel is in memory") };
    assert!(Arc::ptr_eq(&found, &view));
    assert!(!retained(&cache, &stream).contains(&0));
    drop((found, view));
    assert!(matches!(cache.claim(&stream, 0), Claim::Decode(_)));
}

/// What a first pass files of a stream of pallets of `of` parcels each, `count`
/// of them, a [`PARCEL`] apiece from the stream's first byte, none read.
fn file(cache: &ParcelCache, open: &Arc<OpenParcels>, of: usize, count: usize) {
    for _ in 0..count {
        let start = open.end();
        let opens = (start / PARCEL as u64).is_multiple_of(of as u64);
        let parcel = DecodedParcel { slot: cache.slot(PARCEL), len: PARCEL };
        cache.file(open, start..start + PARCEL as u64, opens, parcel);
    }
}

/// The numbers `cache` retains of those filed of `open`.
fn kept(cache: &ParcelCache, open: &Arc<OpenParcels>) -> Vec<usize> {
    let retention = cache.retention.lock().unwrap();
    let of_stream = retention.parcels.iter().filter(|held| held.key.stream.is(&open.into()));
    let mut numbers: Vec<_> = of_stream.map(|held| held.key.parcel).collect();
    numbers.sort_unstable();
    numbers
}

/// **No parcel a first pass filed that no reader has taken is dropped for one
/// nobody wants**, wherever it lies in its pallet
/// (`docs/design/decisions.md`, "D342"): not for its own stream's gone by, with a
/// fold reading it or none, nor for another stream's decodes, wanted or not; and
/// once a read has come for it, it goes as any other does.
#[test]
fn a_parcel_filed_and_unread_outlives_every_one_nobody_wants() {
    for of in [1, 4] {
        for folds in [false, true] {
            let what = format!("pallets of {of}, a fold: {folds}");
            let (cache, open, other) = (deep(), Arc::<OpenParcels>::default(), fours());
            file(&cache, &open, of, 3);
            assert_eq!(cache.unread(&open), 3, "{what}");
            if folds {
                cache.folded(&open, Some(0));
            }
            // Another stream's, each dropped for the next, and a fold over it
            // wanting none of those inside a pallet.
            cache.folded(&other, folds.then_some(0));
            read(&cache, &other, &[5, 6, 7]);
            assert_eq!(kept(&cache, &open), [0, 1, 2], "{what}");
            assert_eq!(retained(&cache, &other), [7], "{what}");

            // The reader goes on, and the pass files past it.
            for parcel in 0..3 {
                assert!(cache.filed(&open, parcel).is_some(), "{what}: {parcel} taken");
                file(&cache, &open, of, 1);
                assert_eq!(cache.unread(&open), 3, "{what}");
                let next = [parcel + 1, parcel + 2, parcel + 3];
                assert!(next.iter().all(|next| kept(&cache, &open).contains(next)), "{what}");
            }
            assert!(cache.filed(&open, 0).is_none(), "{what}: gone by, and dropped");
            assert_eq!(cache.unread(&open), 3, "{what}");
        }
    }
}

/// **Behind a fold of its stream a parcel is nobody's, read or not**, and so is
/// one whose reader has gone past it, and any once no run is left reading.
#[test]
fn a_parcel_filed_where_nobody_is_coming_goes_by_use() {
    let (cache, open, other) = (deep(), Arc::<OpenParcels>::default(), index());
    file(&cache, &open, 4, 4);
    cache.folded(&open, Some(2 * PARCEL as u64 + 1));
    read(&cache, &other, &[0]);
    assert_eq!(kept(&cache, &open), [2, 3], "both behind the fold, at the next decode");
    read(&cache, &other, &[1, 2, 3]);
    assert_eq!(kept(&cache, &open), [2, 3], "and neither past it");

    cache.folded(&open, None);
    cache.gone_by(&open);
    read(&cache, &other, &[4, 5, 6, 7]);
    assert_eq!(kept(&cache, &open), [0; 0], "the reader is past them");

    let seats = Arc::<Seats>::default();
    let run = ReadingRun::new(Parallelism::default());
    seats.hear(run, true, || ());
    let cache = ParcelCache::over(Arc::clone(&seats));
    cache.pool.widen(PARCEL);
    cache.pool.set_limits(PARCEL * POOL_DEPTH, POOL_DEPTH);
    let open = Arc::default();
    file(&cache, &open, 1, 4);
    seats.hear(run, false, || cache.give_back());
    assert_eq!(cache.unread(&open), 0, "no run is reading");
}

/// **What a first pass filed is its index's once that is built**, by the number
/// each parcel has there, unread as it was, and the place a fold stands with it;
/// one the index cuts otherwise is dropped, and so is all of it with a pass that
/// built none.
#[test]
fn a_pass_s_parcels_are_its_index_s_once_that_is_built() {
    let (cache, open, index) = (cache(), Arc::<OpenParcels>::default(), fours());
    cache.pool.widen(1 << 20);
    cache.pool.set_limits(POOL_DEPTH << 20, POOL_DEPTH);
    let filed = |plaintext: std::ops::Range<u64>, opens| {
        let len = (plaintext.end - plaintext.start) as usize;
        cache.file(&open, plaintext, opens, DecodedParcel { slot: cache.slot(len), len });
    };
    // From the fourth parcel on, the pass having begun there, one in two halves.
    let extent = |parcel| index.parcels().plaintext(parcel).unwrap();
    let middle = (extent(5).start + extent(5).end) / 2;
    filed(extent(4), true);
    filed(extent(5).start..middle, false);
    filed(middle..extent(5).end, false);
    filed(extent(6), false);
    assert!(cache.filed(&open, 0).is_some());
    cache.folded(&open, Some(extent(6).start + 1));

    cache.indexed(&open, &index);
    assert_eq!((retained(&cache, &index), kept(&cache, &open)), (vec![4, 6], vec![]));
    let unread = || {
        let retention = cache.retention.lock().unwrap();
        let unread = retention.parcels.iter().filter(|held| held.unread);
        unread.map(|held| held.key.parcel).collect::<Vec<_>>()
    };
    assert_eq!(unread(), [6]);
    let folded = cache.retention.lock().unwrap().folded.clone().unwrap();
    assert!(folded.is(&ParcelKey { stream: (&index).into(), parcel: 6 }));
    read_again(&cache, &index, 6);
    assert!(unread().is_empty());

    let open = Arc::default();
    file(&cache, &open, 1, 2);
    cache.forget(&open);
    assert_eq!(kept(&cache, &open), [0; 0]);
    assert_eq!(retained(&cache, &index), [6], "another stream's stay, but behind its fold");
}

/// **Of a stream cut at every parcel each from where the fold stands on is
/// wanted, read or not**, and the pass files on only while its slots hold one that
/// is not (`docs/design/decisions.md`, "D342"): a block's pieces begin in each of
/// them, and what follows the block reads those left of it again.
#[test]
fn a_fold_over_an_open_stream_wants_every_parcel_it_has_not_passed() {
    let (cache, open) = (deep(), Arc::<OpenParcels>::default());
    file(&cache, &open, 4, 3);
    assert!(!cache.has_room_for(&open, 8), "three unread");
    cache.folded(&open, Some(0));
    for parcel in 0..3 {
        assert!(cache.filed(&open, parcel).is_some());
    }
    assert_eq!(cache.unread(&open), 0);
    assert!(cache.has_room_for(&open, 4));
    assert!(!cache.has_room_for(&open, 3), "three read, and none folded");

    cache.folded(&open, Some(PARCEL as u64 + 1));
    assert!(cache.has_room_for(&open, 3), "one of them behind the fold");
    file(&cache, &open, 4, 1);
    assert_eq!(kept(&cache, &open), [1, 2, 3], "which goes first");

    cache.folded(&open, None);
    assert_eq!(cache.unread(&open), 3, "the block's end is in the first left");
    assert!(!cache.has_room_for(&open, 8));
}
