//! A bare number assigned by each class, as `scan.l`, `make_const` and the
//! column's cast make it.

use super::super::number::{Assigned, assign};
use super::*;

/// What `token` assigned as `class` gives, and its bytes.
fn assigned(token: &str, class: BareNumber) -> (Assigned, String) {
    let mut out = Vec::new();
    let assigned = assign(token.as_bytes(), class, &mut out);
    (assigned, String::from_utf8(out).unwrap())
}

fn written(token: &str, class: BareNumber) -> String {
    let (assigned, out) = assigned(token, class);
    assert_eq!(assigned, Assigned::Written, "{token} as {class:?}");
    out
}

fn refused(token: &str, class: BareNumber) {
    assert_eq!(assigned(token, class).0, Assigned::Refused, "{token} as {class:?}");
}

#[test]
fn an_integer_column_takes_an_integer_and_rounds_a_numeric_half_away_from_zero() {
    for (token, want) in [
        ("007", "7"),
        ("-0", "0"),
        ("+5", "5"),
        ("1_000", "1000"),
        ("1.5", "2"),
        ("2.5", "3"),
        ("-2.5", "-3"),
        ("0.4", "0"),
        ("-0.4", "0"),
        ("-0.5", "-1"),
        ("9.5", "10"),
        ("1e3", "1000"),
        ("1.5e1", "15"),
        ("1e-1", "0"),
        (".5", "1"),
        ("5.", "5"),
        ("99999999999999999999", "99999999999999999999"),
    ] {
        assert_eq!(written(token, BareNumber::Integer), want, "{token}");
    }
}

#[test]
fn a_numeric_and_a_float_column_read_the_spelling_and_a_zero_has_no_sign() {
    for class in [BareNumber::Numeric, BareNumber::Float] {
        for (token, want) in [
            ("+1.5e+3", "1.5e+3"),
            ("-2.5E-1", "-2.5E-1"),
            ("1_000.000_1", "1000.0001"),
            (".5", ".5"),
            ("-0", "0"),
            ("-0.0", "0.0"),
            ("-0e5", "0e5"),
        ] {
            assert_eq!(written(token, class), want, "{token} as {class:?}");
        }
    }
}

#[test]
fn a_string_column_reads_the_constants_output() {
    for (token, want) in [
        ("007", "7"),
        ("-0", "0"),
        ("+1_000", "1000"),
        ("1e3", "1000"),
        ("1.50", "1.50"),
        (".5", "0.5"),
        ("5.", "5"),
        ("00.10", "0.10"),
        ("-0.0", "0.0"),
        ("1.25e-1", "0.125"),
        ("1e-2", "0.01"),
        ("1.00e1", "10.0"),
        ("-1.5e+3", "-1500"),
        ("12345678901234567890", "12345678901234567890"),
    ] {
        assert_eq!(written(token, BareNumber::Text), want, "{token}");
    }
}

#[test]
fn an_oid_column_wraps_a_negative_int4_and_refuses_what_no_cast_reaches() {
    for (token, want) in [
        ("007", "7"),
        ("-1", "4294967295"),
        ("-2147483648", "2147483648"),
        ("4294967295", "4294967295"),
        ("-0", "0"),
    ] {
        assert_eq!(written(token, BareNumber::Oid), want, "{token}");
    }
    for token in ["4294967296", "-2147483649", "1.5", "1e3", "1.0", "99999999999999999999999"] {
        refused(token, BareNumber::Oid);
    }
}

#[test]
fn a_column_no_cast_reaches_refuses_and_one_the_restore_decides_is_unread() {
    let (assigned_as, out) = assigned("+1_0", BareNumber::Refused);
    assert_eq!((assigned_as, out.as_str()), (Assigned::Refused, "10"));
    assert_eq!(assigned("1", BareNumber::Unread), (Assigned::Unread, String::new()));
}

#[test]
fn a_constant_numeric_in_does_not_store_is_refused_whatever_its_column() {
    let digits = |n: usize| "1".repeat(n);
    for class in [BareNumber::Integer, BareNumber::Float, BareNumber::Text, BareNumber::Unread] {
        refused(&format!("1e{}", 131072), class);
        refused(&format!("0.{}", "0".repeat(16384)), class);
        refused("1e-16384", class);
        refused("0e1073741824", class);
        refused(&format!("{}.5", digits(131073)), class);
    }
    // Past a row's bound (`RUN_ROW_FACTOR`; `KD197`): a tuple of ten bytes.
    assert_eq!(written("1e131071", BareNumber::Text).len(), 131072);
    assert_eq!(written("0e1073741823", BareNumber::Text), "0");
    assert_eq!(written("0.0e1073741823", BareNumber::Integer), "0");
    refused("0.5e1073741823", BareNumber::Integer);
    assert_eq!(written("-0.0e-16382", BareNumber::Integer), "0");
    assert_eq!(written("1.5e-16382", BareNumber::Float), "1.5e-16382");
    // An `int8` goes through no `numeric_in`.
    assert_eq!(written("9223372036854775807", BareNumber::Text), "9223372036854775807");
}
