//! The few operating-system calls the runtime needs, declared by hand so the
//! spike has no dependencies. Measured on macOS arm64 and on Linux (arm64,
//! and x86-64 under emulation); see the design note of #699.

use std::ffi::{c_int, c_void};

pub const PROT_NONE: c_int = 0;
pub const PROT_READ: c_int = 1;
pub const PROT_WRITE: c_int = 2;
pub const MAP_PRIVATE: c_int = 0x2;
#[cfg(target_os = "macos")]
pub const MAP_ANON: c_int = 0x1000;
#[cfg(target_os = "linux")]
pub const MAP_ANON: c_int = 0x20 | 0x4000; // MAP_ANONYMOUS | MAP_NORESERVE

pub const SIGBUS: c_int = if cfg!(target_os = "macos") { 10 } else { 7 };
pub const SIGSEGV: c_int = 11;
pub const SA_ONSTACK: c_int = if cfg!(target_os = "macos") {
    0x1
} else {
    0x0800_0000
};
pub const SA_SIGINFO: c_int = if cfg!(target_os = "macos") { 0x40 } else { 0x4 };

#[repr(C)]
pub struct StackT {
    pub ss_sp: *mut c_void,
    #[cfg(target_os = "macos")]
    pub ss_size: usize,
    pub ss_flags: c_int,
    #[cfg(target_os = "linux")]
    pub ss_size: usize,
}

/// `struct sigaction` as macOS lays it out (handler, mask, flags).
#[cfg(target_os = "macos")]
#[repr(C)]
pub struct SigAction {
    pub handler: usize,
    pub mask: u32,
    pub flags: c_int,
}

/// `struct sigaction` as glibc lays it out on 64-bit Linux (handler, mask,
/// flags, restorer). The kernel's own layout differs; we call glibc.
#[cfg(target_os = "linux")]
#[repr(C)]
pub struct SigAction {
    pub handler: usize,
    pub mask: [u64; 16],
    pub flags: c_int,
    pub restorer: usize,
}

unsafe extern "C" {
    pub fn mmap(
        addr: *mut c_void,
        len: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        off: i64,
    ) -> *mut c_void;
    pub fn munmap(addr: *mut c_void, len: usize) -> c_int;
    pub fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
    pub fn getpagesize() -> c_int;
    pub fn sigaction(sig: c_int, act: *const SigAction, old: *mut SigAction) -> c_int;
    pub fn sigaltstack(ss: *const StackT, old: *mut StackT) -> c_int;
    pub fn write(fd: c_int, buf: *const c_void, n: usize) -> isize;
    pub fn abort() -> !;
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    static mach_task_self_: u32;
    fn task_info(task: u32, flavor: i32, info: *mut u64, count: *mut u32) -> i32;
}

/// Memory the process is charged for, in bytes: `phys_footprint` from
/// `task_info(TASK_VM_INFO)` on macOS, resident pages on Linux.
pub fn footprint() -> u64 {
    #[cfg(target_os = "macos")]
    {
        const TASK_VM_INFO: i32 = 22;
        let mut buf = [0u64; 64];
        let mut count = (buf.len() * 2) as u32;
        // SAFETY: buf holds `count` natural_t words; the kernel writes at most that.
        let rc = unsafe { task_info(mach_task_self_, TASK_VM_INFO, buf.as_mut_ptr(), &mut count) };
        if rc != 0 {
            return 0;
        }
        buf[18] // phys_footprint
    }
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let pages: u64 = statm
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        pages * page_size() as u64
    }
}

pub fn page_size() -> usize {
    // SAFETY: getpagesize has no preconditions.
    unsafe { getpagesize() as usize }
}
