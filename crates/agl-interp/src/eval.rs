//! The evaluator: a walk over the IR tree of one function, with an explicit
//! stack of frames (DOC-SPEC 15, "Interpreter"; design note 028).
//!
//! Control that leaves an expression is `Err(Flow)`. Every fault is a
//! [`Failure`] that ends the running test; nothing here panics on a
//! program, however it is written.

use crate::counted::{Counted, Stored};
use crate::hash::CONST_SEED;
use crate::limits::{Budget, Exceeded, Limits, Meter, show_bytes};
use crate::natives::{self, Native};
use crate::table::{HashTable, Keys};
use crate::trace::{self, Site, SiteKind};
use crate::value::{
    self, Callable, Cap, CapKind, Closure, Data, Linked, Value, compare, data_name, equal,
    field_index,
};
use crate::world::{World, WorldRef};
use agl_ir::{
    Arg, BinOp, CodecId, Expr, FieldKey, FloatTy, FuncId, IntTy, ItemRelease, Loc, Mode, Num,
    OrdBy, Overflow, Pat, Place, Program, Refine, Shape, Stmt, StreamImpl, TestOp, UnOp,
};
use std::cmp::Ordering;
use std::sync::Arc;

/// The kinds a [`Stop::Trap`] names: `TrapKind`'s variants (DOC-SPEC 9).
const TRAP_KINDS: [&str; 6] = [
    "Assertion",
    "Contract",
    "Todo",
    "OutOfMemory",
    "StackOverflow",
    "Overflow",
];

/// Why a test stopped early.
#[derive(Clone, Debug)]
pub(crate) enum Stop {
    /// `t.fail(reason)`.
    Fail(String),
    /// A trap: its kind (DOC-SPEC 9) and what happened.
    Trap(&'static str, String),
    /// A construct the bootstrap interpreter does not run yet.
    Unsupported(String),
    /// While `agl check` evaluates constants: the constant read is one
    /// whose evaluation was already reported, or constant `id` was read
    /// while still being evaluated.
    Faulted,
    Cycle(u32),
    /// While `agl check` evaluates constants: the step budget ran out
    /// (E0262, not a trap).
    Unfinished,
    /// While `agl check` evaluates constants: a call of the foreign
    /// function named, which the static E0263 pass did not see (through a
    /// function value).
    ForeignConst(String),
    /// No task can run and no timer is pending: what each task waits for
    /// (DOC-SPEC 11, "Scheduling"; design 045).
    Deadlock(Vec<String>),
    /// The task was ended by its group, which is failing for another
    /// reason; never reported.
    Killed,
    /// The test passed its step budget (decision TL-13): the budget, and
    /// who was running, as the deadlock report names a task.
    Steps {
        budget: u64,
        who: String,
    },
    /// A foreign call with no stand-in (decision SI-1): the text of the
    /// failure.
    NoStandIn(String),
    /// A test API used against its rule, not a trap: a stand-in for what
    /// is not foreign (SI-2), a task in a second world (TS-R1).
    Misuse(String),
    /// No generated value met a refinement (design 427, TG-5): the text
    /// of the failure.
    Generation(String),
    /// Under the real `Io` of `agl run`: the process's own input or output
    /// failed, as a closed standard output (design 586). Not a trap, not
    /// the program's error.
    Host(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub(crate) stop: Stop,
    pub(crate) loc: Option<Loc>,
    /// For a trap: the call sites open when it was raised, outermost
    /// first, which `io.isolate` puts in `Trap.trace` (decision TR-6).
    pub(crate) stack: Option<Box<[Loc]>>,
    /// For a trap `Trap.raise` raised again: the place it holds, which a
    /// report gives in place of `loc` and `stack` (DOC-SPEC 9).
    pub(crate) raised: Option<Box<TrapPlace>>,
}

/// Where a trap was raised, as `Trap` holds it: `location`, and `trace`,
/// innermost first.
#[derive(Clone, Debug)]
pub(crate) struct TrapPlace {
    pub(crate) location: String,
    pub(crate) trace: Vec<String>,
}

impl Failure {
    /// The place of this trap, raised at `at` when it holds none.
    pub(crate) fn place(&self, prog: &Program, at: Loc) -> TrapPlace {
        if let Some(p) = &self.raised {
            return (**p).clone();
        }
        let loc = self.loc.unwrap_or(at);
        let stack = self.stack.as_deref().unwrap_or_default();
        TrapPlace {
            location: crate::position_text(prog, loc),
            trace: crate::trap_trace(prog, loc, stack),
        }
    }
}

pub(crate) enum Flow {
    Return(Value),
    /// A `?` that leaves with its `Err` or `None`: a failure exit, so the
    /// blocks it leaves run no deferred call (DOC-SPEC 10, "Defer").
    Leave(Value),
    /// `break`, with how many loops it leaves before the one it acts on.
    Break(u32),
    /// `continue`, with how many loops it leaves before the one it acts on.
    Continue(u32),
    Fail(Failure),
}

pub(crate) type Eval<T> = Result<T, Flow>;

/// A failed check: where, and its lines of text.
#[derive(Clone, Debug)]
pub(crate) struct Report {
    pub(crate) loc: Loc,
    pub(crate) lines: Vec<String>,
    /// Printed after the stop that ended the test: the line naming a
    /// `t.forall` value whose run stopped (TS-21).
    pub(crate) trails: bool,
}

pub(crate) enum ConstState {
    Unset,
    Running,
    Done(Value),
    /// Its evaluation failed under `agl check`; a reader stops quietly.
    Failed,
}

pub(crate) struct Interp<'p> {
    prog: &'p Program,
    pub(crate) frames: Vec<Vec<Value>>,
    /// The call site of each frame of a function or closure in `frames`,
    /// outermost first: the call stack a trap reports.
    calls: Vec<Loc>,
    pub(crate) consts: Vec<ConstState>,
    /// Set by `agl check`'s evaluation of constants: a failed constant
    /// stays failed, and a cycle is a [`Stop::Cycle`].
    pub(crate) checking: bool,
    /// The faults `agl check` reports, one per root cause.
    pub(crate) faults: Vec<crate::consts::ConstFault>,
    /// The limits of the running test or constant, and where it began.
    pub(crate) budget: Budget,
    /// The place of the call last made, for a stop at a node with none.
    pub(crate) here: Loc,
    /// The failed checks of the running test.
    pub(crate) reports: Vec<Report>,
    /// The native of each entry of `prog.std`, when one is built.
    /// Shared by every task of a test (#211).
    pub(crate) natives: Arc<[Option<Native>]>,
    /// The `prog.std` entry of `Result.map_err`, which continues its
    /// receiver's return trace rather than starting one.
    map_err: Option<u32>,
    /// The order the running native sorts and searches by (design 034).
    pub(crate) ord: Option<OrdBy>,
    /// The codec of the running JSON native's type argument (design 038).
    pub(crate) codec: Option<CodecId>,
    /// The running test's simulated world (design 037).
    pub(crate) world: World,
    /// The package stream the running `Reader.over`, `Reader.sized` or
    /// `Writer.over` makes its stream over (design 044).
    pub(crate) stream: Option<StreamImpl>,
    /// The innermost scope the running code is in: the test's, or the
    /// child of the `within` or `isolate` whose body runs. A resource's
    /// calls follow it (DOC-SPEC 8, "Scope"; design 044).
    pub(crate) scope: u32,
    /// The running task and its scheduler, while a test runs (design
    /// 045).
    pub(crate) task: Option<crate::sched::TaskCtx<'p>>,
    /// What counts the steps this task takes now.
    pub(crate) meter: Arc<Meter>,
    /// The deepest host stack this spawned task has touched, at least the
    /// floor its fixed charge covers (TK-13, TK-13a).
    pub(crate) stack_peak: usize,
    /// How many constant initializers are being evaluated: a constant is a
    /// compile-time value, so it never sees a test's stand-ins.
    in_const: u32,
    /// The running native's reference: what `testing.handle` makes, the
    /// form a `testing.stand_in` replacement takes (design 275), and the
    /// type arguments of a `collections` value it makes (design 939).
    std_ref: Option<&'p agl_ir::StdRef>,
    /// The program's types `==` does not compare as the records they are.
    pub(crate) linked: Linked,
    /// How many `requires` clauses this interpreter has evaluated: one a
    /// call proves is not (design 436). A spawned task counts its own.
    pub(crate) requires_checked: u64,
    /// How many integer range checks this interpreter has run: an
    /// operation proved to fit runs none (design 437).
    pub(crate) overflow_checked: u64,
}

pub(crate) fn fail<T>(stop: Stop, loc: Loc) -> Eval<T> {
    Err(Flow::Fail(Failure {
        stop,
        loc: Some(loc),
        stack: None,
        raised: None,
    }))
}

/// A stop with no place: the caller reports it, or no one does.
fn quiet_failure(stop: Stop) -> Failure {
    Failure {
        stop,
        loc: None,
        stack: None,
        raised: None,
    }
}

pub(crate) fn quiet(stop: Stop) -> Flow {
    Flow::Fail(quiet_failure(stop))
}

pub(crate) fn trap<T>(kind: &'static str, what: impl Into<String>, loc: Loc) -> Eval<T> {
    fail(Stop::Trap(kind, what.into()), loc)
}

/// A broken lowering invariant: reported as a failure, never a panic.
pub(crate) fn internal<T>(what: &str) -> Eval<T> {
    Err(Flow::Fail(Failure {
        stop: Stop::Unsupported(format!("internal error: {what}")),
        loc: None,
        stack: None,
        raised: None,
    }))
}

impl<'p> Interp<'p> {
    pub(crate) fn new(prog: &'p Program, limits: Limits) -> Self {
        Interp {
            prog,
            frames: Vec::new(),
            calls: Vec::new(),
            consts: prog.consts.iter().map(|_| ConstState::Unset).collect(),
            checking: false,
            faults: Vec::new(),
            budget: Budget::start(limits),
            here: Loc::default(),
            reports: Vec::new(),
            natives: prog
                .std
                .iter()
                .map(|r| natives::lookup(&r.owner, &r.name))
                .collect::<Vec<_>>()
                .into(),
            map_err: map_err_op(prog),
            ord: None,
            codec: None,
            world: World::default(),
            stream: None,
            scope: 0,
            task: None,
            meter: Arc::default(),
            stack_peak: 0,
            in_const: 0,
            std_ref: None,
            linked: Linked::of(prog),
            requires_checked: 0,
            overflow_checked: 0,
        }
    }

    /// The interpreter of a spawned task, on its own thread: the test's
    /// limits, measured from this thread's stack, and an empty world until
    /// the task first holds the baton.
    pub(crate) fn for_task(prog: &'p Program, start: &crate::sched::TaskStart<'p>) -> Self {
        Interp {
            prog,
            frames: Vec::new(),
            calls: Vec::new(),
            consts: Vec::new(),
            checking: false,
            faults: Vec::new(),
            budget: start.budget.rebased(crate::sched::TASK_STACK),
            here: start.loc,
            reports: Vec::new(),
            natives: Arc::clone(&start.natives),
            map_err: map_err_op(prog),
            ord: None,
            codec: None,
            world: World::empty(),
            stream: None,
            scope: start.scope,
            task: Some(start.ctx.clone()),
            meter: Arc::clone(&start.meter),
            // The floor is in the task's fixed charge (TK-13a).
            stack_peak: crate::sched::STACK_FLOOR,
            in_const: 0,
            std_ref: None,
            linked: Linked::of(prog),
            requires_checked: 0,
            overflow_checked: 0,
        }
    }

    /// An interpreter that holds nothing, left in the test's place while
    /// the test runs in a thread scope ([`crate::sched::run_as_test`]); it
    /// allocates nothing.
    pub(crate) fn blank(prog: &'p Program, natives: Arc<[Option<Native>]>) -> Self {
        Interp {
            prog,
            frames: Vec::new(),
            calls: Vec::new(),
            consts: Vec::new(),
            checking: false,
            faults: Vec::new(),
            budget: Budget::start(Limits::default()),
            here: Loc::default(),
            reports: Vec::new(),
            natives,
            map_err: None,
            ord: None,
            codec: None,
            world: World::empty(),
            stream: None,
            scope: 0,
            task: None,
            meter: Arc::default(),
            stack_peak: 0,
            in_const: 0,
            std_ref: None,
            linked: Linked::of(prog),
            requires_checked: 0,
            overflow_checked: 0,
        }
    }

