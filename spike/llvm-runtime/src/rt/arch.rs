//! The hand-written context switch, for arm64 (AAPCS64, macOS and Linux) and
//! x86-64 (System V, Linux). A context is just a saved stack pointer: the
//! switch pushes the callee-saved registers on the old stack, stores sp,
//! loads the new sp and pops the new task's registers.

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
compile_error!("the spike's context switch is written for aarch64 and x86_64 only");

#[cfg(target_arch = "x86_64")]
pub use x86_64::*;

#[cfg(target_arch = "aarch64")]
pub use aarch64::*;

#[cfg(target_arch = "aarch64")]
mod aarch64 {
    use std::arch::naked_asm;

    /// Bytes the switch pushes: x19-x28, fp, lr, d8-d15.
    const FRAME: usize = 160;

    /// Saves the current context into `*save` and resumes the one at `load`.
    ///
    /// # Safety
    /// `load` must be a stack pointer produced by `rt_switch` or `init_stack`.
    #[unsafe(naked)]
    pub unsafe extern "C" fn rt_switch(save: *mut *mut u8, load: *mut u8) {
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

    /// First code a new task runs: `x20(x19)`, which never returns. fp is zero
    /// (from the initial frame) so the frame chain ends here.
    #[unsafe(naked)]
    unsafe extern "C" fn trampoline() {
        naked_asm!("mov x0, x19", "mov x30, xzr", "blr x20", "brk #1")
    }

    /// Lays out an initial frame at the top of a fresh stack so that the first
    /// `rt_switch` into it lands in `trampoline`, which calls `entry(arg)`.
    ///
    /// # Safety
    /// `top` must be the writable end of a stack at least one page deep.
    pub unsafe fn init_stack(
        top: *mut u8,
        entry: extern "C" fn(*mut u8) -> !,
        arg: *mut u8,
    ) -> *mut u8 {
        let sp = ((top as usize & !15) - FRAME) as *mut u64;
        // SAFETY: the 160 bytes below `top` belong to the stack.
        unsafe {
            for i in 0..FRAME / 8 {
                sp.add(i).write(0);
            }
            sp.add(0).write(arg as u64); // x19
            sp.add(1).write(entry as usize as u64); // x20
            sp.add(10).write(0); // x29
            sp.add(11).write(trampoline as *const () as u64); // x30
        }
        sp.cast()
    }

    /// Calls `f(a)` with sp moved to `stack`, then moves it back. This is the
    /// stack switch a foreign call needs when tasks run on small stacks: C code
    /// runs on the worker's large OS stack instead.
    ///
    /// # Safety
    /// `stack` must be 16-byte aligned with enough room below it for `f`.
    #[unsafe(naked)]
    pub unsafe extern "C" fn ccall_on(
        f: unsafe extern "C" fn(i64) -> i64,
        a: i64,
        stack: *mut u8,
    ) -> i64 {
        naked_asm!(
            "stp x29, x30, [sp, #-32]!",
            "str x19, [sp, #16]",
            "mov x29, sp",
            "mov x19, sp",
            "mov sp, x2",
            "mov x9, x0",
            "mov x0, x1",
            "blr x9",
            "mov sp, x19",
            "ldr x19, [sp, #16]",
            "ldp x29, x30, [sp], #32",
            "ret",
        )
    }
}

#[cfg(target_arch = "x86_64")]
mod x86_64 {
    use std::arch::naked_asm;

    /// Bytes the switch pushes below the return address: MXCSR and the x87
    /// control word (8), then rbp, rbx, r12-r15 (48).
    const FRAME: usize = 56;

    /// Saves the current context into `*save` and resumes the one at `load`.
    ///
    /// # Safety
    /// `load` must be a stack pointer produced by `rt_switch` or `init_stack`.
    #[unsafe(naked)]
    pub unsafe extern "C" fn rt_switch(save: *mut *mut u8, load: *mut u8) {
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

    /// First code a new task runs: `r13(r12)`, which never returns. rbp is
    /// zero (from the initial frame) so the frame chain ends here, and rsp is
    /// 16-byte aligned before the call, as the ABI requires.
    #[unsafe(naked)]
    unsafe extern "C" fn trampoline() {
        naked_asm!("mov rdi, r12", "call r13", "ud2")
    }

    /// Lays out an initial frame at the top of a fresh stack so that the first
    /// `rt_switch` into it returns into `trampoline`, which calls `entry(arg)`.
    ///
    /// # Safety
    /// `top` must be the writable end of a stack at least one page deep.
    pub unsafe fn init_stack(
        top: *mut u8,
        entry: extern "C" fn(*mut u8) -> !,
        arg: *mut u8,
    ) -> *mut u8 {
        // After the `ret` into trampoline, rsp = top16 - 16, which is 16-aligned.
        let ret_slot = (top as usize & !15) - 24;
        let sp = (ret_slot - FRAME) as *mut u64;
        // SAFETY: the bytes below `top` belong to the stack.
        unsafe {
            for i in 0..(FRAME / 8 + 1) {
                sp.add(i).write(0);
            }
            // MXCSR default (all exceptions masked) and x87 control word default.
            sp.cast::<u32>().write(0x1F80);
            sp.cast::<u16>().add(2).write(0x037F);
            sp.add(1).write(0); // r15
            sp.add(2).write(0); // r14
            sp.add(3).write(entry as usize as u64); // r13
            sp.add(4).write(arg as u64); // r12
            sp.add(5).write(0); // rbx
            sp.add(6).write(0); // rbp
            sp.add(7).write(trampoline as *const () as u64); // return address
        }
        sp.cast()
    }

    /// Calls `f(a)` with rsp moved to `stack`, then moves it back.
    ///
    /// # Safety
    /// `stack` must be 16-byte aligned with enough room below it for `f`.
    #[unsafe(naked)]
    pub unsafe extern "C" fn ccall_on(
        f: unsafe extern "C" fn(i64) -> i64,
        a: i64,
        stack: *mut u8,
    ) -> i64 {
        naked_asm!(
            "push rbp",
            "mov rbp, rsp",
            "push rbx",
            "mov rbx, rsp",
            "mov rsp, rdx",
            "mov rax, rdi",
            "mov rdi, rsi",
            "call rax",
            "mov rsp, rbx",
            "pop rbx",
            "pop rbp",
            "ret",
        )
    }
}
