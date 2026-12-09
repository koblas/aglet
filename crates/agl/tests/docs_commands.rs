//! Holds `docs/toolchain/` to the rule that every command of `agl` has a
//! page. The commands, their subcommands and their flags come from the
//! binary: `agl --help`, `agl <command> --help` and
//! `agl <command> <subcommand> --help`, whose `Commands:` and `Options:`
//! blocks clap writes from the definitions in `main.rs`. (The `Cli` type is
//! private to the binary, so a test cannot ask clap for it.)
//!
//! A command's page is a `.md` file directly in `docs/toolchain/` whose
//! first heading names it in backticks, as in ``# `agl check` ``. One page
//! may name several commands (``# `agl lex` and `agl parse` ``). The site
//! fails when
//!
//! - a command has no page, or two;
//! - a long flag of a command (`--seed`), or of one of its subcommands, is
//!   in no inline code span of its page;
//! - a subcommand (`agl query def`) has no heading on its command's page
//!   that names it in backticks, or a heading names a subcommand the binary
//!   does not have;
//! - a command's page is not in the `Commands` group of the `Toolchain` tab
//!   in `mkdocs.yml`;
//! - a page in that group names no command, or one the binary does not
//!   have.
//!
//! Whether the output a page shows is what `agl` prints is `docs_output.rs`;
//! this test only says that the description is there.

// reason: a test harness; a failed read or a failed run should stop the test.
#![allow(clippy::panic, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// The directory of the command pages, under the repository root.
const DIR: &str = "docs/toolchain";

/// The nav group that lists them.
const GROUP: &str = "Commands";

/// Flags and the subcommand clap adds to everything: they describe clap,
/// not a command.
const BUILT_IN: &[&str] = &["--help", "--version", "help"];

/// One command, as its `--help` describes it.
#[derive(Debug, Default, PartialEq)]
struct Cmd {
    name: String,
    /// Its long flags, `--` included.
    flags: Vec<String>,
    subcommands: Vec<Cmd>,
}

/// The names in the `Commands:` block and the long flags in the `Options:`
/// block of one `--help` text. A block runs from its header to the next
/// line that is not indented.
fn parse_help(help: &str) -> (Vec<String>, Vec<String>) {
    let (mut commands, mut flags) = (Vec::new(), Vec::new());
    let mut block = "";
    for line in help.lines() {
        if !line.starts_with(' ') {
            block = line.trim();
            continue;
        }
        let mut words = line.split_whitespace();
        match block {
            "Commands:" => {
                // A wrapped description is indented further than a name.
                let indent = line.len() - line.trim_start().len();
                if let Some(name) = words.next().filter(|_| indent == 2) {
                    commands.push(name.to_string());
                }
            }
            "Options:" => {
                let flag = words
                    .take(2)
                    .map(|w| w.trim_end_matches(','))
                    .find(|w| w.starts_with("--"));
                if let Some(flag) = flag {
                    flags.push(flag.to_string());
                }
            }
            _ => {}
        }
    }
    let keep = |v: Vec<String>| {
        v.into_iter()
            .filter(|w| !BUILT_IN.contains(&w.as_str()))
            .collect()
    };
    (keep(commands), keep(flags))
}

/// `agl <path> --help`, parsed, with every subcommand's help below it.
fn command(path: &[&str]) -> Cmd {
    let out = Command::new(env!("CARGO_BIN_EXE_agl"))
        .args(path)
        .arg("--help")
        .output()
        .expect("run agl --help");
    assert!(out.status.success(), "agl {} --help failed", path.join(" "));
    let (names, flags) = parse_help(&String::from_utf8_lossy(&out.stdout));
    let subcommands = names
        .iter()
        .map(|name| {
            let mut below = path.to_vec();
            below.push(name);
            command(&below)
        })
        .collect();
    Cmd {
        name: path.last().copied().unwrap_or("agl").to_string(),
        flags,
        subcommands,
    }
}

/// The inline code spans of `page`: the text between single backticks, on
/// lines outside fences and HTML comments.
fn code_spans(page: &str) -> Vec<&str> {
    let mut spans = Vec::new();
    let (mut in_fence, mut in_comment) = (false, false);
    for raw in page.lines() {
        let line = raw.trim();
        if in_fence {
            in_fence = !line.starts_with("```");
        } else if in_comment {
            in_comment = !line.ends_with("-->");
        } else if line.starts_with("```") {
            in_fence = true;
        } else if line.starts_with("<!--") {
            in_comment = !line.ends_with("-->");
        } else {
            spans.extend(line.split('`').skip(1).step_by(2));
        }
    }
    spans
}

