//! `Map` and `Set` (DOC-SPEC 15 lowering table, "Map, Set"; design 962):
//! one flat hash table. A `Map` or `Set` value points to
//! `{ i64 count, i64 len, u32 log2, u32 looks, u64 seed }`, then 2^`log2`
//! slots, none when `log2` is 0, of `{ u64 hash, entry }`. An entry is a
//! `Map`'s `(key, value)` or a `Set`'s item, `esize` bytes with the key
//! first; the value starts at `voff` (`esize` for a `Set`). [`crate::hash`]
//! says what a slot holds, where an entry goes and which a `pop` takes; only
//! this file knows the table's shape.
//!
//! The calls are type-erased behind a descriptor the emitted code builds.
//! A change looks first for its key, a `pop` for any entry, so one that
//! changes nothing copies nothing. A table with one owner is changed in
//! place, or moved to a larger one, or by a `pop` to a smaller. A shared one is copied once, every entry given an owner
//! more, and the copy replaces the caller's reference. Whoever owns it, a
//! table made under another seed than the current one is rebuilt by its
//! first change, so a walk never tells how many owners there were.

use crate::count;
use crate::grow::Grow;
use crate::hash::{self, after, full, probe};
use crate::list::{self, Retain};
use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};

/// The `H` of the key at the pointer, under the seed.
pub type Hash = extern "C" fn(*const u8, u64) -> u64;

/// Whether the values at the two pointers are equal.
pub type Same = extern "C" fn(*const u8, *const u8) -> bool;

/// What the table calls need to know of an entry type.
#[repr(C)]
pub struct Desc {
    /// An entry's size.
    esize: i64,
    /// Where the value starts in an entry; `esize` for a `Set`.
    voff: i64,
    /// The hash of a key.
    hash: Hash,
    /// `==` of two keys.
    same: Same,
    /// Adds an owner to the counted buffers an entry holds.
    retain: Retain,
    /// Releases the key at a pointer: an insert's key whose equal is
    /// already stored.
    release_key: Retain,
    /// Releases the value at a pointer: the value an insert overwrites.
    release_val: Retain,
}

#[repr(C)]
struct Head {
    /// Other workers may change it while this one reads the rest.
    count: AtomicI64,
    len: i64,
    log2: u32,
    /// How many slots the pops of a table of this shape looked at
    /// ([`hash::pick`]). It is the value's: a copy has it too, so which
    /// entry a `pop` takes never tells how many owners there were.
    looks: u32,
    seed: u64,
}

const HEAD: usize = core::mem::size_of::<Head>();

/// The bytes of a slot's hash.
const WORD: usize = 8;

fn head<'a>(h: *mut u8) -> &'a Head {
    // SAFETY: the emitted code passes a live table.
    unsafe { &*h.cast::<Head>() }
}

/// The head of a table that the caller alone owns.
fn head_mut<'a>(h: *mut u8) -> &'a mut Head {
    // SAFETY: a live table, which nobody else reads.
    unsafe { &mut *h.cast::<Head>() }
}

fn bytes(n: i64) -> usize {
    n.max(0) as usize
}

/// The slots of a table.
#[derive(Clone, Copy)]
struct Slots {
    first: *mut u8,
    log2: u32,
    esize: usize,
}

impl Slots {
    fn of(h: *mut u8, esize: i64) -> Slots {
        Slots {
            // SAFETY: a table's slots follow its head.
            first: unsafe { h.add(HEAD) },
            log2: head(h).log2,
            esize: bytes(esize),
        }
    }

    /// The bytes from a slot to the next, a whole number of words so that
    /// each hash is aligned.
    fn stride(self) -> usize {
        WORD + self.esize.next_multiple_of(WORD)
    }

    fn count(self) -> usize {
        hash::slots(self.log2)
    }

    fn slot(self, i: usize) -> *mut u8 {
        // SAFETY: callers pass the index of a slot.
        unsafe { self.first.add(i * self.stride()) }
    }

    fn entry(self, i: usize) -> *mut u8 {
        // SAFETY: a slot holds its entry after its hash.
        unsafe { self.slot(i).add(WORD) }
    }

    /// The hash in slot `i`, 0 when it is empty.
    fn at(self, i: usize) -> u64 {
        // SAFETY: a slot starts with its hash, aligned.
        unsafe { self.slot(i).cast::<u64>().read() }
    }

    fn set(self, i: usize, x: u64) {
        // SAFETY: as for `at`; callers own the table alone.
        unsafe { self.slot(i).cast::<u64>().write(x) };
    }

    /// Moves what slot `from` holds to slot `to`.
    fn shift(self, from: usize, to: usize) {
        // SAFETY: two slots of a table the caller owns alone.
        unsafe { core::ptr::copy_nonoverlapping(self.slot(from), self.slot(to), self.stride()) };
    }

    /// The slot of the entry whose key, of hash `x`, equals the key at
    /// `key`, or where it goes.
    fn find(self, d: &Desc, x: u64, key: *const u8) -> Result<usize, usize> {
        probe(
            self.log2,
            x,
            |i| self.at(i),
            |i| (d.same)(self.entry(i), key),
        )
    }

    /// Puts the entry at `e`, of hash `x`, in slot `p`, where it goes; the
    /// table has room for it.
    fn put_at(self, p: usize, x: u64, e: *const u8) {
        let mut to = hash::gap(self.log2, p, |i| self.at(i));
        while to != p {
            let from = to.wrapping_sub(1) & (self.count() - 1);
            self.shift(from, to);
            to = from;
        }
        self.set(p, x);
        // SAFETY: a slot holds an entry of `esize` bytes.
        unsafe { core::ptr::copy_nonoverlapping(e, self.entry(p), self.esize) };
    }

    /// Puts in the entry at `e`, of hash `x`, whose key no entry has.
    fn add(self, x: u64, e: *const u8) {
        let (Ok(p) | Err(p)) = probe(self.log2, x, |i| self.at(i), |_| false);
        self.put_at(p, x, e);
    }

    /// Empties slot `i`, whose entry is the caller's: the rest of its run
    /// moves back.
    fn close(self, mut i: usize) {
        loop {
            let next = after(i, self.log2);
            if !hash::moves_back(next, self.at(next), self.log2) {
                break;
            }
            self.shift(next, i);
            i = next;
        }
        self.set(i, 0);
    }
}

/// The hash and the entry of each slot in use of table `h`, in walk order.
fn walk(h: *mut u8, esize: i64) -> impl Iterator<Item = (u64, *mut u8)> {
    let t = Slots::of(h, esize);
    (0..t.count())
        .map(move |i| (t.at(i), t.entry(i)))
        .filter(|(x, _)| *x != 0)
}

/// The entries of table `h`, in walk order.
pub(crate) fn entries(h: *mut u8, esize: i64) -> impl Iterator<Item = *mut u8> {
    walk(h, esize).map(|(_, e)| e)
}

/// A table of `log2` with no entry, one owner; `marked` when it takes the
/// place of a marked one (GT-7).
fn new(log2: u32, seed: u64, esize: i64, marked: bool) -> *mut u8 {
    let empty = Slots {
        first: core::ptr::null_mut(),
        log2,
        esize: bytes(esize),
    };
    let size = empty
        .count()
        .checked_mul(empty.stride())
        .and_then(|n| n.checked_add(HEAD));
    let Some(size) = size else {
        crate::sys::out_of_memory();
    };
    let h = if marked {
        count::new_marked(size)
    } else {
        let h = count::new_obj(size);
        *head_mut(h).count.get_mut() = 1;
        h
    };
    let hh = head_mut(h);
    hh.len = 0;
    hh.log2 = log2;
    hh.looks = 0;
    hh.seed = seed;
    let t = Slots::of(h, esize);
    for i in 0..t.count() {
        t.set(i, 0);
    }
    h
}

