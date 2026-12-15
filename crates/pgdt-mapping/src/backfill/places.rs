//! **Where an archive's entries are, found as a pass needs them** in one that
//! does not say (`docs/design/decisions.md`, "D307"): walked to from the last
//! one placed, each told to the map as it is found, and what is past the end of
//! a file cut short told it too.

use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, EntryName, Error, Result};
use pgdt_dump::internal::{Frontier, entry_codec, mark_cut};
use pgdt_io::{entry_end, large_objects_end, member_end, tar_ends_whole};
use pgdt_model::{ArchiveEntry, ArchiveFormat, DumpIndex, EntryData};

use crate::context::PassContext;
use crate::forward::SaveThrottle;

/// What [`Places::walk_to`] met first.
pub(super) enum Walked {
    /// The entry asked for, its data block starting at `start` and its block
    /// the map's span at `block`.
    Reached { start: u64, block: usize },
    /// The end of what is to be placed, or of a file cut short.
    Ended,
    /// The caller's ask that the pass stop.
    Stopped,
}

/// How far a pass has placed the entries of the map it reads, and what it has
/// yet to save of it.
pub(super) struct Places {
    frontier: Option<Frontier>,
    throttle: SaveThrottle,
    /// Whether the map holds what no save has written.
    unsaved: bool,
    /// Whether the walk has been said, once a pass.
    said: bool,
}

impl Places {
    pub(super) fn of(index: &DumpIndex) -> Self {
        let frontier = Frontier::of(index);
        Self { frontier, throttle: SaveThrottle::new(), unsaved: false, said: false }
    }

    /// **Where the entry `name` is**, its block `index`'s span at `at`: as the
    /// archive states it or a pass found it, or walked to now, which moves the
    /// block to where it lies. Refused where the file ends ahead of it, and
    /// never [`Walked::Ended`].
    pub(super) async fn reach(
        &mut self,
        ctx: &PassContext<'_>,
        index: &mut DumpIndex,
        name: &Arc<EntryName>,
        at: usize,
    ) -> Result<Walked> {
        let archive = index.archive.as_deref().expect("a block in an entry is an archive's");
        match archive.entries[name.place as usize].data {
            EntryData::At(start) => Ok(Walked::Reached { start, block: at }),
            EntryData::None | EntryData::Cut => Err(refused(index, name)),
            EntryData::Unplaced => match self.walk_to(ctx, index, Some(name)).await? {
                Walked::Ended => Err(refused(index, name)),
                walked => Ok(walked),
            },
        }
    }

