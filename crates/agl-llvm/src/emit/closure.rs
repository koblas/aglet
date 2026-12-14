//! Function values (DOC-SPEC 15 lowering table; design 713). A function
//! value is `{ ptr fn, ptr env }`: `fn` takes `(ptr env, i32 site,
//! params…)`. A lambda's `env` is a counted box `{ i64 count, ptr drop,
//! captures… }`, `drop` releasing the captures when it is freed. A literal
//! that takes a resource has `i8 taken` after `drop`: its taken captures
//! move in, its call moves them into its frame and sets `taken`, and the
//! environment abandons them only if that call never happened (design
//! 729). A named function used as a value is a thunk `@k<id>` with a null `env`
//! that passes `site` on to a contract. The caller of a function value
//! pushes its site on the shadow stack, as `agl-interp`'s `call_value`
//! opens a frame for a closure or a named function.

use super::helper::Helper;
use super::{Fn, Module, R, V, no};
use agl_ir::{Arg, Expr, Func, FuncId, LambdaId, Loc, Pat, Program, ValTy};
use std::collections::HashSet;
use std::fmt::Write as _;

/// The LLVM type of every function value.
pub(super) const FN_LTY: &str = "{ ptr, ptr }";

/// One lambda of one function instance, as a function of its own.
pub(super) struct Lam {
    pub(super) owner: FuncId,
    pub(super) lambda: LambdaId,
    pub(super) params: Vec<ValTy>,
    pub(super) func: Func,
    /// The literal is `Locked.with`'s argument, `fn(mut T) -> R`: its
    /// parameter is the caller's slot, passed by pointer (design 711).
    pub(super) mut_param: bool,
}

/// Whether bit `i` of a [`Helper::TakenEnvDrop`] mask is set.
pub(super) fn is_taken(mask: u64, i: usize) -> bool {
    u32::try_from(i)
        .ok()
        .and_then(|i| mask.checked_shr(i))
        .is_some_and(|m| m & 1 == 1)
}

/// The [`Helper::TakenEnvDrop`] mask bit of capture `i`, the one
/// [`is_taken`] reads back; `None` past the 64th capture.
pub(super) fn taken_bit(i: usize) -> Option<u64> {
    u32::try_from(i).ok().and_then(|i| 1u64.checked_shl(i))
}

/// The index of an environment's first capture: after the count and the
/// drop function, and the `taken` flag when the literal `takes`.
fn env_first(takes: bool) -> usize {
    if takes { 3 } else { 2 }
}

/// The lambdas written as the function argument of a `Locked.with` call,
/// the one place a lambda with a `mut` parameter is compiled.
fn with_literals(prog: &Program) -> HashSet<LambdaId> {
    let mut out = HashSet::new();
    let mut todo: Vec<&Expr> = prog.funcs.iter().map(|f| &f.body).collect();
    todo.extend(prog.lambdas.iter().map(|l| &l.body));
    while let Some(e) = todo.pop() {
        if let Expr::Std { op, args, .. } = e
            && prog
                .std
                .get(*op as usize)
                .is_some_and(|r| r.owner == "Locked" && r.name == "with")
            && let Some(Arg::Value(Expr::Closure(id))) = args.get(2)
        {
            out.insert(*id);
        }
        crate::own::children(e, &mut todo);
    }
    out
}

/// Every typed lambda of `prog`, each a [`Func`] with no parameters of
/// its own: [`Fn::emit`] binds its environment and parameter patterns.
pub(super) fn lams(prog: &Program) -> Vec<Lam> {
    let with = with_literals(prog);
    let mut out = Vec::new();
    for (owner, f) in prog.funcs.iter().enumerate() {
        let Some(types) = &f.types else { continue };
        let Ok(owner) = FuncId::try_from(owner) else {
            continue;
        };
        for lt in &types.lambdas {
            let Some(l) = prog.lambdas.get(lt.lambda as usize) else {
                continue;
            };
            out.push(Lam {
                owner,
                lambda: lt.lambda,
                params: lt.params.clone(),
                func: Func {
                    name: format!("{}.<lambda {}>", f.name, lt.lambda),
                    loc: l.loc,
                    params: Vec::new(),
                    slots: l.slots,
                    body: l.body.clone(),
                    unsupported: None,
                    contract: None,
                    types: Some(Box::new(lt.frame.clone())),
                },
                mut_param: with.contains(&lt.lambda),
            });
        }
    }
    out
}

