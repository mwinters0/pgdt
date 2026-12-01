//! Which columns a run has: the names it lists, as a `COPY` of its table
//! lists them, and where each of a statement's positions goes in its row,
//! settled over the table's DDL and each statement's header
//! (`docs/design/roadmap-P8-inserts.md`, "Which columns a run has").
//!
//! A statement's positions are the columns it names, or with none named the
//! table's declared columns in order — the first as many as its tuples hold,
//! as the server takes them (I99) — or, with no DDL, `column1` … `columnN`.
//! A generated column among them is left out of the run's columns and its
//! position must hold `DEFAULT`, as `pg_dump` writes it. With no DDL and no
//! column list nothing is known to be generated, so a position the run's
//! first tuple holds `DEFAULT` in is a column the run does not state, left
//! out as a generated one is, the rest keeping their numbers. The run's first statement founds
//! its columns; each later one must name the same set, read in the run's
//! order.

use pgdt_core::internal::{BareNumber, BitString};

use super::{Construct, Header, Refusal, RowOut, Tuple, Value, transcode};

/// **A column a run's table declares**, as the DDL its pass holds declares
/// it, in the order the server gives them: its name, whether it is generated,
/// and its class for a bare number and for a bit-string constant, which the
/// crate above that reads types gives it. What a run's columns are founded
/// over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredColumn {
    pub name: String,
    pub generated: bool,
    pub class: BareNumber,
    pub bits: BitString,
}

/// The names a `COPY` of a table declaring `declared` lists: every column
/// but a generated one, in order — a run's columns where none was founded.
pub(crate) fn listed(declared: &[DeclaredColumn]) -> Vec<String> {
    declared.iter().filter(|c| !c.generated).map(|c| c.name.clone()).collect()
}

/// The columns a run lists, and each one's class for a bare number and for a
/// bit-string constant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunColumns {
    /// What a `COPY` of the table lists, in the order the run's first
    /// statement gives them.
    names: Vec<String>,
    /// One per name.
    classes: Vec<(BareNumber, BitString)>,
    /// The columns a statement naming none fills, in order, each with whether
    /// the run leaves it out: the table's declared columns, where the DDL
    /// declares the table its statements name, or with no DDL `column1` …
    /// `columnN` as the run's first tuple settled them, where its statement
    /// named none.
    positions: Option<Vec<Target>>,
    /// Whether `positions` is the DDL's, so a value where it leaves a column
    /// out is one the server refuses, rather than a column the run's first
    /// tuple did not state.
    declared: bool,
}

/// Where one statement's positions go in its run's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    /// One per run column, in the run's order: the position its value is at.
    from: Vec<usize>,
    /// The positions a column the run leaves out fills, each of which holds
    /// `DEFAULT`.
    generated: Vec<usize>,
}

impl Layout {
    /// The position of the token each of the run's columns takes from
    /// `tuple`, a tuple of the statement laid out so, in the run's order.
    pub(crate) fn fields<'t>(&'t self, tuple: &'t Tuple<'_>) -> impl Iterator<Item = usize> + 't {
        self.from.iter().map(|&position| tuple.fields[position].span.start)
    }
}

/// A statement's position: the column it fills, and whether the run leaves
/// that column out — a generated one, or with no DDL one the run's first
/// tuple held `DEFAULT` in.
type Target = (String, bool);

