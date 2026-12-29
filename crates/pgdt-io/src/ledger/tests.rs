use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

use super::*;
use crate::parallelism::{Parallelism, TasksAhead, WorkerMemory};
use pgdt_core::EntryName;

/// A waker counting its wakes, so a test says which waiter a change woke.
#[derive(Default)]
struct Count(AtomicUsize);

impl Wake for Count {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// A waiter's waker, and how many times it has been woken.
struct Woken {
    count: Arc<Count>,
    waker: Waker,
}

impl Woken {
    fn new() -> Self {
        let count = Arc::new(Count::default());
        Self { waker: Waker::from(Arc::clone(&count)), count }
    }

    fn times(&self) -> usize {
        self.count.0.load(Ordering::SeqCst)
    }

    fn poll<F: Future>(&self, future: Pin<&mut F>) -> Poll<F::Output> {
        future.poll(&mut Context::from_waker(&self.waker))
    }
}

/// A ledger of `capacity` bytes whose floor refuses no line.
fn limited(capacity: u64) -> Ledger {
    Ledger::limited(
        capacity,
        Floor { holds: u64::MAX, beside: 0, allowance: u64::MAX },
        Terms::default(),
        Refusing::default(),
    )
}

/// `bytes` as a draw's charge, which is never zero.
fn nonzero(bytes: u64) -> NonZeroU64 {
    NonZeroU64::new(bytes).expect("a draw's charge is never zero")
}

/// `offset` in a plain dump.
fn at(offset: u64) -> Position {
    Position::in_file(offset)
}

/// `holder`'s draw of `charge` for the line at `start`, met without waiting.
fn drawn_now(holder: &mut Holder, start: u64, charge: u64) -> Admission {
    let woken = Woken::new();
    match woken.poll(pin!(holder.draw(at(start), nonzero(charge)))) {
        Poll::Ready(admission) => admission,
        Poll::Pending => panic!("the draw for the line at {start} waited"),
    }
}

/// **A ledger without limit meets every draw at once** and keeps no account.
#[test]
fn an_unlimited_ledger_meets_every_draw() {
    let ledger = Ledger::unlimited();
    let (mut a, mut b) = (ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut a, 0, u64::MAX), Admission::Held);
    assert_eq!(drawn_now(&mut b, 10, u64::MAX), Admission::Held);
    assert_eq!((ledger.capacity(), ledger.drawn(), a.held()), (None, 0, u64::MAX));
    ledger.draw_statistics(u64::MAX);
    assert_eq!((ledger.statistics(), ledger.drawn()), (0, 0));
}

/// **A draw is a line's whole charge**: growth draws the difference, a draw
/// no larger than the line holds is met at once, and a release, a draw for
/// another line or a dropped holder returns it.
#[test]
fn a_draw_is_the_line_s_whole_charge_and_returned_on_release() {
    let ledger = limited(100);
    let mut a = ledger.holder();
    assert_eq!(drawn_now(&mut a, 0, 40), Admission::Held);
    assert_eq!(drawn_now(&mut a, 0, 60), Admission::Held);
    assert_eq!(drawn_now(&mut a, 0, 50), Admission::Held);
    assert_eq!((ledger.drawn(), a.held()), (60, 60));
    a.release();
    assert_eq!((ledger.drawn(), a.held()), (0, 0));

    assert_eq!(drawn_now(&mut a, 10, 30), Admission::Held);
    assert_eq!(drawn_now(&mut a, 20, 70), Admission::Held);
    assert_eq!(ledger.drawn(), 70);
    drop(a);
    assert_eq!(ledger.drawn(), 0);
}

/// **What a reader holds beside its line is in each of its draws**, a line holding
/// nothing past its chunk drawing for it alone, and is asked back and drawn again
/// with the line; and none of it is what the floor refuses.
#[test]
fn what_is_held_beside_a_line_is_drawn_with_it() {
    let floor = Floor { holds: 60, beside: 0, allowance: u64::MAX };
    let ledger = Ledger::limited(100, floor, Terms::default(), Refusing::default());
    let (mut a, mut b) = (ledger.holder(), ledger.holder());
    assert!(b.begin_beside(at(10)).is_none(), "it holds nothing beside one");
    b.hold_beside(50);
    assert_eq!((b.beside(), b.held(), ledger.drawn()), (50, 0, 0), "nothing drawn yet");
    assert_eq!(drawn_now(&mut b, 10, 40), Admission::Held);
    assert_eq!((b.held(), ledger.drawn()), (90, 90));

    // For a line of nothing: the earliest, admitted alone.
    let woken = Woken::new();
    let mut alone = b.begin_beside(at(20)).expect("it holds what is beside one");
    let Poll::Ready(admission) = woken.poll(Pin::new(&mut alone)) else { panic!("it waited") };
    b.settle(&alone, admission);
    assert_eq!((admission, b.held(), ledger.drawn()), (Admission::Held, 50, 50));

    // An earlier line's draw asks it back, and it waits for the two together.
    assert_eq!(drawn_now(&mut b, 20, 30), Admission::Held);
    let mut draw = a.begin(at(0), nonzero(60));
    assert!(woken.poll(Pin::new(&mut draw)).is_pending());
    assert_eq!(drawn_now(&mut b, 20, 30), Admission::GiveUp);
    assert_eq!((b.held(), b.beside()), (0, 50));
    let Poll::Ready(admission) = woken.poll(Pin::new(&mut draw)) else { panic!("it waits on") };
    a.settle(&draw, admission);
    let mut again = b.begin(at(20), nonzero(30));
    assert!(woken.poll(Pin::new(&mut again)).is_pending(), "80 past 40 left");
    drop(a);
    let Poll::Ready(admission) = woken.poll(Pin::new(&mut again)) else { panic!("it waits on") };
    b.settle(&again, admission);
    assert_eq!(ledger.drawn(), 80);

    assert!(matches!(drawn_now(&mut b, 20, 61), Admission::Refused(_)), "the line's alone");
}

