//! Reference counts (DOC-SPEC 10, rules 1 to 3; design 714): every
//! counted object starts with an `i64` count. Bit 63 is reserved for
//! counts shared across tasks; bit 62 marks a static object, which retain
//! and release skip (BK-19).
//!
//! A release that drops the last owner does not free at once: the object
//! and its drop function go on a worklist that the outermost release
//! drains, drop then free, so a long chain frees in constant stack
//! (BK-21). The counters behind `AGL_RT_STATS` live here (BK-20): `live`
//! objects, `copies` made because a buffer or node was shared, and every
//! `alloc`. With the stats on, a freed object is quarantined, its count
//! poisoned and its memory never reused, so a retain or release of it is
//! a count error rather than a write into reused memory.

use crate::sys;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicUsize, Ordering};

/// The count bit of a static object.
pub(crate) const STATIC: i64 = 1 << 62;

/// The count a quarantined object is left with.
const POISON: i64 = -0x0DEA_D000;

/// Releases what an object holds, before it is freed.
pub(crate) type Drop = Option<extern "C" fn(*mut u8)>;

static LIVE: AtomicI64 = AtomicI64::new(0);
static COPIES: AtomicI64 = AtomicI64::new(0);
static ALLOCS: AtomicI64 = AtomicI64::new(0);
static CHECKED: AtomicBool = AtomicBool::new(false);

/// The worklist of objects whose last owner went: `LEN` items of `CAP`.
static WORK: AtomicPtr<Item> = AtomicPtr::new(core::ptr::null_mut());
static LEN: AtomicUsize = AtomicUsize::new(0);
static CAP: AtomicUsize = AtomicUsize::new(0);
static DRAINING: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy)]
struct Item {
    obj: *mut u8,
    drop: Drop,
}

/// Turns on the checked mode: freed objects are quarantined.
pub(crate) fn check() {
    CHECKED.store(true, Ordering::Relaxed);
}

/// `live`, `copies` and `allocs`.
pub(crate) fn stats() -> [i64; 3] {
    [
        LIVE.load(Ordering::Relaxed),
        COPIES.load(Ordering::Relaxed),
        ALLOCS.load(Ordering::Relaxed),
    ]
}

/// A new counted object of `n` bytes; the caller writes its count.
pub(crate) fn new_obj(n: usize) -> *mut u8 {
    let p = sys::alloc(n.max(8));
    LIVE.fetch_add(1, Ordering::Relaxed);
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    p
}

/// Notes a copy made because a buffer or node was shared.
pub(crate) fn copied() {
    COPIES.fetch_add(1, Ordering::Relaxed);
}

/// Frees object `p` without dropping what it holds: its last owner went
/// and its contents were moved out or released.
pub(crate) fn free_obj(p: *mut u8) {
    LIVE.fetch_sub(1, Ordering::Relaxed);
    if CHECKED.load(Ordering::Relaxed) {
        // SAFETY: `p` is a live object; its count word is dead now.
        unsafe { p.cast::<i64>().write(POISON) };
        quarantine(p);
    } else {
        sys::free_raw(p);
    }
}

/// How many freed objects the checked mode holds at most.
const QUARANTINE_OBJECTS: usize = 1 << 16;
/// How many bytes the checked mode holds at most.
const QUARANTINE_BYTES: usize = 256 << 20;

/// The quarantine: a ring of the most recently freed objects, oldest at
/// `Q_HEAD`, `Q_LEN` of them, `Q_BYTES` in all.
static RING: [AtomicPtr<u8>; QUARANTINE_OBJECTS] =
    [const { AtomicPtr::new(core::ptr::null_mut()) }; QUARANTINE_OBJECTS];
static Q_HEAD: AtomicUsize = AtomicUsize::new(0);
static Q_LEN: AtomicUsize = AtomicUsize::new(0);
static Q_BYTES: AtomicUsize = AtomicUsize::new(0);

