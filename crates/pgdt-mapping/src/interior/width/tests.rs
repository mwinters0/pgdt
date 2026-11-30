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
/// at, in order, and what it keeps**, each window read at the rate `rate`
/// answers for its width, the block's opening window first: each width once,
/// however many windows it read.
fn climb(entered: Kept, ceiling: usize, rate: impl Fn(usize) -> f64) -> (Vec<usize>, Kept) {
    let mut climb = Climb::entered(entered, ceiling);
    let mut widths = vec![climb.width()];
    // Far more windows than any climb needs, so it settles inside the block.
    for _ in 0..200 {
        let width = climb.window(&steady(climb.width(), rate(climb.width())));
        if widths.last() != Some(&width) {
            widths.push(width);
        }
    }
    assert_eq!(climb.width(), climb.kept().width, "settled at the width kept");
    (widths, climb.kept())
}

/// [`climb`] entered at `entered` beating nothing narrower, answering the
/// width kept.
fn climbed(entered: usize, ceiling: usize, rate: impl Fn(usize) -> f64) -> (Vec<usize>, usize) {
    let (widths, kept) = climb(Kept::unset(entered), ceiling, rate);
    (widths, kept.width)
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
/// the width carried kept where the narrower loses — here a width beating
/// nothing narrower, whose step narrower is half it.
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
    // A carried width past the ceiling is read at it, set against half it
    // unless what it carried was set against less.
    assert_eq!(Climb::entered(Kept::unset(24), 8).kept(), Kept { width: 8, against: 4 });
    assert_eq!(Climb::entered(Kept { width: 16, against: 2 }, 8).kept().against, 2);
}

/// **What a climb keeps is a width and the width it was set against**: the
/// one before it after a step past the margin, two before it after a
/// pass-through, a ceiling no doubling lands on set against the width kept
/// under it.
#[test]
fn a_kept_width_carries_the_width_it_was_set_against() {
    let cpu = |width: usize| 100.0 * width as f64;
    assert_eq!(climb(Kept::unset(1), 8, cpu).1, Kept { width: 8, against: 4 });
    assert_eq!(climb(Kept::unset(1), 6, cpu).1, Kept { width: 6, against: 4 });
    let sata = |width: usize| match width {
        1 => 100.0,
        2 => 115.0,
        _ => 250.0,
    };
    assert_eq!(climb(Kept::unset(1), 8, sata).1, Kept { width: 4, against: 1 });
    // Nothing kept wider and nothing narrower: what it was entered at.
    let knee = |width: usize| if width >= 4 { 200.0 } else { 100.0 };
    let carried = Kept { width: 4, against: 1 };
    assert_eq!(climb(carried, 16, knee), (vec![4, 8, 16, 1, 4], carried));
}

/// **The step narrower is the width the one entered at was set against**,
/// kept at no loss, and a step narrower kept beats nothing narrower, so its
/// own is half it.
#[test]
fn the_step_narrower_is_the_width_the_kept_one_was_set_against() {
    // A width kept by passing through steps down a quarter.
    let (widths, kept) = climb(Kept { width: 4, against: 1 }, 16, |_| 100.0);
    assert_eq!((widths, kept), (vec![4, 8, 16, 1], Kept { width: 1, against: 0 }));
    // One kept past the margin, a half.
    let (widths, kept) = climb(Kept { width: 8, against: 4 }, 8, |_| 100.0);
    assert_eq!((widths, kept), (vec![8, 4], Kept { width: 4, against: 2 }));
}

/// **Two steps each gaining under the margin keep the width a pass-through
/// reached, read narrower noisily**: on 1:100, 2:118, 4:140 under a ceiling
/// of four, four is kept against one, which no read inside the margin's
/// noise brings to no loss; set against its half, as a width beating
/// nothing narrower is, a read of two a fifth fast keeps two.
#[test]
fn two_steps_under_the_margin_keep_their_width_through_a_noisy_step_down() {
    let curve = |width: usize| match width {
        1 => 100.0,
        2 => 118.0,
        _ => 140.0,
    };
    let (widths, kept) = climb(Kept::unset(1), 4, curve);
    assert_eq!((widths, kept), (vec![1, 2, 4], Kept { width: 4, against: 1 }));
    let noisy = |width: usize| if width < 4 { curve(width) * 1.25 } else { curve(width) };
    assert_eq!(climb(kept, 4, noisy), (vec![4, 1, 4], kept));
    assert_eq!(climb(Kept::unset(4), 4, noisy).1.width, 2);
}

