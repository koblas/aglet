//! The storage of `collections.Heap` (DOC-SPEC 13, "Linked structures", and
//! 15, nodes that fill a cache line; design 998): a B-tree of the items in
//! the order they leave, path-copied. The header is that of [`crate::tree`],
//! its root null when the heap is empty. A node is `{ i64 count, u16 start,
//! u16 len, u16 cap, u16 level }` and then room for `cap` entries, of which
//! `start ..< start + len` are in use. A leaf, at level 0, has items. Any
//! other node has children, then in a second array a separator for each.
//!
//! A separator is a copy of the bits of the first item below its child, and
//! no owner of it: drops, copies and marks skip it. It stays right because an
//! item leaves only at the front, and nothing reads the separator of a node's
//! first child: every other child keeps its first item until all children
//! before it are gone.
//!
//! A node splits only when all of its room is in use: until then the entries
//! before a new one move into the gap that items leave at the front. So every
//! node is at least half full when it splits off, and stays so but on the way
//! to the first item and on the way to the last. Nothing merges: an empty node
//! is freed, and a root with one child gives way to it.
//!
//! Every node a change writes is written in place when its count is one and
//! copied first otherwise, as in `tree.rs`. The compiler knows of the shape
//! only the header: the node drop it emits calls [`agl_rt_heap_visit`].

use crate::count;
use crate::grow::Grow;
use crate::hash::mix;
use crate::list;
use crate::list::Retain;
use crate::table::Hash;
use crate::tree::{
    Desc, esize, head, head_mut, in_place, new_tree, one, order, sorted, twin, unique, word,
};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicI64, Ordering};

#[repr(C)]
struct Node {
    /// Other workers may change it while this one reads the rest.
    count: AtomicI64,
    start: u16,
    len: u16,
    cap: u16,
    level: u16,
}

/// A node's size before its entries.
const HEAD: usize = core::mem::size_of::<Node>();

/// The size of a node, unless its entries are so large that [`LEAST`] take
/// more: the largest block the pool serves (BK-123).
const BLOCK: usize = 512;

/// The size a leaf that is the root starts with, if an item fits.
const SMALL: usize = 64;

/// The bounds of a full-sized node's room. An index and the end of a
/// [`Place`] each fit in a byte.
const LEAST: usize = 8;
const MOST: usize = 255;

/// The most levels of a heap. A root that splits has 8 children or more, all
/// but two of them at least half full all the way down, so a tree with more
/// levels does not fit in memory.
const DEPTH: usize = 24;

/// Where a walk is: at each level, root first, the index of the next entry.
/// [`ENDED`] at the root when there is none.
type Place = [u8; DEPTH];

/// The state that the emitted walk keeps for it (`over_heap` in `agl-llvm`).
const _: () = assert!(core::mem::size_of::<Place>() == 24);

const ENDED: u8 = 255;

fn node<'a>(n: *mut u8) -> &'a Node {
    // SAFETY: callers pass a live, non-null node.
    unsafe { &*n.cast::<Node>() }
}

/// A node that the caller alone owns.
fn node_mut<'a>(n: *mut u8) -> &'a mut Node {
    // SAFETY: a live node, which nobody else reads.
    unsafe { &mut *n.cast::<Node>() }
}

fn len(n: *mut u8) -> usize {
    usize::from(node(n).len)
}

fn is_leaf(n: *mut u8) -> bool {
    node(n).level == 0
}

/// Where item `i` of leaf `n` is, `i` at most its length.
#[inline(always)]
fn item(n: *mut u8, i: usize, es: usize) -> *mut u8 {
    // SAFETY: within the node's room, or just past it.
    unsafe { n.add(HEAD + (usize::from(node(n).start) + i) * es) }
}

/// Where the pointer to child `i` of `n` is, `i` at most its length.
#[inline(always)]
fn kid(n: *mut u8, i: usize) -> *mut *mut u8 {
    item(n, i, PTR).cast()
}

const PTR: usize = core::mem::size_of::<*mut u8>();

/// Child `i` of `n`, below its length.
#[inline(always)]
fn child(n: *mut u8, i: usize) -> *mut u8 {
    // SAFETY: a child in use.
    unsafe { *kid(n, i) }
}

/// Where the separator of child `i` of `n` is, `i` at most its length.
#[inline(always)]
fn sep(n: *mut u8, i: usize, es: usize) -> *mut u8 {
    // SAFETY: the separators follow room for `cap` children.
    unsafe { item(n, i, es).add(usize::from(node(n).cap) * PTR) }
}

/// The first item below `n`, or its bits: only for a node from which none has
/// left.
fn first(n: *mut u8, es: usize) -> *mut u8 {
    if is_leaf(n) {
        item(n, 0, es)
    } else {
        sep(n, 0, es)
    }
}

/// The bytes an entry takes at `level`.
fn width(level: u16, es: usize) -> usize {
    if level == 0 { es } else { es + PTR }
}

/// How many entries of `width` bytes fit in a node of `block`: any number
/// when they have no size.
fn fits(block: usize, width: usize) -> usize {
    (block.saturating_sub(HEAD))
        .checked_div(width)
        .unwrap_or(MOST)
}

/// The room of a full-sized node at `level`.
fn full(level: u16, es: usize) -> usize {
    fits(BLOCK, width(level, es)).clamp(LEAST, MOST)
}

/// The room a leaf that is the root has for `need` items, no more than
/// [`full`]: that of the smallest block they fit in, each twice the last.
fn lone(need: usize, es: usize) -> usize {
    let mut block = SMALL;
    while fits(block, es) < need {
        block *= 2;
    }
    fits(block, es).min(full(0, es))
}

/// An empty node, marked or not ([`one`]).
fn make(level: u16, cap: usize, es: usize, marked: bool) -> *mut u8 {
    let n = count::new_obj(HEAD + cap * width(level, es));
    let fields = Node {
        count: AtomicI64::new(one(n, marked)),
        start: 0,
        len: 0,
        cap: cap as u16,
        level,
    };
    // SAFETY: a fresh object, its first `HEAD` bytes the fields.
    unsafe { n.cast::<Node>().write(fields) };
    n
}

