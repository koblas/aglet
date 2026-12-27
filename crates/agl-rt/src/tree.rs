//! The tree of the types of `std.collections` that order (DOC-SPEC 13,
//! "Linked structures"; BK-14): an AVL tree, path-copied. A `SortedMap`,
//! `SortedSet` or `Heap` holds a pointer to a header `{ i64 count, ptr
//! root, i64 len }`; a node is `{ i64 count, ptr left, ptr right, i64
//! height, i64 size, entry }`, `size` the entries of its subtree. An entry
//! is a `(key, value)` or an item, `esize` bytes with the key first; the
//! value starts at `voff` (`esize` for an item).
//!
//! The calls are type-erased behind a descriptor the emitted code builds.
//! Every node a change writes, rotation partners included, is written in
//! place when its count is one and copied first otherwise; a copy adds an
//! owner to both children and to its entry, and replaces the caller's
//! reference to the original (design 714). A removed node is freed.
//! Only this file knows the tree's shape, but for the node drop the
//! compiler emits (`agl-llvm`'s `helper.rs`), which reads the children
//! and the entry at their offsets.
//!
//! A search goes down from the root, each step `cmp(stored, key)`, and
//! finds a rank, which `insert` and `remove` then reach by subtree sizes.
//! It meets other stored entries than `agl-interp`'s flat binary search,
//! so only a `cmp` that breaks the `Ord` laws, or traps for some keys, can
//! answer differently in the two modes (BK-116).
//!
//! A `collections.Heap` (design 939) is a tree too, of items that may be
//! equal: it goes by rank alone, so only its search, [`upper`], differs.
//! `collections.SortedMap` and `SortedSet` (design 961) are trees made by
//! [`agl_rt_sorted_from`], changed and read as the rest.

use crate::count;
use crate::grow::Grow;
use crate::hash::mix;
use crate::list;
use crate::list::{Cmp, Retain};
use crate::table::Hash;
use core::sync::atomic::{AtomicI64, Ordering};

/// What the tree calls need to know of an entry type.
#[repr(C)]
pub struct Desc {
    /// An entry's size.
    esize: i64,
    /// Where the value starts in an entry; `esize` for a `Set`.
    voff: i64,
    /// The key order.
    cmp: Cmp,
    /// The context `cmp` is passed.
    ctx: *mut u8,
    /// Adds an owner to the counted buffers an entry holds.
    retain: Retain,
    /// Releases the key at a pointer: an insert's key whose equal is
    /// already stored (design 714).
    release_key: Retain,
    /// Releases the value at a pointer: the value an insert overwrites.
    release_val: Retain,
}

#[repr(C)]
struct Head {
    count: i64,
    root: *mut u8,
    len: i64,
}

#[repr(C)]
struct Node {
    count: i64,
    left: *mut u8,
    right: *mut u8,
    height: i64,
    size: i64,
}

/// A node's size before its entry: 40, which the emitted node drop
/// assumes.
const NODE: usize = core::mem::size_of::<Node>();

/// The deepest an AVL tree of `i64::MAX` entries gets.
const MAX_HEIGHT: usize = 96;

fn node<'a>(n: *mut u8) -> &'a mut Node {
    // SAFETY: callers pass a live, non-null node.
    unsafe { &mut *n.cast::<Node>() }
}

fn head<'a>(h: *mut u8) -> &'a mut Head {
    // SAFETY: the emitted code passes a live tree header.
    unsafe { &mut *h.cast::<Head>() }
}

fn entry(n: *mut u8) -> *mut u8 {
    // SAFETY: a node holds its entry right after the node fields.
    unsafe { n.add(NODE) }
}

fn esize(d: &Desc) -> usize {
    d.esize.max(0) as usize
}

fn height(n: *mut u8) -> i64 {
    if n.is_null() { 0 } else { node(n).height }
}

/// The entries of subtree `n`.
fn size(n: *mut u8) -> i64 {
    if n.is_null() { 0 } else { node(n).size }
}

fn inc(n: *mut u8) {
    count::retain(n);
}

/// The count word of live node or header `p`, which another worker may be
/// changing.
fn word<'a>(p: *mut u8) -> &'a AtomicI64 {
    // SAFETY: callers pass a live object, its count an aligned `i64` first.
    unsafe { AtomicI64::from_ptr(p.cast::<i64>()) }
}

/// The count of node `n`, which a change makes, one owner. `marked` throughout a
/// change: the tree it writes is marked (GT-7), so a node the change makes
/// or copies is linked into marked storage and is marked too, and the
/// program's.
fn one(n: *mut u8, marked: bool) -> i64 {
    if !marked {
        return 1;
    }
    count::ledger::to_program(n);
    1 | count::SHARED
}

fn order(d: &Desc, a: *const u8, b: *const u8) -> i32 {
    // Once a package `cmp` trapped, it is not called again: the call
    // finishes with every key equal, its counts kept, and the compiled
    // caller raises (design 712).
    if crate::unwind::pending() {
        return 0;
    }
    (d.cmp)(d.ctx, a, b)
}

/// The node of rank `i` in subtree `n`, or null past its end.
fn select(mut n: *mut u8, mut i: i64) -> *mut u8 {
    while !n.is_null() {
        let l = size(node(n).left);
        if i < l {
            n = node(n).left;
        } else if i == l {
            return n;
        } else {
            i -= l + 1;
            n = node(n).right;
        }
    }
    n
}

/// Where a search ended: at a stored entry, or where the key goes.
enum Found {
    /// The node of an equal key, and its rank, below `len`.
    At(*mut u8, i64),
    /// The rank a new entry takes, at most `len`.
    Gap(i64),
}

/// The search of tree `h` for `key`: down from the root, each step
/// `cmp(stored, key)`.
fn search(h: *mut u8, d: &Desc, key: *const u8) -> Found {
    let (mut n, mut before) = (head(h).root, 0);
    while !n.is_null() {
        let rank = before + size(node(n).left);
        match order(d, entry(n), key).signum() {
            -1 => {
                before = rank + 1;
                n = node(n).right;
            }
            1 => n = node(n).left,
            _ => return Found::At(n, rank),
        }
    }
    Found::Gap(before)
}

/// The rank after every entry that goes before `key` or that `cmp` calls
/// equal to it, where a `Heap` puts a later equal: [`search`], but an equal
/// entry goes the way of a lesser one.
fn upper(h: *mut u8, d: &Desc, key: *const u8) -> i64 {
    let (mut n, mut before) = (head(h).root, 0);
    while !n.is_null() {
        if order(d, entry(n), key) > 0 {
            n = node(n).left;
        } else {
            before += size(node(n).left) + 1;
            n = node(n).right;
        }
    }
    before
}

/// An in-order walk over a tree's entries.
struct Walk {
    stack: [*mut u8; MAX_HEIGHT],
    n: usize,
}

impl Walk {
    fn new(root: *mut u8) -> Walk {
        let mut w = Walk {
            stack: [core::ptr::null_mut(); MAX_HEIGHT],
            n: 0,
        };
        w.down(root);
        w
    }

    fn down(&mut self, mut at: *mut u8) {
        while !at.is_null() {
            if let Some(s) = self.stack.get_mut(self.n) {
                *s = at;
                self.n += 1;
            }
            at = node(at).left;
        }
    }
}

impl Iterator for Walk {
    type Item = *mut u8;

    fn next(&mut self) -> Option<*mut u8> {
        self.n = self.n.checked_sub(1)?;
        let at = *self.stack.get(self.n)?;
        self.down(node(at).right);
        Some(entry(at))
    }
}

/// Node `n` as one this owner may write: itself when it has one owner,
/// else a copy with one, its children and entry given an owner more. It is
/// marked just when the tree is, so a change links only like nodes (GT-7).
#[inline(always)]
fn writable(n: *mut u8, d: &Desc, marked: bool) -> *mut u8 {
    // One owner and no mark, by one load: every node of a tree not shared.
    if !marked && word(n).load(Ordering::Relaxed) == 1 {
        crate::races::read(n);
        return n;
    }
    made_writable(n, d, marked)
}