/// Holds freed object `p` back from libc, so that a retain or release of
/// it finds the poisoned count; past the object or byte bound the oldest
/// held object is really freed, so a long run's memory stays bounded.
fn quarantine(p: *mut u8) {
    hold_back(p, sys::block_size(p), QUARANTINE_OBJECTS, QUARANTINE_BYTES);
}

/// [`quarantine`] of `p`, `size` bytes, holding at most `objects` (no
/// more than the ring's length) and `bytes`.
fn hold_back(p: *mut u8, size: usize, objects: usize, max_bytes: usize) {
    let objects = objects.min(QUARANTINE_OBJECTS);
    loop {
        let (head, len) = (
            Q_HEAD.load(Ordering::Relaxed),
            Q_LEN.load(Ordering::Relaxed),
        );
        let bytes = Q_BYTES.load(Ordering::Relaxed);
        if len == 0 || (len < objects && bytes + size <= max_bytes) {
            break;
        }
        let old = RING.get(head).map_or(core::ptr::null_mut(), |s| {
            s.swap(core::ptr::null_mut(), Ordering::Relaxed)
        });
        if !old.is_null() {
            Q_BYTES.store(
                bytes.saturating_sub(sys::block_size(old)),
                Ordering::Relaxed,
            );
            sys::free_raw(old);
        }
        Q_HEAD.store((head + 1) % QUARANTINE_OBJECTS, Ordering::Relaxed);
        Q_LEN.store(len - 1, Ordering::Relaxed);
    }
    let (head, len) = (
        Q_HEAD.load(Ordering::Relaxed),
        Q_LEN.load(Ordering::Relaxed),
    );
    if let Some(slot) = RING.get((head + len) % QUARANTINE_OBJECTS) {
        slot.store(p, Ordering::Relaxed);
        Q_LEN.store(len + 1, Ordering::Relaxed);
        Q_BYTES.fetch_add(size, Ordering::Relaxed);
    }
}

fn count<'a>(p: *mut u8) -> &'a mut i64 {
    // SAFETY: callers pass a live counted object.
    unsafe { &mut *p.cast::<i64>() }
}

/// Adds an owner to object `p`; null and static objects are skipped.
pub(crate) fn retain(p: *mut u8) {
    if p.is_null() {
        return;
    }
    let c = count(p);
    // Checked first: the poisoned count is negative, so bit 62 is set.
    if *c <= 0 {
        sys::count_error();
    }
    if *c & STATIC != 0 {
        return;
    }
    *c += 1;
}

/// Drops an owner of object `p`; at the last, `drop` then free, through
/// the worklist. Null and static objects are skipped.
pub(crate) fn release(p: *mut u8, drop: Drop) {
    if p.is_null() {
        return;
    }
    let c = count(p);
    // As in [`retain`]: a poisoned count is an error, not a static one.
    if *c <= 0 {
        sys::count_error();
    }
    if *c & STATIC != 0 {
        return;
    }
    if *c > 1 {
        *c -= 1;
        return;
    }
    free_later(p, drop);
}

/// Drops an owner of object `p`, which another owner still holds.
pub(crate) fn release_shared(p: *mut u8) {
    release(p, None);
}

/// Object `p`, whose last owner went, dropped and freed once the
/// outermost release finishes.
pub(crate) fn free_later(p: *mut u8, drop: Drop) {
    let Some(drop) = drop else {
        free_obj(p);
        return;
    };
    push(Item {
        obj: p,
        drop: Some(drop),
    });
    if DRAINING.swap(true, Ordering::Relaxed) {
        return;
    }
    while let Some(it) = pop() {
        if let Some(d) = it.drop {
            d(it.obj);
        }
        free_obj(it.obj);
    }
    DRAINING.store(false, Ordering::Relaxed);
}

