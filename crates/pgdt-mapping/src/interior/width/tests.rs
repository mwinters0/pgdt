use std::time::Duration;

use super::*;

/// **A fixed probe measures and never steers**: whatever a lap carried
/// and however long it took, the next is read at the width it was made at.
#[test]
fn a_fixed_probe_answers_its_width_whatever_it_measures() {
    for width in [1usize, 2, 7] {
        let mut probe = Probe::fixed(width, Shape::Rows);
        for (bytes, nanos) in [(0u64, 0u64), (1 << 20, 1), (1, u64::MAX), (u64::MAX, 1 << 30)] {
            let elapsed = Duration::from_nanos(nanos);
            let lap = Lap { pieces: width, bytes, elapsed, closes: false };
            assert_eq!(probe.lap(lap, 0), width);
            assert_eq!(probe.width(), width);
        }
    }
}

/// A steady lap at `width`, read at `rate` bytes a microsecond.
fn steady(width: usize, rate: f64) -> Lap {
    let bytes = 1 << 20;
    let elapsed = Duration::from_nanos((bytes as f64 * 1000.0 / rate) as u64);
    Lap { pieces: width, bytes, elapsed, closes: false }
}

/// A ladder of `rungs`, one first, each wider than the one under it.
fn ladder(rungs: &[usize]) -> Ladder {
    assert_eq!(rungs.first(), Some(&1), "a ladder's foot is one");
    let mut ladder = Ladder::new();
    for &rung in &rungs[1..] {
        ladder.push(rung);
    }
    ladder
}

/// The ladder of doublings from one to `width`, each beating the one under
/// it past the margin.
fn doublings(width: usize) -> Ladder {
    let rungs: Vec<usize> = std::iter::successors(Some(1), |rung| Some(rung * 2))
        .take_while(|rung| *rung <= width)
        .collect();
    ladder(&rungs)
}

/// **The widths a climb entered at `entered` under `ceiling` reads one block
/// at, in order, and what it keeps**, each lap read at the rate `rate`
/// answers for its width, the block's opening lap first: each width once
/// a stretch, however many laps it read.
fn climb(entered: &Ladder, ceiling: usize, rate: impl Fn(usize) -> f64) -> (Vec<usize>, Ladder) {
    let mut climb = Climb::entered(entered, ceiling);
    let mut widths = vec![climb.width()];
    // Far more laps than any climb needs, so it settles inside the block.
    for _ in 0..200 {
        let width = climb.lap(&steady(climb.width(), rate(climb.width())));
        if widths.last() != Some(&width) {
            widths.push(width);
        }
    }
    assert_eq!(climb.width(), climb.kept().width(), "settled at the width kept");
    (widths, climb.kept().clone())
}

/// [`climb`] entered at the top of [`doublings`] to `entered`, answering the
/// width kept.
fn climbed(entered: usize, ceiling: usize, rate: impl Fn(usize) -> f64) -> (Vec<usize>, usize) {
    let (widths, kept) = climb(&doublings(entered), ceiling, rate);
    (widths, kept.width())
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
/// the width carried kept where the narrower loses — here a width standing on
/// its half.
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
}

/// **A width kept is pushed on the rung it beat**: the width before it after
/// a step past the margin, two steps under it after a pass-through, a ceiling
/// no doubling lands on on the width kept under it.
#[test]
fn a_kept_width_is_pushed_on_the_rung_it_beat() {
    let cpu = |width: usize| 100.0 * width as f64;
    assert_eq!(climb(&Ladder::new(), 8, cpu).1, ladder(&[1, 2, 4, 8]));
    assert_eq!(climb(&Ladder::new(), 6, cpu).1, ladder(&[1, 2, 4, 6]));
    let sata = |width: usize| match width {
        1 => 100.0,
        2 => 115.0,
        _ => 250.0,
    };
    assert_eq!(climb(&Ladder::new(), 8, sata).1, ladder(&[1, 4]));
    // Nothing kept wider and nothing narrower: what it was entered at.
    let knee = |width: usize| if width >= 4 { 200.0 } else { 100.0 };
    let carried = ladder(&[1, 4]);
    assert_eq!(climb(&carried, 16, knee), (vec![4, 8, 16, 1, 4], carried));
}

