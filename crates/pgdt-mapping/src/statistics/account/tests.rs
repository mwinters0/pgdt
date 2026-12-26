use super::*;
use pgdt_io::{Allowance, Arrangement, ArrangementRequest};

/// **The account's total is the statistics' draw on the run's ledger**: its
/// first update replaces the `held` the arrangement opened the draw at —
/// what the cache handed the pass, which the account loads — and every later
/// one moves it, a charge retained or released included.
#[test]
fn the_account_draws_its_total_on_its_ledger() {
    let request =
        ArrangementRequest { statistics: 300, ..ArrangementRequest::recommended(1, None) };
    let arrangement = Arrangement::resolve(&Allowance::Stated(1 << 30), request).unwrap();
    let ledger = arrangement.ledger();
    assert_eq!(ledger.statistics(), 300, "the draw opens at what is held");
    let allowance = arrangement.statistics_allowance();
    let account = Arc::new(StatisticsAccount::charging(allowance, ledger.clone()));
    account.apply(&[(Term::Loaded, 300)]);
    assert_eq!(ledger.statistics(), 300, "loaded, the same bytes");
    {
        let mut charge = Charge::new(Arc::clone(&account), Term::Gathering);
        charge.set(1000, 24);
        assert_eq!(ledger.statistics(), 1324);
        charge.retain(400);
        assert_eq!(ledger.statistics(), 700);
    }
    account.apply(&[(Term::Loaded, -300)]);
    assert_eq!(ledger.statistics(), 400, "a back-fill's replaced block leaves it");
    assert_eq!(ledger.drawn(), 400, "no line draws");
}

/// **What is in flight is carried apart, and taken back**: growth charged
/// ahead while its allocation runs, what a release frees while it frees it,
/// and neither once each has returned. The total carries both until then.
#[test]
fn what_is_in_flight_is_carried_until_it_lands() {
    let account = Arc::new(StatisticsAccount::default());
    let read = || {
        let state = account.lock();
        (state.terms.iter().sum::<u64>(), state.ahead, state.freeing)
    };
    let mut charge = Charge::new(Arc::clone(&account), Term::Gathering);
    charge.set(1000, 24);
    charge.ahead((0, 200), (0, 100), || assert_eq!(read(), (1224, 200, 0), "growing"));
    assert_eq!(read(), (1124, 0, 0), "grown, the smaller table freed");
    charge.release(|| assert_eq!(read(), (1124, 0, 1124), "freeing"));
    assert_eq!(read(), (0, 0, 0), "freed");
}
