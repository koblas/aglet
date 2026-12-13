//! Trap unwinding (DOC-SPEC 15 Trap row; design 712): the runtime's own
//! personality, which the compiled functions' landing pads name, and the
//! pending-trap flag a callback thunk sets when it catches a trap the
//! runtime cannot unwind through. The compiled caller's check clears the
//! flag as it raises the trap again, so a catch other than `main`'s driver
//! (a task's, say) finds it clear and must leave it clear.
//!
//! The exception is one static object `@agl_exc` the emitted `@agl_raise`
//! throws with the platform's `_Unwind_RaiseException`; the report is
//! already written. Only a landing pad with a nonzero action catches: the
//! driver's and the callback thunks'. Every other pad is a cleanup.

use core::sync::atomic::{AtomicBool, Ordering};

/// Set by a callback thunk that caught a trap; the runtime call that
/// called it returns at once and its compiled caller raises again.
static PENDING: AtomicBool = AtomicBool::new(false);

/// Whether a trap is pending (a callback caught one).
pub(crate) fn pending() -> bool {
    PENDING.load(Ordering::Relaxed)
}

/// Sets the flag to a task's saved value at a switch.
pub(crate) fn put_pending(v: bool) {
    PENDING.store(v, Ordering::Relaxed);
}

/// A callback thunk caught a trap.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_set_pending() {
    PENDING.store(true, Ordering::Relaxed);
}

/// Whether a callback caught a trap during the last runtime call, which
/// clears the flag: the compiled caller then raises it again from its own
/// frame at once.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_pending() -> bool {
    take_pending()
}

/// Whether a trap is pending, leaving none.
fn take_pending() -> bool {
    PENDING.swap(false, Ordering::Relaxed)
}

/// The unwinder failed (no handler, a bad LSDA): never back into
/// compiled code. Status 4, which no case expects.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_unwind_failed() -> ! {
    crate::sys::err(b"agl: internal error: unwind failed\n");
    crate::sys::die(4)
}

/// `DW_EH_PE_omit`.
const OMIT: u8 = 0xff;

/// A reader over the bytes of an LSDA, which has no length of its own.
struct Lsda<F: Fn(usize) -> Option<u8>> {
    at: F,
    pos: usize,
}

impl<F: Fn(usize) -> Option<u8>> Lsda<F> {
    fn byte(&mut self) -> Option<u8> {
        let b = (self.at)(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn uleb(&mut self) -> Option<u64> {
        let (mut v, mut shift) = (0u64, 0u32);
        loop {
            let b = self.byte()?;
            v |= u64::from(b & 0x7f).checked_shl(shift)?;
            if b & 0x80 == 0 {
                return Some(v);
            }
            shift += 7;
        }
    }

    fn sleb(&mut self) -> Option<i64> {
        let (mut v, mut shift) = (0i64, 0u32);
        loop {
            let b = self.byte()?;
            v |= i64::from(b & 0x7f).checked_shl(shift)?;
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && b & 0x40 != 0 {
                    v |= -1i64 << shift;
                }
                return Some(v);
            }
        }
    }

    fn fixed(&mut self, n: usize) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..n {
            v |= u64::from(self.byte()?) << (8 * i);
        }
        Some(v)
    }

    /// A value in pointer encoding `enc`, as an offset: the call-site
    /// table's values are relative to the function's start, so an encoding
    /// that applies a base is refused.
    fn encoded(&mut self, enc: u8) -> Option<u64> {
        if enc & 0x70 != 0 {
            return None;
        }
        match enc & 0x0f {
            0x00 | 0x04 | 0x0c => self.fixed(8),
            0x01 => self.uleb(),
            0x02 => self.fixed(2),
            0x03 => self.fixed(4),
            0x09 => self.sleb().map(|v| v as u64),
            0x0a => self.fixed(2).map(|v| v as u16 as i16 as i64 as u64),
            0x0b => self.fixed(4).map(|v| v as u32 as i32 as i64 as u64),
            _ => None,
        }
    }
}

/// What the call-site table of the LSDA at `at` says of offset `ip` into
/// the function: `Some(None)` for no entry, else the landing pad's offset
/// (0 for none) and the action (0 for a cleanup). `None` for an LSDA this
/// reader does not follow.
fn call_site(at: impl Fn(usize) -> Option<u8>, ip: u64) -> Option<Option<(u64, u64)>> {
    let mut r = Lsda { at, pos: 0 };
    if r.byte()? != OMIT {
        // A landing-pad base other than the function's start: LLVM emits
        // none.
        return None;
    }
    if r.byte()? != OMIT {
        r.uleb()?;
    }
    let enc = r.byte()?;
    let len = r.uleb()?;
    let end = r.pos.checked_add(usize::try_from(len).ok()?)?;
    while r.pos < end {
        let start = r.encoded(enc)?;
        let n = r.encoded(enc)?;
        let pad = r.encoded(enc)?;
        let action = r.uleb()?;
        if ip < start {
            break;
        }
        if ip - start < n {
            return Some(Some((pad, action)));
        }
    }
    Some(None)
}

