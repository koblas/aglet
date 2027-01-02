//! `std.fs` and `Console.read_line` (DOC-SPEC 13, "Files and network",
//! "Console"; DOC-SPEC 11; designs 736 and 846). Each member is a switch
//! point first, as `agl run`'s natives are: a cancelled scope gives
//! `Err(Cancelled)` before the file system is touched. An `Fs` member is
//! then one call into `agl-rt` through the capability's token: the
//! simulated `Io`'s in-memory file system (`sim/fs.rs`) or the host's
//! (`host_fs.rs`), where a call waiting on the host and cut short gives
//! `Err(Cancelled)` too. `dir` and `add_only` make a view's token, without
//! an io point (DOC-SPEC 8 "Narrowing"; designs 782 and 1094), `read_only`
//! gives its receiver, and `open` and `create` give runtime file streams.
//! The simulated standard input is empty. A member's `Err` starts its
//! return trace at the call (AR-2).

use super::helper::Helper;
use super::stream::BUFFER;
use super::{At, Fn, R, Site, V, no};
use agl_ir::{IntTy, Loc, Shape, ValTy};

/// `fs.Error`'s variants, in the order the runtime numbers them: its
/// outcome `1 + k` is variant `k`, and `0` is `Ok`.
const VARIANTS: [&str; 4] = ["NotFound", "Denied", "Exists", "Failed"];

/// The runtime's outcome of a real `Fs` call cut short while it waited:
/// `Err(Cancelled)` (`agl-rt` `host_fs.rs`).
const CUT: i32 = 5;

/// The `stream.Failed` reason of a failed read of standard input, the
/// same on every host (decision AR-49).
const STDIN_FAILED_REASON: &[u8] = b"standard input could not be read";

/// The compiled `Fs` members but the narrowing calls: name, arguments after the
/// receiver, what it calls and its return-trace site. Each is a switch
/// point (TK-3).
const MEMBERS: [(&str, usize, Op, Site); 11] = [
    ("read_string", 1, Op::Read { text: true }, Site::ReadString),
    ("read_bytes", 1, Op::Read { text: false }, Site::ReadBytes),
    ("write_string", 2, Op::Write, Site::WriteString),
    ("write_bytes", 2, Op::Write, Site::WriteBytes),
    ("list", 1, Op::List, Site::List),
    ("stat", 1, Op::Stat, Site::Stat),
    ("remove", 1, Op::Remove, Site::Remove),
    ("make_dir", 1, Op::MakeDir, Site::MakeDir),
    ("rename", 2, Op::Rename, Site::Rename),
    ("open", 1, Op::Open, Site::Open),
    ("create", 1, Op::Create, Site::Create),
];

/// Whether `Fs.name` is a compiled member that is a switch point: no
/// narrowing call is.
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
    /// A reader over the file as it is now.
    Open,
    /// A writer publishing the file at `finish`.
    Create,
}

