//! **One entry of a `--format=tar` archive, read through its member**: a plain
//! run of the archive's bytes once its header is found, so read and advised
//! as the file beneath it is (`docs/design/decisions.md`, "D314").

use std::future::Future;
use std::io::{Error as IoError, ErrorKind};
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use bytes::Bytes;
use tokio_util::sync::CancellationToken;

use pgdt_core::{ArchiveRefusal, EntryName, Error, Result};

use super::super::{
    BlockingRead, ByteRangeSource, CompressionIndex, DirectoryFiles, Extent, Recommendation,
    RemoteIdentity, WaitPolicy,
};
use super::{Hop, Member};
use crate::ledger::RunFloor;
use crate::parallelism::{Parallelism, WorkerMemory};
use crate::partition::Partitioning;

/// **The member holding the data of one entry of a tar, its offsets the
/// entry's**: found by the hop from where the last entry's data ended, at its
/// first read or its extent, and its data read from there as the file's bytes,
/// never past its stated size.
///
/// **What it is, how it is read and cut among readers, is the file's**: as
/// many readers as a plain dump's block, a tar's members being uncompressed
/// (I119). A read the file ends inside is the entry cut short
/// ([`ArchiveRefusal::EntryCut`]). A test holds it to answering every method
/// of the trait itself.
pub struct MemberSource {
    file: Arc<dyn ByteRangeSource>,
    found: Arc<Found>,
}

/// Where the hop starts, and the member it finds, once found.
struct Found {
    start: u64,
    name: Arc<EntryName>,
    member: OnceLock<Member>,
}

impl Found {
    fn cut(&self) -> Error {
        Error::ArchiveRefused(ArchiveRefusal::EntryCut(Arc::clone(&self.name)))
    }

    /// `read`, what the file holds of the `want` bytes asked of it.
    fn whole(&self, read: Bytes, want: usize) -> Result<Bytes> {
        match read.len() == want {
            true => Ok(read),
            false => Err(self.cut()),
        }
    }

    /// Where in the file up to `len` bytes at `offset` of the member are, and
    /// how many there are.
    fn within(member: Member, offset: u64, len: usize) -> (u64, usize) {
        let left = member.size.saturating_sub(offset);
        (member.data + offset.min(member.size), usize::try_from(left).map_or(len, |l| l.min(len)))
    }
}

impl MemberSource {
    /// The entry `name` of the tar `file` reads, its member's header at or
    /// past `start`. Reads nothing.
    pub fn new(file: Arc<dyn ByteRangeSource>, start: u64, name: Arc<EntryName>) -> Self {
        let found = Found { start, name, member: OnceLock::new() };
        Self { file, found: Arc::new(found) }
    }

    /// **The byte of the file just past its data**, once a read has found its
    /// member: where the next entry's is looked for
    /// (`docs/design/decisions.md`, "D307").
    pub fn data_end(&self) -> Option<u64> {
        self.found.member.get().map(Member::end)
    }

    async fn member(&self) -> Result<Member> {
        if let Some(member) = self.found.member.get() {
            return Ok(*member);
        }
        let hop = Hop::from(self.found.start, &self.found.name);
        let member = hop.awaiting(self.file.as_ref(), None).await?;
        let member = member.expect("a hop no token stops ends");
        Ok(*self.found.member.get_or_init(|| member))
    }
}

/// [`MemberSource`]'s read on the thread that calls it, through its file's.
struct MemberRead {
    file: Arc<dyn BlockingRead>,
    found: Arc<Found>,
}

impl BlockingRead for MemberRead {
    fn read_range(&self, offset: u64, len: usize) -> Result<Bytes> {
        exactly(self.read_at_most(offset, len)?, offset, len)
    }

    fn read_at_most(&self, offset: u64, len: usize) -> Result<Bytes> {
        let member = match self.found.member.get() {
            Some(member) => *member,
            None => {
                let hop = Hop::from(self.found.start, &self.found.name);
                let member = hop.blocking(self.file.as_ref())?;
                *self.found.member.get_or_init(|| member)
            }
        };
        let (at, want) = Found::within(member, offset, len);
        self.found.whole(self.file.read_at_most(at, want)?, want)
    }
}