/// Makes the table in `slot` one its owner may write, of `log2` and under
/// `seed`. One owner's is moved when either differs; a shared one is
/// copied, each entry given an owner more.
fn writable(slot: *mut *mut u8, d: &Desc, seed: u64, log2: u32) -> *mut u8 {
    // SAFETY: `slot` is the owner's live slot.
    let h = unsafe { *slot };
    let shared = count::owners(h) > 1;
    let (as_is, reseeded) = (head(h).log2 == log2, head(h).seed != seed);
    if !shared && as_is && !reseeded {
        return h;
    }
    let c = new(log2, seed, d.esize, count::marked(h));
    let (from, to) = (Slots::of(h, d.esize), Slots::of(c, d.esize));
    if as_is && !reseeded {
        // SAFETY: two tables of one shape.
        unsafe {
            core::ptr::copy_nonoverlapping(from.first, to.first, from.count() * from.stride());
        }
        head_mut(c).looks = head(h).looks;
    } else {
        for (x, e) in walk(h, d.esize) {
            let x = if reseeded {
                full((d.hash)(e, seed), seed)
            } else {
                x
            };
            to.add(x, e);
        }
    }
    head_mut(c).len = head(h).len;
    if shared {
        if let Some(r) = d.retain {
            entries(c, d.esize).for_each(|e| r(e));
        }
        count::copied();
        // The copy replaces the reference the caller held.
        if count::let_go(h) {
            entries(h, d.esize).for_each(|e| visit(d, e));
            count::free_obj(h);
        }
    } else {
        count::free_obj(h);
    }
    // SAFETY: as above.
    unsafe { *slot = c };
    c
}

/// The hash of the key at `key` in table `h`.
fn hashed(h: *mut u8, d: &Desc, key: *const u8) -> u64 {
    let seed = head(h).seed;
    full((d.hash)(key, seed), seed)
}

/// The slot of the entry of table `h` whose key equals the one at `key`.
fn find(h: *mut u8, d: &Desc, key: *const u8) -> Option<usize> {
    Slots::of(h, d.esize).find(d, hashed(h, d, key), key).ok()
}

/// Releases the key and the value of entry `e`, or marks them within
/// [`count::cross`].
fn visit(d: &Desc, e: *mut u8) {
    if let Some(r) = d.release_key {
        r(e);
    }
    if let Some(r) = d.release_val {
        r(value(d, e));
    }
}

/// The value in entry `e` of a `Map`.
fn value(d: &Desc, e: *mut u8) -> *mut u8 {
    // SAFETY: the value sits at `voff`, inside the entry.
    unsafe { e.add(bytes(d.voff.min(d.esize))) }
}

/// Entry `e`, owned, put in the table in `slot`: a new entry, or the value
/// of the one with its key. Whether it is new.
fn put(slot: *mut *mut u8, d: &Desc, seed: u64, e: *mut u8) -> bool {
    // SAFETY: `slot` is the owner's live slot.
    let h = unsafe { *slot };
    let (x, t) = (hashed(h, d, e), Slots::of(h, d.esize));
    let found = t.find(d, x, e);
    if found.is_ok() && d.voff >= d.esize {
        // Of an equal item the stored one stays.
        visit(d, e);
        return false;
    }
    let log2 = match found {
        Ok(_) => t.log2,
        Err(_) => hash::room(bytes(head(h).len), t.log2),
    };
    let c = writable(slot, d, seed, log2);
    if count::marked(c) && !crate::races::seeded(b"unmarked-into") {
        // Stored into marked storage, the entry is marked (GT-7).
        count::cross(true, || visit(d, e));
    }
    let (x, found) = if c == h {
        (x, found)
    } else {
        // Neither slot nor hash outlives a move.
        let x = hashed(c, d, e);
        (x, Slots::of(c, d.esize).find(d, x, e))
    };
    let t = Slots::of(c, d.esize);
    match found {
        Ok(i) => {
            if let Some(r) = d.release_key {
                r(e);
            }
            let to = value(d, t.entry(i));
            if let Some(r) = d.release_val {
                r(to);
            }
            let size = bytes(d.esize) - bytes(d.voff);
            // SAFETY: both entries hold a value of `size` bytes.
            unsafe { core::ptr::copy_nonoverlapping(value(d, e), to, size) };
            false
        }
        Err(p) => {
            t.put_at(p, x, e);
            head_mut(c).len += 1;
            true
        }
    }
}

/// Entry `e`, held elsewhere too, put in the table in `slot`. Whether it is
/// new.
fn put_shared(slot: *mut *mut u8, d: &Desc, seed: u64, e: *mut u8) -> bool {
    if let Some(r) = d.retain {
        r(e);
    }
    put(slot, d, seed, e)
}

/// The table in `slot`, made its owner's to write, and the slot in it of
/// the entry whose key equals the one at `key`; `None`, and no change, when
/// there is none.
fn own(slot: *mut *mut u8, d: &Desc, seed: u64, key: *const u8) -> Option<(*mut u8, usize)> {
    // SAFETY: `slot` is the owner's live slot.
    let h = unsafe { *slot };
    let i = find(h, d, key)?;
    let c = writable(slot, d, seed, head(h).log2);
    if c == h {
        return Some((c, i));
    }
    Some((c, find(c, d, key)?))
}

/// Moves the entry whose key equals the one at `key` out of the table in
/// `slot` to `out`; false, and no change, when there is none.
fn take(slot: *mut *mut u8, d: &Desc, seed: u64, key: *const u8, out: *mut u8) -> bool {
    let Some((c, i)) = own(slot, d, seed, key) else {
        return false;
    };
    move_out(c, d, i, out);
    true
}

/// Moves the entry in slot `i` of table `h`, its owner's alone, to `out`.
fn move_out(h: *mut u8, d: &Desc, i: usize, out: *mut u8) {
    let t = Slots::of(h, d.esize);
    // SAFETY: `out` has room for an entry.
    unsafe { core::ptr::copy_nonoverlapping(t.entry(i), out, t.esize) };
    t.close(i);
    head_mut(h).len -= 1;
}

/// Moves the entry [`hash::pick`] names out of the table in `slot` to
/// `out`; false, and no change, when it has none.
fn pop(slot: *mut *mut u8, d: &Desc, seed: u64, out: *mut u8) -> bool {
    // SAFETY: `slot` is the owner's live slot.
    let h = unsafe { *slot };
    let len = bytes(head(h).len);
    if len == 0 {
        return false;
    }
    let c = writable(slot, d, seed, hash::fewer(len, head(h).log2));
    let t = Slots::of(c, d.esize);
    let i = hash::pick(t.log2, &mut head_mut(c).looks, |i| t.at(i));
    move_out(c, d, i, out);
    true
}

/// A table of the entries of list `l` in order, each retained; the index of
/// the first whose key an earlier one has goes to `again`.
fn from(l: *mut u8, d: &Desc, seed: u64, mut again: impl FnMut(usize)) -> *mut u8 {
    let mut h = new(0, seed, d.esize, false);
    for i in 0..list::len(l) {
        if !put_shared(&raw mut h, d, seed, list::at(l, bytes(d.esize), i)) {
            again(i);
        }
    }
    h
}

