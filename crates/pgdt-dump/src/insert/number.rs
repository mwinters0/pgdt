//! A bare number assigned to its column: the constant the server's lexer and
//! `make_const` make of it, put through the cast its column's [`BareNumber`]
//! class names (`docs/design/decisions.md`, "D205").
//!
//! `scan.l` reads an integer as an `int4` where it fits and `make_const` as an
//! `int8` where that does, narrowed back to `int4` where it fits once
//! negated (`-2147483648`), and anything else — a point, an exponent, more
//! digits — through `numeric_in`, so a constant past the storage format's
//! bounds is refused before its column is consulted (I63). A leading `-` is
//! the constant's own (`doNegate`), and a `numeric` holds no negative zero.

use pgdt_core::internal::{BareNumber, NUMERIC_DSCALE_MAX, NUMERIC_INTEGER_DIGITS_MAX};

use super::RowOut;

/// What assigning a bare number to its column gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Assigned {
    /// Its value, written as `COPY` text.
    Written,
    /// Refused by the server, its spelling written in its place, which is no
    /// value the server would hold there.
    Refused,
    /// A value the restoring server gives, or that this build cannot say;
    /// nothing written.
    Unread,
}

/// A bare number's token read as the server's lexer reads it.
struct Constant {
    negative: bool,
    /// Every digit, before the point and after it, `_` dropped.
    digits: Vec<u8>,
    /// Where the point falls among `digits` once the exponent moves it: how
    /// many of them precede it, which may be none, fewer than none or more
    /// than there are.
    point: i64,
    /// The digits after the point as written, less the exponent:
    /// `numeric_in`'s display scale before it is floored at zero.
    scale: i64,
    /// Its exponent, saturated far past any bound.
    exponent: i64,
    /// Written with neither a point nor an exponent.
    integer: bool,
}

impl Constant {
    /// `token` as the reader handed it on: a sign, digits with `_` between
    /// two of them, a point, an exponent.
    fn read(token: &[u8]) -> Self {
        let (negative, rest) = match token.split_first() {
            Some((b'-', rest)) => (true, rest),
            Some((b'+', rest)) => (false, rest),
            _ => (false, token),
        };
        let (mantissa, exponent) = match rest.iter().position(|&b| matches!(b, b'e' | b'E')) {
            Some(e) => (&rest[..e], Some(&rest[e + 1..])),
            None => (rest, None),
        };
        let (whole, fraction) = match mantissa.iter().position(|&b| b == b'.') {
            Some(p) => (&mantissa[..p], Some(&mantissa[p + 1..])),
            None => (mantissa, None),
        };
        let digit = |b: &&u8| b.is_ascii_digit();
        let mut digits: Vec<u8> = whole.iter().filter(digit).copied().collect();
        let before = digits.len() as i64;
        digits.extend(fraction.unwrap_or_default().iter().filter(digit));
        let after = digits.len() as i64 - before;
        let integer = fraction.is_none() && exponent.is_none();
        // Saturated well past every bound, which a larger exponent only
        // passes further.
        let exponent = exponent.map_or(0, |e| {
            let (sign, e) = match e.split_first() {
                Some((b'-', e)) => (-1, e),
                Some((b'+', e)) => (1, e),
                _ => (1, e),
            };
            let magnitude = e
                .iter()
                .filter(digit)
                .fold(0i64, |v, &b| (v * 10 + i64::from(b - b'0')).min(1 << 40));
            sign * magnitude
        });
        Self {
            negative,
            digits,
            point: before + exponent,
            scale: after - exponent,
            exponent,
            integer,
        }
    }

    fn zero(&self) -> bool {
        self.digits.iter().all(|&d| d == b'0')
    }

    /// How many digits its value has before the point, a leading zero not
    /// counting.
    fn integer_digits(&self) -> i64 {
        match self.digits.iter().position(|&d| d != b'0') {
            Some(first) => (self.point - first as i64).max(0),
            None => 0,
        }
    }

    /// Whether `numeric_in` stores it, as it must for any constant but an
    /// `int8`: an exponent no further than `PG_INT32_MAX / 2`, the newest major's
    /// bound, and its value within the storage format's (I63).
    fn stored(&self) -> bool {
        self.exponent.abs() <= i64::from(i32::MAX / 2)
            && self.integer_digits() <= NUMERIC_INTEGER_DIGITS_MAX as i64
            && self.scale <= NUMERIC_DSCALE_MAX as i64
    }

    /// The digit at `k` of its value, counting from the point's left: zero
    /// past either end of what is written.
    fn digit(&self, k: i64) -> u8 {
        usize::try_from(k).ok().and_then(|k| self.digits.get(k)).copied().unwrap_or(b'0')
    }

