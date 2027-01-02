//! Lowered IR to textual LLVM IR (DOC-SPEC 15, lowering table; design
//! 707). Each construct is emitted or refused; a refusal stops the whole
//! module, so a program is never half compiled (BK-4).
//!
//! Layout: `Int` and the sized integers are `iN`; `Bool` is `i1`; `()`
//! and `Io` are an `i8`; a `List` is a pointer to its counted buffer
//! ([`list`]); `String` is `%str` (pointer, offset,
//! length); a record or tuple is an LLVM struct by value; a sum, an error
//! union and `Option` are `{ i32 tag, [N x i64] }`, and `Result` adds its
//! return trace, `%trace` (16 site entries and a count, GT-9). A field
//! whose type reaches its own declaration is a pointer to a box.

mod cap;
mod chan;
mod chars;
mod closure;
mod deque;
mod float;
mod fs;
mod heap;
mod helper;
mod http;
mod json;
mod konst;
mod list;
mod literal;
mod lru;
mod net;
mod par;
mod proc;
mod rand;
mod seq;
mod slots;
mod sorted;
mod stream;
mod sum;
mod table;
mod task;
mod testing;
mod text;
mod tree;
mod update;
mod view;

use self::list::Written;
use self::task::Passes;
use crate::units::{self, At, SITE_KINDS};
use crate::{BuildError, Options};
use agl_ir::walk::{binds, mutated};
use agl_ir::{
    Arg, BinOp, Expr, FieldKey, Func, FuncId, IntTy, Known, Loc, Num, Overflow, Pat, Program,
    Shape, Stmt, TypeId, UnOp, ValTy,
};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

type R<T> = Result<T, BuildError>;

/// How deep a type is laid out or an expression emitted before refusing.
const MAX_DEPTH: usize = 2_000;

/// How many walks of deferred calls may run one inside another, each
/// started by a deferred call that leaves (design 763, BK-57). Each such
/// call copies the walk of the blocks outside it, so code doubles per
/// level; past this the build refuses (BK-4).
const MAX_DEFER_NESTING: usize = 8;

/// The kinds of return-trace site, in `agl-rt`'s `SITE_LABELS` order
#[derive(Clone, Copy)]
enum Site {
    Try = 1,
    Select = 2,
    Send = 3,
    Recv = 4,
    Read = 5,
    With = 6,
    ReadLine = 7,
    Lines = 8,
    Chunks = 9,
    Peek = 10,
    ReadExact = 11,
    ReadUntil = 12,
    ReadAll = 13,
    ReadInto = 14,
    Fill = 15,
    Write = 16,
    WriteString = 17,
    Drain = 18,
    Flush = 19,
    Finish = 20,
    CopyTo = 21,
    ReadString = 22,
    ReadBytes = 23,
    WriteBytes = 24,
    List = 25,
    Stat = 26,
    Remove = 27,
    MakeDir = 28,
    Rename = 29,
    Run = 30,
    Connect = 31,
    Listen = 32,
    Accept = 33,
    /// `http.get`.
    Get = 34,
    /// `http.send`, labelled as a channel's [`Site::Send`] is.
    HttpSend = 35,
    /// `http.serve`.
    Serve = 36,
    /// `Fs.open`.
    Open = 37,
    /// `Fs.create`.
    Create = 38,
    /// `json.decode`.
    Decode = 39,
    /// `json.parse`.
    Parse = 40,
}

fn no<T>(what: impl Into<String>, loc: Option<Loc>) -> R<T> {
    Err(BuildError::NotCompiled {
        what: what.into(),
        loc,
    })
}

/// `e`, placed at `at` when it names no location of its own (or only
/// [`Loc::DYNAMIC`], which is in no source).
fn located(e: BuildError, at: Loc) -> BuildError {
    match e {
        BuildError::NotCompiled { what, loc: None } => BuildError::NotCompiled {
            what,
            loc: Some(at),
        },
        BuildError::NotCompiled { what, loc: Some(l) } if l == Loc::DYNAMIC => {
            BuildError::NotCompiled {
                what,
                loc: Some(at),
            }
        }
        e => e,
    }
}

/// What the checker proved about a std call's integer checks: `abs`
/// drops its range check when `overflow` is `Proved`, a shift its count
/// guard when `count` lies below the width (design 716).
#[derive(Clone, Copy)]
struct Proof<'e> {
    overflow: Overflow,
    count: Option<&'e Known>,
    /// The package source a `Reader.over` or `Reader.sized` is made over.
    stream: Option<agl_ir::StreamImpl>,
    /// The codec of a JSON member's type argument.
    codec: Option<agl_ir::CodecId>,
}

/// An emitted value: an LLVM operand and its type.
#[derive(Clone, Debug)]
struct V {
    op: String,
    ty: ValTy,
}

impl V {
    fn unit() -> V {
        V {
            op: "0".into(),
            ty: ValTy::Unit,
        }
    }
    fn never() -> V {
        V {
            op: "poison".into(),
            ty: ValTy::Never,
        }
    }
}

fn bits(t: IntTy) -> u32 {
    match t {
        IntTy::Int8 | IntTy::UInt8 => 8,
        IntTy::Int16 | IntTy::UInt16 => 16,
        IntTy::Int32 | IntTy::UInt32 => 32,
        IntTy::Int | IntTy::UInt64 => 64,
    }
}

fn signed(t: IntTy) -> bool {
    matches!(t, IntTy::Int8 | IntTy::Int16 | IntTy::Int32 | IntTy::Int)
}

fn int_named(name: &str) -> Option<IntTy> {
    [
        IntTy::Int8,
        IntTy::Int16,
        IntTy::Int32,
        IntTy::Int,
        IntTy::UInt8,
        IntTy::UInt16,
        IntTy::UInt32,
        IntTy::UInt64,
    ]
    .into_iter()
    .find(|t| t.name() == name)
}

/// The count word of a static object: bit 62 set, which retain and
/// release skip (BK-19).
const STATIC_COUNT: i64 = 1 << 62;

/// The bytes of `s` as an LLVM `c"…"` body.
pub(crate) fn c_bytes(s: &[u8]) -> String {
    let mut out = String::new();
    for &b in s {
        if b.is_ascii_graphic() && b != b'"' && b != b'\\' || b == b' ' {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "\\{b:02X}");
        }
    }
    out
}

/// The globals that tell `agl-rt` which `Io` `main` gets (design 715):
/// `@agl_simulated`, `@agl_seed` and `@agl_trace_path`, the trace file
/// as a C string; `0`, `0` and null for the real `Io`.
fn simulate_globals(sim: Option<&crate::Simulate>) -> String {
    match sim {
        None => "@agl_simulated = constant i8 0\n@agl_seed = constant i64 0\n@agl_trace_path = constant ptr null\n\n".into(),
        Some(s) => {
            let mut path = s.trace.as_bytes().to_vec();
            path.push(0);
            format!(
                "@agl_trace_text = private constant [{} x i8] c\"{}\"\n@agl_simulated = constant i8 1\n@agl_seed = constant i64 {}\n@agl_trace_path = constant ptr @agl_trace_text\n\n",
                path.len(),
                c_bytes(&path),
                // The seed's bits: LLVM reads an `i64` literal as signed.
                s.seed.cast_signed()
            )
        }
    }
}

/// Whether `t` mentions a type parameter.
fn has_param(t: &ValTy) -> bool {
    match t {
        ValTy::Param(_) => true,
        ValTy::Tuple(ts) | ValTy::Union(ts) | ValTy::Named { args: ts, .. } => {
            ts.iter().any(has_param)
        }
        ValTy::List(x) | ValTy::Set(x) | ValTy::TreeSet(x) | ValTy::Heap(x) | ValTy::Seq(x) => {
            has_param(x)
        }
        ValTy::Map(k, v) | ValTy::TreeMap(k, v) => has_param(k) || has_param(v),
        ValTy::Fn(ps, r) => ps.iter().any(|(_, p)| has_param(p)) || has_param(r),
        _ => false,
    }
}

/// The field names of a type laid out as one struct of its fields, in
/// declaration order: a record's names, or `["value"]` for a newtype,
/// which is a one-field record (BK-82). `None` for a sum or a foreign
/// type. Every site that reads a record's fields by name goes through
/// this, so a newtype builds wherever a record does.
pub(crate) fn record_names(info: &agl_ir::TypeInfo) -> Option<Cow<'_, [String]>> {
    match &info.shape {
        Shape::Record(names) => Some(Cow::Borrowed(names.as_slice())),
        Shape::Newtype => Some(Cow::Owned(vec!["value".to_string()])),
        Shape::Sum(_) | Shape::Foreign { .. } => None,
    }
}

/// Type `t` with each [`ValTy::Param`] replaced by `args`.
fn subst(t: &ValTy, args: &[ValTy]) -> ValTy {
    match t {
        ValTy::Param(n) => args
            .get(*n as usize)
            .cloned()
            .unwrap_or_else(|| ValTy::Other("an unbound type parameter".into())),
        ValTy::Tuple(ts) => ValTy::Tuple(ts.iter().map(|x| subst(x, args)).collect()),
        ValTy::Union(ts) => ValTy::Union(ts.iter().map(|x| subst(x, args)).collect()),
        ValTy::List(x) => ValTy::List(Box::new(subst(x, args))),
        ValTy::Set(x) => ValTy::Set(Box::new(subst(x, args))),
        ValTy::Seq(x) => ValTy::Seq(Box::new(subst(x, args))),
        ValTy::Map(k, v) => ValTy::Map(Box::new(subst(k, args)), Box::new(subst(v, args))),
        ValTy::TreeSet(x) => ValTy::TreeSet(Box::new(subst(x, args))),
        ValTy::Heap(x) => ValTy::Heap(Box::new(subst(x, args))),
        ValTy::TreeMap(k, v) => ValTy::TreeMap(Box::new(subst(k, args)), Box::new(subst(v, args))),
        ValTy::Fn(ps, r) => ValTy::Fn(
            ps.iter().map(|(m, x)| (*m, subst(x, args))).collect(),
            Box::new(subst(r, args)),
        ),
        ValTy::Named { ty, args: a } => ValTy::Named {
            ty: *ty,
            args: a.iter().map(|x| subst(x, args)).collect(),
        },
        other => other.clone(),
    }
}

struct Module<'p> {
    prog: &'p Program,
    opts: Options,
    out: String,
    strings: Vec<Vec<u8>>,
    string_ix: HashMap<Vec<u8>, usize>,
    locs: Vec<Loc>,
    loc_ix: HashMap<(u32, u32, u32), usize>,
    queue: Vec<FuncId>,
    seen: HashSet<FuncId>,
    /// The overflow intrinsics called, declared by [`Module::finish`].
    intrinsics: BTreeSet<String>,
    /// The contract-report printer of each type, `@r<k>`.
    printers: Vec<ValTy>,
    /// Printers to emit: index, type, the function whose contract asked
    /// for it, and where the first use was.
    printer_queue: Vec<(usize, ValTy, FuncId, Option<Loc>)>,
    /// Every typed lambda, `@l<k>` for index `k`.
    lams: &'p [closure::Lam],
    lam_queue: Vec<usize>,
    lam_seen: HashSet<usize>,
    /// Each module constant as a function of no parameters, `None` when
    /// lowering did not type it; `@c<id>` reads it.
    consts: &'p [Option<Func>],
    const_queue: Vec<u32>,
    const_seen: HashSet<u32>,
    /// The named functions used as values, each with a thunk `@k<id>`.
    thunks: HashSet<FuncId>,
    /// Every per-type helper, `@h<k>` for index `k` ([`helper`]).
    helpers: Vec<(helper::Helper, ValTy)>,
    /// Helpers to emit: index, and where the first use was.
    helper_queue: Vec<(usize, Option<Loc>)>,
    /// The expression being emitted, where a helper or printer it queues
    /// reports a refusal of its own.
    site: Option<Loc>,
    /// Every `Seq` source and adapter, its thunks `@sq<k>s`, `@sq<k>n`,
    /// `@sq<k>c` ([`seq`]).
    seqs: Vec<seq::NodeKey>,
    /// `@agl_release_globals`, made once every constant read is known.
    globals: String,
    /// The spawn sites emitted, each with an entry `@task<k>` ([`task`]).
    spawns: usize,
    /// Set when [`Module::loc`] was asked for [`Loc::DYNAMIC`]: an
    /// emitter baked a site constant where only the run-time one is
    /// right. The std or constructor value's thunk refuses what it set
    /// while its body was emitted (BK-63); set anywhere else, the module
    /// is refused, so the sentinel never fails open as site 0.
    dynamic_baked: bool,
    /// The function a constant's initializer and a helper are emitted
    /// as part of: `main`, or in a test build the first test.
    anchor: FuncId,
    /// [`Module::gives_up`].
    gives_up: bool,
}

/// The module of `prog`: one text, or those [`units::split`] cuts it into when
/// it has at least `split_from` bytes.
pub(crate) fn modules(prog: &Program, opts: Options, split_from: usize) -> R<Vec<String>> {
    let lams = closure::lams(prog);
    let consts = konst::funcs(prog);
    let tests = opts.tests;
    let mut m = Module::new(prog, opts, &lams, &consts);
    if tests {
        // Every unit test and doc example, in order (design 866).
        let roots: Vec<FuncId> = prog.unit_tests().map(|t| t.func).collect();
        m.anchor = prog
            .main
            .map(|x| x.func)
            .or(roots.first().copied())
            .unwrap_or(0);
        // Popped last first: the first test's refusal is the one reported.
        m.queue = roots.iter().rev().copied().collect();
        m.seen = roots.iter().copied().collect();
        m.drain()?;
        m.test_driver(&roots)?;
    } else {
        let Some(main) = prog.main else {
            return no("a program with no `main`", None);
        };
        m.anchor = main.func;
        m.queue = vec![main.func, main.show_err];
        m.seen = HashSet::from([main.func, main.show_err]);
        m.drain()?;
        m.driver(main.func, main.show_err)?;
    }
    m.drain()?;
    m.globals = m.release_globals()?;
    m.drain()?;
    if m.dynamic_baked {
        return no("a run-time call site outside a function value", None);
    }
    Ok(m.finish(split_from))
}

impl<'p> Module<'p> {
    /// A module of `prog` with nothing emitted or queued yet.
    fn new(
        prog: &'p Program,
        opts: Options,
        lams: &'p [closure::Lam],
        consts: &'p [Option<Func>],
    ) -> Self {
        let real = !opts.tests && opts.simulate.is_none();
        Module {
            gives_up: real && prog.std.iter().any(|s| s.name == "par_map"),
            lams,
            consts,
            const_queue: Vec::new(),
            const_seen: HashSet::new(),
            lam_queue: Vec::new(),
            lam_seen: HashSet::new(),
            thunks: HashSet::new(),
            helpers: Vec::new(),
            helper_queue: Vec::new(),
            site: None,
            seqs: Vec::new(),
            prog,
            opts,
            out: String::new(),
            strings: Vec::new(),
            string_ix: HashMap::new(),
            locs: Vec::new(),
            loc_ix: HashMap::new(),
            queue: Vec::new(),
            seen: HashSet::new(),
            intrinsics: BTreeSet::new(),
            printers: Vec::new(),
            printer_queue: Vec::new(),
            globals: String::new(),
            spawns: 0,
            dynamic_baked: false,
            anchor: 0,
        }
    }

    /// Emits every queued function and report printer, and those they
    /// queue in turn.
    fn drain(&mut self) -> R<()> {
        loop {
            let text = if let Some(id) = self.queue.pop() {
                let Some(f) = self.prog.funcs.get(id as usize) else {
                    return no("a call of a function that does not exist", None);
                };
                Fn::new(self, id, f)?
                    .emit()
                    .map_err(|e| located(e, f.loc))?
            } else if let Some(k) = self.lam_queue.pop() {
                let lams = self.lams;
                let Some(lam) = lams.get(k) else {
                    return no("a lambda that does not exist", None);
                };
                let loc = lam.func.loc;
                let mut me = Fn::new(self, lam.owner, &lam.func)?;
                me.lam = Some(k);
                me.emit().map_err(|e| located(e, loc))?
            } else if let Some(id) = self.const_queue.pop() {
                self.konst(id)?
            } else if let Some((k, t, owner, site)) = self.printer_queue.pop() {
                // What this printer queues reports at its site too.
                self.site = site;
                let def = Fn::printer(self, k, t, owner, site);
                self.site = None;
                def?
            } else if let Some((k, site)) = self.helper_queue.pop() {
                self.site = site;
                let def = Fn::helper_def(self, k);
                self.site = None;
                match site {
                    Some(at) => def.map_err(|e| located(e, at))?,
                    None => def?,
                }
            } else {
                return Ok(());
            };
            self.out.push_str(&text);
        }
    }

    /// The index `k` of `@r<k>`, which prints a value of type `t` as a
    /// contract report shows it; queued for `owner`'s contract on first
    /// use.
    fn printer(&mut self, t: &ValTy, owner: FuncId) -> usize {
        if let Some(k) = self.printers.iter().position(|p| p == t) {
            return k;
        }
        let k = self.printers.len();
        self.printers.push(t.clone());
        self.printer_queue.push((k, t.clone(), owner, self.site));
        k
    }

    /// How type `t` is spelled in a refusal, as AGL writes it.
    fn show_ty(&self, t: &ValTy) -> String {
        let list = |ts: &[ValTy], sep: &str| {
            ts.iter()
                .map(|t| self.show_ty(t))
                .collect::<Vec<_>>()
                .join(sep)
        };
        match t {
            ValTy::Unit => "()".into(),
            ValTy::Never => "Never".into(),
            ValTy::Bool => "Bool".into(),
            ValTy::Char => "Char".into(),
            ValTy::Int(i) => i.name().into(),
            ValTy::Float(_) => "Float".into(),
            ValTy::Str => "String".into(),
            ValTy::Tuple(ts) => format!("({})", list(ts, ", ")),
            ValTy::Named { ty, args } => {
                let name = self
                    .prog
                    .types
                    .get(*ty as usize)
                    .map_or("?", |i| i.name.as_str());
                if args.is_empty() {
                    name.into()
                } else {
                    format!("{name}<{}>", list(args, ", "))
                }
            }
            ValTy::Union(ms) => list(ms, " | "),
            ValTy::List(x) => format!("List<{}>", self.show_ty(x)),
            ValTy::Set(x) => format!("Set<{}>", self.show_ty(x)),
            ValTy::Seq(x) => format!("Seq<{}>", self.show_ty(x)),
            ValTy::Map(k, v) => format!("Map<{}, {}>", self.show_ty(k), self.show_ty(v)),
            ValTy::TreeSet(x) => format!("a tree of {}", self.show_ty(x)),
            ValTy::Heap(x) => format!("the items of a heap of {}", self.show_ty(x)),
            ValTy::TreeMap(k, v) => format!("a tree of ({}, {})", self.show_ty(k), self.show_ty(v)),
            ValTy::Bytes => "Bytes".into(),
            ValTy::Fn(ps, r) => {
                let ps: Vec<String> = ps
                    .iter()
                    .map(|(m, p)| match m {
                        agl_ir::Mode::Read => self.show_ty(p),
                        agl_ir::Mode::Mut => format!("mut {}", self.show_ty(p)),
                        agl_ir::Mode::Take => format!("take {}", self.show_ty(p)),
                    })
                    .collect();
                format!("fn({}) -> {}", ps.join(", "), self.show_ty(r))
            }
            ValTy::Io => "Io".into(),
            ValTy::Test => "Test".into(),
            ValTy::Group => "Group".into(),
            ValTy::Task(t) => format!("Task<{}>", self.show_ty(t)),
            ValTy::Sender(t) => format!("Sender<{}>", self.show_ty(t)),
            ValTy::Receiver(t) => format!("Receiver<{}>", self.show_ty(t)),
            ValTy::Locked(t) => format!("task.Locked<{}>", self.show_ty(t)),
            ValTy::Reader => "stream.Reader".into(),
            ValTy::Writer => "stream.Writer".into(),
            ValTy::Memory => "stream.Memory".into(),
            ValTy::Listener => "net.Listener".into(),
            ValTy::Conn => "net.Conn".into(),
            ValTy::Instant => "Instant".into(),
            ValTy::Duration => "Duration".into(),
            ValTy::Seeded => "rand.Seeded".into(),
            ValTy::Param(_) => "a type parameter".into(),
            ValTy::Other(s) => s.clone(),
        }
    }

    fn func(&mut self, id: FuncId) -> R<&'p Func> {
        if self.seen.insert(id) {
            self.queue.push(id);
        }
        match self.prog.funcs.get(id as usize) {
            Some(f) => Ok(f),
            None => no("a call of a function that does not exist", None),
        }
    }

    /// The index of constant bytes `s`.
    fn bytes(&mut self, s: &[u8]) -> usize {
        match self.string_ix.get(s) {
            Some(&i) => i,
            None => {
                self.strings.push(s.to_vec());
                self.string_ix.insert(s.to_vec(), self.strings.len() - 1);
                self.strings.len() - 1
            }
        }
    }

    /// Constant bytes `s`, as a `ptr` operand.
    fn text_at(&mut self, s: &[u8]) -> String {
        literal::text_at(self.bytes(s), s)
    }

    /// A `%str` constant of `s`: a view of a static buffer (BK-19).
    fn string(&mut self, s: &[u8]) -> String {
        format!("{{ ptr {}, i64 0, i64 {} }}", self.text_at(s), s.len())
    }

    /// A NUL-terminated constant, as a `ptr` operand.
    fn cstr(&mut self, s: &str) -> String {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        self.text_at(&b)
    }

    /// The location index of `l`, its run-time site. [`Loc::DYNAMIC`] has
    /// none: it marks [`Module::dynamic_baked`], and [`Fn::site`] gives the
    /// run-time one instead.
    fn loc(&mut self, l: Loc) -> At {
        if l == Loc::DYNAMIC {
            self.dynamic_baked = true;
            return At::new(0);
        }
        let key = (l.file, l.line, l.col);
        if let Some(&i) = self.loc_ix.get(&key) {
            return At::new(i);
        }
        self.locs.push(l);
        self.loc_ix.insert(key, self.locs.len() - 1);
        At::new(self.locs.len() - 1)
    }

    fn type_info(&self, ty: TypeId) -> R<&'p agl_ir::TypeInfo> {
        match self.prog.types.get(ty as usize) {
            Some(t) => Ok(t),
            None => no("a type that does not exist", None),
        }
    }

    fn is_result(&self, t: &ValTy) -> bool {
        matches!(t, ValTy::Named { ty, .. } if *ty == self.prog.prelude.result)
    }

    /// The position in union `ms` of the member that is type `ty` with
    /// type arguments `targs`; 0, none or not known, fits any (design
    /// 034). [`ValTy`] holds a refinement as its base, so `Box<Pct>` and
    /// `Box<Int>` in one union cannot be told apart: refused.
    fn member_at(&self, ms: &[ValTy], ty: TypeId, targs: agl_ir::TypeArgs) -> R<usize> {
        let want = match targs {
            0 => None,
            k => self.prog.type_arg_tys.get(k as usize),
        };
        let mut found = ms.iter().enumerate().filter(|(_, m)| {
            matches!(m, ValTy::Named { ty: t, args }
                if *t == ty && want.is_none_or(|a| a == args))
        });
        match (found.next(), found.next()) {
            (Some((ix, _)), None) => Ok(ix),
            (Some((_, m)), Some(_)) => no(
                format!(
                    "an `is` pattern on a union with two members that are both `{}` at run time",
                    self.show_ty(m)
                ),
                None,
            ),
            (None, _) => no("this `is` pattern", None),
        }
    }

    /// The position in union `ms` of the member that is type `t`, if one
    /// is. Two that are, as `Box<Pct>` and `Box<Int>`, are refused: with
    /// one tag for both, `==` would take a value of one for the other's.
    fn member_of(&self, ms: &[ValTy], t: &ValTy, loc: Option<Loc>) -> R<Option<usize>> {
        let mut found = ms.iter().enumerate().filter(|(_, m)| *m == t);
        let first = found.next().map(|(ix, _)| ix);
        if found.next().is_some() {
            return no(
                format!(
                    "a value put in a union with two members that are both `{}` at run time",
                    self.show_ty(t)
                ),
                loc,
            );
        }
        Ok(first)
    }

    /// The field types of variant `v` (or the record, `None`) of `t`.
    fn fields(&self, t: &ValTy, v: Option<usize>) -> R<Vec<ValTy>> {
        let ValTy::Named { ty, args } = t else {
            return no(format!("fields of `{}`", self.show_ty(t)), None);
        };
        let info = self.type_info(*ty)?;
        let Some(fs) = info.field_tys.get(v.unwrap_or(0)) else {
            return no(format!("the type `{}`", info.name), None);
        };
        Ok(fs.iter().map(|f| subst(f, args)).collect())
    }

    /// Whether a field of type `t` in declaration `decl` is boxed: its
    /// type reaches `decl`.
    fn boxed(&self, decl: TypeId, t: &ValTy) -> bool {
        let mut seen = HashSet::new();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            match t {
                ValTy::Named { ty, args } => {
                    if ty == decl {
                        return true;
                    }
                    if !seen.insert(ty) {
                        continue;
                    }
                    if let Some(info) = self.prog.types.get(ty as usize) {
                        for fs in &info.field_tys {
                            todo.extend(fs.iter().map(|f| subst(f, &args)));
                        }
                    }
                }
                ValTy::Tuple(ts) | ValTy::Union(ts) => todo.extend(ts),
                _ => {}
            }
        }
        false
    }

    /// The LLVM type of `t` and an upper bound of its size in bytes.
    fn layout(&self, t: &ValTy, depth: usize) -> R<(String, u64)> {
        if depth > MAX_DEPTH {
            return no("a type nested this deep", None);
        }
        Ok(match t {
            ValTy::Unit | ValTy::Never => ("i8".into(), 8),
            // A capability is its scope; a group and a task handle are
            // runtime records (`agl-rt` `sched`).
            ValTy::List(_)
            | ValTy::Map(..)
            | ValTy::Set(_)
            | ValTy::TreeMap(..)
            | ValTy::TreeSet(_)
            | ValTy::Heap(_)
            | ValTy::Io
            | ValTy::Test
            | ValTy::Group
            | ValTy::Task(_)
            | ValTy::Sender(_)
            | ValTy::Receiver(_)
            | ValTy::Locked(_)
            | ValTy::Reader
            | ValTy::Writer
            | ValTy::Memory
            | ValTy::Listener
            | ValTy::Conn => ("ptr".into(), 8),
            ValTy::Bool => ("i1".into(), 8),
            ValTy::Char => (chars::LTY.into(), 8),
            ValTy::Int(i) => (format!("i{}", bits(*i)), 8),
            ValTy::Instant | ValTy::Duration | ValTy::Seeded => ("i64".into(), 8),
            ValTy::Float(f) => (float::flty(*f).into(), 8),
            ValTy::Fn(..) | ValTy::Seq(_) => (closure::FN_LTY.into(), 16),
            ValTy::Str | ValTy::Bytes => ("%str".into(), 24),
            ValTy::Tuple(ts) => self.strukt(ts, None, depth)?,
            ValTy::Union(ms) => {
                let mut n = 0;
                for m in ms {
                    n = n.max(self.layout(m, depth + 1)?.1);
                }
                let w = n.div_ceil(8);
                (format!("{{ i32, [{w} x i64] }}"), 8 + 8 * w)
            }
            ValTy::Named { ty, .. } => {
                let info = self.type_info(*ty)?;
                match &info.shape {
                    Shape::Record(_) | Shape::Newtype => {
                        self.strukt(&self.fields(t, None)?, Some(*ty), depth)?
                    }
                    Shape::Sum(vs) => {
                        let mut n = 0;
                        for v in 0..vs.len() {
                            let fs = self.fields(t, Some(v))?;
                            n = n.max(self.strukt(&fs, Some(*ty), depth)?.1);
                        }
                        let w = n.div_ceil(8);
                        if self.is_result(t) {
                            (format!("{{ i32, [{w} x i64], %trace }}"), 8 + 8 * w + 72)
                        } else {
                            (format!("{{ i32, [{w} x i64] }}"), 8 + 8 * w)
                        }
                    }
                    Shape::Foreign { .. } => {
                        return no(format!("the type `{}`", info.name), None);
                    }
                }
            }
            other => return no(format!("a value of type `{}`", self.show_ty(other)), None),
        })
    }

    /// A struct of `fs`, a field that reaches `decl` boxed.
    fn strukt(&self, fs: &[ValTy], decl: Option<TypeId>, depth: usize) -> R<(String, u64)> {
        let mut parts = Vec::new();
        let mut size = 0;
        for f in fs {
            if decl.is_some_and(|d| self.boxed(d, f)) {
                parts.push("ptr".to_string());
                size += 8;
            } else {
                let (l, s) = self.layout(f, depth + 1)?;
                parts.push(l);
                size += s.div_ceil(8) * 8;
            }
        }
        Ok((format!("{{ {} }}", parts.join(", ")), size))
    }

    fn lty(&self, t: &ValTy) -> R<String> {
        Ok(self.layout(t, 0)?.0)
    }

    /// `@agl_program_main`: `main` called with the real `Io`; `Err` prints
    /// the report and is status 1 (AR-2).
    fn driver(&mut self, main: FuncId, show: FuncId) -> R<()> {
        let f = self.func(main)?;
        let at = self.loc(f.loc);
        let ret = f
            .types
            .as_ref()
            .map(|t| t.ret.clone())
            .unwrap_or(ValTy::Other("an untyped `main`".into()));
        let rl = self.lty(&ret)?;
        let ValTy::Named { args, .. } = &ret else {
            return no("this `main` result", Some(f.loc));
        };
        let err = args.get(1).cloned().unwrap_or(ValTy::Unit);
        let el = self.lty(&err)?;
        let fs = self.fields(&ret, Some(1))?;
        let pl = self.strukt(&fs, None, 0)?.0;
        let nparams = f.params.len();
        let slot_tys = f.types.as_ref().map(|t| t.slots.as_slice()).unwrap_or(&[]);
        let params = f
            .params
            .iter()
            .map(|p| match slot_tys.get(p.slot as usize) {
                Some(ValTy::List(_)) => "ptr %args",
                _ => "ptr %io",
            })
            .collect::<Vec<_>>()
            .join(", ");
        let extra = if f.contract.is_some() {
            format!("{}i32 {at}, i64 0", if nparams > 0 { ", " } else { "" })
        } else {
            String::new()
        };
        // `args` and the result go before `main` returns to the runtime.
        let rel_args = self.helper(helper::Helper::Release, &ValTy::List(Box::new(ValTy::Str)));
        let rel_ret = if self.counted(&ret) {
            format!(
                "  call void {}(ptr %r)\n",
                self.helper(helper::Helper::Release, &ret)
            )
        } else {
            String::new()
        };
        let rel_text = if self.counted(&ValTy::Str) {
            format!(
                "  call void {}(ptr %s)\n",
                self.helper(helper::Helper::Release, &ValTy::Str)
            )
        } else {
            String::new()
        };
        // `showtrap` is a block of its own because clang `-O0` may hand a pad
        // a value from before its `invoke` unreloaded (`save_depth`).
        let _ = write!(
            self.out,
            "define i32 @agl_program_main() #0 personality ptr @agl_rt_personality {{\nentry:\n  %r = alloca {rl}\n  %s = alloca %str\n  %ap = alloca ptr\n  %args = call ptr @agl_rt_args()\n  store ptr %args, ptr %ap\n  %io = call ptr @agl_rt_root()\n  %deep = call i1 @agl_rt_push(i32 {at})\n  br i1 %deep, label %trapped, label %go\ngo:\n  %v = invoke {rl} @f{main}({params}{extra}) to label %back unwind label %caught\nback:\n  store {rl} %v, ptr %r\n  call void {rel_args}(ptr %ap)\n  %tag = load i32, ptr %r\n  %ok = icmp eq i32 %tag, 0\n  br i1 %ok, label %done, label %failed\ndone:\n  ret i32 0\nfailed:\n  %p = getelementptr {rl}, ptr %r, i32 0, i32 1\n  %ep = getelementptr {pl}, ptr %p, i32 0, i32 0\n  %e = load {el}, ptr %ep\n  %text = invoke %str @f{show}({el} %e) to label %shown unwind label %showfail\nshown:\n  store %str %text, ptr %s\n  %t = getelementptr {rl}, ptr %r, i32 0, i32 2\n  %cp = getelementptr %trace, ptr %t, i32 0, i32 1\n  %c = load i32, ptr %cp\n  call void @agl_rt_report_err(ptr %s, ptr %t, i32 %c)\n{rel_text}{rel_ret}  ret i32 1\ncaught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  br label %trapped\ntrapped:\n  call void {rel_args}(ptr %ap)\n  ret i32 101\nshowfail:\n  %lp2 = landingpad {{ ptr, i32 }} catch ptr null\n  br label %showtrap\nshowtrap:\n{rel_ret}  ret i32 101\n}}\n\n"
        );
        let _ = self.func(show)?;
        Ok(())
    }

    fn finish(mut self, split_from: usize) -> Vec<String> {
        let mut head =
            String::from("%str = type { ptr, i64, i64 }\n%trace = type { [16 x i32], i32 }\n\n");
        for (i, s) in self.strings.iter().enumerate() {
            head.push_str(&literal::define(i, s));
        }
        // The environment of every std function value: a static object
        // with no drop, which every count operation skips (BK-55), and
        // which tells a call through a value to count no frame (BK-54).
        let _ = writeln!(
            head,
            "{} = private global {{ i64, ptr }} {{ i64 {STATIC_COUNT}, ptr null }}, align 8",
            closure::STD_ENV
        );
        let locs: Vec<String> = self
            .locs
            .iter()
            .map(|l| {
                let file = self.prog.files.get(l.file as usize);
                format!("{}:{}:{}", file.map_or("?", String::as_str), l.line, l.col)
            })
            .collect();
        // Where the table of the locations goes.
        let table = head.len();
        let _ = writeln!(
            head,
            "@agl_calls_limit = constant i64 {}\n@agl_stack_mask = constant i64 {}\n@agl_heap_bytes = constant i64 {}\n",
            i64_of(self.opts.calls),
            stack_len(self.opts.stack_bytes) - 1,
            i64_of(self.opts.heap_bytes)
        );
        if self.opts.tests && self.opts.simulate.is_none() {
            // A test runs in a simulated world under seed 0, as `agl
            // test`'s default, and writes no trace (design 866). `2` marks
            // the test world, which keeps prints and log lines (BK-104).
            head.push_str("@agl_simulated = constant i8 2\n@agl_seed = constant i64 0\n@agl_trace_path = constant ptr null\n\n");
        } else {
            head.push_str(&simulate_globals(self.opts.simulate.as_ref()));
        }
        if self.gives_up() {
            let (decl, up) = ("declare void @agl_rt_preempt()", "zeroext i1");
            debug_assert!(RUNTIME_DECLS.contains(decl));
            head.push_str(&RUNTIME_DECLS.replace(decl, &decl.replace("void", up)));
        } else {
            head.push_str(RUNTIME_DECLS);
        }
        for name in &self.intrinsics {
            head.push_str(name);
        }
        head.push_str(&std::mem::take(&mut self.out));
        head.push_str(&std::mem::take(&mut self.globals));
        head.push_str(&head_of_a_task(stack_len(self.opts.stack_bytes)));
        if self.gives_up() {
            debug_assert!(FRAMES.contains(ROOM));
            head.push_str(&FRAMES.replace(ROOM, SHARED_ROOM));
            head.push_str(task::GIVES_UP);
        } else {
            head.push_str(FRAMES);
            head.push_str(task::ENTERED);
        }
        // Unwind tables on every function: a trap unwinds through them.
        head.push_str("attributes #0 = { uwtable \"probe-stack\"=\"inline-asm\" }\n");
        debug_assert_eq!(late_slot(&head), None, "a stack slot past the entry block");
        debug_assert_eq!(miscalled(&head), None, "a runtime call its declare refuses");
        if head.len() >= split_from {
            return units::split(&head, &locs);
        }
        let locs: Vec<_> = locs.iter().map(|l| Some(l.as_str())).collect();
        head.insert_str(table, &units::loc_table(&locs));
        vec![units::whole(&head)]
    }

    /// Whether the program's `par_map` may run on several workers, so that
    /// any of its code may be given up in the middle (design 997, choice 7):
    /// its loops' checks may then raise. Under a simulated `Io` one worker
    /// runs everything.
    fn gives_up(&self) -> bool {
        self.gives_up
    }

    /// The type of what `@agl_ask` and `@agl_entered` give ([`task`]).
    fn ask_lty(&self) -> &'static str {
        if self.gives_up() { "i1" } else { "void" }
    }

    /// `@agl_release_globals`, which the runtime calls once `main`
    /// returns: releases what each initialized module constant holds.
    /// Queues the release helpers it calls.
    fn release_globals(&mut self) -> R<String> {
        let mut ids: Vec<u32> = self.const_seen.iter().copied().collect();
        ids.sort_unstable();
        let mut body = String::new();
        for id in ids {
            let ty = self.const_ty(id)?;
            if !self.counted(&ty) {
                continue;
            }
            let h = self.helper(helper::Helper::Release, &ty);
            let _ = write!(
                body,
                "  %f{id} = load atomic i8, ptr @cd{id} acquire, align 1\n  %d{id} = icmp eq i8 %f{id}, 1\n  br i1 %d{id}, label %r{id}, label %n{id}\nr{id}:\n  call void {h}(ptr @cv{id})\n  br label %n{id}\nn{id}:\n"
            );
        }
        Ok(format!(
            "define void @agl_release_globals() #0 {{\nentry:\n{body}  ret void\n}}\n\n"
        ))
    }
}

