//! **A directory archive's listing of large objects read**, a line an object,
//! and each object's file found as `pg_restore` finds it, none opened
//! (`docs/design/decisions.md`, "D312"); decoded in order where the listing is
//! compressed ("D313").

use std::io::{BufRead, Read};
use std::path::Path;
use std::sync::Arc;

use pgdt_core::{ArchiveRefusal, Error, Result};

use super::files::{DirectoryFiles, look_for};
use super::small_file::SmallFile;
use crate::source::compressed::EntryCodec;

impl DirectoryFiles {
    /// **The first large object the listing `listing` names whose file is not
    /// there**, of the entry `dump_id`, or `None` where each is: each line
    /// `<oid> <name>`, as `pg_restore` reads one (I117), the file found as
    /// [`Self::find`] finds one and none opened. A line not so, or naming a
    /// path, is refused. Read a line at a time on one blocking thread, decoded
    /// by `codec` where it is compressed, a `stat` a name tried.
    pub async fn object_missing(
        &self,
        listing: String,
        dump_id: u32,
        codec: Option<EntryCodec>,
    ) -> Result<Option<String>> {
        let path: Arc<Path> = self.path().into();
        tokio::task::spawn_blocking(move || object_missing(&path, &listing, dump_id, codec))
            .await
            .map_err(Error::join)?
    }
}

/// What [`Error::File`] says was being done to a listing that did not read.
const READ_LISTING: &str = "read the large objects' listing at";

/// [`DirectoryFiles::object_missing`], on the calling thread.
fn object_missing(
    directory: &Path,
    listing: &str,
    dump_id: u32,
    codec: Option<EntryCodec>,
) -> Result<Option<String>> {
    let path = directory.join(listing);
    let file = std::fs::File::open(&path).map_err(|e| Error::file(READ_LISTING, &path, e))?;
    let file: Box<dyn Read> = match codec {
        None => Box::new(file),
        Some(codec) => Box::new(SmallFile::new(file, codec)?),
    };
    // What its codec says of it is said of its entry's data.
    let failed = |e: std::io::Error| match Error::from(e) {
        Error::Codec { codec, cause } => {
            let found = cause.to_string();
            Error::ArchiveRefused(ArchiveRefusal::EntryUndecodable { dump_id, codec, found })
        }
        Error::Io(e) => Error::file(READ_LISTING, &path, e),
        other => other,
    };
    let mut lines = std::io::BufReader::new(file);
    let (mut line, mut offset) = (Vec::new(), 0);
    loop {
        line.clear();
        let read = lines.read_until(b'\n', &mut line).map_err(failed)?;
        if read == 0 {
            return Ok(None);
        }
        let name = object_file(&line).ok_or_else(|| {
            let found = format!("the line {:?}", String::from_utf8_lossy(&line));
            Error::ArchiveRefused(ArchiveRefusal::EntryDamaged { dump_id, offset, found })
        })?;
        if name.contains('/') {
            let name = name.to_owned();
            return Err(Error::ArchiveRefused(ArchiveRefusal::FileName { dump_id, name }));
        }
        if look_for(directory, name)?.is_none() {
            return Ok(Some(name.to_owned()));
        }
        offset += read as u64;
    }
}

/// The file a listing's `line` names, `<oid> <name>` with its newline or, the
/// last, without, or `None` where it is not one.
fn object_file(line: &[u8]) -> Option<&str> {
    let line = std::str::from_utf8(line).ok()?;
    let (oid, name) = line.strip_suffix('\n').unwrap_or(line).split_once(' ')?;
    let valid = oid.parse::<u32>().is_ok() && !name.is_empty();
    valid.then_some(name).filter(|name| !name.contains(char::is_whitespace))
}
