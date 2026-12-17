//! `Fs` on the world's in-memory file system (DOC-SPEC 13 "Files and
//! network", 8 "Narrowing"; design note 037, decisions SM-9 and SM-10).
//! Every error names the path as the caller wrote it. `open` and `create`
//! give stream readers and writers (design 044): a reader reads the file
//! as it was at `open`, and a writer publishes it only at `finish`
//! (decision ST-2).

use super::{Entry, bytes, cap, text};
use crate::eval::{Eval, Flow, Interp};
use crate::value::{Cap, Text, Value};
use crate::world::{self, Node};
use std::sync::Arc;

/// What a file operation failed with: an `fs.Error` variant and its
/// field, or a stop of the interpreter itself.
enum Fault {
    Fs(&'static str, String),
    Stop(Flow),
}

impl From<Flow> for Fault {
    fn from(f: Flow) -> Self {
        Fault::Stop(f)
    }
}

type Done = Result<Value, Fault>;

fn not_found(p: &str) -> Fault {
    Fault::Fs("NotFound", p.to_string())
}

fn denied(p: &str) -> Fault {
    Fault::Fs("Denied", p.to_string())
}

fn failed(why: &str) -> Fault {
    Fault::Fs("Failed", why.to_string())
}

/// Runs `op` as one blocking `Fs` operation through the capability in
/// `args[at]`: `Err(Cancelled)` in a cancelled scope, else its result.
fn run(
    i: &mut Interp<'_>,
    args: &[Value],
    at: usize,
    op: impl FnOnce(&mut Interp<'_>, &Cap) -> Done,
) -> Eval<Value> {
    let c = cap(args, at)?.clone();
    let here = i.here;
    if i.io_point(c.scope, here)? {
        return Ok(i.cancelled());
    }
    match op(i, &c) {
        Ok(v) => Ok(i.result(Ok(v))),
        Err(Fault::Fs(variant, field)) => {
            let e = i.std_value("fs.Error", variant, vec![Value::string(&field)])?;
            Ok(i.result(Err(e)))
        }
        Err(Fault::Stop(f)) => Err(f),
    }
}

/// The canonical path `p` names under view `c`: `Denied` above its root.
fn path(c: &Cap, p: &str) -> Result<String, Fault> {
    c.root
        .as_deref()
        .and_then(|r| world::resolve(r, p))
        .ok_or_else(|| denied(p))
}

fn writable(c: &Cap, p: &str) -> Result<String, Fault> {
    if c.read_only {
        return Err(denied(p));
    }
    path(c, p)
}

/// Whether canonical path `at` is view `c`'s root, which is a directory
/// whatever node is there (design 812).
fn is_root(c: &Cap, at: &str) -> bool {
    c.root.as_deref() == Some(at)
}

/// As [`writable`], `Failed("is a directory")` at the view's root.
fn writable_file_path(c: &Cap, p: &str) -> Result<String, Fault> {
    let at = writable(c, p)?;
    if is_root(c, &at) {
        return Err(failed("is a directory"));
    }
    Ok(at)
}

fn read(i: &Interp<'_>, c: &Cap, p: &str) -> Result<Arc<[u8]>, Fault> {
    match i.world.files.get(&path(c, p)?) {
        Some(Node::File { data, .. }) => Ok(Arc::clone(data)),
        Some(Node::Dir { .. }) => Err(failed("is a directory")),
        None => Err(not_found(p)),
    }
}

/// Writes `data` to the file at `p`, whose parent must be a directory.
fn write(i: &mut Interp<'_>, c: &Cap, p: &str, data: Arc<[u8]>) -> Result<(), Fault> {
    let at = writable_file_path(c, p)?;
    publish(i, at, p, data)
}

/// Publishes a writer's bytes at `finish`: `Err` holds the `fs.Error`.
pub(super) fn publish_bytes(
    i: &mut Interp<'_>,
    at: String,
    shown: &str,
    data: Arc<[u8]>,
) -> Eval<Result<(), Value>> {
    match publish(i, at, shown, data) {
        Ok(()) => Ok(Ok(())),
        Err(Fault::Fs(variant, field)) => Ok(Err(i.std_value(
            "fs.Error",
            variant,
            vec![Value::string(&field)],
        )?)),
        Err(Fault::Stop(f)) => Err(f),
    }
}

/// The canonical path a writer for `p` would publish to: what
/// `write_bytes` checks, done at `create` (decision ST-2).
fn creatable(i: &Interp<'_>, c: &Cap, p: &str) -> Result<String, Fault> {
    let at = writable_file_path(c, p)?;
    writable_file(i, &at, p)?;
    Ok(at)
}

/// Puts `data` at canonical path `at`, which the caller wrote as `shown`:
/// its parent must be a directory, and `at` must not be one.
fn publish(i: &mut Interp<'_>, at: String, shown: &str, data: Arc<[u8]>) -> Result<(), Fault> {
    writable_file(i, &at, shown)?;
    let modified = i.world.now;
    i.world.files.insert(at, Node::File { data, modified });
    Ok(())
}

/// Whether a file may be written at canonical path `at`, written as
/// `shown`: not over a directory, and under one.
fn writable_file(i: &Interp<'_>, at: &str, shown: &str) -> Result<(), Fault> {
    if matches!(i.world.files.get(at), Some(Node::Dir { .. })) {
        return Err(failed("is a directory"));
    }
    match i.world.files.get(world::parent(at)) {
        Some(Node::Dir { .. }) => Ok(()),
        _ => Err(not_found(shown)),
    }
}

fn entry(i: &mut Interp<'_>, at: &str, node: &Node) -> Eval<Value> {
    let (size, is_dir, modified) = match node {
        Node::File { data, modified } => (data.len(), false, *modified),
        Node::Dir { modified } => (0, true, *modified),
    };
    let fields = vec![
        Value::string(world::base_name(at)),
        Value::int(size),
        Value::Bool(is_dir),
        Value::Instant(modified),
    ];
    i.std_value("fs.Entry", "", fields)
}

fn text_of(data: &[u8]) -> Result<Value, Fault> {
    match std::str::from_utf8(data) {
        Ok(s) => Ok(Value::string(s)),
        Err(_) => Err(failed("not UTF-8 text")),
    }
}

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Fs"], "read_string", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| text_of(&read(i, c, &p)?))
    }),
    Entry(&["Fs"], "read_bytes", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| Ok(Value::Bytes(Text::of(read(i, c, &p)?))))
    }),
    Entry(&["Fs"], "write_string", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        let data = text(a, 2)?.to_shared();
        run(i, a, 0, |i, c| write(i, c, &p, data).map(|()| Value::Unit))
    }),
    Entry(&["Fs"], "write_bytes", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        let data = bytes(a, 2)?.to_shared();
        run(i, a, 0, |i, c| write(i, c, &p, data).map(|()| Value::Unit))
    }),
    Entry(&["Fs"], "list", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        let found = run(i, a, 0, |i, c| {
            let at = path(c, &p)?;
            match i.world.files.get(&at) {
                Some(Node::Dir { .. }) => {}
                Some(Node::File { .. }) => return Err(failed("not a directory")),
                None => return Err(not_found(&p)),
            }
            let kids = children(&i.world.files, &at);
            let mut out = Vec::with_capacity(kids.len());
            for (k, n) in &kids {
                out.push(entry(i, k, n)?);
            }
            Ok(Value::list(out))
        })?;
        Ok(found)
    }),
    Entry(&["Fs"], "stat", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| {
            let at = path(c, &p)?;
            let Some(n) = i.world.files.get(&at).cloned() else {
                return Err(not_found(&p));
            };
            Ok(entry(i, &at, &n)?)
        })
    }),
    Entry(&["Fs"], "remove", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| {
            let at = writable(c, &p)?;
            // A view's root, the world's included, is not the view's to
            // remove (decision SM-9).
            if is_root(c, &at) {
                return Err(denied(&p));
            }
            match i.world.files.get(&at) {
                None => return Err(not_found(&p)),
                Some(Node::Dir { .. }) if has_children(i, &at) => {
                    return Err(failed("directory not empty"));
                }
                Some(_) => {}
            }
            i.world.files.remove(&at);
            Ok(Value::Unit)
        })
    }),
    Entry(&["Fs"], "make_dir", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| {
            let at = writable(c, &p)?;
            if is_root(c, &at) || i.world.files.contains_key(&at) {
                return Err(Fault::Fs("Exists", p.clone()));
            }
            if !matches!(
                i.world.files.get(world::parent(&at)),
                Some(Node::Dir { .. })
            ) {
                return Err(not_found(&p));
            }
            let modified = i.world.now;
            i.world.files.insert(at, Node::Dir { modified });
            Ok(Value::Unit)
        })
    }),
    Entry(&["Fs"], "rename", |i, _, a, _| {
        let from = text(a, 1)?.str().to_string();
        let to = text(a, 2)?.str().to_string();
        run(i, a, 0, |i, c| {
            let src = writable(c, &from)?;
            let dst = writable(c, &to)?;
            // Every path in the view is at or under its root, a directory.
            if is_root(c, &src) || is_root(c, &dst) || dst.starts_with(&format!("{src}/")) {
                return Err(denied(&to));
            }
            let Some(node) = i.world.files.get(&src).cloned() else {
                return Err(not_found(&from));
            };
            match i.world.files.get(&dst) {
                Some(Node::Dir { .. }) => return Err(Fault::Fs("Exists", to.clone())),
                Some(Node::File { .. }) if matches!(node, Node::Dir { .. }) => {
                    return Err(Fault::Fs("Exists", to.clone()));
                }
                _ => {}
            }
            if !matches!(
                i.world.files.get(world::parent(&dst)),
                Some(Node::Dir { .. })
            ) {
                return Err(not_found(&to));
            }
            let prefix = format!("{src}/");
            let moved: Vec<String> = i
                .world
                .files
                .range(prefix.clone()..)
                .map(|(k, _)| k)
                .take_while(|k| k.starts_with(&prefix))
                .cloned()
                .collect();
            for k in moved {
                if let Some(n) = i.world.files.remove(&k) {
                    let rest = k.get(prefix.len()..).unwrap_or_default();
                    i.world.files.insert(format!("{dst}/{rest}"), n);
                }
            }
            i.world.files.remove(&src);
            i.world.files.insert(dst, node);
            Ok(Value::Unit)
        })
    }),
    Entry(&["Fs"], "open", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| {
            let data = read(i, c, &p)?;
            Ok(super::stream::file_reader(i, data))
        })
    }),
    Entry(&["Fs"], "create", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| {
            let at = creatable(i, c, &p)?;
            Ok(super::stream::file_writer(i, at, p.clone()))
        })
    }),
    Entry(&["Fs"], "dir", |_, _, a, _| {
        let c = cap(a, 0)?;
        let p = text(a, 1)?.str();
        // A view of a path above the root sees nothing: each use of it is
        // `Denied`.
        let root = c.root.as_deref().and_then(|r| world::resolve(r, p));
        Ok(Value::Cap(Arc::new(Cap { root, ..c.clone() })))
    }),
    Entry(&["Fs"], "read_only", |_, _, a, _| {
        let c = cap(a, 0)?;
        Ok(Value::Cap(Arc::new(Cap {
            read_only: true,
            ..c.clone()
        })))
    }),
];