/// `read`, `len` bytes at `offset` wanted of it, or that the member ends
/// short of them.
fn exactly(read: Bytes, offset: u64, len: usize) -> Result<Bytes> {
    match read.len() == len {
        true => Ok(read),
        false => Err(Error::Io(IoError::new(
            ErrorKind::UnexpectedEof,
            format!(
                "a tar's member ends {} bytes into the {len} read at offset {offset}",
                read.len()
            ),
        ))),
    }
}

impl ByteRangeSource for MemberSource {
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
            let (at, want) = Found::within(self.member().await?, offset, len);
            self.found.whole(self.file.read_at_most(at, want).await?, want)
        })
    }

    fn blocking_read(&self) -> Option<Arc<dyn BlockingRead>> {
        let (file, found) = (self.file.blocking_read()?, Arc::clone(&self.found));
        Some(Arc::new(MemberRead { file, found }))
    }

    fn extent(&self) -> Pin<Box<dyn Future<Output = Result<Extent>> + Send + '_>> {
        Box::pin(async move { Ok(Extent::Exact(self.member().await?.size)) })
    }

    fn modified(&self) -> Pin<Box<dyn Future<Output = Result<Option<SystemTime>>> + Send + '_>> {
        self.file.modified()
    }

    fn stored_size(&self) -> Pin<Box<dyn Future<Output = Result<u64>> + Send + '_>> {
        self.file.stored_size()
    }

    fn hint_read_size(&self, len: usize) {
        self.file.hint_read_size(len);
    }

    /// None: what indexes the file is the file's to save.
    fn compression_index(&self) -> Option<CompressionIndex> {
        None
    }

    /// The file's, over the member's bytes where its header has been read, as
    /// [`Self::extent`] reads it: a plan asks that first.
    ///
    /// Deficiency register: `deficiency: KD244` — the range is put in the file's
    /// offsets and the boundaries answered are left there, where the caller cuts
    /// in the member's. A plain file answers none, and a compressed one whose
    /// index is complete answers its units' starts: so a member lying further
    /// into the file than it is long is cut nowhere, one reader reading it, and
    /// any other is cut off its units' starts and not at all in as many bytes
    /// from its own as lie ahead of it. No row is read twice or left out.
    /// **(b) owned by P54**; closing it means the boundaries moved back by the
    /// same offset, and a test over a compressed tar of several units.
    fn partitions(&self, range: Range<u64>) -> Partitioning {
        let data = self.found.member.get().map_or(0, |member| member.data);
        self.file.partitions(range.start + data..range.end + data)
    }

    fn block_decode_bytes(&self) -> Option<u64> {
        self.file.block_decode_bytes()
    }

    fn default_workers(&self) -> Recommendation {
        self.file.default_workers()
    }

    fn default_worker_memory(&self) -> Option<WorkerMemory> {
        self.file.default_worker_memory()
    }

    fn hint_entry_decode(&self, decoder: u64) {
        self.file.hint_entry_decode(decoder);
    }

    fn hint_parallelism(&self, parallelism: Parallelism) {
        self.file.hint_parallelism(parallelism);
    }

    fn hint_floor(&self, floor: Option<RunFloor>) {
        self.file.hint_floor(floor);
    }

    fn hint_wait_policy(&self, policy: WaitPolicy) {
        self.file.hint_wait_policy(policy);
    }

    fn hint_parked(&self, parked: bool) {
        self.file.hint_parked(parked);
    }

    fn hint_cancellation(&self, cancel: CancellationToken) {
        self.file.hint_cancellation(cancel);
    }

    fn remote_identity(&self) -> Option<RemoteIdentity> {
        self.file.remote_identity()
    }

    fn directory(&self) -> Option<&DirectoryFiles> {
        self.file.directory()
    }

    fn hint_in_flight_identity(&self, binds: bool) {
        self.file.hint_in_flight_identity(binds);
    }

    fn in_flight_unchecked(&self) -> Option<String> {
        self.file.in_flight_unchecked()
    }

    fn complete_reads(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        self.file.complete_reads()
    }
}
