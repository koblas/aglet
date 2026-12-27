//! A constant's initializer that traps in a built program (DOC-SPEC 5
//! "Constants"; BK-132). `agl check` refuses each one it finds, under the
//! limits the build has, so no conformance case reaches this: the program
//! here is built with a lower `calls` limit than it was checked under.
//! clang (`$AGL_CLANG`, else `clang`) must be present.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::expect_used)]

use std::path::Path;
use std::process::Command;

use agl::driver;

/// `down(300)` reads `table`, whose initializer reads `inner`, whose own
/// passes a limit of 700 calls. `show` prints what each trap says and how
/// many lines its trace has.
const PROGRAM: &str = r#"module app

fn deep(n: Int) -> Int {
  if n <= 0 {
    0
  } else {
    1 + deep(n - 1)
  }
}

let inner: Int = deep(800)

let table: Int = 1 + inner

fn down(n: Int) -> Int {
  if n <= 0 {
    table
  } else {
    down(n - 1)
  }
}

fn show(io: Io, f: fn() -> Int) -> Result<(), Cancelled> {
  match io.isolate(fn(inner) { f() }) {
    Ok(n) => io.console.print(f"{n}")?,
    Err(trap) => io.console.print(f"{trap.message}: {trap.trace.len()}")?,
  }
  return Ok(())
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  show(io, fn() { down(300) })?
  show(io, fn() { down(300) })?
  show(io, fn() { deep(690) })?
  show(io, fn() { deep(710) })?
  return Ok(())
}
"#;

#[test]
fn a_trap_in_an_initializer_gives_its_reader_the_call_count_back() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("constant_trap");
    std::fs::create_dir_all(dir.join("src")).expect("make the package");
    std::fs::write(
        dir.join("agl.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n",
    )
    .expect("write the manifest");
    std::fs::write(dir.join("src/main.agl"), PROGRAM).expect("write the program");
    let exe = dir.join("built");
    let to = exe.clone();
    std::thread::Builder::new()
        .stack_size(agl_interp::STACK_SIZE)
        .spawn(move || {
            let (report, prog) =
                driver::load(&dir, driver::Checks::All).expect("the program loads");
            let opts = agl_llvm::Options {
                calls: 700,
                ..driver::options(report.limits)
            };
            driver::link(&prog, &to, opts).expect("it links");
        })
        .expect("start a thread")
        .join()
        .expect("it builds");
    let out = Command::new(&exe).output().expect("run the program");
    // 1,006: the initializer's 700 calls, the reader's 305 under them and
    // the trap's own line. The last two show that the count is back.
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "more than 700 calls deep: 1006\nmore than 700 calls deep: 1006\n690\nmore than 700 calls deep: 701\n",
        "{out:?}"
    );
}
