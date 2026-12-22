//! The compiled paths: emit, split, generate objects, link or JIT, run.

use std::fs;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;

use agl::driver;

use crate::split::Module;
use crate::{Args, Phases, Res, llvm};

pub fn run(a: &Args, prog: &agl_ir::Program, mut ph: Phases) -> Res<()> {
    llvm::init();
    let opts = agl_llvm::Options {
        tests: true,
        ..driver::options(agl_interp::Limits::DEFAULT)
    };
    let ll = agl_llvm::emit(prog, opts).map_err(|e| e.text(prog))?;
    ph.mark("emit");
    if let Ok(p) = std::env::var("OOT_DUMP") {
        fs::write(p, &ll).map_err(|e| e.to_string())?;
    }
    let m = Module::parse(&ll);
    let mut objs: Vec<Vec<u8>> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    let incr = a.path.ends_with("-incr");
    let mut patched = 0;
    if incr {
        let old = read_hashes(&a.cache)?;
        let new = m.hashes();
        let changed: Vec<&str> = new
            .iter()
            .filter(|(n, h)| old.get(**n) != Some(h))
            .map(|(n, _)| *n)
            .collect();
        patched = changed.len();
        ph.mark("split");
        if !changed.is_empty() {
            // A large patch is dealt into units as a whole build is.
            let share = (patched / 200 + 1).min(a.jobs);
            let size = patched.div_ceil(share);
            let texts = changed.chunks(size).map(|c| m.unit(c, false)).collect();
            objs = compile(texts)?;
        }
        let mut base: Vec<PathBuf> = fs::read_dir(&a.cache)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("base"))
            })
            .collect();
        base.sort();
        files = base;
    } else {
        // Small modules gain nothing from many threads.
        let n = (ll.len() / unit_bytes() + 1).min(a.jobs);
        let units = m.deal(n);
        let texts = units.iter().map(|u| m.unit(u, a.path == "base")).collect();
        ph.mark("split");
        objs = compile(texts)?;
    }
    ph.mark("codegen");

    if a.path == "base" {
        fs::create_dir_all(&a.cache).map_err(|e| e.to_string())?;
        for (i, o) in objs.iter().enumerate() {
            fs::write(a.cache.join(format!("base{i}.o")), o).map_err(|e| e.to_string())?;
        }
        let text: String = m
            .hashes()
            .iter()
            .map(|(n, h)| format!("{n} {h}\n"))
            .collect();
        fs::write(a.cache.join("hashes"), text).map_err(|e| e.to_string())?;
        ph.print();
        return Ok(());
    }

    let rt =
        PathBuf::from(std::env::var("OOT_RT").map_err(|_| "set OOT_RT to the runtime object")?);
    let names: Vec<String> = prog.unit_tests().map(|t| t.name.clone()).collect();
    let mut runner: Box<dyn FnMut(usize) -> Res<String>> = if a.path.starts_with("jit") {
        for f in &files {
            objs.push(fs::read(f).map_err(|e| e.to_string())?);
        }
        let lib = std::env::var("OOT_RT_DYLIB").map_err(|_| "set OOT_RT_DYLIB")?;
        let lib = std::ffi::CString::new(lib).map_err(|e| e.to_string())?;
        let entry = llvm::jit(&objs, &lib, m.locs())?;
        Box::new(move |i| forked(entry, i))
    } else {
        let dir = std::env::temp_dir().join(format!("oot-{}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut inputs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            let p = dir.join(format!("new{i}.o"));
            fs::write(&p, o).map_err(|e| e.to_string())?;
            inputs.push(p);
        }
        inputs.extend(files);
        inputs.push(rt);
        let exe = dir.join("prog");
        link(&inputs, &exe)?;
        Box::new(move |i| executed(&exe, i))
    };
    ph.mark("link");
    for (i, name) in names.iter().enumerate() {
        let out = runner(i)?;
        if i == 0 {
            ph.mark("first");
        }
        println!("{name}\t{out}");
        if a.first {
            break;
        }
    }
    ph.mark("rest");
    // What starting a test's process costs alone: an index out of range
    // ends in the runtime before any AGL code.
    if std::env::var_os("OOT_SPAWN").is_some() {
        let _ = runner(usize::MAX >> 1);
        ph.mark("spawn_alone");
        let _ = runner(0);
        ph.mark("first_again");
    }
    ph.ms.push(("patched", patched as f64));
    ph.print();
    let _ = fs::remove_dir_all(std::env::temp_dir().join(format!("oot-{}", std::process::id())));
    Ok(())
}