/// [`writable`] of a node that is marked, shared or in a marked tree.
#[inline(never)]
fn made_writable(n: *mut u8, d: &Desc, marked: bool) -> *mut u8 {
    if count::owners(n) <= 1 {
        // An unmarked tree can hold marked nodes, once shared with a tree
        // that is gone: no other task reaches this one now.
        if !marked && count::marked(n) {
            node(n).count = 1;
        }
        return n;
    }
    let size = NODE + esize(d);
    let c = count::new_obj(size);
    // All but the count, which another owner may be changing (GT-7).
    let from = if crate::races::seeded(b"copied-count") {
        0
    } else {
        core::mem::size_of::<i64>()
    };
    // SAFETY: both hold `size` bytes, the count first.
    unsafe { core::ptr::copy_nonoverlapping(n.add(from), c.add(from), size - from) };
    let nc = node(c);
    nc.count = one(c, marked);
    inc(nc.left);
    inc(nc.right);
    if let Some(r) = d.retain {
        r(entry(c));
    }
    count::copied();
    // The copy replaces the reference the caller held.
    if let_go(n) {
        count::release_shared(node(n).left);
        count::release_shared(node(n).right);
        visit(d, entry(n));
        count::free_obj(n);
    }
    c
}

/// Drops an owner of `p`, a node or a header just copied, and says whether it
/// was the last: tasks that share `p` can each have found it shared. What `p`
/// holds is then the caller's to release, which the copy owns too, so none of
/// that goes. Then `p` is the caller's to free.
fn let_go(p: *mut u8) -> bool {
    #[cfg(test)]
    tests::step();
    if !count::marked(p) {
        // This task's alone, or static: its other owners stay.
        count::release_shared(p);
        return false;
    }
    // As `count::release` does, which has no way to say it was the last.
    let give_up = || word(p).fetch_sub(1, Ordering::Release);
    let last = crate::races::atomic(give_up) & !count::SHARED == 1;
    if last {
        crate::races::atomic(|| word(p).load(Ordering::Acquire));
    }
    last
}

fn fresh(d: &Desc, e: *const u8, marked: bool) -> *mut u8 {
    let n = count::new_obj(NODE + esize(d));
    // SAFETY: `n` holds an entry after the node fields.
    unsafe { core::ptr::copy_nonoverlapping(e, entry(n), esize(d)) };
    let nn = node(n);
    nn.count = one(n, marked);
    nn.left = core::ptr::null_mut();
    nn.right = core::ptr::null_mut();
    nn.height = 1;
    nn.size = 1;
    n
}

fn fix(n: *mut u8) {
    let nn = node(n);
    nn.height = 1 + height(nn.left).max(height(nn.right));
    nn.size = 1 + size(nn.left) + size(nn.right);
}

/// `n`, writable, turned right: its left child, made writable, on top.
fn rotate_right(n: *mut u8, d: &Desc, marked: bool) -> *mut u8 {
    let l = writable(node(n).left, d, marked);
    node(n).left = node(l).right;
    node(l).right = n;
    fix(n);
    fix(l);
    l
}

fn rotate_left(n: *mut u8, d: &Desc, marked: bool) -> *mut u8 {
    let r = writable(node(n).right, d, marked);
    node(n).right = node(r).left;
    node(r).left = n;
    fix(n);
    fix(r);
    r
}

/// Writable `n` with its children's heights at most two apart.
fn balance(n: *mut u8, d: &Desc, marked: bool) -> *mut u8 {
    fix(n);
    let (l, r) = (node(n).left, node(n).right);
    let bf = height(l) - height(r);
    if bf > 1 {
        if height(node(l).left) < height(node(l).right) {
            let l = writable(l, d, marked);
            node(n).left = rotate_left(l, d, marked);
        }
        return rotate_right(n, d, marked);
    }
    if bf < -1 {
        if height(node(r).right) < height(node(r).left) {
            let r = writable(r, d, marked);
            node(n).right = rotate_right(r, d, marked);
        }
        return rotate_left(n, d, marked);
    }
    n
}

/// Subtree `n` with entry `e` a new node at rank `i`.
fn insert_at(n: *mut u8, d: &Desc, i: i64, e: *const u8, marked: bool) -> *mut u8 {
    if n.is_null() {
        return fresh(d, e, marked);
    }
    let n = writable(n, d, marked);
    let l = size(node(n).left);
    if i <= l {
        node(n).left = insert_at(node(n).left, d, i, e, marked);
    } else {
        node(n).right = insert_at(node(n).right, d, i - l - 1, e, marked);
    }
    balance(n, d, marked)
}

/// Subtree `n` with the value of its entry of rank `i` replaced by `e`'s.
fn replace_at(n: *mut u8, d: &Desc, i: i64, e: *const u8, marked: bool) -> *mut u8 {
    if n.is_null() {
        return n;
    }
    let n = writable(n, d, marked);
    let l = size(node(n).left);
    if i < l {
        node(n).left = replace_at(node(n).left, d, i, e, marked);
    } else if i > l {
        node(n).right = replace_at(node(n).right, d, i - l - 1, e, marked);
    } else {
        let off = d.voff.clamp(0, d.esize.max(0)) as usize;
        // The stored key stays, so the new one goes; the new value
        // replaces the stored one, which goes.
        if let Some(r) = d.release_key {
            r(e.cast_mut());
        }
        if let Some(r) = d.release_val {
            // SAFETY: the value sits at `off` in the entry.
            r(unsafe { entry(n).add(off) });
        }
        // SAFETY: both entries hold `esize` bytes.
        unsafe {
            core::ptr::copy_nonoverlapping(e.add(off), entry(n).add(off), esize(d) - off);
        }
    }
    n
}

/// Subtree `n` without its least entry, which is moved to `dst`.
fn remove_min(n: *mut u8, d: &Desc, dst: *mut u8, marked: bool) -> *mut u8 {
    let n = writable(n, d, marked);
    if node(n).left.is_null() {
        // SAFETY: both entries hold `esize` bytes.
        unsafe { core::ptr::copy_nonoverlapping(entry(n), dst, esize(d)) };
        let right = node(n).right;
        // Writable, so this owner's alone; its entry and child moved out.
        count::free_obj(n);
        return right;
    }
    node(n).left = remove_min(node(n).left, d, dst, marked);
    balance(n, d, marked)
}

/// Subtree `n` without its entry of rank `i`, which is copied to `out`.
fn remove_at(n: *mut u8, d: &Desc, i: i64, out: *mut u8, marked: bool) -> *mut u8 {
    if n.is_null() {
        return n;
    }
    let n = writable(n, d, marked);
    let l = size(node(n).left);
    if i < l {
        node(n).left = remove_at(node(n).left, d, i, out, marked);
    } else if i > l {
        node(n).right = remove_at(node(n).right, d, i - l - 1, out, marked);
    } else {
        // SAFETY: both entries hold `esize` bytes.
        unsafe { core::ptr::copy_nonoverlapping(entry(n), out, esize(d)) };
        let (l, r) = (node(n).left, node(n).right);
        if l.is_null() || r.is_null() {
            // Writable, so this owner's alone; its entry and child moved out.
            count::free_obj(n);
            return if l.is_null() { r } else { l };
        }
        node(n).right = remove_min(r, d, entry(n), marked);
    }
    balance(n, d, marked)
}

/// The stored entry whose key equals the key at `key`, or null.
fn find(h: *mut u8, d: &Desc, key: *const u8) -> *mut u8 {
    match search(h, d, key) {
        Found::At(n, _) => entry(n),
        Found::Gap(_) => core::ptr::null_mut(),
    }
}

fn new_tree(root: *mut u8, len: i64) -> *mut u8 {
    let h = count::new_obj(core::mem::size_of::<Head>());
    let hh = head(h);
    hh.count = 1;
    hh.root = root;
    hh.len = len;
    h
}

/// Makes the tree in `slot` one this owner may write: a shared header
/// is copied, its root given an owner more.
fn unique(slot: *mut *mut u8) -> *mut u8 {
    // SAFETY: `slot` is the owner's live slot.
    let h = unsafe { *slot };
    if count::owners(h) <= 1 {
        return h;
    }
    let root = head(h).root;
    inc(root);
    let c = new_tree(root, head(h).len);
    // SAFETY: as above.
    unsafe { *slot = c };
    count::copied();
    if let_go(h) {
        count::release_shared(root);
        count::free_obj(h);
    }
    c
}

/// Releases the key and the value of entry `e`, or marks them within
/// [`count::cross`].
fn visit(d: &Desc, e: *const u8) {
    let off = d.voff.clamp(0, d.esize.max(0)) as usize;
    if let Some(r) = d.release_key {
        r(e.cast_mut());
    }
    if let Some(r) = d.release_val {
        // SAFETY: the value sits at `off` in the entry.
        r(unsafe { e.cast_mut().add(off) });
    }
}

