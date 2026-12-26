//! `agl`: the AGL toolchain (spec section 14).
//!
//! Bootstrap state: `lex`, `parse`, `check`, `fix`, `fmt`, `explain`, `api`,
//! `test` (the core language, design 028) and `run` (design 586) work, and
//! `guide` prints the language reference.
//! `check` runs the full package check: on a package (a directory with
//! `agl.toml`), on the package a file belongs to, or on a file alone as a
//! package of one module (design 800).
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

use agl::cache;
use agl::driver::{self, agl_files, files_where, relative};
use agl::guide;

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

mod query;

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
    /// Apply the safe fixes of the package in the current directory.
    Fix {
        /// Also apply review fixes, which change behaviour or guess intent.
        #[arg(long)]
        review: bool,
    },
    /// Rewrite the layout of files into canonical form; `agl fix` applies the code rewrites.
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
    /// Compile `main` to a native executable through LLVM (clang, or
    /// `$AGL_CLANG`).
    Build {
        /// Optimise further than a plain build, and reject every `todo` left
        /// in the package.
        #[arg(long)]
        release: bool,
        /// Where to write the executable; `target/<package name>` by default.
        #[arg(short = 'o', long = "output")]
        output: Option<PathBuf>,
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
    /// Answer a question about the package in the current directory.
    Query {
        #[command(subcommand)]
        kind: QueryKind,
    },
}

#[derive(Subcommand)]
enum QueryKind {
    /// List each integer operation of a function that keeps its overflow
    /// check.
    Overflow {
        /// The function: its qualified name, or the end of one after a `.`.
        func: String,
    },
    /// Say what the checker knows about an integer expression, and why.
    Interval {
        /// The place: `path:line:col`, as diagnostics print it.
        place: String,
    },
    /// List every member of a type: fields, methods, associated functions
    /// and the interfaces it implements.
    Members { name: String },
    /// Show where a name is declared, with its signature and doc comment.
    Def { name: String },
    /// List every use of a function, method or constant.
    Refs { name: String },
    /// List every call of a function or method.
    Callers { name: String },
    /// List the types that implement an interface, or the interfaces a
    /// type implements.
    Impls { name: String },
    /// List the functions and methods whose signature fits a shape such
    /// as `String, String -> Int`, or failing those the closest ones.
    Find {
        /// The shape: `[types] -> result`; single capitals are type
        /// parameters, and `...` as the result matches any.
        #[arg(allow_hyphen_values = true)]
        shape: String,
        /// Only items of this module: `prelude`, `std.<m>`, a package
        /// module path, or a dependency's handle.
        #[arg(long = "in", value_name = "MODULE")]
        within: Option<String>,
    },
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
        Command::Fix { review } => fix_cmd(Path::new("."), review, cli.json),
        Command::Query {
            kind: QueryKind::Overflow { func },
        } => query_overflow(Path::new("."), &func, cli.json),
        Command::Query {
            kind: QueryKind::Interval { place },
        } => query_interval(Path::new("."), &place, cli.json),
        Command::Query {
            kind: QueryKind::Members { name },
        } => query::run(Path::new("."), query::Ask::Members, &name, cli.json),
        Command::Query {
            kind: QueryKind::Def { name },
        } => query::run(Path::new("."), query::Ask::Def, &name, cli.json),
        Command::Query {
            kind: QueryKind::Refs { name },
        } => query::run(Path::new("."), query::Ask::Refs, &name, cli.json),
        Command::Query {
            kind: QueryKind::Callers { name },
        } => query::run(Path::new("."), query::Ask::Callers, &name, cli.json),
        Command::Query {
            kind: QueryKind::Impls { name },
        } => query::run(Path::new("."), query::Ask::Impls, &name, cli.json),
        Command::Query {
            kind: QueryKind::Find { shape, within },
        } => query::run_find(Path::new("."), &shape, within.as_deref(), cli.json),
        Command::Run { args } => run_cmd(Path::new("."), &args, cli.json),
        Command::Guide => guide_cmd(cli.json),
        Command::Build { release, output } => {
            build_cmd(Path::new("."), release, output.as_deref(), cli.json)
        }
    }
}