/// **A draw past what is left waits**, and is woken and admitted once a line
/// before it returns its draw.
#[test]
fn a_draw_past_what_is_left_waits_until_a_line_returns_its_draw() {
    let ledger = limited(100);
    let (mut a, mut b) = (ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut a, 0, 70), Admission::Held);

    let woken = Woken::new();
    let mut draw = pin!(b.draw(at(100), nonzero(50)));
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending);
    assert_eq!(ledger.drawn(), 70);
    a.release();
    assert_eq!(woken.times(), 1);
    assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 50);
}

/// **The waiting line earliest in the file is admitted first**: a later
/// waiter that would fit stays waiting while an earlier one waits, and is
/// admitted once that one is.
#[test]
fn the_earliest_waiting_line_is_admitted_first() {
    let ledger = limited(100);
    let (mut first, mut late, mut early) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 0, 90), Admission::Held);

    let (late_woken, early_woken) = (Woken::new(), Woken::new());
    let mut late_draw = pin!(late.draw(at(300), nonzero(20)));
    let mut early_draw = pin!(early.draw(at(100), nonzero(20)));
    assert_eq!(late_woken.poll(late_draw.as_mut()), Poll::Pending);
    assert_eq!(early_woken.poll(early_draw.as_mut()), Poll::Pending);

    first.release();
    assert_eq!((late_woken.times(), early_woken.times()), (1, 1));
    // Room for both, and the later one asks first: it waits on the earlier.
    assert_eq!(late_woken.poll(late_draw.as_mut()), Poll::Pending);
    assert_eq!(early_woken.poll(early_draw), Poll::Ready(Admission::Held));
    assert_eq!(late_woken.times(), 2, "the earlier line's admission wakes the next");
    assert_eq!(late_woken.poll(late_draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 40);
}

/// **In an archive the earliest line is the earliest entry's**, whatever its
/// offset there: one at a later offset of an earlier entry is admitted first,
/// and a reader at a later entry's first bytes is past it, and asked to park.
#[test]
fn the_earliest_waiting_line_is_the_earliest_entry_s() {
    let entry = |place: u32| {
        let table = Some("public.t".to_owned());
        Arc::new(EntryName { place, dump_id: 9 - place, kind: "TABLE DATA".into(), table })
    };
    let (earlier, later) = (entry(1), entry(2));
    let ledger = parking(100);
    let (mut first, mut late, mut early) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 0, 90), Admission::Held);
    let (late_woken, early_woken) = (Woken::new(), Woken::new());
    {
        let mut late_draw = pin!(late.draw(Position::in_entry(later.clone(), 5), nonzero(20)));
        let mut early_draw =
            pin!(early.draw(Position::in_entry(earlier.clone(), 900), nonzero(20)));
        assert!(late_woken.poll(late_draw.as_mut()).is_pending());
        assert!(early_woken.poll(early_draw.as_mut()).is_pending());
        first.release();
        assert!(
            late_woken.poll(late_draw.as_mut()).is_pending(),
            "it waits on the earlier entry's"
        );
        assert_eq!(early_woken.poll(early_draw), Poll::Ready(Admission::Held));
        assert_eq!(late_woken.poll(late_draw), Poll::Ready(Admission::Held));
    }
    late.release();

    let (mut before, mut past) = (ledger.holder(), ledger.holder());
    assert!(!before.stand(Position::in_entry(earlier, 10)));
    assert!(!past.stand(Position::in_entry(later.clone(), 0)));
    ledger.draw_statistics(100);
    assert!(past.stand(Position::in_entry(later, 1)), "past the line's entry, it is asked");
}

/// **A line earlier than every waiter is admitted past them** where it
/// fits: waiting holds back only the lines after the one waiting.
#[test]
fn a_line_before_every_waiter_is_admitted_where_it_fits() {
    let ledger = limited(100);
    let (mut first, mut late, mut early) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 0, 80), Admission::Held);
    let woken = Woken::new();
    let mut late_draw = pin!(late.draw(at(300), nonzero(30)));
    assert_eq!(woken.poll(late_draw.as_mut()), Poll::Pending);
    assert_eq!(drawn_now(&mut early, 100, 15), Admission::Held);
    assert_eq!(ledger.drawn(), 95);
}

/// **When the earliest waiting line cannot be admitted, later holders give
/// theirs up, the latest first, until it can be** — each when it next
/// draws, whatever it asks for — and no earlier holder, nor any later one
/// past what it needs, is asked. One that gave up draws again behind it.
#[test]
fn later_holders_give_up_latest_first_until_the_earliest_fits() {
    let ledger = limited(100);
    let mut holders: Vec<Holder> = (0..4).map(|_| ledger.holder()).collect();
    let [h0, h200, h300, h400] = &mut holders[..] else { unreachable!() };
    assert_eq!(drawn_now(h0, 0, 10), Admission::Held);
    for (holder, start) in [(&mut *h200, 200), (&mut *h300, 300), (&mut *h400, 400)] {
        assert_eq!(drawn_now(holder, start, 30), Admission::Held);
    }

    // 100 drawn, 50 wanted: the two latest lines' 60 covers it.
    let mut waiter = ledger.holder();
    let woken = Woken::new();
    let mut draw = pin!(waiter.draw(at(100), nonzero(50)));
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending);

    assert_eq!(drawn_now(h0, 0, 10), Admission::Held, "an earlier line is never asked");
    assert_eq!(drawn_now(h200, 200, 30), Admission::Held, "nor one it does not need");
    assert_eq!(drawn_now(h400, 400, 30), Admission::GiveUp);
    assert_eq!((h400.held(), ledger.drawn()), (0, 70));
    assert_eq!(woken.times(), 1);
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending, "still 20 short");

    assert_eq!(drawn_now(h300, 300, 40), Admission::GiveUp);
    assert_eq!(woken.times(), 2);
    assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 90);

    // Re-read from its start, the line that gave up waits behind it.
    let again = Woken::new();
    assert_eq!(again.poll(pin!(h400.draw(at(400), nonzero(30)))), Poll::Pending);
}

