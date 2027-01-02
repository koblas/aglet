//! The narrowed capabilities `Fs.dir`, `Fs.add_only`, `Net.only` and
//! `Proc.only` make (designs 782, 791 and 1094; design 926, Part E). A
//! call whose result its type alone narrows, as `Fs.read_only`, makes
//! none. A narrowed part of a capability type is made again under each
//! scope its value is handed to ([`agl_rt_part_in`], design 1095).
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
    /// under the real `Io` its encoded place; and whether a write may only
    /// add.
    Fs { root: Option<Str>, add_only: bool },
    /// The names `only` allows, `n` of them: a `Net`'s hosts, lower case,
    /// or a `Proc`'s programs.
    Only { names: *const Str, n: usize },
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
pub(crate) fn fs(from: *mut Scope, root: Option<&[u8]>, add_only: bool) -> *mut Scope {
    add(from, Narrow::Fs, root.map_or(0, <[u8]>::len), |room| {
        Sees::Fs {
            root: root.map(|r| copy(r, room)),
            add_only,
        }
    })
}

/// The root `tok` sees and whether a write may only add; `None` for an
/// `Io`'s own `Fs`.
pub(crate) fn fs_at<'a>(tok: *mut Scope) -> Option<(Option<&'a [u8]>, bool)> {
    match view(tok, Narrow::Fs)? {
        Sees::Fs { root, add_only } => Some((root.as_ref().map(|r| sys::bytes(r)), *add_only)),
        Sees::Only { .. } => None,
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
/// `Cap::allows`, NH-4): every host unless `tok` is a narrowed `Net`.
pub(crate) fn allows(tok: *mut Scope, host: &[u8]) -> bool {
    named(tok, Narrow::Net, host)
}

/// Whether `Proc.run` through `tok` may start the program written `name`,
/// compared exactly (NC-4): every one unless `tok` is a narrowed `Proc`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_proc_allows(tok: *mut Scope, name: *const Str) -> bool {
    named(tok, Narrow::Proc, sys::bytes(name))
}

/// Whether the `only` of `tok`, when it is a view of kind `kind`, allows
/// `name`.
fn named(tok: *mut Scope, kind: Narrow, name: &[u8]) -> bool {
    match view(tok, kind) {
        Some(&Sees::Only { names, n }) => has(kind, names, n, name),
        _ => true,
    }
}

/// Whether one of the `n` strings at `names` is `name`: in any case for a
/// host, exactly for a program.
fn has(kind: Narrow, names: *const Str, n: usize, name: &[u8]) -> bool {
    // SAFETY: the caller's `n` written strings.
    let names = unsafe { core::slice::from_raw_parts(names, n) };
    names.iter().map(|s| sys::bytes(s)).any(|s| match kind {
        Narrow::Net => s.eq_ignore_ascii_case(name),
        _ => s == name,
    })
}

/// `net.only(hosts)` (`agl-interp` `only`): the view of `scope` limited to
/// `hosts`, lower-cased. Not a switch point.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_net_only(scope: *mut Scope, hosts: *mut u8, esize: i64) -> *mut Scope {
    only(scope, Narrow::Net, hosts, esize)
}

/// `proc.only(programs)`: the view of `scope` limited to `programs`. Not a
/// switch point.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_proc_only(scope: *mut Scope, programs: *mut u8, esize: i64) -> *mut Scope {
    only(scope, Narrow::Proc, programs, esize)
}

/// The view of `scope` limited to the names in `list`, a `List<String>` of
/// `esize`-byte elements, without repeats, and only those `scope` allows,
/// so a nested `only` intersects (NH-4, NC-4).
fn only(scope: *mut Scope, kind: Narrow, list: *mut u8, esize: i64) -> *mut Scope {
    let esize = usize::try_from(esize).unwrap_or(0);
    let total = if list.is_null() {
        0
    } else {
        crate::list::len(list)
    };
    let name = |i| sys::bytes(crate::list::at(list, esize, i).cast::<Str>());
    names(scope, kind, total, name)
}

/// The view of `scope` limited to those of the `total` names `name` gives
/// that `scope` allows, without repeats.
fn names<'a>(
    scope: *mut Scope,
    kind: Narrow,
    total: usize,
    name: impl Fn(usize) -> &'a [u8] + Copy,
) -> *mut Scope {
    let strings = total * size_of::<Str>();
    let text: usize = (0..total).map(|i| name(i).len()).sum();
    add(scope, kind, strings + text, |room| {
        let keep: *mut Str = room.cast();
        // SAFETY: the room holds `total` strings, then their bytes.
        let mut at = unsafe { room.add(strings) };
        let mut n = 0;
        for name in (0..total).map(name) {
            if !named(scope, kind, name) || has(kind, keep, n, name) {
                continue;
            }
            let s = copy(name, at);
            // SAFETY: as above; `n < total`, and `at` moves on by bytes
            // counted in `text`.
            unsafe {
                if kind == Narrow::Net {
                    core::slice::from_raw_parts_mut(at, name.len()).make_ascii_lowercase();
                }
                at = at.add(name.len());
                keep.add(n).write(s);
            }
            n += 1;
        }
        Sees::Only { names: keep, n }
    })
}

/// `part` with its limits, in scope `s`, which is no view: `s` itself when
/// it has none but its type's, else a view of its own. Not a switch point.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_part_in(part: *mut Scope, s: *mut Scope) -> *mut Scope {
    if let Some((root, add_only)) = fs_at(part) {
        return fs(s, root, add_only);
    }
    for kind in [Narrow::Net, Narrow::Proc] {
        if let Some(&Sees::Only { names: all, n }) = view(part, kind) {
            // SAFETY: the view's `n` written strings, and it is live.
            let all = unsafe { core::slice::from_raw_parts(all, n) };
            return names(s, kind, n, |i| all.get(i).map_or(&[], |x| sys::bytes(x)));
        }
    }
    s
}

/// The scope that `part` is in, its limits left out.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_scope_of(part: *mut Scope) -> *mut Scope {
    let mut s = part;
    // SAFETY: the emitted code passes a live capability, and what it is a
    // view of lives longer.
    while let Some(scope) = unsafe { s.as_ref() }.filter(|x| x.narrowed() != Narrow::No) {
        s = scope.parent();
    }
    s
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

// The names of an `only` view follow it at once.
const _: () = assert!(align_of::<Str>() <= align_of::<View>());
