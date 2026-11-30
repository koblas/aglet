//! `agl`: the AGL toolchain (spec section 14).
//!
//! Bootstrap state: `lex`, `check` (lexical checks only) and `explain` work.
//! Every other spec command is present and reports that it is not built yet,
//! with exit status 2.

use agl_syntax::{SourceFile, codes, diag, lex, tokens_json};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "agl", version, about = "The AGL toolchain")]
struct Cli {
    /// Print machine-readable JSON, one object per line.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Parse and check (bootstrap: lexical checks only).
    Check { path: Option<PathBuf> },
    /// Print the token stream of one file (bootstrap debugging aid).
    Lex { file: PathBuf },
    /// Print the rule, an example and the fix for one diagnostic.
    Explain { code: String },
    /// Apply safe fixes.
    Fix {
        #[arg(long)]
        review: bool,
    },
    /// Rewrite files into canonical form.
    Fmt,
    /// Run tests.
    Test { filter: Option<String> },
    /// Run `main` in the interpreter.
    Run {
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Compile through the Rust backend.
    Build {
        #[arg(long)]
        release: bool,
    },
    /// Write or verify api.agli files.
    Api,
    /// Print a compact language reference.
    Guide,
}

const OK: u8 = 0;
const REPORTED: u8 = 1;
const USAGE: u8 = 2;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let status = match cli.command {
        Command::Check { path } => check(path.as_deref().unwrap_or(Path::new(".")), cli.json),
        Command::Lex { file } => lex_file(&file, cli.json),
        Command::Explain { code } => explain(&code),
        Command::Fix { .. }
        | Command::Fmt
        | Command::Test { .. }
        | Command::Run { .. }
        | Command::Build { .. }
        | Command::Api
        | Command::Guide => {
            eprintln!("agl: this command is not implemented yet in the bootstrap compiler");
            USAGE
        }
    };
    ExitCode::from(status)
}

fn read(path: &Path) -> Result<SourceFile, u8> {
    match std::fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(SourceFile::new(path.display().to_string(), text)),
            Err(_) => {
                eprintln!("agl: {}: not valid UTF-8", path.display());
                Err(REPORTED)
            }
        },
        Err(e) => {
            eprintln!("agl: {}: {e}", path.display());
            Err(USAGE)
        }
    }
}

fn agl_files(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if p.is_dir() {
                if !name.starts_with('.') && name != "target" {
                    walk(&p, out);
                }
            } else if name.ends_with(".agl") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    if root.is_file() {
        out.push(root.to_path_buf());
    } else {
        walk(root, &mut out);
    }
    out.sort();
    out
}

fn check(root: &Path, json: bool) -> u8 {
    let files = agl_files(root);
    if files.is_empty() {
        eprintln!("agl: no .agl files under {}", root.display());
        return USAGE;
    }
    let mut status = OK;
    for path in files {
        let file = match read(&path) {
            Ok(f) => f,
            Err(s) => {
                status = status.max(s);
                continue;
            }
        };
        let mut diags = lex(file.text()).diagnostics;
        diag::sort(&mut diags);
        if !diags.is_empty() {
            status = status.max(REPORTED);
        }
        for d in &diags {
            if json {
                println!("{}", d.to_json(&file));
            } else {
                print!("{}", d.render(&file));
            }
        }
    }
    status
}

fn lex_file(path: &Path, json: bool) -> u8 {
    let file = match read(path) {
        Ok(f) => f,
        Err(s) => return s,
    };
    let lexed = lex(file.text());
    let dump = tokens_json(&file, &lexed.tokens);
    if json {
        println!("{dump}");
    } else {
        for t in dump.as_array().into_iter().flatten() {
            let value = t
                .get("value")
                .map(|v| format!("  = {v}"))
                .unwrap_or_default();
            println!(
                "{:>7} {:<12} {}{}",
                t["at"].as_str().unwrap_or(""),
                t["kind"].as_str().unwrap_or(""),
                t["text"],
                value
            );
        }
    }
    let mut diags = lexed.diagnostics;
    diag::sort(&mut diags);
    for d in &diags {
        if json {
            eprintln!("{}", d.to_json(&file));
        } else {
            eprint!("{}", d.render(&file));
        }
    }
    if diags.is_empty() { OK } else { REPORTED }
}

fn explain(code: &str) -> u8 {
    match codes::lookup(&code.to_ascii_uppercase()) {
        Some(c) => {
            println!("{} {}: {}\n\n{}", c.code, c.rule, c.summary, c.explain);
            if c.provisional {
                println!(
                    "\n(Provisional code assigned by the bootstrap compiler; see docs/decisions.md.)"
                );
            }
            OK
        }
        None => {
            eprintln!("agl: no diagnostic {code} is defined yet");
            USAGE
        }
    }
}