impl Module<'_> {
    /// The index of the lambda `id` of instance `owner`, queued for
    /// emission on first use.
    fn lam(&mut self, owner: FuncId, id: LambdaId) -> Option<usize> {
        let k = self
            .lams
            .iter()
            .position(|l| l.owner == owner && l.lambda == id)?;
        if self.lam_seen.insert(k) {
            self.lam_queue.push(k);
        }
        Some(k)
    }

    /// `@k<id>`, the thunk of named function `id` as a value; its type.
    fn thunk(&mut self, id: FuncId) -> R<ValTy> {
        let f = self.func(id)?;
        let Some(types) = &f.types else {
            return no(format!("`{}`, which lowering does not type", f.name), None);
        };
        let mut ps = Vec::new();
        for p in &f.params {
            if !matches!(p.mode, agl_ir::Mode::Read) {
                return no(
                    "a function with a `mut` or `take` parameter as a value",
                    None,
                );
            }
            ps.push(
                types
                    .slots
                    .get(p.slot as usize)
                    .cloned()
                    .unwrap_or(ValTy::Other("a parameter past the frame".into())),
            );
        }
        let ty = ValTy::Fn(ps.clone(), Box::new(types.ret.clone()));
        if !self.thunks.insert(id) {
            return Ok(ty);
        }
        let rl = self.lty(&types.ret)?;
        let contract = f.contract.is_some();
        let mut params = vec!["ptr %env".to_string(), "i32 %site".to_string()];
        let mut args = Vec::new();
        for (i, p) in ps.iter().enumerate() {
            let l = self.lty(p)?;
            params.push(format!("{l} %a{i}"));
            args.push(format!("{l} %a{i}"));
        }
        self.write_thunk(&format!("k{id}"), id, &rl, &params, args, contract);
        Ok(ty)
    }

    /// Defines thunk `@<name>(params)`, which calls `@f<id>(args)`: a
    /// function with a contract takes the caller's site and no frame
    /// after them.
    fn write_thunk(
        &mut self,
        name: &str,
        id: FuncId,
        rl: &str,
        params: &[String],
        mut args: Vec<String>,
        contract: bool,
    ) {
        if contract {
            args.push("i32 %site".into());
            args.push("i64 0".into());
        }
        let _ = write!(
            self.out,
            "define private {rl} @{name}({}) #0 {{\nentry:\n  %r = call {rl} @f{id}({})\n  ret {rl} %r\n}}\n\n",
            params.join(", "),
            args.join(", ")
        );
    }

    /// `@km<id>`, the thunk of named function `id` given to `Locked.with`:
    /// its one parameter is `mut`, taken by pointer as a `with` literal's
    /// is. `None` for a function of any other shape.
    fn mut_thunk(&mut self, id: FuncId) -> R<Option<ValTy>> {
        let f = self.func(id)?;
        let Some(types) = &f.types else {
            return Ok(None);
        };
        let [p] = f.params.as_slice() else {
            return Ok(None);
        };
        if p.mode != agl_ir::Mode::Mut {
            return Ok(None);
        }
        let pt = types
            .slots
            .get(p.slot as usize)
            .cloned()
            .unwrap_or(ValTy::Other("a parameter past the frame".into()));
        let ty = ValTy::Fn(vec![pt], Box::new(types.ret.clone()));
        if !self.mut_thunks.insert(id) {
            return Ok(Some(ty));
        }
        let rl = self.lty(&types.ret)?;
        let contract = f.contract.is_some();
        let params = ["ptr %env", "i32 %site", "ptr %a0"].map(String::from);
        let args = vec!["ptr %a0".to_string()];
        self.write_thunk(&format!("km{id}"), id, &rl, &params, args, contract);
        Ok(Some(ty))
    }
}

impl Fn<'_, '_> {
    /// Named function `id` as the function `Locked.with` calls, its `mut`
    /// parameter by pointer; `None` when it has no such single parameter.
    pub(super) fn with_func_value(&mut self, id: FuncId) -> R<Option<V>> {
        let Some(ty) = self.m.mut_thunk(id)? else {
            return Ok(None);
        };
        Ok(Some(self.fn_value(&format!("@km{id}"), "null", ty)))
    }

