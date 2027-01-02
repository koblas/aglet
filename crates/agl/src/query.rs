//! `agl query members`, `def`, `refs`, `callers` and `impls` (DOC-SPEC 14,
//! design 632): finds the named item in the checker's index and prints
//! the answer, one result a line (with `--json`, one object a line, QY-6).

use agl_check::build::Build;
use agl_check::query::{Entry, EntryId, Index, Kind, Loc};
use agl_check::query::{query_copies, query_find, query_index};
use serde_json::{Value, json};
use std::io::Write as _;
use std::path::Path;

use crate::{OK, REPORTED, USAGE, load_with_dependencies, print_report, read_package};

/// The question asked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    Members,
    Def,
    Refs,
    Callers,
    Impls,
}

impl Ask {
    /// Whether an entry of `kind` can be asked about.
    fn takes(self, kind: Kind) -> bool {
        match self {
            Ask::Members | Ask::Impls => matches!(kind, Kind::Type | Kind::Interface),
            Ask::Def => true,
            Ask::Refs => matches!(kind, Kind::Fn | Kind::Method | Kind::AssocFn | Kind::Const),
            Ask::Callers => matches!(kind, Kind::Fn | Kind::Method | Kind::AssocFn),
        }
    }

    /// What it takes, for a message.
    fn wants(self) -> &'static str {
        match self {
            Ask::Members => "a type",
            Ask::Impls => "a type or an interface",
            Ask::Def => "a name",
            Ask::Refs => "a function, method or constant",
            Ask::Callers => "a function or method",
        }
    }
}

/// Answers `ask` about `name` for the package at `root`. A package whose
/// manifest does not load prints its report; a name that matches nothing,
/// something of the wrong kind, or more than one item is a usage error.
pub(crate) fn run(root: &Path, ask: Ask, name: &str, json: bool) -> u8 {
    let build = match load(root) {
        Ok(b) => b,
        Err(status) => return status,
    };
    let (report, index) = query_index(build);
    let Some(index) = index else {
        let status = print_report(&report, json);
        return if status == OK { REPORTED } else { status };
    };
    let id = match find(&index, ask, name) {
        Ok(id) => id,
        Err(m) => {
            errln!("agl: {m}");
            return USAGE;
        }
    };
    let lines = match ask {
        Ask::Members => members(&index, id, json),
        Ask::Def => def(&index, id, json),
        Ask::Refs | Ask::Callers => uses(&index, id, ask == Ask::Callers, json),
        Ask::Impls => impls(&index, id, json),
    };
    for l in lines {
        outln!("{l}");
    }
    OK
}

/// `agl query copies` (DOC-SPEC 10, "Copies in loops", and 14; design
/// 1000): each write of the package found to copy a whole collection when
/// a loop reaches it, with the other owners (with `json`, one object a
/// line). A package that does not check prints its diagnostics. With
/// `func`, a usage error: the list for one function is not built.
pub(crate) fn run_copies(root: &Path, func: Option<&str>, json: bool) -> u8 {
    if let Some(f) = func {
        errln!(
            "agl: `agl query copies {f}` is not supported yet (#669); `agl query copies` lists \
             the copies made in a loop"
        );
        return USAGE;
    }
    let build = match load(root) {
        Ok(b) => b,
        Err(status) => return status,
    };
    let (report, found) = query_copies(build);
    let Some(found) = found else {
        let status = print_report(&report, json);
        return if status == OK { REPORTED } else { status };
    };
    for c in found {
        if json {
            let held: Vec<Value> = (c.held_by.iter())
                .map(|h| {
                    json!({
                        "name": h.name,
                        "line": h.line,
                        "col": h.col,
                        "param": h.param,
                        "when": h.when,
                    })
                })
                .collect();
            outln!(
                "{}",
                json!({
                    "path": c.path,
                    "line": c.line,
                    "col": c.col,
                    "op": c.op,
                    "place": c.place,
                    "loop": { "line": c.loop_line, "col": c.loop_col },
                    "held_by": held,
                })
            );
        } else {
            outln!("{c}");
        }
    }
    OK
}

/// The package at `root` with its dependencies, or the exit status of
/// why it does not load.
pub(crate) fn load(root: &Path) -> Result<Build, u8> {
    let manifest = root.join("agl.toml");
    if !manifest.is_file() {
        errln!("agl: {}: not a package (no agl.toml)", root.display());
        return Err(USAGE);
    }
    let src = read_package(root, &manifest)?;
    load_with_dependencies(root, src)
}

