//! Runs the AGL programs shown on the documentation site and compares the
//! output pasted on each page with what `agl` prints now, so a page cannot
//! go on showing output the compiler no longer gives. (`docs_examples.rs` in
//! `agl-syntax` only parses snippets.)
//!
//! # Pages
//!
//! Every `.md` under `docs/tour/`, `docs/by-example/` and `docs/language/`, `docs/index.md` and
//! the pages directly in `docs/toolchain/` (not the generated pages under
//! `docs/toolchain/diagnostics/`), and every one of them is checked. A page must
//! compare at least one output with what `agl` prints, unless it is in
//! [`PROSE_ONLY`], which says why it shows nothing to compare; a listed page
//! that does compare something fails until it leaves the list.
//! `DOCS_PAGE=language/ranges.md` (a path under `docs/`) checks that page
//! alone. `UPDATE_EXPECT=1` does nothing here: a page is prose, so a person
//! or an agent pastes the output by hand.
//!
//! # How a page is read
//!
//! Top to bottom, keeping one current package. A package is a directory
//! named `app` (or the name a `new` directive gives) holding a default
//! `agl.toml` (that package name, edition 2027), alone in a workspace
//! directory of its own. A file path is relative to the package and may
//! reach a sibling package with `../`, such as `../billing/agl.toml`; a path
//! that would leave the workspace is an error.
//!
//! - A `rust` fence titled `AGL` or `AGL, rejected` whose first line that is
//!   neither blank nor a `//` comment starts with `module`, or one titled
//!   `src/main.agl`, is `src/main.agl`. It starts a new package unless the
//!   current one has no `src/main.agl` yet, so an `agl.toml` fence may come
//!   first. Any other `AGL` fence is a fragment and is not run.
//! - A `rust` or `toml` fence titled with a relative path (`agl.toml`,
//!   `src/main_test.agl`) writes that file into the current package.
//! - A `text` fence titled with a path (`src/api.agli`) is a file `agl`
//!   wrote: the file must hold the fence body.
//! - A `text` fence titled `agl …` is a command. The rest of the title,
//!   split on spaces, is its arguments. It runs in the current package, and
//!   its stdout followed by its stderr must equal the fence body once
//!   trailing whitespace is dropped from each line and blank lines from the
//!   end. `agl` prints diagnostics and test reports on stdout, and a run's
//!   trap lines on stderr, after the program's own output. A command still
//!   running after 60 seconds is killed and fails the page.
//! - While the last AGL file written came from an `AGL, rejected` fence, an
//!   `agl check` must exit non-zero. `replace`, `delete` and `insert` end
//!   that. No other exit status is checked without an `exit` directive.
//! - A fence may be indented; its opening line's indent is removed from
//!   each body line.
//!
//! These fences are errors, so a mistyped one is not dropped unseen: a
//! command title (`agl …`) on a fence that is not `text`; a title that
//! starts with `agl` in any case and is neither a path, a command nor exactly
//! `AGL` or `AGL, rejected` on a `rust` fence; and an untitled `text` fence
//! whose first non-blank line starts with `$ agl`, which shows a command
//! that nothing runs (title the fence with the command instead).
//!
//! # Directives
//!
//! An HTML comment, hidden on the rendered page. Most stand on one line.
//! `skip`, `exit` and the one-line `file` stand on the lines right before a
//! fence (several may stack); the others stand anywhere. A directive whose
//! opening line has no `-->` carries hidden text: every line after it up to
//! a line that is exactly `-->`, less the opening line's indent. Only `file`
//! and `insert` take hidden text, and no line of it may hold `-->`. An
//! unknown directive, a modifier given twice before one fence, a directive
//! with no fence after it and an unclosed fence or comment are errors.
//!
//! | Directive | Effect |
//! | --- | --- |
//! | `<!-- agl: skip <reason> -->` | The next command fence is not run. The reason is required |
//! | `<!-- agl: exit <n> -->` | The next command fence must also exit with status `n` |
//! | `<!-- agl: file <path> -->` | The next fence's body is that file of the current package |
//! | `<!-- agl: file <path>` + hidden text | Writes the hidden text to that file, for a file the page names but does not show |
//! | `<!-- agl: new [<name>] -->` | Starts a new package, named `app` unless a name is given, with only `agl.toml` |
//! | `<!-- agl: replace <path>:<line> `old` with `new` -->` | Edits the current package: `old` must occur once on that line, and becomes `new` (which may be empty). For a lesson's "change it" step |
//! | `<!-- agl: delete <path>:<line> -->` | Removes that line of a file of the current package |
//! | `<!-- agl: insert <path>:<line>` + hidden text | Adds the hidden text after that line (`0` for the top, `end` for the end of the file) |
//! | `<!-- agl: run <args> -->` | Runs `agl <args>` in the current package, which must exit 0. Its output is neither shown nor compared, but it counts as a check. For a program a page shows without its output |
//! | `<!-- agl: save <name> -->` | Keeps a copy of the current package's workspace as it is now |
//! | `<!-- agl: restore <name> -->` | Makes a fresh copy of a saved workspace current, for prose that returns to an earlier program |

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Pages that compare no output, each with the reason. A listed page that
/// compares something fails the test, so the list only names prose.
const PROSE_ONLY: &[(&str, &str)] = &[
    (
        "by-example/index.md",
        "the list of examples: prose and links, no code",
    ),
    (
        "language/compare/index.md",
        "the index of the compare pages: prose and links, no code",
    ),
    (
        "language/grammar.md",
        "its fragments are untitled `text` fences marked `// ok` or `// rejected:`, which show grammar, not output",
    ),
    (
        "language/index.md",
        "an overview: its untitled `rust` fragments are not whole programs, and it shows no output",
    ),
    (
        "language/omissions.md",
        "a catalog in tables: no code fences",
    ),
    (
        "tour/13-next.md",
        "the tour's last page: links onward, no code",
    ),
    (
        "tour/index.md",
        "the tour's start: a `bash` fence for building aglet, no `agl` output",
    ),
];

/// How long one `agl` command may run.
const TIMEOUT: Duration = Duration::from_secs(60);

/// The default package name.
const DEFAULT_PACKAGE: &str = "app";

fn manifest(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2027\"\n")
}

/// One thing a page does, in page order. `line` is the 1-based line of the
/// fence or directive.
#[derive(Debug, PartialEq)]
enum Step {
    /// A new package with only `agl.toml`.
    New {
        line: usize,
        name: String,
    },
    /// `src/main.agl`, starting a new package unless the current one has none.
    Main {
        line: usize,
        body: String,
        rejected: bool,
    },
    /// A file written into the current package.
    Write {
        line: usize,
        path: String,
        body: String,
        rejected: bool,
    },
    /// A file `agl` wrote, which must hold `body`.
    Expect {
        line: usize,
        path: String,
        body: String,
    },
    /// Line `at` of `path` is removed.
    Delete {
        line: usize,
        path: String,
        at: usize,
    },
    /// `old` becomes `new` on line `at` of `path`.
    Replace {
        line: usize,
        path: String,
        at: usize,
        old: String,
        new: String,
    },
    /// `body` is added after line `after` of `path`, or at its end when
    /// `after` is `None`.
    Insert {
        line: usize,
        path: String,
        after: Option<usize>,
        body: String,
    },
    Save {
        line: usize,
        name: String,
    },
    Restore {
        line: usize,
        name: String,
    },
    /// An `agl` command whose combined output must be `body`.
    Run {
        line: usize,
        args: Vec<String>,
        body: String,
        exit: Option<i32>,
    },
    /// An `agl` command that must exit 0, its output neither shown nor
    /// compared.
    Check {
        line: usize,
        args: Vec<String>,
    },
    /// A command fence not run.
    Skip {
        line: usize,
        reason: String,
    },
}