    /// The parameters and prologue of a lambda's function `@l<k>`: its
    /// captures loaded from `env`, its arguments matched to its patterns.
    pub(super) fn lambda_prologue(&mut self, k: usize) -> R<Vec<String>> {
        let Some(lam) = self.m.lams.get(k) else {
            return no("a lambda that does not exist", None);
        };
        let (lambda, ptys, by_ref) = (lam.lambda, lam.params.clone(), lam.mut_param);
        let Some(l) = self.m.prog.lambdas.get(lambda as usize) else {
            return no("a lambda that does not exist", None);
        };
        let mut params = vec!["ptr %env".to_string(), "i32 %site".to_string()];
        if by_ref {
            // `Locked.with`'s function: its one parameter is the slot the
            // cell's value was taken into, as a named function's `mut`
            // parameter is the caller's slot.
            let [Pat::Bind(s)] = l.params.as_slice() else {
                return no("a `mut` parameter written as a pattern", Some(l.loc));
            };
            params.push(format!("ptr %s{s}"));
            self.mut_slot = Some(*s);
            self.owned.insert(*s);
            self.mutable.insert(*s);
        }
        let takes = !l.takes.is_empty();
        let env = self.env_lty(&l.captures, takes)?;
        let first = env_first(takes);
        for (i, (outer, inner)) in l.captures.iter().enumerate() {
            let t = self.slot_ty(*inner);
            let lt = self.lty(&t)?;
            let p = self.t();
            self.line(&format!(
                "{p} = getelementptr {env}, ptr %env, i32 0, i32 {}",
                i + first
            ));
            let v = self.t();
            self.line(&format!("{v} = load {lt}, ptr {p}"));
            self.line(&format!("store {lt} {v}, ptr %s{inner}"));
            // A taken capture moves into this frame, which owns it from
            // here as it owns a `take` parameter (design 729).
            if l.takes.contains(outer) {
                self.own_slot(*inner);
            }
        }
        if takes {
            // Set before anything can unwind: from here the environment
            // no longer abandons what it moved in.
            let p = self.t();
            self.line(&format!(
                "{p} = getelementptr {env}, ptr %env, i32 0, i32 2"
            ));
            self.line(&format!("store i8 1, ptr {p}"));
        }
        let by_value = if by_ref { &[][..] } else { l.params.as_slice() };
        for (i, (pat, t)) in by_value.iter().zip(&ptys).enumerate() {
            let lt = self.lty(t)?;
            params.push(format!("{lt} %a{i}"));
            if let Pat::Bind(s) = pat {
                self.line(&format!("store {lt} %a{i}, ptr %s{s}"));
                continue;
            }
            let p = self.alloca(&lt);
            self.line(&format!("store {lt} %a{i}, ptr {p}"));
            let fail = self.label("nomatch");
            let ok = self.label("match");
            self.pat(pat, &p, t, &fail)?;
            self.br(&ok);
            self.start(&fail);
            self.line("unreachable");
            self.start(&ok);
        }
        Ok(params)
    }

    /// The LLVM type of an environment holding `captures`, with the
    /// `taken` flag when the literal `takes` a resource.
    fn env_lty(&self, captures: &[(u32, u32)], takes: bool) -> R<String> {
        let tys: Vec<ValTy> = captures.iter().map(|(_, i)| self.slot_ty(*i)).collect();
        self.env_lty_of(&tys, takes)
    }

    /// The LLVM type of an environment of captures typed `tys`.
    fn env_lty_of(&self, tys: &[ValTy], takes: bool) -> R<String> {
        let mut parts = vec!["i64".to_string(), "ptr".to_string()];
        if takes {
            parts.push("i8".into());
        }
        for t in tys {
            parts.push(self.lty(t)?);
        }
        Ok(format!("{{ {} }}", parts.join(", ")))
    }

