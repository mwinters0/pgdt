//! One entry of a `--format=custom` archive, read as a file of its own: its
//! chunks de-framed out of the archive's file ([`walk`]) and, where they are
//! compressed, decoded ([`decode`]), into a plaintext whose offsets count from
//! zero (`docs/design/decisions.md`, "D304", "D306"); or a directory's
//! compressed file, decoded so from its first byte ("D313").

use std::future::Future;
use std::io::{Error as IoError, ErrorKind};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::{EntryName, Error, Result};

use crate::ledger::RunFloor;
use crate::parallelism::WorkerMemory;
use crate::partition::Partitioning;

use self::decode::{Decode, decode_bytes};
use self::walk::Entry;
use super::compressed::ZSTD_HEADER_MAX;
use super::holdings::{Holdings, OwnedSource, Readers};
use super::pool::BufferPool;
use super::runs::Seats;
use super::{
    BlockingRead, ByteRangeSource, EntryCodec, Extent, ReadingRun, RemoteIdentity,
    SCAN_CHUNK_DEFAULT_SIZE_BYTES,
};

mod decode;
mod walk;

pub use self::walk::{entry_end, large_objects_end};

/// **The rows of one entry of an archive**, as its plain dump writes them
/// (`docs/design/postgres-invariants.md`, I108): the source its block is read
/// through, over the archive's own. It is told where the entry is, which it is
/// and how it is compressed, and knows nothing of the table of contents.
///
/// **It is read start to finish**: what byte of the file an offset is at is
/// found by walking the chunks before it, a chunk being as short as a value
/// and stating only its own length (I111). A read going on from where
/// one ended walks nothing, one past that walks from there, and one behind
/// every place kept walks from the entry's start. So it advises one
/// partition, and its extent is [`Extent::Open`] until a read meets the end.
///
/// **A compressed one is decoded so**: by one decode, kept between reads, which
/// a read going on continues and one going back past what the last answered
/// begins again from the entry's start. So it is one reader's, which its advice
/// says ([`Partitioning::by_one_reader`]). The read that meets its end has
/// compared every check its writer left, and nothing short of it has.
pub struct EntrySource {
    file: Arc<dyn ByteRangeSource>,
    entry: Arc<Entry>,
    /// What decodes it, where it is compressed, and the readers it is kept
    /// for.
    decode: Option<Arc<Decoding>>,
    /// What the dump's readers hold, whose plaintext pool it reads into
    /// (`docs/design/decisions.md`, "D327").
    holdings: Holdings,
    /// What a read's plaintext is read into, its owner's plaintext pool, but
    /// an async one's over a file declining a synchronous read, which has a
    /// buffer of its own: taken at its first read, so an entry built only to
    /// size its decode makes none. A plain file the archive is in serves the
    /// framed bytes out of the owner's stored bytes' pool,
    /// [`walk::FRAMED_READ`] at most at a time.
    pool: OnceLock<Arc<BufferPool>>,
}

/// **A compressed entry's decode and the readers reading it**, told one
/// begins, ends, parks or resumes by the guard registering or parking it with
/// the entry's owner (`docs/design/decisions.md`, "D327"): the last reader's
/// end gives the decode back until another registers, an entry being one of
/// many a run goes through, and a park gives it back at once, the entry decoded
/// again from its start as the reader resumes ("D162"). *Rejected:* the decode
/// kept until the entry drops, which a plan holds for its life; a reader's
/// read handle, sharing the one decode and absent over a fetched file.
///
/// It compares nothing: a read meeting the entry's end has, and one stopped
/// short of it would have the rest to decode, as a first pass would. The file
/// the entry lies in hears the run from its owner, not from here.
struct Decoding {
    decode: Arc<Decode>,
    /// The readers reading it, whose last's end gives back its decode.
    seats: Seats,
}

impl Readers for Decoding {
    fn hear(&self, run: ReadingRun, reading: bool) {
        self.seats.hear(run, reading, || {
            if self.seats.reading() == 0 {
                self.decode.drop_live();
            }
        });
    }

    fn park(&self, parked: bool) {
        if parked {
            self.decode.drop_live();
        }
    }
}

impl EntrySource {
    /// The entry `name` of the archive `file` reads, its data block starting
    /// `start` bytes into it and compressed by `codec`, `None` where it is
    /// not, read into what the archive's owner owns. Reads nothing: that the
    /// block is there, and is that entry's, is checked by each walk from its
    /// start.
    pub fn new(
        file: &OwnedSource,
        start: u64,
        name: Arc<EntryName>,
        codec: Option<EntryCodec>,
    ) -> Self {
        Self::over(file, Entry::at(start, name), codec)
    }