/// `agl build` (DOC-SPEC 14, 15; design 707): the package checked and
/// lowered as `agl run` does, then `main` compiled through LLVM to
/// `output`, `target/<package name>` by default (BK-3). What the backend
/// does not compile yet stops it with status 2 before anything is written.
/// A `release` is optimised further, and a `todo` left in the package stops
/// it with its diagnostic (BK-140).
fn build_cmd(root: &Path, release: bool, output: Option<&Path>, json: bool) -> u8 {
    let (mut report, program) = match lower_root(root, json) {
        Ok(lowered) => lowered,
        Err(status) => return status,
    };
    let level = if release {
        report.refuse_todo();
        if !report.is_clean() {
            return print_report(&report, json);
        }
        driver::Level::Release
    } else {
        driver::Level::Plain
    };
    let out = match output {
        Some(p) => p.to_path_buf(),
        None => {
            let name = package_name(&root.join("agl.toml")).unwrap_or_else(|| "main".into());
            root.join("target").join(name)
        }
    };
    let opts = agl_llvm::Options {
        naive_counts: std::env::var_os("AGL_BUILD_NAIVE_COUNTS").is_some_and(|v| v == "1"),
        ..driver::options(report.limits)
    };
    match driver::link_at(&program, &out, opts, level) {
        Ok(()) => OK,
        Err(line) => {
            errln!("{line}");
            USAGE
        }
    }
}

/// The `[package]` `name` of manifest `path`.
fn package_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let table: toml::Table = text.parse().ok()?;
    let name = table.get("package")?.get("name")?.as_str()?;
    Some(name.to_string())
}

