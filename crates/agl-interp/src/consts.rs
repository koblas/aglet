//! Evaluating every constant for `agl check` (DOC-SPEC 5, "Constants":
//! E0260, E0261 and E0262; design note 035).
//!
//! Each initializer runs once, in the program's order, under the limits
//! of a test and a step budget. A trap or a spent budget is charged to the
//! constant whose evaluation it ended, a cycle the checker's static pass
//! does not follow (through an operator's impl) to the constant whose
//! initializer read one still being evaluated, and
//! a constant that only reads a failed one is not charged at all: one
//! fault per root cause.

use crate::eval::{ConstState, Interp};
use crate::limits::{Budget, Limits, STACK_SIZE};
use agl_ir::{ConstId, Loc, Program};

/// Why a constant's initializer could not give a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaultKind {
    /// It trapped: E0261. `at` is where.
    Trap {
        kind: &'static str,
        message: String,
        at: Option<Loc>,
    },
    /// It read constant `reads`, which was still being evaluated (itself,
    /// or one whose initializer needs it), on a path the static check does
    /// not follow: E0260.
    Cycle { reads: ConstId },
    /// It did not finish within the compile-time step budget, `budget`
    /// steps: E0262.
    Unfinished { budget: u64 },
    /// It called foreign function `name`, at `at`, by a path the static
    /// check does not follow (a function value): E0263.
    Foreign { name: String, at: Option<Loc> },
    /// A broken invariant of the toolchain.
    Internal(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstFault {
    pub id: ConstId,
    pub kind: FaultKind,
}

/// The stack budget when no thread of [`STACK_SIZE`] can be made: well
/// inside the smallest stack a Rust thread gets.
const FALLBACK_STACK: usize = 256 << 10;

/// Evaluates every constant of `prog` under `limits`, on a thread of its
/// own sized [`STACK_SIZE`], so the caller's stack does not matter. A
/// constant that uses something the interpreter does not run yet gives no
/// fault: the test that reads it reports that.
pub fn eval_constants(prog: &Program, limits: Limits) -> Vec<ConstFault> {
    if prog.consts.is_empty() {
        return Vec::new();
    }
    let run = std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("agl-consts".into())
            .stack_size(STACK_SIZE)
            .spawn_scoped(s, || evaluate(prog, limits))
            .map(|h| h.join())
    });
    match run {
        Ok(Ok(faults)) => faults,
        Ok(Err(_)) => vec![internal("the constant evaluator stopped")],
        // No room for a large stack: run here, with a stack budget any
        // thread has, so a deep initializer still traps cleanly.
        Err(_) => evaluate(
            prog,
            Limits {
                stack: FALLBACK_STACK,
                ..limits
            },
        ),
    }
}

fn internal(what: &str) -> ConstFault {
    ConstFault {
        id: 0,
        kind: FaultKind::Internal(format!("internal error: {what}")),
    }
}

fn evaluate(prog: &Program, limits: Limits) -> Vec<ConstFault> {
    let mut interp = Interp::new(prog, limits);
    interp.checking = true;
    for id in 0..prog.consts.len() {
        let Ok(id) = ConstId::try_from(id) else { break };
        if !matches!(interp.consts.get(id as usize), Some(ConstState::Unset)) {
            continue;
        }
        interp.budget = Budget::start(limits);
        // Its fault, if any, is recorded where it is charged.
        let _ = interp.constant(id);
    }
    interp.faults
}
