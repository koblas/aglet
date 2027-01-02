//! The guide's own conformance test (designs 587 and 1073). Every code block of
//! `src/guide.md` and `src/topics.md` is a case: `agl` blocks build packages that must parse,
//! format to themselves, check clean and pass `agl test`; `reject=` blocks
//! must give exactly the diagnostic they name; `text output`, `toml` and `sh`
//! blocks must match what the toolchain prints, writes and accepts. Every
//! diagnostic name in the text must exist and have a `reject=` block; every
//! `agl` command must exist and show only its own flags. Comments must pair
//! up, the printed text must close every code block it opens, fit the byte
//! cap, and give the sections in the outline's order. Each fixture under
//! `tests/fixtures/guide/` breaks one of these rules.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use agl::guide::{self, is_fence};
use agl_syntax::codes;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The commands the guide may name, each with the flags it may show.
const COMMANDS: &[(&str, &[&str])] = &[
    ("check", &[]),
    ("fix", &["--review"]),
    ("fmt", &[]),
    ("test", &["--seed", "--explore"]),
    ("explain", &[]),
    ("guide", &[]),
    ("run", &["--"]),
    ("query", &["--in"]),
    ("oracle-diff", &[]),
];

/// Flags the guide may show before or after any command.
const GLOBAL_FLAGS: &[&str] = &["--json"];

/// The manifest of every package a block opens.
const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n";

/// The cap on what `agl guide` prints: about 6,500 tokens at the 1.8 bytes a
/// token measured in the gate 3 trial (decision GD-13).
const MAX_BYTES: usize = 12_000;

/// The cap on one topic (decision GD-13).
const MAX_TOPIC_BYTES: usize = 5_000;

/// The guide's sections, in outline order.
const SECTION_IDS: &[&str] = &[
    "working-in-agl",
    "a-whole-program-and-its-test",
    "declarations-and-types",
    "rules-that-differ-from-go-rust-and-typescript",
    "standard-library",
    "topics",
];

/// The topics, in the order the guide lists them.
const TOPIC_IDS: &[&str] = &[
    "strings",
    "lists",
    "maps",
    "options",
    "sequences",
    "methods",
    "refinements",
    "files",
    "time",
    "tasks",
    "channels",
    "contracts",
    "testing",
    "habits",
    "commands",
];

/// One broken rule, at a 1-based line of the guide's source.
#[derive(Debug)]
struct Failure {
    line: usize,
    message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// A fenced block: the line of its opening fence, its info string, its text.
struct Block {
    line: usize,
    info: String,
    body: String,
}

/// Whether a package is meant to check clean or to give one diagnostic.
enum Expect {
    Clean,
    Reject { name: String, formatted: bool },
}

/// A package the blocks build: its files (path under the package, text,
/// line of the block) and the `text output` its check must print.
struct Package {
    line: usize,
    expect: Expect,
    files: Vec<(String, String, usize)>,
    output: Option<(usize, String)>,
}

/// Checks guide source `text` against every rule above; an empty result is a
/// pass. Sections are compared to `expected_ids`, the printed size to
/// `max_bytes`.
fn check_guide(text: &str, expected_ids: &[&str], max_bytes: usize) -> Vec<Failure> {
    let mut fails = Vec::new();
    let printed = guide::strip(text);
    if printed.len() > max_bytes {
        fails.push(Failure {
            line: 1,
            message: format!(
                "the printed guide is {} bytes, over the cap of {max_bytes}",
                printed.len()
            ),
        });
    }
    // A broken comment hides or shows the wrong text; what is printed after
    // it says nothing more, so it is the one failure about the printed form.
    // A source fence with no end is reported by `blocks`.
    let odd_fences = |t: &str| t.lines().filter(|l| is_fence(l)).count() % 2 == 1;
    if let Some(f) = comment_failure(text) {
        fails.push(f);
    } else if odd_fences(&printed) && !odd_fences(text) {
        fails.push(Failure {
            line: 1,
            message: "the printed guide has a code block with no end; is a comment opened inside \
                      a code block?"
                .to_owned(),
        });
    } else {
        check_sections(text, &printed, expected_ids, &mut fails);
    }
    let mut mentions = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        scan_names(line, i + 1, &mut mentions, &mut fails);
        // A fence's info string (` ```agl reject=… `) is not a command.
        if !is_fence(line) {
            scan_commands(line, i + 1, &mut fails);
        }
    }
    let rejected = check_blocks(text, &mut fails);
    for (name, line) in mentions {
        if !rejected.contains(&name) {
            fails.push(Failure {
                line,
                message: format!("`{name}` has no `agl reject={name}` block, hidden or shown"),
            });
        }
    }
    fails.sort_by_key(|f| f.line);
    fails
}