/// Copies an item, a word at a time when it is a few words: most are, and a
/// call of `memcpy` costs more.
#[inline(always)]
fn copy(from: *const u8, to: *mut u8, es: usize) {
    if es.is_multiple_of(8) && es <= 64 {
        // An item's padding may hold anything.
        type Word = core::mem::MaybeUninit<u64>;
        let (from, to) = (from.cast::<Word>(), to.cast::<Word>());
        for i in 0..es / 8 {
            // SAFETY: both hold `es` bytes, perhaps not aligned for a word.
            unsafe { to.add(i).write_unaligned(from.add(i).read_unaligned()) };
        }
    } else {
        // SAFETY: both hold `es` bytes and are apart.
        unsafe { core::ptr::copy_nonoverlapping(from, to, es) };
    }
}

/// Releases item `e`, or marks what it holds within [`count::cross`].
fn release(d: &Desc, e: *const u8) {
    if let Some(r) = d.release_key {
        r(e.cast_mut());
    }
}

/// How many of the `n` items from `items` on go before `key` or are equal to
/// it, each asked about by `cmp(stored, key)`.
#[inline(always)]
fn upper(items: *const u8, n: usize, es: usize, d: &Desc, key: *const u8) -> usize {
    // `key` goes at one of the `places` from `lo` on.
    let (mut lo, mut places) = (0, n + 1);
    while places > 1 {
        let half = places / 2;
        // SAFETY: below `n`.
        let stored = unsafe { items.add((lo + half - 1) * es) };
        // No branch: which way it goes is anybody's guess.
        let after = order(d, stored, key) <= 0;
        lo += usize::from(after) * half;
        places = if after { places - half } else { half };
    }
    lo
}

/// Node `n` as one this owner may write: itself when it has one owner, else a
/// copy with one, each item or child given an owner more. It is marked just
/// when the heap is, so a change links only like nodes (GT-7).
#[inline(always)]
fn writable(n: *mut u8, d: &Desc, marked: bool) -> *mut u8 {
    // One owner and no mark, by one load: every node of a heap not shared.
    if !marked && word(n).load(Ordering::Relaxed) == 1 {
        crate::races::read(n);
        return n;
    }
    made_writable(n, d, marked)
}

/// [`writable`] of a node that is marked, shared or in a marked heap.
#[inline(never)]
fn made_writable(n: *mut u8, d: &Desc, marked: bool) -> *mut u8 {
    if in_place(n, marked) {
        return n;
    }
    let es = esize(d);
    let size = HEAD + usize::from(node(n).cap) * width(node(n).level, es);
    let c = twin(n, size, marked);
    if !is_leaf(c) {
        (0..len(c)).for_each(|i| count::retain(child(c, i)));
    } else if let Some(r) = d.retain {
        (0..len(c)).for_each(|i| r(item(c, i, es)));
    }
    count::copied();
    // The copy replaces the reference the caller held, which may have been
    // the last by now.
    if count::let_go(n) {
        visit(n, es, d.release_key, None);
        count::free_obj(n);
    }
    c
}

/// Releases every item of leaf `n` by `release`, or every child of another
/// node, `drop` its drop. No separator owns anything.
fn visit(n: *mut u8, es: usize, release: Retain, drop: Retain) {
    if !is_leaf(n) {
        (0..len(n)).for_each(|i| count::release(child(n, i), drop));
    } else if let Some(r) = release {
        (0..len(n)).for_each(|i| r(item(n, i, es)));
    }
}

/// Opens a gap of one cell of `w` bytes before cell `at` of the `len` in use
/// from `start` on: those before it move down when `down`, else the others up.
#[inline(always)]
fn gap(cells: *mut u8, (start, len): (usize, usize), at: usize, w: usize, down: bool) {
    // SAFETY: the caller has a free cell on the side that moves.
    unsafe {
        if down {
            let from = cells.add(start * w);
            core::ptr::copy(from, from.sub(w), at * w);
        } else {
            let from = cells.add((start + at) * w);
            core::ptr::copy(from, from.add(w), (len - at) * w);
        }
    }
}

/// Puts an entry before entry `at` of `n`, the caller's alone and not full:
/// the item at `e` in a leaf, else child `new` with its separator at `e`. The
/// smaller part moves over, or the one that has room.
#[inline(always)]
fn put(n: *mut u8, at: usize, new: *mut u8, e: *const u8, es: usize) {
    let leaf = is_leaf(n);
    let nn = node_mut(n);
    let (start, len, cap) = (nn.start.into(), nn.len.into(), usize::from(nn.cap));
    let down = start > 0 && (at < len / 2 || start + len == cap);
    // SAFETY: the node's cells follow its fields.
    let cells = unsafe { n.add(HEAD) };
    gap(cells, (start, len), at, if leaf { es } else { PTR }, down);
    if !leaf {
        // SAFETY: the separators follow room for `cap` children.
        gap(unsafe { cells.add(cap * PTR) }, (start, len), at, es, down);
    }
    nn.start -= u16::from(down);
    nn.len += 1;
    if leaf {
        copy(e, item(n, at, es), es);
    } else {
        copy(e, sep(n, at, es), es);
        // SAFETY: the cell just opened.
        unsafe { kid(n, at).write(new) };
    }
}

/// Moves the entries from `at` on out of `n` and into `to`, an empty node of the
/// same level with room for them.
fn move_tail(n: *mut u8, at: usize, to: *mut u8, es: usize) {
    let m = len(n) - at;
    // SAFETY: `m` entries in use, and room for as many.
    unsafe {
        if is_leaf(n) {
            core::ptr::copy_nonoverlapping(item(n, at, es), item(to, 0, es), m * es);
        } else {
            core::ptr::copy_nonoverlapping(kid(n, at), kid(to, 0), m);
            core::ptr::copy_nonoverlapping(sep(n, at, es), sep(to, 0, es), m * es);
        }
    }
    node_mut(to).len = m as u16;
    node_mut(n).len = at as u16;
}

/// [`put`] in a full node, whose second half goes to a new node after it: gives
/// that. When the entry goes `past` all there are in the heap, the new node
/// has it alone, so rising pushes leave full nodes.
fn split(n: *mut u8, at: usize, new: *mut u8, e: *const u8, es: usize, past: bool) -> *mut u8 {
    let level = node(n).level;
    let r = make(level, full(level, es), es, count::marked(n));
    if past {
        put(r, 0, new, e, es);
        return r;
    }
    let half = len(n) / 2;
    move_tail(n, half, r, es);
    if at <= half {
        put(n, at, new, e, es);
    } else {
        put(r, at - half, new, e, es);
    }
    r
}

