use super::*;

#[test]
fn a_share_reads_back_as_it_is_said() {
    for (points, said) in [
        (0, "none"),
        (1, "0.01%"),
        (50, "0.5%"),
        (100, "1%"),
        (250, "2.5%"),
        (1_205, "12.05%"),
        (1_500, "15%"),
        (123_400, "1234%"),
    ] {
        let budget = CheckpointBudget::basis_points(points);
        assert_eq!(budget.to_string(), said);
        assert_eq!(said.parse(), Ok(budget));
    }
    assert_eq!("0%".parse(), Ok(CheckpointBudget::NONE));
    for refused in ["", "15", "%", ".5%", "5.%", "-5%", "+5%", "1.234%", "None", "99999999999%"] {
        let why = refused.parse::<CheckpointBudget>().unwrap_err();
        assert!(why.contains("`none`"), "{refused}: {why}");
    }
}

/// What is left is of the bytes passed, and never below nothing: a window
/// placed within its room can leave none only once another is owed.
#[test]
fn the_room_is_the_share_of_what_was_passed_less_what_is_stored() {
    let mut spend = WindowSpend::none_of(CheckpointBudget::percent(10));
    assert_eq!([0, 9, 10, 1_000].map(|passed| spend.room(passed)), [0, 0, 1, 100]);
    spend.stored = 60;
    assert_eq!([500, 600, 1_000].map(|passed| spend.room(passed)), [0, 0, 40]);
    assert_eq!(WindowSpend::none_of(CheckpointBudget::NONE).room(u64::MAX), 0);
    let widest = CheckpointBudget::basis_points(u32::MAX);
    assert_eq!(WindowSpend::none_of(widest).room(u64::MAX), u64::MAX);
}