    /// This interpreter for a borrow of the program of another lifetime,
    /// with no task: every field moves.
    pub(crate) fn rebind<'q>(self, prog: &'q Program) -> Interp<'q> {
        Interp {
            prog,
            frames: self.frames,
            calls: self.calls,
            consts: self.consts,
            checking: self.checking,
            faults: self.faults,
            budget: self.budget,
            here: self.here,
            reports: self.reports,
            natives: self.natives,
            map_err: self.map_err,
            ord: self.ord,
            codec: self.codec,
            world: self.world,
            stream: self.stream,
            scope: self.scope,
            task: None,
            meter: self.meter,
            stack_peak: self.stack_peak,
            in_const: self.in_const,
            std_ref: None,
            linked: self.linked,
            requires_checked: self.requires_checked,
            overflow_checked: self.overflow_checked,
        }
    }

    pub(crate) fn program(&self) -> &'p Program {
        self.prog
    }

    /// Checks the stack and heap limits before one more level of
    /// evaluation, in [`Interp::eval`] and in work that recurses outside
    /// it (a sequence's cursor).
    pub(crate) fn enter(&mut self, loc: Loc) -> Eval<()> {
        if self.task.is_some() {
            // Every task of a test, or of one run in it, draws on one
            // budget (decision TL-13).
            if self.meter.add(1) > self.budget.limits.test_steps {
                return self.out_of_steps(loc);
            }
        }
        self.budget.stacks = self.world.sched.charged();
        match self.budget.step() {
            None => Ok(()),
            Some(Exceeded::Steps) => fail(Stop::Unfinished, loc),
            // No count in the text: where the host stack runs out depends
            // on the build, and the report must not.
            Some(Exceeded::Stack) => trap(
                "StackOverflow",
                "nested too deeply for the interpreter's stack",
                loc,
            ),
            Some(Exceeded::Heap) => self.out_of_memory(loc),
        }
    }

    /// The test passed its step budget: a stop, not a trap, naming the
    /// task that was running.
    #[inline(never)]
    fn out_of_steps<T>(&self, loc: Loc) -> Eval<T> {
        let id = self.task.as_ref().map_or(0, |t| t.id);
        let who = match self
            .world
            .sched
            .tasks
            .get(id as usize)
            .and_then(|t| t.spawned)
        {
            Some(at) => format!(
                "task {id} (spawned at {})",
                crate::position_text(self.prog, at)
            ),
            None => "the test".to_string(),
        };
        fail(
            Stop::Steps {
                budget: self.budget.limits.test_steps,
                who,
            },
            loc,
        )
    }

    /// DOC-SPEC 9's `OutOfMemory`: the heap passed its limit.
    pub(crate) fn out_of_memory<T>(&self, loc: Loc) -> Eval<T> {
        trap(
            "OutOfMemory",
            format!(
                "the heap passed its limit of {}",
                show_bytes(self.budget.limits.heap)
            ),
            loc,
        )
    }

    /// Traps `OutOfMemory` unless `n` more items of `item` bytes each fit
    /// the heap limit; a native calls it before it allocates them.
    pub(crate) fn reserve(&self, n: usize, item: usize, loc: Loc) -> Eval<()> {
        if self.budget.fits(n, item) {
            Ok(())
        } else {
            self.out_of_memory(loc)
        }
    }

    /// Heap bytes the run may still allocate.
    pub(crate) fn heap_left(&self) -> usize {
        self.budget.left()
    }

    /// Before one more item goes on `out`: the push may double its buffer,
    /// so the doubling must fit the heap limit.
    pub(crate) fn room_for_one<T>(&self, out: &Vec<T>, loc: Loc) -> Eval<()> {
        if out.len() < out.capacity() {
            return Ok(());
        }
        self.reserve(out.len().max(4), std::mem::size_of::<T>(), loc)
    }

    /// DOC-SPEC 9's `StackOverflow` past the call-depth limit, and a
    /// spawned task's host stack charged to the heap (TK-13): a thousand
    /// deep tasks must trap `OutOfMemory`, not exhaust the host. The stack
    /// is charged at each call, never inside one, so the trap lands at a
    /// call on every host, however large its frames are.
    fn check_calls(&mut self, loc: Loc) -> Eval<()> {
        let max = self.budget.limits.calls;
        if self.frames.len() >= max {
            return trap("StackOverflow", format!("more than {max} calls deep"), loc);
        }
        if self.task.as_ref().is_some_and(|t| t.id != 0) {
            let depth = self.budget.depth();
            if depth > self.stack_peak {
                self.world.sched.stacks = self
                    .world
                    .sched
                    .stacks
                    .saturating_add(depth - self.stack_peak);
                self.stack_peak = depth;
                self.budget.stacks = self.world.sched.charged();
                if self.budget.check() == Some(Exceeded::Heap) {
                    return self.out_of_memory(loc);
                }
            }
        }
        Ok(())
    }

    /// Evaluates every constant once, each under fresh limits. One that
    /// fails (one the interpreter cannot evaluate yet: `agl check` has
    /// ruled out a trap) is left for the test that reads it to report.
    pub(crate) fn warm_constants(&mut self) {
        for id in 0..self.prog.consts.len() {
            let Ok(id) = u32::try_from(id) else { break };
            self.frames.clear();
            self.budget = Budget::start(self.budget.limits);
            let _ = self.constant(id);
        }
        self.frames.clear();
    }

    /// Runs test function `func` with a fresh stack, in a simulated world
    /// seeded with `seed` (its scheduler and its `Rand`, decision SD-2):
    /// its result, or why it stopped.
    pub(crate) fn run_test(
        &mut self,
        func: FuncId,
        seed: u64,
        integration: bool,
    ) -> Result<Value, Failure> {
        self.frames.clear();
        self.calls.clear();
        self.world = World::new(seed);
        self.world.integration = integration;
        self.world.test = Some(func);
        self.scope = 0;
        self.budget = Budget::start(self.budget.limits);
        self.reports.clear();
        let loc = self
            .prog
            .funcs
            .get(func as usize)
            .map(|f| f.loc)
            .unwrap_or_default();
        let r = crate::sched::run_as_test(self, |i| i.call(func, vec![Value::Test], &[], loc, &[]));
        match r {
            Ok(v) => Ok(v),
            Err(Flow::Fail(f)) => Err(f),
            Err(Flow::Return(v) | Flow::Leave(v)) => Ok(v),
            Err(Flow::Break(_) | Flow::Continue(_)) => Err(Failure {
                stop: Stop::Unsupported("internal error: `break` outside a loop".into()),
                loc: None,
                stack: None,
                raised: None,
            }),
        }
    }

    /// Runs the program's `main` with a fresh stack in `world`, the real
    /// one (design 586) or a simulated one (design 715), given the root
    /// `Io` and `args`: its result and, when that is an `Err`, the error's
    /// `Show` text; or why it stopped.
    pub(crate) fn run_main(
        &mut self,
        main: agl_ir::Main,
        args: Vec<Value>,
        world: World,
    ) -> Result<(Value, Option<String>), Failure> {
        self.frames.clear();
        self.calls.clear();
        self.world = world;
        self.world.main = true;
        self.scope = 0;
        self.budget = Budget::start(self.budget.limits);
        self.reports.clear();
        let loc = self
            .prog
            .funcs
            .get(main.func as usize)
            .map(|f| f.loc)
            .unwrap_or_default();
        let result = self.prog.prelude.result;
        let landed = |r: Eval<Value>| match r {
            Err(Flow::Return(v) | Flow::Leave(v)) => Ok(v),
            other => other,
        };
        let r = crate::sched::run_as_test(self, |i| {
            let io = Cap::of(CapKind::Io, 0);
            let v = landed(i.call(main.func, vec![io, Value::list(args)], &[], loc, &[]))?;
            let err = match &v {
                Value::Data(d) if d.ty == result && d.variant == Some(1) => d.fields.first(),
                _ => None,
            };
            let Some(e) = err.cloned() else {
                return Ok((v, None));
            };
            let shown = landed(i.call(main.show_err, vec![e], &[], loc, &[]))?;
            match &shown {
                Value::Str(t) => {
                    let text = t.str().to_string();
                    Ok((v, Some(text)))
                }
                _ => internal("the `Show` text of `main`'s error is not a `String`"),
            }
        });
        match r {
            Ok(v) => Ok(v),
            Err(Flow::Fail(f)) => Err(f),
            Err(_) => Err(Failure {
                stop: Stop::Unsupported("internal error: `break` outside a loop".into()),
                loc: None,
                stack: None,
                raised: None,
            }),
        }
    }

    /// Runs contract test `ct` with a fresh stack, its generator stream
    /// seeded from `seed` as a test's is (design 427): how it ended, or
    /// why it stopped.
    pub(crate) fn run_contract(
        &mut self,
        ct: &agl_ir::ContractTest,
        seed: u64,
    ) -> Result<crate::forall::Contracted, Failure> {
        self.frames.clear();
        self.calls.clear();
        self.world = World::new(seed);
        self.scope = 0;
        self.budget = Budget::start(self.budget.limits);
        self.here = ct.loc;
        self.reports.clear();
        match crate::sched::run_as_test(self, |i| i.contract(ct)) {
            Ok(c) => Ok(c),
            Err(Flow::Fail(f)) => Err(f),
            Err(_) => Err(Failure {
                stop: Stop::Unsupported("internal error: a contract test left by a jump".into()),
                loc: Some(ct.loc),
                stack: None,
                raised: None,
            }),
        }
    }

    /// Evaluates `func`'s `requires` clauses in order with its parameters
    /// bound to `args`: the index of the first false one, `None` when all
    /// hold. A trap in a clause is the error.
    pub(crate) fn requires_fail(
        &mut self,
        func: FuncId,
        args: Vec<Value>,
        loc: Loc,
    ) -> Eval<Option<usize>> {
        let Some(f) = self.prog.funcs.get(func as usize) else {
            return internal("an unknown function");
        };
        let Some(c) = &f.contract else {
            return Ok(None);
        };
        self.check_calls(loc)?;
        let mut frame = vec![Value::Unit; f.slots as usize];
        for (p, a) in f.params.iter().zip(args) {
            if let Some(s) = frame.get_mut(p.slot as usize) {
                *s = a;
            }
        }
        let (result, frame) = self.framed(frame, loc, |i| {
            for (k, clause) in c.requires.iter().enumerate() {
                if !i.truth(&clause.cond)? {
                    return Ok(Some(k));
                }
            }
            Ok(None)
        });
        drop(frame);
        self.after_pop(result)
    }

    /// The body of foreign function `func` (DOC-SPEC 8, rule 5): calls
    /// the stand-in the test registered with the frame's parameters, and
    /// puts each `mut` parameter's final value back for the caller. With
    /// none registered the test fails at the call, not as a trap
    /// (decision SI-1); for a `private` one, saying no test can register
    /// one (decision LK-53).
    #[inline(never)]
    fn foreign(&mut self, func: FuncId, private: bool) -> Eval<Value> {
        let Some(f) = self.prog.funcs.get(func as usize) else {
            return internal("an unknown function");
        };
        let at = self.here;
        // A constant is evaluated at compile time, where no foreign code
        // runs (E0263, decision SI-6).
        if self.in_const > 0 && self.checking {
            return fail(Stop::ForeignConst(f.name.clone()), at);
        }
        // The interpreter cannot call C (DOC-SPEC 8), and stand-ins are
        // the test runner's (decision AR-15).
        if self.world.main {
            let under = if self.world.real.is_some() {
                "under the real `Io`"
            } else {
                "outside a test"
            };
            return fail(
                Stop::Unsupported(format!(
                    "not built yet in the bootstrap interpreter: foreign fn `{}` {under} (decision AR-15)",
                    f.name
                )),
                at,
            );
        }
        // Only a test's simulation runs stand-ins: a constant is a
        // compile-time value with no test world (decision SI-6), and an
        // integration test calls the real function, compiled (DOC-SPEC 8,
        // rule 5; SI-5).
        let why = if self.in_const > 0 {
            Some("a foreign call in a constant")
        } else if self.world.integration {
            Some("a foreign call in an integration test")
        } else {
            None
        };
        if let Some(why) = why {
            return fail(
                Stop::Unsupported(format!(
                    "not built yet in the bootstrap interpreter: {why} (foreign code)"
                )),
                at,
            );
        }
        // The world of the first capability argument, else the test's
        // (decision TS-R1).
        let world = f
            .params
            .iter()
            .find_map(
                |p| match self.frames.last().and_then(|fr| fr.get(p.slot as usize)) {
                    Some(Value::Cap(c)) => Some(c.world.clone()),
                    _ => None,
                },
            )
            .unwrap_or_default();
        let was = self.world.switch(world);
        let found = self.world.stand_ins.get(&func).cloned();
        self.world.switch(was);
        let Some(stand_in) = found else {
            let how = if private {
                "it is private to its package, and only a `pub` foreign function can be stood \
                 in for"
            } else {
                "register one with `testing.stand_in`"
            };
            return fail(
                Stop::NoStandIn(format!(
                    "no stand-in for foreign function `{}`: {how}",
                    f.name
                )),
                at,
            );
        };
        // A leading-`Io` stand-in gets the test's (ruling #349).
        let shift = usize::from(stand_in.io);
        let mut args = Vec::with_capacity(f.params.len() + shift);
        if stand_in.io {
            args.push(Cap::of(CapKind::Io, 0));
        }
        let mut mut_at = Vec::new();
        for (k, p) in f.params.iter().enumerate() {
            let v = self.take_slot(p.slot)?;
            // The stand-in is C: a foreign resource it takes is its own,
            // and its abandon action is C's to run (decision SH-4).
            if p.mode == Mode::Take
                && let Value::Res(h) = &v
                && self.world.foreign_ty(h.0).is_some()
            {
                self.world.give_away(h.0);
            }
            args.push(v);
            if p.mode == Mode::Mut {
                mut_at.push(k + shift);
            }
        }
        // The test's `Io` acts on the test's world, whichever world the
        // caller's code runs in.
        let was = stand_in.io.then(|| self.world.switch(WorldRef::default()));
        let (out, mut finals) = if mut_at.is_empty() {
            (self.call_value(&stand_in.with, args, at), Vec::new())
        } else {
            self.call_value_kept(&stand_in.with, args, &mut_at, at)
        };
        if let Some(was) = was {
            self.world.switch(was);
        }
        // After a stop too: the caller's places get these values back.
        for &k in &mut_at {
            let out = finals.get_mut(k).and_then(Option::take);
            if let (Some(p), Some(out)) = (f.params.get(k - shift), out) {
                self.set_slot(p.slot, out)?;
            }
        }
        let v = out?;
        // A foreign resource C gives back is the program's again.
        if !self.world.given.is_empty() {
            let mut back = Vec::new();
            self.foreign_in(&v, false, &mut back);
            for id in back {
                self.world.revive(id);
            }
        }
        Ok(v)
    }

    /// What the running `testing.handle` makes.
    pub(crate) fn made(&self) -> Option<&'p agl_ir::Made> {
        self.std_ref.and_then(|r| r.made.as_ref())
    }

    /// Whether the running `testing.stand_in`'s replacement takes the
    /// test's `Io` first, as the checker accepted it (ruling #349).
    pub(crate) fn leading_io(&self) -> bool {
        self.std_ref.is_some_and(|r| r.leading_io)
    }

    /// The type arguments of the `collections` value the running native
    /// makes.
    pub(crate) fn made_targs(&self) -> agl_ir::TypeArgs {
        self.std_ref.map_or(0, |r| r.targs)
    }

    // ---- foreign resources under simulation (design 275) ----

    /// The foreign slots `v` holds a handle of, in field order: records,
    /// sums, tuples and lists, `Option` and `Result` among them. With
    /// `sole`, only the handles `v` alone holds, under parts `v` alone
    /// holds: what dropping `v` can release.
    fn foreign_in(&self, v: &Value, sole: bool, out: &mut Vec<u32>) {
        let mut stack = vec![v];
        while let Some(v) = stack.pop() {
            match v {
                Value::Res(h)
                    if (!sole || Arc::strong_count(h) == 1)
                        && self.world.foreign_ty(h.0).is_some() =>
                {
                    out.push(h.0);
                }
                Value::Data(d) if !sole || d.sole() => {
                    stack.extend(d.fields.iter().rev());
                }
                Value::Tuple(xs) if !sole || Arc::strong_count(xs) == 1 => {
                    stack.extend(xs.iter().rev());
                }
                Value::List(xs) if !sole || xs.sole() => {
                    stack.extend(xs.iter().rev());
                }
                _ => {}
            }
        }
    }

    /// `out`, after the abandon action of every live foreign slot no
    /// handle holds, newest first (decision SH-3): a frame was popped or a
    /// statement ended. Looks only when a foreign handle was dropped since
    /// it last looked.
    #[inline]
    fn after_pop<T>(&mut self, out: Eval<T>) -> Eval<T> {
        if self.world.live_foreign.is_empty() || !self.world.foreign_dropped() {
            out
        } else {
            self.abandon_dead(out)
        }
    }

    #[inline(never)]
    fn abandon_dead<T>(&mut self, mut out: Eval<T>) -> Eval<T> {
        while let Some(id) = self.world.dead_foreign() {
            let r = self.abandon(id);
            out = merge(out, r);
        }
        // An abandon action may itself have dropped handles.
        self.world.foreign_dropped();
        out
    }

    /// Clears the slots `pats` bind, newest binding first. A foreign
    /// resource a binding's value held that nothing else holds is then
    /// abandoned, its last field first (decision SH-3).
    #[inline(never)]
    fn release_eager(&mut self, pats: &[&Pat]) -> Eval<()> {
        let mut slots = Vec::new();
        for p in pats {
            bound_slots(p, &mut slots);
        }
        let mut out = Ok(());
        for s in slots.into_iter().rev() {
            let Some(v) = self
                .frames
                .last_mut()
                .and_then(|f| f.get_mut(s as usize))
                .map(std::mem::take)
            else {
                continue;
            };
            let mut held = Vec::new();
            self.foreign_in(&v, true, &mut held);
            drop(v);
            for id in held.into_iter().rev() {
                if self.world.foreign_dead(id) {
                    let r = self.abandon(id);
                    out = merge(out, r);
                }
            }
        }
        out
    }

    /// The abandon action of foreign slot `id` under simulation (decision
    /// SH-2): the stand-in the test registered for a destructor binding
    /// of its type, called with a value naming the released slot; with
    /// none, the test fails. Looked up in the test's world, whichever
    /// world made the value (SH-8).
    fn abandon(&mut self, id: u32) -> Eval<()> {
        let Some((ty, made)) = self.world.release_foreign(id) else {
            return Ok(());
        };
        let Some(info) = self.prog.types.get(ty as usize) else {
            return internal("a foreign resource of an unknown type");
        };
        let Shape::Foreign { symbol, destructor } = &info.shape else {
            return internal("a foreign resource of a type that is not foreign");
        };
        let was = self.world.switch(WorldRef::default());
        let found = destructor.and_then(|d| self.world.stand_ins.get(&d).cloned());
        self.world.switch(was);
        let at = self.here;
        // Reported where the value was made: where its scope ends has no
        // place in the IR.
        let Some(stand_in) = found else {
            return fail(
                Stop::NoStandIn(format!(
                    "no stand-in for `{symbol}`, the abandon action of `{}`: bind it with a `foreign fn` and register one with `testing.stand_in`",
                    info.name
                )),
                made,
            );
        };
        let mut args = Vec::with_capacity(2);
        // Its `Io` is of the scope that releases the value, with that
        // scope's deadline and cancellation, acting on the test's world
        // (ruling #368(b)).
        if stand_in.io {
            args.push(Cap::of(CapKind::Io, self.scope));
        }
        // A name for the released slot: not a handle, so its drop does
        // not count as one.
        args.push(Value::Res(Arc::new(value::ResId(id, value::Kind::Std))));
        let was = self.world.switch(WorldRef::default());
        let out = self.call_value(&stand_in.with, args, at).map(drop);
        self.world.switch(was);
        out
    }

    // ---- frames ----

    /// Moves the value out of slot `s`, leaving `()`.
    fn take_slot(&mut self, s: u32) -> Eval<Value> {
        match self.frames.last_mut().and_then(|f| f.get_mut(s as usize)) {
            Some(v) => Ok(std::mem::take(v)),
            None => internal("a local outside its frame"),
        }
    }

    fn slot(&self, s: u32) -> Eval<Value> {
        match self.frames.last().and_then(|f| f.get(s as usize)) {
            Some(v) => Ok(v.clone()),
            None => internal("a local outside its frame"),
        }
    }

    fn set_slot(&mut self, s: u32, v: Value) -> Eval<()> {
        match self.frames.last_mut().and_then(|f| f.get_mut(s as usize)) {
            Some(slot) => {
                *slot = v;
                Ok(())
            }
            None => internal("a local outside its frame"),
        }
    }

    fn write_place(&mut self, p: &Place, new: Value) -> Eval<()> {
        let prog = self.prog;
        let Some(root) = self
            .frames
            .last_mut()
            .and_then(|f| f.get_mut(p.root as usize))
        else {
            return internal("a place outside its frame");
        };
        let mut cur = root;
        for name in &p.fields {
            let Value::Data(d) = cur else {
                return internal("a field of a value that has none");
            };
            let Some(i) = field_index(prog, d, name) else {
                return internal("an unknown field");
            };
            let Some(next) = d.write().fields.get_mut(i) else {
                return internal("an unknown field");
            };
            cur = next;
        }
        *cur = new;
        Ok(())
    }

    /// Built-in `Show` (DOC-SPEC 6, 13): a primitive's or a `Duration`'s;
    /// `Cancelled` as `cancelled`, a `Trap` as `<Kind>: <message>`, and a
    /// std error type as its `string.debug` text (decision SM-6).
    pub(crate) fn show_text(&self, v: &Value) -> Option<String> {
        if let Some(s) = value::show(v) {
            return Some(s);
        }
        let Value::Data(d) = v else {
            return None;
        };
        let pre = &self.prog.prelude;
        if d.ty == pre.cancelled {
            return Some("cancelled".into());
        }
        if d.ty == pre.trap {
            let kind = d.fields.first().map(|k| value::debug(self.prog, k))?;
            let message = match d.fields.get(1)? {
                Value::Str(t) => t.str().to_string(),
                _ => return None,
            };
            return Some(format!("{kind}: {message}"));
        }
        if self.prog.std_types.iter().any(|(_, id)| *id == d.ty) {
            return Some(value::debug(self.prog, v));
        }
        None
    }

    /// Field `name` of `v` as an expression reads it: a record's field,
    /// `t.io`, or a capability's accessor (design 037).
    fn member(&self, v: &Value, name: &str, loc: Loc) -> Eval<Value> {
        match v {
            Value::Test if name == "io" => Ok(Cap::of(CapKind::Io, 0)),
            Value::Cap(c) => {
                let kind = match name {
                    "clock" => CapKind::Clock,
                    "fs" => CapKind::Fs,
                    "rand" => CapKind::Rand,
                    "env" => CapKind::Env,
                    "proc" => CapKind::Proc,
                    "console" => CapKind::Console,
                    "log" => CapKind::Log,
                    "net" => CapKind::Net,
                    "native" => CapKind::Foreign,
                    "io" | "scope" => CapKind::Io,
                    _ => return internal("an unknown capability accessor"),
                };
                Ok(Cap::of_in(kind, c.scope, c.world.clone()))
            }
            Value::Data(d)
                if field_index(self.prog, d, name).is_some()
                    || !self.prog.std_types.iter().any(|(_, id)| *id == d.ty) =>
            {
                self.field(v, name)
            }
            // A field the checker did not type (#149), on a std value whose
            // body lacks it or on a value with no fields: not built rather
            // than an internal error.
            _ => fail(
                Stop::Unsupported(format!(
                    "not built yet in the bootstrap interpreter: `.{name}` of a value the checker does not type yet (#149)"
                )),
                loc,
            ),
        }
    }

    fn field(&self, v: &Value, name: &str) -> Eval<Value> {
        let Value::Data(d) = v else {
            return internal("a field of a value that has none");
        };
        match field_index(self.prog, d, name).and_then(|i| d.fields.get(i)) {
            Some(f) => Ok(f.clone()),
            None => internal("an unknown field"),
        }
    }

    // ---- calls ----

    /// The values of a call's arguments, and the `mut` ones with their
    /// places. Every argument finishes before a `mut` place is read, so a
    /// write made by an argument reaches the callee (DOC-SPEC 5). A `mut`
    /// argument is moved out of its place, which holds `()` until the
    /// copy-out: the callee changes the caller's value in place, with no
    /// second reference to make `Counted::write` copy it (DOC-SPEC 10 rule
    /// 3), and a value it replaces is released then. E0410 keeps a call
    /// from naming a place twice, so no later argument reads a taken one.
    #[inline(never)]
    fn call_args<'a>(&mut self, args: &'a [Arg]) -> Eval<(Vec<Value>, MutPlaces<'a>)> {
        let mut values = Vec::with_capacity(args.len());
        let mut back = Vec::new();
        for (i, a) in args.iter().enumerate() {
            match a {
                Arg::Value(x) => values.push(self.eval(x)?),
                Arg::Mut(p) => {
                    values.push(Value::Unit);
                    back.push((i, p));
                }
            }
        }
        for &(i, p) in &back {
            let v = self.take_place(p)?;
            if let Some(slot) = values.get_mut(i) {
                *slot = v;
            }
        }
        Ok((values, back))
    }

    /// Calls `func`, skipping each `requires` clause `proved` marks
    /// ([`Interp::contracted`]), and copies each `mut` argument out to its
    /// place in `back`.
    fn call(
        &mut self,
        func: FuncId,
        args: Vec<Value>,
        back: &[(usize, &Place)],
        loc: Loc,
        proved: &[bool],
    ) -> Eval<Value> {
        let (v, finals) = self.call_kept(func, args, loc, proved, !back.is_empty());
        if back.is_empty() {
            return v;
        }
        self.copy_out(v, back, finals)
    }

    /// Copy-out: each place in `back` gets the callee's final value for
    /// its `mut` argument, after a stop too, since [`Interp::call_args`]
    /// moved the value out of the place. `out` is the call's outcome.
    #[inline(never)]
    fn copy_out(
        &mut self,
        out: Eval<Value>,
        back: &[(usize, &Place)],
        mut finals: Vec<Option<Value>>,
    ) -> Eval<Value> {
        let mut written = Ok(());
        for &(i, place) in back {
            if let Some(v) = finals.get_mut(i).and_then(Option::take) {
                written = written.and(self.write_place(place, v));
            }
        }
        merge(out, written)
    }

    /// Calls `func`: its result, and the final value of each `mut`
    /// parameter, by position (`None` for the others). A native that
    /// calls a package `mut self` method keeps the changed receiver
    /// (design 044). `proved` is as for [`Interp::contracted`]; only a
    /// direct call ([`Expr::Call`]) passes a non-empty one.
    pub(crate) fn call_out(
        &mut self,
        func: FuncId,
        args: Vec<Value>,
        loc: Loc,
        proved: &[bool],
    ) -> Eval<(Value, Vec<Option<Value>>)> {
        let (v, finals) = self.call_kept(func, args, loc, proved, false);
        v.map(|v| (v, finals))
    }

    /// As [`Interp::call_out`], with the `mut` parameters' final values
    /// beside the outcome. With `keep` they are there after a stop too,
    /// for the places [`Interp::call_args`] moved them from; without it a
    /// stop drops them before the frame's dead foreign resources are
    /// abandoned, as an argument with no place to go back to.
    fn call_kept(
        &mut self,
        func: FuncId,
        args: Vec<Value>,
        loc: Loc,
        proved: &[bool],
        keep: bool,
    ) -> (Eval<Value>, Vec<Option<Value>>) {
        let Some(f) = self.prog.funcs.get(func as usize) else {
            return (internal("an unknown function"), Vec::new());
        };
        // Most callees have no `mut` parameter: nothing to collect.
        let has_mut = f.params.iter().any(|p| p.mode == Mode::Mut);
        let stopped = if let Some(why) = &f.unsupported {
            fail(Stop::Unsupported(why.clone()), loc)
        } else {
            self.check_calls(loc)
        };
        if let Err(e) = stopped {
            let mut args = args;
            let finals = if keep && has_mut {
                mut_finals(&f.params, |i, _| args.get_mut(i).map(std::mem::take))
            } else {
                Vec::new()
            };
            return (Err(e), finals);
        }
        let mut frame = vec![Value::Unit; f.slots as usize];
        for (p, a) in f.params.iter().zip(args) {
            if let Some(s) = frame.get_mut(p.slot as usize) {
                *s = a;
            }
        }
        let (result, mut frame) = self.framed(frame, loc, |i| match &f.contract {
            Some(c) => i.contracted(f, c, proved, loc),
            None => i.body(&f.body),
        });
        let finals = if has_mut && (keep || result.is_ok()) {
            mut_finals(&f.params, |_, p| {
                frame.get_mut(p.slot as usize).map(std::mem::take)
            })
        } else {
            Vec::new()
        };
        drop(frame);
        (self.after_pop(result), finals)
    }

    /// Runs a function body in the frame on top.
    fn body(&mut self, body: &Expr) -> Eval<Value> {
        match self.eval(body) {
            Ok(v) | Err(Flow::Return(v) | Flow::Leave(v)) => Ok(v),
            Err(Flow::Break(_) | Flow::Continue(_)) => {
                fail(Stop::Unsupported(outside_a_loop()), self.here)
            }
            Err(e) => Err(e),
        }
    }

    /// Runs a function body under its contract (DOC-SPEC 12): each
    /// `requires` in order, then each `old(e)` (all on entry, decision
    /// TL-8), the body, and each `ensures` with `result` bound. A false
    /// `requires` is the caller's fault and is reported at the call; a
    /// false `ensures` at its clause. A `requires` clause `i` the call
    /// proves, `proved[i]`, is skipped; a `proved` of another length than
    /// the clauses skips none (design 436).
    fn contracted(
        &mut self,
        f: &agl_ir::Func,
        c: &agl_ir::Contract,
        proved: &[bool],
        call: Loc,
    ) -> Eval<Value> {
        let values: Vec<Value> = c
            .params
            .iter()
            .map(|(_, s)| self.slot(*s))
            .collect::<Eval<_>>()?;
        let aligned = proved.len() == c.requires.len();
        for (i, clause) in c.requires.iter().enumerate() {
            if aligned && proved.get(i) == Some(&true) {
                continue;
            }
            self.requires_checked = self.requires_checked.saturating_add(1);
            if !self.truth(&clause.cond)? {
                let shown: Vec<String> =
                    values.iter().map(|v| value::debug(self.prog, v)).collect();
                let text = broken(c, clause, &shown, None);
                return trap("Contract", text, call);
            }
        }
        // The arguments the body may change or give away, as text for an
        // `ensures` report: the values are dropped so the body's `take` of a
        // resource parameter releases it (NS-9). The rest are read when a
        // clause is false: finding the first entries of a large `Map` in
        // order on every call would cost more than the body.
        let entry: Vec<Option<String>> = if c.ensures.is_empty() {
            Vec::new()
        } else {
            let read = |s: agl_ir::Slot| {
                let mut params = f.params.iter();
                params.any(|p| p.slot == s && p.mode == agl_ir::Mode::Read)
            };
            let params = c.params.iter().zip(&values);
            params
                .map(|((_, s), v)| (!read(*s)).then(|| value::debug(self.prog, v)))
                .collect()
        };
        drop(values);
        for (s, e) in &c.olds {
            let v = self.eval(e)?;
            self.set_slot(*s, v)?;
        }
        let v = self.body(&f.body)?;
        self.set_slot(c.result, v.clone())?;
        for clause in &c.ensures {
            if !self.truth(&clause.cond)? {
                let params = c.params.iter().zip(entry);
                let shown = params
                    .map(|((_, s), text)| match text {
                        Some(text) => Ok(text),
                        None => Ok(value::debug(self.prog, &self.slot(*s)?)),
                    })
                    .collect::<Eval<Vec<String>>>()?;
                let text = broken(c, clause, &shown, Some(&value::debug(self.prog, &v)));
                return trap("Contract", text, clause.loc);
            }
        }
        Ok(v)
    }

    pub(crate) fn constant(&mut self, id: u32) -> Eval<Value> {
        match self.consts.get(id as usize) {
            Some(ConstState::Done(v)) => return Ok(v.clone()),
            Some(ConstState::Failed) => return Err(quiet(Stop::Faulted)),
            Some(ConstState::Running) if self.checking => return Err(quiet(Stop::Cycle(id))),
            Some(ConstState::Running) => {
                let (name, at) = self
                    .prog
                    .consts
                    .get(id as usize)
                    .map_or(("?", Loc::default()), |c| (c.name.as_str(), c.loc));
                return fail(
                    Stop::Unsupported(format!("the constant `{name}` needs its own value")),
                    at,
                );
            }
            Some(ConstState::Unset) => {}
            None => return internal("an unknown constant"),
        }
        let Some(c) = self.prog.consts.get(id as usize) else {
            return internal("an unknown constant");
        };
        if let Some(s) = self.consts.get_mut(id as usize) {
            *s = ConstState::Running;
        }
        self.frames.push(vec![Value::Unit; c.slots as usize]);
        // Under `agl check` each constant has a step budget of its own,
        // so one first read inside another's initializer is not charged
        // to the reader.
        let outer = self.budget.steps();
        if self.checking {
            self.budget.set_steps(0);
        }
        self.in_const += 1;
        let r = match self.eval(&c.body) {
            Ok(v) | Err(Flow::Return(v) | Flow::Leave(v)) => Ok(v),
            Err(e) => Err(e),
        };
        self.in_const -= 1;
        if self.checking {
            self.budget.set_steps(outer);
        }
        self.frames.pop();
        let r = match r {
            Err(Flow::Fail(f)) if self.checking => Err(Flow::Fail(self.attribute(id, f))),
            r => r,
        };
        let state = match &r {
            Ok(v) => ConstState::Done(v.clone()),
            Err(_) if self.checking => ConstState::Failed,
            Err(_) => ConstState::Unset,
        };
        if let Some(s) = self.consts.get_mut(id as usize) {
            *s = state;
        }
        r
    }

    /// Under `agl check`: the failure that ended constant `id`'s
    /// evaluation, after `id` is charged with it when it is the root
    /// cause. A trap, or a read of a constant still being evaluated, is
    /// charged to the innermost constant it ended: the one whose
    /// initializer holds the back edge, as decision CN-2 places a cycle.
    /// Every other constant on the way out stops quietly.
    fn attribute(&mut self, id: u32, f: Failure) -> Failure {
        let kind = match &f.stop {
            Stop::Trap(kind, what) => crate::consts::FaultKind::Trap {
                kind,
                message: what.clone(),
                at: f.loc,
            },
            Stop::Cycle(c) => crate::consts::FaultKind::Cycle { reads: *c },
            Stop::Unfinished => crate::consts::FaultKind::Unfinished {
                budget: self.budget.limits.steps.unwrap_or_default(),
            },
            Stop::ForeignConst(name) => crate::consts::FaultKind::Foreign {
                name: name.clone(),
                at: f.loc,
            },
            Stop::Unsupported(what) if what.starts_with("internal error") => {
                crate::consts::FaultKind::Internal(what.clone())
            }
            _ => return f,
        };
        self.faults.push(crate::consts::ConstFault { id, kind });
        quiet_failure(Stop::Faulted)
    }

    // ---- expressions ----

    pub(crate) fn eval(&mut self, e: &Expr) -> Eval<Value> {
        self.enter(loc_of(e).unwrap_or(self.here))?;
        self.eval_inner(e)
    }

    fn eval_inner(&mut self, e: &Expr) -> Eval<Value> {
        match e {
            Expr::Unit => Ok(Value::Unit),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Char(c) => Ok(Value::Char(*c)),
            Expr::Int(n, ty) => Ok(Value::Int(*n, *ty)),
            Expr::Float(f, ty) => Ok(Value::Float(*f, *ty)),
            Expr::Str(s) => Ok(Value::string(s)),
            Expr::Local(s) => self.slot(*s),
            Expr::Move(p) => self.take_place(p),
            Expr::Const(id) => self.constant(*id),
            Expr::Call {
                func,
                args,
                loc,
                proved,
            } => {
                self.here = *loc;
                let (values, back) = self.call_args(args)?;
                self.here = *loc;
                self.call(*func, values, &back, *loc, proved)
            }
            Expr::Std {
                op,
                args,
                loc,
                ord,
                codec,
                stream,
                overflow,
                ..
            } => {
                // A package `cmp` the native calls may itself call a native
                // that orders another type.
                let outer = std::mem::replace(&mut self.ord, *ord);
                let outer_codec = std::mem::replace(&mut self.codec, *codec);
                let outer_stream = std::mem::replace(&mut self.stream, *stream);
                let r = self.std_call(*op, args, *loc, *overflow);
                self.ord = outer;
                self.codec = outer_codec;
                self.stream = outer_stream;
                r
            }
            Expr::Func(f) => Ok(Value::Func(Callable::Named(*f))),
            Expr::CtorFunc {
                ty, targs, variant, ..
            } => Ok(Value::Func(Callable::Ctor {
                ty: *ty,
                targs: *targs,
                variant: *variant,
            })),
            Expr::StdFunc {
                op,
                ord,
                codec,
                stream,
                ..
            } => Ok(Value::Func(Callable::Std {
                op: *op,
                ord: *ord,
                codec: *codec,
                stream: *stream,
            })),
            Expr::Closure(id) => self.make_closure(*id),
            Expr::CallValue {
                callee,
                args,
                loc,
                forward,
            } => self.call_value_expr(callee, args, *loc, *forward),
            Expr::Format(parts) => {
                let mut out = String::new();
                for p in parts {
                    match &self.eval(p)? {
                        Value::Str(s) => out.push_str(s.str()),
                        _ => return internal("an `f` literal part that is no String"),
                    }
                }
                Ok(Value::string(&out))
            }
            Expr::Show(e) => {
                let v = self.eval(e)?;
                match self.show_text(&v) {
                    Some(s) => Ok(Value::string(&s)),
                    // Only a placeholder whose type the checker left open
                    // reaches here (TY-2, #149).
                    None => fail(
                        Stop::Unsupported(
                            "not built yet in the bootstrap interpreter: `Show` of a value whose type the checker did not settle (#49)".into(),
                        ),
                        self.here,
                    ),
                }
            }
            Expr::Widen { value, to, .. } => match (self.eval(value)?, to) {
                (Value::Int(n, _), Num::Int(t)) if t.range().0 <= n && n <= t.range().1 => {
                    Ok(Value::Int(n, *t))
                }
                // Every type the checker admits holds every code point.
                (Value::Char(c), Num::Int(t)) => Ok(Value::Int(i128::from(u32::from(c)), *t)),
                // The checker admits only `Float32` to `Float`, which is
                // exact, so nothing is rounded.
                (Value::Float(x, _), Num::Float(t)) => Ok(Value::Float(x, *t)),
                // Only a value whose type the checker left open reaches
                // here (#49): it is not converted by guesswork.
                _ => fail(
                    Stop::Unsupported(
                        "not built yet in the bootstrap interpreter: a conversion of a value whose type the checker did not decide (#49)".into(),
                    ),
                    self.here,
                ),
            },
            Expr::RefineOf { check, value } => {
                let v = self.eval(value)?;
                let ok = refine_holds(check, &v);
                Ok(self.option(ok.then_some(v)))
            }
            Expr::Construct {
                ty,
                targs,
                variant,
                args,
            } => {
                let mut fields = Vec::with_capacity(args.len());
                for a in args {
                    fields.push(self.eval(a)?);
                }
                Ok(Value::built(*ty, *targs, *variant, fields))
            }
            Expr::Update {
                ty,
                targs,
                fields,
                base,
            } => {
                let all = self.updated(fields, base)?;
                Ok(Value::built(*ty, *targs, None, all))
            }
            Expr::Cmp { lhs, rhs, loc } => {
                let a = self.eval(lhs)?;
                let b = self.eval(rhs)?;
                match compare(&a, &b) {
                    Some(o) => Ok(self.ordering(o)),
                    None => {
                        self.here = *loc;
                        internal("a built-in `cmp` of values with no built-in order")
                    }
                }
            }
            Expr::OrdTest { op, ord, loc } => {
                let o = self.eval(ord)?;
                self.here = *loc;
                let o = self.ordering_of(&o)?;
                Ok(Value::Bool(holds(*op, o)))
            }
            Expr::Field { base, name, loc } => {
                let v = self.eval(base)?;
                self.member(&v, name, *loc)
            }
            Expr::Tuple(items) => Ok(Value::Tuple(Arc::new(self.eval_all(items)?))),
            Expr::List(items) => Ok(Value::list(self.eval_all(items)?)),
            Expr::Unary {
                op,
                expr,
                loc,
                overflow,
            } => {
                let v = self.eval(expr)?;
                unary(*op, v, *loc, *overflow, &mut self.overflow_checked)
            }
            Expr::Binary {
                op,
                lhs,
                rhs,
                loc,
                overflow,
                ..
            } => {
                let a = self.eval(lhs)?;
                let b = self.eval(rhs)?;
                let checked = &mut self.overflow_checked;
                binary(*op, a, b, *loc, *overflow, self.linked, checked)
            }
            Expr::And(a, b) => {
                if self.truth(a)? {
                    Ok(Value::Bool(self.truth(b)?))
                } else {
                    Ok(Value::Bool(false))
                }
            }
            Expr::Or(a, b) => {
                if self.truth(a)? {
                    Ok(Value::Bool(true))
                } else {
                    Ok(Value::Bool(self.truth(b)?))
                }
            }
            Expr::If { cond, then, els } => {
                if self.truth(cond)? {
                    self.eval(then)
                } else if let Some(e) = els {
                    self.eval(e)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::Match {
                scrutinee,
                arms,
                loc,
            } => {
                let v = self.eval(scrutinee)?;
                for (p, body) in arms {
                    let hit = self.bind(p, &v);
                    if matches!(hit, Ok(true)) {
                        // The pattern holds what the arm needs: the
                        // scrutinee must not keep a resource alive past
                        // the arm's `take` (NS-9).
                        drop(v);
                        let out = self.eval(body);
                        let released = self.release(p);
                        return merge(out, released);
                    }
                    // A failed match may have bound part of the pattern.
                    let released = self.release(p);
                    merge(hit, released)?;
                }
                fail(
                    Stop::Unsupported("internal error: no arm matched".into()),
                    *loc,
                )
            }
            Expr::Block { stmts, tail } => self.block(stmts, tail.as_deref()),
            Expr::Select { arms, els, loc } => {
                let v = self.select(arms, els.as_deref(), *loc)?;
                let site = Site {
                    loc: *loc,
                    what: SiteKind::Named("select"),
                };
                Ok(trace::start_if_missing(self.prog, v, site))
            }
            Expr::Return(v) => {
                let v = match v {
                    Some(x) => self.eval(x)?,
                    None => Value::Unit,
                };
                Err(Flow::Return(v))
            }
            Expr::Break(n) => Err(Flow::Break(*n)),
            Expr::Continue(n) => Err(Flow::Continue(*n)),
            Expr::Try { value: x, loc } => {
                let v = self.eval(x)?;
                let Value::Data(d) = &v else {
                    return internal("`?` on a value that is no Option or Result");
                };
                let ok = d.ty == self.prog.prelude.result || d.ty == self.prog.prelude.option;
                if !ok {
                    return internal("`?` on a value that is no Option or Result");
                }
                if d.variant == Some(0) {
                    match d.fields.first() {
                        Some(inner) => Ok(inner.clone()),
                        None => internal("a `Some` with no value"),
                    }
                } else {
                    let site = Site {
                        loc: *loc,
                        what: SiteKind::Try,
                    };
                    Err(Flow::Leave(trace::append(self.prog, v, site)))
                }
            }
            Expr::ErrAt { value, from, loc } => {
                let v = self.eval(value)?;
                let site = Site {
                    loc: *loc,
                    what: SiteKind::Err,
                };
                let carried = match from {
                    Some(s) => self.slot(*s)?,
                    None => Value::Unit,
                };
                let base = trace::of(self.prog, &carried).map(|t| &**t);
                Ok(trace::continue_from(self.prog, v, base, site))
            }
            Expr::Todo(loc) => trap("Todo", "reached `todo`", *loc),
            Expr::Test {
                op,
                test,
                args,
                loc,
            } => {
                self.eval(test)?;
                let vals = self.eval_all(args)?;
                self.test_op(*op, &vals, *loc)
            }
            Expr::Unsupported { what, loc } => fail(Stop::Unsupported(what.clone()), *loc),
            Expr::Trap { kind, message, loc } => trap(kind, message.clone(), *loc),
            Expr::Foreign { func, private, .. } => self.foreign(*func, *private),
        }
    }

    /// The fields of an [`Expr::Update`]: `fields` evaluated in order, then
    /// `base`, whose other fields the record shares. Out of line, so it adds
    /// nothing to the native frame each nested [`Interp::eval`] takes.
    #[inline(never)]
    fn updated(&mut self, fields: &[(u32, Expr)], base: &Expr) -> Eval<Vec<Value>> {
        let mut written = Vec::with_capacity(fields.len());
        for (i, x) in fields {
            written.push((*i, self.eval(x)?));
        }
        let base = self.eval(base)?;
        let Value::Data(from) = &base else {
            return internal("a record update whose base is no record");
        };
        let mut all = from.fields.clone();
        for (i, v) in written {
            match all.get_mut(i as usize) {
                Some(slot) => *slot = v,
                None => return internal("a record update of an unknown field"),
            }
        }
        Ok(all)
    }

    fn eval_all(&mut self, items: &[Expr]) -> Eval<Vec<Value>> {
        let mut out = Vec::with_capacity(items.len());
        for x in items {
            out.push(self.eval(x)?);
        }
        Ok(out)
    }

    fn truth(&mut self, e: &Expr) -> Eval<bool> {
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            _ => internal("a condition that is no Bool"),
        }
    }

    // ---- statements ----

    fn stmt(&mut self, s: &Stmt) -> Eval<()> {
        match s {
            Stmt::Let(p, e) => {
                let v = self.eval(e)?;
                if self.bind(p, &v)? {
                    Ok(())
                } else {
                    internal("a `let` pattern that did not match")
                }
            }
            Stmt::Assign(place, e) => {
                let v = self.eval(e)?;
                self.write_place(place, v)
            }
            Stmt::While { cond, body, .. } => {
                while self.truth(cond)? {
                    if !self.loop_body(body)? {
                        break;
                    }
                }
                Ok(())
            }
            Stmt::WhileSome {
                pat, value, body, ..
            } => {
                let out = self.while_some(pat, value, body);
                let released = self.release(pat);
                merge(out, released)
            }
            Stmt::ForRange {
                pat,
                low,
                high,
                inclusive,
                body,
                ..
            } => {
                let (Value::Int(lo, ty), Value::Int(hi, _)) = (self.eval(low)?, self.eval(high)?)
                else {
                    return internal("a range bound that is no integer");
                };
                let mut i = lo;
                while i < hi || (*inclusive && i == hi) {
                    self.bind(pat, &Value::Int(i, ty))?;
                    if !self.loop_body(body)? {
                        break;
                    }
                    i += 1;
                }
                Ok(())
            }
            Stmt::ForEach {
                pat,
                items,
                body,
                loc,
                release,
                ..
            } => {
                let out = self.for_each(pat, items, body, *loc, *release);
                let released = self.release(pat);
                merge(out, released)
            }
            Stmt::Guard {
                pat,
                value,
                error,
                trace,
                els,
            } => {
                let v = self.eval(value)?;
                let Value::Data(d) = &v else {
                    return internal("`guard` on a value that is no Option or Result");
                };
                let inner = d.fields.first().cloned().unwrap_or(Value::Unit);
                let ok = d.variant == Some(0);
                // `else` continues the error's trace, as an `Err` arm does
                // (decision TR-7).
                if !ok && let Some(slot) = trace {
                    self.set_slot(*slot, trace::carrier(self.prog, &v))?;
                }
                // Only the binding holds the payload while `else` runs (NS-9).
                drop(v);
                if ok {
                    self.bind(pat, &inner)?;
                    return Ok(());
                }
                if let Some(slot) = error {
                    self.set_slot(*slot, inner)?;
                }
                self.eval(els)?;
                internal("a `guard` whose `else` fell through")
            }
            Stmt::Assert { cond, message, loc } => {
                if self.truth(cond)? {
                    return Ok(());
                }
                match &self.eval(message)? {
                    Value::Str(m) => trap("Assertion", m.str(), *loc),
                    _ => internal("an `assert` message that is no String"),
                }
            }
            Stmt::Expr(e) => self.eval(e).map(|_| ()),
            Stmt::Defer(_) => internal("a `defer` outside a block"),
        }
    }

    /// Runs a block (DOC-SPEC 10, "Defer"). The calls its statements
    /// defer run, last first, when it exits normally: by its end (after
    /// the tail), `return`, `break` or `continue`. A `?` exit or a failure
    /// runs none. A deferred call that itself leaves ends the walk, and
    /// its flow replaces the block's: so a deferred `finish()?` that gives
    /// `Err` is the function's result. Out of line, so an expression that is
    /// no block does not pay for its native frame.
    #[inline(never)]
    fn block(&mut self, stmts: &[Stmt], tail: Option<&Expr>) -> Eval<Value> {
        let out = self.block_deferring(stmts, tail);
        let released = self.release_lets(stmts);
        merge(out, released)
    }

    fn block_deferring<'e>(&mut self, stmts: &'e [Stmt], tail: Option<&Expr>) -> Eval<Value> {
        let mut deferred: Vec<&'e Expr> = Vec::new();
        let out = self.block_body(stmts, tail, &mut deferred);
        if deferred.is_empty() {
            return out;
        }
        match &out {
            Ok(_) | Err(Flow::Return(_) | Flow::Break(_) | Flow::Continue(_)) => {}
            Err(Flow::Leave(_) | Flow::Fail(_)) => return out,
        }
        for call in deferred.iter().rev() {
            self.eval(call)?;
        }
        out
    }

    /// How a `Map` or `Set` made or changed now places its keys: a
    /// constant's the same way in every run (design 962).
    pub(crate) fn keys(&self) -> Keys {
        Keys {
            seed: if self.in_const > 0 {
                CONST_SEED
            } else {
                self.world.table_seed
            },
            linked: self.linked,
        }
    }

    /// A `for` loop over a collection's items; `at` is the iterable's
    /// location.
    fn for_each(
        &mut self,
        pat: &Pat,
        items: &Expr,
        body: &Expr,
        at: Loc,
        release: ItemRelease,
    ) -> Eval<()> {
        // The collection as it was when the loop began; a `Map` gives
        // `(key, value)` (DOC-SPEC 4).
        let collection = self.eval(items)?;
        match &collection {
            Value::List(xs) => {
                let xs = xs.clone();
                drop(collection);
                self.for_items(pat, body, xs, release, |x| x, || Value::Unit)
            }
            Value::Set(xs) => {
                let xs = xs.clone();
                drop(collection);
                self.for_items(pat, body, xs, release, |x| x, || Value::Unit)
            }
            Value::Map(es) => {
                let es = es.clone();
                drop(collection);
                self.for_items(
                    pat,
                    body,
                    es,
                    release,
                    |(k, v)| Value::Tuple(Arc::new(vec![k, v])),
                    || (Value::Unit, Value::Unit),
                )
            }
            // One item per pass, so a loop that breaks ends on an
            // unbounded sequence.
            Value::Seq(_) => {
                // The body's location, else the iterable's (BK-17).
                let loc = loc_of(body).unwrap_or(at);
                let mut c = self.cursor(&collection, loc)?;
                let mut whole = keeps_nothing(release);
                while let Some(item) = self.next(&mut c, loc)? {
                    if !self.for_pass(pat, body, item, &mut whole)? {
                        break;
                    }
                }
                Ok(())
            }
            _ => internal("`for` over a value that is no collection"),
        }
    }

    /// The passes of a `for` over a collection's buffer, read in place
    /// rather than copied first, so a loop that breaks early pays only for
    /// the passes it ran (#123). The buffer does not hold an item its pass
    /// has: while the loop owns it alone, each item is taken out of it, and
    /// those already passed are cleared the first time it does; while
    /// another value shares it, an item is cloned. That value may let go of
    /// the items during a loop that is `WithPassAlone`, which so goes on
    /// with a copy of the buffer after its first pass (MS-16); in any other
    /// loop it keeps them alive.
    fn for_items<B: Buf + Stored>(
        &mut self,
        pat: &Pat,
        body: &Expr,
        mut buf: Counted<B>,
        release: ItemRelease,
        item: impl Fn(B::Item) -> Value,
        blank: impl Fn() -> B::Item,
    ) -> Eval<()> {
        let mut whole = keeps_nothing(release);
        let (mut next, mut cleared) = (0, 0);
        loop {
            let taken = match buf.get_mut() {
                Some(xs) => {
                    while cleared != next {
                        let Some(x) = xs.slot_mut(cleared) else {
                            break;
                        };
                        *x = blank();
                        cleared = xs.after(cleared);
                    }
                    cleared = xs.after(next);
                    xs.slot_mut(next).map(|x| std::mem::replace(x, blank()))
                }
                None => buf.slot(next).cloned(),
            };
            next = buf.after(next);
            let Some(taken) = taken else {
                break;
            };
            if !self.for_pass(pat, body, item(taken), &mut whole)? {
                break;
            }
            let alone = release == ItemRelease::WithPassAlone;
            if alone && !buf.sole() && buf.slot(next).is_some() {
                buf.write();
            }
        }
        Ok(())
    }

    /// One pass of a `for` over `item`. While the body runs the pattern's
    /// bindings hold what it names of the item, alone, so that a change to
    /// a part copies nothing (NS-9), and the pass holds the rest: that goes
    /// after the bindings, on every way out of the pass (MS-15). `whole`
    /// is whether the pattern names all of an item that a program could
    /// tell the release of; if not known yet, the first pass sets it: a
    /// loop's pattern matches every item, so they are all of one shape.
    fn for_pass(
        &mut self,
        pat: &Pat,
        body: &Expr,
        item: Value,
        whole: &mut Option<bool>,
    ) -> Eval<bool> {
        let mut rest = Vec::new();
        if !*whole.get_or_insert_with(|| names_all(self.prog, pat, &item)) {
            unnamed(self.prog, pat, &item, &mut rest);
        }
        self.bind(pat, &item)?;
        drop(item);
        let on = self.pass(pat, body);
        drop(rest);
        on
    }

    /// A `while let Some(..)` loop.
    fn while_some(&mut self, pat: &Pat, value: &Expr, body: &Expr) -> Eval<()> {
        loop {
            let v = self.eval(value)?;
            let Some(inner) = self.some(&v)? else {
                return Ok(());
            };
            self.bind(pat, &inner)?;
            // The pattern holds what the body needs; the value must not
            // keep a resource alive past the body's `take` (NS-9).
            drop((v, inner));
            if !self.pass(pat, body)? {
                return Ok(());
            }
        }
    }

    /// Resets the slots `p` bound, at the end of their scope (TK-10); a
    /// foreign resource released there runs its abandon action now.
    pub(crate) fn release(&mut self, p: &Pat) -> Eval<()> {
        if !self.world.live_foreign.is_empty() {
            return self.release_eager(&[p]);
        }
        if let Some(frame) = self.frames.last_mut() {
            clear_bound(p, frame);
        }
        Ok(())
    }

    /// Releases what the block's `let`s and `guard`s bound, at the end of their scope
    /// (DOC-SPEC 10 rule 1): a channel closes when its last `Sender` is
    /// released, so the release must not wait for the function's end
    /// (design 045, decision TK-10). A foreign resource released there
    /// runs its abandon action now, newest binding first.
    fn release_lets(&mut self, stmts: &[Stmt]) -> Eval<()> {
        let bound = stmts.iter().filter_map(|s| match s {
            Stmt::Let(p, _) | Stmt::Guard { pat: p, .. } => Some(p),
            _ => None,
        });
        if !self.world.live_foreign.is_empty() {
            let pats: Vec<&Pat> = bound.collect();
            return self.release_eager(&pats);
        }
        if let Some(frame) = self.frames.last_mut() {
            bound.for_each(|p| clear_bound(p, frame));
        }
        Ok(())
    }

    /// A block's statements and tail, gathering what they defer.
    fn block_body<'e>(
        &mut self,
        stmts: &'e [Stmt],
        tail: Option<&Expr>,
        deferred: &mut Vec<&'e Expr>,
    ) -> Eval<Value> {
        for s in stmts {
            match s {
                Stmt::Defer(call) => deferred.push(call),
                other => {
                    self.stmt(other)?;
                    // A temporary foreign resource ends with its statement.
                    self.after_pop(Ok(()))?;
                }
            }
        }
        match tail {
            Some(t) => self.eval(t),
            None => Ok(Value::Unit),
        }
    }

    /// One pass of a loop whose pattern `pat` binds the item: the body,
    /// then the pattern's release, as its scope is the body (TK-10), so a
    /// foreign resource the pass bound runs its abandon action before the
    /// next pass begins (design 275).
    fn pass(&mut self, pat: &Pat, body: &Expr) -> Eval<bool> {
        let out = self.loop_body(body);
        let released = self.release(pat);
        merge(out, released)
    }

    /// Runs a loop body: `false` when it breaks. A jump that acts on a loop
    /// outside this one leaves it, with one loop fewer to go.
    fn loop_body(&mut self, body: &Expr) -> Eval<bool> {
        match self.eval(body) {
            Ok(_) | Err(Flow::Continue(0)) => Ok(true),
            Err(Flow::Break(0)) => Ok(false),
            Err(Flow::Break(n)) => Err(Flow::Break(n - 1)),
            Err(Flow::Continue(n)) => Err(Flow::Continue(n - 1)),
            Err(e) => Err(e),
        }
    }

    /// The value inside a `Some`, or `None` for `None`.
    fn some(&self, v: &Value) -> Eval<Option<Value>> {
        match v {
            Value::Data(d) if d.ty == self.prog.prelude.option => Ok(if d.variant == Some(0) {
                d.fields.first().cloned()
            } else {
                None
            }),
            _ => internal("`while let` on a value that is no Option"),
        }
    }

    // ---- patterns ----

    /// Matches `v` against `p`, binding its names: whether it matched.
    pub(crate) fn bind(&mut self, p: &Pat, v: &Value) -> Eval<bool> {
        match p {
            Pat::Wild => Ok(true),
            Pat::Bind(s) => {
                self.set_slot(*s, v.clone())?;
                Ok(true)
            }
            Pat::Int(n) => Ok(matches!(v, Value::Int(m, _) if m == n)),
            Pat::Str(s) => Ok(matches!(v, Value::Str(t) if t.str() == s)),
            Pat::Bool(b) => Ok(matches!(v, Value::Bool(c) if c == b)),
            Pat::Unit => Ok(true),
            Pat::Range {
                low,
                high,
                inclusive,
            } => Ok(match v {
                Value::Int(n, _) => n >= low && (n < high || (*inclusive && n == high)),
                _ => false,
            }),
            Pat::Chars {
                low,
                high,
                inclusive,
            } => Ok(match v {
                Value::Char(c) => c >= low && (c < high || (*inclusive && c == high)),
                _ => false,
            }),
            Pat::Tuple(ps) => {
                let Value::Tuple(vs) = v else {
                    return Ok(false);
                };
                if ps.len() != vs.len() {
                    return Ok(false);
                }
                for (p, x) in ps.iter().zip(vs.iter()) {
                    if !self.bind(p, x)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Pat::Ctor { name, fields } => {
                let Value::Data(d) = v else {
                    return Ok(false);
                };
                if data_name(self.prog, d) != name {
                    return Ok(false);
                }
                for (key, p) in fields {
                    let x = key_index(self.prog, d, key).and_then(|i| d.fields.get(i));
                    let Some(x) = x.cloned() else {
                        return internal("a pattern field the value lacks");
                    };
                    if !self.bind(p, &x)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Pat::Is { ty, targs, pat } => match v {
                Value::Data(d) if d.ty == *ty && value::same_args(d.targs, *targs) => {
                    self.bind(pat, v)
                }
                _ => Ok(false),
            },
            Pat::Traced { slot, pat } => {
                if !self.bind(pat, v)? {
                    return Ok(false);
                }
                self.set_slot(*slot, trace::carrier(self.prog, v))?;
                Ok(true)
            }
            Pat::Unsupported { what, loc } => fail(Stop::Unsupported(what.clone()), *loc),
        }
    }

    // ---- std natives and function values ----

    /// A std call: the receiver and arguments left to right, a `mut self`
    /// receiver taken out of its place so the native updates it in place
    /// when it is its only owner (DOC-SPEC 15), and put back after. A
    /// proved `abs` (design 437), the one member that can be, builds its
    /// receiver's magnitude with no range check. Out of line, as
    /// [`Interp::block`] is.
    #[inline(never)]
    fn std_call(&mut self, op: u32, args: &[Arg], loc: Loc, overflow: Overflow) -> Eval<Value> {
        if overflow == Overflow::Proved
            && let [Arg::Value(x)] = args
        {
            return match self.eval(x)? {
                Value::Int(n, ty) => int_result(n.checked_abs(), ty, loc, overflow),
                _ => internal("a proved `abs` of a value that is not an integer"),
            };
        }
        count(overflow, &mut self.overflow_checked);
        let loc = match self.calls.last() {
            Some(site) if loc == Loc::DYNAMIC => *site,
            _ => loc,
        };
        let mut values = Vec::with_capacity(args.len());
        let mut back = Vec::new();
        for (i, a) in args.iter().enumerate() {
            match a {
                Arg::Value(x) => values.push(self.eval(x)?),
                Arg::Mut(p) => {
                    values.push(Value::Unit);
                    back.push((i, p));
                }
            }
        }
        for &(i, p) in &back {
            let v = self.take_place(p)?;
            if let Some(slot) = values.get_mut(i) {
                *slot = v;
            }
        }
        self.here = loc;
        let result = self.native(op, &mut values, loc);
        for &(i, p) in &back {
            let v = values.get_mut(i).map(std::mem::take).unwrap_or(Value::Unit);
            self.write_place(p, v)?;
        }
        result
    }

    /// Runs the native of std member `op` on `values`.
    fn native(&mut self, op: u32, values: &mut [Value], loc: Loc) -> Eval<Value> {
        let prog = self.prog;
        let owner = prog.std.get(op as usize).map_or("", |r| r.owner.as_str());
        let Some(f) = self.natives.get(op as usize).copied().flatten() else {
            return internal("a std member with no native");
        };
        let site = Site {
            loc,
            what: SiteKind::Std(op),
        };
        // `map_err` continues the receiver's trace (DOC-SPEC 9).
        let receiver = match values.first() {
            Some(v) if self.map_err == Some(op) => trace::of(prog, v).cloned(),
            _ => None,
        };
        // A native acts on the world of its first capability (TS-R1); one
        // that would start a task is refused there.
        let first = values.iter().find_map(|v| match v {
            Value::Cap(c) => Some(&c.world),
            _ => None,
        });
        let world = first.filter(|w| !w.is_test()).cloned();
        let out = match world {
            None => self.run_native(f, op, owner, values, loc)?,
            Some(k) => {
                let name = prog.std.get(op as usize).map_or("", |r| r.name.as_str());
                if SPAWNS.contains(&(owner, name)) {
                    return fail(
                        Stop::Misuse(format!(
                            "no task runs in a second simulated world: `{owner}.{name}` needs the test's `Io`"
                        )),
                        loc,
                    );
                }
                let was = self.world.switch(k);
                let out = self.run_native(f, op, owner, values, loc);
                self.world.switch(was);
                out?
            }
        };
        Ok(match receiver {
            Some(base) => trace::continue_from(prog, out, Some(&*base), site),
            None => trace::start_if_missing(prog, out, site),
        })
    }

    /// Calls `f`, the native of std member `op`. A native may run a package
    /// function that calls others, a `cmp` say, and read [`Self::std_ref`]
    /// after it, so each call puts back the reference it found.
    fn run_native(
        &mut self,
        f: Native,
        op: u32,
        owner: &str,
        values: &mut [Value],
        loc: Loc,
    ) -> Eval<Value> {
        let outer = std::mem::replace(&mut self.std_ref, self.prog.std.get(op as usize));
        let out = f(self, owner, values, loc);
        self.std_ref = outer;
        out
    }

    /// Moves the value out of place `p`, leaving `()` there.
    fn take_place(&mut self, p: &Place) -> Eval<Value> {
        let prog = self.prog;
        let Some(root) = self
            .frames
            .last_mut()
            .and_then(|f| f.get_mut(p.root as usize))
        else {
            return internal("a place outside its frame");
        };
        let mut cur = root;
        for name in &p.fields {
            let Value::Data(d) = cur else {
                return internal("a field of a value that has none");
            };
            let Some(i) = field_index(prog, d, name) else {
                return internal("an unknown field");
            };
            let Some(next) = d.write().fields.get_mut(i) else {
                return internal("an unknown field");
            };
            cur = next;
        }
        Ok(std::mem::take(cur))
    }

    /// Calls a function value with `args`.
    pub(crate) fn call_value(&mut self, f: &Value, args: Vec<Value>, loc: Loc) -> Eval<Value> {
        match f {
            Value::Func(Callable::Named(id)) => self.call(*id, args, &[], loc, &[]),
            Value::Func(Callable::Ctor { ty, targs, variant }) => {
                let v = Value::built(*ty, *targs, *variant, args);
                let site = Site {
                    loc,
                    what: SiteKind::Err,
                };
                Ok(trace::start_if_missing(self.prog, v, site))
            }
            Value::Func(Callable::Std {
                op,
                ord,
                codec,
                stream,
            }) => {
                let mut args = args;
                let outer = std::mem::replace(&mut self.ord, *ord);
                let outer_codec = std::mem::replace(&mut self.codec, *codec);
                let outer_stream = std::mem::replace(&mut self.stream, *stream);
                let r = self.native(*op, &mut args, loc);
                self.ord = outer;
                self.codec = outer_codec;
                self.stream = outer_stream;
                r
            }
            Value::Func(Callable::Closure(c)) => self.call_closure(c, args, loc),
            Value::Func(Callable::Pump(p)) => crate::natives::pump(self, p, loc),
            Value::Func(Callable::Served(s)) => crate::natives::served(self, s, args, loc),
            _ => internal("a call of a value that is no function"),
        }
    }

    /// `callee(args)` through a function value; a `mut` argument gets the
    /// callee's final value back. With `forward` the call takes the place of
    /// the running frame on the call stack. Kept out of `eval`, whose frame
    /// every level of a deep recursion pays for.
    #[inline(never)]
    fn call_value_expr(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        loc: Loc,
        forward: bool,
    ) -> Eval<Value> {
        let f = self.eval(callee)?;
        let (values, back) = self.call_args(args)?;
        if forward && let Some(site) = self.calls.pop() {
            let mut out = self.call_evaluated(&f, values, &back, site);
            self.note_stack(&mut out);
            self.calls.push(site);
            return out;
        }
        self.call_evaluated(&f, values, &back, loc)
    }

    /// [`Interp::call_value_expr`] with everything evaluated.
    fn call_evaluated(
        &mut self,
        f: &Value,
        values: Vec<Value>,
        back: &[(usize, &Place)],
        loc: Loc,
    ) -> Eval<Value> {
        self.here = loc;
        if back.is_empty() {
            return self.call_value(f, values, loc);
        }
        let mut_at: Vec<usize> = back.iter().map(|&(i, _)| i).collect();
        let (v, finals) = self.call_value_kept(f, values, &mut_at, loc);
        self.copy_out(v, back, finals)
    }

    /// Calls function value `f`, whose last parameter alone is `mut`, with
    /// `args`: how it ended, and that parameter's final value, after a stop
    /// too (`Locked.with`).
    pub(crate) fn call_mut(
        &mut self,
        f: &Value,
        args: Vec<Value>,
        loc: Loc,
    ) -> (Eval<Value>, Value) {
        let last = args.len().saturating_sub(1);
        let (v, mut finals) = self.call_value_kept(f, args, &[last], loc);
        (v, finals.pop().flatten().unwrap_or_default())
    }

    /// Calls function value `f` with `args`, of which those at `mut_at`
    /// are `mut`: how it ended, and the final value of each `mut` parameter
    /// by position (`None` for the others), after a stop too, as
    /// [`Interp::call_kept`] with `keep`.
    fn call_value_kept(
        &mut self,
        f: &Value,
        mut args: Vec<Value>,
        mut_at: &[usize],
        loc: Loc,
    ) -> (Eval<Value>, Vec<Option<Value>>) {
        let c = match f {
            Value::Func(Callable::Named(id)) => return self.call_kept(*id, args, loc, &[], true),
            Value::Func(Callable::Closure(c)) => c,
            _ => {
                return (
                    internal("a `mut` call of a value that is neither a function nor a closure"),
                    Vec::new(),
                );
            }
        };
        let Some(l) = self.prog.lambdas.get(c.lambda as usize) else {
            return (internal("an unknown lambda"), Vec::new());
        };
        let mut slots = Vec::with_capacity(mut_at.len());
        for &i in mut_at {
            match l.params.get(i) {
                Some(Pat::Bind(slot)) => slots.push((i, *slot)),
                _ => return (internal("a `mut` parameter that is no name"), Vec::new()),
            }
        }
        let mut finals = vec![None; l.params.len()];
        let frame = match self.check_calls(loc).and_then(|()| closure_frame(c, l)) {
            Ok(frame) => frame,
            Err(e) => {
                for &(i, _) in &slots {
                    if let (Some(out), Some(a)) = (finals.get_mut(i), args.get_mut(i)) {
                        *out = Some(std::mem::take(a));
                    }
                }
                return (Err(e), finals);
            }
        };
        let (result, mut frame) = self.framed(frame, loc, |i| i.closure_body(l, args));
        for (i, slot) in slots {
            if let Some(out) = finals.get_mut(i) {
                *out = frame.get_mut(slot as usize).map(std::mem::take);
            }
        }
        drop(frame);
        (self.after_pop(result), finals)
    }

    /// Closure `id` over the running frame: its captures copied, and those
    /// it takes moved out (NS-9). Kept out of `eval`, whose frame every
    /// level of a deep recursion pays for.
    #[inline(never)]
    fn make_closure(&mut self, id: u32) -> Eval<Value> {
        let Some(l) = self.prog.lambdas.get(id as usize) else {
            return internal("an unknown lambda");
        };
        let mut captured = Vec::with_capacity(l.captures.len());
        let mut taken = Vec::new();
        for &(outer, inner) in &l.captures {
            if l.takes.contains(&outer) {
                taken.push((inner, self.take_slot(outer)?));
            } else {
                captured.push((inner, self.slot(outer)?));
            }
        }
        Ok(Value::Func(Callable::Closure(Arc::new(Closure {
            lambda: id,
            captured,
            taken: std::sync::Mutex::new(taken),
        }))))
    }

    /// Calls closure `c`: a fresh frame holding its captures, each
    /// parameter matched against its argument, then the body. `return`
    /// and `?` leave the closure only (DOC-SPEC 7).
    fn call_closure(&mut self, c: &Closure, args: Vec<Value>, loc: Loc) -> Eval<Value> {
        let Some(l) = self.prog.lambdas.get(c.lambda as usize) else {
            return internal("an unknown lambda");
        };
        self.check_calls(loc)?;
        let frame = closure_frame(c, l)?;
        let (result, frame) = self.framed(frame, loc, |i| i.closure_body(l, args));
        drop(frame);
        self.after_pop(result)
    }

    /// Runs `run` in `frame`, called at `loc`: its result and the frame
    /// as it ended. A trap leaving the innermost frame records the call
    /// sites then open (decision TR-6).
    fn framed<T>(
        &mut self,
        frame: Vec<Value>,
        loc: Loc,
        run: impl FnOnce(&mut Self) -> Eval<T>,
    ) -> (Eval<T>, Vec<Value>) {
        self.frames.push(frame);
        self.calls.push(loc);
        let mut result = run(self);
        self.note_stack(&mut result);
        self.calls.pop();
        (result, self.frames.pop().unwrap_or_default())
    }

    /// Records the call sites now open in a trap that has none yet.
    fn note_stack<T>(&self, result: &mut Eval<T>) {
        if let Err(Flow::Fail(f)) = result
            && matches!(f.stop, Stop::Trap(..))
            && f.stack.is_none()
        {
            f.stack = Some(self.calls.as_slice().into());
        }
    }

    fn closure_body(&mut self, l: &agl_ir::Lambda, args: Vec<Value>) -> Eval<Value> {
        if l.params.len() != args.len() {
            return internal("a closure called with the wrong number of arguments");
        }
        // Each argument is dropped once bound: only the parameter holds
        // it while the body runs (NS-9).
        for (p, a) in l.params.iter().zip(args) {
            if !self.bind(p, &a)? {
                return internal("a closure parameter pattern that did not match");
            }
        }
        match self.eval(&l.body) {
            Ok(v) | Err(Flow::Return(v) | Flow::Leave(v)) => Ok(v),
            Err(Flow::Break(_) | Flow::Continue(_)) => {
                fail(Stop::Unsupported(outside_a_loop()), self.here)
            }
            Err(e) => Err(e),
        }
    }

    /// `Some(v)` or `None`.
    pub(crate) fn option(&self, v: Option<Value>) -> Value {
        let ty = self.prog.prelude.option;
        match v {
            Some(v) => Value::data(ty, Some(0), vec![v]),
            None => Value::data(ty, Some(1), Vec::new()),
        }
    }

    /// An `Ordering` value.
    pub(crate) fn ordering(&self, o: Ordering) -> Value {
        let v = match o {
            Ordering::Less => 0,
            Ordering::Equal => 1,
            Ordering::Greater => 2,
        };
        Value::data(self.prog.prelude.ordering, Some(v), Vec::new())
    }

    /// The order an `Ordering` value names.
    pub(crate) fn ordering_of(&self, v: &Value) -> Eval<Ordering> {
        match v {
            Value::Data(d) if d.ty == self.prog.prelude.ordering => match d.variant {
                Some(0) => Ok(Ordering::Less),
                Some(1) => Ok(Ordering::Equal),
                Some(2) => Ok(Ordering::Greater),
                _ => internal("an `Ordering` with no variant"),
            },
            _ => internal("a `cmp` that gave no `Ordering`"),
        }
    }

    /// The order of `a` and `b` that the running native uses (design 034):
    /// a package `cmp`, which may trap, or the built-in one. A native that
    /// orders with no order chosen is missing from the checker's list of
    /// members that order (decision DI-F1).
    pub(crate) fn order(&mut self, a: &Value, b: &Value, loc: Loc) -> Eval<Ordering> {
        match self.ord {
            Some(OrdBy::Func(f)) => {
                let o = self.call(f, vec![a.clone(), b.clone()], &[], loc, &[])?;
                self.ordering_of(&o)
            }
            Some(OrdBy::Builtin) => match compare(a, b) {
                Some(o) => Ok(o),
                None => internal("an order of values with no built-in order"),
            },
            None => internal("an order the lowering did not choose"),
        }
    }

    /// Whether a record made of `fields` holds its invariant `h` (DOC-SPEC
    /// 12, "Type invariants"). A trap in the clause passes on.
    pub(crate) fn holds(&mut self, h: &agl_ir::Holds, fields: &[Value], loc: Loc) -> Eval<bool> {
        match self.call(h.func, fields.to_vec(), &[], loc, &[])? {
            Value::Bool(b) => Ok(b),
            _ => internal("an invariant that is no `Bool`"),
        }
    }

    /// `Ok(v)` or `Err(e)`.
    pub(crate) fn result(&self, r: Result<Value, Value>) -> Value {
        let ty = self.prog.prelude.result;
        match r {
            Ok(v) => Value::data(ty, Some(0), vec![v]),
            Err(e) => Value::data(ty, Some(1), vec![e]),
        }
    }

    // ---- the simulated world (design 037) ----

    pub(crate) fn prog(&self) -> &'p Program {
        self.prog
    }

    /// `Err(Cancelled)` as a `Result`.
    pub(crate) fn cancelled(&self) -> Value {
        let c = Value::data(self.prog.prelude.cancelled, Some(0), Vec::new());
        self.result(Err(c))
    }

    /// `Ok(())`, or `Err(Cancelled)` when `live` is false.
    pub(crate) fn unit_or_cancelled(&self, live: bool) -> Value {
        if live {
            self.result(Ok(Value::Unit))
        } else {
            self.cancelled()
        }
    }

    /// A value of std type `ty` (`fs.Error`): its variant `variant`, or the
    /// record when `variant` is empty.
    pub(crate) fn std_value(&self, ty: &str, variant: &str, fields: Vec<Value>) -> Eval<Value> {
        let Some(id) = self.prog.std_type(ty) else {
            return internal("a std type the program does not hold");
        };
        let v = match self.prog.types.get(id as usize).map(|t| &t.shape) {
            Some(Shape::Sum(vs)) => match vs.iter().position(|v| v.name == variant) {
                Some(i) => u32::try_from(i).ok(),
                None => return internal("a std variant the type does not hold"),
            },
            _ => None,
        };
        Ok(Value::data(id, v, fields))
    }

    /// `trap.raise()` at `loc` (DOC-SPEC 9): stops as `trap` did, with its
    /// kind, message, location and trace.
    pub(crate) fn raise_again(&self, trap: &Value, loc: Loc) -> Eval<Value> {
        let Value::Data(d) = trap else {
            return internal("a `raise` of a value that is no trap");
        };
        let [
            kind,
            Value::Str(message),
            Value::Str(location),
            Value::List(trace),
        ] = d.fields.as_slice()
        else {
            return internal("a trap with other fields");
        };
        let kind = value::debug(self.prog, kind);
        let Some(kind) = TRAP_KINDS.into_iter().find(|k| *k == kind) else {
            return internal("a trap of an unknown kind");
        };
        let mut lines = Vec::with_capacity(trace.len());
        for t in trace.iter() {
            let Value::Str(t) = t else {
                return internal("a trap's trace that is no text");
            };
            lines.push(t.str().to_string());
        }
        Err(Flow::Fail(Failure {
            stop: Stop::Trap(kind, message.str().to_string()),
            loc: Some(loc),
            stack: None,
            raised: Some(Box::new(TrapPlace {
                location: location.str().to_string(),
                trace: lines,
            })),
        }))
    }

    /// The prelude `Trap` value of a trap of `kind` raised at `place`
    /// (DOC-SPEC 9; decisions SM-11 and TR-6).
    pub(crate) fn trap_value(&self, kind: &str, message: &str, place: &TrapPlace) -> Eval<Value> {
        let pre = &self.prog.prelude;
        let names = match self
            .prog
            .types
            .get(pre.trap_kind as usize)
            .map(|t| &t.shape)
        {
            Some(Shape::Sum(vs)) => vs,
            _ => return internal("the prelude `TrapKind`"),
        };
        let Some(k) = names.iter().position(|v| v.name == kind) else {
            return internal("a trap of an unknown kind");
        };
        let trace = place.trace.iter().map(|p| Value::string(p)).collect();
        // DOC-SPEC 9's order, which lowering's `Trap` shape also follows
        // (agl-check `trap_fields`; pinned by `test/0056-hand-built-trap`).
        let fields = vec![
            Value::data(pre.trap_kind, u32::try_from(k).ok(), Vec::new()),
            Value::string(message),
            Value::string(&place.location),
            Value::list(trace),
        ];
        Ok(Value::data(pre.trap, None, fields))
    }

    // ---- the Test API ----

    fn test_op(&mut self, op: TestOp, args: &[Value], loc: Loc) -> Eval<Value> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Unit);
        match op {
            TestOp::Equal => {
                let (got, want) = (arg(0), arg(1));
                if !equal(&got, &want, self.linked) {
                    self.reports.push(Report {
                        loc,
                        lines: vec![
                            "t.equal: the values differ".into(),
                            format!("  got:  {}", value::debug(self.prog, &got)),
                            format!("  want: {}", value::debug(self.prog, &want)),
                        ],
                        trails: false,
                    });
                }
            }
            TestOp::NotEqual => {
                let (got, unwanted) = (arg(0), arg(1));
                if equal(&got, &unwanted, self.linked) {
                    self.reports.push(Report {
                        loc,
                        lines: vec![
                            "t.not_equal: the values are equal".into(),
                            format!("  got:  {}", value::debug(self.prog, &got)),
                        ],
                        trails: false,
                    });
                }
            }
            TestOp::Check => {
                if !matches!(arg(0), Value::Bool(true)) {
                    let reason = match &arg(1) {
                        Value::Str(s) => s.str().to_string(),
                        _ => String::new(),
                    };
                    self.reports.push(Report {
                        loc,
                        lines: vec![format!("t.check: {reason}")],
                        trails: false,
                    });
                }
            }
            TestOp::Simulated => {
                // The seed's 64-bit two's complement, as `Seeded.from`.
                let seed = match arg(0) {
                    Value::Int(n, _) => i64::try_from(n)
                        .map(|n| u64::from_ne_bytes(n.to_ne_bytes()))
                        .unwrap_or_default(),
                    _ => return internal("a seed that is no Int"),
                };
                let k = self.world.add_world(seed);
                return Ok(Cap::of_in(CapKind::Io, 0, k));
            }
            TestOp::Fail => {
                let reason = match &arg(0) {
                    Value::Str(s) => s.str().to_string(),
                    _ => String::new(),
                };
                return fail(Stop::Fail(reason), loc);
            }
            TestOp::Forall(c) => return self.forall(c, args, loc),
        }
        Ok(Value::Unit)
    }
}

