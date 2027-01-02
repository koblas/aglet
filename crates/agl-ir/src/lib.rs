//! The typed, desugared intermediate form of an AGL package (DOC-SPEC 15,
//! "Pipeline"; design note 028). The checker lowers a package that checks
//! clean into a [`Program`]; the interpreter, and later the Rust emitter,
//! read it.
//!
//! The form is a tree per function. Names are gone: a local is a slot of its
//! function's frame, a function, constant or type is an index into the
//! program's tables. Types appear where running needs them: the width of
//! every integer and float literal, and the declared type of every built
//! value. Whatever the lowering does not handle yet is an
//! [`Expr::Unsupported`] node, which fails the test that reaches it.

pub mod own;
pub mod pattern;
pub mod query;
pub mod spell;
pub mod walk;

use std::sync::Arc;

/// Index of a function in [`Program::funcs`].
pub type FuncId = u32;
/// Index of a constant in [`Program::consts`].
pub type ConstId = u32;
/// Index of a type in [`Program::types`].
pub type TypeId = u32;
/// Index of a local in its function's frame.
pub type Slot = u32;

/// How deep lowering and the evaluator each recurse over one tree before
/// they stop with a message. Their caller runs them on a stack sized for it
/// (`agl_interp::STACK_SIZE`).
pub const MAX_DEPTH: u32 = 100_000;

/// How many levels deep a chain of refinement bases may be, each level's
/// type arguments put in (DOC-SPEC 12): a walk down a legal chain meets at
/// most this many refinements and then its root.
pub const MAX_REFINEMENT_LEVELS: usize = 128;

/// A lowered package.
#[derive(Clone, Debug, Default)]
pub struct Program {
    /// Package-relative source paths; [`Loc::file`] indexes them.
    pub files: Vec<String>,
    pub types: Vec<TypeInfo>,
    pub funcs: Vec<Func>,
    pub consts: Vec<Const>,
    /// The test functions (TS-6), by path and then source order.
    pub tests: Vec<TestFn>,
    /// The contract tests (DOC-SPEC 12; decision TG-1), by unit and then
    /// source order; the runner runs them after [`Program::tests`].
    pub contract_tests: Vec<ContractTest>,
    /// The interface law tests (DOC-SPEC 12; design 438), by unit, then
    /// `impl`, then law order; the runner runs them last.
    pub law_tests: Vec<ContractTest>,
    /// The prelude types the interpreter builds itself.
    pub prelude: PreludeTypes,
    /// The std members the program calls, each once; [`Expr::Std`]
    /// indexes them.
    pub std: Vec<StdRef>,
    /// The lambdas of every body; [`Expr::Closure`] indexes them.
    pub lambdas: Vec<Lambda>,
    /// The concrete type arguments of package generic types that values
    /// were built with, each once; [`TypeArgs`] indexes them, and index 0
    /// is "none" (design 034).
    pub type_args: Vec<String>,
    /// Parallel to [`Program::type_args`]: each set of type arguments as
    /// types, for the compiled backend (design 707). Index 0 is empty.
    pub type_arg_tys: Vec<Vec<ValTy>>,
    /// The std types with a body, as `module.Name` (`fs.Error`), and
    /// where each is in [`Program::types`] (design 037).
    pub std_types: Vec<(String, TypeId)>,
    /// The JSON codecs of the concrete types `json.encode`, `json.decode`
    /// and `http.json` are called with; [`CodecId`] indexes them (design
    /// 038).
    pub codecs: Vec<Codec>,
    /// The entry point `agl run` calls, when the root module has one
    /// (DOC-SPEC 3).
    pub main: Option<Main>,
}

/// The root module's `pub fn main` (DOC-SPEC 3), and the function of one
/// parameter that gives the `Show` text of an error it returns: what
/// `agl run` reports (decision AR-2).
#[derive(Clone, Copy, Debug)]
pub struct Main {
    pub func: FuncId,
    pub show_err: FuncId,
}

impl Program {
    /// Where std type `name` (`fs.Error`) is in [`Program::types`].
    pub fn std_type(&self, name: &str) -> Option<TypeId> {
        self.std_types
            .iter()
            .find(|(n, _)| n == name)
            .map(|&(_, id)| id)
    }

    /// The tests `agl test` runs without `--integration`, in order: every
    /// test of [`Program::tests`] but an integration file's. A compiled
    /// test build numbers its tests in this order (design 866).
    pub fn unit_tests(&self) -> impl Iterator<Item = &TestFn> {
        self.tests.iter().filter(|t| !t.integration)
    }
}

/// Which set of type arguments a package value was built with: an index
/// into [`Program::type_args`]. With the type, it names the member of an
/// error union a value is (design 034). 0 when the type takes none, or
/// when an argument was not known.
pub type TypeArgs = u32;

/// Index of a codec in [`Program::codecs`].
pub type CodecId = u32;

