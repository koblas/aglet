//! `Io`'s scopes and the capabilities with no module of their own:
//! `Console`, `Env`, `Rand`, `Log`, `Proc`, and the `std.testing` controls
//! of the simulated world (DOC-SPEC 8, 11, 13; design note 037).

use super::{Entry, arg, cap, list, scope, text};
use crate::eval::{Eval, Flow, Interp, Stop, fail, trap};
use crate::value::{Cap, CapKind, Value};
use crate::world::{self, Scripted, World};
use agl_ir::Loc;
use std::sync::Arc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Io"], "checkpoint", |i, _, a, loc| {
        let s = scope(a, 0)?;
        let live = !i.io_point(s, loc)?;
        Ok(i.unit_or_cancelled(live))
    }),
    Entry(&["Io"], "within", |i, _, a, loc| {
        let parent = scope(a, 0)?;
        let limit = super::time::span(a, 1)?;
        let body = arg(a, 2)?.clone();
        let child = i.world.child(parent, Some(limit));
        i.timed(child, &body, loc)
    }),
    Entry(&["Io"], "isolate", |i, _, a, loc| {
        let parent = scope(a, 0)?;
        let body = arg(a, 1)?.clone();
        let child = i.world.child(parent, None);
        i.isolate(&body, child, loc)
    }),
    Entry(&["Trap"], "raise", |i, _, a, loc| {
        i.raise_again(arg(a, 0)?, loc)
    }),
    Entry(&["Console"], "print", |i, _, a, loc| {
        let line = text(a, 1)?.str().to_string();
        let live = !i.io_point(scope(a, 0)?, loc)?;
        if live && i.world.real.is_some() {
            print_line(&line, loc)?;
        } else if live {
            i.world.printed.push(line);
        }
        Ok(i.unit_or_cancelled(live))
    }),
    Entry(&["Console"], "read_line", |i, _, a, loc| {
        let s = scope(a, 0)?;
        if i.io_point(s, loc)? {
            return Ok(i.cancelled());
        }
        if i.world.real.is_some() {
            return host_read_line(i, s, loc);
        }
        // A cancelled read above consumed nothing (decision AR-19); this
        // one takes the front entry, line or failure (decision AR-75).
        let line = match i.world.stdin.pop_front() {
            Some(Scripted::Failure(r)) => return read_line_failed(i, &r),
            Some(Scripted::Line(l)) => Some(Value::string(&l)),
            None => None,
        };
        let v = i.option(line);
        Ok(i.result(Ok(v)))
    }),
    // The type refuses `read_line`, so the value is the same one.
    Entry(&["Console"], "print_only", |_, _, a, _| {
        Ok(arg(a, 0)?.clone())
    }),
    Entry(&["Env"], "get", |i, _, a, loc| {
        let name = text(a, 1)?.str();
        let v = if i.world.real.is_some() {
            host_env(name, loc)?.map(|s| Value::string(&s))
        } else {
            i.world.env.get(name).map(|s| Value::string(s))
        };
        Ok(i.option(v))
    }),
    Entry(&["Env"], "platform", |i, _, _, loc| i.platform(loc)),
    Entry(&["Rand"], "bytes", |i, _, a, loc| {
        super::rand::secure_bytes(i, a, loc)
    }),
    Entry(&["Log"], "debug", |i, _, a, _| log(i, "debug", a, false)),
    Entry(&["Log"], "info", |i, _, a, _| log(i, "info", a, false)),
    Entry(&["Log"], "warn", |i, _, a, _| log(i, "warn", a, false)),
    Entry(&["Log"], "error", |i, _, a, _| log(i, "error", a, false)),
    Entry(&["Log"], "debug_with", |i, _, a, _| {
        log(i, "debug", a, true)
    }),
    Entry(&["Log"], "info_with", |i, _, a, _| log(i, "info", a, true)),
    Entry(&["Log"], "warn_with", |i, _, a, _| log(i, "warn", a, true)),
    Entry(&["Log"], "error_with", |i, _, a, _| {
        log(i, "error", a, true)
    }),
    // The two operations lowering makes for capability types (design 1095),
    // which no listing has: a part in another scope, with its limits, and
    // the scope of a value's parts.
    Entry(&["Io"], "in", |_, _, a, _| {
        let scope = scope(a, 1)?;
        let part = cap(a, 0)?.clone();
        Ok(Value::Cap(Arc::new(Cap { scope, ..part })))
    }),
    Entry(&["Io"], "scope", |_, _, a, loc| {
        let first = cap(a, 0)?;
        for i in 1..a.len() {
            if !cap(a, i)?.world.is(&first.world) {
                return fail(
                    Stop::Misuse(
                        "a capability type's parts belong to one world: these come from two simulated worlds".into(),
                    ),
                    loc,
                );
            }
        }
        Ok(Cap::of_in(CapKind::Io, first.scope, first.world.clone()))
    }),
    // Names are compared exactly, unlike hosts (NC-4).
    Entry(&["Proc"], "only", |_, _, a, _| {
        super::only(a, str::to_string)
    }),
    Entry(&["Proc"], "run", |i, _, a, loc| {
        let c = cap(a, 0)?;
        let s = c.scope;
        if i.io_point(s, loc)? {
            return Ok(i.cancelled());
        }
        let name = text(a, 1)?.clone();
        if !c.allows(name.str()) {
            let e = i.std_value("proc.Error", "Denied", vec![Value::Str(name)])?;
            return Ok(i.result(Err(e)));
        }
        if i.world.real.is_some() {
            return host_proc_run(i, s, a, loc);
        }
        // A program `testing.program` scripted runs its handler on the
        // arguments and stdin; any other is not found (DOC-SPEC 13).
        let Some(handler) = i.world.programs.get(name.str()).cloned() else {
            let e = i.std_value("proc.Error", "NotFound", vec![Value::Str(name)])?;
            return Ok(i.result(Err(e)));
        };
        let out = i.call_value(&handler, vec![arg(a, 2)?.clone(), arg(a, 3)?.clone()], loc)?;
        Ok(i.result(Ok(out)))
    }),
    Entry(&["testing"], "file", |i, _, a, loc| {
        let path = text(a, 1)?.str().to_string();
        let content: Arc<[u8]> = Arc::from(text(a, 2)?.bytes());
        let Some(p) = world::resolve("", &path) else {
            return fail(
                Stop::Fail(format!("testing.file: `{path}` climbs above the root")),
                loc,
            );
        };
        match i.world.put_file(&p, content) {
            Ok(()) => Ok(Value::Unit),
            Err(why) => fail(Stop::Fail(format!("testing.file: `{path}` {why}")), loc),
        }
    }),
    Entry(&["testing"], "program", |i, _, a, _| {
        let name = text(a, 1)?.str().to_string();
        let handler = arg(a, 2)?.clone();
        i.world.programs.insert(name, handler);
        Ok(Value::Unit)
    }),
    Entry(&["testing"], "stand_in", |i, _, a, loc| {
        // Only a foreign function has a stand-in (decision SI-2); a later
        // one replaces an earlier, for the rest of the test (SI-3).
        let target = match arg(a, 1)? {
            Value::Func(crate::value::Callable::Named(id))
                if i.program()
                    .funcs
                    .get(*id as usize)
                    .is_some_and(|f| matches!(f.body, agl_ir::Expr::Foreign { .. })) =>
            {
                *id
            }
            _ => {
                return fail(
                    Stop::Misuse("`testing.stand_in`: the target is not a foreign function".into()),
                    loc,
                );
            }
        };
        let with = arg(a, 2)?.clone();
        // The checker admits the target's type, or it with a leading `Io`
        // (ruling #349), and lowering recorded which.
        let io = i.leading_io();
        i.world
            .stand_ins
            .insert(target, crate::world::StandIn { with, io });
        Ok(Value::Unit)
    }),
    Entry(&["testing"], "handle", |i, _, _, loc| {
        // What the call makes was settled by its type argument at lowering
        // (design 275); one that is not a foreign resource type fails the
        // test (decision SH-1).
        match i.made() {
            Some(agl_ir::Made::Foreign(ty)) => Ok(Value::Res(i.world.alloc_foreign(*ty, loc))),
            Some(agl_ir::Made::Not(name)) => fail(
                Stop::Misuse(format!(
                    "`testing.handle`: `{name}` is not a foreign resource type"
                )),
                loc,
            ),
            None => crate::eval::internal("`testing.handle` with no type argument"),
        }
    }),
    Entry(&["testing"], "env", |i, _, a, _| {
        let name = text(a, 1)?.str().to_string();
        let value = text(a, 2)?.str().to_string();
        i.world.env.insert(name, value);
        Ok(Value::Unit)
    }),
    Entry(&["testing"], "platform", |i, _, a, _| {
        i.world.platform = Some(arg(a, 1)?.clone());
        Ok(Value::Unit)
    }),
    Entry(&["testing"], "stdin", |i, _, a, _| {
        for l in list(a, 1)?.iter() {
            match l {
                Value::Str(t) => i.world.stdin.push_back(Scripted::Line(t.str().to_string())),
                _ => return super::wrong(),
            }
        }
        Ok(Value::Unit)
    }),
    Entry(&["testing"], "stdin_failure", |i, _, a, _| {
        // The reason verbatim, the empty string included (decision AR-76).
        let reason = text(a, 1)?.str().to_string();
        i.world.stdin.push_back(Scripted::Failure(reason));
        Ok(Value::Unit)
    }),
    Entry(&["testing"], "advance", |i, _, a, loc| {
        // Forward only: a negative span breaks the listing's contract
        // (DOC-SPEC 11, 13; decision SM-12).
        let span = super::time::span(a, 1)?;
        if span < 0 {
            return trap(
                "Contract",
                format!(
                    "`span >= time.ns(0)` is false; span = {}",
                    world::show_duration(span)
                ),
                loc,
            );
        }
        match i.world.advance(span) {
            Some(()) => Ok(Value::Unit),
            None => super::time::clock_overflow(loc),
        }
    }),
    Entry(&["testing"], "log_lines", |i, _, _, _| {
        Ok(Value::list(
            i.world.log.iter().map(|l| Value::string(l)).collect(),
        ))
    }),
    Entry(&["testing"], "printed", |i, _, _, _| {
        Ok(Value::list(
            i.world.printed.iter().map(|l| Value::string(l)).collect(),
        ))
    }),
];

