use std::time::Duration;

use super::*;

/// **A fixed probe measures and never steers**: whatever a window carried
/// and however long it took, the next is read at the width it was made at.
#[test]
fn a_fixed_probe_answers_its_width_whatever_it_measures() {
    for width in [1usize, 2, 7] {
        let mut probe = Probe::fixed(width, Shape::Rows);
        for (bytes, nanos) in [(0u64, 0u64), (1 << 20, 1), (1, u64::MAX), (u64::MAX, 1 << 30)] {
            let elapsed = Duration::from_nanos(nanos);
            let window = Window { pieces: width, bytes, elapsed, closes: false };
            assert_eq!(probe.window(window), width);
            assert_eq!(probe.width(), width);
        }
    }
}
