//! `std.proc` under the simulated `Io` (DOC-SPEC 13, 8 "Simulation";
//! design 736). A seeded `main` scripts no program (`testing` is
//! test-only), so `Proc.run` is an I/O point and then `NotFound`; under
//! the real `Io` it is refused at build time (BK-4). Its `Err` starts its
//! return trace at the call (AR-2).

use super::{Fn, R, Site, V, no};
use agl_ir::{Loc, Shape, ValTy};

impl Fn<'_, '_> {
    /// `owner.name` of `Proc` on the evaluated arguments `vals`, receiver
    /// first. `args` and `stdin` are only read: the caller releases what
    /// it made for them.
    pub(super) fn proc_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let ("Proc", "run", [io, program, _args, _stdin]) = (owner, name, vals) else {
            return no(format!("`{owner}.{name}`"), Some(loc));
        };
        if self.m.opts.simulate.is_none() {
            return no("`Proc.run` under the real `Io`", Some(loc));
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
