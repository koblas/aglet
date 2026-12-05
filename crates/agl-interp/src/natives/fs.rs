//! `Fs` and `fs.File` on the world's in-memory file system (DOC-SPEC 13
//! "Files and network", 8 "Narrowing", 10; design note 037, decisions SM-9
//! and SM-10). Every error names the path as the caller wrote it.

use super::{Entry, arg, bytes, cap, scope, text};
use crate::eval::{Eval, Flow, Interp, internal};
use crate::value::{Cap, Text, Value};
use crate::world::{self, Node, Open};
use std::rc::Rc;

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
    if i.world.blocked(c.scope) {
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

fn read(i: &Interp<'_>, c: &Cap, p: &str) -> Result<Rc<[u8]>, Fault> {
    match i.world.files.get(&path(c, p)?) {
        Some(Node::File { data, .. }) => Ok(Rc::clone(data)),
        Some(Node::Dir { .. }) => Err(failed("is a directory")),
        None => Err(not_found(p)),
    }
}

/// Writes `data` to the file at `p`, whose parent must be a directory.
fn write(i: &mut Interp<'_>, c: &Cap, p: &str, data: Rc<[u8]>) -> Result<(), Fault> {
    let at = writable(c, p)?;
    publish(i, at, p, data)
}

/// Puts `data` at canonical path `at`, which the caller wrote as `shown`:
/// its parent must be a directory, and `at` must not be one.
fn publish(i: &mut Interp<'_>, at: String, shown: &str, data: Rc<[u8]>) -> Result<(), Fault> {
    match i.world.files.get(world::parent(&at)) {
        Some(Node::Dir { .. }) if !at.is_empty() => {}
        _ => return Err(not_found(shown)),
    }
    if matches!(i.world.files.get(&at), Some(Node::Dir { .. })) {
        return Err(failed("is a directory"));
    }
    let modified = i.world.now;
    i.world.files.insert(at, Node::File { data, modified });
    Ok(())
}

/// A handle's operation runs under the view `c` it is passed (DOC-SPEC 8
/// "Narrowing"; decision SM-10): `Denied` when the handle's file is outside
/// the view, or when it writes through a read-only one.
fn in_view(c: &Cap, o: &Open, write: bool) -> Result<(), Fault> {
    let inside = c.root.as_deref().is_some_and(|r| {
        r.is_empty()
            || o.path == r
            || o.path
                .strip_prefix(r)
                .is_some_and(|rest| rest.starts_with('/'))
    });
    if !inside || (write && (c.read_only || !o.writing)) {
        return Err(denied(&o.shown));
    }
    Ok(())
}

/// The `Err(fs.Error)` a read through handle `h` gets when view `a[1]` does
/// not reach its file; `None` when it does.
fn read_denied(i: &mut Interp<'_>, a: &[Value], h: u32) -> Eval<Option<Value>> {
    let c = cap(a, 1)?.clone();
    let (variant, field) = match in_view(&c, open_mut(i, h)?, false) {
        Ok(()) => return Ok(None),
        Err(Fault::Fs(variant, field)) => (variant, field),
        Err(Fault::Stop(f)) => return Err(f),
    };
    let e = i.std_value("fs.Error", variant, vec![Value::string(&field)])?;
    Ok(Some(i.result(Err(e))))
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

fn handle(args: &[Value]) -> Eval<u32> {
    match arg(args, 0)? {
        Value::File(h) => Ok(*h),
        _ => super::wrong(),
    }
}

fn open_mut<'w>(i: &'w mut Interp<'_>, h: u32) -> Eval<&'w mut Open> {
    match i.world.open.get_mut(h as usize).and_then(Option::as_mut) {
        Some(o) => Ok(o),
        None => internal("a file handle that is closed"),
    }
}

fn positive(args: &[Value], at: usize) -> Eval<usize> {
    let (n, _) = super::int(args, at)?;
    Ok(usize::try_from(n.max(1)).unwrap_or(usize::MAX))
}

/// The next `max` bytes of handle `h`, or `None` at its end.
fn take(i: &mut Interp<'_>, h: u32, max: usize) -> Eval<Option<Vec<u8>>> {
    let o = open_mut(i, h)?;
    if o.pos >= o.data.len() {
        return Ok(None);
    }
    let end = o.pos.saturating_add(max).min(o.data.len());
    let out = o.data.get(o.pos..end).unwrap_or_default().to_vec();
    o.pos = end;
    Ok(Some(out))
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
        run(i, a, 0, |i, c| {
            Ok(Value::Bytes(Text::new(read(i, c, &p)?.to_vec())))
        })
    }),
    Entry(&["Fs"], "write_string", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        let data: Rc<[u8]> = Rc::from(text(a, 2)?.bytes());
        run(i, a, 0, |i, c| write(i, c, &p, data).map(|()| Value::Unit))
    }),
    Entry(&["Fs"], "write_bytes", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        let data: Rc<[u8]> = Rc::from(bytes(a, 2)?.bytes());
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
            let kids: Vec<(String, Node)> = i
                .world
                .files
                .iter()
                .filter(|(k, _)| !k.is_empty() && world::parent(k) == at)
                .map(|(k, n)| (k.clone(), n.clone()))
                .collect();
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
            if c.root.as_deref() == Some(at.as_str()) {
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
            if i.world.files.contains_key(&at) {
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
            if src.is_empty() || dst.is_empty() || dst.starts_with(&format!("{src}/")) {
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
                .keys()
                .filter(|k| k.starts_with(&prefix))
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
            let data = read(i, c, &p)?.to_vec();
            let at = path(c, &p)?;
            Ok(i.open_handle(Open {
                path: at,
                shown: p.clone(),
                pos: 0,
                data,
                writing: false,
            }))
        })
    }),
    Entry(&["Fs"], "create", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        run(i, a, 0, |i, c| {
            // The file is made, or emptied, at once (decision SM-10).
            write(i, c, &p, Rc::from(Vec::new()))?;
            let at = path(c, &p)?;
            Ok(i.open_handle(Open {
                path: at,
                shown: p.clone(),
                pos: 0,
                data: Vec::new(),
                writing: true,
            }))
        })
    }),
    Entry(&["Fs"], "dir", |_, _, a, _| {
        let c = cap(a, 0)?;
        let p = text(a, 1)?.str();
        // A view of a path above the root sees nothing: each use of it is
        // `Denied`.
        let root = c.root.as_deref().and_then(|r| world::resolve(r, p));
        Ok(Value::Cap(Rc::new(Cap { root, ..c.clone() })))
    }),
    Entry(&["Fs"], "read_only", |_, _, a, _| {
        let c = cap(a, 0)?;
        Ok(Value::Cap(Rc::new(Cap {
            read_only: true,
            ..c.clone()
        })))
    }),
    Entry(&["File"], "read", |i, _, a, _| {
        let h = handle(a)?;
        let max = positive(a, 2)?;
        if i.world.blocked(scope(a, 1)?) {
            return Ok(i.cancelled());
        }
        if let Some(e) = read_denied(i, a, h)? {
            return Ok(e);
        }
        let got = take(i, h, max)?.map(|b| Value::Bytes(Text::new(b)));
        let v = i.option(got);
        Ok(i.result(Ok(v)))
    }),
    Entry(&["File"], "read_line", |i, _, a, _| {
        let h = handle(a)?;
        if i.world.blocked(scope(a, 1)?) {
            return Ok(i.cancelled());
        }
        if let Some(e) = read_denied(i, a, h)? {
            return Ok(e);
        }
        let o = open_mut(i, h)?;
        if o.pos >= o.data.len() {
            let none = i.option(None);
            return Ok(i.result(Ok(none)));
        }
        let rest = o.data.get(o.pos..).unwrap_or_default();
        let (line, used) = match rest.iter().position(|&b| b == b'\n') {
            Some(n) => (rest.get(..n).unwrap_or_default(), n + 1),
            None => (rest, rest.len()),
        };
        let line = line.strip_suffix(b"\r").unwrap_or(line).to_vec();
        o.pos += used;
        let got = match String::from_utf8(line) {
            Ok(s) => s,
            Err(_) => {
                let e = i.std_value("fs.Error", "Failed", vec![Value::string("not UTF-8 text")])?;
                return Ok(i.result(Err(e)));
            }
        };
        let v = i.option(Some(Value::string(&got)));
        Ok(i.result(Ok(v)))
    }),
    Entry(&["File"], "read_into", |i, _, a, _| {
        let h = handle(a)?;
        let max = positive(a, 3)?;
        if i.world.blocked(scope(a, 1)?) {
            return Ok(i.cancelled());
        }
        if let Some(e) = read_denied(i, a, h)? {
            return Ok(e);
        }
        let got = take(i, h, max)?;
        let n = got.as_ref().map(Vec::len);
        if let (Some(b), Some(slot)) = (got, a.get_mut(2)) {
            *slot = Value::Bytes(Text::new(b));
        }
        let v = i.option(n.map(Value::int));
        Ok(i.result(Ok(v)))
    }),
    Entry(&["File"], "write", |i, _, a, _| {
        let h = handle(a)?;
        let data = bytes(a, 2)?.bytes().to_vec();
        let c = cap(a, 1)?.clone();
        run(i, a, 1, |i, _| {
            let o = open_mut(i, h)?;
            in_view(&c, o, true)?;
            let end = o.pos + data.len();
            if o.data.len() < end {
                o.data.resize(end, 0);
            }
            if let Some(dst) = o.data.get_mut(o.pos..end) {
                dst.copy_from_slice(&data);
            }
            o.pos = end;
            Ok(Value::Unit)
        })
    }),
    Entry(&["File"], "close", |i, _, a, _| {
        let h = handle(a)?;
        // The handle is gone whatever happens: `close` takes it.
        let Some(o) = i.world.open.get_mut(h as usize).and_then(Option::take) else {
            return internal("a file handle that is closed");
        };
        // A writing handle's data reaches the file only through a view
        // that may write it; otherwise, or in a cancelled scope, it is
        // dropped (decision SM-10).
        run(i, a, 1, |i, c| {
            if o.writing {
                in_view(c, &o, true)?;
                publish(i, o.path, &o.shown, Rc::from(o.data))?;
            }
            Ok(Value::Unit)
        })
    }),
];

fn has_children(i: &Interp<'_>, at: &str) -> bool {
    let prefix = format!("{at}/");
    i.world
        .files
        .range(prefix.clone()..)
        .next()
        .is_some_and(|(k, _)| k.starts_with(&prefix))
}

impl Interp<'_> {
    fn open_handle(&mut self, o: Open) -> Value {
        let h = u32::try_from(self.world.open.len()).unwrap_or(u32::MAX);
        self.world.open.push(Some(o));
        Value::File(h)
    }
}