/// How values of one concrete type are written as JSON and read back
/// (DOC-SPEC 13, "Time and JSON"; design 038). A nominal type's field and
/// variant names are those of its [`TypeInfo`], in declaration order.
#[derive(Clone, Debug, PartialEq)]
pub enum Codec {
    /// `()`: an empty array.
    Unit,
    Bool,
    /// A string of one character.
    Char,
    Int(IntTy),
    Float(FloatTy),
    Str,
    /// Base64 text, standard alphabet, padded.
    Bytes,
    /// RFC 3339 text.
    Instant,
    /// Integer nanoseconds.
    Duration,
    /// `json.Value`: the JSON it describes, not a tagged sum.
    Value,
    List(CodecId),
    Set(CodecId),
    /// An object when `object` (the key's underlying type is `String`),
    /// else an array of `[key, value]` pairs.
    Map {
        key: CodecId,
        value: CodecId,
        object: bool,
    },
    /// The [`ValTy::TreeSet`] of a sorted type, in the order `ord`:
    /// generated, never written as JSON (`Json` excludes sorted types).
    TreeSet {
        item: CodecId,
        ord: OrdBy,
    },
    /// The [`ValTy::TreeMap`] of a sorted type, as [`Codec::TreeSet`].
    TreeMap {
        key: CodecId,
        value: CodecId,
        ord: OrdBy,
    },
    Tuple(Vec<CodecId>),
    /// `null` or the value; with `wrap`, `Some(x)` is `[x]`, because the
    /// payload can itself be `null`.
    Option {
        some: CodecId,
        wrap: bool,
    },
    Record {
        ty: TypeId,
        targs: TypeArgs,
        fields: Vec<CodecId>,
        /// The type's invariant, which each value made holds.
        holds: Option<Holds>,
    },
    Newtype {
        ty: TypeId,
        targs: TypeArgs,
        inner: CodecId,
    },
    /// An object with `"tag"` set to the variant name, then its fields.
    Sum {
        ty: TypeId,
        targs: TypeArgs,
        variants: Vec<Vec<CodecId>>,
    },
    /// The base's form; decoding checks `check`.
    Refine {
        name: String,
        base: CodecId,
        check: Refine,
    },
    /// An error union, one codec per member: generated, never written as
    /// JSON (`Json` excludes error unions, E0253; design 427).
    Union(Vec<CodecId>),
    /// A type the codecs do not handle yet: using it fails the test with
    /// this text.
    Unsupported(String),
}

/// The invariant of a record type (DOC-SPEC 12, "Type invariants"), as a
/// decode and a generator check it.
#[derive(Clone, Debug, PartialEq)]
pub struct Holds {
    /// Takes the record's fields in order; whether its clause holds.
    pub func: FuncId,
    /// The index of each field the clause names: the others do not decide
    /// it.
    pub reads: Vec<usize>,
    /// The type's name.
    pub name: String,
    /// The clause as written.
    pub text: String,
}

impl Holds {
    /// What the decode error of a false clause says after the values.
    pub fn broken(&self) -> String {
        format!(" is not a {}: `{}` is false", self.name, self.text)
    }
}

/// Index of a lambda in [`Program::lambdas`].
pub type LambdaId = u32;

/// A lambda (DOC-SPEC 5). Its frame is its own, numbered densely: its
/// captures, parameters and bindings (design 348).
#[derive(Clone, Debug)]
pub struct Lambda {
    pub loc: Loc,
    /// One pattern per parameter, matched against its argument.
    pub params: Vec<Pat>,
    /// The values read inside that are bound outside, each as its slot in
    /// the enclosing frame and in the lambda's: copied into the closure
    /// when it is made ("captures by value").
    pub captures: Vec<(Slot, Slot)>,
    /// The captures this literal takes, as enclosing-frame slots (a
    /// resource a `spawn`, `group`, `within` or `shielded` literal gives
    /// away; DOC-SPEC 10 rule 7): moved out of the frame when the closure
    /// is made (design 048).
    pub takes: Vec<Slot>,
    /// The size of the lambda's frame.
    pub slots: u32,
    pub body: Expr,
}

/// A std member, named as its signature line in the checker's std text
/// names it: the owner of its `impl` header (`Int8`, `List`) or its module
/// (`math`), and its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StdRef {
    pub owner: String,
    pub name: String,
    /// What a `testing.handle` call makes, from its type argument `R`
    /// (design 275); `None` for every other member.
    pub made: Option<Made>,
    /// A `testing.stand_in` call whose replacement the checker accepted
    /// in the form that takes the test's `Io` before the target's
    /// parameters (ruling #349).
    pub leading_io: bool,
    /// For `empty` of `Slots`, `Deque` and `Heap`, `from` of the last two
    /// and `Lru.sized`, the type arguments of what it makes (design 939);
    /// 0 for every other member.
    pub targs: TypeArgs,
}