/// **The step narrower is the rung under the width entered at**, kept at no
/// loss and popped to, so the width kept stands on the rung it beat in turn,
/// never on half it.
#[test]
fn the_step_narrower_is_the_rung_under_the_width_entered_at() {
    // A width kept by passing through steps down to the width it beat.
    let (widths, kept) = climb(&ladder(&[1, 4]), 16, |_| 100.0);
    assert_eq!((widths, kept), (vec![4, 8, 16, 1], Ladder::new()));
    let (widths, kept) = climb(&doublings(8), 8, |_| 100.0);
    assert_eq!((widths, kept), (vec![8, 4], doublings(4)));
    // Four, popped to, steps down to one, the rung it beat, not two.
    let (widths, kept) = climb(&ladder(&[1, 4, 8]), 8, |_| 100.0);
    assert_eq!((widths, kept.clone()), (vec![8, 4], ladder(&[1, 4])));
    assert_eq!(climb(&kept, 8, |_| 100.0), (vec![4, 8, 1], Ladder::new()));
}

/// **Two steps each gaining under the margin keep the width a pass-through
/// reached, read narrower noisily**: on 1:100, 2:118, 4:140 under a ceiling
/// of four, four is kept on one, which no read inside the margin's noise
/// brings to no loss; standing on its half, as a width kept by a step past
/// the margin does, a read of two a quarter fast keeps two.
#[test]
fn two_steps_under_the_margin_keep_their_width_through_a_noisy_step_down() {
    let curve = |width: usize| match width {
        1 => 100.0,
        2 => 118.0,
        _ => 140.0,
    };
    let (widths, kept) = climb(&Ladder::new(), 4, curve);
    assert_eq!((widths, kept.clone()), (vec![1, 2, 4], ladder(&[1, 4])));
    let noisy = |width: usize| if width < 4 { curve(width) * 1.25 } else { curve(width) };
    assert_eq!(climb(&kept, 4, noisy), (vec![4, 1, 4], kept));
    assert_eq!(climb(&doublings(4), 4, noisy).1.width(), 2);
}

/// **A ceiling under the ladder's top enters at its widest rung under it**,
/// the rungs above dropped, so every width carried was read; its step wider
/// at most the ceiling.
#[test]
fn a_ceiling_under_the_ladders_top_enters_at_the_widest_rung_under_it() {
    let carried = ladder(&[1, 2, 4, 8, 16]);
    assert_eq!(Climb::entered(&carried, 6).kept(), &doublings(4));
    assert_eq!(Climb::entered(&carried, 6).width(), 4);
    assert_eq!(Climb::entered(&ladder(&[1, 4]), 3).kept(), &Ladder::new());
    assert_eq!(Climb::entered(&carried, 16).kept(), &carried);
    let cpu = |width: usize| 100.0 * width as f64;
    assert_eq!(climb(&carried, 6, cpu), (vec![4, 6], ladder(&[1, 2, 4, 6])));
    assert_eq!(climb(&ladder(&[1, 4]), 3, cpu), (vec![1, 2, 3], ladder(&[1, 2, 3])));
}

/// Each lap of one block read under `width`'s probe for `shape`, at most
/// `ceiling` wide, at the rate `rate` answers for its width, the opening
/// lap first and a closing one last: the widths it read at, each once.
fn block(
    width: &Width,
    source: &OwnedSource,
    shape: Shape,
    ceiling: usize,
    rate: impl Fn(usize) -> f64,
) -> Vec<usize> {
    let mut probe = width.probe(source, ceiling, (shape, Under::Climb));
    let mut widths = vec![probe.width()];
    for _ in 0..200 {
        let next = probe.lap(steady(probe.width(), rate(probe.width())), 0);
        if widths.last() != Some(&next) {
            widths.push(next);
        }
    }
    probe.lap(Lap { closes: true, ..steady(probe.width(), 1.0) }, 0);
    widths
}

