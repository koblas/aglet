//! `select` at run time (DOC-SPEC 11, "Select"; design note 046): the
//! arms are evaluated on entry, then the whole is one request to the
//! scheduler over their channel operations, and exactly one is made.

use crate::eval::{Eval, Interp, internal};
use crate::sched::{SelWait, Wait};
use crate::value::Value;
use agl_ir::{Expr, Loc, SelectArm};

/// An arm whose guard held, with what its entry evaluated.
struct Live<'e> {
    arm: &'e SelectArm,
    /// Its place among the `select`'s arms as written.
    index: usize,
    chan: u32,
    send: bool,
    scope: u32,
    /// Kept to the select's end: the handle stays live while it waits.
    _handle: Value,
    message: Option<Value>,
}

impl Interp<'_> {
    /// Out of line, as [`Interp::updated`] is.
    #[inline(never)]
    pub(crate) fn select(
        &mut self,
        arms: &[SelectArm],
        els: Option<&Expr>,
        loc: Loc,
    ) -> Eval<Value> {
        let mut live = self.enter_arms(arms)?;
        // A select is one switch point, whatever follows (TK-2).
        self.yield_point(self.scope, loc)?;
        if live.is_empty() {
            // Every arm is off: `else` runs (rule 7).
            let Some(e) = els else {
                return internal("a `select` with every arm off and no `else`");
            };
            let v = self.eval(e)?;
            return Ok(self.result(Ok(v)));
        }
        loop {
            // Cancellation first (TK-5): a cancelled scope of any live
            // arm makes the select `Err(Cancelled)`, no arm run (rule 8;
            // TK-17).
            if live.iter().any(|a| self.world.blocked(a.scope)) {
                return Ok(self.cancelled());
            }
            let ready = |w: &crate::world::World, a: &Live<'_>| w.chan_ready(a.chan, a.send);
            let n = live.iter().filter(|a| ready(&self.world, a)).count();
            if n > 0 {
                // Several ready: one draw of the scheduler's stream, the
                // arms in written order (rule 6; TK-16).
                let at = self.world.sched.draw(n)?;
                let pick = live
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| ready(&self.world, a))
                    .nth(at)
                    .map(|(i, _)| i);
                let Some(pick) = pick else {
                    return internal("a `select` drew past its arms");
                };
                if n > 1 && self.world.tracing() {
                    let at = self.world.now - crate::world::EPOCH;
                    let took = live.get(pick).map_or(pick, |a| a.index);
                    self.world.sched.trace.push(format!(
                        "{{\"kind\":\"select\",\"at\":{at},\"arms\":{n},\"took\":{took}}}"
                    ));
                }
                return self.make(&mut live, pick, loc);
            }
            let me = self.me();
            self.world.sched.task(me)?.select = live
                .iter()
                .map(|a| SelWait {
                    chan: a.chan,
                    send: a.send,
                    scope: a.scope,
                })
                .collect();
            let woke = self.switch(Wait::Select, self.scope, loc);
            self.world.sched.task(me)?.select.clear();
            woke?;
        }
    }

    /// Evaluates each arm on entry, in written order: its guard first, and
    /// when that holds the channel, the capability and the message (rules
    /// 3 and 4). A false guard skips the rest of its arm.
    fn enter_arms<'e>(&mut self, arms: &'e [SelectArm]) -> Eval<Vec<Live<'e>>> {
        let mut live = Vec::new();
        for (index, arm) in arms.iter().enumerate() {
            if let Some(g) = &arm.guard {
                match self.eval(g)? {
                    Value::Bool(true) => {}
                    Value::Bool(false) => continue,
                    _ => return internal("a `select` guard that is no `Bool`"),
                }
            }
            let handle = self.eval(&arm.chan)?;
            let io = self.eval(&arm.io)?;
            let message = match &arm.message {
                Some(m) => Some(self.eval(m)?),
                None => None,
            };
            let chan = match (&handle, message.is_some()) {
                (Value::Receiver(e), false) | (Value::Sender(e), true) => e.chan,
                _ => return internal("a `select` arm on a value that is no channel"),
            };
            let Value::Cap(cap) = &io else {
                return internal("a `select` arm whose capability is no `Io`");
            };
            live.push(Live {
                arm,
                index,
                chan,
                send: message.is_some(),
                scope: cap.scope,
                _handle: handle,
                message,
            });
        }
        Ok(live)
    }

    /// Makes the operation of live arm `pick`, which can go on, exactly as
    /// it would alone, binds its outcome and runs its body (rules 1, 5).
    /// The other arms' handles and messages are dropped with `live`.
    fn make(&mut self, live: &mut [Live<'_>], pick: usize, loc: Loc) -> Eval<Value> {
        let Some(a) = live.get_mut(pick) else {
            return internal("a `select` arm out of range");
        };
        let arm = a.arm;
        let message = a.message.take();
        let ch = self.world.sched.chan(a.chan)?;
        let outcome = match message {
            None => {
                let m = ch.buf.pop_front();
                self.option(m)
            }
            Some(m) => {
                if ch.send_closed() {
                    let e = self.std_value("task.Closed", "Closed", Vec::new())?;
                    let site = crate::trace::Site {
                        loc,
                        what: crate::trace::SiteKind::Named("select"),
                    };
                    crate::trace::start_if_missing(self.prog(), self.result(Err(e)), site)
                } else {
                    ch.buf.push_back(m);
                    self.result(Ok(Value::Unit))
                }
            }
        };
        let hit = self.bind(&arm.pat, &outcome);
        drop(outcome);
        let out = match hit {
            Ok(true) => self.eval(&arm.body),
            Ok(false) => internal("a `select` arm's name did not bind"),
            Err(e) => Err(e),
        };
        // What the arm bound is released at its end (TK-10).
        let released = self.release(&arm.pat);
        let v = crate::eval::merge(out, released)?;
        Ok(self.result(Ok(v)))
    }
}