/// A directive that applies to the fence after it.
enum Modifier {
    Skip(String),
    Exit(i32),
    File(String),
}

/// An opened fence.
struct Fence {
    line: usize,
    indent: String,
    ticks: usize,
    lang: String,
    title: String,
    body: String,
}

/// The steps of one page, and an error for each malformed directive or
/// fence.
fn parse(text: &str) -> (Vec<Step>, Vec<String>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut steps = Vec::new();
    let mut errors = Vec::new();
    let mut pending: Vec<(usize, Modifier)> = Vec::new();
    let mut i = 0;
    while let Some(raw) = lines.get(i) {
        let n = i + 1;
        i += 1;
        let indent: String = raw.chars().take_while(|c| c.is_whitespace()).collect();
        if let Some(mut fence) = fence_open(raw, n) {
            let mut closed = false;
            while let Some(body_line) = lines.get(i) {
                i += 1;
                if is_fence_close(body_line, fence.ticks) {
                    closed = true;
                    break;
                }
                fence.body.push_str(unindent(body_line, &fence.indent));
                fence.body.push('\n');
            }
            if !closed {
                errors.push(format!("line {n}: fence is never closed"));
                return (steps, errors);
            }
            classify(fence, std::mem::take(&mut pending), &mut steps, &mut errors);
            continue;
        }
        let Some((head, one_line)) = directive_open(raw.trim()) else {
            for (at, _) in pending.drain(..) {
                errors.push(format!(
                    "line {at}: directive is not on the line right before a fence"
                ));
            }
            continue;
        };
        let hidden = if one_line {
            None
        } else {
            let mut body = String::new();
            let mut closed = false;
            while let Some(body_line) = lines.get(i) {
                i += 1;
                if body_line.trim() == "-->" {
                    closed = true;
                    break;
                }
                if body_line.contains("-->") {
                    errors.push(format!(
                        "line {i}: hidden text cannot hold `-->`; it ends at a line that is exactly `-->`"
                    ));
                }
                body.push_str(unindent(body_line, &indent));
                body.push('\n');
            }
            if !closed {
                errors.push(format!(
                    "line {n}: directive is never closed by a line that is exactly `-->`"
                ));
                return (steps, errors);
            }
            Some(body)
        };
        match directive(head, hidden, n) {
            Err(e) => errors.push(format!("line {n}: {e}")),
            Ok(Directive::Modifier(m)) => pending.push((n, m)),
            Ok(Directive::Step(s)) => steps.push(s),
        }
    }
    for (at, _) in pending {
        errors.push(format!("line {at}: directive has no fence after it"));
    }
    (steps, errors)
}

/// A body line less the indent of the line that opened its block.
fn unindent<'a>(line: &'a str, indent: &str) -> &'a str {
    line.strip_prefix(indent)
        .unwrap_or_else(|| line.trim_start())
}

enum Directive {
    Modifier(Modifier),
    Step(Step),
}

/// What a trimmed line holds after `<!-- agl:`, and whether `-->` ends it
/// on the same line; `None` when the line is not a directive.
fn directive_open(line: &str) -> Option<(&str, bool)> {
    let rest = line
        .strip_prefix("<!--")?
        .trim_start()
        .strip_prefix("agl:")?;
    Some(match rest.strip_suffix("-->") {
        Some(r) => (r.trim(), true),
        None => (rest.trim(), false),
    })
}

/// The directive `head` names, with its hidden text when the comment ran
/// over several lines.
fn directive(head: &str, hidden: Option<String>, n: usize) -> Result<Directive, String> {
    let (word, arg) = head.split_once(' ').unwrap_or((head, ""));
    let arg = arg.trim();
    if hidden.is_some() && !matches!(word, "file" | "insert") {
        return Err(format!(
            "`{word}` takes no hidden text: end it with `-->` on the same line"
        ));
    }
    let needs = |what: &str| -> Result<String, String> {
        if arg.is_empty() {
            Err(format!("`{word}` needs {what}"))
        } else {
            Ok(arg.to_string())
        }
    };
    let one_word = |what: &str| -> Result<String, String> {
        let a = needs(what)?;
        if a.contains(char::is_whitespace) {
            Err(format!("`{word}` takes one word, {what}"))
        } else {
            Ok(a)
        }
    };
    match word {
        "skip" => needs("a reason").map(|r| Directive::Modifier(Modifier::Skip(r))),
        "exit" => arg
            .parse()
            .map(|c| Directive::Modifier(Modifier::Exit(c)))
            .map_err(|_| format!("`exit` needs a status, not `{arg}`")),
        "file" => {
            let path = one_word("a path").and_then(checked_path)?;
            Ok(match hidden {
                Some(body) => Directive::Step(Step::Write {
                    line: n,
                    path,
                    body,
                    rejected: false,
                }),
                None => Directive::Modifier(Modifier::File(path)),
            })
        }
        "insert" => {
            let form = "`insert` takes <path>:<line> or <path>:end, then hidden text";
            let place = one_word("<path>:<line>")?;
            let (path, at) = place.rsplit_once(':').ok_or(form)?;
            let after = match at {
                "end" => None,
                _ => Some(at.parse::<usize>().map_err(|_| form)?),
            };
            let body = hidden.ok_or(
                "`insert` needs the text to add on the lines after it, ended by a line that is exactly `-->`",
            )?;
            Ok(Directive::Step(Step::Insert {
                line: n,
                path: checked_path(path.to_string())?,
                after,
                body,
            }))
        }
        "new" if arg.is_empty() => Ok(Directive::Step(Step::New {
            line: n,
            name: DEFAULT_PACKAGE.into(),
        })),
        "new" if is_package_name(arg) => Ok(Directive::Step(Step::New {
            line: n,
            name: arg.into(),
        })),
        "new" => Err(format!(
            "`new` takes nothing or a package directory name, not `{arg}`"
        )),
        "save" => one_word("a name").map(|name| Directive::Step(Step::Save { line: n, name })),
        "restore" => {
            one_word("a name").map(|name| Directive::Step(Step::Restore { line: n, name }))
        }
        "run" => needs("the arguments of an `agl` command").map(|a| {
            Directive::Step(Step::Check {
                line: n,
                args: a.split_whitespace().map(String::from).collect(),
            })
        }),
        "replace" => replace(arg, n).map(Directive::Step),
        "delete" => one_word("<path>:<line>")
            .and_then(|place| location(&place, "`delete` takes <path>:<line>"))
            .map(|(path, at)| Directive::Step(Step::Delete { line: n, path, at })),
        _ => Err(format!("unknown directive `{word}`")),
    }
}

