//! `Io`'s scopes and the capabilities with no module of their own:
//! `Console`, `Env`, `Rand`, `Log`, `Proc`, and the `std.testing` controls
//! of the simulated world (DOC-SPEC 8, 11, 13; design note 037).

use super::{Entry, arg, cap, int, list, scope, text};
use crate::eval::{Eval, Flow, Interp, Stop, fail, trap};
use crate::value::{Cap, CapKind, Value};
use crate::world::{self, World};
use agl_ir::Loc;
use std::rc::Rc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Io"], "checkpoint", |i, _, a, _| {
        let s = scope(a, 0)?;
        let live = !i.world.blocked(s);
        Ok(i.unit_or_cancelled(live))
    }),
    Entry(&["Io"], "within", |i, _, a, loc| {
        let parent = scope(a, 0)?;
        let limit = super::time::span(a, 1)?;
        let body = arg(a, 2)?.clone();
        let child = i.world.child(parent, Some(limit));
        let v = i.call_value(&body, vec![Cap::of(CapKind::Io, child)], loc)?;
        let timed = i.prog().prelude.timed;
        let out = i.world.deadline(child).is_some_and(|d| d <= i.world.now)
            || i.world
                .scopes
                .get(child as usize)
                .is_some_and(|s| s.cancelled);
        Ok(if out {
            drop(v);
            Value::data(timed, Some(1), Vec::new())
        } else {
            Value::data(timed, Some(0), vec![v])
        })
    }),
    Entry(&["Io"], "isolate", |i, _, a, loc| {
        let parent = scope(a, 0)?;
        let body = arg(a, 1)?.clone();
        let child = i.world.child(parent, None);
        i.isolate(&body, child, loc)
    }),
    Entry(&["Console"], "print", |i, _, a, _| {
        let line = text(a, 1)?.str().to_string();
        let live = !i.world.blocked(scope(a, 0)?);
        if live {
            i.world.printed.push(line);
        }
        Ok(i.unit_or_cancelled(live))
    }),
    Entry(&["Console"], "read_line", |i, _, a, _| {
        if i.world.blocked(scope(a, 0)?) {
            return Ok(i.cancelled());
        }
        let line = i.world.stdin.pop_front().map(|l| Value::string(&l));
        let v = i.option(line);
        Ok(i.result(Ok(v)))
    }),
    Entry(&["Env"], "get", |i, _, a, _| {
        let v = i.world.env.get(text(a, 1)?.str()).map(|s| Value::string(s));
        Ok(i.option(v))
    }),
    Entry(&["Env"], "platform", |i, _, _, _| i.platform()),
    Entry(&["Rand"], "int", |i, _, a, loc| {
        let (low, _) = int(a, 1)?;
        let (high, _) = int(a, 2)?;
        match i.world.rand.int(low, high) {
            Some(n) => Ok(Value::Int(n, agl_ir::IntTy::Int)),
            // DOC-SPEC 13 writes `requires low <= high` (decision SM-15).
            None => trap(
                "Contract",
                format!("`low <= high` is false; low = {low}, high = {high}"),
                loc,
            ),
        }
    }),
    Entry(&["Rand"], "float", |i, _, _, _| {
        Ok(Value::Float(i.world.rand.float(), agl_ir::FloatTy::Float))
    }),
    Entry(&["Rand"], "bytes", |i, _, a, loc| {
        let n = super::size(i, a, 1, 1, loc)?;
        Ok(Value::Bytes(crate::value::Text::new(i.world.rand.bytes(n))))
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
    Entry(&["Proc"], "run", |i, _, a, loc| {
        if i.world.blocked(scope(a, 0)?) {
            return Ok(i.cancelled());
        }
        // A program `testing.program` scripted runs its handler on the
        // arguments and stdin; any other is not found (DOC-SPEC 13).
        let name = text(a, 1)?.clone();
        let Some(handler) = i.world.programs.get(name.str()).cloned() else {
            let e = i.std_value("proc.Error", "NotFound", vec![Value::Str(name)])?;
            return Ok(i.result(Err(e)));
        };
        let out = i.call_value(&handler, vec![arg(a, 2)?.clone(), arg(a, 3)?.clone()], loc)?;
        Ok(i.result(Ok(out)))
    }),
    Entry(&["testing"], "file", |i, _, a, loc| {
        let path = text(a, 1)?.str().to_string();
        let content: Rc<[u8]> = Rc::from(text(a, 2)?.bytes());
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
                Value::Str(t) => i.world.stdin.push_back(t.str().to_string()),
                _ => return super::wrong(),
            }
        }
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
    json_str(level, &mut out);
    out.push_str(",\"message\":");
    json_str(text(a, 1)?.str(), &mut out);
    if fields {
        for f in list(a, 2)?.iter() {
            let Value::Tuple(kv) = f else {
                return super::wrong();
            };
            let (Some(Value::Str(k)), Some(Value::Str(v))) = (kv.first(), kv.get(1)) else {
                return super::wrong();
            };
            out.push(',');
            json_str(k.str(), &mut out);
            out.push(':');
            json_str(v.str(), &mut out);
        }
    }
    out.push('}');
    i.world.log.push(out);
    Ok(Value::Unit)
}

/// Appends `s` as a JSON string.
fn json_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

impl Interp<'_> {
    /// `io.isolate(body)` (DOC-SPEC 9): runs `body` in scope `child` and
    /// turns a trap into `Err(Trap)`. Any other stop still ends the test
    /// (decision SM-11).
    fn isolate(&mut self, body: &Value, child: u32, loc: Loc) -> Eval<Value> {
        match self.call_value(body, vec![Cap::of(CapKind::Io, child)], loc) {
            Ok(v) => Ok(self.result(Ok(v))),
            Err(Flow::Fail(f)) => {
                let Stop::Trap(kind, message) = f.stop else {
                    return Err(Flow::Fail(f));
                };
                let at = f.loc.unwrap_or(loc);
                let t = self.trap_value(kind, &message, at)?;
                Ok(self.result(Err(t)))
            }
            Err(other) => Err(other),
        }
    }

    /// The `env.Platform` the world reports: Linux on X64 unless a test
    /// set one (DOC-SPEC 13 "Platform.").
    fn platform(&mut self) -> Eval<Value> {
        if let Some(p) = &self.world.platform {
            return Ok(p.clone());
        }
        let os = self.std_value("env.Os", "Linux", Vec::new())?;
        let arch = self.std_value("env.Arch", "X64", Vec::new())?;
        let p = self.std_value("env.Platform", "", vec![os, arch])?;
        self.world.platform = Some(p.clone());
        Ok(p)
    }
}

impl World {
    /// Puts a file at canonical path `p`, making its parent directories;
    /// refused, with the reason, where a parent is a file or `p` is a
    /// directory.
    pub(crate) fn put_file(&mut self, p: &str, data: Rc<[u8]>) -> Result<(), &'static str> {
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