/// Entry `e`, owned, put in the tree in `slot`. The search comes first:
/// when its `cmp` trapped, the tree is left as it was and `e` is released
/// (decision TK-28).
fn put(slot: *mut *mut u8, d: &Desc, e: *const u8) {
    // SAFETY: `slot` is the owner's live slot.
    let found = search(unsafe { *slot }, d, e);
    if crate::unwind::pending() {
        visit(d, e);
        return;
    }
    store(slot, d, e, found);
}

/// Entry `e`, owned, put in the tree in `slot` where a search `found`: the
/// value of the entry of that rank, or a new entry at it.
fn store(slot: *mut *mut u8, d: &Desc, e: *const u8, found: Found) {
    let h = unique(slot);
    let marked = count::marked(h);
    if marked && !crate::races::seeded(b"unmarked-into") {
        // Stored into marked storage, the entry is marked (GT-7).
        count::cross(true, || visit(d, e));
    }
    let root = head(h).root;
    let (root, added) = match found {
        Found::At(_, i) => (replace_at(root, d, i, e, marked), false),
        Found::Gap(i) => (insert_at(root, d, i, e, marked), true),
    };
    let hh = head(h);
    hh.root = root;
    if added {
        hh.len += 1;
    }
}

/// An empty tree.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_new() -> *mut u8 {
    new_tree(core::ptr::null_mut(), 0)
}

/// The entries of tree `h`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_len(h: *mut u8) -> i64 {
    head(h).len
}

/// The entry of rank `i` in tree `h`, or null past its end: a walk
/// of `between` reads one a pass.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_nth(h: *mut u8, i: i64) -> *mut u8 {
    let n = select(head(h).root, i);
    if n.is_null() { n } else { entry(n) }
}

/// The stored entry whose key equals the key at `key`, or null.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_get(h: *mut u8, d: *const Desc, key: *const u8) -> *mut u8 {
    // SAFETY: the emitted code passes a live descriptor.
    find(h, unsafe { &*d }, key)
}

/// The rank of the stored entry whose key equals the key at `key`, or -1;
/// -1 too when `cmp` trapped.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_rank(h: *mut u8, d: *const Desc, key: *const u8) -> i64 {
    // SAFETY: the emitted code passes a live descriptor.
    match search(h, unsafe { &*d }, key) {
        // The search answers a trap with an equal key.
        Found::At(_, i) if !crate::unwind::pending() => i,
        _ => -1,
    }
}

/// `SortedMap.update` on the tree in `slot`, which has an entry of rank
/// `i`: its node, to change the value in place. The tree and the nodes on
/// the way are made the owner's alone first.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_at(slot: *mut *mut u8, d: *const Desc, i: i64) -> *mut u8 {
    // SAFETY: the emitted code passes a live descriptor.
    let d = unsafe { &*d };
    let h = unique(slot);
    let (mut link, mut marked, mut i) = (&mut head(h).root, count::marked(h), i);
    while !link.is_null() {
        let n = writable(*link, d, marked);
        *link = n;
        // A marked node may be this owner's alone in a tree that is not
        // marked: what it links to is marked all the same (GT-7).
        marked = count::marked(n);
        let l = size(node(n).left);
        if i == l {
            return n;
        }
        if i < l {
            link = &mut node(n).left;
        } else {
            i -= l + 1;
            link = &mut node(n).right;
        }
    }
    core::ptr::null_mut()
}

/// `Map.insert` and `Set.insert` on the tree in `slot`: entry `e`, owned,
/// added, or the value of the entry with its key replaced; no change when
/// `cmp` trapped.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_insert(slot: *mut *mut u8, d: *const Desc, e: *const u8) {
    // SAFETY: the emitted code passes a live descriptor.
    put(slot, unsafe { &*d }, e);
}

/// `Map.remove` and `Set.remove` on the tree in `slot`: false and no
/// change when no key equals the key at `key`, or `cmp` trapped; else the
/// entry is moved to `out`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_remove(
    slot: *mut *mut u8,
    d: *const Desc,
    key: *const u8,
    out: *mut u8,
) -> bool {
    // SAFETY: the emitted code passes a live descriptor and slot.
    let (d, h) = (unsafe { &*d }, unsafe { *slot });
    let Found::At(_, i) = search(h, d, key) else {
        return false;
    };
    // The search answers a trap with an equal key.
    if crate::unwind::pending() {
        return false;
    }
    take(slot, d, i, out);
    true
}

/// Moves the entry of rank `i` of the tree in `slot`, which has it, to
/// `out`.
fn take(slot: *mut *mut u8, d: &Desc, i: i64, out: *mut u8) {
    let h = unique(slot);
    let root = remove_at(head(h).root, d, i, out, count::marked(h));
    let hh = head(h);
    hh.root = root;
    hh.len -= 1;
}

/// A balanced subtree of the fresh nodes `ns`, already in key order; no
/// comparisons. Recursion is as deep as the tree.
fn from_sorted(ns: &[*mut u8]) -> *mut u8 {
    let Some((left, rest)) = ns.split_at_checked(ns.len() / 2) else {
        return core::ptr::null_mut();
    };
    let Some((&n, right)) = rest.split_first() else {
        return core::ptr::null_mut();
    };
    let l = from_sorted(left);
    let r = from_sorted(right);
    let nn = node(n);
    nn.left = l;
    nn.right = r;
    fix(n);
    n
}

/// The indexes of the entries of list `l` in key order, equal keys in the
/// order of the list: the bottom-up merge `agl_rt_list_sort` runs, so a
/// `cmp` sees the pairs it sees there. The caller frees it.
fn sorted(l: *mut u8, d: &Desc) -> Grow<usize> {
    let es = esize(d);
    let n = list::len(l);
    let at = |i: usize| list::at(l, es, i);
    let mut src: Grow<usize> = Grow::new();
    let mut dst: Grow<usize> = Grow::new();
    for i in 0..n {
        src.push(i);
        dst.push(i);
    }
    let mut width = 1usize;
    while width < n {
        let (s, t) = (src.as_slice(), dst.as_mut_slice());
        let get = |k: usize| s.get(k).copied().unwrap_or(0);
        let mut out_at = 0;
        list::merge_pass(
            n,
            width,
            |b, a| order(d, at(get(b)), at(get(a))) < 0,
            |k| {
                if let Some(slot) = t.get_mut(out_at) {
                    *slot = get(k);
                }
                out_at += 1;
            },
        );
        core::mem::swap(&mut src, &mut dst);
        width = width.saturating_mul(2);
    }
    dst.free();
    src
}

/// A new tree of the entries of list `l` at `ranks`, already in key order,
/// each retained.
fn tree_of(l: *mut u8, d: &Desc, ranks: &[usize]) -> *mut u8 {
    joined(l, d, ranks, ranks)
}

/// [`tree_of`] for entries that each have the key of the entry of `l` at
/// one of `keys` and the value of the one at the same place in `values`.
fn joined(l: *mut u8, d: &Desc, keys: &[usize], values: &[usize]) -> *mut u8 {
    let size = esize(d);
    let voff = d.voff.clamp(0, d.esize.max(0)) as usize;
    let mut ns: Grow<*mut u8> = Grow::new();
    for (&k, &v) in keys.iter().zip(values) {
        let n = fresh(d, list::at(l, size, k), false);
        // SAFETY: both entries hold `size` bytes, the value from `voff`.
        unsafe {
            let from = list::at(l, size, v).add(voff);
            core::ptr::copy_nonoverlapping(from, entry(n).add(voff), size - voff);
        }
        if let Some(r) = d.retain {
            r(entry(n));
        }
        ns.push(n);
    }
    let root = from_sorted(ns.as_slice());
    ns.free();
    new_tree(root, keys.len() as i64)
}

/// `SortedMap.from` and `SortedSet.from` (DOC-SPEC 13, "Linked structures";
/// design 961): a tree of the entries of list `l`, each retained; of equal
/// keys the first stays and the last value wins. It compares the pairs
/// `agl-interp` compares: a sort, then each entry with the one kept last.
/// Empty when `cmp` trapped, for the caller to raise.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_sorted_from(l: *mut u8, d: *const Desc) -> *mut u8 {
    // SAFETY: the emitted code passes a live descriptor.
    let d = unsafe { &*d };
    let at = |i: usize| list::at(l, esize(d), i);
    let mut ranks = sorted(l, d);
    let (mut keys, mut values): (Grow<usize>, Grow<usize>) = (Grow::new(), Grow::new());
    for &i in ranks.as_slice() {
        let kept = keys.as_slice().last().copied();
        if kept.is_some_and(|k| order(d, at(k), at(i)) == 0) {
            if let Some(v) = values.as_mut_slice().last_mut() {
                *v = i;
            }
        } else {
            keys.push(i);
            values.push(i);
        }
    }
    if crate::unwind::pending() {
        keys.truncate(0);
        values.truncate(0);
    }
    let h = joined(l, d, keys.as_slice(), values.as_slice());
    ranks.free();
    keys.free();
    values.free();
    h
}

