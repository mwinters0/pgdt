use crate::test_support::*;

use super::*;

/// **The seek table is held once, at a stated cost per entry** — the check
/// for what is left of `KD26`.
///
/// Two properties, neither checked anywhere else. The **share**:
/// [`XzCodec::over`] takes the layout's own `Arc` through
/// `pgdt_xz_seek::Layout::index_shared`, so the codec's table and the layout's
/// are one allocation, and the walking constructor goes through `over`. The
/// **per-entry cost** is a property of another crate's struct, so a change
/// there that grew either entry fails here rather than silently moving a
/// published number.
#[test]
fn the_seek_table_is_held_once_at_a_stated_cost_per_entry() {
    assert_eq!(std::mem::size_of::<pgdt_xz_seek::StreamEntry>(), 80);
    assert_eq!(std::mem::size_of::<pgdt_xz_seek::BlockEntry>(), 32);

    let compressed = xz_compress(&xz_test_payload(), &["--block-size=4096"]);
    let file = DumpFile::open(compressed.path()).unwrap();
    let stored_size = file.metadata().unwrap().len();

    // The walking constructor: the walk built the table and the layout
    // hands its own handle out.
    let walked = XzCodec::walk(&file, stored_size).unwrap();
    assert!(
        std::ptr::eq(&*walked.table, walked.layout.index()),
        "the codec's table must be the layout's own, not a clone of it",
    );

    // The cached one: a table handed in is the layout's table too, so the
    // caller's copy is dropped rather than becoming a third.
    let CompressionIndex::Xz(persisted) = walked.index() else { panic!("an `.xz` codec's index") };
    let cached = XzCodec::over(persisted, stored_size).unwrap();
    assert!(
        std::ptr::eq(&*cached.table, cached.layout.index()),
        "a cached table must be shared with the layout it was handed to",
    );
}

/// **The codec's pallets are the file's blocks**, as the arms read them: in
/// file order, tiling the plaintext, each compressed extent reaching its
/// block's check, and the widest of them what a fetch of one makes.
#[test]
fn the_codecs_pallets_are_the_files_blocks() {
    let payload = xz_test_payload();
    let compressed = xz_compress(&payload, &["--block-size=4096"]);
    let file = DumpFile::open(compressed.path()).unwrap();
    let stored_size = file.metadata().unwrap().len();
    let codec = XzCodec::walk(&file, stored_size).unwrap();

    assert_eq!(codec.name(), "xz");
    assert_eq!(codec.plaintext_size(), payload.len() as u64);
    assert_eq!(codec.compressed_size(), stored_size);
    assert_eq!(codec.pallet_count(), codec.table.block_count());
    assert!(codec.pallet_count() > 1, "{} blocks", codec.pallet_count());
    let pallets: Vec<_> = (0..codec.pallet_count()).map(|i| codec.plaintext(i).unwrap()).collect();
    assert_eq!(pallets.first().map(|u| u.start), Some(0));
    assert!(pallets.windows(2).all(|w| w[0].end == w[1].start), "{pallets:?}");
    assert_eq!(pallets.last().map(|u| u.end), Some(codec.plaintext_size()));
    assert_eq!(codec.plaintext(codec.pallet_count()), None);
    assert_eq!(codec.pallets_in(4096..4097), 1..2);
    let widest = (0..codec.pallet_count())
        .map(|i| codec.compressed(i).map(|c| c.end - c.start).unwrap())
        .max();
    assert_eq!(widest, Some(codec.parcels().widest_compressed()), "a block a parcel");
    assert!(codec.pulling_footprint() > codec.lending_footprint(), "the input chunk");

    // A pallet decoded whole is its plaintext, through the bridge.
    let mut out = vec![0u8; 4096];
    codec.decode(1, &file, &mut out).unwrap();
    assert_eq!(&out[..], &payload[4096..8192]);
}

/// **A read of the dump failing through `pgdt_xz_seek` names the dump**, in the
/// message its error displays: the payload the read carried, the path and
/// what was being done to it — whether the footer walk or a pallet's decode
/// failed.
#[test]
fn a_failing_read_of_the_dump_names_it_through_the_codec() {
    let compressed = xz_compress(&xz_test_payload(), &["--block-size=4096"]);
    let file = DumpFile::open(compressed.path()).unwrap();
    let stored_size = file.metadata().unwrap().len();
    let codec = XzCodec::walk(&file, stored_size).unwrap();
    let unreadable = DumpFile::unreadable(compressed.path());
    let named = format!("cannot read the dump at {}: ", compressed.path().display());

    let decoded = codec.decode(1, &unreadable, &mut [0u8; 4096]).expect_err("refused");
    let walked = XzCodec::walk(&unreadable, stored_size).err().expect("refused");
    for (what, error) in [("a decode", decoded), ("the walk", walked)] {
        assert!(error.codec_cause::<pgdt_xz_seek::Error>().is_some(), "{what}: {error:?}");
        let message = error.to_string();
        assert!(message.starts_with("xz error: ") && message.contains(&named), "{what}: {message}");
    }
}

/// **A table that does not describe the file is refused as such**, the error
/// [`refuses_table`] names and recognition turns into a mismatch rather than
/// a walk; any other codec error is not that.
#[test]
fn a_table_for_another_file_is_refused_as_not_describing_it() {
    let one = xz_compress(&xz_test_payload(), &["--block-size=4096"]);
    let file = DumpFile::open(one.path()).unwrap();
    let stored_size = file.metadata().unwrap().len();
    let CompressionIndex::Xz(table) = XzCodec::walk(&file, stored_size).unwrap().index() else {
        panic!("an `.xz` codec's index");
    };

    let error = XzCodec::over(table, stored_size + 1).err().expect("a longer file is refused");
    assert!(refuses_table(&error), "{error}");
    assert!(error.to_string().starts_with("xz error: "), "{error}");
    assert!(!refuses_table(&Error::codec(
        XZ,
        pgdt_xz_seek::Error::Truncated { compressed_offset: 0 }
    )));
}