/// The first stack slot of module text `ir` made past its function's entry
/// block, and that function's `define` line. Such a slot moves the stack
/// pointer as the program runs. Apple's clang, probing the stack at `-O1`,
/// moves it by the slot's own size, and arm64 faults on a stack pointer
/// that is not a multiple of 16 (BK-121).
fn late_slot(ir: &str) -> Option<(&str, &str)> {
    let mut function = "";
    let mut labels = 0;
    for line in ir.lines() {
        if line.starts_with("define ") {
            (function, labels) = (line, 0);
        } else if line.ends_with(':') && !line.starts_with(' ') {
            labels += 1;
        } else if labels > 1 && line.contains(" = alloca ") {
            return Some((function, line));
        }
    }
    None
}

/// The first call in module text `ir` of a runtime function with more or
/// fewer arguments than its `declare` has. Neither LLVM nor the linker says
/// so: the function reads what its register happens to hold.
fn miscalled(ir: &str) -> Option<&str> {
    let mut wants = HashMap::new();
    for line in ir.lines() {
        let Some((before, call)) = line.split_once("@agl_rt_") else {
            continue;
        };
        let Some((name, args)) = call.split_once('(') else {
            continue;
        };
        if before.starts_with("declare ") {
            wants.insert(name, arguments(args));
        } else if (before.contains("call ") || before.contains("invoke "))
            && wants.get(name).is_some_and(|n| *n != arguments(args))
        {
            return Some(line);
        }
    }
    None
}

/// How many arguments `text` has up to the parenthesis that closes them.
fn arguments(text: &str) -> usize {
    let (mut depth, mut commas) = (0, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => return if i == 0 { 0 } else { commas + 1 },
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    commas + 1
}

/// The length of every stack of a program given `bytes` of it, `main`'s and
/// each task's: at least 1 MiB, at most 4 GiB, and a power of two, as the
/// stack is aligned to it ([`head_of_a_task`]).
fn stack_len(bytes: usize) -> u64 {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    bytes.clamp(1 << 20, 1 << 32).next_power_of_two()
}

/// `@agl_head`: the last byte of the running task's stack, all of them `len`
/// bytes long. What the task has of its own ends there, `agl-rt`'s `Head`;
/// keep the offsets from that byte, here and in the functions that call this,
/// in step with it. The address comes from the stack pointer, whose name is
/// the target's: the module is built for the host, as the runtime is.
///
/// `memory(none)` lets a function read it once: a task stays on its stack,
/// so the address is the same after a call, and after a switch. Without it a
/// call's frame count is read back from memory after each store of it.
fn head_of_a_task(len: u64) -> String {
    let sp = if cfg!(target_arch = "x86_64") {
        "rsp"
    } else {
        "sp"
    };
    format!(
        "declare i64 @llvm.read_register.i64(metadata)

define internal ptr @agl_head() alwaysinline #0 {{
  %sp = call i64 @llvm.read_register.i64(metadata !{{!\"{sp}\\00\"}}) memory(none)
  %last = or i64 %sp, {}
  %p = inttoptr i64 %last to ptr
  ret ptr %p
}}

",
        len - 1
    )
}

/// The frame of an AGL call, opened and closed inline: `agl-rt`'s `Frames`.
/// `@agl_push` opens it over the `@agl_depth` frames open, or gives true when
/// the call is past the `calls` limit and the runtime reported the trap. Room
/// gives the constant false, so that clang drops the caller's test, whose cost
/// can stop it from inlining the caller. `@agl_pop` stores the depth before the
/// frame back rather than count down from memory: a count read back there
/// would make each call wait for the store of the one before. It is an index,
/// since a deeper call may move the stack as it grows. No room is `cold`: LLVM
/// then moves it out of the way of the caller's code. The declaration must not
/// say so, as other code opens each of its frames there (BK-144). The
/// sanitizers do not check the head, which is always there and one task's:
/// their checks would add over 100 bytes of stack to each call.
const FRAMES: &str = "\
define internal i64 @agl_depth() alwaysinline #0 {
  %h = call ptr @agl_head()
  %dp = getelementptr i8, ptr %h, i64 -7
  %depth = load i64, ptr %dp, !nosanitize !{}
  ret i64 %depth
}

define internal i1 @agl_push(i64 %depth, i32 %site) alwaysinline #0 {
entry:
  %h = call ptr @agl_head()
  %sp = getelementptr i8, ptr %h, i64 -23
  %cp = getelementptr i8, ptr %h, i64 -15
  %dp = getelementptr i8, ptr %h, i64 -7
  %cap = load i64, ptr %cp, !nosanitize !{}
  %room = icmp ult i64 %depth, %cap
  br i1 %room, label %open, label %full
open:
  %stack = load ptr, ptr %sp, !nosanitize !{}
  %at = getelementptr i32, ptr %stack, i64 %depth
  store i32 %site, ptr %at
  %next = add i64 %depth, 1
  store i64 %next, ptr %dp, !nosanitize !{}
  ret i1 false
full:
  %deep = call i1 @agl_rt_push(i32 %site) cold
  ret i1 %deep
}

define internal void @agl_pop(i64 %depth) alwaysinline #0 {
  %h = call ptr @agl_head()
  %dp = getelementptr i8, ptr %h, i64 -7
  store i64 %depth, ptr %dp, !nosanitize !{}
  ret void
}

";

/// The load of the frame room in [`FRAMES`], and what it is in a program
/// whose items are given up ([`Module::gives_up`]): another thread may store
/// 0 there.
const ROOM: &str = "load i64, ptr %cp, ";
const SHARED_ROOM: &str = "load atomic i64, ptr %cp monotonic, align 8, ";

const RUNTIME_DECLS: &str = "declare void @agl_rt_retain(ptr)
declare void @agl_rt_release(ptr, ptr)
declare void @agl_rt_release_env(ptr)
declare void @agl_rt_str_retain(ptr)
declare void @agl_rt_str_release(ptr)
declare void @agl_rt_print(ptr)
declare void @agl_rt_log(ptr, ptr, ptr, i64)
declare i1 @agl_rt_env_get(ptr, ptr)
declare void @agl_rt_platform(ptr, ptr)
declare i64 @agl_rt_clock_now()
declare i64 @agl_rt_elapsed()
declare i32 @agl_rt_sleep(ptr, i64)
declare ptr @agl_rt_root()
declare i1 @agl_rt_io_point(ptr)
declare i32 @agl_rt_console_read_line(ptr, ptr, i32)
declare i32 @agl_rt_proc_run(ptr, ptr, ptr, ptr, ptr, i32)
declare i1 @agl_rt_proc_allows(ptr, ptr)
declare ptr @agl_rt_proc_only(ptr, ptr, i64)
declare i32 @agl_rt_fs_read(ptr, ptr, i32, ptr, i32)
declare i32 @agl_rt_fs_write(ptr, ptr, ptr, ptr, i32)
declare i32 @agl_rt_fs_list(ptr, ptr, ptr, ptr, ptr, i32)
declare i32 @agl_rt_fs_stat(ptr, ptr, ptr, ptr, ptr, i32)
declare i32 @agl_rt_fs_remove(ptr, ptr, ptr, i32)
declare i32 @agl_rt_sim_read_line(ptr)
declare void @agl_rt_testing_file(i32, ptr, ptr)
declare void @agl_rt_testing_stdin(ptr)
declare void @agl_rt_testing_stdin_failure(ptr)
declare void @agl_rt_testing_env(ptr, ptr)
declare void @agl_rt_testing_platform(i32, i32)
declare i1 @agl_rt_testing_advance(i64)
declare ptr @agl_rt_testing_printed()
declare ptr @agl_rt_testing_log_lines()
declare i32 @agl_rt_fs_make_dir(ptr, ptr, ptr, i32)
declare i32 @agl_rt_fs_rename(ptr, ptr, ptr, ptr, i32)
declare ptr @agl_rt_fs_dir(ptr, ptr)
declare ptr @agl_rt_fs_add_only(ptr)
declare i32 @agl_rt_fs_open(ptr, ptr, ptr, i64, i64, ptr, ptr, ptr, i32)
declare i32 @agl_rt_fs_create(ptr, ptr, ptr, i64, ptr, ptr, i64, ptr, ptr, ptr, i32)
declare ptr @agl_rt_group_open(ptr, i32)
declare i1 @agl_rt_group_end(ptr, i32)
declare ptr @agl_rt_spawn(ptr, ptr, ptr, ptr, i64, ptr, i32)
declare ptr @agl_rt_spawn_detached(ptr, ptr, ptr, ptr, i64, i32)
declare i32 @agl_rt_join(ptr, ptr, i32)
declare i32 @agl_rt_each(ptr, ptr, i64, i64, ptr, ptr, ptr, i64, ptr, ptr, i64, i32)
declare void @agl_rt_cancel(ptr)
declare void @agl_rt_task_retain(ptr)
declare void @agl_rt_task_release(ptr)
declare ptr @agl_rt_enter(ptr)
declare i64 @agl_rt_views()
declare void @agl_rt_views_free(i64)
declare ptr @agl_rt_part_in(ptr, ptr)
declare ptr @agl_rt_scope_of(ptr)
declare void @agl_rt_leave(ptr)
declare void @agl_rt_scope_child(ptr, ptr, i64, i1 zeroext)
declare void @agl_rt_scope_shielded(ptr, ptr, i64)
declare i1 @agl_rt_scope_timed_out(ptr)
declare void @agl_rt_caught(ptr, i64, ptr, ptr, ptr, ptr)
declare void @agl_rt_channel(i64, i64, ptr, ptr)
declare ptr @agl_rt_after(i64)
declare void @agl_rt_close(ptr)
declare i32 @agl_rt_send(ptr, ptr, ptr, i32)
declare i32 @agl_rt_recv(ptr, ptr, ptr, i32)
declare i1 @agl_rt_from_hex(ptr, ptr)
declare void @agl_rt_to_hex(ptr, ptr)
declare i1 @agl_rt_from_base64(ptr, ptr)
declare void @agl_rt_to_base64(ptr, ptr)
declare ptr @agl_rt_memory(ptr)
declare void @agl_rt_memory_drop(ptr)
declare i32 @agl_rt_net_listen(ptr, ptr, i64, ptr, ptr)
declare i32 @agl_rt_net_connect(ptr, ptr, i64, ptr, ptr)
declare ptr @agl_rt_net_only(ptr, ptr, i64)
declare i32 @agl_rt_net_accept(ptr, ptr, ptr, i32)
declare void @agl_rt_net_split(ptr, ptr, ptr, i64, ptr, ptr, i64, ptr)
declare ptr @agl_rt_net_reader(ptr, ptr, ptr, i64, i64)
declare void @agl_rt_net_close(ptr)
declare void @agl_rt_listener_drop(ptr)
declare i64 @agl_rt_listener_port(ptr)
declare void @agl_rt_conn_drop(ptr)
declare i32 @agl_rt_real_net_listen(ptr, ptr, i64, ptr, ptr, i32)
declare i32 @agl_rt_real_http_listen(ptr, ptr, ptr, i64, ptr, ptr, i32)
declare i32 @agl_rt_real_net_connect(ptr, ptr, i64, ptr, ptr, i32)
declare i32 @agl_rt_real_net_accept(ptr, ptr, ptr, ptr, i32)
declare i32 @agl_rt_real_net_serve_accept(ptr, ptr, ptr, i32)
declare void @agl_rt_real_net_split(ptr, ptr, ptr, i64, ptr, ptr, i64, ptr)
declare ptr @agl_rt_real_net_reader(ptr, ptr, ptr, i64, i64)
declare void @agl_rt_real_net_close(ptr)
declare void @agl_rt_real_listener_drop(ptr)
declare i64 @agl_rt_real_listener_port(ptr)
declare void @agl_rt_real_conn_drop(ptr)
declare i32 @agl_rt_real_http_send(ptr, i32, ptr, ptr, i64, ptr, ptr, ptr, ptr, ptr, i32)
declare i32 @agl_rt_real_http_accept(ptr, ptr, ptr, ptr, i64, i32)
declare void @agl_rt_real_http_item_drop(ptr)
declare i1 @agl_rt_real_http_read(ptr, ptr, ptr, ptr, i64, ptr, i32)
declare void @agl_rt_real_http_respond(ptr, i32, i64, ptr, i64, ptr, i32)
declare ptr @agl_rt_serve_spawn(ptr, ptr, ptr, ptr, ptr, i32)
declare void @agl_rt_handler_trapped()
declare i32 @agl_rt_http_listen(ptr, ptr, ptr, i64, ptr, ptr)
declare i32 @agl_rt_http_request(ptr, ptr, ptr, ptr, i32)
declare i1 @agl_rt_http_url_ok(ptr)
declare i1 @agl_rt_http_headers_ok(ptr, i64)
declare i1 @agl_rt_http_allows(ptr, ptr, ptr)
declare ptr @agl_rt_http_item_request(ptr)
declare void @agl_rt_http_reply(ptr, ptr)
declare void @agl_rt_http_item_drop(ptr)
declare ptr @agl_rt_box(ptr, i64, ptr)
declare ptr @agl_rt_box_value(ptr)
declare void @agl_rt_box_drop(ptr)
declare ptr @agl_rt_reader_memory(ptr, i64)
declare ptr @agl_rt_reader_package(ptr, ptr, i64)
declare ptr @agl_rt_reader_needy(ptr, ptr)
declare void @agl_rt_reader_supply(ptr, i64, ptr)
declare void @agl_rt_reader_boxed(ptr, ptr)
declare void @agl_rt_reader_drop(ptr)
declare void @agl_rt_reader_close(ptr)
declare i32 @agl_rt_reader_read(ptr, i64, ptr, ptr, i32)
declare i32 @agl_rt_reader_read_line(ptr, ptr, ptr, i32)
declare ptr @agl_rt_reader_reader(ptr, i64)
declare i32 @agl_rt_memory_fill(ptr, i64, ptr, ptr, i32)
declare i32 @agl_rt_reader_peek(ptr, i64, ptr, ptr, i32)
declare i32 @agl_rt_reader_read_exact(ptr, i64, ptr, ptr, i32)
declare i32 @agl_rt_reader_read_until(ptr, i64, i64, ptr, ptr, i32)
declare i32 @agl_rt_reader_read_all(ptr, i64, ptr, ptr, i32)
declare ptr @agl_rt_writer_package(ptr, ptr, ptr, ptr, i64, i64, ptr, ptr)
declare ptr @agl_rt_writer_writer(ptr, i64, i64, ptr, ptr)
declare void @agl_rt_writer_drop(ptr)
declare i32 @agl_rt_writer_write(ptr, ptr, ptr, i32)
declare i32 @agl_rt_writer_flush(ptr, ptr, i32)
declare i32 @agl_rt_writer_finish(ptr, ptr, i32)
declare i32 @agl_rt_copy_to(ptr, ptr, i64, ptr, ptr, i32)
declare i64 @agl_rt_select(ptr, i64, i32)
declare void @agl_rt_end_drop(ptr)
declare ptr @agl_rt_locked(ptr, i64, ptr)
declare i32 @agl_rt_read(ptr, ptr, ptr, ptr)
declare i32 @agl_rt_with_take(ptr, ptr, ptr)
declare void @agl_rt_with_put(ptr, ptr)
declare void @agl_rt_cell_drop(ptr)
@agl_rt_preempt_flag = external global i8
declare void @agl_rt_mark_into(ptr, ptr)
declare void @agl_rt_preempt()
declare i64 @agl_rt_depth()
declare void @agl_rt_set_depth(i64)
declare void @agl_rt_concat(ptr, ptr, ptr)
declare void @agl_rt_show_int(ptr, i64, i32)
declare void @agl_rt_show_duration(ptr, i64, i32)
declare void @agl_rt_to_rfc3339(ptr, i64)
declare ptr @agl_rt_jw_new()
declare void @agl_rt_jw_raw(ptr, ptr, i64)
declare void @agl_rt_jw_text(ptr, ptr, i64)
declare void @agl_rt_jw_push(ptr, ptr, ptr)
declare void @agl_rt_jw_bool(ptr, i1 zeroext)
declare void @agl_rt_jw_char(ptr, i32)
declare void @agl_rt_jw_int(ptr, i64, i32)
declare void @agl_rt_jw_float(ptr, double, i32)
declare void @agl_rt_jw_str(ptr, ptr)
declare void @agl_rt_jw_bytes(ptr, ptr)
declare void @agl_rt_jw_instant(ptr, i64)
declare void @agl_rt_jw_list(ptr, ptr, i64, ptr)
declare void @agl_rt_jw_table(ptr, ptr, i64, ptr, ptr, i64, i32)
declare void @agl_rt_jw_run(ptr, ptr)
declare ptr @agl_rt_je_new()
declare void @agl_rt_je_free(ptr)
declare void @agl_rt_je_finish(ptr, ptr, ptr)
declare void @agl_rt_je_msg(ptr, ptr, i64)
declare void @agl_rt_je_shown(ptr, ptr)
declare void @agl_rt_je_missing(ptr, ptr, i64)
declare void @agl_rt_je_index(ptr, i64)
declare void @agl_rt_je_name(ptr, ptr, i64)
declare void @agl_rt_je_member(ptr, ptr, i64, i64)
declare void @agl_rt_je_unknown_tag(ptr, ptr, i64)
declare ptr @agl_rt_jd_read(ptr, ptr)
declare void @agl_rt_jd_free(ptr)
declare i64 @agl_rt_jd_root(ptr)
declare i32 @agl_rt_jd_kind(ptr, i64)
declare i64 @agl_rt_jd_item(ptr, i64, i64)
declare i64 @agl_rt_jd_key(ptr, i64, i64)
declare i64 @agl_rt_jd_val(ptr, i64, i64)
declare i64 @agl_rt_jd_member(ptr, i64, ptr, i64)
declare i1 @agl_rt_jd_str_is(ptr, i64, ptr, i64)
declare i64 @agl_rt_jd_expect(ptr, i64, ptr, i32, i64)
declare i64 @agl_rt_jd_tag(ptr, i64, ptr)
declare i32 @agl_rt_jd_bool(ptr, i64, ptr)
declare i32 @agl_rt_jd_char(ptr, i64, ptr)
declare i1 @agl_rt_jd_int(ptr, i64, ptr, i64, i64, i32, ptr, i64, ptr)
declare i1 @agl_rt_jd_float(ptr, i64, ptr, i32, ptr)
declare i1 @agl_rt_jd_text(ptr, i64, ptr, i32, ptr)
declare i1 @agl_rt_jd_instant(ptr, i64, ptr, ptr)
declare i1 @agl_rt_jd_refine_int(ptr, i64, i32, i64, i64, ptr, i64)
declare i1 @agl_rt_jd_refine_float(ptr, double, i32, i32, double, i32, double, i32, ptr, i64)
declare void @agl_rt_je_refine(ptr, ptr, ptr, i64)
declare void @agl_rt_je_refine_value(ptr, ptr, i64)
declare i1 @agl_rt_pattern_match(ptr, i64, ptr)
declare i64 @agl_rt_jd_table(ptr, ptr, ptr)
declare void @agl_rt_debug_instant(ptr, i64)
declare void @agl_rt_debug_seeded(ptr, i64)
declare i1 @agl_rt_parse_rfc3339(ptr, ptr)
declare void @agl_rt_quote(ptr, ptr)
declare void @agl_rt_cap(ptr, ptr)
declare i64 @agl_rt_args_len()
declare ptr @agl_rt_alloc(i64)
declare i1 @agl_rt_push(i32)
declare void @agl_rt_pop()
declare void @agl_rt_trap(ptr, ptr, i32)
declare void @agl_rt_trap_c(ptr, ptr, i32)
declare void @agl_rt_trap_again(ptr, ptr, ptr, ptr)
declare void @agl_rt_stop(ptr, i32)
declare i64 @agl_rt_pow(i64, i64, ptr)
declare void @agl_rt_report_err(ptr, ptr, i32)
declare i64 @agl_rt_test_index(i64)
declare void @agl_rt_test_failed(i32, ptr, ptr)
declare void @agl_rt_test_fail(i32, ptr) noreturn
declare i32 @agl_rt_test_end(i32)
declare void @agl_rt_show_float(ptr, double, i32)
declare void @agl_rt_debug_float(ptr, double, i32)
declare i1 @agl_rt_parse_float(ptr, ptr)
declare i1 @agl_rt_parse_int(ptr, ptr)
declare void @agl_rt_str_upper(ptr, ptr)
declare void @agl_rt_str_lower(ptr, ptr)
declare ptr @agl_rt_args()
declare i64 @agl_rt_str_len(ptr)
declare i1 @agl_rt_str_has(ptr, ptr, i32)
declare i64 @agl_rt_str_find(ptr, ptr)
declare void @agl_rt_text_slice(ptr, ptr, i64, i64, i32)
declare void @agl_rt_text_compact(ptr, ptr)
declare void @agl_rt_str_trim(ptr, ptr)
declare void @agl_rt_str_replace(ptr, ptr, ptr, ptr)
declare ptr @agl_rt_str_split(ptr, ptr)
declare ptr @agl_rt_str_lines(ptr)
declare ptr @agl_rt_str_scalars(ptr)
declare ptr @agl_rt_str_chars(ptr)
declare void @agl_rt_from_chars(ptr, ptr)
declare void @agl_rt_show_char(ptr, i32)
declare void @agl_rt_quote_char(ptr, i32)
declare i1 @agl_rt_char_is(i32, i32)
declare void @agl_rt_char_upper(ptr, i32)
declare void @agl_rt_char_lower(ptr, i32)
declare i64 @agl_rt_bytes_get(ptr, i64)
declare void @agl_rt_bytes_zeroed(ptr, i64)
declare i1 @agl_rt_bytes_utf8(ptr)
declare void @agl_rt_str_join(ptr, ptr, ptr)
declare void @agl_rt_str_parts(ptr, ptr, i64)
declare void @agl_rt_bytes_debug(ptr, ptr)
declare ptr @agl_rt_tree_new()
declare i64 @agl_rt_tree_len(ptr)
declare ptr @agl_rt_tree_nth(ptr, i64)
declare ptr @agl_rt_tree_get(ptr, ptr, ptr)
declare i64 @agl_rt_tree_rank(ptr, ptr, ptr)
declare ptr @agl_rt_tree_at(ptr, ptr, i64)
declare void @agl_rt_tree_insert(ptr, ptr, ptr)
declare i1 @agl_rt_tree_remove(ptr, ptr, ptr, ptr)
declare ptr @agl_rt_tree_list(ptr, i64, i64, ptr)
declare i1 @agl_rt_tree_eq(ptr, ptr, ptr)
declare i64 @agl_rt_tree_hash(ptr, i64, i64, ptr, ptr, i64)
declare i64 @agl_rt_seed()
declare i64 @agl_rt_par(ptr)
declare void @agl_rt_par_done(ptr)
declare ptr @agl_rt_const_open(ptr)
declare void @agl_rt_const_close(ptr, ptr, i1 zeroext)
declare i64 @agl_rt_table_len(ptr)
declare ptr @agl_rt_table_next(ptr, i64, ptr)
declare ptr @agl_rt_table_get(ptr, ptr, ptr)
declare ptr @agl_rt_table_at(ptr, ptr, ptr)
declare ptr @agl_rt_table_unique(ptr, ptr)
declare void @agl_rt_table_insert(ptr, ptr, ptr)
declare i1 @agl_rt_table_remove(ptr, ptr, ptr, ptr)
declare i1 @agl_rt_table_pop(ptr, ptr, ptr)
declare ptr @agl_rt_table_from(ptr, ptr)
declare ptr @agl_rt_table_union(ptr, ptr, ptr)
declare ptr @agl_rt_table_filter(ptr, ptr, ptr, i1 zeroext)
declare ptr @agl_rt_table_list(ptr, i64, i64, i64, ptr)
declare i1 @agl_rt_table_eq(ptr, ptr, ptr, ptr)
declare i64 @agl_rt_table_hash(ptr, i64, i64, ptr, i1 zeroext)
declare void @agl_rt_table_drop(ptr, i64, ptr)
declare void @agl_rt_text_sort(ptr)
declare ptr @agl_rt_list_new(i64, i64)
declare void @agl_rt_list_unique(ptr, i64, ptr, ptr)
declare i64 @agl_rt_list_passed(ptr, i64, i64, ptr)
declare void @agl_rt_box_unique(ptr, i64, ptr, ptr)
declare void @agl_rt_list_reserve(ptr, i64, i64, ptr, ptr)
declare i1 @agl_rt_slots_live(ptr, i64, i64, i64)
declare i64 @agl_rt_slots_insert(ptr, i64, ptr, ptr)
declare void @agl_rt_slots_unlink(ptr, i64, i64)
declare i64 @agl_rt_deque_push(ptr, i64, i1 zeroext, ptr, ptr, ptr)
declare i64 @agl_rt_deque_pop(ptr, i64, i1 zeroext, ptr, ptr, ptr)
declare ptr @agl_rt_heap_from(ptr, ptr)
declare void @agl_rt_heap_push(ptr, ptr, ptr)
declare i1 @agl_rt_heap_pop(ptr, ptr, ptr)
declare ptr @agl_rt_heap_peek(ptr, i64)
declare ptr @agl_rt_heap_next(ptr, i64, ptr)
declare ptr @agl_rt_heap_list(ptr, i64)
declare i1 @agl_rt_heap_eq(ptr, ptr, i64, ptr)
declare i64 @agl_rt_heap_hash(ptr, i64, i64, i64, ptr)
declare void @agl_rt_heap_visit(ptr, i64, ptr, ptr)
declare ptr @agl_rt_sorted_from(ptr, ptr)
declare i64 @agl_rt_sorted_between(ptr, ptr, ptr, ptr, ptr)
declare i64 @agl_rt_lru_find(ptr, ptr, i64, i64, ptr, ptr)
declare void @agl_rt_lru_touch(ptr, i64, i64, ptr, ptr)
declare i64 @agl_rt_lru_add(ptr, i64, i64, ptr, ptr)
declare void @agl_rt_lru_unlink(ptr, i64, i64)
declare ptr @agl_rt_list_sort(ptr, i64, ptr, ptr, ptr)
declare ptr @agl_rt_list_sort_ints(ptr, i64, i32)
declare void @agl_rt_retain_n(ptr, i64, i64, ptr)
declare i1 @agl_rt_str_eq(ptr, ptr)
declare i64 @agl_rt_str_hash(ptr, i64)
declare i32 @agl_rt_str_cmp(ptr, ptr)
declare void @llvm.memmove.p0.p0.i64(ptr, ptr, i64, i1)

define void @agl_trace_push(ptr %t, i32 %e) #0 {
entry:
  %cp = getelementptr %trace, ptr %t, i32 0, i32 1
  %c = load i32, ptr %cp
  %room = icmp slt i32 %c, 16
  br i1 %room, label %put, label %count
put:
  %slot = getelementptr %trace, ptr %t, i32 0, i32 0, i32 %c
  store i32 %e, ptr %slot
  br label %count
count:
  %n = add i32 %c, 1
  store i32 %n, ptr %cp
  ret void
}

declare i32 @_Unwind_RaiseException(ptr)
declare i32 @agl_rt_personality(...)
declare void @agl_rt_unwind_failed()
declare void @agl_rt_set_pending()
declare i1 @agl_rt_pending()

; Throws the trap the runtime just reported, as the task's one exception;
; returns only into the unwinder's failure, which ends the process with
; status 4.
define void @agl_raise() #0 {
entry:
  %h = call ptr @agl_head()
  %exc = getelementptr i8, ptr %h, i64 -95
  %r = call i32 @_Unwind_RaiseException(ptr %exc)
  call void @agl_rt_unwind_failed()
  unreachable
}

";

/// A loop being emitted: where `continue` and `break` go.
#[derive(Clone)]
struct Loop {
    cont: String,
    end: String,
    /// How many scopes were open outside the body: `break` and
    /// `continue` release those past it.
    depth: usize,
    /// The list a `for` holds while it runs, released by an exit that
    /// leaves the loop past its end (design 714).
    count: Option<V>,
    /// How many blocks of [`Fn::defers`], as it stood when the loop
    /// opened, were open outside the body: `break` and `continue` emit
    /// the calls deferred by those past it.
    defers: usize,
}

/// A block being emitted.
#[derive(Clone)]
struct Block {
    /// How many loops were open when it opened.
    loops: usize,
    /// How many scopes were open once it opened, its own the last.
    scopes: usize,
    /// The calls it deferred, in the order written.
    calls: Vec<Rc<Expr>>,
}

/// A pending temporary ([`Fn::hold`]): its spill slot, the slot's LLVM
/// type and the value's type.
type Held = (String, String, ValTy);

/// Whose the text [`Fn::shown`] gives is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextOf {
    /// The place's that was read, which holds it until the expression ends:
    /// nothing beside a place that is read may change it
    /// (`call-arguments-overlapping`).
    Place,
    /// The caller's; it may be a view of a longer text.
    Made,
    /// The caller's, made for a value that holds no text, or static.
    New,
}

/// One function being emitted.
struct Fn<'m, 'p> {
    m: &'m mut Module<'p>,
    id: FuncId,
    f: &'p Func,
    slots: Vec<ValTy>,
    ret: ValTy,
    allocas: String,
    body: String,
    tmp: usize,
    loops: Vec<Loop>,
    /// The open scopes, outermost (the frame's) first: each the places
    /// that own a counted value, released newest first at the scope's
    /// end and by every exit that leaves it (design 714).
    scopes: Vec<Vec<(String, ValTy)>>,
    /// The places in `scopes` that hold a pending temporary
    /// ([`Fn::hold`]), which goes with its statement, not its scope.
    temps: HashSet<String>,
    /// Slots that own their value, so an assignment releases the old
    /// one: registered slots and `mut` parameters.
    owned: HashSet<u32>,
    /// Slots that hold a return trace (`Pat::Traced`).
    traces: HashSet<u32>,
    /// Union slots read as one member, inside the `is` arm that matched it.
    narrow: HashMap<u32, ValTy>,
    depth: usize,
    /// Free scratch slots by LLVM type, reused so a frame does not grow
    /// with every temporary ([`Fn::take`]).
    scratch: HashMap<String, Vec<String>>,
    /// The innermost location being emitted, which a refusal without
    /// its own names.
    at: Option<Loc>,
    /// The function instance whose lambdas [`Expr::Closure`] names: `id`,
    /// or for a lambda's body the instance it is in.
    owner: FuncId,
    /// Set when this is lambda `k`'s body, `@l<k>`.
    lam: Option<usize>,
    /// A lambda's `mut` parameter slots, each the caller's place.
    mut_slots: HashSet<u32>,
    /// Set when this is constant `id`'s initializer, `@ci<id>`.
    konst: Option<u32>,
    /// Slots the body can change: `var`s it assigns or passes `mut`, and
    /// `mut` parameters ([`mutated`]).
    mutable: HashSet<u32>,
    /// The message type of the channel a `let (tx, rx) = …` binds, while
    /// its value is emitted: what `task.channel` makes.
    chan_msg: Option<ValTy>,
    /// Where `let` slots are moved or released early (BK-18).
    last: agl_ir::own::LastUses,
    /// Under [`Options::naive_counts`], the places holding the place
    /// reads retained during the current statement.
    naive: Vec<String>,
    /// Every such place: an exit that releases one zeroes it, as a loop
    /// may read into it again.
    naive_slots: HashSet<String>,
    /// The cleanup pads emitted so far, by what they release: calls that
    /// would leave the same values share one (design 712).
    pads: HashMap<String, String>,
    /// Set once the function has a landing pad, so it names the personality.
    eh: bool,
    /// Places only emitted code owns while it runs, released by a trap
    /// unwinding from inside it ([`Fn::guarded`]).
    transient: Vec<(String, ValTy)>,
    /// Each open block, outermost first. Every normal exit emits the calls
    /// deferred by those it leaves inline, innermost first, newest first
    /// (design 712); while block `j`'s calls are emitted this is cut to
    /// blocks `0..j` (design 763), as `scopes` and `loops` are to what is
    /// still open ([`Fn::leave`]).
    defers: Vec<Block>,
    /// How many walks of deferred calls are being emitted, one inside
    /// another ([`MAX_DEFER_NESTING`]).
    walks: usize,
    /// In a std or constructor value's thunk, the `i32` operand of the
    /// site it was called at, which [`Loc::DYNAMIC`] stands for (BK-63).
    dynamic: Option<String>,
    /// Each `mut` parameter's value on entry, by slot, for the report of
    /// a false `ensures` (BK-88): the place holding a copy, and whether
    /// it holds the value's report text instead, owned by the frame.
    entry: HashMap<u32, (String, bool)>,
    /// The views the frame found, where it can make one and frees its own
    /// ([`Fn::mark_views`]).
    views: Option<String>,
}

impl<'m, 'p> Fn<'m, 'p> {
    fn new(m: &'m mut Module<'p>, id: FuncId, f: &'p Func) -> R<Self> {
        if let Some(why) = &f.unsupported {
            return no(why.clone(), Some(f.loc));
        }
        let Some(types) = &f.types else {
            return no(
                format!("`{}`, which lowering does not type", f.name),
                Some(f.loc),
            );
        };
        let mut me = Fn::blank(m, id, f, types.slots.clone(), types.ret.clone());
        me.mutable = mutated(&f.body);
        me.mutable.extend(
            f.params
                .iter()
                .filter(|p| p.mode == agl_ir::Mode::Mut)
                .map(|p| p.slot),
        );
        if !me.m.opts.naive_counts {
            me.last =
                agl_ir::own::last_uses(&f.body, &me.m.prog.lambdas, &types.slots, &me.m.prog.types);
        }
        Ok(me)
    }

    fn blank(
        m: &'m mut Module<'p>,
        id: FuncId,
        f: &'p Func,
        slots: Vec<ValTy>,
        ret: ValTy,
    ) -> Self {
        Fn {
            m,
            id,
            f,
            slots,
            ret,
            allocas: String::new(),
            body: String::new(),
            tmp: 0,
            loops: Vec::new(),
            scopes: vec![Vec::new()],
            temps: HashSet::new(),
            owned: HashSet::new(),
            traces: HashSet::new(),
            narrow: HashMap::new(),
            depth: 0,
            scratch: HashMap::new(),
            at: None,
            owner: id,
            lam: None,
            mut_slots: HashSet::new(),
            konst: None,
            mutable: HashSet::new(),
            chan_msg: None,
            last: agl_ir::own::LastUses::default(),
            naive: Vec::new(),
            naive_slots: HashSet::new(),
            pads: HashMap::new(),
            eh: false,
            transient: Vec::new(),
            defers: Vec::new(),
            walks: 0,
            entry: HashMap::new(),
            views: None,
            dynamic: None,
        }
    }

    /// `@r<k>`: prints a value of type `t` as a contract report shows it,
    /// for `owner`'s contract; a refusal is placed at `at`, its first use.
    fn printer(
        m: &'m mut Module<'p>,
        k: usize,
        t: ValTy,
        owner: FuncId,
        at: Option<Loc>,
    ) -> R<String> {
        let prog = m.prog;
        let Some(f) = prog.funcs.get(owner as usize) else {
            return no("a call of a function that does not exist", None);
        };
        let l = m.lty(&t)?;
        let mut me = Fn::blank(m, owner, f, Vec::new(), ValTy::Str);
        let site = at.unwrap_or_else(|| {
            f.contract
                .as_ref()
                .and_then(|c| c.requires.first().or(c.ensures.first()))
                .map_or(f.loc, |c| c.loc)
        });
        let s = me
            .print(&V {
                op: "%v".into(),
                ty: t,
            })
            .map_err(|e| located(e, site))?;
        me.line(&format!("ret %str {}", s.op));
        Ok(format!(
            "define private %str @r{k}({l} %v) {} {{\nentry:\n{}{}}}\n\n",
            me.attrs(),
            me.allocas,
            me.body
        ))
    }

    /// A slot of LLVM type `lty` for a value stored and loaded back before
    /// anything else is emitted; [`Fn::give`] frees it for reuse.
    fn take(&mut self, lty: &str) -> String {
        match self.scratch.get_mut(lty).and_then(Vec::pop) {
            Some(p) => p,
            None => self.alloca(lty),
        }
    }

    /// Frees slot `p` of type `lty` from [`Fn::take`]: nothing reads it
    /// again.
    fn give(&mut self, lty: String, p: String) {
        self.scratch.entry(lty).or_default().push(p);
    }

    fn t(&mut self) -> String {
        self.tmp += 1;
        format!("%t{}", self.tmp)
    }

    fn label(&mut self, what: &str) -> String {
        self.tmp += 1;
        format!("{what}{}", self.tmp)
    }

    fn line(&mut self, s: &str) {
        self.body.push_str("  ");
        self.body.push_str(s);
        self.body.push('\n');
    }

    fn start(&mut self, label: &str) {
        let _ = writeln!(self.body, "{label}:");
    }

    fn br(&mut self, label: &str) {
        self.line(&format!("br label %{label}"));
    }

    /// After a terminator: a fresh block nothing branches to.
    fn dead(&mut self) {
        let l = self.label("dead");
        self.start(&l);
    }

    fn alloca(&mut self, lty: &str) -> String {
        let p = self.t();
        let _ = writeln!(self.allocas, "  {p} = alloca {lty}");
        p
    }

    fn lty(&self, t: &ValTy) -> R<String> {
        self.m.lty(t)
    }

    fn slot_ty(&self, s: u32) -> ValTy {
        self.slots
            .get(s as usize)
            .cloned()
            .unwrap_or(ValTy::Other("a slot past the frame".into()))
    }

    fn contracted(&self) -> bool {
        self.f.contract.is_some()
    }

