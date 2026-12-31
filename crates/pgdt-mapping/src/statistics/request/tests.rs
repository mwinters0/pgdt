use super::*;

/// **A stated group size is a power of two**: every one is taken, and zero
/// and every other size refused, so a size the library holds nests in every
/// size a merge or a density re-read reaches.
#[test]
fn a_group_size_is_a_power_of_two() {
    for shift in 0..64 {
        assert_eq!(RowGroupSize::new(1 << shift).map(RowGroupSize::get), Ok(1 << shift));
    }
    assert_eq!(RowGroupSize::new(0), Err(RowGroupSizeError::Zero));
    for bytes in [3, 1000, 1536, (1 << 20) + 1, u64::MAX] {
        let refused = RowGroupSizeError::NotPowerOfTwo(NonZeroU64::new(bytes).unwrap());
        assert_eq!(RowGroupSize::new(bytes), Err(refused), "{bytes}");
    }
}

/// **A mapping pass records rows where it gathers any table's or checks every field**,
/// and only passes them where it does neither.
#[test]
fn a_pass_records_rows_where_it_gathers_or_checks() {
    use PostgresInvalidValues::{Default, Ignore, Strict};
    for (request, invalid, work) in [
        (StatisticsRequest::DATA, Default, RowWork::Recorded),
        (StatisticsRequest::METADATA, Default, RowWork::Passed),
        (StatisticsRequest::METADATA, Ignore, RowWork::Passed),
        (StatisticsRequest::METADATA, Strict, RowWork::Recorded),
    ] {
        assert_eq!(request.row_work(invalid), work, "{request:?} under {invalid:?}");
    }
}