/// What `testing.handle<R>` makes (design 275).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Made {
    /// A value of the program's foreign resource type.
    Foreign(TypeId),
    /// `R` is not a foreign resource type: the call fails the test
    /// (decision SH-1). The type as written, for the report.
    Not(String),
}

/// Where the prelude's sums are in [`Program::types`].
#[derive(Clone, Copy, Debug, Default)]
pub struct PreludeTypes {
    /// `Some` is variant 0, `None` variant 1.
    pub option: TypeId,
    /// `Ok` is variant 0, `Err` variant 1.
    pub result: TypeId,
    /// `Less`, `Equal`, `Greater` are variants 0, 1, 2.
    pub ordering: TypeId,
    /// `Cancelled`, its one variant 0.
    pub cancelled: TypeId,
    /// The record `Trap { kind, message, location, trace }`.
    pub trap: TypeId,
    /// `Assertion`, `Contract`, `Todo`, `OutOfMemory`, `StackOverflow`,
    /// `Overflow` are variants 0 to 5.
    pub trap_kind: TypeId,
    /// `Finished` is variant 0, `TimedOut` variant 1.
    pub timed: TypeId,
}

/// A source position: file index, 1-based line and column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Loc {
    pub file: u32,
    pub line: u32,
    pub col: u32,
}

impl Loc {
    /// No place in the source: the site of the call through a std or
    /// constructor value, known only when it runs (BK-63).
    pub const DYNAMIC: Loc = Loc {
        file: u32::MAX,
        line: 0,
        col: 0,
    };
}

/// A nominal type: a record, a newtype or a sum.
#[derive(Clone, Debug)]
pub struct TypeInfo {
    /// The name as written, `Cart`; values print with it.
    pub name: String,
    pub shape: Shape,
    /// The type of each field, in terms of [`ValTy::Param`] for the
    /// declaration's type parameters: one list for a record or newtype,
    /// one per variant for a sum; empty where lowering does not record
    /// them (design 707).
    pub field_tys: Vec<Vec<ValTy>>,
}

impl TypeInfo {
    /// Whether it is a capability type (DOC-SPEC 8), the one type whose
    /// fields are capabilities: a value shows as `<Name>`, as the built-in
    /// ones do.
    pub fn is_capability(&self) -> bool {
        self.field_tys.iter().flatten().any(|t| *t == ValTy::Io)
    }
}

#[derive(Clone, Debug)]
pub enum Shape {
    /// The field names, in declaration order.
    Record(Vec<String>),
    /// One field, `value`.
    Newtype,
    Sum(Vec<Variant>),
    /// A `foreign resource type` (DOC-SPEC 8): its value is a handle, and
    /// its abandon action is C function `symbol`.
    Foreign {
        symbol: String,
        /// The first declared `foreign fn` of the package bound to
        /// `symbol` whose one parameter has this type, lent or `take`: the
        /// stand-in registered for it is the abandon action under
        /// simulation (decision SH-2).
        destructor: Option<FuncId>,
    },
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    /// The field names, in declaration order.
    pub fields: Vec<String>,
}

/// A function or method. A method's receiver is its first parameter.
#[derive(Clone, Debug)]
pub struct Func {
    /// The qualified name, `app.quotes.total` or `app.Cart.add`.
    pub name: String,
    pub loc: Loc,
    pub params: Vec<Param>,
    /// Frame size: parameters first, then every other binding.
    pub slots: u32,
    pub body: Expr,
    /// Set when calling the function cannot run yet: the call fails the
    /// test with this text.
    pub unsupported: Option<String>,
    /// Its `requires` and `ensures` clauses, checked at every call but a
    /// `requires` clause the call proves ([`Expr::Call`]'s `proved`).
    pub contract: Option<Box<Contract>>,
    /// The type of every slot and of the result, in this instance, for the
    /// compiled backend; `None` where lowering does not record them. The
    /// interpreter ignores it (design 707).
    pub types: Option<Box<FuncTypes>>,
}

/// The concrete types of one function instance's frame (design 707).
#[derive(Clone, Debug, PartialEq)]
pub struct FuncTypes {
    /// One per slot, [`Func::slots`] long.
    pub slots: Vec<ValTy>,
    /// What the source calls each slot, as [`FuncTypes::slots`] numbers
    /// them; `None` for one the lowering made or a closure captured.
    pub names: Vec<Option<SlotName>>,
    pub ret: ValTy,
    /// The types of each lambda this instance's body makes (design 713).
    pub lambdas: Vec<LambdaTypes>,
}

/// The name a slot has in the source, `self` for a receiver, and where it
/// is bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotName {
    pub name: String,
    pub loc: Loc,
}

/// The concrete types of one lambda in one function instance (design
/// 713): its parameters, and its own frame and result.
#[derive(Clone, Debug, PartialEq)]
pub struct LambdaTypes {
    pub lambda: LambdaId,
    /// Each parameter's mode and type, in order.
    pub params: Vec<(Mode, ValTy)>,
    pub frame: FuncTypes,
}