/// `agl query find <shape> [--in <module>]`: the items whose signature
/// fits `shape` (rules 1 to 4), or failing those the closest (rule 5).
/// Exit 0 with any answer, 1 with none (`No match.`), 2 for a shape or
/// module that is not one (QY-10, QY-13).
pub(crate) fn run_find(root: &Path, shape: &str, within: Option<&str>, json: bool) -> u8 {
    let build = match load(root) {
        Ok(b) => b,
        Err(status) => return status,
    };
    let (report, index) = match query_find(build, shape) {
        Ok(r) => r,
        Err(m) => {
            errln!("agl: {m}");
            return USAGE;
        }
    };
    let Some(index) = index else {
        let status = print_report(&report, json);
        return if status == OK { REPORTED } else { status };
    };
    let answer = match index.find_answer(within) {
        Ok(a) => a,
        Err(m) => {
            errln!("agl: {m}");
            return USAGE;
        }
    };
    if answer.hits.is_empty() {
        if !json {
            outln!("No match.");
        }
        return REPORTED;
    }
    let indent = if answer.exact {
        ""
    } else {
        if !json {
            outln!("No exact match. Closest:");
        }
        "  "
    };
    let mut last: Option<String> = None;
    for (id, note) in &answer.hits {
        let Some(e) = index.items.get(*id) else {
            continue;
        };
        let head = index.owner_head(*id);
        if json {
            let mut o = entry_json(&index, e);
            if let Some(n) = note {
                o.insert("note".into(), json!(n));
            }
            outln!("{}", Value::Object(o));
            continue;
        }
        if last.as_deref() != Some(head.as_str()) {
            outln!("{indent}{head}");
        }
        match note {
            Some(n) => outln!("{indent}  {} // {n}", e.text),
            None => outln!("{indent}  {}", e.text),
        }
        last = Some(head);
    }
    OK
}

/// The one entry `name` names that `ask` takes (QY-2), or why there is
/// none.
fn find(index: &Index, ask: Ask, name: &str) -> Result<EntryId, String> {
    let all = index.lookup(name);
    let Some(&first) = all.first() else {
        if index.skipped.is_empty() {
            return Err(format!("no item `{name}`"));
        }
        return Err(format!(
            "no item `{name}` (not searched: {})",
            index.skipped.join(", ")
        ));
    };
    let fit: Vec<EntryId> = all
        .iter()
        .copied()
        .filter(|&i| index.items.get(i).is_some_and(|e| ask.takes(e.kind)))
        .collect();
    match fit.as_slice() {
        [] => {
            let kind = index.items.get(first).map_or(Kind::Type, |e| e.kind);
            // Types, interfaces and fields are deferred together (#640).
            if ask == Ask::Refs {
                return Err("refs of a type is not supported yet (#640)".to_string());
            }
            Err(format!(
                "`{name}` is a {}; `{}` takes {}",
                kind.noun(),
                ask_name(ask),
                ask.wants()
            ))
        }
        [one] => Ok(*one),
        many => {
            let names: Vec<String> = many
                .iter()
                .filter_map(|&i| index.items.get(i))
                .map(|e| e.qualified.clone())
                .collect();
            Err(format!("`{name}` is ambiguous: {}", names.join(", ")))
        }
    }
}

fn ask_name(ask: Ask) -> &'static str {
    match ask {
        Ask::Members => "members",
        Ask::Def => "def",
        Ask::Refs => "refs",
        Ask::Callers => "callers",
        Ask::Impls => "impls",
    }
}

/// QY-6's flat location: `path`, `line`, `col`, all `null` for std.
fn place(obj: &mut serde_json::Map<String, Value>, loc: Option<&Loc>) {
    obj.insert("path".into(), json!(loc.map(|l| l.path.clone())));
    obj.insert("line".into(), json!(loc.map(|l| l.line)));
    obj.insert("col".into(), json!(loc.map(|l| l.col)));
}

