//! `std.proc` (DOC-SPEC 13; designs 736, 847 and 1094). `Proc.only` makes
//! a view of the capability's scope. `Proc.run` is an I/O point, then the
//! check of that view's list. Under the simulated `Io` a seeded `main`
//! scripts no program (`testing` is test-only), so it is then `NotFound`;
//! under the real one it is the runtime's `agl_rt_proc_run`, which starts
//! the program, pumps its pipes and reaps it. An `Err` starts its return
//! trace at the call (AR-2).

use super::{At, Fn, R, Site, V, no};
use agl_ir::{IntTy, Loc, Shape, ValTy};

/// What `agl_rt_proc_run` writes (`agl-rt` `proc.rs` `ProcOut`).
const PROC_OUT: &str = "{ i64, %str, %str }";

impl Fn<'_, '_> {
    /// `owner.name` of `Proc` on the evaluated arguments `vals`, receiver
    /// first. Arguments are only read: the caller releases what it made
    /// for them.
    pub(super) fn proc_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        match (owner, name, vals) {
            ("Proc", "only", [io, programs]) => self.only("agl_rt_proc_only", io, programs),
            ("Proc", "run", [io, program, args, stdin]) => {
                self.proc_run(io, [program, args, stdin], loc)
            }
            _ => no(format!("`{owner}.{name}`"), Some(loc)),
        }
    }

    /// `Proc.run(program, args:, stdin:)`: `Err(Cancelled)` when the scope
    /// was cancelled before or during the run; `Err(Denied(program))` when
    /// `io`'s `only` leaves the program out (NC-4); else `NotFound` under
    /// the simulated `Io`, and under the real one `Ok(Output)` from the
    /// status and the two outputs the runtime wrote, or the `proc.Error`
    /// variant it named, with its text.
    fn proc_run(&mut self, io: &V, [program, args, stdin]: [&V; 3], loc: Loc) -> R<V> {
        let (output, error) = (
            self.proc_type("Output", loc)?,
            self.proc_type("Error", loc)?,
        );
        let cancelled = ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        };
        let err = ValTy::Union(vec![cancelled.clone(), error.clone()]);
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![output.clone(), err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let trace = self.m.loc(loc).trace(Site::Run as usize);
        let c = self.t();
        self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", io.op));
        let [stop, check, denied, run, ok, fail, done] = [
            "runcancelled",
            "runcheck",
            "rundenied",
            "run",
            "runok",
            "runerr",
            "randone",
        ]
        .map(|l| self.label(l));
        self.line(&format!("br i1 {c}, label %{stop}, label %{check}"));

        self.start(&stop);
        let cv = self.build(&cancelled, Some(0), &[])?;
        let e = self.coerce(cv, &err, Some(loc))?;
        self.proc_err(&res, e, &slot, trace)?;
        self.br(&done);

        self.start(&check);
        let pp = self.spill(program)?;
        let allowed = self.t();
        self.line(&format!(
            "{allowed} = call i1 @agl_rt_proc_allows(ptr {}, ptr {pp})",
            io.op
        ));
        self.line(&format!("br i1 {allowed}, label %{run}, label %{denied}"));
        self.start(&denied);
        let e = self.proc_named(&error, "Denied", program, loc)?;
        let e = self.coerce(e, &err, Some(loc))?;
        self.proc_err(&res, e, &slot, trace)?;
        self.br(&done);

        self.start(&run);
        if self.m.opts.simulated() {
            let e = self.proc_named(&error, "NotFound", program, loc)?;
            let e = self.coerce(e, &err, Some(loc))?;
            self.proc_err(&res, e, &slot, trace)?;
            self.br(&done);
            self.start(&done);
            return self.load(res, &slot);
        }
        let (ap, sp) = (self.spill(args)?, self.spill(stdin)?);
        let out = self.alloca(PROC_OUT);
        let st = self.t();
        let site = self.m.loc(loc);
        self.line(&format!(
            "{st} = call i32 @agl_rt_proc_run(ptr {}, ptr {pp}, ptr {ap}, ptr {sp}, ptr {out}, i32 {site})",
            io.op
        ));
        self.line(&format!(
            "switch i32 {st}, label %{fail} [ i32 0, label %{ok}  i32 1, label %{stop} ]"
        ));

        self.start(&ok);
        let mut fields = Vec::new();
        for (k, ty) in [ValTy::Int(IntTy::Int), ValTy::Bytes, ValTy::Bytes]
            .into_iter()
            .enumerate()
        {
            let fp = self.t();
            self.line(&format!(
                "{fp} = getelementptr {PROC_OUT}, ptr {out}, i32 0, i32 {k}"
            ));
            fields.push(self.load(ty, &fp)?);
        }
        let o = self.build(&output, None, &fields)?;
        let r = self.build(&res, Some(0), &[o])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(&done);

        self.start(&fail);
        let kp = self.t();
        self.line(&format!(
            "{kp} = getelementptr {PROC_OUT}, ptr {out}, i32 0, i32 0"
        ));
        let kind = self.t();
        self.line(&format!("{kind} = load i64, ptr {kp}"));
        let tp = self.t();
        self.line(&format!(
            "{tp} = getelementptr {PROC_OUT}, ptr {out}, i32 0, i32 1"
        ));
        let text = self.load(ValTy::Str, &tp)?;
        let [nf, den, failed] = [(); 3].map(|()| self.label("runfail"));
        self.line(&format!(
            "switch i64 {kind}, label %{failed} [ i64 0, label %{nf}  i64 1, label %{den} ]"
        ));
        for (l, name) in [(&nf, "NotFound"), (&den, "Denied"), (&failed, "Failed")] {
            self.start(l);
            let v = self.proc_variant(&error, name, loc)?;
            let ev = self.build(&error, Some(v), std::slice::from_ref(&text))?;
            let e = self.coerce(ev, &err, Some(loc))?;
            self.proc_err(&res, e, &slot, trace)?;
            self.br(&done);
        }
        self.start(&done);
        self.load(res, &slot)
    }

    /// The index of variant `name` of `proc.Error`, which is `error`.
    fn proc_variant(&self, error: &ValTy, name: &str, loc: Loc) -> R<usize> {
        let ValTy::Named { ty, .. } = error else {
            return no("`proc.Error`", Some(loc));
        };
        let info = self.m.type_info(*ty)?;
        let Shape::Sum(vs) = &info.shape else {
            return no("`proc.Error`", Some(loc));
        };
        match vs.iter().position(|v| v.name == name) {
            Some(v) => Ok(v),
            None => no(format!("`proc.{name}`"), Some(loc)),
        }
    }

    /// Variant `name` of `error`, holding the program's name, which the
    /// caller still owns.
    fn proc_named(&mut self, error: &ValTy, name: &str, program: &V, loc: Loc) -> R<V> {
        let v = self.proc_variant(error, name, loc)?;
        self.retain(program)?;
        self.build(error, Some(v), std::slice::from_ref(program))
    }

    /// Stores `Err(e)` of `res` in `slot`, its trace started at `trace`.
    fn proc_err(&mut self, res: &ValTy, e: V, slot: &str, trace: At) -> R<()> {
        let rl = self.lty(res)?;
        let r = self.build(res, Some(1), &[e])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        let tp = self.t();
        self.line(&format!(
            "{tp} = getelementptr {rl}, ptr {slot}, i32 0, i32 2"
        ));
        self.line(&format!("call void @agl_trace_push(ptr {tp}, i32 {trace})"));
        Ok(())
    }

    /// The std type `proc.<name>`, which a program may use without
    /// importing `std.proc`.
    fn proc_type(&self, name: &str, loc: Loc) -> R<ValTy> {
        match self.m.prog.std_type(&format!("proc.{name}")) {
            Some(ty) => Ok(ValTy::Named {
                ty,
                args: Vec::new(),
            }),
            None => no(format!("`proc.{name}`"), Some(loc)),
        }
    }
}