impl RunColumns {
    /// The columns of a run whose first statement has `header` and `first`
    /// as its first tuple, its table declaring `declared` where the DDL
    /// declares it, and that statement's layout. A column with no
    /// declaration is a string's, a bare number or a bit-string constant in
    /// it written as the server's output of the constant it makes; with no
    /// declaration and no column list, a
    /// position `first` holds `DEFAULT` in is left out.
    pub(crate) fn found(
        declared: Option<&[DeclaredColumn]>,
        header: &Header,
        first: &Tuple<'_>,
    ) -> Result<(Self, Layout), Refusal> {
        let positions: Option<Vec<Target>> =
            declared.map(|columns| columns.iter().map(|c| (c.name.clone(), c.generated)).collect());
        // deficiency: KD186 — a value in a `GENERATED ALWAYS AS IDENTITY`
        // column under no `OVERRIDING SYSTEM VALUE` is read, where the server
        // refuses the statement: the DDL records no identity, `pg_dump`
        // declaring one by an `ALTER TABLE … ADD GENERATED` after the `CREATE
        // TABLE`, and `Header` no `OVERRIDING` clause, `pg_dump` writing one
        // wherever an identity is `ALWAYS` (`needs_override`). Recording both
        // refuses such a run. **(c) unowned**; promoted by a hand-written run
        // reaching a user.
        let targets = match (&positions, header.columns.is_empty()) {
            (None, true) => first
                .fields
                .iter()
                .enumerate()
                .map(|(k, field)| (format!("column{}", k + 1), field.value == Value::Default))
                .collect(),
            _ => targets(positions.as_deref(), header, first)?,
        };
        let mut names = Vec::new();
        let mut classes = Vec::new();
        for (name, _) in targets.iter().filter(|(_, left_out)| !left_out) {
            let column = declared.and_then(|c| c.iter().find(|c| &c.name == name));
            classes
                .push(column.map_or((BareNumber::Text, BitString::Digits), |c| (c.class, c.bits)));
            names.push(name.clone());
        }
        let run = match positions {
            Some(declared) => Self { names, classes, positions: Some(declared), declared: true },
            None if header.columns.is_empty() => {
                Self { names, classes, positions: Some(targets.clone()), declared: false }
            }
            None => Self { names, classes, positions: None, declared: false },
        };
        let layout = run.place(&targets, first)?;
        Ok((run, layout))
    }

    /// The layout of a later statement of the run, with `header` and `first`
    /// as its first tuple: its columns reordered by name to the run's, a
    /// different set refused.
    pub(crate) fn layout(&self, header: &Header, first: &Tuple<'_>) -> Result<Layout, Refusal> {
        let targets = targets(self.positions.as_deref(), header, first)?;
        self.place(&targets, first)
    }

    /// The same columns in the order `names` gives them, where `names` is as
    /// long as the run's and names only its columns, each once as a block's
    /// header does (a repeated name is not caught here): a run resumed past its
    /// first statement founds its columns in the order its block lists them
    /// (`docs/design/decisions.md`, "D181").
    pub(crate) fn ordered(self, names: &[String]) -> Option<Self> {
        if names.len() != self.names.len() {
            return None;
        }
        let at = |name: &String| self.names.iter().position(|n| n == name);
        let from: Vec<usize> = names.iter().map(at).collect::<Option<_>>()?;
        let classes = from.iter().map(|&k| self.classes[k]).collect();
        Some(Self { names: names.to_vec(), classes, ..self })
    }

    /// The names the run lists, as its table's `COPY` header lists them.
    pub(crate) fn names(&self) -> &[String] {
        &self.names
    }

    /// Whether a column of the run takes a bare number as an object
    /// identifier ([`BareNumber::Oid`]), which writes a negative one wrapped
    /// (`docs/design/decisions.md`, "D189").
    pub(crate) fn holds_oid(&self) -> bool {
        self.classes.iter().any(|&(class, _)| class == BareNumber::Oid)
    }

    /// Append `tuple`, of a statement laid out as `layout`, to `out` as one
    /// `COPY`-text row in the run's column order, as [`transcode()`] does,
    /// a field the server refuses to assign pushing its column's index to
    /// `refused`. A value but `DEFAULT` where the run leaves a column out
    /// refuses the row: a generated column's, or with no DDL a column the
    /// run's first tuple did not state.
    pub(crate) fn transcode(
        &self,
        layout: &Layout,
        tuple: &Tuple<'_>,
        out: &mut impl RowOut,
        refused: &mut Vec<usize>,
    ) -> Result<(), Refusal> {
        for &position in &layout.generated {
            let field = &tuple.fields[position];
            if field.value != Value::Default {
                let construct =
                    if self.declared { Construct::Generated } else { Construct::Columns };
                return Err(Refusal { construct, at: field.span.start });
            }
        }
        let columns =
            layout.from.iter().zip(&self.classes).map(|(&at, &(class, bits))| (at, class, bits));
        transcode(tuple, columns, out, refused)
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
/// more values than `declared` holds are refused. `declared` is a run's
/// `positions`: the DDL's, refusing as the server does, or a no-DDL run's own,
/// refusing what its first statement did not found.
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
