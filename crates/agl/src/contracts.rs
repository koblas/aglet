//! `agl query contracts [fn]` (DOC-SPEC 12, "How a contract is backed", and
//! 14; design 1092): each contract clause of the package's shipped files,
//! with what backs it. [`settle`] is also what `agl oracle-diff` compares
//! the statuses of two revisions by.

use crate::{OK, REPORTED, USAGE, print_report};
use agl_check::build::Build;
use agl_check::oracle::{Clause, ClauseKind, Func, Status, Summary, summarise};
use agl_interp::{Unordered, few_sets};
use agl_ir::{ContractTest, FuncId, Program};
use serde_json::json;
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap};
use std::io::Write as _;
use std::path::Path;

/// The summary of `build` with the status of every `ensures` clause of a
/// function, or the report of why there is none.
pub(crate) fn summary(build: Build) -> Result<Summary, Box<agl_check::Report>> {
    let (report, found) = summarise(build);
    let Some((mut summary, program)) = found else {
        return Err(Box::new(report));
    };
    settle(&mut summary, &program);
    Ok(summary)
}

/// Gives each `ensures` clause of a function that is not proved the status
/// its contract test earns it. Every argument set is no proof of a clause
/// when a run may walk a `Map` or a `Set`, whose order can change what it
/// says; few sets hold neither, so one walked was built.
fn settle(summary: &mut Summary, prog: &Program) {
    let tests: HashMap<(&str, u32, u32), &ContractTest> = (prog.contract_tests.iter())
        .filter_map(|t| {
            let path = prog.files.get(t.loc.file as usize)?;
            Some(((path.as_str(), t.loc.line, t.loc.col), t))
        })
        .collect();
    let unordered = OnceCell::new();
    let reaches = |func: FuncId, clause: usize| {
        let found: &Unordered<'_> = unordered.get_or_init(|| Unordered::new(prog));
        found.reaches(func, clause)
    };
    for f in &mut summary.funcs {
        let open = |c: &&mut Clause| c.kind == ClauseKind::Ensures && c.status.is_none();
        let mut open = f.clauses.iter_mut().filter(open).peekable();
        if open.peek().is_none() {
            continue;
        }
        let test = tests.get(&(f.at.path.as_str(), f.at.line, f.at.col));
        let few = test.and_then(|t| Some((few_sets(prog, t)?, t.func)));
        // Lowering keeps the clauses left open, in their order.
        for (i, c) in open.enumerate() {
            c.status = Some(match few {
                // A parameter that no generator reaches.
                None => Status::Unchecked,
                Some((true, func)) if !reaches(func, i) => Status::EveryInput,
                Some(_) => Status::Sampled,
            });
        }
    }
}

/// Lists each clause, one a line in file order (with `json`, one object a
/// line), of every function or of the one `func` names. A package that does
/// not check prints its diagnostics; a name that matches no function, or
/// more than one, is a usage error.
pub(crate) fn run(root: &Path, func: Option<&str>, json: bool) -> u8 {
    let build = match crate::query::load(root) {
        Ok(b) => b,
        Err(status) => return status,
    };
    let summary = match summary(build) {
        Ok(s) => s,
        Err(report) => {
            let status = print_report(&report, json);
            return if status == OK { REPORTED } else { status };
        }
    };
    let funcs: Vec<&Func> = match func {
        None => summary.funcs.iter().collect(),
        Some(name) => match find(&summary, name) {
            Ok(f) => vec![f],
            Err(m) => {
                errln!("agl: {m}");
                return USAGE;
            }
        },
    };
    for f in funcs {
        for c in &f.clauses {
            line(f, c, json);
        }
    }
    OK
}

/// The one function `name` names: its qualified name, or the end of one
/// after a `.` (QY-2).
fn find<'s>(summary: &'s Summary, name: &str) -> Result<&'s Func, String> {
    let is = |f: &&Func| {
        (f.key.strip_suffix(name)).is_some_and(|head| head.is_empty() || head.ends_with('.'))
    };
    let all: Vec<&Func> = summary.funcs.iter().filter(is).collect();
    match all.as_slice() {
        [] => Err(format!("no function `{name}`")),
        [one] => Ok(one),
        many => {
            let names: BTreeSet<&str> = many.iter().map(|f| f.key.as_str()).collect();
            let names: Vec<&str> = names.into_iter().collect();
            Err(format!("`{name}` is ambiguous: {}", names.join(", ")))
        }
    }
}

fn line(f: &Func, c: &Clause, json: bool) {
    let status = c.status.map_or("", Status::as_str);
    let calls = c.calls;
    if !json {
        let backed = match c.kind {
            ClauseKind::Ensures => status.to_string(),
            ClauseKind::Requires => {
                let noun = if calls.proved == 1 { "call" } else { "calls" };
                format!("{} {noun} proved, {} checked", calls.proved, calls.checked)
            }
        };
        let (at, key, text) = (&c.at, &f.key, &c.said.text);
        outln!("{}:{}:{} {key}: {text}: {backed}", at.path, at.line, at.col);
        return;
    }
    let mut o = serde_json::Map::from_iter([
        ("path".to_string(), json!(c.at.path)),
        ("line".to_string(), json!(c.at.line)),
        ("col".to_string(), json!(c.at.col)),
        ("function".to_string(), json!(f.key)),
        ("clause".to_string(), json!(c.said.text)),
    ]);
    match c.kind {
        ClauseKind::Ensures => {
            o.insert("kind".to_string(), json!("ensures"));
            o.insert("status".to_string(), json!(status));
        }
        ClauseKind::Requires => {
            o.insert("kind".to_string(), json!("requires"));
            o.insert("proved".to_string(), json!(calls.proved));
            o.insert("checked".to_string(), json!(calls.checked));
        }
    }
    outln!("{}", serde_json::Value::Object(o));
}
