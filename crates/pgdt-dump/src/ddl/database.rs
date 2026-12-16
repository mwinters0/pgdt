//! `CREATE DATABASE`: the database's name and the collation and encoding its
//! options give it, taken from them as the server's `createdb` takes them.

use super::syntax::string_literal_prefix;
use crate::lex::strip_kw;
use pgdt_core::internal::Cursor;
use pgdt_model::{DatabaseCollation, LocaleProvider};

/// A `CREATE DATABASE`'s name and what its options give the database, each
/// `None` where none does, which a `pg_dump` one never leaves out.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct CreateDatabase {
    pub(super) name: String,
    /// `None` too where the options name a provider this build does not know.
    pub(super) collation: Option<DatabaseCollation>,
    /// The encoding's name: a quoted one verbatim, a bare word in lower case.
    pub(super) encoding: Option<String>,
}

/// `CREATE DATABASE <name> [WITH] [<option> [=] <value>]…;`.
///
/// **Which option names the locale is the provider's** (I114;
/// `docs/design/decisions.md`, "D301"): `LC_COLLATE` for
/// libc, `ICU_LOCALE` for ICU and `BUILTIN_LOCALE` for the built-in one, each
/// falling back to `LOCALE`, which sets them all. A statement naming no provider
/// is read as libc's: `pg_dump` writes the clause from v15, the first major
/// with another.
pub(super) fn parse_create_database(rest: &str) -> Option<CreateDatabase> {
    let mut cur = Cursor::new(rest.as_bytes());
    let name = cur.parse_ident()?;
    let options = options(&rest[cur.pos()..]);
    let provider = match stated(&options, "locale_provider") {
        None => Some(LocaleProvider::Libc),
        Some(provider) => match provider.to_ascii_lowercase().as_str() {
            "libc" => Some(LocaleProvider::Libc),
            "icu" => Some(LocaleProvider::Icu),
            "builtin" => Some(LocaleProvider::Builtin),
            _ => None,
        },
    };
    let collation = provider.and_then(|provider| {
        let own = match provider {
            LocaleProvider::Libc => stated(&options, "lc_collate"),
            LocaleProvider::Icu => stated(&options, "icu_locale"),
            LocaleProvider::Builtin => stated(&options, "builtin_locale"),
        };
        let locale = own.or_else(|| stated(&options, "locale"))?;
        Some(DatabaseCollation { provider, locale })
    });
    Some(CreateDatabase { name, collation, encoding: stated(&options, "encoding") })
}

/// What `options` gives the option `name`, where it is given a value.
fn stated(options: &[(String, Option<String>)], name: &str) -> Option<String> {
    options.iter().find(|(option, _)| option == name).and_then(|(_, value)| value.clone())
}

/// The options of a `CREATE DATABASE`, each name folded and beside its value: a
/// string's text or a word folded, `None` for `DEFAULT`, which the server takes
/// as the option left out. `CONNECTION LIMIT`, the one name of two words, is read
/// as its second. Reading ends at the first token no option is written with.
fn options(rest: &str) -> Vec<(String, Option<String>)> {
    let rest = rest.trim_start();
    let mut rest = strip_kw(rest, "WITH").unwrap_or(rest);
    let mut options = Vec::new();
    while let Some((name, after)) = word(rest) {
        let (name, after) = match (name.as_str(), word(after)) {
            ("connection", Some((limit, after))) => (limit, after),
            _ => (name, after),
        };
        let after = after.trim_start();
        let after = after.strip_prefix('=').unwrap_or(after).trim_start();
        // A number's sign, which no value read here has.
        let after = after.strip_prefix(['-', '+']).unwrap_or(after);
        let value = string_literal_prefix(after)
            .map(|(value, after)| (Some(value), after))
            .or_else(|| word(after).map(|(v, after)| ((v != "default").then_some(v), after)));
        let Some((value, after)) = value else { break };
        options.push((name, value));
        rest = after;
    }
    options
}

/// The word `s` opens with past any spacing, folded as an identifier is, and
/// what follows it.
fn word(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    let mut cur = Cursor::new(s.as_bytes());
    let word = cur.parse_ident()?;
    Some((word, &s[cur.pos()..]))
}

#[cfg(test)]
mod tests;