    fn emit(mut self) -> R<String> {
        let rl = self.lty(&self.ret.clone())?;
        let mut params = match self.lam {
            Some(k) => self.lambda_prologue(k)?,
            None => Vec::new(),
        };
        for (i, p) in self.f.params.iter().enumerate() {
            if p.mode == agl_ir::Mode::Mut {
                // The caller's slot itself (DOC-SPEC 15, `mut` parameter).
                params.push(format!("ptr %s{}", p.slot));
                continue;
            }
            let t = self.slot_ty(p.slot);
            let l = self.lty(&t)?;
            params.push(format!("{l} %a{i}"));
        }
        if self.contracted() {
            params.push("i32 %site".into());
            params.push("i64 %proved".into());
        }
        for (i, p) in self.f.params.iter().enumerate() {
            let t = self.slot_ty(p.slot);
            if p.mode == agl_ir::Mode::Mut {
                continue;
            }
            let l = self.lty(&t)?;
            self.line(&format!("store {l} %a{i}, ptr %s{}", p.slot));
            // A `take` parameter is the callee's to release (design 714).
            if p.mode == agl_ir::Mode::Take {
                self.own_slot(p.slot);
            }
        }
        for p in &self.f.params {
            if p.mode == agl_ir::Mode::Mut && self.lam.is_none() {
                self.owned.insert(p.slot);
            }
        }
        if !self.m.is_capability(&self.ret) && self.frame_makes_views() {
            self.views = Some(self.mark_views());
        }
        let f = self.f;
        if let Some(c) = &f.contract {
            for (i, clause) in c.requires.iter().enumerate() {
                // `%proved` has a bit for each of the first 64 clauses,
                // set when the caller proved it; any later one is
                // always checked.
                let done = self.label("reqok");
                if let Some(mask) = 1u64.checked_shl(i as u32).filter(|_| i < 64) {
                    let bit = self.t();
                    self.line(&format!("{bit} = and i64 %proved, {mask}"));
                    let skip = self.t();
                    self.line(&format!("{skip} = icmp ne i64 {bit}, 0"));
                    let check = self.label("req");
                    self.line(&format!("br i1 {skip}, label %{done}, label %{check}"));
                    self.start(&check);
                }
                // A `requires` clause traps at the call (the callee's
                // `%site`).
                self.clause(clause, None, "%site")?;
                self.br(&done);
                self.start(&done);
            }
            if !c.ensures.is_empty() {
                self.snapshot_mut_params()?;
            }
            for (s, e) in &c.olds {
                // Each `old(e)` on entry, after `requires` holds.
                let want = self.slot_ty(*s);
                let want = (!matches!(want, ValTy::Other(_))).then_some(want);
                let v = self.eval(e, want.as_ref())?;
                let v = self.own(e, v)?;
                if let Some(slot @ ValTy::Other(_)) = self.slots.get_mut(*s as usize) {
                    *slot = v.ty.clone();
                }
                let l = self.lty(&v.ty)?;
                self.line(&format!("store {l} {}, ptr %s{s}", v.op));
                self.own_slot(*s);
            }
        }
        let ret = self.ret.clone();
        let v = self.expr(&f.body, Some(&ret))?;
        let v = self.own(&f.body, v)?;
        self.ret_value(v)?;
        // A slot lowering left untyped took the type of what was bound to
        // it; one that holds a return trace is a `%trace`.
        let mut slots = String::new();
        for s in 0..self.f.slots {
            let is_mut = |p: &agl_ir::Param| p.slot == s && p.mode == agl_ir::Mode::Mut;
            if (self.lam.is_none() && self.f.params.iter().any(is_mut))
                || self.mut_slots.contains(&s)
            {
                continue;
            }
            let l = match self.slot_ty(s) {
                _ if self.traces.contains(&s) => "%trace".to_string(),
                ValTy::Other(_) => "i8".to_string(),
                t => self.lty(&t)?,
            };
            let _ = writeln!(slots, "  %s{s} = alloca {l}");
        }
        self.allocas.insert_str(0, &slots);
        let name = &self.f.name;
        let sym = match (self.lam, self.konst) {
            (Some(k), _) => format!("private {rl} @l{k}"),
            (None, Some(c)) => format!("private {rl} @ci{c}"),
            (None, None) => format!("{rl} @f{}", self.id),
        };
        Ok(format!(
            "; {name}\ndefine {sym}({}) {} {{\nentry:\n{}{}}}\n\n",
            params.join(", "),
            self.attrs(),
            self.allocas,
            self.body
        ))
    }

    /// Keeps each `mut` parameter's value on entry for an `ensures`
    /// report, which shows the value the caller passed (BK-88): a copy
    /// of a value that holds no count, else its report text, as `agl
    /// run` keeps it, so the body's changes neither reach it nor copy a
    /// shared list.
    fn snapshot_mut_params(&mut self) -> R<()> {
        let f = self.f;
        for p in &f.params {
            if p.mode != agl_ir::Mode::Mut {
                continue;
            }
            let t = self.slot_ty(p.slot);
            let v = self.load_slot(p.slot, &t)?;
            if self.m.counted(&t) {
                let text = self.render(&v)?;
                let at = self.spill(&text)?;
                if let Some(frame) = self.scopes.first_mut() {
                    frame.push((at.clone(), ValTy::Str));
                }
                self.entry.insert(p.slot, (at, true));
            } else {
                let at = self.spill(&v)?;
                self.entry.insert(p.slot, (at, false));
            }
        }
        Ok(())
    }

    /// Checks `clause`; false traps `Contract` at the call site, its
    /// report naming each parameter's value (and the result, `result`).
    /// An `ensures` report shows a `mut` parameter's value on entry.
    fn clause(&mut self, clause: &agl_ir::Clause, result: Option<&V>, site: &str) -> R<()> {
        let c = self.eval(&clause.cond, Some(&ValTy::Bool))?;
        let (bad, ok) = (self.label("bad"), self.label("ok"));
        self.line(&format!("br i1 {}, label %{ok}, label %{bad}", c.op));
        self.start(&bad);
        let f = self.f;
        let Some(contract) = &f.contract else {
            return no("a contract", None);
        };
        let values = !contract.params.is_empty() || result.is_some();
        let sep = if values { "; " } else { "" };
        let mut msg = self.lit(format!("{}{sep}", contract.broken(clause)).as_bytes());
        let mut first = true;
        // Each part's value, or its report text when `true`.
        let mut parts: Vec<(String, V, bool)> = Vec::new();
        for (name, slot) in &contract.params {
            let t = self.slot_ty(*slot);
            let entry = result.and(self.entry.get(slot).cloned());
            let part = match entry {
                Some((at, true)) => (self.load(ValTy::Str, &at)?, true),
                Some((at, false)) => (self.load(t, &at)?, false),
                None => (self.load_slot(*slot, &t)?, false),
            };
            parts.push((name.clone(), part.0, part.1));
        }
        if let Some(r) = result {
            parts.push(("result".into(), r.clone(), false));
        }
        for (name, v, text) in parts {
            let sep = if first { "" } else { ", " };
            first = false;
            let label = self.lit(format!("{sep}{name} = ").as_bytes());
            msg = self.concat(&msg, &label)?;
            let shown = if text {
                // `concat` takes it; the frame still owns the kept text.
                self.retain(&v)?;
                v
            } else {
                self.render(&v)?
            };
            msg = self.concat(&msg, &shown)?;
        }
        let kind = self.m.cstr("Contract");
        let p = self.spill(&msg)?;
        self.line(&format!(
            "call void @agl_rt_trap(ptr {kind}, ptr {p}, i32 {site})"
        ));
        self.release_at(&p, &ValTy::Str)?;
        self.raise()?;
        self.start(&ok);
        Ok(())
    }

    fn ret_value(&mut self, v: V) -> R<()> {
        if matches!(v.ty, ValTy::Never) {
            self.line("unreachable");
            return Ok(());
        }
        let want = self.ret.clone();
        if v.ty == ValTy::Unit && want != ValTy::Unit {
            // The end of a body that returns on every path: the checker
            // proved it unreachable.
            self.line("unreachable");
            return Ok(());
        }
        let v = self.coerce(v, &want, None)?;
        let f = self.f;
        if let Some(c) = &f.contract
            && !c.ensures.is_empty()
        {
            if let Some(slot @ ValTy::Other(_)) = self.slots.get_mut(c.result as usize) {
                *slot = want.clone();
            }
            let l = self.lty(&want)?;
            self.line(&format!("store {l} {}, ptr %s{}", v.op, c.result));
            // A clause that is false, or that traps, releases the result: no
            // scope of the frame owns it.
            self.guarded(&format!("%s{}", c.result), &want, |s| {
                for clause in &c.ensures {
                    // An `ensures` clause traps where it is written.
                    let at = s.m.loc(clause.loc).to_string();
                    s.clause(clause, Some(&v), &at)?;
                }
                Ok(())
            })?;
        }
        // Every exit of the frame releases: each scope, and the list each
        // `for` it leaves holds (design 714).
        self.release_scopes(0)?;
        self.release_loops(0)?;
        if !self.m.is_capability(&want) {
            let mark = self.views.clone();
            self.free_views(mark.as_deref());
        }
        let l = self.lty(&want)?;
        self.line(&format!("ret {l} {}", v.op));
        Ok(())
    }