/// **A later holder waiting when it is asked is woken to give up**, and a
/// waiter asked keeps what it holds until then.
#[test]
fn a_waiting_later_holder_is_woken_to_give_up() {
    let ledger = limited(100);
    let (mut first, mut late, mut early) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 0, 50), Admission::Held);
    assert_eq!(drawn_now(&mut late, 300, 40), Admission::Held);

    let late_woken = Woken::new();
    let mut late_draw = pin!(late.draw(at(300), nonzero(60)));
    assert_eq!(late_woken.poll(late_draw.as_mut()), Poll::Pending);
    assert_eq!(ledger.drawn(), 90, "a waiter keeps what it holds");

    let early_woken = Woken::new();
    let mut early_draw = pin!(early.draw(at(100), nonzero(40)));
    assert_eq!(early_woken.poll(early_draw.as_mut()), Poll::Pending);
    assert_eq!(late_woken.times(), 1);
    assert_eq!(late_woken.poll(late_draw), Poll::Ready(Admission::GiveUp));
    assert_eq!(early_woken.poll(early_draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 90);
}

/// **A waiter dropped stops waiting and keeps what it held**, and a later
/// line waiting behind it is woken.
#[test]
fn a_dropped_waiter_stops_waiting_and_keeps_what_it_held() {
    let ledger = limited(100);
    let (mut first, mut early, mut late) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 0, 60), Admission::Held);
    assert_eq!(drawn_now(&mut early, 100, 20), Admission::Held);

    let late_woken = Woken::new();
    let mut late_draw = pin!(late.draw(at(200), nonzero(10)));
    {
        let early_woken = Woken::new();
        let mut early_draw = pin!(early.draw(at(100), nonzero(50)));
        assert_eq!(early_woken.poll(early_draw.as_mut()), Poll::Pending);
        assert_eq!(late_woken.poll(late_draw.as_mut()), Poll::Pending, "behind a waiter");
    }
    assert_eq!(late_woken.times(), 1, "the earlier waiter's drop wakes it");
    assert_eq!((early.held(), ledger.drawn()), (20, 80));
    assert_eq!(late_woken.poll(late_draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 90);
}

/// **The earliest line is admitted past the capacity where nothing else is
/// drawn**, so a ledger never stops a line it cannot hold; any other line
/// drawn is asked back first, the statistics' draw never.
#[test]
fn the_earliest_line_is_admitted_past_the_capacity_alone() {
    let ledger = limited(10);
    let mut alone = ledger.holder();
    assert_eq!(drawn_now(&mut alone, 0, 50), Admission::Held);
    alone.release();

    let mut later = ledger.holder();
    assert_eq!(drawn_now(&mut later, 100, 5), Admission::Held);
    let woken = Woken::new();
    let mut draw = pin!(alone.draw(at(0), nonzero(50)));
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending);
    assert_eq!(drawn_now(&mut later, 100, 5), Admission::GiveUp);
    assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 50);
}

/// **A charge past the floor is refused at once, wherever its line lies**:
/// the earliest line alone, or a later one behind a waiter, never waits for
/// room no line can give up. What the line held is returned, and a line
/// waiting behind it is woken; a charge at the floor is admitted alone.
#[test]
fn a_charge_past_the_floor_is_refused_and_returns_what_it_held() {
    let floor = Floor { holds: 40, beside: 0, allowance: 1000 };
    let ledger = Ledger::limited(10, floor, Terms::default(), Refusing::default());
    assert_eq!(ledger.floor(), Some(floor));
    let mut alone = ledger.holder();
    assert_eq!(drawn_now(&mut alone, 0, 40), Admission::Held, "at the floor, admitted alone");
    assert_eq!(drawn_now(&mut alone, 0, 41), Admission::Refused(floor));
    assert_eq!((ledger.drawn(), alone.held()), (0, 0), "what it held is returned");

    let (mut first, mut later) = (ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 0, 30), Admission::Held);
    let woken = Woken::new();
    let mut waiting = pin!(later.draw(at(100), nonzero(20)));
    assert_eq!(woken.poll(waiting.as_mut()), Poll::Pending);
    let mut past = ledger.holder();
    assert_eq!(drawn_now(&mut past, 200, 50), Admission::Refused(floor), "a later line too");
    assert_eq!(drawn_now(&mut first, 0, 41), Admission::Refused(floor));
    assert_eq!(woken.times(), 1, "the line behind it is woken");
    assert_eq!(woken.poll(waiting), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 20);
    assert_eq!(Ledger::unlimited().floor(), None);
}

/// **The statistics' draw is admitted at once, past the capacity too**, and
/// lines are admitted from what it leaves: a line it leaves no room for
/// waits, and is woken and admitted once the draw falls.
#[test]
fn statistics_draw_first_and_lines_from_what_they_leave() {
    let ledger = limited(100);
    ledger.draw_statistics(60);
    let (mut a, mut b) = (ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut a, 0, 30), Admission::Held);

    let woken = Woken::new();
    let mut draw = pin!(b.draw(at(100), nonzero(20)));
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending);
    ledger.draw_statistics(120);
    assert_eq!((ledger.statistics(), ledger.drawn()), (120, 150), "never declined");
    assert_eq!(woken.times(), 0, "a rise wakes no waiter");
    ledger.draw_statistics(40);
    assert_eq!(woken.times(), 1);
    assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 90);
}

