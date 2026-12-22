//! Groups, tasks, channels, locked cells and timers (DOC-SPEC 11, 13
//! `std.task` and `Clock.after`; design note 045). The scheduler they
//! block through is in `sched.rs`.

use super::{Entry, arg, int_arg, list, scope};
use crate::eval::{Eval, Flow, Interp, Stop, internal};
use crate::sched::{CellId, CellRec, Chan, End, Ended, GroupRec, TState, TaskId, Wait};
use crate::value::{Callable, Cap, CapKind, ResId, Value};
use crate::world::WorldRef;
use agl_ir::Loc;
use std::collections::VecDeque;
use std::sync::{Arc, Weak};

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Io"], "group", |i, _, a, loc| {
        let parent = scope(a, 0)?;
        let body = arg(a, 1)?.clone();
        i.group(parent, body, loc)
    }),
    Entry(&["Io"], "shielded", |i, _, a, loc| {
        let parent = scope(a, 0)?;
        let limit = super::time::span(a, 1)?;
        let body = arg(a, 2)?.clone();
        let child = i.world.shielded(parent, limit);
        i.timed(child, &body, loc)
    }),
    Entry(&["Group"], "lines", |i, _, a, loc| {
        let g = i.group_of(scope(a, 0)?)?;
        let reader = super::stream::handle(a, 1)?;
        i.start_pump(g, reader, None, loc)
    }),
    Entry(&["Group"], "chunks", |i, _, a, loc| {
        let max = positive(a, 2, loc)?;
        let g = i.group_of(scope(a, 0)?)?;
        let reader = super::stream::handle(a, 1)?;
        i.start_pump(g, reader, Some(max), loc)
    }),
    Entry(&["Group"], "spawn", |i, _, a, loc| {
        let g = i.group_of(scope(a, 0)?)?;
        let body = arg(a, 1)?.clone();
        let id = i.start_task(g, body, Vec::new(), loc)?;
        let handle = Arc::new(TaskId(id));
        i.world.sched.task(id)?.handle = Some(Arc::downgrade(&handle));
        Ok(Value::Task(handle))
    }),
    Entry(&["Task"], "join", |i, _, a, loc| {
        let id = task(a, 0)?;
        i.join(id, loc)
    }),
    Entry(&["Task"], "cancel", |i, _, a, _| {
        let id = task(a, 0)?;
        i.world.cancel_task(id);
        i.world.sched.task(id)?.settled = true;
        i.world.forget_done(id);
        Ok(Value::Unit)
    }),
    Entry(&["task"], "channel", |i, _, a, loc| {
        let cap = positive(a, 1, loc)?;
        let id = i.world.new_chan()?;
        let tx = Arc::new(End { chan: id });
        let rx = Arc::new(End { chan: id });
        i.world.sched.chans.push(Chan {
            cap,
            buf: VecDeque::new(),
            bytes: 0,
            closed: false,
            senders: Arc::downgrade(&tx),
            receivers: Arc::downgrade(&rx),
            timer: None,
        });
        Ok(Value::Tuple(Arc::new(vec![
            Value::Sender(tx),
            Value::Receiver(rx),
        ])))
    }),
    Entry(&["Clock"], "after", |i, _, a, loc| {
        let span = super::time::span(a, 1)?;
        i.world.sync();
        let Some(at) = i
            .world
            .now
            .checked_add(span.max(0))
            .filter(|t| i64::try_from(*t).is_ok())
        else {
            return super::time::clock_overflow(loc);
        };
        let id = i.world.new_chan()?;
        let rx = Arc::new(End { chan: id });
        i.world.sched.chans.push(Chan {
            cap: 1,
            buf: VecDeque::new(),
            bytes: 0,
            closed: false,
            senders: Weak::new(),
            receivers: Arc::downgrade(&rx),
            timer: Some(at),
        });
        i.world.sched.timers.push(id);
        Ok(Value::Receiver(rx))
    }),
    Entry(&["Sender"], "send", |i, _, a, loc| {
        let c = end(a, 0)?;
        let s = scope(a, 1)?;
        let message = arg(a, 2)?.clone();
        i.send(c, s, message, loc)
    }),
    Entry(&["Sender"], "close", |i, _, a, _| {
        let c = end(a, 0)?;
        i.world.sched.chan(c)?.closed = true;
        Ok(Value::Unit)
    }),
    Entry(&["Receiver"], "recv", |i, _, a, loc| {
        let c = end(a, 0)?;
        let s = scope(a, 1)?;
        i.recv(c, s, loc)
    }),
    Entry(&["task"], "locked", |i, _, a, _| {
        i.world.make_room();
        let Some(id) = i.world.sched.cells.next_id() else {
            return internal("too many cells");
        };
        let handle = Arc::new(CellId(id));
        i.world.sched.cells.push(CellRec {
            handle: Arc::downgrade(&handle),
            value: arg(a, 1)?.clone(),
            poisoned: false,
        });
        Ok(Value::Locked(handle))
    }),
    Entry(&["Locked"], "read", |i, _, a, _| {
        let c = cell(a, 0)?;
        if i.world.blocked(scope(a, 1)?) {
            return Ok(i.cancelled());
        }
        let Some(rec) = i.world.sched.cells.get(c as usize) else {
            return internal("an unknown cell");
        };
        if rec.poisoned {
            return poisoned(i);
        }
        let v = rec.value.clone();
        Ok(i.result(Ok(v)))
    }),
    Entry(&["Locked"], "with", |i, _, a, loc| {
        let c = cell(a, 0)?;
        if i.world.blocked(scope(a, 1)?) {
            return Ok(i.cancelled());
        }
        let body = arg(a, 2)?.clone();
        i.with_cell(c, &body, loc)
    }),
    Entry(&["task"], "each", |i, _, a, loc| {
        let parent = scope(a, 0)?;
        let items = list(a, 1)?.clone();
        let body = arg(a, 2)?.clone();
        let limit = positive(a, 3, loc)?;
        i.each(parent, &items, &body, limit, loc)
    }),
];