/// `agl guide`: prints the language reference; with `json`, one object
/// holding its sections.
fn guide_cmd(json: bool) -> u8 {
    let text = guide::strip(guide::SOURCE);
    if !json {
        out!("{text}");
        return OK;
    }
    match guide::split(&text) {
        Ok(g) => {
            outln!("{}", g.to_json());
            OK
        }
        Err(e) => {
            errln!("agl: guide: {e}");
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

/// Every file called `file` under `root`, sorted.
fn files_named(root: &Path, file: &str) -> Vec<PathBuf> {
    if root.is_file() {
        return Vec::new();
    }
    files_where(root, &|name| name == file)
}

/// What `agl check` checks for a path with no `agl.toml` of its own
/// (design 800): the files of one package, each with its package-relative
/// path, or one file alone.
enum CheckUnit {
    Package {
        root: PathBuf,
        files: Vec<(PathBuf, String)>,
    },
    Lone(PathBuf),
}

/// `agl check [path]` (DOC-SPEC 14). A directory with `agl.toml` is checked
/// as a package. Any other path's `.agl` files are grouped by the package
/// that reads them, each package checked once (CKF-1, CKF-3); every other
/// file is checked alone (CKF-2, CKF-5). Units print in the order their
/// first file was found.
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
    let mut units: Vec<CheckUnit> = Vec::new();
    for path in files {
        let Some((pkg, rel)) = driver::enclosing_package(&path) else {
            units.push(CheckUnit::Lone(path));
            continue;
        };
        let group = units.iter_mut().find_map(|u| match u {
            CheckUnit::Package { root, files } if *root == pkg => Some(files),
            _ => None,
        });
        match group {
            Some(files) => files.push((path, rel)),
            None => units.push(CheckUnit::Package {
                root: pkg,
                files: vec![(path, rel)],
            }),
        }
    }
    let under = root.is_dir().then(|| driver::absolute(root));
    let mut status = OK;
    for unit in units {
        let s = match unit {
            CheckUnit::Lone(path) => check_lone(&path, json),
            CheckUnit::Package { root: pkg, files } => {
                let whole = under.as_ref().is_some_and(|d| pkg.starts_with(d));
                check_in_package(&pkg, &files, whole, json)
            }
        };
        status = status.max(s);
    }
    status
}

/// `agl check` on files of the package at absolute `root`, each reached by
/// the path paired with its package-relative one (CKF-1). The package is
/// checked once with its dependencies. With `whole`, every file's
/// diagnostics print (CKF-3); otherwise only the named files' do, and one
/// stderr line counts the rest. Each prints under the path it was reached
/// by, the package root as reached joined to its own path (CKF-4). The status is the whole package's.
/// A named file the package did not read is checked alone after it.
fn check_in_package(root: &Path, files: &[(PathBuf, String)], whole: bool, json: bool) -> u8 {
    let shown = files
        .first()
        .and_then(|(reached, rel)| reached_root(reached, rel))
        .unwrap_or_else(|| root.to_path_buf());
    let src = match read_package(&shown, &shown.join("agl.toml")) {
        Ok(src) => src,
        Err(status) => return status,
    };
    let report = match load_with_dependencies(&shown, src) {
        Ok(build) => cache::check(&shown, build),
        Err(status) => return status,
    };
    // A named file is the package's when the package read it: the report
    // holds its package-relative path and that path is the same file. One
    // reached through a symlinked directory, which the package does not
    // follow, or through `..` after a symlink, is checked alone (CKF-2).
    let (members, strays): (Vec<_>, Vec<_>) = files.iter().partition(|(reached, rel)| {
        report.files.iter().any(|r| r.file.name() == rel) && same_file(reached, &shown.join(rel))
    });
    let mut status = OK;
    let mut hidden = 0;
    for r in &report.files {
        if r.diagnostics.is_empty() {
            continue;
        }
        status = REPORTED;
        let reached = if whole {
            Some(shown.join(r.file.name()))
        } else {
            members
                .iter()
                .find(|(_, rel)| r.file.name() == rel)
                .map(|(reached, _)| reached.clone())
        };
        match reached {
            Some(reached) => {
                let file = SourceFile::new(reached.display().to_string(), r.file.text());
                print_diags(&file, &r.diagnostics, json, false);
            }
            None => hidden += r.diagnostics.len(),
        }
    }
    for m in &report.internal {
        errln!("agl: internal formatter error: {m}");
        status = USAGE;
    }
    if hidden > 0 {
        let noun = if hidden == 1 {
            "diagnostic"
        } else {
            "diagnostics"
        };
        let at = shown.display().to_string();
        let at = if at.contains(char::is_whitespace) {
            format!("{at:?}")
        } else {
            at
        };
        errln!("agl: {at}: {hidden} {noun} in other files; agl check {at} lists them");
    }
    for (path, _) in strays {
        status = status.max(check_lone(path, json));
    }
    status
}

/// Whether `a` and `b` name the same existing file, symlinks resolved.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The package root as the user reached it: `reached`, a file whose
/// package-relative path is `rel`, without `rel`'s components; `.` when
/// nothing is left. `None` when `reached` does not end with `rel`.
fn reached_root(reached: &Path, rel: &str) -> Option<PathBuf> {
    if !reached.ends_with(rel) {
        return None;
    }
    let up = rel.split('/').count();
    let root = reached.ancestors().nth(up)?;
    Some(if root.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        root.to_path_buf()
    })
}

/// `agl check` on a file in no package (CKF-2): checked as a package of
/// one module, named and placed by its `module` line, against std. The
/// synthetic manifest's diagnostics move to the module line's first
/// segment. A file whose `module` line cannot be read gets the syntax and
/// layout check alone.
fn check_lone(path: &Path, json: bool) -> u8 {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            errln!("agl: {}: {e}", path.display());
            return USAGE;
        }
    };
    let (file, load_error) = load_source(&path.display().to_string(), bytes);
    if let Some(d) = load_error {
        print_diags(&file, &[d], json, false);
        return REPORTED;
    }
    let parsed = parse_file(file.text());
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let placed = driver::module_line(&parsed, file.text())
        .and_then(|(segments, at)| Some((driver::lone_place(&segments, &name)?, at)));
    let Some(((package, rel), at)) = placed else {
        return check_syntax(path, &file, json);
    };
    let manifest =
        format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2027\"\n");
    let src = agl_check::PackageSource {
        manifest: manifest.into_bytes(),
        files: vec![(rel.clone(), file.text().as_bytes().to_vec())],
    };
    // The synthetic manifest names no dependencies, so no path is read
    // relative to the root.
    let mut report = match check_with_dependencies(Path::new("."), src) {
        Ok(report) => report,
        Err(status) => return status,
    };
    let mut moved = Vec::new();
    for r in report.files.iter_mut().filter(|r| r.file.name() != rel) {
        moved.extend(r.diagnostics.drain(..).map(|d| Diagnostic {
            code: d.code,
            severity: d.severity,
            message: d.message,
            span: at,
            related: Vec::new(),
            fixes: Vec::new(),
            interval: None,
        }));
    }
    // The report holds a `FileReport` for every file it was given.
    let Some(r) = report.files.iter_mut().find(|r| r.file.name() == rel) else {
        errln!(
            "agl: {}: internal error: the check has no report for this file",
            path.display()
        );
        return USAGE;
    };
    r.diagnostics.append(&mut moved);
    diag::sort(&mut r.diagnostics);
    r.file = SourceFile::new(path.display().to_string(), r.file.text());
    print_report(&report, json)
}