/// **A statistics' draw passing the capacity asks later holders to give
/// theirs up, the latest first**, until what passes it is asked for — and
/// never the earliest line, which would be admitted again alone.
#[test]
fn statistics_passing_the_capacity_ask_the_latest_holders_but_never_the_earliest() {
    let ledger = limited(100);
    let mut holders: Vec<Holder> = (0..3).map(|_| ledger.holder()).collect();
    let [h0, h100, h200] = &mut holders[..] else { unreachable!() };
    for (holder, start) in [(&mut *h0, 0), (&mut *h100, 100), (&mut *h200, 200)] {
        assert_eq!(drawn_now(holder, start, 30), Admission::Held);
    }

    // 90 drawn, 30 more: the latest line's 30 covers what passes.
    ledger.draw_statistics(30);
    assert_eq!(drawn_now(h100, 100, 30), Admission::Held, "nor one it does not need");
    assert_eq!(drawn_now(h200, 200, 30), Admission::GiveUp);
    assert_eq!(ledger.drawn(), 90);

    // Statistics past the capacity alone: every later line, never the first.
    ledger.draw_statistics(200);
    assert_eq!(drawn_now(h0, 0, 30), Admission::Held, "the earliest line is never asked");
    assert_eq!(drawn_now(h100, 100, 30), Admission::GiveUp);
    assert_eq!(drawn_now(h0, 0, 40), Admission::Held, "and grows alone past the capacity");
    assert_eq!(ledger.drawn(), 240);
}

/// **The earliest line is admitted past the capacity where no other line
/// holds, whatever the statistics hold**: they give nothing up, so waiting
/// on them would never end.
#[test]
fn the_earliest_line_never_waits_on_statistics() {
    let ledger = limited(100);
    ledger.draw_statistics(150);
    let (mut first, mut second) = (ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 0, 50), Admission::Held);

    let woken = Woken::new();
    let mut draw = pin!(second.draw(at(100), nonzero(10)));
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending, "a second line waits on the first");
    first.release();
    assert_eq!(woken.times(), 1);
    assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.drawn(), 160);
}

/// **Readers on threads of their own all finish**: each grows a line to past
/// what the ledger holds beside the others and the statistics, re-reading
/// from zero where it gave up, and nothing is left drawn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_readers_all_finish() {
    let ledger = limited(100);
    let readers = (0..8u64).map(|reader| {
        let mut holder = ledger.holder();
        tokio::spawn(async move {
            for line in 0..20u64 {
                let start = (line * 8 + reader) * 1000;
                let mut charge = 10;
                while charge <= 60 {
                    match holder.draw(at(start), nonzero(charge)).await {
                        Admission::Held => charge += 10,
                        Admission::GiveUp => charge = 10,
                        Admission::Refused(floor) => panic!("refused under {floor:?}"),
                    }
                    tokio::task::yield_now().await;
                }
                holder.release();
            }
        })
    });
    // The statistics' draw rising and falling under them, as a pass's
    // account does, never past the capacity alone.
    let statistics = ledger.clone();
    let gathering = tokio::spawn(async move {
        for step in 0..200u64 {
            statistics.draw_statistics((step * 7) % 90);
            tokio::task::yield_now().await;
        }
        statistics.draw_statistics(0);
    });
    let all = futures::future::try_join_all(readers);
    tokio::time::timeout(std::time::Duration::from_secs(30), all)
        .await
        .expect("every reader finishes")
        .unwrap();
    gathering.await.unwrap();
    assert_eq!(ledger.drawn(), 0);
}

/// A ledger of `capacity` bytes refusing no line, its three readers each
/// giving back 100 bytes parked, 40 of them its batch's: `[0, 100, 200]` by
/// how many park.
fn parking(capacity: u64) -> Ledger {
    let terms = Terms::of(Parallelism::workers(3, 300), Some(WorkerMemory::per_worker(60)), 40);
    Ledger::limited(
        capacity,
        Floor { holds: u64::MAX, beside: 0, allowance: u64::MAX },
        terms,
        Refusing::default(),
    )
}

/// **Parking gives back no parcel a pass keeps ahead**: of one pass and its
/// readers, each parked but the last gives its own term, and the pass with one
/// reader stays held, its tasks among it.
#[test]
fn parking_leaves_a_pass_and_one_reader() {
    let filing = WorkerMemory::filing(50, 10, 1);
    assert_eq!((filing.at(1), filing.at(2), filing.at(4)), (50, 92, 115));
    let falls = |jobs, memory: WorkerMemory| {
        Terms::of(Parallelism::workers(jobs, memory.at(jobs)), Some(memory), 0).falls
    };
    assert_eq!(falls(4, filing), [0, 11, 22, 22]);
    assert_eq!(falls(2, filing), [0, 0]);
    assert_eq!(falls(3, WorkerMemory::one_pass(50, 1)), [0, 1, 1]);
    // The tasks of a pass that runs them stay out, however many readers park.
    let tasks = filing.running(TasksAhead { taking: 7, each: 30, most: 9 });
    assert_eq!((tasks.at(2), tasks.at(4)), (92, 115 + 7 + 60));
    assert_eq!(falls(4, tasks), [0, 11, 22, 22]);
    assert_eq!(falls(3, tasks.plus_per_worker(5)), [0, 16, 16]);
    let passed = WorkerMemory::one_pass(50, 1).running(TasksAhead { taking: 7, each: 30, most: 9 });
    assert_eq!((falls(3, passed), passed.at(3)), (vec![0, 1, 1], 52 + 7 + 60));
    let gives = |memory| Terms::of(Parallelism::workers(4, 1000), Some(memory), 0).passes;
    assert!(!gives(filing) && !gives(tasks) && !gives(passed));
    let own = WorkerMemory::per_worker(60).lending_pass();
    assert!(gives(own), "a replay's reader gives back its own");
    // Billed the most of either, a reader's park is credited the larger's, its
    // pass with it.
    let either = own.most(WorkerMemory::one_pass(50, 1)).plus_per_worker(5);
    assert!(gives(either));
    assert_eq!(falls(3, either), [0, 65, 65]);
}