/// A one-byte local file, for a probe to park readers on.
fn one_byte() -> (tempfile::TempDir, OwnedSource) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe");
    std::fs::write(&path, b"\n").unwrap();
    let source = pgdt_io::LocalFileSource::open(&path).unwrap();
    (dir, source.into())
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
    let width = Width { ceiling: true, ..Width::fixed() };
    let (_dir, source) = one_byte();
    assert_eq!(block(&width, &source, Shape::Run, 4, curve), vec![1, 2, 4]);
    for _ in 0..50 {
        assert_eq!(block(&width, &source, Shape::Run, 4, noisy), vec![4, 1, 4]);
    }
    assert_eq!(width.carried(Shape::Run), ladder(&[1, 4]));
}

/// **A step narrower kept stands on the rung it beat**: a run's first block
/// passes two through and keeps four on one and eight on four; the next
/// reads eight no faster than four and steps down to four; the one after
/// loses its step wider and steps down to one, the rung four beat, not two,
/// which loses, so four stands.
#[test]
fn a_step_narrower_kept_stands_on_the_rung_it_beat() {
    let first = |width: usize| match width {
        1 => 100.0,
        2 => 115.0,
        4 => 250.0,
        _ => 400.0,
    };
    let after = |width: usize| if width == 8 { 240.0 } else { first(width) };
    let width = Width { ceiling: true, ..Width::fixed() };
    let (_dir, source) = one_byte();
    assert_eq!(block(&width, &source, Shape::Run, 8, first), vec![1, 2, 4, 8]);
    assert_eq!(width.carried(Shape::Run), ladder(&[1, 4, 8]));
    assert_eq!(block(&width, &source, Shape::Run, 8, after), vec![8, 4]);
    assert_eq!(width.carried(Shape::Run), ladder(&[1, 4]));
    for _ in 0..3 {
        assert_eq!(block(&width, &source, Shape::Run, 8, after), vec![4, 8, 1, 4]);
    }
    assert_eq!(width.carried(Shape::Run), ladder(&[1, 4]));
}

/// **A pass whose ceiling falls under its ladder's top** enters the next
/// block at the widest rung under it, the ceiling its step wider, and keeps
/// what that block reads.
#[test]
fn a_falling_ceiling_enters_at_the_widest_rung_under_it() {
    let cpu = |width: usize| 100.0 * width as f64;
    let width = Width { ceiling: true, ..Width::fixed() };
    let (_dir, source) = one_byte();
    assert_eq!(block(&width, &source, Shape::Rows, 8, cpu), vec![1, 2, 4, 8]);
    assert_eq!(block(&width, &source, Shape::Rows, 6, cpu), vec![4, 6]);
    assert_eq!(width.carried(Shape::Rows), ladder(&[1, 2, 4, 6]));
    assert_eq!(block(&width, &source, Shape::Rows, 3, cpu), vec![2, 3]);
    assert_eq!(width.carried(Shape::Rows), ladder(&[1, 2, 3]));
}

/// **Each shape is entered at what its own last block kept**: a `COPY`
/// block's CPU-bound curve and a run's device-bound one, alternating, each
/// block entered at its shape's width and none walked by the other's.
#[test]
fn each_shape_enters_at_its_own_shapes_width() {
    let cpu = |width: usize| 100.0 * width as f64;
    let device = |width: usize| 100.0 / width as f64;
    let width = Width { ceiling: true, ..Width::fixed() };
    let (_dir, source) = one_byte();
    assert_eq!(block(&width, &source, Shape::Rows, 4, cpu), vec![1, 2, 4]);
    assert_eq!(block(&width, &source, Shape::Run, 4, device), vec![1, 2, 1]);
    for _ in 0..3 {
        assert_eq!(block(&width, &source, Shape::Rows, 4, cpu), vec![4, 2, 4]);
        assert_eq!(block(&width, &source, Shape::Run, 4, device), vec![1, 2, 1]);
    }
    assert_eq!(width.carried(Shape::Rows), doublings(4));
    assert_eq!(width.carried(Shape::Run), Ladder::new());
}