    /// Registers slot `s`, just bound from an owned value, in the
    /// innermost scope: released at its end and by every exit past it.
    fn own_slot(&mut self, s: u32) {
        let t = self.slot_ty(s);
        if !self.m.counted(&t) {
            return;
        }
        self.owned.insert(s);
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((format!("%s{s}"), t));
        }
    }

    /// Retains each counted slot `pat` just bound and registers it in the
    /// innermost scope: the bindings of a pattern over a place the body may
    /// assign own what they read, so the assignment frees only what no
    /// binding holds (DOC-SPEC 10 Memory rule 1); so do those of a `match`
    /// arm over a value it made, which the arm then releases (NS-9).
    fn hold_binds(&mut self, pat: &Pat) -> R<()> {
        let mut todo = vec![pat];
        while let Some(p) = todo.pop() {
            match p {
                Pat::Bind(s) => {
                    let t = self.slot_ty(*s);
                    if self.m.counted(&t) {
                        let v = self.load(t, &format!("%s{s}"))?;
                        self.retain(&v)?;
                        self.own_slot(*s);
                    }
                }
                Pat::Tuple(ps) => todo.extend(ps),
                Pat::Ctor { fields, .. } => todo.extend(fields.iter().map(|(_, p)| p)),
                Pat::Is { pat, .. } | Pat::Traced { pat, .. } => todo.push(pat),
                Pat::Wild
                | Pat::Int(_)
                | Pat::Str(_)
                | Pat::Bool(_)
                | Pat::Range { .. }
                | Pat::Chars { .. }
                | Pat::Unit
                | Pat::Unsupported { .. } => {}
            }
        }
        Ok(())
    }

    /// Makes the innermost scope own what `pat` bound of the owned value at
    /// `p`: the whole, or, when the program can see its release, the named
    /// parts alone, since the rest goes at once (SH-3).
    fn own_matched(&mut self, pat: &Pat, p: String, t: &ValTy) -> R<()> {
        if agl_ir::own::releases_at_last_use(t, &self.m.prog.types) && !self.m.release_observable(t)
        {
            self.own_place(p, t.clone());
            return Ok(());
        }
        self.hold_binds(pat)?;
        self.release_at(&p, t)
    }

    /// Registers the owned value at `p` in the innermost scope.
    fn own_place(&mut self, p: String, t: ValTy) {
        if !self.m.counted(&t) {
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((p, t));
        }
    }

    /// Whether `v`, the value of `x`, is owned and counted: made by `x`
    /// rather than read from a place, so its consumer or a release takes it.
    fn made(&self, x: &Expr, v: &V) -> bool {
        !matches!(v.ty, ValTy::Never) && !list::reads_place(x) && self.m.counted(&v.ty)
    }

    /// Holds owned `v` while later siblings are evaluated (a pending
    /// temporary): spilled and registered in the innermost scope, so an
    /// exit meanwhile releases it. `None` when `v` holds no count.
    fn hold(&mut self, v: &V) -> R<Option<Held>> {
        if !self.m.counted(&v.ty) || matches!(v.ty, ValTy::Never) {
            return Ok(None);
        }
        let l = self.lty(&v.ty)?;
        let p = self.take(&l);
        self.line(&format!("store {l} {}, ptr {p}", v.op));
        self.own_place(p.clone(), v.ty.clone());
        self.temps.insert(p.clone());
        Ok(Some((p, l, v.ty.clone())))
    }

    /// Takes place `p` out of the scope that owns it, if one does.
    fn disown(&mut self, p: &str) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(i) = scope.iter().rposition(|(q, _)| q == p) {
                scope.remove(i);
                break;
            }
        }
    }

    /// Ends hold `h`: its consumer took the value, or with `release` it is
    /// released here (a borrow position's owned value).
    fn unhold(&mut self, h: Option<Held>, release: bool) -> R<()> {
        let Some((p, l, t)) = h else {
            return Ok(());
        };
        self.disown(&p);
        self.temps.remove(&p);
        if release {
            self.release_at(&p, &t)?;
        }
        self.give(l, p);
        Ok(())
    }

    /// Ends every hold in `held`, newest first, as [`Fn::unhold`] does.
    fn unhold_all(&mut self, held: Vec<Option<Held>>, release: bool) -> R<()> {
        for h in held.into_iter().rev() {
            self.unhold(h, release)?;
        }
        Ok(())
    }

    /// Releases, newest first, what the scopes from `from` on own,
    /// leaving them open: an exit past them.
    fn release_scopes(&mut self, from: usize) -> R<()> {
        let held: Vec<(String, ValTy)> = self
            .scopes
            .get(from..)
            .unwrap_or_default()
            .iter()
            .flatten()
            .cloned()
            .collect();
        self.release_places(&held)
    }

    /// Releases the places `held`, newest, the last, first.
    fn release_places(&mut self, held: &[(String, ValTy)]) -> R<()> {
        for (p, t) in held.iter().rev() {
            self.release_at(p, t)?;
            if self.naive_slots.contains(p) {
                self.zero_at(p, t)?;
            }
        }
        Ok(())
    }

    /// Releases the counts the loops from `from` on hold, leaving them
    /// open: an exit past them (design 714).
    fn release_loops(&mut self, from: usize) -> R<()> {
        let open = self.loops.get(from..).unwrap_or_default();
        let counts: Vec<V> = open.iter().filter_map(|l| l.count.clone()).collect();
        for c in &counts {
            self.release(c)?;
        }
        Ok(())
    }

    /// A normal exit past the blocks from `from` on (DOC-SPEC 10, "Defer";
    /// design 712): emits the calls they deferred, innermost block first,
    /// newest first, each evaluated here (RS-17), then `end`, which emits
    /// the releases and the jump of the exit itself. `v`, the exit's owned
    /// value, is held while the calls run, so a deferred `?` that fails,
    /// which leaves as any `?` does and skips the calls not yet run,
    /// releases it.
    ///
    /// A block lets go of what it holds after its own calls and before
    /// those of the blocks outside it (TK-10, BK-29). So what block `j` has
    /// inside it is released before its calls, and while they and `end` are
    /// emitted `defers`, `scopes` and `loops` are cut to what is still
    /// open. A landing pad there, or a call that leaves (ST-14), then
    /// releases nothing twice; and such a call runs only the calls of the
    /// blocks outside `j`, and counts its `break n` from the `defer`
    /// (design 763).
    fn leave(&mut self, v: &V, from: usize, end: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        let left = self.defers.get(from..).unwrap_or_default();
        if left.iter().all(|b| b.calls.is_empty()) || matches!(v.ty, ValTy::Never) {
            return end(self);
        }
        if self.walks >= MAX_DEFER_NESTING {
            // Placed at the innermost expression with a location: the
            // exit inside the deferred call that leaves.
            return no("deferred calls that leave, nested this deep", None);
        }
        let held = self.hold(v)?;
        if let Some((p, ..)) = &held {
            // Owned by the scope of each block in turn instead.
            self.disown(p);
        }
        let open = (self.scopes.clone(), self.loops.clone(), self.defers.clone());
        self.walks += 1;
        let r = self.deferred_blocks(held.as_ref(), from);
        self.walks -= 1;
        r?;
        end(self)?;
        (self.scopes, self.loops, self.defers) = open;
        self.unhold(held, false)
    }

    /// The walk of [`Fn::leave`] over the blocks from `from` on, which
    /// leaves `defers`, `scopes` and `loops` cut.
    fn deferred_blocks(&mut self, held: Option<&Held>, from: usize) -> R<()> {
        for j in (from..self.defers.len()).rev() {
            let Some(b) = self.defers.get(j).filter(|b| !b.calls.is_empty()) else {
                continue;
            };
            let b = b.clone();
            self.defers.truncate(j);
            self.release_scopes(b.scopes)?;
            self.scopes.truncate(b.scopes);
            self.release_loops(b.loops)?;
            self.loops.truncate(b.loops);
            self.release_temps()?;
            if let Some((p, _, t)) = held {
                self.own_place(p.clone(), t.clone());
            }
            let on = self.deferred_calls(&b.calls)?;
            if let Some((p, ..)) = held {
                self.disown(p);
            }
            if !on {
                // The calls after one that never returns are unreachable.
                break;
            }
        }
        Ok(())
    }

    /// Releases the temporaries of the statement an exit leaves half done,
    /// taking them out of the innermost scope.
    fn release_temps(&mut self) -> R<()> {
        let scope = self.scopes.pop().unwrap_or_default();
        let (temps, kept): (Vec<_>, Vec<_>) = scope
            .into_iter()
            .partition(|(p, _)| self.temps.contains(p) || self.naive.contains(p));
        self.scopes.push(kept);
        self.release_places(&temps)
    }

    /// Emits `calls`, newest first; false once one never returns.
    fn deferred_calls(&mut self, calls: &[Rc<Expr>]) -> R<bool> {
        for c in calls.iter().rev() {
            let d = self.expr(c, None)?;
            if matches!(d.ty, ValTy::Never) {
                return Ok(false);
            }
            if !list::reads_place(c) {
                self.release(&d)?;
            }
        }
        Ok(true)
    }

    /// Stores the zero value of `t` at `p`.
    fn zero_at(&mut self, p: &str, t: &ValTy) -> R<()> {
        let l = self.lty(t)?;
        let z = if l == "ptr" {
            "null"
        } else {
            "zeroinitializer"
        };
        self.line(&format!("store {l} {z}, ptr {p}"));
        Ok(())
    }

    /// Closes the innermost scope, releasing what it owns.
    fn close_scope(&mut self) -> R<()> {
        let last = self.scopes.len().saturating_sub(1);
        self.release_scopes(last)?;
        self.drop_scope();
        Ok(())
    }

    /// Ends the innermost scope, what it owned released.
    fn drop_scope(&mut self) {
        if let Some(scope) = self.scopes.pop() {
            for (p, _) in scope {
                if let Some(s) = p.strip_prefix("%s").and_then(|n| n.parse().ok()) {
                    self.owned.remove(&s);
                }
            }
        }
    }

    fn lit(&mut self, s: &[u8]) -> V {
        V {
            op: self.m.string(s),
            ty: ValTy::Str,
        }
    }

    /// `v` stored in a fresh slot of the entry block; the pointer.
    fn spill(&mut self, v: &V) -> R<String> {
        let l = self.lty(&v.ty)?;
        let p = self.alloca(&l);
        self.line(&format!("store {l} {}, ptr {p}", v.op));
        Ok(p)
    }

    fn load(&mut self, ty: ValTy, p: &str) -> R<V> {
        let l = self.lty(&ty)?;
        let t = self.t();
        self.line(&format!("{t} = load {l}, ptr {p}"));
        Ok(V { op: t, ty })
    }

    fn load_slot(&mut self, s: u32, t: &ValTy) -> R<V> {
        if matches!(t, ValTy::Other(_)) {
            return no(
                format!("a value of type `{}`", self.m.show_ty(t)),
                Some(self.f.loc),
            );
        }
        self.load(t.clone(), &format!("%s{s}"))
    }

    /// `a` then `b` in a new string; takes both, which are owned.
    fn concat(&mut self, a: &V, b: &V) -> R<V> {
        let (pa, pb) = (self.take("%str"), self.take("%str"));
        self.line(&format!("store %str {}, ptr {pa}", a.op));
        self.line(&format!("store %str {}, ptr {pb}", b.op));
        let out = self.text_call("agl_rt_concat", &format!("ptr {pa}, ptr {pb}"), ValTy::Str)?;
        self.release_at(&pa, &ValTy::Str)?;
        self.release_at(&pb, &ValTy::Str)?;
        self.give("%str".into(), pa);
        self.give("%str".into(), pb);
        Ok(out)
    }

    /// An `f` literal: its parts evaluated in order, then joined in one new
    /// buffer (BK-154). One part alone is its own text when that is made for
    /// it or static (CH-9); of a `String` it is a copy, a buffer of its own
    /// (DOC-SPEC 10, Copies), so that a short view does not keep its long
    /// source.
    fn format(&mut self, parts: &[Expr]) -> R<V> {
        let n = parts.len();
        if n == 0 {
            return Ok(self.lit(b""));
        }
        let l = format!("[{n} x %str]");
        let array = self.take(&l);
        let mut held = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            let (s, of) = match p {
                Expr::Str(s) => (self.lit(s.as_bytes()), TextOf::Place),
                Expr::Show(x) => self.shown(x, None)?,
                _ => self.shown(p, Some(&ValTy::Str))?,
            };
            if n == 1 && of == TextOf::New {
                self.give(l, array);
                return Ok(s);
            }
            // In the entry block, as a cleanup pad reads it.
            let at = self.t();
            let _ = writeln!(
                self.allocas,
                "  {at} = getelementptr {l}, ptr {array}, i32 0, i32 {i}"
            );
            self.line(&format!("store %str {}, ptr {at}", s.op));
            if of != TextOf::Place {
                // Pending while the later parts run, as in [`Fn::hold`].
                self.own_place(at.clone(), ValTy::Str);
                self.temps.insert(at.clone());
                held.push(at);
            }
        }
        let args = format!("ptr {array}, i64 {n}");
        let out = self.text_call("agl_rt_str_parts", &args, ValTy::Str)?;
        for at in held.iter().rev() {
            self.disown(at);
            self.temps.remove(at);
            self.release_at(at, &ValTy::Str)?;
        }
        self.give(l, array);
        Ok(out)
    }

    /// The built-in `Show` text of `x`, evaluated for a value of type `want`,
    /// and whose it is.
    fn shown(&mut self, x: &Expr, want: Option<&ValTy>) -> R<(V, TextOf)> {
        let v = self.expr(x, want)?;
        let made = self.made(x, &v);
        if v.ty == ValTy::Str {
            return Ok((v, if made { TextOf::Made } else { TextOf::Place }));
        }
        let new = matches!(
            v.ty,
            ValTy::Char
                | ValTy::Int(_)
                | ValTy::Float(_)
                | ValTy::Bool
                | ValTy::Unit
                | ValTy::Duration
        );
        let s = self.show(&v, None)?;
        if made {
            self.release(&v)?;
        }
        Ok((s, if new { TextOf::New } else { TextOf::Made }))
    }

    /// `Show` text of an `Int`, `Bool` or `String`, owned; `v` is read.
    fn show(&mut self, v: &V, loc: Option<Loc>) -> R<V> {
        match &v.ty {
            ValTy::Str => {
                self.retain(v)?;
                Ok(v.clone())
            }
            ValTy::Int(i) => {
                let w = self.widen64(v, *i)?;
                let u = i32::from(*i == IntTy::UInt64);
                self.text_call("agl_rt_show_int", &format!("i64 {w}, i32 {u}"), ValTy::Str)
            }
            ValTy::Char => self.text_call("agl_rt_show_char", &format!("i32 {}", v.op), ValTy::Str),
            ValTy::Duration => {
                let a = format!("i64 {}, i32 0", v.op);
                self.text_call("agl_rt_show_duration", &a, ValTy::Str)
            }
            ValTy::Bool => {
                let (t, f) = (self.lit(b"true"), self.lit(b"false"));
                let r = self.t();
                self.line(&format!(
                    "{r} = select i1 {}, %str {}, %str {}",
                    v.op, t.op, f.op
                ));
                Ok(V {
                    op: r,
                    ty: ValTy::Str,
                })
            }
            ValTy::Unit => Ok(self.lit(b"()")),
            ValTy::Float(t) => {
                let t = *t;
                self.float_text(v, t, false)
            }
            ValTy::Union(ms) => {
                let ms = ms.clone();
                let l = self.lty(&v.ty)?;
                let p = self.spill(v)?;
                let tag = self.t();
                self.line(&format!("{tag} = load i32, ptr {p}"));
                let out = self.alloca("%str");
                let end = self.label("shown");
                let pay = self.t();
                self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                for (i, m) in ms.iter().enumerate() {
                    let (this, next) = (self.label("member"), self.label("other"));
                    let is = self.t();
                    self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
                    self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
                    self.start(&this);
                    let mv = self.load(m.clone(), &pay)?;
                    let s = self.show(&mv, loc)?;
                    self.line(&format!("store %str {}, ptr {out}", s.op));
                    self.br(&end);
                    self.start(&next);
                }
                self.line("unreachable");
                self.start(&end);
                self.load(ValTy::Str, &out)
            }
            ValTy::Named { ty, .. } => {
                // `Cancelled` shows as `cancelled` (decision SM-6), as
                // `agl run`'s `show_text` has it.
                if *ty == self.m.prog.prelude.cancelled {
                    return Ok(self.lit(b"cancelled"));
                }
                // Any other sum whose variants carry nothing shows its
                // variant's name, as its `string.debug` text does.
                let info = self.m.type_info(*ty)?;
                let std = self.m.prog.std_types.iter().any(|(_, id)| id == ty);
                let Shape::Sum(vs) = &info.shape else {
                    // A std record (`json.Error`) shows as its
                    // `string.debug` text too (SM-6).
                    if std && matches!(info.shape, Shape::Record(_)) {
                        return self.render(v);
                    }
                    return no(format!("`Show` of `{}`", info.name), loc);
                };
                if vs.iter().any(|v| !v.fields.is_empty()) {
                    // A std error type shows as its `string.debug` text,
                    // cut as `agl run` cuts it (decision SM-6).
                    if std {
                        return self.render(v);
                    }
                    return no(format!("`Show` of `{}`", info.name), loc);
                }
                let names: Vec<String> = vs.iter().map(|v| v.name.clone()).collect();
                let p = self.spill(v)?;
                let tag = self.t();
                self.line(&format!("{tag} = load i32, ptr {p}"));
                let mut acc = self.lit(b"");
                for (i, n) in names.iter().enumerate() {
                    let s = self.lit(n.as_bytes());
                    let is = self.t();
                    self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
                    let r = self.t();
                    self.line(&format!(
                        "{r} = select i1 {is}, %str {}, %str {}",
                        s.op, acc.op
                    ));
                    acc = V {
                        op: r,
                        ty: ValTy::Str,
                    };
                }
                Ok(acc)
            }
            other => no(format!("`Show` of `{}`", self.m.show_ty(other)), loc),
        }
    }

    /// A value as `agl run` prints it in a contract report, cut as it
    /// cuts one value: a call of its type's printer, then `agl_rt_cap`.
    fn render(&mut self, v: &V) -> R<V> {
        let s = self.printed(v)?;
        let p = self.take("%str");
        self.line(&format!("store %str {}, ptr {p}", s.op));
        let out = self.text_call("agl_rt_cap", &format!("ptr {p}"), ValTy::Str)?;
        self.release_at(&p, &ValTy::Str)?;
        self.give("%str".into(), p);
        Ok(out)
    }

    /// `v` printed by its type's printer, `@r<k>`, uncut.
    fn printed(&mut self, v: &V) -> R<V> {
        let k = self.m.printer(&v.ty, self.id);
        let l = self.lty(&v.ty)?;
        let r = self.t();
        self.line(&format!("{r} = call %str @r{k}({l} {})", v.op));
        Ok(V {
            op: r,
            ty: ValTy::Str,
        })
    }

    /// The body of a printer: `v` in literal syntax, as `agl run`'s
    /// report writes it (`string.debug`, decision SR-12): strings quoted,
    /// `Name` for a variant with no fields, `Name(v)` for one field,
    /// `Name(f: v, …)` for more, `(a, b)` for a tuple, a union's member as
    /// itself.
    fn print(&mut self, v: &V) -> R<V> {
        let ty = v.ty.clone();
        match &ty {
            ValTy::Str => {
                let p = self.take("%str");
                self.line(&format!("store %str {}, ptr {p}", v.op));
                let out = self.text_call("agl_rt_quote", &format!("ptr {p}"), ValTy::Str)?;
                self.give("%str".into(), p);
                Ok(out)
            }
            ValTy::Int(_) | ValTy::Bool | ValTy::Unit => self.show(v, None),
            ValTy::Char => {
                self.text_call("agl_rt_quote_char", &format!("i32 {}", v.op), ValTy::Str)
            }
            // A test's own contract shows its `Test` parameter (design 866).
            ValTy::Test => Ok(self.lit(b"Test")),
            ValTy::Duration => {
                let a = format!("i64 {}, i32 1", v.op);
                self.text_call("agl_rt_show_duration", &a, ValTy::Str)
            }
            ValTy::Bytes => {
                let p = self.spill(v)?;
                self.text_call("agl_rt_bytes_debug", &format!("ptr {p}"), ValTy::Str)
            }
            ValTy::Float(t) => {
                let t = *t;
                self.float_text(v, t, true)
            }
            ValTy::Tuple(ts) => {
                let l = self.lty(&ty)?;
                let mut items = Vec::new();
                for (i, t) in ts.iter().enumerate() {
                    let x = self.t();
                    self.line(&format!("{x} = extractvalue {l} {}, {i}", v.op));
                    items.push(V {
                        op: x,
                        ty: t.clone(),
                    });
                }
                self.print_items("(", &[], &items)
            }
            ValTy::Union(ms) => {
                let l = self.lty(&ty)?;
                let p = self.spill(v)?;
                let pay = self.t();
                self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                let mut arms = Vec::new();
                for m in ms {
                    arms.push((m.clone(), pay.clone()));
                }
                self.print_cases(&p, arms.len(), |me, i| {
                    let Some((m, pay)) = arms.get(i).cloned() else {
                        return no("a union member past its last", None);
                    };
                    let mv = me.load(m, &pay)?;
                    me.printed(&mv)
                })
            }
            ValTy::Named { ty: decl, .. } => {
                if let Some(ts) = self.m.slots(&ty) {
                    return self.print_slots(v, &ts);
                }
                if let Some(ts) = self.m.deque(&ty) {
                    return self.print_deque(v, &ts);
                }
                if let Some(item) = self.m.heap(&ty) {
                    return self.print_heap(v, item);
                }
                if let Some(ts) = self.m.lru(&ty) {
                    return self.print_lru(v, &ts);
                }
                if let Some(tree) = self.m.sorted(&ty) {
                    return self.print_sorted(v, tree);
                }
                let info = self.m.type_info(*decl)?;
                match &info.shape {
                    _ if info.is_capability() => {
                        Ok(self.lit(format!("<{}>", info.name).as_bytes()))
                    }
                    Shape::Record(_) | Shape::Newtype => {
                        let Some(names) = record_names(info) else {
                            return no(format!("the fields of `{}`", info.name), None);
                        };
                        let fs = self.m.fields(&ty, None)?;
                        let mut items = Vec::new();
                        for (i, ft) in fs.iter().enumerate() {
                            items.push(self.field_of(v, i, ft, *decl)?);
                        }
                        self.print_items(&info.name, &names, &items)
                    }
                    Shape::Sum(vs) => {
                        let l = self.lty(&ty)?;
                        let p = self.spill(v)?;
                        let decl = *decl;
                        self.print_cases(&p, vs.len(), |me, i| {
                            let Some(variant) = vs.get(i) else {
                                return no("a variant past the last", None);
                            };
                            let fs = me.m.fields(&ty, Some(i))?;
                            let sl = me.m.strukt(&fs, Some(decl), 0)?.0;
                            let pay = me.t();
                            me.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                            let mut items = Vec::new();
                            for (j, ft) in fs.iter().enumerate() {
                                let fp = me.t();
                                me.line(&format!(
                                    "{fp} = getelementptr {sl}, ptr {pay}, i32 0, i32 {j}"
                                ));
                                let at = if me.m.boxed(decl, ft) {
                                    me.unbox(&fp)
                                } else {
                                    fp
                                };
                                items.push(me.load(ft.clone(), &at)?);
                            }
                            me.print_items(&variant.name, &variant.fields, &items)
                        })
                    }
                    Shape::Foreign { .. } => {
                        no(format!("a contract report showing `{}`", info.name), None)
                    }
                }
            }
            ValTy::Map(..) => self.print_table(v, b"Map.from(["),
            ValTy::Set(_) => self.print_table(v, b"Set.from(["),
            ValTy::List(e) => {
                let e = (**e).clone();
                let out = self.alloca("%str");
                let open = self.lit(b"[");
                self.line(&format!("store %str {}, ptr {out}", open.op));
                let (none, comma) = (self.lit(b""), self.lit(b", "));
                self.each(&v.op, &e, None, |me, x, i, _| {
                    let first = me.t();
                    me.line(&format!("{first} = icmp eq i64 {i}, 0"));
                    let sep = me.t();
                    me.line(&format!(
                        "{sep} = select i1 {first}, %str {}, %str {}",
                        none.op, comma.op
                    ));
                    let acc = me.load(ValTy::Str, &out)?;
                    let sep = V {
                        op: sep,
                        ty: ValTy::Str,
                    };
                    let acc = me.concat(&acc, &sep)?;
                    let s = me.printed(&x)?;
                    let acc = me.concat(&acc, &s)?;
                    me.line(&format!("store %str {}, ptr {out}", acc.op));
                    Ok(())
                })?;
                let acc = self.load(ValTy::Str, &out)?;
                let close = self.lit(b"]");
                self.concat(&acc, &close)
            }
            // A function value shows no more than that it is one.
            ValTy::Fn(..) => Ok(self.lit(b"<fn>")),
            ValTy::Instant => {
                let a = format!("i64 {}", v.op);
                self.text_call("agl_rt_debug_instant", &a, ValTy::Str)
            }
            ValTy::Seeded => {
                let a = format!("i64 {}", v.op);
                self.text_call("agl_rt_debug_seeded", &a, ValTy::Str)
            }
            other => no(
                format!("a contract report showing `{}`", self.m.show_ty(other)),
                None,
            ),
        }
    }

    /// The tree `v` of entry type `e` as `agl run` prints it:
    /// `open`, its entries as a list, `)` (SR-12).
    fn print_tree(&mut self, v: &V, e: ValTy, open: &[u8]) -> R<V> {
        let size = self.esize(&e)?;
        let l = self.t();
        self.line(&format!(
            "{l} = call ptr @agl_rt_tree_list(ptr {}, i64 0, i64 {size}, ptr null)",
            v.op
        ));
        self.print_from(&l, e, open)
    }

    /// `open`, the list `l` of `e`, `)`; frees the list. Its elements are
    /// bit copies another value still owns, so the buffer alone goes.
    fn print_from(&mut self, l: &str, e: ValTy, open: &[u8]) -> R<V> {
        let items = self.printed(&V {
            op: l.to_string(),
            ty: ValTy::List(Box::new(e)),
        })?;
        self.line(&format!("call void @agl_rt_release(ptr {l}, ptr null)"));
        let open = self.lit(open);
        let s = self.concat(&open, &items)?;
        let close = self.lit(b")");
        self.concat(&s, &close)
    }

    /// `name`, then `items` in parentheses when there are any (always
    /// for a tuple, whose `name` is `(`), each after its field name when
    /// there are two or more.
    fn print_items(&mut self, name: &str, names: &[String], items: &[V]) -> R<V> {
        let tuple = name == "(";
        if items.is_empty() && !tuple {
            return Ok(self.lit(name.as_bytes()));
        }
        let head = if tuple {
            "(".to_string()
        } else {
            format!("{name}(")
        };
        let mut out = self.lit(head.as_bytes());
        for (i, x) in items.iter().enumerate() {
            let sep = if i == 0 { "" } else { ", " };
            let label = match names.get(i) {
                Some(n) if items.len() > 1 => format!("{sep}{n}: "),
                _ => sep.to_string(),
            };
            if !label.is_empty() {
                let l = self.lit(label.as_bytes());
                out = self.concat(&out, &l)?;
            }
            let s = self.printed(x)?;
            out = self.concat(&out, &s)?;
        }
        let close = self.lit(b")");
        self.concat(&out, &close)
    }

    /// The text of the case the tag at `p` selects, of `n`: `case(i)`
    /// emits case `i`'s text.
    fn print_cases(
        &mut self,
        p: &str,
        n: usize,
        mut case: impl FnMut(&mut Self, usize) -> R<V>,
    ) -> R<V> {
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {p}"));
        let out = self.alloca("%str");
        let end = self.label("printed");
        for i in 0..n {
            let (this, next) = (self.label("case"), self.label("other"));
            let is = self.t();
            self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
            self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
            self.start(&this);
            let s = case(self, i)?;
            self.line(&format!("store %str {}, ptr {out}", s.op));
            self.br(&end);
            self.start(&next);
        }
        self.line("unreachable");
        self.start(&end);
        self.load(ValTy::Str, &out)
    }

    /// Field `i` (type `ft`) of record value `v` of declaration `decl`.
    fn field_of(&mut self, v: &V, i: usize, ft: &ValTy, decl: TypeId) -> R<V> {
        let l = self.lty(&v.ty)?;
        let t = self.t();
        self.line(&format!("{t} = extractvalue {l} {}, {i}", v.op));
        if self.m.boxed(decl, ft) {
            let pay = self.t();
            self.line(&format!("{pay} = getelementptr i8, ptr {t}, i64 8"));
            return self.load(ft.clone(), &pay);
        }
        Ok(V {
            op: t,
            ty: ft.clone(),
        })
    }

    fn widen64(&mut self, v: &V, i: IntTy) -> R<String> {
        if bits(i) == 64 {
            return Ok(v.op.clone());
        }
        let t = self.t();
        let how = if signed(i) { "sext" } else { "zext" };
        self.line(&format!("{t} = {how} i{} {} to i64", bits(i), v.op));
        Ok(t)
    }

    /// Traps `kind` with `msg` at `loc`.
    fn trap(&mut self, kind: &str, msg: &str, loc: Loc) -> R<()> {
        let at = self.site(loc);
        self.trap_at(kind, msg, &at)
    }

    /// The run-time site of `loc`, an `i32` operand: its location index,
    /// or for [`Loc::DYNAMIC`] in a thunk the site it was called at.
    fn site(&mut self, loc: Loc) -> String {
        match &self.dynamic {
            Some(s) if loc == Loc::DYNAMIC => s.clone(),
            _ => self.m.loc(loc).to_string(),
        }
    }

    /// The return-trace site of kind `kind` at `loc`, an `i32` operand:
    /// `site * SITE_KINDS + kind`, as [`Fn::site`] gives the site.
    fn trace_site(&mut self, loc: Loc, kind: usize) -> String {
        match self.dynamic.clone() {
            Some(s) if loc == Loc::DYNAMIC => {
                let m = self.t();
                self.line(&format!("{m} = mul i32 {s}, {SITE_KINDS}"));
                let a = self.t();
                self.line(&format!("{a} = add i32 {m}, {kind}"));
                a
            }
            _ => self.m.loc(loc).trace(kind).to_string(),
        }
    }

    /// As [`Fn::trap`], with the site an `i32` operand.
    fn trap_at(&mut self, kind: &str, msg: &str, at: &str) -> R<()> {
        let k = self.m.cstr(kind);
        let s = self.m.cstr(msg);
        self.line(&format!(
            "call void @agl_rt_trap_c(ptr {k}, ptr {s}, i32 {at})"
        ));
        self.raise()
    }

    /// Branches on `bad`: true traps `Overflow` for type `i` at `loc`.
    fn overflow_if(&mut self, bad: &str, i: IntTy, loc: Loc) -> R<()> {
        let (t, ok) = (self.label("ovf"), self.label("fits"));
        self.line(&format!("br i1 {bad}, label %{t}, label %{ok}"));
        self.start(&t);
        self.trap(
            "Overflow",
            &format!("the result does not fit `{}`", i.name()),
            loc,
        )?;
        self.start(&ok);
        Ok(())
    }

    /// Throws the trap the runtime just reported out of this frame (design
    /// 712); the block ends.
    fn raise(&mut self) -> R<()> {
        self.call_eh(None, "void @agl_raise()", &[])?;
        self.line("unreachable");
        Ok(())
    }

    /// Opens the frame of a call at `at` (an `i32` operand). Gives the depth
    /// before it and whether the call is past the `calls` limit instead: then
    /// no frame is open and the runtime has reported the trap.
    fn open_frame(&mut self, at: &str) -> (String, String) {
        let (depth, deep) = (self.t(), self.t());
        self.line(&format!("{depth} = call i64 @agl_depth()"));
        self.line(&format!(
            "{deep} = call i1 @agl_push(i64 {depth}, i32 {at})"
        ));
        (depth, deep)
    }

    /// Opens the frame of a call at `at` (an `i32` operand); past the call
    /// limit the runtime reports the trap and this frame raises it. Gives
    /// the depth before it, for [`Fn::pop`].
    fn push(&mut self, at: &str) -> R<String> {
        self.push_or(at, None)
    }

    /// As [`Fn::push`], with the line `undo` emitted before the raise.
    fn push_or(&mut self, at: &str, undo: Option<&str>) -> R<String> {
        let (depth, deep) = self.open_frame(at);
        let (raise, go) = (self.label("deep"), self.label("pushed"));
        self.line(&format!("br i1 {deep}, label %{raise}, label %{go}"));
        self.start(&raise);
        if let Some(l) = undo {
            self.line(l);
        }
        self.raise()?;
        self.start(&go);
        Ok(depth)
    }

    /// Closes the frame the running function was called in, which its caller
    /// opened. Gives the depth that [`Fn::pop`] opens it again at: the
    /// call between the two is made at the same site.
    fn yield_frame(&mut self) -> String {
        let (depth, below) = (self.t(), self.t());
        self.line(&format!("{depth} = call i64 @agl_depth()"));
        self.line(&format!("{below} = sub i64 {depth}, 1"));
        self.pop(&below);
        depth
    }

    /// Closes the frame [`Fn::push`] opened at `depth`, where the call has
    /// returned. A landing pad calls `@agl_rt_pop`, as `-O0` may hand it a
    /// stale register ([`Fn::save_depth`]).
    fn pop(&mut self, depth: &str) {
        self.line(&format!("call void @agl_pop(i64 {depth})"));
    }

    /// In a cleanup pad: releases what a trap unwinding from here leaves,
    /// as [`Fn::call_eh`]'s pads do.
    fn release_frame(&mut self) -> R<()> {
        let places: Vec<(String, ValTy)> = self
            .scopes
            .iter()
            .flatten()
            .chain(&self.transient)
            .cloned()
            .collect();
        let counts: Vec<V> = self.loops.iter().filter_map(|l| l.count.clone()).collect();
        for (p, t) in places.iter().rev() {
            self.release_at(p, t)?;
        }
        for c in &counts {
            self.release(c)?;
        }
        Ok(())
    }

    /// Emits `call {call}`, its result named `lhs`. A trap through it
    /// unwinds this frame, so when the frame holds counted values it is an
    /// `invoke` whose cleanup pad releases what a `?` exit from here would,
    /// less the places in `given`, whose values the callee took.
    fn call_eh(&mut self, lhs: Option<&str>, call: &str, given: &[String]) -> R<()> {
        self.call_marking(lhs, call, given, &[])
    }

    /// As [`Fn::call_eh`], for a call that writes the places `written`: a
    /// trap through it marks those under a marked box before the frame's
    /// releases, as [`Fn::mark_places`] does after a return (GT-7), since a
    /// `Locked` cell may hold them. Its pad is this call's alone.
    fn call_marking(
        &mut self,
        lhs: Option<&str>,
        call: &str,
        given: &[String],
        written: &[Written],
    ) -> R<()> {
        let places: Vec<(String, ValTy)> = self
            .scopes
            .iter()
            .flatten()
            .chain(&self.transient)
            .filter(|(p, _)| !given.contains(p))
            .cloned()
            .collect();
        let counts: Vec<V> = self.loops.iter().filter_map(|l| l.count.clone()).collect();
        let assign = lhs.map(|r| format!("{r} = ")).unwrap_or_default();
        // Each place a trap marks, by its last box, both in memory for the
        // pad, as `save_depth`'s value is.
        let mut marks = Vec::new();
        for w in written {
            if let Some((b, at, t)) = w.marked(self.m) {
                let (bs, ats) = (self.take("ptr"), self.take("ptr"));
                self.line(&format!("store volatile ptr {b}, ptr {bs}"));
                self.line(&format!("store volatile ptr {at}, ptr {ats}"));
                marks.push((format!("mark {at}"), bs, ats, t.clone()));
            }
        }
        if places.is_empty() && counts.is_empty() && marks.is_empty() {
            self.line(&format!("{assign}call {call}"));
            return Ok(());
        }
        // A hold slot is reused for values of other types, so the key
        // names each place's type: a pad drops what the place holds now.
        let key = places
            .iter()
            .map(|(p, t)| format!("{p}:{t:?}"))
            .chain(counts.iter().map(|c| c.op.clone()))
            .chain(marks.iter().map(|(k, ..)| k.clone()))
            .collect::<Vec<_>>()
            .join(",");
        let (pad, new) = match self.pads.get(&key) {
            Some(p) => (p.clone(), false),
            None => (self.label("unwind"), true),
        };
        let ok = self.label("ret");
        self.line(&format!(
            "{assign}invoke {call} to label %{ok} unwind label %{pad}"
        ));
        if new {
            self.pads.insert(key, pad.clone());
            self.eh = true;
            self.start(&pad);
            let lp = self.t();
            self.line(&format!("{lp} = landingpad {{ ptr, i32 }} cleanup"));
            for (_, bs, ats, t) in &marks {
                let (b, at) = (self.t(), self.t());
                self.line(&format!("{b} = load volatile ptr, ptr {bs}"));
                self.line(&format!("{at} = load volatile ptr, ptr {ats}"));
                self.mark_into(&b, &at, t);
            }
            for (p, t) in places.iter().rev() {
                self.release_at(p, t)?;
            }
            for c in &counts {
                self.release(c)?;
            }
            self.line(&format!("resume {{ ptr, i32 }} {lp}"));
        }
        for (_, bs, ats, _) in marks {
            self.give("ptr".into(), bs);
            self.give("ptr".into(), ats);
        }
        self.start(&ok);
        Ok(())
    }

    /// After a member ordered by a package `cmp`, which the runtime calls
    /// through a thunk that catches a trap and notes it pending: raises
    /// that trap again here, `v`, the member's owned result, released
    /// first (design 712).
    fn reraise(&mut self, v: V, ord: Option<agl_ir::OrdBy>) -> R<V> {
        if !matches!(ord, Some(agl_ir::OrdBy::Func(_))) || matches!(v.ty, ValTy::Never) {
            return Ok(v);
        }
        let p = self.t();
        self.line(&format!("{p} = call i1 @agl_rt_pending()"));
        let (bad, ok) = (self.label("pending"), self.label("settled"));
        self.line(&format!("br i1 {p}, label %{bad}, label %{ok}"));
        self.start(&bad);
        if self.m.counted(&v.ty) {
            self.release(&v)?;
        }
        self.raise()?;
        self.start(&ok);
        Ok(v)
    }

    /// Emits `f` with the value of type `t` at place `p`, which only the
    /// code `f` emits owns (a list being built, a cursor), released by a
    /// trap unwinding from inside it. The normal paths release it
    /// themselves.
    pub(super) fn guarded<T>(
        &mut self,
        p: &str,
        t: &ValTy,
        f: impl FnOnce(&mut Self) -> R<T>,
    ) -> R<T> {
        if !self.m.counted(t) {
            return f(self);
        }
        self.transient.push((p.to_string(), t.clone()));
        let r = f(self);
        self.transient.pop();
        r
    }

    /// The attributes of this function's `define`: with the personality
    /// once it has a landing pad.
    fn attrs(&self) -> &'static str {
        if self.eh {
            "#0 personality ptr @agl_rt_personality"
        } else {
            "#0"
        }
    }

    /// `v` as type `want`: a member put in its union, or a union widened
    /// to one holding each of its members.
    fn coerce(&mut self, v: V, want: &ValTy, loc: Option<Loc>) -> R<V> {
        if v.ty == *want || matches!(v.ty, ValTy::Never) {
            return Ok(v);
        }
        if let ValTy::Union(ms) = want
            && let Some(ix) = self.m.member_of(ms, &v.ty, loc)?
        {
            let ul = self.lty(want)?;
            let p = self.take(&ul);
            self.line(&format!("store i32 {ix}, ptr {p}"));
            let vl = self.lty(&v.ty)?;
            let pay = self.t();
            self.line(&format!(
                "{pay} = getelementptr {ul}, ptr {p}, i32 0, i32 1"
            ));
            self.line(&format!("store {vl} {}, ptr {pay}", v.op));
            let out = self.load(want.clone(), &p)?;
            self.give(ul, p);
            return Ok(out);
        }
        if let (ValTy::Union(from), ValTy::Union(to)) = (&v.ty, want) {
            let mut map = Vec::new();
            for m in from {
                match self.m.member_of(to, m, loc)? {
                    Some(ix) => map.push(ix),
                    None => break,
                }
            }
            if map.len() == from.len() {
                return self.widen_union(v, want, &map);
            }
        }
        let result = self.m.prog.prelude.result;
        if let (ValTy::Named { ty: a, args: from }, ValTy::Named { ty: b, args: to }) =
            (&v.ty, want)
            && (*a, *b) == (result, result)
            && from.first() == to.first()
            && let (Some(fe), Some(te)) = (from.get(1), to.get(1))
            && !self.m.boxed(result, fe)
            && !self.m.boxed(result, te)
        {
            let te = te.clone();
            return self.widen_result(v, want, &te, loc);
        }
        no(
            format!(
                "a value of type `{}` where `{}` is expected",
                self.m.show_ty(&v.ty),
                self.m.show_ty(want)
            ),
            loc,
        )
    }

    /// `Result` `v` as `want`, the same `Result` but for an error type
    /// `err` that `v`'s error coerces to: a move, its return trace kept
    /// and no site pushed.
    fn widen_result(&mut self, v: V, want: &ValTy, err: &ValTy, loc: Option<Loc>) -> R<V> {
        let (fl, wl) = (self.lty(&v.ty)?, self.lty(want)?);
        let src = self.spill(&v)?;
        let dst = self.alloca(&wl);
        let tag = self.tag(&v)?;
        let isok = self.t();
        self.line(&format!("{isok} = icmp eq i32 {tag}, 0"));
        let (ok, bad, end) = (self.label("wok"), self.label("werr"), self.label("wend"));
        self.line(&format!("br i1 {isok}, label %{ok}, label %{bad}"));
        self.start(&ok);
        let okt = self.m.fields(&v.ty, Some(0))?.first().cloned();
        if let Some(t) = &okt
            && self.m.boxed(self.m.prog.prelude.result, t)
        {
            // The box is as it was, and `v` may be borrowed: its pointer
            // moves, not what it holds.
            self.line(&format!("store i32 0, ptr {dst}"));
            let (sp, dp, b) = (self.t(), self.t(), self.t());
            self.line(&format!(
                "{sp} = getelementptr {fl}, ptr {src}, i32 0, i32 1"
            ));
            self.line(&format!(
                "{dp} = getelementptr {wl}, ptr {dst}, i32 0, i32 1"
            ));
            self.line(&format!("{b} = load ptr, ptr {sp}"));
            self.line(&format!("store ptr {b}, ptr {dp}"));
        } else {
            let okv = match okt {
                Some(ValTy::Unit) | None => V::unit(),
                Some(_) => self.payload(&v, 0)?,
            };
            let r = self.build(want, Some(0), &[okv])?;
            self.line(&format!("store {wl} {}, ptr {dst}", r.op));
        }
        self.br(&end);
        self.start(&bad);
        let e = self.payload(&v, 1)?;
        let e = self.coerce(e, err, loc)?;
        let r = self.build(want, Some(1), &[e])?;
        self.line(&format!("store {wl} {}, ptr {dst}", r.op));
        self.br(&end);
        self.start(&end);
        let (from, to, tr) = (self.t(), self.t(), self.t());
        self.line(&format!(
            "{from} = getelementptr {fl}, ptr {src}, i32 0, i32 2"
        ));
        self.line(&format!("{tr} = load %trace, ptr {from}"));
        self.line(&format!(
            "{to} = getelementptr {wl}, ptr {dst}, i32 0, i32 2"
        ));
        self.line(&format!("store %trace {tr}, ptr {to}"));
        self.load(want.clone(), &dst)
    }

    /// Union `v` as the wider union `want`: member `i` of `v` is member
    /// `map[i]` of `want`; the payload is copied as it is.
    fn widen_union(&mut self, v: V, want: &ValTy, map: &[usize]) -> R<V> {
        let (fl, ul) = (self.lty(&v.ty)?, self.lty(want)?);
        let words = self.m.layout(&v.ty, 0)?.1.saturating_sub(8) / 8;
        let src = self.take(&fl);
        self.line(&format!("store {fl} {}, ptr {src}", v.op));
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {src}"));
        let mut new = "0".to_string();
        for (i, to) in map.iter().enumerate() {
            let is = self.t();
            self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
            let pick = self.t();
            self.line(&format!("{pick} = select i1 {is}, i32 {to}, i32 {new}"));
            new = pick;
        }
        let dst = self.take(&ul);
        self.line(&format!("store i32 {new}, ptr {dst}"));
        let (sp, dp) = (self.t(), self.t());
        self.line(&format!(
            "{sp} = getelementptr {fl}, ptr {src}, i32 0, i32 1"
        ));
        self.line(&format!(
            "{dp} = getelementptr {ul}, ptr {dst}, i32 0, i32 1"
        ));
        let pay = self.t();
        self.line(&format!("{pay} = load [{words} x i64], ptr {sp}"));
        self.line(&format!("store [{words} x i64] {pay}, ptr {dp}"));
        let out = self.load(want.clone(), &dst)?;
        self.give(fl, src);
        self.give(ul, dst);
        Ok(out)
    }

    /// `e` emitted; a refusal that names no location gets `e`'s, else the
    /// innermost enclosing one's, else the function's.
    fn expr(&mut self, e: &Expr, want: Option<&ValTy>) -> R<V> {
        let outer = self.at;
        if let Some(l) = loc_of(e).filter(|l| *l != Loc::DYNAMIC) {
            self.at = Some(l);
        }
        let site = self.at.unwrap_or(self.f.loc);
        let outer_site = self.m.site.replace(site);
        self.depth += 1;
        let r = if self.depth > MAX_DEPTH {
            no("an expression nested this deep", None)
        } else {
            self.expr_inner(e, want)
        };
        self.depth -= 1;
        self.at = outer;
        self.m.site = outer_site;
        let v = r.map_err(|e| located(e, site))?;
        if self.m.opts.naive_counts
            && matches!(e, Expr::Local(_) | Expr::Field { .. })
            && list::reads_place(e)
            && self.m.counted(&v.ty)
        {
            // Naive counting: the read holds its own count until its
            // statement ends.
            // The slot starts zeroed: a statement may skip the read.
            self.retain(&v)?;
            let l = self.lty(&v.ty)?;
            let p = self.alloca(&l);
            let z = if l == "ptr" {
                "null"
            } else {
                "zeroinitializer"
            };
            let _ = writeln!(self.allocas, "  store {l} {z}, ptr {p}");
            // A loop condition reads again before its statement ends.
            self.release_at(&p, &v.ty)?;
            self.line(&format!("store {l} {}, ptr {p}", v.op));
            self.own_place(p.clone(), v.ty.clone());
            self.naive_slots.insert(p.clone());
            self.naive.push(p);
        }
        Ok(v)
    }

    /// `e` as a value: [`Fn::expr`], coerced to `want`.
    fn eval(&mut self, e: &Expr, want: Option<&ValTy>) -> R<V> {
        let want = want.filter(|w| !matches!(w, ValTy::Other(_)));
        let v = self.expr(e, want)?;
        match want {
            Some(w) => self.coerce(v, w, None),
            None => Ok(v),
        }
    }

    fn expr_inner(&mut self, e: &Expr, want: Option<&ValTy>) -> R<V> {
        match e {
            Expr::Unit => Ok(V::unit()),
            Expr::Bool(b) => Ok(V {
                op: if *b { "true" } else { "false" }.into(),
                ty: ValTy::Bool,
            }),
            Expr::Char(c) => Ok(V {
                op: u32::from(*c).to_string(),
                ty: ValTy::Char,
            }),
            Expr::Int(n, i) => Ok(V {
                op: n.to_string(),
                ty: ValTy::Int(*i),
            }),
            Expr::Str(s) => Ok(self.lit(s.as_bytes())),
            Expr::Float(f, t) => Ok(V {
                op: float::float_const(*f, *t),
                ty: ValTy::Float(*t),
            }),
            Expr::RefineOf {
                check: agl_ir::Refine::Int { low, high },
                value,
            } => {
                let v = self.expr(value, None)?;
                let ValTy::Int(it) = v.ty else {
                    return no("a refinement's `of` of no integer", None);
                };
                let (w, s) = (bits(it), signed(it));
                let mut ok = "true".to_string();
                for (bound, c) in [
                    (low, if s { "sge" } else { "uge" }),
                    (high, if s { "sle" } else { "ule" }),
                ] {
                    let Some(b) = bound else { continue };
                    let t = self.t();
                    self.line(&format!("{t} = icmp {c} i{w} {}, {b}", v.op));
                    let a = self.t();
                    self.line(&format!("{a} = and i1 {ok}, {t}"));
                    ok = a;
                }
                self.option(v.ty.clone(), &ok, &v)
            }
            Expr::RefineOf {
                check:
                    agl_ir::Refine::Float {
                        low,
                        high,
                        high_inclusive,
                    },
                value,
            } => {
                let v = self.expr(value, None)?;
                let ValTy::Float(ft) = v.ty else {
                    return no("a refinement's `of` of no float", None);
                };
                // A `Float32` widens exactly; its bounds are already
                // rounded (BK-89). The order is DOC-SPEC 4's: NaN sorts
                // above every number, so it passes a low bound (`uge`)
                // and fails any high one (`ole`/`olt`); `-0.0` is `0.0`.
                let d = match ft {
                    agl_ir::FloatTy::Float32 => {
                        let d = self.t();
                        self.line(&format!("{d} = fpext float {} to double", v.op));
                        d
                    }
                    agl_ir::FloatTy::Float => v.op.clone(),
                };
                let hc = if *high_inclusive { "ole" } else { "olt" };
                let mut ok = "true".to_string();
                for (bound, c) in [(low, "uge"), (high, hc)] {
                    let Some(b) = bound else { continue };
                    let k = float::float_const(*b, agl_ir::FloatTy::Float);
                    let t = self.t();
                    self.line(&format!("{t} = fcmp {c} double {d}, {k}"));
                    let a = self.t();
                    self.line(&format!("{a} = and i1 {ok}, {t}"));
                    ok = a;
                }
                self.option(v.ty.clone(), &ok, &v)
            }
            Expr::RefineOf {
                check: agl_ir::Refine::Len { low, high },
                value,
            } => {
                let v = self.expr(value, None)?;
                if matches!(v.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let v = self.own(value, v)?;
                // The length `len` counts: scalars of a `String`, bytes
                // of `Bytes`, items of a `List`, `Map` or `Set` (DOC-SPEC
                // 12).
                let n = match &v.ty {
                    ValTy::Str => {
                        let p = self.spill(&v)?;
                        let n = self.t();
                        self.line(&format!("{n} = call i64 @agl_rt_str_len(ptr {p})"));
                        n
                    }
                    ValTy::Bytes => {
                        let n = self.t();
                        self.line(&format!("{n} = extractvalue %str {}, 2", v.op));
                        n
                    }
                    ValTy::List(_) => self.list_len(&v.op),
                    ValTy::Map(..) | ValTy::Set(_) => {
                        let n = self.t();
                        self.line(&format!("{n} = call i64 @agl_rt_table_len(ptr {})", v.op));
                        n
                    }
                    _ => return no("a refinement's `of` of no length", None),
                };
                let mut ok = "true".to_string();
                for (bound, c) in [(low, "sge"), (high, "sle")] {
                    let Some(b) = bound else { continue };
                    let t = self.t();
                    self.line(&format!("{t} = icmp {c} i64 {n}, {b}"));
                    let a = self.t();
                    self.line(&format!("{a} = and i1 {ok}, {t}"));
                    ok = a;
                }
                // `Some` takes the value; `None` lets it go.
                let (drop, keep) = (self.label("lennot"), self.label("lenok"));
                self.line(&format!("br i1 {ok}, label %{keep}, label %{drop}"));
                self.start(&drop);
                self.release(&v)?;
                self.br(&keep);
                self.start(&keep);
                self.option(v.ty.clone(), &ok, &v)
            }
            Expr::Closure(id) => self.closure(*id),
            Expr::Func(id) => self.func_value(*id),
            Expr::StdFunc {
                op,
                stream,
                ty,
                loc,
                ord,
                codec,
                overflow,
            } => {
                let kind = self.std_value_helper(*op, *ord, *codec, *stream, *overflow, *loc)?;
                self.value_thunk(kind, ty, *loc)
            }
            Expr::CtorFunc {
                ty,
                targs,
                variant,
                fn_ty,
                loc,
            } => {
                let kind = helper::Helper::CtorValue {
                    ty: *ty,
                    targs: *targs,
                    variant: *variant,
                };
                self.value_thunk(kind, fn_ty, *loc)
            }
            Expr::CallValue {
                callee,
                args,
                loc,
                forward,
            } => self.call_value(callee, args, *loc, *forward),
            Expr::Local(s) => {
                let t = self.slot_ty(*s);
                if let Some(m) = self.narrow.get(s).cloned() {
                    let l = self.lty(&t)?;
                    let pay = self.t();
                    self.line(&format!(
                        "{pay} = getelementptr {l}, ptr %s{s}, i32 0, i32 1"
                    ));
                    return self.load(m, &pay);
                }
                self.load_slot(*s, &t)
            }
            Expr::Format(parts) => self.format(parts),
            Expr::Show(x) => {
                let (s, of) = self.shown(x, None)?;
                if of == TextOf::Place {
                    self.retain(&s)?;
                }
                Ok(s)
            }
            Expr::Call {
                func,
                args,
                loc,
                proved,
            } => self.call(*func, args, *loc, proved),
            Expr::Std {
                op,
                args,
                loc,
                ord,
                overflow,
                count,
                stream,
                codec,
            } => {
                let proof = Proof {
                    overflow: *overflow,
                    count: count.as_deref(),
                    stream: *stream,
                    codec: *codec,
                };
                self.std(*op, args, *loc, *ord, want, proof)
            }
            Expr::Cmp { lhs, rhs, loc } => self.builtin_cmp(lhs, rhs, *loc),
            Expr::Const(id) => self.read_const(*id),
            Expr::OrdTest { op, ord, .. } => {
                let o = self.expr(ord, None)?;
                let p = self.spill(&o)?;
                let tag = self.t();
                self.line(&format!("{tag} = load i32, ptr {p}"));
                // `Less`, `Equal`, `Greater` are variants 0, 1, 2.
                let (pred, k) = match op {
                    BinOp::Lt => ("eq", 0),
                    BinOp::Le => ("ne", 2),
                    BinOp::Gt => ("eq", 2),
                    _ => ("ne", 0),
                };
                let r = self.t();
                self.line(&format!("{r} = icmp {pred} i32 {tag}, {k}"));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            Expr::List(es) => self.list_lit(es, want),
            Expr::Widen { value, to, loc } => {
                let v = self.expr(value, None)?;
                if matches!(v.ty, ValTy::Never) {
                    return Ok(v);
                }
                let v = chars::code(v);
                let (ValTy::Int(from), Num::Int(to)) = (&v.ty, to) else {
                    return self.widen_float(v, *to, *loc);
                };
                let (fb, tb) = (bits(*from), bits(*to));
                if fb == tb {
                    return Ok(V {
                        op: v.op,
                        ty: ValTy::Int(*to),
                    });
                }
                let t = self.t();
                // A refinement's range can fit a narrower type than its
                // base's (`Int32(b)` of a `Byte`): every value survives.
                let how = if fb > tb {
                    "trunc"
                } else if signed(*from) {
                    "sext"
                } else {
                    "zext"
                };
                self.line(&format!("{t} = {how} i{fb} {} to i{tb}", v.op));
                Ok(V {
                    op: t,
                    ty: ValTy::Int(*to),
                })
            }
            Expr::Construct {
                ty,
                targs,
                variant,
                args,
            } => self.construct(*ty, *targs, *variant, args, want),
            Expr::Update {
                ty,
                targs,
                fields,
                base,
            } => self.update(*ty, *targs, fields, base, want),
            Expr::Field { base, name, loc } => {
                let b = self.expr(base, None)?;
                if b.ty == ValTy::Test {
                    // `t.io`: the test's simulated world is the root scope,
                    // as compiled `main` gets (design 866 part 2).
                    if name != "io" {
                        return no(format!("`t.{name}`"), Some(*loc));
                    }
                    let t = self.t();
                    self.line(&format!("{t} = call ptr @agl_rt_root()"));
                    return Ok(V {
                        op: t,
                        ty: ValTy::Io,
                    });
                }
                // `io.console`, `g.io`: the same scope (DOC-SPEC 15
                // Capability row; a group's record starts with its scope).
                if b.ty == ValTy::Io || (b.ty == ValTy::Group && name == "io") {
                    return Ok(V {
                        op: b.op,
                        ty: ValTy::Io,
                    });
                }
                let ValTy::Named { ty, .. } = &b.ty else {
                    return no(format!("the field `{name}` of this value"), Some(*loc));
                };
                let info = self.m.type_info(*ty)?;
                let Some(names) = record_names(info) else {
                    return no(format!("the field `{name}` of `{}`", info.name), Some(*loc));
                };
                let Some(i) = names.iter().position(|n| n == name) else {
                    return no(format!("the field `{name}`"), Some(*loc));
                };
                let fs = self.m.fields(&b.ty, None)?;
                let Some(ft) = fs.get(i).cloned() else {
                    return no(format!("the field `{name}`"), Some(*loc));
                };
                let made = self.made(base, &b);
                let v = self.field_of(&b, i, &ft, *ty)?;
                if made {
                    // The field outlives the record made for it: it is
                    // owned, the rest goes (design 714).
                    self.retain(&v)?;
                    self.release(&b)?;
                }
                Ok(v)
            }
            Expr::Tuple(es) => {
                let wants: Vec<Option<ValTy>> = match want {
                    Some(ValTy::Tuple(ts)) => ts.iter().cloned().map(Some).collect(),
                    _ => vec![None; es.len()],
                };
                // Each element is an owning position, held until the
                // tuple is built.
                let mut vs = Vec::new();
                let mut held = Vec::new();
                for (x, w) in es.iter().zip(wants) {
                    let v = self.eval(x, w.as_ref())?;
                    if matches!(v.ty, ValTy::Never) {
                        self.unhold_all(held, false)?;
                        return Ok(V::never());
                    }
                    let v = self.own(x, v)?;
                    held.push(self.hold(&v)?);
                    vs.push(v);
                }
                self.unhold_all(held, false)?;
                let ty = ValTy::Tuple(vs.iter().map(|v| v.ty.clone()).collect());
                let l = self.lty(&ty)?;
                let mut acc = "undef".to_string();
                for (i, v) in vs.iter().enumerate() {
                    let vl = self.lty(&v.ty)?;
                    let t = self.t();
                    self.line(&format!("{t} = insertvalue {l} {acc}, {vl} {}, {i}", v.op));
                    acc = t;
                }
                Ok(V { op: acc, ty })
            }
            Expr::Unary {
                op,
                expr,
                loc,
                overflow,
            } => {
                let v = self.expr(expr, want)?;
                match (op, &v.ty) {
                    (UnOp::Not, ValTy::Bool) => {
                        let t = self.t();
                        self.line(&format!("{t} = xor i1 {}, true", v.op));
                        Ok(V { op: t, ty: v.ty })
                    }
                    (UnOp::Neg, ValTy::Int(i)) => {
                        let i = *i;
                        let w = bits(i);
                        if *overflow != Overflow::Proved {
                            let bad = self.t();
                            if signed(i) {
                                let min = i.range().0;
                                self.line(&format!("{bad} = icmp eq i{w} {}, {min}", v.op));
                            } else {
                                self.line(&format!("{bad} = icmp ne i{w} {}, 0", v.op));
                            }
                            self.overflow_if(&bad, i, *loc)?;
                        }
                        let t = self.t();
                        self.line(&format!("{t} = sub i{w} 0, {}", v.op));
                        Ok(V { op: t, ty: v.ty })
                    }
                    (UnOp::Neg, ValTy::Float(t)) => {
                        let t = *t;
                        Ok(self.float_neg(&v, t))
                    }
                    _ => no("this prefix operator", Some(*loc)),
                }
            }
            Expr::Binary {
                op,
                lhs,
                rhs,
                loc,
                overflow,
                divisor,
                ..
            } => self.binary(*op, lhs, rhs, *loc, *overflow, divisor.as_deref()),
            Expr::And(a, b) | Expr::Or(a, b) => {
                let is_and = matches!(e, Expr::And(..));
                let r = self.alloca("i1");
                let av = self.eval(a, Some(&ValTy::Bool))?;
                self.line(&format!("store i1 {}, ptr {r}", av.op));
                let (more, end) = (self.label("rhs"), self.label("short"));
                if is_and {
                    self.line(&format!("br i1 {}, label %{more}, label %{end}", av.op));
                } else {
                    self.line(&format!("br i1 {}, label %{end}, label %{more}", av.op));
                }
                self.start(&more);
                let bv = self.eval(b, Some(&ValTy::Bool))?;
                self.line(&format!("store i1 {}, ptr {r}", bv.op));
                self.br(&end);
                self.start(&end);
                self.load(ValTy::Bool, &r)
            }
            Expr::If { cond, then, els } => {
                let c = self.eval(cond, Some(&ValTy::Bool))?;
                let (tl, el, end) = (self.label("then"), self.label("else"), self.label("endif"));
                self.line(&format!("br i1 {}, label %{tl}, label %{el}", c.op));
                let mut out = Join::new(want, els.is_none());
                self.start(&tl);
                // Every arm yields its value owned, so the `if` is one
                // made value whichever arm ran ([`list::reads_place`]).
                let tv = self.expr(then, want)?;
                if list::reads_place(then) && !matches!(tv.ty, ValTy::Never) {
                    self.retain(&tv)?;
                }
                self.join_arm(&mut out, tv, &end)?;
                self.start(&el);
                let ev = match els {
                    Some(x) => {
                        let v = self.expr(x, want)?;
                        if list::reads_place(x) && !matches!(v.ty, ValTy::Never) {
                            self.retain(&v)?;
                        }
                        v
                    }
                    None => V::unit(),
                };
                self.join_arm(&mut out, ev, &end)?;
                self.start(&end);
                self.join_end(out)
            }
            Expr::Match {
                scrutinee,
                arms,
                loc,
            } => {
                let s = self.expr(scrutinee, None)?;
                let sl = self.lty(&s.ty)?;
                let p = self.alloca(&sl);
                self.line(&format!("store {sl} {}, ptr {p}", s.op));
                // A scrutinee the `match` made is its own: each arm that
                // matches retains its bindings and releases it, and the
                // scope here releases it only if no arm ran. One read from
                // a place an arm may assign is not: each arm's bindings are
                // retained for its body instead ([`Fn::hold_binds`]).
                // Every arm yields its value owned, so the `match` is one
                // made value whichever arm ran ([`list::reads_place`]).
                let made = !list::reads_place(scrutinee);
                let hold = !made && self.assignable(scrutinee);
                if made {
                    self.scopes.push(Vec::new());
                    self.own_place(p.clone(), s.ty.clone());
                }
                let end = self.label("endmatch");
                let mut out = Join::new(want, false);
                for (pat, body) in arms {
                    let next = self.label("arm");
                    self.pat(pat, &p, &s.ty, &next)?;
                    // Each arm releases a made scrutinee as it starts, so
                    // only its bindings hold what they bound while the body
                    // runs (NS-9): a part no binding takes, such as a
                    // connection under `(Ok(_), n)`, is dropped there.
                    // The bindings are retained first, since they read
                    // into the value uncounted. Zeroed, the scope's
                    // release at the end, or an exit from the arm, finds
                    // nothing.
                    let keep = hold || made;
                    if keep {
                        self.scopes.push(Vec::new());
                        self.hold_binds(pat)?;
                    }
                    if made {
                        self.release_at(&p, &s.ty)?;
                        self.zero_at(&p, &s.ty)?;
                    }
                    // Inside an `is` arm over a union local, the local is
                    // the member it matched (how lowering dispatches a
                    // method of an error union).
                    let narrowed = match (&**scrutinee, pat, &s.ty) {
                        (Expr::Local(slot), Pat::Is { ty, targs, .. }, ValTy::Union(ms)) => {
                            let ix = self.m.member_at(ms, *ty, *targs)?;
                            ms.get(ix).map(|m| (*slot, m.clone()))
                        }
                        _ => None,
                    };
                    if let Some((slot, m)) = &narrowed {
                        self.narrow.insert(*slot, m.clone());
                    }
                    let v = self.expr(body, want);
                    if let Some((slot, _)) = &narrowed {
                        self.narrow.remove(slot);
                    }
                    let v = v?;
                    if list::reads_place(body) && !matches!(v.ty, ValTy::Never) {
                        self.retain(&v)?;
                    }
                    if keep {
                        self.close_scope()?;
                    }
                    self.join_arm(&mut out, v, &end)?;
                    self.start(&next);
                }
                self.trap("Assertion", "no `match` arm matched", *loc)?;
                self.start(&end);
                let v = self.join_end(out)?;
                if made {
                    self.close_scope()?;
                }
                Ok(v)
            }
            Expr::Block { stmts, tail } => {
                self.scopes.push(Vec::new());
                self.defers.push(Block {
                    loops: self.loops.len(),
                    scopes: self.scopes.len(),
                    calls: Vec::new(),
                });
                for s in stmts {
                    self.stmt(s)?;
                }
                let v = match tail {
                    Some(t) => {
                        let v = self.expr(t, want)?;
                        // A place read outlives the scope that may own
                        // the place: the block yields it owned.
                        if binds(stmts) && list::reads_place(t) {
                            self.retain(&v)?;
                        }
                        v
                    }
                    // A block that ends by leaving (`{ log(); return x }`
                    // as a `match` arm) or by a trap has no value.
                    None if matches!(
                        stmts.last(),
                        Some(
                            Stmt::Expr(Expr::Return(_) | Expr::Break(_) | Expr::Continue(_))
                                | Stmt::Assert {
                                    cond: Expr::Bool(false),
                                    ..
                                }
                        )
                    ) =>
                    {
                        V::never()
                    }
                    None => V::unit(),
                };
                let from = self.defers.len().saturating_sub(1);
                let last = self.scopes.len().saturating_sub(1);
                self.leave(&v, from, |me| me.release_scopes(last))?;
                self.defers.pop();
                self.drop_scope();
                Ok(v)
            }
            Expr::Return(v) => {
                let r = self.ret.clone();
                let v = match v {
                    Some(x) => {
                        let v = self.eval(x, Some(&r))?;
                        self.own(x, v)?
                    }
                    None => V::unit(),
                };
                self.leave(&v, 0, |me| me.ret_value(v.clone()))?;
                self.dead();
                Ok(V::never())
            }
            Expr::Break(n) | Expr::Continue(n) => {
                let brk = matches!(e, Expr::Break(_));
                // Inside a deferred call, `n` counts the loops around the
                // `defer`: those the exit being run opened are cut
                // ([`Fn::leave`]).
                let past = self.loops.len().saturating_sub(*n as usize);
                let Some(l) = past.checked_sub(1).and_then(|i| self.loops.get(i)) else {
                    return no("a `break` outside a loop", Some(self.f.loc));
                };
                let target = if brk { l.end.clone() } else { l.cont.clone() };
                let (depth, blocks) = (l.depth, l.defers);
                // Leaves the body's scopes and every inner loop, whose
                // lists it releases (design 714).
                self.leave(&V::unit(), blocks, |me| {
                    me.release_scopes(depth)?;
                    me.release_loops(past)
                })?;
                self.br(&target);
                self.dead();
                Ok(V::never())
            }
            Expr::Try { value, loc } => self.try_(value, want, *loc),
            Expr::Select { arms, els, loc } => {
                // The type of `Ok(body)` the caller wants is the bodies'.
                let body = match want {
                    Some(ValTy::Named { ty, args }) if *ty == self.m.prog.prelude.result => {
                        args.first()
                    }
                    _ => None,
                };
                self.select(arms, els.as_deref(), *loc, body)
            }
            Expr::ErrAt { value, from, loc } => {
                let v = self.expr(value, want)?;
                if !self.m.is_result(&v.ty) {
                    return no("this `Err(…)`", Some(*loc));
                }
                let l = self.lty(&v.ty)?;
                let p = self.spill(&v)?;
                let tp = self.t();
                self.line(&format!("{tp} = getelementptr {l}, ptr {p}, i32 0, i32 2"));
                match from {
                    Some(s) => {
                        let t = self.t();
                        self.line(&format!("{t} = load %trace, ptr %s{s}"));
                        self.line(&format!("store %trace {t}, ptr {tp}"));
                    }
                    None => self.line(&format!("store %trace zeroinitializer, ptr {tp}")),
                }
                let at = self.trace_site(*loc, 0);
                self.line(&format!("call void @agl_trace_push(ptr {tp}, i32 {at})"));
                self.load(v.ty, &p)
            }
            Expr::Trap { kind, message, loc } => {
                self.trap(kind, message, *loc)?;
                self.dead();
                Ok(V::never())
            }
            // An internal error lowering placed where it proved nothing
            // arrives stops the program as `agl run` would, status 2.
            Expr::Unsupported { what, loc } if what.starts_with("internal error") => {
                let at = self.site(*loc);
                let msg = self.m.cstr(what);
                self.line(&format!("call void @agl_rt_stop(ptr {msg}, i32 {at})"));
                self.line("unreachable");
                self.dead();
                Ok(V::never())
            }
            Expr::Unsupported { what, loc } => no(what.clone(), Some(*loc)),
            Expr::Todo(loc) => no("`todo()`", Some(*loc)),
            Expr::Test {
                op,
                test,
                args,
                loc,
            } => self.test_op(*op, test, args, *loc),
            Expr::Move(p) if p.fields.is_empty() => {
                let t = self.slot_ty(p.root);
                let v = self.load_slot(p.root, &t)?;
                if self.owned.contains(&p.root) {
                    // The count moves out; the slot's release is a no-op.
                    let l = self.lty(&t)?;
                    self.line(&format!("store {l} zeroinitializer, ptr %s{}", p.root));
                } else {
                    self.retain(&v)?;
                }
                Ok(v)
            }
            Expr::Move(p) => self.move_field(p),
            other => no(describe(other), None),
        }
    }

    /// `guard let Some(pat) = value else { els }`, or the same of an `Ok`:
    /// binds `pat` to the payload, which the scope then owns, or runs `els`,
    /// which never falls through. While `els` runs a `None` holds nothing
    /// (NS-9), and of an `Err` only what `failed`, the pattern of an `Ok`
    /// guard's failure, binds of it is held.
    fn guard(&mut self, pat: &Pat, value: &Expr, failed: Option<&Pat>, els: &Expr) -> R<()> {
        let v = self.expr(value, None)?;
        if matches!(v.ty, ValTy::Never) {
            return Ok(());
        }
        let ValTy::Named { ty: decl, .. } = &v.ty else {
            return no("this `guard let`", None);
        };
        let decl = *decl;
        let prelude = &self.m.prog.prelude;
        let opens = match failed {
            Some(_) => prelude.result,
            None => prelude.option,
        };
        if decl != opens {
            return no("this `guard let`", None);
        }
        let v = self.own(value, v)?;
        let p = self.spill(&v)?;
        let l = self.lty(&v.ty)?;
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {p}"));
        let isok = self.t();
        self.line(&format!("{isok} = icmp eq i32 {tag}, 0"));
        let (ok, bad) = (self.label("guardok"), self.label("guardelse"));
        self.line(&format!("br i1 {isok}, label %{ok}, label %{bad}"));
        self.start(&bad);
        self.scopes.push(Vec::new());
        if let Some(failed) = failed {
            let other = self.label("guardother");
            self.pat(failed, &p, &v.ty, &other)?;
            self.hold_binds(failed)?;
            self.release_at(&p, &v.ty)?;
            let run = self.label("guardrun");
            self.br(&run);
            self.start(&other);
            self.line("unreachable");
            self.start(&run);
        }
        self.expr(els, None)?;
        self.line("unreachable");
        self.drop_scope();
        self.start(&ok);
        let fs = self.m.fields(&v.ty, Some(0))?;
        let Some(ft) = fs.first().cloned() else {
            return no("this `guard let`", None);
        };
        let sl = self.m.strukt(&fs, Some(decl), 0)?.0;
        let pay = self.t();
        self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
        let mut fp = self.t();
        self.line(&format!(
            "{fp} = getelementptr {sl}, ptr {pay}, i32 0, i32 0"
        ));
        // A payload whose type reaches `Option` sits in a box (#905).
        if self.m.boxed(decl, &ft) {
            fp = self.unbox(&fp);
        }
        let (fail, bound) = (self.label("guardfail"), self.label("guarded"));
        self.pat(pat, &fp, &ft, &fail)?;
        self.br(&bound);
        self.start(&fail);
        self.line("unreachable");
        self.start(&bound);
        self.own_matched(pat, p, &v.ty)
    }

    /// A field moved out of a record `take` gave (DOC-SPEC 10 rule 1),
    /// such as a resource's field its finishing method finishes: read in
    /// place, then zeroed, so the root's release abandons only the rest.
    fn move_field(&mut self, p: &agl_ir::Place) -> R<V> {
        let path = self.place_path(p, None)?;
        if path.boxed() {
            return no("a move out of a boxed field", None);
        }
        // With no box on the path the walk is the field addresses alone.
        let (at, _) = self.place_at(&path);
        let t = path.ty;
        let v = self.load(t.clone(), &at)?;
        if self.owned.contains(&p.root) {
            self.zero_at(&at, &t)?;
        } else {
            self.retain(&v)?;
        }
        Ok(v)
    }

    fn join_arm(&mut self, j: &mut Join, v: V, end: &str) -> R<()> {
        if matches!(v.ty, ValTy::Never) {
            self.line("unreachable");
            return Ok(());
        }
        if j.unit {
            self.br(end);
            j.live = true;
            j.ty = Some(ValTy::Unit);
            return Ok(());
        }
        let v = match &j.ty {
            Some(t) => {
                let t = t.clone();
                self.coerce(v, &t, None)?
            }
            None => v,
        };
        let l = self.lty(&v.ty)?;
        let slot = match &j.slot {
            Some(s) => s.clone(),
            None => {
                let s = self.alloca(&l);
                j.slot = Some(s.clone());
                j.ty = Some(v.ty.clone());
                s
            }
        };
        self.line(&format!("store {l} {}, ptr {slot}", v.op));
        self.br(end);
        j.live = true;
        Ok(())
    }

    fn join_end(&mut self, j: Join) -> R<V> {
        if !j.live {
            self.line("unreachable");
            self.dead();
            return Ok(V::never());
        }
        match (j.slot, j.ty) {
            (Some(s), Some(t)) => self.load(t, &s),
            _ => Ok(V::unit()),
        }
    }

    /// Emits `s`, then releases what dies with it: the `let` slots whose
    /// last use it holds (BK-18), and under the naive switch the place
    /// reads it retained.
    fn stmt(&mut self, s: &Stmt) -> R<()> {
        let mark = self.naive.len();
        self.stmt_inner(s)?;
        let dead = self.last.after.get(&(s as *const Stmt)).cloned();
        for slot in dead.unwrap_or_default() {
            if self.owned.contains(&slot) {
                let t = self.slot_ty(slot);
                self.release_at(&format!("%s{slot}"), &t)?;
                self.zero_slot(slot)?;
            }
        }
        let held: Vec<String> = self.naive.drain(mark..).collect();
        for p in held.iter().rev() {
            let found = self.scopes.iter_mut().rev().find_map(|scope| {
                let i = scope.iter().rposition(|(q, _)| q == p)?;
                Some(scope.remove(i))
            });
            if let Some((p, t)) = found {
                // Zeroed: a loop runs the statement, and its reads, again.
                self.release_at(&p, &t)?;
                self.zero_at(&p, &t)?;
            }
        }
        Ok(())
    }

    /// Stores the zero value in slot `s`, whose value moved or was
    /// released: its scope's release then does nothing.
    pub(super) fn zero_slot(&mut self, s: u32) -> R<()> {
        self.zero_at(&format!("%s{s}"), &self.slot_ty(s))
    }

    fn stmt_inner(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Expr(e) => {
                let v = self.expr(e, None)?;
                // A value made and dropped: nothing owns it.
                if !matches!(v.ty, ValTy::Never) && !list::reads_place(e) {
                    self.release(&v)?;
                }
            }
            Stmt::Let(pat, e) => {
                let want = match pat {
                    Pat::Bind(s) => Some(self.slot_ty(*s)),
                    _ => None,
                };
                // A tuple naming a channel end gives `task.channel` its
                // message type.
                self.chan_msg = match pat {
                    Pat::Tuple(ps) => ps.iter().find_map(|p| match p {
                        Pat::Bind(s) => match self.slot_ty(*s) {
                            ValTy::Sender(m) | ValTy::Receiver(m) => Some(*m),
                            _ => None,
                        },
                        _ => None,
                    }),
                    _ => None,
                };
                // Both ends dropped at once: nothing is ever queued, so
                // any message type serves; the call's own type argument
                // is not in the IR.
                let unnamed = match pat {
                    Pat::Wild => true,
                    Pat::Tuple(ps) => ps.iter().all(|p| matches!(p, Pat::Wild)),
                    _ => false,
                };
                if self.chan_msg.is_none() && unnamed && matches!(e, Expr::Std { .. }) {
                    self.chan_msg = Some(ValTy::Unit);
                }
                let v = self.eval(e, want.as_ref());
                self.chan_msg = None;
                let v = v?;
                if matches!(v.ty, ValTy::Never) {
                    return Ok(());
                }
                let v = self.own(e, v)?;
                let p = self.spill(&v)?;
                let fail = self.label("letfail");
                let ok = self.label("let");
                self.pat(pat, &p, &v.ty, &fail)?;
                self.br(&ok);
                self.start(&fail);
                self.line("unreachable");
                self.start(&ok);
                // A plain binding owns the value; a pattern's bindings
                // borrow from the whole, which the scope owns instead. A
                // flat tuple holding a handle gives each name its part,
                // and a `_` part goes at once (DOC-SPEC 10 rule 1,
                // design 711).
                match (pat, &v.ty) {
                    (Pat::Bind(s), _) => self.own_slot(*s),
                    (Pat::Tuple(ps), ValTy::Tuple(ts))
                        if ps.iter().all(|p| matches!(p, Pat::Bind(_) | Pat::Wild))
                            && !agl_ir::own::releases_at_last_use(&v.ty, &self.m.prog.types) =>
                    {
                        let l = self.lty(&v.ty)?;
                        for (i, (part, t)) in ps.iter().zip(ts).enumerate() {
                            match part {
                                Pat::Bind(s) => self.own_slot(*s),
                                _ => {
                                    let fp = self.t();
                                    self.line(&format!(
                                        "{fp} = getelementptr {l}, ptr {p}, i32 0, i32 {i}"
                                    ));
                                    self.release_at(&fp, t)?;
                                }
                            }
                        }
                    }
                    _ => self.own_matched(pat, p, &v.ty)?,
                }
            }
            Stmt::Assign(place, e) if place.fields.is_empty() => {
                let t = self.slot_ty(place.root);
                let v = self.eval(e, Some(&t))?;
                let t = match self.slots.get_mut(place.root as usize) {
                    Some(slot @ ValTy::Other(_)) if v.ty != ValTy::Never => {
                        *slot = v.ty.clone();
                        v.ty.clone()
                    }
                    _ => t,
                };
                if !matches!(v.ty, ValTy::Never) {
                    let v = self.own(e, v)?;
                    if self.owned.contains(&place.root) {
                        // The new value is made first: it may read the old.
                        self.release_at(&format!("%s{}", place.root), &t)?;
                    }
                    let l = self.lty(&t)?;
                    self.line(&format!("store {l} {}, ptr %s{}", v.op, place.root));
                }
            }
            // A field of a record in a slot, written in place; each box on
            // the path is made unique after the new value is made, as that
            // may read or rewrite the place (BK-12).
            Stmt::Assign(place, e) => {
                let loc = loc_of(e).unwrap_or(self.f.loc);
                let path = self.place_path(place, Some(loc))?;
                let t = path.ty.clone();
                let v = self.eval(e, Some(&t))?;
                if !matches!(v.ty, ValTy::Never) {
                    let v = self.own(e, v)?;
                    let v = self.coerce(v, &t, Some(loc))?;
                    let (at, last) = self.place_at(&path);
                    if self.owned.contains(&place.root) {
                        self.release_at(&at, &t)?;
                    }
                    let l = self.lty(&t)?;
                    self.line(&format!("store {l} {}, ptr {at}", v.op));
                    self.mark_place(last.as_deref(), &at, &t);
                }
            }
            Stmt::ForEach {
                pat,
                items,
                body,
                loc,
                release,
                ..
            } => {
                if let Some((text, counted)) = self.m.char_walk(items) {
                    return self.for_chars(pat, text, counted, body);
                }
                let v = self.expr(items, None)?;
                if matches!(v.ty, ValTy::Never) {
                    return Ok(());
                }
                let count = self.traversal(items);
                if matches!(v.ty, ValTy::Seq(_)) {
                    // A `Seq` the loop owns goes after it, or by an exit.
                    let h = match count {
                        list::Traversal::None => None,
                        list::Traversal::Retain => {
                            self.retain(&v)?;
                            self.hold(&v)?
                        }
                        list::Traversal::Made => self.hold(&v)?,
                    };
                    self.for_seq(pat, &v, body, *loc)?;
                    self.unhold(h, true)?;
                } else if matches!(v.ty, ValTy::Map(..) | ValTy::Set(_)) {
                    let observable = match &v.ty {
                        ValTy::Map(k, x) => {
                            self.m.release_observable(k) || self.m.release_observable(x)
                        }
                        ValTy::Set(x) => self.m.release_observable(x),
                        _ => false,
                    };
                    if count.alone(*release) && observable {
                        // Each pass's entry goes after it, where that can
                        // be seen (SH-12), when the loop made the table or
                        // its body may let go of it (MS-16): the loop walks
                        // a list of the entries, which `for_list` releases
                        // pass by pass.
                        if let Some(l) = self.table_entries(&v)? {
                            if count == list::Traversal::Made {
                                self.release(&v)?;
                            }
                            self.for_list(pat, &l, list::Traversal::Made, *release, body)?;
                        }
                    } else {
                        self.for_table(pat, &v, count, body)?;
                    }
                } else {
                    self.for_list(pat, &v, count, *release, body)?;
                }
            }
            Stmt::While { cond, body, .. } => {
                let (head, inner, end) =
                    (self.label("while"), self.label("body"), self.label("wend"));
                let pass = self.loop_open(Some(cond), body, Passes::Any)?;
                self.br(&head);
                self.start(&head);
                let c = self.eval(cond, Some(&ValTy::Bool))?;
                self.line(&format!("br i1 {}, label %{inner}, label %{end}", c.op));
                self.start(&inner);
                self.pass(&pass)?;
                self.loops.push(Loop {
                    cont: head.clone(),
                    end: end.clone(),
                    depth: self.scopes.len(),
                    defers: self.defers.len(),
                    count: None,
                });
                self.expr(body, None)?;
                self.loops.pop();
                self.br(&head);
                self.start(&end);
            }
            // `loop { match value { Some(pat) => body, _ => break } }`
            // (design 711): each pass owns the `Option` it made, and the
            // bindings borrow from it until the pass ends.
            Stmt::WhileSome {
                pat, value, body, ..
            } => {
                let (head, inner, end) = (
                    self.label("wlet"),
                    self.label("wlbody"),
                    self.label("wlend"),
                );
                let passes = if self.is_switch(value) {
                    Passes::Switched
                } else {
                    Passes::Any
                };
                let pass = self.loop_open(Some(value), body, passes)?;
                self.br(&head);
                self.start(&head);
                self.pass(&pass)?;
                let depth = self.scopes.len();
                self.scopes.push(Vec::new());
                let v = self.eval(value, None)?;
                if matches!(v.ty, ValTy::Never) {
                    self.scopes.pop();
                    self.br(&end);
                    self.start(&end);
                    return Ok(());
                }
                // Read from a place the body may assign, the value is not
                // retained; the bindings that borrow from it are, for the
                // pass ([`Fn::hold_binds`]).
                let made = self.made(value, &v);
                let hold = !made && self.assignable(value);
                let p = self.spill(&v)?;
                let some = Pat::Ctor {
                    name: "Some".into(),
                    fields: vec![(FieldKey::Only, pat.clone())],
                };
                let none = self.label("wlnone");
                self.pat(&some, &p, &v.ty, &none)?;
                self.br(&inner);
                self.start(&none);
                if made {
                    self.release_at(&p, &v.ty)?;
                }
                self.br(&end);
                self.start(&inner);
                if made {
                    self.own_matched(pat, p, &v.ty)?;
                }
                if hold {
                    self.hold_binds(pat)?;
                }
                self.loops.push(Loop {
                    cont: head.clone(),
                    end: end.clone(),
                    depth,
                    defers: self.defers.len(),
                    count: None,
                });
                self.expr(body, None)?;
                self.loops.pop();
                self.close_scope()?;
                self.br(&head);
                self.start(&end);
            }
            Stmt::ForRange {
                pat,
                low,
                high,
                inclusive,
                body,
                ..
            } => {
                let want = match pat {
                    Pat::Bind(s) => Some(self.slot_ty(*s)),
                    _ => None,
                };
                let lo = self.eval(low, want.as_ref())?;
                let ValTy::Int(i) = lo.ty else {
                    return no("a `for` over this range", Some(self.f.loc));
                };
                let hi = self.eval(high, Some(&lo.ty))?;
                let w = bits(i);
                let cmp = match (inclusive, signed(i)) {
                    (true, true) => "sle",
                    (true, false) => "ule",
                    (false, true) => "slt",
                    (false, false) => "ult",
                };
                let lt = self.lty(&lo.ty)?;
                let k = self.alloca(&lt);
                self.line(&format!("store {lt} {}, ptr {k}", lo.op));
                // A range of literals proves its trip count (GT-3).
                let passes = match (low, high) {
                    (Expr::Int(a, _), Expr::Int(b, _)) => {
                        let n = b.saturating_sub(*a).saturating_add(i128::from(*inclusive));
                        match u32::try_from(n.max(0)) {
                            Ok(n) if i128::from(n) <= task::STRIP => Passes::AtMost(n),
                            _ => Passes::Any,
                        }
                    }
                    _ => Passes::Any,
                };
                let pass = self.loop_open(None, body, passes)?;
                let (head, inner, step, end) = (
                    self.label("for"),
                    self.label("fbody"),
                    self.label("fstep"),
                    self.label("fend"),
                );
                let first = self.t();
                self.line(&format!("{first} = icmp {cmp} i{w} {}, {}", lo.op, hi.op));
                self.line(&format!("br i1 {first}, label %{inner}, label %{end}"));
                self.start(&inner);
                self.pass(&pass)?;
                let kv = self.load(lo.ty.clone(), &k)?;
                let kp = self.spill(&kv)?;
                let fail = self.label("forpat");
                self.pat(pat, &kp, &lo.ty, &fail)?;
                self.loops.push(Loop {
                    cont: step.clone(),
                    end: end.clone(),
                    depth: self.scopes.len(),
                    defers: self.defers.len(),
                    count: None,
                });
                self.expr(body, None)?;
                self.loops.pop();
                self.br(&step);
                self.start(&fail);
                self.line("unreachable");
                self.start(&step);
                let cur = self.load(lo.ty.clone(), &k)?;
                let last = self.t();
                if *inclusive {
                    self.line(&format!("{last} = icmp eq i{w} {}, {}", cur.op, hi.op));
                } else {
                    let nx = self.t();
                    self.line(&format!("{nx} = add i{w} {}, 1", cur.op));
                    self.line(&format!("{last} = icmp eq i{w} {nx}, {}", hi.op));
                }
                let (more, _) = (self.label("fmore"), ());
                self.line(&format!("br i1 {last}, label %{end}, label %{more}"));
                self.start(&more);
                let next = self.t();
                self.line(&format!("{next} = add i{w} {}, 1", cur.op));
                self.line(&format!("store {lt} {next}, ptr {k}"));
                self.br(&head);
                self.start(&head);
                self.br(&inner);
                self.start(&end);
            }
            Stmt::Assert { cond, message, loc } => {
                let c = self.eval(cond, Some(&ValTy::Bool))?;
                let (bad, ok) = (self.label("abad"), self.label("aok"));
                self.line(&format!("br i1 {}, label %{ok}, label %{bad}", c.op));
                self.start(&bad);
                let m = self.eval(message, Some(&ValTy::Str))?;
                let p = self.spill(&m)?;
                let kind = self.m.cstr("Assertion");
                let at = self.m.loc(*loc);
                self.line(&format!(
                    "call void @agl_rt_trap(ptr {kind}, ptr {p}, i32 {at})"
                ));
                if self.made(message, &m) {
                    self.release_at(&p, &ValTy::Str)?;
                }
                self.raise()?;
                self.start(&ok);
            }
            Stmt::Guard {
                pat,
                value,
                error,
                trace,
                els,
            } => {
                let failed = trace.map(|slot| {
                    let error = error.map_or(Pat::Wild, Pat::Bind);
                    Pat::Traced {
                        slot,
                        pat: Box::new(Pat::Ctor {
                            name: "Err".into(),
                            fields: vec![(FieldKey::Only, error)],
                        }),
                    }
                });
                self.guard(pat, value, failed.as_ref(), els)?;
            }
            Stmt::Defer(call) => match self.defers.last_mut() {
                // Emitted at each normal exit of its block ([`Fn::leave`]).
                Some(b) => b.calls.push(Rc::new(call.clone())),
                None => return no("`defer`", Some(self.f.loc)),
            },
        }
        Ok(())
    }

    /// Tests that the union at `p` (type `ty`) holds member `ix`, branching
    /// to `fail` when not; gives the address of its payload.
    fn union_member(&mut self, p: &str, ty: &ValTy, ix: usize, fail: &str) -> R<String> {
        let l = self.lty(ty)?;
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {p}"));
        self.test(&format!("icmp eq i32 {tag}, {ix}"), fail);
        let pay = self.t();
        self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
        Ok(pay)
    }

    /// Tests the value at `p` (type `ty`) against `pat`, binding its
    /// slots; a mismatch branches to `fail`.
    fn pat(&mut self, pat: &Pat, p: &str, ty: &ValTy, fail: &str) -> R<()> {
        match pat {
            Pat::Wild => Ok(()),
            Pat::Bind(s) => {
                if let Some(slot @ ValTy::Other(_)) = self.slots.get_mut(*s as usize) {
                    *slot = ty.clone();
                }
                let l = self.lty(ty)?;
                let t = self.t();
                self.line(&format!("{t} = load {l}, ptr {p}"));
                self.line(&format!("store {l} {t}, ptr %s{s}"));
                Ok(())
            }
            Pat::Unit => Ok(()),
            Pat::Bool(b) => {
                let v = self.load(ty.clone(), p)?;
                self.test(&format!("icmp eq i1 {}, {b}", v.op), fail);
                Ok(())
            }
            Pat::Chars {
                low,
                high,
                inclusive,
            } => {
                let c = self.load(ty.clone(), p)?;
                self.char_pat(&c, (*low, *high), *inclusive, fail)
            }
            Pat::Int(n) => {
                let ValTy::Int(i) = ty else {
                    return no("this integer pattern", None);
                };
                let v = self.load(ty.clone(), p)?;
                self.test(&format!("icmp eq i{} {}, {n}", bits(*i), v.op), fail);
                Ok(())
            }
            Pat::Range {
                low,
                high,
                inclusive,
            } => {
                let ValTy::Int(i) = ty else {
                    return no("this range pattern", None);
                };
                let (w, s) = (bits(*i), signed(*i));
                let v = self.load(ty.clone(), p)?;
                let ge = if s { "sge" } else { "uge" };
                self.test(&format!("icmp {ge} i{w} {}, {low}", v.op), fail);
                let hc = match (inclusive, s) {
                    (true, true) => "sle",
                    (true, false) => "ule",
                    (false, true) => "slt",
                    (false, false) => "ult",
                };
                self.test(&format!("icmp {hc} i{w} {}, {high}", v.op), fail);
                Ok(())
            }
            Pat::Tuple(ps) => {
                let ValTy::Tuple(ts) = ty else {
                    return no("this tuple pattern", None);
                };
                let l = self.lty(ty)?;
                for (i, (sp, st)) in ps.iter().zip(ts.clone()).enumerate() {
                    let fp = self.t();
                    self.line(&format!(
                        "{fp} = getelementptr {l}, ptr {p}, i32 0, i32 {i}"
                    ));
                    self.pat(sp, &fp, &st, fail)?;
                }
                Ok(())
            }
            Pat::Traced { slot, pat } => {
                if !self.m.is_result(ty) {
                    return no("this `Err` pattern", None);
                }
                self.traces.insert(*slot);
                let l = self.lty(ty)?;
                let tp = self.t();
                self.line(&format!("{tp} = getelementptr {l}, ptr {p}, i32 0, i32 2"));
                let tv = self.t();
                self.line(&format!("{tv} = load %trace, ptr {tp}"));
                self.line(&format!("store %trace {tv}, ptr %s{slot}"));
                self.pat(pat, p, ty, fail)
            }
            Pat::Is {
                ty: want,
                targs,
                pat,
            } => {
                let ValTy::Union(ms) = ty else {
                    return no("this `is` pattern", None);
                };
                let ix = self.m.member_at(ms, *want, *targs)?;
                let Some(mt) = ms.get(ix).cloned() else {
                    return no("this `is` pattern", None);
                };
                let pay = self.union_member(p, ty, ix, fail)?;
                self.pat(pat, &pay, &mt, fail)
            }
            Pat::Ctor { name, fields } => {
                // On a union, lowering wraps the pattern in `Pat::Is`, so
                // a union here is refused.
                let ValTy::Named { ty: decl, .. } = ty else {
                    return no(format!("the pattern `{name}`"), None);
                };
                let info = self.m.type_info(*decl)?;
                if let Some(names) = record_names(info) {
                    let names = names.into_owned();
                    let fs = self.m.fields(ty, None)?;
                    let l = self.lty(ty)?;
                    return self.sub_pats(fields, &names, &fs, p, &l, *decl, fail);
                }
                match &info.shape {
                    Shape::Sum(vs) => {
                        let Some(vi) = vs.iter().position(|v| v.name == *name) else {
                            return no(format!("the pattern `{name}`"), None);
                        };
                        let names = vs.get(vi).map(|v| v.fields.clone()).unwrap_or_default();
                        let l = self.lty(ty)?;
                        let tag = self.t();
                        self.line(&format!("{tag} = load i32, ptr {p}"));
                        self.test(&format!("icmp eq i32 {tag}, {vi}"), fail);
                        let fs = self.m.fields(ty, Some(vi))?;
                        let sl = self.m.strukt(&fs, Some(*decl), 0)?.0;
                        let pay = self.t();
                        self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                        self.sub_pats(fields, &names, &fs, &pay, &sl, *decl, fail)
                    }
                    _ => no(format!("the pattern `{name}`"), None),
                }
            }
            Pat::Str(want) => {
                if !matches!(ty, ValTy::Str) {
                    return no("this string pattern", None);
                }
                let lit = self.lit(want.as_bytes());
                let w = self.spill(&lit)?;
                self.test(&format!("call i1 @agl_rt_str_eq(ptr {p}, ptr {w})"), fail);
                Ok(())
            }
            Pat::Unsupported { what, loc } => no(what.clone(), Some(*loc)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    // reason: one recursive step of `pat`, which needs each part.
    fn sub_pats(
        &mut self,
        fields: &[(FieldKey, Pat)],
        names: &[String],
        tys: &[ValTy],
        p: &str,
        sl: &str,
        decl: TypeId,
        fail: &str,
    ) -> R<()> {
        for (key, sp) in fields {
            let ix = match key {
                FieldKey::Only => Some(0),
                FieldKey::Name(n) => names.iter().position(|x| x == n),
                FieldKey::Bare(n) => names
                    .iter()
                    .position(|x| x == n)
                    .or((tys.len() == 1).then_some(0)),
            };
            let (Some(ix), true) = (ix, ix.is_some_and(|i| i < tys.len())) else {
                return no("this field pattern", None);
            };
            let Some(ft) = tys.get(ix).cloned() else {
                return no("this field pattern", None);
            };
            let mut fp = self.t();
            self.line(&format!(
                "{fp} = getelementptr {sl}, ptr {p}, i32 0, i32 {ix}"
            ));
            if self.m.boxed(decl, &ft) {
                fp = self.unbox(&fp);
            }
            self.pat(sp, &fp, &ft, fail)?;
        }
        Ok(())
    }

    fn test(&mut self, cmp: &str, fail: &str) {
        let c = self.t();
        self.line(&format!("{c} = {cmp}"));
        let ok = self.label("pok");
        self.line(&format!("br i1 {c}, label %{ok}, label %{fail}"));
        self.start(&ok);
    }

    /// A value of sum or record `t` built from `vals`; variant `v`.
    fn build(&mut self, t: &ValTy, v: Option<usize>, vals: &[V]) -> R<V> {
        let ValTy::Named { ty: decl, .. } = t else {
            return no("this constructor", None);
        };
        let fs = self.m.fields(t, v)?;
        let l = self.lty(t)?;
        let p = self.take(&l);
        let (sl, dest) = match v {
            Some(vi) => {
                self.line(&format!("store i32 {vi}, ptr {p}"));
                let pay = self.t();
                self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                (self.m.strukt(&fs, Some(*decl), 0)?.0, pay)
            }
            None => (l.clone(), p.clone()),
        };
        if self.m.is_result(t) {
            let tp = self.t();
            self.line(&format!("{tp} = getelementptr {l}, ptr {p}, i32 0, i32 2"));
            self.line(&format!("store %trace zeroinitializer, ptr {tp}"));
        }
        for (i, (val, ft)) in vals.iter().zip(&fs).enumerate() {
            let fp = self.t();
            self.line(&format!(
                "{fp} = getelementptr {sl}, ptr {dest}, i32 0, i32 {i}"
            ));
            self.store_field(&fp, *decl, ft, val)?;
        }
        let out = self.load(t.clone(), &p)?;
        self.give(l, p);
        Ok(out)
    }

    /// Stores `val`, an owned value, at `fp`, a field of type `ft` of
    /// declaration `decl`: in a new box when the field is boxed.
    fn store_field(&mut self, fp: &str, decl: TypeId, ft: &ValTy, val: &V) -> R<()> {
        let fl = self.lty(ft)?;
        if !self.m.boxed(decl, ft) {
            self.line(&format!("store {fl} {}, ptr {fp}", val.op));
            return Ok(());
        }
        let b = self.t();
        // A box is `{ i64 count, payload }`, owned by this field.
        self.line(&format!(
            "{b} = call ptr @agl_rt_alloc(i64 {})",
            self.m.layout(ft, 0)?.1 + 8
        ));
        self.line(&format!("store i64 1, ptr {b}"));
        let pay = self.t();
        self.line(&format!("{pay} = getelementptr i8, ptr {b}, i64 8"));
        self.line(&format!("store {fl} {}, ptr {pay}", val.op));
        self.line(&format!("store ptr {b}, ptr {fp}"));
        Ok(())
    }

    /// The type of a value of declaration `ty` built where `want` is
    /// expected: by its type arguments `targs` when lowering gives them,
    /// else by the position. `None` when neither says.
    fn built_ty(&self, ty: TypeId, targs: u32, want: Option<&ValTy>) -> R<Option<ValTy>> {
        if targs != 0 {
            let Some(a) = self.m.prog.type_arg_tys.get(targs as usize) else {
                return no("these type arguments", None);
            };
            return Ok(Some(ValTy::Named {
                ty,
                args: a.clone(),
            }));
        }
        let is_it = |t: &&ValTy| matches!(t, ValTy::Named { ty: at, .. } if *at == ty);
        let placed = match want {
            Some(ValTy::Union(ms)) => ms.iter().find(is_it),
            w => w.filter(is_it),
        };
        if placed.is_some() {
            return Ok(placed.cloned());
        }
        let info = self.m.type_info(ty)?;
        let has_params = info.field_tys.iter().flatten().any(has_param);
        Ok((!has_params).then(|| ValTy::Named {
            ty,
            args: Vec::new(),
        }))
    }

    /// [`Expr::Update`]: each written value is held until the record is
    /// built, and so is a base made for it. The record starts as a copy of
    /// the base's words; a written field takes its value and any other a
    /// count of what it shares with the base, a box included.
    fn update(
        &mut self,
        ty: TypeId,
        targs: u32,
        fields: &[(u32, Expr)],
        base: &Expr,
        want: Option<&ValTy>,
    ) -> R<V> {
        let Some(t) = self.built_ty(ty, targs, want)? else {
            return no("a record update whose type arguments are not known", None);
        };
        let fs = self.m.fields(&t, None)?;
        let mut vals: Vec<Option<V>> = fs.iter().map(|_| None).collect();
        let mut held = Vec::new();
        for (i, x) in fields {
            let i = *i as usize;
            let (Some(ft), Some(slot)) = (fs.get(i), vals.get_mut(i)) else {
                return no("a record update of an unknown field", None);
            };
            let v = self.eval(x, Some(ft))?;
            if matches!(v.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            let v = self.own(x, v)?;
            held.push(self.hold(&v)?);
            *slot = Some(v);
        }
        let b = self.eval(base, Some(&t))?;
        if matches!(b.ty, ValTy::Never) {
            self.unhold_all(held, false)?;
            return Ok(V::never());
        }
        let base = if self.made(base, &b) {
            self.hold(&b)?
        } else {
            None
        };
        let l = self.lty(&t)?;
        let p = self.take(&l);
        self.line(&format!("store {l} {}, ptr {p}", b.op));
        for (i, (val, ft)) in vals.iter().zip(&fs).enumerate() {
            if val.is_none() && !self.m.counted(ft) && !self.m.boxed(ty, ft) {
                continue;
            }
            let fp = self.t();
            self.line(&format!(
                "{fp} = getelementptr {l}, ptr {p}, i32 0, i32 {i}"
            ));
            match val {
                Some(v) => self.store_field(&fp, ty, ft, v)?,
                None if self.m.boxed(ty, ft) => {
                    let boxed = self.t();
                    self.line(&format!("{boxed} = load ptr, ptr {fp}"));
                    self.inc(&boxed);
                }
                None => self.retain_at(&fp, ft)?,
            }
        }
        let out = self.load(t, &p)?;
        self.give(l, p);
        self.unhold(base, true)?;
        self.unhold_all(held, false)?;
        Ok(out)
    }

    fn construct(
        &mut self,
        ty: TypeId,
        targs: u32,
        variant: Option<u32>,
        args: &[Expr],
        want: Option<&ValTy>,
    ) -> R<V> {
        let Some(t) = self.built_ty(ty, targs, want)? else {
            return self.construct_inferred(ty, variant.map(|v| v as usize), args);
        };
        let v = variant.map(|v| v as usize);
        let fs = self.m.fields(&t, v)?;
        // Each field is an owning position, held until the value is built.
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for (a, ft) in args.iter().zip(&fs) {
            let x = self.eval(a, Some(ft))?;
            if matches!(x.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            let x = self.own(a, x)?;
            held.push(self.hold(&x)?);
            vals.push(x);
        }
        let r = self.build(&t, v, &vals);
        self.unhold_all(held, false)?;
        r
    }

    /// Generic `ty` constructed where neither lowering nor the position
    /// gives its type arguments, `Some(x)` in a tuple: the arguments are
    /// evaluated in order and each type parameter is read off the value
    /// of a field declared as it. Refused when one stays unknown, as
    /// `Err(e) == r` leaves `Ok`'s. Only the prelude's generic sums
    /// (`Option`, `Result`, `Timed`) arrive here: lowering gives a package
    /// type's arguments whenever they are concrete, a generic std type
    /// (`collections.Slots`) has no constructor, and each field of theirs
    /// is a bare parameter.
    fn construct_inferred(&mut self, ty: TypeId, v: Option<usize>, args: &[Expr]) -> R<V> {
        let info = self.m.type_info(ty)?;
        let name = info.name.clone();
        let count = info
            .field_tys
            .iter()
            .flatten()
            .filter_map(|t| match t {
                ValTy::Param(k) => Some(*k as usize + 1),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let fts = info
            .field_tys
            .get(v.unwrap_or(0))
            .cloned()
            .unwrap_or_default();
        let mut found: Vec<Option<ValTy>> = vec![None; count];
        // Each field is an owning position, held until the value is built.
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for (a, ft) in args.iter().zip(&fts) {
            let want = (!has_param(ft)).then_some(ft);
            let x = self.eval(a, want)?;
            if matches!(x.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            if let ValTy::Param(k) = ft
                && let Some(s) = found.get_mut(*k as usize)
            {
                *s = Some(x.ty.clone());
            }
            let x = self.own(a, x)?;
            held.push(self.hold(&x)?);
            vals.push(x);
        }
        let Some(targs) = found.into_iter().collect::<Option<Vec<_>>>() else {
            return no(
                format!("a `{name}` whose type arguments are not known here"),
                None,
            );
        };
        let t = ValTy::Named { ty, args: targs };
        let r = self.build(&t, v, &vals);
        self.unhold_all(held, false)?;
        r
    }

    fn call(&mut self, func: FuncId, args: &[Arg], loc: Loc, proved: &[bool]) -> R<V> {
        let callee = self.m.func(func)?;
        let Some(types) = &callee.types else {
            return no(
                format!("`{}`, which lowering does not type", callee.name),
                Some(loc),
            );
        };
        let mut ops = Vec::new();
        // Owned arguments held until the call: a `take` one goes to the
        // callee, a read one is released after it (design 714).
        let mut held = Vec::new();
        // A `mut` argument's place is walked once every value argument is
        // made (BK-77); its operand is filled in then.
        let mut places = Vec::new();
        for (a, p) in args.iter().zip(&callee.params) {
            let Arg::Value(x) = a else {
                places.push((ops.len(), self.mut_path(a, loc)?));
                ops.push(String::new());
                continue;
            };
            let pt = types
                .slots
                .get(p.slot as usize)
                .cloned()
                .unwrap_or(ValTy::Other("a parameter past the frame".into()));
            let v = self.eval(x, Some(&pt))?;
            if matches!(v.ty, ValTy::Never) {
                for (h, _) in held.into_iter().rev() {
                    self.unhold(h, false)?;
                }
                return Ok(V::never());
            }
            // A `take` argument is an owning position (BK-15).
            let take = p.mode == agl_ir::Mode::Take;
            let v = if take {
                let v = self.own(x, v)?;
                held.push((self.hold(&v)?, false));
                v
            } else {
                if self.made(x, &v) {
                    held.push((self.hold(&v)?, true));
                }
                v
            };
            let l = self.lty(&pt)?;
            ops.push(format!("{l} {}", v.op));
        }
        let written = self.walk_places(places, &mut ops, |op, at| *op = format!("ptr {at}"));
        let at = self.m.loc(loc);
        if callee.contract.is_some() {
            let mut mask = 0u64;
            for (i, p) in proved.iter().enumerate() {
                if *p && i < 64 {
                    mask |= 1 << i;
                }
            }
            ops.push(format!("i32 {at}"));
            ops.push(format!("i64 {mask}"));
        }
        let rl = self.lty(&types.ret)?;
        let depth = self.push(&at.to_string())?;
        // The `take` arguments are the callee's once it runs.
        let given: Vec<String> = held
            .iter()
            .filter(|(_, release)| !release)
            .filter_map(|(h, _)| h.as_ref().map(|(p, _, _)| p.clone()))
            .collect();
        let r = self.t();
        let call = format!("{rl} @f{func}({})", ops.join(", "));
        self.call_marking(Some(&r), &call, &given, &written)?;
        self.pop(&depth);
        self.mark_places(&written, types.ret != ValTy::Never);
        for (h, release) in held.into_iter().rev() {
            self.unhold(h, release && types.ret != ValTy::Never)?;
        }
        if types.ret == ValTy::Never {
            self.line("unreachable");
            self.dead();
            return Ok(V::never());
        }
        Ok(V {
            op: r,
            ty: types.ret.clone(),
        })
    }

    /// `value?` where the caller wants `want`: a `select`'s bodies are
    /// of that type.
    fn try_(&mut self, value: &Expr, want: Option<&ValTy>, loc: Loc) -> R<V> {
        let v = match value {
            Expr::Select { arms, els, loc } => {
                let body = want.filter(|w| !matches!(w, ValTy::Never));
                self.select(arms, els.as_deref(), *loc, body)?
            }
            _ => self.expr(value, None)?,
        };
        let ValTy::Named { ty: decl, args } = &v.ty else {
            return no("this `?`", Some(loc));
        };
        let prelude = &self.m.prog.prelude;
        let is_result = *decl == prelude.result;
        if !is_result && *decl != prelude.option {
            return no("this `?`", Some(loc));
        }
        let l = self.lty(&v.ty)?;
        let p = self.take(&l);
        self.line(&format!("store {l} {}, ptr {p}", v.op));
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {p}"));
        let (ok, bad) = (self.label("tryok"), self.label("tryerr"));
        let isok = self.t();
        self.line(&format!("{isok} = icmp eq i32 {tag}, 0"));
        self.line(&format!("br i1 {isok}, label %{ok}, label %{bad}"));
        self.start(&bad);
        let ret = self.ret.clone();
        let out = if is_result {
            let err_ty = args.get(1).cloned().unwrap_or(ValTy::Unit);
            let efs = self.m.fields(&v.ty, Some(1))?;
            let sl = self.m.strukt(&efs, Some(*decl), 0)?.0;
            let pay = self.t();
            self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
            let ep = self.t();
            self.line(&format!(
                "{ep} = getelementptr {sl}, ptr {pay}, i32 0, i32 0"
            ));
            let e = self.take_part(value, &v.ty, &p, *decl, err_ty, &ep)?;
            // The error leaves as the result while the place keeps it (BK-15).
            if list::reads_place(value) {
                self.retain(&e)?;
            }
            let ValTy::Named { args: rargs, .. } = &ret else {
                return no("this `?`", Some(loc));
            };
            let want = rargs.get(1).cloned().unwrap_or(ValTy::Unit);
            let e = self.coerce(e, &want, Some(loc))?;
            let r = self.build(&ret, Some(1), &[e])?;
            let rl = self.lty(&ret)?;
            let rp = self.take(&rl);
            self.line(&format!("store {rl} {}, ptr {rp}", r.op));
            let from = self.t();
            self.line(&format!(
                "{from} = getelementptr {l}, ptr {p}, i32 0, i32 2"
            ));
            let tr = self.t();
            self.line(&format!("{tr} = load %trace, ptr {from}"));
            let to = self.t();
            self.line(&format!(
                "{to} = getelementptr {rl}, ptr {rp}, i32 0, i32 2"
            ));
            self.line(&format!("store %trace {tr}, ptr {to}"));
            let at = self.m.loc(loc).trace(Site::Try as usize);
            self.line(&format!("call void @agl_trace_push(ptr {to}, i32 {at})"));
            let out = self.load(ret, &rp)?;
            self.give(rl, rp);
            out
        } else {
            self.build(&ret, Some(1), &[])?
        };
        self.ret_value(out)?;
        self.start(&ok);
        let fs = self.m.fields(&v.ty, Some(0))?;
        let Some(ft) = fs.first().cloned() else {
            return no("this `?`", Some(loc));
        };
        let sl = self.m.strukt(&fs, Some(*decl), 0)?.0;
        let pay = self.t();
        self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
        let fp = self.t();
        self.line(&format!(
            "{fp} = getelementptr {sl}, ptr {pay}, i32 0, i32 0"
        ));
        let out = self.take_part(value, &v.ty, &p, *decl, ft, &fp)?;
        self.give(l, p);
        Ok(out)
    }

    /// The payload of type `ft` at `fp` in the `Result` or `Option` of
    /// type `whole` at `p`, the value of `value`, that `?` takes out. A
    /// payload of the same declaration is boxed: it is read through its
    /// box, and when `value` made the whole, the payload gets an owner
    /// of its own before the whole, box included, is released.
    fn take_part(
        &mut self,
        value: &Expr,
        whole: &ValTy,
        p: &str,
        decl: TypeId,
        ft: ValTy,
        fp: &str,
    ) -> R<V> {
        if !self.m.boxed(decl, &ft) {
            return self.load(ft, fp);
        }
        let inner = self.unbox(fp);
        let out = self.load(ft, &inner)?;
        if !list::reads_place(value) {
            self.retain(&out)?;
            self.release_at(p, whole)?;
        }
        Ok(out)
    }

    /// The built-in `cmp` of two numbers, strings or byte strings: an
    /// `Ordering`, as `agl-interp`'s `compare` gives it.
    fn builtin_cmp(&mut self, lhs: &Expr, rhs: &Expr, loc: Loc) -> R<V> {
        let a = self.expr(lhs, None)?;
        let b = self.eval(rhs, Some(&a.ty))?;
        let a = self.coerce(a, &b.ty, Some(loc))?;
        let (lt, eq) = match &a.ty {
            ValTy::Int(_) | ValTy::Char | ValTy::Instant | ValTy::Duration => {
                // `Instant` and `Duration` are nanoseconds in an `Int`.
                let i = match &a.ty {
                    ValTy::Int(i) => *i,
                    ValTy::Char => chars::CODE,
                    _ => IntTy::Int,
                };
                let s = if helper::int_order(&a.ty) == Some(true) {
                    "slt"
                } else {
                    "ult"
                };
                let (lt, eq) = (self.t(), self.t());
                self.line(&format!("{lt} = icmp {s} i{} {}, {}", bits(i), a.op, b.op));
                self.line(&format!("{eq} = icmp eq i{} {}, {}", bits(i), a.op, b.op));
                (lt, eq)
            }
            ValTy::Float(t) => {
                let l = float::flty(*t);
                (
                    self.float_lt(l, &a.op, &b.op),
                    self.float_eq(l, &a.op, &b.op),
                )
            }
            ValTy::Str | ValTy::Bytes => {
                let (pa, pb) = (self.spill(&a)?, self.spill(&b)?);
                let c = self.t();
                self.line(&format!(
                    "{c} = call i32 @agl_rt_str_cmp(ptr {pa}, ptr {pb})"
                ));
                let (lt, eq) = (self.t(), self.t());
                self.line(&format!("{lt} = icmp slt i32 {c}, 0"));
                self.line(&format!("{eq} = icmp eq i32 {c}, 0"));
                (lt, eq)
            }
            other => {
                return no(format!("`cmp` on `{}`", self.m.show_ty(other)), Some(loc));
            }
        };
        let ot = ValTy::Named {
            ty: self.m.prog.prelude.ordering,
            args: Vec::new(),
        };
        let less = self.build(&ot, Some(0), &[])?;
        let same = self.build(&ot, Some(1), &[])?;
        let more = self.build(&ot, Some(2), &[])?;
        let l = self.lty(&ot)?;
        let (x, r) = (self.t(), self.t());
        self.line(&format!(
            "{x} = select i1 {eq}, {l} {}, {l} {}",
            same.op, more.op
        ));
        self.line(&format!("{r} = select i1 {lt}, {l} {}, {l} {x}", less.op));
        Ok(V { op: r, ty: ot })
    }

    /// `lhs op rhs`; an operand the expression made is released after the
    /// operator, which only reads it.
    fn binary(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        loc: Loc,
        overflow: Overflow,
        divisor: Option<&Known>,
    ) -> R<V> {
        let a = self.expr(lhs, None)?;
        // A call that never got its arguments. A constructor's payload that
        // leaves stays refused below (design 783, `agl-run/0239`).
        if matches!(a.ty, ValTy::Never) && !matches!(lhs, Expr::Construct { .. }) {
            return Ok(a);
        }
        let ha = if self.made(lhs, &a) {
            self.hold(&a)?
        } else {
            None
        };
        let b = self.eval(rhs, Some(&a.ty))?;
        let hb = if self.made(rhs, &b) {
            self.hold(&b)?
        } else {
            None
        };
        let r = self.binary_on(op, a, b, loc, overflow, divisor);
        let live = r.as_ref().is_ok_and(|v| !matches!(v.ty, ValTy::Never));
        self.unhold(hb, live)?;
        self.unhold(ha, live)?;
        r
    }

    /// `a op b`. A `/` or `%` drops its zero test where `divisor` rules
    /// zero out, and its `-1` handling where it rules `-1` out (design
    /// 716).
    fn binary_on(
        &mut self,
        op: BinOp,
        a: V,
        b: V,
        loc: Loc,
        overflow: Overflow,
        divisor: Option<&Known>,
    ) -> R<V> {
        let a = self.coerce(a, &b.ty, Some(loc))?;
        let cmp = |s: bool, op: BinOp| -> Option<&'static str> {
            Some(match (op, s) {
                (BinOp::Eq, _) => "eq",
                (BinOp::Ne, _) => "ne",
                (BinOp::Lt, true) => "slt",
                (BinOp::Lt, false) => "ult",
                (BinOp::Le, true) => "sle",
                (BinOp::Le, false) => "ule",
                (BinOp::Gt, true) => "sgt",
                (BinOp::Gt, false) => "ugt",
                (BinOp::Ge, true) => "sge",
                (BinOp::Ge, false) => "uge",
                _ => return None,
            })
        };
        let i = match &a.ty {
            ValTy::Int(i) => *i,
            ValTy::Char if cmp(false, op).is_some() => chars::CODE,
            ValTy::Bool if matches!(op, BinOp::Eq | BinOp::Ne) => {
                let t = self.t();
                let c = cmp(true, op).unwrap_or("eq");
                self.line(&format!("{t} = icmp {c} i1 {}, {}", a.op, b.op));
                return Ok(V {
                    op: t,
                    ty: ValTy::Bool,
                });
            }
            ValTy::Float(t) => {
                let t = *t;
                return self.float_binary(op, t, &a.op, &b.op);
            }
            ValTy::Str | ValTy::Bytes
                if matches!(op, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) =>
            {
                let (pa, pb) = (self.spill(&a)?, self.spill(&b)?);
                let c = self.t();
                self.line(&format!(
                    "{c} = call i32 @agl_rt_str_cmp(ptr {pa}, ptr {pb})"
                ));
                let r = self.t();
                let pred = cmp(true, op).unwrap_or("slt");
                self.line(&format!("{r} = icmp {pred} i32 {c}, 0"));
                return Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                });
            }
            ValTy::Duration if matches!(op, BinOp::Add | BinOp::Sub) => {
                let name = if op == BinOp::Add { "add" } else { "sub" };
                return self.checked(name, &a.op, &b.op, ValTy::Duration, loc);
            }
            // Nanoseconds in an `Int`: ordered as signed integers.
            ValTy::Instant | ValTy::Duration if cmp(true, op).is_some() => {
                let t = self.t();
                let c = cmp(true, op).unwrap_or("eq");
                self.line(&format!("{t} = icmp {c} i64 {}, {}", a.op, b.op));
                return Ok(V {
                    op: t,
                    ty: ValTy::Bool,
                });
            }
            _ if matches!(op, BinOp::Eq | BinOp::Ne) => {
                let mut r = self.eq_values(&a, &b)?;
                if op == BinOp::Ne {
                    let t = self.t();
                    self.line(&format!("{t} = xor i1 {r}, true"));
                    r = t;
                }
                return Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                });
            }
            other => {
                return no(
                    format!("this operator on `{}`", self.m.show_ty(other)),
                    Some(loc),
                );
            }
        };
        let (w, s) = (bits(i), signed(i));
        if let Some(c) = cmp(s, op) {
            let t = self.t();
            self.line(&format!("{t} = icmp {c} i{w} {}, {}", a.op, b.op));
            return Ok(V {
                op: t,
                ty: ValTy::Bool,
            });
        }
        // Only a proof drops the check; `None` keeps it, as `agl run`
        // does.
        let checked = overflow != Overflow::Proved;
        let out = match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let name = match op {
                    BinOp::Add => "add",
                    BinOp::Sub => "sub",
                    _ => "mul",
                };
                if checked {
                    let pre = if s { 's' } else { 'u' };
                    let pair = self.t();
                    self.line(&format!(
                        "{pair} = call {{ i{w}, i1 }} @llvm.{pre}{name}.with.overflow.i{w}(i{w} {}, i{w} {})",
                        a.op, b.op
                    ));
                    self.m.intrinsic(&format!("{pre}{name}"), w);
                    let bad = self.t();
                    self.line(&format!("{bad} = extractvalue {{ i{w}, i1 }} {pair}, 1"));
                    self.overflow_if(&bad, i, loc)?;
                    let t = self.t();
                    self.line(&format!("{t} = extractvalue {{ i{w}, i1 }} {pair}, 0"));
                    t
                } else {
                    let t = self.t();
                    self.line(&format!("{t} = {name} i{w} {}, {}", a.op, b.op));
                    t
                }
            }
            BinOp::Div | BinOp::Rem => {
                let excludes = |v: i128| divisor.is_some_and(|d| d.lo > v || d.hi < v);
                if !excludes(0) {
                    let zero = self.t();
                    self.line(&format!("{zero} = icmp eq i{w} {}, 0", b.op));
                    let (z, nz) = (self.label("divzero"), self.label("divok"));
                    self.line(&format!("br i1 {zero}, label %{z}, label %{nz}"));
                    self.start(&z);
                    let at = self.m.loc(loc);
                    let msg = self.m.cstr("not built yet in the bootstrap compiler: `contract-divisor-zero`, a divisor that may be zero (#103)");
                    self.line(&format!("call void @agl_rt_stop(ptr {msg}, i32 {at})"));
                    self.line("unreachable");
                    self.start(&nz);
                }
                let is_div = op == BinOp::Div;
                // `MIN / -1` overflows and `MIN % -1` traps in LLVM: only
                // a divisor that may be `-1` needs the test, and a proved
                // `/` cannot overflow.
                let neg1 = s && !excludes(-1) && (checked || !is_div);
                if neg1 {
                    let neg1 = self.t();
                    self.line(&format!("{neg1} = icmp eq i{w} {}, -1", b.op));
                    if is_div {
                        let min = self.t();
                        self.line(&format!("{min} = icmp eq i{w} {}, {}", a.op, i.range().0));
                        let bad = self.t();
                        self.line(&format!("{bad} = and i1 {neg1}, {min}"));
                        self.overflow_if(&bad, i, loc)?;
                        let t = self.t();
                        self.line(&format!("{t} = sdiv i{w} {}, {}", a.op, b.op));
                        t
                    } else {
                        let safe = self.t();
                        self.line(&format!("{safe} = select i1 {neg1}, i{w} 1, i{w} {}", b.op));
                        let r = self.t();
                        self.line(&format!("{r} = srem i{w} {}, {safe}", a.op));
                        r
                    }
                } else if s {
                    let t = self.t();
                    let ins = if is_div { "sdiv" } else { "srem" };
                    self.line(&format!("{t} = {ins} i{w} {}, {}", a.op, b.op));
                    t
                } else {
                    let t = self.t();
                    let ins = if is_div { "udiv" } else { "urem" };
                    self.line(&format!("{t} = {ins} i{w} {}, {}", a.op, b.op));
                    t
                }
            }
            _ => return no("this operator", Some(loc)),
        };
        Ok(V {
            op: out,
            ty: ValTy::Int(i),
        })
    }

    /// An `Option` of `t`: `Some(v)` when `ok`, else `None`. A boxed
    /// payload is built only when `ok`, so a `None` allocates no box
    /// (#905).
    fn option(&mut self, t: ValTy, ok: &str, v: &V) -> R<V> {
        let decl = self.m.prog.prelude.option;
        let boxed = self.m.boxed(decl, &t);
        let ot = ValTy::Named {
            ty: decl,
            args: vec![t],
        };
        if boxed {
            let l = self.lty(&ot)?;
            let slot = self.alloca(&l);
            let (yes, not, end) = (
                self.label("optsome"),
                self.label("optnone"),
                self.label("optend"),
            );
            self.line(&format!("br i1 {ok}, label %{yes}, label %{not}"));
            self.start(&yes);
            let some = self.build(&ot, Some(0), std::slice::from_ref(v))?;
            self.line(&format!("store {l} {}, ptr {slot}", some.op));
            self.br(&end);
            self.start(&not);
            let none = self.build(&ot, Some(1), &[])?;
            self.line(&format!("store {l} {}, ptr {slot}", none.op));
            self.br(&end);
            self.start(&end);
            let r = self.t();
            self.line(&format!("{r} = load {l}, ptr {slot}"));
            return Ok(V { op: r, ty: ot });
        }
        let some = self.build(&ot, Some(0), std::slice::from_ref(v))?;
        let none = self.build(&ot, Some(1), &[])?;
        let l = self.lty(&ot)?;
        let r = self.t();
        self.line(&format!(
            "{r} = select i1 {ok}, {l} {}, {l} {}",
            some.op, none.op
        ));
        Ok(V { op: r, ty: ot })
    }

    fn std(
        &mut self,
        op: u32,
        args: &[Arg],
        loc: Loc,
        ord: Option<agl_ir::OrdBy>,
        want: Option<&ValTy>,
        proof: Proof<'_>,
    ) -> R<V> {
        let Some(r) = self.m.prog.std.get(op as usize) else {
            return no("a std member that does not exist", Some(loc));
        };
        let (owner, name) = (r.owner.as_str(), r.name.as_str());
        let v = if owner == "Seq"
            || (name == "seq"
                && matches!(
                    owner,
                    "List" | "Map" | "Set" | "Slots" | "Deque" | "Heap" | "Lru"
                ))
            || (matches!(name, "seq" | "between") && matches!(owner, "SortedMap" | "SortedSet"))
        {
            Some(self.seq_member(owner, name, args, loc, ord, want)?)
        } else if (owner, name) == ("Slots", "empty") {
            Some(self.slots_empty(r.targs, loc)?)
        } else if owner == "Slots" && matches!(args.first(), Some(Arg::Mut(_))) {
            Some(self.slots_write(name, args, loc)?)
        } else if owner == "Deque" && matches!(name, "empty" | "from") {
            Some(self.deque_new(args, r.targs, loc)?)
        } else if owner == "Deque" && matches!(args.first(), Some(Arg::Mut(_))) {
            Some(self.deque_write(name, args, loc)?)
        } else if owner == "Heap" && matches!(name, "empty" | "from") {
            Some(self.heap_new(args, r.targs, loc, ord)?)
        } else if owner == "Heap" && matches!(args.first(), Some(Arg::Mut(_))) {
            Some(self.heap_write(name, args, loc, ord)?)
        } else if owner == "Lru" {
            Some(self.lru_member(name, args, r.targs, loc)?)
        } else if matches!(owner, "List" | "list") {
            Some(self.list_member(owner, name, args, loc, ord, want)?)
        } else if matches!(owner, "SortedMap" | "SortedSet") && matches!(name, "empty" | "from") {
            Some(self.sorted_new(owner, args, r.targs, loc, ord)?)
        } else if matches!(owner, "Map" | "Set" | "SortedMap" | "SortedSet") {
            Some(self.tree_member(owner, name, args, loc, ord, want)?)
        } else if matches!(
            (owner, name),
            ("Reader", "read_into" | "fill") | ("Memory", "fill")
        ) {
            Some(self.stream_into(owner, name, args, loc, proof.stream)?)
        } else if (owner, name) == ("Writer", "drain") {
            Some(self.writer_drain(args, loc)?)
        } else if owner == "Seeded" && matches!(args.first(), Some(Arg::Mut(_))) {
            Some(self.seeded_member(name, args, loc)?)
        } else {
            None
        };
        if let Some(v) = v {
            return self.reraise(v, ord);
        }
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for a in args {
            let Arg::Value(x) = a else {
                return no(format!("`{owner}.{name}` with a `mut` argument"), Some(loc));
            };
            // `or`'s fallback has the type of the receiver's payload.
            let w = match (name, vals.first()) {
                (
                    "or",
                    Some(V {
                        ty: ValTy::Named { args, .. },
                        ..
                    }),
                ) if owner == "Option" => args.first().cloned(),
                // `Log`'s fields, which may be written `[]`.
                _ if owner == "Log" && vals.len() == 2 => {
                    Some(ValTy::List(Box::new(ValTy::Tuple(vec![
                        ValTy::Str,
                        ValTy::Str,
                    ]))))
                }
                // `Proc.run`'s `args:` and the names of an `only`, which may
                // be written `[]`.
                _ if (owner, name, vals.len()) == ("Proc", "run", 2)
                    || matches!((owner, name, vals.len()), ("Net" | "Proc", "only", 1)) =>
                {
                    Some(ValTy::List(Box::new(ValTy::Str)))
                }
                // The value `json.encode` and `http.json` write, as `None`.
                _ if (owner, name, vals.len()) == ("json", "encode", 0)
                    || (owner, name, vals.len()) == ("http", "json", 1) =>
                {
                    proof.codec.and_then(|c| self.m.codec_ty(c))
                }
                _ => None,
            };
            let v = self.expr(x, w.as_ref())?;
            if matches!(v.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            // Each member reads its arguments, retaining a part it hands
            // out: one made here is held until the member is done, then
            // released.
            if self.made(x, &v) {
                held.push(self.hold(&v)?);
            }
            vals.push(v);
        }
        let r = if matches!(owner, "Option" | "Result") {
            self.sum_member(owner, name, &vals, loc).and_then(|r| {
                if name == "or" {
                    // The value handed out may be held elsewhere (BK-15).
                    self.retain(&r)?;
                }
                Ok(r)
            })
        } else {
            self.std_on(owner, name, &vals, loc, want, proof)
        };
        let live = r.as_ref().is_ok_and(|v| !matches!(v.ty, ValTy::Never));
        for h in held.into_iter().rev() {
            self.unhold(h, live)?;
        }
        r
    }

    /// Std member `owner.name` of a text, number, console or `string`
    /// owner on the evaluated arguments `vals`.
    fn std_on(
        &mut self,
        owner: &str,
        name: &str,
        vals: &[V],
        loc: Loc,
        want: Option<&ValTy>,
        proof: Proof<'_>,
    ) -> R<V> {
        let arg = |k: usize| -> R<V> {
            match vals.get(k) {
                Some(v) => Ok(v.clone()),
                None => no(format!("`{owner}.{name}` with these arguments"), Some(loc)),
            }
        };
        // Their sites are laid out with the program, and the one of a
        // value is known only as it is called.
        if loc == Loc::DYNAMIC && matches!((owner, name), ("task", "each") | (_, "serve")) {
            return no(format!("`{owner}.{name}` as a value"), None);
        }
        match (owner, name) {
            ("Console", "print") => {
                // A switch point; a cancelled scope prints nothing.
                let (io, s) = (arg(0)?, arg(1)?);
                let s = self.show(&s, Some(loc))?;
                let p = self.spill(&s)?;
                let c = self.t();
                self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", io.op));
                let (out, after) = (self.label("print"), self.label("printed"));
                self.line(&format!("br i1 {c}, label %{after}, label %{out}"));
                self.start(&out);
                self.line(&format!("call void @agl_rt_print(ptr {p})"));
                self.br(&after);
                self.start(&after);
                self.release_at(&p, &ValTy::Str)?;
                self.io_result(&c)
            }
            // The type refuses `read_line`, so the value is the same one.
            ("Console", "print_only") => arg(0),
            ("Console", "read_line") => {
                let io = arg(0)?;
                self.read_line(&io, loc)
            }
            ("Fs", _) => self.fs_member(name, vals, loc),
            ("Io" | "Group" | "Task", _) => self.task_member(owner, name, vals, loc, proof.stream),
            ("Trap", "raise") => {
                let t = arg(0)?;
                self.raise_again(&t, loc)
            }
            ("Proc", _) => self.proc_member(owner, name, vals, loc),
            ("json", _) => self.json_member(name, vals, proof.codec, loc),
            ("testing", _) => self.testing_member(name, vals, loc),
            ("http", "json") => match vals {
                [status, v] => self.http_json(status, v, proof.codec, loc),
                _ => no("`http.json` with these arguments", Some(loc)),
            },
            ("Net" | "Listener" | "Conn" | "http", _) | ("net", "serve") => {
                self.net_member(owner, name, vals, loc)
            }
            ("task" | "Sender" | "Receiver" | "Locked", _) | ("Clock", "after") => {
                self.chan_member(owner, name, vals, loc, want)
            }
            ("Env" | "Clock" | "Log" | "time" | "Instant" | "Duration", _) => {
                self.cap_member(owner, name, vals, loc)
            }
            ("Rand" | "Secure" | "Seeded", _) => self.rand_member(owner, name, vals, loc),
            ("Slots", _) => self.slots_read(name, vals, loc),
            ("Deque", _) => self.deque_read(name, vals, loc),
            ("Heap", _) => self.heap_read(name, vals, loc),
            ("stream" | "Reader" | "Memory" | "Writer", _) => {
                self.stream_member(owner, name, vals, loc, proof.stream)
            }
            ("string", "debug") => {
                let v = arg(0)?;
                self.printed(&v)
            }
            ("String" | "Bytes" | "string", _)
            | ("bytes", "from_hex" | "to_hex" | "from_base64" | "to_base64" | "concat" | "join") => {
                self.text_member(owner, name, vals, loc)
            }
            ("Char", _) => self.char_member(name, vals, loc),
            ("Float" | "Float32" | "math", _) => self.float_member(owner, name, vals, loc),
            ("Int", "parse") => {
                let s = arg(0)?;
                if s.ty != ValTy::Str {
                    return no("`Int.parse` with these arguments", Some(loc));
                }
                let p = self.spill(&s)?;
                let out = self.alloca("i64");
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_parse_int(ptr {p}, ptr {out})"
                ));
                let v = self.load(ValTy::Int(IntTy::Int), &out)?;
                self.option(ValTy::Int(IntTy::Int), &ok, &v)
            }
            (_, "to_float") if int_named(owner).is_some() => {
                let x = arg(0)?;
                let ValTy::Int(it) = x.ty else {
                    return no(format!("`{owner}.{name}`"), Some(loc));
                };
                Ok(self.int_to_float(&x, it))
            }
            _ => {
                let Some(it) = int_named(owner) else {
                    return no(format!("`{owner}.{name}`"), Some(loc));
                };
                self.int_member(it, name, vals, loc, proof)
            }
        }
    }

    fn int_member(
        &mut self,
        it: IntTy,
        name: &str,
        vals: &[V],
        loc: Loc,
        proof: Proof<'_>,
    ) -> R<V> {
        let w = bits(it);
        let s = signed(it);
        let ty = ValTy::Int(it);
        let refuse = || no(format!("`{}.{name}`", it.name()), Some(loc));
        let x = match vals.first() {
            Some(v) => v.clone(),
            None => return refuse(),
        };
        let y = vals.get(1).cloned();
        let int = |v: &V| matches!(v.ty, ValTy::Int(_));
        if !int(&x) {
            return refuse();
        }
        let simple = |m: &mut Self, ins: &str| -> R<V> {
            let Some(y) = &y else { return refuse() };
            let t = m.t();
            m.line(&format!("{t} = {ins} i{w} {}, {}", x.op, y.op));
            Ok(V {
                op: t,
                ty: ty.clone(),
            })
        };
        match name {
            "wrapping_add" => simple(self, "add"),
            "wrapping_sub" => simple(self, "sub"),
            "wrapping_mul" => simple(self, "mul"),
            "bit_and" => simple(self, "and"),
            "bit_or" => simple(self, "or"),
            "bit_xor" => simple(self, "xor"),
            "min" | "max" => {
                let Some(y) = &y else { return refuse() };
                if y.ty != x.ty {
                    return refuse();
                }
                let pred = match (name == "min", s) {
                    (true, true) => "slt",
                    (true, false) => "ult",
                    (false, true) => "sgt",
                    (false, false) => "ugt",
                };
                let c = self.t();
                self.line(&format!("{c} = icmp {pred} i{w} {}, {}", y.op, x.op));
                let t = self.t();
                self.line(&format!(
                    "{t} = select i1 {c}, i{w} {}, i{w} {}",
                    y.op, x.op
                ));
                Ok(V { op: t, ty })
            }
            // `low.max(x.min(high))`, as `agl run` has it: `low` when the
            // bounds cross.
            "clamp" => {
                let (Some(lo), Some(hi)) = (&y, vals.get(2)) else {
                    return refuse();
                };
                if lo.ty != x.ty || hi.ty != x.ty {
                    return refuse();
                }
                let (lt, gt) = if s { ("slt", "sgt") } else { ("ult", "ugt") };
                let (c, m, d, t) = (self.t(), self.t(), self.t(), self.t());
                self.line(&format!("{c} = icmp {lt} i{w} {}, {}", hi.op, x.op));
                self.line(&format!(
                    "{m} = select i1 {c}, i{w} {}, i{w} {}",
                    hi.op, x.op
                ));
                self.line(&format!("{d} = icmp {gt} i{w} {}, {m}", lo.op));
                self.line(&format!("{t} = select i1 {d}, i{w} {}, i{w} {m}", lo.op));
                Ok(V { op: t, ty })
            }
            "bit_not" => {
                let t = self.t();
                self.line(&format!("{t} = xor i{w} {}, -1", x.op));
                Ok(V { op: t, ty })
            }
            "shift_left" | "shift_right" => {
                let Some(y) = &y else { return refuse() };
                let ValTy::Int(ct) = y.ty else {
                    return refuse();
                };
                let c64 = self.widen64(y, ct)?;
                let ins = match (name, s) {
                    ("shift_left", _) => "shl",
                    (_, true) => "ashr",
                    _ => "lshr",
                };
                if proof
                    .count
                    .is_some_and(|k| k.lo >= 0 && k.hi < i128::from(w))
                {
                    let c = if w == 64 {
                        c64
                    } else {
                        let tr = self.t();
                        self.line(&format!("{tr} = trunc i64 {c64} to i{w}"));
                        tr
                    };
                    let t = self.t();
                    self.line(&format!("{t} = {ins} i{w} {}, {c}", x.op));
                    return Ok(V { op: t, ty });
                }
                let big = self.t();
                // A negative count reads as huge: at or past the width.
                self.line(&format!("{big} = icmp uge i64 {c64}, {w}"));
                let c = self.t();
                if w == 64 {
                    self.line(&format!("{c} = select i1 {big}, i64 0, i64 {c64}"));
                } else {
                    let tr = self.t();
                    self.line(&format!("{tr} = trunc i64 {c64} to i{w}"));
                    self.line(&format!("{c} = select i1 {big}, i{w} 0, i{w} {tr}"));
                }
                let sh = self.t();
                self.line(&format!("{sh} = {ins} i{w} {}, {c}", x.op));
                let past = if name == "shift_right" && s {
                    let neg = self.t();
                    self.line(&format!("{neg} = icmp slt i{w} {}, 0", x.op));
                    let p = self.t();
                    self.line(&format!("{p} = select i1 {neg}, i{w} -1, i{w} 0"));
                    p
                } else {
                    "0".to_string()
                };
                let t = self.t();
                self.line(&format!("{t} = select i1 {big}, i{w} {past}, i{w} {sh}"));
                Ok(V { op: t, ty })
            }
            "abs" => {
                if !s {
                    return Ok(x);
                }
                if proof.overflow != Overflow::Proved {
                    let bad = self.t();
                    self.line(&format!("{bad} = icmp eq i{w} {}, {}", x.op, it.range().0));
                    self.overflow_if(&bad, it, loc)?;
                }
                let neg = self.t();
                self.line(&format!("{neg} = icmp slt i{w} {}, 0", x.op));
                let m = self.t();
                self.line(&format!("{m} = sub i{w} 0, {}", x.op));
                let t = self.t();
                self.line(&format!("{t} = select i1 {neg}, i{w} {m}, i{w} {}", x.op));
                Ok(V { op: t, ty })
            }
            "truncate" | "of" | "to_int" => {
                let (from, to) = match (name, &x.ty) {
                    ("to_int", ValTy::Int(f)) => (*f, IntTy::Int),
                    (_, ValTy::Int(f)) => (*f, it),
                    _ => return refuse(),
                };
                let (fb, tb) = (bits(from), bits(to));
                let conv = if fb == tb {
                    x.op.clone()
                } else {
                    let t = self.t();
                    let ins = if fb > tb {
                        "trunc"
                    } else if signed(from) {
                        "sext"
                    } else {
                        "zext"
                    };
                    self.line(&format!("{t} = {ins} i{fb} {} to i{tb}", x.op));
                    t
                };
                let v = V {
                    op: conv.clone(),
                    ty: ValTy::Int(to),
                };
                if name == "truncate" || (name == "to_int" && from != IntTy::UInt64) {
                    return Ok(v);
                }
                // Whether the value survives the round trip with the sign
                // it had.
                let back = if fb == tb {
                    x.op.clone()
                } else if fb > tb {
                    let b = self.t();
                    let ins = if signed(to) { "sext" } else { "zext" };
                    self.line(&format!("{b} = {ins} i{tb} {conv} to i{fb}"));
                    b
                } else {
                    let b = self.t();
                    self.line(&format!("{b} = trunc i{tb} {conv} to i{fb}"));
                    b
                };
                let same = self.t();
                self.line(&format!("{same} = icmp eq i{fb} {back}, {}", x.op));
                let ok = if signed(from) == signed(to) {
                    same
                } else {
                    let src_neg = self.t();
                    self.line(&format!("{src_neg} = icmp slt i{fb} {}, 0", x.op));
                    let dst_neg = self.t();
                    self.line(&format!("{dst_neg} = icmp slt i{tb} {conv}, 0"));
                    let agree = self.t();
                    // Signed source: negative never fits unsigned; unsigned
                    // source: its top bit set never fits signed.
                    let bad = if signed(from) {
                        src_neg.clone()
                    } else {
                        dst_neg.clone()
                    };
                    let _ = (&src_neg, &dst_neg);
                    self.line(&format!("{agree} = xor i1 {bad}, true"));
                    let both = self.t();
                    self.line(&format!("{both} = and i1 {same}, {agree}"));
                    both
                };
                self.option(ValTy::Int(to), &ok, &v)
            }
            "checked_div" | "checked_rem" if it == IntTy::Int => {
                // `None` for a zero divisor; `MIN / -1` is `None` too, and
                // `MIN % -1` is 0 (SR-9). A divisor LLVM would trap on is
                // swapped for 1, which gives `MIN % 1 == 0`.
                let Some(y) = &y else { return refuse() };
                if x.ty != ty || y.ty != ty {
                    return refuse();
                }
                let zero = self.t();
                self.line(&format!("{zero} = icmp eq i64 {}, 0", y.op));
                let neg1 = self.t();
                self.line(&format!("{neg1} = icmp eq i64 {}, -1", y.op));
                let min = self.t();
                self.line(&format!("{min} = icmp eq i64 {}, {}", x.op, it.range().0));
                let over = self.t();
                self.line(&format!("{over} = and i1 {neg1}, {min}"));
                let trap = self.t();
                self.line(&format!("{trap} = or i1 {zero}, {over}"));
                let safe = self.t();
                self.line(&format!("{safe} = select i1 {trap}, i64 1, i64 {}", y.op));
                let (ins, bad) = if name == "checked_div" {
                    ("sdiv", &trap)
                } else {
                    ("srem", &zero)
                };
                let r = self.t();
                self.line(&format!("{r} = {ins} i64 {}, {safe}", x.op));
                let ok = self.t();
                self.line(&format!("{ok} = xor i1 {bad}, true"));
                self.option(
                    ty.clone(),
                    &ok,
                    &V {
                        op: r,
                        ty: ty.clone(),
                    },
                )
            }
            "checked_add" | "checked_sub" | "checked_mul" => {
                let Some(y) = &y else { return refuse() };
                let op = name.trim_start_matches("checked_");
                let pre = if s { 's' } else { 'u' };
                let pair = self.t();
                self.line(&format!(
                    "{pair} = call {{ i{w}, i1 }} @llvm.{pre}{op}.with.overflow.i{w}(i{w} {}, i{w} {})",
                    x.op, y.op
                ));
                self.m.intrinsic(&format!("{pre}{op}"), w);
                let bad = self.t();
                self.line(&format!("{bad} = extractvalue {{ i{w}, i1 }} {pair}, 1"));
                let ok = self.t();
                self.line(&format!("{ok} = xor i1 {bad}, true"));
                let r = self.t();
                self.line(&format!("{r} = extractvalue {{ i{w}, i1 }} {pair}, 0"));
                self.option(
                    ty.clone(),
                    &ok,
                    &V {
                        op: r,
                        ty: ty.clone(),
                    },
                )
            }
            "pow" if it == IntTy::Int => {
                let Some(y) = &y else { return refuse() };
                let ValTy::Int(et) = y.ty else {
                    return refuse();
                };
                let e = self.widen64(y, et)?;
                let okp = self.alloca("i32");
                let r = self.t();
                self.line(&format!(
                    "{r} = call i64 @agl_rt_pow(i64 {}, i64 {e}, ptr {okp})",
                    x.op
                ));
                let ok = self.t();
                self.line(&format!("{ok} = load i32, ptr {okp}"));
                let bad = self.t();
                self.line(&format!("{bad} = icmp eq i32 {ok}, 0"));
                self.overflow_if(&bad, it, loc)?;
                Ok(V { op: r, ty })
            }
            _ => refuse(),
        }
    }
}