/// **What parking gives back is the carve's fall**: each reader's term
/// where the budget holds every reader, nothing where the source stated no
/// cost, and nothing for the readers a stated count holds past what its
/// budget affords until the count parked falls under it (`KD21`).
#[test]
fn parking_gives_back_the_budget_s_fall() {
    let memory = Some(WorkerMemory::per_worker(100));
    let terms = |falls: Vec<u64>, batch| Terms { falls, batch, passes: false };
    assert_eq!(Terms::of(Parallelism::workers(3, 300), memory, 0), terms(vec![0, 100, 200], 0));
    assert_eq!(Terms::of(Parallelism::workers(3, 300), None, 50), Terms::default());
    assert_eq!(Terms::of(Parallelism::workers(4, 200), memory, 0), terms(vec![0, 0, 0, 100], 0));
    let half = Some(WorkerMemory::per_worker(50));
    assert_eq!(Terms::of(Parallelism::workers(3, 300), half, 50), terms(vec![0, 100, 200], 50));
    let terms = Terms::of(Parallelism::workers(3, 300), memory, 0);
    assert_eq!((terms.parks_for(0), terms.parks_for(1), terms.parks_for(100)), (0, 1, 1));
    assert_eq!((terms.parks_for(101), terms.parks_for(500)), (2, 2));
    assert_eq!(Terms::default().parks_for(500), 0);
}

/// **A line alone past the room parks the latest reader first**, and is
/// admitted once what it gives back covers the line; a reader reading
/// before the line is never asked; the parked reader resumes as the line's
/// draw is returned, announcing its park and its resume to its dump's owner.
#[test]
fn a_line_alone_past_the_room_parks_the_latest_reader_until_it_fits() {
    let ledger = parking(10);
    let owned = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    let owner = owned.holdings();
    let (mut line, mut before, mut early, mut late) =
        (ledger.holder(), ledger.holder(), ledger.holder(), ledger.holder());
    assert!(!before.stand(at(50)) && !early.stand(at(200)) && !late.stand(at(300)));

    let (woken, parked_woken) = (Woken::new(), Woken::new());
    {
        let mut draw = pin!(line.draw(at(100), nonzero(60)));
        assert_eq!(woken.poll(draw.as_mut()), Poll::Pending, "waits on the park");
        assert_eq!(
            (before.stand(at(60)), early.stand(at(210)), late.stand(at(310))),
            (false, false, true)
        );
        let mut parked = pin!(late.park(&owned, 0));
        assert_eq!(parked_woken.poll(parked.as_mut()), Poll::Pending);
        assert_eq!((ledger.parked(), owner.parked()), (1, 1));
        assert_eq!(woken.times(), 1, "the park wakes the line");
        assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
        assert_eq!(ledger.drawn(), 60);
    }
    assert_eq!((ledger.parked(), owner.parked()), (0, 0), "dropped, it resumes");
    assert!(late.stand(at(320)), "still asked while the line holds");
    {
        let mut parked = pin!(late.park(&owned, 0));
        assert_eq!(parked_woken.poll(parked.as_mut()), Poll::Pending);
        line.release();
        assert_eq!(parked_woken.times(), 1, "the release resumes it");
        assert_eq!(parked_woken.poll(parked), Poll::Ready(()));
    }
    assert_eq!((ledger.parked(), owner.parked()), (0, 0));
    assert!(!late.stand(at(330)));
}

/// **A line alone is admitted once no reader is left reading to ask**:
/// where every reader's parking falls short of it, each later reader is
/// asked, and the line is admitted once each has parked or left — never
/// asking a reader whose own line waits, which reads nothing.
#[test]
fn a_line_alone_is_admitted_once_none_is_left_reading_to_ask() {
    let ledger = parking(10);
    let owned = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    let (woken, parked_woken) = (Woken::new(), Woken::new());
    let (mut line, mut leaves, mut parks) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert!(!leaves.stand(at(200)) && !parks.stand(at(300)));
    {
        let mut draw = pin!(line.draw(at(100), nonzero(500)));
        assert_eq!(woken.poll(draw.as_mut()), Poll::Pending);
        assert!(
            leaves.stand(at(210)) && parks.stand(at(310)),
            "each asked, the line passing them both"
        );
        let mut parked = pin!(parks.park(&owned, 0));
        assert_eq!(parked_woken.poll(parked.as_mut()), Poll::Pending);
        assert_eq!(woken.poll(draw.as_mut()), Poll::Pending, "one reader still reads");
        drop(leaves);
        assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
        assert_eq!(ledger.parked(), 1);
    }
    assert!(parks.stand(at(320)), "still asked while the line holds");
    {
        let mut parked = pin!(parks.park(&owned, 0));
        assert_eq!(parked_woken.poll(parked.as_mut()), Poll::Pending);
        line.release();
        assert_eq!(parked_woken.poll(parked), Poll::Ready(()));
    }

    let (mut waits, mut reads, mut ahead) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut ahead, 0, 5), Admission::Held);
    assert!(!reads.stand(at(400)));
    let waiting = Woken::new();
    let mut wait = pin!(waits.draw(at(300), nonzero(20)));
    assert_eq!(waiting.poll(wait.as_mut()), Poll::Pending);
    ahead.release();
    let mut draw = pin!(line.draw(at(100), nonzero(60)));
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending);
    assert!(reads.stand(at(410)), "the reader reading is asked; the one waiting is not");
    let mut parked = pin!(reads.park(&owned, 0));
    assert_eq!(parked_woken.poll(parked.as_mut()), Poll::Pending);
    assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
    assert_eq!(ledger.parked(), 1);
}

