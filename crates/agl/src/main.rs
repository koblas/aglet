//! `agl`: the AGL toolchain (spec section 14).
//!
//! Bootstrap state: `lex`, `parse`, `check`, `fmt`, `explain`, `api` and
//! `test` (the core language, design 028) work.
//! `check` on a package (a directory with `agl.toml`) also runs the names
//! checks; on anything else it runs the lexer, the parser and formatting.
//! Every other spec command is present and reports that it is not built yet,
//! with exit status 2.

use agl_syntax::fmt::{self, FmtError};
use agl_syntax::{
    Diagnostic, Parsed, SourceFile, Token, codes, diag, lex, load_source, parse_file, tokens_json,
};
use clap::{Parser, Subcommand};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

// `print!` and friends panic when the stream fails, as it does when the
// reader closes the pipe (`agl check | head`, #249). These drop the error:
// the run keeps the status it decided.
macro_rules! out {
    ($($a:tt)*) => {{ let _ = write!(std::io::stdout().lock(), $($a)*); }};
}
macro_rules! outln {
    ($($a:tt)*) => {{ let _ = writeln!(std::io::stdout().lock(), $($a)*); }};
}
macro_rules! err {
    ($($a:tt)*) => {{ let _ = write!(std::io::stderr().lock(), $($a)*); }};
}
macro_rules! errln {
    ($($a:tt)*) => {{ let _ = writeln!(std::io::stderr().lock(), $($a)*); }};
}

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
    /// Run the tests of the package in the current directory.
    Test {
        /// Run only the tests whose qualified name contains this.
        filter: Option<String>,
        /// Not built yet: the test cache (step 8).
        #[arg(long)]
        all: bool,
        /// Seed each test's simulated world (scheduler and `Rand`) with N.
        #[arg(long, value_name = "N")]
        seed: Option<u64>,
        /// Rerun each test under N further seeds; a failure names its seed.
        #[arg(long, value_name = "N")]
        explore: Option<u64>,
        /// Also run the tests of `spec/*.integration.agl` files.
        #[arg(long)]
        integration: bool,
        /// Not built yet: copy counts (step 8).
        #[arg(long)]
        copies: bool,
    },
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
    /// Write the api.agli files, verify them, or label the change since a
    /// revision as patch, minor or major.
    Api {
        /// The package directory.
        path: Option<PathBuf>,
        /// Fail when a committed api.agli file is stale.
        #[arg(long, conflicts_with = "diff")]
        check: bool,
        /// Label the change since a git revision.
        #[arg(long, value_name = "REV")]
        diff: Option<String>,
    },
    /// Print a compact language reference.
    Guide,
}

const OK: u8 = 0;
const REPORTED: u8 = 1;
const USAGE: u8 = 2;

fn main() -> ExitCode {
    let cli = Cli::parse();
    // Lowering, the checker and the evaluator recurse over the program's
    // tree: every command gets the stack their limits are sized for.
    let worker = std::thread::Builder::new()
        .name("agl".into())
        .stack_size(agl_interp::STACK_SIZE)
        .spawn(move || run(cli));
    match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(status)) => ExitCode::from(status),
        _ => {
            errln!("agl: internal error: the command stopped");
            ExitCode::from(USAGE)
        }
    }
}

fn run(cli: Cli) -> u8 {
    match cli.command {
        Command::Check { path } => check(path.as_deref().unwrap_or(Path::new(".")), cli.json),
        Command::Lex { file } => lex_file(&file, cli.json),
        Command::Parse { file } => parse_cmd(&file, cli.json),
        Command::Explain { code } => explain(&code, cli.json),
        Command::Fmt { paths } => fmt_cmd(&paths, cli.json),
        Command::Api { path, check, diff } => api_cmd(
            path.as_deref().unwrap_or(Path::new(".")),
            check,
            diff.as_deref(),
            cli.json,
        ),
        Command::Test {
            filter,
            all,
            seed,
            explore,
            integration,
            copies,
        } => {
            if all || copies {
                errln!("agl: `agl test` takes no --all or --copies yet in the bootstrap compiler");
                USAGE
            } else {
                let opts = TestFlags {
                    filter,
                    integration,
                    seed: seed.unwrap_or(0),
                    explore: explore.unwrap_or(0),
                };
                test_cmd(Path::new("."), &opts, cli.json)
            }
        }
        Command::Fix { .. } | Command::Run { .. } | Command::Build { .. } | Command::Guide => {
            errln!("agl: this command is not implemented yet in the bootstrap compiler");
            USAGE
        }
    }
}