/// Where `if` and `match` arms meet: the result's slot, made by the first
/// arm that has a value.
struct Join {
    ty: Option<ValTy>,
    slot: Option<String>,
    live: bool,
    /// An `if` with no `else`: its value is `()`.
    unit: bool,
}

impl Join {
    fn new(want: Option<&ValTy>, unit: bool) -> Join {
        Join {
            ty: want.filter(|w| !matches!(w, ValTy::Never)).cloned(),
            slot: None,
            live: false,
            unit,
        }
    }
}

impl Module<'_> {
    /// Declares overflow intrinsic `llvm.<name>.with.overflow.i<w>`.
    fn intrinsic(&mut self, name: &str, w: u32) {
        self.intrinsics.insert(format!(
            "declare {{ i{w}, i1 }} @llvm.{name}.with.overflow.i{w}(i{w}, i{w})\n"
        ));
    }
}

/// Where `e` is written, when lowering kept it.
fn loc_of(e: &Expr) -> Option<Loc> {
    match e {
        Expr::Call { loc, .. }
        | Expr::Std { loc, .. }
        | Expr::StdFunc { loc, .. }
        | Expr::CtorFunc { loc, .. }
        | Expr::CallValue { loc, .. }
        | Expr::Cmp { loc, .. }
        | Expr::OrdTest { loc, .. }
        | Expr::Field { loc, .. }
        | Expr::Unary { loc, .. }
        | Expr::Binary { loc, .. }
        | Expr::Match { loc, .. }
        | Expr::Try { loc, .. }
        | Expr::ErrAt { loc, .. }
        | Expr::Test { loc, .. }
        | Expr::Select { loc, .. }
        | Expr::Foreign { loc, .. }
        | Expr::Trap { loc, .. }
        | Expr::Unsupported { loc, .. } => Some(*loc),
        Expr::Todo(loc) => Some(*loc),
        _ => None,
    }
}