    /// Its digits before the point, from its first that is not zero: none
    /// where it is less than one, and never more than
    /// [`integer_digits`](Self::integer_digits), however far a zero's
    /// exponent moves the point.
    fn whole(&self) -> impl Iterator<Item = u8> + '_ {
        let first = self.digits.iter().position(|&d| d != b'0').map_or(self.point, |f| f as i64);
        (first..self.point).map(|k| self.digit(k))
    }

    /// Its value rounded half away from zero to an integer, as a `numeric`
    /// is cast to an integer type, the digits and whether it is negative.
    fn rounded(&self) -> (bool, Vec<u8>) {
        let mut whole: Vec<u8> = self.whole().collect();
        if self.digit(self.point) >= b'5' {
            let mut k = whole.len();
            loop {
                if k == 0 {
                    whole.insert(0, b'1');
                    break;
                }
                k -= 1;
                if whole[k] == b'9' {
                    whole[k] = b'0';
                } else {
                    whole[k] += 1;
                    break;
                }
            }
        }
        (self.negative && !whole.is_empty(), whole)
    }

    /// Its value as an integer, where it is one of at most 38 digits, which
    /// an `i128` always holds.
    fn as_integer(&self) -> Option<i128> {
        if !self.integer || self.integer_digits() > 38 {
            return None;
        }
        let magnitude = self.digits.iter().fold(0i128, |v, &d| v * 10 + i128::from(d - b'0'));
        Some(if self.negative { -magnitude } else { magnitude })
    }
}

/// Write an integer's digits, a zero as `0`.
fn push_integer(out: &mut impl RowOut, negative: bool, digits: &[u8]) {
    if digits.is_empty() {
        out.push(b'0');
        return;
    }
    if negative {
        out.push(b'-');
    }
    out.extend_from_slice(digits);
}

/// `token` as spelled, but for a `+`, each `_`, and a zero's `-`.
fn push_spelled(out: &mut impl RowOut, token: &[u8], zero: bool) {
    let token = token.strip_prefix(b"+").unwrap_or(token);
    let token = if zero { token.strip_prefix(b"-").unwrap_or(token) } else { token };
    out.extend_bytes(token.iter().copied().filter(|&b| b != b'_'));
}

/// What `numeric_out` writes of the constant: its digits before the point,
/// a leading zero dropped, and as many after it as its display scale.
fn push_numeric(out: &mut impl RowOut, constant: &Constant) {
    if constant.negative && !constant.zero() {
        out.push(b'-');
    }
    let mark = out.len();
    out.extend_bytes(constant.whole());
    if out.len() == mark {
        out.push(b'0');
    }
    let scale = constant.scale.max(0);
    if scale > 0 {
        out.push(b'.');
        out.extend_bytes((0..scale).map(|k| constant.digit(constant.point + k)));
    }
}

/// Write `token`, a bare number, as its column of class `class` holds it.
// pg-refuses: I63 — a constant past the storage format's bounds, whatever its column.
pub(crate) fn assign(token: &[u8], class: BareNumber, out: &mut impl RowOut) -> Assigned {
    let constant = Constant::read(token);
    let fits_int8 = constant.as_integer().is_some_and(|v| i64::try_from(v).is_ok());
    if !fits_int8 && !constant.stored() {
        push_spelled(out, token, false);
        return Assigned::Refused;
    }
    match class {
        BareNumber::Integer => {
            let (negative, digits) = constant.rounded();
            push_integer(out, negative, &digits);
        }
        BareNumber::Numeric | BareNumber::Float => push_spelled(out, token, constant.zero()),
        // An `int4` is binary-coerced, a negative one wrapping, and an `int8`
        // cast by `i8tooid`, which refuses one outside an OID's range; no cast
        // takes a `numeric`. Written as its value, never as spelled: the
        // constant's leading zero is decimal, `oidin`'s octal from 16 (I66).
        BareNumber::Oid => match constant.as_integer() {
            Some(v) if (i128::from(i32::MIN)..=i128::from(u32::MAX)).contains(&v) => {
                let oid = if v < 0 { v + (1 << 32) } else { v };
                out.extend_from_slice(oid.to_string().as_bytes());
            }
            _ => {
                push_spelled(out, token, false);
                return Assigned::Refused;
            }
        },
        BareNumber::Text => push_numeric(out, &constant),
        BareNumber::Refused => {
            push_spelled(out, token, false);
            return Assigned::Refused;
        }
        BareNumber::Unread => return Assigned::Unread,
    }
    Assigned::Written
}