/// **A rate is read over [`PROBE_SPAN`] steady laps**: the first lap
/// read at a width — the block's opening one or a step's — a closing one and
/// one the file's end cut short count for nothing, so the width changes only
/// at the span's last steady lap.
#[test]
fn a_rate_is_read_over_the_steady_laps_alone() {
    let mut climb = Climb::entered(&doublings(2), 8);
    // The opening lap reads slow and counts for nothing.
    assert_eq!(climb.lap(&steady(2, 1.0)), 2);
    for _ in 1..PROBE_SPAN {
        assert_eq!(climb.lap(&steady(2, 100.0)), 2);
    }
    let short = Lap { pieces: 1, ..steady(2, 1.0) };
    assert_eq!(climb.lap(&short), 2, "cut short by the file's end");
    assert_eq!(climb.lap(&steady(2, 100.0)), 4, "the span's last steady lap");
    // So does the step's first, read slow.
    assert_eq!(climb.lap(&steady(4, 1.0)), 4);
    for _ in 1..PROBE_SPAN {
        assert_eq!(climb.lap(&steady(4, 1000.0)), 4);
    }
    let closing = Lap { closes: true, ..steady(4, 1.0) };
    assert_eq!(climb.lap(&closing), 4);
    assert_eq!(climb.kept().width(), 2, "the step wider read only three steady laps");
}

/// **A step is judged on the steady laps after its first**: a step wider
/// and a step narrower each opening slow are kept on the rates after it, a
/// pass's opening read alike.
#[test]
fn a_steps_slow_first_lap_does_not_judge_it() {
    let mut climb = Climb::entered(&doublings(2), 8);
    assert_eq!(climb.lap(&steady(2, 1.0)), 2);
    for _ in 0..PROBE_SPAN {
        climb.lap(&steady(2, 100.0));
    }
    assert_eq!(climb.width(), 4);
    assert_eq!(climb.lap(&steady(4, 1.0)), 4, "the step's first lap, slow");
    for _ in 0..PROBE_SPAN {
        climb.lap(&steady(4, 200.0));
    }
    assert_eq!((climb.width(), climb.kept().width()), (8, 4), "four kept, past the margin");

    let mut climb = Climb::entered(&doublings(4), 4);
    for rate in std::iter::once(1.0).chain([100.0; PROBE_SPAN]) {
        climb.lap(&steady(4, rate));
    }
    assert_eq!(climb.width(), 2, "no wider step under the ceiling");
    assert_eq!(climb.lap(&steady(2, 1.0)), 2, "the step's first lap, slow");
    for _ in 0..PROBE_SPAN {
        climb.lap(&steady(2, 100.0));
    }
    assert_eq!((climb.width(), climb.kept()), (2, &doublings(2)), "two kept, as fast");
}

/// **A block ending mid-step carries the width kept**, not the step's: a
/// pass's probe answers the climb's width and stores what it kept.
#[test]
fn a_block_ending_mid_step_carries_the_width_kept() {
    let width =
        Width { ceiling: true, carried: Mutex::new([Some(doublings(2)), Some(doublings(2))]) };
    let (_dir, source) = one_byte();
    let mut probe = width.probe(&source, 8, (Shape::Rows, Under::Climb));
    assert_eq!(probe.parked.len(), 6, "the readers above the width parked");
    assert_eq!(probe.width(), 2, "entered at the width carried");
    probe.lap(steady(2, 1.0), 0);
    for _ in 0..PROBE_SPAN {
        probe.lap(steady(2, 100.0), 0);
    }
    assert_eq!(probe.width(), 4, "a step wider");
    assert_eq!(probe.parked.len(), 4);
    probe.lap(steady(4, 1000.0), 0);
    drop(probe);
    assert_eq!(width.carried(Shape::Rows), doublings(2));
    assert_eq!(width.carried(Shape::Run), doublings(2), "a run's untouched");

    let fixed = Width::fixed();
    let mut probe = fixed.probe(&source, 8, (Shape::Run, Under::Climb));
    assert_eq!(probe.width(), 8, "a fixed pass reads at its ceiling");
    assert!(probe.parked.is_empty());
    assert_eq!(probe.lap(steady(8, 1.0), 0), 8);
}