/// The std members that start tasks, which a second world refuses
/// (DOC-SPEC 11: no task runs in it).
const SPAWNS: &[(&str, &str)] = &[
    ("Io", "group"),
    ("task", "each"),
    ("net", "serve"),
    ("http", "serve"),
];

/// The `mut` arguments of a call: each one's position and place.
type MutPlaces<'a> = Vec<(usize, &'a Place)>;

/// The final value of each `mut` parameter in `params`, by position
/// (`None` for the others), as `take` gives it.
fn mut_finals(
    params: &[agl_ir::Param],
    mut take: impl FnMut(usize, &agl_ir::Param) -> Option<Value>,
) -> Vec<Option<Value>> {
    params
        .iter()
        .enumerate()
        .map(|(i, p)| (p.mode == Mode::Mut).then(|| take(i, p)).flatten())
        .collect()
}

/// The stop for value `v` outside refinement `name`, whose check is
/// `check`: E0700 would have rejected the program, and it is not built
/// (decision RC-1), so the test ends as not built rather than trapping.
pub(crate) fn unproved(name: &str, check: Refine, v: &Value) -> Stop {
    let bounds = |low: Option<String>, high: Option<String>, inclusive: bool| {
        let op = if inclusive { "..=" } else { "..<" };
        format!(
            "{}{}{}",
            low.unwrap_or_default(),
            if high.is_some() { op } else { ".." },
            high.unwrap_or_default()
        )
    };
    let (range, got) = match (check, v) {
        (Refine::Int { low, high }, Value::Int(n, _)) => (
            format!(
                "is {}",
                bounds(
                    low.map(|l| l.to_string()),
                    high.map(|h| h.to_string()),
                    true
                )
            ),
            format!("the value is {n}"),
        ),
        (
            Refine::Float {
                low,
                high,
                high_inclusive,
            },
            Value::Float(f, ty),
        ) => (
            format!(
                "is {}",
                bounds(
                    low.map(|l| crate::value::float_debug(l, *ty)),
                    high.map(|h| crate::value::float_debug(h, *ty)),
                    high_inclusive
                )
            ),
            format!("the value is {}", crate::value::float_debug(*f, *ty)),
        ),
        (Refine::Len { low, high }, v) => {
            let n = match v {
                Value::Str(t) => t.scalar_len(),
                Value::Bytes(t) => t.bytes().len(),
                Value::List(xs) => xs.len(),
                _ => 0,
            };
            (
                format!(
                    "has a length of {}",
                    bounds(
                        low.map(|l| l.to_string()),
                        high.map(|h| h.to_string()),
                        true
                    )
                ),
                format!("the value's length is {n}"),
            )
        }
        (
            Refine::Matching {
                patterns,
                low,
                high,
            },
            _,
        ) => {
            let mut shown: Vec<String> = patterns
                .iter()
                .map(|p| format!("matching {:?}", p.source()))
                .collect();
            if low.is_some() || high.is_some() {
                shown.push(format!(
                    "a length of {}",
                    bounds(
                        low.map(|l| l.to_string()),
                        high.map(|h| h.to_string()),
                        true
                    )
                ));
            }
            (
                format!("is {}", shown.join(" and ")),
                "the value is not".into(),
            )
        }
        _ => ("has a range".into(), "the value is of another kind".into()),
    };
    Stop::Unsupported(format!(
        "refinement not proved: `{name}` {range}, and {got} (a std constructor's fields are not checked yet, #149)"
    ))
}

