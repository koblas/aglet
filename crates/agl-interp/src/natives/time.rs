//! `std.time` and `Clock` (DOC-SPEC 13 "Time and JSON"; design note 037):
//! `Duration` and `Instant` as nanoseconds within `Int`'s range, read
//! from and slept on the world's virtual clock.

use super::{Entry, arg, int_arg, text};
use crate::eval::{Eval, trap};
use crate::value::Value;
use crate::world::{self, NS_PER_SEC};
use agl_ir::Loc;

/// A `Duration` result, or `Overflow` when it does not fit `Int`'s range
/// (decision SM-5). The same range holds an `Instant`.
pub(crate) fn duration(n: Option<i128>, loc: Loc) -> Eval<Value> {
    in_range(n, "Duration", loc).map(Value::Duration)
}

fn instant(n: Option<i128>, loc: Loc) -> Eval<Value> {
    in_range(n, "Instant", loc).map(Value::Instant)
}

fn in_range(n: Option<i128>, what: &str, loc: Loc) -> Eval<i128> {
    match n {
        Some(n) if i64::try_from(n).is_ok() => Ok(n),
        _ => trap("Overflow", format!("the result does not fit `{what}`"), loc),
    }
}

/// The trap for a clock moved past `Instant`'s range (decision SM-5).
pub(crate) fn clock_overflow<T>(loc: Loc) -> Eval<T> {
    trap("Overflow", "the clock would pass the last `Instant`", loc)
}

pub(crate) fn span(args: &[Value], i: usize) -> Eval<i128> {
    match arg(args, i)? {
        Value::Duration(n) => Ok(*n),
        _ => super::wrong(),
    }
}

fn at(args: &[Value], i: usize) -> Eval<i128> {
    match arg(args, i)? {
        Value::Instant(n) => Ok(*n),
        _ => super::wrong(),
    }
}

fn scaled(args: &[Value], unit: i128, loc: Loc) -> Eval<Value> {
    let (n, _) = int_arg(args, 0)?;
    duration(n.checked_mul(unit), loc)
}

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["time"], "ns", |_, _, a, loc| scaled(a, 1, loc)),
    Entry(&["time"], "us", |_, _, a, loc| scaled(a, 1_000, loc)),
    Entry(&["time"], "ms", |_, _, a, loc| scaled(a, 1_000_000, loc)),
    Entry(&["time"], "seconds", |_, _, a, loc| {
        scaled(a, NS_PER_SEC, loc)
    }),
    Entry(&["time"], "minutes", |_, _, a, loc| {
        scaled(a, 60 * NS_PER_SEC, loc)
    }),
    Entry(&["time"], "hours", |_, _, a, loc| {
        scaled(a, 3_600 * NS_PER_SEC, loc)
    }),
    Entry(&["Duration"], "times", |_, _, a, loc| {
        let (n, _) = int_arg(a, 1)?;
        duration(span(a, 0)?.checked_mul(n), loc)
    }),
    Entry(&["Duration"], "to_ms", |_, _, a, _| {
        Ok(Value::Int(span(a, 0)? / 1_000_000, agl_ir::IntTy::Int))
    }),
    Entry(&["Duration"], "to_seconds", |_, _, a, _| {
        #[allow(clippy::cast_precision_loss)]
        let s = span(a, 0)? as f64 / 1e9;
        Ok(Value::Float(s, agl_ir::FloatTy::Float))
    }),
    Entry(&["time"], "parse_rfc3339", |i, _, a, _| {
        let t = world::parse_rfc3339(text(a, 0)?.str()).filter(|n| i64::try_from(*n).is_ok());
        Ok(i.option(t.map(Value::Instant)))
    }),
    Entry(&["Instant"], "plus", |_, _, a, loc| {
        instant(at(a, 0)?.checked_add(span(a, 1)?), loc)
    }),
    Entry(&["Instant"], "minus", |_, _, a, loc| {
        instant(at(a, 0)?.checked_sub(span(a, 1)?), loc)
    }),
    Entry(&["Instant"], "since", |_, _, a, loc| {
        duration(at(a, 0)?.checked_sub(at(a, 1)?), loc)
    }),
    Entry(&["Instant"], "to_rfc3339", |_, _, a, _| {
        Ok(Value::string(&world::to_rfc3339(at(a, 0)?)))
    }),
    Entry(&["Clock", "Io"], "now", |i, _, _, _| {
        i.world.sync();
        Ok(Value::Instant(i.world.now))
    }),
    Entry(&["Io"], "elapsed", |i, _, _, _| {
        i.world.sync();
        Ok(Value::Duration(i.world.now - i.world.start))
    }),
    Entry(&["Clock"], "sleep", |i, _, a, loc| {
        let scope = super::scope(a, 0)?;
        let d = span(a, 1)?;
        i.sleep(scope, d, loc)
    }),
];

impl crate::eval::Interp<'_> {
    /// `Clock.sleep` (DOC-SPEC 11; decisions SM-2, SM-5): a switch point,
    /// then a wait for the clock. A deadline at or before the wake time
    /// wins, and then the clock stops at it. A wake time past `Instant`'s
    /// range traps, unless a deadline comes first.
    fn sleep(&mut self, scope: u32, span: i128, loc: Loc) -> Eval<Value> {
        self.world.sync();
        let wake = self.world.now.saturating_add(span.max(0));
        let past = i64::try_from(wake).is_err();
        if past && !self.world.blocked(scope) && self.world.deadline(scope).is_none_or(|d| d > wake)
        {
            return clock_overflow(loc);
        }
        self.yield_point(scope, loc)?;
        loop {
            if self.world.blocked(scope) {
                return Ok(self.cancelled());
            }
            if self.world.now >= wake {
                return Ok(self.result(Ok(Value::Unit)));
            }
            self.switch(crate::sched::Wait::Sleep(wake), scope, loc)?;
        }
    }
}
