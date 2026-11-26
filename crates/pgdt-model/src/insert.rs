//! What a statement's refusal reads of [`Construct`]: the words naming it.
//! The shapes are the cache's (`crate::persisted::insert`).

use crate::Construct;

impl Construct {
    /// **What it is, in a refusal's words**: the clause a read refusing a
    /// statement for it names.
    pub fn describe(self) -> &'static str {
        match self {
            Self::With => "`WITH … INSERT`",
            Self::Select => "a source other than `VALUES` or `DEFAULT VALUES`",
            Self::OverridingUserValue => {
                "`OVERRIDING USER VALUE`, under which the restoring server replaces an identity column's values"
            }
            Self::OnConflict => "an `ON CONFLICT` clause other than a bare `DO NOTHING`",
            Self::Returning => "`RETURNING`",
            Self::Cast => "a cast or a typed literal",
            Self::FunctionCall => "a function call",
            Self::Operator => "an operator applied to a value",
            Self::Expression => "an expression in a value's place",
            Self::Default => {
                "`DEFAULT` in a column the run lists, whose value is the restoring server's"
            }
            Self::Assignment => {
                "a bare number whose value in its column is the restoring server's, or of a type no known cast reaches"
            }
            Self::Literal => "a constant this build does not read",
            Self::VerticalTab => {
                "an escape string's `\\v`, which PostgreSQL 17 reads as a vertical tab and 13 to 16 as `v`"
            }
            Self::Columns => {
                "a column list or a width its table's DDL, or its run's first statement, does not hold"
            }
            Self::Generated => "a value in a generated column's place",
            Self::Syntax => "something no server reads as an `INSERT`",
        }
    }
}