/// One log line (decision SM-7): `level`, `message`, then the fields.
fn log(i: &mut Interp<'_>, level: &str, a: &[Value], fields: bool) -> Eval<Value> {
    let _ = cap(a, 0)?;
    let mut out = String::from("{\"level\":");
    crate::jsontext::write_str(level, &mut out);
    out.push_str(",\"message\":");
    crate::jsontext::write_str(text(a, 1)?.str(), &mut out);
    if fields {
        for f in list(a, 2)?.iter() {
            let Value::Tuple(kv) = f else {
                return super::wrong();
            };
            let (Some(Value::Str(k)), Some(Value::Str(v))) = (kv.first(), kv.get(1)) else {
                return super::wrong();
            };
            out.push(',');
            crate::jsontext::write_str(k.str(), &mut out);
            out.push(':');
            crate::jsontext::write_str(v.str(), &mut out);
        }
    }
    out.push('}');
    if i.world.real.is_some() {
        // Standard error, one object a line (decision AR-4).
        crate::host::log_line(&out);
    } else {
        i.world.log.push(out);
    }
    Ok(Value::Unit)
}

/// `line` on the process's standard output, flushed (design 586). A
/// failed write, as to a closed pipe, stops the run (decision AR-10).
fn print_line(line: &str, loc: Loc) -> Eval<()> {
    match crate::host::print_line(line) {
        Ok(()) => Ok(()),
        Err(_) => fail(Stop::Host("standard output closed".into()), loc),
    }
}