/// **A pass settles a width for each shape it probed, and none for another**:
/// what its closing status says. A fixed pass, which probes nothing, settles
/// none of either however many laps it reads.
#[test]
fn a_pass_settles_a_width_for_each_shape_it_probed() {
    let cpu = |width: usize| 100.0 * width as f64;
    let width = Width { ceiling: true, ..Width::fixed() };
    let (_dir, source) = one_byte();
    assert_eq!((width.settled(Shape::Rows), width.settled(Shape::Run)), (None, None));
    assert_eq!(block(&width, &source, Shape::Rows, 4, cpu), vec![1, 2, 4]);
    assert_eq!(width.settled(Shape::Rows), Some(4));
    assert_eq!(width.settled(Shape::Run), None, "no run was probed");
    let device = |width: usize| 100.0 / width as f64;
    assert_eq!(block(&width, &source, Shape::Run, 4, device), vec![1, 2, 1]);
    assert_eq!(width.settled(Shape::Run), Some(1), "one, kept, is a width settled");

    let fixed = Width::fixed();
    block(&fixed, &source, Shape::Rows, 4, cpu);
    assert_eq!((fixed.settled(Shape::Rows), fixed.settled(Shape::Run)), (None, None));
}

/// How long a stated clock says each byte took to be folded.
const A_BYTE: Duration = Duration::from_nanos(1);

/// **A block's laps tile it, and none after a step's first holds a piece cut
/// at another width**: read at one rate whatever its width, a block carried
/// four is entered at one ("D341"), its first lap holding the three pieces
/// folded on the way there and the two out then beside four of its own; it steps down
/// to two, the lap across the step holding the three
/// pieces out as it was taken beside two of its own, and a reader is parked
/// only once its piece is folded, so no width parks one still reading.
#[test]
fn a_lap_across_a_step_holds_the_pieces_out_as_it_was_taken() {
    const PIECE: u64 = 1 << 20;
    let width = Width { ceiling: true, ..Width::fixed() };
    let (_dir, source) = one_byte();
    width.carry(Shape::Rows, &doublings(4));
    let clock: StatedClock = Arc::new(|through| A_BYTE * u32::try_from(through).unwrap());
    let (read, bytes) = STATED.sync_scope(clock, || {
        let mut laps = Laps::new(width.probe(&source, 4, (Shape::Rows, Under::Climb)), 0, false);
        let (mut out, mut at) = (laps.width(), 0u64);
        // The width each lap was read at, the pieces it held, and its bytes.
        let (mut read, mut bytes) = (Vec::new(), 0u64);
        while read.len() < 9 {
            (out, at) = (out - 1, at + PIECE);
            let (read_at, from) = (laps.seated(), laps.from);
            let (pieces, ends) = (laps.folded + 1, laps.ends_at == Some(laps.folded + 1));
            laps.folded(at, out);
            assert_eq!(laps.probe.parked.len(), 4 - laps.seated().max(out), "{out} out");
            if ends {
                assert_eq!(laps.from, at, "the next lap begins where one ends");
                bytes += at - from;
                read.push((read_at, pieces));
            }
            out = out.max(laps.width());
        }
        assert_eq!(bytes, at);
        let from = laps.from;
        laps.closed(at + 10);
        (read, bytes + (at + 10 - from))
    });
    let mut wanted = vec![(4, 9)];
    wanted.extend([(4, 4); PROBE_SPAN]);
    wanted.extend([(2, 5), (2, 2), (2, 2), (2, 2)]);
    assert_eq!(read, wanted);
    assert_eq!(bytes % PIECE, 10, "the last lap runs to the block's end");
}

