use pgdt_io::{BuiltOver, LocalFileSource};
use pgdt_model::{CACHE_FORMAT_VERSION, calendar_end};

use super::layout::{HEADER_LEN, TRAILER_LEN};
use super::*;

/// **An encoding that decodes but is not the one its CRC-32 was taken over
/// is unreadable**: a plain cache whose head's encoding is
/// replaced by another file's of the same length, its CRC-32 kept, decodes
/// whole, and is refused as damaged rather than read as the other file's map;
/// so is a head of another save's version, and a file cut short or run on past
/// its trailer (`docs/design/decisions.md`, "D20"). A journal's frames are
/// `journal`'s to check.
#[tokio::test]
async fn an_encoding_its_checksum_was_not_taken_over_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, b"-- a dump\n").unwrap();
    let source = LocalFileSource::open(&dump).unwrap();
    let file = CacheFile {
        container_kind: ContainerKind::Plain,
        streams: Vec::new(),
        identity: SourceIdentity::observe(source.dump()).await.unwrap(),
        extent: Extent::Exact(10),
        calendar_end: calendar_end(),
        index: DumpIndex::default(),
    };
    let other = CacheFile { extent: Extent::Exact(11), ..file.clone() };
    let encoded = bincode::serde::encode_to_vec(&file, bincode::config::standard()).unwrap();
    let swapped = bincode::serde::encode_to_vec(&other, bincode::config::standard()).unwrap();
    assert!(encoded.len() == swapped.len() && encoded != swapped);

    let path = dir.path().join("dump.sql.pgdt");
    let mut saved = CacheFileRef {
        container_kind: file.container_kind,
        streams: Vec::new(),
        identity: file.identity.clone(),
        extent: file.extent,
        calendar_end: file.calendar_end,
        index: &file.index,
    };
    write_cache_file(&path, &mut saved, true).unwrap();
    assert!(matches!(read_cache_file(&path), Ok(Ok(_))), "the cache as saved reads");
    // What is past the encoding's CRC-32 is the trailer.
    let ahead = HEADER_LEN as usize;
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), ahead + encoded.len() + 4 + TRAILER_LEN as usize);
    assert_eq!(bytes[ahead..ahead + encoded.len()], encoded);
    assert_eq!(bytes[8..12], CACHE_FORMAT_VERSION.to_le_bytes());

    let mut versioned = bytes.clone();
    // The save's number, which the trailer holds past the cache's id.
    versioned[bytes.len() - TRAILER_LEN as usize + 8] ^= 2;
    for (what, damaged) in [
        (
            "another encoding",
            [&bytes[..ahead], &swapped[..], &bytes[ahead + encoded.len()..]].concat(),
        ),
        ("another version", versioned),
        ("cut short by a byte", bytes[..bytes.len() - 1].to_vec()),
        ("run on", [&bytes[..], b"x"].concat()),
    ] {
        std::fs::write(&path, &damaged).unwrap();
        assert!(
            matches!(read_cache_file(&path), Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))),
            "{what} is unreadable"
        );
    }
}
