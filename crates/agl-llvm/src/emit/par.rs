//! `List.par_map` (DOC-SPEC 11 Data parallelism, DOC-SPEC 13; design 997,
//! choice 7). The call site is `map`'s loop, but for what comes before it: the
//! runtime runs items on the workers that are idle, and says from which on the
//! loop is to go on. As `f` is pure, that is the same to the program.
//!
//! The runtime (`agl-rt` `par.rs`) runs the items a chunk at a time, through a
//! function made here for each type of `f`. It catches a trap, whose item the
//! loop then runs again, and the raise that gives an item up.

use super::closure::FN_LTY;
use super::helper::Helper;
use super::{Fn, R, V, no};
use agl_ir::{Loc, ValTy};

/// `agl-rt`'s `par::Call`: what runs a chunk; the list of items and its
/// release helper; `f`; the list of results, the size of one and its release
/// helper; how many items; the item that trapped; the site of the call.
const CALL_LTY: &str = "{ ptr, ptr, ptr, { ptr, ptr }, ptr, i64, ptr, i64, i64, i32 }";

/// `agl-rt`'s `par::Turn`, what a worker does for a call: the item it is at,
/// and where the last one that `map` reaches is.
const TURN_LTY: &str = "{ i64, ptr }";

/// The signature of [`Helper::ParRun`] and [`Helper::ParItems`].
const RUN_SIG: &str = "i64 @h{k}(ptr %call, ptr %turn, i64 %from, i64 %to)";

/// A `par_map` between what the runtime did and its loop.
pub(super) struct Parallel {
    call: String,
    /// The item the loop starts at.
    pub(super) from: String,
}

impl Fn<'_, '_> {
    /// Before the loop of a `par_map` at `loc`, of `f` over the `n` items of
    /// list `l`, whose results go into the empty list `out`: runs items on
    /// idle workers, and leaves `out` with the results of those before the one
    /// the loop starts at. `None` where one worker runs everything, `f` never
    /// returns, or it takes the items as another type.
    pub(super) fn par_open(
        &mut self,
        f: &V,
        l: &V,
        n: &str,
        out: &str,
        loc: Loc,
    ) -> R<Option<Parallel>> {
        let (ValTy::Fn(ps, ret), ValTy::List(e)) = (&f.ty, &l.ty) else {
            return no("`List.par_map` of this value", Some(loc));
        };
        let ret = (**ret).clone();
        let same = matches!(ps.as_slice(), [(_, p)] if p == &**e);
        if !self.m.gives_up() || matches!(ret, ValTy::Never) || !same {
            return Ok(None);
        }
        let run = self.m.helper(Helper::ParRun, &f.ty);
        let (items, made) = (self.release_fn(&l.ty), self.release_fn(&ret));
        let size = self.esize(&ret)?;
        let site = self.site(loc);
        let call = self.alloca(CALL_LTY);
        for (i, v) in [
            format!("ptr {run}"),
            format!("ptr {}", l.op),
            format!("ptr {items}"),
            format!("{FN_LTY} {}", f.op),
            format!("ptr {out}"),
            format!("i64 {size}"),
            format!("ptr {made}"),
            format!("i64 {n}"),
            "i64 -1".to_string(),
            format!("i32 {site}"),
        ]
        .iter()
        .enumerate()
        {
            let p = self.call_field(&call, i);
            self.line(&format!("store {v}, ptr {p}"));
        }
        let from = self.t();
        self.line(&format!("{from} = call i64 @agl_rt_par(ptr {call})"));
        Ok(Some(Parallel { call, from }))
    }

    /// After the loop of `par`, which did not trap: a debug build ends the
    /// program when an item had.
    pub(super) fn par_close(&mut self, par: &Parallel) {
        self.line(&format!("call void @agl_rt_par_done(ptr {})", par.call));
    }

    /// The address of field `i` of the [`CALL_LTY`] at `call`.
    fn call_field(&mut self, call: &str, i: usize) -> String {
        let p = self.t();
        self.line(&format!(
            "{p} = getelementptr {CALL_LTY}, ptr {call}, i32 0, i32 {i}"
        ));
        p
    }

    /// The body of [`Helper::ParRun`], for functions of type `t`: runs
    /// [`Helper::ParItems`], and gives -1 when that raised.
    pub(super) fn par_run_body(&mut self, t: &ValTy) -> &'static str {
        let items = self.m.helper(Helper::ParItems, t);
        let (r, lp) = (self.t(), self.t());
        let (ok, caught) = (self.label("ran"), self.label("caught"));
        self.eh = true;
        self.line(&format!("{r} = invoke i64 {items}(ptr %call, ptr %turn, i64 %from, i64 %to) to label %{ok} unwind label %{caught}"));
        self.start(&caught);
        self.line(&format!("{lp} = landingpad {{ ptr, i32 }} catch ptr null"));
        self.line("ret i64 -1");
        self.start(&ok);
        self.line(&format!("ret i64 {r}"));
        RUN_SIG
    }

    /// The body of [`Helper::ParItems`], for functions of type `t`: stores
    /// the results of the items `from` up to `to`, but stops before one that
    /// `map` never reaches, and gives the one after the last it ran.
    pub(super) fn par_items_body(&mut self, t: &ValTy) -> R<&'static str> {
        let ValTy::Fn(ps, ret) = t else {
            return no("`List.par_map` of this value", None);
        };
        let [(_, e)] = ps.as_slice() else {
            return no("`List.par_map` of this function", None);
        };
        let (e, ret) = (e.clone(), (**ret).clone());
        let [l, f, out, site] = [(1, "ptr"), (3, FN_LTY), (4, "ptr"), (9, "i32")].map(|(i, ty)| {
            let (p, r) = (self.call_field("%call", i), self.t());
            self.line(&format!("{r} = load {ty}, ptr {p}"));
            r
        });
        let (p, stop) = (self.t(), self.t());
        self.line(&format!(
            "{p} = getelementptr {TURN_LTY}, ptr %turn, i32 0, i32 1"
        ));
        self.line(&format!("{stop} = load ptr, ptr {p}"));
        let f = V {
            op: f,
            ty: t.clone(),
        };
        let at = self.alloca("i64");
        self.line(&format!("store i64 %from, ptr {at}"));
        let (head, look, inner, end) = (
            self.label("item"),
            self.label("look"),
            self.label("run"),
            self.label("ran"),
        );
        self.br(&head);
        self.start(&head);
        let (i, more) = (self.t(), self.t());
        self.line(&format!("{i} = load i64, ptr {at}"));
        self.line(&format!("{more} = icmp slt i64 {i}, %to"));
        self.line(&format!("br i1 {more}, label %{look}, label %{end}"));
        self.start(&look);
        let (last, reached) = (self.t(), self.t());
        self.line(&format!(
            "{last} = load atomic i64, ptr {stop} monotonic, align 8"
        ));
        self.line(&format!("{reached} = icmp sle i64 {i}, {last}"));
        self.line(&format!("br i1 {reached}, label %{inner}, label %{end}"));
        self.start(&inner);
        self.line(&format!("store i64 {i}, ptr %turn"));
        let x = self.elem(&l, &e, &i)?;
        let y = self.apply_at(&f, &[x], &site, None)?;
        self.put(&out, &ret, &i, &y)?;
        let next = self.t();
        self.line(&format!("{next} = add i64 {i}, 1"));
        self.line(&format!("store i64 {next}, ptr {at}"));
        self.br(&head);
        self.start(&end);
        self.line(&format!("ret i64 {i}"));
        Ok(RUN_SIG)
    }
}
