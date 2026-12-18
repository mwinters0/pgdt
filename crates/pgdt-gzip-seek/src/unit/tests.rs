use std::num::NonZeroU64;

use super::*;
use crate::check::Check;
use crate::forward::Forward;
use crate::framing::Framing;
use crate::index::{Checkpoint, Index};
use crate::test_support::{Pass, drive_keeping, forward, gzip, gzip_members, payload, slice};

fn passes() -> Vec<(String, Vec<u8>, Pass)> {
    let plaintext = payload(900_000, 43);
    let mut out = Vec::new();
    for level in [0, 1, 6, 9] {
        let file = gzip(&plaintext, level);
        let pass = forward(&file, 16 * 1024, 1 << 20, 1 << 20).unwrap();
        out.push((format!("level {level}"), file, pass));
    }
    let tail = payload(70_000, 47);
    let file = gzip_members(&[&plaintext, b"", &tail, &tail], 6);
    let pass = forward(&file, 16 * 1024, 1 << 20, 1 << 20).unwrap();
    out.push(("four members".to_owned(), file, pass));
    out
}

fn plaintext_of<'a>(pass: &'a Pass, task: &UnitTask) -> &'a [u8] {
    slice(&pass.plaintext, task.plaintext_range())
}

#[test]
fn every_unit_decodes_alone_from_exactly_its_range() {
    for (name, file, pass) in passes() {
        assert!(pass.index.unit_count() >= 2, "{name}");
        for unit in 0..pass.index.unit_count() {
            let task = pass.index.unit(unit).unwrap();
            let mut out = vec![0u8; plaintext_of(&pass, &task).len()];
            task.decode(&pass.windows[unit], slice(&file, task.compressed_range()), &mut out)
                .unwrap_or_else(|e| panic!("{name} unit {unit}: {e}"));
            assert!(out == plaintext_of(&pass, &task), "{name} unit {unit}");
        }
    }
}

#[test]
fn a_unit_read_in_pieces_is_the_unit() {
    for (name, file, pass) in passes() {
        for unit in [0, 1, pass.index.unit_count() / 2, pass.index.unit_count() - 1] {
            let task = pass.index.unit(unit).unwrap();
            let mut read = task.begin(&pass.windows[unit]).unwrap();
            let mut out = Vec::new();
            let (mut buf, mut feed) = ([0u8; 5], 1);
            while !read.is_finished() {
                let at = read.compressed_position() as usize;
                let input = &file[at..(at + feed).min(file.len())];
                let progress = read.read(input, &mut buf).unwrap();
                out.extend_from_slice(&buf[..progress.produced]);
                assert_eq!(read.position(), task.plaintext_range().start + out.len() as u64);
                feed = feed % 11 + 1;
            }
            assert!(out == plaintext_of(&pass, &task), "{name} unit {unit}");
        }
    }
}

#[test]
fn a_unit_reads_no_further_than_its_end() {
    let (_, file, pass) = passes().remove(2);
    let task = pass.index.unit(3).unwrap();
    let start = task.compressed_range().start as usize;
    let mut out = vec![0u8; plaintext_of(&pass, &task).len()];
    task.decode(&pass.windows[3], &file[start..], &mut out).unwrap();
    assert!(out == plaintext_of(&pass, &task));
}

#[test]
fn a_damaged_unit_is_refused() {
    for (name, file, pass) in passes() {
        let unit = pass.index.unit_count() / 2;
        let task = pass.index.unit(unit).unwrap();
        let range = task.compressed_range();
        let mut damaged = slice(&file, range.clone()).to_vec();
        let middle = damaged.len() / 2;
        damaged[middle] ^= 0x04;
        let mut out = vec![0u8; plaintext_of(&pass, &task).len()];
        assert!(task.decode(&pass.windows[unit], &damaged, &mut out).is_err(), "{name}");
        // A window of the right length but the wrong bytes, where some
        // back-reference reads it: stored blocks reference nothing.
        if task.window_len() > 0 && name != "level 0" {
            let wrong = vec![b'x'; task.window_len()];
            assert!(task.decode(&wrong, slice(&file, range), &mut out).is_err(), "{name}");
        }
    }
}

#[test]
fn a_recorded_crc_is_compared() {
    let (_, file, pass) = passes().remove(2);
    let mut checkpoints = pass.index.checkpoints().to_vec();
    let unit = checkpoints.len() / 2;
    let stored = checkpoints[unit].check.unwrap().crc;
    checkpoints[unit].check = Some(Check::gzip(stored ^ 1));
    let index = Index::from_parts(
        Framing::Gzip,
        pass.index.spacing(),
        checkpoints,
        vec![],
        pass.index.member_count(),
        pass.index.end(),
    )
    .unwrap();
    let task = index.unit(unit).unwrap();
    let mut out = vec![0u8; plaintext_of(&pass, &task).len()];
    let err = task.decode(&pass.windows[unit], slice(&file, task.compressed_range()), &mut out);
    assert_eq!(
        err,
        Err(Error::UnitCheck {
            plaintext: task.plaintext_range().start,
            stored: stored ^ 1,
            computed: stored
        })
    );
}