/// Whether `v` lies in refinement `r` (DOC-SPEC 12). A float is placed
/// by DOC-SPEC 4's total order: NaN sorts last, so it lies in a range
/// with no upper bound and in no other, and `-0.0` equals `0.0`.
pub(crate) fn refine_holds(r: &Refine, v: &Value) -> bool {
    let within = |n: i128, low: Option<i128>, high: Option<i128>| {
        low.is_none_or(|l| n >= l) && high.is_none_or(|h| n <= h)
    };
    match (r, v) {
        (Refine::Matching { .. }, Value::Str(t)) => r.holds_str(t.str()).unwrap_or(false),
        (&Refine::Int { low, high }, Value::Int(n, _)) => within(*n, low, high),
        (
            &Refine::Float {
                low,
                high,
                high_inclusive,
            },
            Value::Float(f, _),
        ) => {
            let at = |b: f64| crate::value::float_cmp(*f, b);
            low.is_none_or(|l| at(l).is_ge())
                && high.is_none_or(|h| {
                    if high_inclusive {
                        at(h).is_le()
                    } else {
                        at(h).is_lt()
                    }
                })
        }
        (Refine::Len { .. }, v) => {
            let n = match v {
                Value::Str(t) => t.scalar_len(),
                Value::Bytes(t) => t.bytes().len(),
                Value::List(xs) => xs.len(),
                Value::Set(xs) => xs.len(),
                Value::Map(es) => es.len(),
                _ => return false,
            };
            r.length_fits(n)
        }
        _ => false,
    }
}