fn union(a: *mut u8, b: *mut u8, d: &Desc, seed: u64) -> *mut u8 {
    count::retain(a);
    let mut h = a;
    for e in entries(b, d.esize) {
        put_shared(&raw mut h, d, seed, e);
    }
    h
}

fn filter(a: *mut u8, b: *mut u8, d: &Desc, seed: u64, keep: bool) -> *mut u8 {
    let mut h = new(0, seed, d.esize, false);
    for e in entries(a, d.esize) {
        if find(b, d, e).is_some() == keep {
            put_shared(&raw mut h, d, seed, e);
        }
    }
    h
}

// ---- the current seed ----

/// The program's seed, which each task starts with.
static SEED: AtomicU64 = AtomicU64::new(0);

#[cfg(not(test))]
pub(crate) fn program_seed() -> u64 {
    SEED.load(Ordering::Relaxed)
}

/// The seed of a table made now: the program's, or [`hash::CONST_SEED`]
/// while the running task evaluates a constant.
fn seed() -> u64 {
    crate::head::head().seed.get()
}

/// Draws the program's seed, at the process entry: from its own seed under
/// the simulated `Io`, else from the operating system's entropy. When there
/// is none, the clock and an address do: a program that uses no `Rand` must
/// still start.
#[cfg(not(test))]
pub(crate) fn start() {
    let s = if crate::simulated() {
        hash::sim_seed(crate::seed())
    } else if let Some(told) = told() {
        told
    } else {
        let clock = || hash::mix(crate::cap::moment(), (&raw const SEED).addr() as u64);
        crate::rand::entropy().unwrap_or_else(clock)
    };
    SEED.store(s, Ordering::Relaxed);
}

/// The seed in `AGL_RT_SEED`, which a debug build takes so that a test can
/// compare what two runs under the real `Io` print.
#[cfg(not(test))]
fn told() -> Option<u64> {
    if !cfg!(agl_audit) {
        return None;
    }
    // SAFETY: libc `getenv` with a NUL-terminated name, whose value is
    // NUL-terminated.
    let p = unsafe { crate::getenv(c"AGL_RT_SEED".as_ptr().cast()) };
    core::str::from_utf8(crate::cstr(p)).ok()?.parse().ok()
}

/// The current seed: what an `Lru` made now hashes its keys under.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seed() -> u64 {
    seed()
}

/// A constant's initializer begins: makes the seed of constants the current
/// one, and gives the one that was, for [`seed_back`].
pub(crate) fn seed_const() -> u64 {
    crate::sched::hold();
    crate::head::head().seed.replace(hash::CONST_SEED)
}

/// The initializer returned or trapped: makes `s` the current seed again.
pub(crate) fn seed_back(s: u64) {
    crate::head::head().seed.set(s);
    crate::sched::let_go();
}

// ---- the calls ----

fn desc<'a>(d: *const Desc) -> &'a Desc {
    // SAFETY: the emitted code passes a live descriptor.
    unsafe { &*d }
}

/// The entries of table `h`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_len(h: *mut u8) -> i64 {
    head(h).len
}

/// The entry in the first slot in use of table `h` from slot `*at` on, and
/// in `at` the slot after it; null when there is none.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_next(h: *mut u8, esize: i64, at: *mut i64) -> *mut u8 {
    let t = Slots::of(h, esize);
    // SAFETY: the emitted code passes its cursor.
    let mut i = bytes(unsafe { *at });
    while i < t.count() {
        i += 1;
        if t.at(i - 1) != 0 {
            // SAFETY: as above.
            unsafe { *at = i as i64 };
            return t.entry(i - 1);
        }
    }
    core::ptr::null_mut()
}

/// The stored entry whose key equals the key at `key`, or null.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_get(h: *mut u8, d: *const Desc, key: *const u8) -> *mut u8 {
    let d = desc(d);
    match find(h, d, key) {
        Some(i) => Slots::of(h, d.esize).entry(i),
        None => core::ptr::null_mut(),
    }
}

/// `Map.update` on the table in `slot`: the stored entry whose key equals
/// the one at `key`, to change its value in place, the table made its
/// owner's alone first; null, and no change, when there is none.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_at(slot: *mut *mut u8, d: *const Desc, key: *const u8) -> *mut u8 {
    let d = desc(d);
    match own(slot, d, seed(), key) {
        Some((c, i)) => Slots::of(c, d.esize).entry(i),
        None => core::ptr::null_mut(),
    }
}

/// `Map.update_all` on the table in `slot`, which has an entry: the table,
/// made its owner's alone, to change each value in place.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_unique(slot: *mut *mut u8, d: *const Desc) -> *mut u8 {
    // SAFETY: `slot` is the owner's live slot.
    let log2 = head(unsafe { *slot }).log2;
    writable(slot, desc(d), seed(), log2)
}

/// `Map.insert` and `Set.insert` on the table in `slot`: entry `e`, owned,
/// added, or the value of the entry with its key replaced.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_insert(slot: *mut *mut u8, d: *const Desc, e: *mut u8) {
    put(slot, desc(d), seed(), e);
}

/// `Map.remove` and `Set.remove` on the table in `slot`: the entry whose key
/// equals the one at `key` moved to `out`; false when there is none.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_remove(
    slot: *mut *mut u8,
    d: *const Desc,
    key: *const u8,
    out: *mut u8,
) -> bool {
    take(slot, desc(d), seed(), key, out)
}

/// `Map.pop` and `Set.pop` on the table in `slot`: one entry moved to
/// `out`; false when there is none.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_pop(slot: *mut *mut u8, d: *const Desc, out: *mut u8) -> bool {
    pop(slot, desc(d), seed(), out)
}

/// `Map.from`, `Set.from` and `Seq.to_set`: the entries of list `l` in
/// order, each retained; of equal keys the first stays and the last value
/// wins.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_from(l: *mut u8, d: *const Desc) -> *mut u8 {
    from(l, desc(d), seed(), |_| ())
}

/// `json.decode`'s `Set` or `Map` of the entries of list `l`, in text
/// order: -1 with the table in `out`, each entry retained, or the index of
/// the first whose key an earlier one has (JS-5).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_table(l: *mut u8, d: *const Desc, out: *mut *mut u8) -> i64 {
    let d = desc(d);
    let mut twice = None;
    let h = from(l, d, seed(), |i| {
        twice.get_or_insert(i as i64);
    });
    let Some(i) = twice else {
        // SAFETY: the emitted code passes a slot for the table.
        unsafe { out.write(h) };
        return -1;
    };
    // This call alone owns it.
    entries(h, d.esize).for_each(|e| visit(d, e));
    count::free_obj(h);
    i
}

/// `Set.union`: `a`, then each of `b`'s items `a` lacks.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_union(a: *mut u8, b: *mut u8, d: *const Desc) -> *mut u8 {
    union(a, b, desc(d), seed())
}

/// `Set.intersect` (`keep`) or `Set.minus`: `a`'s items `b` has, or lacks.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_filter(
    a: *mut u8,
    b: *mut u8,
    d: *const Desc,
    keep: bool,
) -> *mut u8 {
    filter(a, b, desc(d), seed(), keep)
}

/// A new `List` of `size` bytes at `off` of each entry of table `h`, in
/// walk order, each retained by `retain`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_list(
    h: *mut u8,
    esize: i64,
    off: i64,
    size: i64,
    retain: Retain,
) -> *mut u8 {
    let (n, size) = (bytes(head(h).len), bytes(size));
    let out = list::new(n, size);
    for (i, e) in entries(h, esize).enumerate() {
        let to = list::at(out, size, i);
        // SAFETY: the entry holds `size` bytes at `off`; the list room.
        unsafe { core::ptr::copy_nonoverlapping(e.add(bytes(off)), to, size) };
        if let Some(r) = retain {
            r(to);
        }
    }
    list::set_len(out, n);
    out
}

