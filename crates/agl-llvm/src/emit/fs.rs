//! `std.fs` and `Console.read_line` under the simulated `Io` (DOC-SPEC 13,
//! "Files and network", "Console"; DOC-SPEC 11, the simulated row; design
//! 736). Each member is a switch point first, as `agl run`'s natives are:
//! a cancelled scope gives `Err(Cancelled)` before the file system is
//! touched. An `Fs` member is then one call into `agl-rt` `sim/fs.rs`, the
//! world's in-memory file system; the simulated standard input is empty.
//! A member's `Err` starts its return trace at the call (AR-2). A build
//! under the real `Io` refuses them all (BK-4).

use super::{Fn, R, SITE_KINDS, Site, V, no};
use agl_ir::{IntTy, Loc, Shape, ValTy};

/// `fs.Error`'s variants, in the order the runtime numbers them: its
/// outcome `1 + k` is variant `k`, and `0` is `Ok`.
const VARIANTS: [&str; 4] = ["NotFound", "Denied", "Exists", "Failed"];

/// The compiled `Fs` members: name, arguments after the receiver, what it
/// calls and its return-trace site. Each is a switch point (TK-3).
const MEMBERS: [(&str, usize, Op, Site); 9] = [
    ("read_string", 1, Op::Read { text: true }, Site::ReadString),
    ("read_bytes", 1, Op::Read { text: false }, Site::ReadBytes),
    ("write_string", 2, Op::Write, Site::WriteString),
    ("write_bytes", 2, Op::Write, Site::WriteBytes),
    ("list", 1, Op::List, Site::List),
    ("stat", 1, Op::Stat, Site::Stat),
    ("remove", 1, Op::Remove, Site::Remove),
    ("make_dir", 1, Op::MakeDir, Site::MakeDir),
    ("rename", 2, Op::Rename, Site::Rename),
];

/// Whether `Fs.name` is a compiled member, and so a switch point.
pub(super) fn is_member(name: &str) -> bool {
    MEMBERS.iter().any(|m| m.0 == name)
}

/// What a compiled `Fs` member calls and gives.
#[derive(Clone, Copy)]
enum Op {
    /// `read_string` (`text`) or `read_bytes`.
    Read {
        text: bool,
    },
    Write,
    List,
    Stat,
    Remove,
    MakeDir,
    Rename,
}

