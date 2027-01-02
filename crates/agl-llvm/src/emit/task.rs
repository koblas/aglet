//! Task groups, tasks and the switch points (DOC-SPEC 11; DOC-SPEC 15
//! rows Task group and Trap; design 711), each a call into `agl-rt`'s
//! scheduler. A capability is a pointer to its scope; a `Group` and a
//! `Task<T>` are pointers to their runtime records. A `Task` is counted:
//! once no binding or environment holds it, what the task leaves goes as
//! it ends (design 926, Part E).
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

/// The most passes a loop makes between two loads of the preemption flag
/// (GT-3, BK-122).
pub(super) const STRIP: i128 = 4096;

/// As [`STRIP`], of a loop whose passes call a function, which may take
/// longer than the plain code of a pass.
pub(super) const CALL_STRIP: i128 = 256;

/// As [`STRIP`], of a loop whose passes may each take long: it asks at
/// every one.
pub(super) const COSTLY_STRIP: i128 = 1;

/// What a loop adds to the program's count as it begins, unless its range
/// shows how many passes it has at most.
pub(super) const ENTRY: u32 = 64;

/// The items a `Seq` adapter leaves out in one `next` before it adds
/// [`SKIP_ADDS`] to the program's count. Fewer go uncounted, as the loop
/// that drives the `Seq` counts the `next` itself.
pub(super) const SKIP_STRIP: i128 = 16;

/// What [`SKIP_STRIP`] items add, so that [`CALL_STRIP`] of them make the
/// program ask.
pub(super) const SKIP_ADDS: u32 = 256;

/// `@agl_ask` loads the preemption flag and calls the runtime when it is
/// set. `@agl_entered(n)` counts a loop of about `n` passes, and asks at
/// each [`STRIP`] of them: a loop counts its own passes from zero, so only
/// this one count of the task, in its head, finds the time that many short
/// loops take.
pub(super) const ENTERED: &str = "\
define internal void @agl_ask() alwaysinline #0 {
entry:
  %f = load atomic i8, ptr @agl_rt_preempt_flag monotonic, align 1
  %set = icmp ne i8 %f, 0
  br i1 %set, label %preempt, label %go
preempt:
  call void @agl_rt_preempt()
  br label %go
go:
  ret void
}

define internal void @agl_entered(i32 %n) alwaysinline #0 {
entry:
  %h = call ptr @agl_head()
  %cp = getelementptr i8, ptr %h, i64 -31
  %c = load i32, ptr %cp, !nosanitize !{}
  %s = add i32 %c, %n
  store i32 %s, ptr %cp, !nosanitize !{}
  %full = icmp uge i32 %s, 4096
  br i1 %full, label %strip, label %go
strip:
  store i32 0, ptr %cp, !nosanitize !{}
  call void @agl_ask()
  br label %go
go:
  ret void
}

";

/// [`ENTERED`] of a program that gives up items ([`Module::gives_up`]): both
/// say whether the caller is to raise, as the item of a `par_map` that it is
/// part of is given up (design 997, choice 7). Where the caller does not look
/// at the answer the runtime sees to it that the next to count asks again.
pub(super) const GIVES_UP: &str = "\
define internal i1 @agl_ask() alwaysinline #0 {
entry:
  %f = load atomic i8, ptr @agl_rt_preempt_flag monotonic, align 1
  %set = icmp ne i8 %f, 0
  br i1 %set, label %preempt, label %go
preempt:
  %up = call zeroext i1 @agl_rt_preempt()
  ret i1 %up
go:
  ret i1 false
}

define internal i1 @agl_entered(i32 %n) alwaysinline #0 {
entry:
  %h = call ptr @agl_head()
  %cp = getelementptr i8, ptr %h, i64 -31
  %c = load i32, ptr %cp, !nosanitize !{}
  %s = add i32 %c, %n
  store i32 %s, ptr %cp, !nosanitize !{}
  %full = icmp uge i32 %s, 4096
  br i1 %full, label %strip, label %go
strip:
  store i32 0, ptr %cp, !nosanitize !{}
  %up = call i1 @agl_ask()
  ret i1 %up
go:
  ret i1 false
}

";

/// What is known of a loop's passes before it runs ([`Fn::loop_open`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Passes {
    /// Nothing.
    Any,
    /// The range has this many at most, [`STRIP`] or fewer.
    AtMost(u32),
    /// Each begins with a call, the step of a `Seq`.
    Stepped,
    /// Each begins with a switch point.
    Switched,
}

