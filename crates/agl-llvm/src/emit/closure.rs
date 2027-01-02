//! Function values (DOC-SPEC 15 lowering table; design 713). A function
//! value is `{ ptr fn, ptr env }`: `fn` takes `(ptr env, i32 site,
//! params…)`. A lambda's `env` is a counted box `{ i64 count, ptr drop,
//! captures… }`, `drop` releasing the captures when it is freed. A literal
//! that takes a resource has `i8 taken` after `drop`: its taken captures
//! move in, its call moves them into its frame and sets `taken`, and the
//! environment abandons them only if that call never happened (design
//! 729). A named function used as a value is a thunk `@k<id>` with a null `env`
//! that passes `site` on to a contract. A std function or a constructor
//! used as a value (BK-55, BK-63) is a thunk `@h<k>` over the direct call,
//! its `env` the static sentinel [`STD_ENV`] that every count operation
//! skips; its sites are the `site` it is called at. The caller of a
//! function value pushes its site on the shadow stack, as `agl-interp`'s
//! `call_value` opens a frame for a closure or a named function, and
//! skips the push if `env` is [`STD_ENV`], as `agl run` counts no frame
//! for a std or constructor value (BK-54).

use super::helper::Helper;
use super::list::Written;
use super::{Fn, Module, R, V, no};
use agl_ir::{Arg, Expr, Func, FuncId, LambdaId, Loc, Mode, Pat, Place, Program, ValTy};
use std::fmt::Write as _;

/// The LLVM type of every function value.
pub(super) const FN_LTY: &str = "{ ptr, ptr }";

/// The environment of a std function value (BK-55): a static object the
/// count operations skip, told apart from a lambda's or a thunk's so the
/// call counts no frame (BK-54).
pub(super) const STD_ENV: &str = "@agl_std_env";