/// The words of a code span: runs of letters, digits and hyphens.
fn words(span: &str) -> impl Iterator<Item = &str> {
    span.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| !w.is_empty())
}

/// The names after `agl` and `prefix` in the code spans of `text`: with no
/// prefix, the commands of `` `agl check` ``; with `["query"]`, the
/// subcommands of `` `agl query def <name>` ``.
fn named(text: &str, prefix: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for span in code_spans(text) {
        let mut w = words(span);
        if w.next() != Some("agl") || !prefix.iter().all(|p| w.next() == Some(p)) {
            continue;
        }
        if let Some(name) = w.next().filter(|n| !n.starts_with('-')) {
            out.push(name.to_string());
        }
    }
    out
}

/// The first heading of `page`, when it is a level-one heading.
fn h1(page: &str) -> Option<&str> {
    page.lines()
        .find(|l| l.starts_with('#'))
        .filter(|l| l.starts_with("# "))
}

/// The headings of `page` below the first level, outside fences.
fn headings(page: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in page.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence && line.starts_with("##") {
            out.push(line);
        }
    }
    out
}

/// The pages of the `group` nav group under the `Toolchain` tab of
/// `mkdocs`, as paths under `docs/`. A group is the lines indented further
/// than its own line.
fn nav_group(mkdocs: &str, group: &str) -> Vec<String> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut out = Vec::new();
    // The indents of the `Toolchain` line and, inside it, the group's line.
    let (mut tab, mut inside) = (None, None);
    for line in mkdocs.lines().filter(|l| !l.trim().is_empty()) {
        let depth = indent(line);
        let entry = line.trim().trim_start_matches("- ");
        if tab.is_some_and(|t| depth <= t) {
            tab = None;
        }
        if inside.is_some_and(|g| depth <= g) {
            inside = None;
        }
        if entry == "Toolchain:" {
            tab = Some(depth);
        } else if tab.is_some() && entry == format!("{group}:") {
            inside = Some(depth);
        } else if inside.is_some()
            && let Some(path) = entry.rsplit(' ').next().filter(|p| p.ends_with(".md"))
        {
            out.push(path.to_string());
        }
    }
    out
}

/// What is wrong with `pages` (file name under `docs/toolchain/` to text)
/// and the nav `group` (paths under `docs/`) as the description of `cli`,
/// one message per finding. Empty when every command is described.
fn check(cli: &Cmd, pages: &BTreeMap<String, String>, group: &[String]) -> Vec<String> {
    let mut errors = Vec::new();
    // Each page's commands, from its first heading.
    let titled: BTreeMap<&str, Vec<String>> = pages
        .iter()
        .map(|(file, text)| (file.as_str(), named(h1(text).unwrap_or(""), &[])))
        .collect();
    let in_group = |file: &str| group.iter().any(|g| *g == format!("toolchain/{file}"));

    for cmd in &cli.subcommands {
        let shown = format!("`agl {}`", cmd.name);
        let homes: Vec<&str> = titled
            .iter()
            .filter(|(_, names)| names.contains(&cmd.name))
            .map(|(file, _)| *file)
            .collect();
        let file = match homes.as_slice() {
            [] => {
                errors.push(format!(
                    "{shown} has no page: add a file in {DIR}/ whose first heading is `# {shown}`"
                ));
                continue;
            }
            [one] => *one,
            many => {
                errors.push(format!(
                    "{shown} has {} pages: {}",
                    many.len(),
                    many.join(", ")
                ));
                continue;
            }
        };
        let at = format!("{DIR}/{file}");
        if !in_group(file) {
            errors.push(format!(
                "{at}: the page of {shown} is not in the `{GROUP}` group of the nav in mkdocs.yml"
            ));
        }
        let Some(text) = pages.get(file) else {
            continue;
        };
        let spans = code_spans(text);
        let mentions = |flag: &str| {
            let name = flag.trim_start_matches('-');
            spans.iter().any(|s| {
                s.split("--")
                    .skip(1)
                    .any(|rest| words(rest).next() == Some(name))
            })
        };
        // clap lists a global flag under every command: name each once.
        let mut all_flags: Vec<&String> = Vec::new();
        let below = cmd.subcommands.iter().flat_map(|s| &s.flags);
        for flag in cli.flags.iter().chain(&cmd.flags).chain(below) {
            if !all_flags.contains(&flag) {
                all_flags.push(flag);
            }
        }
        for flag in all_flags {
            if !mentions(flag) {
                errors.push(format!(
                    "{at}: the flag `{flag}` of {shown} is in no inline code span"
                ));
            }
        }
        let sections: Vec<String> = headings(text)
            .into_iter()
            .flat_map(|h| named(h, &[&cmd.name]))
            .collect();
        for sub in &cmd.subcommands {
            if !sections.contains(&sub.name) {
                errors.push(format!(
                    "{at}: `agl {} {}` has no section: add a heading that names it in backticks",
                    cmd.name, sub.name
                ));
            }
        }
        for section in &sections {
            if !cmd.subcommands.iter().any(|s| s.name == *section) {
                errors.push(format!(
                    "{at}: a heading names `agl {} {section}`, which `agl` does not have",
                    cmd.name
                ));
            }
        }
    }

    for path in group {
        let file = path.strip_prefix("toolchain/").unwrap_or(path);
        let Some(names) = titled.get(file) else {
            errors.push(format!(
                "mkdocs.yml: `{path}` in the `{GROUP}` group is not a page of {DIR}/"
            ));
            continue;
        };
        if names.is_empty() {
            errors.push(format!(
                "{DIR}/{file}: a page of the `{GROUP}` group, and its first heading names no command in backticks"
            ));
        }
        for name in names {
            if !cli.subcommands.iter().any(|c| c.name == *name) {
                errors.push(format!(
                    "{DIR}/{file}: documents `agl {name}`, which `agl` does not have"
                ));
            }
        }
    }
    errors
}