/// A package directory name: one plain path segment.
fn is_package_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `<path>:<line> `old` with `new``.
fn replace(arg: &str, n: usize) -> Result<Step, String> {
    let form = "`replace` takes <path>:<line> `old` with `new`";
    let (place, rest) = arg.split_once(' ').ok_or(form)?;
    let (path, at) = location(place, form)?;
    let rest = rest.trim().strip_prefix('`').ok_or(form)?;
    let (old, rest) = rest.split_once('`').ok_or(form)?;
    let rest = rest.trim().strip_prefix("with").ok_or(form)?;
    let new = rest
        .trim()
        .strip_prefix('`')
        .and_then(|r| r.strip_suffix('`'))
        .ok_or(form)?;
    if old.is_empty() || new.contains('`') {
        return Err(form.into());
    }
    Ok(Step::Replace {
        line: n,
        path,
        at,
        old: old.to_string(),
        new: new.to_string(),
    })
}

/// `<path>:<line>`, with a 1-based line; `form` is the error otherwise.
fn location(place: &str, form: &str) -> Result<(String, usize), String> {
    let (path, at) = place.rsplit_once(':').ok_or(form)?;
    match at.parse::<usize>() {
        Ok(at) if at > 0 => Ok((checked_path(path.to_string())?, at)),
        _ => Err(form.into()),
    }
}

/// `path` when it is a relative file path that stays inside the workspace.
fn checked_path(path: String) -> Result<String, String> {
    if !is_path(&path) {
        return Err(format!("`{path}` is not a relative file path"));
    }
    in_workspace(DEFAULT_PACKAGE, &path)?;
    Ok(path)
}

/// Whether a fence title names a file: relative, with an extension.
fn is_path(title: &str) -> bool {
    !title.is_empty()
        && !title.starts_with('/')
        && !title.contains(char::is_whitespace)
        && !title.contains('\\')
        && title.split('/').all(|s| !s.is_empty())
        && title
            .rsplit('/')
            .next()
            .is_some_and(|f| f.contains('.') && f != "." && f != "..")
}

/// The segments, under the workspace, of `path` taken from the package
/// directory `package`; an error when `..` would leave the workspace.
fn in_workspace(package: &str, path: &str) -> Result<Vec<String>, String> {
    let mut segments = vec![package.to_string()];
    for s in path.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(format!("`{path}` leaves the page's workspace"));
                }
            }
            s => segments.push(s.to_string()),
        }
    }
    Ok(segments)
}

/// The fence a line opens, if it opens one.
fn fence_open(raw: &str, n: usize) -> Option<Fence> {
    let t = raw.trim_start();
    let ticks = t.chars().take_while(|&c| c == '`').count();
    if ticks < 3 {
        return None;
    }
    let info = t.trim_start_matches('`');
    let title = info
        .split_once("title=\"")
        .and_then(|(_, r)| r.split_once('"'))
        .map_or("", |(t, _)| t);
    Some(Fence {
        line: n,
        indent: raw.chars().take_while(|c| c.is_whitespace()).collect(),
        ticks,
        lang: info.split_whitespace().next().unwrap_or("").to_string(),
        title: title.to_string(),
        body: String::new(),
    })
}

fn is_fence_close(raw: &str, ticks: usize) -> bool {
    let t = raw.trim();
    t.len() >= ticks && t.chars().all(|c| c == '`')
}

/// The first line of `body` that is neither blank nor a `//` comment.
fn first_code_line(body: &str) -> &str {
    body.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("//"))
        .unwrap_or("")
}

/// Why a fence looks meant for this test but would be dropped, if it would.
fn mistyped(lang: &str, title: &str, body: &str) -> Option<String> {
    let command = title == "agl" || title.starts_with("agl ");
    if command && lang != "text" {
        return Some(format!(
            "a command fence is `text title=\"{title}\"`, not `{lang}`"
        ));
    }
    if !command
        && !is_path(title)
        && title.to_ascii_lowercase().starts_with("agl")
        && !(lang == "rust" && (title == "AGL" || title == "AGL, rejected"))
    {
        return Some(format!(
            "`{lang} title=\"{title}\"`: an AGL fence is `rust title=\"AGL\"` or `rust title=\"AGL, rejected\"`, and a command fence is `text title=\"agl …\"`"
        ));
    }
    let shows_command = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .is_some_and(|l| l.starts_with("$ agl"));
    if lang == "text" && title.is_empty() && shows_command {
        return Some(
            "an untitled `text` fence that starts with `$ agl` is not run: title it with the command (`text title=\"agl …\"`) and keep only the output in the body".into(),
        );
    }
    None
}

/// Turns a closed fence and the directives before it into a step.
fn classify(
    fence: Fence,
    mods: Vec<(usize, Modifier)>,
    steps: &mut Vec<Step>,
    errors: &mut Vec<String>,
) {
    let (mut skip, mut exit, mut file) = (None, None, None);
    for (at, m) in mods {
        let twice = match m {
            Modifier::Skip(r) => skip.replace(r).is_some(),
            Modifier::Exit(c) => exit.replace(c).is_some(),
            Modifier::File(p) => file.replace(p).is_some(),
        };
        if twice {
            errors.push(format!(
                "line {at}: the same directive twice before one fence"
            ));
        }
    }
    let Fence {
        line,
        lang,
        title,
        body,
        ..
    } = fence;
    if let Some(why) = mistyped(&lang, &title, &body) {
        errors.push(format!("line {line}: {why}"));
        return;
    }
    let rejected = title == "AGL, rejected";
    if lang == "text" && (title == "agl" || title.starts_with("agl ")) {
        if file.is_some() {
            errors.push(format!("line {line}: `file` before a command fence"));
        }
        let step = match skip {
            Some(reason) => Step::Skip { line, reason },
            None => Step::Run {
                line,
                args: title.split_whitespace().skip(1).map(String::from).collect(),
                body,
                exit,
            },
        };
        steps.push(step);
        return;
    }
    if skip.is_some() || exit.is_some() {
        errors.push(format!(
            "line {line}: `skip` and `exit` apply only to a command fence (`text title=\"agl …\"`)"
        ));
    }
    if let Some(path) = file {
        steps.push(Step::Write {
            line,
            path,
            body,
            rejected,
        });
    } else if lang == "text" && is_path(&title) {
        steps.push(Step::Expect {
            line,
            path: title,
            body,
        });
    } else if title == "src/main.agl"
        || ((title == "AGL" || rejected)
            && lang == "rust"
            && first_code_line(&body).starts_with("module"))
    {
        steps.push(Step::Main {
            line,
            body,
            rejected,
        });
    } else if is_path(&title) {
        match checked_path(title) {
            Ok(path) => steps.push(Step::Write {
                line,
                path,
                body,
                rejected: false,
            }),
            Err(e) => errors.push(format!("line {line}: {e}")),
        }
    }
}

/// What checking one page found.
#[derive(Default)]
struct Outcome {
    failures: Vec<String>,
    packages: usize,
    commands: usize,
    /// Commands run plus files compared.
    checks: usize,
    skipped: usize,
}

