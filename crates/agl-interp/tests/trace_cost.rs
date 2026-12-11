//! A return trace costs the allocator what the heap limit leaves out for
//! it, `trace::COST` bytes, and the count of live trace bytes is back at
//! its start once the traces drop (decisions TR-8, TR-10). Its own test
//! binary, so no other test's allocations share the process-wide count.
//!
//! The program is built as IR, since `agl-check` depends on this crate: a
//! constant holding `N` values, which the run keeps while its test runs.
//! The same program with `Ok` in place of `Err` measures everything but
//! the traces.

#![allow(clippy::panic, clippy::expect_used)]

use agl_interp::{Limits, STACK_SIZE, heap_now, run_tests_with, trace_probe};
use agl_ir::{Const, Expr, Func, IntTy, Loc, Param, Program, Shape, TestFn, TypeInfo, Variant};

const N: usize = 1000;

#[test]
fn a_trace_costs_the_allocator_what_the_heap_limit_leaves_out() {
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(check)
        .expect("a thread")
        .join()
        .expect("no panic");
}

fn check() {
    let (cost, _) = trace_probe();
    let errors = program(true);
    let plain = program(false);
    // A first run of each warms what the process keeps.
    held(&errors);
    held(&plain);
    let with_traces = held(&errors);
    let without = held(&plain);
    assert_eq!(
        with_traces.live,
        N * cost,
        "the live trace count while {N} traced errors are held"
    );
    assert_eq!(without.live, 0, "no trace is counted for `Ok` values");
    let extra = with_traces.raw - without.raw;
    let want = isize::try_from(N * cost).expect("a small count");
    // The slack is the size of each value's own trace slot, which both
    // programs have.
    let slack = isize::try_from(N * size_of::<usize>()).expect("a small count");
    assert!(
        (extra - want).abs() <= slack,
        "{N} traces cost the allocator {extra} bytes, and `trace::COST` counts {want}"
    );
}

/// What the allocator and the trace count say while a run holds the
/// program's constant, relative to before the run.
struct Held {
    raw: isize,
    live: usize,
}

fn held(prog: &Program) -> Held {
    let (_, live_before) = trace_probe();
    let raw_before = heap_now() + live_before;
    let mut during = None;
    let run = run_tests_with(prog, None, Limits::DEFAULT, |_| {
        let (_, live) = trace_probe();
        during = Some((heap_now() + live, live));
    });
    assert_eq!(run.failed(), 0, "the test passes");
    let (raw, live) = during.expect("the test ran");
    let (_, live_after) = trace_probe();
    assert_eq!(
        live_after, live_before,
        "the live trace count is back at its start after the run"
    );
    Held {
        raw: isize::try_from(raw).expect("a heap size")
            - isize::try_from(raw_before).expect("a heap size"),
        live: live - live_before,
    }
}

/// A package with one constant, `N` `Err(k)` (each starting its trace) or
/// `Ok(k)`, and one test that does nothing.
fn program(errors: bool) -> Program {
    let sum = |vs: &[(&str, &[&str])]| {
        Shape::Sum(
            vs.iter()
                .map(|(n, fs)| Variant {
                    name: (*n).to_string(),
                    fields: fs.iter().map(|f| (*f).to_string()).collect(),
                })
                .collect(),
        )
    };
    let mut prog = Program {
        files: vec!["src/main_test.agl".into()],
        ..Program::default()
    };
    prog.types.push(TypeInfo {
        name: "Option".into(),
        shape: sum(&[("Some", &["value"]), ("None", &[])]),
        field_tys: Vec::new(),
    });
    prog.types.push(TypeInfo {
        name: "Result".into(),
        shape: sum(&[("Ok", &["value"]), ("Err", &["error"])]),
        field_tys: Vec::new(),
    });
    prog.prelude.option = 0;
    prog.prelude.result = 1;
    let loc = Loc {
        file: 0,
        line: 1,
        col: 1,
    };
    let items = (0..N)
        .map(|k| {
            let built = Expr::Construct {
                ty: 1,
                targs: 0,
                variant: Some(u32::from(errors)),
                args: vec![Expr::Int(
                    i128::try_from(k).expect("a small index"),
                    IntTy::Int,
                )],
            };
            if errors {
                Expr::ErrAt {
                    value: Box::new(built),
                    from: None,
                    loc,
                }
            } else {
                built
            }
        })
        .collect();
    prog.consts.push(Const {
        name: "app.held".into(),
        loc,
        slots: 0,
        body: Expr::List(items),
        types: None,
    });
    prog.funcs.push(Func {
        name: "app.test_holds".into(),
        loc,
        params: vec![Param {
            slot: 0,
            mode: agl_ir::Mode::Read,
        }],
        slots: 1,
        body: Expr::Unit,
        unsupported: None,
        contract: None,
        types: None,
    });
    prog.tests.push(TestFn {
        name: "app.test_holds".into(),
        func: 0,
        integration: false,
    });
    prog
}
