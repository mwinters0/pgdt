//! What an archive states beside its spans, as `info --json` exports it: as
//! the cache holds it under `--detail`, and without it each entry less the
//! places a read enters its data at, which grow with that data
//! (`docs/design/decisions.md`, "D67").
//!
//! The shorter export's types restate the model's, on the terms
//! [`super::spans`] states.

use pgdt_core::EntryName;
use pgdt_model::{
    Archive, ArchiveEntry, ArchiveFormat, ArchiveMethod, ArchiveSection, ArchiveTime,
    ArchiveVersion, EntryData, EntryFile,
};
use serde::{Serialize, Serializer};

/// An archive, whole under `detail` and a [`BriefArchive`] otherwise.
pub(super) struct ArchiveJson<'a> {
    pub(super) archive: &'a Archive,
    pub(super) detail: bool,
}

impl Serialize for ArchiveJson<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.detail {
            self.archive.serialize(serializer)
        } else {
            BriefArchive::of(self.archive).serialize(serializer)
        }
    }
}

/// An [`Archive`], its entries brief.
#[derive(Serialize)]
struct BriefArchive<'a> {
    format: ArchiveFormat,
    version: ArchiveVersion,
    method: ArchiveMethod,
    created: ArchiveTime,
    entries: BriefEntries<'a>,
}

impl<'a> BriefArchive<'a> {
    fn of(archive: &'a Archive) -> Self {
        let Archive { format, version, method, created, entries } = archive;
        Self {
            format: *format,
            version: *version,
            method: *method,
            created: *created,
            entries: BriefEntries(entries),
        }
    }
}

/// An archive's entries, each a [`BriefEntry`], written one at a time.
struct BriefEntries<'a>(&'a [ArchiveEntry]);

impl Serialize for BriefEntries<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(BriefEntry::of))
    }
}

/// An [`ArchiveEntry`] less its places.
#[derive(Serialize)]
struct BriefEntry<'a> {
    name: &'a EntryName,
    section: ArchiveSection,
    method: Option<ArchiveMethod>,
    data: EntryData,
    file: Option<&'a EntryFile>,
}

impl<'a> BriefEntry<'a> {
    fn of(entry: &'a ArchiveEntry) -> Self {
        let ArchiveEntry { name, section, method, data, places: _, file } = entry;
        Self { name, section: *section, method: *method, data: *data, file: file.as_ref() }
    }
}