impl Fn<'_, '_> {
    /// `Fs.name` on the evaluated arguments `vals`, receiver first.
    pub(super) fn fs_member(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Fs.{name}`"), Some(loc));
        let (Some(io), args) = (vals.first(), vals.get(1..).unwrap_or_default()) else {
            return refuse();
        };
        // A view is a token of its own, made without an io point
        // (`agl-rt` `view.rs`).
        let view = match (name, args) {
            // The type refuses a write, so the value is the same one.
            ("read_only", []) => return Ok(io.clone()),
            ("dir", [p]) => {
                let pp = self.spill(p)?;
                Some(format!("agl_rt_fs_dir(ptr {}, ptr {pp})", io.op))
            }
            ("add_only", []) => Some(format!("agl_rt_fs_add_only(ptr {})", io.op)),
            _ => None,
        };
        if let Some(call) = view {
            let t = self.t();
            self.line(&format!("{t} = call ptr @{call}"));
            return Ok(V {
                op: t,
                ty: ValTy::Io,
            });
        }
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
            (Op::Open, _) => ValTy::Reader,
            (Op::Create, _) => ValTy::Writer,
            _ => ValTy::Unit,
        };
        let err = self.fs_error_ty(loc)?;
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![payload.clone(), err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let trace = self.m.loc(loc).trace(site as usize);
        let done = self.label("fsdone");
        let go = self.cancelled_or_go(io, &res, (&slot, &done), trace, loc)?;
        self.start(&go);

        // The token first: a view's, or the whole file system's.
        let mut ptrs = vec![format!("ptr {}", io.op)];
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
            (Op::Open | Op::Create, _) => (Some(self.alloca("ptr")), None),
            _ => (None, None),
        };
        let call = match op {
            Op::Open => {
                let (stopped, eb) = self.stream_stopped(loc)?;
                format!(
                    "agl_rt_fs_open({}, ptr {stopped}, i64 {eb}, i64 {BUFFER}, ptr {}",
                    ptrs.join(", "),
                    value.clone().unwrap_or_default()
                )
            }
            Op::Create => {
                let Some(shown) = args.first() else {
                    return refuse();
                };
                let (errs, eb, er, ed) = self.file_errors(shown, loc)?;
                format!(
                    "agl_rt_fs_create({}, ptr {errs}, i64 {eb}, ptr {er}, ptr {ed}, i64 {BUFFER}, ptr {}",
                    ptrs.join(", "),
                    value.clone().unwrap_or_default()
                )
            }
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
        // A real file stream's errors are built by a helper the runtime
        // calls (design 846).
        let mkerr = match op {
            Op::Open | Op::Create => {
                let se = self.stream_error_ty(loc)?;
                format!(", ptr {}", self.m.helper(Helper::FileError, &se))
            }
            _ => String::new(),
        };
        let site = self.m.loc(loc);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @{call}, ptr {out}{mkerr}, i32 {site})"
        ));
        let okl = self.label("fsok");
        let cut = self.label("fscut");
        let errs: Vec<String> = VARIANTS.iter().map(|_| self.label("fserr")).collect();
        let mut cases: Vec<String> = errs
            .iter()
            .enumerate()
            .map(|(k, l)| format!("i32 {}, label %{l}", k + 1))
            .collect();
        cases.push(format!("i32 {CUT}, label %{cut}"));
        self.line(&format!(
            "switch i32 {st}, label %{okl} [ {} ]",
            cases.join(" ")
        ));

        // Cut short while it waited on the host: `Err(Cancelled)`, nothing
        // published (AR-31).
        self.start(&cut);
        let c = self.build(&self.cancelled_ty(), Some(0), &[])?;
        let c = self.coerce(c, &err, Some(loc))?;
        self.err_at(&res, c, &slot, trace)?;
        self.br(&done);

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

    /// `Console.read_line(io)`: a switch point, then under the simulated
    /// `Io` the front entry of the scripted standard input, empty unless a
    /// test filled it (SIM-3, BK-105): a line, `Err(Failed(reason))` with
    /// the scripted reason, or at its end `Ok(None)`; under the
    /// real one the runtime's line of standard input, its end,
    /// `Err(Cancelled)` when the wait was cut short (design 844), or
    /// `Err(Failed(reason))` for a line that is not UTF-8 or a failed read
    /// (ruling #867), each `Err` with its trace started at the call.
    pub(super) fn read_line(&mut self, io: &V, loc: Loc) -> R<V> {
        let opt = ValTy::Named {
            ty: self.m.prog.prelude.option,
            args: vec![ValTy::Str],
        };
        let err = self.stream_error_ty(loc)?;
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![opt.clone(), err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let trace = self.m.loc(loc).trace(Site::ReadLine as usize);
        let done = self.label("lineread");
        let go = self.cancelled_or_go(io, &res, (&slot, &done), trace, loc)?;
        self.start(&go);
        let sl = self.lty(&ValTy::Str)?;
        let out = self.alloca(&sl);
        let c = self.t();
        let (some, none, failed) = (
            self.label("lineok"),
            self.label("lineend"),
            self.label("linefail"),
        );
        if self.m.opts.simulated() {
            // The scripted standard input, empty unless `std.testing`
            // filled it; a failure carries its reason (BK-105).
            self.line(&format!("{c} = call i32 @agl_rt_sim_read_line(ptr {out})"));
            self.line(&format!(
                "switch i32 {c}, label %{none} [ i32 0, label %{some}  i32 5, label %{failed} ]"
            ));
            self.line_some(&some, (&opt, &res), (&out, &slot, &done))?;
            self.start(&failed);
            let why = self.load(ValTy::Str, &out)?;
            let e = self.stream_err("Failed", &[why], &err, loc)?;
            self.err_at(&res, e, &slot, trace)?;
            self.br(&done);
            self.start(&none);
        } else {
            let site = self.m.loc(loc);
            self.line(&format!(
                "{c} = call i32 @agl_rt_console_read_line(ptr {}, ptr {out}, i32 {site})",
                io.op
            ));
            let (cut, bad) = (self.label("linecut"), self.label("linebad"));
            self.line(&format!(
                "switch i32 {c}, label %{none} [ i32 0, label %{some}  i32 1, label %{cut}  \
                 i32 4, label %{bad}  i32 5, label %{failed} ]"
            ));
            self.line_some(&some, (&opt, &res), (&out, &slot, &done))?;
            self.start(&cut);
            let cancelled = self.build(&self.cancelled_ty(), Some(0), &[])?;
            let cancelled = self.coerce(cancelled, &err, Some(loc))?;
            self.err_at(&res, cancelled, &slot, trace)?;
            self.br(&done);
            for (label, reason) in [
                (&bad, super::stream::NOT_UTF8_REASON),
                (&failed, STDIN_FAILED_REASON),
            ] {
                self.start(label);
                let e = self.failed(reason, &err, loc)?;
                self.err_at(&res, e, &slot, trace)?;
                self.br(&done);
            }
            self.start(&none);
        }
        let none = self.build(&opt, Some(1), &[])?;
        let r = self.build(&res, Some(0), &[none])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(&done);
        self.start(&done);
        self.load(res, &slot)
    }

    /// `read_line`'s block `some`: the line the runtime wrote to `out` as
    /// `Ok(Some(line))` into `slot`, then on to `done`.
    fn line_some(
        &mut self,
        some: &str,
        (opt, res): (&ValTy, &ValTy),
        (out, slot, done): (&str, &str, &str),
    ) -> R<()> {
        self.start(some);
        let rl = self.lty(res)?;
        let v = self.load(ValTy::Str, out)?;
        let o = self.build(opt, Some(0), &[v])?;
        let r = self.build(res, Some(0), &[o])?;
        self.line(&format!("store {rl} {}, ptr {slot}", r.op));
        self.br(done);
        Ok(())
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
        trace: At,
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
    fn err_at(&mut self, res: &ValTy, e: V, slot: &str, trace: At) -> R<()> {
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

    /// `Cancelled` as `stream.Error | Cancelled` in a slot, which holds no
    /// count, and that type's size in bytes: what a file reader's fill
    /// gives when its scope stops.
    fn stream_stopped(&mut self, loc: Loc) -> R<(String, u64)> {
        let err = self.stream_error_ty(loc)?;
        let c = self.build(&self.cancelled_ty(), Some(0), &[])?;
        let c = self.coerce(c, &err, Some(loc))?;
        let cp = self.spill(&c)?;
        let (_, eb) = self.m.layout(&err, 0)?;
        Ok((cp, eb))
    }

    /// The errors a file writer's sink gives, built here so the runtime
    /// builds no sum (`agl-rt` `sim/fs.rs` `FileOut`): `Cancelled`,
    /// `stream.File(fs.NotFound(shown))` and `stream.File(fs.Failed("is a
    /// directory"))` as `stream.Error | Cancelled`, `eb` bytes apart in
    /// one slot, which the runtime takes; `eb`, and that type's retain
    /// and release.
    fn file_errors(&mut self, shown: &V, loc: Loc) -> R<(String, u64, String, String)> {
        let err = self.stream_error_ty(loc)?;
        let Some(e) = self.m.prog.std_type("fs.Error") else {
            return no("`fs.Error`", Some(loc));
        };
        let fe = ValTy::Named {
            ty: e,
            args: Vec::new(),
        };
        let c = self.build(&self.cancelled_ty(), Some(0), &[])?;
        let stopped = self.coerce(c, &err, Some(loc))?;
        // The sink holds its own owner of the path.
        self.retain(shown)?;
        let nf = self.fs_err("NotFound", shown.clone(), &fe, loc)?;
        let gone = self.stream_err("File", &[nf], &err, loc)?;
        let why = self.lit(b"is a directory");
        let fd = self.fs_err("Failed", why, &fe, loc)?;
        let is_dir = self.stream_err("File", &[fd], &err, loc)?;
        let (_, eb) = self.m.layout(&err, 0)?;
        let el = self.lty(&err)?;
        let slot = self.alloca(&format!("[3 x {el}]"));
        for (k, v) in [stopped, gone, is_dir].iter().enumerate() {
            let p = self.t();
            let at = k as u64 * eb;
            self.line(&format!("{p} = getelementptr i8, ptr {slot}, i64 {at}"));
            self.line(&format!("store {el} {}, ptr {p}", v.op));
        }
        let (er, ed) = (self.retain_fn(&err), self.release_fn(&err));
        Ok((slot, eb, er, ed))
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

    /// The body of [`Helper::FileError`] for `err`, `stream.Error |
    /// Cancelled`: `stream.File(fs.<variant %v>(field at %s))` to `%out`.
    pub(super) fn file_error_body(&mut self, err: &ValTy) -> R<()> {
        let loc = Loc::DYNAMIC;
        let Some(e) = self.m.prog.std_type("fs.Error") else {
            return no("`fs.Error`", None);
        };
        let fe = ValTy::Named {
            ty: e,
            args: Vec::new(),
        };
        let el = self.lty(err)?;
        let done = self.label("fedone");
        let arms: Vec<String> = VARIANTS.iter().map(|_| self.label("fev")).collect();
        let cases: Vec<String> = arms
            .iter()
            .enumerate()
            .take(VARIANTS.len() - 1)
            .map(|(k, l)| format!("i32 {}, label %{l}", k + 1))
            .collect();
        let Some(last) = arms.last() else {
            return no("`fs.Error` with no variants", None);
        };
        self.line(&format!(
            "switch i32 %v, label %{last} [ {} ]",
            cases.join(" ")
        ));
        for (variant, l) in VARIANTS.iter().zip(&arms) {
            self.start(l);
            let field = self.load(ValTy::Str, "%s")?;
            let cause = self.fs_err(variant, field, &fe, loc)?;
            let v = self.stream_err("File", &[cause], err, loc)?;
            self.line(&format!("store {el} {}, ptr %out", v.op));
            self.br(&done);
        }
        self.start(&done);
        Ok(())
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