/// Reads one file. `Err` is an I/O failure, already reported. The
/// diagnostic is set when the bytes could not be decoded.
fn read_source(path: &Path) -> Result<(SourceFile, Option<Diagnostic>), u8> {
    let bytes = std::fs::read(path).map_err(|e| {
        errln!("agl: {}: {e}", path.display());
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
            err!("{line}");
        } else {
            out!("{line}");
        }
    }
}

/// Every `.agl` file under `root`, sorted. Symlinked directories are not
/// followed, so a link cycle cannot repeat files.
fn agl_files(root: &Path) -> Vec<PathBuf> {
    files_where(root, &|name| name.ends_with(".agl"))
}

/// Every file called `file` under `root`, sorted.
fn files_named(root: &Path, file: &str) -> Vec<PathBuf> {
    if root.is_file() {
        return Vec::new();
    }
    files_where(root, &|name| name == file)
}

/// Every file under `root` whose name passes `keep`, sorted, skipping
/// hidden directories and `target`. `root` itself when it is a file.
fn files_where(root: &Path, keep: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    fn walk(dir: &Path, keep: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !name.starts_with('.') && name != "target" {
                    walk(&e.path(), keep, out);
                }
            } else if keep(&name) {
                out.push(e.path());
            }
        }
    }
    let mut out = Vec::new();
    if root.is_file() {
        out.push(root.to_path_buf());
    } else {
        walk(root, keep, &mut out);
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
        errln!("agl: no .agl files under {}", root.display());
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
    let src = match read_package(root, manifest) {
        Ok(src) => src,
        Err(status) => return status,
    };
    let report = agl_check::check_package(src);
    print_report(&report, json)
}

/// Reads a package: `agl.toml` and every source file under `src/` and
/// `spec/`. `Err` is a reported failure's exit status.
fn read_package(root: &Path, manifest: &Path) -> Result<agl_check::PackageSource, u8> {
    let manifest = std::fs::read(manifest).map_err(|e| {
        errln!("agl: {}: {e}", manifest.display());
        USAGE
    })?;
    let mut files = Vec::new();
    let paths = agl_files(&root.join("src"))
        .into_iter()
        .chain(agl_files(&root.join("spec")));
    for path in paths {
        let Some(rel) = relative(root, &path) else {
            continue;
        };
        if !agl_check::is_source_path(&rel) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| {
            errln!("agl: {}: {e}", path.display());
            USAGE
        })?;
        files.push((rel, bytes));
    }
    if files.is_empty() {
        errln!("agl: no .agl files under {}/src or spec", root.display());
        return Err(USAGE);
    }
    Ok(agl_check::PackageSource { manifest, files })
}

/// `path` relative to `root`, written with `/`.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Prints a package report; its exit status.
fn print_report(report: &agl_check::Report, json: bool) -> u8 {
    let mut status = OK;
    for r in &report.files {
        if !r.diagnostics.is_empty() {
            status = REPORTED;
        }
        print_diags(&r.file, &r.diagnostics, json, false);
    }
    for m in &report.internal {
        errln!("agl: internal formatter error: {m}");
        status = USAGE;
    }
    status
}

/// The flags of `agl test` that are built.
struct TestFlags {
    filter: Option<String>,
    integration: bool,
    seed: u64,
    explore: u64,
}

