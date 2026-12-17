//! `std.time`'s RFC 3339 text both ways and an `Instant`'s `string.debug`
//! (DOC-SPEC 13; decisions SM-3, SM-5; design 762): a port of `agl-interp`
//! `world.rs`, computing in `i128` as it does, so the two agree.

#[cfg(not(test))]
use crate::Str;

const NS_PER_SEC: i128 = 1_000_000_000;

/// Room for the longest text written: `time.parse_rfc3339("` (20 bytes),
/// a 30-byte time and `")`.
const CAP: usize = 64;

/// Text built in place; bytes past the end are dropped.
pub(crate) struct Buf {
    b: [u8; CAP],
    n: usize,
}

impl Buf {
    pub(crate) fn new() -> Self {
        Buf { b: [0; CAP], n: 0 }
    }

    fn push(&mut self, bytes: &[u8]) {
        for &c in bytes {
            if let Some(slot) = self.b.get_mut(self.n) {
                *slot = c;
                self.n += 1;
            }
        }
    }

    /// `v` in decimal, zero-padded to `width` with the sign counted, as
    /// Rust's `{v:0width$}` writes it.
    fn num(&mut self, v: i128, width: usize) {
        let mut digits = [0u8; 40];
        let mut at = digits.len();
        let mut u = v.unsigned_abs();
        loop {
            at -= 1;
            if let Some(slot) = digits.get_mut(at) {
                *slot = b'0' + (u % 10) as u8;
            }
            u /= 10;
            if u == 0 || at == 0 {
                break;
            }
        }
        let len = digits.len() - at + usize::from(v < 0);
        if v < 0 {
            self.push(b"-");
        }
        for _ in len..width {
            self.push(b"0");
        }
        self.push(digits.get(at..).unwrap_or_default());
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.b.get(..self.n).unwrap_or_default()
    }
}

// The civil-date helpers, `write_rfc3339` and `parse_rfc3339` mirror
// `agl-interp/src/world.rs` (`to_rfc3339`, `parse_rfc3339`): change one,
// change the other.

fn days_from_civil(y: i128, m: i128, d: i128) -> i128 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i128) -> (i128, i128, i128) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_in_month(y: i128, m: i128) -> i128 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The instant `ns` (nanoseconds since 1970) as RFC 3339 text in UTC: a
/// zero fraction is dropped, any other is written with nine digits.
pub(crate) fn write_rfc3339(ns: i64, out: &mut Buf) {
    let ns = i128::from(ns);
    let secs = ns.div_euclid(NS_PER_SEC);
    let frac = ns.rem_euclid(NS_PER_SEC);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    let parts: [(i128, usize, u8); 5] = [
        (y, 4, b'-'),
        (m, 2, b'-'),
        (d, 2, b'T'),
        (h, 2, b':'),
        (mi, 2, b':'),
    ];
    for (v, w, sep) in parts {
        out.num(v, w);
        out.push(&[sep]);
    }
    out.num(s, 2);
    if frac != 0 {
        out.push(b".");
        out.num(frac, 9);
    }
    out.push(b"Z");
}

/// Reads `YYYY-MM-DDTHH:MM:SS[.fraction](Z|±HH:MM)`; `T` may be `t` or a
/// space, `Z` may be `z`. `None` for other text and for a time outside
/// `i64` nanoseconds (decision SM-5).
pub(crate) fn parse_rfc3339(b: &[u8]) -> Option<i64> {
    let num = |from: usize, len: usize| -> Option<i128> {
        let s = b.get(from..from + len)?;
        let mut n: i128 = 0;
        for &c in s {
            if !c.is_ascii_digit() {
                return None;
            }
            n = n * 10 + i128::from(c - b'0');
        }
        Some(n)
    };
    let sep = |at: usize, cs: &[u8]| b.get(at).is_some_and(|c| cs.contains(c));
    if !(sep(4, b"-") && sep(7, b"-") && sep(10, b"Tt ") && sep(13, b":") && sep(16, b":")) {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, s) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let mut at = 19;
    let mut frac: i128 = 0;
    if b.get(at) == Some(&b'.') {
        at += 1;
        let begin = at;
        while b.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        let digits = at - begin;
        if digits == 0 || digits > 9 {
            return None;
        }
        frac = num(begin, digits)? * 10_i128.pow(u32::try_from(9 - digits).ok()?);
    }
    let offset = match b.get(at)? {
        b'Z' | b'z' => {
            at += 1;
            0
        }
        c @ (b'+' | b'-') => {
            if !sep(at + 3, b":") {
                return None;
            }
            let (oh, om) = (num(at + 1, 2)?, num(at + 4, 2)?);
            if oh > 23 || om > 59 {
                return None;
            }
            at += 6;
            let o = oh * 3600 + om * 60;
            if *c == b'-' { -o } else { o }
        }
        _ => return None,
    };
    if at != b.len() {
        return None;
    }
    let secs = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s - offset;
    i64::try_from(secs * NS_PER_SEC + frac).ok()
}