impl Fn<'_, '_> {
    /// `Fs.name` on the evaluated arguments `vals`, receiver first.
    pub(super) fn fs_member(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Fs.{name}`"), Some(loc));
        if self.m.opts.simulate.is_none() {
            return refuse();
        }
        let (Some(io), args) = (vals.first(), vals.get(1..).unwrap_or_default()) else {
            return refuse();
        };
        let Some(&(_, _, op, site)) = MEMBERS.iter().find(|m| m.0 == name && m.1 == args.len())
        else {
            return refuse();
        };
        let entry = match op {
            Op::List | Op::Stat => Some(self.fs_entry_ty(loc)?),
            _ => None,
        };
        let payload = match (&op, &entry) {
            (Op::Read { text: true }, _) => ValTy::Str,
            (Op::Read { text: false }, _) => ValTy::Bytes,
            (Op::List, Some(e)) => ValTy::List(Box::new(e.clone())),
            (Op::Stat, Some(e)) => e.clone(),
            _ => ValTy::Unit,
        };
        let err = self.fs_error_ty(loc)?;
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![payload.clone(), err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let trace = self.m.loc(loc) * SITE_KINDS + site as usize;
        let done = self.label("fsdone");
        let go = self.cancelled_or_go(io, &res, (&slot, &done), trace, loc)?;
        self.start(&go);

        let mut ptrs = Vec::with_capacity(args.len());
        for a in args {
            ptrs.push(format!("ptr {}", self.spill(a)?));
        }
        let out = self.alloca("%str");
        // An entry's record, or the list of them, and where its fields go.
        let (value, shape) = match (&op, &entry) {
            (Op::Stat, Some(e)) => {
                let el = self.lty(e)?;
                (Some(self.alloca(&el)), Some(self.entry_shape(e, loc)?))
            }
            (Op::List, Some(e)) => (Some(self.alloca("ptr")), Some(self.entry_shape(e, loc)?)),
            _ => (None, None),
        };
        let call = match op {
            Op::Read { text } => format!(
                "agl_rt_fs_read({}, i32 {}",
                ptrs.join(", "),
                i32::from(text)
            ),
            Op::Write => format!("agl_rt_fs_write({}", ptrs.join(", ")),
            Op::List | Op::Stat => {
                let f = if matches!(op, Op::List) {
                    "list"
                } else {
                    "stat"
                };
                format!(
                    "agl_rt_fs_{f}({}, ptr {}, ptr {}",
                    ptrs.join(", "),
                    value.clone().unwrap_or_default(),
                    shape.unwrap_or_default()
                )
            }
            Op::Remove => format!("agl_rt_fs_remove({}", ptrs.join(", ")),
            Op::MakeDir => format!("agl_rt_fs_make_dir({}", ptrs.join(", ")),
            Op::Rename => format!("agl_rt_fs_rename({}", ptrs.join(", ")),
        };
        let st = self.t();
        self.line(&format!("{st} = call i32 @{call}, ptr {out})"));
        let okl = self.label("fsok");
        let errs: Vec<String> = VARIANTS.iter().map(|_| self.label("fserr")).collect();
        let cases: Vec<String> = errs
            .iter()
            .enumerate()
            .map(|(k, l)| format!("i32 {}, label %{l}", k + 1))
            .collect();
        self.line(&format!(
            "switch i32 {st}, label %{okl} [ {} ]",
            cases.join(" ")
        ));

        self.start(&okl);
        let v = match (&payload, &value) {
            (ValTy::Unit, _) => V::unit(),
            (ValTy::Str | ValTy::Bytes, _) => self.load(payload.clone(), &out)?,
            (_, Some(p)) => self.load(payload.clone(), p)?,
            _ => return refuse(),
        };
        let r = self.build(&res, Some(0), &[v])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(&done);

        for (variant, l) in VARIANTS.iter().zip(&errs) {
            self.start(l);
            let field = self.load(ValTy::Str, &out)?;
            let e = self.fs_err(variant, field, &err, loc)?;
            self.err_at(&res, e, &slot, trace)?;
            self.br(&done);
        }
        self.start(&done);
        self.load(res, &slot)
    }

    /// `Console.read_line(io)` under the simulated `Io`, whose standard
    /// input is empty (SIM-3): a switch point, then `Ok(None)`. The
    /// binary never reads its own standard input.
    pub(super) fn read_line(&mut self, io: &V, loc: Loc) -> R<V> {
        if self.m.opts.simulate.is_none() {
            return no("`Console.read_line`", Some(loc));
        }
        let opt = ValTy::Named {
            ty: self.m.prog.prelude.option,
            args: vec![ValTy::Str],
        };
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![opt.clone(), self.cancelled_ty()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let trace = self.m.loc(loc) * SITE_KINDS + Site::ReadLine as usize;
        let done = self.label("lineread");
        let go = self.cancelled_or_go(io, &res, (&slot, &done), trace, loc)?;
        self.start(&go);
        let none = self.build(&opt, Some(1), &[])?;
        let r = self.build(&res, Some(0), &[none])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(&done);
        self.start(&done);
        self.load(res, &slot)
    }

    /// The switch point of a member giving `res` into `slot`: when scope
    /// `io` is cancelled, stores `Err(Cancelled)` with its trace started
    /// at `trace` and goes to `done`. Leaves no block open: the caller
    /// starts the label it returns, the live path.
    fn cancelled_or_go(
        &mut self,
        io: &V,
        res: &ValTy,
        (slot, done): (&str, &str),
        trace: usize,
        loc: Loc,
    ) -> R<String> {
        let c = self.t();
        self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", io.op));
        let (stop, go) = (self.label("fscancel"), self.label("fsgo"));
        self.line(&format!("br i1 {c}, label %{stop}, label %{go}"));
        self.start(&stop);
        let cancelled = self.build(&self.cancelled_ty(), Some(0), &[])?;
        let err = match res {
            ValTy::Named { args, .. } => args.get(1).cloned().unwrap_or(ValTy::Unit),
            _ => ValTy::Unit,
        };
        let e = self.coerce(cancelled, &err, Some(loc))?;
        self.err_at(res, e, slot, trace)?;
        self.br(done);
        Ok(go)
    }

    /// Stores `Err(e)` of `res` in `slot`, its trace started at `trace`.
    fn err_at(&mut self, res: &ValTy, e: V, slot: &str, trace: usize) -> R<()> {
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

    fn cancelled_ty(&self) -> ValTy {
        ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        }
    }

    /// `fs.Error | Cancelled`, in the checker's order.
    fn fs_error_ty(&self, loc: Loc) -> R<ValTy> {
        let Some(e) = self.m.prog.std_type("fs.Error") else {
            return no("`fs.Error`", Some(loc));
        };
        Ok(ValTy::Union(vec![
            self.cancelled_ty(),
            ValTy::Named {
                ty: e,
                args: Vec::new(),
            },
        ]))
    }

    fn fs_entry_ty(&self, loc: Loc) -> R<ValTy> {
        let Some(e) = self.m.prog.std_type("fs.Entry") else {
            return no("`fs.Entry`", Some(loc));
        };
        Ok(ValTy::Named {
            ty: e,
            args: Vec::new(),
        })
    }

    /// `fs.<variant>(field)`, which it takes, as `err`.
    fn fs_err(&mut self, variant: &str, field: V, err: &ValTy, loc: Loc) -> R<V> {
        let Some(e) = self.m.prog.std_type("fs.Error") else {
            return no("`fs.Error`", Some(loc));
        };
        let info = self.m.type_info(e)?;
        let Shape::Sum(vs) = &info.shape else {
            return no("`fs.Error`", Some(loc));
        };
        let Some(v) = vs.iter().position(|v| v.name == variant) else {
            return no(format!("`fs.{variant}`"), Some(loc));
        };
        let et = ValTy::Named {
            ty: e,
            args: Vec::new(),
        };
        let ev = self.build(&et, Some(v), &[field])?;
        self.coerce(ev, err, Some(loc))
    }

    /// Where the runtime writes an `fs.Entry` (`agl-rt` `sim/fs.rs`
    /// `Shape`, in its order): a slot of its `entry_size` and the offsets
    /// of `name`, `size` (`size_at`), `is_dir` and `modified`, which must
    /// be a string, a 64-bit integer, a `Bool` and an `Instant`.
    fn entry_shape(&mut self, entry: &ValTy, loc: Loc) -> R<String> {
        let fields = self.m.fields(entry, None)?;
        let wide = |t: &ValTy| matches!(t, ValTy::Int(IntTy::Int | IntTy::UInt64));
        let fits = matches!(
            fields.as_slice(),
            [ValTy::Str, size, ValTy::Bool, ValTy::Instant] if wide(size)
        );
        if !fits {
            return no("`fs.Entry` with these fields", Some(loc));
        }
        let el = self.lty(entry)?;
        let shape = self.alloca("[5 x i64]");
        let entry_size = self.size_of(entry)?;
        let mut words = vec![entry_size];
        for k in 0..4 {
            let (p, n) = (self.t(), self.t());
            self.line(&format!(
                "{p} = getelementptr {el}, ptr null, i32 0, i32 {k}"
            ));
            self.line(&format!("{n} = ptrtoint ptr {p} to i64"));
            words.push(n);
        }
        for (k, w) in words.iter().enumerate() {
            let p = self.t();
            self.line(&format!(
                "{p} = getelementptr [5 x i64], ptr {shape}, i32 0, i32 {k}"
            ));
            self.line(&format!("store i64 {w}, ptr {p}"));
        }
        Ok(shape)
    }
}
