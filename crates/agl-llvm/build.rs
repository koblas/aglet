//! Compiles `agl-rt` to a `no_std` static library for the target, which
//! `agl build` hands to clang with each program (design 707, BK-2): once for a
//! plain build, whose tasks check their counts, and once for a release (design
//! 956).

// reason: a build script; a failed step should stop the build.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

mod runtime;

use std::path::PathBuf;

fn main() {
    let rt = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../agl-rt");
    println!("cargo:rerun-if-changed={}", rt.join("src").display());
    println!("cargo:rerun-if-changed={}", rt.join("Cargo.toml").display());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let target = std::env::var("TARGET").unwrap();
    // A debug build's runtime checks its scheduler's lists at each
    // decision (design 926), so every conformance case does too.
    let audit: &[&str] = match std::env::var("PROFILE").as_deref() {
        Ok("debug") => &["agl_audit"],
        _ => &[],
    };
    // Both have the one name, by which a clang wrapper knows the runtime.
    let running = [("plain", &[runtime::COUNTS][..]), ("release", &[])].map(|(dir, counts)| {
        let dir = out.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfgs = [counts, audit].concat();
        runtime::compile(&rustc, Some(&target), &rt, &dir.join("libagl_rt.a"), &cfgs)
            .spawn()
            .expect("run rustc for agl-rt")
    });
    for mut one in running {
        let status = one.wait().expect("wait for rustc");
        assert!(status.success(), "compiling agl-rt failed");
    }
}
