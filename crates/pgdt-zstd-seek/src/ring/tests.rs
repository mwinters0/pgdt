use super::Ring;

/// Whatever the pushes' sizes, the ring holds the last `cap` bytes in order.
#[test]
fn a_ring_holds_the_last_cap_bytes_in_order() {
    for cap in [0usize, 1, 7, 64] {
        for piece in [1usize, 3, 7, 8, 100] {
            let mut ring = Ring::default();
            ring.reset(cap);
            let mut all = Vec::new();
            for i in 0..40u8 {
                let data: Vec<u8> =
                    (0..piece).map(|j| i.wrapping_mul(31).wrapping_add(j as u8)).collect();
                ring.push(&data);
                all.extend_from_slice(&data);
                let mut held = Vec::new();
                ring.copy_to(&mut held);
                assert_eq!(held, all[all.len().saturating_sub(cap)..], "cap {cap}, piece {piece}");
                assert_eq!(ring.len(), held.len());
            }
        }
    }
}