#[test]
fn every_command_has_a_page() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cli = command(&[]);
    let mut pages = BTreeMap::new();
    for entry in std::fs::read_dir(root.join(DIR)).expect("read docs/toolchain") {
        let path = entry.expect("directory entry").path();
        if path.extension().is_some_and(|e| e == "md") {
            let name = path
                .file_name()
                .expect("a file name")
                .to_string_lossy()
                .into_owned();
            pages.insert(name, std::fs::read_to_string(&path).expect("read a page"));
        }
    }
    let mkdocs = std::fs::read_to_string(root.join("mkdocs.yml")).expect("read mkdocs.yml");
    let errors = check(&cli, &pages, &nav_group(&mkdocs, GROUP));
    assert!(
        errors.is_empty(),
        "{DIR}: {} findings\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn the_command_list_is_the_binarys() {
    let cli = command(&[]);
    assert_eq!(cli.flags, ["--json"]);
    let find = |name: &str| cli.subcommands.iter().find(|c| c.name == name);
    for name in ["check", "fix", "test", "run", "query", "lex", "parse"] {
        assert!(find(name).is_some(), "{name}");
    }
    assert!(find("help").is_none());
    let test = find("test").expect("agl test");
    assert!(test.flags.iter().any(|f| f == "--seed"), "{:?}", test.flags);
    assert!(!test.flags.iter().any(|f| f == "--help"));
    let query = find("query").expect("agl query");
    let asked = query.subcommands.iter().find(|s| s.name == "find");
    assert!(asked.is_some_and(|f| f.flags.iter().any(|f| f == "--in")));
}

const HELP: &str = "\
The tool

Usage: agl [OPTIONS] <COMMAND>

Commands:
  check  Parse and check
  query  Answer a question, with a description long enough that clap
             wraps it onto a second line
  help   Print this message or the help of the given subcommand(s)

Options:
      --json         Print JSON
      --seed <N>     Seed with N; see --explore
  -h, --help         Print help
  -V, --version      Print version
";

#[test]
fn help_gives_commands_and_long_flags() {
    let (commands, flags) = parse_help(HELP);
    assert_eq!(commands, ["check", "query"]);
    assert_eq!(flags, ["--json", "--seed"]);
    assert_eq!(parse_help("Usage: agl guide\n"), (vec![], vec![]));
}

fn cmd(name: &str, flags: &[&str], subcommands: Vec<Cmd>) -> Cmd {
    Cmd {
        name: name.to_string(),
        flags: flags.iter().map(|f| f.to_string()).collect(),
        subcommands,
    }
}

/// A binary with `check`, and `query` with the subcommands `def` and
/// `find --in`.
fn cli() -> Cmd {
    let query = vec![
        cmd("def", &["--json"], vec![]),
        cmd("find", &["--json", "--in"], vec![]),
    ];
    cmd(
        "agl",
        &["--json"],
        vec![
            cmd("check", &["--json"], vec![]),
            cmd("query", &["--json"], query),
        ],
    )
}

const CHECK: &str = "# `agl check`\n\nWith `--json` it prints objects.\n";
const QUERY: &str = "\
# `agl query`

`agl --json query` prints objects.

## `agl query def`

Where a name is declared.

## `agl query find`

`--in <MODULE>` narrows it.
";

