//! The few LLVM C API calls the spike needs: IR text to an object at -O0,
//! and ORC's LLJIT over objects.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::null_mut;

type P = *mut c_void;

unsafe extern "C" {
    fn LLVMInitializeAArch64TargetInfo();
    fn LLVMInitializeAArch64Target();
    fn LLVMInitializeAArch64TargetMC();
    fn LLVMInitializeAArch64AsmPrinter();
    fn LLVMContextCreate() -> P;
    fn LLVMContextDispose(c: P);
    fn LLVMCreateMemoryBufferWithMemoryRangeCopy(d: *const u8, n: usize, name: *const c_char) -> P;
    fn LLVMParseIRInContext(c: P, buf: P, out: *mut P, msg: *mut *mut c_char) -> c_int;
    fn LLVMDisposeModule(m: P);
    fn LLVMSetTarget(m: P, triple: *const c_char);
    fn LLVMSetModuleDataLayout(m: P, dl: P);
    fn LLVMCreateTargetDataLayout(tm: P) -> P;
    fn LLVMDisposeTargetData(dl: P);
    fn LLVMGetTargetFromTriple(t: *const c_char, out: *mut P, msg: *mut *mut c_char) -> c_int;
    fn LLVMCreateTargetMachine(
        t: P,
        triple: *const c_char,
        cpu: *const c_char,
        features: *const c_char,
        level: c_int,
        reloc: c_int,
        model: c_int,
    ) -> P;
    fn LLVMDisposeTargetMachine(tm: P);
    fn LLVMTargetMachineEmitToMemoryBuffer(
        tm: P,
        m: P,
        kind: c_int,
        msg: *mut *mut c_char,
        out: *mut P,
    ) -> c_int;
    fn LLVMGetBufferStart(b: P) -> *const u8;
    fn LLVMGetBufferSize(b: P) -> usize;
    fn LLVMDisposeMemoryBuffer(b: P);
    fn LLVMGetErrorMessage(e: P) -> *mut c_char;

    fn LLVMOrcCreateLLJIT(out: *mut P, builder: P) -> P;
    fn LLVMOrcLLJITGetMainJITDylib(j: P) -> P;
    fn LLVMOrcLLJITGetGlobalPrefix(j: P) -> c_char;
    fn LLVMOrcLLJITAddObjectFile(j: P, jd: P, buf: P) -> P;
    fn LLVMOrcLLJITLookup(j: P, out: *mut u64, name: *const c_char) -> P;
    fn LLVMOrcCreateDynamicLibrarySearchGeneratorForProcess(
        out: *mut P,
        prefix: c_char,
        filter: P,
        ctx: P,
    ) -> P;
    fn LLVMOrcJITDylibAddGenerator(jd: P, g: P);
}

const TRIPLE: &CStr = c"arm64-apple-macosx15.0.0";

pub fn init() {
    // SAFETY: the C API's own initializers, called once from `main`.
    unsafe {
        LLVMInitializeAArch64TargetInfo();
        LLVMInitializeAArch64Target();
        LLVMInitializeAArch64TargetMC();
        LLVMInitializeAArch64AsmPrinter();
    }
}

fn text(p: *const c_char) -> String {
    if p.is_null() {
        return "no message".into();
    }
    // SAFETY: LLVM hands back a NUL-terminated string.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn check(e: P) -> Result<(), String> {
    if e.is_null() {
        return Ok(());
    }
    // SAFETY: a non-null LLVMErrorRef, consumed once.
    Err(text(unsafe { LLVMGetErrorMessage(e) }))
}