    /// **Place every entry ahead of `name`**, or with `None` every one, each
    /// walked over from where the last one ended and nothing of it decoded: a
    /// tar's hopped over from header to header, and its large objects, the
    /// last of its data, placed together where it ends whole
    /// (`docs/design/decisions.md`, "D314").
    async fn walk_to(
        &mut self,
        ctx: &PassContext<'_>,
        index: &mut DumpIndex,
        name: Option<&EntryName>,
    ) -> Result<Walked> {
        let tar = index.archive.as_deref().is_some_and(|a| a.format == ArchiveFormat::Tar);
        while let Some(frontier) = self.frontier {
            if !std::mem::replace(&mut self.said, true) {
                match tar {
                    true => tracing::info!(
                        "a tar does not say where each entry's data is: the file is read to find it",
                    ),
                    false => tracing::info!(
                        "the archive does not say where each entry's data is, having been written \
                         to a pipe or cut short: the file is read to find it",
                    ),
                }
            }
            let (next, start) = (Arc::clone(frontier.entry(index)), frontier.start(index));
            if name == Some(&*next) {
                return Ok(Walked::Reached { start, block: frontier.block() });
            }
            if tar && frontier.objects_alone(index) && tar_ends_whole(ctx.source()).await? {
                frontier.place_rest(index);
                (self.frontier, self.unsaved) = (None, true);
                continue;
            }
            let end = match tar {
                true => member_end(ctx.source(), start, &next, ctx.cancel()).await,
                false => entry_end(ctx.source(), start, &next, ctx.cancel()).await,
            };
            match end {
                Ok(Some(end)) => self.place(index, end),
                Ok(None) => return Ok(Walked::Stopped),
                Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(_))) => self.cut(index, &next),
                Err(error) => return Err(error),
            }
            self.save_if_due(ctx, index).await?;
        }
        Ok(Walked::Ended)
    }

    /// The frontier's entry ends at `end` in the file.
    fn place(&mut self, index: &mut DumpIndex, end: u64) {
        self.frontier = self.frontier.and_then(|frontier| frontier.place(index, end));
        self.unsaved = true;
    }

    /// The block at `at` in `index`'s spans was read, its entry's data ending at
    /// `end` in the file where it is an entry's: told to the map where that was
    /// the next to place, its block then the span before. Whether it was.
    pub(super) fn read(&mut self, index: &mut DumpIndex, at: usize, end: Option<u64>) -> bool {
        self.unsaved = true;
        let next = self.frontier.is_some_and(|frontier| frontier.block() == at);
        if next {
            self.place(index, end.expect("an entry read out has met its end"));
        }
        next
    }

    /// The file ends inside the data of the entry `name`, the next to be placed
    /// or one placed already.
    pub(super) fn cut(&mut self, index: &mut DumpIndex, name: &EntryName) {
        match self.frontier.take_if(|frontier| **frontier.entry(index) == *name) {
            Some(frontier) => frontier.cut(index),
            None => mark_cut(index, name),
        }
        self.unsaved = true;
    }

    /// Save the map where the throttle says it is worth it.
    pub(super) async fn save_if_due(
        &mut self,
        ctx: &PassContext<'_>,
        index: &DumpIndex,
    ) -> Result<()> {
        if self.throttle.due() {
            self.throttle.save(ctx, index).await?;
            self.unsaved = false;
        }
        Ok(())
    }

    /// Save what no save has written, where a refusal is about to end the pass.
    pub(super) async fn bank(&self, ctx: &PassContext<'_>, index: &DumpIndex) -> Result<()> {
        match self.unsaved {
            true => ctx.save(index).await,
            false => Ok(()),
        }
    }

    /// **Answer for the whole of an archive whose every block is read**: its
    /// large objects, which lie past them, walked over where no place is stated,
    /// and where one is only if the last of them do not end as they should; then refused at the first entry
    /// the file ends before the end of. `false` is the caller's ask that the
    /// pass stop.
    pub(super) async fn finish(
        &mut self,
        ctx: &PassContext<'_>,
        index: &mut DumpIndex,
    ) -> Result<bool> {
        if let Walked::Stopped = self.walk_to(ctx, index, None).await? {
            return Ok(false);
        }
        let Some(archive) = index.archive.as_deref() else { return Ok(true) };
        // A tar's large objects were walked, or found whole, by the walk.
        if archive.format != ArchiveFormat::Custom {
            if archive.format == ArchiveFormat::Directory {
                self.find_objects(ctx, index).await?;
            }
            return match index.archive.as_deref().and_then(|archive| archive.cut()) {
                Some(first) => Err(refused(index, first)),
                None => Ok(true),
            };
        }
        // The last not known to be cut, each ahead of it ending where the next
        // one starts.
        let placed = |entry: &ArchiveEntry| match entry.data {
            EntryData::At(start) => Some((start, Arc::clone(&entry.name))),
            EntryData::None | EntryData::Unplaced | EntryData::Cut => None,
        };
        let last = archive.entries.iter().rev().find_map(placed);
        if let Some((start, name)) = last.filter(|(_, name)| name.table.is_none()) {
            let span = index.spans.iter().rfind(|span| span.start == start);
            let end = span.expect("an entry placed has its span").end;
            if !large_objects_end(ctx.source(), end).await? {
                match entry_end(ctx.source(), start, &name, ctx.cancel()).await {
                    Ok(Some(_)) => {}
                    Ok(None) => return Ok(false),
                    Err(Error::ArchiveRefused(ArchiveRefusal::EntryCut(_))) => {
                        self.cut(index, &name);
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        match index.archive.as_deref().and_then(|archive| archive.cut()) {
            Some(first) => Err(refused(index, first)),
            None => Ok(true),
        }
    }

    /// **That every large object a directory's listings name has a file**, a
    /// `stat` each and none opened: a listing naming one that is not there
    /// leaves its entry cut. An object's file cut short goes unseen
    /// (`docs/design/decisions.md`, "D312").
    async fn find_objects(&mut self, ctx: &PassContext<'_>, index: &mut DumpIndex) -> Result<()> {
        let files = ctx.source().directory().expect("a directory archive's source is one");
        let archive = index.archive.as_deref().expect("a directory archive");
        let listings = archive
            .entries
            .iter()
            .filter(|entry| entry.name.table.is_none() && matches!(entry.data, EntryData::At(_)));
        let mut missing = Vec::new();
        for entry in listings {
            let listing = entry.file.as_ref().and_then(|file| file.found.clone());
            let listing = listing.expect("a placed entry's file was found");
            let (dump_id, codec) = (entry.name.dump_id, entry_codec(entry));
            if files.object_missing(listing, dump_id, codec).await?.is_some() {
                missing.push(Arc::clone(&entry.name));
            }
        }
        for name in missing {
            self.cut(index, &name);
        }
        Ok(())
    }

    /// **Whether a parse passes over the block of the entry `name`**, whose
    /// directory's file is not whole: it condemns no other, so the parse reads
    /// every one that is and is refused by it at its end ([`Self::finish`],
    /// `docs/design/decisions.md`, "D312").
    pub(super) fn passes(index: &DumpIndex, name: &EntryName) -> bool {
        let archive = index.archive.as_deref().expect("a block in an entry is an archive's");
        let entry = &archive.entries[name.place as usize];
        archive.format == ArchiveFormat::Directory && entry.data == EntryData::Cut
    }
}

/// **The refusal of the entry `name` of `index`'s archive, whose data is not
/// all there**: the file ends before its end, or in a directory its own file
/// is not whole.
pub(super) fn refused(index: &DumpIndex, name: &Arc<EntryName>) -> Error {
    let archive = index.archive.as_deref().expect("an entry is an archive's");
    Error::ArchiveRefused(archive.cut_refusal(name))
}
