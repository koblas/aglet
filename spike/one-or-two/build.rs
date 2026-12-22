//! Links the LLVM that `devenv.nix` pins, statically and only for AArch64:
//! loading the whole libLLVM dylib costs about 16 ms a process, which a
//! shipped toolchain would not pay.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_COMPILED").is_none() {
        return;
    }
    let ask = |args: &[&str]| {
        let out = Command::new("llvm-config")
            .args(args)
            .output()
            .expect("llvm-config on PATH");
        String::from_utf8(out.stdout)
            .expect("text")
            .trim()
            .to_string()
    };
    let dir = ask(&["--libdir"]);
    println!("cargo:rustc-link-search=native={dir}");
    for lib in ask(&["--link-static", "--libs", "aarch64", "orcjit", "irreader"]).split(' ') {
        println!(
            "cargo:rustc-link-arg={dir}/lib{}.a",
            lib.trim_start_matches("-l")
        );
    }
    // libxml2 serves Windows manifests only.
    for lib in ask(&["--link-static", "--system-libs"])
        .split_whitespace()
        .filter(|l| *l != "-lxml2")
    {
        println!("cargo:rustc-link-arg={lib}");
    }
    println!("cargo:rustc-link-arg=-lc++");
    println!("cargo:rustc-link-arg=-Wl,-dead_strip");
}