/// A package: the directory `name` alone in the workspace directory `ws`.
#[derive(Clone)]
struct Package {
    ws: PathBuf,
    name: String,
}

impl Package {
    fn dir(&self) -> PathBuf {
        self.ws.join(&self.name)
    }

    /// Where `path`, relative to the package, lies inside the workspace.
    fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let segments = in_workspace(&self.name, path)?;
        Ok(segments.iter().fold(self.ws.clone(), |p, s| p.join(s)))
    }
}

/// A change `edit` makes to one file.
enum Change<'a> {
    Replace(&'a str, &'a str),
    Delete,
    /// The text is added after the line, which may be 0.
    Insert(&'a str),
}

/// Runs a page's steps in workspaces under `root`.
struct Runner<'a> {
    page: &'a str,
    root: PathBuf,
    current: Option<Package>,
    has_main: bool,
    rejected: bool,
    saved: BTreeMap<String, Package>,
    made: usize,
    timeout: Duration,
    out: Outcome,
}

impl<'a> Runner<'a> {
    fn new(page: &'a str, root: PathBuf) -> Self {
        Runner {
            page,
            root,
            current: None,
            has_main: false,
            rejected: false,
            saved: BTreeMap::new(),
            made: 0,
            timeout: TIMEOUT,
            out: Outcome::default(),
        }
    }

    fn fail(&mut self, line: usize, what: String) {
        self.out
            .failures
            .push(format!("{}:{line}: {what}", self.page));
    }

    /// A fresh workspace directory.
    fn fresh(&mut self) -> PathBuf {
        self.made += 1;
        let d = self.root.join(format!("w{}", self.made));
        std::fs::create_dir_all(&d).expect("create workspace dir");
        d
    }

    fn new_package(&mut self, name: &str) -> Package {
        let p = Package {
            ws: self.fresh(),
            name: name.to_string(),
        };
        std::fs::create_dir_all(p.dir()).expect("create package dir");
        std::fs::write(p.dir().join("agl.toml"), manifest(name)).expect("write agl.toml");
        self.out.packages += 1;
        self.current = Some(p.clone());
        self.has_main = false;
        self.rejected = false;
        p
    }

    fn package(&mut self) -> Package {
        match &self.current {
            Some(p) => p.clone(),
            None => self.new_package(DEFAULT_PACKAGE),
        }
    }

    fn write(&mut self, path: &str, body: &str) -> Result<(), String> {
        let package = self.package();
        let full = package.resolve(path)?;
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create source dir");
        }
        std::fs::write(&full, body).expect("write source file");
        if full == package.dir().join("src/main.agl") {
            self.has_main = true;
        }
        Ok(())
    }

    fn step(&mut self, step: &Step) {
        match step {
            Step::New { name, .. } => {
                self.new_package(name);
            }
            Step::Main {
                line,
                body,
                rejected,
            } => {
                if self.current.is_none() || self.has_main {
                    self.new_package(DEFAULT_PACKAGE);
                }
                if let Err(e) = self.write("src/main.agl", body) {
                    self.fail(*line, e);
                }
                self.rejected = *rejected;
            }
            Step::Write {
                line,
                path,
                body,
                rejected,
            } => {
                if let Err(e) = self.write(path, body) {
                    self.fail(*line, e);
                }
                if path.ends_with(".agl") {
                    self.rejected = *rejected;
                }
            }
            Step::Expect { line, path, body } => {
                self.out.checks += 1;
                let found = self
                    .package()
                    .resolve(path)
                    .and_then(|full| std::fs::read_to_string(full).map_err(|e| e.to_string()));
                match found {
                    Ok(found) => {
                        if let Some(d) = difference(body, &found) {
                            self.fail(*line, format!("`{path}` differs: {d}"));
                        }
                    }
                    Err(e) => self.fail(*line, format!("`{path}`: {e}")),
                }
            }
            Step::Replace {
                line,
                path,
                at,
                old,
                new,
            } => {
                if let Err(e) = self.edit(path, *at, Change::Replace(old, new)) {
                    self.fail(*line, format!("replace in `{path}:{at}`: {e}"));
                }
            }
            Step::Delete { line, path, at } => {
                if let Err(e) = self.edit(path, *at, Change::Delete) {
                    self.fail(*line, format!("delete `{path}:{at}`: {e}"));
                }
            }
            Step::Insert {
                line,
                path,
                after,
                body,
            } => {
                let at = match after {
                    Some(at) => Ok(*at),
                    None => self.line_count(path),
                };
                if let Err(e) = at.and_then(|at| self.edit(path, at, Change::Insert(body))) {
                    self.fail(*line, format!("insert into `{path}`: {e}"));
                }
            }
            Step::Save { line, name } => match self.current.clone() {
                Some(from) => {
                    let ws = self.fresh();
                    copy_dir(&from.ws, &ws);
                    let saved = Package {
                        ws,
                        name: from.name,
                    };
                    self.saved.insert(name.clone(), saved);
                }
                None => self.fail(*line, format!("`save {name}` with no package")),
            },
            Step::Restore { line, name } => match self.saved.get(name).cloned() {
                Some(from) => {
                    let ws = self.fresh();
                    copy_dir(&from.ws, &ws);
                    let to = Package {
                        ws,
                        name: from.name,
                    };
                    self.out.packages += 1;
                    self.has_main = to.dir().join("src/main.agl").exists();
                    self.current = Some(to);
                    self.rejected = false;
                }
                None => self.fail(
                    *line,
                    format!("`restore {name}`: nothing saved by that name"),
                ),
            },
            Step::Run {
                line,
                args,
                body,
                exit,
            } => self.run(*line, args, body, *exit),
            Step::Skip { .. } => self.out.skipped += 1,
            Step::Check { line, args } => self.run_quiet(*line, args),
        }
    }

    /// The number of lines `path` has.
    fn line_count(&mut self, path: &str) -> Result<usize, String> {
        let full = self.package().resolve(path)?;
        let text = std::fs::read_to_string(full).map_err(|e| e.to_string())?;
        Ok(text.lines().count())
    }

    /// Makes `change` at line `at` of `path`. Each change ends an
    /// `AGL, rejected` fence's hold on `agl check`.
    fn edit(&mut self, path: &str, at: usize, change: Change<'_>) -> Result<(), String> {
        let full = self.package().resolve(path)?;
        let text = std::fs::read_to_string(&full).map_err(|e| e.to_string())?;
        let count = text.lines().count();
        let first = usize::from(!matches!(change, Change::Insert(_)));
        if at < first || at > count {
            return Err(format!("the file has no line {at}"));
        }
        let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
        match change {
            Change::Delete => {
                lines.remove(at - 1);
            }
            Change::Insert(body) => {
                let added = body.strip_suffix('\n').unwrap_or(body).split('\n');
                lines.splice(at..at, added.map(String::from));
            }
            Change::Replace(old, new) => {
                let target = lines
                    .get_mut(at - 1)
                    .ok_or_else(|| format!("the file has no line {at}"))?;
                match target.matches(old).count() {
                    1 => *target = target.replacen(old, new, 1),
                    0 => return Err(format!("`{old}` is not on line {at}: `{target}`")),
                    k => return Err(format!("`{old}` is on line {at} {k} times")),
                }
            }
        }
        self.rejected = false;
        std::fs::write(full, lines.join("\n")).map_err(|e| e.to_string())
    }

    /// Runs `agl` with `args` in the current package, counting it as a
    /// check: its package directory, exit status and output, or `None`
    /// after reporting why it did not run to the end.
    fn spawn_agl(
        &mut self,
        line: usize,
        args: &[String],
    ) -> Option<(PathBuf, Option<i32>, String)> {
        self.out.commands += 1;
        self.out.checks += 1;
        let shown = format!("`agl {}`", args.join(" "));
        let Some(package) = self.current.clone() else {
            self.fail(line, format!("{shown} runs before any package"));
            return None;
        };
        let dir = package.dir();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_agl"));
        cmd.args(args).current_dir(&dir);
        match run_bounded(&mut cmd, &self.root, self.timeout) {
            Ok((code, found)) => Some((dir, code, found)),
            Err(e) => {
                self.fail(line, format!("{shown}: {e}\n  package: {}", dir.display()));
                None
            }
        }
    }

    /// A `run` directive: `agl` must exit 0; its output is not compared.
    fn run_quiet(&mut self, line: usize, args: &[String]) {
        let Some((dir, code, found)) = self.spawn_agl(line, args) else {
            return;
        };
        if code != Some(0) {
            let mut what = format!(
                "`agl {}`: exit status {code:?}, the page needs 0\n  package: {}\n  agl printed:",
                args.join(" "),
                dir.display()
            );
            for l in normalise(&found) {
                what.push_str("\n    ");
                what.push_str(l);
            }
            self.fail(line, what);
        }
    }

    fn run(&mut self, line: usize, args: &[String], body: &str, exit: Option<i32>) {
        let shown = format!("`agl {}`", args.join(" "));
        let Some((dir, code, found)) = self.spawn_agl(line, args) else {
            return;
        };
        let mut problems = Vec::new();
        if let Some(d) = difference(body, &found) {
            problems.push(d);
        }
        let is_check = args
            .iter()
            .find(|a| !a.starts_with('-'))
            .is_some_and(|a| a == "check");
        match exit {
            Some(want) if code != Some(want) => {
                problems.push(format!("exit status {code:?}, the page says {want}"));
            }
            None if self.rejected && is_check && code == Some(0) => {
                problems.push("exit status 0 after an `AGL, rejected` fence".into());
            }
            _ => {}
        }
        if !problems.is_empty() {
            self.fail(
                line,
                format!(
                    "{shown}: {}\n  package: {}",
                    problems.join("\n  ").trim_end(),
                    dir.display()
                ),
            );
        }
    }
}