/// The object file of IR text `ll`, generated with no optimization.
pub fn object(ll: &str) -> Result<Vec<u8>, String> {
    // SAFETY: each handle is made, used and disposed here, on one thread,
    // in a context of its own.
    unsafe {
        let ctx = LLVMContextCreate();
        let buf =
            LLVMCreateMemoryBufferWithMemoryRangeCopy(ll.as_ptr(), ll.len(), c"prog".as_ptr());
        let (mut m, mut msg) = (null_mut(), null_mut());
        if LLVMParseIRInContext(ctx, buf, &mut m, &mut msg) != 0 {
            return Err(text(msg));
        }
        let mut target = null_mut();
        if LLVMGetTargetFromTriple(TRIPLE.as_ptr(), &mut target, &mut msg) != 0 {
            return Err(text(msg));
        }
        // Level 0 is None, reloc 2 is PIC, code model 0 is the default.
        let tm = LLVMCreateTargetMachine(
            target,
            TRIPLE.as_ptr(),
            c"apple-m1".as_ptr(),
            c"".as_ptr(),
            0,
            2,
            0,
        );
        LLVMSetTarget(m, TRIPLE.as_ptr());
        let dl = LLVMCreateTargetDataLayout(tm);
        LLVMSetModuleDataLayout(m, dl);
        LLVMDisposeTargetData(dl);
        let mut out = null_mut();
        if LLVMTargetMachineEmitToMemoryBuffer(tm, m, 1, &mut msg, &mut out) != 0 {
            return Err(text(msg));
        }
        let obj =
            std::slice::from_raw_parts(LLVMGetBufferStart(out), LLVMGetBufferSize(out)).to_vec();
        LLVMDisposeMemoryBuffer(out);
        LLVMDisposeModule(m);
        LLVMDisposeTargetMachine(tm);
        LLVMContextDispose(ctx);
        Ok(obj)
    }
}

pub type Main = extern "C" fn(c_int, *const *const c_char) -> c_int;

/// What `rtshim.c` binds, in its order.
const BOUND: [&CStr; 9] = [
    c"agl_program_main",
    c"agl_release_globals",
    c"agl_locs",
    c"agl_calls_limit",
    c"agl_stack_bytes",
    c"agl_heap_bytes",
    c"agl_seed",
    c"agl_simulated",
    c"agl_trace_path",
];

/// Links the program's `objects` in this process with ORC against the
/// runtime dylib `rt`, and returns the runtime's `main`. The first
/// definition of a weak symbol wins, so a patch goes first. The JIT is never
/// disposed: the process ends with it.
pub fn jit(objects: &[Vec<u8>], rt: &CStr, locs: usize) -> Result<Main, String> {
    // SAFETY: the LLJIT owns every buffer handed to it; the dylib's symbols
    // have the types `rtshim.c` and `agl-rt` give them.
    unsafe {
        let lib = libc::dlopen(rt.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
        if lib.is_null() {
            return Err(text(libc::dlerror()));
        }
        let mut j = null_mut();
        check(LLVMOrcCreateLLJIT(&mut j, null_mut()))?;
        let jd = LLVMOrcLLJITGetMainJITDylib(j);
        let mut g = null_mut();
        check(LLVMOrcCreateDynamicLibrarySearchGeneratorForProcess(
            &mut g,
            LLVMOrcLLJITGetGlobalPrefix(j),
            null_mut(),
            null_mut(),
        ))?;
        LLVMOrcJITDylibAddGenerator(jd, g);
        for (i, o) in objects.iter().enumerate() {
            let name = CString::new(format!("o{i}")).map_err(|e| e.to_string())?;
            let buf = LLVMCreateMemoryBufferWithMemoryRangeCopy(o.as_ptr(), o.len(), name.as_ptr());
            check(LLVMOrcLLJITAddObjectFile(j, jd, buf))?;
        }
        let mut at = [0u64; 9];
        for (a, name) in at.iter_mut().zip(BOUND) {
            check(LLVMOrcLLJITLookup(j, a, name.as_ptr()))?;
        }
        let bind = libc::dlsym(lib, c"oot_bind".as_ptr());
        let main = libc::dlsym(lib, c"main".as_ptr());
        if bind.is_null() || main.is_null() {
            return Err("the runtime dylib lacks `oot_bind` or `main`".into());
        }
        let bind: extern "C" fn(*const u64, u64) -> c_int = std::mem::transmute(bind);
        if bind(at.as_ptr(), locs as u64) != 0 {
            return Err("more source locations than the shim holds".into());
        }
        Ok(std::mem::transmute::<P, Main>(main))
    }
}