/// The report of a false clause: the clause as written, then each
/// argument's value on entry, then `result` for an `ensures`.
fn broken(
    c: &agl_ir::Contract,
    clause: &agl_ir::Clause,
    entry: &[String],
    result: Option<&str>,
) -> String {
    let mut parts: Vec<String> = c
        .params
        .iter()
        .zip(entry)
        .map(|((name, _), v)| format!("{name} = {v}"))
        .collect();
    if let Some(r) = result {
        parts.push(format!("result = {r}"));
    }
    let what = c.broken(clause);
    if parts.is_empty() {
        what
    } else {
        format!("{what}; {}", parts.join(", "))
    }
}

/// A buffer a `for` walks in place ([`Interp::for_items`]), by positions
/// it cannot see into: a position stays valid while only the walk changes
/// the buffer, and blanking an item changes no position. The first item's
/// is 0.
trait Buf {
    type Item: Clone;
    /// The position after `at`; past the last item it reads as nothing.
    fn after(&self, at: usize) -> usize;
    fn slot(&self, at: usize) -> Option<&Self::Item>;
    fn slot_mut(&mut self, at: usize) -> Option<&mut Self::Item>;
}

impl<T: Clone> Buf for Vec<T> {
    type Item = T;
    fn after(&self, at: usize) -> usize {
        at.saturating_add(1)
    }
    fn slot(&self, at: usize) -> Option<&T> {
        self.get(at)
    }
    fn slot_mut(&mut self, at: usize) -> Option<&mut T> {
        self.get_mut(at)
    }
}

