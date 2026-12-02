//! A block's header: the table a `COPY` block or an `INSERT` run holds rows
//! of, and its columns. Persisted in the cache by `pgdt-model`, so an edit here
//! is one asking whether the cache format bumps (`docs/design/decisions.md`,
//! "D68").
//!
//! **A name carries `Copy` only where what it holds was `COPY` in the dump**:
//! [`BlockHeader`] holds a run's too, so it is not `CopyHeader`, while
//! [`parse_copy_header`](crate::parse_copy_header), reading the `COPY` line, is.
//! Not every block's header in `copy.rs`, the `COPY` line's grammar, which no
//! run's header is parsed by.

use serde::{Deserialize, Serialize};

/// **What a block holds rows of**: its table and the columns its rows hold, in
/// order. A `COPY` block's is its header line as [`parse_copy_header`] reads
/// it; an `INSERT` run's is founded over the DDL, its columns as a `COPY` of
/// its table would list them, and is parsed from no line.
///
/// [`parse_copy_header`]: crate::parse_copy_header
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockHeader {
    /// Schema qualifier, if the table's name has one.
    pub schema: Option<String>,
    /// Table name, unquoted and case-folded per SQL identifier rules.
    pub table: String,
    /// Column names in the order the data columns appear. Empty when a
    /// `COPY` header carried no column list, which `pg_dump` writes only
    /// where no column is copied (I5).
    pub columns: Vec<String>,
}

impl BlockHeader {
    /// `schema.table`, or just `table` when unqualified. Not re-quoted.
    pub fn qualified_name(&self) -> String {
        match &self.schema {
            Some(schema) => format!("{schema}.{}", self.table),
            None => self.table.clone(),
        }
    }

    /// Whether this header refers to `name`, which may be given qualified
    /// (`schema.table`) or bare (`table`, matching any schema).
    pub fn matches(&self, name: &str) -> bool {
        match name.split_once('.') {
            Some((schema, table)) => self.schema.as_deref() == Some(schema) && self.table == table,
            None => self.table == name,
        }
    }
}