/// A runtime scope record (`agl-rt` `sched.rs` `Scope`), as the frame of
/// a `within`, `shielded` or `isolate` call holds it: 24 bytes, 8-aligned.
const SCOPE_LTY: &str = "{ ptr, i64, i64 }";

/// What a loop does as each pass starts ([`Fn::loop_open`]).
pub(super) struct Pass {
    /// The preemption check, where the passes have one.
    strip: Option<Strip>,
    /// The views the loop found, where a pass can make one.
    views: Option<String>,
}

/// The preemption check in the passes of a loop ([`Fn::strip_open`]).
pub(super) struct Strip {
    /// The slot that counts the passes since the last check.
    passed: String,
    /// The passes between two checks.
    len: i128,
}

/// How long one pass of a loop may take, as far as its code shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cost {
    /// A few operations.
    Plain,
    /// It calls a function, whose cost is not looked at.
    Calls,
    /// It calls a std member whose cost grows with the size of a value.
    Costly,
}

/// The cost of a call of std member `owner.name`, the functions it takes
/// left out. A member not listed is [`Cost::Costly`], so that a new one
/// errs on the side of a check too many. `String.len` is not listed: it
/// counts scalar values (DOC-SPEC 13).
fn member_cost(owner: &str, name: &str) -> Cost {
    if switches(owner, name) {
        return Cost::Plain;
    }
    match (owner.trim_end_matches(|c: char| c.is_ascii_digit()), name) {
        ("Char", _) if !matches!(name, "upper" | "lower") => Cost::Plain,
        // Of every width: `Int8`, `UInt64`, `Float32`.
        ("Int" | "UInt" | "Float", _) if name != "parse" => Cost::Plain,
        ("Instant", "plus" | "minus" | "since")
        | ("Duration" | "math", _)
        | ("time", "ns" | "us" | "ms" | "seconds" | "minutes" | "hours")
        | ("Clock" | "Io", "now")
        | ("Io", "elapsed")
        | ("Ordering", "reverse")
        | ("Option", "is_some" | "is_none" | "or" | "ok_or")
        | ("Result", "is_ok" | "is_err" | "or" | "ok")
        | ("List", "len" | "is_empty" | "get" | "first" | "last" | "push" | "pop" | "replace")
        | ("String", "is_empty" | "to_bytes")
        | ("Bytes", "len" | "get" | "slice" | "empty")
        | ("Map" | "Set" | "SortedMap" | "SortedSet" | "Heap" | "Lru", "len" | "is_empty")
        | ("SortedMap" | "SortedSet", "first" | "last")
        | ("Heap", "peek")
        | (
            "Slots",
            "len" | "is_empty" | "get" | "has" | "insert" | "replace" | "remove" | "empty",
        )
        | (
            "Deque",
            "len" | "is_empty" | "first" | "last" | "push_front" | "push_back" | "pop_front"
            | "pop_back" | "empty",
        )
        | ("Seeded", "int" | "float" | "bool")
        | ("Io", "in" | "scope")
        | ("Group", "spawn" | "lines" | "chunks")
        | ("Task", "cancel")
        | ("Sender", "close")
        | ("task", "channel" | "locked")
        | ("stream", "memory")
        | ("Reader" | "Writer", "over" | "sized")
        | ("Locked", "read") => Cost::Plain,
        // These call the function they are given, or hash or compare keys.
        ("Option" | "Result", "map" | "and_then" | "map_err")
        | ("Locked", "with")
        | ("List" | "Map" | "SortedMap" | "Lru" | "Slots", "update")
        | (
            "Map" | "Set" | "SortedMap" | "SortedSet" | "Lru",
            "get" | "has" | "insert" | "remove",
        )
        | ("Lru", "peek")
        | ("Map" | "Set" | "Heap", "pop")
        | ("Heap", "push") => Cost::Calls,
        _ => Cost::Costly,
    }
}

/// Whether a call of std member `owner.name` is a switch point (TK-3):
/// `Console`'s `print` and `read_line`, a compiled `Fs` call, `checkpoint`, `sleep`, `join`, a
/// group, `send`, `recv`, `Proc.run`, `listen`, `connect`, `accept`,
/// `net.serve` or `http`'s `serve`, `get` and `send`.
fn switches(owner: &str, name: &str) -> bool {
    (owner == "Fs" && super::fs::is_member(name))
        || matches!(
            (owner, name),
            ("Console", "print" | "read_line")
                | ("Io", "checkpoint" | "group")
                | ("Clock", "sleep")
                | ("Task", "join")
                | ("Sender", "send")
                | ("Receiver", "recv")
                | ("Proc", "run")
                | ("Net", "listen" | "connect")
                | ("Listener", "accept")
                | ("net", "serve")
                | ("http", "serve" | "get" | "send")
        )
}

