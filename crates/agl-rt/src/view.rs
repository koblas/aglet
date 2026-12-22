//! The narrowed capabilities `Fs.dir`, `Fs.read_only` and `Net.only` make
//! (designs 782 and 791; design 926, Part E).
//!
//! A view is a scope of its own, a plain child of the receiver's with no
//! deadline, so cancellation walks through it to the receiver and never
//! writes into it. The capability is a pointer to that scope, whose
//! [`Narrow`] tag says that a [`View`] of that kind starts there; a scope
//! made under a view is not narrowed, as `agl run`'s `Cap::of_in` gives it
//! none.
//!
//! The running task lists its views, newest first. No capability leaves
//! its task, and one leaves a loop's pass only by a `return`, and a
//! function only as its result, so the emitted code notes the list's
//! depth on entry to either and frees back to it. Nothing opened through
//! a view points at it: a reader, a writer, a listener and a connection
//! wait in the scope their caller runs in.

use crate::sched::run::{Narrow, Scope, views};
use crate::{Str, count, sys};
use core::mem::{align_of, size_of};

/// One object: the view, then the bytes and strings `sees` points at.
#[repr(C)]
pub(crate) struct View {
    /// First: the capability points here.
    scope: Scope,
    /// The view the task made before it, and how many it has with this one.
    below: *mut View,
    depth: i64,
    sees: Sees,
}

/// What a view narrows its capability to.
enum Sees {
    /// The view's root, `None` above the world's (`sim::fs` `Lens`), or
    /// under the real `Io` its encoded place; and whether it may not write.
    Fs { root: Option<Str>, read_only: bool },
    /// The hosts it may reach, lower case, `n` of them.
    Net { hosts: *const Str, n: usize },
}

/// A new view under `from`, first in the running task's list, with `room`
/// bytes after it: `sees` is given their address.
fn add(
    from: *mut Scope,
    kind: Narrow,
    room: usize,
    sees: impl FnOnce(*mut u8) -> Sees,
) -> *mut Scope {
    let top = views();
    let v: *mut View = count::new_obj(size_of::<View>() + room).cast();
    count::view_made();
    // SAFETY: a fresh block the size of a `View` and `room` bytes; the
    // list's views are live.
    unsafe {
        let below = *top;
        v.write(View {
            scope: Scope::narrow(from, kind),
            below,
            depth: below.as_ref().map_or(0, |b| b.depth) + 1,
            sees: sees(v.add(1).cast()),
        });
        *top = v;
    }
    v.cast()
}

/// The view whose scope is `tok` itself, when it is one of kind `kind`.
fn view<'a>(tok: *mut Scope, kind: Narrow) -> Option<&'a Sees> {
    // SAFETY: the emitted code passes a live capability; the tag says a
    // `View` starts at it.
    unsafe { (!tok.is_null() && (*tok).narrowed() == kind).then(|| &(*tok.cast::<View>()).sees) }
}

/// The view of `from` that sees `root`, of which it keeps a copy.
pub(crate) fn fs(from: *mut Scope, root: Option<&[u8]>, read_only: bool) -> *mut Scope {
    add(from, Narrow::Fs, root.map_or(0, <[u8]>::len), |room| {
        Sees::Fs {
            root: root.map(|r| copy(r, room)),
            read_only,
        }
    })
}

/// The root `tok` sees and whether it may not write; `None` for an `Io`'s
/// own `Fs`.
pub(crate) fn fs_at<'a>(tok: *mut Scope) -> Option<(Option<&'a [u8]>, bool)> {
    match view(tok, Narrow::Fs)? {
        Sees::Fs { root, read_only } => Some((root.as_ref().map(|r| sys::bytes(r)), *read_only)),
        Sees::Net { .. } => None,
    }
}

/// `from`, copied to `room`.
fn copy(from: &[u8], room: *mut u8) -> Str {
    // SAFETY: the caller's room for them, in a fresh block.
    unsafe { core::ptr::copy_nonoverlapping(from.as_ptr(), room, from.len()) };
    Str {
        ptr: room,
        off: 0,
        len: from.len() as i64,
    }
}

/// Whether a call through `tok` may reach `host`, any case (`agl-interp`
/// `allows`, NH-4): every host unless `tok` is a narrowed `Net`.
pub(crate) fn allows(tok: *mut Scope, host: &[u8]) -> bool {
    match view(tok, Narrow::Net) {
        Some(&Sees::Net { hosts, n }) => has(hosts, n, host),
        _ => true,
    }
}

/// Whether one of the `n` strings at `hosts` is `host`, any case.
fn has(hosts: *const Str, n: usize, host: &[u8]) -> bool {
    // SAFETY: the caller's `n` written strings.
    let hosts = unsafe { core::slice::from_raw_parts(hosts, n) };
    hosts
        .iter()
        .any(|h| sys::bytes(h).eq_ignore_ascii_case(host))
}

/// `net.only(hosts)` (`agl-interp` `Net.only`): the view of `scope`
/// limited to `hosts`, a `List<String>` of `esize`-byte elements,
/// lower-cased, without repeats, and only those `scope` allows, so a
/// nested `only` intersects (NH-4). Not a switch point.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_net_only(scope: *mut Scope, hosts: *mut u8, esize: i64) -> *mut Scope {
    let esize = usize::try_from(esize).unwrap_or(0);
    let total = if hosts.is_null() {
        0
    } else {
        crate::list::len(hosts)
    };
    let host = |i| sys::bytes(crate::list::at(hosts, esize, i).cast::<Str>());
    let strings = total * size_of::<Str>();
    let text: usize = (0..total).map(|i| host(i).len()).sum();
    add(scope, Narrow::Net, strings + text, |room| {
        let keep: *mut Str = room.cast();
        // SAFETY: the room holds `total` strings, then their bytes.
        let mut at = unsafe { room.add(strings) };
        let mut n = 0;
        for h in (0..total).map(host) {
            if !allows(scope, h) || has(keep, n, h) {
                continue;
            }
            let s = copy(h, at);
            // SAFETY: as above; `n < total`, and `at` moves on by bytes
            // counted in `text`.
            unsafe {
                core::slice::from_raw_parts_mut(at, h.len()).make_ascii_lowercase();
                at = at.add(h.len());
                keep.add(n).write(s);
            }
            n += 1;
        }
        Sees::Net { hosts: keep, n }
    })
}

/// How many views the running task has.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_views() -> i64 {
    // SAFETY: the running task's list, whose views are live.
    unsafe { (*views()).as_ref().map_or(0, |v| v.depth) }
}

/// Frees the running task's newest views until `keep` are left.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_views_free(keep: i64) {
    let top = views();
    // SAFETY: as above; nothing points at the views freed (see the module
    // text).
    unsafe {
        while let Some(v) = (*top).as_ref().filter(|v| v.depth > keep) {
            let (gone, below) = (*top, v.below);
            *top = below;
            count::view_gone();
            count::free_obj(gone.cast());
        }
    }
}

// The hosts of a `Net` view follow it at once.
const _: () = assert!(align_of::<Str>() <= align_of::<View>());