/// The leaf that place `at` in the heap of `root` names and the index of an
/// item in it, `at` moved on by one item, or past the leaf when `leaves`;
/// `None` at the end.
#[inline(always)]
fn step(root: *mut u8, at: &mut Place, leaves: bool) -> Option<(*mut u8, usize)> {
    if root.is_null() {
        return None;
    }
    let (mut n, mut found) = (root, None);
    // The lowest level that has an entry after the one on the way.
    let mut more = None;
    for (l, i) in at.iter().enumerate() {
        let i = usize::from(*i);
        if i >= len(n) {
            return None;
        }
        let leaf = is_leaf(n);
        if i + 1 < len(n) && !(leaf && leaves) {
            more = Some(l);
        }
        if leaf {
            found = Some((n, i));
            break;
        }
        n = child(n, i);
    }
    match more {
        Some(l) => {
            let mut below = at.iter_mut().skip(l);
            if let Some(i) = below.next() {
                *i += 1;
            }
            below.for_each(|i| *i = 0);
        }
        None => *at = [ENDED; DEPTH],
    }
    found
}

/// The leaves of heap `h`, in order.
fn leaves(h: *mut u8) -> impl Iterator<Item = *mut u8> {
    let (root, mut at) = (head(h).root, [0; DEPTH]);
    core::iter::from_fn(move || step(root, &mut at, true).map(|(n, _)| n))
}

/// The items of heap `h`, in order.
fn items(h: *mut u8, es: usize) -> impl Iterator<Item = *mut u8> {
    leaves(h).flat_map(move |n| (0..len(n)).map(move |i| item(n, i, es)))
}

fn size(es: i64) -> usize {
    es.max(0) as usize
}

/// `Heap.from` (LNK-14): a heap of the items of list `l`, each retained,
/// equal ones in the order of the list; empty when `cmp` trapped, for the
/// caller to raise. Its nodes are full, but the last of each level.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_from(l: *mut u8, d: *const Desc) -> *mut u8 {
    // SAFETY: the emitted code passes a live descriptor.
    let d = unsafe { &*d };
    let es = esize(d);
    let mut ranks = sorted(l, d);
    if crate::unwind::pending() {
        ranks.truncate(0);
    }
    let total = ranks.as_slice().len();
    let mut nodes: Grow<*mut u8> = Grow::new();
    let most = full(0, es);
    let cap = if total < most { lone(total, es) } else { most };
    for run in ranks.as_slice().chunks(most) {
        let n = make(0, cap, es, false);
        node_mut(n).len = run.len() as u16;
        for (i, &k) in run.iter().enumerate() {
            let e = item(n, i, es);
            copy(list::at(l, es, k), e, es);
            if let Some(r) = d.retain {
                r(e);
            }
        }
        nodes.push(n);
    }
    ranks.free();
    let mut level = 0;
    while nodes.as_slice().len() > 1 {
        level += 1;
        let mut above: Grow<*mut u8> = Grow::new();
        let cap = full(level, es);
        for run in nodes.as_slice().chunks(cap) {
            let n = make(level, cap, es, false);
            node_mut(n).len = run.len() as u16;
            for (i, &c) in run.iter().enumerate() {
                // SAFETY: a child's cell in the node's room.
                unsafe { kid(n, i).write(c) };
                copy(first(c, es), sep(n, i, es), es);
            }
            above.push(n);
        }
        nodes.free();
        nodes = above;
    }
    let root = nodes.as_slice().first().copied().unwrap_or(null_mut());
    nodes.free();
    new_tree(root, total as i64)
}

/// `Heap.push` on the heap in `slot`: item `e`, owned, after its equals. The
/// search comes first: when its `cmp` trapped, the heap is left as it was and
/// `e` is released (LNK-15).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_push(slot: *mut *mut u8, d: *const Desc, e: *const u8) {
    // SAFETY: the emitted code passes a live descriptor and slot.
    let (d, h) = (unsafe { &*d }, unsafe { *slot });
    let es = esize(d);
    // At each level, root first, the node and the index of the child on the
    // way, or in the leaf the index the item takes.
    let mut path = [(null_mut::<u8>(), 0usize); DEPTH];
    let mut levels = 0;
    // Whether the way goes along the back of the heap.
    let mut back = true;
    let mut n = head(h).root;
    for (_, at) in &mut path {
        if n.is_null() {
            break;
        }
        levels += 1;
        let len = len(n);
        if is_leaf(n) {
            *at = upper(item(n, 0, es), len, es, d, e);
            break;
        }
        *at = upper(sep(n, 1, es), len - 1, es, d, e);
        back &= *at + 1 == len;
        n = child(n, *at);
    }
    if crate::unwind::pending() {
        release(d, e);
        return;
    }

    let h = unique(slot);
    let marked = count::marked(h);
    if marked && !crate::races::seeded(b"unmarked-into") {
        // Stored into marked storage, the item is marked (GT-7).
        count::cross(true, || release(d, e));
    }
    let hh = head_mut(h);
    hh.len += 1;
    if hh.root.is_null() {
        hh.root = make(0, lone(1, es), es, marked);
        put(hh.root, 0, null_mut(), e, es);
        return;
    }
    let path = path.get_mut(..levels).unwrap_or_default();
    let mut link = &raw mut hh.root;
    for (n, at) in path.iter_mut() {
        // SAFETY: the root's place, or a child's in a node just made writable.
        unsafe {
            *n = writable(*link, d, marked);
            link.write(*n);
        }
        if !is_leaf(*n) {
            link = kid(*n, *at);
        }
    }

    // Up from the leaf: what each level gets, a new node with the first item
    // below it. `key` can point into that node: nothing writes there again.
    let (mut new, mut key) = (null_mut(), e);
    for &mut (n, at) in path.iter_mut().rev() {
        let leaf = is_leaf(n);
        // A new child goes after the one that split.
        let at = if leaf { at } else { at + 1 };
        let (len, cap) = (len(n), usize::from(node(n).cap));
        if len < cap {
            put(n, at, new, key, es);
            return;
        }
        if leaf && cap < full(0, es) {
            // Only the root is a leaf this small.
            let larger = make(0, lone(cap + 1, es), es, marked);
            move_tail(n, 0, larger, es);
            count::free_obj(n);
            put(larger, at, new, key, es);
            hh.root = larger;
            return;
        }
        new = split(n, at, new, key, es, back && at == len);
        key = first(new, es);
    }
    let old = hh.root;
    let level = node(old).level + 1;
    let top = make(level, full(level, es), es, marked);
    // The separator of a first child is never read, but it is copied.
    put(top, 0, old, key, es);
    put(top, 1, new, key, es);
    hh.root = top;
}

