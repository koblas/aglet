//! Task groups, tasks and the switch points (DOC-SPEC 11; DOC-SPEC 15
//! rows Task group and Trap; design 711), each a call into `agl-rt`'s
//! scheduler. A capability is a pointer to its scope; a `Group` and a
//! `Task<T>` are pointers to their runtime records.
//!
//! `io.group(body)` is a catch point (GT-13): the body is `invoke`d, and
//! normal or caught, `agl_rt_group_end` ends the group (rules 4 and 5);
//! then the body's value is returned, the body's trap raised again, or the
//! first task trap raised (TK-7). Each spawn site has an entry function
//! `@task<k>`, the catch point of the tasks it starts: it calls the
//! closure with the task's `Io`, stores its value in the task's slot and
//! releases the closure.

use super::helper::Helper;
use super::{Fn, R, V, closure::FN_LTY, no};
use agl_ir::{Expr, Loc, ValTy};
use std::fmt::Write as _;

/// The most passes a loop makes between two loads of the preemption
/// flag (GT-3).
pub(super) const STRIP: i128 = 4096;

impl Fn<'_, '_> {
    /// Opens the preemption check of a loop whose body is `body` (GT-3,
    /// DOC-SPEC 15 row Loop): a pass counter, zeroed here, before the loop.
    /// `None`, no check, where the body has a switch point or `small`
    /// says the range proves at most [`STRIP`] passes.
    pub(super) fn strip_open(&mut self, body: &Expr, small: bool) -> Option<String> {
        if small || self.switches(body) {
            return None;
        }
        let k = self.alloca("i32");
        self.line(&format!("store i32 0, ptr {k}"));
        Some(k)
    }

    /// One pass of a loop [`Fn::strip_open`] opened: every [`STRIP`]th
    /// loads the running task's flag and yields when it is set.
    pub(super) fn strip(&mut self, k: Option<&str>) {
        let Some(k) = k else {
            return;
        };
        let (c, n, full, r) = (self.t(), self.t(), self.t(), self.t());
        self.line(&format!("{c} = load i32, ptr {k}"));
        self.line(&format!("{n} = add i32 {c}, 1"));
        self.line(&format!("{full} = icmp uge i32 {n}, {STRIP}"));
        self.line(&format!("{r} = select i1 {full}, i32 0, i32 {n}"));
        self.line(&format!("store i32 {r}, ptr {k}"));
        let (chk, yld, go) = (
            self.label("strip"),
            self.label("preempt"),
            self.label("stripped"),
        );
        self.line(&format!("br i1 {full}, label %{chk}, label %{go}"));
        self.start(&chk);
        let (f, set) = (self.t(), self.t());
        self.line(&format!(
            "{f} = load atomic i8, ptr @agl_rt_preempt_flag monotonic, align 1"
        ));
        self.line(&format!("{set} = icmp ne i8 {f}, 0"));
        self.line(&format!("br i1 {set}, label %{yld}, label %{go}"));
        self.start(&yld);
        self.line("call void @agl_rt_preempt()");
        self.br(&go);
        self.start(&go);
    }

    /// Whether `body` holds a switch point (TK-3) outside a closure: a
    /// `Console` call, `checkpoint`, `sleep`, `join`, a group, `send`,
    /// `recv` or `select`.
    pub(super) fn switches(&self, body: &Expr) -> bool {
        let mut todo = vec![body];
        while let Some(e) = todo.pop() {
            if matches!(e, Expr::Select { .. }) {
                return true;
            }
            if let Expr::Std { op, .. } = e
                && let Some(r) = self.m.prog.std.get(*op as usize)
                && matches!(
                    (r.owner.as_str(), r.name.as_str()),
                    ("Console", _)
                        | ("Io", "checkpoint" | "group")
                        | ("Clock", "sleep")
                        | ("Task", "join")
                        | ("Sender", "send")
                        | ("Receiver", "recv")
                )
            {
                return true;
            }
            crate::own::children(e, &mut todo);
        }
        false
    }