#[test]
fn a_unit_ending_elsewhere_than_its_index_says_is_refused() {
    let (_, file, pass) = passes().remove(2);
    // A unit whose end is a block boundary far enough into its member that a
    // shifted end keeps a full window, with room either side to shift into.
    let c = pass.index.checkpoints();
    let unit = (0..c.len() - 2)
        .find(|&k| {
            c[k + 1].plaintext > 40_000
                && c[k + 1].plaintext - c[k].plaintext > 1
                && c[k + 2].plaintext - c[k + 1].plaintext > 1
        })
        .expect("a unit ending at an interior block boundary");
    for shift in [-1i64, 1] {
        let mut checkpoints = c.to_vec();
        checkpoints[unit + 1].plaintext =
            checkpoints[unit + 1].plaintext.wrapping_add_signed(shift);
        let index = Index::from_parts(
            Framing::Gzip,
            pass.index.spacing(),
            checkpoints,
            vec![],
            pass.index.member_count(),
            pass.index.end(),
        )
        .unwrap();
        let task = index.unit(unit).unwrap();
        let len = (task.plaintext_range().end - task.plaintext_range().start) as usize;
        let mut out = vec![0u8; len];
        let err = task.decode(&pass.windows[unit], slice(&file, task.compressed_range()), &mut out);
        assert!(matches!(err, Err(Error::IndexMismatch { .. })), "shift {shift}: {err:?}");
    }
}

/// **A checkpoint moved inside a static block is refused**: its plaintext by
/// the unit ending there, held to its length and CRC-32; its bit by the unit
/// it begins — by its inflater or its CRC-32 — the unit ending there handing
/// out right plaintext (`docs/design/decisions.md`, "D118").
#[test]
fn a_checkpoint_moved_inside_a_static_block_is_refused() {
    let (name, file, pass) = passes().remove(1);
    assert_eq!(name, "level 1");
    // A symbol checkpoint far enough into its member that a shifted one keeps
    // a full window, with room either side to shift into.
    let c = pass.index.checkpoints();
    let k = (1..c.len() - 1)
        .find(|&k| {
            matches!(c[k].start, Start::Symbol { .. })
                && c[k].plaintext > 40_000
                && c[k].plaintext - c[k - 1].plaintext > 1
                && c[k + 1].plaintext - c[k].plaintext > 1
                && c[k].bit - c[k - 1].bit > 1
                && c[k + 1].bit - c[k].bit > 1
        })
        .expect("level 1 checkpointed inside a static block");
    let moved = |plaintext: i64, bit: i64| {
        let mut checkpoints = c.to_vec();
        checkpoints[k].plaintext = checkpoints[k].plaintext.wrapping_add_signed(plaintext);
        checkpoints[k].bit = checkpoints[k].bit.wrapping_add_signed(bit);
        Index::from_parts(
            Framing::Gzip,
            pass.index.spacing(),
            checkpoints,
            vec![],
            pass.index.member_count(),
            pass.index.end(),
        )
        .unwrap()
    };
    let decode = |index: &Index, unit: usize| {
        let task = index.unit(unit).unwrap();
        let len = (task.plaintext_range().end - task.plaintext_range().start) as usize;
        let mut out = vec![0u8; len];
        // The rest of the file: a unit ending before a symbol may read on.
        let from = task.compressed_range().start as usize;
        task.decode(&pass.windows[unit], &file[from..], &mut out).map(|()| out)
    };
    for shift in [-1i64, 1] {
        let index = moved(shift, 0);
        let err = decode(&index, k - 1);
        assert!(matches!(err, Err(Error::UnitCheck { .. })), "plaintext {shift}: {err:?}");

        let index = moved(0, shift);
        let before = index.unit(k - 1).unwrap();
        let out = decode(&index, k - 1).unwrap_or_else(|e| panic!("bit {shift}: {e}"));
        assert!(out == plaintext_of(&pass, &before), "bit {shift}: the unit ending there");
        let err = decode(&index, k);
        assert!(err.is_err(), "bit {shift}: the unit it begins decoded");
    }
}