/// An entry as a JSON object.
fn entry_json(index: &Index, e: &Entry) -> serde_json::Map<String, Value> {
    let mut o = serde_json::Map::new();
    o.insert("kind".into(), json!(e.kind.as_str()));
    o.insert("name".into(), json!(e.name));
    let owner = e
        .owner
        .and_then(|o| index.items.get(o))
        .map(|o| o.head.clone());
    o.insert("owner".into(), json!(owner));
    o.insert("module".into(), json!(e.module));
    o.insert("signature".into(), json!(e.text));
    place(&mut o, e.loc.as_ref());
    o
}

/// `members`: the type's header and members, its `impl` lines, then
/// each level of its refinement chain with its own members.
fn members(index: &Index, id: EntryId, json: bool) -> Vec<String> {
    let mut out = Vec::new();
    for (level, ty) in index.levels(id).into_iter().enumerate() {
        let Some(te) = index.items.get(ty) else {
            continue;
        };
        if !json {
            out.push(te.head.clone());
        }
        for m in index.members_of(ty) {
            let Some(e) = index.items.get(m) else {
                continue;
            };
            if json {
                out.push(Value::Object(entry_json(index, e)).to_string());
            } else {
                out.push(format!("  {}", e.text));
            }
        }
        if level > 0 {
            continue;
        }
        for row in index.impls.iter().filter(|r| r.ty == ty) {
            let Some(ie) = index.items.get(row.iface) else {
                continue;
            };
            if json {
                let mut o = serde_json::Map::new();
                o.insert("kind".into(), json!("impl"));
                o.insert("name".into(), json!(ie.name));
                o.insert("owner".into(), json!(te.head));
                o.insert("module".into(), json!(te.module));
                o.insert("signature".into(), json!(format!("impl {}", ie.name)));
                place(&mut o, row.loc.as_ref());
                out.push(Value::Object(o).to_string());
            } else {
                out.push(format!("  impl {}", ie.name));
            }
        }
    }
    out
}

/// `def`: where the item is declared, its signature, its doc lines.
fn def(index: &Index, id: EntryId, json: bool) -> Vec<String> {
    let Some(e) = index.items.get(id) else {
        return Vec::new();
    };
    if json {
        let mut o = entry_json(index, e);
        o.insert("doc".into(), json!(e.doc));
        return vec![Value::Object(o).to_string()];
    }
    let mut out = vec![index.place(id), e.text.clone()];
    out.extend(e.doc.iter().cloned());
    out
}

/// `refs` and `callers`: each use (each call) by place; a call says
/// which function holds it.
fn uses(index: &Index, id: EntryId, calls: bool, json: bool) -> Vec<String> {
    let mut found: Vec<_> = index
        .uses
        .iter()
        .filter(|u| u.target == id && (u.call || !calls))
        .collect();
    found.sort_by(|a, b| a.loc.cmp(&b.loc));
    found.dedup_by(|a, b| a.loc == b.loc);
    found
        .into_iter()
        .map(|u| match (json, calls) {
            (true, _) => {
                let mut o = serde_json::Map::new();
                place(&mut o, Some(&u.loc));
                if calls {
                    o.insert("from".into(), json!(u.from));
                }
                Value::Object(o).to_string()
            }
            (false, true) => match &u.from {
                Some(f) => format!("{} in {f}", u.loc),
                None => format!("{} at top level", u.loc),
            },
            (false, false) => u.loc.to_string(),
        })
        .collect()
}

/// `impls`: for an interface, the types that implement it; for a type,
/// the interfaces it implements; each with the `impl`'s place.
fn impls(index: &Index, id: EntryId, json: bool) -> Vec<String> {
    let iface = index
        .items
        .get(id)
        .is_some_and(|e| e.kind == Kind::Interface);
    let mut out = Vec::new();
    for row in &index.impls {
        let (hit, other) = if iface {
            (row.iface == id, row.ty)
        } else {
            (row.ty == id, row.iface)
        };
        let Some(e) = index.items.get(other).filter(|_| hit) else {
            continue;
        };
        let at = match &row.loc {
            Some(l) => l.to_string(),
            None => index
                .items
                .get(row.of)
                .map_or(String::new(), |t| t.module.clone()),
        };
        if json {
            let mut o = serde_json::Map::new();
            o.insert("kind".into(), json!(e.kind.as_str()));
            o.insert("name".into(), json!(e.name));
            o.insert("module".into(), json!(e.module));
            place(&mut o, row.loc.as_ref());
            out.push(Value::Object(o).to_string());
        } else {
            out.push(format!("{}  {at}", e.name));
        }
    }
    out
}
