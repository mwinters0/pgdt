//! The fixtures holding a field PostgreSQL's input function refuses, which a
//! data-level parse fails on (`docs/design/roadmap.md`, "A literal is
//! guaranteed in `*_out`'s form and never read past `*_in`'s"), and how a sweep
//! maps one past it, behind `mapping`. One list for every crate's sweeps.
//!
//! `pgdt-query`'s `tests/decode.rs`'s
//! `every_refused_field_fails_a_data_level_parse_reading_it` holds each row to
//! the refusal it names.

use std::path::Path;

#[cfg(feature = "mapping")]
use pgdt_mapping::statistics::{StatisticsLevel, StatisticsRequest, StatisticsTarget};

/// A field PostgreSQL refuses, held by some majors' copies of a fixture: a
/// data-level parse fails on it, naming its table and column, and a query
/// decoding it refuses it.
pub struct RefusedField {
    /// `<schema>/<flag-set>`.
    pub fixture: &'static str,
    /// The majors whose copy holds it.
    pub versions: &'static [u32],
    pub table: &'static str,
    pub column: &'static str,
}

pub const REFUSED_FIELDS: &[RefusedField] = &[
    RefusedField {
        // `--extra-float-digits=0` rounds `DBL_MAX` past itself (I57), which
        // `float8in` refuses (I59).
        fixture: "types/extra-float-digits-0",
        versions: &crate::VERSIONS,
        table: "public.t_extremes",
        column: "v_double",
    },
    // A plain run writes `shuffle_z`'s values, `note` first, through its
    // root, whose first column is `id` (I101): `int4in` refuses the note.
    // Which rows the load hashes to `shuffle_z` follows the enum's OIDs, which
    // move on regeneration (D69); at the current pins every major's does.
    shuffle("partitions/inserts"),
    shuffle("partitions/rows-per-insert"),
    shuffle("partitions/on-conflict-do-nothing"),
];

/// `public.shuffle.id` in every major's copy of `fixture`, a plain `INSERT`
/// set of `partitions`.
const fn shuffle(fixture: &'static str) -> RefusedField {
    RefusedField { fixture, versions: &crate::VERSIONS, table: "public.shuffle", column: "id" }
}

/// The refused field `path` holds, where it is a copy of a fixture holding
/// one.
pub fn refused_field(path: &Path) -> Option<&'static RefusedField> {
    let major = path.parent().and_then(Path::parent).and_then(Path::file_name);
    let major = major.and_then(|major| major.to_str()?.parse::<u32>().ok());
    REFUSED_FIELDS.iter().find(|r| {
        path.ends_with(Path::new(r.fixture).with_extension("sql"))
            && major.is_some_and(|major| r.versions.contains(&major))
    })
}

impl RefusedField {
    /// The `--statistics-level` entry putting the column at the metadata
    /// level, where nothing keys it.
    pub fn statistics_level(&self) -> String {
        format!("{}.{}=metadata", self.table, self.column)
    }
}

/// What a sweep maps `path` at: every table and column at the data level, but a
/// column holding a field PostgreSQL refuses ([`past_refused`]).
#[cfg(feature = "mapping")]
pub fn sweep_request(path: &Path) -> StatisticsRequest {
    past_refused(path, &StatisticsRequest::DATA)
}

/// `request`, but for a column of `path` holding a field PostgreSQL refuses,
/// which goes unkeyed at the metadata level while its table is censused and
/// gathered.
#[cfg(feature = "mapping")]
pub fn past_refused(path: &Path, request: &StatisticsRequest) -> StatisticsRequest {
    let mut request = request.clone();
    if let Some(refused) = refused_field(path) {
        let target = StatisticsTarget::Column {
            table: refused.table.to_string(),
            column: refused.column.to_string(),
        };
        request.selection.overrides.push((target, StatisticsLevel::Metadata));
    }
    request
}