/// One lambda of one function instance or constant, as a function of its own.
pub(super) struct Lam {
    pub(super) owner: FuncId,
    pub(super) lambda: LambdaId,
    /// Each parameter's mode and type.
    pub(super) params: Vec<(Mode, ValTy)>,
    pub(super) func: Func,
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

/// What owns the lambdas of constant `id`: counted down from the largest
/// [`FuncId`], where no function's own id reaches.
pub(super) fn const_owner(id: u32) -> FuncId {
    FuncId::MAX - id
}

/// Every typed lambda of `prog`, each a [`Func`] with no parameters of
/// its own: [`Fn::emit`] binds its environment and parameter patterns.
pub(super) fn lams(prog: &Program) -> Vec<Lam> {
    let mut out = Vec::new();
    let funcs = (prog.funcs.iter().enumerate())
        .filter_map(|(i, f)| Some((FuncId::try_from(i).ok()?, &f.name, f.types.as_deref()?)));
    let consts = (prog.consts.iter().enumerate()).filter_map(|(i, c)| {
        let id = u32::try_from(i).ok()?;
        Some((const_owner(id), &c.name, c.types.as_deref()?))
    });
    for (owner, name, types) in funcs.chain(consts) {
        for lt in &types.lambdas {
            let Some(l) = prog.lambdas.get(lt.lambda as usize) else {
                continue;
            };
            out.push(Lam {
                owner,
                lambda: lt.lambda,
                params: lt.params.clone(),
                func: Func {
                    name: format!("{name}.<lambda {}>", lt.lambda),
                    loc: l.loc,
                    params: Vec::new(),
                    slots: l.slots,
                    body: l.body.clone(),
                    unsupported: None,
                    contract: None,
                    types: Some(Box::new(lt.frame.clone())),
                },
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
        let ps: Vec<(Mode, ValTy)> = f
            .params
            .iter()
            .map(|p| {
                let t = types
                    .slots
                    .get(p.slot as usize)
                    .cloned()
                    .unwrap_or(ValTy::Other("a parameter past the frame".into()));
                (p.mode, t)
            })
            .collect();
        let ty = ValTy::Fn(ps.clone(), Box::new(types.ret.clone()));
        if !self.thunks.insert(id) {
            return Ok(ty);
        }
        let rl = self.lty(&types.ret)?;
        let mut params = vec!["ptr %env".to_string(), "i32 %site".to_string()];
        let mut args = Vec::new();
        // Each argument goes on in its mode: a `mut` one is the caller's
        // place, as the direct call passes it (DOC-SPEC 15).
        for (i, (m, p)) in ps.iter().enumerate() {
            let l = match m {
                Mode::Mut => "ptr".to_string(),
                Mode::Read | Mode::Take => self.lty(p)?,
            };
            params.push(format!("{l} %a{i}"));
            args.push(format!("{l} %a{i}"));
        }
        // A function with a contract takes the caller's site and no
        // frame after its arguments.
        if f.contract.is_some() {
            args.push("i32 %site".into());
            args.push("i64 0".into());
        }
        let _ = write!(
            self.out,
            "define private {rl} @k{id}({}) #0 {{\nentry:\n  %r = call {rl} @f{id}({})\n  ret {rl} %r\n}}\n\n",
            params.join(", "),
            args.join(", ")
        );
        Ok(ty)
    }
}

impl Fn<'_, '_> {
    /// The parameters and prologue of a lambda's function `@l<k>`: its
    /// captures loaded from `env`, its arguments matched to its patterns.
    pub(super) fn lambda_prologue(&mut self, k: usize) -> R<Vec<String>> {
        let Some(lam) = self.m.lams.get(k) else {
            return no("a lambda that does not exist", None);
        };
        let (lambda, ptys) = (lam.lambda, lam.params.clone());
        let Some(l) = self.m.prog.lambdas.get(lambda as usize) else {
            return no("a lambda that does not exist", None);
        };
        // Where lowering made the lambda around a std function.
        self.dynamic = Some("%site".into());
        let mut params = vec!["ptr %env".to_string(), "i32 %site".to_string()];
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
        for (i, (pat, (mode, t))) in l.params.iter().zip(&ptys).enumerate() {
            if *mode == Mode::Mut {
                // The caller's place itself, as a named function's `mut`
                // parameter is (DOC-SPEC 15); the checker makes it a name.
                let Pat::Bind(s) = pat else {
                    return no("a `mut` parameter written as a pattern", Some(l.loc));
                };
                params.push(format!("ptr %s{s}"));
                self.mut_slots.insert(*s);
                self.owned.insert(*s);
                self.mutable.insert(*s);
                continue;
            }
            let lt = self.lty(t)?;
            params.push(format!("{lt} %a{i}"));
            if let Pat::Bind(s) = pat {
                self.line(&format!("store {lt} %a{i}, ptr %s{s}"));
                // A `take` parameter is the lambda's to release (design
                // 714).
                if *mode == Mode::Take {
                    self.own_slot(*s);
                }
                continue;
            }
            if *mode == Mode::Take {
                return no("a `take` parameter written as a pattern", Some(l.loc));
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

    /// The helper of std member `op` used as a value at `loc`: a stream
    /// maker's [`Helper::Maker`] (BK-55), any other member's
    /// [`Helper::StdValue`], the thunk of its direct call (BK-63).
    pub(super) fn std_value_helper(
        &self,
        op: u32,
        ord: Option<agl_ir::OrdBy>,
        codec: Option<agl_ir::CodecId>,
        stream: Option<agl_ir::StreamImpl>,
        overflow: agl_ir::Overflow,
        loc: Loc,
    ) -> R<Helper> {
        let Some(r) = self.m.prog.std.get(op as usize) else {
            return no("a std member that does not exist", Some(loc));
        };
        let maker = |writer, sized| Helper::Maker {
            writer,
            sized,
            stream,
        };
        Ok(match (r.owner.as_str(), r.name.as_str()) {
            ("Reader", "over") => maker(false, false),
            ("Reader", "sized") => maker(false, true),
            ("Writer", "over") => maker(true, false),
            _ => Helper::StdValue {
                op,
                ord,
                codec,
                stream,
                overflow,
            },
        })
    }

    /// A std member or constructor used as a value: helper `kind` (a
    /// [`Helper::StdValue`], [`Helper::Maker`] or [`Helper::CtorValue`])
    /// as a value of type `ty`, its environment [`STD_ENV`] (BK-55,
    /// BK-63). A type lowering did not give is refused at `loc`, with the
    /// reason lowering gave when it gave one (BK-4).
    pub(super) fn value_thunk(&mut self, kind: Helper, ty: &ValTy, loc: Loc) -> R<V> {
        match ty {
            ValTy::Fn(..) => {}
            ValTy::Other(why) => return no(why.clone(), Some(loc)),
            _ => return no("a function used as a value", Some(loc)),
        }
        let h = self.m.helper(kind, ty);
        Ok(self.fn_value(&h, STD_ENV, ty.clone()))
    }

    /// The body of a [`Helper::StdValue`] or [`Helper::CtorValue`] of
    /// function type `t`, its signature and result type: a frame of one
    /// slot per parameter, each the caller's (read, never released here)
    /// or a constructor's `take` (moved into the value), and the direct call or construction over them, its sites the one
    /// the thunk was called at (`%site`). `Err` starts a new return trace
    /// there, as `agl run` does for a call through the value (BK-63). A
    /// member whose emission bakes its site into another function is
    /// refused (#788).
    pub(super) fn value_body(&mut self, t: &ValTy, kind: Helper) -> R<(String, String)> {
        let what = match kind {
            Helper::StdValue { op, .. } => match self.m.prog.std.get(op as usize) {
                Some(r) => format!("`{}.{}` as a value", r.owner, r.name),
                None => return no("a std member that does not exist", None),
            },
            _ => "a constructor as a value".to_string(),
        };
        let ValTy::Fn(ps, ret) = t else {
            return no(what, None);
        };
        // A member with a `mut` or `take` parameter (as `net.serve`) is
        // refused here, as is one that never returns. A constructor's
        // `take` parameter is the thunk's, moved into the value it builds
        // (decision RS-27).
        let ctor = matches!(kind, Helper::CtorValue { .. });
        let refused = |m: &Mode| *m == Mode::Mut || (*m == Mode::Take && !ctor);
        if ps.iter().any(|(m, _)| refused(m)) || **ret == ValTy::Never {
            return no(what, None);
        }
        let ret = (**ret).clone();
        let rl = self.lty(&ret)?;
        self.slots = ps.iter().map(|(_, p)| p.clone()).collect();
        self.dynamic = Some("%site".into());
        self.at = self.m.site;
        let mut params = Vec::new();
        let mut args = Vec::new();
        for (i, (m, p)) in ps.iter().enumerate() {
            let l = self.lty(p)?;
            let _ = writeln!(self.allocas, "  %s{i} = alloca {l}");
            self.line(&format!("store {l} %a{i}, ptr %s{i}"));
            params.push(format!(", {l} %a{i}"));
            let Ok(s) = u32::try_from(i) else {
                return no(what, None);
            };
            if *m == Mode::Take {
                // Owned, and moved out whole: nothing is left to release.
                self.owned.insert(s);
                args.push(Expr::Move(Place {
                    root: s,
                    fields: Vec::new(),
                }));
            } else {
                args.push(Expr::Local(s));
            }
        }
        let e = match kind {
            Helper::StdValue {
                op,
                ord,
                codec,
                stream,
                overflow,
            } => Expr::Std {
                op,
                args: args.into_iter().map(Arg::Value).collect(),
                loc: Loc::DYNAMIC,
                ord,
                codec,
                stream,
                overflow,
                count: None,
            },
            Helper::CtorValue { ty, targs, variant } => {
                let made = Expr::Construct {
                    ty,
                    targs,
                    variant,
                    args,
                };
                // `Result`'s `Err`, as lowering's `err_at` tests it.
                if ty == self.m.prog.prelude.result && variant == Some(1) {
                    Expr::ErrAt {
                        value: Box::new(made),
                        from: None,
                        loc: Loc::DYNAMIC,
                    }
                } else {
                    made
                }
            }
            _ => return no(what, None),
        };
        let outer = std::mem::take(&mut self.m.dynamic_baked);
        let v = self.expr(&e, Some(&ret))?;
        if std::mem::replace(&mut self.m.dynamic_baked, outer) {
            return no(what, None);
        }
        if !matches!(v.ty, ValTy::Never) {
            let v = self.coerce(v, &ret, None)?;
            self.line(&format!("store {rl} {}, ptr %r", v.op));
        }
        let sig = format!("{rl} @h{{k}}(ptr %env, i32 %site{})", params.concat());
        Ok((sig, rl))
    }

    pub(super) fn fn_value(&mut self, f: &str, env: &str, ty: ValTy) -> V {
        let a = self.t();
        self.line(&format!("{a} = insertvalue {FN_LTY} poison, ptr {f}, 0"));
        let b = self.t();
        self.line(&format!("{b} = insertvalue {FN_LTY} {a}, ptr {env}, 1"));
        V { op: b, ty }
    }

    /// `callee(args)` through a function value, at `loc`.
    pub(super) fn call_value(
        &mut self,
        callee: &Expr,
        args: &[Arg],
        loc: Loc,
        forward: bool,
    ) -> R<V> {
        let f = self.expr(callee, None)?;
        if matches!(f.ty, ValTy::Never) {
            return Ok(f);
        }
        let ValTy::Fn(ps, _) = &f.ty else {
            return no("a call of a value that is no function", Some(loc));
        };
        let ps = ps.clone();
        // A callee or read argument the call made is held until it
        // returns, then released; a `take` argument is held until the call
        // gives it to the callee, as a direct call's is (design 714).
        let mut held = Vec::new();
        if self.made(callee, &f) {
            held.push((self.hold(&f)?, true));
        }
        let mut vals = Vec::new();
        // A `mut` argument is the caller's place itself, written in place
        // (CL-10), walked once every value argument is made (BK-77).
        let mut places = Vec::new();
        for (a, (mode, p)) in args.iter().zip(&ps) {
            if *mode == Mode::Mut {
                places.push((vals.len(), self.mut_path(a, loc)?));
                vals.push(V {
                    op: String::new(),
                    ty: p.clone(),
                });
                continue;
            }
            let Arg::Value(x) = a else {
                return no(
                    "a `mut` argument to a parameter that is not `mut`",
                    Some(loc),
                );
            };
            let v = self.eval(x, Some(p))?;
            if matches!(v.ty, ValTy::Never) {
                for (h, _) in held.into_iter().rev() {
                    self.unhold(h, false)?;
                }
                return Ok(V::never());
            }
            if *mode == Mode::Take {
                // An owning position (BK-15).
                let v = self.own(x, v)?;
                held.push((self.hold(&v)?, false));
                vals.push(v);
                continue;
            }
            if self.made(x, &v) {
                held.push((self.hold(&v)?, true));
            }
            vals.push(v);
        }
        let written = self.walk_places(places, &mut vals, |v, at| at.clone_into(&mut v.op));
        let given: Vec<String> = held
            .iter()
            .filter(|(_, release)| !release)
            .filter_map(|(h, _)| h.as_ref().map(|(p, _, _)| p.clone()))
            .collect();
        let at = self.site(loc);
        // The frame this function was called in gives way to the callee's,
        // and is there again for the caller to close.
        let frame = forward.then(|| self.yield_frame());
        let r = self.apply_given(&f, &vals, &given, &written, &at, Some(loc))?;
        if let Some(depth) = frame {
            self.pop(&depth);
        }
        let live = !matches!(r.ty, ValTy::Never);
        self.mark_places(&written, live);
        for (h, release) in held.into_iter().rev() {
            self.unhold(h, release && live)?;
        }
        Ok(r)
    }

    /// Function value `f` called with `args`, its site `loc` pushed on the
    /// shadow stack for the call.
    pub(super) fn apply(&mut self, f: &V, args: &[V], loc: Loc) -> R<V> {
        let at = self.site(loc);
        self.apply_at(f, args, &at, Some(loc))
    }

    /// As [`Fn::apply`], with the site an `i32` operand: a `Seq` thunk
    /// pushes the site its consumer was called at, known at run time.
    pub(super) fn apply_at(&mut self, f: &V, args: &[V], at: &str, loc: Option<Loc>) -> R<V> {
        self.apply_given(f, args, &[], &[], at, loc)
    }

    /// As [`Fn::apply_at`], each argument passed in its parameter's mode
    /// (a `mut` one's operand is the address of the caller's place).
    /// `given` holds the `take` arguments, the callee's once it is called:
    /// a trap in it does not release them here, and marks the places
    /// `written` ([`Fn::call_marking`]). A std function value
    /// (its environment [`STD_ENV`]) pushes no frame, as `agl run` counts
    /// none for it (BK-54, BK-63).
    pub(super) fn apply_given(
        &mut self,
        f: &V,
        args: &[V],
        given: &[String],
        written: &[Written],
        at: &str,
        loc: Option<Loc>,
    ) -> R<V> {
        let ValTy::Fn(ps, ret) = &f.ty else {
            return no("a call of a value that is no function", loc);
        };
        let (ps, ret) = (ps.clone(), (**ret).clone());
        let mut ops = vec![String::new(), format!("i32 {at}")];
        for (v, (m, p)) in args.iter().zip(&ps) {
            if *m == Mode::Mut {
                ops.push(format!("ptr {}", v.op));
                continue;
            }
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
        let s = self.t();
        self.line(&format!("{s} = icmp eq ptr {env}, {STD_ENV}"));
        let (skip, push) = (self.label("stdcall"), self.label("framecall"));
        self.line(&format!("br i1 {s}, label %{skip}, label %{push}"));
        // A frame slot: the block that pops is not only reached from here.
        let slot = self.take("i64");
        self.start(&push);
        let depth = self.push(at)?;
        self.line(&format!("store i64 {depth}, ptr {slot}"));
        self.br(&skip);
        self.start(&skip);
        let r = self.t();
        let call = format!("{rl} {fp}({})", ops.join(", "));
        self.call_marking(Some(&r), &call, given, written)?;
        let (pop, popped) = (self.label("pop"), self.label("popped"));
        self.line(&format!("br i1 {s}, label %{popped}, label %{pop}"));
        self.start(&pop);
        let depth = self.t();
        self.line(&format!("{depth} = load i64, ptr {slot}"));
        self.give("i64".into(), slot);
        self.pop(&depth);
        self.br(&popped);
        self.start(&popped);
        if ret == ValTy::Never {
            self.line("unreachable");
            self.dead();
            return Ok(V::never());
        }
        Ok(V { op: r, ty: ret })
    }
}