/// Each window of one block read under `width`'s probe for `shape` at the
/// rate `rate` answers for its width, the opening window first and a closing
/// one last: the widths it read at, each once.
fn block(
    width: &Width,
    source: &dyn ByteRangeSource,
    shape: Shape,
    rate: impl Fn(usize) -> f64,
) -> Vec<usize> {
    let mut probe = width.probe(source, 4, shape);
    let mut widths = vec![probe.width()];
    for _ in 0..200 {
        let next = probe.window(steady(probe.width(), rate(probe.width())));
        if widths.last() != Some(&next) {
            widths.push(next);
        }
    }
    probe.window(Window { closes: true, ..steady(probe.width(), 1.0) });
    widths
}

/// A one-byte local file, for a probe to park readers on.
fn one_byte() -> (tempfile::TempDir, pgdt_io::LocalFileSource) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe");
    std::fs::write(&path, b"\n").unwrap();
    let source = pgdt_io::LocalFileSource::open(&path).unwrap();
    (dir, source)
}

/// **A pass of many blocks keeps the width a pass-through reached**: each
/// block after the first entered at four, its step down to one read a
/// quarter fast and lost, so the pass holds four to its end.
#[test]
fn a_pass_of_many_blocks_keeps_the_width_a_pass_through_reached() {
    let curve = |width: usize| match width {
        1 => 100.0,
        2 => 118.0,
        _ => 140.0,
    };
    let noisy = |width: usize| if width < 4 { curve(width) * 1.25 } else { curve(width) };
    let width = Width { probes: true, carried: Mutex::new([Kept::unset(1); 2]) };
    let (_dir, source) = one_byte();
    assert_eq!(block(&width, &source, Shape::Run, curve), vec![1, 2, 4]);
    for _ in 0..50 {
        assert_eq!(block(&width, &source, Shape::Run, noisy), vec![4, 1, 4]);
    }
    assert_eq!(width.carried(Shape::Run), Kept { width: 4, against: 1 });
}

/// **Each shape is entered at what its own last block kept**: a `COPY`
/// block's CPU-bound curve and a run's device-bound one, alternating, each
/// block entered at its shape's width and none walked by the other's.
#[test]
fn each_shape_enters_at_its_own_shapes_width() {
    let cpu = |width: usize| 100.0 * width as f64;
    let device = |width: usize| 100.0 / width as f64;
    let width = Width { probes: true, carried: Mutex::new([Kept::unset(1); 2]) };
    let (_dir, source) = one_byte();
    assert_eq!(block(&width, &source, Shape::Rows, cpu), vec![1, 2, 4]);
    assert_eq!(block(&width, &source, Shape::Run, device), vec![1, 2, 1]);
    for _ in 0..3 {
        assert_eq!(block(&width, &source, Shape::Rows, cpu), vec![4, 2, 4]);
        assert_eq!(block(&width, &source, Shape::Run, device), vec![1, 2, 1]);
    }
    assert_eq!(width.carried(Shape::Rows), Kept { width: 4, against: 2 });
    assert_eq!(width.carried(Shape::Run), Kept { width: 1, against: 0 });
}

/// **A rate is read over [`PROBE_SPAN`] steady windows**: the opening
/// window, a closing one and one the file's end cut short count for
/// nothing, so the width changes only at the span's last steady window.
#[test]
fn a_rate_is_read_over_the_steady_windows_alone() {
    let mut climb = Climb::entered(Kept::unset(2), 8);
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
    assert_eq!(climb.kept().width, 2, "the step wider read only three steady windows");
}

/// **A block ending mid-step carries the width kept**, not the step's: a
/// pass's probe answers the climb's width and stores what it kept.
#[test]
fn a_block_ending_mid_step_carries_the_width_kept() {
    let width = Width { probes: true, carried: Mutex::new([Kept::unset(2); 2]) };
    let (_dir, source) = one_byte();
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
    assert_eq!(width.carried(Shape::Rows), Kept::unset(2));
    assert_eq!(width.carried(Shape::Run), Kept::unset(2), "a run's untouched");

    let fixed = Width::fixed();
    let mut probe = fixed.probe(&source, 8, Shape::Run);
    assert_eq!(probe.width(), 8, "a fixed pass reads at its ceiling");
    assert!(probe.parked.is_empty());
    assert_eq!(probe.window(steady(8, 1.0)), 8);
}