/// `string.debug` of the `Instant` `ns`: the call that builds it.
fn write_debug(ns: i64, out: &mut Buf) {
    out.push(b"time.parse_rfc3339(\"");
    write_rfc3339(ns, out);
    out.push(b"\")");
}

/// `Instant.to_rfc3339`: the text of `ns` written to `out` as a new string.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_to_rfc3339(out: *mut Str, ns: i64) {
    let mut b = Buf::new();
    write_rfc3339(ns, &mut b);
    crate::str_of(out, b.as_bytes());
}

/// `string.debug` of an `Instant`, written to `out` as a new string.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_debug_instant(out: *mut Str, ns: i64) {
    let mut b = Buf::new();
    write_debug(ns, &mut b);
    crate::str_of(out, b.as_bytes());
}

/// `time.parse_rfc3339`: the instant `text` names written to `out`, true;
/// false, with `0` in `out`, when it names none.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_parse_rfc3339(out: *mut i64, text: *const Str) -> bool {
    let r = parse_rfc3339(crate::sys::bytes(text));
    // SAFETY: the emitted code passes a live `i64` slot.
    unsafe { out.write(r.unwrap_or(0)) };
    r.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(ns: i64) -> String {
        let mut b = Buf::new();
        write_rfc3339(ns, &mut b);
        String::from_utf8(b.as_bytes().to_vec()).unwrap()
    }

    fn parse(s: &str) -> Option<String> {
        parse_rfc3339(s.as_bytes()).map(text)
    }

    #[test]
    fn text_matches_the_interpreter() {
        assert_eq!(text(0), "1970-01-01T00:00:00Z");
        assert_eq!(text(100_000_000), "1970-01-01T00:00:00.100000000Z");
        assert_eq!(text(-500_000_000), "1969-12-31T23:59:59.500000000Z");
        assert_eq!(text(i64::MAX), "2262-04-11T23:47:16.854775807Z");
        assert_eq!(text(i64::MIN), "1677-09-21T00:12:43.145224192Z");
        let mut b = Buf::new();
        write_debug(1_709_209_845_500_000_000, &mut b);
        assert_eq!(
            b.as_bytes(),
            b"time.parse_rfc3339(\"2024-02-29T12:30:45.500000000Z\")"
        );
    }

    #[test]
    fn parse_matches_the_interpreter() {
        let good = [
            ("2024-02-29T12:30:45Z", "2024-02-29T12:30:45Z"),
            ("2024-02-29t12:30:45z", "2024-02-29T12:30:45Z"),
            ("2024-02-29 12:30:45Z", "2024-02-29T12:30:45Z"),
            ("2024-03-01T01:00:00+02:00", "2024-02-29T23:00:00Z"),
            ("2024-02-29T18:30:00-05:30", "2024-03-01T00:00:00Z"),
            ("1970-01-01T00:00:00.1Z", "1970-01-01T00:00:00.100000000Z"),
            ("1900-01-01T00:00:00Z", "1900-01-01T00:00:00Z"),
            ("2262-04-12T00:47:16+01:00", "2262-04-11T23:47:16Z"),
            (
                "2262-04-11T23:47:16.854775807Z",
                "2262-04-11T23:47:16.854775807Z",
            ),
            (
                "1677-09-21T00:12:43.145224192Z",
                "1677-09-21T00:12:43.145224192Z",
            ),
        ];
        for (s, want) in good {
            assert_eq!(parse(s).as_deref(), Some(want), "{s}");
        }
        let bad = [
            "yesterday",
            "",
            "2023-02-29T00:00:00Z",
            "2024-02-30T00:00:00Z",
            "2024-01-01T23:59:60Z",
            "2024-01-01T24:00:00Z",
            "2024-01-01T00:00:00.Z",
            "2024-01-01T00:00:00.1234567890Z",
            "2024-01-01T00:00:00Z ",
            "2024-01-01T00:00:00+24:00",
            "2024-01-01T00:00:00+0200",
            "2024-01-01T00:00:00+02:0",
            "2024-01-01T00:00:00",
            "2024-01-01T00:00:00\u{ff3a}",
            "2262-04-11T23:47:16.854775808Z",
            "1677-09-21T00:12:43.145224191Z",
            "1600-01-01T00:00:00Z",
        ];
        for s in bad {
            assert_eq!(parse(s), None, "{s}");
        }
    }
}