    /// The body of [`Helper::TakenEnvDrop`] for captures `t` at `%p`: the
    /// captures the mask leaves out released, then, while `taken` is 0,
    /// the taken ones abandoned newest first (DOC-SPEC 10 rule 3; a user
    /// resource's abandon releases its counted fields).
    pub(super) fn taken_env_drop_body(&mut self, t: &ValTy, mask: u64) -> R<()> {
        let ValTy::Tuple(caps) = t else {
            return no("an environment whose captures are no tuple", None);
        };
        let env_l = self.env_lty_of(caps, true)?;
        let field = |me: &mut Self, i: usize| {
            let p = me.t();
            me.line(&format!(
                "{p} = getelementptr {env_l}, ptr %p, i32 0, i32 {}",
                env_first(true) + i
            ));
            p
        };
        for (i, c) in caps.iter().enumerate() {
            if !is_taken(mask, i) {
                let p = field(self, i);
                self.release_at(&p, c)?;
            }
        }
        let fp = self.t();
        self.line(&format!(
            "{fp} = getelementptr {env_l}, ptr %p, i32 0, i32 2"
        ));
        let f = self.t();
        self.line(&format!("{f} = load i8, ptr {fp}"));
        let never = self.t();
        self.line(&format!("{never} = icmp eq i8 {f}, 0"));
        let (abandon, done) = (self.label("untaken"), self.label("envdone"));
        self.line(&format!("br i1 {never}, label %{abandon}, label %{done}"));
        self.start(&abandon);
        for (i, c) in caps.iter().enumerate().rev() {
            if is_taken(mask, i) {
                let p = field(self, i);
                self.release_at(&p, c)?;
            }
        }
        self.br(&done);
        self.start(&done);
        Ok(())
    }

    /// A closure of lambda `id`: its environment built from this frame.
    pub(super) fn closure(&mut self, id: LambdaId) -> R<V> {
        let Some(k) = self.m.lam(self.owner, id) else {
            return no("a lambda lowering does not type", None);
        };
        let Some(l) = self.m.prog.lambdas.get(id as usize) else {
            return no("a lambda that does not exist", None);
        };
        let takes = !l.takes.is_empty();
        let Some(lam) = self.m.lams.get(k) else {
            return no("a lambda that does not exist", None);
        };
        let frame = lam
            .func
            .types
            .as_ref()
            .map(|t| (t.slots.clone(), t.ret.clone()));
        let Some((inner_slots, ret)) = frame else {
            return no("a lambda lowering does not type", None);
        };
        let ty = ValTy::Fn(lam.params.clone(), Box::new(ret));
        let mut caps = Vec::new();
        let mut mask = 0u64;
        for (i, (outer, inner)) in l.captures.iter().enumerate() {
            let t = inner_slots
                .get(*inner as usize)
                .cloned()
                .unwrap_or(ValTy::Other("a capture past the frame".into()));
            let c = self.load_slot(*outer, &t)?;
            if l.takes.contains(outer) {
                // A taken capture moves in (DOC-SPEC 10 rule 7): the slot
                // is zeroed, so this frame's releases of it do nothing.
                let Some(bit) = taken_bit(i) else {
                    return no("a literal that takes past its 64th capture", Some(l.loc));
                };
                mask |= bit;
                self.zero_slot(*outer)?;
            } else {
                // An environment is an owner of what it captures (BK-15).
                self.retain(&c)?;
            }
            caps.push(c);
        }
        let tys: Vec<ValTy> = caps.iter().map(|c| c.ty.clone()).collect();
        let env_l = self.env_lty_of(&tys, takes)?;
        let first = env_first(takes);
        let env = if caps.is_empty() {
            "null".to_string()
        } else {
            let sz = self.t();
            self.line(&format!("{sz} = getelementptr {env_l}, ptr null, i32 1"));
            let n = self.t();
            self.line(&format!("{n} = ptrtoint ptr {sz} to i64"));
            let env = self.t();
            self.line(&format!("{env} = call ptr @agl_rt_alloc(i64 {n})"));
            self.line(&format!("store i64 1, ptr {env}"));
            // The drop function releases the captures (design 714), and
            // abandons a taken one the literal never took (design 729).
            let tys = ValTy::Tuple(tys);
            let drop = match (self.m.counted(&tys), takes) {
                (false, _) => "null".into(),
                (true, false) => self.m.helper(Helper::EnvDrop, &tys),
                (true, true) => self.m.helper(Helper::TakenEnvDrop(mask), &tys),
            };
            if takes {
                let p = self.t();
                self.line(&format!(
                    "{p} = getelementptr {env_l}, ptr {env}, i32 0, i32 2"
                ));
                self.line(&format!("store i8 0, ptr {p}"));
            }
            let dp = self.t();
            self.line(&format!(
                "{dp} = getelementptr {env_l}, ptr {env}, i32 0, i32 1"
            ));
            self.line(&format!("store ptr {drop}, ptr {dp}"));
            for (i, c) in caps.iter().enumerate() {
                let p = self.t();
                self.line(&format!(
                    "{p} = getelementptr {env_l}, ptr {env}, i32 0, i32 {}",
                    i + first
                ));
                let cl = self.lty(&c.ty)?;
                self.line(&format!("store {cl} {}, ptr {p}", c.op));
            }
            env
        };
        Ok(self.fn_value(&format!("@l{k}"), &env, ty))
    }

