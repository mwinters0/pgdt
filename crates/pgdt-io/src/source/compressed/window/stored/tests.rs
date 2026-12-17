use super::*;

/// Rows' text, as a window of a dump holds it.
fn text(len: usize) -> Vec<u8> {
    let rows = (0u32..).flat_map(|i| format!("{i}\tvalue {}\n", i % 977).into_bytes());
    rows.take(len).collect()
}

/// Bytes no compressor shortens.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u8
    };
    std::iter::repeat_with(next).take(len).collect()
}

/// **A window reads back from its stored form whole, whatever its bytes**: a
/// deflate member's, an lz4 frame's and a level-3 zstd frame's length, of
/// text, stored in a fraction of it, and of bytes that do not compress, in
/// little more than its own.
#[test]
fn a_window_reads_back_from_its_stored_form() {
    for len in [1, 32 << 10, 64 << 10, (2 << 20) + 3000] {
        for (what, window) in [("text", text(len)), ("noise", noise(len))] {
            let stored = held(&window).unwrap();
            let mut back = vec![0u8; len];
            read(&stored, &mut back).unwrap();
            assert!(back == window, "{what}, {len} bytes");
            if what == "text" && len > 1 {
                assert!(stored.len() * 2 < len, "{len} bytes of text in {}", stored.len());
            }
            assert!(stored.len() < len + len / 256 + 64, "{what}: {len} in {}", stored.len());
        }
    }
}

/// **A stored form that is not the window asked for is refused**, never read
/// as a shorter or a longer one's bytes: another length either way, the form
/// cut short, and bytes that are no frame.
#[test]
fn a_stored_form_of_another_window_is_refused() {
    let window = text(4096);
    let stored = held(&window).unwrap();
    for (what, stored, len) in [
        ("a shorter window", &stored[..], 4097),
        ("a longer window", &stored[..], 4095),
        ("cut short", &stored[..stored.len() - 1], 4096),
        ("no frame", &window[..], 4096),
    ] {
        let refused = read(stored, &mut vec![0u8; len]).expect_err(what);
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{what}: {refused}");
    }
}

/// **However long a window, the frame it is stored in declares at most 512
/// KiB**, so the context compressing it is one size, a `long` frame's 128 MiB
/// window included: past it, the declared one no longer grows.
#[test]
fn a_stored_window_s_frame_declares_a_bounded_one() {
    let declared = |len: usize| {
        let stored = held(&text(len)).unwrap();
        pgdt_zstd_seek::Descriptor::read(&stored, 0).unwrap().window
    };
    assert_eq!((declared(2 << 20), declared(9 << 20)), (512 << 10, 512 << 10));
}

/// **A window is placed where its stored form is within the room, to the
/// byte**, whichever way that is learnt: from a room no length is past, from a
/// form held, and from one too long to hold, which is compressed again and
/// written the same.
#[test]
fn a_window_is_placed_where_its_stored_form_fits() {
    for window in [text(64 << 10), noise(64 << 10), noise(HELD + 5000)] {
        let stored = held(&window).unwrap();
        let len = stored.len() as u64;
        for room in [len, len + 1, u64::MAX] {
            let placed = PlacedWindow::within(&window, room).unwrap().expect("it fits");
            assert_eq!(
                matches!(placed.0, Form::Stored(_)),
                room < u64::MAX && stored.len() <= HELD,
                "{len} bytes in {room}"
            );
            let mut written = Vec::new();
            placed.write_to(&mut written).unwrap();
            assert!(written == stored, "{len} bytes in {room}");
        }
        for room in [0, 1, len - 1] {
            assert!(PlacedWindow::within(&window, room).unwrap().is_none(), "{len} in {room}");
        }
    }
}