/// The type of a value, as the compiled backend reads it (design 707).
/// Lowering records it beside the untyped IR; what the backend does not
/// compile is [`ValTy::Other`], which it refuses.
#[derive(Clone, Debug, PartialEq)]
pub enum ValTy {
    Unit,
    Never,
    Bool,
    /// `Char`: a Unicode scalar value.
    Char,
    Int(IntTy),
    Float(FloatTy),
    Str,
    Tuple(Vec<ValTy>),
    /// A package, prelude or std type with a body, and its type arguments.
    Named {
        ty: TypeId,
        args: Vec<ValTy>,
    },
    /// An error union, its members in the checker's order.
    Union(Vec<ValTy>),
    /// `List<T>`.
    List(Box<ValTy>),
    /// `Bytes`.
    Bytes,
    /// `Map<K, V>`.
    Map(Box<ValTy>, Box<ValTy>),
    /// `Set<T>`.
    Set(Box<ValTy>),
    /// A tree of keys and values in the order of the keys, no key twice:
    /// what `collections.SortedMap` and the index of an `Lru` hold (design
    /// 962). No source names one.
    TreeMap(Box<ValTy>, Box<ValTy>),
    /// A tree of items in order, none twice: what `collections.SortedSet`
    /// holds.
    TreeSet(Box<ValTy>),
    /// Items in the order they leave, equal ones too: what `collections.Heap`
    /// holds (design 998).
    Heap(Box<ValTy>),
    /// `Seq<T>`.
    Seq(Box<ValTy>),
    /// A function value: each parameter's mode and type, and the result.
    /// Modes are part of the type (SL-23).
    Fn(Vec<(Mode, ValTy)>, Box<ValTy>),
    /// The `Io` capability.
    Io,
    /// A test's `Test` handle (DOC-SPEC 12): a token, never counted.
    Test,
    /// A task group's `Group` (DOC-SPEC 11).
    Group,
    /// `Task<T>`, the handle of a spawned task giving `T`.
    Task(Box<ValTy>),
    /// `Sender<T>`, a channel's sending end (DOC-SPEC 11, "Channels").
    Sender(Box<ValTy>),
    /// `Receiver<T>`, a channel's receiving end.
    Receiver(Box<ValTy>),
    /// `task.Locked<T>` (DOC-SPEC 11, "Shared state").
    Locked(Box<ValTy>),
    /// `std.time`'s `Instant`: nanoseconds since 1970, in `Int`'s range.
    Instant,
    /// `std.time`'s `Duration`: nanoseconds, in `Int`'s range.
    Duration,
    /// `std.rand`'s `Seeded`: its SplitMix64 state, as an `i64`.
    Seeded,
    /// `stream.Reader<S>` for any `S`: every member works the same
    /// whatever the source (design 743).
    Reader,
    /// `stream.Writer<K>` for any `K`, `Boxed` included (design 757).
    Writer,
    /// `stream.Memory`, the source over bytes already held.
    Memory,
    /// `net.Listener`, a simulated listener (design 736).
    Listener,
    /// `net.Conn`, a loopback connection not yet split.
    Conn,
    /// The `n`th type parameter of the declaration a
    /// [`TypeInfo::field_tys`] entry belongs to.
    Param(u32),
    /// Any other type, as the checker names it.
    Other(String),
}

/// A function's contract (DOC-SPEC 12, "Contracts").
#[derive(Clone, Debug, Default)]
pub struct Contract {
    pub requires: Vec<Clause>,
    pub ensures: Vec<Clause>,
    /// Each `old(e)` of the `ensures` clauses: evaluated into its slot on
    /// entry, after `requires` holds.
    pub olds: Vec<(Slot, Expr)>,
    /// The slot `result` reads in an `ensures` clause.
    pub result: Slot,
    /// Each parameter's name and slot, for the report of a false clause.
    pub params: Vec<(String, Slot)>,
    /// The record type whose invariant the clause is, for the report (DOC-SPEC
    /// 12, "Type invariants"); `None` for a function's contract.
    pub of: Option<String>,
}

impl Contract {
    /// What the report of false clause `clause` says before the values.
    pub fn broken(&self, clause: &Clause) -> String {
        match &self.of {
            Some(ty) => format!("`{}` of `{ty}` is false", clause.text),
            None => format!("`{}` is false", clause.text),
        }
    }
}