fn read_hashes(cache: &Path) -> Res<std::collections::HashMap<String, u64>> {
    let text =
        fs::read_to_string(cache.join("hashes")).map_err(|e| format!("no base build: {e}"))?;
    Ok(text
        .lines()
        .filter_map(|l| {
            let (n, h) = l.split_once(' ')?;
            Some((n.to_string(), h.parse().ok()?))
        })
        .collect())
}

/// Each unit's object, one thread a unit.
fn compile(texts: Vec<String>) -> Res<Vec<Vec<u8>>> {
    std::thread::scope(|s| {
        let hs: Vec<_> = texts
            .iter()
            .map(|t| s.spawn(move || llvm::object(t)))
            .collect();
        hs.into_iter()
            .map(|h| h.join().map_err(|_| "a unit crashed".to_string())?)
            .collect()
    })
}

/// Links with Apple's `ld` run directly, not through clang.
fn link(inputs: &[PathBuf], exe: &Path) -> Res<()> {
    let ld = std::env::var("OOT_LD").map_err(|_| "set OOT_LD")?;
    let sdk = std::env::var("OOT_SDK").map_err(|_| "set OOT_SDK")?;
    let out = Command::new(ld)
        .args([
            "-arch",
            "arm64",
            "-platform_version",
            "macos",
            "15.0",
            "15.0",
        ])
        .args(["-syslibroot", &sdk, "-lSystem", "-o"])
        .arg(exe)
        .args(inputs)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

fn executed(exe: &Path, i: usize) -> Res<String> {
    let out = Command::new(exe)
        .arg(i.to_string())
        .env_clear()
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    Ok(outcome(
        &String::from_utf8_lossy(&out.stdout),
        out.status.code(),
    ))
}

/// Runs test `i` in a fork of this process, which holds the linked code.
fn forked(entry: llvm::Main, i: usize) -> Res<String> {
    let mut fds = [0; 2];
    // SAFETY: plain pipe, fork and wait. ORC runs on the calling thread, so
    // no lock is held by another thread at the fork; the child calls the
    // runtime's `main` and leaves with `_exit`.
    unsafe {
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return Err("pipe".into());
        }
        let _ = std::io::stdout().flush();
        let pid = libc::fork();
        if pid < 0 {
            return Err("fork".into());
        }
        if pid == 0 {
            libc::dup2(fds[1], 1);
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
            libc::dup2(null, 0);
            libc::dup2(null, 2);
            libc::close(fds[0]);
            let ix = std::ffi::CString::new(i.to_string()).unwrap_or_default();
            let argv = [c"test".as_ptr(), ix.as_ptr(), std::ptr::null()];
            let status = entry(2, argv.as_ptr());
            libc::_exit(status);
        }
        libc::close(fds[1]);
        let mut f = fs::File::from_raw_fd(fds[0]);
        let mut text = String::new();
        let _ = f.read_to_string(&mut text);
        let mut status = 0;
        libc::waitpid(pid, &mut status, 0);
        let code = libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status));
        Ok(outcome(&text, code))
    }
}

/// The outcome protocol of design 866 (BK-101).
fn outcome(text: &str, code: Option<i32>) -> String {
    let checks = text.lines().filter(|l| *l == "check").count();
    let end = text.lines().last().and_then(|l| l.strip_prefix("end "));
    match (end, code) {
        (Some(e), Some(0 | 1)) => format!("{checks} {e}"),
        (None, Some(101)) => format!("{checks} trap"),
        other => format!("{checks} off the protocol: {other:?}"),
    }
}

/// Bytes of IR text a unit holds before another thread pays for itself.
fn unit_bytes() -> usize {
    std::env::var("OOT_UNIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30_000)
}
