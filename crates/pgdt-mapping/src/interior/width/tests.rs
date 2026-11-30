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

/// A steady window at `width`, read at `rate` bytes a microsecond.
fn steady(width: usize, rate: f64) -> Window {
    let bytes = 1 << 20;
    let elapsed = Duration::from_nanos((bytes as f64 * 1000.0 / rate) as u64);
    Window { pieces: width, bytes, elapsed, closes: false }
}

/// **The widths a climb entered at `entered` under `ceiling` reads one block
/// at, in order, and the width it keeps**, each window read at the rate
/// `rate` answers for its width, the block's opening window first: each
/// width once, however many windows it read.
fn climbed(entered: usize, ceiling: usize, rate: impl Fn(usize) -> f64) -> (Vec<usize>, usize) {
    let mut climb = Climb::entered(entered, ceiling);
    let mut widths = vec![climb.width()];
    // Far more windows than any climb needs, so it settles inside the block.
    for _ in 0..200 {
        let width = climb.window(&steady(climb.width(), rate(climb.width())));
        if widths.last() != Some(&width) {
            widths.push(width);
        }
    }
    assert_eq!(climb.width(), climb.kept(), "settled at the width kept");
    (widths, climb.kept())
}

/// **A device-bound read settles at one**: no wider width reads faster, so
/// the first step is a loss and none is passed through.
#[test]
fn a_device_bound_read_settles_at_one() {
    assert_eq!(climbed(1, 8, |width| 100.0 / width as f64), (vec![1, 2, 1], 1));
    // A flat one passes the step to two through, as no loss, and the next
    // short of the margin over one settles it there.
    assert_eq!(climbed(1, 8, |_| 100.0), (vec![1, 2, 4, 1], 1));
}

/// **A CPU-bound read widens to the ceiling**, each doubling past the margin.
#[test]
fn a_cpu_bound_read_widens_to_the_ceiling() {
    assert_eq!(climbed(1, 8, |width| 100.0 * width as f64), (vec![1, 2, 4, 8], 8));
    // A ceiling no doubling lands on is a step of its own.
    assert_eq!(climbed(1, 6, |width| 100.0 * width as f64), (vec![1, 2, 4, 6], 6));
}

/// **A step under the margin that is no loss is passed through once**, the
/// next set against the width kept: gaining under the margin at two and past
/// it at four settles at four, as the SATA SSD's cold run reads (`parallel-scan-throughput`); the same
/// gain at two with none past it settles at one.
#[test]
fn a_step_under_the_margin_is_passed_through_once() {
    let sata = |width: usize| match width {
        1 => 100.0,
        2 => 115.0,
        _ => 250.0,
    };
    assert_eq!(climbed(1, 8, sata), (vec![1, 2, 4, 8, 4], 4));
    let flat = |width: usize| if width == 1 { 100.0 } else { 115.0 };
    assert_eq!(climbed(1, 8, flat), (vec![1, 2, 4, 1], 1));
    // Two steps under the margin in a row are not both passed through, even
    // where a third would pass it.
    let late = |width: usize| match width {
        1 => 100.0,
        2 => 110.0,
        4 => 120.0,
        _ => 400.0,
    };
    assert_eq!(climbed(1, 8, late), (vec![1, 2, 4, 1], 1));
}

/// **Each step is set against the width kept**: past the margin over one at
/// two, and under it over two at four, settles at two, the warm `COPY`
/// column's shape.
#[test]
fn each_step_is_set_against_the_width_kept() {
    let warm = |width: usize| match width {
        1 => 100.0,
        2 => 147.0,
        _ => 130.0,
    };
    assert_eq!(climbed(1, 8, warm), (vec![1, 2, 4, 2], 2));
}

/// **A block entered at a carried width probes a step either way**: wider
/// kept past the margin and climbing on, narrower kept where it is no loss,
/// the width carried kept where the narrower loses.
#[test]
fn a_carried_width_is_probed_a_step_either_way() {
    assert_eq!(climbed(4, 16, |width| 100.0 * width as f64), (vec![4, 8, 16], 16));
    // No wider step kept, one passed through: the narrower reads as fast, so
    // it is kept, a step.
    assert_eq!(climbed(4, 16, |_| 100.0), (vec![4, 8, 16, 2], 2));
    // The narrower loses: the width carried stands.
    let knee = |width: usize| if width >= 4 { 200.0 } else { 100.0 };
    assert_eq!(climbed(4, 16, knee), (vec![4, 8, 16, 2, 4], 4));
    // A wider step lost is not passed through.
    let peak = |width: usize| if width == 4 { 200.0 } else { 100.0 };
    assert_eq!(climbed(4, 16, peak), (vec![4, 8, 2, 4], 4));
    // At the ceiling there is no wider step to read.
    assert_eq!(climbed(8, 8, |_| 100.0), (vec![8, 4], 4));
    // Entered at one, there is no narrower.
    assert_eq!(climbed(1, 1, |_| 100.0), (vec![1], 1));
    // A carried width past the ceiling is read at it.
    assert_eq!(Climb::entered(24, 8).width(), 8);
}

/// **A rate is read over [`PROBE_SPAN`] steady windows**: the opening
/// window, a closing one and one the file's end cut short count for
/// nothing, so the width changes only at the span's last steady window.
#[test]
fn a_rate_is_read_over_the_steady_windows_alone() {
    let mut climb = Climb::entered(2, 8);
    // The opening window reads slow and counts for nothing.
    assert_eq!(climb.window(&steady(2, 1.0)), 2);
    for _ in 1..PROBE_SPAN {
        assert_eq!(climb.window(&steady(2, 100.0)), 2);
    }
    let short = Window { pieces: 1, ..steady(2, 1.0) };
    assert_eq!(climb.window(&short), 2, "cut short by the file's end");
    assert_eq!(climb.window(&steady(2, 100.0)), 4, "the span's last steady window");
    for _ in 1..PROBE_SPAN {
        assert_eq!(climb.window(&steady(4, 1000.0)), 4);
    }
    let closing = Window { closes: true, ..steady(4, 1.0) };
    assert_eq!(climb.window(&closing), 4);
    assert_eq!(climb.kept(), 2, "the step wider read only three steady windows");
}

/// **A block ending mid-step carries the width kept**, not the step's: a
/// pass's probe answers the climb's width and stores what it kept.
#[test]
fn a_block_ending_mid_step_carries_the_width_kept() {
    let width = Width { probes: true, carried: AtomicUsize::new(2) };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe");
    std::fs::write(&path, b"\n").unwrap();
    let source = pgdt_io::LocalFileSource::open(&path).unwrap();
    let mut probe = width.probe(&source, 8, Shape::Rows);
    assert_eq!(probe.parked.len(), 6, "the readers above the width parked");
    assert_eq!(probe.width(), 2, "entered at the width carried");
    probe.window(steady(2, 1.0));
    for _ in 0..PROBE_SPAN {
        probe.window(steady(2, 100.0));
    }
    assert_eq!(probe.width(), 4, "a step wider");
    assert_eq!(probe.parked.len(), 4);
    probe.window(steady(4, 1000.0));
    drop(probe);
    assert_eq!(width.carried.load(Ordering::Relaxed), 2);

    let fixed = Width::fixed();
    let mut probe = fixed.probe(&source, 8, Shape::Run);
    assert_eq!(probe.width(), 8, "a fixed pass reads at its ceiling");
    assert!(probe.parked.is_empty());
    assert_eq!(probe.window(steady(8, 1.0)), 8);
}