#[cfg(not(test))]
unsafe extern "C" {
    fn _Unwind_GetLanguageSpecificData(ctx: *mut u8) -> *const u8;
    fn _Unwind_GetRegionStart(ctx: *mut u8) -> usize;
    fn _Unwind_GetIPInfo(ctx: *mut u8, before: *mut i32) -> usize;
    fn _Unwind_SetGR(ctx: *mut u8, reg: i32, v: usize);
    fn _Unwind_SetIP(ctx: *mut u8, v: usize);
}

const SEARCH_PHASE: i32 = 1;
const HANDLER_FOUND: i32 = 6;
const INSTALL_CONTEXT: i32 = 7;
const CONTINUE_UNWIND: i32 = 8;

/// The personality of every compiled function with a landing pad
/// (GT-15). Search phase: a handler where the call site's action is
/// nonzero. Cleanup phase: the call site's pad, if it has one.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_personality(
    _version: i32,
    actions: i32,
    _class: u64,
    exc: *mut u8,
    ctx: *mut u8,
) -> i32 {
    // SAFETY: the unwinder passes a live context.
    let lsda = unsafe { _Unwind_GetLanguageSpecificData(ctx) };
    if lsda.is_null() {
        return CONTINUE_UNWIND;
    }
    let mut before = 0;
    // SAFETY: as above.
    let (ip, start) = unsafe {
        (
            _Unwind_GetIPInfo(ctx, &mut before),
            _Unwind_GetRegionStart(ctx),
        )
    };
    // A return address points past its call; the call is the byte before.
    let ip = if before == 0 { ip.wrapping_sub(1) } else { ip };
    // SAFETY: the bytes LLVM emitted for this function's LSDA; the reader
    // stops at the end of its call-site table.
    let byte = |i: usize| Some(unsafe { *lsda.add(i) });
    let Some(site) = call_site(byte, ip.wrapping_sub(start) as u64) else {
        agl_rt_unwind_failed()
    };
    let Some((pad, action)) = site else {
        return CONTINUE_UNWIND;
    };
    if actions & SEARCH_PHASE != 0 {
        return if action != 0 {
            HANDLER_FOUND
        } else {
            CONTINUE_UNWIND
        };
    }
    if pad == 0 {
        return CONTINUE_UNWIND;
    }
    // SAFETY: registers 0 and 1 are the landing pad's `{ ptr, i32 }` on
    // x86-64 and AArch64; the pad is an address in this function.
    unsafe {
        _Unwind_SetGR(ctx, 0, exc as usize);
        _Unwind_SetGR(ctx, 1, usize::from(action != 0));
        _Unwind_SetIP(ctx, start.wrapping_add(pad as usize));
    }
    INSTALL_CONTEXT
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(lsda: &[u8], ip: u64) -> Option<Option<(u64, u64)>> {
        call_site(|i| lsda.get(i).copied(), ip)
    }

    #[test]
    fn reading_a_pending_trap_clears_it() {
        PENDING.store(true, Ordering::Relaxed);
        assert!(take_pending());
        assert!(!pending());
        assert!(!take_pending());
    }

    #[test]
    fn finds_the_call_site_around_an_offset() {
        // No base, no type table, ULEB128 entries: [4, 8) pad 40 action 0,
        // [16, 20) pad 48 action 1.
        let lsda = [0xff, 0xff, 0x01, 8, 4, 4, 40, 0, 16, 4, 48, 1];
        assert_eq!(site(&lsda, 5), Some(Some((40, 0))));
        assert_eq!(site(&lsda, 19), Some(Some((48, 1))));
        assert_eq!(site(&lsda, 2), Some(None));
        assert_eq!(site(&lsda, 9), Some(None));
        assert_eq!(site(&lsda, 30), Some(None));
    }

    #[test]
    fn reads_fixed_width_entries_after_a_type_table() {
        // A type table offset, then udata4 entries: [0x100, 0x110) pad 0x200.
        let mut lsda = vec![0xff, 0x9b, 0x05, 0x03, 13];
        for v in [0x100u32, 0x10, 0x200] {
            lsda.extend(v.to_le_bytes());
        }
        lsda.push(1);
        assert_eq!(site(&lsda, 0x10f), Some(Some((0x200, 1))));
    }

    #[test]
    fn refuses_what_it_does_not_follow() {
        // A landing-pad base, a truncated table, a pc-relative encoding.
        assert_eq!(site(&[0x00, 0xff], 0), None);
        assert_eq!(site(&[0xff, 0xff, 0x01, 8, 4], 4), None);
        assert_eq!(site(&[0xff, 0xff, 0x1b, 4, 0, 0, 0, 0], 0), None);
    }

    #[test]
    fn leb128_reads_multi_byte_and_negative_values() {
        let mut r = Lsda {
            at: |i| [0xe5u8, 0x8e, 0x26, 0x7f].get(i).copied(),
            pos: 0,
        };
        assert_eq!(r.uleb(), Some(624_485));
        assert_eq!(r.sleb(), Some(-1));
    }
}