impl Pass {
    /// Takes over the loop's check, to be asked each time so many passes are
    /// done; `None` where each pass has to ask, or none does.
    pub(super) fn take_strip(&mut self) -> Option<i128> {
        self.strip.take_if(|s| s.len > COSTLY_STRIP).map(|s| s.len)
    }
}

impl Fn<'_, '_> {
    /// Opens a loop whose body is `body`, and whose every pass evaluates
    /// `head` first, just before it.
    ///
    /// The preemption check (GT-3, DOC-SPEC 15 row Loop) is as often as
    /// what a pass costs asks for. A switch point in the body leaves it, as
    /// a pass may go past it. A short range of plain code has no check in
    /// its passes, which stay free to vectorize, and counts them here.
    ///
    /// Only the count of a short range may raise ([`Fn::asked`]), as the
    /// caller may already own what no landing pad knows of.
    pub(super) fn loop_open(
        &mut self,
        head: Option<&Expr>,
        body: &Expr,
        passes: Passes,
    ) -> R<Pass> {
        let views = self
            .makes_views(head.into_iter().chain([body]))
            .then(|| self.mark_views());
        let cost = self.pass_cost(head.into_iter().chain([body]));
        let strip = match (passes, cost) {
            (Passes::Switched, _) => None,
            (_, Cost::Costly) => Some(self.strip_open(COSTLY_STRIP)),
            (Passes::Stepped, _) | (_, Cost::Calls) => Some(self.strip_open(CALL_STRIP)),
            (Passes::AtMost(n), Cost::Plain) => {
                if n > 0 {
                    self.asked(&format!("@agl_entered(i32 {n})"))?;
                }
                None
            }
            (Passes::Any, Cost::Plain) => Some(self.strip_open(STRIP)),
        };
        Ok(Pass { strip, views })
    }

    /// The start of one pass: the views of the one before go, and the
    /// preemption check counts it.
    pub(super) fn pass(&mut self, p: &Pass) -> R<()> {
        self.free_views(p.views.as_deref());
        match &p.strip {
            Some(s) => self.strip_pass(s),
            None => Ok(()),
        }
    }

    /// Before a loop: its preemption check, one each `len` passes. It does
    /// not raise ([`Fn::loop_open`]).
    pub(super) fn strip_open(&mut self, len: i128) -> Strip {
        self.line(&format!(
            "call {} @agl_entered(i32 {ENTRY})",
            self.m.ask_lty()
        ));
        self.strip_local(len)
    }

    /// As [`Fn::strip_open`], adding nothing to the program's count.
    pub(super) fn strip_local(&mut self, len: i128) -> Strip {
        let passed = self.alloca("i32");
        self.line(&format!("store i32 0, ptr {passed}"));
        Strip { passed, len }
    }

    /// In each pass of the loop: counts it, and asks at the end of a strip.
    /// As the pass may end in a raise there, a landing pad has to know what
    /// the function owns ([`Fn::call_eh`]).
    pub(super) fn strip_pass(&mut self, s: &Strip) -> R<()> {
        self.strip_end(s, |me| me.asked("@agl_ask()"))
    }

    /// As [`Fn::strip_pass`], but adds `n` to the program's count at the end
    /// of a strip.
    pub(super) fn strip_add(&mut self, s: &Strip, n: u32) -> R<()> {
        self.strip_end(s, |me| me.asked(&format!("@agl_entered(i32 {n})")))
    }

    /// As [`Fn::strip_pass`], where the function owns what no landing pad
    /// knows of: it does not raise.
    pub(super) fn strip_quiet(&mut self, s: &Strip) -> R<()> {
        self.strip_end(s, |me| {
            me.line(&format!("call {} @agl_ask()", me.m.ask_lty()));
            Ok(())
        })
    }

    /// Calls `ask`, one of [`ENTERED`], and raises when it says that the
    /// item being run is given up.
    pub(super) fn asked(&mut self, ask: &str) -> R<()> {
        if !self.m.gives_up() {
            self.line(&format!("call void {ask}"));
            return Ok(());
        }
        let (up, raise, on) = (self.t(), self.label("giveup"), self.label("goeson"));
        self.line(&format!("{up} = call i1 {ask}"));
        self.line(&format!("br i1 {up}, label %{raise}, label %{on}"));
        self.start(&raise);
        self.raise()?;
        self.start(&on);
        Ok(())
    }