/// **A block is entered one piece wide and widens by one at each piece folded,
/// up to the width its probe reads it at, or is entered at that width where its
/// end is stated** ("D341"): nothing is measured on the way, and once there it
/// holds. How many pieces its opening lap holds is asserted beside it.
#[test]
fn a_block_is_entered_at_one_and_widens_by_one_or_at_its_width() {
    let up: Vec<usize> = (1..=24).chain([24; 48]).collect();
    for (ceiling, stated, wanted, opening) in [
        (1, false, vec![1; 4], 1),
        (3, false, vec![1, 2, 3, 3, 3, 3, 3], 6),
        (24, false, up, 69),
        (1, true, vec![1; 4], 1),
        (24, true, vec![24; 30], 24),
    ] {
        let mut laps = Laps::new(Probe::fixed(ceiling, Shape::Rows), 0, stated);
        let (mut out, mut read, mut opened) = (0, Vec::new(), None);
        for at in 1..=wanted.len() as u64 {
            read.push(laps.width());
            assert_eq!(laps.seated(), ceiling);
            out = laps.width().max(out) - 1;
            laps.folded(at, out);
            if laps.folded == 0 {
                opened.get_or_insert(at);
            }
        }
        assert_eq!(read, wanted, "{ceiling} readers, stated {stated}");
        assert_eq!(opened, Some(opening), "{ceiling} readers, stated {stated}");
    }
}

/// **Under a ceiling a stream still being indexed has a reader seated for each piece
/// out and every other parked** (`docs/design/decisions.md`, "D2"): read at the
/// ceiling with no width tried or settled, one seated as a piece is cut and parked as
/// it is folded, over the count by the piece past the width at none. An indexed
/// stream's are all seated, and a fixed count parks none of either's.
#[test]
fn a_ceiling_seats_a_reader_for_each_piece_of_an_open_stream() {
    let (width, (_dir, source)) = (Width::probed(), one_byte());
    let mut laps = Laps::new(width.probe(&source, 4, (Shape::Rows, Under::Parcels)), 0, true);
    let parked = |laps: &Laps<'_>| match &laps.probe.steering {
        Some(Steering { seats: Seated::ByPiece(unseated), .. }) => unseated.count(),
        _ => 0,
    };
    assert_eq!((laps.width(), parked(&laps)), (4, 4), "none is out");
    for out in 1..=5 {
        laps.cut(out);
        assert_eq!(parked(&laps), 4_usize.saturating_sub(out), "{out} out");
    }
    for out in (0..5).rev() {
        laps.folded(5 - out as u64, out);
        assert_eq!((laps.width(), parked(&laps)), (4, 4 - out), "{out} out");
    }
    laps.cut(1);
    laps.closed(6);
    assert_eq!(width.settled(Shape::Rows), None, "no width was tried");

    for (width, under) in [
        (Width::probed(), Under::Count),
        (Width::fixed(), Under::Count),
        (Width::fixed(), Under::Parcels),
    ] {
        let mut laps = Laps::new(width.probe(&source, 4, (Shape::Run, under)), 0, true);
        laps.cut(1);
        assert_eq!((laps.width(), laps.probe.parked.len()), (4, 0), "{under:?}");
        assert!(laps.probe.steering.is_none(), "{under:?}");
    }
}

/// **What a ceiling leaves to a source is its advice's to say**: a plain file's width
/// is climbed to, and an indexed stream's readers are all seated. A stream still being
/// indexed is `tests/first_pass_ahead.rs`'s.
#[test]
fn a_ceiling_reads_an_indexed_stream_at_its_count() {
    let (dir, plain) = one_byte();
    assert_eq!(Under::of(&plain.partitions(0..1, 1 << 10, u64::MAX)), Under::Climb);

    let rows = "a row of text\n".repeat(100_000);
    let file = pgdt_fixtures::compressed_as(rows.as_bytes(), ".zst");
    let path = dir.path().join("rows.zst");
    std::fs::write(&path, &file).unwrap();
    let index = pgdt_io::internal::zstd_indexed_in_memory(&file, 1, 2 << 20);
    let index = pgdt_io::CompressionIndex::Zstd(index);
    let indexed = pgdt_io::CompressedFileSource::with_index(&path, index).unwrap();
    let indexed = OwnedSource::built(std::sync::Arc::new(indexed));
    let whole = 0..rows.len() as u64;
    assert_eq!(Under::of(&indexed.partitions(whole, 1 << 10, u64::MAX)), Under::Count);
}