/// `Heap.pop` on the heap in `slot`: its first item moved to `out`; false and
/// nothing copied when it has none. It compares nothing.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_pop(slot: *mut *mut u8, d: *const Desc, out: *mut u8) -> bool {
    // SAFETY: the emitted code passes a live descriptor and slot.
    let (d, h) = (unsafe { &*d }, unsafe { *slot });
    if head(h).len <= 0 {
        return false;
    }
    let es = esize(d);
    let h = unique(slot);
    let marked = count::marked(h);
    let hh = head_mut(h);
    hh.len -= 1;
    let mut path = [null_mut::<u8>(); DEPTH];
    let mut levels = 0;
    let mut link = &raw mut hh.root;
    for n in &mut path {
        // SAFETY: the root's place, or a child's in a node just made writable.
        unsafe {
            *n = writable(*link, d, marked);
            link.write(*n);
        }
        levels += 1;
        if is_leaf(*n) {
            copy(item(*n, 0, es), out, es);
            break;
        }
        link = kid(*n, 0);
    }
    // The first entry goes: the item, then each child left with nothing.
    let mut empty = true;
    for &n in path.iter().take(levels).rev() {
        let nn = node_mut(n);
        nn.start += 1;
        nn.len -= 1;
        if nn.len > 0 {
            empty = false;
            break;
        }
        // Writable, so this owner's alone; its entries moved out.
        count::free_obj(n);
    }
    if empty {
        hh.root = null_mut();
        return true;
    }
    let mut root = hh.root;
    while !is_leaf(root) && len(root) == 1 {
        // The first one is, but a child that is off the way of the item may
        // be another heap's too.
        root = writable(root, d, marked);
        let only = child(root, 0);
        count::free_obj(root);
        root = only;
    }
    hh.root = root;
    true
}

/// The first item of heap `h`, or null when it has none.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_peek(h: *mut u8, es: i64) -> *mut u8 {
    let mut n = head(h).root;
    if n.is_null() {
        return n;
    }
    while !is_leaf(n) {
        n = child(n, 0);
    }
    item(n, 0, size(es))
}

/// The item of heap `h` at `at`, which moves on, or null at the end. A walk
/// starts with a zeroed place, and nobody changes the heap before it is over.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_next(h: *mut u8, es: i64, at: *mut Place) -> *mut u8 {
    // SAFETY: the emitted code passes its walk's place.
    let at = unsafe { &mut *at };
    match step(head(h).root, at, false) {
        Some((n, i)) => item(n, i, size(es)),
        None => null_mut(),
    }
}

/// A new `List` of the bits of each item of heap `h`, in order, none retained.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_list(h: *mut u8, es: i64) -> *mut u8 {
    let es = size(es);
    let total = head(h).len.max(0) as usize;
    let out = list::new(total, es);
    let mut done = 0;
    for n in leaves(h) {
        // SAFETY: the list has room for every item of the heap.
        unsafe {
            core::ptr::copy_nonoverlapping(item(n, 0, es), list::at(out, es, done), len(n) * es);
        }
        done += len(n);
    }
    list::set_len(out, done);
    out
}

/// Whether heaps `a` and `b` hold equal items, by `eq`, in order (LNK-12).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_eq(
    a: *mut u8,
    b: *mut u8,
    es: i64,
    eq: extern "C" fn(*const u8, *const u8) -> bool,
) -> bool {
    let es = size(es);
    head(a).len == head(b).len && items(a, es).zip(items(b, es)).all(|(x, y)| eq(x, y))
}

/// The hash `acc` with the length of heap `h` and each item, hashed by `hash`,
/// added in order. One for two heaps that [`agl_rt_heap_eq`] calls equal.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_hash(h: *mut u8, es: i64, acc: u64, seed: u64, hash: Hash) -> u64 {
    let acc = mix(acc, head(h).len.cast_unsigned());
    items(h, size(es)).fold(acc, |acc, e| mix(acc, hash(e, seed)))
}