/// `agl test` (spec sections 12 and 14, designs 028, 033 and 054): checks
/// the package, lowers it and runs its tests in the interpreter. A package
/// that does not check prints its diagnostics and runs nothing. With
/// `json`, each test is one object per line, then a summary object.
fn test_cmd(root: &Path, flags: &TestFlags, json: bool) -> u8 {
    let manifest = root.join("agl.toml");
    if !manifest.is_file() {
        errln!("agl: {}: not a package (no agl.toml)", root.display());
        return USAGE;
    }
    let src = match read_package(root, &manifest) {
        Ok(src) => src,
        Err(status) => return status,
    };
    let (report, program) = agl_check::lower_package(src);
    let Some(program) = program else {
        let status = print_report(&report, json);
        return if status == OK { REPORTED } else { status };
    };
    // Each result prints as its test ends. A closed pipe (`| head`) is not
    // an error: the run still decides the status.
    let mut out = std::io::stdout().lock();
    let opts = agl_interp::Options {
        filter: flags.filter.as_deref(),
        limits: report.limits,
        integration: flags.integration,
        seed: flags.seed,
        explore: flags.explore,
    };
    let run = agl_interp::run_tests_in(&program, &opts, |r| {
        let line = if json {
            format!("{}\n", r.to_json())
        } else {
            r.render()
        };
        let _ = out.write_all(line.as_bytes());
        let _ = out.flush();
    });
    let summary = if json {
        format!("{}\n", run.summary_json())
    } else {
        run.summary()
    };
    let _ = out.write_all(summary.as_bytes());
    let _ = out.flush();
    let internal = run
        .results
        .iter()
        .flat_map(|r| &r.failures)
        .any(|f| f.kind == agl_interp::FailureKind::Internal);
    if internal {
        USAGE
    } else if run.failed() == 0 {
        OK
    } else {
        REPORTED
    }
}

/// `agl api` (spec section 3): writes each module's `api.agli` and removes
/// one left where no module is; with `--check`, writes nothing and reports
/// E0930 for each stale, missing or orphaned file; with `--diff <rev>`, labels the change since `rev`. A
/// package that does not check gets its diagnostics and no files.
fn api_cmd(root: &Path, check: bool, diff: Option<&str>, json: bool) -> u8 {
    let manifest = root.join("agl.toml");
    if !manifest.is_file() {
        errln!("agl: {}: not a package (no agl.toml)", root.display());
        return USAGE;
    }
    let src = match read_package(root, &manifest) {
        Ok(src) => src,
        Err(status) => return status,
    };
    let (report, files) = agl_check::api_package(src);
    let status = print_report(&report, json);
    // Any diagnostic, a warning included, means no files: never treat that
    // as "no modules" and remove every committed file.
    let Some(files) = files else {
        return if status == OK { REPORTED } else { status };
    };
    if status != OK {
        return status;
    }
    if let Some(rev) = diff {
        return api_diff(root, rev, &files, json);
    }
    let existing = match committed_api(root) {
        Ok(f) => f,
        Err(status) => return status,
    };
    if check {
        let reports = agl_check::api::check(&files, &existing);
        for r in &reports {
            print_diags(&r.file, &r.diagnostics, json, false);
        }
        return if reports.is_empty() { OK } else { REPORTED };
    }
    let stale = agl_check::api::stale(&files, &existing);
    for (path, why) in &stale {
        let full = root.join(path);
        let done = match why {
            agl_check::api::Stale::Orphan => std::fs::remove_file(&full).map(|()| "removed"),
            _ => match files.iter().find(|f| &f.path == path) {
                Some(f) => std::fs::write(&full, &f.text).map(|()| "wrote"),
                None => continue,
            },
        };
        match done {
            Ok(what) if json => outln!("{}", serde_json::json!({ "file": path, "action": what })),
            Ok(what) => outln!("{what} {path}"),
            Err(e) => {
                errln!("agl: {}: {e}", full.display());
                return USAGE;
            }
        }
    }
    OK
}

