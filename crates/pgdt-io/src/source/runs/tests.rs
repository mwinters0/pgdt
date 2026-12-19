use std::cell::Cell;

use super::*;

const MIB: usize = 1 << 20;

/// What `seats` answers: the readers still reading, the bytes the runs may
/// hold together, and the largest of their budgets.
fn seated(seats: &Seats) -> (usize, usize, usize) {
    (seats.reading(), seats.bytes(), seats.largest())
}

/// **Runs reading at once are summed, each once however many of its readers
/// are registered, and the largest budget is one run's** (`docs/design/decisions.md`,
/// "D324"): a run ends with its last registration, the readers left are the
/// other's, and with no run the budget is the default's and no reader reads.
/// What is sized by them is settled only where a run begins or ends.
#[test]
fn runs_reading_at_once_are_summed_and_each_counted_once() {
    let default = DEFAULT_MEMORY_BUDGET as usize;
    let seats = Seats::default();
    let settled = Cell::new(0);
    let hear = |run, reading| seats.hear(run, reading, || settled.set(settled.get() + 1));
    assert_eq!(seated(&seats), (0, default, default), "no run");
    assert_eq!(seats.depth(), POOL_DEPTH);

    let wide = ReadingRun::new(Parallelism::workers(8, 64 << 20));
    let narrow = ReadingRun::new(Parallelism::workers(3, 10 << 20));
    hear(wide, true);
    hear(wide, true);
    assert_eq!(seated(&seats), (8, 64 * MIB, 64 * MIB), "two readers of one run");
    hear(narrow, true);
    assert_eq!(seated(&seats), (11, 74 * MIB, 64 * MIB), "two runs");
    assert_eq!((seats.depth(), settled.get()), (11, 2));

    hear(wide, false);
    assert_eq!((seats.reading(), settled.get()), (11, 2), "a reader of it still reads");
    hear(wide, false);
    assert_eq!(seated(&seats), (3, 10 * MIB, 10 * MIB), "the run left");
    hear(wide, false);
    assert_eq!((seats.reading(), settled.get()), (3, 3), "an end past every beginning");
    hear(narrow, false);
    assert_eq!(seated(&seats), (0, default, default), "none left");
}

/// **Two runs of one arrangement are two**, and one stating no bytes may hold
/// the default's.
#[test]
fn two_runs_of_one_arrangement_are_two() {
    let default = DEFAULT_MEMORY_BUDGET as usize;
    let seats = Seats::default();
    for _ in 0..2 {
        seats.hear(ReadingRun::new(Parallelism::default()), true, || ());
    }
    assert_eq!(seated(&seats), (2, 2 * default, default));
}

/// A parked reader comes off the readers of every run together, one at least
/// reading while any run is, and none once none is, whoever is parked.
#[test]
fn a_parked_reader_comes_off_the_readers_of_every_run() {
    let seats = Seats::default();
    let runs = [2, 3].map(|jobs| ReadingRun::new(Parallelism::workers(jobs, 1 << 20)));
    runs.iter().for_each(|&run| seats.hear(run, true, || ()));
    seats.park(true, || ());
    assert_eq!(seats.reading(), 4);
    (0..9).for_each(|_| seats.park(true, || ()));
    assert_eq!(seats.reading(), 1);
    runs.iter().for_each(|&run| seats.hear(run, false, || ()));
    assert_eq!(seats.reading(), 0);
}