/// Runs `cmd` with its stdout and stderr in files under `scratch`, and
/// returns its exit status and its stdout followed by its stderr. A command
/// still running at `timeout` is killed, and is an error.
fn run_bounded(
    cmd: &mut Command,
    scratch: &Path,
    timeout: Duration,
) -> Result<(Option<i32>, String), String> {
    std::fs::create_dir_all(scratch).expect("create scratch dir");
    let (out, err) = (scratch.join("stdout"), scratch.join("stderr"));
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(File::create(&out).expect("create stdout file"))
        .stderr(File::create(&err).expect("create stderr file"))
        .spawn()
        .map_err(|e| format!("cannot start: {e}"))?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("timed out after {} ms", timeout.as_millis()));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let read =
        |p: &Path| String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).into_owned();
    Ok((status.code(), format!("{}{}", read(&out), read(&err))))
}

/// Copies a directory tree.
fn copy_dir(from: &Path, to: &Path) {
    let mut stack = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((src, dst)) = stack.pop() {
        std::fs::create_dir_all(&dst).expect("create copy dir");
        for entry in std::fs::read_dir(&src).expect("read package dir") {
            let path = entry.expect("directory entry").path();
            let target = dst.join(path.file_name().expect("entry name"));
            if path.is_dir() {
                stack.push((path, target));
            } else {
                std::fs::copy(&path, &target).expect("copy file");
            }
        }
    }
}