/// Whether tables `a` and `b` hold equal entries, by `same` of two whole
/// entries, in whatever order.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_eq(a: *mut u8, b: *mut u8, d: *const Desc, same: Same) -> bool {
    if a == b {
        return true;
    }
    let d = desc(d);
    let (t, one_seed) = (Slots::of(b, d.esize), head(a).seed == head(b).seed);
    head(a).len == head(b).len
        && walk(a, d.esize).all(|(x, e)| {
            let x = if one_seed { x } else { hashed(b, d, e) };
            probe(t.log2, x, |i| t.at(i), |i| same(t.entry(i), e)).is_ok()
        })
}

/// The hash of table `h` under `seed`: one for two tables
/// [`agl_rt_table_eq`] calls equal. `hash` is of a whole entry; `item` when
/// an entry is its own key, as a `Set`'s.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_hash(
    h: *mut u8,
    seed: u64,
    esize: i64,
    hash: Hash,
    item: bool,
) -> u64 {
    // Such an entry's slot holds the word to add.
    let held = item && head(h).seed == seed;
    let sum = walk(h, esize).fold(0u64, |sum, (x, e)| {
        sum.wrapping_add(if held { x } else { full(hash(e, seed), seed) })
    });
    hash::unordered(bytes(head(h).len), sum, seed)
}

/// Releases by `release` each entry of table `h`, whose last owner went.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_table_drop(h: *mut u8, esize: i64, release: Retain) {
    if let Some(r) = release {
        entries(h, esize).for_each(|e| r(e));
    }
}

/// Sorts list `l` of `(String, String)`, the text of a key and of its whole
/// entry, by the bytes of the first, ties by the second (DOC-SPEC 13, "Order
/// in `Map` and `Set`", rule 6).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_text_sort(l: *mut u8) {
    let size = core::mem::size_of::<[crate::Str; 2]>();
    // SAFETY: the emitted code passes a list this caller alone owns, of
    // pairs of `Str`s.
    let pairs = unsafe {
        core::slice::from_raw_parts_mut(
            list::at(l, size, 0).cast::<[crate::Str; 2]>(),
            list::len(l),
        )
    };
    pairs.sort_unstable_by(|[a, x], [b, y]| {
        let text = |s: &crate::Str| crate::sys::bytes(s);
        text(a).cmp(text(b)).then_with(|| text(x).cmp(text(y)))
    });
}

/// Where the text of each entry of a table is in `out`: it starts, its key
/// ends, it ends.
pub(crate) type Span = (usize, usize, usize);

