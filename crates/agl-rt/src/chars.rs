//! `Char` (DOC-SPEC 13; design 1005): its text, its classes and cases past
//! ASCII, `String.chars` and `string.from_chars`. The tables are `core`'s,
//! as they are for `agl run`. A `Char` crosses as its code point.

#[cfg(not(test))]
use crate::Str;
#[cfg(not(test))]
use crate::count::{self, text_buf};
#[cfg(not(test))]
use crate::list;
#[cfg(not(test))]
use crate::sys::{bytes, put_str};

/// The bytes of a `Char` in a list.
#[cfg(not(test))]
const ESIZE: usize = 4;

/// The character of `code`, which the emitted code took from a `Char`.
fn char_of(code: u32) -> char {
    char::from_u32(code).unwrap_or_default()
}

/// Whether `c` is of class `class`, by the number `agl-llvm` gives it.
fn is(c: char, class: i32) -> bool {
    match class {
        0 => c.is_alphabetic(),
        1 => c.is_numeric(),
        2 => c.is_alphanumeric(),
        3 => c.is_whitespace(),
        4 => c.is_uppercase(),
        _ => c.is_lowercase(),
    }
}

/// `c` as `string.debug` writes it, `put` piece by piece: `'`, `\`, `\n`,
/// `\t` and `\r` escaped by a backslash, any other control character as
/// `\u{X}` (DOC-SPEC 1), between single quotes.
fn quoted(c: char, put: &mut impl FnMut(&[u8])) {
    let mut buf = [0u8; 12];
    put(b"'");
    match c {
        '\'' => put(b"\\'"),
        '\\' => put(b"\\\\"),
        '\n' => put(b"\\n"),
        '\t' => put(b"\\t"),
        '\r' => put(b"\\r"),
        c if c.is_control() => {
            let n = crate::unicode_escape(u32::from(c), &mut buf);
            put(buf.get(..n).unwrap_or_default());
        }
        c => put(c.encode_utf8(&mut [0; 4]).as_bytes()),
    }
    put(b"'");
}

/// Every ASCII character in order, behind the count of a static object: the
/// text of one is a view, which allocates nothing.
#[cfg(not(test))]
#[repr(C)]
struct Ascii {
    count: i64,
    text: [u8; 128],
}

#[cfg(not(test))]
static ASCII: Ascii = Ascii {
    count: count::STATIC,
    text: {
        let mut t = [0; 128];
        let mut rest: &mut [u8] = &mut t;
        let mut b = 0;
        while let Some((first, more)) = rest.split_first_mut() {
            *first = b;
            b += 1;
            rest = more;
        }
        t
    },
};

/// Writes to `out` the text of the characters `each` hands out, the same
/// whenever it is asked.
#[cfg(not(test))]
fn text_of(out: *mut Str, each: impl Fn(&mut dyn FnMut(char))) {
    let mut n = 0;
    each(&mut |c| n += c.len_utf8());
    let p = text_buf(n);
    let mut at = 0;
    each(&mut |c| {
        let w = c.len_utf8();
        if at + w <= n {
            // SAFETY: the first pass counted `n` bytes; `p` holds them.
            let to = unsafe { core::slice::from_raw_parts_mut(p.add(at), w) };
            c.encode_utf8(to);
            at += w;
        }
    });
    put_str(out, p, n);
}

/// Writes to `out` the text of `c` alone.
#[cfg(not(test))]
fn single(out: *mut Str, c: char) {
    if !c.is_ascii() {
        text_of(out, |put| put(c));
        return;
    }
    debug_assert_eq!(ASCII.count, count::STATIC);
    let s = Str {
        ptr: ASCII.text.as_ptr(),
        off: i64::from(u32::from(c)),
        len: 1,
    };
    // SAFETY: the emitted code passes a slot sized for a `Str`.
    unsafe { out.write(s) };
}

/// `Show` of a `Char`: the character.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_show_char(out: *mut Str, c: u32) {
    single(out, char_of(c));
}

/// `string.debug` of a `Char`: its literal.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_quote_char(out: *mut Str, c: u32) {
    // Two quotes and the longest escape, `\u{10FFFF}`.
    let (mut buf, mut n) = ([0u8; 12], 0);
    quoted(char_of(c), &mut |piece| {
        if let Some(to) = buf.get_mut(n..n + piece.len()) {
            to.copy_from_slice(piece);
            n += piece.len();
        }
    });
    let p = text_buf(n);
    // SAFETY: `p` holds `n` bytes, and `n` is at most the buffer's length.
    unsafe { core::ptr::copy_nonoverlapping(buf.as_ptr(), p, n) };
    put_str(out, p, n);
}

/// Whether `c` is of class `class`; the emitted code answers for ASCII.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_char_is(c: u32, class: i32) -> bool {
    is(char_of(c), class)
}

/// `Char.upper`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_char_upper(out: *mut Str, c: u32) {
    let c = char_of(c);
    if c.is_ascii() {
        single(out, c.to_ascii_uppercase());
    } else {
        text_of(out, |put| c.to_uppercase().for_each(put));
    }
}

/// `Char.lower`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_char_lower(out: *mut Str, c: u32) {
    let c = char_of(c);
    if c.is_ascii() {
        single(out, c.to_ascii_lowercase());
    } else {
        text_of(out, |put| c.to_lowercase().for_each(put));
    }
}

/// `String.chars`: a `List<Char>`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_chars(s: *const Str) -> *mut u8 {
    // SAFETY: a `String` is UTF-8.
    let t = unsafe { core::str::from_utf8_unchecked(bytes(s)) };
    let n = t.chars().count();
    let l = list::new(n, ESIZE);
    let at = list::at(l, ESIZE, 0).cast::<u32>();
    for (i, c) in t.chars().take(n).enumerate() {
        // SAFETY: element `i` is within the capacity.
        unsafe { at.add(i).write(u32::from(c)) };
    }
    list::set_len(l, n);
    l
}

/// `string.from_chars` of a `List<Char>`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_from_chars(out: *mut Str, l: *mut u8) {
    let at = list::at(l, ESIZE, 0).cast::<u32>();
    // SAFETY: a list of `Char`s holds `len` code points from `at` on.
    let cs = unsafe { core::slice::from_raw_parts(at, list::len(l)) };
    text_of(out, |put| cs.iter().for_each(|c| put(char_of(*c))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_escapes_its_own_quote_only() {
        for (c, want) in [
            ('\'', r"'\''"),
            ('"', "'\"'"),
            ('{', "'{'"),
            ('\\', r"'\\'"),
            ('\r', r"'\r'"),
            ('\0', r"'\u{0}'"),
            ('\u{9F}', r"'\u{9F}'"),
            ('𝄞', "'𝄞'"),
        ] {
            let mut got = Vec::new();
            quoted(c, &mut |b| got.extend_from_slice(b));
            assert_eq!(String::from_utf8(got).unwrap(), want);
        }
    }

    #[test]
    fn each_class_is_the_one_of_its_name() {
        let of = |c| {
            (0..6)
                .map(|k| is(char_of(u32::from(c)), k))
                .collect::<Vec<_>>()
        };
        assert_eq!(of('É'), [true, false, true, false, true, false]);
        assert_eq!(of('é'), [true, false, true, false, false, true]);
        assert_eq!(of('½'), [false, true, true, false, false, false]);
        assert_eq!(of('\u{A0}'), [false, false, false, true, false, false]);
    }
}