fn describe(e: &Expr) -> String {
    match e {
        Expr::Float(..) => "a `Float`".into(),
        Expr::Closure(_) | Expr::CallValue { .. } => "a function value".into(),
        Expr::Func(_) | Expr::CtorFunc { .. } | Expr::StdFunc { .. } => {
            "a function used as a value".into()
        }
        Expr::List(_) => "a list".into(),
        Expr::Select { .. } => "`select`".into(),
        Expr::Foreign { .. } => "foreign code".into(),
        Expr::Test { .. } => "a test method".into(),
        Expr::Const(_) => "a constant".into(),
        Expr::RefineOf { .. } => "a refinement's `of`".into(),
        Expr::Cmp { .. } | Expr::OrdTest { .. } => "`cmp`".into(),
        Expr::Move(_) => "a move out of a field".into(),
        _ => "this expression".into(),
    }
}

/// A limit as the `i64` the runtime reads: one past `i64::MAX` would read
/// back negative, so it is clamped (a limit that large is never reached).
fn i64_of(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A newtype reads as a one-field record named `value` (BK-82); a sum
    /// and a foreign type have no record names.
    #[test]
    fn record_names_treat_a_newtype_as_its_value_field() {
        let info = |shape| agl_ir::TypeInfo {
            name: "T".into(),
            shape,
            field_tys: Vec::new(),
        };
        let names = |s| record_names(&info(s)).map(|n| n.into_owned());
        assert_eq!(names(Shape::Newtype), Some(vec!["value".to_string()]));
        assert_eq!(
            names(Shape::Record(vec!["a".into(), "b".into()])),
            Some(vec!["a".to_string(), "b".to_string()])
        );
        assert_eq!(names(Shape::Sum(Vec::new())), None);
        let foreign = Shape::Foreign {
            symbol: "close".into(),
            destructor: None,
        };
        assert_eq!(names(foreign), None);
    }

    /// The runtime's Rust takes a `bool` as a whole register of 0 or 1. An
    /// `i1` with no `zeroext` leaves the bits above the first unset.
    #[test]
    fn a_bool_argument_fills_its_register() {
        let bare: Vec<&str> = RUNTIME_DECLS
            .lines()
            .filter(|l| l.contains("@agl_rt_"))
            .filter(|l| {
                let params = l.split_once('(').map_or("", |(_, p)| p);
                params.trim_end_matches(')').split(", ").any(|p| p == "i1")
            })
            .collect();
        assert!(bare.is_empty(), "no `zeroext`: {bare:#?}");
    }

    #[test]
    fn a_stack_slot_past_the_entry_block_is_found() {
        let f = "define void @f() {\nentry:\n  %a = alloca i64\n  br label %b\nb:\n";
        let ok = format!("{f}  ret void\n}}\n");
        assert_eq!(late_slot(&format!("{ok}{ok}")), None);
        assert_eq!(
            late_slot(&format!("{ok}{f}  %c = alloca i8\n")),
            Some(("define void @f() {", "  %c = alloca i8"))
        );
    }

    #[test]
    fn a_runtime_call_with_too_few_arguments_is_found() {
        let ir = "declare void @agl_rt_f(ptr, i64)\ndeclare i64 @agl_rt_g()\n";
        let ok = "  call void @agl_rt_f(ptr getelementptr (i8, ptr @x, i64 8), i64 1)\n  \
                  %a = invoke i64 @agl_rt_g() to label %b unwind label %c\n";
        assert_eq!(miscalled(&format!("{ir}{ok}")), None);
        for bad in [
            "  call void @agl_rt_f(ptr %p)",
            "  %a = call i64 @agl_rt_g(ptr %p)",
        ] {
            assert_eq!(miscalled(&format!("{ir}{ok}{bad}\n")), Some(bad));
        }
    }

    /// `agl-rt` `SITE_KINDS` and `SITE_LABELS` read these numbers.
    #[test]
    fn site_kinds_keep_the_numbers_the_runtime_reads() {
        assert_eq!(SITE_KINDS, 41);
        let kinds = [
            (Site::Try, 1, "?"),
            (Site::Select, 2, "select"),
            (Site::Send, 3, "send"),
            (Site::Recv, 4, "recv"),
            (Site::Read, 5, "read"),
            (Site::With, 6, "with"),
            (Site::ReadLine, 7, "read_line"),
            (Site::Lines, 8, "lines"),
            (Site::Chunks, 9, "chunks"),
            (Site::Peek, 10, "peek"),
            (Site::ReadExact, 11, "read_exact"),
            (Site::ReadUntil, 12, "read_until"),
            (Site::ReadAll, 13, "read_all"),
            (Site::ReadInto, 14, "read_into"),
            (Site::Fill, 15, "fill"),
            (Site::Write, 16, "write"),
            (Site::WriteString, 17, "write_string"),
            (Site::Drain, 18, "drain"),
            (Site::Flush, 19, "flush"),
            (Site::Finish, 20, "finish"),
            (Site::CopyTo, 21, "copy_to"),
            (Site::ReadString, 22, "read_string"),
            (Site::ReadBytes, 23, "read_bytes"),
            (Site::WriteBytes, 24, "write_bytes"),
            (Site::List, 25, "list"),
            (Site::Stat, 26, "stat"),
            (Site::Remove, 27, "remove"),
            (Site::MakeDir, 28, "make_dir"),
            (Site::Rename, 29, "rename"),
            (Site::Run, 30, "run"),
            (Site::Connect, 31, "connect"),
            (Site::Listen, 32, "listen"),
            (Site::Accept, 33, "accept"),
            (Site::Get, 34, "get"),
            (Site::HttpSend, 35, "send"),
            (Site::Serve, 36, "serve"),
            (Site::Open, 37, "open"),
            (Site::Create, 38, "create"),
            (Site::Decode, 39, "decode"),
            (Site::Parse, 40, "parse"),
        ];
        for (site, n, label) in kinds {
            assert_eq!(site as i32, n, "{label}");
        }
    }

    fn module(prog: &Program, opts: Options) -> R<String> {
        crate::emit(prog, opts)
    }

    const OPTS: Options = Options {
        calls: 100,
        stack_bytes: 1 << 20,
        heap_bytes: 512 << 20,
        naive_counts: false,
        simulate: None,
        tests: false,
        split_from: crate::SPLIT_FROM,
    };

    /// `body` (after `module app`) lowered and emitted, on a large
    /// stack as lowering needs.
    fn emit(body: &str) -> (Program, R<String>) {
        let text = format!("module app\n\n{body}");
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || {
                let src = agl_check::PackageSource {
                    manifest: b"[package]\nname = \"app\"\n".to_vec(),
                    files: vec![("src/main.agl".into(), text.into_bytes())],
                };
                let (report, prog) = agl_check::lower_package(src);
                let prog = prog.unwrap_or_else(|| panic!("the package checks: {report:?}"));
                let ir = module(&prog, OPTS);
                (prog, ir)
            })
            .unwrap()
            .join()
            .unwrap()
    }

    const MAIN: &str = "pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.console.print(f\"{run(args.len())}\")?\n  return Ok(())\n}\n";

    /// A part of a loop's preemption check (GT-3).
    #[derive(Debug, PartialEq, Eq)]
    enum Check {
        /// What the loop adds to the program's count at its entry.
        Entry(u32),
        /// The passes in a strip of its own.
        Strip(i128),
    }

    /// The preemption checks of the loops in module `ir`, in order.
    fn counted(ir: &str) -> Vec<Check> {
        let ir = (ir.replace(task::ENTERED, "")).replace(task::GIVES_UP, "");
        (ir.lines())
            .filter_map(|l| {
                if let Some((_, n)) = l.split_once("@agl_entered(i32 ") {
                    return Some(Check::Entry(n.strip_suffix(')')?.parse().unwrap()));
                }
                let (_, n) = l.split_once(" = icmp uge i32 ")?.1.split_once(", ")?;
                Some(Check::Strip(n.parse().unwrap()))
            })
            .collect()
    }

    /// The checks of `loops` loops with strips of `len` passes, one after
    /// the other.
    fn stripped(len: i128, loops: usize) -> Vec<Check> {
        (0..loops)
            .flat_map(|_| [Check::Entry(task::ENTRY), Check::Strip(len)])
            .collect()
    }

    /// [`counted`] of the module for `run`'s `body`, beside a function
    /// `slow` of the program.
    fn checks(body: &str) -> Vec<Check> {
        let slow = "fn slow(x: Int) -> Int {\n  return x + 1\n}";
        let import = if body.contains("collections.") {
            "import std.collections\n\n"
        } else {
            ""
        };
        let (_, ir) = emit(&format!(
            "{import}{slow}\n\nfn run(n: Int) -> Int {{\n{body}}}\n\n{MAIN}"
        ));
        counted(&ir.unwrap())
    }

    /// A refusal writes a function type as the program does, its
    /// parameter modes included (BK-50, SL-23).
    #[test]
    fn a_function_type_is_shown_with_its_parameter_modes() {
        let (prog, _) = emit(&format!(
            "fn run(n: Int) -> Int {{\n  return n\n}}\n\n{MAIN}"
        ));
        let m = Module::new(&prog, OPTS, &[], &[]);
        let list = ValTy::List(Box::new(ValTy::Int(agl_ir::IntTy::Int)));
        let f = |mode| ValTy::Fn(vec![(mode, list.clone())], Box::new(ValTy::Unit));
        assert_eq!(m.show_ty(&f(agl_ir::Mode::Mut)), "fn(mut List<Int>) -> ()");
        assert_eq!(
            m.show_ty(&f(agl_ir::Mode::Take)),
            "fn(take List<Int>) -> ()"
        );
        let mixed = ValTy::Fn(
            vec![
                (agl_ir::Mode::Read, ValTy::Str),
                (agl_ir::Mode::Mut, list.clone()),
            ],
            Box::new(ValTy::Bool),
        );
        assert_eq!(m.show_ty(&mixed), "fn(String, mut List<Int>) -> Bool");
    }

    /// Only a list whose items are themselves integers in the built-in order
    /// is sorted without a `cmp` (BK-156).
    #[test]
    fn a_sort_calls_no_cmp_for_integers_in_their_own_order() {
        let decls = "type Low = Int in 0..=9\n\ntype Down = new Int\n\nfn Down.cmp(self, other: Down) -> Ordering {\n  other.value.cmp(self.value)\n}\n\nimpl Ord for Down\n\ntype P = { k: Int }\n\nfn sorted<T: Ord>(xs: List<T>) -> List<T> {\n  xs.sort()\n}";
        for (t, sort, unsigned) in [
            ("Int", "xs.sort()", Some(0)),
            ("Int8", "xs.sort()", Some(0)),
            ("UInt8", "xs.sort()", Some(1)),
            ("UInt64", "xs.sort()", Some(1)),
            ("Low", "xs.sort()", Some(0)),
            ("Char", "xs.sort()", Some(1)),
            ("time.Duration", "xs.sort()", Some(0)),
            ("Int32", "sorted(xs)", Some(0)),
            ("Down", "xs.sort()", None),
            ("Down", "sorted(xs)", None),
            ("Float", "xs.sort()", None),
            ("String", "xs.sort()", None),
            ("Int", "xs.sort_by(fn(x) { x })", None),
            ("P", "xs.sort_by(fn(x) { x.k })", None),
        ] {
            let import = if t.starts_with("time.") {
                "import std.time\n\n"
            } else {
                ""
            };
            let (_, ir) = emit(&format!(
                "{import}{decls}\n\nfn run(n: Int) -> Int {{\n  let xs: List<{t}> = []\n  return {sort}.len() + n\n}}\n\n{MAIN}"
            ));
            let ir = ir.unwrap();
            let ints: Vec<&str> = (ir.lines())
                .filter(|l| l.contains("call ptr @agl_rt_list_sort_ints("))
                .collect();
            let by_cmp = ir.matches("call ptr @agl_rt_list_sort(").count();
            match unsigned {
                Some(u) => {
                    assert!(ints.len() == 1 && by_cmp == 0, "{t}: {sort}");
                    assert!(ints[0].ends_with(&format!(", i32 {u})")), "{ints:?}");
                }
                None => assert!(ints.is_empty() && by_cmp == 1, "{t}: {sort}"),
            }
        }
    }

    #[test]
    fn a_loop_with_no_switch_point_asks_once_a_strip() {
        let pure = "  var s = 0\n  var i = 0\n  while i < n {\n    s = s + i\n    i = i + 1\n  }\n  for j in 0..<n {\n    s = s + j\n  }\n  for x in [n, n] {\n    s = s + x\n  }\n  return s\n";
        assert_eq!(checks(pure), stripped(task::STRIP, 3));
        assert!(task::ENTERED.contains(&format!("uge i32 %s, {}\n", task::STRIP)));
    }

    #[test]
    fn a_loop_whose_passes_call_a_function_has_short_strips() {
        let body = "  var s = 0\n  for j in 0..<n {\n    s = s + slow(j)\n  }\n  while slow(s) < n {\n    s = s + 1\n  }\n  let f = fn(x: Int) { x + n }\n  for j in 0..<n {\n    s = s + f(j)\n  }\n  return s\n";
        assert_eq!(checks(body), stripped(task::CALL_STRIP, 3));
    }

    /// A walk of characters asks at the end of a stretch of the text, no
    /// longer than a strip, or in each pass where that may be a long one.
    #[test]
    fn a_walk_of_characters_asks_once_a_stretch() {
        for (item, stretch, strips) in [
            ("i", Some(task::STRIP), vec![]),
            ("slow(i)", Some(task::CALL_STRIP), vec![]),
            (
                "[i, n].sort().len()",
                None,
                vec![Check::Strip(task::COSTLY_STRIP)],
            ),
        ] {
            let (_, ir) = emit(&format!(
                "fn slow(x: Int) -> Int {{\n  return x + 1\n}}\n\nfn run(n: Int) -> Int {{\n  var s = slow(n)\n  for (i, c) in f\"{{n}}\".chars().enumerate() {{\n    if c == 'a' {{\n      s = s + {item}\n    }}\n  }}\n  return s\n}}\n\n{MAIN}"
            ));
            let ir = ir.unwrap();
            assert!(!ir.contains("call ptr @agl_rt_str_chars"), "{item}");
            let mut want = vec![Check::Entry(task::ENTRY)];
            want.extend(strips);
            assert_eq!(counted(&ir), want, "{item}");
            for len in [task::STRIP, task::CALL_STRIP] {
                // Before the loop, and after each check.
                let of_len = ir.matches(&format!(", i64 {len}\n")).count();
                let times = if stretch == Some(len) { 2 } else { 0 };
                assert_eq!(of_len, times, "{item}: {len}");
            }
        }
    }

    /// What a member of the library costs decides how often a loop asks: a
    /// member it does not know is taken for a costly one.
    #[test]
    fn a_loop_whose_passes_call_the_library_asks_as_often_as_the_member_costs() {
        let run = |item: &str| {
            checks(&format!(
                "  var s = n\n  let m = Map.from([(n, n)])\n  let xs = [n, 2]\n  let o = Some(n)\n  let f = slow\n  let f2 = fn(mut y: Int) {{ y + n }}\n  var ys = xs\n  var ms = m\n  var os = collections.SortedMap.from([(n, n)])\n  var ts: collections.Slots<Int> = collections.Slots.empty()\n  let id = ts.insert(n)\n  var us: collections.Lru<Int, Int> = collections.Lru.sized(3)\n  var ss = Set.from([n])\n  for j in 0..<n {{\n    s = s + j + {item}\n  }}\n  return s + m.len() + xs.len() + o.map(f).or(1) + ys.update(0, f2).or(1) + ms.update(0, f2).or(1) + os.len() + ts.get(id).or(0) + us.len() + ss.pop().or(1)\n"
            ))
        };
        for (item, len) in [
            ("xs.len()", task::STRIP),
            ("xs.get(j).or(1).max(3)", task::STRIP),
            ("j.to_float().sqrt().floor().or(0)", task::STRIP),
            // A function in a local is called where no literal shows it.
            ("o.map(f).or(1)", task::CALL_STRIP),
            ("m.get(j).or(1)", task::CALL_STRIP),
            ("ys.update(j, f2).or(1)", task::CALL_STRIP),
            ("ms.update(j, f2).or(1)", task::CALL_STRIP),
            ("os.update(j, f2).or(1)", task::CALL_STRIP),
            ("ts.update(id, f2).or(1)", task::CALL_STRIP),
            ("us.update(j, f2).or(1)", task::CALL_STRIP),
            ("ss.pop().or(1)", task::CALL_STRIP),
            ("xs.sort().len()", task::COSTLY_STRIP),
            ("xs.map(f).len()", task::COSTLY_STRIP),
            ("Int.parse(\"12\").or(0)", task::COSTLY_STRIP),
            ("\"abc\".len()", task::COSTLY_STRIP),
            ("slow(xs.reverse().len())", task::COSTLY_STRIP),
        ] {
            let got: Vec<Check> = (run(item).into_iter())
                .filter(|c| matches!(c, Check::Strip(_)))
                .collect();
            assert_eq!(got.first(), Some(&Check::Strip(len)), "{item}");
        }
        let head = "  var i = 0\n  while i < [n].sort().len() {\n    i = i + 1\n  }\n  return i\n";
        assert_eq!(checks(head), stripped(task::COSTLY_STRIP, 1));
        let stepped =
            "  var s = 0\n  for x in [n].seq() {\n    s = s + [x].sort().len()\n  }\n  return s\n";
        assert_eq!(checks(stepped), stripped(task::COSTLY_STRIP, 1));
    }

    #[test]
    fn a_range_of_at_most_one_strip_counts_its_passes_once_at_entry() {
        let small = |range: &str, item: &str| {
            format!("  var s = n\n  for j in {range} {{\n    s = s + {item}\n  }}\n  return s\n")
        };
        assert_eq!(checks(&small("0..<4096", "j")), [Check::Entry(4096)]);
        assert_eq!(checks(&small("1..=9", "j")), [Check::Entry(9)]);
        assert_eq!(checks(&small("5..<5", "j")), []);
        assert_eq!(checks(&small("0..=4096", "j")), stripped(task::STRIP, 1));
        let calls = stripped(task::CALL_STRIP, 1);
        assert_eq!(checks(&small("0..<9", "slow(j)")), calls);
        let costly = stripped(task::COSTLY_STRIP, 1);
        assert_eq!(checks(&small("0..<9", "[j].sort().len()")), costly);
        let (_, ir) = emit(&format!(
            "fn run(n: Int) -> Int {{\n{}}}\n\n{MAIN}",
            small("0..<9", "j")
        ));
        let ir = ir.unwrap();
        let at = ir.find("call void @agl_entered(i32 9)").unwrap();
        assert!(at < ir.find("\nfbody").unwrap(), "before the first pass");
    }

    #[test]
    fn a_library_loop_that_calls_a_function_or_steps_a_seq_counts_its_passes() {
        let run = |e: &str| checks(&format!("  let xs = [n, 2]\n  return {e}\n"));
        for (e, loops) in [
            ("xs.map(slow).len()", 1),
            ("xs.par_map(slow).len()", 1),
            ("xs.filter(fn(x) { slow(x) > 1 }).len()", 1),
            ("xs.fold(0, fn(a, x) { a + slow(x) })", 1),
            ("xs.sort_by(slow).len()", 1),
            ("xs.reverse().len()", 0),
            ("xs.seq().fold(0, fn(a, x) { a + x })", 1),
            ("xs.seq().map(slow).to_list().len()", 1),
        ] {
            assert_eq!(run(e), stripped(task::CALL_STRIP, loops), "{e}");
        }
        let all = "  var xs = [n, 2]\n  var m = Map.from([(n, n)])\n  xs.update_all(fn(mut x) { x = slow(x) })\n  m.update_all(fn(_k, mut v) { v = slow(v) })\n  return xs.len() + m.len()\n";
        assert_eq!(checks(all), stripped(task::CALL_STRIP, 2));
        // The adapter steps the list again for each item it leaves out.
        for e in [
            "xs.seq().filter(fn(x) { x > 1 }).to_list().len()",
            "xs.seq().skip(1).to_list().len()",
        ] {
            let mut got = run(e);
            let skips = [
                Check::Strip(task::SKIP_STRIP),
                Check::Entry(task::SKIP_ADDS),
            ];
            let at = (got.windows(2).position(|w| *w == skips)).expect("the adapter's count");
            got.drain(at..at + 2);
            assert_eq!(got, stripped(task::CALL_STRIP, 1), "{e}");
        }
        let asks = task::STRIP / i128::from(task::SKIP_ADDS) * task::SKIP_STRIP;
        assert_eq!(asks, task::CALL_STRIP);
    }

    #[test]
    fn a_push_of_counted_storage_marks_it_when_the_list_is_marked() {
        let marks = |e: &str, x: &str| {
            let (_, ir) = emit(&format!(
                "fn run(n: Int) -> Int {{\n  var xs: List<{e}> = []\n  xs.push({x})\n  return xs.len() + n\n}}\n\n{MAIN}"
            ));
            ir.unwrap().matches("call void @agl_rt_mark_into(").count()
        };
        assert_eq!(marks("String", "f\"{n}\""), 1);
        assert_eq!(marks("Int", "n"), 0);
    }

    #[test]
    fn an_assignment_into_a_box_marks_counted_storage_when_the_box_is_marked() {
        let marks = |stmt: &str| {
            let (_, ir) = emit(&format!(
                "type A = {{ b: B, s: String }}\n\ntype B = {{ a: Option<A>, v: Int, s: String }}\n\nfn run(n: Int) -> Int {{\n  var x = A(b: B(a: None, v: n, s: \"\"), s: \"\")\n  {stmt}\n  return x.b.v\n}}\n\n{MAIN}"
            ));
            ir.unwrap().matches("call void @agl_rt_mark_into(").count()
        };
        assert_eq!(marks("x.b.s = f\"{n}\""), 1);
        assert_eq!(marks("x.b.a = None"), 1);
        assert_eq!(marks("x.b.v = n"), 0);
        assert_eq!(marks("x.s = f\"{n}\""), 0);
    }

    #[test]
    fn a_mutating_call_through_a_box_marks_the_place_after_the_write() {
        // `Int` elements and a callee writing a root mark nothing
        // themselves: each count is the place's own marks, a call's one
        // after it returns and one as a trap unwinds it.
        const MARK: &str = "call void @agl_rt_mark_into(";
        // The count of marks, and whether `write` (the member's runtime
        // call or the callee's) comes after the last box is made unique
        // and before the mark.
        let marks = |stmt: &str, write: &str| {
            let import = if stmt.contains("stream.") {
                "import std.stream\n\n"
            } else {
                ""
            };
            let (_, ir) = emit(&format!(
                "{import}type A = {{ b: B, items: List<Int> }}\n\ntype B = {{ a: Option<A>, items: List<Int>, m: Map<Int, Int>, buf: Bytes, lists: List<List<Int>>, by: Map<Int, List<Int>> }}\n\nfn add(l: mut List<Int>, n: Int) {{\n  l.push(n)\n}}\n\nfn run(n: Int) -> Int {{\n  let e: Map<Int, Int> = Map.from([])\n  var x = A(b: B(a: None, items: [], m: e, buf: Bytes.empty(), lists: [], by: Map.from([])), items: [])\n  {stmt}\n  return x.b.items.len() + x.items.len()\n}}\n\n{MAIN}"
            ));
            let ir = ir.unwrap();
            let tail = ir
                .rfind("@agl_rt_box_unique(")
                .and_then(|b| ir.get(b..))
                .unwrap_or("");
            let ordered = tail
                .find(write)
                .zip(tail.find(MARK))
                .is_some_and(|(w, m)| w < m);
            (ir.matches(MARK).count(), ordered)
        };
        let list = "@agl_rt_list_";
        assert_eq!(marks("x.b.items.push(n)", list), (1, true));
        assert_eq!(marks("add(mut x.b.items, n)", " @f"), (2, true));
        assert_eq!(
            marks("x.b.m.insert(n, n)", "@agl_rt_table_insert("),
            (1, true)
        );
        assert_eq!(
            marks("let _ = x.b.m.remove(n)", "@agl_rt_table_remove("),
            (1, true)
        );
        assert_eq!(
            marks("let _ = x.b.m.pop()", "@agl_rt_table_pop("),
            (1, true)
        );
        // `update` marks the item too, in its buffer: after the call and
        // when it traps.
        assert_eq!(
            marks("let _ = x.b.lists.update(n, fn(mut l) { l.push(n) })", list),
            (3, true)
        );
        assert_eq!(
            marks(
                "let _ = x.b.by.update(n, fn(mut l) { l.push(n) })",
                "@agl_rt_table_at("
            ),
            (3, true)
        );
        // So does `update_all`, each item, and the collection before them.
        assert_eq!(
            marks("x.b.lists.update_all(fn(mut l) { l.push(n) })", list),
            (3, true)
        );
        assert_eq!(
            marks(
                "x.b.by.update_all(fn(k, mut l) { l.push(k) })",
                "@agl_rt_table_unique("
            ),
            (3, true)
        );
        // A function value's call: the write is the indirect call, whose
        // callee is taken out of the value first.
        assert_eq!(
            marks(
                "let f = fn(mut l: List<Int>, k: Int) -> () { l.push(k) }\n  f(mut x.b.items, n)",
                "= extractvalue"
            ),
            (2, true)
        );
        assert_eq!(
            marks(
                "let src = stream.memory(\"ab\".to_bytes())\n  match src.fill(mut x.b.buf, max: 1) {\n    Ok(_) => {},\n    Err(Cancelled) => {},\n    Err(stream.File(_)) => {},\n    Err(stream.Net(_)) => {},\n    Err(stream.Ended) => {},\n    Err(stream.Failed(_)) => {},\n  }",
                "@agl_rt_memory_fill("
            ),
            (1, true)
        );
        assert_eq!(marks("x.items.push(n)", list).0, 0);
        assert_eq!(marks("add(mut x.items, n)", " @f").0, 0);
    }

    #[test]
    fn a_slots_write_marks_its_item_and_the_place_under_a_box() {
        // `let _ = {on}.insert({item})`: an item that holds a count is
        // marked when the entries are, and the table when its box is.
        let marks = |t: &str, item: &str, on: &str| {
            let (_, ir) = emit(&format!(
                "import std.collections\n\ntype A = {{ b: B, s: collections.Slots<{t}> }}\n\ntype B = {{ a: Option<A>, s: collections.Slots<{t}> }}\n\nfn run(n: Int) -> Int {{\n  var x = A(b: B(a: None, s: collections.Slots.empty()), s: collections.Slots.empty())\n  let _ = {on}.insert({item})\n  return x.b.s.len() + x.s.len()\n}}\n\n{MAIN}"
            ));
            ir.unwrap().matches("call void @agl_rt_mark_into(").count()
        };
        assert_eq!(marks("String", "f\"{n}\"", "x.b.s"), 2);
        assert_eq!(marks("String", "f\"{n}\"", "x.s"), 1);
        assert_eq!(marks("Int", "n", "x.b.s"), 1);
        assert_eq!(marks("Int", "n", "x.s"), 0);
    }

    #[test]
    fn an_update_marks_its_item_and_the_place_under_a_box() {
        // The item as the call returns and as a trap unwinds it, and the
        // collection when its box is.
        let marks = |c: &str, made: &str, on: &str| {
            let (_, ir) = emit(&format!(
                "import std.collections\n\ntype N = {{ l: List<Int>, up: Option<N> }}\n\ntype A = {{ b: B, s: collections.{c} }}\n\ntype B = {{ a: Option<A>, s: collections.{c} }}\n\nfn run(n: Int) -> Int {{\n  let e: collections.{c} = collections.{made}\n  var x = A(b: B(a: None, s: e), s: e)\n  let ids: List<{key}> = []\n  for id in ids {{\n    let _ = {on}.update(id, fn(mut i) {{ i.l.push(n) }})\n  }}\n  return x.b.s.len() + x.s.len()\n}}\n\n{MAIN}",
                key = match c {
                    "Slots<N>" => "collections.Id<N>",
                    _ => "Int",
                }
            ));
            ir.unwrap().matches("call void @agl_rt_mark_into(").count()
        };
        for (c, made) in [
            ("SortedMap<Int, N>", "SortedMap.empty()"),
            ("Slots<N>", "Slots.empty()"),
            ("Lru<Int, N>", "Lru.sized(2)"),
        ] {
            assert_eq!(marks(c, made, "x.b.s"), 3, "{c}");
            assert_eq!(marks(c, made, "x.s"), 2, "{c}");
        }
    }

    #[test]
    fn a_queue_write_marks_its_item_and_the_place_under_a_box() {
        // `{on}.push…({item})`: the item of a `Deque` is marked when the ring
        // is, that of a `Heap` by `agl_rt_heap_push`, and either value when
        // its box is.
        let marks = |queue: &str, push: &str, t: &str, item: &str, on: &str| {
            let q = format!("collections.{queue}<{t}>");
            let empty = format!("collections.{queue}.empty()");
            let (_, ir) = emit(&format!(
                "import std.collections\n\ntype A = {{ b: B, s: {q} }}\n\ntype B = {{ a: Option<A>, s: {q} }}\n\nfn run(n: Int) -> Int {{\n  var x = A(b: B(a: None, s: {empty}), s: {empty})\n  {on}.{push}({item})\n  return x.b.s.len() + x.s.len()\n}}\n\n{MAIN}"
            ));
            ir.unwrap().matches("call void @agl_rt_mark_into(").count()
        };
        let text = "f\"{n}\"";
        for push in ["push_back", "push_front"] {
            assert_eq!(marks("Deque", push, "String", text, "x.b.s"), 2);
            assert_eq!(marks("Deque", push, "String", text, "x.s"), 1);
            assert_eq!(marks("Deque", push, "Int", "n", "x.b.s"), 1);
            assert_eq!(marks("Deque", push, "Int", "n", "x.s"), 0);
        }
        // A `SortedSet`'s by `agl_rt_tree_insert`.
        for (queue, push) in [("Heap", "push"), ("SortedSet", "insert")] {
            assert_eq!(marks(queue, push, "String", text, "x.b.s"), 1);
            assert_eq!(marks(queue, push, "String", text, "x.s"), 0);
        }
    }

    #[test]
    fn an_lru_write_marks_its_item_and_the_place_under_a_box() {
        // `{on}.{call}`: `insert` marks the item it stores when the entries
        // are, for a key it holds and for a new one, and each write the
        // value when its box is.
        let marks = |t: &str, call: &str, on: &str| {
            let c = format!("collections.Lru<{t}, Int>");
            let (_, ir) = emit(&format!(
                "import std.collections\n\ntype A = {{ b: B, s: {c} }}\n\ntype B = {{ a: Option<A>, s: {c} }}\n\nfn none() -> {c} {{\n  collections.Lru.sized(2)\n}}\n\nfn run(n: Int) -> Int {{\n  var x = A(b: B(a: None, s: none()), s: none())\n  let _ = {on}.{call}\n  return x.b.s.len() + x.s.len()\n}}\n\n{MAIN}"
            ));
            ir.unwrap().matches("call void @agl_rt_mark_into(").count()
        };
        assert_eq!(marks("String", "insert(f\"{n}\", n)", "x.b.s"), 3);
        assert_eq!(marks("String", "insert(f\"{n}\", n)", "x.s"), 2);
        assert_eq!(marks("Int", "insert(n, n)", "x.b.s"), 1);
        assert_eq!(marks("Int", "insert(n, n)", "x.s"), 0);
        for call in ["get(f\"{n}\")", "remove(f\"{n}\")"] {
            assert_eq!(marks("String", call, "x.b.s"), 1);
            assert_eq!(marks("String", call, "x.s"), 0);
        }
    }

    #[test]
    fn the_hash_helper_takes_each_type_the_eq_helper_takes() {
        // One of each arm of `eq_body` and `eq_at`, as a key and by `==`.
        let types = "Int UInt8 Bool Float Float32 String Bytes () time.Duration time.Instant \
             rand.Seeded List<Int> Map<Int,String> Set<String> (Int,String) Option<Int> \
             Result<Int,Dog|Cat> Tree Pet Box<List<Float>> collections.Slots<Int> \
             collections.Id<Int> collections.Deque<Tree> collections.Heap<Int> \
             collections.Lru<Tree,Pet> collections.SortedMap<Int,Tree> \
             collections.SortedSet<String> json.Value";
        for t in types.split_whitespace() {
            let of = |expr: &str| {
                let (_, ir) = emit(&format!(
                    "import std.collections\nimport std.json\nimport std.rand\nimport std.time\n\ntype Dog = {{ name: String }}\n\ntype Cat = {{ name: String }}\n\ntype Tree =\n  | Leaf(n: Int)\n  | Branch(subs: List<Tree>)\n\ntype Pet = {{ tree: Tree, tag: Option<(Int, Bool)>, at: Option<time.Instant> }}\n\ntype Box<T> = {{ item: T }}\n\ntype Two<T> = {{ x: T, y: T }}\n\ntype Uses = {{ a: json.Value, b: rand.Seeded, c: time.Instant }}\n\nfn same(c: collections.Lru<{t}, Int>, p: Two<{t}>) -> Bool {{\n  {expr}\n}}\n\nfn held(f: fn(collections.Lru<{t}, Int>, Two<{t}>) -> Bool) -> Int {{ 1 }}\n\nfn run(n: Int) -> Int {{\n  n + held(same)\n}}\n\n{MAIN}"
                ));
                ir.map(|ir| ir.contains("call i64 @agl_rt_lru_find("))
            };
            let hash = of("c.has(p.x)");
            assert!(matches!(hash, Ok(true)), "{t}: no lookup");
            assert!(of("p.x == p.y").is_ok(), "{t}: no ==");
        }
    }

    #[test]
    fn a_trap_through_a_call_marks_the_place_under_a_box_it_wrote() {
        // The cleanup pads of `change`, whose body is `stmts`: each is whether
        // it marks a place, before any release.
        let pads = |stmts: &str| -> Vec<bool> {
            let text = func_ir(
                &format!(
                    "type A = {{ b: B, items: List<Int> }}\n\ntype B = {{ a: Option<A>, items: List<Int>, more: List<Int> }}\n\nfn add(l: mut List<Int>, n: Int) {{\n  l.push(n)\n}}\n\nfn lose(l: mut List<Int>, n: Int) -> Never {{\n  l.push(n)\n  assert false, \"lost\"\n}}\n\nfn one(n: Int) -> Int {{\n  return n + 1\n}}\n\nfn change(x: mut A, n: Int) {{\n  {stmts}\n}}\n\nfn run(n: Int) -> Int {{\n  var x = A(b: B(a: None, items: [], more: []), items: [])\n  change(mut x, n)\n  return x.b.items.len()\n}}\n\n{MAIN}"
                ),
                "change",
            );
            text.split("landingpad { ptr, i32 } cleanup")
                .skip(1)
                .map(|p| {
                    let pad = p.split("resume {").next().unwrap_or("");
                    let mark = pad.find("@agl_rt_mark_into(");
                    let release = pad.find("call void @h").or(pad.find("_release"));
                    assert!(
                        mark.is_none() || release.is_none() || mark < release,
                        "marks first: {pad}"
                    );
                    mark.is_some()
                })
                .collect()
        };
        // `change` holds nothing: only a call that marks has a pad.
        assert_eq!(pads("let _ = one(n)\n  add(mut x.items, n)"), [false; 0]);
        assert_eq!(pads("add(mut x.b.items, n)"), [true]);
        // Two places, and one place twice: a pad each.
        assert_eq!(
            pads("add(mut x.b.items, n)\n  add(mut x.b.more, n)\n  add(mut x.b.items, n)"),
            [true; 3]
        );
        assert_eq!(
            pads(
                "let f = fn(mut l: List<Int>, k: Int) -> () { l.push(k + n) }\n  f(mut x.b.items, n)"
            )
            .into_iter()
            .filter(|m| *m)
            .count(),
            1
        );
        assert_eq!(pads("if n > 0 {\n    lose(mut x.b.items, n)\n  }"), [true]);
        // Holding a list, a call that marks shares no pad with one that
        // does not.
        let held = pads(
            "let ys = [n]\n  let _ = one(ys.len())\n  add(mut x.b.items, n)\n  let _ = one(ys.len())",
        );
        assert_eq!(held.iter().filter(|m| **m).count(), 1);
        assert_eq!(held.iter().filter(|m| !**m).count(), 1);
    }

    #[test]
    fn a_pattern_over_an_assigned_place_retains_its_bindings_not_the_value() {
        let retains = |arm: &str| {
            let (_, ir) = emit(&format!(
                "type S = {{ items: List<Int>, name: String }}\n\nfn run(n: Int) -> Int {{\n  var s = S(items: [n], name: f\"{{n}}\")\n  {arm}\n  return s.items.len()\n}}\n\n{MAIN}"
            ));
            ir.unwrap().matches("retain").count()
        };
        let none = retains("s.items.push(n)");
        let wild = retains("match s {\n    S(items: _, name: _) => { s.items.push(n) },\n  }");
        let bound =
            retains("match s {\n    S(items: xs, name: _) => { s.items.push(xs.len()) },\n  }");
        assert_eq!(wild, none);
        assert!(bound > none, "{bound} retains, {none} without the match");
        let stays = |head: &str| {
            let (_, ir) = emit(&format!(
                "type S = {{ items: List<Int>, name: String }}\n\nfn run(n: Int) -> Int {{\n  let s = S(items: [n], name: f\"{{n}}\")\n  let k = {head}\n  return k + s.items.len()\n}}\n\n{MAIN}"
            ));
            ir.unwrap().matches("retain").count()
        };
        // Over a place nothing assigns, a binding borrows.
        assert_eq!(
            stays("match s {\n    S(items: xs, name: _) => n + xs.len(),\n  }"),
            stays("match s {\n    S(items: _, name: _) => n,\n  }")
        );
    }

    /// A pass may go past a switch point that its body holds, so only one
    /// that begins each pass stands for the check.
    #[test]
    fn a_loop_has_no_check_only_where_each_pass_begins_with_a_switch_point() {
        let checks = |body: &str| {
            let (_, ir) = emit(&format!(
                "import std.task\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {{\n  let (tx, rx) = task.channel<Int>(io, capacity: 1)\n  var i: Int = args.len()\n{body}  tx.close(io)\n  let _ = rx.recv(io)?\n  return Ok(())\n}}\n"
            ));
            counted(&ir.unwrap())
        };
        let begins = "  while let Some(x) = rx.recv(io)? {\n    i = i + x\n  }\n  io.console.print(f\"{i}\")?\n";
        assert_eq!(checks(begins), []);
        for passed in [
            "  while i < 9 {\n    if i < 0 {\n      io.console.print(\"x\")?\n    }\n    i = i + 1\n  }\n",
            "  while let Some(x) = if i < 9 { Some(i) } else { rx.recv(io)? } {\n    i = x + 1\n  }\n",
        ] {
            assert_eq!(checks(passed), stripped(task::STRIP, 1), "{passed}");
        }
    }

    #[test]
    fn a_read_that_asks_a_package_source_again_counts_the_fills() {
        let (_, ir) = emit(
            "import std.stream\n\npub resource type Src = { left: Int }\n\npub fn Src.fill(mut self, buffer: mut Bytes; max: Positive)\n  -> Result<Option<Positive>, stream.Error | Cancelled>\n{\n  if self.left == 0 {\n    return Ok(None)\n  }\n  self.left = self.left - 1\n  buffer = \"x\".to_bytes()\n  return Ok(Some(1))\n}\n\nimpl stream.Source for Src\n\npub fn main(io: Io, args: List<String>) -> Result<(), stream.Error | Cancelled> {\n  let r = stream.Reader.over(take Src(args.len()))\n  let all = r.read_all(max: 9)?\n  io.console.print(f\"{all.len()}\")?\n  return Ok(())\n}\n",
        );
        assert_eq!(counted(&ir.unwrap()), stripped(task::CALL_STRIP, 1));
    }

    #[test]
    fn a_refusal_spells_the_type_and_says_where() {
        let (prog, ir) = emit(&format!(
            "fn run(n: Int) -> Int {{\n  return f([n].seq(), k: n)\n}}\n\nfn f(xs: Seq<Int>; k: Int) -> Int\n  requires k > 0\n{{\n  return 1\n}}\n\n{MAIN}"
        ));
        let e = ir.unwrap_err();
        let text = e.text(&prog);
        assert!(text.contains("src/main.agl:"), "{text}");
        assert!(!text.contains("Named {"), "{text}");
        // A contract report of a `Seq` argument is still refused.
        assert!(text.contains("`Seq<Int>`"), "{text}");
        assert!(text.ends_with("is not compiled yet"), "{text}");
    }

    #[test]
    fn a_queued_printer_refuses_at_the_expression_that_asked_for_it() {
        let (prog, ir) = emit(
            "fn f(xs: List<Seq<Int>>; k: Int) -> Int\n  requires k > 0\n{\n  return 1\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  let _ = f([[1].seq()], k: args.len())\n  return Ok(())\n}\n",
        );
        let text = ir.unwrap_err().text(&prog);
        assert!(
            // The `requires` clause whose report queued the list printer.
            text.starts_with("agl: src/main.agl:4:3: a contract report showing `Seq<Int>`"),
            "{text}"
        );
    }

    #[test]
    fn an_internal_error_node_stops_the_program_at_run_time() {
        let (mut prog, ir) = emit(&format!(
            "fn run(n: Int) -> Int {{\n  return n\n}}\n\n{MAIN}"
        ));
        assert!(ir.is_ok());
        let f = prog
            .funcs
            .iter_mut()
            .find(|f| f.name.ends_with("run"))
            .unwrap();
        f.body = Expr::Unsupported {
            what: "internal error: x".into(),
            loc: f.loc,
        };
        let ir = module(&prog, OPTS).unwrap();
        assert!(ir.contains("call void @agl_rt_stop(ptr"), "{ir}");
    }

    #[test]
    fn an_error_union_widens_into_a_wider_one() {
        let (_, ir) = emit(&format!(
            "pub type A = | Low(n: Int)\n\npub type B = | High(n: Int)\n\nfn c(n: Int) -> Result<Int, A | B> {{\n  if n > 2 {{\n    return Err(High(n))\n  }}\n  if n < 0 {{\n    return Err(Low(n))\n  }}\n  return Ok(n)\n}}\n\nfn d(n: Int) -> Result<Int, A | B | Cancelled> {{\n  let v = c(n)?\n  if v == 1 {{\n    return Err(Cancelled)\n  }}\n  return Ok(v)\n}}\n\nfn run(n: Int) -> Int {{\n  match d(n) {{\n    Ok(v) => v,\n    Err(Low(n)) => n,\n    Err(High(n)) => n,\n    Err(Cancelled) => 0,\n  }}\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        assert!(ir.contains("select i1"), "the tag is remapped");
        assert!(ir.contains("load [2 x i64]"), "the payload is copied");
    }

    #[test]
    fn a_stack_is_a_power_of_two_long_from_1_mib_to_4_gib() {
        assert_eq!(stack_len(0), 1 << 20);
        assert_eq!(stack_len(1 << 20), 1 << 20);
        assert_eq!(stack_len((1 << 20) + 1), 1 << 21);
        assert_eq!(stack_len(1 << 32), 1 << 32);
        assert_eq!(stack_len(usize::MAX), 1 << 32);
    }

    #[test]
    fn emitted_code_and_the_runtime_agree_on_a_stack_s_length() {
        let opts = Options {
            stack_bytes: 3 << 20,
            ..OPTS
        };
        let (prog, _) = emit(&format!(
            "fn run(n: Int) -> Int {{\n  return n\n}}\n\n{MAIN}"
        ));
        let ir = module(&prog, opts).unwrap();
        assert!(
            ir.contains("@agl_stack_mask = constant i64 4194303\n"),
            "{ir}"
        );
        assert!(ir.contains("%last = or i64 %sp, 4194303\n"), "{ir}");
        let read = (ir.lines()).find(|l| l.contains("call i64 @llvm.read_register.i64("));
        assert!(
            read.is_some_and(|l| l.ends_with(" memory(none)")),
            "a function reads its stack pointer once: {read:?}"
        );
    }

    #[test]
    fn a_call_opens_and_closes_its_frame_inline() {
        let (_, ir) = emit(&format!(
            "fn run(n: Int) -> Int {{\n  if n < 2 {{\n    return n\n  }}\n  return run(n - 1) + run(n - 2)\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        // Each frame opens and closes with the depth read before it, in order.
        let depths = |call: &str, end: char| -> Vec<String> {
            (ir.lines().filter(|l| l.contains(call)))
                .map(|l| l.trim().trim_end_matches(')'))
                .map(|l| l.rsplit(end).next().unwrap_or(l).to_owned())
                .collect()
        };
        let pushed: Vec<String> = (ir.lines())
            .filter_map(|l| l.trim().split_once(" = call i64 @agl_depth("))
            .map(|(d, _)| d.to_owned())
            .collect();
        assert_eq!(pushed.len(), 3, "two in `run`, one in `main`");
        let opened: Vec<&str> = (ir.lines())
            .filter_map(|l| l.split_once(" = call i1 @agl_push(i64 "))
            .filter_map(|(_, args)| args.split(',').next())
            .collect();
        assert_eq!(opened, pushed);
        assert_eq!(depths("call void @agl_pop(", ' '), pushed);
    }

    #[test]
    fn requires_past_the_64th_are_always_checked() {
        let clauses: String = (0..66).map(|i| format!("  requires k != {i}\n")).collect();
        let (_, ir) = emit(&format!(
            "fn run(n: Int) -> Int {{\n  return f(n, k: n + 100)\n}}\n\nfn f(n: Int; k: Int) -> Int\n{clauses}{{\n  return n\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        assert_eq!(ir.matches("and i64 %proved").count(), 64);
        assert_eq!(ir.matches("call void @agl_rt_trap(ptr").count(), 66);
    }

    #[test]
    fn intrinsics_and_printers_are_declared_once() {
        let (_, ir) = emit(&format!(
            "type Q = {{ s: String, n: Int }}\n\nfn f(q: Q; k: Int) -> Int\n  requires k > 0\n{{\n  return q.n + k + 1\n}}\n\nfn g(q: Q; k: Int) -> Int\n  requires k > 1\n{{\n  return q.n + k + 2\n}}\n\nfn run(n: Int) -> Int {{\n  let q = Q(s: \"x\", n: n)\n  return f(q, k: n) + g(q, k: n)\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        assert_eq!(
            ir.matches("declare { i64, i1 } @llvm.sadd.with.overflow.i64")
                .count(),
            1
        );
        let printers: Vec<&str> = ir
            .lines()
            .filter(|l| l.starts_with("define private %str @r"))
            .collect();
        // `Q`, `String` and `Int`, one printer each.
        assert_eq!(printers.len(), 3, "{printers:#?}");
    }

    #[test]
    fn seq_thunks_are_emitted_once_per_kind_and_types() {
        let (_, ir) = emit(&format!(
            "fn run(n: Int) -> Int {{\n  let a = Seq.range(from: 0, to: n).map(fn(x) {{ x + 1 }}).count()\n  let b = Seq.range(from: 1, to: n).map(fn(x) {{ x * 2 }}).count()\n  return a + b\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        let starts: Vec<&str> = ir
            .lines()
            .filter(|l| {
                l.starts_with("define private { ptr, ptr } @sq") && l.contains("s(ptr %env")
            })
            .collect();
        // `range` and `map` once each, though each is used twice.
        assert_eq!(starts.len(), 2, "{starts:#?}");
    }

    #[test]
    fn a_frame_does_not_grow_with_each_concatenation() {
        let parts = "{n}-".repeat(40);
        let (_, ir) = emit(&format!(
            "fn run(n: Int) -> String {{\n  let a = f\"{parts}\"\n  let b = f\"{parts}\"\n  return f\"{{a}}{{b}}\"\n}}\n\n{MAIN}"
        ));
        // The 40 texts made for a literal are held in its array of parts, not
        // in slots; the bound counts the locals and `main`'s slots too.
        let ir = ir.unwrap();
        let slots = ir.matches("= alloca %str").count();
        assert!(slots <= 12, "{slots} string slots");
        assert_eq!(ir.matches("= alloca [80 x %str]").count(), 1);
    }

    #[test]
    fn an_f_literal_joins_its_parts_once_and_only_borrows_a_place() {
        let (_, ir) = emit(&format!(
            "fn run(n: Int) -> String {{\n  var s = f\"{{n}}\"\n  s = f\"<{{s}}-{{s}}>\"\n  return f\"[{{s}}+{{n}}]\"\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        let run = ir
            .split("\n; ")
            .find(|f| f.lines().next().is_some_and(|l| l.ends_with("run")))
            .and_then(|f| f.split("\n}\n").next())
            .expect("`run` is emitted");
        assert_eq!(run.matches("call void @agl_rt_str_parts(").count(), 2);
        assert_eq!(run.matches("@agl_rt_concat(").count(), 0);
        assert_eq!(run.matches("@agl_rt_str_retain(").count(), 0, "{run}");
        // Two literals of five parts, one array.
        assert_eq!(run.matches("alloca [5 x %str]").count(), 1);
    }

    #[test]
    fn a_hold_slot_reused_for_another_type_gets_its_own_cleanup_pad() {
        let (_, ir) = emit(&format!(
            "fn one(xs: List<Int>) -> Int {{\n  return xs.len()\n}}\n\nfn two(xs: List<String>) -> Int {{\n  return xs.len()\n}}\n\nfn run(n: Int) -> Int {{\n  let a = one([n])\n  let b = two([\"x\"])\n  return a + b\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        let run = ir
            .split("\n; ")
            .find(|f| f.lines().next().is_some_and(|l| l.ends_with("run")))
            .and_then(|f| f.split("\n}\n").next())
            .expect("`run` is emitted");
        // Each call unwinds with its made argument held in the same slot:
        // a `List<Int>`, then a `List<String>`, so two pads.
        assert_eq!(run.matches("landingpad { ptr, i32 } cleanup").count(), 2);
    }

    #[test]
    fn calls_in_a_frame_that_holds_a_list_share_one_cleanup_pad() {
        let (_, ir) = emit(&format!(
            "fn one(n: Int) -> Int {{\n  return n + 1\n}}\n\nfn run(n: Int) -> Int {{\n  let xs = [n, n]\n  let a = one(n)\n  let b = one(a)\n  return a + b + xs.len()\n}}\n\n{MAIN}"
        ));
        let ir = ir.unwrap();
        let func = |name: &str| {
            ir.split("\n; ")
                .find(|f| f.lines().next().is_some_and(|l| l.ends_with(name)))
                .and_then(|f| f.split("\n}\n").next())
                .unwrap_or_else(|| panic!("`{name}` is emitted"))
        };
        let run = func("run");
        // Both calls to `one` hold `xs`, and so does each raise; the frame
        // names the personality and has one pad, which releases and resumes.
        assert!(run.contains("personality ptr @agl_rt_personality"));
        assert_eq!(run.matches(" = invoke i64 @f").count(), 2);
        assert_eq!(run.matches("landingpad { ptr, i32 } cleanup").count(), 1);
        assert_eq!(run.matches("resume { ptr, i32 }").count(), 1);
        // `one` holds nothing: plain calls, no personality.
        let one = func("one");
        assert!(!one.contains("personality"));
        assert!(one.contains("call void @agl_raise()"));
    }

    #[test]
    fn a_literal_that_takes_a_resource_sets_taken_before_anything_unwinds() {
        let (_, ir) = emit(
            "resource type Up requires finish = { name: String, parts: List<String> }\n\nfn Up.finish(take self) -> Int {\n  self.name.len()\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  let u = Up(name: f\"a{args.len()}\", parts: [])\n  let n = io.group(fn(g) { u.finish() })\n  io.console.print(f\"{n}\")?\n  return Ok(())\n}\n",
        );
        let ir = ir.unwrap();
        let lam = ir
            .split("\n; ")
            .find(|f| f.lines().next().is_some_and(|l| l.contains("<lambda")))
            .and_then(|f| f.split("\n}\n").next())
            .unwrap();
        // The flag is set before the literal's first call or invoke.
        let set = lam.find("store i8 1, ptr").unwrap();
        let first_call = lam.find(" call ").into_iter().chain(lam.find(" invoke "));
        assert!(first_call.min().is_none_or(|c| set < c));
        // The environment's drop abandons the taken capture only while
        // the flag is 0.
        assert!(ir.contains("icmp eq i8"));
        assert!(ir.contains("untaken"));
    }

    #[test]
    fn a_taken_mask_bit_past_the_64th_is_never_set() {
        assert!(closure::is_taken(1, 0));
        assert!(!closure::is_taken(1, 1));
        assert!(closure::is_taken(1 << 63, 63));
        assert!(!closure::is_taken(u64::MAX, 64));
    }

    #[test]
    fn a_taken_bit_reads_back_as_its_capture_alone() {
        assert_eq!(closure::taken_bit(63), Some(1 << 63));
        assert_eq!(closure::taken_bit(64), None);
        for i in 0..64 {
            let bit = closure::taken_bit(i).unwrap();
            for j in 0..=64 {
                assert_eq!(closure::is_taken(bit, j), i == j, "bit {i}, capture {j}");
            }
        }
    }

    #[test]
    fn a_limit_past_i64_is_clamped() {
        assert_eq!(i64_of(usize::MAX), i64::MAX);
        assert_eq!(i64_of(1 << 63), i64::MAX);
        assert_eq!(i64_of(50_000), 50_000);
    }

    /// The emitted text of function `name` in the module for `body`,
    /// from its `; name` comment to its closing brace (#716).
    fn func_ir(body: &str, name: &str) -> String {
        func_text(&emit(body).1.unwrap(), name)
    }

    /// The text of function `app.<name>` in module text `ir`.
    fn func_text(ir: &str, name: &str) -> String {
        let comment = format!("app.{name}");
        ir.split("\n; ")
            .find(|f| f.lines().next() == Some(comment.as_str()))
            .and_then(|f| f.split("\n}\n").next())
            .unwrap_or_else(|| panic!("`{name}` is emitted"))
            .to_string()
    }

    /// How many lines of `f` hold every one of `parts`.
    fn lines_with(f: &str, parts: &[&str]) -> usize {
        f.lines()
            .filter(|l| parts.iter().all(|p| l.contains(p)))
            .count()
    }

    /// `main` calling `f(args.len())`, for a test whose `f` takes a
    /// `Natural`.
    const MAIN_F: &str = "pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  let r = f(args.len())\n  io.console.print(f\"{r}\")?\n  return Ok(())\n}\n";

    /// Overflow intrinsic calls in `f`.
    fn intrinsics(f: &str) -> usize {
        lines_with(f, &[".with.overflow.i"])
    }

    #[test]
    fn a_counter_below_its_bound_steps_with_no_check() {
        // DOC-SPEC 12 for-loop and `while` rows: `i + 1` is proved; the
        // sum into a `var` is not, since a `var` has its type's range.
        let f = func_ir(
            &format!(
                "fn run(n: Int) -> Int {{\n  var s = 0\n  for i in 0..<n {{\n    let a = i + 1\n    s = s + a\n  }}\n  return s\n}}\n\n{MAIN}"
            ),
            "run",
        );
        assert_eq!(intrinsics(&f), 1, "{f}");
        let f = func_ir(
            &format!(
                "fn run(n: Int) -> Int {{\n  var i = 0\n  var acc = 0\n  while i < n {{\n    acc = acc + 1\n    i = i + 1\n  }}\n  return acc\n}}\n\n{MAIN}"
            ),
            "run",
        );
        assert_eq!(intrinsics(&f), 1, "{f}");
    }

    #[test]
    fn a_proved_abs_has_no_minimum_compare() {
        let src = |guard: &str| {
            format!(
                "fn g(x: Int8) -> Int8 {{\n  if {guard} {{\n    return x.abs()\n  }}\n  return 0\n}}\n\nfn run(n: Int) -> Int {{\n  return Int(g(Int8.truncate(n)))\n}}\n\n{MAIN}"
            )
        };
        let proved = func_ir(&src("x > -128"), "g");
        assert_eq!(
            lines_with(&proved, &["icmp eq i8", ", -128"]),
            0,
            "{proved}"
        );
        let kept = func_ir(&src("x < 100"), "g");
        assert_eq!(lines_with(&kept, &["icmp eq i8", ", -128"]), 1, "{kept}");
    }

    /// The shift-count guards in `f` for `x.<op>(<count>)` on `ty`.
    fn shift_guards(ty: &str, op: &str, count: &str) -> usize {
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  let x: {ty} = {ty}.truncate(k + 3)\n  return Int(x.{op}({count}))\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        lines_with(&f, &["icmp uge i64"])
    }

    #[test]
    fn a_shift_count_proved_below_the_width_has_no_guard() {
        assert_eq!(shift_guards("Int", "shift_left", "3"), 0);
        assert_eq!(shift_guards("Int", "shift_right", "k % 64"), 0);
        assert_eq!(shift_guards("Int8", "shift_left", "k % 8"), 0);
        assert_eq!(shift_guards("Int8", "shift_right", "k % 8"), 0);
        assert_eq!(shift_guards("UInt8", "shift_left", "k % 8"), 0);
    }

    #[test]
    fn a_shift_count_that_may_reach_the_width_keeps_its_guard() {
        assert_eq!(shift_guards("Int", "shift_right", "k % 65"), 1);
        assert_eq!(shift_guards("Int8", "shift_left", "k % 9"), 1);
        assert_eq!(shift_guards("UInt8", "shift_left", "k % 9"), 1);
        assert_eq!(shift_guards("Int", "shift_left", "k"), 1);
        // A narrowing ends at an assignment (DOC-SPEC 12).
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  var c = k\n  if c < 8 {{\n    c = c + 60\n    return 5.shift_left(c)\n  }}\n  return 0\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(lines_with(&f, &["icmp uge i64"]), 1, "{f}");
        // Below the width on loop entry, past it on the second pass.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  var r = 0\n  var c = k\n  if c < 8 {{\n    for _ in 0..<2 {{\n      r = r + 5.shift_left(c)\n      c = c + 70\n    }}\n  }}\n  return r\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(lines_with(&f, &["icmp uge i64"]), 1, "{f}");
    }

    #[test]
    fn an_assert_drops_the_guard_it_proves_and_stays_itself() {
        // DOC-SPEC 12: the assertion narrows the rest of its block, and is
        // still checked at run time.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  assert k < 8, \"small\"\n  return 5.shift_left(k)\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(lines_with(&f, &["icmp uge i64"]), 0, "{f}");
        assert_eq!(lines_with(&f, &["icmp slt i64", ", 8"]), 1, "{f}");
        assert_eq!(lines_with(&f, &["@agl_rt_trap("]), 1, "{f}");
        // The assignment ends what it proved, so the guard is back.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  var c = k\n  assert c < 8, \"small\"\n  c = c + 60\n  return 5.shift_left(c)\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(lines_with(&f, &["icmp uge i64"]), 1, "{f}");
        assert_eq!(lines_with(&f, &["@agl_rt_trap("]), 1, "{f}");
    }

    /// The zero tests and `-1` compares of the divisions in `f`.
    fn div_guards(f: &str) -> (usize, usize) {
        (
            lines_with(f, &["call void @agl_rt_stop"]),
            f.lines()
                .filter(|l| l.contains("icmp eq i") && l.ends_with(", -1"))
                .count(),
        )
    }

    #[test]
    fn a_divisor_proved_away_from_zero_and_minus_one_has_no_guard() {
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  let x = k - 500\n  let d = k % 9 + 1\n  return x % 8 + x / 7 + x / d + (-x) % 8\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(div_guards(&f), (0, 0), "{f}");
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  let u: UInt32 = UInt32.truncate(k)\n  return Int(u % 8)\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(div_guards(&f).0, 0, "{f}");
        // A `!= 0` guard on a divisor whose interval starts at 0 trims
        // that end: 1 to the maximum, both guards go.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  var x: Int = 5\n  var d: Natural = k % 6\n  if d != 0 {{\n    x = x / d\n  }}\n  d = d + 1\n  return x + d\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(div_guards(&f), (0, 0), "{f}");
        // Wholly negative: -7 to -3 holds neither zero nor -1. A
        // truncation has its type's whole range: the `if`s narrow it.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  let x: Int8 = Int8.truncate(k)\n  let d = Int8.truncate(k / 3)\n  if d < -2 {{\n    if d > -8 {{\n      return Int(x / d + x % d)\n    }}\n  }}\n  return 0\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(div_guards(&f), (0, 0), "{f}");
    }

    #[test]
    fn a_divisor_that_may_be_zero_but_not_minus_one_keeps_only_its_zero_test() {
        // From source a `!= 0` guard on a divisor whose interval starts
        // at 0 trims that end (see the test above), so the emitter alone
        // is given 0 to 5 on a checked `/` and on a `%`: the zero test
        // stays, the `-1` handling goes.
        for op in ["/", "%"] {
            let (mut prog, _) = emit(&format!(
                "fn f(x: Int8; d: Int8) -> Int8 {{\n  if d != 0 {{\n    return x {op} d\n  }}\n  return 0\n}}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {{\n  let r = f(Int8.truncate(args.len()), d: 3)\n  io.console.print(f\"{{r}}\")?\n  return Ok(())\n}}\n"
            ));
            let mut seen = 0;
            for func in prog.funcs.iter_mut().filter(|f| f.name == "app.f") {
                each_division(&mut func.body, &mut |divisor, overflow| {
                    assert_eq!(
                        *overflow,
                        if op == "/" {
                            Overflow::Checked
                        } else {
                            Overflow::None
                        }
                    );
                    *divisor = Some(Box::new(agl_ir::Known { lo: 0, hi: 5 }));
                    seen += 1;
                });
            }
            assert_eq!(seen, 1, "{op}");
            let f = func_text(&module(&prog, OPTS).unwrap(), "f");
            assert_eq!(div_guards(&f), (1, 0), "{op}: {f}");
        }
    }

    /// Calls `f` with the divisor interval and overflow mode of each `/`
    /// and `%` in `e`, for the shapes a test builds: blocks, `if`s and
    /// `return`s.
    fn each_division(
        e: &mut agl_ir::Expr,
        f: &mut dyn FnMut(&mut Option<Box<agl_ir::Known>>, &mut Overflow),
    ) {
        use agl_ir::{Expr, Stmt};
        match e {
            Expr::Binary {
                op: BinOp::Div | BinOp::Rem,
                overflow,
                divisor,
                ..
            } => f(divisor, overflow),
            Expr::Block { stmts, tail } => {
                for s in stmts {
                    if let Stmt::Expr(e) | Stmt::Let(_, e) = s {
                        each_division(e, f);
                    }
                }
                if let Some(t) = tail {
                    each_division(t, f);
                }
            }
            Expr::If { then, els, .. } => {
                each_division(then, f);
                if let Some(e) = els {
                    each_division(e, f);
                }
            }
            Expr::Return(Some(e)) => each_division(e, f),
            _ => {}
        }
    }

    #[test]
    fn a_divisor_whose_interval_holds_zero_or_minus_one_keeps_its_guard() {
        // Nonzero only by the `!= 0` guard, not by its interval: the zero
        // test stays (BK-39). `100 / d` is proved to fit: no `-1` test.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  let d = k - 3\n  if d != 0 {{\n    return 100 / d\n  }}\n  return 0\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(div_guards(&f), (1, 0), "{f}");
        // -1 to 5: zero ruled out by the guard only; `MIN % -1` handled.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  let x: Int8 = Int8.truncate(k)\n  let d = Int8.truncate(k % 7 - 1)\n  if d != 0 {{\n    return Int(x % d)\n  }}\n  return 0\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(div_guards(&f), (1, 1), "{f}");
        // Exactly -1: no zero test, but `MIN / -1` still overflows.
        let f = func_ir(
            &format!(
                "fn f(k: Natural) -> Int {{\n  let x: Int8 = Int8.truncate(k)\n  let d: Int8 = -1\n  return Int(x / d)\n}}\n\n{MAIN_F}"
            ),
            "f",
        );
        assert_eq!(div_guards(&f), (0, 1), "{f}");
    }

    /// `run` with `levels` blocks nested, each deferring a call that
    /// returns, and a `return` in the innermost one.
    fn nested_leaving_defers(levels: usize) -> (Program, R<String>) {
        let mut body = String::new();
        for i in 1..=levels {
            body.push_str(&format!(
                "if n > 0 {{\ndefer pass(if n > {i} {{ return {i} }} else {{ 0 }})\n"
            ));
        }
        body.push_str("return 99\n");
        body.push_str(&"}\n".repeat(levels));
        emit(&format!(
            "fn pass(n: Int) -> Int {{ n }}\n\nfn run(n: Int) -> Int {{\n{body}return 0\n}}\n\n{MAIN}"
        ))
    }

    /// Code doubles per level of leaving defers (design 763), so the build
    /// emits eight and refuses nine (BK-4, BK-57).
    #[test]
    fn leaving_defers_nested_past_eight_are_refused() {
        let (_, ir) = nested_leaving_defers(MAX_DEFER_NESTING);
        assert!(ir.is_ok(), "{:?}", ir.err());
        let (prog, ir) = nested_leaving_defers(MAX_DEFER_NESTING + 1);
        let text = ir.unwrap_err().text(&prog);
        assert!(
            text.contains("deferred calls that leave, nested this deep"),
            "{text}"
        );
        assert!(text.starts_with("agl: src/main.agl:"), "{text}");
    }

    /// Design 759, DOC-SPEC 13 "Streams": a generic reader member over a
    /// nested package reader, a generic `copy_to` and the `g.lines` pump
    /// call the fill thunk directly, and no reader is made with the
    /// thunk's address; only `boxed()` hands it to the runtime, and the
    /// `Boxed` instance calls none. The source holds a `String`, so its
    /// reader is made with a drop helper's address.
    #[test]
    fn a_package_reader_calls_its_fill_directly_and_a_boxed_one_through_its_thunk() {
        let src = r#"import std.stream

pub resource type Src = { n: Int, tag: String }

pub fn Src.fill(mut self, buffer: mut Bytes; max: Positive)
  -> Result<Option<Positive>, stream.Error | Cancelled>
{
  self.n = self.n + 1
  if self.n > 2 {
    return Ok(None)
  }
  buffer = f"{self.tag}\n".to_bytes()
  return Ok(Positive.of(buffer.len()))
}

impl stream.Source for Src

pub resource type Snk = { n: Int }

pub fn Snk.drain(mut self, data: Bytes) -> Result<(), stream.Error | Cancelled> {
  return Ok(())
}

pub fn Snk.finish(take self) -> Result<(), stream.Error | Cancelled> {
  return Ok(())
}

impl stream.Sink for Snk

fn count<S: stream.Source>(r: stream.Reader<S>) -> Int {
  match r.read_line() {
    Ok(Some(_)) => 1,
    Ok(None) => 0,
    Err(e) => f"{e}".len(),
  }
}

fn copy<S: stream.Source>(r: stream.Reader<S>, w: stream.Writer<Snk>) -> Int {
  match r.copy_to(w) {
    Ok(n) => Int(n),
    Err(e) => f"{e}".len(),
  }
}

fn nested(k: Int) -> stream.Reader<stream.Reader<Src>> {
  stream.Reader.over(take stream.Reader.sized(take Src(n: k, tag: "a"), buffer: 4))
}

fn run(k: Int) -> Int {
  let a = count(nested(k))
  let b = stream.Reader.sized(take Src(n: k, tag: "b"), buffer: 4).boxed()
  let w = stream.Writer.over(take Snk(0))
  let c = copy(nested(k), w)
  return match w.finish() {
    Ok(()) => a + count(b) + c,
    Err(e) => f"{e}".len(),
  }
}

fn lines(io: Io, k: Int) -> Result<Int, Cancelled> {
  io.group(fn(g) -> Result<Int, Cancelled> {
    let inbox = g.lines(take nested(k))
    var n = 0
    while let Some(_) = inbox.recv(g.io)? {
      n = n + 1
    }
    return Ok(n)
  })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{run(args.len())} {lines(io, args.len())?}")?
  return Ok(())
}
"#;
        let ir = emit(src).1.unwrap();
        let body = |f: &'_ str| f.split("\n}\n").next().unwrap_or_default().to_string();
        let instance = |name: &str, boxed: bool| {
            ir.split("\n; ")
                .find(|f| {
                    let head = f.lines().next().unwrap_or_default();
                    head.starts_with(name) && head.contains("Boxed") == boxed
                })
                .map(body)
                .unwrap_or_else(|| panic!("`{name}` over boxed {boxed} is emitted:\n{ir}"))
        };
        let boxed_line = ir
            .lines()
            .find(|l| l.contains("call void @agl_rt_reader_boxed("))
            .unwrap_or_else(|| panic!("a `boxed()` call:\n{ir}"));
        let thunk = boxed_line
            .rsplit("ptr ")
            .next()
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or_else(|| panic!("a thunk argument: {boxed_line}"));
        let direct = format!("call i64 {thunk}(");
        let pump = ir
            .split("define private ")
            .map(body)
            .find(|f| {
                f.contains("(ptr %t, ptr %f, ptr %env, ptr %slot)")
                    && f.contains("@agl_rt_reader_read_line(")
            })
            .unwrap_or_else(|| panic!("the `g.lines` pump:\n{ir}"));
        for (what, f) in [
            ("count", instance("app.count<", false)),
            ("copy", instance("app.copy<", false)),
            ("pump", pump),
        ] {
            assert_eq!(lines_with(&f, &[direct.as_str()]), 1, "{what}:\n{f}");
        }
        assert_eq!(
            lines_with(&instance("app.count<", true), &["call i64 @h"]),
            0
        );
        // The thunk's address goes to `boxed()` only, while a reader is
        // made with its source's drop helper.
        let addressed: Vec<&str> = ir
            .lines()
            .filter(|l| {
                l.match_indices(&format!("ptr {thunk}")).any(|(i, m)| {
                    !l.get(i + m.len()..)
                        .unwrap_or_default()
                        .starts_with(|c: char| c.is_ascii_digit())
                })
            })
            .collect();
        assert_eq!(addressed, [boxed_line], "{ir}");
        assert!(
            lines_with(&ir, &["@agl_rt_reader_package(", "ptr @h"]) > 0,
            "{ir}"
        );
    }

    /// A collection that fails a `len` check is not rendered when it has
    /// 21 items or more (its text is then over 60 bytes, and the printer
    /// is quadratic): the decode writes `the value` directly. A `String`
    /// is always rendered (design 814, BK-85).
    #[test]
    fn a_long_collection_failing_len_is_not_rendered() {
        let cases = [
            ("List<Int> len 1..=2", true),
            ("Map<String, Int> len 0..=1", true),
            ("Set<Int> len 1..=1", true),
            ("String len 1..=2", false),
        ];
        for (ty, guarded) in cases {
            let (_, ir) = emit(&format!(
                "import std.json\nimport std.string\n\npub type T = {ty}\n\n\
                 pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {{\n  \
                 io.console.print(string.debug(json.decode<T>(\"[]\")))?\n  \
                 return Ok(())\n}}\n"
            ));
            let ir = ir.unwrap();
            let calls = ir.matches("call void @agl_rt_je_refine_value(").count();
            let tests = ir.matches(&format!(", {}\n", json::UNSHOWN_ITEMS)).count();
            assert_eq!((calls > 0, tests > 0), (guarded, guarded), "{ty}:\n{ir}");
        }
    }
}