/// One `requires` or `ensures` clause.
#[derive(Clone, Debug)]
pub struct Clause {
    pub cond: Expr,
    /// The clause as written, `requires amount > 0`.
    pub text: String,
    pub loc: Loc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Param {
    pub slot: Slot,
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Read,
    Mut,
    Take,
}

/// A module or `impl` constant: evaluated on first use, then kept.
#[derive(Clone, Debug)]
pub struct Const {
    pub name: String,
    pub loc: Loc,
    pub slots: u32,
    pub body: Expr,
    /// The concrete types of its frame, `ret` its declared type, for the
    /// compiled mode (design 713); the interpreter does not read them.
    pub types: Option<Box<FuncTypes>>,
}

/// A test function.
#[derive(Clone, Debug)]
pub struct TestFn {
    /// The qualified name the runner prints, `app.quotes.prices_one_more`.
    pub name: String,
    pub func: FuncId,
    /// Declared in an integration test file: runs only under
    /// `agl test --integration` (DOC-SPEC 12).
    pub integration: bool,
}

/// A function the runner calls over generated arguments: a contract test,
/// whose `ensures` it checks (DOC-SPEC 12, "Contracts"; design 427), or a
/// law test, which must yield `true` (DOC-SPEC 6, 12; design 438).
#[derive(Clone, Debug)]
pub struct ContractTest {
    /// `app.halve.contract`, `app.Version.Ord.antisymmetric.law`.
    pub name: String,
    pub func: FuncId,
    /// The tuple codec of the parameters, the receiver first.
    pub args: CodecId,
    /// The function's name; for a law, the interface in the `impl` header.
    pub loc: Loc,
    pub kind: TestKind,
    /// A law the operator table states in prose: a draw whose call traps
    /// `Overflow` is discarded, not a failure (DOC-SPEC 6).
    pub discard_overflow: bool,
    /// A law test of an `impl` in an integration test file, or at an
    /// instance naming a type declared in one: runs only under
    /// `agl test --integration`.
    pub integration: bool,
}

/// What a [`ContractTest`] checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestKind {
    /// No trap, `ensures` included.
    Contract,
    /// No trap, and the result is `true`.
    Law,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntTy {
    Int8,
    Int16,
    Int32,
    Int,
    UInt8,
    UInt16,
    UInt32,
    UInt64,
}

impl IntTy {
    /// The smallest and largest value of the type.
    pub fn range(self) -> (i128, i128) {
        match self {
            IntTy::Int8 => (i8::MIN.into(), i8::MAX.into()),
            IntTy::Int16 => (i16::MIN.into(), i16::MAX.into()),
            IntTy::Int32 => (i32::MIN.into(), i32::MAX.into()),
            IntTy::Int => (i64::MIN.into(), i64::MAX.into()),
            IntTy::UInt8 => (0, u8::MAX.into()),
            IntTy::UInt16 => (0, u16::MAX.into()),
            IntTy::UInt32 => (0, u32::MAX.into()),
            IntTy::UInt64 => (0, u64::MAX.into()),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            IntTy::Int8 => "Int8",
            IntTy::Int16 => "Int16",
            IntTy::Int32 => "Int32",
            IntTy::Int => "Int",
            IntTy::UInt8 => "UInt8",
            IntTy::UInt16 => "UInt16",
            IntTy::UInt32 => "UInt32",
            IntTy::UInt64 => "UInt64",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatTy {
    Float32,
    Float,
}

/// A numeric type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Num {
    Int(IntTy),
    Float(FloatTy),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Whether an operation checks that its integer result fits its type
/// (DOC-SPEC 4, "Overflow"; design 437).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    /// It cannot trap `Overflow`: a comparison, `%`, `!`, or an operand
    /// that is not a built-in integer.
    None,
    /// An integer operation that keeps its range check.
    Checked,
    /// The interval rules (DOC-SPEC 12) prove its result lies in its
    /// type's range: no check is run.
    Proved,
}

/// The interval the rules of DOC-SPEC 12 prove for an operand, both ends
/// inclusive; code generation drops a check only on it (design 716).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Known {
    pub lo: i128,
    pub hi: i128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

/// The `Test` methods the runner provides (DOC-SPEC 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestOp {
    /// `t.equal(got, want: w)`
    Equal,
    /// `t.not_equal(got, unwanted: u)`
    NotEqual,
    /// `t.check(that: c, reason: r)`
    Check,
    /// `t.fail(reason)`
    Fail,
    /// `t.simulated(seed: n)`: a second world (DOC-SPEC 11, 12).
    Simulated,
    /// `t.forall<T>(body)`: `body` over generated values of `T`, whose
    /// generator follows this codec (DOC-SPEC 12; design
    /// `037-doc-examples-and-forall.md`).
    Forall(CodecId),
}

/// A place a `mut` argument or an assignment writes: a local, then fields.
#[derive(Clone, Debug)]
pub struct Place {
    pub root: Slot,
    pub fields: Vec<String>,
}

/// One argument of a call.
#[derive(Clone, Debug)]
pub enum Arg {
    Value(Expr),
    /// A `mut` argument or receiver: copied in, and the callee's final
    /// value written back when the call returns.
    Mut(Place),
}

#[derive(Clone, Debug)]
pub enum Expr {
    Unit,
    Bool(bool),
    Char(char),
    Int(i128, IntTy),
    Float(f64, FloatTy),
    Str(String),
    Local(Slot),
    /// A `take` argument that is a place: its value is moved out and the
    /// place left `()`, so the giver's dead name holds no copy of the
    /// resource (DOC-SPEC 10 rule 1; design 048).
    Move(Place),
    Const(ConstId),
    Call {
        func: FuncId,
        args: Vec<Arg>,
        loc: Loc,
        /// Which `requires` clauses of `func`'s contract this call proves,
        /// one entry per clause: each one proved is not checked (design
        /// 436). Empty, as for every call but a direct one, when none is.
        proved: Box<[bool]>,
    },
    /// A call of a std member, receiver first, or a std constant (no
    /// arguments); `op` indexes [`Program::std`]. `ord` is the order the
    /// member sorts and searches by, when it uses one (design 034).
    Std {
        op: u32,
        args: Vec<Arg>,
        loc: Loc,
        ord: Option<OrdBy>,
        /// The codec of its type argument, for a JSON member (design 038).
        codec: Option<CodecId>,
        /// The package stream its type argument is, for `Reader.over`,
        /// `Reader.sized` and `Writer.over` (design 044).
        stream: Option<StreamImpl>,
        /// `Checked` for an integer member that can trap `Overflow`
        /// (`abs`, `pow`, `gcd`, `lcm`); only `abs` may be `Proved`.
        overflow: Overflow,
        /// An integer shift's count, where its interval is known.
        count: Option<Box<Known>>,
    },
    /// A named function used as a value.
    Func(FuncId),
    /// A constructor with fields used as a value: calling it builds the
    /// value, its arguments in declaration order.
    CtorFunc {
        ty: TypeId,
        targs: TypeArgs,
        variant: Option<u32>,
        /// The value's own function type; [`ValTy::Other`] for one the
        /// compiled backend does not build.
        fn_ty: ValTy,
        /// Where the constructor is named.
        loc: Loc,
    },
    /// A std function used as a value; `op` indexes [`Program::std`].
    StdFunc {
        op: u32,
        ord: Option<OrdBy>,
        codec: Option<CodecId>,
        /// The package stream of `Reader.over`, `Reader.sized` or
        /// `Writer.over` used as a value, chosen for its type argument
        /// (#201).
        stream: Option<StreamImpl>,
        /// The value's own function type; [`ValTy::Other`] for a member
        /// the compiled backend does not build as a value.
        ty: ValTy,
        /// Where the member is named.
        loc: Loc,
        /// `Checked` for a member that can trap `Overflow` (`gcd`, `lcm`):
        /// `agl query overflow` lists it where it is named (QY-3).
        overflow: Overflow,
    },
    /// A lambda: evaluating it makes a closure holding its captures.
    Closure(LambdaId),
    /// A call through a function value; a `mut` argument is copied in and
    /// out as in [`Expr::Call`].
    CallValue {
        callee: Box<Expr>,
        args: Vec<Arg>,
        loc: Loc,
        /// The running function or lambda is one that lowering made around
        /// this callee, and no frame of the program: the call takes its
        /// place on the call stack, at the site it was itself called from.
        forward: bool,
    },
    /// An `f` literal: the text of each part, joined.
    Format(Vec<Expr>),
    /// The built-in `Show` text of an `Int`, `Float`, `Bool`, `String` or
    /// `()`.
    Show(Box<Expr>),
    /// `T(value)`, a lossless conversion: the same number as a `to`. The
    /// checker admits only pairs where every value of the source fits.
    /// `loc` is the conversion's, for a backend that refuses it.
    Widen {
        value: Box<Expr>,
        to: Num,
        loc: Loc,
    },
    /// `R.of(value)`: `Some(value)` when `check` holds, else `None`.
    RefineOf {
        check: Refine,
        value: Box<Expr>,
    },
    /// A record, newtype or variant value; `args` in declaration order.
    Construct {
        ty: TypeId,
        targs: TypeArgs,
        variant: Option<u32>,
        args: Vec<Expr>,
    },
    /// A record update `R(f: x, ..base)` (DOC-SPEC 7): a new record `ty`
    /// with `fields`, each its declaration index and value, evaluated in
    /// order and then `base`, a value of the same type; every other field
    /// is `base`'s, shared with it.
    Update {
        ty: TypeId,
        targs: TypeArgs,
        fields: Vec<(u32, Expr)>,
        base: Box<Expr>,
    },
    /// The built-in `cmp` of two integers, floats, strings or byte
    /// strings: an `Ordering`.
    Cmp {
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        loc: Loc,
    },
    /// `<`, `<=`, `>` or `>=` read from `ord`, an `Ordering` a package
    /// `cmp` gave.
    OrdTest {
        op: BinOp,
        ord: Box<Expr>,
        loc: Loc,
    },
    Field {
        base: Box<Expr>,
        name: String,
        loc: Loc,
    },
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Unary {
        op: UnOp,
        expr: Box<Expr>,
        loc: Loc,
        overflow: Overflow,
    },
    /// `loc` is the expression's start, where a trap is reported; `op_at`
    /// is the operator's, which `agl query overflow` prints (design 437).
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        loc: Loc,
        op_at: Loc,
        overflow: Overflow,
        /// An integer `/` or `%`'s divisor, where its interval is known.
        divisor: Option<Box<Known>>,
    },
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    If {
        cond: Box<Expr>,
        then: Box<Expr>,
        els: Option<Box<Expr>>,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<(Pat, Expr)>,
        loc: Loc,
    },
    Block {
        stmts: Vec<Stmt>,
        tail: Option<Box<Expr>>,
    },
    Return(Option<Box<Expr>>),
    /// `break`, leaving this many loops before the one it acts on.
    Break(u32),
    /// `continue`, leaving this many loops before the one it acts on.
    Continue(u32),
    /// `e?` on a `Result` or an `Option`; `loc` is the `?`, which an
    /// `Err` passed up appends to its return trace (DOC-SPEC 9).
    Try {
        value: Box<Expr>,
        loc: Loc,
    },
    /// An `Err(...)` written in source: `value` builds it, and its return
    /// trace starts at `loc` (DOC-SPEC 9). Inside an arm whose pattern is
    /// `Err(...)`, `from` is the slot [`Pat::Traced`] filled, and the trace
    /// continues the matched error's, then appends `loc`.
    ErrAt {
        value: Box<Expr>,
        from: Option<Slot>,
        loc: Loc,
    },
    Todo(Loc),
    /// A `Test` method; `test` is the handle.
    Test {
        op: TestOp,
        test: Box<Expr>,
        args: Vec<Expr>,
        loc: Loc,
    },
    /// `select` (DOC-SPEC 11, "Select"): one request to the scheduler
    /// over the arms' channel operations; its value is `Ok(body)` of the
    /// arm made, or `Err(Cancelled)`.
    Select {
        arms: Vec<SelectArm>,
        /// The `else` arm's body.
        els: Option<Box<Expr>>,
        loc: Loc,
    },
    /// The body of `foreign fn` `func`: under simulation it runs the
    /// stand-in the test registered for it (DOC-SPEC 8, rule 5).
    Foreign {
        func: FuncId,
        /// Not `pub`, in a dependency: no test can name it to stand in
        /// for it (decision LK-53).
        private: bool,
        loc: Loc,
    },
    /// A trap of `kind` (a `TrapKind` variant) with `message`, raised when
    /// reached: lowering's answer to a call past one of its limits.
    Trap {
        kind: &'static str,
        message: String,
        loc: Loc,
    },
    /// What the interpreter does not run yet: reaching it fails the test.
    Unsupported {
        what: String,
        loc: Loc,
    },
}

/// One arm of a [`Expr::Select`]: `pat = chan.recv(io)` or
/// `pat = chan.send(io, message)`, with an optional guard.
#[derive(Clone, Debug)]
pub struct SelectArm {
    pub guard: Option<Expr>,
    /// The `Receiver` or `Sender`.
    pub chan: Expr,
    /// The capability argument.
    pub io: Expr,
    /// The message of a `send` arm; `None` for a `recv` arm.
    pub message: Option<Expr>,
    /// What the operation's outcome binds.
    pub pat: Pat,
    pub body: Expr,
}

/// The functions of a package type that implements `stream.Source` or
/// `stream.Sink`, chosen at lowering for the type argument of a call that
/// makes a reader or a writer over it (design 044).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamImpl {
    Source { fill: FuncId },
    Sink { drain: FuncId, finish: FuncId },
}