/// What the drop of heap node `n` does, but for the free: releases its items
/// by `release`, or its children, whose drop is `drop`. A crossing walk
/// ([`count::cross`]) marks them so too.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_heap_visit(n: *mut u8, es: i64, release: Retain, drop: Retain) {
    visit(n, size(es), release, drop);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::in_turns;
    use core::sync::atomic::AtomicPtr;
    use std::cell::RefCell;

    /// An item of `N` words: its key, its number, a counted box, and nothing
    /// more. A node has room for 20 items or 15 children at 3 words, for 8 of
    /// each at 8 words and up.
    type Item<const N: usize> = [i64; N];

    extern "C" fn by_key(_: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: an item starts with its key.
        let (a, b) = unsafe { (*a.cast::<i64>(), *b.cast::<i64>()) };
        a.cmp(&b) as i32
    }

    /// An order that breaks every law, but answers a question as before.
    extern "C" fn by_whim(_: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: an item is its key and its number at least.
        let [a, b] = [a, b].map(|p| unsafe { *p.cast::<[u64; 2]>() });
        (mix(mix(a[0], a[1]), mix(b[0], b[1])) % 3) as i32 - 1
    }

    /// [`by_key`], with a trap when it meets the key 99.
    extern "C" fn by_key_trapping(ctx: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: as in `by_key`.
        if unsafe { *a.cast::<i64>() == 99 || *b.cast::<i64>() == 99 } {
            crate::unwind::put_pending(true);
            return 0;
        }
        by_key(ctx, a, b)
    }

    /// A counted box with one owner.
    fn boxed() -> *mut u8 {
        let p = count::new_obj(8);
        // SAFETY: `p` holds a count.
        unsafe { p.cast::<i64>().write(1) };
        p
    }

    /// The box of the item at `e`.
    fn box_of(e: *const u8) -> *mut u8 {
        // SAFETY: the third word of an item is its box.
        unsafe { e.cast::<*mut u8>().add(2).read() }
    }

    extern "C" fn retain_box(e: *mut u8) {
        count::retain(box_of(e));
    }

    extern "C" fn release_box(e: *mut u8) {
        count::release(box_of(e), None);
    }

    fn desc<const N: usize>(cmp: list::Cmp) -> Desc {
        let es = size_of::<Item<N>>() as i64;
        Desc {
            esize: es,
            voff: es,
            cmp,
            ctx: null_mut(),
            retain: Some(retain_box),
            release_key: Some(release_box),
            release_val: None,
        }
    }

    /// Drops an owner of heap `h` of `Item<N>`, as an emitted drop does.
    fn drop_heap<const N: usize>(h: *mut u8) {
        extern "C" fn drop_node<const N: usize>(n: *mut u8) {
            let es = size_of::<Item<N>>() as i64;
            agl_rt_heap_visit(n, es, Some(release_box), Some(drop_node::<N>));
        }
        extern "C" fn drop_head<const N: usize>(h: *mut u8) {
            count::release(head(h).root, Some(drop_node::<N>));
        }
        count::release(h, Some(drop_head::<N>));
    }

    fn new_item<const N: usize>(key: i64, number: i64) -> Item<N> {
        let mut x = [0; N];
        x[..3].copy_from_slice(&[key, number, boxed() as i64]);
        x
    }

    fn push<const N: usize>(h: &mut *mut u8, d: &Desc, key: i64, number: i64) {
        agl_rt_heap_push(h, d, new_item::<N>(key, number).as_ptr().cast());
    }

    fn pop<const N: usize>(h: &mut *mut u8, d: &Desc) -> Option<(i64, i64)> {
        let mut out: Item<N> = [0; N];
        agl_rt_heap_pop(h, d, out.as_mut_ptr().cast()).then(|| {
            release_box(out.as_mut_ptr().cast());
            (out[0], out[1])
        })
    }

    /// `Heap.from` of items with these keys and numbers.
    fn from<const N: usize>(d: &Desc, xs: &[(i64, i64)]) -> *mut u8 {
        let es = size_of::<Item<N>>();
        let l = list::new(xs.len(), es);
        for (i, &(k, n)) in xs.iter().enumerate() {
            // SAFETY: the list has room for `xs`.
            unsafe { list::at(l, es, i).cast::<Item<N>>().write(new_item(k, n)) };
        }
        list::set_len(l, xs.len());
        let h = agl_rt_heap_from(l, d);
        (0..xs.len()).for_each(|i| release_box(list::at(l, es, i)));
        count::release(l, None);
        h
    }

    /// The keys and the numbers of the items of heap `h`, by a walk.
    fn walked<const N: usize>(h: *mut u8) -> Vec<(i64, i64)> {
        let es = size_of::<Item<N>>() as i64;
        let mut at = [0; DEPTH];
        let next = || {
            let e = agl_rt_heap_next(h, es, &mut at);
            // SAFETY: an item starts with its key and its number.
            (!e.is_null()).then(|| unsafe { *e.cast::<(i64, i64)>() })
        };
        std::iter::from_fn(next).collect()
    }

    /// Every node of heap `h`.
    fn nodes(h: *mut u8) -> Vec<*mut u8> {
        let mut out = Vec::new();
        let mut todo = vec![head(h).root];
        while let Some(n) = todo.pop() {
            if !n.is_null() {
                out.push(n);
                if !is_leaf(n) {
                    todo.extend((0..len(n)).map(|i| child(n, i)));
                }
            }
        }
        out
    }

    /// Checks the shape below `n`, which is on the way to the first item or to
    /// the last or not, and gives the bits of the first item there.
    fn check_node<const N: usize>(n: *mut u8, front: bool, back: bool, root: bool) -> Item<N> {
        let es = size_of::<Item<N>>();
        let nn = node(n);
        let (len, cap) = (len(n), usize::from(nn.cap));
        assert!(len >= 1 && usize::from(nn.start) + len <= cap);
        if !(root && is_leaf(n)) {
            assert_eq!(cap, full(nn.level, es));
        }
        assert!(front || back || len >= cap / 2, "{len} of {cap} in use");
        // SAFETY: `Item<N>`s in the node's room.
        let read = |p: *mut u8| unsafe { p.cast::<Item<N>>().read() };
        if is_leaf(n) {
            return read(item(n, 0, es));
        }
        assert!(!root || len >= 2, "a root with one child");
        let mut first = None;
        for i in 0..len {
            let c = child(n, i);
            assert_eq!(node(c).level + 1, nn.level);
            let below = check_node::<N>(c, front && i == 0, back && i + 1 == len, false);
            if i > 0 {
                assert_eq!(read(sep(n, i, es)), below, "separator {i}");
            }
            first = first.or(Some(below));
        }
        first.unwrap()
    }

    /// Checks heap `h`, whose items are `want`: its shape, its length, its
    /// marks, and what each way to read it gives.
    fn check<const N: usize>(h: *mut u8, want: &[(i64, i64)]) {
        let es = size_of::<Item<N>>();
        let root = head(h).root;
        assert_eq!(root.is_null(), want.is_empty());
        assert_eq!(head(h).len, want.len() as i64);
        if !root.is_null() {
            check_node::<N>(root, true, true, true);
        }
        assert_eq!(walked::<N>(h), want);
        // SAFETY: an item starts with its key and its number.
        let pair = |e: *mut u8| unsafe { *e.cast::<(i64, i64)>() };
        assert!(items(h, es).map(pair).eq(want.iter().copied()));
        let peeked = agl_rt_heap_peek(h, es as i64);
        let peeked = (!peeked.is_null()).then(|| pair(peeked));
        assert_eq!(peeked, want.first().copied());
        // Everything that marked storage reaches is marked (GT-7).
        assert!(!count::marked(h) || root.is_null() || count::marked(root));
        for n in nodes(h).into_iter().filter(|n| count::marked(*n)) {
            let below = (0..len(n)).map(|i| {
                if is_leaf(n) {
                    box_of(item(n, i, es))
                } else {
                    child(n, i)
                }
            });
            assert!(below.into_iter().all(count::marked));
        }
    }

    /// How many levels heap `h` has above its leaves.
    fn levels(h: *mut u8) -> u32 {
        let root = head(h).root;
        if root.is_null() {
            0
        } else {
            node(root).level.into()
        }
    }

    /// Heap `h`, which never had more than `most` items, is no deeper than the
    /// least fill of its nodes allows. A long one that shrank may still have
    /// the depth it had, so its length now is no bound.
    fn check_depth(h: *mut u8, most: usize) {
        let levels = levels(h);
        assert!(4usize.pow(levels) <= most.max(1), "{levels} for {most}");
    }

    /// Numbers below the `n` it is asked for, the same in every run.
    fn random(mut seed: u64) -> impl FnMut(u64) -> u64 {
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        }
    }

    /// Random changes of a few heaps that share nodes, each beside a list of
    /// what it should hold, which `place` puts an item of a key into, given
    /// the walk of the heap it was pushed to.
    fn changes<const N: usize>(
        d: &Desc,
        keys: u64,
        sorted: impl Fn(&mut Vec<(i64, i64)>),
        place: impl Fn(&[(i64, i64)], &[(i64, i64)], (i64, i64)) -> usize,
    ) {
        let live = count::stats()[0];
        let mut rnd = random(0x9e37_79b9_7f4a_7c15 ^ N as u64);
        // Each heap, what it should hold, and the most it ever held.
        type Known = (*mut u8, Vec<(i64, i64)>, usize);
        let mut heaps: Vec<Known> = vec![(from::<N>(d, &[]), Vec::new(), 0)];
        let mut deepest = 0;
        for step in 0..12_000i64 {
            let i = rnd(heaps.len() as u64) as usize;
            // Long runs that mostly push, then long ones that mostly pop.
            let pushes = if step / 1_500 % 2 == 0 { 16 } else { 5 };
            match rnd(400) {
                0..=3 if heaps.len() < 6 => {
                    count::retain(heaps[i].0);
                    let copy = heaps[i].clone();
                    heaps.push(copy);
                }
                4..=5 if heaps.len() > 1 => drop_heap::<N>(heaps.swap_remove(i).0),
                6..=7 => {
                    let mut xs: Vec<(i64, i64)> = (0..rnd(700) as i64)
                        .map(|n| (rnd(keys) as i64, step * 1_000 + n))
                        .collect();
                    drop_heap::<N>(heaps[i].0);
                    heaps[i].0 = from::<N>(d, &xs);
                    sorted(&mut xs);
                    heaps[i].2 = xs.len();
                    heaps[i].1 = xs;
                }
                // It crosses to another task, and back or not.
                8 => count::cross(true, || drop_heap::<N>(heaps[i].0)),
                n if n % 20 < pushes => {
                    let (h, want, _) = &mut heaps[i];
                    let x = (rnd(keys) as i64, step * 1_000);
                    push::<N>(h, d, x.0, x.1);
                    let at = place(want, &walked::<N>(*h), x);
                    want.insert(at, x);
                    heaps[i].2 = heaps[i].2.max(heaps[i].1.len());
                }
                _ => {
                    let (h, want, _) = &mut heaps[i];
                    let first = (!want.is_empty()).then(|| want.remove(0));
                    assert_eq!(pop::<N>(h, d), first);
                }
            }
            if step % 40 == 0 {
                for (h, want, most) in &heaps {
                    check::<N>(*h, want);
                    check_depth(*h, *most);
                    deepest = deepest.max(levels(*h));
                }
            }
        }
        assert!(deepest >= 2, "only {deepest} levels above the leaves");
        for (h, want, _) in heaps {
            check::<N>(h, &want);
            drop_heap::<N>(h);
        }
        assert_eq!(count::stats()[0], live);
    }

    /// Pops leave room at the front of nodes, which pushes use again: a heap
    /// that stays as long as it is gets no deeper.
    #[test]
    fn a_heap_of_a_steady_length_stays_shallow() {
        let _g = count::serial();
        let d = desc::<8>(by_key);
        let mut rnd = random(0x2545_f491_4f6c_dd1d);
        let mut h = from::<8>(&d, &[]);
        (0..100).for_each(|n| push::<8>(&mut h, &d, rnd(1_000) as i64, n));
        for n in 0..50_000 {
            let (now, _) = pop::<8>(&mut h, &d).unwrap();
            // Mostly close to the front, as a queue of times is.
            let after = rnd(if n % 4 == 0 { 1_000 } else { 20 }) as i64;
            push::<8>(&mut h, &d, now + after, n);
            check_depth(h, 100);
        }
        check::<8>(h, &walked::<8>(h));
        drop_heap::<8>(h);
    }

    #[test]
    fn random_changes_keep_every_heap_in_order_and_apart_from_its_copies() {
        let _g = count::serial();
        fn run<const N: usize>(keys: u64) {
            changes::<N>(
                &desc::<N>(by_key),
                keys,
                // Stable: equal items stay as pushed.
                |xs| xs.sort_by_key(|x| x.0),
                |want, _, x| want.iter().filter(|w| w.0 <= x.0).count(),
            );
        }
        // With long runs of equal items, and with few.
        run::<3>(7);
        run::<3>(100_000);
        run::<8>(7);
        run::<8>(100_000);
        run::<38>(50);
    }

    #[test]
    fn an_order_that_breaks_the_laws_loses_no_item() {
        let _g = count::serial();
        fn run<const N: usize>() {
            let d = desc::<N>(by_whim);
            changes::<N>(
                &d,
                100_000,
                |xs| {
                    let h = from::<N>(&d, xs);
                    let mut left = walked::<N>(h);
                    drop_heap::<N>(h);
                    std::mem::swap(xs, &mut left);
                    left.sort_unstable();
                    let mut all = xs.clone();
                    all.sort_unstable();
                    assert_eq!(all, left);
                },
                // Wherever it went, nothing else moved: `check` sees that.
                |_, now, x| now.iter().position(|w| *w == x).unwrap(),
            );
        }
        run::<3>();
        run::<8>();
    }

    std::thread_local! {
        static CALLS: RefCell<Vec<(i64, i64)>> = const { RefCell::new(Vec::new()) };
    }

    /// [`by_key`], noting each pair of keys it is asked about.
    extern "C" fn by_key_logged(ctx: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: as in `by_key`.
        let pair = unsafe { (*a.cast::<i64>(), *b.cast::<i64>()) };
        CALLS.with(|c| c.borrow_mut().push(pair));
        by_key(ctx, a, b)
    }

    /// `agl-interp`'s `order.rs` has the same list for `from`: a `cmp` sees
    /// the same pairs in the same order in both. A push goes down the heap, so
    /// its pairs are the heap's own (BK-116).
    #[test]
    fn a_heap_compares_the_pairs_of_a_sort_then_those_on_the_way_down() {
        let _g = count::serial();
        let d = desc::<3>(by_key_logged);
        let mut h = from::<3>(&d, &[(5, 0), (3, 1), (5, 2), (1, 3), (4, 4), (5, 5)]);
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
        for k in [5, 4, 0] {
            push::<3>(&mut h, &d, k, 9);
        }
        assert_eq!(
            CALLS.take(),
            [
                (4, 5),
                (5, 5),
                (5, 5),
                (5, 4),
                (3, 4),
                (4, 4),
                (4, 0),
                (3, 0),
                (1, 0),
            ]
        );
        // Equal keys in the order of the list, then as pushed.
        let left: Vec<_> = std::iter::from_fn(|| pop::<3>(&mut h, &d)).collect();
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
        drop_heap::<3>(h);
    }

    #[test]
    fn a_trapping_compare_leaves_the_heap_as_it_was() {
        let _g = count::serial();
        let live = count::stats()[0];
        let d = desc::<8>(by_key_trapping);
        // Three levels, with the item that traps at the top of the way to it,
        // in the middle, and at the bottom: keys 90 to 98 go past it.
        for at in [64, 8, 5] {
            let mut xs: Vec<(i64, i64)> = (0..130).map(|n| (n - 200, n)).collect();
            let mut h = from::<8>(&d, &xs);
            for x in &mut xs[at..] {
                x.0 += 1_000;
            }
            for (e, x) in items(h, 64).zip(&xs) {
                // SAFETY: an item starts with its key.
                unsafe { *e.cast::<i64>() = x.0 };
            }
            // SAFETY: as above.
            unsafe { *items(h, 64).nth(at).unwrap().cast::<i64>() = 99 };
            xs[at].0 = 99;
            for n in nodes(h).into_iter().filter(|n| !is_leaf(*n)) {
                for i in 0..len(n) {
                    let mut c = child(n, i);
                    while !is_leaf(c) {
                        c = child(c, 0);
                    }
                    copy(item(c, 0, 64), sep(n, i, 64), 64);
                }
            }
            check::<8>(h, &xs);
            let state = |h: *mut u8| (h, nodes(h), count::owners(h), count::stats()[0]);
            let before = state(h);
            push::<8>(&mut h, &d, 95, 0);
            assert!(crate::unwind::pending(), "{at}");
            crate::unwind::put_pending(false);
            assert_eq!(state(h), before, "the item given is released");
            check::<8>(h, &xs);
            drop_heap::<8>(h);
        }

        let made = from::<8>(&d, &[(99, 0), (5, 1)]);
        assert!(crate::unwind::pending());
        crate::unwind::put_pending(false);
        check::<8>(made, &[]);
        drop_heap::<8>(made);
        assert_eq!(count::stats()[0], live);
    }

    /// The way to the last item of 65 has one child at each level below the
    /// root, and a copy of the heap owns it too when a pop leaves the root
    /// with it alone.
    #[test]
    fn a_shared_child_with_one_child_is_copied_when_it_would_be_the_root() {
        let _g = count::serial();
        let live = count::stats()[0];
        let d = desc::<8>(by_key);
        for marked in [false, true] {
            let mut h = from::<8>(&d, &[]);
            let all: Vec<(i64, i64)> = (0..65).map(|n| (n, n)).collect();
            all.iter().for_each(|x| push::<8>(&mut h, &d, x.0, x.1));
            let root = head(h).root;
            assert_eq!((node(root).level, len(root)), (2, 2));
            assert_eq!(len(child(root, 1)), 1);
            if marked {
                count::cross(true, || drop_heap::<8>(h));
            }
            count::retain(h);
            let kept = h;
            for x in &all[..64] {
                assert_eq!(pop::<8>(&mut h, &d), Some(*x));
            }
            check::<8>(h, &all[64..]);
            check::<8>(kept, &all);
            assert_eq!(head(kept).root, root);
            assert_eq!(count::owners(child(root, 1)), 1);
            drop_heap::<8>(kept);
            check::<8>(h, &all[64..]);
            drop_heap::<8>(h);
        }
        assert_eq!(count::stats()[0], live);
    }

    #[test]
    fn a_change_of_a_marked_heap_marks_the_nodes_and_items_it_makes() {
        let _g = count::serial();
        let d = desc::<8>(by_key);
        let mut slots = [from::<8>(&d, &[]), from::<8>(&d, &[])];
        let marked = slots[0];
        word(marked).fetch_or(count::SHARED, Ordering::Relaxed);
        for h in &mut slots {
            (0..200).for_each(|n| push::<8>(h, &d, n * 37 % 200, n));
            (0..50).for_each(|_| assert!(pop::<8>(h, &d).is_some()));
        }
        assert_eq!(slots[0], marked, "one owner: written in place");
        for (h, want) in slots.into_iter().zip([true, false]) {
            check::<8>(h, &walked::<8>(h));
            let boxes = items(h, 64).map(|e| box_of(e));
            for p in nodes(h).into_iter().chain(boxes) {
                assert_eq!((count::marked(p), count::owners(p)), (want, 1));
            }
            drop_heap::<8>(h);
        }
    }

    #[test]
    fn a_change_of_a_heap_that_shared_marked_nodes_leaves_none_reaching_an_unmarked_one() {
        let _g = count::serial();
        let live = count::stats()[0];
        let d = desc::<8>(by_key);
        // Whether the heap crossed whole, before its copy was changed, or with
        // the changed copy, one owner each: then both headers stay unmarked.
        for before in [true, false] {
            // Pushes at the front, in the middle and at the back, and pops
            // enough that the root gives way.
            let changes: [(&[i64], usize); 4] = [(&[5], 0), (&[655], 0), (&[9_000], 0), (&[], 149)];
            for (pushes, pops) in changes {
                let mut m = from::<8>(&d, &[]);
                (0..150).for_each(|n| push::<8>(&mut m, &d, n * 10, n));
                if before {
                    count::cross(true, || drop_heap::<8>(m));
                }
                count::retain(m);
                let mut t = m;
                push::<8>(&mut t, &d, 1, 0);
                if !before {
                    count::cross(false, || {
                        drop_heap::<8>(m);
                        drop_heap::<8>(t);
                    });
                }
                assert!(!count::marked(t) && nodes(t).iter().any(|n| count::marked(*n)));
                drop_heap::<8>(m);
                for &k in pushes {
                    for n in 0..20 {
                        push::<8>(&mut t, &d, k, n);
                        check::<8>(t, &walked::<8>(t));
                    }
                }
                for _ in 0..pops {
                    assert!(pop::<8>(&mut t, &d).is_some());
                    check::<8>(t, &walked::<8>(t));
                }
                drop_heap::<8>(t);
            }
        }
        assert_eq!(count::stats()[0], live);
    }

    /// Each finds the nodes shared and copies them, so the one that lets go
    /// last releases what they hold.
    #[test]
    fn two_threads_that_each_copy_a_shared_heap_leave_nothing_of_it() {
        let g = count::serial();
        let live = count::stats()[0];
        // What each does to the heap of 0 to 1,490 they share, and the length after.
        type Change = fn(&mut *mut u8, &Desc);
        let changes: [(Change, i64); 3] = [
            (|h, d| push::<8>(h, d, 5, 0), 151),
            (|h, d| (0..9).for_each(|n| push::<8>(h, d, 1_500, n)), 159),
            (
                |h, d| (0..149).for_each(|_| assert!(pop::<8>(h, d).is_some())),
                1,
            ),
        ];
        for (change, want) in changes {
            let d = desc::<8>(by_key);
            let mut h = from::<8>(&d, &[]);
            (0..150).for_each(|n| push::<8>(&mut h, &d, n * 10, n));
            count::cross(true, || drop_heap::<8>(h));
            count::retain(h);
            let slots = [AtomicPtr::new(h), AtomicPtr::new(h)];
            in_turns(|me| {
                let _held = g.lent();
                let mut h = slots[me].load(Ordering::Relaxed);
                change(&mut h, &desc::<8>(by_key));
                slots[me].store(h, Ordering::Relaxed);
            });
            for h in slots {
                let h = h.into_inner();
                assert_eq!(head(h).len, want);
                check::<8>(h, &walked::<8>(h));
                drop_heap::<8>(h);
            }
            assert_eq!(count::stats()[0], live, "a change to {want} items");
        }
    }

    extern "C" fn same_key(a: *const u8, b: *const u8) -> bool {
        by_key(null_mut(), a, b) == 0
    }

    extern "C" fn hash_key(e: *const u8, seed: u64) -> u64 {
        // SAFETY: as in `by_key`.
        mix(seed, unsafe { *e.cast::<u64>() })
    }

    #[test]
    fn heaps_of_the_same_items_are_equal_and_hash_and_list_alike_in_any_shape() {
        let _g = count::serial();
        let d = desc::<3>(by_key);
        for n in [1, 20, 21, 150, 1_000] {
            let rising: Vec<(i64, i64)> = (0..n).map(|k| (k, 0)).collect();
            let made = from::<3>(&d, &rising);
            let mut pushed = from::<3>(&d, &[]);
            (0..n).for_each(|k| push::<3>(&mut pushed, &d, k * 1_009 % n, 0));
            let larger: Vec<(i64, i64)> = (-n..n).map(|k| (k, 0)).collect();
            let mut popped = from::<3>(&d, &larger);
            (0..n).for_each(|_| assert!(pop::<3>(&mut popped, &d).is_some()));
            let hash = |h| agl_rt_heap_hash(h, 24, 7, 11, hash_key);
            // The hash of the storage a `Heap` had before.
            let l = agl_rt_heap_list(made, 24);
            let tree = crate::tree::agl_rt_sorted_from(l, &d);
            let want = crate::tree::agl_rt_tree_hash(tree, 7, 11, hash_key, None, 24);
            for h in [made, pushed, popped] {
                check::<3>(h, &rising);
                assert!(agl_rt_heap_eq(made, h, 24, same_key));
                assert_eq!(hash(h), want);
                let l = agl_rt_heap_list(h, 24);
                assert_eq!(list::len(l) as i64, n);
                for k in 0..n {
                    // SAFETY: the list has `n` items.
                    assert_eq!(unsafe { *list::at(l, 24, k as usize).cast::<i64>() }, k);
                }
                count::release(l, None);
            }
            // One item more, one less, and the last another.
            let mut other = popped;
            count::retain(popped);
            push::<3>(&mut other, &d, n, 0);
            assert!(!agl_rt_heap_eq(made, other, 24, same_key));
            assert!(pop::<3>(&mut other, &d).is_some());
            assert!(!agl_rt_heap_eq(made, other, 24, same_key));
            assert_ne!(hash(other), want);
            for h in [made, pushed, popped, other] {
                drop_heap::<3>(h);
            }
        }
    }

    #[test]
    fn items_of_no_size_are_counted() {
        extern "C" fn equal(_: *mut u8, _: *const u8, _: *const u8) -> i32 {
            0
        }
        let _g = count::serial();
        let d = Desc {
            esize: 0,
            voff: 0,
            cmp: equal,
            ctx: null_mut(),
            retain: None,
            release_key: None,
            release_val: None,
        };
        let l = list::new(700, 0);
        list::set_len(l, 700);
        let mut h = agl_rt_heap_from(l, &d);
        let e = [0u8; 1];
        (0..70_000).for_each(|_| agl_rt_heap_push(&mut h, &d, e.as_ptr()));
        assert_eq!(leaves(h).map(len).sum::<usize>(), 70_700);
        assert!(node(head(h).root).level >= 2);
        let mut out = [0u8; 1];
        let popped = std::iter::repeat_with(|| agl_rt_heap_pop(&mut h, &d, out.as_mut_ptr()));
        assert_eq!(popped.take_while(|p| *p).count(), 70_700);
        assert!(head(h).root.is_null());
    }

    /// A lone leaf is no larger than its items need, twice the size each time
    /// it grows, and the same however it was made.
    #[test]
    fn a_leaf_alone_grows_from_one_small_block_to_a_full_one() {
        let caps = |es: usize| {
            let mut caps: Vec<usize> = (1..=full(0, es)).map(|n| lone(n, es)).collect();
            caps.dedup();
            caps
        };
        assert_eq!(caps(8), [6, 14, 30, 62]);
        assert_eq!(caps(16), [3, 7, 15, 31]);
        assert_eq!(caps(1), [48, 112, 240, 255]);
        assert_eq!(caps(304), [1, 3, 6, 8]);
        assert_eq!(caps(0), [255]);
        assert_eq!((full(1, 8), full(1, 16), full(1, 64)), (31, 20, 8));
    }
}
