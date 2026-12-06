//! `std.rand` (DOC-SPEC 13; design note 040). A `rand.Secure` is the
//! `Rand` capability it was built from, and under simulation it draws from
//! the test's SplitMix64 stream, one output per word. A `rand.Seeded` is
//! the state of its own SplitMix64; its draws write the new state back
//! into the receiver, which the caller stores (`mut self`). Both map
//! outputs to values the same way (DOC-SPEC 12, decisions SM-4, RN-1..8).

use super::{Entry, arg, cap, int, list, receiver, size, wrong};
use crate::eval::{Eval, Interp, Stop, fail, internal, trap};
use crate::value::{CapKind, Text, Value};
use crate::world::SplitMix64;
use agl_ir::{FloatTy, IntTy, Loc};
use std::fmt::Write;
use std::sync::Arc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Secure"], "from", |_, _, a, _| {
        // The capability is the generator: nothing else is held.
        let r = rand_cap(a, 0)?;
        Ok(r.clone())
    }),
    Entry(&["Secure"], "hex", |i, _, a, loc| {
        let n = positive(i, a, 1, loc)?;
        let mut s = String::with_capacity(n * 2);
        for b in i.world.rand.bytes(n) {
            for d in [b >> 4, b & 15] {
                s.push(char::from_digit(u32::from(d), 16).unwrap_or('0'));
            }
        }
        Ok(Value::Str(Text::new(s.into_bytes())))
    }),
    Entry(&["Secure"], "token", |i, _, a, loc| {
        let n = positive(i, a, 1, loc)?;
        let s = url_base64(&i.world.rand.bytes(n));
        Ok(Value::Str(Text::new(s.into_bytes())))
    }),
    Entry(&["Secure"], "uuid", |i, _, _, _| {
        Ok(Value::string(&uuid(&i.world.rand.bytes(16))))
    }),
    Entry(&["Secure"], "int", |i, _, a, loc| {
        draw_int(&mut i.world.rand, a, loc)
    }),
    Entry(&["Secure"], "float", |i, _, _, _| {
        Ok(float(&mut i.world.rand))
    }),
    Entry(&["Secure"], "bool", |i, _, _, _| {
        Ok(Value::Bool(i.world.rand.bool()))
    }),
    Entry(&["Secure"], "bytes", |i, _, a, loc| secure_bytes(i, a, loc)),
    Entry(&["Secure"], "pick", |i, _, a, _| {
        let v = pick(&mut i.world.rand, a)?;
        Ok(i.option(v))
    }),
    Entry(&["Secure"], "shuffle", |i, _, a, loc| {
        reserve_list(i, a, loc)?;
        shuffle(&mut i.world.rand, a)
    }),
    Entry(&["Seeded"], "from", |_, _, a, _| {
        // The seed's 64-bit two's complement is the state (decision RN-1).
        let (seed, _) = int(a, 0)?;
        Ok(Value::Seeded(two_complement(seed)?))
    }),
    Entry(&["Seeded"], "from_entropy", |i, _, a, _| {
        // Eight bytes of `Rand`, little-endian: one output (decision RN-2).
        rand_cap(a, 0)?;
        Ok(Value::Seeded(i.world.rand.next()))
    }),
    Entry(&["Seeded"], "int", |_, _, a, loc| {
        seeded(a, |g, a| draw_int(g, a, loc))
    }),
    Entry(&["Seeded"], "float", |_, _, a, _| {
        seeded(a, |g, _| Ok(float(g)))
    }),
    Entry(&["Seeded"], "bool", |_, _, a, _| {
        seeded(a, |g, _| Ok(Value::Bool(g.bool())))
    }),
    Entry(&["Seeded"], "bytes", |i, _, a, loc| {
        let n = size(i, a, 1, 1, loc)?;
        seeded(a, |g, _| Ok(Value::Bytes(Text::new(g.bytes(n)))))
    }),
    Entry(&["Seeded"], "pick", |i, _, a, _| {
        let v = seeded(a, pick)?;
        Ok(i.option(v))
    }),
    Entry(&["Seeded"], "shuffle", |i, _, a, loc| {
        // Checked first, so a trap leaves the generator as it was.
        reserve_list(i, a, loc)?;
        seeded(a, shuffle)
    }),
    Entry(&["Seeded"], "split", |_, _, a, _| {
        // The child's state is the parent's next output (decision RN-5).
        seeded(a, |g, _| Ok(Value::Seeded(g.next())))
    }),
];

/// `count` bytes of `Rand` (argument 1), for `Rand.bytes` and
/// `Secure.bytes`: `OutOfMemory` past the heap limit.
pub(super) fn secure_bytes(i: &mut Interp<'_>, args: &[Value], loc: Loc) -> Eval<Value> {
    let n = size(i, args, 1, 1, loc)?;
    Ok(Value::Bytes(Text::new(i.world.rand.bytes(n))))
}