/// **With a reader out past the count, a line alone past what the terms give
/// back leaves none after it reading** (`docs/design/decisions.md`, "D340"):
/// four readers of a ledger carved for three, whichever of them holds the
/// line, each one standing after it is asked, and it is admitted once the last
/// has parked. The oldest's line is the case the count's terms alone would
/// leave a reader reading in, and what that reader gives back is credited only
/// once a park more has made up for the one past the count.
#[test]
fn a_line_alone_parks_a_reader_past_the_count_too() {
    let owned = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    for holds in 0..4 {
        let ledger = parking(10);
        let _past = ledger.past_the_count();
        let mut readers: Vec<Holder> = (0..4).map(|_| ledger.holder()).collect();
        for (place, reader) in readers.iter_mut().enumerate() {
            assert!(!reader.stand(at(100 * place as u64)), "{holds}: nothing passes");
        }
        let mut later = readers.split_off(holds + 1);
        let mut line = readers.pop().expect("the line's reader");
        let woken = Woken::new();
        let mut draw = pin!(line.draw(at(100 * holds as u64), nonzero(200)));
        let mut parks = Vec::new();
        for (parked, reader) in later.iter_mut().rev().enumerate() {
            assert_eq!(woken.poll(draw.as_mut()), Poll::Pending, "{holds}: {parked} parked");
            assert_eq!(ledger.returned(), 100 * parked.saturating_sub(1) as u64, "{holds}");
            assert!(reader.stand(at(1000 - parked as u64)), "{holds}: asked");
            let mut park = Box::pin(reader.park(&owned, 0));
            assert_eq!(Woken::new().poll(park.as_mut()), Poll::Pending, "{holds}: it parks");
            parks.push(park);
        }
        assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held), "{holds}");
        let earlier = readers.iter_mut().enumerate();
        let asked =
            earlier.filter_map(|(place, r)| r.stand(at(100 * place as u64)).then_some(place));
        assert_eq!(asked.count(), 0, "{holds}: none before the line is asked");
    }
}

/// **A reader more is asked only while one is out past the count**: a line one
/// park covers asks two while one is, and the second goes on once it is not.
#[test]
fn a_reader_past_the_count_is_made_up_for_while_it_is_out() {
    let ledger = parking(10);
    let (mut line, mut mid, mut late) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert!(!mid.stand(at(200)) && !late.stand(at(300)));
    let past = ledger.past_the_count();
    let mut draw = pin!(line.draw(at(100), nonzero(60)));
    let woken = Woken::new();
    assert_eq!(woken.poll(draw.as_mut()), Poll::Pending);
    assert_eq!((mid.stand(at(210)), late.stand(at(310))), (true, true));
    drop(past);
    assert!(woken.times() > 0, "the line is woken, what a park gives back having moved");
    assert_eq!((mid.stand(at(220)), late.stand(at(320))), (false, true));
}

/// **A reader standing aside is asked nothing, and no line waits on it**:
/// one asked that stands aside, as a stream suspended at a yield does, lets
/// the line it was asked for be admitted, waking it, and is asked again only
/// once it next stands.
#[test]
fn a_reader_standing_aside_is_asked_nothing() {
    let ledger = parking(10);
    let (mut line, mut aside) = (ledger.holder(), ledger.holder());
    assert!(!aside.stand(at(200)));
    let woken = Woken::new();
    {
        let mut draw = pin!(line.draw(at(100), nonzero(60)));
        assert_eq!(woken.poll(draw.as_mut()), Poll::Pending, "waits on the park");
        assert!(aside.stand(at(210)), "asked");
        aside.stand_aside();
        assert_eq!(woken.times(), 1, "standing aside wakes the line");
        assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held), "none is left reading");
    }
    assert!(aside.stand(at(220)), "asked again once it stands, the line still past the room");
    line.release();
    assert!(!aside.stand(at(230)));
}

/// **A ledger whose readers give nothing back asks none to park**: the
/// line alone is admitted past the room at once, as one reader's is.
#[test]
fn a_line_alone_parks_no_reader_whose_parking_gives_nothing_back() {
    let ledger = limited(10);
    let (mut line, mut later) = (ledger.holder(), ledger.holder());
    assert!(!later.stand(at(200)));
    assert_eq!(drawn_now(&mut line, 100, 60), Admission::Held);
    assert!(!later.stand(at(210)));
    assert_eq!(ledger.parked(), 0);
}

/// **Lines and statistics past the room park the latest reader, not a line
/// alone only**: a statistics draw passing it asks the later line to give up
/// and the standing reader after the earliest line to park meanwhile — never
/// the earliest line, a reader before it, or one whose line holds — and the
/// reader is let go as the later line gives up.
#[test]
fn statistics_past_the_room_park_the_latest_reader_until_a_later_line_gives_up() {
    let ledger = parking(100);
    let owned = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    let owner = owned.holdings();
    let (mut first, mut later, mut before, mut late) =
        (ledger.holder(), ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut first, 100, 30), Admission::Held);
    assert_eq!(drawn_now(&mut later, 200, 30), Admission::Held);
    assert!(
        !first.stand(at(130))
            && !later.stand(at(230))
            && !before.stand(at(50))
            && !late.stand(at(300))
    );

    // 60 drawn, 60 more: 20 past the room, which one reader's parking covers.
    ledger.draw_statistics(60);
    let asked =
        (first.stand(at(130)), later.stand(at(230)), before.stand(at(60)), late.stand(at(310)));
    assert_eq!(asked, (false, false, false, true));
    let parked_woken = Woken::new();
    {
        let mut parked = pin!(late.park(&owned, 0));
        assert_eq!(parked_woken.poll(parked.as_mut()), Poll::Pending);
        assert_eq!((ledger.parked(), owner.parked()), (1, 1));
        assert_eq!(drawn_now(&mut first, 100, 30), Admission::Held, "the earliest is never asked");
        assert_eq!(drawn_now(&mut later, 200, 30), Admission::GiveUp);
        assert_eq!(ledger.drawn(), 90);
        assert_eq!(parked_woken.times(), 1, "the give-up lets it go");
        assert_eq!(parked_woken.poll(parked), Poll::Ready(()));
    }
    assert_eq!((ledger.parked(), owner.parked()), (0, 0));
    assert!(!late.stand(at(320)));
}

