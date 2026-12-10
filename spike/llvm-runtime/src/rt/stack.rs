//! Task stacks: one anonymous mapping per task, reserved in full and
//! committed by the kernel page by page as the task touches it, with the
//! lowest page made inaccessible as a guard.

use super::sys;
use std::ptr;

pub struct Stack {
    base: *mut u8,
    len: usize,
}

// SAFETY: a Stack is an owned mapping; nothing about it is tied to a thread.
unsafe impl Send for Stack {}

impl Stack {
    /// Reserves `len` bytes (rounded up to pages), the lowest page a guard.
    pub fn new(len: usize) -> Option<Stack> {
        let page = sys::page_size();
        let len = len.div_ceil(page).max(2) * page;
        // SAFETY: a fresh anonymous private mapping; no existing memory is touched.
        unsafe {
            let base = sys::mmap(
                ptr::null_mut(),
                len,
                sys::PROT_READ | sys::PROT_WRITE,
                sys::MAP_PRIVATE | sys::MAP_ANON,
                -1,
                0,
            );
            if base as isize == -1 {
                return None;
            }
            if sys::mprotect(base, page, sys::PROT_NONE) != 0 {
                sys::munmap(base, len);
                return None;
            }
            Some(Stack { base: base.cast(), len })
        }
    }

    pub fn top(&self) -> *mut u8 {
        self.base.wrapping_add(self.len)
    }

    /// The guard page's address range.
    pub fn guard(&self) -> (usize, usize) {
        let b = self.base as usize;
        (b, b + sys::page_size())
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        // SAFETY: base/len came from mmap and nothing runs on this stack now.
        unsafe {
            sys::munmap(self.base.cast(), self.len);
        }
    }
}