/// The ranks a `between` of tree `h` walks (design 961): gives that of the
/// first entry not less than the key at `low`, and in `end` that of the
/// first not less than the key at `high`, or the same rank when that comes
/// before. `low` is searched for first; when its `cmp` trapped, `high` is
/// not. After a trap neither rank means anything.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_sorted_between(
    h: *mut u8,
    d: *const Desc,
    low: *const u8,
    high: *const u8,
    end: *mut i64,
) -> i64 {
    // SAFETY: the emitted code passes a live descriptor.
    let d = unsafe { &*d };
    // No two keys are equal, so an equal one is the first not less.
    let rank = |key| match search(h, d, key) {
        Found::At(_, i) | Found::Gap(i) => i,
    };
    let from = rank(low);
    let to = if crate::unwind::pending() {
        from
    } else {
        rank(high)
    };
    // SAFETY: the emitted code passes a slot for the rank.
    unsafe { end.write(to.max(from)) };
    from
}

/// `Heap.from` (DOC-SPEC 13, "Linked structures"; design 939): a tree of
/// the items of list `l`, each retained, equal ones in the order of the
/// list; empty when `cmp` trapped, for the caller to raise.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_from(l: *mut u8, d: *const Desc) -> *mut u8 {
    // SAFETY: the emitted code passes a live descriptor.
    let d = unsafe { &*d };
    let mut ranks = sorted(l, d);
    if crate::unwind::pending() {
        ranks.truncate(0);
    }
    let h = tree_of(l, d, ranks.as_slice());
    ranks.free();
    h
}

/// `Heap.push` on the tree in `slot`: item `e`, owned, after its equals.
/// The search comes first: when its `cmp` trapped, the tree is left as it
/// was and `e` is released (LNK-15).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_push(slot: *mut *mut u8, d: *const Desc, e: *const u8) {
    // SAFETY: the emitted code passes a live descriptor and slot.
    let (d, h) = (unsafe { &*d }, unsafe { *slot });
    let at = upper(h, d, e);
    if crate::unwind::pending() {
        visit(d, e);
        return;
    }
    store(slot, d, e, Found::Gap(at));
}

/// `Heap.pop` on the tree in `slot`: its first item moved to `out`; false
/// and nothing copied when it has none. It compares nothing.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_pop(slot: *mut *mut u8, d: *const Desc, out: *mut u8) -> bool {
    // SAFETY: the emitted code passes a live descriptor and slot.
    let (d, h) = (unsafe { &*d }, unsafe { *slot });
    if head(h).len <= 0 {
        return false;
    }
    take(slot, d, 0, out);
    true
}

/// A new `List` of `size` bytes at `off` of each entry of tree `h`, in
/// key order, each retained by `retain`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_list(h: *mut u8, off: i64, size: i64, retain: Retain) -> *mut u8 {
    let (off, size) = (off.max(0) as usize, size.max(0) as usize);
    let n = head(h).len.max(0) as usize;
    let out = list::new(n, size);
    for (i, e) in Walk::new(head(h).root).take(n).enumerate() {
        let to = list::at(out, size, i);
        // SAFETY: the entry holds `size` bytes at `off`; the list room.
        unsafe { core::ptr::copy_nonoverlapping(e.add(off), to, size) };
        if let Some(r) = retain {
            r(to);
        }
    }
    list::set_len(out, n);
    out
}

/// Whether trees `a` and `b` hold equal entries, by `eq`, in order.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_eq(
    a: *mut u8,
    b: *mut u8,
    eq: extern "C" fn(*const u8, *const u8) -> bool,
) -> bool {
    head(a).len == head(b).len
        && Walk::new(head(a).root)
            .zip(Walk::new(head(b).root))
            .all(|(x, y)| eq(x, y))
}

/// The hash `acc` with the length of tree `h` and each entry in key order
/// added: its key by `key`, then its value at `voff` by `value`, if it has
/// one (design 962). One for two trees [`agl_rt_tree_eq`] calls equal.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_tree_hash(
    h: *mut u8,
    acc: u64,
    seed: u64,
    key: Hash,
    value: Option<Hash>,
    voff: i64,
) -> u64 {
    let acc = mix(acc, head(h).len.cast_unsigned());
    Walk::new(head(h).root).fold(acc, |acc, e| {
        let acc = mix(acc, key(e, seed));
        match value {
            // SAFETY: the value sits at `voff` in the entry.
            Some(v) => mix(acc, v(unsafe { e.add(voff.max(0) as usize) }, seed)),
            None => acc,
        }
    })
}

extern "C" fn by_int(_: *mut u8, a: *const u8, b: *const u8) -> i32 {
    // SAFETY: the entries of an `INDEX` tree start with their key, an `i64`.
    let (a, b) = unsafe { (*a.cast::<i64>(), *b.cast::<i64>()) };
    a.cmp(&b) as i32
}

/// What the tree calls need to know of a `Map<Int, Int>`: the `index` of a
/// `collections.Lru` (design 939), which only [`crate::lru`] searches.
const INDEX: Desc = Desc {
    esize: 16,
    voff: 8,
    cmp: by_int,
    ctx: core::ptr::null_mut(),
    retain: None,
    release_key: None,
    release_val: None,
};

/// Drops an owner of an index, and at the last its nodes, as an emitted
/// drop does.
#[cfg(test)]
pub(crate) fn index_release(h: *mut u8) {
    extern "C" fn drop_node(n: *mut u8) {
        count::release(node(n).left, Some(drop_node));
        count::release(node(n).right, Some(drop_node));
    }
    extern "C" fn drop_head(h: *mut u8) {
        count::release(head(h).root, Some(drop_node));
    }
    count::release(h, Some(drop_head));
}

/// What the `Map<Int, Int>` `h` holds for `key`.
pub(crate) fn index_get(h: *mut u8, key: i64) -> Option<i64> {
    let e = find(h, &INDEX, (&raw const key).cast());
    // SAFETY: an entry is two `i64`s, the value the second.
    (!e.is_null()).then(|| unsafe { *e.cast::<i64>().add(1) })
}

/// Sets what the `Map<Int, Int>` in `slot` holds for `key`.
pub(crate) fn index_put(slot: &mut *mut u8, key: i64, value: i64) {
    let e = [key, value];
    put(slot, &INDEX, e.as_ptr().cast());
}