#[test]
fn a_short_supply_is_truncated_and_a_wrong_window_length_refused() {
    let (_, file, pass) = passes().remove(4);
    for unit in 0..pass.index.unit_count() {
        let task = pass.index.unit(unit).unwrap();
        let range = task.compressed_range();
        let mut out = vec![0u8; plaintext_of(&pass, &task).len()];
        let short = &file[range.start as usize..range.end as usize - 1];
        let err = task.decode(&pass.windows[unit], short, &mut out);
        assert!(matches!(err, Err(Error::Truncated { .. })), "unit {unit}: {err:?}");
    }
    let task = pass.index.unit(1).unwrap();
    assert!(task.window_len() > 0);
    assert!(matches!(task.begin(&[]), Err(Error::WindowLength { .. })));
    let mut out = vec![0u8; 3];
    assert!(matches!(
        task.decode(&pass.windows[1], &file, &mut out),
        Err(Error::BufferSize { .. })
    ));
}

#[test]
fn a_unit_of_whole_members_needs_no_crc_of_its_own() {
    let parts: Vec<Vec<u8>> = (0..6).map(|i| payload(9_000 + i * 100, 53 + i as u64)).collect();
    let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    let file = gzip_members(&refs, 6);
    let pass = forward(&file, 1 << 30, 1 << 20, 1 << 20).unwrap();
    // One unit of all six members, as a walk would coalesce them.
    let end = pass.index.end().unwrap();
    let index = Index::from_parts(
        Framing::Gzip,
        NonZeroU64::new(1 << 30).unwrap(),
        vec![Checkpoint::member(0, 0)],
        vec![],
        pass.index.member_count(),
        Some(end),
    )
    .unwrap();
    let task = index.unit(0).unwrap();
    let mut out = vec![0u8; end.plaintext as usize];
    task.decode(&[], &file, &mut out).unwrap();
    assert_eq!(out, parts.concat());
    // Each member's own trailer is what checks it.
    let mut damaged = file.clone();
    let third = refs[..2].iter().map(|p| gzip(p, 6).len()).sum::<usize>() + gzip(refs[2], 6).len();
    damaged[third - 6] ^= 1;
    assert!(matches!(task.decode(&[], &damaged, &mut out), Err(Error::MemberCheck { .. })));
}

/// `file`'s pass at a spacing of 16 KiB, every checkpoint but every fourth
/// inside a member withdrawn: units of several parcels.
fn in_parcels(file: &[u8]) -> Pass {
    let keep = |c: &Checkpoint| (c.plaintext / (16 * 1024)).is_multiple_of(4);
    let begun = Forward::new(Framing::Gzip, NonZeroU64::new(16 * 1024).unwrap()).unwrap();
    drive_keeping(&keep, begun, file, 1 << 20, 1 << 20, Vec::new(), None).unwrap()
}

/// **A unit of several parcels decodes as the file's whole pass did**, whole
/// and in pieces, each parcel checked as it ends; and a byte changed in the
/// parcel after a parcel start is refused there, the parcels before it passed.
#[test]
fn a_unit_of_several_parcels_is_checked_parcel_by_parcel() {
    let plaintext = payload(900_000, 43);
    for level in [0, 1, 6] {
        let file = gzip(&plaintext, level);
        let kept = in_parcels(&file);
        assert!(!kept.index.parcel_starts().is_empty(), "level {level}");
        for unit in 0..kept.index.unit_count() {
            let task = kept.index.unit(unit).unwrap();
            let mut out = vec![0u8; plaintext_of(&kept, &task).len()];
            task.decode(&kept.windows[unit], slice(&file, task.compressed_range()), &mut out)
                .unwrap_or_else(|e| panic!("level {level} unit {unit}: {e}"));
            assert!(out == plaintext_of(&kept, &task), "level {level} unit {unit}");
            let mut read = task.begin(&kept.windows[unit]).unwrap();
            let (mut pieces, mut buf) = (Vec::new(), [0u8; 4093]);
            while !read.is_finished() {
                let at = read.compressed_position() as usize;
                let progress = read.read(&file[at..(at + 997).min(file.len())], &mut buf).unwrap();
                pieces.extend_from_slice(&buf[..progress.produced]);
            }
            assert!(pieces == plaintext_of(&kept, &task), "level {level} unit {unit} in pieces");
        }
    }
    // Stored blocks: a byte changed there changes the plaintext alone.
    let file = gzip(&plaintext, 0);
    let kept = in_parcels(&file);
    let task = kept.index.unit(0).unwrap();
    let start = task.parcel_starts()[0];
    let mut changed = file.clone();
    changed[(start.bit / 8) as usize + 100] ^= 0x40;
    let mut out = vec![0u8; plaintext_of(&kept, &task).len()];
    match task.decode(&kept.windows[0], slice(&changed, task.compressed_range()), &mut out) {
        Err(Error::UnitCheck { plaintext, .. }) => assert_eq!(plaintext, start.plaintext),
        other => panic!("{other:?}"),
    }
}
