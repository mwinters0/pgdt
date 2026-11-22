//! A run's columns settled over its table's DDL and each statement's header
//! ([`RunColumns`]), and its rows written in them.

use pgdt_model::TableDef;
use pgdt_model::internal::DatabaseMetadataExt;

use super::*;

/// A database declaring `public.t` as `columns`, each `(name, type,
/// generated)`.
fn database(columns: &[(&str, &str, bool)]) -> DatabaseMetadata {
    let mut db = DatabaseMetadata::empty(None);
    let columns = columns
        .iter()
        .map(|&(name, declared, generated)| ColumnDef {
            generated,
            ..ColumnDef::new(name, declared)
        })
        .collect();
    db.tables.insert("public.t".into(), TableDef::with_columns(columns));
    db
}

/// `public.t (id integer, g integer GENERATED …, v text)`.
fn with_generated() -> DatabaseMetadata {
    database(&[("id", "integer", false), ("g", "integer", true), ("v", "text", false)])
}

/// The run's names and every row its statements read.
fn run(
    database: Option<&DatabaseMetadata>,
    sql: &str,
) -> (Vec<String>, Vec<Result<String, Refusal>>) {
    let (columns, statements) = settled(database, sql);
    let rows = statements
        .into_iter()
        .flat_map(|(statement, read)| {
            assert_eq!(statement.refused, None, "{sql}");
            read.rows
        })
        .collect();
    (columns.map(|c| c.names().to_vec()).unwrap_or_default(), rows)
}

/// The construct refusing `sql`'s last row.
fn refused(database: Option<&DatabaseMetadata>, sql: &str) -> Refusal {
    run(database, sql).1.pop().unwrap().unwrap_err()
}

#[test]
fn a_plain_run_s_columns_are_the_declared_ones_but_a_generated_column() {
    let db = with_generated();
    let (names, rows) = run(Some(&db), "INSERT INTO public.t VALUES (1, DEFAULT, 'a');");
    assert_eq!((names, rows), (vec!["id".into(), "v".into()], vec![Ok("1\ta".into())]));
    // A `--column-inserts` run names them, as its `COPY` header does.
    let (names, _) = run(Some(&db), "INSERT INTO public.t (id, v) VALUES (1, 'a');");
    assert_eq!(names, ["id", "v"]);
}

#[test]
fn a_default_off_a_generated_column_and_a_value_on_one_refuse_the_row() {
    let db = with_generated();
    let sql = "INSERT INTO public.t VALUES (DEFAULT, DEFAULT, 'a');";
    assert_eq!(refused(Some(&db), sql), Refusal { construct: Construct::Default, at: 29 });
    let sql = "INSERT INTO public.t VALUES (1, 2, 'a');";
    assert_eq!(refused(Some(&db), sql), Refusal { construct: Construct::Generated, at: 32 });
    let sql = "INSERT INTO public.t (id, g, v) VALUES (1, DEFAULT, 'a');";
    assert_eq!(run(Some(&db), sql), (vec!["id".into(), "v".into()], vec![Ok("1\ta".into())]));
}

#[test]
fn with_no_ddl_and_no_column_list_the_columns_are_numbered_strings() {
    let db = DatabaseMetadata::empty(None);
    for database in [None, Some(&db)] {
        let (names, rows) = run(database, "INSERT INTO public.t VALUES (007, 1e3, 'x');");
        assert_eq!(names, ["column1", "column2", "column3"]);
        assert_eq!(rows, [Ok("7\t1000\tx".into())]);
    }
}

#[test]
fn with_no_ddl_a_default_in_the_run_s_first_tuple_is_a_column_it_does_not_state() {
    let db = DatabaseMetadata::empty(None);
    for database in [None, Some(&db)] {
        // Left out, the rest keeping their positions' numbers.
        let sql = "INSERT INTO public.t VALUES (1, DEFAULT, 'a'), (2, DEFAULT, NULL);\n\
                   INSERT INTO public.t VALUES (3, DEFAULT, 'c');\n\
                   INSERT INTO public.t (column3, column1) VALUES ('d', 4);";
        let (names, rows) = run(database, sql);
        assert_eq!(names, ["column1", "column3"]);
        let rows: Vec<_> = rows.into_iter().map(Result::unwrap).collect();
        assert_eq!(rows, ["1\ta", "2\t\\N", "3\tc", "4\td"]);
        // Every position, as `pg_dump` writes a table of generated columns.
        let (names, rows) = run(database, "INSERT INTO public.t VALUES (DEFAULT, DEFAULT);");
        assert_eq!((names, rows), (vec![], vec![Ok(String::new())]));
        // A later value there, in the founding statement or a later one.
        for sql in [
            "INSERT INTO public.t VALUES (1, DEFAULT), (2, 'b');",
            "INSERT INTO public.t VALUES (1, DEFAULT);\nINSERT INTO public.t VALUES (2, 'b');",
        ] {
            let at = sql.find("'b'").unwrap();
            let refusal = Refusal { construct: Construct::Columns, at };
            assert_eq!(refused(database, sql), refusal, "{sql}");
        }
        // A later `DEFAULT` where the first tuple held a value is the server's.
        for sql in [
            "INSERT INTO public.t VALUES (1, DEFAULT), (DEFAULT, DEFAULT);",
            "INSERT INTO public.t VALUES (1, DEFAULT);\nINSERT INTO public.t VALUES (DEFAULT, DEFAULT);",
        ] {
            let at = sql.rfind("(DEFAULT").unwrap() + 1;
            let refusal = Refusal { construct: Construct::Default, at };
            assert_eq!(refused(database, sql), refusal, "{sql}");
        }
        // A later statement of another width names another set, but where
        // it stops short of the left-out positions alone.
        for sql in [
            "INSERT INTO public.t VALUES (1, DEFAULT, 'a');\nINSERT INTO public.t VALUES (2);",
            "INSERT INTO public.t VALUES (1, DEFAULT);\nINSERT INTO public.t VALUES (2, DEFAULT, 'c');",
        ] {
            assert_eq!(refused(database, sql).construct, Construct::Columns, "{sql}");
        }
        let sql = "INSERT INTO public.t VALUES (1, DEFAULT);\nINSERT INTO public.t VALUES (2);";
        assert_eq!(run(database, sql).1, [Ok("1".into()), Ok("2".into())]);
        // A `DEFAULT` in a statement naming its columns is still the server's.
        let sql = "INSERT INTO public.t (a, b) VALUES (1, DEFAULT);";
        assert_eq!(refused(database, sql).construct, Construct::Default);
    }
}

