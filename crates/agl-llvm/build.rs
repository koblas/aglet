//! Compiles `agl-rt` to a `no_std` static library for the target, which
//! `agl build` hands to clang with each program (design 707, BK-2).

// reason: a build script; a failed step should stop the build.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let rt = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../agl-rt");
    println!("cargo:rerun-if-changed={}", rt.join("src").display());
    println!("cargo:rerun-if-changed={}", rt.join("Cargo.toml").display());
    let src = rt.join("src/lib.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("libagl_rt.a");
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let target = std::env::var("TARGET").unwrap();
    let status = Command::new(rustc)
        .args([
            "--crate-type",
            "staticlib",
            "--crate-name",
            "agl_rt",
            "--edition",
            "2024",
        ])
        .args([
            "-C",
            "panic=abort",
            "-C",
            "opt-level=2",
            "--target",
            &target,
        ])
        .arg("-o")
        .arg(&out)
        .arg(&src)
        .status()
        .expect("run rustc for agl-rt");
    assert!(status.success(), "compiling agl-rt failed");
}
