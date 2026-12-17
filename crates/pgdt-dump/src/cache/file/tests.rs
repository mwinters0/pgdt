use pgdt_io::LocalFileSource;
use pgdt_model::{CACHE_FORMAT_VERSION, calendar_end};

use super::layout::{HEADER_LEN, TRAILER_LEN, head_path};
use super::*;

/// **An encoding that decodes but is not the one its CRC-32 was taken over
/// is unreadable**, wherever the head is: a plain cache whose encoding is
/// replaced by another file's of the same length, its CRC-32 kept, decodes
/// whole, and is refused as damaged rather than read as the other file's map;
/// so is a head of another save's version, and a file cut short or run on past
/// its trailer (`docs/design/decisions.md`, "D20").
#[tokio::test]
async fn an_encoding_its_checksum_was_not_taken_over_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let dump = dir.path().join("dump.sql");
    std::fs::write(&dump, b"-- a dump\n").unwrap();
    let source = LocalFileSource::open(&dump).unwrap();
    let file = CacheFile {
        container_kind: ContainerKind::Plain,
        streams: Vec::new(),
        identity: SourceIdentity::observe(&source).await.unwrap(),
        extent: Extent::Exact(10),
        calendar_end: calendar_end(),
        index: DumpIndex::default(),
    };
    let other = CacheFile { extent: Extent::Exact(11), ..file.clone() };
    let encoded = bincode::serde::encode_to_vec(&file, bincode::config::standard()).unwrap();
    let swapped = bincode::serde::encode_to_vec(&other, bincode::config::standard()).unwrap();
    assert!(encoded.len() == swapped.len() && encoded != swapped);

    let path = dir.path().join("dump.sql.pgdt");
    for finished in [true, false] {
        let mut saved = CacheFileRef {
            container_kind: file.container_kind,
            streams: Vec::new(),
            identity: file.identity.clone(),
            extent: file.extent,
            calendar_end: file.calendar_end,
            index: &file.index,
        };
        write_cache_file(&path, &mut saved, finished).unwrap();
        assert!(matches!(read_cache_file(&path), Ok(Ok(_))), "the cache as saved reads");
        // The head's file, what is ahead of the encoding in it, and what is
        // past the encoding's CRC-32.
        let (held, ahead, past) = match finished {
            true => (path.clone(), HEADER_LEN as usize, TRAILER_LEN as usize),
            false => (head_path(&path), 28, 0),
        };
        let bytes = std::fs::read(&held).unwrap();
        assert_eq!(bytes.len(), ahead + encoded.len() + 4 + past);
        assert_eq!(bytes[ahead..ahead + encoded.len()], encoded);
        assert_eq!(bytes[8..12], CACHE_FORMAT_VERSION.to_le_bytes());

        let mut versioned = bytes.clone();
        // A save's number, in the trailer or the head's own prefix.
        versioned[if finished { bytes.len() - 20 } else { 20 }] ^= 2;
        for (what, damaged) in [
            (
                "another encoding",
                [&bytes[..ahead], &swapped[..], &bytes[ahead + encoded.len()..]].concat(),
            ),
            ("another version", versioned),
            ("cut short by a byte", bytes[..bytes.len() - 1].to_vec()),
            ("run on", [&bytes[..], b"x"].concat()),
        ] {
            std::fs::write(&held, &damaged).unwrap();
            assert!(
                matches!(
                    read_cache_file(&path),
                    Ok(Err(CacheStatus::Unusable(Unusable::Unreadable)))
                ),
                "{what} is unreadable, finished: {finished}"
            );
        }
    }
}
