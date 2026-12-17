//! [`Grow`]: a growable array of plain items in one block from the
//! runtime's allocator, freed explicitly (the runtime is `no_std`).

use crate::sys::{free_raw, grow_raw, out_of_memory};
use core::ptr::null_mut;

/// A growable array of `T` in one block.
pub(crate) struct Grow<T: Copy> {
    ptr: *mut T,
    len: usize,
    cap: usize,
}

impl<T: Copy> Grow<T> {
    pub(crate) const fn new() -> Self {
        Grow {
            ptr: null_mut(),
            len: 0,
            cap: 0,
        }
    }

    /// Room for `more` items past the length.
    fn reserve(&mut self, more: usize) {
        let Some(need) = self.len.checked_add(more) else {
            out_of_memory();
        };
        if need <= self.cap {
            return;
        }
        let size = size_of::<T>().max(1);
        let cap = need.max(self.cap.saturating_mul(2)).max(16);
        let Some(bytes) = cap.checked_mul(size) else {
            out_of_memory();
        };
        self.ptr = grow_raw(self.ptr.cast(), self.cap * size, bytes).cast();
        self.cap = cap;
    }

    pub(crate) fn push(&mut self, v: T) {
        self.reserve(1);
        // SAFETY: `len < cap` after the reserve.
        unsafe { self.ptr.add(self.len).write(v) };
        self.len += 1;
    }

    pub(crate) fn extend(&mut self, vs: &[T]) {
        self.reserve(vs.len());
        // SAFETY: room for `vs.len()` more after the reserve; a fresh
        // block never overlaps `vs`.
        unsafe { core::ptr::copy_nonoverlapping(vs.as_ptr(), self.ptr.add(self.len), vs.len()) };
        self.len += vs.len();
    }

    pub(crate) fn pop(&mut self) -> Option<T> {
        self.len = self.len.checked_sub(1)?;
        // SAFETY: an item written by `push` or `extend`.
        Some(unsafe { self.ptr.add(self.len).read() })
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: `len` items written.
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }

    pub(crate) fn as_mut_slice(&mut self) -> &mut [T] {
        if self.ptr.is_null() {
            return &mut [];
        }
        // SAFETY: `len` items written; `self` is borrowed mutably.
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Keeps the first `n` items.
    pub(crate) fn truncate(&mut self, n: usize) {
        self.len = self.len.min(n);
    }

    pub(crate) fn free(&mut self) {
        if !self.ptr.is_null() {
            free_raw(self.ptr.cast());
        }
        *self = Grow::new();
    }
}
