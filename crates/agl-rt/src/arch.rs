//! The context switch of the task scheduler (design 711; D-72, GT-12),
//! for AArch64 (AAPCS64) and x86-64 (System V), on Linux and macOS. A
//! context is a saved stack pointer: the switch pushes the callee-saved
//! registers on the old stack, stores its stack pointer, loads the new one
//! and pops that task's registers.

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
compile_error!("the task switch is written for aarch64 and x86_64 only");

#[cfg(target_arch = "x86_64")]
pub(crate) use x86_64::*;

#[cfg(target_arch = "aarch64")]
pub(crate) use aarch64::*;

/// What a fresh task's first switch calls, with the task's argument.
pub(crate) type Start = extern "C" fn(*mut u8) -> !;

/// The stack pointer: some address in the stack that runs. `pure`, though a
/// switch changes it: each task then finds its own again.
#[inline(always)]
pub(crate) fn sp() -> usize {
    let sp: usize;
    // SAFETY: reads a register.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        core::arch::asm!("mov {}, sp", out(reg) sp, options(pure, nomem, nostack, preserves_flags));
        #[cfg(target_arch = "x86_64")]
        core::arch::asm!("mov {}, rsp", out(reg) sp, options(pure, nomem, nostack, preserves_flags));
    }
    sp
}