/// **Statistics past the room beside a line alone park readers, admitting
/// nothing**: the latest first, as many as the excess needs, never the line's
/// own reader, whose line is never asked to give up; as the draw falls the
/// earliest of them is let go first, and the latest once nothing passes.
#[test]
fn statistics_past_the_room_beside_a_line_alone_park_the_latest_readers() {
    let ledger = parking(100);
    let owned = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    let owner = owned.holdings();
    let (mut line, mut mid, mut late) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut line, 100, 60), Admission::Held);
    assert!(!line.stand(at(160)) && !mid.stand(at(200)) && !late.stand(at(300)));

    // 60 held, 60 more: 20 past the room.
    ledger.draw_statistics(60);
    assert_eq!(
        (line.stand(at(160)), mid.stand(at(210)), late.stand(at(310))),
        (false, false, true)
    );
    let parked_woken = Woken::new();
    let mut parked = pin!(late.park(&owned, 0));
    assert_eq!(parked_woken.poll(parked.as_mut()), Poll::Pending);
    assert_eq!((ledger.parked(), ledger.drawn(), line.held()), (1, 120, 60), "nothing moves");
    assert_eq!(drawn_now(&mut line, 100, 60), Admission::Held, "the line alone is never asked");

    // 110 past: more than one reader's term, so the next latest too.
    ledger.draw_statistics(150);
    assert!(mid.stand(at(220)));
    ledger.draw_statistics(60);
    assert!(!mid.stand(at(230)), "the earliest asked is let go first");
    assert_eq!(parked_woken.times(), 0, "the latest stays parked");
    ledger.draw_statistics(0);
    assert_eq!(parked_woken.times(), 1);
    assert_eq!(parked_woken.poll(parked), Poll::Ready(()));
    assert_eq!((ledger.parked(), owner.parked()), (0, 0));
}

/// **A parked reader is credited its term less what it keeps**: a line
/// alone past the room by what one park schedules waits where the parked
/// reader keeps part of its batch, the next latest reader is asked, and the
/// line is admitted once it has parked; what a reader keeps past its batch's
/// term takes no more off its credit than that term.
#[test]
fn a_parked_reader_is_credited_its_term_less_what_it_keeps() {
    let ledger = parking(10);
    let owned = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    let owner = owned.holdings();
    let (mut line, mut mid, mut late) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert!(!mid.stand(at(200)) && !late.stand(at(300)));
    let (woken, mid_woken, late_woken) = (Woken::new(), Woken::new(), Woken::new());
    let (mut late_parked, mut mid_parked);
    {
        let mut draw = pin!(line.draw(at(100), nonzero(100)));
        assert_eq!(woken.poll(draw.as_mut()), Poll::Pending, "waits on the park");
        assert_eq!(
            (mid.stand(at(210)), late.stand(at(310))),
            (false, true),
            "one park is scheduled"
        );
        late_parked = Box::pin(late.park(&owned, 30));
        assert_eq!(late_woken.poll(late_parked.as_mut()), Poll::Pending);
        assert_eq!(ledger.returned(), 70, "its term less what it keeps");
        let short = woken.poll(draw.as_mut());
        assert_eq!(short, Poll::Pending, "what it keeps leaves the line short");
        assert!(mid.stand(at(220)), "a reader more is asked");
        mid_parked = Box::pin(mid.park(&owned, 500));
        assert_eq!(mid_woken.poll(mid_parked.as_mut()), Poll::Pending);
        let returned = ledger.returned();
        assert_eq!(returned, 130, "keeping past its batch's term, it gives back its chunk");
        assert_eq!(woken.poll(draw), Poll::Ready(Admission::Held));
        assert_eq!((ledger.parked(), owner.parked()), (2, 2));
    }
    line.release();
    assert_eq!(late_woken.poll(late_parked.as_mut()), Poll::Ready(()));
    assert_eq!(mid_woken.poll(mid_parked.as_mut()), Poll::Ready(()));
    assert_eq!((ledger.parked(), ledger.returned()), (0, 0), "resumed, it keeps nothing parked");
}

/// **What a parked reader keeps asks none to park where nothing passes the
/// room**: it is let go as the excess falls, whatever it kept.
#[test]
fn what_a_parked_reader_keeps_asks_none_once_nothing_passes() {
    let ledger = parking(100);
    let owned = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    let (mut line, mut mid, mut late) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut line, 100, 60), Admission::Held);
    assert!(!mid.stand(at(200)) && !late.stand(at(300)));
    // 60 held, 110 more: 70 past the room, which one park is scheduled for.
    ledger.draw_statistics(110);
    assert_eq!((mid.stand(at(210)), late.stand(at(310))), (false, true));
    let late_woken = Woken::new();
    let mut parked = pin!(late.park(&owned, 40));
    assert_eq!(late_woken.poll(parked.as_mut()), Poll::Pending);
    assert_eq!(ledger.returned(), 60);
    assert!(mid.stand(at(220)), "the 40 its batch keeps leave 10 of the 70 uncovered");
    ledger.draw_statistics(0);
    assert!(!mid.stand(at(230)), "nothing passes");
    assert_eq!(late_woken.poll(parked), Poll::Ready(()));
    assert_eq!(ledger.parked(), 0);
}

