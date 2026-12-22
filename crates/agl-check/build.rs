//! Names this build of the checker, `AGL_CHECK_BUILD_ID`: what a run keeps
//! for the next (design 927) is read back only by the build that wrote it.
//! The id is a hash of every source the kept results follow from and of
//! the compiler that built them.

use std::hash::{DefaultHasher, Hasher};
use std::io::Result;
use std::path::{Path, PathBuf};

/// The sources of the crates the type pass runs, the std signatures it
/// embeds, and the locked versions, relative to this crate.
const INPUTS: &[&str] = &[
    "src",
    "std",
    "../agl-syntax/src",
    "../agl-ir/src",
    "../../Cargo.lock",
];

fn main() -> Result<()> {
    // Two hashes of the same bytes, each after its own prefix.
    let mut ids = [DefaultHasher::new(), DefaultHasher::new()];
    for (h, prefix) in ids.iter_mut().zip(0u8..) {
        h.write_u8(prefix);
    }
    let mut add = |bytes: &[u8]| {
        for h in &mut ids {
            h.write_usize(bytes.len());
            h.write(bytes);
        }
    };
    for input in INPUTS {
        println!("cargo:rerun-if-changed={input}");
        let mut files = Vec::new();
        walk(Path::new(input), &mut files)?;
        files.sort();
        for f in files {
            add(f.to_string_lossy().as_bytes());
            add(&std::fs::read(&f)?);
        }
    }
    println!("cargo:rerun-if-env-changed=RUSTC");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    add(&std::process::Command::new(rustc)
        .arg("-vV")
        .output()?
        .stdout);
    let [a, b] = ids.map(|h| h.finish());
    println!("cargo:rustc-env=AGL_CHECK_BUILD_ID={a:016x}{b:016x}");
    Ok(())
}

/// The files at and under `at`, without the hidden ones in it: an editor's
/// lock is a link to nothing.
fn walk(at: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if !at.is_dir() {
        out.push(at.to_path_buf());
        return Ok(());
    }
    for entry in std::fs::read_dir(at)? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with('.') {
            walk(&entry.path(), out)?;
        }
    }
    Ok(())
}
