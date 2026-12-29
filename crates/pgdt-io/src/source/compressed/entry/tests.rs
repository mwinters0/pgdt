use super::*;
use crate::Extent;
use crate::test_support::{bare_holdings, gzip_test_payload, lz4_frame, zlib_stream, zstd_frame};

/// Bytes whose length nothing states, as a custom archive's chunks are.
struct Unstated(Vec<u8>);

impl Positioned for Unstated {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let held = &self.0[self.0.len().min(offset as usize)..];
        let n = held.len().min(buf.len());
        buf[..n].copy_from_slice(&held[..n]);
        Ok(n)
    }

    fn size(&self) -> std::io::Result<Option<u64>> {
        Ok(None)
    }
}

/// **A stream held in chunks is passed to its end under every codec, its
/// length stated nowhere**, a gzip one a zlib stream, and files its index; a
/// reader of one is charged a single decode ahead of nothing, however long the
/// longest, where a gzip file's long enough is charged its tasks.
#[tokio::test]
async fn a_stream_held_in_chunks_is_passed_to_its_end() {
    let payload = gzip_test_payload();
    let streams = [
        (EntryCodec::Gzip, zlib_stream(&payload)),
        (EntryCodec::Lz4, lz4_frame(&payload)),
        (EntryCodec::Zstd, zstd_frame(&payload)),
    ];
    for (codec, stream) in streams {
        let stream = Arc::new(Unstated(stream));
        let charge = codec.pass_charge(HeldIn::Chunks, Some(&*stream), 1 << 40);
        assert_eq!(charge, codec.pass_charge(HeldIn::Chunks, Some(&*stream), 1), "{codec:?}");
        let owner = bare_holdings();
        let pass = codec
            .first_pass(HeldIn::Chunks, "entry".into(), stream, &owner, charge.decoder())
            .unwrap();
        let read = pass.read_at_most(0, payload.len() + 1).await.unwrap();
        assert!(read[..] == payload[..], "{codec:?}");
        assert_eq!(pass.extent().await.unwrap(), Extent::Exact(payload.len() as u64));
        assert!(owner.dump().compression_index().unwrap().is_complete(), "{codec:?}");
    }

    let nothing = Unstated(Vec::new());
    let charge = |held, longest| EntryCodec::Gzip.pass_charge(held, Some(&nothing), longest);
    assert_ne!(charge(HeldIn::File, 1 << 40), charge(HeldIn::File, 1));
    // A file's pass runs tasks where it has a reach for one, an archive's none.
    let [short, long, chunks] = [(HeldIn::File, 1), (HeldIn::File, 1 << 40), (HeldIn::Chunks, 1)]
        .map(|(held, longest)| charge(held, longest).memory(0, 0, crate::RowWork::Passed));
    assert_eq!([1, 3].map(|jobs| short.at(jobs)), [1, 3].map(|jobs| chunks.at(jobs)));
    assert_eq!(long.at(1), chunks.at(1));
    assert!(long.at(3) > chunks.at(3));
}