    /// `owner.name` of `Io`, `Group` or `Task` on the evaluated arguments
    /// `vals`, receiver first.
    pub(super) fn task_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let (Some(recv), rest) = (vals.first(), vals.get(1..).unwrap_or_default()) else {
            return refuse();
        };
        match (owner, name, rest) {
            ("Io", "group", [body]) => self.group(recv, body, loc),
            ("Io", "checkpoint", []) => {
                let c = self.t();
                self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", recv.op));
                self.io_result(&c)
            }
            ("Group", "spawn", [body]) => self.spawn(recv, body, loc),
            ("Task", "join", []) => self.join(recv, loc),
            ("Task", "cancel", []) => {
                self.line(&format!("call void @agl_rt_cancel(ptr {})", recv.op));
                Ok(V::unit())
            }
            _ => refuse(),
        }
    }

    /// The `Result<(), Cancelled>` of a switch point: `Err(Cancelled)`
    /// when `cancelled` (an `i1`) is true.
    pub(super) fn io_result(&mut self, cancelled: &str) -> R<V> {
        let ok = self.io_ok()?;
        let cty = ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        };
        let c = self.build(&cty, Some(0), &[])?;
        let err = self.build(&ok.ty, Some(1), &[c])?;
        let l = self.lty(&ok.ty)?;
        let r = self.t();
        self.line(&format!(
            "{r} = select i1 {cancelled}, {l} {}, {l} {}",
            err.op, ok.op
        ));
        Ok(V { op: r, ty: ok.ty })
    }

    /// `io.group(body)` through `io`'s scope, at `loc`.
    fn group(&mut self, io: &V, body: &V, loc: Loc) -> R<V> {
        let ValTy::Fn(ps, ret) = &body.ty else {
            return no("`Io.group` of this value", Some(loc));
        };
        if ps.len() != 1 {
            return no("`Io.group` of this value", Some(loc));
        }
        let ret = (**ret).clone();
        let rl = self.lty(&ret)?;
        let at = self.m.loc(loc).to_string();
        self.push(&at)?;
        let g = self.t();
        self.line(&format!(
            "{g} = call ptr @agl_rt_group_open(ptr {}, i32 {at})",
            io.op
        ));
        let depth = self.t();
        self.line(&format!("{depth} = call i64 @agl_rt_depth()"));
        let (fp, env) = (self.t(), self.t());
        self.line(&format!("{fp} = extractvalue {FN_LTY} {}, 0", body.op));
        self.line(&format!("{env} = extractvalue {FN_LTY} {}, 1", body.op));
        let (back, caught, again, ended, failed, done) = (
            self.label("grouped"),
            self.label("groupcaught"),
            self.label("groupraise"),
            self.label("groupended"),
            self.label("taskfailed"),
            self.label("groupdone"),
        );
        let v = self.t();
        self.line(&format!(
            "{v} = invoke {rl} {fp}(ptr {env}, i32 {at}, ptr {g}) to label %{back} unwind label %{caught}"
        ));
        self.eh = true;
        // The body trapped: its frames are gone (they released what they
        // held); the group is cancelled and waited for, then the trap
        // goes on (rule 5).
        self.start(&caught);
        let lp = self.t();
        self.line(&format!("{lp} = landingpad {{ ptr, i32 }} catch ptr null"));
        self.line(&format!("call void @agl_rt_set_depth(i64 {depth})"));
        self.line("call void @agl_rt_pop()");
        self.line(&format!("call i1 @agl_rt_group_end(ptr {g}, i32 1)"));
        self.br(&again);
        self.start(&again);
        self.raise()?;
        self.start(&back);
        self.line("call void @agl_rt_pop()");
        let st = self.t();
        self.line(&format!("{st} = call i1 @agl_rt_group_end(ptr {g}, i32 0)"));
        self.line(&format!("br i1 {st}, label %{failed}, label %{ended}"));
        // A task trapped (TK-7): the body's value goes, the trap goes on.
        self.start(&failed);
        let value = V {
            op: v.clone(),
            ty: ret.clone(),
        };
        if !matches!(ret, ValTy::Never) {
            self.release(&value)?;
        }
        self.br(&again);
        self.start(&ended);
        self.br(&done);
        self.start(&done);
        if matches!(ret, ValTy::Never) {
            self.line("unreachable");
            self.dead();
            return Ok(V::never());
        }
        Ok(value)
    }

    /// `g.spawn(body)` at `loc`: the task takes an owner of `body`.
    fn spawn(&mut self, g: &V, body: &V, loc: Loc) -> R<V> {
        let ValTy::Fn(ps, ret) = &body.ty else {
            return no("`Group.spawn` of this value", Some(loc));
        };
        if ps.len() != 1 || matches!(**ret, ValTy::Never) {
            return no("`Group.spawn` of this value", Some(loc));
        }
        let ret = (**ret).clone();
        let rl = self.lty(&ret)?;
        let at = self.m.loc(loc).to_string();
        let k = self.m.spawns;
        self.m.spawns += 1;
        let _ = write!(
            self.m.out,
            "define i32 @task{k}(ptr %t, ptr %f, ptr %env, ptr %slot) #0 personality ptr @agl_rt_personality {{\nentry:\n  %deep = call i1 @agl_rt_push(i32 {at})\n  br i1 %deep, label %trapped, label %go\ngo:\n  %v = invoke {rl} %f(ptr %env, i32 {at}, ptr %t) to label %ok unwind label %caught\nok:\n  call void @agl_rt_pop()\n  store {rl} %v, ptr %slot\n  call void @agl_rt_release_env(ptr %env)\n  ret i32 0\ncaught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  br label %trapped\ntrapped:\n  call void @agl_rt_release_env(ptr %env)\n  ret i32 1\n}}\n\n"
        );
        self.retain(body)?;
        let drop = if self.m.counted(&ret) {
            self.m.helper(Helper::Release, &ret)
        } else {
            "null".into()
        };
        let (sz, n) = (self.t(), self.t());
        self.line(&format!("{sz} = getelementptr {rl}, ptr null, i32 1"));
        self.line(&format!("{n} = ptrtoint ptr {sz} to i64"));
        let (fp, env) = (self.t(), self.t());
        self.line(&format!("{fp} = extractvalue {FN_LTY} {}, 0", body.op));
        self.line(&format!("{env} = extractvalue {FN_LTY} {}, 1", body.op));
        let t = self.t();
        self.line(&format!(
            "{t} = call ptr @agl_rt_spawn(ptr {}, ptr @task{k}, ptr {fp}, ptr {env}, i64 {n}, ptr {drop}, i32 {at})",
            g.op
        ));
        let bad = self.t();
        self.line(&format!("{bad} = icmp eq ptr {t}, null"));
        let (oom, ok) = (self.label("nospawn"), self.label("spawned"));
        self.line(&format!("br i1 {bad}, label %{oom}, label %{ok}"));
        // The runtime wrote the `OutOfMemory` report; the task never
        // took its owner of the closure.
        self.start(&oom);
        self.release(body)?;
        self.raise()?;
        self.start(&ok);
        Ok(V {
            op: t,
            ty: ValTy::Task(Box::new(ret)),
        })
    }

    /// `task.join()`: the task's value, or its trap raised here (TK-6).
    fn join(&mut self, task: &V, loc: Loc) -> R<V> {
        let ValTy::Task(t) = &task.ty else {
            return no("`Task.join` of this value", Some(loc));
        };
        let t = (**t).clone();
        let out = self.alloca(&self.lty(&t)?);
        let at = self.m.loc(loc);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_join(ptr {}, ptr {out}, i32 {at})",
            task.op
        ));
        let bad = self.t();
        self.line(&format!("{bad} = icmp ne i32 {st}, 0"));
        let (raise, ok) = (self.label("jointrap"), self.label("joined"));
        self.line(&format!("br i1 {bad}, label %{raise}, label %{ok}"));
        self.start(&raise);
        self.raise()?;
        self.start(&ok);
        self.load(t, &out)
    }
}
