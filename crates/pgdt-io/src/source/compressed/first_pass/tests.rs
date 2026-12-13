use crate::test_support::ParkCounting;

use super::*;

/// **A park announced during the pass reaches the indexed source**: the
/// pass keeps the count of readers parked and replays it at the hand-over,
/// as it does every read loop's hint but the run's floor, which the codec's
/// pass alone hears (`docs/design/decisions.md`, "D162").
#[test]
fn the_readers_parked_during_the_pass_are_replayed_on_the_indexed_source() {
    let hints = Hints { parked: 2, ..Hints::default() };
    let done = ParkCounting::default();
    hints.replay(&done);
    assert_eq!(done.parked(), 2, "each reader parked at the hand-over, once");
}