    /// Named function `id` as a value.
    pub(super) fn func_value(&mut self, id: FuncId) -> R<V> {
        let ty = self.m.thunk(id)?;
        Ok(self.fn_value(&format!("@k{id}"), "null", ty))
    }

    pub(super) fn fn_value(&mut self, f: &str, env: &str, ty: ValTy) -> V {
        let a = self.t();
        self.line(&format!("{a} = insertvalue {FN_LTY} poison, ptr {f}, 0"));
        let b = self.t();
        self.line(&format!("{b} = insertvalue {FN_LTY} {a}, ptr {env}, 1"));
        V { op: b, ty }
    }

    /// `callee(args)` through a function value, at `loc`.
    pub(super) fn call_value(&mut self, callee: &Expr, args: &[Arg], loc: Loc) -> R<V> {
        let f = self.expr(callee, None)?;
        if matches!(f.ty, ValTy::Never) {
            return Ok(f);
        }
        let ValTy::Fn(ps, _) = &f.ty else {
            return no("a call of a value that is no function", Some(loc));
        };
        let ps = ps.clone();
        // A callee or argument the call made is held until it returns,
        // then released: a lambda reads its parameters (design 714).
        let mut held = Vec::new();
        if self.made(callee, &f) {
            held.push(self.hold(&f)?);
        }
        let mut vals = Vec::new();
        for (a, p) in args.iter().zip(&ps) {
            let Arg::Value(x) = a else {
                return no("a `mut` argument", Some(loc));
            };
            let v = self.eval(x, Some(p))?;
            if matches!(v.ty, ValTy::Never) {
                for h in held.into_iter().rev() {
                    self.unhold(h, false)?;
                }
                return Ok(V::never());
            }
            if self.made(x, &v) {
                held.push(self.hold(&v)?);
            }
            vals.push(v);
        }
        let r = self.apply(&f, &vals, loc)?;
        let live = !matches!(r.ty, ValTy::Never);
        for h in held.into_iter().rev() {
            self.unhold(h, live)?;
        }
        Ok(r)
    }

    /// Function value `f` called with `args`, its site `loc` pushed on the
    /// shadow stack for the call.
    pub(super) fn apply(&mut self, f: &V, args: &[V], loc: Loc) -> R<V> {
        let at = self.m.loc(loc);
        self.apply_at(f, args, &at.to_string(), Some(loc))
    }

    /// As [`Fn::apply`], with the site an `i32` operand: a `Seq` thunk
    /// pushes the site its consumer was called at, known at run time.
    pub(super) fn apply_at(&mut self, f: &V, args: &[V], at: &str, loc: Option<Loc>) -> R<V> {
        let ValTy::Fn(ps, ret) = &f.ty else {
            return no("a call of a value that is no function", loc);
        };
        let (ps, ret) = (ps.clone(), (**ret).clone());
        let mut ops = vec![String::new(), format!("i32 {at}")];
        for (v, p) in args.iter().zip(&ps) {
            let v = self.coerce(v.clone(), p, loc)?;
            let l = self.lty(p)?;
            ops.push(format!("{l} {}", v.op));
        }
        let fp = self.t();
        self.line(&format!("{fp} = extractvalue {FN_LTY} {}, 0", f.op));
        let env = self.t();
        self.line(&format!("{env} = extractvalue {FN_LTY} {}, 1", f.op));
        if let Some(first) = ops.first_mut() {
            *first = format!("ptr {env}");
        }
        let rl = self.lty(&ret)?;
        self.push(at)?;
        let r = self.t();
        self.call_eh(Some(&r), &format!("{rl} {fp}({})", ops.join(", ")), &[])?;
        self.line("call void @agl_rt_pop()");
        if ret == ValTy::Never {
            self.line("unreachable");
            self.dead();
            return Ok(V::never());
        }
        Ok(V { op: r, ty: ret })
    }
}
