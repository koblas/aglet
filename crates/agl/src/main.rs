//! `agl`: the AGL toolchain (spec section 14).
//!
//! Bootstrap state: `lex`, `parse`, `check`, `fmt` and `explain` work.
//! `check` on a package (a directory with `agl.toml`) also runs the names
//! checks; on anything else it runs the lexer, the parser and formatting.
//! Every other spec command is present and reports that it is not built yet,
//! with exit status 2.

use agl_syntax::fmt::{self, FmtError};
use agl_syntax::{
    Diagnostic, Parsed, SourceFile, Token, codes, diag, lex, load_source, parse_file, tokens_json,
};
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
    /// Parse and check. A directory with `agl.toml` is checked as a package.
    Check { path: Option<PathBuf> },
    /// Print the token stream of one file (bootstrap debugging aid).
    Lex { file: PathBuf },
    /// Print the syntax tree of one file (bootstrap debugging aid).
    Parse { file: PathBuf },
    /// Print the rule, an example and the fix for one diagnostic.
    Explain { code: String },
    /// Apply safe fixes.
    Fix {
        #[arg(long)]
        review: bool,
    },
    /// Rewrite files into canonical form.
    Fmt { paths: Vec<PathBuf> },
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
        Command::Parse { file } => parse_cmd(&file, cli.json),
        Command::Explain { code } => explain(&code, cli.json),
        Command::Fmt { paths } => fmt_cmd(&paths, cli.json),
        Command::Fix { .. }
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

/// Reads one file. `Err` is an I/O failure, already reported. The
/// diagnostic is set when the bytes could not be decoded.
fn read_source(path: &Path) -> Result<(SourceFile, Option<Diagnostic>), u8> {
    let bytes = std::fs::read(path).map_err(|e| {
        eprintln!("agl: {}: {e}", path.display());
        USAGE
    })?;
    Ok(load_source(&path.display().to_string(), bytes))
}

/// Reads and lexes one file: its tokens (empty when it could not be decoded)
/// and its diagnostics, sorted.
fn read_and_lex(path: &Path) -> Result<(SourceFile, Vec<Token>, Vec<Diagnostic>), u8> {
    let (file, load_error) = read_source(path)?;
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

/// Reads and parses one file as a whole file. `Parsed` is `None` when the
/// bytes could not be decoded; the diagnostics are then the decoding error.
fn read_and_parse(path: &Path) -> Result<(SourceFile, Option<Parsed>, Vec<Diagnostic>), u8> {
    let (file, load_error) = read_source(path)?;
    if let Some(d) = load_error {
        return Ok((file, None, vec![d]));
    }
    let mut parsed = parse_file(file.text());
    let diags = std::mem::take(&mut parsed.diagnostics);
    Ok((file, Some(parsed), diags))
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
    let manifest = root.join("agl.toml");
    if root.is_dir() && manifest.is_file() {
        return check_package(root, &manifest, json);
    }
    let files = agl_files(root);
    if files.is_empty() {
        eprintln!("agl: no .agl files under {}", root.display());
        return USAGE;
    }
    let mut status = OK;
    for path in files {
        let (file, load_error) = match read_source(&path) {
            Ok(r) => r,
            Err(s) => {
                status = status.max(s);
                continue;
            }
        };
        let diags = match load_error {
            Some(d) => vec![d],
            None => match fmt::check_file(file.text()) {
                Ok(d) => d,
                Err(m) => {
                    status = status.max(internal(&path, &m));
                    continue;
                }
            },
        };
        if !diags.is_empty() {
            status = status.max(REPORTED);
        }
        print_diags(&file, &diags, json, false);
    }
    status
}

/// `agl check` on a package: `agl.toml` and every `.agl` file under `src/`
/// and `spec/`.
fn check_package(root: &Path, manifest: &Path, json: bool) -> u8 {
    let manifest = match std::fs::read(manifest) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("agl: {}: {e}", manifest.display());
            return USAGE;
        }
    };
    let mut files = Vec::new();
    let paths = agl_files(&root.join("src"))
        .into_iter()
        .chain(agl_files(&root.join("spec")));
    for path in paths {
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if !agl_check::is_source_path(&rel) {
            continue;
        }
        match std::fs::read(&path) {
            Ok(bytes) => files.push((rel, bytes)),
            Err(e) => {
                eprintln!("agl: {}: {e}", path.display());
                return USAGE;
            }
        }
    }
    if files.is_empty() {
        eprintln!("agl: no .agl files under {}/src or spec", root.display());
        return USAGE;
    }
    let report = agl_check::check_package(agl_check::PackageSource { manifest, files });
    let mut status = OK;
    for r in &report.files {
        if !r.diagnostics.is_empty() {
            status = REPORTED;
        }
        print_diags(&r.file, &r.diagnostics, json, false);
    }
    for m in &report.internal {
        eprintln!("agl: internal formatter error: {m}");
        status = USAGE;
    }
    status
}

/// Reports a formatter failure that is not the input's fault.
fn internal(path: &Path, message: &str) -> u8 {
    eprintln!(
        "agl: {}: internal formatter error: {message}",
        path.display()
    );
    USAGE
}

/// `agl fmt`: rewrites each file that is not in canonical form. A file with
/// syntax errors is left alone and its diagnostics are printed (exit 1); a
/// formatter failure is reported and gives exit 2 at the end.
fn fmt_cmd(paths: &[PathBuf], json: bool) -> u8 {
    let default = [PathBuf::from(".")];
    let roots = if paths.is_empty() {
        &default[..]
    } else {
        paths
    };
    let mut status = OK;
    for root in roots {
        let files = agl_files(root);
        if files.is_empty() {
            eprintln!("agl: no .agl files under {}", root.display());
            status = status.max(USAGE);
        }
        for path in files {
            status = status.max(fmt_file(&path, json));
        }
    }
    status
}

fn fmt_file(path: &Path, json: bool) -> u8 {
    let (file, load_error) = match read_source(path) {
        Ok(r) => r,
        Err(s) => return s,
    };
    if let Some(d) = load_error {
        print_diags(&file, &[d], json, true);
        return REPORTED;
    }
    match fmt::format(file.text()) {
        Ok(out) if out == file.text() => OK,
        Ok(out) => match replace_file(path, &out) {
            Ok(()) => OK,
            Err(e) => {
                eprintln!("agl: {}: {e}", path.display());
                USAGE
            }
        },
        Err(FmtError::Syntax(diags)) => {
            print_diags(&file, &diags, json, true);
            eprintln!(
                "agl: {}: not formatted because it has syntax errors",
                path.display()
            );
            REPORTED
        }
        Err(FmtError::Internal(m)) => internal(path, &m),
    }
}

/// Writes `text` to a temporary file beside `path`, then renames it over
/// `path`, so an interrupted write never leaves a truncated file.
fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.agl-fmt.tmp"));
    let result = std::fs::write(&tmp, text)
        .and_then(|()| match std::fs::metadata(path) {
            Ok(meta) => std::fs::set_permissions(&tmp, meta.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        // Best effort: the error to report is the one already in `result`.
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn parse_cmd(path: &Path, json: bool) -> u8 {
    let (file, parsed, diags) = match read_and_parse(path) {
        Ok(r) => r,
        Err(s) => return s,
    };
    if let Some(p) = &parsed {
        if json {
            print!("{}", p.tree.to_json(&file, &p.tokens));
        } else {
            print!("{}", p.tree.to_text(&file, &p.tokens));
        }
    }
    print_diags(&file, &diags, json, true);
    if diags.is_empty() { OK } else { REPORTED }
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