/// A position is a slot at or before the item's and after the one before.
impl<T: Clone> Buf for HashTable<T> {
    type Item = T;
    fn after(&self, at: usize) -> usize {
        self.next_slot(at).map_or(usize::MAX, |i| i + 1)
    }
    fn slot(&self, at: usize) -> Option<&T> {
        self.at(self.next_slot(at)?)
    }
    fn slot_mut(&mut self, at: usize) -> Option<&mut T> {
        let i = self.next_slot(at)?;
        self.at_mut(i)
    }
}

/// A `break` or `continue` that left a function or closure body: the
/// parser rejects one outside a loop (E0061), so this is never reached.
fn outside_a_loop() -> String {
    "internal error: `break` or `continue` outside a loop".into()
}

/// The `prog.std` index of `Result.map_err`, when the program calls it.
fn map_err_op(prog: &Program) -> Option<u32> {
    let i = prog
        .std
        .iter()
        .position(|r| r.owner == "Result" && r.name == "map_err")?;
    u32::try_from(i).ok()
}

fn loc_of(e: &Expr) -> Option<Loc> {
    match e {
        Expr::Call { loc, .. }
        | Expr::Field { loc, .. }
        | Expr::Unary { loc, .. }
        | Expr::Binary { loc, .. }
        | Expr::Match { loc, .. }
        | Expr::Select { loc, .. }
        | Expr::Try { loc, .. }
        | Expr::ErrAt { loc, .. }
        | Expr::Test { loc, .. }
        | Expr::Unsupported { loc, .. }
        | Expr::Trap { loc, .. }
        | Expr::Foreign { loc, .. }
        | Expr::Todo(loc) => Some(*loc),
        _ => None,
    }
}

