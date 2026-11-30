//! `agl`: the AGL toolchain (spec section 14).
//!
//! Bootstrap state: `lex`, `check` (lexical checks only) and `explain` work.
//! Every other spec command is present and reports that it is not built yet,
//! with exit status 2.

use agl_syntax::{Diagnostic, SourceFile, Token, codes, diag, lex, load_source, tokens_json};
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
        Command::Explain { code } => explain(&code, cli.json),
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

/// Reads and lexes one file: its tokens (empty when it could not be decoded)
/// and its diagnostics, sorted. `Err` is an I/O failure, already reported.
fn read_and_lex(path: &Path) -> Result<(SourceFile, Vec<Token>, Vec<Diagnostic>), u8> {
    let bytes = std::fs::read(path).map_err(|e| {
        eprintln!("agl: {}: {e}", path.display());
        USAGE
    })?;
    let (file, load_error) = load_source(&path.display().to_string(), bytes);
    let (tokens, mut diags) = match load_error {
        Some(d) => (Vec::new(), vec![d]),
        None => {
            let lexed = lex(file.text());
            (lexed.tokens, lexed.diagnostics)
        }
    };
    diag::sort(&mut diags);
    Ok((file, tokens, diags))
}

fn print_diags(file: &SourceFile, diags: &[Diagnostic], json: bool, to_stderr: bool) {
    for d in diags {
        let line = if json {
            format!("{}\n", d.to_json(file))
        } else {
            d.render(file)
        };
        if to_stderr {
            eprint!("{line}");
        } else {
            print!("{line}");
        }
    }
}

/// Every `.agl` file under `root`, sorted. Symlinked directories are not
/// followed, so a link cycle cannot repeat files.
fn agl_files(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !name.starts_with('.') && name != "target" {
                    walk(&e.path(), out);
                }
            } else if name.ends_with(".agl") {
                out.push(e.path());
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
        match read_and_lex(&path) {
            Ok((file, _, diags)) => {
                if !diags.is_empty() {
                    status = status.max(REPORTED);
                }
                print_diags(&file, &diags, json, false);
            }
            Err(s) => status = status.max(s),
        }
    }
    status
}

fn lex_file(path: &Path, json: bool) -> u8 {
    let (file, tokens, diags) = match read_and_lex(path) {
        Ok(r) => r,
        Err(s) => return s,
    };
    let dump = tokens_json(&file, &tokens);
    if json {
        println!("{dump}");
    } else {
        for t in dump.as_array().into_iter().flatten() {
            let field = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or_default();
            let value = t
                .get("value")
                .map(|v| format!("  = {v}"))
                .unwrap_or_default();
            println!(
                "{:>7} {:<12} {:?}{}",
                field("at"),
                field("kind"),
                field("text"),
                value
            );
        }
    }
    print_diags(&file, &diags, json, true);
    if diags.is_empty() { OK } else { REPORTED }
}

fn explain(code: &str, json: bool) -> u8 {
    let Some(c) = codes::lookup(&code.to_ascii_uppercase()) else {
        eprintln!("agl: no diagnostic {code} is defined yet");
        return USAGE;
    };
    if json {
        println!("{}", c.to_json());
        return OK;
    }
    println!("{} {}: {}\n\n{}", c.code, c.rule, c.summary, c.explain);
    if c.provisional {
        println!("\n(Provisional code assigned by the bootstrap compiler; see docs/decisions.md.)");
    }
    OK
}
