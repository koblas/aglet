//! Compiles the hand-written LLVM IR workloads with clang and links the
//! objects into the bench binary. A `.ll.tmpl` file is expanded twice: once
//! with the back-edge yield check (`check`) and once without (`nocheck`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let clang = env::var("CLANG").unwrap_or_else(|_| "clang".to_string());
    let opt = env::var("SPIKE_OPT").unwrap_or_else(|_| "-O2".to_string());
    println!("cargo:rerun-if-env-changed=CLANG");
    println!("cargo:rerun-if-env-changed=SPIKE_OPT");
    println!("cargo:rerun-if-changed=workloads");

    let mut entries: Vec<_> = fs::read_dir("workloads")
        .expect("workloads dir")
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        println!("cargo:rerun-if-changed={}", path.display());
        if let Some(stem) = name.strip_suffix(".ll.tmpl") {
            let text = fs::read_to_string(&path).expect("read template");
            for variant in ["check", "nocheck"] {
                let ll = out.join(format!("{stem}_{variant}.ll"));
                fs::write(&ll, expand(&text, variant)).expect("write expanded IR");
                compile(&clang, &opt, &ll, &out);
            }
        } else if name.ends_with(".ll") {
            compile(&clang, &opt, &path, &out);
        }
    }
}

/// Keeps the `; @check-begin` .. `; @check-else` lines for `check`, the
/// `; @check-else` .. `; @check-end` lines for `nocheck`, and replaces
/// `{{V}}` with the variant name.
fn expand(text: &str, variant: &str) -> String {
    #[derive(PartialEq)]
    enum State {
        Both,
        On,
        Off,
    }
    let mut state = State::Both;
    let mut out = String::new();
    for line in text.lines() {
        match line.trim() {
            "; @check-begin" => state = State::On,
            "; @check-else" => state = State::Off,
            "; @check-end" => state = State::Both,
            _ => {
                let keep = match state {
                    State::Both => true,
                    State::On => variant == "check",
                    State::Off => variant == "nocheck",
                };
                if keep {
                    out.push_str(&line.replace("{{V}}", variant));
                    out.push('\n');
                }
            }
        }
    }
    out
}

fn compile(clang: &str, opt: &str, src: &Path, out: &Path) {
    let stem = src.file_stem().and_then(|s| s.to_str()).expect("stem");
    let obj = out.join(format!("{stem}.o"));
    let asm = out.join(format!("{stem}.s"));
    for (flag, dst) in [("-c", &obj), ("-S", &asm)] {
        let status = Command::new(clang)
            .args([opt, flag,"-Wno-override-module"])
            .arg(src)
            .arg("-o")
            .arg(dst)
            .status()
            .unwrap_or_else(|e| panic!("running {clang}: {e} (run inside `devenv shell`)"));
        assert!(status.success(), "clang failed on {}", src.display());
    }
    println!("cargo:rustc-link-arg={}", obj.display());
}