fn site(pages: &[(&str, &str)]) -> BTreeMap<String, String> {
    pages
        .iter()
        .map(|(f, t)| (f.to_string(), t.to_string()))
        .collect()
}

fn group(files: &[&str]) -> Vec<String> {
    files.iter().map(|f| format!("toolchain/{f}")).collect()
}

#[test]
fn a_described_cli_passes() {
    let pages = site(&[
        ("check.md", CHECK),
        ("query.md", QUERY),
        ("index.md", "# Toolchain\n\n`agl check` and `agl bogus`.\n"),
    ]);
    let errors = check(&cli(), &pages, &group(&["check.md", "query.md"]));
    assert_eq!(errors, Vec::<String>::new());
}

/// The findings for `pages` and the nav `files`, which must be one, holding
/// `part`.
#[track_caller]
fn one_finding(pages: &[(&str, &str)], files: &[&str], part: &str) {
    let errors = check(&cli(), &site(pages), &group(files));
    assert!(
        errors.len() == 1 && errors.iter().all(|e| e.contains(part)),
        "wanted one finding with `{part}`, got {errors:#?}"
    );
}

#[test]
fn a_command_needs_one_page() {
    let both = ["check.md", "query.md"];
    one_finding(
        &[("query.md", QUERY)],
        &["query.md"],
        "`agl check` has no page",
    );
    // A page that only mentions the command below its first heading.
    let aside = "# Checking\n\n`agl check` and `--json`.\n";
    one_finding(
        &[("check.md", aside), ("query.md", QUERY)],
        &["query.md"],
        "`agl check` has no page",
    );
    one_finding(
        &[
            ("check.md", CHECK),
            ("again.md", CHECK),
            ("query.md", QUERY),
        ],
        &both,
        "`agl check` has 2 pages",
    );
}

#[test]
fn a_flag_needs_a_code_span() {
    let both = ["check.md", "query.md"];
    let plain = "# `agl check`\n\nWith --json it prints objects.\n";
    one_finding(
        &[("check.md", plain), ("query.md", QUERY)],
        &both,
        "`--json` of `agl check`",
    );
    let fenced = "# `agl check`\n\n```text\nagl `--json` check\n```\n";
    one_finding(
        &[("check.md", fenced), ("query.md", QUERY)],
        &both,
        "`--json` of `agl check`",
    );
    // `--in` is not `--integration`, and a subcommand's flag counts.
    let other = QUERY.replace("`--in <MODULE>`", "`--integration`");
    one_finding(
        &[("check.md", CHECK), ("query.md", &other)],
        &both,
        "`--in` of `agl query`",
    );
}

#[test]
fn a_subcommand_needs_a_section() {
    let both = ["check.md", "query.md"];
    let prose = QUERY.replace("## `agl query def`", "`agl query def`");
    one_finding(
        &[("check.md", CHECK), ("query.md", &prose)],
        &both,
        "`agl query def` has no section",
    );
    let stray = format!("{QUERY}\n## `agl query wildcards`\n\nNot built yet.\n");
    one_finding(
        &[("check.md", CHECK), ("query.md", &stray)],
        &both,
        "`agl query wildcards`, which `agl` does not have",
    );
}

#[test]
fn the_nav_group_and_the_pages_agree() {
    let pages = [("check.md", CHECK), ("query.md", QUERY)];
    one_finding(
        &pages,
        &["query.md"],
        "check.md: the page of `agl check` is not in",
    );
    let lock = ("lock.md", "# `agl lock`\n");
    one_finding(
        &[pages[0], pages[1], lock],
        &["check.md", "query.md", "lock.md"],
        "lock.md: documents `agl lock`",
    );
    let json = ("json.md", "# JSON output\n\n`agl check`.\n");
    one_finding(
        &[pages[0], pages[1], json],
        &["check.md", "query.md", "json.md"],
        "json.md: a page of the `Commands` group",
    );
    one_finding(
        &pages,
        &["check.md", "query.md", "gone.md"],
        "`toolchain/gone.md` in the `Commands` group is not a page",
    );
}

#[test]
fn the_nav_group_is_read_by_indent() {
    let mkdocs = "\
nav:
  - Language:
      - Commands:
          - language/not-this.md
  - Toolchain:
      - toolchain/index.md
      - Commands:
          - \"agl check\": toolchain/check.md
          - toolchain/query.md
      - JSON output: toolchain/json.md
      - Diagnostics:
          - toolchain/diagnostics.md
  - Status: status.md
";
    assert_eq!(
        nav_group(mkdocs, "Commands"),
        ["toolchain/check.md", "toolchain/query.md"]
    );
    assert_eq!(nav_group(mkdocs, "Missing"), Vec::<String>::new());
}