#[test]
fn each_kept_column_takes_its_declared_class() {
    let db = database(&[("i", "integer", false), ("n", "text", false)]);
    let (_, rows) = run(Some(&db), "INSERT INTO public.t (n, i) VALUES (1.5, 1.5);");
    assert_eq!(rows, [Ok("1.5\t2".into())]);
}

#[test]
fn a_hand_written_statement_s_columns_are_reordered_by_name_to_the_run_s() {
    let db = with_generated();
    let sql = "INSERT INTO public.t (v, id) VALUES ('a', 1);\n\
               INSERT INTO public.t (id, v) VALUES (2, 'b');\n\
               INSERT INTO public.t VALUES (3, DEFAULT, 'c');\n\
               INSERT INTO public.t (g, id, v) VALUES (DEFAULT, 4, 'd');";
    let (names, rows) = run(Some(&db), sql);
    assert_eq!(names, ["v", "id"]);
    let rows: Vec<_> = rows.into_iter().map(Result::unwrap).collect();
    assert_eq!(rows, ["a\t1", "b\t2", "c\t3", "d\t4"]);
    // With no DDL, by name alike.
    let sql = "INSERT INTO t (a, b) VALUES (1, 'x');\nINSERT INTO t (b, a) VALUES ('y', 2);";
    assert_eq!(run(None, sql).1, [Ok("1\tx".into()), Ok("2\ty".into())]);
}

#[test]
fn a_statement_naming_another_set_than_its_run_s_first_is_refused() {
    let db = with_generated();
    for sql in [
        "INSERT INTO public.t (id, v) VALUES (1, 'a');\nINSERT INTO public.t (id) VALUES (2);",
        "INSERT INTO public.t VALUES (1, DEFAULT, 'a');\nINSERT INTO public.t VALUES (2);",
    ] {
        let at = sql.rfind('(').unwrap();
        assert_eq!(refused(Some(&db), sql), Refusal { construct: Construct::Columns, at }, "{sql}");
    }
    let sql = "INSERT INTO t VALUES (1, 'x');\nINSERT INTO t VALUES (2);";
    assert_eq!(refused(None, sql).construct, Construct::Columns);
}

#[test]
fn a_list_or_width_the_ddl_does_not_hold_is_refused() {
    let db = with_generated();
    // At the tuple, or at the first value past the columns.
    for (sql, at) in [
        ("INSERT INTO public.t (id, w) VALUES (1, 'a');", "(1"),
        ("INSERT INTO public.t (id, id) VALUES (1, 2);", "(1"),
        ("INSERT INTO public.t VALUES (1, DEFAULT, 'a', 'b');", "'b'"),
    ] {
        let at = sql.find(at).unwrap();
        assert_eq!(refused(Some(&db), sql), Refusal { construct: Construct::Columns, at }, "{sql}");
    }
    assert_eq!(refused(None, "INSERT INTO t (a, a) VALUES (1, 2);").construct, Construct::Columns);
}

#[test]
fn fewer_values_than_columns_fill_the_first_as_the_server_takes_them() {
    let db = with_generated();
    let (names, rows) = run(Some(&db), "INSERT INTO public.t VALUES (1);");
    assert_eq!((names, rows), (vec!["id".into()], vec![Ok("1".into())]));
    // `DEFAULT VALUES` names none.
    let (names, rows) = run(Some(&db), "INSERT INTO public.t DEFAULT VALUES;");
    assert_eq!((names, rows), (vec![], vec![Ok(String::new())]));
}

#[test]
fn a_table_of_generated_columns_lists_none() {
    let db = database(&[("a", "integer", true), ("b", "text", true)]);
    let (names, rows) = run(Some(&db), "INSERT INTO public.t VALUES (DEFAULT, DEFAULT);");
    assert_eq!((names, rows), (vec![], vec![Ok(String::new())]));
    let (names, _) = run(Some(&db), "INSERT INTO public.t DEFAULT VALUES;");
    assert!(names.is_empty());
}
