//! The compiled test executable (design 866, BK-101): `main` runs the one
//! test `argv[1]` names, and the `Test` methods report through `agl-rt`'s
//! `testing` protocol. `t.equal` and `t.not_equal` use the build's `==`;
//! a failed check is reported and the test goes on, as in `agl test`.
//! `t.simulated`, `t.forall` and `t.io` are refused (BK-4).

use super::{Fn, Module, R, V, helper, no};
use agl_ir::{Expr, FuncId, Loc, TestOp, ValTy};
use std::fmt::Write as _;

impl Module<'_> {
    /// `@agl_program_main` of a test build: calls test `roots[i]` for the
    /// index `i` the runtime reads, with the `Test` token, a null pointer
    /// never counted. Its `end` line and status come from the runtime; a
    /// trap is status 101 with none.
    pub(super) fn test_driver(&mut self, roots: &[FuncId]) -> R<()> {
        let mut cases = String::new();
        let mut blocks = String::new();
        for (i, &id) in roots.iter().enumerate() {
            let f = self.func(id)?;
            let at = self.loc(f.loc);
            let Some(types) = f.types.as_ref() else {
                return no("an untyped test", Some(f.loc));
            };
            let ret = types.ret.clone();
            let mut params = Vec::new();
            for p in &f.params {
                match types.slots.get(p.slot as usize) {
                    Some(ValTy::Test) if p.mode != agl_ir::Mode::Mut => params.push("ptr null"),
                    _ => return no("a test that takes this parameter", Some(f.loc)),
                }
            }
            let mut args = params.join(", ");
            if f.contract.is_some() {
                let sep = if args.is_empty() { "" } else { ", " };
                let _ = write!(args, "{sep}i32 {at}, i64 0");
            }
            let rl = self.lty(&ret)?;
            let release = if self.counted(&ret) {
                format!(
                    "  call void {}(ptr %r{i})\n",
                    self.helper(helper::Helper::Release, &ret)
                )
            } else {
                String::new()
            };
            // `Err` is tag 1; the tag is read before the value is released.
            let returned_err = if self.is_result(&ret) {
                format!(
                    "  %g{i} = load i32, ptr %r{i}\n  %b{i} = icmp ne i32 %g{i}, 0\n  %e{i} = zext i1 %b{i} to i32\n"
                )
            } else {
                format!("  %e{i} = add i32 0, 0\n")
            };
            let _ = writeln!(cases, "    i64 {i}, label %t{i}");
            let _ = write!(
                blocks,
                "t{i}:\n  %r{i} = alloca {rl}\n  %d{i} = call i1 @agl_rt_push(i32 {at})\n  br i1 %d{i}, label %trapped, label %go{i}\ngo{i}:\n  %v{i} = invoke {rl} @f{id}({args}) to label %back{i} unwind label %caught\nback{i}:\n  store {rl} %v{i}, ptr %r{i}\n{returned_err}{release}  %s{i} = call i32 @agl_rt_test_end(i32 %e{i})\n  ret i32 %s{i}\n"
            );
        }
        let _ = write!(
            self.out,
            "define i32 @agl_program_main() #0 personality ptr @agl_rt_personality {{\nentry:\n  %ix = call i64 @agl_rt_test_index(i64 {n})\n  switch i64 %ix, label %none [\n{cases}  ]\nnone:\n  unreachable\n{blocks}caught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  br label %trapped\ntrapped:\n  ret i32 101\n}}\n\n",
            n = roots.len(),
        );
        Ok(())
    }
}

impl Fn<'_, '_> {
    /// `t.<op>(args)` on handle `test` at `loc` (DOC-SPEC 12).
    pub(super) fn test_op(&mut self, op: TestOp, test: &Expr, args: &[Expr], loc: Loc) -> R<V> {
        match op {
            TestOp::Simulated => return no("`t.simulated`", Some(loc)),
            TestOp::Forall(_) => return no("`t.forall`", Some(loc)),
            TestOp::Equal | TestOp::NotEqual | TestOp::Check | TestOp::Fail => {}
        }
        // The handle is a token: nothing to hold or release.
        self.expr(test, None)?;
        match (op, args) {
            (TestOp::Equal | TestOp::NotEqual, [got, other]) => {
                let a = self.expr(got, None)?;
                if matches!(a.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let ha = if self.made(got, &a) {
                    self.hold(&a)?
                } else {
                    None
                };
                let b = self.eval(other, Some(&a.ty))?;
                if matches!(b.ty, ValTy::Never) {
                    self.unhold(ha, false)?;
                    return Ok(V::never());
                }
                let hb = if self.made(other, &b) {
                    self.hold(&b)?
                } else {
                    None
                };
                let a = self.coerce(a, &b.ty, Some(loc))?;
                let eq = self.eq_values(&a, &b)?;
                let (bad, what) = if op == TestOp::Equal {
                    let ne = self.t();
                    self.line(&format!("{ne} = xor i1 {eq}, true"));
                    (ne, "t.equal: the values differ")
                } else {
                    (eq, "t.not_equal: the values are equal")
                };
                self.failed_if(&bad, what, None, loc);
                self.unhold(hb, true)?;
                self.unhold(ha, true)?;
                Ok(V::unit())
            }
            (TestOp::Check, [that, reason]) => {
                let c = self.eval(that, Some(&ValTy::Bool))?;
                if matches!(c.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let r = self.eval(reason, Some(&ValTy::Str))?;
                if matches!(r.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let hr = if self.made(reason, &r) {
                    self.hold(&r)?
                } else {
                    None
                };
                let p = self.spill(&r)?;
                let bad = self.t();
                self.line(&format!("{bad} = xor i1 {}, true", c.op));
                self.failed_if(&bad, "t.check: ", Some(&p), loc);
                self.unhold(hr, true)?;
                Ok(V::unit())
            }
            (TestOp::Fail, [reason]) => {
                let r = self.eval(reason, Some(&ValTy::Str))?;
                if matches!(r.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let p = self.spill(&r)?;
                let at = self.site(loc);
                // The process ends here: nothing it holds needs releasing.
                self.line(&format!("call void @agl_rt_test_fail(i32 {at}, ptr {p})"));
                self.line("unreachable");
                self.dead();
                Ok(V::never())
            }
            _ => no("a test method with these arguments", Some(loc)),
        }
    }

    /// Reports check `what` at `loc` as failed when `bad` holds, with the
    /// string at `reason` after it.
    fn failed_if(&mut self, bad: &str, what: &str, reason: Option<&str>, loc: Loc) {
        let (fail, go) = (self.label("tfail"), self.label("tgo"));
        self.line(&format!("br i1 {bad}, label %{fail}, label %{go}"));
        self.start(&fail);
        let at = self.site(loc);
        let w = self.m.cstr(what);
        let r = reason.unwrap_or("null");
        self.line(&format!(
            "call void @agl_rt_test_failed(i32 {at}, ptr {w}, ptr {r})"
        ));
        self.br(&go);
        self.start(&go);
    }
}