/// The syntax and layout check of one file, for a file `agl check` cannot
/// place in a package: its lexer, parser and formatting diagnostics.
fn check_syntax(path: &Path, file: &SourceFile, json: bool) -> u8 {
    let diags = match fmt::check_file(file.text()) {
        Ok(d) => d,
        Err(m) => return internal(path, &m),
    };
    print_diags(file, &diags, json, false);
    if diags.is_empty() { OK } else { REPORTED }
}

/// `agl check` on a package: `agl.toml` and every `.agl` file under `src/`
/// and `spec/`. Reuses what earlier runs on it kept ([`agl::cache`]).
fn check_package(root: &Path, manifest: &Path, json: bool) -> u8 {
    let src = match read_package(root, manifest) {
        Ok(src) => src,
        Err(status) => return status,
    };
    match load_with_dependencies(root, src) {
        Ok(build) => print_report(&cache::check(root, build), json),
        Err(status) => status,
    }
}

/// The check of the package at `root` with its path dependencies loaded
/// (design 62). `Err` is the exit status after a dependency file that
/// exists could not be read, which is reported.
fn check_with_dependencies(
    root: &Path,
    src: agl_check::PackageSource,
) -> Result<agl_check::Report, u8> {
    load_with_dependencies(root, src).map(agl_check::build::check_build)
}

/// The build of the package at `root`: it and the path dependencies its
/// manifests reach (design 62). `Err` is the exit status after a
/// dependency file that exists could not be read, which is reported.
fn load_with_dependencies(
    root: &Path,
    src: agl_check::PackageSource,
) -> Result<agl_check::build::Build, u8> {
    driver::load_with_dependencies(root, src).map_err(|failed| {
        for e in &failed {
            errln!("agl: {e}");
        }
        USAGE
    })
}

/// The check `agl fix` repairs: `agl check`'s, without the diagnostics
/// about dependencies, which no edit of the package's files fixes.
fn check_for_fix(root: &Path, src: agl_check::PackageSource) -> Result<agl_check::Report, u8> {
    let mut report = check_with_dependencies(root, src)?;
    if let Some(manifest) = report.files.first_mut() {
        manifest
            .diagnostics
            .retain(|d| !agl_check::build::is_build_diagnostic(d.code));
    }
    Ok(report)
}

/// A backstop on `agl fix`'s passes. Nested fixes land one level a pass
/// (an inner fix overlaps the outer one and waits), so a pass count is no
/// measure of a fault; a file that comes back to a text it had is. This
/// only stops a fix that keeps growing its file without repeating.
const MAX_FIX_PASSES: usize = 100;

