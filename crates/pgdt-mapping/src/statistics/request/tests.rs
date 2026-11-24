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
