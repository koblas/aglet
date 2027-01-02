//! `Fs` on the world's in-memory file system (DOC-SPEC 13 "Files and
//! network", 8 "Narrowing"; design note 037, decisions SM-9 and SM-10).
//! Every error names the path as the caller wrote it. `open` and `create`
//! give stream readers and writers (design 044): a reader reads the file
//! as it was at `open`, and a writer publishes it only at `finish`
//! (decision ST-2).

//!
//! Under the real `Io` each member goes to the host instead (design 846;
//! `host/fs.rs`): an io point, then the data work as a helper job the task
//! parks on, then any publishing step on the worker. A call cut short
//! while parked gives `Err(Cancelled)` and publishes nothing (AR-31).

use super::{Entry, arg, bytes, cap, text};
use crate::eval::{Eval, Flow, Interp, internal};
use crate::host::fs::{self as hfs, Lens, Place};
use crate::host::poll::JobId;
use crate::sched::{HostWait, Wait};
use crate::value::{Cap, Text, Value};
use crate::world::{self, Node};
use agl_ir::Loc;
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

fn exists(p: &str) -> Fault {
    Fault::Fs("Exists", p.to_string())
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
    let r = op(i, &c);
    give(i, r)
}

/// The program's `Result` of an operation's outcome `r`.
fn give(i: &mut Interp<'_>, r: Done) -> Eval<Value> {
    match r {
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

/// Whether canonical path `at` is view `c`'s root, which is a directory
/// whatever node is there (design 812).
fn is_root(c: &Cap, at: &str) -> bool {
    c.root.as_deref() == Some(at)
}

/// As [`path`], refusing the view's root: `Failed("is a directory")`, or
/// `Exists` when `c` may only add (NC-1).
fn file_path(c: &Cap, p: &str) -> Result<String, Fault> {
    let at = path(c, p)?;
    if is_root(c, &at) {
        return Err(if c.add_only {
            exists(p)
        } else {
            failed("is a directory")
        });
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
    let at = file_path(c, p)?;
    publish(i, at, p, data, c.add_only)
}

/// Publishes a writer's bytes at `finish`: `Err` holds the `fs.Error`.
pub(super) fn publish_bytes(
    i: &mut Interp<'_>,
    at: String,
    shown: &str,
    data: Arc<[u8]>,
    add_only: bool,
) -> Eval<Result<(), Value>> {
    match publish(i, at, shown, data, add_only) {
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
    let at = file_path(c, p)?;
    writable_file(i, &at, p, c.add_only)?;
    Ok(at)
}

/// Puts `data` at canonical path `at`, which the caller wrote as `shown`,
/// where [`writable_file`] allows it.
fn publish(
    i: &mut Interp<'_>,
    at: String,
    shown: &str,
    data: Arc<[u8]>,
    add_only: bool,
) -> Result<(), Fault> {
    writable_file(i, &at, shown, add_only)?;
    let modified = i.world.now;
    i.world.files.insert(at, Node::File { data, modified });
    Ok(())
}

/// Whether a file may be written at canonical path `at`, written as
/// `shown`: not over a directory, nor over anything when `add_only`, and
/// under a directory.
fn writable_file(i: &Interp<'_>, at: &str, shown: &str, add_only: bool) -> Result<(), Fault> {
    match i.world.files.get(at) {
        Some(_) if add_only => return Err(exists(shown)),
        Some(Node::Dir { .. }) => return Err(failed("is a directory")),
        _ => {}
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

// ---- the real `Fs` (design 846) ----

/// What capability `args[0]` sees when it is the real `Io`'s `Fs`: a
/// simulated world's never is (TS-R1).
fn real(i: &Interp<'_>, args: &[Value]) -> Eval<Option<Lens>> {
    let c = cap(args, 0)?;
    Ok((i.world.real.is_some() && c.world.is_test()).then(|| Lens {
        place: c.place.clone(),
        add_only: c.add_only,
    }))
}

fn host_fault(f: hfs::Fault) -> Fault {
    Fault::Fs(f.variant, f.field)
}

/// The `fs.Error` value of host fault `f`.
pub(super) fn fs_error(i: &Interp<'_>, f: hfs::Fault) -> Eval<Value> {
    i.std_value("fs.Error", f.variant, vec![Value::string(&f.field)])
}

/// How a wait on a helper job ended.
pub(super) enum Parked<T> {
    Done(T),
    /// The scope was cancelled while it waited; the job still runs.
    Cut,
}

/// Starts `job` on a helper thread (design 844). A poller that cannot be
/// made stops the run with an internal error (INV-11).
pub(super) fn submit<T: Send + 'static>(
    i: &mut Interp<'_>,
    job: impl FnOnce() -> T + Send + 'static,
) -> Eval<JobId> {
    let host = match i.world.host() {
        Ok(h) => h,
        Err(e) => return internal(&format!("the host poller could not be made: {e}")),
    };
    let boxed = move || -> crate::host::poll::Done { Box::new(job()) };
    match host.poller.submit(boxed) {
        Ok(j) => Ok(j),
        Err(e) => internal(&format!("no helper thread for a host job: {e}")),
    }
}

/// Parks the running task through `scope` until job `j` hands back its
/// `T`, or the scope is cancelled.
pub(super) fn wait_job<T: 'static>(
    i: &mut Interp<'_>,
    j: JobId,
    scope: u32,
    loc: Loc,
) -> Eval<Parked<T>> {
    loop {
        let host = match i.world.host() {
            Ok(h) => h,
            Err(e) => return internal(&format!("the host poller could not be made: {e}")),
        };
        if let Some(why) = &host.broken {
            return internal(&why.clone());
        }
        if let Some(d) = host.poller.take(j) {
            return match d.downcast::<T>() {
                Ok(v) => Ok(Parked::Done(*v)),
                Err(_) => internal("a host job handed back another type"),
            };
        }
        i.switch(Wait::Host(HostWait::Job(j)), scope, loc)?;
        i.world.sync();
        if i.world.blocked(scope) {
            return Ok(Parked::Cut);
        }
    }
}

/// Gives up job `j`: its result is dropped when it arrives, closing its
/// descriptors and unlinking its temporary file.
pub(super) fn abandon(i: &mut Interp<'_>, j: JobId) {
    if let Some(h) = i.world.host.as_mut() {
        h.poller.abandon(j);
    }
}

/// One real `Fs` call: its io point, then `job` on a helper thread while
/// the task parks, then `done` on what it gave, on the worker. Cut short,
/// the job is abandoned and the call gives `Err(Cancelled)`.
fn real_job<T: Send + 'static>(
    i: &mut Interp<'_>,
    args: &[Value],
    job: impl FnOnce() -> Result<T, hfs::Fault> + Send + 'static,
    done: impl FnOnce(&mut Interp<'_>, T) -> Done,
) -> Eval<Value> {
    let scope = cap(args, 0)?.scope;
    let here = i.here;
    if i.io_point(scope, here)? {
        return Ok(i.cancelled());
    }
    let j = submit(i, job)?;
    let r = match wait_job::<Result<T, hfs::Fault>>(i, j, scope, here)? {
        Parked::Done(r) => r,
        Parked::Cut => {
            abandon(i, j);
            return Ok(i.cancelled());
        }
    };
    let out = match r {
        Ok(v) => done(i, v),
        Err(f) => Err(host_fault(f)),
    };
    give(i, out)
}

/// One real `Fs` call that only publishes: its io point, then `op` on the
/// worker (AR-31).
fn real_now(
    i: &mut Interp<'_>,
    args: &[Value],
    op: impl FnOnce() -> Result<(), hfs::Fault>,
) -> Eval<Value> {
    run(i, args, 0, |_, _| {
        op().map(|()| Value::Unit).map_err(host_fault)
    })
}

/// A whole-file write under the real `Io`: staged in a job, published on
/// the worker.
fn real_write(
    i: &mut Interp<'_>,
    args: &[Value],
    l: Lens,
    p: String,
    data: Arc<[u8]>,
) -> Eval<Value> {
    let q = p.clone();
    real_job(
        i,
        args,
        move || hfs::stage(&l, &q, &data),
        move |_, s| s.publish(&p).map(|()| Value::Unit).map_err(host_fault),
    )
}

fn host_entry(i: &mut Interp<'_>, e: hfs::Info) -> Done {
    let fields = vec![
        Value::string(&e.name),
        Value::int(usize::try_from(e.size).unwrap_or(usize::MAX)),
        Value::Bool(e.is_dir),
        Value::Instant(e.modified),
    ];
    Ok(i.std_value("fs.Entry", "", fields)?)
}

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Fs"], "read_string", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        if let Some(l) = real(i, a)? {
            return real_job(i, a, move || hfs::read(&l, &p), |_, b| text_of(&b));
        }
        run(i, a, 0, |i, c| text_of(&read(i, c, &p)?))
    }),
    Entry(&["Fs"], "read_bytes", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        if let Some(l) = real(i, a)? {
            let job = move || hfs::read(&l, &p);
            return real_job(i, a, job, |_, b| Ok(Value::Bytes(Text::new(b))));
        }
        run(i, a, 0, |i, c| Ok(Value::Bytes(Text::of(read(i, c, &p)?))))
    }),
    Entry(&["Fs"], "write_string", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        let data = text(a, 2)?.to_shared();
        if let Some(l) = real(i, a)? {
            return real_write(i, a, l, p, data);
        }
        run(i, a, 0, |i, c| write(i, c, &p, data).map(|()| Value::Unit))
    }),
    Entry(&["Fs"], "write_bytes", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        let data = bytes(a, 2)?.to_shared();
        if let Some(l) = real(i, a)? {
            return real_write(i, a, l, p, data);
        }
        run(i, a, 0, |i, c| write(i, c, &p, data).map(|()| Value::Unit))
    }),
    Entry(&["Fs"], "list", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        if let Some(l) = real(i, a)? {
            return real_job(
                i,
                a,
                move || hfs::list(&l, &p),
                |i, es| {
                    let mut out = Vec::with_capacity(es.len());
                    for e in es {
                        out.push(host_entry(i, e)?);
                    }
                    Ok(Value::list(out))
                },
            );
        }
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
        if let Some(l) = real(i, a)? {
            return real_job(i, a, move || hfs::stat(&l, &p), host_entry);
        }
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
        if let Some(l) = real(i, a)? {
            return real_now(i, a, || hfs::remove(&l, &p));
        }
        run(i, a, 0, |i, c| {
            let at = path(c, &p)?;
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
        if let Some(l) = real(i, a)? {
            return real_now(i, a, || hfs::make_dir(&l, &p));
        }
        run(i, a, 0, |i, c| {
            let at = path(c, &p)?;
            if is_root(c, &at) || i.world.files.contains_key(&at) {
                return Err(exists(&p));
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
        if let Some(l) = real(i, a)? {
            return real_now(i, a, || hfs::rename(&l, &from, &to));
        }
        run(i, a, 0, |i, c| {
            let src = path(c, &from)?;
            let dst = path(c, &to)?;
            // Every path in the view is at or under its root, a directory.
            if is_root(c, &src) || is_root(c, &dst) || dst.starts_with(&format!("{src}/")) {
                return Err(denied(&to));
            }
            let Some(node) = i.world.files.get(&src).cloned() else {
                return Err(not_found(&from));
            };
            match i.world.files.get(&dst) {
                Some(Node::Dir { .. }) => return Err(exists(&to)),
                Some(Node::File { .. }) if matches!(node, Node::Dir { .. }) => {
                    return Err(exists(&to));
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
        if let Some(l) = real(i, a)? {
            let q = p.clone();
            let job = move || hfs::open(&l, &q);
            return real_job(i, a, job, |i, fd| Ok(super::stream::host_reader(i, fd, p)));
        }
        run(i, a, 0, |i, c| {
            let data = read(i, c, &p)?;
            Ok(super::stream::file_reader(i, data))
        })
    }),
    Entry(&["Fs"], "create", |i, _, a, _| {
        let p = text(a, 1)?.str().to_string();
        if let Some(l) = real(i, a)? {
            let q = p.clone();
            let job = move || hfs::stage(&l, &q, &[]);
            return real_job(i, a, job, |i, s| Ok(super::stream::host_writer(i, s, p)));
        }
        run(i, a, 0, |i, c| {
            let at = creatable(i, c, &p)?;
            Ok(super::stream::file_writer(i, at, p.clone(), c.add_only))
        })
    }),
    Entry(&["Fs"], "dir", |_, _, a, _| {
        let c = cap(a, 0)?;
        let p = text(a, 1)?.str();
        // A view of a path above the root sees nothing: each use of it is
        // `Denied`.
        let root = c.root.as_deref().and_then(|r| world::resolve(r, p));
        // Under the real `Io` a view is a path (design 846).
        let place = Some(Arc::new(match &c.place {
            None => Place::of(p),
            Some(pl) => pl.under(p),
        }));
        Ok(Value::Cap(Arc::new(Cap {
            root,
            place,
            ..c.clone()
        })))
    }),
    // The type refuses a write, so the value is the same one.
    Entry(&["Fs"], "read_only", |_, _, a, _| Ok(arg(a, 0)?.clone())),
    Entry(&["Fs"], "add_only", |_, _, a, _| {
        let c = cap(a, 0)?;
        Ok(Value::Cap(Arc::new(Cap {
            add_only: true,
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
