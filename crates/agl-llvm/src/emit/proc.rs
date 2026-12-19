//! `std.proc` (DOC-SPEC 13). Under the simulated `Io` (8 "Simulation";
//! design 736) a seeded `main` scripts no program (`testing` is
//! test-only), so `Proc.run` is an I/O point and then `NotFound`. Under
//! the real `Io` (design 847) it is an I/O point and then the runtime's
//! `agl_rt_proc_run`, which starts the program, pumps its pipes and reaps
//! it. An `Err` starts its return trace at the call (AR-2).

use super::{Fn, R, Site, V, no};
use agl_ir::{IntTy, Loc, Shape, ValTy};

/// What `agl_rt_proc_run` writes (`agl-rt` `proc.rs` `ProcOut`).
const PROC_OUT: &str = "{ i64, %str, %str }";

impl Fn<'_, '_> {
    /// `owner.name` of `Proc` on the evaluated arguments `vals`, receiver
    /// first. `args` and `stdin` are only read: the caller releases what
    /// it made for them.
    pub(super) fn proc_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let ("Proc", "run", [io, program, args, stdin]) = (owner, name, vals) else {
            return no(format!("`{owner}.{name}`"), Some(loc));
        };
        if self.m.opts.simulate.is_none() {
            return self.proc_run_real(io, [program, args, stdin], loc);
        }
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
            args: vec![output, err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let c = self.t();
        self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", io.op));
        let (stop, run, done) = (
            self.label("runcancelled"),
            self.label("run"),
            self.label("randone"),
        );
        self.line(&format!("br i1 {c}, label %{stop}, label %{run}"));
        self.start(&stop);
        let cv = self.build(&cancelled, Some(0), &[])?;
        let e = self.coerce(cv, &err, Some(loc))?;
        let r = self.build(&res, Some(1), &[e])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(&done);
        self.start(&run);
        let ValTy::Named { ty: et, .. } = &error else {
            return no("`proc.Error`", Some(loc));
        };
        let info = self.m.type_info(*et)?;
        let Shape::Sum(vs) = &info.shape else {
            return no("`proc.Error`", Some(loc));
        };
        let Some(v) = vs.iter().position(|v| v.name == "NotFound") else {
            return no("`proc.NotFound`", Some(loc));
        };
        // `NotFound` keeps the program's name, which the caller still owns.
        self.retain(program)?;
        let nf = self.build(&error, Some(v), std::slice::from_ref(program))?;
        let e = self.coerce(nf, &err, Some(loc))?;
        let r = self.build(&res, Some(1), &[e])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(&done);
        self.start(&done);
        // Both ways the call gives an `Err`, which the interpreter starts
        // a trace for.
        let tp = self.t();
        self.line(&format!(
            "{tp} = getelementptr {rl}, ptr {slot}, i32 0, i32 2"
        ));
        let trace = self.m.loc(loc) * super::SITE_KINDS + Site::Run as usize;
        self.line(&format!("call void @agl_trace_push(ptr {tp}, i32 {trace})"));
        self.load(res, &slot)
    }

    /// `Proc.run(program, args:, stdin:)` under the real `Io`: the io
    /// point, then the runtime's run. `Ok(Output)` from the status and the
    /// two outputs it wrote; `Err(Cancelled)` when the scope was cancelled
    /// before or during the run; else the `proc.Error` variant it named,
    /// with its text. Each `Err` starts a trace at the call.
    fn proc_run_real(&mut self, io: &V, [program, args, stdin]: [&V; 3], loc: Loc) -> R<V> {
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
        let ValTy::Named { ty: et, .. } = &error else {
            return no("`proc.Error`", Some(loc));
        };
        let info = self.m.type_info(*et)?;
        let Shape::Sum(vs) = &info.shape else {
            return no("`proc.Error`", Some(loc));
        };
        let mut variants = Vec::new();
        for name in ["NotFound", "Denied", "Failed"] {
            let Some(v) = vs.iter().position(|v| v.name == name) else {
                return no(format!("`proc.{name}`"), Some(loc));
            };
            variants.push(v);
        }
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let trace = self.m.loc(loc) * super::SITE_KINDS + Site::Run as usize;
        let c = self.t();
        self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", io.op));
        let (stop, run, ok, fail, done) = (
            self.label("runcancelled"),
            self.label("run"),
            self.label("runok"),
            self.label("runerr"),
            self.label("randone"),
        );
        self.line(&format!("br i1 {c}, label %{stop}, label %{run}"));

        self.start(&stop);
        let cv = self.build(&cancelled, Some(0), &[])?;
        let e = self.coerce(cv, &err, Some(loc))?;
        self.proc_err(&res, e, &slot, trace)?;
        self.br(&done);

        self.start(&run);
        let (pp, ap, sp) = (self.spill(program)?, self.spill(args)?, self.spill(stdin)?);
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
        let arms: Vec<String> = variants.iter().map(|_| self.label("runfail")).collect();
        let [nf, den, failed] = arms.as_slice() else {
            return no("`proc.Error`", Some(loc));
        };
        self.line(&format!(
            "switch i64 {kind}, label %{failed} [ i64 0, label %{nf}  i64 1, label %{den} ]"
        ));
        for (l, v) in arms.iter().zip(&variants) {
            self.start(l);
            let ev = self.build(&error, Some(*v), std::slice::from_ref(&text))?;
            let e = self.coerce(ev, &err, Some(loc))?;
            self.proc_err(&res, e, &slot, trace)?;
            self.br(&done);
        }
        self.start(&done);
        self.load(res, &slot)
    }

    /// Stores `Err(e)` of `res` in `slot`, its trace started at `trace`.
    fn proc_err(&mut self, res: &ValTy, e: V, slot: &str, trace: usize) -> R<()> {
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