// ---- operators ----

/// An integer result, trapped with `Overflow` outside its type's range.
pub(crate) fn fit_int(n: Option<i128>, ty: IntTy, loc: Loc) -> Eval<Value> {
    let (lo, hi) = ty.range();
    match n {
        Some(n) if lo <= n && n <= hi => Ok(Value::Int(n, ty)),
        _ => trap(
            "Overflow",
            format!("the result does not fit `{}`", ty.name()),
            loc,
        ),
    }
}

/// A float result, rounded to binary32 for `Float32`.
pub(crate) fn float(f: f64, ty: FloatTy) -> Value {
    #[allow(clippy::cast_possible_truncation)]
    let f = match ty {
        FloatTy::Float32 => f64::from(f as f32),
        FloatTy::Float => f,
    };
    Value::Float(f, ty)
}

/// Counts the range check an operation with `overflow` runs.
fn count(overflow: Overflow, checked: &mut u64) {
    if overflow == Overflow::Checked {
        *checked = checked.saturating_add(1);
    }
}

/// Integer result `n` of an operation with `overflow`: a proved one is
/// built as it is, any other is checked against `ty`'s range.
fn int_result(n: Option<i128>, ty: IntTy, loc: Loc, overflow: Overflow) -> Eval<Value> {
    match n {
        Some(n) if overflow == Overflow::Proved => {
            debug_assert!(
                {
                    let (lo, hi) = ty.range();
                    lo <= n && n <= hi
                },
                "a result proved to fit `{}` does not: {n}",
                ty.name()
            );
            Ok(Value::Int(n, ty))
        }
        n => fit_int(n, ty, loc),
    }
}