/// The children of directory `at`, in name order, without visiting their
/// subtrees: after each child the walk jumps to `prefix + child + "0"`,
/// `0` being the byte after `/`, so a child's descendants (`child/…`) are
/// skipped while a sibling such as `child-1` is not. It costs O(k log N)
/// for k children.
fn children(files: &std::collections::BTreeMap<String, Node>, at: &str) -> Vec<(String, Node)> {
    use std::ops::Bound::{Excluded, Included};
    let prefix = if at.is_empty() {
        String::new()
    } else {
        format!("{at}/")
    };
    let mut out = Vec::new();
    let mut from = Included(prefix.clone());
    while let Some((k, n)) = files.range((from, std::ops::Bound::Unbounded)).next() {
        let Some(rest) = k.strip_prefix(&prefix) else {
            break;
        };
        if rest.is_empty() {
            // The directory itself: only the root's prefix is empty.
            from = Excluded(k.clone());
            continue;
        }
        match rest.find('/') {
            Some(cut) => {
                let child = rest.get(..cut).unwrap_or_default();
                from = Included(format!("{prefix}{child}0"));
            }
            None => {
                out.push((k.clone(), n.clone()));
                from = Excluded(k.clone());
            }
        }
    }
    out
}

fn has_children(i: &Interp<'_>, at: &str) -> bool {
    let prefix = format!("{at}/");
    i.world
        .files
        .range(prefix.clone()..)
        .next()
        .is_some_and(|(k, _)| k.starts_with(&prefix))
}