/// `agl fix [--review]` (spec section 14, design 066): applies, in each
/// `src/` and `spec/` file of the package, one fix of each diagnostic,
/// every fix whole or not at all, and repeats until a pass changes nothing.
/// A fix that overlaps one taken before it waits for the next pass. Prints
/// each file it rewrote, then the diagnostics that remain, as `agl check`
/// does; exit 1 when any remain. Fixes that undo each other are an internal
/// error, exit 2.
fn fix_cmd(root: &Path, review: bool, json: bool) -> u8 {
    let manifest = root.join("agl.toml");
    if !manifest.is_file() {
        errln!("agl: {}: not a package (no agl.toml)", root.display());
        return USAGE;
    }
    let mut check = || read_package(root, &manifest).and_then(|src| check_for_fix(root, src));
    let mut write = |name: &str, text: &str| {
        let path = root.join(name);
        replace_file(&path, text).map_err(|e| {
            errln!("agl: {}: {e}", path.display());
            USAGE
        })
    };
    let outcome = fix_package(&mut check, &mut write, review);
    for name in &outcome.fixed {
        if json {
            outln!("{}", serde_json::json!({ "file": name, "action": "fixed" }));
        } else {
            outln!("fixed {name}");
        }
    }
    match outcome.end {
        FixEnd::Settled(report) => print_report(&report, json),
        FixEnd::Unsettled => {
            errln!(
                "agl: internal error: fixes keep changing a file (a fix undoes another, or {MAX_FIX_PASSES} passes ran); {} file(s) already rewritten",
                outcome.fixed.len()
            );
            USAGE
        }
        FixEnd::Failed(status) => {
            if !outcome.fixed.is_empty() {
                errln!(
                    "agl: stopped after rewriting {} file(s), listed above",
                    outcome.fixed.len()
                );
            }
            status
        }
    }
}

/// What [`fix_package`] did: the files it rewrote, by path, and how it
/// stopped.
struct FixOutcome {
    fixed: std::collections::BTreeSet<String>,
    end: FixEnd,
}

enum FixEnd {
    /// A pass changed nothing; the report of the text as it now is.
    Settled(agl_check::Report),
    /// A fix would bring a file back to a text it had, or the backstop
    /// was reached.
    Unsettled,
    /// Reading or writing failed, already reported; the exit status.
    Failed(u8),
}

/// The passes of `agl fix`: `check` reads and checks the package, and
/// `write` replaces one file's text. A file is only rewritten from a
/// report of its current text, so no span meets text it was not computed
/// for.
fn fix_package(
    check: &mut dyn FnMut() -> Result<agl_check::Report, u8>,
    write: &mut dyn FnMut(&str, &str) -> Result<(), u8>,
    review: bool,
) -> FixOutcome {
    let mut fixed = std::collections::BTreeSet::new();
    // Every text each file has had, so a cycle is seen when it closes.
    let mut seen: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    for pass in 0..=MAX_FIX_PASSES {
        let report = match check() {
            Ok(r) => r,
            Err(status) => {
                return FixOutcome {
                    fixed,
                    end: FixEnd::Failed(status),
                };
            }
        };
        let mut changes = Vec::new();
        for f in &report.files {
            let name = f.file.name();
            if !agl_check::is_source_path(name) {
                continue;
            }
            let fixes = chosen_fixes(&f.diagnostics, review);
            if fixes.is_empty() {
                continue;
            }
            let text = diag::apply_fixes(f.file.text(), &fixes);
            if text == f.file.text() {
                continue;
            }
            let had = seen.entry(name.to_string()).or_default();
            had.insert(f.file.text().to_string());
            if !had.insert(text.clone()) {
                return FixOutcome {
                    fixed,
                    end: FixEnd::Unsettled,
                };
            }
            changes.push((name.to_string(), text));
        }
        if changes.is_empty() {
            return FixOutcome {
                fixed,
                end: FixEnd::Settled(report),
            };
        }
        // The check after the last pass allowed still found work: stop
        // before writing it.
        if pass == MAX_FIX_PASSES {
            break;
        }
        for (name, text) in changes {
            if let Err(status) = write(&name, &text) {
                return FixOutcome {
                    fixed,
                    end: FixEnd::Failed(status),
                };
            }
            fixed.insert(name);
        }
    }
    FixOutcome {
        fixed,
        end: FixEnd::Unsettled,
    }
}