/// The first `<!--` with no `-->` after it, `-->` with no `<!--` before it,
/// or `<!--` inside a comment: comments do not nest.
fn comment_failure(text: &str) -> Option<Failure> {
    let mut open: Option<usize> = None;
    for (i, line) in text.lines().enumerate() {
        let mut rest = line;
        loop {
            let end = rest.find("-->");
            // A `<!--` that comes before the next `-->`.
            let start = rest.find("<!--").filter(|s| end.is_none_or(|e| *s < e));
            let message = match (open, start, end) {
                (None, Some(s), _) => {
                    open = Some(i + 1);
                    rest = rest.get(s + 4..).unwrap_or("");
                    continue;
                }
                (None, None, Some(_)) => "`-->` closes no comment",
                (Some(_), Some(_), _) => "`<!--` inside a comment; comments do not nest",
                (Some(_), None, Some(e)) => {
                    open = None;
                    rest = rest.get(e + 3..).unwrap_or("");
                    continue;
                }
                (_, None, None) => break,
            };
            return Some(Failure {
                line: i + 1,
                message: message.to_owned(),
            });
        }
    }
    open.map(|line| Failure {
        line,
        message: "`<!--` is not closed: the printed guide ends here".to_owned(),
    })
}

fn check_sections(text: &str, printed: &str, expected: &[&str], fails: &mut Vec<Failure>) {
    let g = match guide::split(printed) {
        Ok(g) => g,
        Err(e) => {
            fails.push(Failure {
                line: 1,
                message: e,
            });
            return;
        }
    };
    let ids: Vec<&str> = g.sections.iter().map(|s| s.id.as_str()).collect();
    if ids == expected {
        return;
    }
    let at = ids.iter().zip(expected).take_while(|(a, b)| a == b).count();
    let mut in_fence = false;
    let headings: Vec<usize> = text
        .lines()
        .enumerate()
        .filter(|(_, l)| {
            if is_fence(l) {
                in_fence = !in_fence;
            }
            !in_fence && l.starts_with("## ")
        })
        .map(|(i, _)| i + 1)
        .collect();
    fails.push(Failure {
        line: headings.get(at).or(headings.last()).copied().unwrap_or(1),
        message: format!("sections are {ids:?}, expected {expected:?}"),
    });
}

/// Every word of the shape `<area>-<word>…` must be a diagnostic name; each
/// name goes into `mentions` with the line it first appears on.
fn scan_names(
    line: &str,
    n: usize,
    mentions: &mut BTreeMap<String, usize>,
    fails: &mut Vec<Failure>,
) {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for run in line.split(|c: char| !is_word(c)) {
        let run = run.trim_end_matches('-');
        let words: Vec<&str> = run.split('-').collect();
        let Some(area) = words.first() else { continue };
        if words.len() < 2 || !codes::AREAS.contains(area) {
            continue;
        }
        if codes::lookup(run).is_none() {
            fails.push(Failure {
                line: n,
                message: format!("`{run}` is not a diagnostic name"),
            });
        } else {
            mentions.entry(run.to_owned()).or_insert(n);
        }
    }
}

/// Every `agl <word>` must name a command the guide may mention, and every
/// flag up to the end of its inline code (or of the line) must be one that
/// command, or every command, may show.
fn scan_commands(line: &str, n: usize, fails: &mut Vec<Failure>) {
    let mut from = 0;
    while let Some(at) = line.get(from..).and_then(|s| s.find("agl ")) {
        let start = from + at;
        from = start + 4;
        let before = line.get(..start).and_then(|s| s.chars().next_back());
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
            continue;
        }
        let rest = line.get(from..).unwrap_or("");
        let rest = match before {
            Some('`') => rest.split('`').next().unwrap_or(""),
            _ => rest,
        };
        let mut command: Option<(&str, &[&str])> = None;
        for word in rest.split_whitespace() {
            let word = word.trim_end_matches([',', '.', ';', ':', ')']);
            if word.len() > 1 && word.starts_with('-') {
                let flag = word.split('=').next().unwrap_or(word);
                let allowed = command.map_or(&[][..], |(_, flags)| flags);
                if !GLOBAL_FLAGS.contains(&flag) && !allowed.contains(&flag) {
                    let of = command.map_or("`agl`".to_owned(), |(c, _)| format!("`agl {c}`"));
                    fails.push(Failure {
                        line: n,
                        message: format!("`{flag}` is not a flag of {of} the guide may show"),
                    });
                }
                continue;
            }
            if command.is_some() {
                continue;
            }
            let word: String = word
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            match COMMANDS.iter().find(|(c, _)| *c == word) {
                Some(&c) => command = Some(c),
                None => {
                    fails.push(Failure {
                        line: n,
                        message: format!("`agl {word}` is not a command the guide may name"),
                    });
                    break;
                }
            }
        }
    }
}