/// What the task `Group.lines` or `Group.chunks` starts runs: reader
/// `reader` into the channel of `tx`, a line at a time, or a `read(max)`
/// at a time for `chunks` (DOC-SPEC 11, "Blocking I/O goes behind a
/// channel"; design note 046).
#[derive(Debug)]
pub(crate) struct Pump {
    reader: Arc<ResId>,
    tx: Arc<End>,
    max: Option<usize>,
}

/// Runs a pump in its task, whose scope is the running one (decision
/// TK-20): reads an item, sends it, and stops at the end of input, after
/// sending an `Err`, or when a read or a send gives `Cancelled` or a send
/// `Closed` (the item held is lost). On stopping it closes the reader and
/// the channel; a trap or a kill leaves through `?`, abandoning the reader.
pub(crate) fn pump(i: &mut Interp<'_>, p: &Pump, loc: Loc) -> Eval<Value> {
    let chan = p.tx.chan;
    loop {
        let item = match p.max {
            None => super::stream::read_line(i, p.reader.0, loc)?,
            Some(max) => super::stream::read_chunk(i, p.reader.0, max, loc)?,
        };
        let (message, last) = match item {
            Ok(None) => break,
            Err(e) if i.is_cancelled(&e) => break,
            Ok(Some(v)) => (i.result(Ok(v)), false),
            Err(e) => {
                // The reading task's error starts its trace at the
                // `lines` or `chunks` call (decision TR-4).
                let site = crate::trace::Site {
                    loc,
                    what: crate::trace::SiteKind::Named(if p.max.is_none() {
                        "lines"
                    } else {
                        "chunks"
                    }),
                };
                let err = i.result(Err(e));
                (crate::trace::start_if_missing(i.prog(), err, site), true)
            }
        };
        let sent = i.send(chan, i.scope, message, loc)?;
        if last || !i.is_ok(&sent) {
            break;
        }
    }
    super::stream::close_reader(i, p.reader.0)?;
    i.world.sched.chan(chan)?.closed = true;
    Ok(Value::Unit)
}

fn task(a: &[Value], i: usize) -> Eval<u32> {
    match arg(a, i)? {
        Value::Task(t) => Ok(t.0),
        _ => super::wrong(),
    }
}

fn cell(a: &[Value], i: usize) -> Eval<u32> {
    match arg(a, i)? {
        Value::Locked(c) => Ok(c.0),
        _ => super::wrong(),
    }
}