    /// Counts a pass, and at the end of a strip starts the next with `then`.
    fn strip_end(&mut self, s: &Strip, then: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        let Strip { passed, len } = s;
        let (c, n, full) = (self.t(), self.t(), self.t());
        self.line(&format!("{c} = load i32, ptr {passed}"));
        self.line(&format!("{n} = add i32 {c}, 1"));
        self.line(&format!("{full} = icmp uge i32 {n}, {len}"));
        self.line(&format!("store i32 {n}, ptr {passed}"));
        let (ask, go) = (self.label("strip"), self.label("stripped"));
        self.line(&format!("br i1 {full}, label %{ask}, label %{go}"));
        self.start(&ask);
        self.line(&format!("store i32 0, ptr {passed}"));
        then(self)?;
        self.br(&go);
        self.start(&go);
        Ok(())
    }

    /// The cost of a pass that evaluates `parts`: the most of what is
    /// called in them. Making a function counts as a call: it is as a rule
    /// for what it is given to to call.
    fn pass_cost<'e>(&self, parts: impl Iterator<Item = &'e Expr>) -> Cost {
        let mut todo: Vec<&Expr> = parts.collect();
        let mut most = Cost::Plain;
        while let Some(e) = todo.pop() {
            most = most.max(match e {
                Expr::Std { op, .. } => (self.m.prog.std.get(*op as usize))
                    .map_or(Cost::Costly, |r| member_cost(&r.owner, &r.name)),
                Expr::Call { .. } | Expr::CallValue { .. } | Expr::Func(_) | Expr::Closure(_) => {
                    Cost::Calls
                }
                _ => Cost::Plain,
            });
            agl_ir::walk::children(e, &mut todo);
        }
        most
    }

    /// Whether `e` is a switch point, or `?` on one, so that evaluating it
    /// always reaches one: not whether it only holds one, on a branch say.
    pub(super) fn is_switch(&self, mut e: &Expr) -> bool {
        while let Expr::Try { value, .. } = e {
            e = value;
        }
        match e {
            Expr::Select { .. } => true,
            Expr::Std { op, .. } => {
                (self.m.prog.std.get(*op as usize)).is_some_and(|r| switches(&r.owner, &r.name))
            }
            _ => false,
        }
    }

    /// `owner.name` of `Io`, `Group` or `Task` on the evaluated arguments
    /// `vals`, receiver first; `stream` is the innermost package source
    /// of the reader `g.lines` or `g.chunks` pumps.
    pub(super) fn task_member(
        &mut self,
        owner: &str,
        name: &str,
        vals: &[V],
        loc: Loc,
        stream: Option<agl_ir::StreamImpl>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let (Some(recv), rest) = (vals.first(), vals.get(1..).unwrap_or_default()) else {
            return refuse();
        };
        match (owner, name, rest) {
            ("Io", "group", [body]) => self.group(recv, body, loc),
            ("Io", "within", [limit, body]) => self.timed(recv, limit, false, body, loc),
            ("Io", "shielded", [limit, body]) => self.timed(recv, limit, true, body, loc),
            ("Io", "isolate", [body]) => self.isolate(recv, body, loc),
            ("Io", "checkpoint", []) => {
                let c = self.t();
                self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", recv.op));
                self.io_result(&c)
            }
            // The operations lowering makes for capability types.
            ("Io", "in", [s]) => {
                let t = self.t();
                self.line(&format!(
                    "{t} = call ptr @agl_rt_part_in(ptr {}, ptr {})",
                    recv.op, s.op
                ));
                Ok(V {
                    op: t,
                    ty: ValTy::Io,
                })
            }
            // A compiled program has one world, so the first part's scope
            // is every part's.
            ("Io", "scope", _) => {
                let t = self.t();
                self.line(&format!("{t} = call ptr @agl_rt_scope_of(ptr {})", recv.op));
                Ok(V {
                    op: t,
                    ty: ValTy::Io,
                })
            }
            ("Io", "elapsed", []) => {
                let t = self.t();
                self.line(&format!("{t} = call i64 @agl_rt_elapsed()"));
                Ok(V {
                    op: t,
                    ty: ValTy::Duration,
                })
            }
            // The clock `io.clock.now()` reads (`emit/cap.rs`), real or virtual.
            ("Io", "now", []) => {
                let t = self.t();
                self.line(&format!("{t} = call i64 @agl_rt_clock_now()"));
                Ok(V {
                    op: t,
                    ty: ValTy::Instant,
                })
            }
            ("Group", "spawn", [body]) => self.spawn(recv, body, loc),
            ("Group", "lines", [reader]) => self.group_reader(recv, reader, None, loc, stream),
            ("Group", "chunks", [reader, max]) => {
                self.group_reader(recv, reader, Some(max), loc, stream)
            }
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

    /// The running task's shadow-stack depth, kept in a frame slot for a
    /// catch point's landing pad: clang `-O0` hands a pad a register
    /// value from before the `invoke` unreloaded, so it goes through
    /// memory, `volatile`.
    fn save_depth(&mut self) -> String {
        let (d, slot) = (self.t(), self.alloca("i64"));
        self.line(&format!("{d} = call i64 @agl_rt_depth()"));
        self.line(&format!("store volatile i64 {d}, ptr {slot}"));
        slot
    }

    /// Restores the depth [`Fn::save_depth`] kept in `slot`.
    fn restore_depth(&mut self, slot: &str) {
        let d = self.t();
        self.line(&format!("{d} = load volatile i64, ptr {slot}"));
        self.line(&format!("call void @agl_rt_set_depth(i64 {d})"));
    }

    /// Makes scope `s` the one the running task runs in, which a `join`
    /// waits through (BK-48), keeping the one it replaces in a frame slot,
    /// `volatile` as [`Fn::save_depth`]'s is, for [`Fn::leave_scope`].
    fn enter_scope(&mut self, s: &str) -> String {
        let (old, slot) = (self.t(), self.alloca("ptr"));
        self.line(&format!("{old} = call ptr @agl_rt_enter(ptr {s})"));
        self.line(&format!("store volatile ptr {old}, ptr {slot}"));
        slot
    }

    /// Restores the running scope [`Fn::enter_scope`] kept in `slot`.
    fn leave_scope(&mut self, slot: &str) {
        let old = self.t();
        self.line(&format!("{old} = load volatile ptr, ptr {slot}"));
        self.line(&format!("call void @agl_rt_leave(ptr {old})"));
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
        let depth = self.save_depth();
        let runs = self.enter_scope(&g);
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
        self.restore_depth(&depth);
        self.leave_scope(&runs);
        self.line("call void @agl_rt_pop()");
        self.line(&format!("call i1 @agl_rt_group_end(ptr {g}, i32 1)"));
        self.br(&again);
        self.start(&again);
        self.raise()?;
        self.start(&back);
        self.leave_scope(&runs);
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

    /// `io.within(limit, body)`, or `io.shielded(limit, body)` when
    /// `shield`, at `loc` (DOC-SPEC 11): the body runs in the current task
    /// with an `Io` of a scope in this frame; `TimedOut` when that scope's
    /// deadline passed or it was cancelled before the body returned, its
    /// value released (IMP-18). Neither is a switch point (TK-3); a trap
    /// unwinds through.
    fn timed(&mut self, io: &V, limit: &V, shield: bool, body: &V, loc: Loc) -> R<V> {
        let ValTy::Fn(ps, ret) = &body.ty else {
            return no("`Io.within` of this value", Some(loc));
        };
        let ([(_, pt)], ret) = (ps.as_slice(), (**ret).clone()) else {
            return no("`Io.within` of this value", Some(loc));
        };
        let pt = pt.clone();
        let s = self.alloca(SCOPE_LTY);
        if shield {
            self.line(&format!(
                "call void @agl_rt_scope_shielded(ptr {s}, ptr {}, i64 {})",
                io.op, limit.op
            ));
        } else {
            self.line(&format!(
                "call void @agl_rt_scope_child(ptr {s}, ptr {}, i64 {}, i1 zeroext true)",
                io.op, limit.op
            ));
        }
        // A trap out of the body restores the running scope at the catch
        // point it reaches.
        let runs = self.enter_scope(&s);
        let v = self.apply(
            body,
            &[V {
                op: s.clone(),
                ty: pt,
            }],
            loc,
        )?;
        if matches!(v.ty, ValTy::Never) {
            return Ok(v);
        }
        self.leave_scope(&runs);
        let tt = ValTy::Named {
            ty: self.m.prog.prelude.timed,
            args: vec![ret],
        };
        let l = self.lty(&tt)?;
        let slot = self.alloca(&l);
        let late = self.t();
        self.line(&format!(
            "{late} = call i1 @agl_rt_scope_timed_out(ptr {s})"
        ));
        let (out, fin, done) = (
            self.label("timedout"),
            self.label("finished"),
            self.label("timed"),
        );
        self.line(&format!("br i1 {late}, label %{out}, label %{fin}"));
        self.start(&out);
        self.release(&v)?;
        let t = self.build(&tt, Some(1), &[])?;
        self.line(&format!("store {l} {}, ptr {slot}", t.op));
        self.br(&done);
        self.start(&fin);
        let f = self.build(&tt, Some(0), &[v])?;
        self.line(&format!("store {l} {}, ptr {slot}", f.op));
        self.br(&done);
        self.start(&done);
        self.load(tt, &slot)
    }

    /// `io.isolate(body)` at `loc` (DOC-SPEC 9; TK-12): the body runs in
    /// the current task, in a child scope in this frame, through `invoke`;
    /// a trap is caught as `Err(Trap)`, built from the trap held as data,
    /// and its report dropped. Its site is pushed, as a group's is, so a
    /// trace holds the `isolate` call.
    fn isolate(&mut self, io: &V, body: &V, loc: Loc) -> R<V> {
        let ValTy::Fn(ps, ret) = &body.ty else {
            return no("`Io.isolate` of this value", Some(loc));
        };
        if ps.len() != 1 {
            return no("`Io.isolate` of this value", Some(loc));
        }
        let ret = (**ret).clone();
        let rl = self.lty(&ret)?;
        let trap = ValTy::Named {
            ty: self.m.prog.prelude.trap,
            args: Vec::new(),
        };
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![ret.clone(), trap.clone()],
        };
        let resl = self.lty(&res)?;
        let slot = self.alloca(&resl);
        let s = self.alloca(SCOPE_LTY);
        self.line(&format!(
            "call void @agl_rt_scope_child(ptr {s}, ptr {}, i64 0, i1 zeroext false)",
            io.op
        ));
        let at = self.m.loc(loc).to_string();
        self.push(&at)?;
        let depth = self.save_depth();
        let views = self.may_have_views().then(|| self.mark_views());
        let runs = self.enter_scope(&s);
        let (fp, env) = (self.t(), self.t());
        self.line(&format!("{fp} = extractvalue {FN_LTY} {}, 0", body.op));
        self.line(&format!("{env} = extractvalue {FN_LTY} {}, 1", body.op));
        let (back, caught, done) = (
            self.label("isolated"),
            self.label("isolatecaught"),
            self.label("isolatedone"),
        );
        let v = self.t();
        self.line(&format!(
            "{v} = invoke {rl} {fp}(ptr {env}, i32 {at}, ptr {s}) to label %{back} unwind label %{caught}"
        ));
        self.eh = true;
        self.start(&caught);
        let lp = self.t();
        self.line(&format!("{lp} = landingpad {{ ptr, i32 }} catch ptr null"));
        self.restore_depth(&depth);
        self.leave_scope(&runs);
        self.line("call void @agl_rt_pop()");
        self.free_views(views.as_deref());
        let t = self.caught_trap(&trap, loc)?;
        let e = self.build(&res, Some(1), &[t])?;
        self.line(&format!("store {resl} {}, ptr {slot}", e.op));
        self.br(&done);
        self.start(&back);
        self.leave_scope(&runs);
        self.line("call void @agl_rt_pop()");
        if matches!(ret, ValTy::Never) {
            self.line("unreachable");
        } else {
            let value = V {
                op: v,
                ty: ret.clone(),
            };
            let ok = self.build(&res, Some(0), &[value])?;
            self.line(&format!("store {resl} {}, ptr {slot}", ok.op));
            self.br(&done);
        }
        self.start(&done);
        self.load(res, &slot)
    }

    /// `trap.raise()` (DOC-SPEC 9, "Raising a trap again"): the runtime
    /// copies the parts of `trap`, which stays its owner's, and this frame
    /// raises.
    pub(super) fn raise_again(&mut self, trap: &V, loc: Loc) -> R<V> {
        let decl = self.m.prog.prelude.trap;
        let (table, n, kind_ty) = self.kind_names(loc)?;
        let kind = self.field_of(trap, 0, &kind_ty, decl)?;
        let tag = self.tag(&kind)?;
        let (np, name) = (self.t(), self.t());
        self.line(&format!(
            "{np} = getelementptr [{n} x ptr], ptr {table}, i32 0, i32 {tag}"
        ));
        self.line(&format!("{name} = load ptr, ptr {np}"));
        let msg = self.field_of(trap, 1, &ValTy::Str, decl)?;
        let msg = self.spill(&msg)?;
        let at = self.field_of(trap, 2, &ValTy::Str, decl)?;
        let at = self.spill(&at)?;
        let lines = ValTy::List(Box::new(ValTy::Str));
        let trace = self.field_of(trap, 3, &lines, decl)?;
        self.line(&format!(
            "call void @agl_rt_trap_again(ptr {name}, ptr {msg}, ptr {at}, ptr {})",
            trace.op
        ));
        self.raise()?;
        self.dead();
        Ok(V::never())
    }

    /// A table of the names of `TrapKind`'s variants in order, each a C
    /// string: its address, its length and the type.
    fn kind_names(&mut self, loc: Loc) -> R<(String, usize, ValTy)> {
        let kind_id = self.m.prog.prelude.trap_kind;
        let agl_ir::Shape::Sum(vs) = &self.m.type_info(kind_id)?.shape else {
            return no("the prelude `TrapKind`", Some(loc));
        };
        let names: Vec<String> = vs.iter().map(|v| v.name.clone()).collect();
        let n = names.len();
        let table = self.alloca(&format!("[{n} x ptr]"));
        for (i, name) in names.iter().enumerate() {
            let c = self.m.cstr(name);
            let p = self.t();
            self.line(&format!(
                "{p} = getelementptr [{n} x ptr], ptr {table}, i32 0, i32 {i}"
            ));
            self.line(&format!("store ptr {c}, ptr {p}"));
        }
        let kind_ty = ValTy::Named {
            ty: kind_id,
            args: Vec::new(),
        };
        Ok((table, n, kind_ty))
    }

    /// The `Trap` the running task's trap data describes, its report then
    /// dropped (`agl-rt` `agl_rt_caught`).
    fn caught_trap(&mut self, trap: &ValTy, loc: Loc) -> R<V> {
        let (table, n, kind_ty) = self.kind_names(loc)?;
        let kl = self.lty(&kind_ty)?;
        let ks = self.alloca(&kl);
        let k0 = self.build(&kind_ty, Some(0), &[])?;
        self.line(&format!("store {kl} {}, ptr {ks}", k0.op));
        let ix = self.alloca("i64");
        let sl = self.lty(&ValTy::Str)?;
        let (ms, ls) = (self.alloca(&sl), self.alloca(&sl));
        let ts = self.alloca("ptr");
        self.line(&format!(
            "call void @agl_rt_caught(ptr {table}, i64 {n}, ptr {ix}, ptr {ms}, ptr {ls}, ptr {ts})"
        ));
        // A `TrapKind` is its variant's tag at offset 0, as `build` writes.
        let (k64, k32) = (self.t(), self.t());
        self.line(&format!("{k64} = load i64, ptr {ix}"));
        self.line(&format!("{k32} = trunc i64 {k64} to i32"));
        self.line(&format!("store i32 {k32}, ptr {ks}"));
        let kind = self.load(kind_ty, &ks)?;
        let msg = self.load(ValTy::Str, &ms)?;
        let at = self.load(ValTy::Str, &ls)?;
        let trace = self.load(ValTy::List(Box::new(ValTy::Str)), &ts)?;
        self.build(trap, None, &[kind, msg, at, trace])
    }

    /// `g.spawn(body)` at `loc`: the task takes an owner of `body`.
    fn spawn(&mut self, g: &V, body: &V, loc: Loc) -> R<V> {
        let ValTy::Fn(ps, ret) = &body.ty else {
            return no("`Group.spawn` of this value", Some(loc));
        };
        if ps.len() != 1 {
            return no("`Group.spawn` of this value", Some(loc));
        }
        let ret = (**ret).clone();
        let never = matches!(ret, ValTy::Never);
        let rl = self.lty(&ret)?;
        let at = self.m.loc(loc).to_string();
        let k = self.m.spawns;
        self.m.spawns += 1;
        // A body typed `Never` only ends in a trap: its slot is never
        // written.
        let ok = if never {
            "  unreachable\n".to_string()
        } else {
            format!(
                "  call void @agl_rt_pop()\n  store {rl} %v, ptr %slot\n  call void @agl_rt_release_env(ptr %env)\n  ret i32 0\n"
            )
        };
        let _ = write!(
            self.m.out,
            "define i32 @task{k}(ptr %t, ptr %f, ptr %env, ptr %slot) #0 personality ptr @agl_rt_personality {{\nentry:\n  %deep = call i1 @agl_rt_push(i32 {at})\n  br i1 %deep, label %trapped, label %go\ngo:\n  %v = invoke {rl} %f(ptr %env, i32 {at}, ptr %t) to label %ok unwind label %caught\nok:\n{ok}caught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  br label %trapped\ntrapped:\n  call void @agl_rt_release_env(ptr %env)\n  ret i32 1\n}}\n\n"
        );
        self.retain(body)?;
        let drop = if !never && self.m.counted(&ret) {
            self.m.helper(Helper::Release, &ret)
        } else {
            "null".into()
        };
        let n = if never {
            "0".to_string()
        } else {
            let (sz, n) = (self.t(), self.t());
            self.line(&format!("{sz} = getelementptr {rl}, ptr null, i32 1"));
            self.line(&format!("{n} = ptrtoint ptr {sz} to i64"));
            n
        };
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

    /// `task.each(io, items, body, limit:)` at `loc` (DOC-SPEC 11): the
    /// runtime's `agl_rt_each` runs the bodies, each through an entry
    /// `@each<k>` that loads its item from the task's slot, calls `body`
    /// with the task's `Io` and the item, and leaves the result in the
    /// slot. The items and the results cross tasks, so both are marked;
    /// the call holds one owner of `body`, which the runtime releases. A
    /// body's trap is raised here.
    pub(super) fn each_task(&mut self, io: &V, items: &V, body: &V, limit: &V, loc: Loc) -> R<V> {
        let refuse = || no("`task.each` of these values", Some(loc));
        let (ValTy::List(e), ValTy::Fn(ps, ret)) = (&items.ty, &body.ty) else {
            return refuse();
        };
        let (e, ret) = ((**e).clone(), (**ret).clone());
        let [_, (_, p)] = ps.as_slice() else {
            return refuse();
        };
        let il = self.lty(&e)?;
        if matches!(ret, ValTy::Never) || self.lty(p)? != il {
            return refuse();
        }
        let rl = self.lty(&ret)?;
        let at = self.m.loc(loc).to_string();
        let k = self.m.spawns;
        self.m.spawns += 1;
        let _ = write!(
            self.m.out,
            "define i32 @each{k}(ptr %t, ptr %f, ptr %env, ptr %slot) #0 personality ptr @agl_rt_personality {{\nentry:\n  %deep = call i1 @agl_rt_push(i32 {at})\n  br i1 %deep, label %trapped, label %go\ngo:\n  %x = load {il}, ptr %slot\n  %v = invoke {rl} %f(ptr %env, i32 {at}, ptr %t, {il} %x) to label %ok unwind label %caught\nok:\n  call void @agl_rt_pop()\n  store {rl} %v, ptr %slot\n  ret i32 0\ncaught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  br label %trapped\ntrapped:\n  ret i32 1\n}}\n\n"
        );
        self.mark(items)?;
        self.retain(body)?;
        let drop = if self.m.counted(&ret) {
            self.m.helper(Helper::Release, &ret)
        } else {
            "null".into()
        };
        let n = self.list_len(&items.op);
        let out = self.new_list(&ret, &n)?;
        let (isz, rsz) = (self.esize(&e)?, self.esize(&ret)?);
        let from = self.elem_ptr_of(&items.op, &e, "0")?;
        let to = self.elem_ptr_of(&out, &ret, "0")?;
        let (fp, env) = (self.t(), self.t());
        self.line(&format!("{fp} = extractvalue {FN_LTY} {}, 0", body.op));
        self.line(&format!("{env} = extractvalue {FN_LTY} {}, 1", body.op));
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_each(ptr {}, ptr {from}, i64 {n}, i64 {isz}, ptr @each{k}, ptr {fp}, ptr {env}, i64 {rsz}, ptr {drop}, ptr {to}, i64 {}, i32 {at})",
            io.op, limit.op
        ));
        let list = V {
            op: out,
            ty: ValTy::List(Box::new(ret)),
        };
        let bad = self.t();
        self.line(&format!("{bad} = icmp ne i32 {st}, 0"));
        let (raise, ok) = (self.label("eachtrap"), self.label("eached"));
        self.line(&format!("br i1 {bad}, label %{raise}, label %{ok}"));
        // The runtime released the results it had; the list is empty.
        self.start(&raise);
        self.release(&list)?;
        self.raise()?;
        self.start(&ok);
        self.set_len(&list.op, &n);
        self.mark(&list)?;
        Ok(list)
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
        if matches!(t, ValTy::Never) {
            self.line("unreachable");
            self.dead();
            return Ok(V::never());
        }
        self.load(t, &out)
    }
}