/// `op` on `v`; `checked` counts the range checks run (design 437). Not a
/// method: a call through `self` here grows the frame of [`Interp::eval`],
/// which every level of recursion pays (test/1019's deep tasks).
fn unary(op: UnOp, v: Value, loc: Loc, overflow: Overflow, checked: &mut u64) -> Eval<Value> {
    count(overflow, checked);
    match (op, v) {
        (UnOp::Neg, Value::Int(n, ty)) => int_result(n.checked_neg(), ty, loc, overflow),
        (UnOp::Neg, Value::Float(f, ty)) => Ok(float(-f, ty)),
        (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        _ => internal("an operator on a value of the wrong type"),
    }
}

/// Whether ordering `o` satisfies comparison `op`.
fn holds(op: BinOp, o: Ordering) -> bool {
    match op {
        BinOp::Lt => o == Ordering::Less,
        BinOp::Le => o != Ordering::Greater,
        BinOp::Gt => o == Ordering::Greater,
        _ => o != Ordering::Less,
    }
}

/// `a op b`; `linked` is what [`equal`] takes, and `checked` counts the
/// range checks run, as in [`unary`].
fn binary(
    op: BinOp,
    a: Value,
    b: Value,
    loc: Loc,
    overflow: Overflow,
    linked: Linked,
    checked: &mut u64,
) -> Eval<Value> {
    count(overflow, checked);
    match op {
        BinOp::Eq => return Ok(Value::Bool(equal(&a, &b, linked))),
        BinOp::Ne => return Ok(Value::Bool(!equal(&a, &b, linked))),
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            // Lowering sends a package `cmp` through `OrdTest` (design 034).
            let Some(ord) = compare(&a, &b) else {
                return internal("a built-in comparison of values with no built-in order");
            };
            let r = match op {
                BinOp::Lt => ord == Ordering::Less,
                BinOp::Le => ord != Ordering::Greater,
                BinOp::Gt => ord == Ordering::Greater,
                _ => ord != Ordering::Less,
            };
            return Ok(Value::Bool(r));
        }
        _ => {}
    }
    match (a, b) {
        (Value::Int(x, ty), Value::Int(y, _)) => {
            let r = match op {
                BinOp::Add => x.checked_add(y),
                BinOp::Sub => x.checked_sub(y),
                BinOp::Mul => x.checked_mul(y),
                // E0710 should have rejected the program (DOC-SPEC 9: a
                // zero divisor is no trap); it is not built yet (IN-7).
                BinOp::Div | BinOp::Rem if y == 0 => {
                    return fail(
                        Stop::Unsupported(
                            "not built yet in the bootstrap compiler: `contract-divisor-zero`, a divisor that may be zero (#103)".into(),
                        ),
                        loc,
                    );
                }
                BinOp::Div => x.checked_div(y),
                BinOp::Rem => x.checked_rem(y),
                _ => None,
            };
            int_result(r, ty, loc, overflow)
        }
        (Value::Float(x, ty), Value::Float(y, _)) => {
            let r = match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                _ => x % y,
            };
            Ok(float(r, ty))
        }
        (Value::Duration(x), Value::Duration(y)) => {
            let r = match op {
                BinOp::Add => x.checked_add(y),
                BinOp::Sub => x.checked_sub(y),
                _ => return internal("an operator on durations that has none"),
            };
            crate::natives::time::duration(r, loc)
        }
        // Lowering sends a package `add`, `sub` or `mul` through a call
        // (design 034).
        _ => internal("an operator on values of the wrong type"),
    }
}

/// `out` after an abandon action that gave `released` (decision SH-5): a
/// failure stands; else the action's failure replaces the result, a
/// `return`'s or `break`'s too.
pub(crate) fn merge<T>(out: Eval<T>, released: Eval<()>) -> Eval<T> {
    match (out, released) {
        (out @ Err(Flow::Fail(_)), _) => out,
        (_, Err(e)) => Err(e),
        (out, Ok(())) => out,
    }
}

/// Every slot pattern `p` binds, in binding order.
fn bound_slots(p: &Pat, out: &mut Vec<u32>) {
    match p {
        Pat::Bind(s) => out.push(*s),
        Pat::Tuple(ps) => ps.iter().for_each(|p| bound_slots(p, out)),
        Pat::Is { pat, .. } => bound_slots(pat, out),
        Pat::Traced { slot, pat } => {
            out.push(*slot);
            bound_slots(pat, out);
        }
        Pat::Ctor { fields, .. } => fields.iter().for_each(|(_, p)| bound_slots(p, out)),
        Pat::Wild
        | Pat::Int(_)
        | Pat::Str(_)
        | Pat::Bool(_)
        | Pat::Range { .. }
        | Pat::Chars { .. }
        | Pat::Unit
        | Pat::Unsupported { .. } => {}
    }
}

/// What [`Interp::for_pass`] knows of `whole` before the first pass: over
/// `Data` a pass need keep nothing, as no program can tell.
fn keeps_nothing(release: ItemRelease) -> Option<bool> {
    (release == ItemRelease::Unseen).then_some(true)
}

/// The field of `d` that `key` of a constructor pattern names.
fn key_index(prog: &Program, d: &Data, key: &FieldKey) -> Option<usize> {
    match key {
        FieldKey::Name(n) => field_index(prog, d, n),
        FieldKey::Bare(n) if d.fields.len() != 1 => field_index(prog, d, n),
        FieldKey::Only | FieldKey::Bare(_) => Some(0),
    }
}

/// Whether pattern `p`, which matches `v`, names every part of it: it has
/// no `_` and leaves no field out.
fn names_all(prog: &Program, p: &Pat, v: &Value) -> bool {
    match (p, v) {
        (Pat::Wild, _) => false,
        (Pat::Tuple(ps), Value::Tuple(vs)) => {
            ps.iter().zip(vs.iter()).all(|(p, v)| names_all(prog, p, v))
        }
        (Pat::Is { pat, .. } | Pat::Traced { pat, .. }, _) => names_all(prog, pat, v),
        (Pat::Ctor { fields, .. }, Value::Data(d)) => {
            fields.len() == d.fields.len()
                && fields.iter().all(|(key, p)| {
                    let v = key_index(prog, d, key).and_then(|i| d.fields.get(i));
                    v.is_none_or(|v| names_all(prog, p, v))
                })
        }
        _ => true,
    }
}

/// Gathers in `out` the parts of `v` that pattern `p`, which matches it,
/// does not name ([`names_all`]), but for plain numbers and the like, which
/// hold nothing to release.
fn unnamed(prog: &Program, p: &Pat, v: &Value, out: &mut Vec<Value>) {
    match (p, v) {
        (
            Pat::Wild,
            Value::Unit | Value::Bool(_) | Value::Char(_) | Value::Int(..) | Value::Float(..),
        ) => {}
        (Pat::Wild, _) => out.push(v.clone()),
        (Pat::Tuple(ps), Value::Tuple(vs)) => {
            for (p, v) in ps.iter().zip(vs.iter()) {
                unnamed(prog, p, v, out);
            }
        }
        (Pat::Is { pat, .. } | Pat::Traced { pat, .. }, _) => unnamed(prog, pat, v, out),
        (Pat::Ctor { fields, .. }, Value::Data(d)) => {
            for (i, v) in d.fields.iter().enumerate() {
                let named = |(key, _): &&(FieldKey, Pat)| key_index(prog, d, key) == Some(i);
                let p = fields.iter().find(named).map_or(&Pat::Wild, |(_, p)| p);
                unnamed(prog, p, v, out);
            }
        }
        _ => {}
    }
}

/// Resets every slot pattern `p` binds.
fn clear_bound(p: &Pat, frame: &mut [Value]) {
    match p {
        Pat::Bind(s) => {
            if let Some(v) = frame.get_mut(*s as usize) {
                *v = Value::Unit;
            }
        }
        Pat::Tuple(ps) => ps.iter().for_each(|p| clear_bound(p, frame)),
        Pat::Is { pat, .. } => clear_bound(pat, frame),
        Pat::Traced { slot, pat } => {
            clear_bound(&Pat::Bind(*slot), frame);
            clear_bound(pat, frame);
        }
        Pat::Ctor { fields, .. } => fields.iter().for_each(|(_, p)| clear_bound(p, frame)),
        Pat::Wild
        | Pat::Int(_)
        | Pat::Str(_)
        | Pat::Bool(_)
        | Pat::Range { .. }
        | Pat::Chars { .. }
        | Pat::Unit
        | Pat::Unsupported { .. } => {}
    }
}

/// A fresh frame for a call of `c`: its captures copied, and the captures
/// it takes moved in (they are there for the first call only, NS-9).
fn closure_frame(c: &Closure, l: &agl_ir::Lambda) -> Eval<Vec<Value>> {
    let mut frame = vec![Value::Unit; l.slots as usize];
    let taken = if l.takes.is_empty() {
        Vec::new()
    } else {
        match c.taken.lock() {
            Ok(mut t) => std::mem::take(&mut *t),
            Err(_) => return internal("a closure's taken captures were poisoned"),
        }
    };
    let copied = c.captured.iter().map(|(s, v)| (*s, v.clone()));
    for (s, v) in copied.chain(taken) {
        match frame.get_mut(s as usize) {
            Some(slot) => *slot = v,
            None => return internal("a capture outside its frame"),
        }
    }
    Ok(frame)
}