fn push(it: Item) {
    let (len, cap) = (LEN.load(Ordering::Relaxed), CAP.load(Ordering::Relaxed));
    let size = core::mem::size_of::<Item>();
    if len == cap {
        let grown = cap.saturating_mul(2).max(64);
        let Some(bytes) = grown.checked_mul(size) else {
            sys::out_of_memory();
        };
        let old = WORK.load(Ordering::Relaxed);
        let p = sys::grow_raw(old.cast(), cap * size, bytes);
        WORK.store(p.cast(), Ordering::Relaxed);
        CAP.store(grown, Ordering::Relaxed);
    }
    // SAFETY: the worklist holds `CAP > len` items.
    unsafe { WORK.load(Ordering::Relaxed).add(len).write(it) };
    LEN.store(len + 1, Ordering::Relaxed);
}

fn pop() -> Option<Item> {
    let len = LEN.load(Ordering::Relaxed).checked_sub(1)?;
    LEN.store(len, Ordering::Relaxed);
    // SAFETY: item `len` was pushed and not yet popped.
    Some(unsafe { WORK.load(Ordering::Relaxed).add(len).read() })
}

/// The bytes of a new string buffer `{ count, bytes… }` of `n` bytes,
/// one owner: where a `Str` points, its count the word before.
pub(crate) fn text_buf(n: usize) -> *mut u8 {
    let p = new_obj(n.saturating_add(8));
    // SAFETY: `p` is fresh and holds the count word then `n` bytes.
    unsafe {
        p.cast::<i64>().write(1);
        p.add(8)
    }
}

/// The string buffer whose bytes start at `b`, or null for null.
fn text_obj(b: *const u8) -> *mut u8 {
    if b.is_null() {
        return core::ptr::null_mut();
    }
    b.cast_mut().wrapping_sub(8)
}

/// Adds an owner to the string buffer whose bytes start at `b`; null-safe.
pub(crate) fn text_retain(b: *const u8) {
    retain(text_obj(b));
}

/// Adds an owner to the string buffer whose bytes start at `b`, a
/// `Str`'s `ptr` (null-safe; a static buffer is skipped).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_retain(b: *const u8) {
    text_retain(b);
}

/// Drops an owner of the string buffer whose bytes start at `b`, a
/// `Str`'s `ptr`, freeing it at the last (null-safe; a static buffer is
/// skipped).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_release(b: *const u8) {
    release(text_obj(b), None);
}

/// Adds an owner to object `p` (null-safe; a static object is skipped).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_retain(p: *mut u8) {
    retain(p);
}

/// Drops an owner of object `p`; at the last, `drop(p)` releases what it
/// holds and `p` is freed. Null-safe; a static object is skipped.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_release(p: *mut u8, drop: Drop) {
    release(p, drop);
}

/// Drops an owner of closure environment `env`, `{ count, drop,
/// captures… }`, whose own `drop` releases the captures. Null-safe.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_release_env(env: *mut u8) {
    if env.is_null() {
        return;
    }
    // SAFETY: an environment holds its drop function after the count.
    let drop = unsafe { env.cast::<Drop>().add(1).read() };
    release(env, drop);
}