/// One fix per diagnostic, in report order: its first `safe` fix, else,
/// with `review`, its first `review` fix. A diagnostic's fixes are
/// alternatives (E0052 offers `&&` or parentheses), so at most one applies.
fn chosen_fixes(diags: &[Diagnostic], review: bool) -> Vec<&[diag::Edit]> {
    fn first(a: diag::Applicability, d: &Diagnostic) -> Option<&diag::Fix> {
        d.fixes.iter().find(|f| f.applicability == a)
    }
    diags
        .iter()
        .filter_map(|d| {
            first(diag::Applicability::Safe, d)
                .or_else(|| first(diag::Applicability::Review, d).filter(|_| review))
        })
        .map(|f| f.edits.as_slice())
        .collect()
}

/// Reads a package: `agl.toml` and every source file under `src/` and
/// `spec/`. `Err` is a reported failure's exit status.
fn read_package(root: &Path, manifest: &Path) -> Result<agl_check::PackageSource, u8> {
    driver::read_package(root, manifest).map_err(|e| {
        errln!("agl: {e}");
        USAGE
    })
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
/// with a diagnostic other than `format` prints its diagnostics and runs
/// nothing. With
/// `json`, each test is one object per line, then a summary object.
fn test_cmd(root: &Path, flags: &TestFlags, json: bool) -> u8 {
    let (report, program) = match lower_root(root, json) {
        Ok(lowered) => lowered,
        Err(status) => return status,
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

/// `agl run [-- args]` (spec sections 3 and 14; design 586): checks and
/// lowers the package as `agl test` does, then runs its `main` with the
/// real `Io` and `args`, and exits with the status the run gives. A
/// package with a diagnostic other than `format` prints its diagnostics
/// and runs nothing;
/// only those follow `json` (decision AR-12).
fn run_cmd(root: &Path, args: &[String], json: bool) -> u8 {
    let (report, program) = match lower_root(root, json) {
        Ok(lowered) => lowered,
        Err(status) => return status,
    };
    let end = agl_interp::run_main(&program, args, report.limits);
    for line in &end.lines {
        errln!("{line}");
    }
    end.status
}

/// The package at `root` checked and lowered with its dependencies, for
/// `agl test`, `agl run` and `agl build` ([`driver::load`]). A package
/// with a diagnostic prints them (as JSON with `json`); then, or when the
/// package cannot be read, the exit status to stop with.
fn lower_root(root: &Path, json: bool) -> Result<(agl_check::Report, agl_ir::Program), u8> {
    match driver::load(root) {
        Ok(lowered) => Ok(lowered),
        Err(driver::LoadError::Read(lines)) => {
            for e in &lines {
                errln!("agl: {e}");
            }
            Err(USAGE)
        }
        Err(driver::LoadError::Report(report)) => {
            let status = print_report(&report, json);
            Err(if status == OK { REPORTED } else { status })
        }
    }
}

/// `agl query overflow <fn>` (spec sections 4 and 14; design 437): each
/// integer operation of `func` that keeps its overflow check, one a line
/// (with `json`, one JSON object a line, QY-6).
/// A package that does not check prints its diagnostics; a name that
/// matches no function, or more than one declaration, is a usage error.
fn query_overflow(root: &Path, func: &str, json: bool) -> u8 {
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
    match agl_ir::query::overflow_checks(&program, func) {
        Ok(sites) => {
            for s in sites {
                if json {
                    // QY-6: one object per kept operation, in the same order.
                    outln!(
                        "{}",
                        serde_json::json!({ "path": s.path, "line": s.line, "col": s.col, "op": s.op })
                    );
                } else {
                    outln!("{s}");
                }
            }
            OK
        }
        Err(agl_ir::query::QueryError::NoFunction) => {
            errln!(
                "agl: no function `{func}` (a generic function is listed only once it has an instance)"
            );
            USAGE
        }
        Err(agl_ir::query::QueryError::Ambiguous(names)) => {
            errln!("agl: `{func}` is ambiguous: {}", names.join(", "));
            USAGE
        }
    }
}

/// `agl query interval <place>` (spec sections 12 and 14; design 633):
/// what the checker knows about the integer expression at `path:line:col`,
/// and why (with `json`, one object). A package that does not check prints
/// its diagnostics; a malformed place, a file not in the package, or a
/// place with no integer expression in a function body is a usage error.
fn query_interval(root: &Path, place: &str, json: bool) -> u8 {
    let (path, line, col) = match agl_check::query::parse_place(place) {
        Ok(p) => p,
        Err(e) => {
            errln!("agl: `{place}`: {e}");
            return USAGE;
        }
    };
    let manifest = root.join("agl.toml");
    if !manifest.is_file() {
        errln!("agl: {}: not a package (no agl.toml)", root.display());
        return USAGE;
    }
    let src = match read_package(root, &manifest) {
        Ok(src) => src,
        Err(status) => return status,
    };
    match agl_check::query::interval(src, &path, line, col) {
        Ok(answer) if json => {
            outln!("{}", answer.to_json());
            OK
        }
        Ok(answer) => {
            out!("{}", answer.render());
            OK
        }
        Err(agl_check::query::QueryError::Checked(report)) => {
            let status = print_report(&report, json);
            if status == OK { REPORTED } else { status }
        }
        Err(e) => {
            errln!("agl: `{place}`: {e}");
            USAGE
        }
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
/// formatter failure is reported and gives exit 2 at the end. Layout only:
/// the rewrites that change the code are `agl fix`'s (spec section 14).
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
            errln!("agl: no .agl files under {}", root.display());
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
    let Some(c) = codes::lookup(code) else {
        errln!("agl: no diagnostic {code} is defined yet");
        if is_old_number(code) {
            errln!(
                "agl: diagnostics are named now, such as `type-value-mismatch`; see docs/toolchain/diagnostics.md"
            );
        }
        return USAGE;
    };
    if json {
        outln!("{}", c.to_json());
        return OK;
    }
    outln!("{}: {}\n\n{}", c.code, c.summary, c.explain);
    if c.provisional {
        outln!("\n(Provisional name assigned by the bootstrap compiler; see docs/decisions.md.)");
    }
    OK
}

/// Whether `code` looks like a numeric code from before diagnostics were named, `E` and four
/// digits.
fn is_old_number(code: &str) -> bool {
    code.len() == 5
        && code.starts_with(['E', 'e'])
        && code.bytes().skip(1).all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agl_syntax::Span;
    use agl_syntax::diag::{Applicability, Edit, Fix};

    #[test]
    fn the_reached_root_drops_the_package_relative_path() {
        assert_eq!(
            reached_root(Path::new("w/pkg/src/b/b.agl"), "src/b/b.agl"),
            Some(PathBuf::from("w/pkg"))
        );
        assert_eq!(
            reached_root(Path::new("src/main.agl"), "src/main.agl"),
            Some(PathBuf::from("."))
        );
        assert_eq!(
            reached_root(Path::new("pkg/src/x/../main.agl"), "src/main.agl"),
            None
        );
    }

    fn fix(a: Applicability, at: u32, replace: &str) -> Fix {
        Fix {
            title: String::new(),
            applicability: a,
            edits: vec![Edit {
                span: Span { start: at, end: at },
                replace: replace.into(),
            }],
        }
    }

    fn diag_with(fixes: Vec<Fix>) -> Diagnostic {
        let mut d = Diagnostic::error("import-name-unused", Span { start: 0, end: 0 }, "m");
        d.fixes = fixes;
        d
    }

    fn report(text: &str, diags: Vec<Diagnostic>) -> agl_check::Report {
        report_of(vec![("src/main.agl", text, diags)])
    }

    fn report_of(files: Vec<(&str, &str, Vec<Diagnostic>)>) -> agl_check::Report {
        agl_check::Report {
            files: files
                .into_iter()
                .map(|(name, text, diagnostics)| agl_check::FileReport {
                    file: SourceFile::new(name, text),
                    diagnostics,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn safe(at: u32, replace: &str) -> Diagnostic {
        diag_with(vec![fix(Applicability::Safe, at, replace)])
    }

    #[test]
    fn a_failed_write_keeps_the_files_already_written() {
        let mut check = || {
            Ok(report_of(vec![
                ("src/a.agl", "x", vec![safe(0, "y")]),
                ("src/b.agl", "x", vec![safe(0, "y")]),
            ]))
        };
        let mut write = |name: &str, _: &str| {
            if name == "src/b.agl" {
                Err(USAGE)
            } else {
                Ok(())
            }
        };
        let out = fix_package(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Failed(USAGE)));
        assert_eq!(out.fixed.into_iter().collect::<Vec<_>>(), ["src/a.agl"]);
    }

    #[test]
    fn a_failed_check_on_a_later_pass_keeps_the_files_already_written() {
        let mut passes = 0;
        let mut check = || {
            passes += 1;
            if passes == 1 {
                Ok(report("x", vec![safe(0, "y")]))
            } else {
                Err(USAGE)
            }
        };
        let mut write = |_: &str, _: &str| Ok(());
        let out = fix_package(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Failed(USAGE)));
        assert_eq!(out.fixed.len(), 1);
    }

    #[test]
    fn a_fix_that_changes_nothing_writes_nothing() {
        // `x` replaced by `x`, and a fix to `agl.toml`, which is never written.
        let same = diag_with(vec![Fix {
            title: String::new(),
            applicability: Applicability::Safe,
            edits: vec![Edit {
                span: Span { start: 0, end: 1 },
                replace: "x".into(),
            }],
        }]);
        let mut check = || {
            Ok(report_of(vec![
                ("agl.toml", "x", vec![safe(0, "y")]),
                ("src/main.agl", "x", vec![same.clone()]),
            ]))
        };
        let mut writes = 0;
        let mut write = |_: &str, _: &str| {
            writes += 1;
            Ok(())
        };
        let out = fix_package(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Settled(_)));
        assert!(out.fixed.is_empty());
        assert_eq!(writes, 0);
    }

    #[test]
    fn a_safe_fix_wins_over_an_earlier_review_one() {
        let d = diag_with(vec![
            fix(Applicability::Review, 0, "r"),
            fix(Applicability::Safe, 0, "s"),
        ]);
        let got = chosen_fixes(std::slice::from_ref(&d), true);
        assert_eq!(got, [&d.fixes[1].edits[..]]);
        let only_review = diag_with(vec![
            fix(Applicability::Review, 0, "a"),
            fix(Applicability::Review, 0, "b"),
        ]);
        let got = chosen_fixes(std::slice::from_ref(&only_review), true);
        assert_eq!(got, [&only_review.fixes[0].edits[..]]);
        assert!(chosen_fixes(std::slice::from_ref(&only_review), false).is_empty());
    }

    #[test]
    fn fixes_that_undo_each_other_are_reported() {
        // The checker keeps offering the fix whatever was written.
        let mut check = || {
            Ok(report(
                "x",
                vec![diag_with(vec![fix(Applicability::Safe, 0, "y")])],
            ))
        };
        let mut writes = 0;
        let mut write = |_: &str, _: &str| {
            writes += 1;
            Ok(())
        };
        let out = fix_package(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Unsettled));
        assert_eq!(writes, 1);
        assert_eq!(out.fixed.into_iter().collect::<Vec<_>>(), ["src/main.agl"]);
    }

    #[test]
    fn a_fix_that_grows_its_file_for_ever_stops_at_the_backstop() {
        let text = std::cell::RefCell::new(String::from("x"));
        let mut check = || Ok(report(&text.borrow(), vec![safe(0, "y")]));
        let mut writes = 0;
        let mut write = |_: &str, t: &str| {
            writes += 1;
            *text.borrow_mut() = t.to_string();
            Ok(())
        };
        let out = fix_package(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Unsettled));
        assert_eq!(writes, MAX_FIX_PASSES);
    }

    #[test]
    fn fixing_stops_when_a_pass_changes_nothing() {
        let mut passes = 0;
        let mut check = || {
            passes += 1;
            let diags = if passes == 1 {
                vec![diag_with(vec![fix(Applicability::Safe, 0, "y")])]
            } else {
                Vec::new()
            };
            Ok(report("x", diags))
        };
        let mut write = |_: &str, _: &str| Ok(());
        let out = fix_package(&mut check, &mut write, false);
        assert!(matches!(out.end, FixEnd::Settled(_)));
        assert_eq!(passes, 2);
    }
}