/// `Console.read_line` under the real `Io` through `scope`, after its io
/// point (design 844): parks on the host until standard input gives a
/// line or its end; a line that is not UTF-8 or a failed read is
/// `Err(Failed)` (ruling #867). Cut short by `scope`'s cancellation it gives
/// `Err(Cancelled)` and consumes nothing (decision AR-19). A poller that
/// cannot be made or fails stops the run with an internal error (INV-11).
fn host_read_line(i: &mut Interp<'_>, scope: u32, loc: Loc) -> Eval<Value> {
    use crate::host::stdin::Step;
    loop {
        let step = i.world.host().and_then(crate::host::Host::read_line_step);
        let wait = match step {
            Ok(Step::Line(l)) => {
                let v = i.option(Some(Value::string(&l)));
                return Ok(i.result(Ok(v)));
            }
            Ok(Step::End) => {
                let v = i.option(None);
                return Ok(i.result(Ok(v)));
            }
            Ok(Step::Bad) => return read_line_failed(i, "not UTF-8 text"),
            Ok(Step::Failed) => return read_line_failed(i, "standard input could not be read"),
            Ok(Step::Park(w)) => w,
            Err(e) => return crate::eval::internal(&format!("standard input: {e}")),
        };
        i.switch(crate::sched::Wait::Host(wait), scope, loc)?;
        i.world.sync();
        if i.world.blocked(scope) {
            return Ok(i.cancelled());
        }
    }
}