/// Serializes the unit tests that touch the worklist, the quarantine or
/// the freed-block note: they are process-wide statics.
#[cfg(test)]
pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that panics while holding it leaves nothing half-done.
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    static DROPPED: AtomicUsize = AtomicUsize::new(0);

    /// An object of count `n`.
    fn obj(n: i64) -> *mut u8 {
        let p = new_obj(16);
        // SAFETY: `p` holds a count.
        unsafe { p.cast::<i64>().write(n) };
        p
    }

    /// Empties the quarantine without freeing what it held.
    fn empty_quarantine() {
        for s in &RING {
            s.store(core::ptr::null_mut(), Ordering::Relaxed);
        }
        Q_HEAD.store(0, Ordering::Relaxed);
        Q_LEN.store(0, Ordering::Relaxed);
        Q_BYTES.store(0, Ordering::Relaxed);
    }

    fn last_freed() -> *mut u8 {
        sys::LAST_FREED.load(Ordering::Relaxed)
    }

    #[test]
    fn the_quarantine_frees_its_oldest_past_the_object_bound() {
        let _g = serial();
        empty_quarantine();
        let ps: Vec<*mut u8> = (0..5).map(|_| obj(0)).collect();
        sys::LAST_FREED.store(core::ptr::null_mut(), Ordering::Relaxed);
        for p in ps.iter().take(4) {
            hold_back(*p, 16, 4, usize::MAX);
        }
        assert!(last_freed().is_null());
        assert_eq!(Q_LEN.load(Ordering::Relaxed), 4);
        hold_back(ps[4], 16, 4, usize::MAX);
        assert_eq!(last_freed(), ps[0]);
        assert_eq!(Q_LEN.load(Ordering::Relaxed), 4);
        assert_eq!(Q_BYTES.load(Ordering::Relaxed), 64);
        empty_quarantine();
    }

    #[test]
    fn the_quarantine_frees_its_oldest_past_the_byte_bound() {
        let _g = serial();
        empty_quarantine();
        let ps: Vec<*mut u8> = (0..4).map(|_| obj(0)).collect();
        sys::LAST_FREED.store(core::ptr::null_mut(), Ordering::Relaxed);
        for p in ps.iter().take(3) {
            hold_back(*p, 16, QUARANTINE_OBJECTS, 48);
        }
        assert!(last_freed().is_null());
        hold_back(ps[3], 16, QUARANTINE_OBJECTS, 48);
        assert_eq!(last_freed(), ps[0]);
        assert_eq!(Q_LEN.load(Ordering::Relaxed), 3);
        assert_eq!(Q_BYTES.load(Ordering::Relaxed), 48);
        // One object past the byte bound is still held, alone.
        hold_back(ps[0], 16, QUARANTINE_OBJECTS, 8);
        assert_eq!(Q_LEN.load(Ordering::Relaxed), 1);
        empty_quarantine();
    }

    #[test]
    fn a_retain_or_release_of_a_freed_object_is_a_count_error() {
        let _g = serial();
        for n in [0, POISON] {
            let p = obj(n);
            assert!(std::panic::catch_unwind(|| retain(p)).is_err());
            assert!(std::panic::catch_unwind(|| release(p, None)).is_err());
            assert_eq!(*count(p), n);
        }
    }

    /// A box `{count, next}` whose drop releases the next box.
    extern "C" fn drop_link(p: *mut u8) {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        // SAFETY: a link holds its next link after the count.
        let next = unsafe { p.cast::<*mut u8>().add(1).read() };
        release(next, Some(drop_link));
    }

    #[test]
    fn a_long_chain_frees_in_constant_stack() {
        let _g = serial();
        let mut next: *mut u8 = core::ptr::null_mut();
        for _ in 0..1_000_000 {
            let p = new_obj(16);
            // SAFETY: `p` holds a count and a pointer.
            unsafe {
                p.cast::<i64>().write(1);
                p.cast::<*mut u8>().add(1).write(next);
            }
            next = p;
        }
        let before = DROPPED.load(Ordering::Relaxed);
        release(next, Some(drop_link));
        assert_eq!(DROPPED.load(Ordering::Relaxed) - before, 1_000_000);
        assert_eq!(LEN.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn static_objects_are_never_counted() {
        let _g = serial();
        let p = new_obj(8);
        // SAFETY: `p` holds a count.
        unsafe { p.cast::<i64>().write(STATIC | 1) };
        retain(p);
        release(p, None);
        release(p, None);
        assert_eq!(*count(p), STATIC | 1);
    }

    #[test]
    fn a_string_buffer_is_counted_through_its_bytes() {
        let _g = serial();
        let b = text_buf(3);
        let obj = b.wrapping_sub(8);
        assert_eq!(*count(obj), 1);
        text_retain(b);
        assert_eq!(*count(obj), 2);
        agl_rt_str_release(b);
        assert_eq!(*count(obj), 1);
        // A zeroed `Str` has a null `ptr`: no buffer, nothing counted.
        agl_rt_str_retain(core::ptr::null());
        agl_rt_str_release(core::ptr::null());
        assert_eq!(*count(obj), 1);
    }
}
