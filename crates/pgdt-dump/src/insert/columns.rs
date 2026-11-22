//! Which columns a run has: the names it lists, as a `COPY` of its table
//! lists them, and where each of a statement's positions goes in its row,
//! settled over the table's DDL and each statement's header
//! (`docs/design/roadmap-P8-inserts.md`, "Which columns a run has").
//!
//! A statement's positions are the columns it names, or with none named the
//! table's declared columns in order — the first as many as its tuples hold,
//! as the server takes them (I99) — or, with no DDL, `column1` … `columnN`.
//! A generated column among them is left out of the run's columns and its
//! position must hold `DEFAULT`, as `pg_dump` writes it. The run's first
//! statement founds its columns; each later one must name the same set, read
//! in the run's order.

use pgdt_core::internal::BareNumber;
use pgdt_model::{ColumnDef, DatabaseMetadata};

use super::{Construct, Header, Refusal, Tuple, Value, transcode};

/// The columns a run lists, and each one's class for a bare number.
#[derive(Debug, Clone)]
pub(crate) struct RunColumns {
    /// What a `COPY` of the table lists, in the order the run's first
    /// statement gives them.
    names: Vec<String>,
    /// One per name.
    classes: Vec<BareNumber>,
    /// The table's declared columns, each name with whether it is generated,
    /// where the DDL declares the table its statements name.
    declared: Option<Vec<(String, bool)>>,
}

/// Where one statement's positions go in its run's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    /// One per run column, in the run's order: the position its value is at.
    from: Vec<usize>,
    /// The positions a generated column fills, each of which holds
    /// `DEFAULT`.
    generated: Vec<usize>,
}

/// A statement's position: the column it fills, and whether that column is
/// generated.
type Target = (String, bool);

impl RunColumns {
    /// The columns of a run whose first statement has `header` and `first`
    /// as its first tuple, its table's declarations looked up in `database`
    /// and each kept one classed by `class`, and that statement's layout. A
    /// column with no declaration is a string's, as the server's `column<N>`
    /// for an unnamed `VALUES` list's is.
    pub(crate) fn found(
        database: Option<&DatabaseMetadata>,
        header: &Header,
        first: &Tuple<'_>,
        class: impl Fn(&ColumnDef) -> BareNumber,
    ) -> Result<(Self, Layout), Refusal> {
        let table = header.qualified_name();
        let columns: Option<Vec<&ColumnDef>> = database
            .filter(|db| db.tables.contains_key(&table))
            .map(|db| db.declared_columns(&table));
        let declared: Option<Vec<Target>> = columns
            .as_ref()
            .map(|columns| columns.iter().map(|c| (c.name.clone(), c.generated)).collect());
        // deficiency: KD186 — a value in a `GENERATED ALWAYS AS IDENTITY`
        // column under no `OVERRIDING SYSTEM VALUE` is read, where the server
        // refuses the statement: the DDL records no identity, `pg_dump`
        // declaring one by an `ALTER TABLE … ADD GENERATED` after the `CREATE
        // TABLE`, and `Header` no `OVERRIDING` clause, `pg_dump` writing one
        // wherever an identity is `ALWAYS` (`needs_override`). Recording both
        // refuses such a run. **(c) unowned**; promoted by a hand-written run
        // reaching a user.
        let targets = targets(declared.as_deref(), header, first)?;
        let mut names = Vec::new();
        let mut classes = Vec::new();
        for (name, _) in targets.iter().filter(|(_, generated)| !generated) {
            let column = columns.as_ref().and_then(|c| c.iter().find(|c| &c.name == name));
            classes.push(column.map_or(BareNumber::Text, |c| class(c)));
            names.push(name.clone());
        }
        let run = Self { names, classes, declared };
        let layout = run.place(&targets, first)?;
        Ok((run, layout))
    }

    /// The layout of a later statement of the run, with `header` and `first`
    /// as its first tuple: its columns reordered by name to the run's, a
    /// different set refused.
    pub(crate) fn layout(&self, header: &Header, first: &Tuple<'_>) -> Result<Layout, Refusal> {
        let targets = targets(self.declared.as_deref(), header, first)?;
        self.place(&targets, first)
    }

    /// The names the run lists, as its table's `COPY` header lists them.
    pub(crate) fn names(&self) -> &[String] {
        &self.names
    }

    /// Append `tuple`, of a statement laid out as `layout`, to `out` as one
    /// `COPY`-text row in the run's column order, as [`transcode()`] does,
    /// a field the server refuses to assign pushing its column's index to
    /// `refused`. A generated column's value but `DEFAULT` refuses the row.
    pub(crate) fn transcode(
        &self,
        layout: &Layout,
        src: &[u8],
        tuple: &Tuple<'_>,
        out: &mut Vec<u8>,
        refused: &mut Vec<usize>,
    ) -> Result<(), Refusal> {
        for &position in &layout.generated {
            let field = &tuple.fields[position];
            if field.value != Value::Default {
                return Err(Refusal { construct: Construct::Generated, at: field.span.start });
            }
        }
        let columns = layout.from.iter().copied().zip(self.classes.iter().copied());
        transcode(src, tuple, columns, out, refused)
    }

    /// `targets` placed in the run's columns: each kept one's position, in
    /// the run's order, where they are the run's set.
    fn place(&self, targets: &[Target], first: &Tuple<'_>) -> Result<Layout, Refusal> {
        let kept: Vec<usize> = (0..targets.len()).filter(|&k| !targets[k].1).collect();
        let at = |name: &String| kept.iter().copied().find(|&k| &targets[k].0 == name);
        let from: Option<Vec<usize>> = self.names.iter().map(at).collect();
        match from {
            Some(from) if from.len() == kept.len() => {
                let generated = (0..targets.len()).filter(|&k| targets[k].1).collect();
                Ok(Layout { from, generated })
            }
            _ => Err(Refusal { construct: Construct::Columns, at: first.start }),
        }
    }
}

/// The column each of a statement's positions fills: those `header` names,
/// or the first of `declared` its tuples' width reaches, or with neither
/// `column1` … `columnN`. A name `declared` lacks, a name given twice, and
/// more values than `declared` holds are refused, as the server refuses them.
fn targets(
    declared: Option<&[Target]>,
    header: &Header,
    first: &Tuple<'_>,
) -> Result<Vec<Target>, Refusal> {
    let refuse = |at| Refusal { construct: Construct::Columns, at };
    let width = first.fields.len();
    if header.columns.is_empty() {
        return match declared {
            Some(declared) if width > declared.len() => {
                Err(refuse(first.fields[declared.len()].span.start))
            }
            Some(declared) => Ok(declared[..width].to_vec()),
            None => Ok((1..=width).map(|n| (format!("column{n}"), false)).collect()),
        };
    }
    let mut targets: Vec<Target> = Vec::with_capacity(header.columns.len());
    for name in &header.columns {
        if targets.iter().any(|(named, _)| named == name) {
            return Err(refuse(first.start));
        }
        let generated = match declared {
            Some(declared) => match declared.iter().find(|(c, _)| c == name) {
                Some(&(_, generated)) => generated,
                None => return Err(refuse(first.start)),
            },
            None => false,
        };
        targets.push((name.clone(), generated));
    }
    Ok(targets)
}