fn end(a: &[Value], i: usize) -> Eval<u32> {
    match arg(a, i)? {
        Value::Sender(e) | Value::Receiver(e) => Ok(e.chan),
        _ => super::wrong(),
    }
}

/// A `Positive` argument; one below 1 ends the test (decision RC-1).
fn positive(a: &[Value], i: usize, loc: Loc) -> Eval<usize> {
    let (n, _) = int_arg(a, i)?;
    if n < 1 {
        return super::unchecked("Positive", n, loc);
    }
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

fn poisoned(i: &Interp<'_>) -> Eval<Value> {
    let e = i.std_value("task.Poisoned", "Poisoned", Vec::new())?;
    Ok(i.result(Err(e)))
}

impl Interp<'_> {
    /// The group whose scope `s` is: a `Group` capability's.
    fn group_of(&self, s: u32) -> Eval<u32> {
        match self.world.sched.groups.iter().find(|(_, g)| g.scope == s) {
            Some((id, _)) => Ok(id),
            None => internal("a group capability with no group"),
        }
    }

    /// `g.lines` and `g.chunks`: a channel of capacity 1 (decision TK-19,
    /// ruling #213) and a task of group `g` that pumps `reader` into it.
    /// Like `spawn`, not a switch point.
    fn start_pump(
        &mut self,
        g: u32,
        reader: Arc<ResId>,
        max: Option<usize>,
        loc: Loc,
    ) -> Eval<Value> {
        let id = self.world.new_chan()?;
        let tx = Arc::new(End { chan: id });
        let rx = Arc::new(End { chan: id });
        self.world.sched.chans.push(Chan {
            cap: 1,
            buf: VecDeque::new(),
            bytes: 0,
            closed: false,
            senders: Arc::downgrade(&tx),
            receivers: Arc::downgrade(&rx),
            timer: None,
        });
        let id = reader.0;
        let body = Value::Func(Callable::Pump(Arc::new(Pump { reader, tx, max })));
        if let Err(e) = self.start_detached(g, body, Vec::new(), loc) {
            // No task took the reader: it is closed here.
            super::stream::close_reader(self, id)?;
            return Err(e);
        }
        Ok(Value::Receiver(rx))
    }

    /// [`Interp::start_task`] with no handle given out: the task's record
    /// goes as it ends, unless it failed.
    pub(super) fn start_detached(
        &mut self,
        g: u32,
        body: Value,
        args: Vec<Value>,
        loc: Loc,
    ) -> Eval<()> {
        let id = self.start_task(g, body, args, loc)?;
        self.world.sched.task(id)?.detached = true;
        Ok(())
    }

    /// Whether `v` is the prelude's `Cancelled`.
    fn is_cancelled(&self, v: &Value) -> bool {
        matches!(v, Value::Data(d) if d.ty == self.prog().prelude.cancelled)
    }

    /// Whether `v` is an `Ok`.
    fn is_ok(&self, v: &Value) -> bool {
        matches!(v, Value::Data(d) if d.ty == self.prog().prelude.result && d.variant == Some(0))
    }

    pub(super) fn open_group(&mut self, parent: u32, loc: Loc) -> Eval<u32> {
        let Some(id) = self.world.sched.groups.next_id() else {
            return internal("too many groups");
        };
        let scope = self.world.child(parent, None);
        self.world.sched.groups.push(GroupRec {
            scope,
            tasks: Vec::new(),
            failure: None,
            opened: loc,
        });
        Ok(id)
    }

    /// `io.group(body)` (DOC-SPEC 11, rules 1–5; IMP-19).
    fn group(&mut self, parent: u32, body: Value, loc: Loc) -> Eval<Value> {
        let g = self.open_group(parent, loc)?;
        let gs = self.world.sched.group(g)?.scope;
        let cap = Value::Cap(Arc::new(Cap {
            kind: CapKind::Group,
            scope: gs,
            root: Some(String::new()),
            place: None,
            read_only: false,
            hosts: None,
            world: WorldRef::default(),
        }));
        let outer = std::mem::replace(&mut self.scope, gs);
        let r = self.call_value(&body, vec![cap], loc);
        self.scope = outer;
        drop(body);
        self.end_group(g, r, loc)
    }

    /// The end of group `g`, whose body or loop gave `r` (DOC-SPEC 11,
    /// rules 4 and 5; 9). Every task of it has ended after, and its record
    /// is gone.
    pub(super) fn end_group(&mut self, g: u32, r: Eval<Value>, loc: Loc) -> Eval<Value> {
        let r = self.settle_group(g, r, loc);
        self.world.close_group(g);
        r
    }

    fn settle_group(&mut self, g: u32, r: Eval<Value>, loc: Loc) -> Eval<Value> {
        let gs = self.world.sched.group(g)?.scope;
        match r {
            Ok(v) => {
                // Rule 4: every task not joined is cancelled.
                let tasks = self.world.sched.group(g)?.tasks.clone();
                for t in tasks {
                    if !self.world.sched.task(t)?.settled {
                        self.world.cancel_task(t);
                    }
                }
                self.await_group(g, loc)?;
                self.drop_results(g)?;
                match self.world.sched.group(g)?.failure.take() {
                    Some(f) => Err(Flow::Fail(f)),
                    None => Ok(v),
                }
            }
            // A trap in the body: the group is cancelled and waits, then
            // the trap goes on (DOC-SPEC 9).
            Err(Flow::Fail(f)) if matches!(f.stop, Stop::Trap(..)) => {
                self.world.cancel(gs);
                self.await_group(g, loc)?;
                self.drop_results(g)?;
                Err(Flow::Fail(f))
            }
            // Any other stop ends the test: the tasks are killed.
            Err(e) => {
                self.kill_group(g)?;
                Err(e)
            }
        }
    }

    /// Drops what the tasks of group `g` that nobody joined gave, so the
    /// handles in it are released at the group's end (IMP-20).
    fn drop_results(&mut self, g: u32) -> Eval<()> {
        let tasks = self.world.sched.group(g)?.tasks.clone();
        for t in tasks {
            if let TState::Done(e) = &mut self.world.sched.task(t)?.state {
                *e = Ended::Taken;
            }
        }
        Ok(())
    }

    /// Waits until every task of group `g` has ended. Cancellation does
    /// not end the wait; a kill or a deadlock does, and kills the tasks.
    fn await_group(&mut self, g: u32, loc: Loc) -> Eval<()> {
        loop {
            let tasks = self.world.sched.group(g)?.tasks.clone();
            if tasks.iter().all(|t| self.world.sched.done(*t)) {
                return Ok(());
            }
            if let Err(e) = self.switch(Wait::GroupEnd(g), self.scope, loc) {
                self.kill_group(g)?;
                return Err(e);
            }
        }
    }

    /// `task.join()` (rule 3). It never fails on its own: a cancelled
    /// waiting scope cancels the task and keeps waiting. A task that
    /// trapped passes its trap to the joiner (decision TK-6).
    fn join(&mut self, id: u32, loc: Loc) -> Eval<Value> {
        self.yield_point(self.scope, loc)?;
        loop {
            let t = self.world.sched.task(id)?;
            if let TState::Done(ended) = &mut t.state {
                let ended = std::mem::replace(ended, Ended::Taken);
                // The join took the handle, so nothing names the task.
                self.world.forget_task(id);
                return match ended {
                    Ended::Value(v) => Ok(v),
                    Ended::Failed(f) => Err(Flow::Fail(f)),
                    Ended::Taken => internal("a task joined twice"),
                };
            }
            // A cancelled waiting scope cancels the task where the
            // scheduler looks at the waiters (`World::refresh`, BK-48).
            self.switch(Wait::Join(id), self.scope, loc)?;
        }
    }

    /// `Sender.send` (DOC-SPEC 11, "Channels").
    fn send(&mut self, c: u32, s: u32, message: Value, loc: Loc) -> Eval<Value> {
        self.yield_point(s, loc)?;
        loop {
            if self.world.blocked(s) {
                return Ok(self.cancelled());
            }
            let ch = self.world.sched.chan(c)?;
            if ch.send_closed() {
                let e = self.std_value("task.Closed", "Closed", Vec::new())?;
                return Ok(self.result(Err(e)));
            }
            if ch.buf.len() < ch.cap {
                ch.buf.push_back(message);
                return Ok(self.result(Ok(Value::Unit)));
            }
            self.switch(Wait::Send(c), s, loc)?;
        }
    }

    /// `Receiver.recv`: `None` once the channel is closed, or has no
    /// sender left, and is drained.
    fn recv(&mut self, c: u32, s: u32, loc: Loc) -> Eval<Value> {
        self.yield_point(s, loc)?;
        loop {
            if self.world.blocked(s) {
                return Ok(self.cancelled());
            }
            let ch = self.world.sched.chan(c)?;
            if let Some(m) = ch.buf.pop_front() {
                let v = self.option(Some(m));
                return Ok(self.result(Ok(v)));
            }
            if ch.recv_ready() {
                let v = self.option(None);
                return Ok(self.result(Ok(v)));
            }
            self.switch(Wait::Recv(c), s, loc)?;
        }
    }

    /// `Locked.with`: the body gets the value as its `mut` parameter, and
    /// its final value is kept. A trap in the body poisons the cell.
    fn with_cell(&mut self, c: u32, body: &Value, loc: Loc) -> Eval<Value> {
        let Some(rec) = self.world.sched.cells.get_mut(c as usize) else {
            return internal("an unknown cell");
        };
        if rec.poisoned {
            return poisoned(self);
        }
        let value = std::mem::take(&mut rec.value);
        match self.call_mut(body, value, loc) {
            Ok((out, value)) => {
                if let Some(rec) = self.world.sched.cells.get_mut(c as usize) {
                    rec.value = value;
                }
                Ok(self.result(Ok(out)))
            }
            Err(e) => {
                if let Some(rec) = self.world.sched.cells.get_mut(c as usize) {
                    rec.poisoned = true;
                }
                Err(e)
            }
        }
    }

    /// `task.each`: a group of its own, with at most `limit` bodies in
    /// flight, its results in input order (DOC-SPEC 11).
    fn each(
        &mut self,
        parent: u32,
        items: &[Value],
        body: &Value,
        limit: usize,
        loc: Loc,
    ) -> Eval<Value> {
        let g = self.open_group(parent, loc)?;
        let r = self.each_in(g, items, body, limit, loc);
        self.world.close_group(g);
        r
    }

    /// [`Interp::each`] in group `g`, whose tasks have all ended after.
    fn each_in(
        &mut self,
        g: u32,
        items: &[Value],
        body: &Value,
        limit: usize,
        loc: Loc,
    ) -> Eval<Value> {
        let mut results: Vec<Option<Value>> = vec![None; items.len()];
        let mut started: Vec<(u32, usize)> = Vec::new();
        let mut next = 0;
        let mut running = 0;
        loop {
            let failed = self.world.sched.group(g)?.failure.is_some();
            while !failed && running < limit && next < items.len() {
                let item = items.get(next).cloned().unwrap_or_default();
                match self.start_task(g, body.clone(), vec![item], loc) {
                    Ok(id) => started.push((id, next)),
                    // A task that could not start traps as the group's
                    // body would: the group is cancelled and waited for.
                    Err(e) => return self.end_group(g, Err(e), loc),
                }
                next += 1;
                running += 1;
            }
            for (id, at) in &started {
                let t = self.world.sched.task(*id)?;
                let TState::Done(ended) = &mut t.state else {
                    continue;
                };
                match std::mem::replace(ended, Ended::Taken) {
                    Ended::Value(v) => {
                        if let Some(r) = results.get_mut(*at) {
                            *r = Some(v);
                        }
                        running -= 1;
                    }
                    Ended::Failed(_) => running -= 1,
                    Ended::Taken => {}
                }
            }
            let failed = self.world.sched.group(g)?.failure.is_some();
            let more = !failed && next < items.len();
            if running == 0 && !more {
                break;
            }
            if more && running < limit {
                continue;
            }
            let seen = started
                .iter()
                .filter(|(id, _)| self.world.sched.done(*id))
                .count();
            if let Err(e) = self.switch(Wait::AnyDone(g, seen), self.scope, loc) {
                self.kill_group(g)?;
                return Err(e);
            }
        }
        if let Some(f) = self.world.sched.group(g)?.failure.take() {
            return Err(Flow::Fail(f));
        }
        Ok(Value::list(results.into_iter().flatten().collect()))
    }
}