/// Takes `key` out of the `Map<Int, Int>` in `slot`.
pub(crate) fn index_remove(slot: &mut *mut u8, key: i64) {
    if let Found::At(_, i) = search(*slot, &INDEX, (&raw const key).cast()) {
        let mut out = [0i64; 2];
        take(slot, &INDEX, i, out.as_mut_ptr().cast());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_starts_where_the_emitted_node_drop_reads_it() {
        assert_eq!(NODE, 40);
    }

    #[test]
    fn the_walk_has_room_for_the_deepest_tree() {
        // An AVL tree of height h holds at least fib(h + 2) - 1 entries.
        let (mut a, mut b) = (1u128, 1u128);
        let mut h = 0;
        while b - 1 <= i64::MAX as u128 {
            (a, b) = (b, a + b);
            h += 1;
        }
        assert!(h <= MAX_HEIGHT);
    }

    #[test]
    fn an_empty_walk_yields_nothing() {
        assert_eq!(Walk::new(core::ptr::null_mut()).count(), 0);
    }

    extern "C" fn hash_int(e: *const u8, _: u64) -> u64 {
        // SAFETY: a key and a value are `i64`s.
        unsafe { *e.cast::<u64>() }
    }

    /// The hash of a `SortedMap<Int, Int>`'s tree.
    fn hash_ints(h: *mut u8) -> u64 {
        agl_rt_tree_hash(h, 3, 5, hash_int, Some(hash_int), 8)
    }

    #[test]
    fn equal_trees_of_other_shapes_have_one_hash() {
        let _g = count::serial();
        let of = |keys: &mut dyn Iterator<Item = i64>| {
            let mut h = agl_rt_tree_new();
            for k in keys {
                index_put(&mut h, k, 0);
                index_put(&mut h, k, k * k);
            }
            h
        };
        let up = of(&mut (0..20));
        let mut down = of(&mut (0..25).rev());
        for k in 20..30 {
            index_remove(&mut down, k);
        }
        let shape = |h| (key_at_root(h), hash_ints(h));
        let ((a, one), (b, other)) = (shape(up), shape(down));
        assert_ne!(a, b, "the trees have one shape");
        assert_eq!(one, other);
        assert_eq!((index_get(up, 7), index_get(up, 20)), (Some(49), None));
        index_put(&mut down, 7, 0);
        assert_ne!(hash_ints(down), one);
        // The length, then each key and value: no entry is a part.
        let mut two = agl_rt_tree_new();
        index_put(&mut two, 4, 9);
        assert_eq!(hash_ints(two), mix(mix(mix(3, 1), 4), 9));
        index_release(two);
        for h in [up, down] {
            index_release(h);
        }
    }

    fn key_at_root(h: *mut u8) -> i64 {
        // SAFETY: `h` holds entries, `[i64; 2]`, the key first.
        unsafe { *entry(head(h).root).cast::<i64>() }
    }

    use std::collections::{BTreeMap, HashMap, HashSet};

    extern "C" fn by_key(_: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: the entries are `[i64; 2]`, the key first.
        let (a, b) = unsafe { (*a.cast::<i64>(), *b.cast::<i64>()) };
        a.cmp(&b) as i32
    }

    /// A `Map<Int, Int>` descriptor.
    fn int_map() -> Desc {
        Desc {
            esize: 16,
            voff: 8,
            cmp: by_key,
            ctx: core::ptr::null_mut(),
            retain: None,
            release_key: None,
            release_val: None,
        }
    }

    /// Checks subtree `n` against the AVL and search-tree rules and its
    /// stored size, pushing its entries in order; returns its height.
    fn check_node(n: *mut u8, out: &mut Vec<(i64, i64)>) -> i64 {
        let h = check_shape(n, out);
        assert!(out.windows(2).all(|w| w[0].0 < w[1].0), "order: {out:?}");
        h
    }

    /// [`check_node`] but for the order of the keys.
    fn check_shape(n: *mut u8, out: &mut Vec<(i64, i64)>) -> i64 {
        if n.is_null() {
            return 0;
        }
        // SAFETY: a live node's entry is `[i64; 2]`.
        let (k, v) = unsafe {
            let e = entry(n).cast::<i64>();
            (*e, *e.add(1))
        };
        let before = out.len();
        let lh = check_shape(node(n).left, out);
        out.push((k, v));
        let rh = check_shape(node(n).right, out);
        assert!((lh - rh).abs() <= 1, "balance at {k}: {lh} vs {rh}");
        let h = 1 + lh.max(rh);
        assert_eq!(node(n).height, h, "stored height at {k}");
        let size = i64::try_from(out.len() - before).unwrap_or(-1);
        assert_eq!(node(n).size, size, "stored size at {k}");
        h
    }

    /// Every node a tree or another node points to has at least as many
    /// owners as distinct pointers to it, so a write through one owner
    /// copies instead of changing what another sees.
    fn check_counts(heads: &[*mut u8]) {
        let mut refs: HashMap<*mut u8, i64> = HashMap::new();
        let mut seen = HashSet::new();
        let mut stack = Vec::new();
        for h in heads.iter().copied().collect::<HashSet<_>>() {
            assert!(head(h).count >= heads.iter().filter(|x| **x == h).count() as i64);
            stack.push(head(h).root);
        }
        for r in stack.clone() {
            *refs.entry(r).or_default() += 1;
        }
        while let Some(n) = stack.pop() {
            if n.is_null() || !seen.insert(n) {
                continue;
            }
            for c in [node(n).left, node(n).right] {
                *refs.entry(c).or_default() += 1;
                stack.push(c);
            }
        }
        for (n, r) in refs {
            if !n.is_null() {
                assert!(
                    node(n).count >= r,
                    "a node with {r} owners counts {}",
                    node(n).count
                );
            }
        }
    }

    /// A list of `[i64; 2]` entries.
    fn entries_list(es: &[(i64, i64)]) -> *mut u8 {
        let l = list::new(es.len(), 16);
        for (i, &(k, v)) in es.iter().enumerate() {
            // SAFETY: the list holds `es.len()` entries of 16 bytes.
            unsafe { list::at(l, 16, i).cast::<[i64; 2]>().write([k, v]) };
        }
        list::set_len(l, es.len());
        l
    }

    std::thread_local! {
        static CALLS: std::cell::RefCell<Vec<(i64, i64)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// [`by_key`], noting each pair of keys it is asked about.
    extern "C" fn by_key_logged(ctx: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: the entries are `[i64; 2]`, the key first.
        let pair = unsafe { (*a.cast::<i64>(), *b.cast::<i64>()) };
        CALLS.with(|c| c.borrow_mut().push(pair));
        by_key(ctx, a, b)
    }

    #[test]
    fn a_sorted_type_asks_cmp_what_list_sort_asks() {
        // The sort frees its scratch list into the quarantine.
        let _g = crate::count::serial();
        let keys: Vec<(i64, i64)> = (0..37).map(|i| ((i * 17) % 37, i)).collect();
        let l = entries_list(&keys);
        list::agl_rt_list_sort(l, 16, by_key_logged, core::ptr::null_mut(), None);
        let sorting = CALLS.take();
        let mut d = int_map();
        d.cmp = by_key_logged;
        agl_rt_sorted_from(l, &d);
        let making = CALLS.take();
        // The same merge, then each adjacent pair once for an equal.
        assert_eq!(making.get(..sorting.len()), Some(&sorting[..]));
        assert_eq!(making.len(), sorting.len() + keys.len() - 1);
    }

    fn pairs(h: *mut u8) -> Vec<(i64, i64)> {
        Walk::new(head(h).root)
            // SAFETY: the entries are `[i64; 2]`.
            .map(|e| unsafe { e.cast::<(i64, i64)>().read() })
            .collect()
    }

    /// `agl-interp`'s `order.rs` has the same list: the merge of the `Heap`
    /// test below, then each entry against the one kept last.
    #[test]
    fn a_sorted_type_compares_the_pairs_the_interpreter_compares() {
        let _g = count::serial();
        let l = entries_list(&[(5, 0), (3, 1), (5, 2), (1, 3), (4, 4), (5, 5)]);
        let d = Desc {
            cmp: by_key_logged,
            ..int_map()
        };
        let heap = agl_rt_heap_from(l, &d);
        let sorting = CALLS.take();
        let h = agl_rt_sorted_from(l, &d);
        let mut calls = CALLS.take();
        let last = calls.split_off(sorting.len());
        assert_eq!(calls, sorting);
        assert_eq!(last, [(1, 3), (3, 4), (4, 5), (5, 5), (5, 5)]);
        assert_eq!(pairs(h), [(1, 3), (3, 1), (4, 4), (5, 5)]);
        assert_eq!(agl_rt_tree_len(heap), 6);
    }

    /// By the tens of the key, so keys tie.
    extern "C" fn by_tens(_: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: the entries are `[i64; 2]`, the key first.
        let (a, b) = unsafe { (*a.cast::<i64>(), *b.cast::<i64>()) };
        (a / 10).cmp(&(b / 10)) as i32
    }

    #[test]
    fn a_sorted_type_made_with_ties_is_balanced_and_keeps_the_first_key() {
        let _g = count::serial();
        let d = Desc {
            cmp: by_tens,
            ..int_map()
        };
        for n in [0, 1, 2, 3, 7, 100, 1000i64] {
            let items: Vec<(i64, i64)> = (0..n).map(|i| ((i * 37) % (n * 3 + 1), i)).collect();
            let mut want: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
            for &(k, v) in &items {
                want.entry(k / 10).or_insert((k, v)).1 = v;
            }
            let h = agl_rt_sorted_from(entries_list(&items), &d);
            let mut got = Vec::new();
            check_shape(head(h).root, &mut got);
            assert_eq!(got, want.into_values().collect::<Vec<_>>());
            assert_eq!(agl_rt_tree_len(h), got.len() as i64);
        }
    }

    #[test]
    fn a_between_gives_the_ranks_a_plain_list_gives() {
        let _g = count::serial();
        let d = int_map();
        for n in [0, 1, 2, 9, 40i64] {
            // The even numbers below `2n`.
            let items: Vec<(i64, i64)> = (0..n).map(|i| (i * 2, i)).collect();
            let h = agl_rt_sorted_from(entries_list(&items), &d);
            for low in -1..=2 * n {
                for high in -1..=2 * n {
                    let rank = |k| items.iter().filter(|e| e.0 < k).count() as i64;
                    let mut end = -1;
                    let from = agl_rt_sorted_between(
                        h,
                        &d,
                        [low].as_ptr().cast(),
                        [high].as_ptr().cast(),
                        &mut end,
                    );
                    assert_eq!((from, end), (rank(low), rank(low).max(rank(high))));
                }
            }
        }
    }

    /// `by_key_logged`, trapping as it compares with 99.
    extern "C" fn by_key_trapping_at_99(ctx: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: the entries are `[i64; 2]`, the key first.
        if unsafe { *b.cast::<i64>() } == 99 {
            crate::unwind::put_pending(true);
        }
        by_key_logged(ctx, a, b)
    }

    #[test]
    fn a_trap_in_the_first_search_of_a_between_skips_the_second() {
        let _g = count::serial();
        let d = Desc {
            cmp: by_key_trapping_at_99,
            ..int_map()
        };
        let h = agl_rt_sorted_from(entries_list(&[(1, 0), (2, 0), (3, 0)]), &d);
        for (low, high, calls) in [
            (99i64, 1i64, vec![(2, 99)]),
            (99, 99, vec![(2, 99)]),
            (1, 99, vec![(2, 1), (1, 1), (2, 99)]),
        ] {
            CALLS.take();
            let mut end = 0;
            let (low, high) = ([low], [high]);
            agl_rt_sorted_between(h, &d, low.as_ptr().cast(), high.as_ptr().cast(), &mut end);
            assert!(crate::unwind::pending());
            crate::unwind::put_pending(false);
            assert_eq!(CALLS.take(), calls);
        }
    }

    #[test]
    fn a_sorted_type_owns_what_it_keeps_and_nothing_after_a_trap() {
        let _g = count::serial();
        let d = Desc {
            retain: Some(retain_entry_box),
            ..box_map()
        };
        let boxes = [0; 3].map(|_| boxed());
        let [a, b, c] = boxes.map(|b| b as i64);
        let owners = || boxes.map(count::owners);
        // The value of the first 5 goes: its key alone is kept.
        let h = agl_rt_sorted_from(entries_list(&[(5, a), (1, b), (5, c)]), &d);
        assert_eq!(pairs(h), [(1, b), (5, c)]);
        assert_eq!(owners(), [1, 2, 2]);

        let d = Desc {
            cmp: by_key_trapping,
            ..d
        };
        let live = crate::sys::counts().1;
        // `cmp(5, 99)` is the first pair of the sort.
        let made = agl_rt_sorted_from(entries_list(&[(99, a), (5, b)]), &d);
        assert!(crate::unwind::pending());
        crate::unwind::put_pending(false);
        assert_eq!(agl_rt_tree_len(made), 0);
        assert_eq!(owners(), [1, 2, 2]);
        // The list given and the empty tree.
        assert_eq!(crate::sys::counts().1, live + 2);
    }

    /// `agl-interp`'s `order.rs` has the same list for `from`: a `cmp` sees
    /// the same pairs in the same order in both. A push goes down the tree,
    /// so its pairs are the tree's own (BK-116).
    #[test]
    fn a_heap_compares_the_pairs_of_a_sort_then_those_on_the_way_down() {
        let _g = count::serial();
        let l = entries_list(&[(5, 0), (3, 1), (5, 2), (1, 3), (4, 4), (5, 5)]);
        let d = Desc {
            cmp: by_key_logged,
            ..int_map()
        };
        let mut h = agl_rt_heap_from(l, &d);
        assert_eq!(
            CALLS.take(),
            [
                (3, 5),
                (1, 5),
                (5, 4),
                (1, 3),
                (5, 3),
                (5, 5),
                (4, 1),
                (4, 3),
                (4, 5),
                (5, 5),
                (5, 5),
            ]
        );
        for k in [5i64, 4, 0] {
            agl_rt_heap_push(&mut h, &d, [k, 9].as_ptr().cast());
        }
        assert_eq!(
            CALLS.take(),
            [
                (5, 5),
                (5, 5),
                (5, 4),
                (3, 4),
                (4, 4),
                (5, 0),
                (3, 0),
                (1, 0),
            ]
        );
        let mut out = [0i64; 2];
        let mut left = Vec::new();
        while agl_rt_heap_pop(&mut h, &d, out.as_mut_ptr().cast()) {
            left.push((out[0], out[1]));
        }
        // Equal keys in the order of the list, then as pushed.
        assert_eq!(
            left,
            [
                (0, 9),
                (1, 3),
                (3, 1),
                (4, 4),
                (4, 9),
                (5, 0),
                (5, 2),
                (5, 5),
                (5, 9),
            ]
        );
        assert_eq!(CALLS.take(), []);
    }

    #[test]
    fn heaps_with_ties_stay_balanced_and_apart_from_their_copies() {
        let _g = count::serial();
        let d = int_map();
        let mut slots = vec![agl_rt_tree_new()];
        // Each model is the items in the order they leave.
        let mut models: Vec<Vec<(i64, i64)>> = vec![Vec::new()];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for step in 0..10_000i64 {
            let i = rnd(slots.len() as u64) as usize;
            match rnd(20) {
                0 if slots.len() < 8 => {
                    head(slots[i]).count += 1;
                    slots.push(slots[i]);
                    models.push(models[i].clone());
                }
                0..=11 => {
                    // Seven keys, so runs of equals are long.
                    let k = rnd(7) as i64;
                    let at = models[i].iter().filter(|e| e.0 <= k).count();
                    let key = [k, step];
                    assert_eq!(upper(slots[i], &d, key.as_ptr().cast()), at as i64);
                    agl_rt_heap_push(&mut slots[i], &d, key.as_ptr().cast());
                    models[i].insert(at, (k, step));
                }
                _ => {
                    let mut out = [0i64; 2];
                    let got = agl_rt_heap_pop(&mut slots[i], &d, out.as_mut_ptr().cast());
                    assert_eq!(got, !models[i].is_empty());
                    if got {
                        assert_eq!(models[i].remove(0), (out[0], out[1]));
                    }
                }
            }
            if step % 50 == 0 || step == 9_999 {
                for (h, model) in slots.iter().zip(&models) {
                    let mut got = Vec::new();
                    check_shape(head(*h).root, &mut got);
                    assert_eq!(&got, model, "step {step}");
                    assert_eq!(agl_rt_tree_len(*h), model.len() as i64);
                }
                check_counts(&slots);
            }
        }
    }

    #[test]
    fn a_trapping_compare_leaves_the_heap_as_it_was() {
        let _g = count::serial();
        let d = Desc {
            cmp: by_key_trapping,
            retain: Some(retain_entry_box),
            ..box_map()
        };
        let items: Vec<(i64, i64)> = [1, 2, 3, 4, 5].map(|k| (k, boxed() as i64)).to_vec();
        let mut slot = agl_rt_heap_from(entries_list(&items), &d);
        let state = |h: *mut u8| {
            let all: Vec<(i64, i64)> = Walk::new(head(h).root)
                // SAFETY: the entries are `[i64; 2]`.
                .map(|e| unsafe { e.cast::<(i64, i64)>().read() })
                .collect();
            (h, all, nodes(h), count::owners(h))
        };
        let before = state(slot);
        let live = crate::sys::counts().1;
        agl_rt_heap_push(&mut slot, &d, [99, boxed() as i64].as_ptr().cast());
        assert!(crate::unwind::pending());
        crate::unwind::put_pending(false);
        assert_eq!(state(slot), before);
        assert_eq!(crate::sys::counts().1, live, "the item given is released");

        // `cmp(5, 99)` is the first pair of the sort: nothing is retained.
        let two = [(99, items[0].1), (5, items[1].1)];
        let made = agl_rt_heap_from(entries_list(&two), &d);
        assert!(crate::unwind::pending());
        crate::unwind::put_pending(false);
        assert_eq!(agl_rt_tree_len(made), 0);
        for (_, b) in items {
            // The caller's owner, and the one of the first heap.
            assert_eq!(count::owners(b as *mut u8), 2);
        }
    }

    #[test]
    fn inserts_and_removes_keep_every_snapshot_balanced_and_apart() {
        let _g = crate::count::serial();
        let d = int_map();
        let mut slots = vec![agl_rt_tree_new()];
        let mut models = vec![BTreeMap::new()];
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for step in 0..20_000i64 {
            let i = rnd(slots.len() as u64) as usize;
            let k = rnd(400) as i64;
            match rnd(20) {
                0 if slots.len() < 8 => {
                    // `let snap = m`: one more owner of the same header.
                    head(slots[i]).count += 1;
                    slots.push(slots[i]);
                    models.push(models[i].clone());
                }
                0..=11 => {
                    let e = [k, step];
                    agl_rt_tree_insert(&mut slots[i], &d, e.as_ptr().cast());
                    models[i].insert(k, step);
                }
                _ => {
                    let mut out = [0i64; 2];
                    let removed = agl_rt_tree_remove(
                        &mut slots[i],
                        &d,
                        (&raw const k).cast(),
                        out.as_mut_ptr().cast(),
                    );
                    let want = models[i].remove(&k);
                    assert_eq!(removed, want.is_some());
                    if let Some(v) = want {
                        assert_eq!(out, [k, v]);
                    }
                }
            }
            if step % 50 == 0 || step == 19_999 {
                for (h, model) in slots.iter().zip(&models) {
                    let mut got = Vec::new();
                    check_node(head(*h).root, &mut got);
                    let want: Vec<(i64, i64)> = model.iter().map(|(k, v)| (*k, *v)).collect();
                    assert_eq!(got, want, "step {step}");
                    assert_eq!(agl_rt_tree_len(*h), model.len() as i64);
                }
                check_counts(&slots);
            }
        }
    }

    /// The release of a `Map<Int, Box>` value: the box pointer.
    extern "C" fn release_box(v: *mut u8) {
        // SAFETY: the value is a counted object's pointer.
        count::release(unsafe { v.cast::<*mut u8>().read() }, None);
    }

    /// The retain of a `(Int, Box)` entry.
    extern "C" fn retain_entry_box(e: *mut u8) {
        // SAFETY: the box is the entry's second word.
        count::retain(unsafe { e.cast::<*mut u8>().add(1).read() });
    }

    /// A `Map<Int, Box>` descriptor.
    fn box_map() -> Desc {
        Desc {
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

    /// Every node of tree `h`.
    fn nodes(h: *mut u8) -> Vec<*mut u8> {
        let (mut out, mut stack) = (Vec::new(), vec![head(h).root]);
        while let Some(n) = stack.pop() {
            if !n.is_null() {
                out.push(n);
                stack.extend([node(n).left, node(n).right]);
            }
        }
        out
    }

    #[test]
    fn a_change_of_a_marked_tree_marks_the_nodes_and_entries_it_makes() {
        let _g = count::serial();
        let d = box_map();
        let (marked, plain) = (agl_rt_tree_new(), agl_rt_tree_new());
        head(marked).count |= count::SHARED;
        let (mut slot, mut other) = (marked, plain);
        let mut boxes = Vec::new();
        for k in [2i64, 1, 3] {
            let b = boxed();
            boxes.push(b);
            agl_rt_tree_insert(&mut slot, &d, [k, b as i64].as_ptr().cast());
            agl_rt_tree_insert(&mut other, &d, [k, boxed() as i64].as_ptr().cast());
        }
        assert_eq!(slot, marked, "one owner: written in place");
        assert_eq!(nodes(marked).len(), 3);
        for n in nodes(marked) {
            assert!(count::marked(n));
            assert_eq!(count::owners(n), 1);
        }
        assert!(
            boxes
                .iter()
                .all(|b| count::marked(*b) && count::owners(*b) == 1)
        );
        assert!(nodes(other).iter().all(|n| !count::marked(*n)));
    }

    /// The box of the `(Int, Box)` entry of node `n`.
    fn box_of(n: *mut u8) -> *mut u8 {
        // SAFETY: the box is the entry's second word.
        unsafe { entry(n).cast::<*mut u8>().add(1).read() }
    }

    /// Drops an owner of the `Map<Int, Box>` `h`, as its emitted drop does.
    fn release_box_map(h: *mut u8) {
        extern "C" fn drop_node(n: *mut u8) {
            count::release(node(n).left, Some(drop_node));
            count::release(node(n).right, Some(drop_node));
            count::release(box_of(n), None);
        }
        extern "C" fn drop_head(h: *mut u8) {
            count::release(head(h).root, Some(drop_node));
        }
        count::release(h, Some(drop_head));
    }

    /// Everything the marked storage of tree `h` reaches is marked (GT-7).
    fn check_marks(h: *mut u8) {
        assert!(!count::marked(h) || count::marked(head(h).root));
        for n in nodes(h) {
            if count::marked(n) {
                let below = [node(n).left, node(n).right, box_of(n)];
                assert!(below.iter().all(|p| p.is_null() || count::marked(*p)));
            }
        }
    }

    #[test]
    fn a_change_of_a_tree_that_shared_marked_nodes_leaves_none_reaching_an_unmarked_one() {
        let _g = count::serial();
        let live = count::stats()[0];
        let d = Desc {
            retain: Some(retain_entry_box),
            ..box_map()
        };
        let insert = |t: &mut *mut u8, k: i64| {
            agl_rt_tree_insert(t, &d, [k, boxed() as i64].as_ptr().cast());
        };
        // An insert, a value replaced, and removes that turn the tree right
        // and left, each after a first insert on the side that is then
        // shorter, so that the node turned up is one still marked.
        let changes: [(i64, &[i64], &[i64]); 4] = [
            (65, &[5], &[]),
            (65, &[10], &[]),
            (65, &[], &[50, 60, 65, 70]),
            (15, &[], &[10, 15, 20, 30]),
        ];
        // Whether the tree crossed whole, before its copy was changed, or with
        // the changed copy, one owner each: then both headers stay unmarked.
        for before in [true, false] {
            for (first, inserts, removes) in changes {
                let mut m = agl_rt_tree_new();
                (1..8).for_each(|k| insert(&mut m, k * 10));
                if before {
                    count::cross(true, || release_box_map(m));
                }
                count::retain(m);
                let mut t = m;
                insert(&mut t, first);
                if !before {
                    count::cross(false, || {
                        release_box_map(m);
                        release_box_map(t);
                    });
                }
                assert!(!count::marked(t) && nodes(t).iter().any(|n| count::marked(*n)));
                release_box_map(m);
                for k in inserts {
                    insert(&mut t, *k);
                    check_marks(t);
                }
                for k in removes {
                    let mut out = [0i64; 2];
                    let key = (&raw const *k).cast();
                    assert!(agl_rt_tree_remove(&mut t, &d, key, out.as_mut_ptr().cast()));
                    release_box(out.as_mut_ptr().wrapping_add(1).cast());
                    check_marks(t);
                }
                check_node(head(t).root, &mut Vec::new());
                release_box_map(t);
            }
        }
        assert_eq!(count::stats()[0], live);
    }

    /// Whose turn it is of two threads that take turns, and which are done.
    static TURN: std::sync::Mutex<(usize, [bool; 2])> = std::sync::Mutex::new((0, [false; 2]));
    static TURNED: std::sync::Condvar = std::sync::Condvar::new();

    std::thread_local! {
        /// Which of the two this thread is, if either.
        static ME: core::cell::Cell<Option<usize>> = const { core::cell::Cell::new(None) };
    }

    /// Ends the turn of thread `me`, `done` when it was its last, and waits
    /// for the next.
    fn turn(me: usize, done: bool) {
        let mut t = TURN.lock().unwrap();
        t.1[me] = done;
        t.0 = 1 - me;
        TURNED.notify_all();
        if !done {
            drop(TURNED.wait_while(t, |t| t.0 != me && !t.1[1 - me]).unwrap());
        }
    }

    /// Called by [`let_go`], when an owner has made its copy and is about to
    /// drop the original: the other thread then runs up to there too.
    pub(super) fn step() {
        if let Some(me) = ME.get() {
            turn(me, false);
        }
    }

    #[test]
    fn two_threads_that_each_copy_a_shared_tree_leave_nothing_of_it() {
        let g = count::serial();
        let live = count::stats()[0];
        // What each does to the tree of 10 to 70 they share.
        let changes: [fn(&mut *mut u8, &Desc); 3] = [
            |t, d| agl_rt_tree_insert(t, d, [5, boxed() as i64].as_ptr().cast()),
            |t, d| agl_rt_tree_insert(t, d, [10, boxed() as i64].as_ptr().cast()),
            |t, d| {
                for k in [10i64, 20, 30] {
                    let mut out = [0i64; 2];
                    let key = (&raw const k).cast();
                    assert!(agl_rt_tree_remove(t, d, key, out.as_mut_ptr().cast()));
                    release_box(out.as_mut_ptr().wrapping_add(1).cast());
                }
            },
        ];
        for (change, want) in changes.iter().zip([8, 7, 4]) {
            let d = Desc {
                retain: Some(retain_entry_box),
                ..box_map()
            };
            let mut h = agl_rt_tree_new();
            for k in 1..8 {
                agl_rt_tree_insert(&mut h, &d, [k * 10, boxed() as i64].as_ptr().cast());
            }
            count::cross(true, || release_box_map(h));
            count::retain(h);
            *TURN.lock().unwrap() = (0, [false; 2]);
            let shared = h.expose_provenance();
            let made = std::thread::scope(|s| {
                let run = |me: usize| {
                    let g = &g;
                    s.spawn(move || {
                        let _held = g.lent();
                        ME.set(Some(me));
                        let t = TURN.lock().unwrap();
                        drop(TURNED.wait_while(t, |t| t.0 != me).unwrap());
                        let mut t = core::ptr::with_exposed_provenance_mut(shared);
                        let d = Desc {
                            retain: Some(retain_entry_box),
                            ..box_map()
                        };
                        change(&mut t, &d);
                        turn(me, true);
                        t.expose_provenance()
                    })
                };
                [run(0), run(1)].map(|t| t.join().unwrap())
            });
            for t in made {
                let t = core::ptr::with_exposed_provenance_mut(t);
                let mut entries = Vec::new();
                check_node(head(t).root, &mut entries);
                assert_eq!((entries.len(), head(t).len), (want, want as i64));
                release_box_map(t);
            }
            assert_eq!(count::stats()[0], live, "a change to {want} entries");
        }
    }

    /// `by_key`, after an insert into the unmarked tree whose slot is
    /// `ctx`: a package `cmp` that changes another map.
    extern "C" fn by_key_meddling(ctx: *mut u8, a: *const u8, b: *const u8) -> i32 {
        let d = int_map();
        agl_rt_tree_insert(ctx.cast(), &d, [0i64, 0].as_ptr().cast());
        by_key(ctx, a, b)
    }

    #[test]
    fn a_compare_that_changes_another_tree_leaves_the_mark_of_this_one() {
        let _g = count::serial();
        let mut other = agl_rt_tree_new();
        let d = Desc {
            cmp: by_key_meddling,
            ctx: (&raw mut other).cast(),
            ..int_map()
        };
        let h = agl_rt_tree_new();
        head(h).count |= count::SHARED;
        let mut slot = h;
        for k in [1i64, 2, 3] {
            agl_rt_tree_insert(&mut slot, &d, [k, k].as_ptr().cast());
        }
        assert_eq!(nodes(h).len(), 3);
        assert!(nodes(h).iter().all(|n| count::marked(*n)));
        assert!(nodes(other).iter().all(|n| !count::marked(*n)));
    }

    /// `by_key`, trapping as it compares the stored key 5 with 99: the last
    /// step of a search for 99 among 1 to 5, after one that did not trap.
    extern "C" fn by_key_trapping(ctx: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: the entries are `[i64; 2]`, the key first.
        if unsafe { (*a.cast::<i64>(), *b.cast::<i64>()) } == (5, 99) {
            crate::unwind::put_pending(true);
            return 0;
        }
        by_key(ctx, a, b)
    }

    #[test]
    fn a_trapping_compare_leaves_the_tree_as_it_was() {
        let _g = count::serial();
        let d = Desc {
            cmp: by_key_trapping,
            ..box_map()
        };
        // Alone, shared with a snapshot, and marked.
        for (owners, marked) in [(1, false), (2, false), (1, true), (2, true)] {
            let mut slot = agl_rt_tree_new();
            if marked {
                head(slot).count |= count::SHARED;
            }
            for k in 1..=5i64 {
                agl_rt_tree_insert(&mut slot, &d, [k, boxed() as i64].as_ptr().cast());
            }
            if owners == 2 {
                inc(slot);
            }
            let state = |h: *mut u8| {
                let entries: Vec<(i64, i64)> = Walk::new(head(h).root)
                    // SAFETY: the entries are `[i64; 2]`.
                    .map(|e| unsafe { e.cast::<(i64, i64)>().read() })
                    .collect();
                let counts: Vec<i64> = nodes(h).into_iter().map(count::owners).collect();
                (h, head(h).len, nodes(h), entries, counts, count::owners(h))
            };
            let before = state(slot);
            let live = crate::sys::counts().1;

            agl_rt_tree_insert(&mut slot, &d, [99, boxed() as i64].as_ptr().cast());
            assert!(crate::unwind::pending());
            crate::unwind::put_pending(false);
            assert_eq!(state(slot), before, "insert, {owners} owners, {marked}");
            assert_eq!(crate::sys::counts().1, live, "the entry given is released");

            let mut out = [0i64; 2];
            let key = [99i64, 0];
            let gone =
                agl_rt_tree_remove(&mut slot, &d, key.as_ptr().cast(), out.as_mut_ptr().cast());
            assert!(crate::unwind::pending());
            crate::unwind::put_pending(false);
            assert!(!gone);
            assert_eq!(out, [0, 0]);
            assert_eq!(state(slot), before, "remove, {owners} owners, {marked}");

            assert_eq!(agl_rt_tree_rank(slot, &d, key.as_ptr().cast()), -1);
            assert!(crate::unwind::pending());
            crate::unwind::put_pending(false);
        }
    }

    /// Changes the value of `key` in the tree in `slot` to `v`, as an
    /// `update` does; the node of its entry, or null for no such key.
    fn update(slot: &mut *mut u8, d: &Desc, key: i64, v: i64) -> *mut u8 {
        let i = agl_rt_tree_rank(*slot, d, (&raw const key).cast());
        if i < 0 {
            return core::ptr::null_mut();
        }
        let n = agl_rt_tree_at(slot, d, i);
        // SAFETY: the entry is `[i64; 2]`, in a node of one owner.
        unsafe { entry(n).cast::<i64>().add(1).write(v) };
        n
    }

    #[test]
    fn an_entry_to_change_is_in_a_node_of_one_owner() {
        let _g = count::serial();
        let d = int_map();
        let live = count::stats()[0];
        let es: Vec<(i64, i64)> = (1..=7).map(|k| (k, k * 10)).collect();
        let list = entries_list(&es);
        let mut slot = agl_rt_sorted_from(list, &d);
        count::release(list, None);
        let kept = slot;
        inc(slot);
        let copies = count::stats()[1];
        assert!(update(&mut slot, &d, 8, 0).is_null());
        assert_eq!((slot, count::stats()[1] - copies), (kept, 0), "a miss");

        // The header and the three nodes from the root to the leaf 1; then
        // the one node on the way to 3 that is still shared; then none.
        for (key, made) in [(1, 4), (3, 1), (1, 0), (4, 0)] {
            let copies = count::stats()[1];
            let n = update(&mut slot, &d, key, -key);
            assert_eq!(count::owners(n), 1);
            assert_eq!(count::stats()[1] - copies, made, "copies for {key}");
            check_counts(&[slot, kept]);
        }
        assert_eq!(pairs(kept), es);
        let changed = [
            (1, -1),
            (2, 20),
            (3, -3),
            (4, -4),
            (5, 50),
            (6, 60),
            (7, 70),
        ];
        assert_eq!(pairs(slot), changed);
        index_release(slot);
        index_release(kept);
        assert_eq!(count::stats()[0], live);
    }

    #[test]
    fn a_change_under_a_marked_node_marks_the_nodes_it_copies() {
        let _g = count::serial();
        let d = int_map();
        let mut slot = agl_rt_sorted_from(entries_list(&[(1, 0), (2, 0), (3, 0)]), &d);
        // The root crossed tasks through a tree that has since gone; a leaf
        // has another owner still.
        for n in nodes(slot) {
            node(n).count |= count::SHARED;
        }
        let leaf = node(head(slot).root).left;
        inc(leaf);
        let n = update(&mut slot, &d, 1, 7);
        assert!(!count::marked(slot) && count::marked(n));
        assert_eq!(
            (n == leaf, count::owners(leaf), count::owners(n)),
            (false, 1, 1)
        );
        count::release(leaf, None);
        index_release(slot);
    }
}