    /// **The entry `name` whose stream is the whole of what `file` reads**, a
    /// directory's file compressed by `codec`, a gzip one a gzip file
    /// (`docs/design/postgres-invariants.md`, I116): decoded as a custom
    /// archive's entry is, and cut short where the file ends inside its stream
    /// (`docs/design/decisions.md`, "D313").
    pub fn in_file(file: &OwnedSource, name: Arc<EntryName>, codec: EntryCodec) -> Self {
        Self::over(file, Entry::file(name), Some(codec))
    }

    fn over(file: &OwnedSource, entry: Entry, codec: Option<EntryCodec>) -> Self {
        let (file, holdings) = (Arc::clone(file.source()), file.holdings());
        let decode = codec.map(|codec| {
            // Its decode alone, the same at every chunk.
            let memory = file.default_worker_memory(SCAN_CHUNK_DEFAULT_SIZE_BYTES);
            let charged = memory.map_or(0, WorkerMemory::decoder);
            let decode = Arc::new(Decode::new(codec, charged));
            Arc::new(Decoding { decode, seats: Seats::default() })
        });
        let (holdings, pool) = (holdings.clone(), OnceLock::new());
        Self { file, entry: Arc::new(entry), decode, holdings, pool }
    }

    /// **What a reader of an archive's entries holds to decode one**, its
    /// plaintext aside, `stream` the first of them under `codec` where it is
    /// known, read from its stream's first byte undecoded: what its file is
    /// told ([`ByteRangeSource::hint_entry_decode`]) before a run is carved.
    /// Its first bytes are read where `codec` sizes a decode by them, as zstd
    /// does its window (`docs/design/decisions.md`, "D306"); one that does not
    /// read is taken to ask the least, the read of its rows saying why.
    pub async fn decode_bytes(codec: EntryCodec, stream: Option<&dyn ByteRangeSource>) -> u64 {
        let head = match (codec, stream) {
            (EntryCodec::Zstd, Some(stream)) => {
                stream.read_at_most(0, ZSTD_HEADER_MAX).await.unwrap_or_default()
            }
            (EntryCodec::Gzip | EntryCodec::Lz4 | EntryCodec::Zstd, _) => Bytes::new(),
        };
        decode_bytes(codec, &head)
    }

    /// **The byte of the file just past its data block**, where the next
    /// entry's starts, once a read has met its end: what a reader of every row
    /// of it finds of an archive that states no entry's place
    /// (`docs/design/decisions.md`, "D307").
    pub fn data_end(&self) -> Option<u64> {
        self.entry.data_end()
    }

    /// What a reader holds of it: the chunk it reads into, and where it is
    /// compressed its decode and the last read's bytes kept beside.
    fn reader_bytes(&self, chunk: usize) -> u64 {
        match &self.decode {
            None => chunk as u64,
            Some(decoding) => 2 * chunk as u64 + decoding.decode.charged(),
        }
    }

    /// Up to `len` bytes at `offset`, through a file that gives no
    /// synchronous read.
    async fn fill(&self, offset: u64, len: usize) -> Result<Bytes> {
        let mut out = vec![0; len];
        if let Some(Decoding { decode, .. }) = self.decode.as_deref() {
            if self.entry.end().is_some_and(|end| offset >= end) {
                return Ok(Bytes::new());
            }
            let file = self.file.as_ref();
            let filled = decode.read_awaiting(&self.entry, offset, &mut out, file).await?;
            out.truncate(filled);
            return Ok(out.into());
        }
        let mut walk = self.entry.walk(offset);
        while let Some((at, want)) = walk.wants(len) {
            let framed = self.file.read_at_most(at, want).await?;
            walk.take(&self.entry, &framed, &mut out)?;
        }
        out.truncate(self.entry.leave(walk));
        Ok(out.into())
    }
}

/// `read`, `len` bytes at `offset` wanted of it, or that the entry ends short
/// of them.
fn exactly(read: Bytes, offset: u64, len: usize) -> Result<Bytes> {
    match read.len() == len {
        true => Ok(read),
        false => Err(Error::Io(IoError::new(
            ErrorKind::UnexpectedEof,
            format!(
                "an archive's entry ends {} bytes into the {len} read at offset {offset}",
                read.len()
            ),
        ))),
    }
}

/// [`EntrySource`]'s read on the thread that calls it, through its file's.
struct EntryRead {
    file: Arc<dyn BlockingRead>,
    entry: Arc<Entry>,
    decode: Option<Arc<Decode>>,
    pool: Arc<BufferPool>,
}