/// **Parking readers on threads of their own all finish**: each stands
/// before each line and parks where asked, then grows its line past the
/// room, re-reading where it gave up, and nothing is left drawn or parked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_parking_readers_all_finish() {
    let terms = Terms::of(Parallelism::workers(8, 400), Some(WorkerMemory::per_worker(30)), 20);
    let ledger = Ledger::limited(
        100,
        Floor { holds: u64::MAX, beside: 0, allowance: u64::MAX },
        terms,
        Refusing::default(),
    );
    let source = crate::OwnedSource::ownerless(Arc::new(crate::test_support::BareSource));
    let readers = (0..8u64).map(|reader| {
        let (mut holder, source) = (ledger.holder(), source.clone());
        tokio::spawn(async move {
            for line in 0..20u64 {
                let start = (line * 8 + reader) * 1000;
                let mut charge = 10;
                while charge <= 300 {
                    if holder.stand(at(start + charge)) {
                        holder.park(&source, 0).await;
                    }
                    match holder.draw(at(start), nonzero(charge)).await {
                        Admission::Held => charge += 30,
                        Admission::GiveUp => charge = 10,
                        Admission::Refused(floor) => panic!("refused under {floor:?}"),
                    }
                    tokio::task::yield_now().await;
                }
                holder.release();
            }
        })
    });
    let all = futures::future::try_join_all(readers);
    tokio::time::timeout(std::time::Duration::from_secs(30), all)
        .await
        .expect("every reader finishes")
        .unwrap();
    assert_eq!((ledger.drawn(), ledger.parked(), source.holdings().parked()), (0, 0, 0));
}

/// **An instrumented binary hears a line's first admission and its return**,
/// and nothing of the draws between, each with what the ledger then holds.
#[cfg(feature = "introspect")]
#[test]
fn an_instrumented_binary_hears_a_line_admitted_once_and_returned_once() {
    use pgdt_core::instrument::{LineEvent, LineMoment, observe_lines};
    use std::sync::Mutex;

    static HEARD: Mutex<Vec<LineEvent>> = Mutex::new(Vec::new());
    fn heard(event: LineEvent) {
        HEARD.lock().unwrap().push(event);
    }
    observe_lines(heard);
    // A start no other test draws for, the observer being the process's.
    const START: u64 = 0x5133_1000;
    let ledger = limited(100);
    let mut holder = ledger.holder();
    assert_eq!(drawn_now(&mut holder, START, 10), Admission::Held);
    assert_eq!(drawn_now(&mut holder, START, 20), Admission::Held);
    holder.release();
    let mut unlimited = Ledger::unlimited().holder();
    assert_eq!(drawn_now(&mut unlimited, START + 1, 5), Admission::Held);
    drop(unlimited);

    let ours: Vec<LineEvent> = HEARD
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.start == at(START) || e.start == at(START + 1))
        .cloned()
        .collect();
    let event =
        |moment, start, charge, drawn| LineEvent { moment, start: at(start), charge, drawn };
    assert_eq!(
        ours,
        [
            event(LineMoment::Admitted, START, 10, Some(10)),
            event(LineMoment::Returned, START, 20, Some(0)),
            event(LineMoment::Admitted, START + 1, 5, None),
            event(LineMoment::Returned, START + 1, 5, None),
        ]
    );
}

/// **A draw begun under one waker and answered under another waits under its
/// key throughout** (`Holder::begin`, `docs/design/decisions.md`, "D281"): a
/// reader's job finds it pending and the runtime polls the same draw on, so
/// a later line waits behind it, never in its place, from the first poll;
/// answered, it is settled into its holder, and a draw dropped unanswered
/// waits for nothing.
#[test]
fn a_draw_handed_on_pending_waits_under_its_key_throughout() {
    let ledger = limited(10);
    let (mut earlier, mut reader, mut later) = (ledger.holder(), ledger.holder(), ledger.holder());
    assert_eq!(drawn_now(&mut earlier, 0, 10), Admission::Held);
    let mut draw = reader.begin(at(5), nonzero(4));
    let found = Pin::new(&mut draw).poll(&mut Context::from_waker(Waker::noop()));
    assert!(found.is_pending(), "the reader's line waits on the earlier one");
    assert_eq!(ledger.waiting(), [at(5)], "its line waits under its key as its job ends");
    // Handed on: the runtime polls the same draw under its own waker.
    let runtime = Woken::new();
    assert!(runtime.poll(Pin::new(&mut draw)).is_pending());
    earlier.release();
    assert_eq!(runtime.times(), 1, "the earlier line's release wakes the runtime's poll");
    // A later line fitting the room waits behind the reader's.
    let behind = Woken::new();
    let mut late = pin!(later.draw(at(9), nonzero(1)));
    assert!(behind.poll(late.as_mut()).is_pending(), "a later line waits behind it");
    let Poll::Ready(admission) = runtime.poll(Pin::new(&mut draw)) else {
        panic!("the reader's line is admitted once the earlier one is done");
    };
    reader.settle(&draw, admission);
    assert_eq!((admission, reader.held(), ledger.drawn()), (Admission::Held, 4, 4));
    assert_eq!(behind.poll(late.as_mut()), Poll::Ready(Admission::Held));

    // Dropped unanswered, it waits for nothing.
    let mut again = reader.begin(at(20), nonzero(10));
    assert!(Pin::new(&mut again).poll(&mut Context::from_waker(Waker::noop())).is_pending());
    assert_eq!(ledger.waiting(), [at(20)]);
    drop(again);
    assert!(ledger.waiting().is_empty(), "a dropped draw's line waits no longer");
}
