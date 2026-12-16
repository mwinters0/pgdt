use pgdt_model::{DatabaseCollation, LocaleProvider, SchemaStatement};

use crate::ddl::classify;

fn database(stmt: &str) -> (String, Option<DatabaseCollation>, Option<String>) {
    match classify(stmt) {
        Some(SchemaStatement::Database { name, collation, encoding }) => {
            (name, collation, encoding)
        }
        other => panic!("{stmt}: expected a database, got {other:?}"),
    }
}

fn parse(stmt: &str) -> (String, Option<(LocaleProvider, String)>) {
    let (name, collation, _) = database(stmt);
    (name, collation.map(|DatabaseCollation { provider, locale }| (provider, locale)))
}

/// I114: every form `dumpDatabase` writes, as `pg_dump` 13 to 18 wrote them
/// for databases created so, and each provider's own option taken over the
/// `LOCALE` beside it, which orders nothing in an ICU or a built-in database.
#[test]
fn a_database_s_collation_is_its_provider_s_option() {
    use LocaleProvider::{Builtin, Icu, Libc};
    for (options, provider, locale) in [
        // v13 and v14, whose `LC_COLLATE` and `LC_CTYPE` are `LOCALE` where alike.
        ("ENCODING = 'UTF8' LOCALE = 'en_US.utf8'", Libc, "en_US.utf8"),
        ("ENCODING = 'UTF8' LC_COLLATE = 'C' LC_CTYPE = 'en_US.utf8'", Libc, "C"),
        ("ENCODING = 'SQL_ASCII' LOCALE_PROVIDER = libc LOCALE = 'C'", Libc, "C"),
        ("ENCODING = 'UTF8' LOCALE_PROVIDER = icu LOCALE = 'C' ICU_LOCALE = 'en-US'", Icu, "en-US"),
        (
            "ENCODING = 'UTF8' LOCALE_PROVIDER = icu LOCALE = 'en_US.utf8' ICU_LOCALE = 'C' \
             ICU_RULES = '&a < g'",
            Icu,
            "C",
        ),
        (
            "ENCODING = 'UTF8' LOCALE_PROVIDER = builtin LOCALE = 'en_US.utf8' \
             BUILTIN_LOCALE = 'C.UTF-8'",
            Builtin,
            "C.UTF-8",
        ),
        // Under `--binary-upgrade`, v15 to v17 and v18.
        (
            "OID = 16470 ENCODING = 'UTF8' LOCALE_PROVIDER = libc LOCALE = 'en_US.utf8' \
             COLLATION_VERSION = '2.41'",
            Libc,
            "en_US.utf8",
        ),
        (
            "OID = 16482 STRATEGY = FILE_COPY ENCODING = 'UTF8' LOCALE_PROVIDER = libc \
             LC_COLLATE = 'de_DE.utf8' LC_CTYPE = 'C' TABLESPACE = \"Fast\"",
            Libc,
            "de_DE.utf8",
        ),
    ] {
        let stmt = format!("CREATE DATABASE app WITH TEMPLATE = template0 {options};");
        let stated = Some((provider, locale.to_string()));
        assert_eq!(parse(&stmt), ("app".to_string(), stated), "{options}");
    }
}

/// The forms `createdb_opt_list` takes that `pg_dump` does not write, and a
/// collation claimed only where the options state one: no option, a `DEFAULT`
/// one, or a provider not known, leaves it unsaid rather than guessed.
#[test]
fn a_hand_written_database_is_read_as_the_server_reads_it() {
    let libc = |locale: &str| Some((LocaleProvider::Libc, locale.to_string()));
    for (stmt, name, collation) in [
        ("CREATE DATABASE app;", "app", None),
        ("create database \"My App\" locale 'C';", "My App", libc("C")),
        ("CREATE DATABASE App\n  CONNECTION LIMIT -1\n  LC_COLLATE='C'\n;", "app", libc("C")),
        ("CREATE DATABASE app IS_TEMPLATE true LOCALE = \"C\";", "app", libc("C")),
        ("CREATE DATABASE app LOCALE 'it''s';", "app", libc("it's")),
        ("CREATE DATABASE app LC_COLLATE DEFAULT LOCALE 'C';", "app", libc("C")),
        ("CREATE DATABASE app LOCALE = DEFAULT;", "app", None),
        ("CREATE DATABASE app LOCALE_PROVIDER = windows LOCALE = 'C';", "app", None),
        (
            "CREATE DATABASE app LOCALE_PROVIDER 'ICU' LOCALE 'und';",
            "app",
            Some((LocaleProvider::Icu, "und".to_string())),
        ),
    ] {
        assert_eq!(parse(stmt), (name.to_string(), collation), "{stmt}");
    }
}

/// I114: the encoding is the statement's `ENCODING`, a quoted name verbatim, whatever
/// the provider and beside a collation not known; the template's, so unsaid,
/// where the statement leaves it out.
#[test]
fn a_database_s_encoding_is_the_one_its_statement_names() {
    for (options, encoding) in [
        // As `pg_dump` v14 and v16 wrote it.
        ("WITH TEMPLATE = template0 ENCODING = 'WIN1251' LOCALE = 'C'", Some("WIN1251")),
        (
            "WITH TEMPLATE = template0 ENCODING = 'SQL_ASCII' LOCALE_PROVIDER = libc LOCALE = 'C'",
            Some("SQL_ASCII"),
        ),
        ("LOCALE_PROVIDER = windows ENCODING 'EUC_JP'", Some("EUC_JP")),
        ("encoding = 'utf-8'", Some("utf-8")),
        ("ENCODING LATIN1", Some("latin1")),
        ("ENCODING = 6", Some("6")),
        ("ENCODING = DEFAULT LOCALE = 'C'", None),
        ("LOCALE = 'C'", None),
        ("", None),
    ] {
        let stmt = format!("CREATE DATABASE app {options};");
        let (name, _, stated) = database(&stmt);
        assert_eq!((name.as_str(), stated.as_deref()), ("app", encoding), "{stmt}");
    }
}