impl BlockingRead for EntryRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        exactly(self.read_at_most(offset, len)?, offset, len)
    }

    /// **The slot it fills is its owner's plaintext pool's, and each read of
    /// a plain file it reads through the stored bytes' pool's**, given back
    /// before the next is asked for: under a wait granted to a file cut beside
    /// it a reader holds one of either, and waits on none holding its own
    /// (`docs/design/decisions.md`, "D5", "D327").
    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        if self.entry.end().is_some_and(|end| offset >= end) {
            return Ok(Bytes::new());
        }
        let mut slot = self.pool.obtain(len);
        if let Some(decode) = &self.decode {
            let read = |at, want| self.file.read_at_most(at, want);
            let filled = decode.read(&self.entry, offset, &mut slot.as_mut()[..len], read)?;
            #[cfg(feature = "introspect")]
            slot.wrote(filled, pgdt_core::internal::Wrote::Decode);
            return Ok(Bytes::from_owner(slot).slice(..filled));
        }
        let mut walk = self.entry.walk(offset);
        while let Some((at, want)) = walk.wants(len) {
            let framed = self.file.read_at_most(at, want)?;
            walk.take(&self.entry, &framed, &mut slot.as_mut()[..len])?;
        }
        let filled = self.entry.leave(walk);
        #[cfg(feature = "introspect")]
        slot.wrote(filled, pgdt_core::internal::Wrote::Copy);
        Ok(Bytes::from_owner(slot).slice(..filled))
    }
}

/// **Every method is answered here, none left to the trait's default**, which
/// a test holds it to: what the file is — its identity, its stored bytes, a
/// caller's ask that reading stop — is the file's to answer, and how the
/// entry's plaintext is read, its own.
impl super::BuiltOver for EntrySource {
    fn owner(&self) -> &Holdings {
        &self.holdings
    }
}

impl super::Sealed for EntrySource {
    /// Its decode, where it is compressed.
    fn readers(&self) -> Option<Arc<dyn Readers>> {
        self.decode.clone().map(|decoding| decoding as Arc<dyn Readers>)
    }
}

impl ByteRangeSource for EntrySource {
    fn read_range(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move { exactly(self.read_at_most(offset, len).await?, offset, len) })
    }

    fn read_at_most(
        &self,
        offset: u64,
        len: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes>> + Send + '_>> {
        Box::pin(async move {
            let Some(read) = self.blocking_read() else { return self.fill(offset, len).await };
            tokio::task::spawn_blocking(move || read.read_at_most(offset, len))
                .await
                .map_err(Error::join)?
        })
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let file = self.file.blocking_read()?;
        let decode = self.decode.as_ref().map(|decoding| Arc::clone(&decoding.decode));
        let pool = Arc::clone(self.pool.get_or_init(|| self.holdings.plaintext()));
        let entry = Arc::clone(&self.entry);
        Some(Arc::new(EntryRead { file, entry, decode, pool }))
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move {
            Ok(match self.entry.end() {
                Some(end) => Extent::Exact(end),
                None => Extent::Open { at_least: 0 },
            })
        })
    }

    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.file.modified()
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.file.stored_size()
    }

    /// None: no entry's is kept (`docs/design/decisions.md`, "D306").
    fn compression_index(&self) -> Option<super::CompressionIndex> {
        None
    }

    /// One, a reader starting further on walking everything before it, and a
    /// compressed entry's all one reader's, each more decoding it all again.
    fn partitions(&self, _range: Range<u64>, chunk: usize, _budget: u64) -> Partitioning {
        let whole = Partitioning::single(self.reader_bytes(chunk));
        if self.decode.is_some() { whole.by_one_reader() } else { whole }
    }

    fn parcel_decode_bytes(&self, _chunk: usize) -> Option<u64> {
        None
    }

    fn default_workers(&self) -> super::Recommendation {
        super::Recommendation::Workers(1)
    }

    /// A chunk, as a plain file's reader holds, and what a decode adds.
    fn default_worker_memory(&self, chunk: usize) -> Option<WorkerMemory> {
        let decoder = self.decode.as_ref().map_or(0, |decoding| decoding.decode.charged());
        Some(WorkerMemory::per_worker(self.reader_bytes(chunk)).decoding(decoder))
    }

    /// The file's to hear, whose readers are charged it.
    fn hint_entry_decode(&self, decoder: u64) {
        self.file.hint_entry_decode(decoder);
    }

    /// Its decode hears it too, which its stream may size as it is read.
    fn hint_floor(&self, floor: Option<RunFloor>) {
        if let Some(decoding) = &self.decode {
            decoding.decode.bound(floor.clone());
        }
        self.file.hint_floor(floor);
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.file.hint_cancellation(cancel);
    }

    fn remote_identity(&self) -> Option<RemoteIdentity> {
        self.file.remote_identity()
    }

    fn directory(&self) -> Option<&super::DirectoryFiles> {
        self.file.directory()
    }

    fn hint_in_flight_identity(&self, binds: bool) {
        self.file.hint_in_flight_identity(binds);
    }

    fn in_flight_unchecked(&self) -> Option<String> {
        self.file.in_flight_unchecked()
    }

    /// The file's: an entry's own checks are compared as a read meets its end.
    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.file.complete_reads()
    }
}

#[cfg(test)]
mod tests;