/// The fenced blocks of `text`, hidden ones included. A fence with an info
/// string inside an open block means the block was not closed; the open block
/// is dropped and the fence opens the next one.
fn blocks(text: &str, fails: &mut Vec<Failure>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut open: Option<Block> = None;
    for (i, line) in text.lines().enumerate() {
        let fence = if is_fence(line) { line.get(3..) } else { None };
        match (&mut open, fence) {
            (Some(_), Some(info)) if info.trim().is_empty() => out.extend(open.take()),
            (slot @ Some(_), Some(info)) => {
                if let Some(b) = slot.replace(Block {
                    line: i + 1,
                    info: info.trim().to_owned(),
                    body: String::new(),
                }) {
                    fails.push(Failure {
                        line: b.line,
                        message: format!("code block is not closed before the fence at {}", i + 1),
                    });
                }
            }
            (None, Some(info)) => {
                open = Some(Block {
                    line: i + 1,
                    info: info.trim().to_owned(),
                    body: String::new(),
                });
            }
            (Some(b), _) => {
                b.body.push_str(line);
                b.body.push('\n');
            }
            (None, None) => {}
        }
    }
    if let Some(b) = open {
        fails.push(Failure {
            line: b.line,
            message: "code block is not closed".to_owned(),
        });
    }
    out
}

/// Checks every block and returns the names the `reject=` blocks give.
fn check_blocks(text: &str, fails: &mut Vec<Failure>) -> BTreeSet<String> {
    let mut rejected = BTreeSet::new();
    let mut pkg: Option<Package> = None;
    let mut toml_pending: Option<usize> = None;
    let mut after_reject = false;
    for b in blocks(text, fails) {
        let words: Vec<&str> = b.info.split_whitespace().collect();
        let opens_clean = words.as_slice() == ["agl"];
        if let Some(line) = toml_pending.take()
            && !opens_clean
        {
            fails.push(Failure {
                line,
                message: "a `toml` block must come right before an `agl` block".to_owned(),
            });
        }
        let was_after_reject = std::mem::replace(&mut after_reject, false);
        match words.as_slice() {
            ["agl"] => {
                run_package(pkg.take(), fails);
                pkg = Some(Package::new(b.line, Expect::Clean, b.body));
            }
            ["agl", file] if file.starts_with("file=") => {
                let path = file.trim_start_matches("file=");
                match pkg.as_mut() {
                    _ if !valid_path(path) => fails.push(Failure {
                        line: b.line,
                        message: format!("`{path}` is not a path `src/<name>.agl`"),
                    }),
                    Some(p) => {
                        after_reject = matches!(p.expect, Expect::Reject { .. });
                        p.files.push((path.to_owned(), b.body, b.line));
                    }
                    None => fails.push(Failure {
                        line: b.line,
                        message: "a `file=` block with no package open".to_owned(),
                    }),
                }
            }
            ["agl", reject, rest @ ..] if reject.starts_with("reject=") => {
                run_package(pkg.take(), fails);
                let name = reject.trim_start_matches("reject=").to_owned();
                rejected.insert(name.clone());
                let formatted = match rest {
                    [] => true,
                    ["unformatted"] => false,
                    _ => {
                        fails.push(Failure {
                            line: b.line,
                            message: format!("unknown fence `{}`", b.info),
                        });
                        true
                    }
                };
                pkg = Some(Package::new(
                    b.line,
                    Expect::Reject { name, formatted },
                    b.body,
                ));
                after_reject = true;
            }
            ["text", "output"] => match pkg.as_mut() {
                Some(p) if was_after_reject && p.output.is_none() => {
                    p.output = Some((b.line, b.body))
                }
                _ => fails.push(Failure {
                    line: b.line,
                    message: "a `text output` block must follow a `reject=` block".to_owned(),
                }),
            },
            ["toml"] => {
                if b.body != MANIFEST {
                    fails.push(Failure {
                        line: b.line,
                        message: format!(
                            "the manifest differs from the one the harness writes:\n{MANIFEST}"
                        ),
                    });
                }
                toml_pending = Some(b.line);
            }
            ["sh"] => {
                for (i, l) in b.body.lines().enumerate() {
                    if !l.trim().is_empty() && !l.starts_with("agl ") {
                        fails.push(Failure {
                            line: b.line + 1 + i,
                            message: "an `sh` line must start with `agl `".to_owned(),
                        });
                    }
                }
            }
            _ => fails.push(Failure {
                line: b.line,
                message: format!(
                    "fence `{}` is not one the guide may use; put a wrong form in inline code",
                    b.info
                ),
            }),
        }
    }
    if let Some(line) = toml_pending {
        fails.push(Failure {
            line,
            message: "a `toml` block must come right before an `agl` block".to_owned(),
        });
    }
    run_package(pkg, fails);
    rejected
}

