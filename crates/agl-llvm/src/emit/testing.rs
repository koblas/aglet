//! The compiled test executable (design 866, BK-101): `main` runs the one
//! test `argv[1]` names, and the `Test` methods report through `agl-rt`'s
//! `testing` protocol. `t.equal` and `t.not_equal` use the build's `==`;
//! a failed check is reported and the test goes on, as in `agl test`.
//! `t.io` is the root scope of the test's simulated world, and the
//! `std.testing` calls that script it are `agl-rt` calls (`sim/script.rs`;
//! design 866 part 2, BK-106). `t.simulated`, `t.forall` and the
//! `testing` calls that need the runtime to call back into the program
//! (`host`, `program`, `stand_in`, `handle`) are refused (BK-4).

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
        // A slot for each type of result, which one test of a run fills.
        let mut slots: Vec<String> = Vec::new();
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
            let r = slots.iter().position(|s| *s == rl).unwrap_or_else(|| {
                slots.push(rl.clone());
                slots.len() - 1
            });
            let release = if self.counted(&ret) {
                format!(
                    "  call void {}(ptr %r{r})\n",
                    self.helper(helper::Helper::Release, &ret)
                )
            } else {
                String::new()
            };
            // `Err` is tag 1; the tag is read before the value is released.
            let returned_err = if self.is_result(&ret) {
                format!(
                    "  %g{i} = load i32, ptr %r{r}\n  %b{i} = icmp ne i32 %g{i}, 0\n  %e{i} = zext i1 %b{i} to i32\n"
                )
            } else {
                format!("  %e{i} = add i32 0, 0\n")
            };
            let _ = writeln!(cases, "    i64 {i}, label %t{i}");
            let _ = write!(
                blocks,
                "t{i}:\n  %d{i} = call i1 @agl_rt_push(i32 {at})\n  br i1 %d{i}, label %trapped, label %go{i}\ngo{i}:\n  %v{i} = invoke {rl} @f{id}({args}) to label %back{i} unwind label %caught\nback{i}:\n  store {rl} %v{i}, ptr %r{r}\n{returned_err}{release}  %s{i} = call i32 @agl_rt_test_end(i32 %e{i})\n  ret i32 %s{i}\n"
            );
        }
        let mut allocas = String::new();
        for (r, rl) in slots.iter().enumerate() {
            let _ = writeln!(allocas, "  %r{r} = alloca {rl}");
        }
        let _ = write!(
            self.out,
            "define i32 @agl_program_main() #0 personality ptr @agl_rt_personality {{\nentry:\n{allocas}  %ix = call i64 @agl_rt_test_index(i64 {n})\n  switch i64 %ix, label %none [\n{cases}  ]\nnone:\n  unreachable\n{blocks}caught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  br label %trapped\ntrapped:\n  ret i32 101\n}}\n\n",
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

    /// `testing.name` on the evaluated arguments `vals`, the world's `Io`
    /// first, as `agl test` gives it (`agl-interp` `natives/sys.rs`).
    pub(super) fn testing_member(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`testing.{name}`"), Some(loc));
        let strs = |a: &V, b: &V| a.ty == ValTy::Str && b.ty == ValTy::Str;
        match (name, vals) {
            ("file", [_, path, content]) if strs(path, content) => {
                let (pp, pc) = (self.spill(path)?, self.spill(content)?);
                let at = self.site(loc);
                self.line(&format!(
                    "call void @agl_rt_testing_file(i32 {at}, ptr {pp}, ptr {pc})"
                ));
                Ok(V::unit())
            }
            ("stdin", [_, lines]) if lines.ty == ValTy::List(Box::new(ValTy::Str)) => {
                self.line(&format!(
                    "call void @agl_rt_testing_stdin(ptr {})",
                    lines.op
                ));
                Ok(V::unit())
            }
            ("stdin_failure", [_, reason]) if reason.ty == ValTy::Str => {
                let p = self.spill(reason)?;
                self.line(&format!("call void @agl_rt_testing_stdin_failure(ptr {p})"));
                Ok(V::unit())
            }
            ("env", [_, n, v]) if strs(n, v) => {
                let (pn, pv) = (self.spill(n)?, self.spill(v)?);
                self.line(&format!(
                    "call void @agl_rt_testing_env(ptr {pn}, ptr {pv})"
                ));
                Ok(V::unit())
            }
            ("platform", [_, p]) => {
                let (os, arch) = self.platform_codes(p, loc)?;
                self.line(&format!(
                    "call void @agl_rt_testing_platform(i32 {os}, i32 {arch})"
                ));
                Ok(V::unit())
            }
            ("advance", [_, span]) if span.ty == ValTy::Duration => {
                self.advance(span, loc)?;
                Ok(V::unit())
            }
            ("printed" | "log_lines", [_]) => {
                let t = self.t();
                self.line(&format!("{t} = call ptr @agl_rt_testing_{name}()"));
                Ok(V {
                    op: t,
                    ty: ValTy::List(Box::new(ValTy::Str)),
                })
            }
            _ => refuse(),
        }
    }

    /// `testing.advance` by `span`: a negative span traps `Contract` with
    /// `agl test`'s message (SM-12), and one past `Instant`'s range traps
    /// as the clock's overflow does.
    fn advance(&mut self, span: &V, loc: Loc) -> R<()> {
        let neg = self.t();
        self.line(&format!("{neg} = icmp slt i64 {}, 0", span.op));
        let (back, fwd) = (self.label("advback"), self.label("advfwd"));
        self.line(&format!("br i1 {neg}, label %{back}, label %{fwd}"));
        self.start(&back);
        let mut msg = self.lit(b"`span >= time.ns(0)` is false; span = ");
        let shown = self.show(span, Some(loc))?;
        msg = self.concat(&msg, &shown)?;
        let kind = self.m.cstr("Contract");
        let at = self.site(loc);
        let p = self.spill(&msg)?;
        self.line(&format!(
            "call void @agl_rt_trap(ptr {kind}, ptr {p}, i32 {at})"
        ));
        self.release_at(&p, &ValTy::Str)?;
        self.raise()?;
        self.start(&fwd);
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_testing_advance(i64 {})",
            span.op
        ));
        let (ovf, fits) = (self.label("advovf"), self.label("advfits"));
        self.line(&format!("br i1 {ok}, label %{fits}, label %{ovf}"));
        self.start(&ovf);
        self.trap("Overflow", "the clock would pass the last `Instant`", loc)?;
        self.start(&fits);
        Ok(())
    }

    /// The runtime's `env.Os` and `env.Arch` codes (`cap.rs`
    /// `platform_codes`) of the `env.Platform` record `p`.
    fn platform_codes(&mut self, p: &V, loc: Loc) -> R<(String, String)> {
        let refuse = || no("`testing.platform` with this platform", Some(loc));
        let ValTy::Named { ty, .. } = &p.ty else {
            return refuse();
        };
        let ty = *ty;
        let Some(names) = super::record_names(self.m.type_info(ty)?) else {
            return refuse();
        };
        let fs = self.m.fields(&p.ty, None)?;
        let mut codes = (String::new(), String::new());
        for (i, n) in names.iter().enumerate() {
            let (slot, order): (&mut String, &[&str]) = match n.as_str() {
                "os" => (&mut codes.0, &super::cap::OS_CODES),
                "arch" => (&mut codes.1, &super::cap::ARCH_CODES),
                _ => return refuse(),
            };
            let Some(ft) = fs.get(i).cloned() else {
                return refuse();
            };
            let f = self.field_of(p, i, &ft, ty)?;
            *slot = self.code_of(&f, order, loc)?;
        }
        if codes.0.is_empty() || codes.1.is_empty() {
            return refuse();
        }
        Ok(codes)
    }

    /// The index in `order` of the name of fieldless sum `v`'s variant, an
    /// `i32` operand.
    fn code_of(&mut self, v: &V, order: &[&str], loc: Loc) -> R<String> {
        let ValTy::Named { ty, .. } = &v.ty else {
            return no("this platform type", Some(loc));
        };
        let agl_ir::Shape::Sum(vs) = &self.m.type_info(*ty)?.shape else {
            return no("this platform type", Some(loc));
        };
        let at: Vec<Option<usize>> = order
            .iter()
            .map(|n| vs.iter().position(|v| v.name == *n))
            .collect();
        let tag = self.tag(v)?;
        let mut code = "0".to_string();
        for (k, vi) in at.into_iter().enumerate() {
            let Some(vi) = vi else {
                return no("this platform type", Some(loc));
            };
            let (is, c) = (self.t(), self.t());
            self.line(&format!("{is} = icmp eq i32 {tag}, {vi}"));
            self.line(&format!("{c} = select i1 {is}, i32 {k}, i32 {code}"));
            code = c;
        }
        Ok(code)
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