/// Every `api.agli` under `root/src`, as committed.
fn committed_api(root: &Path) -> Result<Vec<agl_check::api::ApiFile>, u8> {
    let mut out = Vec::new();
    for path in files_named(&root.join("src"), "api.agli") {
        let Some(rel) = relative(root, &path) else {
            continue;
        };
        let text = std::fs::read_to_string(&path).map_err(|e| {
            errln!("agl: {}: {e}", path.display());
            USAGE
        })?;
        out.push(agl_check::api::ApiFile { path: rel, text });
    }
    Ok(out)
}

/// `agl api --diff <rev>`: the interface files committed at `rev`, read
/// with git, against `files`; prints the label, then each change.
fn api_diff(root: &Path, rev: &str, files: &[agl_check::api::ApiFile], json: bool) -> u8 {
    let git = |args: &[&str]| -> Result<String, u8> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .map_err(|e| {
                errln!("agl: git: {e}");
                USAGE
            })?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            if args.first() == Some(&"rev-parse") && why.trim().is_empty() {
                errln!("agl: unknown revision `{rev}`");
            } else {
                errln!("agl: git {}: {}", args.join(" "), why.trim());
            }
            return Err(USAGE);
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let run = || -> Result<Vec<agl_check::api::ApiFile>, u8> {
        let commit = format!("{rev}^{{commit}}");
        git(&["rev-parse", "--verify", "--quiet", &commit])?;
        // `-z`: names unquoted, so a non-ASCII path is not dropped.
        let listed = git(&[
            "ls-tree",
            "-r",
            "-z",
            "--name-only",
            "--full-name",
            rev,
            "--",
            "src",
        ])?;
        // Paths relative to the package, which may sit below the repository root.
        let prefix = git(&["rev-parse", "--show-prefix"])?.trim().to_string();
        let mut old = Vec::new();
        for full in listed.split('\0').filter(|p| p.ends_with("/api.agli")) {
            let Some(path) = full.strip_prefix(&prefix) else {
                continue;
            };
            let text = git(&["show", &format!("{rev}:{full}")])?;
            old.push(agl_check::api::ApiFile {
                path: path.to_string(),
                text,
            });
        }
        Ok(old)
    };
    let old = match run() {
        Ok(o) => o,
        Err(status) => return status,
    };
    // With nothing to compare, every item would read as added, and a
    // removal as minor.
    if old.is_empty() {
        errln!("agl: {rev} has no api.agli files under src/ to compare with");
        return USAGE;
    }
    let (label, changes) = agl_check::api::diff::classify(&old, files);
    if json {
        let list: Vec<_> = changes
            .iter()
            .map(|c| serde_json::json!({ "module": c.module, "item": c.key, "change": c.kind.as_str() }))
            .collect();
        outln!(
            "{}",
            serde_json::json!({ "label": label.as_str(), "changes": list })
        );
    } else {
        outln!("{}", label.as_str());
        for c in &changes {
            outln!("  {} {}.{}", c.kind.as_str(), c.module, c.key);
        }
    }
    OK
}

/// Reports a formatter failure that is not the input's fault.
fn internal(path: &Path, message: &str) -> u8 {
    errln!(
        "agl: {}: internal formatter error: {message}",
        path.display()
    );
    USAGE
}

/// `agl fmt`: rewrites each file that is not in canonical form. A file with
/// syntax errors is left alone and its diagnostics are printed (exit 1); a
/// formatter failure is reported and gives exit 2 at the end. A file in a
/// package also loses the conversions to the type their value already
/// has, when the package can be read and its files parse: that type pass
/// is best effort, and without it the file is only formatted (design 050).
fn fmt_cmd(paths: &[PathBuf], json: bool) -> u8 {
    let default = [PathBuf::from(".")];
    let roots = if paths.is_empty() {
        &default[..]
    } else {
        paths
    };
    let mut status = OK;
    let mut packages = Rewrites::default();
    for root in roots {
        let files = agl_files(root);
        if files.is_empty() {
            errln!("agl: no .agl files under {}", root.display());
            status = status.max(USAGE);
        }
        for path in files {
            let edits = packages.of(&path);
            status = status.max(fmt_file(&path, &edits, json));
        }
    }
    status
}