/// `Proc.run(program, args:, stdin:)` under the real `Io` through
/// `scope`, after its io point (design 847): parks on the host while the
/// child's pipes are open and backs off on the clock until it exits. Cut
/// short by `scope`'s cancellation it kills and reaps the child and gives
/// `Err(Cancelled)`, its output dropped (AR-40). A broken poller stops
/// the run with an internal error (INV-11).
fn host_proc_run(i: &mut Interp<'_>, scope: u32, a: &[Value], loc: Loc) -> Eval<Value> {
    use crate::host::proc::{Run, Step};
    let program = text(a, 1)?.str().to_string();
    let mut args = Vec::new();
    for v in list(a, 2)?.iter() {
        let Value::Str(t) = v else {
            return super::wrong();
        };
        args.push(t.str().to_string());
    }
    let input = super::bytes(a, 3)?.bytes().to_vec();
    let started = match i.world.host() {
        Ok(h) => Run::start(&program, &args, &input, &mut h.poller),
        Err(e) => return crate::eval::internal(&format!("the host poller: {e}")),
    };
    let mut run = match started {
        Ok(r) => r,
        Err(e) => return proc_error(i, e, &program),
    };
    loop {
        let step = match i.world.host() {
            Ok(h) if h.broken.is_none() => run.step(&mut h.poller),
            Ok(h) => {
                let why = h.broken.clone().unwrap_or_default();
                return crate::eval::internal(&format!("a program's pipes: {why}"));
            }
            Err(e) => return crate::eval::internal(&format!("the host poller: {e}")),
        };
        match step {
            Ok(Step::Park(w)) => i.switch(crate::sched::Wait::Host(w), scope, loc)?,
            Ok(Step::Sleep(d)) => {
                i.world.sync();
                let wake = i.world.now.saturating_add(d);
                i.switch(crate::sched::Wait::Sleep(wake), scope, loc)?;
            }
            Ok(Step::Done {
                status,
                stdout,
                stderr,
            }) => {
                let out = i.std_value(
                    "proc.Output",
                    "",
                    vec![
                        Value::Int(status, agl_ir::IntTy::Int),
                        Value::Bytes(crate::value::Text::new(stdout)),
                        Value::Bytes(crate::value::Text::new(stderr)),
                    ],
                )?;
                return Ok(i.result(Ok(out)));
            }
            Err(e) => {
                if let Ok(h) = i.world.host() {
                    run.cancel(&mut h.poller);
                }
                return proc_error(i, e, &program);
            }
        }
        i.world.sync();
        if i.world.blocked(scope) {
            if let Ok(h) = i.world.host() {
                run.cancel(&mut h.poller);
            }
            return Ok(i.cancelled());
        }
    }
}