/// The order a std member sorts and searches by (design 034).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrdBy {
    /// The built-in order of numbers, `String` and `Bytes`.
    Builtin,
    /// A package `cmp`, called with two values, giving an `Ordering`.
    Func(FuncId),
}

/// What a refinement's `.of` checks (DOC-SPEC 12). Every bound is
/// inclusive; `None` is no bound.
#[derive(Clone, Debug, PartialEq)]
pub enum Refine {
    /// An integer range.
    Int {
        low: Option<i128>,
        high: Option<i128>,
    },
    /// A float range; NaN is in none.
    Float {
        low: Option<f64>,
        high: Option<f64>,
        /// `..=` rather than `..`.
        high_inclusive: bool,
    },
    /// A `len` range on a `String` (scalars), `Bytes` or `List`.
    Len {
        low: Option<i128>,
        high: Option<i128>,
    },
    /// A `String` that every pattern matches whole, with a length in
    /// scalars within `low..=high` (design 278).
    Matching {
        patterns: Vec<Arc<pattern::Pattern>>,
        low: Option<i128>,
        high: Option<i128>,
    },
}

impl Refine {
    /// Whether length `n` lies in a [`Refine::Len`] or
    /// [`Refine::Matching`] check's length range; false for other forms.
    pub fn length_fits(&self, n: usize) -> bool {
        let (Refine::Len { low, high } | Refine::Matching { low, high, .. }) = self else {
            return false;
        };
        let n = i128::try_from(n).unwrap_or(i128::MAX);
        low.is_none_or(|l| n >= l) && high.is_none_or(|h| n <= h)
    }

