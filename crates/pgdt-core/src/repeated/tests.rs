use std::io::ErrorKind;

use super::*;
use crate::{AllowanceFrom, ArchiveRefusal, Holding, Position};

/// **An error told to each of several is the one it was, each time**: its
/// variant, its message, its kind and the codec's own error beneath it.
#[test]
fn an_error_repeated_is_the_one_it_was() {
    let codec = "x".parse::<u8>().unwrap_err();
    let short = || std::io::Error::new(ErrorKind::UnexpectedEof, "short");
    let line = Error::LineOutgrowsMemory {
        offset: Position::in_file(576),
        needs: 2 << 20,
        holds: 0,
        beside: 0,
        allowance: 512 << 20,
        holding: Holding::Line,
        from: AllowanceFrom::Stated,
        least: None,
    };
    let refusal =
        ArchiveRefusal::EntryUndecodable { dump_id: 7, codec: "zstd", found: "a bad block".into() };
    for error in [
        Error::codec("zstd", codec.clone()),
        Error::Io(short()),
        Error::file("read the dump at", "/data/a.dump", short()),
        Error::join(short()),
        Error::ArchiveRefused(refusal),
        Error::Remote { url: "http://h/d.gz".into(), message: "gone".into() },
        Error::SourceChangedWhileRead { differences: "its size".into() },
        line,
    ] {
        let (variant, said) = (std::mem::discriminant(&error), error.to_string());
        let cause = error.codec_cause::<std::num::ParseIntError>().cloned();
        let kind = |error: &Error| match error {
            Error::Io(cause) | Error::File { cause, .. } => Some(cause.kind()),
            _ => None,
        };
        let (met, repeated) = (kind(&error), Repeated::of(error));
        for again in [repeated.again(), repeated.clone().again()] {
            assert_eq!(std::mem::discriminant(&again), variant, "{said}");
            assert_eq!((again.to_string(), kind(&again)), (said.clone(), met));
            assert_eq!(again.codec_cause::<std::num::ParseIntError>(), cause.as_ref(), "{said}");
        }
    }
    let other = Repeated::of(Error::UnterminatedCopyBlock { header_offset: Position::in_file(9) });
    let said = Error::UnterminatedCopyBlock { header_offset: Position::in_file(9) }.to_string();
    assert!(matches!(other.again(), Error::Io(cause) if cause.to_string() == said));
}