/// `Err(e)` of `Proc.run` as a `proc.Error`; `NotFound` and `Denied` name
/// `program`.
fn proc_error(i: &mut Interp<'_>, e: crate::host::proc::Error, program: &str) -> Eval<Value> {
    use crate::host::proc::Error;
    let (variant, field) = match &e {
        Error::NotFound => ("NotFound", program),
        Error::Denied => ("Denied", program),
        Error::Failed(why) => ("Failed", why.as_str()),
    };
    let e = i.std_value("proc.Error", variant, vec![Value::string(field)])?;
    Ok(i.result(Err(e)))
}

/// `Err(stream.Failed(reason))` from `Console.read_line` (ruling #867).
fn read_line_failed(i: &Interp<'_>, reason: &str) -> Eval<Value> {
    let e = crate::natives::stream::error(i, "Failed", vec![Value::string(reason)])?;
    Ok(i.result(Err(e)))
}

/// The process's environment variable `name` (design 586): `None` when it
/// is not set, or when no variable can have that name. A value that is not
/// UTF-8 stops the run (decision AR-9).
fn host_env(name: &str, loc: Loc) -> Eval<Option<String>> {
    match crate::host::env_var(name) {
        None => Ok(None),
        Some(Ok(s)) => Ok(Some(s)),
        Some(Err(())) => fail(
            Stop::Host(format!("environment variable `{name}` is not UTF-8")),
            loc,
        ),
    }
}

/// The `env.Os` and `env.Arch` variant names of a host whose OS and
/// architecture Rust names `os` and `arch`; for a host they do not name,
/// the not-built report (decision AR-16).
fn platform_names(os: &str, arch: &str) -> Result<(&'static str, &'static str), String> {
    let os_name = match os {
        "linux" => Some("Linux"),
        "macos" => Some("MacOs"),
        "windows" => Some("Windows"),
        _ => None,
    };
    let arch_name = match arch {
        "x86_64" => Some("X64"),
        "aarch64" => Some("Arm64"),
        _ => None,
    };
    match (os_name, arch_name) {
        (Some(o), Some(a)) => Ok((o, a)),
        _ => Err(format!(
            "not built yet in the bootstrap interpreter: `Env.platform` on a {os} {arch} host, which `env.Os` and `env.Arch` do not name (decision AR-16)"
        )),
    }
}