    /// The patterns of a [`Refine::Matching`] check; none for other forms.
    pub fn patterns(&self) -> &[Arc<pattern::Pattern>] {
        match self {
            Refine::Matching { patterns, .. } => patterns,
            _ => &[],
        }
    }

    /// Whether text `s` lies in a [`Refine::Matching`] check; `None` for
    /// any other form. The length is checked before any pattern runs.
    pub fn holds_str(&self, s: &str) -> Option<bool> {
        if !matches!(self, Refine::Matching { .. }) {
            return None;
        }
        Some(self.length_fits(s.chars().count()) && self.patterns().iter().all(|p| p.is_match(s)))
    }
}

/// When a `for` over a collection lets go of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemRelease {
    /// No program can tell: the collection is `Data`, so its items hold no
    /// handle, function or `Seq`.
    Unseen,
    /// As its pass ends (decision MS-15). What holds the collection keeps
    /// it for the whole loop.
    WithPass,
    /// As its pass ends, and the loop needs a collection of its own for
    /// that: the body can change the place the header reads, or the header
    /// reads none, so what held the collection may let go of it (decision
    /// MS-16).
    WithPassAlone,
}

/// A loop's `at` is where its statement starts.
#[derive(Clone, Debug)]
pub enum Stmt {
    /// `let p = e` and `var x = e`.
    Let(Pat, Expr),
    Assign(Place, Expr),
    While {
        cond: Expr,
        body: Expr,
        at: Loc,
    },
    /// `while let Some(p) = e`.
    WhileSome {
        pat: Pat,
        value: Expr,
        body: Expr,
        at: Loc,
    },
    /// `for p in low..<high` or `low..=high`, over an integer type.
    ForRange {
        pat: Pat,
        low: Expr,
        high: Expr,
        inclusive: bool,
        body: Expr,
        at: Loc,
    },
    /// `for p in list`. `loc` is the iterable's: where a `Seq`'s steps
    /// run when the body has no location of its own (BK-17).
    ForEach {
        pat: Pat,
        items: Expr,
        body: Expr,
        loc: Loc,
        release: ItemRelease,
        at: Loc,
    },
    /// `guard let Some(p) = e else { }` or `guard let Ok(p) = e else x { }`.
    Guard {
        pat: Pat,
        value: Expr,
        /// Where the error goes, for `Ok`; `None` for `else _` and `Some`.
        error: Option<Slot>,
        /// Where a failed `Ok` guard keeps the error's return trace, which
        /// an `Err(...)` in `els` continues, as in an `Err` arm; `None` for
        /// a `Some` guard.
        trace: Option<Slot>,
        els: Expr,
    },
    Assert {
        cond: Expr,
        /// A `String`, evaluated only when `cond` is false.
        message: Expr,
        loc: Loc,
    },
    /// `defer call`: the call, evaluated when its block exits normally
    /// (DOC-SPEC 10, "Defer").
    Defer(Expr),
    Expr(Expr),
}