/// The processor's counter: some nanoseconds to read, less than the clock.
/// It goes at one pace, but may differ from one processor to the next.
#[inline(always)]
pub(crate) fn ticks() -> u64 {
    #[cfg(target_arch = "aarch64")]
    {
        let ticks: u64;
        // SAFETY: reads a register that a program may read.
        unsafe {
            core::arch::asm!("mrs {}, cntvct_el0", out(reg) ticks, options(nomem, nostack, preserves_flags));
        }
        ticks
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: every x86-64 processor has the counter.
    unsafe {
        core::arch::x86_64::_rdtsc()
    }
}

/// How many [`ticks`] go by in `ns` nanoseconds, or fewer: an x86-64 processor
/// does not say how fast it counts, which is at 1 GHz or more.
pub(crate) fn ticks_in(ns: u64) -> u64 {
    #[cfg(target_arch = "aarch64")]
    let hz = {
        let hz: u64;
        // SAFETY: as above.
        unsafe {
            core::arch::asm!("mrs {}, cntfrq_el0", out(reg) hz, options(nomem, nostack, preserves_flags));
        }
        hz
    };
    #[cfg(target_arch = "x86_64")]
    let hz = 1_000_000_000;
    ns.saturating_mul(hz) / 1_000_000_000
}

#[cfg(target_arch = "aarch64")]
mod aarch64 {
    use super::Start;
    use core::arch::naked_asm;

    /// Bytes the switch pushes: x19-x28, fp, lr, d8-d15.
    const FRAME: usize = 160;

    /// Saves the running context's stack pointer in `*save` and resumes
    /// the context at `load`.
    ///
    /// # Safety
    /// `load` is a stack pointer this function saved or [`init_stack`]
    /// made, of a context that is not running.
    #[unsafe(naked)]
    pub(crate) unsafe extern "C" fn switch(save: *mut *mut u8, load: *mut u8) {
        naked_asm!(
            "sub sp, sp, #160",
            "stp x19, x20, [sp, #0]",
            "stp x21, x22, [sp, #16]",
            "stp x23, x24, [sp, #32]",
            "stp x25, x26, [sp, #48]",
            "stp x27, x28, [sp, #64]",
            "stp x29, x30, [sp, #80]",
            "stp d8, d9, [sp, #96]",
            "stp d10, d11, [sp, #112]",
            "stp d12, d13, [sp, #128]",
            "stp d14, d15, [sp, #144]",
            "mov x9, sp",
            "str x9, [x0]",
            "mov sp, x1",
            "ldp x19, x20, [sp, #0]",
            "ldp x21, x22, [sp, #16]",
            "ldp x23, x24, [sp, #32]",
            "ldp x25, x26, [sp, #48]",
            "ldp x27, x28, [sp, #64]",
            "ldp x29, x30, [sp, #80]",
            "ldp d8, d9, [sp, #96]",
            "ldp d10, d11, [sp, #112]",
            "ldp d12, d13, [sp, #128]",
            "ldp d14, d15, [sp, #144]",
            "add sp, sp, #160",
            "ret",
        )
    }

    /// The first code a task runs: `x20(x19)`, which never returns. The
    /// frame pointer is zero, so the frame chain ends here.
    #[unsafe(naked)]
    unsafe extern "C" fn trampoline() {
        naked_asm!("mov x0, x19", "mov x30, xzr", "blr x20", "brk #1")
    }

    /// Lays out a frame at the top of a fresh stack so that the first
    /// [`switch`] into it calls `start(arg)`; returns its stack pointer.
    ///
    /// # Safety
    /// `top` is the writable end of a stack at least one page deep.
    pub(crate) unsafe fn init_stack(top: *mut u8, start: Start, arg: *mut u8) -> *mut u8 {
        let sp = ((top as usize & !15) - FRAME) as *mut u64;
        // SAFETY: the 160 bytes below `top` belong to the stack.
        unsafe {
            for i in 0..FRAME / 8 {
                sp.add(i).write(0);
            }
            sp.write(arg as u64); // x19
            sp.add(1).write(start as usize as u64); // x20
            sp.add(11).write(trampoline as *const () as u64); // x30
        }
        sp.cast()
    }
}

#[cfg(target_arch = "x86_64")]
mod x86_64 {
    use super::Start;
    use core::arch::naked_asm;

    /// Bytes the switch pushes below the return address: MXCSR and the
    /// x87 control word (8), then rbp, rbx, r12-r15 (48).
    const FRAME: usize = 56;

    /// Saves the running context's stack pointer in `*save` and resumes
    /// the context at `load`.
    ///
    /// # Safety
    /// `load` is a stack pointer this function saved or [`init_stack`]
    /// made, of a context that is not running.
    #[unsafe(naked)]
    pub(crate) unsafe extern "C" fn switch(save: *mut *mut u8, load: *mut u8) {
        naked_asm!(
            "push rbp",
            "push rbx",
            "push r12",
            "push r13",
            "push r14",
            "push r15",
            "sub rsp, 8",
            "stmxcsr [rsp]",
            "fnstcw [rsp + 4]",
            "mov [rdi], rsp",
            "mov rsp, rsi",
            "ldmxcsr [rsp]",
            "fldcw [rsp + 4]",
            "add rsp, 8",
            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbx",
            "pop rbp",
            "ret",
        )
    }

    /// The first code a task runs: `r13(r12)`, which never returns. rbp
    /// is zero, so the frame chain ends here, and rsp is 16-byte aligned
    /// before the call.
    #[unsafe(naked)]
    unsafe extern "C" fn trampoline() {
        naked_asm!("mov rdi, r12", "call r13", "ud2")
    }

    /// Lays out a frame at the top of a fresh stack so that the first
    /// [`switch`] into it calls `start(arg)`; returns its stack pointer.
    ///
    /// # Safety
    /// `top` is the writable end of a stack at least one page deep.
    pub(crate) unsafe fn init_stack(top: *mut u8, start: Start, arg: *mut u8) -> *mut u8 {
        // After the `ret` into `trampoline`, rsp is 16-byte aligned.
        let ret_slot = (top as usize & !15) - 24;
        let sp = (ret_slot - FRAME) as *mut u64;
        // SAFETY: the bytes below `top` belong to the stack.
        unsafe {
            for i in 0..(FRAME / 8 + 1) {
                sp.add(i).write(0);
            }
            // MXCSR with every exception masked; the x87 control word's
            // default.
            sp.cast::<u32>().write(0x1F80);
            sp.cast::<u16>().add(2).write(0x037F);
            sp.add(3).write(start as usize as u64); // r13
            sp.add(4).write(arg as u64); // r12
            sp.add(7).write(trampoline as *const () as u64); // return address
        }
        sp.cast()
    }
}

#[cfg(test)]
mod tests {
    use super::{init_stack, switch, ticks, ticks_in};
    use crate::stacks::{map_stack, unmap_stack};
    use core::arch::naked_asm;

    #[test]
    fn the_counter_is_no_slower_than_said() {
        // The counter first, so a pause between the two only adds to it.
        let from = ticks();
        let began = std::time::Instant::now();
        while began.elapsed() < std::time::Duration::from_millis(20) {}
        let went = ticks().wrapping_sub(from);
        assert!(ticks_in(62_500) > 0);
        assert!(went >= ticks_in(19_900_000), "{went}");
    }

    /// What `probe` reads back: x19-x28 then d8-d15.
    #[cfg(target_arch = "aarch64")]
    const OUT: usize = 18;

    /// What a probe seeded `seed` finds after its switch returns.
    #[cfg(target_arch = "aarch64")]
    fn expected(seed: u64) -> [u64; OUT] {
        core::array::from_fn(|i| seed + 1 + i as u64)
    }

    /// Sets x19-x28 and d8-d15 to `seed + 1` on, calls
    /// `switch(save, load)`, and once switched back writes what they hold
    /// to `out`. Saves and restores them itself, as a callee must.
    #[cfg(target_arch = "aarch64")]
    #[unsafe(naked)]
    unsafe extern "C" fn probe(save: *mut *mut u8, load: *mut u8, out: *mut u64, seed: u64) {
        naked_asm!(
            "sub sp, sp, #176",
            "stp x19, x20, [sp, #0]",
            "stp x21, x22, [sp, #16]",
            "stp x23, x24, [sp, #32]",
            "stp x25, x26, [sp, #48]",
            "stp x27, x28, [sp, #64]",
            "stp x29, x30, [sp, #80]",
            "stp d8, d9, [sp, #96]",
            "stp d10, d11, [sp, #112]",
            "stp d12, d13, [sp, #128]",
            "stp d14, d15, [sp, #144]",
            "str x2, [sp, #160]",
            "add x19, x3, #1",
            "add x20, x3, #2",
            "add x21, x3, #3",
            "add x22, x3, #4",
            "add x23, x3, #5",
            "add x24, x3, #6",
            "add x25, x3, #7",
            "add x26, x3, #8",
            "add x27, x3, #9",
            "add x28, x3, #10",
            "add x9, x3, #11",
            "fmov d8, x9",
            "add x9, x3, #12",
            "fmov d9, x9",
            "add x9, x3, #13",
            "fmov d10, x9",
            "add x9, x3, #14",
            "fmov d11, x9",
            "add x9, x3, #15",
            "fmov d12, x9",
            "add x9, x3, #16",
            "fmov d13, x9",
            "add x9, x3, #17",
            "fmov d14, x9",
            "add x9, x3, #18",
            "fmov d15, x9",
            "bl {switch}",
            "ldr x9, [sp, #160]",
            "stp x19, x20, [x9, #0]",
            "stp x21, x22, [x9, #16]",
            "stp x23, x24, [x9, #32]",
            "stp x25, x26, [x9, #48]",
            "stp x27, x28, [x9, #64]",
            "stp d8, d9, [x9, #80]",
            "stp d10, d11, [x9, #96]",
            "stp d12, d13, [x9, #112]",
            "stp d14, d15, [x9, #128]",
            "ldp x19, x20, [sp, #0]",
            "ldp x21, x22, [sp, #16]",
            "ldp x23, x24, [sp, #32]",
            "ldp x25, x26, [sp, #48]",
            "ldp x27, x28, [sp, #64]",
            "ldp x29, x30, [sp, #80]",
            "ldp d8, d9, [sp, #96]",
            "ldp d10, d11, [sp, #112]",
            "ldp d12, d13, [sp, #128]",
            "ldp d14, d15, [sp, #144]",
            "add sp, sp, #176",
            "ret",
            switch = sym switch,
        )
    }

    /// What `probe` reads back: rbx, rbp, r12-r15, then MXCSR.
    #[cfg(target_arch = "x86_64")]
    const OUT: usize = 7;

    #[cfg(target_arch = "x86_64")]
    fn expected(seed: u64) -> [u64; OUT] {
        let mut out: [u64; OUT] = core::array::from_fn(|i| seed + 1 + i as u64);
        out[6] = 0x1F80 | ((seed & 3) << 13);
        out
    }

    /// Sets rbx, rbp and r12-r15 to `seed + 1` on and MXCSR's rounding
    /// to `seed & 3`, calls `switch(save, load)`, and once switched back
    /// writes what they hold to `out`. Saves and restores them itself, as
    /// a callee must.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    unsafe extern "C" fn probe(save: *mut *mut u8, load: *mut u8, out: *mut u64, seed: u64) {
        naked_asm!(
            "push rbp",
            "push rbx",
            "push r12",
            "push r13",
            "push r14",
            "push r15",
            "sub rsp, 24",
            "mov [rsp], rdx",
            "stmxcsr [rsp + 8]",
            "lea rbx, [rcx + 1]",
            "lea rbp, [rcx + 2]",
            "lea r12, [rcx + 3]",
            "lea r13, [rcx + 4]",
            "lea r14, [rcx + 5]",
            "lea r15, [rcx + 6]",
            "mov eax, ecx",
            "and eax, 3",
            "shl eax, 13",
            "or eax, 0x1F80",
            "mov [rsp + 16], eax",
            "ldmxcsr [rsp + 16]",
            "call {switch}",
            "mov rax, [rsp]",
            "mov [rax], rbx",
            "mov [rax + 8], rbp",
            "mov [rax + 16], r12",
            "mov [rax + 24], r13",
            "mov [rax + 32], r14",
            "mov [rax + 40], r15",
            "mov qword ptr [rax + 48], 0",
            "stmxcsr [rax + 48]",
            "ldmxcsr [rsp + 8]",
            "add rsp, 24",
            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbx",
            "pop rbp",
            "ret",
            switch = sym switch,
        )
    }

    /// The two contexts of a ping-pong and what the task side saw.
    struct Ping {
        main: *mut u8,
        task: *mut u8,
        rounds: u64,
        wrong: u64,
    }

    /// Seeds whose low two bits differ, so each side sets its own MXCSR
    /// rounding on x86-64.
    const MAIN_SEED: u64 = 0x1000_0001;
    const TASK_SEED: u64 = 0x2000_0002;

    /// The task side: probes, switching back to the test, forever. It
    /// records what it finds and never panics on its own stack.
    extern "C" fn pong(arg: *mut u8) -> ! {
        let p: *mut Ping = arg.cast();
        loop {
            // SAFETY: `p` outlives every switch into this task.
            unsafe {
                let seed = TASK_SEED + (*p).rounds * 4;
                let mut out = [0u64; OUT];
                probe(&raw mut (*p).task, (*p).main, out.as_mut_ptr(), seed);
                if out != expected(seed) {
                    (*p).wrong += 1;
                }
                (*p).rounds += 1;
            }
        }
    }

    #[test]
    fn a_switch_keeps_each_side_s_callee_saved_registers() {
        let len = 1 << 20;
        let stack = map_stack(len).expect("a task stack");
        let p = Box::into_raw(Box::new(Ping {
            main: core::ptr::null_mut(),
            task: core::ptr::null_mut(),
            rounds: 0,
            wrong: 0,
        }));
        // SAFETY: a fresh stack of `len` bytes; `p` lives to the end.
        unsafe {
            (*p).task = init_stack(stack.add(len), pong, p.cast());
            for r in 0..5u64 {
                let seed = MAIN_SEED + r * 4;
                let mut out = [0u64; OUT];
                probe(&raw mut (*p).main, (*p).task, out.as_mut_ptr(), seed);
                assert_eq!(out, expected(seed), "round {r}");
            }
            // The task resumed four times after its first switch.
            assert_eq!(((*p).rounds, (*p).wrong), (4, 0));
            assert!(unmap_stack(stack, len));
            drop(Box::from_raw(p));
        }
    }
}