/// The entries' texts of `out`, one after another from the first of
/// `spans`, put in the order of [`agl_rt_text_sort`] with `,` between them.
pub(crate) fn sort_texts(out: &mut Grow<u8>, spans: &mut Grow<Span>) {
    // One text is in order as it is; a copy at each of many levels would
    // add up.
    let &[(base, ..), _, ..] = spans.as_slice() else {
        return;
    };
    let mut sorted = Grow::new();
    {
        let text = out.as_slice();
        let part = |a: usize, b: usize| text.get(a..b).unwrap_or_default();
        spans.as_mut_slice().sort_unstable_by(|a, b| {
            let key = part(a.0, a.1).cmp(part(b.0, b.1));
            key.then_with(|| part(a.0, a.2).cmp(part(b.0, b.2)))
        });
        for (n, &(from, _, to)) in spans.as_slice().iter().enumerate() {
            if n > 0 {
                sorted.push(b',');
            }
            sorted.extend(part(from, to));
        }
    }
    out.truncate(base);
    out.extend(sorted.as_slice());
    sorted.free();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::tests::list_of;
    use crate::worker::threads::in_turns;
    use core::sync::atomic::AtomicPtr;
    use std::collections::BTreeMap;

    extern "C" fn int_hash(k: *const u8, _: u64) -> u64 {
        // SAFETY: a key is an `i64`.
        unsafe { k.cast::<i64>().read() }.cast_unsigned()
    }

    /// Three hashes for every key, so runs are long and most hashes tie.
    extern "C" fn few(k: *const u8, _: u64) -> u64 {
        int_hash(k, 0) % 3
    }

    extern "C" fn same_int(a: *const u8, b: *const u8) -> bool {
        int_hash(a, 0) == int_hash(b, 0)
    }

    extern "C" fn same_pair(a: *const u8, b: *const u8) -> bool {
        // SAFETY: an entry is two `i64`s.
        unsafe { *a.cast::<[i64; 2]>() == *b.cast::<[i64; 2]>() }
    }

    extern "C" fn hash_pair(e: *const u8, s: u64) -> u64 {
        // SAFETY: as above.
        let [k, v] = unsafe { *e.cast::<[i64; 2]>() };
        hash::mix(hash::mix(s, k.cast_unsigned()), v.cast_unsigned())
    }

    /// A `Map<Int, Int>`.
    fn int_map() -> Desc {
        Desc {
            esize: 16,
            voff: 8,
            hash: int_hash,
            same: same_int,
            retain: None,
            release_key: None,
            release_val: None,
        }
    }

    fn insert(slot: &mut *mut u8, d: &Desc, seed: u64, k: i64, v: i64) -> bool {
        put(slot, d, seed, [k, v].as_mut_ptr().cast())
    }

    fn remove(slot: &mut *mut u8, d: &Desc, seed: u64, k: i64) -> Option<i64> {
        let mut out = [0i64; 2];
        let key = (&raw const k).cast();
        take(slot, d, seed, key, out.as_mut_ptr().cast()).then(|| {
            assert_eq!(out[0], k);
            out[1]
        })
    }

    fn popped(slot: &mut *mut u8, d: &Desc, seed: u64) -> Option<(i64, i64)> {
        let mut out = [0i64; 2];
        pop(slot, d, seed, out.as_mut_ptr().cast()).then_some((out[0], out[1]))
    }

    fn pairs(h: *mut u8) -> Vec<(i64, i64)> {
        // SAFETY: as `same_pair`.
        let pair = |e: *mut u8| unsafe { *e.cast::<[i64; 2]>() };
        entries(h, 16).map(pair).map(|[k, v]| (k, v)).collect()
    }

    /// Every slot of a table of `(Int, Int)`: its hash and its entry.
    fn layout(h: *mut u8) -> Vec<Option<(u64, i64, i64)>> {
        let t = Slots::of(h, 16);
        let mut out = vec![None; t.count()];
        for (i, slot) in out.iter_mut().enumerate() {
            if t.at(i) != 0 {
                // SAFETY: as `same_pair`.
                let [k, v] = unsafe { *t.entry(i).cast::<[i64; 2]>() };
                *slot = Some((t.at(i), k, v));
            }
        }
        out
    }

    /// `h` holds what `model` does, each entry where a search finds it.
    fn check(h: *mut u8, d: &Desc, model: &[(i64, i64)]) {
        let t = Slots::of(h, 16);
        assert!(head(h).len * 4 <= t.count() as i64 * 3);
        assert_eq!(head(h).len, model.len() as i64);
        let mut got = pairs(h);
        got.sort_unstable();
        let mut want = model.to_vec();
        want.sort_unstable();
        assert_eq!(got, want);
        for (k, v) in model {
            let e = agl_rt_table_get(h, d, (&raw const *k).cast());
            assert!(!e.is_null(), "{k} is lost");
            // SAFETY: as `same_pair`.
            assert_eq!(unsafe { *e.cast::<[i64; 2]>() }, [*k, *v]);
        }
    }

    struct Rnd(u64);

    impl Rnd {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    #[test]
    fn inserts_and_removes_keep_every_snapshot_right_and_apart() {
        let _g = count::serial();
        for hash in [int_hash as Hash, few] {
            let d = Desc { hash, ..int_map() };
            let mut r = Rnd(0x2545_f491_4f6c_dd1d);
            let mut slots = vec![new(0, 5, 16, false)];
            let mut models: Vec<Vec<(i64, i64)>> = vec![Vec::new()];
            for step in 0..20_000i64 {
                let i = r.below(slots.len() as u64) as usize;
                let k = r.below(200) as i64;
                // Two seeds in turn, so tables are re-seeded too.
                let seed = 5 + step.cast_unsigned() / 5_000 % 2;
                let at = models[i].iter().position(|e| e.0 == k);
                match r.below(20) {
                    0 if slots.len() < 8 => {
                        // `let snap = m`: one more owner of the table.
                        count::retain(slots[i]);
                        slots.push(slots[i]);
                        models.push(models[i].clone());
                    }
                    0..=11 => {
                        assert_eq!(insert(&mut slots[i], &d, seed, k, step), at.is_none());
                        match at {
                            Some(at) => models[i][at].1 = step,
                            None => models[i].push((k, step)),
                        }
                    }
                    _ => {
                        let want = at.map(|at| models[i].swap_remove(at).1);
                        assert_eq!(remove(&mut slots[i], &d, seed, k), want);
                    }
                }
                if step % 50 == 0 {
                    for (h, model) in slots.iter().zip(&models) {
                        check(*h, &d, model);
                    }
                }
            }
            slots.iter().for_each(|h| count::release(*h, None));
        }
    }

    /// The layout is the entries', the capacity's and the seed's, not the
    /// history's: the runs that wrap past the last slot included.
    #[test]
    fn the_layout_does_not_tell_how_the_table_was_built() {
        let _g = count::serial();
        let d = int_map();
        let mut r = Rnd(77);
        let mut wrapped = 0;
        for seed in 0..400u64 {
            let n = 1 + r.below(40) as usize;
            let keys: Vec<i64> = (0..n as i64).map(|k| k * 7).collect();
            let build = |order: &[i64]| {
                let mut h = new(0, seed, 16, false);
                for k in order {
                    insert(&mut h, &d, seed, *k, *k);
                }
                h
            };
            let one = build(&keys);
            let mut other = keys.clone();
            for i in (1..n).rev() {
                other.swap(i, r.below(i as u64 + 1) as usize);
            }
            let mut two = build(&other);
            assert_eq!(layout(one), layout(two));
            // One more and one less, where that does not grow it.
            if hash::room(n, head(two).log2) == head(two).log2 {
                insert(&mut two, &d, seed, -1, 0);
                assert_ne!(layout(one), layout(two));
                assert_eq!(remove(&mut two, &d, seed, -1), Some(0));
                assert_eq!(layout(one), layout(two));
            }
            let t = Slots::of(one, 16);
            let log2 = t.log2;
            wrapped +=
                usize::from((0..t.count()).any(|i| t.at(i) != 0 && hash::home(t.at(i), log2) > i));
            count::release(one, None);
            count::release(two, None);
        }
        assert!(wrapped > 20, "too few runs wrap: {wrapped}");
    }

    #[test]
    fn a_table_doubles_when_the_next_entry_would_pass_three_quarters() {
        let _g = count::serial();
        let d = int_map();
        let mut h = new(0, 1, 16, false);
        let mut sizes = vec![Slots::of(h, 16).count()];
        for k in 0..13 {
            insert(&mut h, &d, 1, k, 0);
            sizes.push(Slots::of(h, 16).count());
        }
        assert_eq!(sizes, [0, 4, 4, 4, 8, 8, 8, 16, 16, 16, 16, 16, 16, 32]);
        for k in 0..13 {
            assert_eq!(remove(&mut h, &d, 1, k), Some(0));
        }
        // A `remove` never shrinks it.
        assert_eq!((Slots::of(h, 16).count(), head(h).len), (32, 0));
        count::release(h, None);
    }

    /// The slots `n` pops of the table in `slot` visit: those they look at,
    /// those they read to close the gap, and every slot of a table they
    /// leave for a smaller one. `between` runs before each.
    fn visits(slot: &mut *mut u8, n: usize, mut between: impl FnMut(&mut *mut u8)) -> usize {
        let d = int_map();
        let mut sum = 0;
        for _ in 0..n {
            between(slot);
            let (was, t) = (*slot, Slots::of(*slot, 16));
            let (count, had) = (t.count(), head(was).looks);
            let mut looks = had;
            let mut i = after(hash::pick(t.log2, &mut looks, |i| t.at(i)), t.log2);
            let mut closes = 1;
            while hash::moves_back(i, t.at(i), t.log2) {
                i = after(i, t.log2);
                closes += 1;
            }
            assert!(popped(slot, &d, 5).is_some());
            sum += if *slot == was {
                assert_eq!(head(was).looks, looks);
                looks.wrapping_sub(had) as usize + closes
            } else {
                count + head(*slot).looks as usize
            };
        }
        sum
    }

    /// A table of the keys below `n`: 3 * 2^k of them fill it to the most it
    /// may hold.
    fn keys_below(n: i64) -> *mut u8 {
        let es: Vec<[i64; 2]> = (0..n).map(|k| [k, k]).collect();
        from(list_of(&es), &int_map(), 5, |_| ())
    }

    #[test]
    fn a_drain_visits_few_slots_for_each_entry_whatever_the_size() {
        let _g = count::serial();
        for n in [48, 768, 12_288, 196_608] {
            let mut h = keys_below(n);
            let all = visits(&mut h, n as usize, |_| ());
            assert!(all < n as usize * 10, "{n} entries: {all} slots");
            assert_eq!(popped(&mut h, &int_map(), 5), None);
            count::release(h, None);
        }
    }

    #[test]
    fn pops_with_inserts_between_do_not_crowd_the_table() {
        let _g = count::serial();
        for (n, pops) in [(12_100, 60_000), (12_100, 240_000)] {
            let mut h = keys_below(n);
            let mut next = n;
            let all = visits(&mut h, pops, |h| {
                insert(h, &int_map(), 5, next, 0);
                next += 1;
            });
            assert_eq!(Slots::of(h, 16).count(), 1 << 14);
            assert!(all < pops * 12, "{pops} pops: {all} slots");
            count::release(h, None);
        }
    }

    #[test]
    fn a_drain_after_removes_in_walk_order_visits_few_slots() {
        let _g = count::serial();
        for n in [12_288i64, 98_304] {
            let mut h = keys_below(n);
            let half = n as usize / 2;
            for (k, _) in pairs(h).into_iter().take(half) {
                remove(&mut h, &int_map(), 5, k);
            }
            let all = visits(&mut h, half, |_| ());
            assert!(all < half * 16, "{half} entries: {all} slots");
            count::release(h, None);
        }
    }

    #[test]
    fn a_nearly_empty_table_shrinks_once_and_then_pops_soon() {
        let _g = count::serial();
        let d = int_map();
        let mut h = keys_below(4_000);
        for k in 4..4_000 {
            remove(&mut h, &d, 5, k);
        }
        assert_eq!(Slots::of(h, 16).count(), 8_192);
        let first = visits(&mut h, 1, |_| ());
        assert_eq!(Slots::of(h, 16).count(), 16);
        assert!(first < 8_192 + 16, "{first} slots");
        let mut next = 4_000;
        let rest = visits(&mut h, 1_000, |h| {
            insert(h, &d, 5, next, 0);
            next += 1;
        });
        assert!(rest < 1_000 * 8, "{rest} slots");
        assert_eq!(head(h).len, 3);
        count::release(h, None);
    }

    /// Every state a pop meets, with one owner and with two: the same entry
    /// goes, and the other owner keeps what it had.
    #[test]
    fn a_pop_takes_what_it_would_with_one_owner() {
        let _g = count::serial();
        let d = int_map();
        let mut alone = keys_below(200);
        let mut shared = keys_below(200);
        // A pop of a table under another seed, and of one to be made
        // smaller, among them.
        for left in (0..200).rev() {
            let seed = 5 + u64::from(left < 100);
            let kept = shared;
            count::retain(kept);
            let (had, looks) = (layout(kept), head(kept).looks);
            let got = popped(&mut shared, &d, seed);
            assert_eq!(got, popped(&mut alone, &d, seed));
            assert!(got.is_some() && shared != kept);
            assert_eq!(layout(alone), layout(shared));
            assert_eq!(head(alone).looks, head(shared).looks);
            assert_eq!((layout(kept), head(kept).looks), (had, looks));
            assert_eq!((head(shared).len, count::owners(kept)), (left, 1));
            count::release(kept, None);
        }
        // An empty one is not copied, whatever the seed.
        let kept = shared;
        count::retain(kept);
        assert_eq!(popped(&mut shared, &d, 9), None);
        assert_eq!((shared, count::owners(shared)), (kept, 2));
        count::release(shared, None);
        count::release(shared, None);
        count::release(alone, None);
    }

    #[test]
    fn a_change_that_changes_nothing_leaves_a_shared_table() {
        let _g = count::serial();
        let d = int_map();
        let set = Desc {
            esize: 8,
            voff: 8,
            ..int_map()
        };
        let mut h = from(list_of(&[1i64, 2, 3]), &set, 1, |_| ());
        let first = h;
        count::retain(h);
        // The current seed is another: nothing is re-seeded either.
        assert!(!put(&raw mut h, &set, 2, [2i64].as_mut_ptr().cast()));
        let gone = 9i64;
        let mut out = 0i64;
        let key = (&raw const gone).cast();
        assert!(!take(&raw mut h, &set, 2, key, (&raw mut out).cast()));
        assert!(own(&raw mut h, &set, 2, key).is_none());
        assert_eq!((h, count::owners(h)), (first, 2));
        // One that does copies once, and takes the seed.
        assert!(put(&raw mut h, &set, 2, [9i64].as_mut_ptr().cast()));
        assert_ne!(h, first);
        assert_eq!((count::owners(h), count::owners(first)), (1, 1));
        assert_eq!((head(h).seed, head(first).seed), (2, 1));
        assert_eq!((head(h).len, head(first).len), (4, 3));
        assert!(!agl_rt_table_eq(h, first, &d, same_int));
        count::release(h, None);
        count::release(first, None);
    }

    #[test]
    fn an_entry_to_change_is_in_a_table_of_one_owner() {
        let _g = count::serial();
        let d = int_map();
        let mut h = from(list_of(&[[1i64, 10], [2, 20]]), &d, 1, |_| ());
        let first = h;
        count::retain(h);
        // Shared, and then of another seed: each time the entry's place in
        // the new table comes back.
        for (seed, v) in [(1, 11i64), (1, 12), (2, 13)] {
            let two = 2i64;
            let (t, i) = own(&raw mut h, &d, seed, (&raw const two).cast()).expect("the entry");
            assert_eq!((t, head(t).seed), (h, seed));
            // SAFETY: the value of an entry of this test's own table.
            unsafe { value(&d, Slots::of(t, 16).entry(i)).cast::<i64>().write(v) };
            check(h, &d, &[(1, 10), (2, v)]);
        }
        assert_eq!(pairs(first).len(), 2);
        check(first, &d, &[(1, 10), (2, 20)]);
        count::release(h, None);
        count::release(first, None);
    }

    #[test]
    fn a_table_of_another_seed_takes_the_current_one_with_one_owner_too() {
        let _g = count::serial();
        let d = int_map();
        let es = [[1i64, 10], [2, 20], [3, 30], [4, 40]];
        let mut h = from(list_of(&es), &d, 1, |_| ());
        // A replaced value never grows a table, but re-seeds it.
        assert!(!insert(&mut h, &d, 2, 3, 33));
        assert_eq!((head(h).seed, Slots::of(h, 16).count()), (2, 8));
        check(h, &d, &[(1, 10), (2, 20), (3, 33), (4, 40)]);
        count::release(h, None);
    }

    #[test]
    fn equal_tables_hash_alike_under_whatever_seeds() {
        let _g = count::serial();
        let d = int_map();
        let up: Vec<[i64; 2]> = (0..50).map(|k| [k, -k]).collect();
        let down: Vec<[i64; 2]> = up.iter().rev().copied().collect();
        let (a, b) = (
            from(list_of(&up), &d, 1, |_| ()),
            from(list_of(&down), &d, 2, |_| ()),
        );
        let hash = |h, s| agl_rt_table_hash(h, s, 16, hash_pair, false);
        assert!(agl_rt_table_eq(a, b, &d, same_pair));
        assert!(agl_rt_table_eq(b, a, &d, same_pair));
        assert_eq!(hash(a, 7), hash(b, 7));
        let mut c = b;
        count::retain(b);
        insert(&mut c, &d, 2, 9, 0);
        assert!(!agl_rt_table_eq(a, c, &d, same_pair));
        assert_ne!(hash(a, 7), hash(c, 7));
        // A `Set`'s slots hold the words its hash adds, under its own seed.
        let set = Desc {
            esize: 8,
            voff: 8,
            ..int_map()
        };
        let s = from(list_of(&[5i64, 6, 7]), &set, 3, |_| ());
        let words = |item| agl_rt_table_hash(s, 3, 8, int_hash, item);
        assert_eq!(words(true), words(false));
        for h in [a, b, c, s] {
            count::release(h, None);
        }
    }

    #[test]
    fn sets_combine_in_the_receivers_order() {
        let _g = count::serial();
        let d = Desc {
            esize: 8,
            voff: 8,
            ..int_map()
        };
        // SAFETY: an item is an `i64`.
        let items =
            |h| -> Vec<i64> { entries(h, 8).map(|e| unsafe { *e.cast::<i64>() }).collect() };
        let a = from(list_of(&[1i64, 2, 3, 4, 5]), &d, 1, |_| ());
        let b = from(list_of(&[4i64, 5, 6]), &d, 2, |_| ());
        let none = from(list_of::<i64>(&[]), &d, 2, |_| ());
        let same = union(a, none, &d, 2);
        assert_eq!(same, a, "nothing added is `a` itself");
        let all = union(a, b, &d, 2);
        assert_eq!((head(all).seed, head(a).seed), (2, 1));
        let sorted = |h| {
            let mut xs = items(h);
            xs.sort_unstable();
            xs
        };
        assert_eq!(sorted(all), [1, 2, 3, 4, 5, 6]);
        let both = filter(a, b, &d, 2, true);
        let rest = filter(a, b, &d, 2, false);
        assert_eq!((sorted(both), sorted(rest)), (vec![4, 5], vec![1, 2, 3]));
        assert_eq!(count::owners(a), 2);
        for h in [a, b, none, same, all, both, rest] {
            count::release(h, None);
        }
    }

    #[test]
    fn a_decoded_table_names_the_first_repeat() {
        let _g = count::serial();
        let d = int_map();
        let mut h = core::ptr::null_mut();
        let es = [[3i64, 1], [1, 2], [2, 3], [1, 4], [3, 5]];
        assert_eq!(agl_rt_jd_table(list_of(&es), &d, &mut h), 3);
        assert!(h.is_null());
        assert_eq!(agl_rt_jd_table(list_of(&es[..3]), &d, &mut h), -1);
        check(h, &d, &[(3, 1), (1, 2), (2, 3)]);
        count::release(h, None);
    }

    #[test]
    fn a_walk_gives_each_entry_once() {
        let _g = count::serial();
        let d = int_map();
        let es: Vec<[i64; 2]> = (0..30).map(|k| [k, k]).collect();
        let h = from(list_of(&es), &d, 4, |_| ());
        let (mut at, mut got) = (0, Vec::new());
        loop {
            let e = agl_rt_table_next(h, 16, &mut at);
            if e.is_null() {
                break;
            }
            // SAFETY: as `same_pair`.
            got.push(unsafe { *e.cast::<[i64; 2]>() });
        }
        assert_eq!(
            got.iter().map(|[k, v]| (*k, *v)).collect::<Vec<_>>(),
            pairs(h)
        );
        got.sort_unstable();
        assert_eq!(got, es);
        let mut at = 0;
        assert!(agl_rt_table_next(new(0, 1, 16, false), 16, &mut at).is_null());
    }

    #[test]
    fn an_entry_of_a_byte_keeps_the_hashes_aligned() {
        let _g = count::serial();
        extern "C" fn byte(k: *const u8, _: u64) -> u64 {
            // SAFETY: a key is a byte.
            u64::from(unsafe { *k })
        }
        extern "C" fn same(a: *const u8, b: *const u8) -> bool {
            byte(a, 0) == byte(b, 0)
        }
        let d = Desc {
            esize: 1,
            voff: 1,
            hash: byte,
            same,
            ..int_map()
        };
        let xs: Vec<u8> = (0..200).collect();
        let h = from(list_of(&xs), &d, 1, |_| ());
        let mut got: Vec<u64> = entries(h, 1).map(|e| byte(e, 0)).collect();
        got.sort_unstable();
        assert_eq!(got, (0..200).collect::<Vec<_>>());
        count::release(h, None);
    }

    /// The retain of a `(Int, Box)` entry.
    extern "C" fn retain_box(e: *mut u8) {
        // SAFETY: the box is the entry's second word.
        count::retain(unsafe { e.cast::<*mut u8>().add(1).read() });
    }

    /// The release of a `Map<Int, Box>` value: the box pointer.
    extern "C" fn release_box(v: *mut u8) {
        // SAFETY: the value is a counted object's pointer.
        count::release(unsafe { v.cast::<*mut u8>().read() }, None);
    }

    extern "C" fn drop_boxes(h: *mut u8) {
        entries(h, 16).for_each(|e| release_box(value(&box_map(), e)));
    }

    fn box_map() -> Desc {
        Desc {
            retain: Some(retain_box),
            release_val: Some(release_box),
            ..int_map()
        }
    }

    /// A counted box with one owner.
    fn boxed() -> *mut u8 {
        let p = count::new_obj(8);
        // SAFETY: `p` holds a count.
        unsafe { p.cast::<i64>().write(1) };
        p
    }

    #[test]
    fn a_table_owns_what_it_holds_and_lets_go_of_the_rest() {
        let _g = count::serial();
        let d = box_map();
        let live = count::stats()[0];
        let mut r = Rnd(3);
        let mut slots = vec![new(0, 1, 16, false)];
        let mut models: Vec<BTreeMap<i64, *mut u8>> = vec![BTreeMap::new()];
        for step in 0..4_000 {
            let i = r.below(slots.len() as u64) as usize;
            let k = r.below(30) as i64;
            match r.below(12) {
                0 if slots.len() < 5 => {
                    count::retain(slots[i]);
                    slots.push(slots[i]);
                    models.push(models[i].clone());
                }
                1 if slots.len() > 1 => {
                    count::release(slots.swap_remove(i), Some(drop_boxes));
                    models.swap_remove(i);
                }
                8 => {
                    let got = popped(&mut slots[i], &d, step / 1_000);
                    assert_eq!(got.is_some(), !models[i].is_empty());
                    if let Some((k, b)) = got {
                        assert_eq!(models[i].remove(&k), Some(b as *mut u8));
                        count::release(b as *mut u8, None);
                    }
                }
                0..=7 => {
                    let b = boxed();
                    insert(&mut slots[i], &d, step / 1_000, k, b as i64);
                    models[i].insert(k, b);
                }
                _ => {
                    let got = remove(&mut slots[i], &d, step / 1_000, k);
                    assert_eq!(got.is_some(), models[i].remove(&k).is_some());
                    if let Some(b) = got {
                        count::release(b as *mut u8, None);
                    }
                }
            }
        }
        // Each box has an owner for each table that holds it.
        let mut tables: Vec<*mut u8> = slots.clone();
        tables.sort_unstable();
        tables.dedup();
        let mut owners: BTreeMap<i64, i64> = BTreeMap::new();
        for h in &tables {
            assert_eq!(
                count::owners(*h),
                slots.iter().filter(|s| *s == h).count() as i64
            );
            for (_, b) in pairs(*h) {
                *owners.entry(b).or_insert(0) += 1;
            }
        }
        for (b, n) in owners {
            assert_eq!(count::owners(b as *mut u8), n);
        }
        let (a, b) = (slots[0], union(slots[0], slots[slots.len() - 1], &d, 9));
        let c = filter(a, b, &d, 9, false);
        slots.extend([b, c]);
        slots
            .iter()
            .for_each(|h| count::release(*h, Some(drop_boxes)));
        assert_eq!(count::stats()[0], live, "an object is not freed");
    }

    #[test]
    fn two_threads_that_each_copy_a_shared_table_leave_nothing_of_it() {
        let g = count::serial();
        let live = count::stats()[0];
        // What each does to the table of 0 to 4 they share.
        let changes: [fn(&mut *mut u8, &Desc); 3] = [
            |t, d| assert!(put(t, d, 7, [9, boxed() as i64].as_mut_ptr().cast())),
            |t, d| assert!(!put(t, d, 7, [3, boxed() as i64].as_mut_ptr().cast())),
            |t, d| {
                let (key, mut out) = (3i64, [0i64; 2]);
                let (key, out) = ((&raw const key).cast(), (&raw mut out).cast::<u8>());
                assert!(take(t, d, 7, key, out));
                release_box(out.wrapping_add(8));
            },
        ];
        for (change, want) in changes.into_iter().zip([6, 5, 4]) {
            let mut h = new(0, 7, 16, false);
            for k in 0..5 {
                put(
                    &mut h,
                    &box_map(),
                    7,
                    [k, boxed() as i64].as_mut_ptr().cast(),
                );
            }
            count::cross(true, || count::release(h, Some(drop_boxes)));
            count::retain(h);
            let shared = AtomicPtr::new(h);
            in_turns(|_| {
                let _held = g.lent();
                let mut t = shared.load(Ordering::Relaxed);
                change(&mut t, &box_map());
                assert_ne!(t, shared.load(Ordering::Relaxed));
                assert_eq!(entries(t, 16).count(), want);
                count::release(t, Some(drop_boxes));
            });
            assert_eq!(count::stats()[0], live, "a change to {want} entries");
        }
    }

    #[test]
    fn a_change_of_a_marked_table_marks_the_table_and_entries_it_makes() {
        let _g = count::serial();
        let d = box_map();
        let mut slot = new(0, 1, 16, true);
        let mut plain = new(0, 1, 16, false);
        let mut boxes = Vec::new();
        // The fourth moves it to twice the size.
        for k in 0..4 {
            let b = boxed();
            boxes.push(b);
            insert(&mut slot, &d, 1, k, b as i64);
            insert(&mut plain, &d, 1, k, boxed() as i64);
            assert!(count::marked(slot) && !count::marked(plain));
        }
        assert!(
            boxes
                .iter()
                .all(|b| count::marked(*b) && count::owners(*b) == 1)
        );
        // A copy of it is marked, and so is the value that replaces another.
        let kept = slot;
        count::retain(kept);
        let b = boxed();
        insert(&mut slot, &d, 1, 2, b as i64);
        assert!(slot != kept && count::marked(slot) && count::marked(b));
        assert_eq!((count::owners(slot), count::owners(kept)), (1, 1));
        // A pop's copy is marked too, one owner's smaller table as well.
        count::retain(slot);
        let first = slot;
        assert!(popped(&mut slot, &d, 1).is_some());
        assert!(slot != first && count::marked(slot));
        for k in 0..20 {
            insert(&mut slot, &d, 1, k, boxed() as i64);
        }
        for k in 2..20 {
            remove(&mut slot, &d, 1, k);
        }
        let large = slot;
        assert!(popped(&mut slot, &d, 1).is_some());
        assert!(slot != large && count::marked(slot));
    }

    #[test]
    fn a_copy_in_walk_order_does_not_pile_up() {
        let _g = count::serial();
        let d = int_map();
        let es: Vec<[i64; 2]> = (0..20_000).map(|k| [k, 0]).collect();
        let h = from(list_of(&es), &d, 6, |_| ());
        let mut c = new(0, 6, 16, false);
        let mut moved = 0;
        for (k, v) in pairs(h) {
            let t = Slots::of(c, 16);
            let x = hashed(c, &d, (&raw const k).cast());
            if t.count() > 0 {
                let (Ok(p) | Err(p)) = t.find(&d, x, (&raw const k).cast());
                let gap = hash::gap(t.log2, p, |i| t.at(i));
                moved += gap.wrapping_sub(p) & (t.count() - 1);
            }
            insert(&mut c, &d, 6, k, v);
        }
        assert!(moved < 20_000 * 20, "moved {moved} entries");
        assert_eq!(layout(c), layout(h));
    }

    /// `extern "C"` for a nested table: a `Set<Int>` in an entry's value.
    extern "C" fn set_piece(w: *mut crate::json::Writer, p: *const u8) {
        // SAFETY: the value is a table's pointer.
        let h = unsafe { p.cast::<*mut u8>().read() };
        crate::json::agl_rt_jw_table(w, h, 8, None, crate::json::tests::int_of, 8, 0);
    }

    #[test]
    fn tables_encode_in_the_order_of_the_keys_text() {
        let _g = count::serial();
        use crate::json::agl_rt_jw_table;
        use crate::json::tests::{encoded, int_of};
        let d = int_map();
        let set = Desc { esize: 8, ..d };
        let es = [[9i64, 90], [10, 1], [100, 2], [2, 20]];
        let h = from(list_of(&es), &d, 1, |_| ());
        let one = from(list_of(&[7i64]), &set, 1, |_| ());
        let empty = new(0, 1, 16, false);
        let none = core::ptr::null_mut();
        for (t, esize, mode, want) in [
            (h, 16, 0, "[10,100,2,9]"),
            (h, 16, 2, "[[10,1],[100,2],[2,20],[9,90]]"),
            (one, 8, 0, "[7]"),
            (empty, 16, 0, "[]"),
            (empty, 16, 1, "{}"),
            (empty, 16, 2, "[]"),
            (none, 16, 0, "[]"),
            (none, 16, 1, "{}"),
        ] {
            let got = encoded(|w| agl_rt_jw_table(w, t, esize, Some(int_of), int_of, 8, mode));
            assert_eq!(got, want, "mode {mode}");
        }
        // A table in another's values keeps the outer one's marks.
        let inner = |xs: &[i64]| from(list_of(xs), &set, 1, |_| ()) as i64;
        let es = [[5i64, inner(&[3, 20])], [40, inner(&[])], [3, inner(&[1])]];
        let outer = from(list_of(&es), &d, 1, |_| ());
        assert_eq!(
            encoded(|w| agl_rt_jw_table(w, outer, 16, Some(int_of), set_piece, 8, 2)),
            "[[3,[1]],[40,[]],[5,[20,3]]]"
        );
        // The quoted, escaped key is what sorts: `\"` before `a`, `!` first.
        extern "C" fn text_hash(k: *const u8, s: u64) -> u64 {
            hash::text(crate::sys::bytes(k.cast()), s)
        }
        extern "C" fn same_text(a: *const u8, b: *const u8) -> bool {
            crate::sys::bytes(a.cast()) == crate::sys::bytes(b.cast())
        }
        // An entry: a `Str`'s pointer, offset and length, then the value.
        let s = |t: &'static str, v: i64| [t.as_ptr() as i64, 0, t.len() as i64, v];
        let es = [s("b", 3), s("\"", 2), s("a", 1), s("", 0), s("!", 4)];
        let texts = Desc {
            esize: 32,
            voff: 24,
            hash: text_hash,
            same: same_text,
            ..d
        };
        let h = from(list_of(&es), &texts, 1, |_| ());
        assert_eq!(
            encoded(|w| agl_rt_jw_table(w, h, 32, None, int_of, 24, 1)),
            "{\"!\":4,\"\":0,\"\\\"\":2,\"a\":1,\"b\":3}"
        );
    }

    #[test]
    fn texts_sort_by_key_then_by_all() {
        let _g = count::serial();
        let mut out: Grow<u8> = Grow::new();
        let mut spans: Grow<Span> = Grow::new();
        out.extend(b"[");
        for (k, v) in [("9", ":1"), ("10", ":2"), ("1", ":9"), ("1", ":3")] {
            let from = out.len();
            out.extend(k.as_bytes());
            let key = out.len();
            out.extend(v.as_bytes());
            spans.push((from, key, out.len()));
        }
        sort_texts(&mut out, &mut spans);
        assert_eq!(out.as_slice(), b"[1:3,1:9,10:2,9:1");
        let s = |t: &'static str| crate::Str {
            ptr: t.as_ptr(),
            off: 0,
            len: t.len() as i64,
        };
        let l = list::new(3, 48);
        for (i, [a, b]) in [["b", "b1"], ["a!", "x"], ["a", "y"]].iter().enumerate() {
            // SAFETY: the list has room for three pairs.
            unsafe {
                list::at(l, 48, i)
                    .cast::<[crate::Str; 2]>()
                    .write([s(a), s(b)])
            };
        }
        list::set_len(l, 3);
        agl_rt_text_sort(l);
        let got: Vec<&[u8]> = (0..3)
            // SAFETY: as above.
            .map(|i| {
                crate::sys::bytes(unsafe { &(*list::at(l, 48, i).cast::<[crate::Str; 2]>())[1] })
            })
            .collect();
        assert_eq!(got, [b"y".as_slice(), b"x", b"b1"]);
    }
}