/// `pick(items)`: an item at a drawn index, `None` with no draw when the
/// list is empty (decision RN-4).
fn pick(g: &mut SplitMix64, args: &[Value]) -> Eval<Option<Value>> {
    let xs = list(args, 1)?;
    Ok(g.index(xs.len()).and_then(|k| xs.get(k).cloned()))
}

/// `shuffle(items)`: a shuffled copy (decision RN-4).
fn shuffle(g: &mut SplitMix64, args: &[Value]) -> Eval<Value> {
    let mut xs = list(args, 1)?.as_ref().clone();
    g.shuffle(&mut xs);
    Ok(Value::List(Arc::new(xs)))
}

/// `OutOfMemory` when a copy of the list argument would pass the heap
/// limit.
fn reserve_list(i: &Interp<'_>, args: &[Value], loc: Loc) -> Eval<()> {
    let n = list(args, 1)?.len();
    i.reserve(n, std::mem::size_of::<Value>(), loc)
}

/// The `Rand` capability argument `i`.
fn rand_cap(args: &[Value], i: usize) -> Eval<&Value> {
    match cap(args, i)?.kind {
        CapKind::Rand => arg(args, i),
        _ => wrong(),
    }
}

/// Runs `draw` on the receiver's generator, then stores its new state in
/// the receiver.
fn seeded<T>(
    args: &mut [Value],
    draw: impl FnOnce(&mut SplitMix64, &[Value]) -> Eval<T>,
) -> Eval<T> {
    let Value::Seeded(state) = *receiver(args)? else {
        return wrong();
    };
    let mut g = SplitMix64::new(state);
    let out = draw(&mut g, args)?;
    *receiver(args)? = Value::Seeded(g.state());
    Ok(out)
}

/// `int(low, high)`: `Contract` when `low > high`, the `requires` of
/// DOC-SPEC 13's listing (decision SM-15).
fn draw_int(g: &mut SplitMix64, args: &[Value], loc: Loc) -> Eval<Value> {
    let (low, _) = int(args, 1)?;
    let (high, _) = int(args, 2)?;
    match g.int(low, high) {
        Some(n) => Ok(Value::Int(n, IntTy::Int)),
        None => trap(
            "Contract",
            format!("`low <= high` is false; low = {low}, high = {high}"),
            loc,
        ),
    }
}

fn float(g: &mut SplitMix64) -> Value {
    Value::Float(g.float(), FloatTy::Float)
}

/// A `Positive` count of bytes about to be allocated. Refinements are not
/// checked at run time yet (IN-13), so one below 1 ends the test rather
/// than running on.
fn positive(i: &Interp<'_>, args: &[Value], at: usize, loc: Loc) -> Eval<usize> {
    let (n, _) = int(args, at)?;
    if n < 1 {
        return fail(
            Stop::Unsupported(format!(
                "not built yet in the bootstrap interpreter: refinement checks at run time; a `Positive` argument is {n} (#106)"
            )),
            loc,
        );
    }
    // The bytes drawn, the text built from them, and the value's copy.
    size(i, args, at, 5, loc)
}

/// An `Int`'s 64-bit two's complement.
fn two_complement(n: i128) -> Eval<u64> {
    match i64::try_from(n) {
        Ok(v) => Ok(v.cast_unsigned()),
        Err(_) => internal("a seed outside `Int`'s range"),
    }
}

/// URL-safe base64 (RFC 4648 section 5) with no padding (decision RN-7).
fn url_base64(data: &[u8]) -> String {
    super::text::to_base64(data)
        .chars()
        .filter(|c| *c != '=')
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect()
}

/// A version 4 UUID from 16 bytes, lower case (RFC 9562).
fn uuid(raw: &[u8]) -> String {
    let mut b = [0u8; 16];
    for (d, s) in b.iter_mut().zip(raw) {
        *d = *s;
    }
    b[6] = 0x40 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let mut s = String::with_capacity(36);
    for (k, x) in b.iter().enumerate() {
        if matches!(k, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        let _ = write!(s, "{x:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_base64_drops_padding_and_swaps_the_alphabet() {
        assert_eq!(url_base64(&[0xfb, 0xff]), "-_8");
        assert_eq!(url_base64(b""), "");
    }

    #[test]
    fn uuid_sets_version_and_variant() {
        assert_eq!(uuid(&[0xff; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert_eq!(uuid(&[0; 16]), "00000000-0000-4000-8000-000000000000");
    }

    #[test]
    fn seeds_wrap_to_64_bits() {
        assert_eq!(two_complement(-1).ok(), Some(u64::MAX));
        assert_eq!(two_complement(42).ok(), Some(42));
    }
}