impl Interp<'_> {
    /// `within` and `shielded` (DOC-SPEC 11): runs `body` in scope
    /// `child`; `TimedOut` when the scope's deadline passed or it was
    /// cancelled before the body returned, its value discarded (IMP-18).
    pub(crate) fn timed(&mut self, child: u32, body: &Value, loc: Loc) -> Eval<Value> {
        let v = self.in_scope(child, |i| {
            i.call_value(
                body,
                vec![Cap::of_in(CapKind::Io, child, i.world.current.clone())],
                loc,
            )
        });
        let timed = self.prog().prelude.timed;
        // A busy body under the real `Io` may outlast its deadline with
        // no I/O point after it (IMP-18).
        self.world.sync();
        let passed = self
            .world
            .deadline(child)
            .is_some_and(|d| d <= self.world.now);
        // No capability of the scope outlives the body.
        let scope = self.world.scopes.remove(child);
        let out = passed || scope.is_some_and(|s| s.cancelled);
        let v = v?;
        Ok(if out {
            drop(v);
            Value::data(timed, Some(1), Vec::new())
        } else {
            Value::data(timed, Some(0), vec![v])
        })
    }

    /// Runs `f` with `scope` as the running scope, and restores the outer
    /// one on every path.
    pub(crate) fn in_scope(
        &mut self,
        scope: u32,
        f: impl FnOnce(&mut Self) -> Eval<Value>,
    ) -> Eval<Value> {
        let outer = std::mem::replace(&mut self.scope, scope);
        let r = f(self);
        self.scope = outer;
        r
    }

    /// `io.isolate(body)` (DOC-SPEC 9): runs `body` in scope `child` and
    /// turns a trap into `Err(Trap)`. Any other stop still ends the test
    /// (decision SM-11).
    fn isolate(&mut self, body: &Value, child: u32, loc: Loc) -> Eval<Value> {
        let ran = self.in_scope(child, |i| {
            i.call_value(
                body,
                vec![Cap::of_in(CapKind::Io, child, i.world.current.clone())],
                loc,
            )
        });
        self.world.scopes.remove(child);
        match ran {
            Ok(v) => Ok(self.result(Ok(v))),
            Err(Flow::Fail(f)) => {
                let Stop::Trap(kind, message) = &f.stop else {
                    return Err(Flow::Fail(f));
                };
                let place = f.place(self.prog(), loc);
                let t = self.trap_value(kind, message, &place)?;
                Ok(self.result(Err(t)))
            }
            Err(other) => Err(other),
        }
    }

    /// The `env.Platform` the world reports: Linux on X64 unless a test
    /// set one (DOC-SPEC 13 "Platform."); the host's under the real `Io`,
    /// and a host the types do not name is not built (design 586).
    fn platform(&mut self, loc: Loc) -> Eval<Value> {
        if let Some(p) = &self.world.platform {
            return Ok(p.clone());
        }
        let (os, arch) = if self.world.real.is_some() {
            let (os, arch) = crate::host::platform();
            match platform_names(os, arch) {
                Ok(names) => names,
                Err(what) => return fail(Stop::Unsupported(what), loc),
            }
        } else {
            ("Linux", "X64")
        };
        let os = self.std_value("env.Os", os, Vec::new())?;
        let arch = self.std_value("env.Arch", arch, Vec::new())?;
        let p = self.std_value("env.Platform", "", vec![os, arch])?;
        self.world.platform = Some(p.clone());
        Ok(p)
    }
}

impl World {
    /// Puts a file at canonical path `p`, making its parent directories;
    /// refused, with the reason, where a parent is a file or `p` is a
    /// directory.
    pub(crate) fn put_file(&mut self, p: &str, data: Arc<[u8]>) -> Result<(), &'static str> {
        if p.is_empty() || matches!(self.files.get(p), Some(world::Node::Dir { .. })) {
            return Err("is a directory");
        }
        let mut dir = world::parent(p);
        let mut dirs = Vec::new();
        while !dir.is_empty() {
            if matches!(self.files.get(dir), Some(world::Node::File { .. })) {
                return Err("is under a file");
            }
            dirs.push(dir.to_string());
            dir = world::parent(dir);
        }
        let now = self.now;
        for d in dirs {
            self.files
                .entry(d)
                .or_insert(world::Node::Dir { modified: now });
        }
        self.files.insert(
            p.to_string(),
            world::Node::File {
                data,
                modified: now,
            },
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::platform_names;

    #[test]
    fn a_host_the_platform_types_name_maps_to_their_variants() {
        assert_eq!(platform_names("macos", "aarch64"), Ok(("MacOs", "Arm64")));
        assert_eq!(platform_names("linux", "x86_64"), Ok(("Linux", "X64")));
    }

    #[test]
    fn a_host_outside_os_or_arch_is_not_built() {
        for (os, arch) in [
            ("freebsd", "x86_64"),
            ("linux", "riscv64"),
            ("freebsd", "riscv64"),
        ] {
            let what = platform_names(os, arch).unwrap_err();
            assert!(what.starts_with("not built yet"), "{what}");
            assert!(what.contains(&format!("{os} {arch} host")), "{what}");
            assert!(what.contains("(decision AR-16)"), "{what}");
        }
    }
}