/// The typed canonical-form edits of the packages `agl fmt` meets (design
/// 050): each package is checked once, and its files' rewrites kept by
/// canonical path.
#[derive(Default)]
struct Rewrites {
    checked: std::collections::HashSet<PathBuf>,
    files: std::collections::HashMap<PathBuf, Vec<Vec<diag::Edit>>>,
}

impl Rewrites {
    /// The rewrites of the file at `path`: none for a file outside any
    /// package or outside its package's `src/` and `spec/`, nor when the
    /// package cannot be read or does not parse.
    fn of(&mut self, path: &Path) -> Vec<Vec<diag::Edit>> {
        let Ok(path) = std::fs::canonicalize(path) else {
            return Vec::new();
        };
        let Some(root) = path
            .ancestors()
            .skip(1)
            .find(|d| d.join("agl.toml").is_file())
        else {
            return Vec::new();
        };
        if self.checked.insert(root.to_path_buf()) {
            self.check(root);
        }
        self.files.remove(&path).unwrap_or_default()
    }

    fn check(&mut self, root: &Path) {
        let Ok(src) = read_package(root, &root.join("agl.toml")) else {
            return;
        };
        let report = agl_check::check_package(src);
        for f in report.files {
            if !f.rewrites.is_empty() {
                self.files.insert(root.join(f.file.name()), f.rewrites);
            }
        }
    }
}

fn fmt_file(path: &Path, rewrites: &[Vec<diag::Edit>], json: bool) -> u8 {
    let (file, load_error) = match read_source(path) {
        Ok(r) => r,
        Err(s) => return s,
    };
    if let Some(d) = load_error {
        print_diags(&file, &[d], json, true);
        return REPORTED;
    }
    let fixes: Vec<&[diag::Edit]> = rewrites.iter().map(Vec::as_slice).collect();
    let rewritten = diag::apply_fixes(file.text(), &fixes);
    match fmt::format(&rewritten) {
        Ok(out) if out == file.text() => OK,
        Ok(out) => match replace_file(path, &out) {
            Ok(()) => OK,
            Err(e) => {
                errln!("agl: {}: {e}", path.display());
                USAGE
            }
        },
        Err(FmtError::Syntax(diags)) => {
            print_diags(&file, &diags, json, true);
            errln!(
                "agl: {}: not formatted because it has syntax errors",
                path.display()
            );
            REPORTED
        }
        Err(FmtError::Internal(m)) => internal(path, &m),
    }
}

/// Writes `text` to a temporary file beside `path`, then renames it over
/// `path`, so an interrupted write never leaves a truncated file. A
/// symlink is written through: its target is the file replaced (FMT-S).
fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    let path = &std::fs::canonicalize(path)?;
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
            out!("{}", p.tree.to_json(&file, &p.tokens));
        } else {
            out!("{}", p.tree.to_text(&file, &p.tokens));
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
        outln!("{dump}");
    } else {
        for t in dump.as_array().into_iter().flatten() {
            let field = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or_default();
            let value = t
                .get("value")
                .map(|v| format!("  = {v}"))
                .unwrap_or_default();
            outln!(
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
        errln!("agl: no diagnostic {code} is defined yet");
        return USAGE;
    };
    if json {
        outln!("{}", c.to_json());
        return OK;
    }
    outln!("{} {}: {}\n\n{}", c.code, c.rule, c.summary, c.explain);
    if c.provisional {
        outln!("\n(Provisional code assigned by the bootstrap compiler; see docs/decisions.md.)");
    }
    OK
}