/// `src/` then names of `[a-z0-9_]` joined by `/`, ending in `.agl`.
fn valid_path(path: &str) -> bool {
    let Some(rest) = path
        .strip_prefix("src/")
        .and_then(|p| p.strip_suffix(".agl"))
    else {
        return false;
    };
    rest.split('/').all(|seg| {
        !seg.is_empty()
            && seg
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })
}

impl Package {
    fn new(line: usize, expect: Expect, main: String) -> Package {
        Package {
            line,
            expect,
            files: vec![("src/main.agl".to_owned(), main, line)],
            output: None,
        }
    }
}

/// A package directory, removed when dropped unless `AGL_GUIDE_KEEP` is set.
struct PackageDir(PathBuf);

impl Drop for PackageDir {
    fn drop(&mut self) {
        if std::env::var_os("AGL_GUIDE_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// A fresh, empty package directory for one package of one `check_guide` call.
fn package_dir() -> PackageDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("guide")
        .join(format!("{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("create package dir");
    PackageDir(d)
}

fn agl(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run agl")
}

fn shown(o: &Output) -> String {
    format!(
        "exit {:?}\n{}{}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// Checks one package; reports at most one failure, for the first step that
/// fails, so a block with one mistake gives one failure.
fn run_package(pkg: Option<Package>, fails: &mut Vec<Failure>) {
    let Some(pkg) = pkg else { return };
    if let Some(f) = package_failure(&pkg) {
        fails.push(f);
    }
}

fn package_failure(pkg: &Package) -> Option<Failure> {
    let clean = matches!(pkg.expect, Expect::Clean);
    let formatted = match &pkg.expect {
        Expect::Clean => true,
        Expect::Reject { formatted, .. } => *formatted,
    };
    for (path, text, line) in &pkg.files {
        let fail = |message: String| {
            Some(Failure {
                line: *line,
                message: format!("{path}: {message}"),
            })
        };
        if clean {
            let parsed = agl_syntax::parse_file(text);
            if let Some(d) = parsed.diagnostics.first() {
                return fail(format!("does not parse: {} {}", d.code, d.message));
            }
        }
        if formatted {
            match agl_syntax::fmt::format(text) {
                Ok(out) if out == *text => {}
                Ok(out) => {
                    let (n, want) = out
                        .lines()
                        .zip(text.lines().chain(std::iter::repeat("")))
                        .enumerate()
                        .find(|(_, (o, t))| o != t)
                        .map_or((0, ""), |(n, (o, _))| (n, o));
                    return fail(format!(
                        "does not format to itself; its line {} formats as:\n{want}",
                        n + 1
                    ));
                }
                Err(e) => {
                    return fail(format!(
                        "cannot be formatted ({e:?}); mark the block `unformatted`"
                    ));
                }
            }
        }
    }
    let guard = package_dir();
    let dir = guard.0.as_path();
    std::fs::write(dir.join("agl.toml"), MANIFEST).expect("write agl.toml");
    for (path, text, _) in &pkg.files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().expect("a file path has a parent"))
            .expect("create src dir");
        std::fs::write(&p, text).expect("write source");
    }
    let fail = |message: String| {
        Some(Failure {
            line: pkg.line,
            message,
        })
    };
    match &pkg.expect {
        Expect::Clean => {
            let o = agl(&["check"], dir);
            if o.status.code() != Some(0) || !o.stdout.is_empty() || !o.stderr.is_empty() {
                return fail(format!("`agl check` is not clean: {}", shown(&o)));
            }
            if pkg.files.iter().any(|(p, _, _)| p.ends_with("_test.agl")) {
                let o = agl(&["test"], dir);
                if o.status.code() != Some(0) {
                    return fail(format!("`agl test` fails: {}", shown(&o)));
                }
            }
        }
        Expect::Reject { name, .. } => {
            let o = agl(&["--json", "check"], dir);
            let found: Vec<String> = String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .filter_map(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_owned))
                .collect();
            if found != [name.as_str()] {
                return fail(format!(
                    "expected exactly `{name}`, got {found:?}: {}",
                    shown(&o)
                ));
            }
            if let Some((line, want)) = &pkg.output {
                let o = agl(&["check"], dir);
                let got = String::from_utf8_lossy(&o.stdout);
                if got != *want {
                    return Some(Failure {
                        line: *line,
                        message: format!("`agl check` prints:\n{got}"),
                    });
                }
            }
        }
    }
    None
}

#[test]
fn a_fence_inside_an_open_block_reports_it_and_opens_the_next() {
    let mut fails = Vec::new();
    let got = blocks(
        "```agl\na\n```sh\nagl check\n```\n```toml\n```  \n",
        &mut fails,
    );
    let infos: Vec<&str> = got.iter().map(|b| b.info.as_str()).collect();
    assert_eq!(infos, ["sh", "toml"]);
    assert!(matches!(fails.as_slice(), [f] if f.line == 1 && f.message.contains("not closed")));
}

#[test]
fn comments_pair_up_and_do_not_nest() {
    let line = |t: &str| comment_failure(t).map(|f| f.line);
    assert_eq!(line("a <!-- b --> c\n<!--\nd\n-->\n"), None);
    assert_eq!(line("a\n<!-- b\nc\n"), Some(2));
    assert_eq!(line("a -->\n"), Some(1));
    assert_eq!(line("<!-- a\n<!-- b -->\n"), Some(2));
}

#[test]
fn flags_are_checked_per_command() {
    let count = |t: &str| {
        let mut fails = Vec::new();
        scan_commands(t, 1, &mut fails);
        fails.len()
    };
    assert_eq!(
        count("`agl --json test --seed 3 word` and `agl fix --review`"),
        0
    );
    assert_eq!(count("`agl fix --seed 3`"), 1);
    assert_eq!(count("`agl --quiet check`"), 1);
    assert_eq!(count("`agl check` then `--review`"), 0);
}

#[test]
fn the_guide_holds() {
    let fails = check_guide(guide::SOURCE, SECTION_IDS, MAX_BYTES);
    let report: Vec<String> = fails.iter().map(ToString::to_string).collect();
    assert!(
        fails.is_empty(),
        "{} failures in guide.md:\n{}",
        fails.len(),
        report.join("\n")
    );
}

#[test]
fn the_topics_hold() {
    let mut fails = check_guide(guide::TOPICS, TOPIC_IDS, usize::MAX);
    fails.extend(borrowed_packages(guide::TOPICS));
    let report: Vec<String> = fails.iter().map(ToString::to_string).collect();
    assert!(
        fails.is_empty(),
        "{} failures in topics.md:\n{}",
        fails.len(),
        report.join("\n")
    );
    for t in guide::topics().expect("topics") {
        let size = t.body.len();
        assert!(size <= MAX_TOPIC_BYTES, "topic {} is {size} bytes", t.id);
        assert!(codes::lookup(&t.id).is_none(), "{} is a diagnostic", t.id);
    }
}

/// A `file=` block that is the first code block of its section: it would be
/// checked against a package that its topic does not show.
fn borrowed_packages(text: &str) -> Vec<Failure> {
    let mut fails = Vec::new();
    let mut in_fence = false;
    let mut opened = false;
    for (i, line) in text.lines().enumerate() {
        if is_fence(line) {
            in_fence = !in_fence;
            if in_fence && line.contains(" file=") && !opened {
                fails.push(Failure {
                    line: i + 1,
                    message: "a `file=` block before its topic opens a package".to_owned(),
                });
            }
            opened |= in_fence;
        } else if !in_fence && line.starts_with("## ") {
            opened = false;
        }
    }
    fails
}

#[test]
fn a_topic_cannot_borrow_the_package_of_the_one_before() {
    let block = "```agl file=src/a.agl\nx\n```\n";
    let own = format!("## a\n```agl\nx\n```\n{block}");
    assert!(borrowed_packages(&own).is_empty());
    let fails = borrowed_packages(&format!("{own}## b\n{block}"));
    assert!(matches!(fails.as_slice(), [f] if f.line == 9), "{fails:?}");
}

/// The guide's last section lists every topic once, in order, and no other.
#[test]
fn the_guide_lists_every_topic() {
    let g = guide::split(&guide::strip(guide::SOURCE)).expect("split");
    let body = &g.sections.last().expect("a last section").body;
    let listed: Vec<&str> = body
        .lines()
        .filter_map(|l| l.strip_prefix("| `")?.split('`').next())
        .collect();
    assert_eq!(listed, TOPIC_IDS);
}

/// Each fixture breaks one rule: the expected section ids, the byte cap, and
/// the line and a fragment of the one failure it must give.
const FIXTURES: &[(&str, &[&str], usize, usize, &str)] = &[
    (
        "block-does-not-check.md",
        &["a"],
        MAX_BYTES,
        5,
        "`agl check` is not clean",
    ),
    (
        "block-not-formatted.md",
        &["a"],
        MAX_BYTES,
        5,
        "does not format to itself",
    ),
    (
        "file-without-package.md",
        &["a"],
        MAX_BYTES,
        5,
        "no package open",
    ),
    ("failing-test.md", &["a"], MAX_BYTES, 5, "`agl test` fails"),
    (
        "reject-wrong-name.md",
        &["a"],
        MAX_BYTES,
        5,
        "expected exactly `call-bool-label-missing`",
    ),
    (
        "reject-two-diagnostics.md",
        &["a"],
        MAX_BYTES,
        5,
        "expected exactly `call-return-missing`",
    ),
    (
        "output-mismatch.md",
        &["a"],
        MAX_BYTES,
        14,
        "`agl check` prints",
    ),
    (
        "toml-mismatch.md",
        &["a"],
        MAX_BYTES,
        5,
        "the manifest differs",
    ),
    ("go-fence.md", &["a"], MAX_BYTES, 5, "fence `go`"),
    (
        "unknown-name.md",
        &["a"],
        MAX_BYTES,
        5,
        "`type-value-wrong` is not a diagnostic name",
    ),
    (
        "unknown-command.md",
        &["a"],
        MAX_BYTES,
        5,
        "`agl build` is not a command",
    ),
    ("sh-line.md", &["a"], MAX_BYTES, 7, "must start with `agl `"),
    ("over-cap.md", &["a"], 20, 1, "over the cap of 20"),
    ("out-of-order.md", &["a", "b"], MAX_BYTES, 3, "sections are"),
    (
        "fence-not-closed.md",
        &["a"],
        MAX_BYTES,
        5,
        "code block is not closed",
    ),
    (
        "toml-without-package.md",
        &["a"],
        MAX_BYTES,
        5,
        "right before an `agl` block",
    ),
    (
        "comment-not-closed.md",
        &["a"],
        MAX_BYTES,
        7,
        "`<!--` is not closed",
    ),
    (
        "comment-in-fence.md",
        &["a"],
        MAX_BYTES,
        1,
        "code block with no end",
    ),
    (
        "name-without-reject.md",
        &["a"],
        MAX_BYTES,
        5,
        "`name-binding-unused` has no `agl reject=name-binding-unused` block",
    ),
    (
        "unknown-flag.md",
        &["a"],
        MAX_BYTES,
        5,
        "`--check` is not a flag of `agl fmt`",
    ),
    (
        "file-path-invalid.md",
        &["a"],
        MAX_BYTES,
        9,
        "is not a path `src/<name>.agl`",
    ),
];

#[test]
fn each_fixture_gives_its_one_failure() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/guide");
    let mut wrong = Vec::new();
    for (file, ids, max, line, fragment) in FIXTURES {
        let text =
            std::fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let fails = check_guide(&text, ids, *max);
        let ok = matches!(fails.as_slice(), [f] if f.line == *line && f.message.contains(fragment));
        if !ok {
            let got: Vec<String> = fails.iter().map(ToString::to_string).collect();
            wrong.push(format!(
                "{file}: want one failure at line {line} with `{fragment}`, got:\n{}",
                got.join("\n")
            ));
        }
    }
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .expect("fixtures dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = FIXTURES.iter().map(|f| f.0.to_owned()).collect();
    listed.sort();
    assert_eq!(on_disk, listed, "every fixture is listed once");
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