/// Lines with trailing whitespace dropped, without trailing blank lines.
fn normalise(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// `None` when `found` matches `expected`; otherwise the first differing
/// line, the line counts, and everything `agl` printed.
fn difference(expected: &str, found: &str) -> Option<String> {
    let (e, f) = (normalise(expected), normalise(found));
    if e == f {
        return None;
    }
    let at = e.iter().zip(&f).take_while(|(a, b)| a == b).count();
    let end = "(end of output)";
    let mut d = format!(
        "output differs at line {} (the page has {} lines, agl printed {})\n  expected: {}\n  found:    {}\n  agl printed:",
        at + 1,
        e.len(),
        f.len(),
        e.get(at).copied().unwrap_or(end),
        f.get(at).copied().unwrap_or(end)
    );
    for l in &f {
        d.push_str("\n    ");
        d.push_str(l);
    }
    Some(d)
}

/// The pages this test reads, as paths under `docs/`, sorted: the landing
/// page, every page under `tour/`, `by-example/` and `language/`, and the pages directly
/// in `toolchain/` (`toolchain/diagnostics/` is generated from the code
/// registry, which `docs_diagnostics.rs` checks).
fn pages(docs: &Path) -> Vec<String> {
    let mut out = vec!["index.md".to_string()];
    let mut stack = vec![
        (docs.join("tour"), true),
        (docs.join("by-example"), true),
        (docs.join("language"), true),
        (docs.join("toolchain"), false),
    ];
    while let Some((d, deep)) = stack.pop() {
        for entry in std::fs::read_dir(&d).expect("docs directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                if deep {
                    stack.push((path, true));
                }
            } else if path.extension().is_some_and(|e| e == "md") {
                let rel = path.strip_prefix(docs).expect("under docs");
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

/// A directory for one page's workspaces that no other run shares: this
/// process's id and the page's name, emptied first.
fn page_root(label: &str) -> PathBuf {
    let name: String = label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("docs_output")
        .join(format!("{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

/// Parses and runs the page `text`, labelled `label` in failures, in
/// workspaces under `root`, which is removed when nothing failed.
fn check_text(label: &str, text: &str, root: PathBuf) -> (Vec<String>, Outcome) {
    let (steps, errors) = parse(text);
    let errors = errors
        .into_iter()
        .map(|e| format!("{label}: {e}"))
        .collect();
    let mut runner = Runner::new(label, root);
    for step in &steps {
        runner.step(step);
    }
    if runner.out.failures.is_empty() {
        let _ = std::fs::remove_dir_all(&runner.root);
    }
    (errors, runner.out)
}

/// Checks one page under `docs/`.
fn check_page(docs: &Path, page: &str) -> (Vec<String>, Outcome) {
    let text = std::fs::read_to_string(docs.join(page)).expect("read page");
    let label = format!("docs/{page}");
    let root = page_root(&label);
    check_text(&label, &text, root)
}

#[test]
fn docs_output_matches_agl() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let all = pages(&docs);
    let only = std::env::var("DOCS_PAGE").ok();
    let chosen: Vec<String> = match &only {
        Some(p) => {
            assert!(
                all.contains(p),
                "DOCS_PAGE={p} is not one of the pages this test reads"
            );
            vec![p.clone()]
        }
        None => all.clone(),
    };

    let results: Vec<(String, Vec<String>, Outcome)> = std::thread::scope(|s| {
        let handles: Vec<_> = chosen
            .iter()
            .map(|page| {
                let docs = &docs;
                s.spawn(move || {
                    let (errors, out) = check_page(docs, page);
                    (page.clone(), errors, out)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("page thread"))
            .collect()
    });

    let mut report = Vec::new();
    let mut summary = Vec::new();
    let (mut packages, mut commands, mut skipped) = (0, 0, 0);
    for (stale, _) in PROSE_ONLY
        .iter()
        .filter(|(p, _)| !all.iter().any(|a| a == p))
    {
        summary.push(format!(
            "PROSE_ONLY lists `{stale}`, which is not a page: remove it"
        ));
    }
    for (page, errors, out) in results {
        packages += out.packages;
        commands += out.commands;
        skipped += out.skipped;
        let prose = PROSE_ONLY.iter().any(|(p, _)| *p == page);
        if prose && out.checks > 0 {
            summary.push(format!(
                "docs/{page}: compares {} outputs, remove it from PROSE_ONLY",
                out.checks
            ));
        } else if !prose && out.checks == 0 {
            summary.push(format!(
                "docs/{page}: compares no output with `agl`; check one, or add it to PROSE_ONLY with the reason"
            ));
        }
        let failed = errors.len() + out.failures.len();
        if failed > 0 {
            summary.push(format!(
                "docs/{page}: {failed} failures ({} outputs compared)",
                out.checks
            ));
        }
        report.extend(errors);
        report.extend(out.failures);
    }
    println!(
        "docs_output: {} pages, {packages} packages built, {commands} commands compared, {skipped} skipped",
        chosen.len()
    );
    assert!(
        summary.is_empty(),
        "{}\n{}",
        report.join("\n"),
        summary.join("\n")
    );
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    fn steps(text: &str) -> Vec<Step> {
        let (steps, errors) = parse(text);
        assert!(errors.is_empty(), "{errors:?}");
        steps
    }

    fn errors(text: &str) -> Vec<String> {
        parse(text).1
    }

    #[test]
    fn a_module_fence_is_main_and_a_fragment_is_nothing() {
        let text = "```rust title=\"AGL\"\nmodule app\n```\n\n```rust title=\"AGL\"\nfn f() {}\n```\n\n```rust title=\"AGL, rejected\"\nmodule app\n```\n";
        assert_eq!(
            steps(text),
            vec![
                Step::Main {
                    line: 1,
                    body: "module app\n".into(),
                    rejected: false
                },
                Step::Main {
                    line: 9,
                    body: "module app\n".into(),
                    rejected: true
                },
            ]
        );
    }

    #[test]
    fn a_comment_before_module_still_makes_a_main_file() {
        let text = "```rust title=\"AGL\"\n// the whole program\n\nmodule app\n```\n";
        assert_eq!(
            steps(text),
            vec![Step::Main {
                line: 1,
                body: "// the whole program\n\nmodule app\n".into(),
                rejected: false
            }]
        );
    }

    #[test]
    fn path_titles_write_files_and_text_path_titles_expect_them() {
        let text = "```toml title=\"agl.toml\"\n[package]\n```\n```rust title=\"src/main_test.agl\"\nmodule app\n```\n```text title=\"src/api.agli\"\nmodule app\n```\n```go title=\"Go\"\npackage main\n```\n";
        assert_eq!(
            steps(text),
            vec![
                Step::Write {
                    line: 1,
                    path: "agl.toml".into(),
                    body: "[package]\n".into(),
                    rejected: false
                },
                Step::Write {
                    line: 4,
                    path: "src/main_test.agl".into(),
                    body: "module app\n".into(),
                    rejected: false
                },
                Step::Expect {
                    line: 7,
                    path: "src/api.agli".into(),
                    body: "module app\n".into()
                },
            ]
        );
    }

    #[test]
    fn a_command_fence_runs_its_title() {
        let text = "```text title=\"agl test --seed 7 top\"\nok\n\n1 test\n```\n";
        assert_eq!(
            steps(text),
            vec![Step::Run {
                line: 1,
                args: vec!["test".into(), "--seed".into(), "7".into(), "top".into()],
                body: "ok\n\n1 test\n".into(),
                exit: None,
            }]
        );
    }

    #[test]
    fn mistyped_fences_are_errors() {
        for (text, want) in [
            ("```console title=\"agl check\"\nok\n```\n", "not `console`"),
            (
                "```rust title=\"AGL, rejects\"\nmodule app\n```\n",
                "an AGL fence is",
            ),
            (
                "```text title=\"AGl\"\nmodule app\n```\n",
                "an AGL fence is",
            ),
            (
                "```rust title=\"AGL: rejected\"\nx\n```\n",
                "an AGL fence is",
            ),
            (
                "```rust title=\"AGL-rejected\"\nx\n```\n",
                "an AGL fence is",
            ),
            ("```rust title=\"AGLs\"\nx\n```\n", "an AGL fence is"),
            (
                "```text title=\"AGL\"\nmodule app\n```\n",
                "an AGL fence is",
            ),
            ("```rust title=\"Agl check\"\nx\n```\n", "an AGL fence is"),
            (
                "```text\n\n$ agl check demo.agl\nok\n```\n",
                "starts with `$ agl`",
            ),
        ] {
            let (found, errs) = parse(text);
            assert!(found.is_empty(), "{text:?} gave {found:?}");
            assert!(
                errs.iter().any(|e| e.contains(want)),
                "{text:?} gave {errs:?}"
            );
        }
        assert!(steps("```text\nagl check\n```\n```text title=\"Go\"\n$ go vet\n```\n").is_empty());
    }

    #[test]
    fn indented_fences_lose_their_indent() {
        let text =
            "- item\n\n    ```rust title=\"AGL\"\n    module app\n\n      fn f() {}\n    ```\n";
        assert_eq!(
            steps(text),
            vec![Step::Main {
                line: 3,
                body: "module app\n\n  fn f() {}\n".into(),
                rejected: false
            }]
        );
    }

    #[test]
    fn a_doc_comment_fence_does_not_close_the_block() {
        let text = "```rust title=\"AGL\"\nmodule app\n/// ```\n/// t.equal(1, want: 1)\n/// ```\nfn f() {}\n```\n";
        let found = steps(text);
        let [Step::Main { body, .. }] = found.as_slice() else {
            panic!("not one main step: {found:?}");
        };
        assert!(body.ends_with("fn f() {}\n"), "{body}");
    }

    #[test]
    fn modifiers_apply_to_the_fence_after_them() {
        let text = "<!-- agl: exit 1 -->\n```text title=\"agl test\"\nFAIL\n```\n<!-- agl: skip seed differs per platform -->\n```text title=\"agl run\"\nx\n```\n<!-- agl: file src/main_test.agl -->\n```rust title=\"AGL, rejected\"\nmodule app\n```\n";
        assert_eq!(
            steps(text),
            vec![
                Step::Run {
                    line: 2,
                    args: vec!["test".into()],
                    body: "FAIL\n".into(),
                    exit: Some(1)
                },
                Step::Skip {
                    line: 6,
                    reason: "seed differs per platform".into()
                },
                Step::Write {
                    line: 10,
                    path: "src/main_test.agl".into(),
                    body: "module app\n".into(),
                    rejected: true
                },
            ]
        );
    }

    #[test]
    fn standalone_directives_are_steps() {
        let text = "<!-- agl: new -->\ntext\n<!-- agl: save form -->\n<!-- agl: restore form -->\n<!-- agl: replace src/main.agl:4 `print(\"a\")?` with `` -->\n<!-- agl: delete src/main.agl:12 -->\n<!-- agl: new shop -->\n";
        assert_eq!(
            steps(text),
            vec![
                Step::New {
                    line: 1,
                    name: "app".into()
                },
                Step::Save {
                    line: 3,
                    name: "form".into()
                },
                Step::Restore {
                    line: 4,
                    name: "form".into()
                },
                Step::Replace {
                    line: 5,
                    path: "src/main.agl".into(),
                    at: 4,
                    old: "print(\"a\")?".into(),
                    new: String::new(),
                },
                Step::Delete {
                    line: 6,
                    path: "src/main.agl".into(),
                    at: 12
                },
                Step::New {
                    line: 7,
                    name: "shop".into()
                },
            ]
        );
    }

    #[test]
    fn hidden_text_is_a_file_or_an_insert() {
        let text = "  <!-- agl: file demo.agl\n  module app\n\n    let x = 1\n  -->\n<!-- agl: insert src/main.agl:end\nfn g() {}\n-->\n<!-- agl: insert src/main.agl:0\n// top\n-->\n";
        assert_eq!(
            steps(text),
            vec![
                Step::Write {
                    line: 1,
                    path: "demo.agl".into(),
                    body: "module app\n\n  let x = 1\n".into(),
                    rejected: false
                },
                Step::Insert {
                    line: 6,
                    path: "src/main.agl".into(),
                    after: None,
                    body: "fn g() {}\n".into()
                },
                Step::Insert {
                    line: 9,
                    path: "src/main.agl".into(),
                    after: Some(0),
                    body: "// top\n".into()
                },
            ]
        );
    }

    #[test]
    fn other_html_comments_are_prose() {
        assert!(steps("<!-- examples: item -->\n").is_empty());
    }

    #[test]
    fn malformed_directives_are_errors() {
        for (text, want) in [
            (
                "<!-- agl: frobnicate -->\n",
                "unknown directive `frobnicate`",
            ),
            (
                "<!-- agl: skip -->\n```text title=\"agl run\"\n```\n",
                "`skip` needs a reason",
            ),
            (
                "<!-- agl: exit one -->\n```text title=\"agl run\"\n```\n",
                "`exit` needs a status",
            ),
            (
                "<!-- agl: file /etc/passwd -->\n```rust\n```\n",
                "not a relative file path",
            ),
            (
                "<!-- agl: replace src/main.agl `a` with `b` -->\n",
                "`replace` takes",
            ),
            (
                "<!-- agl: replace src/main.agl:0 `a` with `b` -->\n",
                "`replace` takes",
            ),
            ("<!-- agl: delete src/main.agl -->\n", "`delete` takes"),
            ("<!-- agl: new\n", "never closed"),
            ("<!-- agl: run -->\n", "`run` needs the arguments"),
            ("<!-- agl: new\nx\n-->\n", "`new` takes no hidden text"),
            ("<!-- agl: new ../x -->\n", "package directory name"),
            (
                "<!-- agl: insert src/main.agl:3 -->\n",
                "`insert` needs the text",
            ),
            ("<!-- agl: insert src/main.agl\nx\n-->\n", "`insert` takes"),
            ("<!-- agl: file a.agl\nx --> y\n-->\n", "cannot hold `-->`"),
            (
                "<!-- agl: exit 1 -->\n```rust title=\"AGL\"\nmodule app\n```\n",
                "apply only to a command fence",
            ),
            (
                "<!-- agl: file src/a.agl -->\n```text title=\"agl check\"\n```\n",
                "`file` before a command fence",
            ),
            (
                "<!-- agl: exit 1 -->\n<!-- agl: exit 2 -->\n```text title=\"agl check\"\n```\n",
                "the same directive twice",
            ),
        ] {
            let errs = errors(text);
            assert!(
                errs.iter().any(|e| e.contains(want)),
                "{text:?} gave {errs:?}"
            );
        }
    }

    #[test]
    fn paths_stay_inside_the_workspace() {
        assert_eq!(
            checked_path("../billing/agl.toml".into()),
            Ok("../billing/agl.toml".into())
        );
        for bad in ["../../x.agl", "src/../../../x.agl", "/etc/x.toml", ".."] {
            assert!(checked_path(bad.into()).is_err(), "{bad} accepted");
        }
        for text in [
            "<!-- agl: file ../../escape.agl -->\n```rust\n```\n",
            "<!-- agl: delete ../../x.agl:1 -->\n",
            "<!-- agl: insert src/../../../x.agl:end\nx\n-->\n",
            "```toml title=\"../../agl.toml\"\n```\n",
        ] {
            let errs = errors(text);
            assert!(
                errs.iter()
                    .any(|e| e.contains("leaves the page's workspace")),
                "{text:?} gave {errs:?}"
            );
        }
        let p = Package {
            ws: PathBuf::from("/w"),
            name: "shop".into(),
        };
        assert_eq!(
            p.resolve("../billing/src/money.agl"),
            Ok(PathBuf::from("/w/billing/src/money.agl"))
        );
        assert!(p.resolve("../../x.agl").is_err());
    }

    #[test]
    fn a_directive_needs_a_fence_right_after_it() {
        assert_eq!(
            errors("<!-- agl: exit 1 -->\n\n```text title=\"agl run\"\n```\n"),
            vec!["line 1: directive is not on the line right before a fence".to_string()]
        );
        assert_eq!(
            errors("text\n<!-- agl: skip later -->\n"),
            vec!["line 2: directive has no fence after it".to_string()]
        );
    }

    #[test]
    fn an_unclosed_fence_is_an_error() {
        assert_eq!(
            errors("```text title=\"agl run\"\nhello\n"),
            vec!["line 1: fence is never closed".to_string()]
        );
    }

    #[test]
    fn edits_change_one_line_or_fail_loudly() {
        let mut runner = Runner::new("page.md", page_root("unit-edits"));
        runner
            .write("src/main.agl", "module app\n  high\n  high high\nend\n")
            .expect("write");
        let file = runner.package().dir().join("src/main.agl");
        let replace =
            |r: &mut Runner, at| r.edit("src/main.agl", at, Change::Replace("high", "low"));
        assert_eq!(replace(&mut runner, 2), Ok(()));
        assert!(replace(&mut runner, 3).is_err_and(|e| e.contains("2 times")));
        assert!(replace(&mut runner, 4).is_err_and(|e| e.contains("not on line 4")));
        assert!(
            runner
                .edit("src/main.agl", 5, Change::Delete)
                .is_err_and(|e| e.contains("no line 5"))
        );
        assert_eq!(runner.edit("src/main.agl", 3, Change::Delete), Ok(()));
        assert_eq!(
            std::fs::read_to_string(&file).expect("edited file"),
            "module app\n  low\nend\n"
        );
        assert_eq!(
            runner.edit("src/main.agl", 0, Change::Insert("// a\n// b\n")),
            Ok(())
        );
        let end = runner.line_count("src/main.agl").expect("count");
        assert_eq!(
            runner.edit("src/main.agl", end, Change::Insert("fn f() {}\n")),
            Ok(())
        );
        assert!(
            runner
                .edit("src/main.agl", end + 2, Change::Insert("x\n"))
                .is_err_and(|e| e.contains("no line"))
        );
        assert_eq!(
            std::fs::read_to_string(&file).expect("edited file"),
            "// a\n// b\nmodule app\n  low\nend\nfn f() {}\n"
        );
        let _ = std::fs::remove_dir_all(&runner.root);
    }

    #[test]
    fn differences_name_the_first_line_and_the_counts() {
        assert_eq!(difference("a  \nb\n\n", "a\nb"), None);
        let d = difference("a\nb\n", "a\nc\nd\n").expect("differs");
        assert!(d.starts_with("output differs at line 2 (the page has 2 lines, agl printed 3)\n  expected: b\n  found:    c\n"), "{d}");
    }

    #[test]
    fn a_command_still_running_at_the_deadline_is_killed() {
        let root = page_root("unit-timeout");
        let started = Instant::now();
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let got = run_bounded(&mut cmd, &root, Duration::from_millis(200));
        assert!(got.is_err_and(|e| e.contains("timed out")));
        assert!(started.elapsed() < Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Synthetic pages run through the real `agl`, to show a wrong page fails.
#[cfg(test)]
mod page_tests {
    use super::*;

    const GOOD: &str = "module app\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(\"hi\")?\n  return Ok(())\n}\n";

    /// The failures of a page that parses cleanly, and what it compared.
    fn failures(label: &str, page: &str) -> (Vec<String>, usize) {
        let (errors, out) = check_text(label, page, page_root(label));
        assert!(errors.is_empty(), "{errors:?}");
        let _ = std::fs::remove_dir_all(page_root(label));
        (out.failures, out.checks)
    }

    fn main_fence(title: &str, body: &str) -> String {
        format!("```rust title=\"{title}\"\n{body}```\n")
    }

    #[test]
    fn a_right_page_passes() {
        let page = format!(
            "{}```text title=\"agl run\"\nhi\n```\n",
            main_fence("AGL", GOOD)
        );
        assert_eq!(failures("good-page", &page), (Vec::new(), 1));
    }

    #[test]
    fn wrong_output_fails() {
        let page = format!(
            "{}```text title=\"agl run\"\nbye\n```\n",
            main_fence("AGL", GOOD)
        );
        let (f, _) = failures("wrong-output", &page);
        assert!(
            f.len() == 1 && f[0].contains(":9: `agl run`: output differs at line 1"),
            "{f:?}"
        );
    }

    #[test]
    fn a_run_directive_needs_exit_status_zero() {
        let good = format!("{}<!-- agl: run check -->\n", main_fence("AGL", GOOD));
        assert_eq!(failures("run-good", &good), (Vec::new(), 1));
        let bad = format!(
            "{}<!-- agl: run check -->\n",
            main_fence("AGL", &GOOD.replace("Ok(())", "Ok(1)"))
        );
        let (f, checks) = failures("run-bad", &bad);
        assert_eq!(checks, 1);
        assert!(
            f.len() == 1
                && f[0].contains(":9: `agl check`: exit status Some(1), the page needs 0")
                && f[0].contains("agl printed:\n    src/main.agl:"),
            "{f:?}"
        );
    }

    #[test]
    fn a_wrong_exit_status_fails() {
        let page = format!(
            "{}<!-- agl: exit 1 -->\n```text title=\"agl run\"\nhi\n```\n",
            main_fence("AGL", GOOD)
        );
        let (f, _) = failures("wrong-exit", &page);
        assert!(
            f.len() == 1 && f[0].contains("exit status Some(0), the page says 1"),
            "{f:?}"
        );
    }

    #[test]
    fn a_rejected_fence_that_checks_clean_fails_until_it_is_edited() {
        let page = format!(
            "{}```text title=\"agl check\"\n```\n<!-- agl: replace src/main.agl:4 `\"hi\"` with `\"ho\"` -->\n```text title=\"agl check\"\n```\n",
            main_fence("AGL, rejected", GOOD)
        );
        let (f, checks) = failures("rejected-clean", &page);
        assert_eq!(checks, 2);
        assert!(
            f.len() == 1
                && f[0].contains(":9: `agl check`: exit status 0 after an `AGL, rejected` fence"),
            "{f:?}"
        );
    }

    #[test]
    fn a_wrong_written_file_fails() {
        let page = format!(
            "{}```text title=\"agl api\"\nwrote src/api.agli\n```\n```text title=\"src/api.agli\"\nmodule app\n```\n```text title=\"src/missing.agli\"\n```\n",
            main_fence("AGL", GOOD)
        );
        let (f, checks) = failures("wrong-file", &page);
        assert_eq!(checks, 3);
        assert!(
            f.len() == 2
                && f[0].contains("`src/api.agli` differs")
                && f[1].contains("`src/missing.agli`:"),
            "{f:?}"
        );
    }

    #[test]
    fn steps_that_cannot_run_fail() {
        let page = "<!-- agl: save early -->\n```text title=\"agl check\"\n```\n<!-- agl: restore never -->\n<!-- agl: insert src/main.agl:end\nfn f() {}\n-->\n";
        let (f, _) = failures("cannot-run", page);
        assert_eq!(f.len(), 4, "{f:?}");
        assert!(f[0].contains(":1: `save early` with no package"), "{f:?}");
        assert!(
            f[1].contains(":2: `agl check` runs before any package"),
            "{f:?}"
        );
        assert!(f[2].contains(":4: `restore never`: nothing saved"), "{f:?}");
        assert!(f[3].contains(":5: insert into `src/main.agl`"), "{f:?}");
    }

    #[test]
    fn sibling_packages_share_a_workspace_and_save_together() {
        let page = "<!-- agl: new shop -->\n<!-- agl: file ../billing/agl.toml -->\n```toml title=\"billing/agl.toml\"\n[package]\nname = \"billing\"\nversion = \"0.1.0\"\nedition = \"2027\"\n```\n<!-- agl: save both -->\n<!-- agl: restore both -->\n```text title=\"../billing/agl.toml\"\n[package]\nname = \"billing\"\nversion = \"0.1.0\"\nedition = \"2027\"\n```\n```text title=\"agl.toml\"\n[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2027\"\n```\n";
        assert_eq!(failures("siblings", page), (Vec::new(), 2));
    }
}