/// A field of a constructor pattern: by name, or the one positional field.
#[derive(Clone, Debug)]
pub enum FieldKey {
    Name(String),
    /// The one positional sub-pattern of a one-field constructor.
    Only,
    /// A bare name: the one field of a one-field constructor, or the field
    /// of that name of one with several.
    Bare(String),
}

#[derive(Clone, Debug)]
pub enum Pat {
    Wild,
    Bind(Slot),
    Int(i128),
    Str(String),
    Bool(bool),
    Range {
        low: i128,
        high: i128,
        inclusive: bool,
    },
    /// The characters from `low` to `high` by code point; a literal is a
    /// range of one.
    Chars {
        low: char,
        high: char,
        inclusive: bool,
    },
    Unit,
    Tuple(Vec<Pat>),
    /// `p is T`: the value is the member `T` of an error union, named by
    /// its type and type arguments; `pat` then matches it.
    Is {
        ty: TypeId,
        targs: TypeArgs,
        pat: Box<Pat>,
    },
    /// A variant, or a record or newtype by its type name. The checker has
    /// typed the value, so the name decides within that one type; on an
    /// error union it is always wrapped in [`Pat::Is`] naming the member.
    Ctor {
        name: String,
        fields: Vec<(FieldKey, Pat)>,
    },
    /// A top-level `Err(...)` arm pattern: `pat` matches, and `slot` gets
    /// the matched error's return trace, so an `Err(...)` in the arm's body
    /// continues it ([`Expr::ErrAt`]).
    Traced {
        slot: Slot,
        pat: Box<Pat>,
    },
    Unsupported {
        what: String,
        loc: Loc,
    },
}
