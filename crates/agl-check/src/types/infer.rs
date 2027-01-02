//! Expression and pattern typing for one file (spec sections 4, 5 and 7):
//! E0200, E0201, E0210, E0320, E0330, E0331, E0038 and E0042 on typed
//! operands. Design note 008.
//!
//! Expressions nest without bound (operator, postfix and `else if`
//! chains open no parser region), so the walk never recurses over them.
//! It follows the tree's preorder events with a frame stack: entering a
//! node computes what its parent expects of it, and leaving it computes
//! its type and hands that to the parent. Patterns and type syntax nest
//! only inside bracket regions, which the parser bounds, and are walked
//! with a work list when their statement is reached.

use super::env::{Ctor, Env, Param, Scope, Sig, prelude_ctor, result_type};
use super::invariant::{Checks, clause_of};
use super::std_sigs::is_caller;
use super::ty::{
    Bound, Def, Lit, LitValue, MAX_DEPTH, Mode, Origin, ParamId, Prim, Table, Tri, Ty, subst,
};
use crate::imports::Target;
use crate::items::Shape;
use crate::scope::Resolved;
use crate::syntax::Ast;
use agl_ir::Overflow;
use agl_syntax::diag::{Edit, Fix};
use agl_syntax::{
    Applicability, Diagnostic, Keyword, Punct, Span, StrForm, SyntaxKind, TokenKind, WalkEvent,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

mod member;
mod narrowing;
mod never_returned;
pub(crate) use member::std_contract;
pub(in crate::types) use member::{decode_refines, listed, self_only_receiver};
pub(in crate::types) mod capture;
pub(super) use capture::second_class_prelude;
mod bound_types;
pub(super) use bound_types::{Phase, type_bounds};
mod chars;
mod convert;
mod deep_chain;
mod diag_index;
mod dropped;
mod element_copy;
mod evidence;
mod exhaust;
mod iface_value;
mod interval;
mod invariant;
mod join;
mod linear;
mod locked;
mod loop_body;
mod marker;
mod noalloc;
mod notrap;
pub(crate) use noalloc::instances as noalloc_instances;
pub(crate) use notrap::unknowns as notrap_unknowns;
mod old;
mod origins;
mod pattern;
mod place;
mod reach;
mod rewrite;
mod select;
mod stand_in;
mod undecided;
mod unread;
mod update;
mod walks;
mod wrapped;

/// What a node's parent expects of it.
#[derive(Clone, Debug)]
enum Expect {
    None,
    Ty(Ty),
    /// A statement: its value is discarded (E0330).
    Discard,
}

/// A callable as a call sees it: its type parameters already instantiated.
#[derive(Clone, Debug)]
struct Callee {
    /// How a message names it.
    name: String,
    params: Vec<Param>,
    result: Ty,
    /// The instantiated type parameters a call's arguments decide.
    targs: Vec<Ty>,
    /// The ones a written type argument list gives, in order, when the
    /// callee is known to declare them: `None` for a function value,
    /// whose list is not counted, or an interface path, whose list is
    /// judged once it resolves.
    written: Option<Vec<Ty>>,
    /// The declared types of `params` before instantiation, when the
    /// callee is a signature: where a type parameter's `take` is judged.
    decl: Vec<Ty>,
}

/// The arguments of one call at one of its type parameters, whose values
/// there are joined as a list's elements are (decisions RC-8b, RC-8h).
#[derive(Clone)]
struct ArgJoin {
    /// The call's variable for the type parameter.
    var: u32,
    /// The argument nodes where a parameter holds it bare, in order.
    args: Vec<u32>,
    /// The other arguments at a parameter that mentions it, not deferred
    /// lambdas, each with that parameter's type, in order.
    nested: Vec<(u32, Ty)>,
    /// The private variables standing for it in `nested`'s expected types.
    privs: Vec<u32>,
}

#[derive(Default)]
struct Frame {
    node: u32,
    kind: Option<SyntaxKind>,
    expect: Option<Expect>,
    /// Typed child nodes, in order.
    kids: Vec<(u32, Ty)>,
    /// How many leading `kids` are known not live
    /// ([`Walk::first_live_kid`]).
    dead: usize,
    /// A `let`/`var` annotation, a `const` type, a lambda's result.
    ann: Option<Ty>,
    /// A pattern waiting for its value.
    pattern: Option<u32>,
    /// The operator of a `BinExpr` or `PrefixExpr`.
    op: Option<Punct>,
    /// A `for` over a range.
    range: bool,
    /// The final expression of a block.
    last_expr: Option<u32>,
    /// The final expression of a function body that has statements and a
    /// result other than `()`: it is not returned (DOC-SPEC 7).
    tail: Option<u32>,
    /// How many diagnostics were out when the frame opened.
    errs_at: usize,
    /// How many literals were pending when the frame opened: the ones
    /// after it are the only ones its statement's end can default.
    lits_at: usize,
    /// A value `if`'s or `match`'s first branch that is not `Never`.
    first: Option<Ty>,
    /// That branch's node.
    first_node: Option<u32>,
    /// An `if` has an `else`.
    has_else: bool,
    /// The callee of a call, once its arguments are matched.
    callee: Option<Callee>,
    /// What each `Arg` of an `ArgList` expects.
    args: HashMap<u32, Ty>,
    /// A lambda's parameter types, and the mode each is written with.
    params: Vec<(Mode, Ty)>,
    /// A `match` one of whose patterns got a diagnostic: no E0107 or
    /// E0108 for it.
    pat_errs: bool,
    /// A `match`: the type heads its arms' constructors were wrongly
    /// written for, so a second arm of the same wrong type adds no second
    /// E0200 (#48).
    wrong_heads: Vec<Def>,
}

/// The function a `?` or `return` acts on.
enum FnCx {
    /// A function with its result type.
    Fn(Ty),
    /// A closure: its result, and its `?` sites so far (DOC-SPEC 7, IMP-11).
    /// `sites` holds only an inferred result's sites; `has_try` is set by
    /// any `?` acting on the closure.
    Closure {
        result: Ty,
        inferred: bool,
        sites: Vec<(Span, Ty)>,
        has_try: bool,
    },
    /// A bench: `?` may return any error (DOC-SPEC 12).
    Bench,
    /// A constant, a contract, a law: `?` has nothing to return from.
    Other,
}

pub(crate) struct Walk<'e, 'a> {
    env: &'e Env<'a>,
    ast: Ast<'a>,
    unit: usize,
    module: usize,
    res: &'e Resolved,
    out: &'e mut Vec<Diagnostic>,
    tab: Table,
    frames: Vec<Frame>,
    /// The indices in `frames` of the open closures, outermost first, so
    /// asking whether a node sits in one does not walk every frame: a
    /// receiver chain opens a frame per level (#114).
    lambdas: Vec<usize>,
    /// The match arm whose pattern is being bound, with its `match`'s
    /// `wrong_heads`.
    arm: Option<(u32, Vec<Def>)>,
    bindings: HashMap<usize, Ty>,
    scope: Scope,
    saved_scopes: Vec<(u32, Scope)>,
    fns: Vec<(u32, FnCx)>,
    /// Literal variables, each with its literal's span, that get their
    /// default type at the end of the statement holding them.
    lits: Vec<(Span, u32)>,
    /// E0201s found while binding literal variables, kept until the
    /// binding is known to stand.
    lit_errs: Vec<Diagnostic>,
    /// Callables found by name, by callee node.
    callees: HashMap<u32, Callee>,
    skip: Option<u32>,
    /// What the arguments of the `ArgList` being entered expect.
    pending_args: Option<(u32, HashMap<u32, Ty>)>,
    /// The `with:` argument of each `testing.stand_in` call still to be
    /// judged, with the target's type and the call's callee.
    stand_in_withs: HashMap<u32, (Ty, u32)>,
    /// The type of each `let`/`var` value, for E0161's fix.
    pub(crate) values: HashMap<u32, Ty>,
    ensures: usize,
    /// Member diagnostics already reported: (type, member, message).
    member_seen: std::collections::HashSet<(String, String, String)>,
    /// Where a member mistake already reported in the file was made
    /// again, its diagnostic left out (N-17).
    member_repeats: Vec<Span>,
    /// Member nodes whose `Unknown` type came from the prelude or std
    /// (decision MB-6).
    std_unknown: std::collections::HashSet<u32>,
    /// `let` bindings whose `Unknown` value came from the prelude or std.
    std_bindings: std::collections::HashSet<usize>,
    /// Spans of bare sub-pattern names that are not fields (PAT-1).
    pub(crate) stray_names: Vec<Span>,
    /// Each literal written as the body of a std `update`
    /// ([`Facts::update_body`]), one inside another first.
    update_bodies: Vec<u32>,
    /// The captures of resources in those bodies, until
    /// [`Walk::judge_captured_paths`].
    path_captures: Vec<capture::PathCapture>,
    /// Spans of the patterns of arms reported unreachable (E0108).
    pub(crate) dead_patterns: Vec<Span>,
    /// The bindings the scope pass reported as never used.
    unused_names: HashSet<Span>,
    /// Each `_` and unused name on an error that an arm of its `match`
    /// opens, judged after the file.
    dropped: Vec<dropped::Dropped>,
    /// Each `_` and unused name after the `else` of a `guard let`, with the
    /// statement and the error's type.
    guard_errors: Vec<(u32, u32, Ty)>,
    /// The bindings of whole errors: `Err(e)` and `else e`.
    error_names: HashSet<usize>,
    /// Each function with its declared result.
    declared: Vec<(u32, Ty)>,
    /// Lambda parameters written without the `mut` or `take` their
    /// expected type gives, with that mode: the E0200 on the lambda is
    /// the one report (decision SL-23).
    pub(crate) mode_misses: HashMap<u32, Mode>,
    /// See [`Typed::of_drops`].
    of_drops: HashSet<u32>,
    /// The `CallExpr`s of `Resolved::of_fixes`.
    of_calls: HashSet<u32>,
    /// See [`Typed::statements`].
    statements: HashSet<u32>,
    /// `BinExpr`s that got E0038 or E0042.
    str_ops: HashSet<u32>,
    /// The last value that did not fit its expected type: its span and its
    /// own type (for E0330 on a function body's final value).
    value_mismatch: Option<(Span, Ty)>,
    /// `BinExpr`s that got an operator error, or hold one: the rest of
    /// the chain says nothing more.
    op_errs: HashSet<u32>,
    /// The E0200 and E0197 spans in `out`, for the checks that ask
    /// whether one is out already (#472).
    diag_ix: std::cell::RefCell<diag_index::DiagIndex>,
    /// Interface and type paths called as functions, by `CallExpr`,
    /// resolved once their arguments are typed (design 015).
    path_calls: HashMap<u32, member::PathCall>,
    /// Conversions `T(value)` being typed, by `CallExpr` (design 050).
    conversions: HashMap<u32, convert::Conversion>,
    /// Conversions whose argument was undecided when the call closed,
    /// judged once the file is typed (design 050).
    late_conversions: Vec<(u32, convert::Conversion)>,
    /// Closure parameters with no written and no expected type: `Unknown`
    /// with nothing reported (#49), so a conversion of one is E0210.
    untyped_params: HashSet<usize>,
    /// The spans of the diagnostics the earlier passes reported, sorted by
    /// start: an error inside a conversion silences its judgment.
    earlier_errs: Vec<Span>,
    /// Variables whose diagnostic is already reported: an E0210, E0330 or
    /// other error that is their root cause.
    quiet_vars: Vec<u32>,
    /// Variables the result of a call that reported a diagnostic, its
    /// arguments' included, left undecided (SL-12): quiet for a `let`,
    /// not for the call's own E0210 (decisions DI-5b, T-9d).
    call_quiet: Vec<u32>,
    /// Open variables of a callee's parameter whose argument has an error
    /// (decision DI-5b): a member they leave open gets no E0210.
    err_fed: Vec<u32>,
    /// The last value that fit two members of one head (decision DI-5):
    /// its head and the members that fit, for the E0210 that replaces the
    /// mismatch.
    ambiguous: Option<(Def, Vec<Ty>)>,
    /// Path calls whose `Self` waits for the end of their statement.
    deferred_paths: Vec<(usize, u32, member::PathCall)>,
    /// Each `t.forall` callee and its `T`, judged once the file is typed
    /// (E0210 when nothing decided `T`).
    forall_sites: Vec<(u32, Ty)>,
    /// Each generic call site of `facts.targs`, for E0210 when one of its
    /// type arguments is undecided (decision T-9d).
    targ_sites: HashMap<u32, undecided::Site>,
    /// Type arguments inferred at a call or constructor, judged against
    /// their parameter's bounds once the file is typed (design 018).
    bound_uses: Vec<BoundUse>,
    /// The calls that make a value of an interface's type.
    iface_calls: Vec<iface_value::Make>,
    /// See [`Typed::laws`]; each with its `LawDecl`.
    laws: Vec<(Def, u32, super::LawInfo)>,
    /// Callees of calls whose explicit type argument got E0440: they get
    /// no second one (design 025).
    sc_written: Vec<Span>,
    /// (binding, closure) pairs already reported E0441 or E0421.
    capture_seen: HashSet<(usize, u32)>,
    /// Receiver expressions passed as `mut self` (for E0410).
    mut_receivers: HashSet<u32>,
    /// Receiver expressions passed as `take self` (for E0410).
    take_receivers: HashSet<u32>,
    /// Places changed inside calls, for E0410 through nesting.
    change_sites: capture::ChangeSites,
    /// A constructor call's arguments with their types, kept until the
    /// call is judged: each gives its value away (ruling #116).
    ctor_gives: HashMap<u32, Vec<(u32, Ty)>>,
    /// The record updates whose calls are open, by call.
    updates: HashMap<u32, update::Update>,
    /// Roots each call or sequence has its E0410 for, the parts' included
    /// for a sequence: not judged again above it.
    reported_roots: HashMap<u32, Vec<capture::Root>>,
    /// Every name of a local or `self`, by root and position (E0410).
    name_sites: capture::NameSites,
    /// Each closure with its result type, judged after the walk (E0440).
    closures: Vec<(u32, Ty)>,
    /// Type variables of calls decided by a written expected type that
    /// stores a second-class type, reported where it is written: no E0440
    /// for them.
    sc_vars: HashSet<u32>,
    /// The variables of [`Self::inferred_expect`], and each call's type
    /// variable with the one of the call's expected type it stands at: E0440
    /// on one that leads to a mark only for a capability given itself.
    sc_marks: HashSet<u32>,
    sc_from: HashMap<u32, u32>,
    /// Type variables of calls decided by a type that gives a resource as a
    /// type argument, or a written one that stores a second-class type: no
    /// E0422 for them.
    resource_vars: HashSet<u32>,
    /// The tuple and list elements that got E0440.
    stored_elements: HashSet<u32>,
    /// Where each binding is declared, once something asked
    /// ([`Self::origins`]).
    origins: std::cell::OnceCell<Rc<origins::Origins>>,
    /// The declared field types of each record read ([`Self::record_fields`]).
    record_fields: std::cell::RefCell<HashMap<Def, Rc<HashMap<String, Ty>>>>,
    /// Result variables of closures whose body is `Never`, with no `?`:
    /// each still open defaults to `()` where a `let` without annotation
    /// needs it, or when the enclosing function ends (decision EL-3).
    never_results: Vec<u32>,
    /// Open type variables a call of type `Never` was expected at: a
    /// closure whose result is one, and whose body is `Never`, has result
    /// `Never` (decision EL-3a).
    never_calls: Vec<u32>,
    /// What the linearity pass reads (design 025, part C).
    lin: linear::Facts,
    /// Every package function a body reaches, by the node that reaches it
    /// (design 026).
    reach: Vec<(Span, Reach)>,
    /// The `agl api` sites resolved once the file's types are settled
    /// (design 069).
    api_sites: Vec<(Span, reach::Site)>,
    /// Callee nodes that name a package function or constant.
    item_reached: HashSet<u32>,
    /// Callee nodes that name a std or prelude function or method, until
    /// an argument gives one a function value (decision TL-11k).
    std_callees: HashSet<u32>,
    /// Callee nodes that name a dependency's member by path, constructors
    /// included (decision TL-11p).
    dep_callees: HashSet<u32>,
    /// Every call whose callee has no signature, with its callee: judged
    /// with every node typed ([`Self::escapes`]; decision TL-11p).
    open_calls: Vec<(u32, u32)>,
    /// Expressions handed to dependency code: an argument or receiver of a
    /// callee with no signature, or any expression checked against an
    /// expected type that holds `Unknown` (decision TL-11p); each with
    /// whether it is gated ([`Reach::Escaped`]).
    escape_sites: Vec<(u32, bool)>,
    /// Expressions checked against an expected type that holds a type
    /// variable but no `Unknown` yet, with that type: judged once every
    /// variable has settled (a generic call's parameter).
    open_escapes: Vec<(u32, Ty)>,
    /// Each call of a generic signature: its arguments with their
    /// parameters' declared types ([`Self::generic_escapes`]).
    generic_args: Vec<Vec<(u32, Ty)>>,
    /// Every node naming a package function, with the function.
    /// A dependency member is `None`: unchecked, so anything.
    fn_sites: Vec<(u32, Option<crate::items::Item>)>,
    /// Every `R.of` of a package refinement, with its declaration's unit
    /// and node.
    of_sites: Vec<(u32, usize, u32)>,
    /// Every good call or naming of a member through a bound on a bare
    /// type parameter: the node, the parameter, the interface and the
    /// member (decision TL-11j). Settled once the walk knows which nodes
    /// are called.
    dispatch_sites: Vec<(u32, ParamId, Def, String)>,
    /// Every member access that reaches `member` of every package impl
    /// of an interface: the access node, the interface and the member.
    /// Settled, like
    /// `dispatch_sites`, once the walk knows which nodes are called
    /// (decision TL-11k).
    method_sites: Vec<(u32, Def, String)>,
    /// What lowering reads (design 028).
    facts: Facts,
    /// Each `f` literal placeholder and its type, for `facts.show_tys`.
    placeholders: Vec<(u32, Ty)>,
    /// Each `for` over a collection and its type, for `facts.loop_tys`.
    loops: Vec<(u32, Ty)>,
    /// Each receiver that a `mut self` method cannot change since it is the
    /// name of a loop's element, by the span of its error: the `ForStmt`
    /// and the name's span there, as in `Resolved::copied`.
    copied: HashMap<Span, (u32, Span)>,
    /// Each value that enters a refinement: its node, the expected and
    /// its own type, whether its own type is a literal's, and
    /// Whether the expectation came from the other operand of an operator,
    /// so the value is only read as the base type.
    refine_sites: Vec<(u32, Ty, Ty, bool, bool)>,
    /// Each `mut` argument's place, with its parameter's type: another
    /// module's opaque refinement passed where a wider type may be written
    /// is E0197 (decision RC-11).
    mut_arg_params: Vec<(u32, Ty)>,
    /// The receiver of each `mut self` method call, the method's receiver
    /// type and its name (decisions RC-11, IV-7).
    mut_self_calls: Vec<(u32, Ty, String)>,
    /// The later branches, arms and elements of joins with no expected
    /// type, typed against the first one's base (decision RC-8).
    join_kids: HashSet<u32>,
    /// Each later value of `join_kids` with its join's first value, when
    /// it has one.
    join_heads: Vec<(u32, u32)>,
    /// The values of each nested join that kept its base type, by node.
    join_leaves: HashMap<u32, Vec<(u32, Ty)>>,
    /// The children of each list, tuple, `if`, `match` and container call,
    /// by node, for the joins that hold them (design 295).
    sites: HashMap<u32, join::Site>,
    /// How a container call's arguments fill its result, by argument
    /// list, until the list closes.
    call_plans: HashMap<u32, join::CallPlan>,
    /// The type a later value of a join is typed against, by its first
    /// value's node, with the variables to renew for each later value.
    join_templates: HashMap<u32, (Ty, Vec<u32>)>,
    /// The expected type of each list, `if` and `match` joining its own
    /// values while it holds an open join variable, by node.
    held_joins: HashMap<u32, Ty>,
    /// Each value and type-argument position a join found open, as
    /// `None`'s (decision RC-8g): an enclosing join reads it as open too,
    /// though the inner join has bound it.
    open_slots: HashSet<(u32, usize)>,
    /// Set while an argument join gathers its values when one of them, or
    /// the parameter it meets, has a refinement chain with no root
    /// (E0254): the join's variable then settles at `Unknown` (IV-19).
    rootless: bool,
    /// The type variables of calls' type parameters bounded by `Add`,
    /// `Sub` or `Mul`, which a refinement does not implement: found from
    /// a value, they settle at its base (DOC-SPEC 12, decision IV-14).
    arith_vars: HashSet<u32>,
    /// The type variables that stand for a std listing's `C`, each with the
    /// argument for it, once one whose type was not known is typed.
    caller_vars: HashMap<u32, Option<u32>>,
    /// What each type variable met as an argument's whole type, before a
    /// refinement is read at its root; kept only when an operator `impl`
    /// was set aside, whose bounds it judges (decision OP-R2).
    var_args: HashMap<u32, Vec<Ty>>,
    /// Each callee whose bound use `poisoned_use` excused and which
    /// returns that bare parameter, with the arguments' refinements its
    /// result is read at (decision OP-R2c).
    excused_calls: HashMap<u32, Vec<Ty>>,
    /// The `arith_vars` that `bind_var` added, in order, so a unification
    /// that is undone takes them back.
    arith_log: Vec<u32>,
    /// The private variables that the first argument of a join of
    /// generic arguments is typed against: it binds a refinement exactly
    /// (decision RC-8b).
    join_vars: HashSet<u32>,
    /// The argument joins of each call's argument list, by list node.
    arg_joins: HashMap<u32, Vec<ArgJoin>>,
    /// The deferred lambdas of each call's argument list, by list node, and
    /// the held lambda leaves of each bare join, by join node: typed after
    /// its other values, once its joins settle (decisions RC-8e, RC-8m).
    plans: HashMap<u32, Vec<u32>>,
    /// The lambda leaves of nested arguments a plan holds, not yet
    /// reached: [`drive`] puts a placeholder where each goes (design 523).
    held: HashSet<u32>,
    /// The lambda leaves a bare join holds, not a call (design 540): only
    /// these can miss an inner join ([`Walk::leaf_missed`], #578).
    bare_leaves: HashSet<u32>,
    /// Each held lambda leaf's placeholder: what it is typed against once
    /// its call's joins settle (design 523).
    leaf_expect: HashMap<u32, Ty>,
    /// The held lambda leaves with a placeholder, not yet typed.
    waiting: HashSet<u32>,
    /// The variables standing for held lambda leaves' placeholders: each
    /// placeholder's as it is made, and each one a placeholder is bound to
    /// at a join ([`Walk::site_join`]), so a join tests its own values'
    /// variables, not every leaf still waiting.
    placeholder_vars: HashSet<u32>,
    /// The bare `if`s and `match`es none of whose values is live, every
    /// one a placeholder or `Never`: their own value adds no value to an
    /// enclosing join either ([`Walk::placeholder`], design 540).
    placeholder_joins: HashSet<u32>,
    /// The nested `if`s and `match`es a bare join's leaf walk went
    /// through: they plan no leaves of their own ([`Walk::plan_bare_join`]).
    walked_joins: HashSet<u32>,
    /// Each bare join's joined type, by join node, from its settle until
    /// its frame closes ([`Walk::site_join`]).
    settled: HashMap<u32, Option<Ty>>,
    /// Each `take` whose type a call's type parameter decides: an argument
    /// at a generic `take T` parameter, or an untyped function literal
    /// parameter. Judged once settled (E0502, decision MC-14).
    take_sites: Vec<(u32, Ty)>,
    /// Each constructor used as a function value, not called, with its
    /// name: judged once settled for a `read` slot that may hold a
    /// resource (decision RS-27).
    ctor_values: Vec<(u32, String)>,
    /// Function literal parameters with no type source: no expected
    /// function type and none written (E0210, DOC-SPEC 5 "Closures"). Each
    /// is the parameter node, its literal and its position.
    untyped_lits: Vec<(u32, u32, usize)>,
    /// Function literals bound by a `let` of one name, by binding: a call
    /// through the binding suggests its parameters' types.
    let_lambdas: HashMap<usize, u32>,
    /// The arguments of calls through such a binding, by literal and
    /// position.
    lit_args: HashMap<(u32, usize), Vec<u32>>,
    /// The type of every expression node, for the interval proofs
    /// (design 058). Settled after the file.
    node_tys: Vec<(u32, Ty)>,
    /// Each node's latest entry in `node_tys`, for a lookup by node.
    node_ty_at: HashMap<u32, usize>,
    /// For each refinement level met by [`Self::deep_chain`] whose chain
    /// ends at a root that is not an unbound variable, how many levels lie
    /// above that root.
    deep_rooted: HashMap<Ty, usize>,
    /// Calls an argument or receiver of which is in `deep_unknown`: the
    /// call is `Unknown`, with no report.
    silent_calls: HashSet<u32>,
    /// Expressions made `Unknown` for a too-deep chain (E0254), reported
    /// at them or for a cause reported before.
    deep_unknown: HashSet<u32>,
    /// The field reads `name.field` already reported too deep, by the
    /// binding `name` resolves to: a later read is `Unknown` silently.
    deep_fields: HashSet<(usize, String)>,
    /// Each `/` and `%`: its divisor is judged after the file (E0710).
    div_sites: Vec<u32>,
    /// Each `+ - * /` and prefix `-`: whether its result fits is judged
    /// after the file (design 437).
    arith_sites: Vec<u32>,
    /// The functions with a `requires` clause found as callees, by callee
    /// node, and whether the call passes a receiver (designs 286, 436).
    req_callees: HashMap<u32, (interval::Callee, bool)>,
    /// Each call to one: its `requires` clauses are judged after the file
    /// (E0701).
    req_sites: Vec<interval::ReqSite>,
    /// The std method calls on an `Option` or `Result` (STB-3).
    wrapped_calls: Vec<wrapped::WrappedCall>,
    /// The callee nodes of calls whose type argument was reported, each
    /// with the type parameters it was given for: a function literal's
    /// parameter typed by one gets no second report (#312).
    targ_reported: HashMap<u32, Vec<ParamId>>,
    /// Whether a function's type parameter may stand for a resource in its
    /// body (decision SL-38), by parameter.
    may_resource: std::cell::RefCell<HashMap<ParamId, bool>>,
    /// The callee node of every call.
    called: HashSet<u32>,
    /// Whether a value of package type `(module, name)` with no type
    /// arguments may hold a package function value
    /// ([`Self::holds_fn_value`]), by type, across the unit's bodies.
    fn_value_heads: std::cell::RefCell<HashMap<(usize, Rc<str>), bool>>,
}

/// A package function a body reaches (design 026): one item, or every
/// package impl's method of an interface, when the call dispatches.
#[derive(Clone, Debug)]
pub(crate) enum Reach {
    /// A function or constant of the package.
    Item(crate::items::Item),
    /// `member` of every package impl of `iface`; `taken` when named as a
    /// value rather than called (`H.make`): only a call through a
    /// function value may run it (decisions TL-6, TL-11k).
    Method {
        iface: Def,
        member: String,
        taken: bool,
    },
    /// A member of a dependency: unchecked, so anything.
    Dependency,
    /// A std function whose DOC-SPEC 13 signature has a contract.
    StdContract,
    /// A method implicit dispatch may run: an operator, an
    /// interpolation, or a call's bound on a package type (design 069).
    Dispatch(crate::items::Item),
    /// Every package impl of an interface: dispatch on a type parameter
    /// or an undecided type (design 069).
    Hub(Def),
    /// The holder owns a foreign resource, whose abandon action is C
    /// (design 069).
    Foreign,
    /// The holder owns a value that may be a foreign resource (a type
    /// parameter, an undecided type, a `stream.Boxed`): foreign when the
    /// package declares a foreign resource type or a dependency may.
    MaybeForeign,
    /// A function named as a value rather than called: a call through a
    /// function value may run it.
    Taken(crate::items::Item),
    /// A dependency member named as a value: a call through a function
    /// value may run it.
    TakenDependency,
    /// A call through a function value of the package: it may call any
    /// function taken as a value.
    ValueCall,
    /// A call that may call any function handed to dependency code (the
    /// escaped set): a dependency member's, not a constructor's, or one
    /// with no signature given a value whose type holds `Unknown`, a
    /// function or a type parameter not bounded by `Data`/`Json`. The
    /// compile-time evaluator cannot follow it (decisions TL-11o,
    /// TL-11p). `hands`: an argument or the receiver hands a package
    /// function value by what it is. Since an error also leaves a value
    /// untyped, the call counts only in a package with no error that can,
    /// unless `ungated`: a dependency member named by path that hands
    /// one (decision TL-11m).
    EscapeCall { hands: bool, ungated: bool },
    /// A package function handed to dependency code: in the escaped set
    /// (decision TL-11p). `gated`: found only where an `Unknown` from an
    /// error looks the same (an expected type, an argument of a callee
    /// with no signature that is not a dependency member), so it counts
    /// only in a package with no error that can leave one (TL-11m).
    Escaped {
        item: crate::items::Item,
        gated: bool,
    },
    /// A value handed to dependency code that came through function-typed
    /// package flow: every function taken as a value is in the escaped set
    /// (decision TL-11p). `gated` as for `Escaped`.
    EscapedAll { gated: bool },
    /// Dispatch on a value whose type may be a dependency's (a type
    /// parameter or an untyped value), so it may run the dependency's code.
    Open,
    /// `R.of` of package refinement `R`, by its declaration's unit and
    /// node: it reads the constants in `R`'s bounds (decision TL-11).
    /// `taken` when named as a value rather than called.
    Refine { unit: usize, decl: u32, taken: bool },
    /// The holder makes, changes or decodes a record whose type, by its
    /// declaration's unit and node, has an invariant (design 937).
    Record { unit: usize, decl: u32, how: How },
    /// A `json.decode` whose type holds type parameter `p` of the holder:
    /// each instance decodes `p`'s argument (decision TL-11e).
    DecodeParam(ParamId),
    /// An instance of package generic function `callee` at type arguments
    /// `targs`, settled; `taken` when named as a value rather than called
    /// (decision TL-11e).
    Instance {
        callee: crate::items::Item,
        targs: Vec<(ParamId, Ty)>,
        taken: bool,
    },
    /// A call of `member` of `iface` through a bound on the holder's type
    /// parameter `param`: each instance's argument for `param` picks the
    /// impl it runs (decision TL-11j). `taken` when the member is named as
    /// a value rather than called (`H.make`): only a call through a
    /// function value may run it (decision TL-6).
    BoundDispatch {
        param: ParamId,
        iface: Def,
        member: String,
        taken: bool,
    },
    /// A call that proves every `requires` clause of its callee, package
    /// function `Some(it)` or a std function, at its callee's `Item` or
    /// `StdContract` span: it passes on no `Contract` for them (decision
    /// API-6).
    Proved(Option<crate::items::Item>),
}

/// How a [`Reach::Record`] runs the clause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum How {
    /// At a site not proved: a false clause traps `Contract`.
    Checked,
    /// In a call of the constructor, named as a value.
    Taken,
    /// In a decode or a generator: a false clause is an error, or another
    /// draw, and only what the clause calls can trap.
    Decoded,
}

impl Reach {
    /// Whether only `agl api` reads it: `agl check` reads the items,
    /// methods and function values for E0260, and lowering the items
    /// (design 069).
    pub(crate) fn api_only(&self) -> bool {
        !matches!(
            self,
            Reach::Item(_)
                | Reach::Method { .. }
                | Reach::Taken(_)
                | Reach::ValueCall
                | Reach::EscapeCall { .. }
                | Reach::Escaped { .. }
                | Reach::EscapedAll { .. }
                | Reach::Record { .. }
                | Reach::DecodeParam(_)
                | Reach::Instance { .. }
                | Reach::BoundDispatch { .. }
        )
    }
}

/// One inferred type argument awaiting its bounds.
struct BoundUse {
    var: Ty,
    param: ParamId,
    /// Every use of `param` in the callee's signature is inside a
    /// resource type's arguments (decision SL-29).
    wrapped: bool,
    of: Rc<GenericUse>,
}

/// One use of a generic function, method or constructor.
struct GenericUse {
    /// The callee's node: its std fact names a std function.
    node: u32,
    span: Span,
    callee: String,
    /// The whole use's variables, which a bound's arguments may name
    /// (`T: Into<U>`, design 020).
    vars: Vec<(ParamId, Ty)>,
    /// The call's receiver type, for a method called through one.
    recv: Option<Ty>,
    /// The type that method is declared on, its parameters free.
    on: Option<Ty>,
    /// The type a call with no receiver returns (`stream.Reader.over`).
    built: Option<Ty>,
    decl: Declared,
}

/// What a generic function or constructor declares, its type parameters
/// free.
enum Declared {
    Fn(Rc<Sig>),
    Ctor(Rc<Ctor>),
}

/// Types one file. Returns the settled type of each `let`/`var` value, and
/// the spans of bare sub-pattern names that are not fields (PAT-1).
pub(crate) fn check_file(
    env: &Env<'_>,
    unit: usize,
    res: &Resolved,
    out: &mut Vec<Diagnostic>,
) -> Typed {
    let Some(mut w) = Walk::new(env, unit, res, out) else {
        return Typed::default();
    };
    // A member mistake a bound of this file made is reported once (N-17).
    w.member_seen = env.take_bound_members(unit);
    let ast = w.ast;
    if let Some(root) = ast.tree().root() {
        drive(&mut w, ast.tree(), root);
    }
    w.finish();
    w.notrap();
    w.noalloc();
    // Last, so a shape with an error in it has that report alone.
    w.element_copies();
    w.facts.bindings = (w.bindings.iter())
        .map(|(&id, t)| (id, w.tab.settle(t)))
        .collect();
    let lambdas = std::mem::take(&mut w.facts.lambda_tys);
    w.facts.lambda_tys = (lambdas.into_iter())
        .map(|(n, t)| (n, w.tab.settle(&t)))
        .collect();
    w.captured_fields();
    let values = std::mem::take(&mut w.facts.value_tys);
    w.facts.value_tys = (values.into_iter())
        .map(|(n, t)| (n, w.tab.settle(&t)))
        .collect();
    Typed {
        facts: w.facts,
        values: w.values,
        stray: w.stray_names,
        dead: w.dead_patterns,
        mode_misses: w.mode_misses.keys().map(|&p| w.ast.span(p)).collect(),
        of_drops: w.of_drops,
        statements: w.statements,
        laws: w.laws.into_iter().map(|(d, _, l)| (d, l)).collect(),
        reach: w.reach,
    }
}

impl<'e, 'a> Walk<'e, 'a> {
    /// A walk of `unit` reporting into `out`, before any node is entered.
    /// `None` when the unit has no syntax tree or module.
    fn new(
        env: &'e Env<'a>,
        unit: usize,
        res: &'e Resolved,
        out: &'e mut Vec<Diagnostic>,
    ) -> Option<Self> {
        let (Some(ast), Some(module)) = (env.ast(unit), env.module_of(unit)) else {
            return None;
        };
        let mut w = Walk {
            env,
            ast,
            unit,
            module,
            res,
            out,
            tab: Table::default(),
            frames: Vec::new(),
            lambdas: Vec::new(),
            arm: None,
            bindings: HashMap::new(),
            scope: Scope {
                unit,
                ..Scope::default()
            },
            saved_scopes: Vec::new(),
            fns: Vec::new(),
            lits: Vec::new(),
            lit_errs: Vec::new(),
            callees: HashMap::new(),
            skip: None,
            pending_args: None,
            stand_in_withs: HashMap::new(),
            values: HashMap::new(),
            ensures: 0,
            member_seen: std::collections::HashSet::new(),
            member_repeats: Vec::new(),
            std_unknown: std::collections::HashSet::new(),
            std_bindings: std::collections::HashSet::new(),
            stray_names: Vec::new(),
            update_bodies: Vec::new(),
            path_captures: Vec::new(),
            dead_patterns: Vec::new(),
            unused_names: HashSet::new(),
            dropped: Vec::new(),
            guard_errors: Vec::new(),
            error_names: HashSet::new(),
            declared: Vec::new(),
            mode_misses: HashMap::new(),
            of_drops: HashSet::new(),
            of_calls: res.of_fixes.iter().map(|&(_, c)| c).collect(),
            statements: HashSet::new(),
            str_ops: HashSet::new(),
            value_mismatch: None,
            op_errs: HashSet::new(),
            diag_ix: std::cell::RefCell::default(),
            path_calls: HashMap::new(),
            conversions: HashMap::new(),
            late_conversions: Vec::new(),
            untyped_params: HashSet::new(),
            earlier_errs: Vec::new(),
            quiet_vars: Vec::new(),
            call_quiet: Vec::new(),
            err_fed: Vec::new(),
            ambiguous: None,
            deferred_paths: Vec::new(),
            forall_sites: Vec::new(),
            targ_sites: HashMap::new(),
            bound_uses: Vec::new(),
            iface_calls: Vec::new(),
            laws: Vec::new(),
            sc_written: Vec::new(),
            capture_seen: HashSet::new(),
            mut_receivers: HashSet::new(),
            take_receivers: HashSet::new(),
            change_sites: Default::default(),
            ctor_gives: HashMap::new(),
            updates: HashMap::new(),
            reported_roots: HashMap::new(),
            name_sites: Default::default(),
            never_calls: Vec::new(),
            closures: Vec::new(),
            sc_vars: HashSet::new(),
            sc_marks: HashSet::new(),
            sc_from: HashMap::new(),
            resource_vars: HashSet::new(),
            stored_elements: HashSet::new(),
            origins: std::cell::OnceCell::new(),
            record_fields: std::cell::RefCell::default(),
            never_results: Vec::new(),
            lin: linear::Facts::default(),
            reach: Vec::new(),
            api_sites: Vec::new(),
            item_reached: HashSet::new(),
            std_callees: HashSet::new(),
            dep_callees: HashSet::new(),
            open_calls: Vec::new(),
            escape_sites: Vec::new(),
            open_escapes: Vec::new(),
            generic_args: Vec::new(),
            fn_sites: Vec::new(),
            of_sites: Vec::new(),
            dispatch_sites: Vec::new(),
            method_sites: Vec::new(),
            called: HashSet::new(),
            facts: Facts::default(),
            placeholders: Vec::new(),
            loops: Vec::new(),
            copied: HashMap::new(),
            refine_sites: Vec::new(),
            mut_arg_params: Vec::new(),
            mut_self_calls: Vec::new(),
            join_kids: HashSet::new(),
            join_heads: Vec::new(),
            join_leaves: HashMap::new(),
            sites: HashMap::new(),
            call_plans: HashMap::new(),
            join_templates: HashMap::new(),
            held_joins: HashMap::new(),
            open_slots: HashSet::new(),
            rootless: false,
            arith_vars: HashSet::new(),
            caller_vars: HashMap::new(),
            var_args: HashMap::new(),
            excused_calls: HashMap::new(),
            arith_log: Vec::new(),
            join_vars: HashSet::new(),
            arg_joins: HashMap::new(),
            plans: HashMap::new(),
            held: HashSet::new(),
            bare_leaves: HashSet::new(),
            leaf_expect: HashMap::new(),
            waiting: HashSet::new(),
            placeholder_vars: HashSet::new(),
            placeholder_joins: HashSet::new(),
            walked_joins: HashSet::new(),
            settled: HashMap::new(),
            take_sites: Vec::new(),
            ctor_values: Vec::new(),
            untyped_lits: Vec::new(),
            let_lambdas: HashMap::new(),
            lit_args: HashMap::new(),
            node_tys: Vec::new(),
            node_ty_at: HashMap::new(),
            deep_rooted: HashMap::new(),
            silent_calls: HashSet::new(),
            deep_unknown: HashSet::new(),
            deep_fields: HashSet::new(),
            div_sites: Vec::new(),
            arith_sites: Vec::new(),
            req_callees: HashMap::new(),
            req_sites: Vec::new(),
            wrapped_calls: Vec::new(),
            targ_reported: HashMap::new(),
            may_resource: std::cell::RefCell::default(),
            fn_value_heads: std::cell::RefCell::default(),
        };
        w.sc_written = w.written_second_class();
        // The earlier passes' errors, sorted, for a conversion's `quiet`.
        w.earlier_errs = w.out.iter().map(|d| d.span).collect();
        w.earlier_errs.sort_by_key(|s| (s.start, s.end));
        w.unused_names = (w.out.iter())
            .filter(|d| d.code == "name-binding-unused")
            .map(|d| d.span)
            .collect();
        Some(w)
    }

    /// The steps after the walk: settles what it left open and reports
    /// what needs the whole file typed. Returns how many diagnostics were
    /// out when the refinement sites began to be judged.
    fn finish(&mut self) -> usize {
        self.default_never_results(None);
        self.undecided_foralls();
        self.check_bound_uses();
        self.check_iface_makes();
        self.check_wrapped_calls();
        self.report_take_sites();
        self.report_lending_ctor_values();
        self.report_untyped_lits();
        self.closure_results();
        self.late_conversions();
        self.undecided_calls();
        self.undecided_makes();
        self.judge_captured_paths();
        self.linearity();
        self.escapes();
        self.taken_functions();
        let lits = std::mem::take(&mut self.facts.lits);
        self.facts.lits = lits
            .into_iter()
            .map(|(n, t)| (n, self.tab.settle(&t)))
            .collect();
        for (n, t) in std::mem::take(&mut self.placeholders) {
            let t = self.tab.settle(&t);
            let name = self.name_of(&self.env.root(&t));
            self.facts.show_names.insert(n, name);
            self.facts.show_tys.insert(n, t);
        }
        for (n, t) in std::mem::take(&mut self.loops) {
            let t = self.tab.settle(&t);
            self.facts.loop_tys.insert(n, t);
        }
        self.advise_copies();
        self.settle_dispatch_facts();
        let judged = self.out.len();
        self.settle_refine_sites();
        self.invariant_reach();
        self.settle_api_reach();
        // Last, so a change with an error of its own has that one report.
        self.unread_changes();
        self.stale_looks();
        self.dropped_errors();
        self.never_returned();
        #[cfg(test)]
        tests::record_nones(&self.tab);
        judged
    }
}

/// How to handle a value E0330 or E0331 reports: a task is finished by
/// its own methods (DOC-SPEC 11), a `Result` by `?` or `match`. A
/// deferred call's `Result` can only take `?`, which makes an `Err` the
/// function's result (DOC-SPEC 10, "Defer").
fn handle_advice(t: &Ty, deferred: bool) -> &'static str {
    match t {
        Ty::Named(Def::Prelude("Task"), _) => "finish it with `join` or `cancel`, or return it",
        Ty::Named(Def::Prelude("Result"), _) if deferred => {
            "handle it with `?`, in a function that returns `Result`, so that an `Err` from the deferred call becomes its result"
        }
        _ => "handle it with `?` or `match`, or return it",
    }
}

impl Facts {
    /// The function literal written as the body of call `n`, when it calls
    /// the `update` or `update_all` of a std collection (DOC-SPEC 13).
    pub(crate) fn update_body(&self, ast: &Ast<'_>, n: u32) -> Option<u32> {
        let callee = ast.nodes(n).next()?;
        let to = self.std.get(&callee)?;
        if !matches!(to.name.as_str(), "update" | "update_all") || !to.method {
            return None;
        }
        let args = ast.node_of(n, SyntaxKind::ArgList)?;
        ast.nodes(args)
            .find_map(|a| ast.node_of(a, SyntaxKind::Lambda))
    }
}

/// What the type pass hands back for `types::check_file` to settle.
#[derive(Default)]
pub(crate) struct Typed {
    /// The type of each value node of a whole `let`/`var` binding.
    pub(crate) values: HashMap<u32, Ty>,
    /// PAT-1: names whose E0161 an E0200 replaces.
    pub(crate) stray: Vec<Span>,
    /// Patterns of unreachable arms: E0108's removal fix also clears the
    /// E0161 of each binding in them.
    pub(crate) dead: Vec<Span>,
    /// Lambda parameters that leave out an expected `mut`: the scope
    /// walk's E0400 on assigning one gives way to the lambda's E0200.
    pub(crate) mode_misses: Vec<Span>,
    /// `CallExpr`s of `Pct(3)` whose expected type takes no `Option`, so
    /// the `.of` fix would only trade E0199 for E0200 (design 013).
    pub(crate) of_drops: HashSet<u32>,
    /// Plain literals typed `sql.Statement` (design 014).
    pub(crate) statements: HashSet<u32>,
    /// Each interface's laws in declaration order, for the impl side of
    /// E0250 (DOC-SPEC 6 and 12, decisions GN-10, LT-2c).
    pub(crate) laws: super::Laws,
    /// The package functions each body reaches (design 026).
    pub(crate) reach: Vec<(Span, Reach)>,
    /// What lowering reads (design 028).
    pub(crate) facts: Facts,
}

/// What the type pass resolved, for lowering (design 028). Lowering reads
/// only these and the syntax: a node with no fact lowers to an unsupported
/// node, so a fact the pass does not record never runs the wrong code.
#[derive(Default)]
pub(crate) struct Facts {
    /// Each callee `T` of a conversion `T(value)`: the numeric type it
    /// converts to (design 050).
    pub(crate) conversions: HashMap<u32, Prim>,
    /// Each node that names a package function or constant: a callee, a
    /// method, an associated function or constant, a qualified name.
    pub(crate) items: HashMap<u32, crate::items::Item>,
    /// Each `FieldExpr` that is a method call's callee on a value.
    pub(crate) receivers: HashSet<u32>,
    /// Each method callee whose method takes `mut self`.
    pub(crate) mut_receivers: HashSet<u32>,
    /// Each `FieldExpr` that reads a field of a package type.
    pub(crate) fields: HashSet<u32>,
    /// Each `FieldExpr` reading a field of a std record whose body the
    /// checker does not type yet (#149, design 037): read by name.
    pub(crate) loose_fields: HashSet<u32>,
    /// Each `T.min_value` or `T.max_value` of an integer type: its value
    /// and type (decision SB-2).
    pub(crate) int_consts: HashMap<u32, (i128, Prim)>,
    /// Each node naming a std module's constructor, `env.Platform` or
    /// `fs.NotFound`: its module and name (design 037).
    pub(crate) std_ctors: HashMap<u32, (&'static str, String)>,
    /// Each `FieldExpr` that names a method of the prelude `Test`.
    pub(crate) test_methods: HashMap<u32, String>,
    /// Each node that names a constructor: the type it builds.
    pub(crate) ctors: HashMap<u32, Ty>,
    /// Each of those named as a value rather than called, of a type with an
    /// invariant (design 937).
    pub(crate) ctor_values: HashSet<u32>,
    /// Each integer and float literal's type, settled after the file.
    pub(crate) lits: HashMap<u32, Ty>,
    /// Each node that names a std member the checker types (design 031):
    /// a method's callee, an associated function, a std module's function
    /// or constant. The owner is its `impl` header's type, or its module.
    pub(crate) std: HashMap<u32, StdFact>,
    /// Each call to a package function that proves a `requires` clause of
    /// its callee: one entry per `requires` clause, in declaration order,
    /// whether the call proves it, so its check is dropped (design 436).
    pub(crate) proved: HashMap<u32, Box<[bool]>>,
    /// Each `ensures` clause that holds wherever its function returns, so
    /// nothing checks it (design 1092).
    pub(crate) ensures_proved: HashSet<u32>,
    /// Each constructor call, record update, assignment and call with a
    /// `mut` place that makes or changes a record with an invariant: what
    /// it checks (design 937).
    pub(crate) invariants: HashMap<u32, Checks>,
    /// Each `old(e)` call of an `ensures` clause, and each `result` there
    /// that names the result (DOC-SPEC 12; OL-2): lowering reads these.
    pub(crate) old_calls: HashSet<u32>,
    pub(crate) clause_results: HashSet<u32>,
    /// The callee of each `testing.stand_in` call whose replacement takes
    /// the test's `Io` before the target's parameters (ruling #349).
    pub(crate) leading_io: HashSet<u32>,
    /// Each `f` literal placeholder's type as a message names it, for
    /// what lowering does not build.
    pub(crate) show_names: HashMap<u32, String>,
    /// Each `R.of` callee: the refinement it checks.
    pub(crate) refine_of: HashMap<u32, RefineOf>,
    /// Each node that names a generic item (a function, method,
    /// associated function, constructor, std member, or a function used
    /// as a value): what each of its type parameters stands for, the
    /// enclosing `impl`'s included (design 034). Settled after the file;
    /// may name the body's own type parameters.
    pub(crate) targs: HashMap<u32, Vec<(ParamId, Ty)>>,
    /// Each `@noalloc` function's or method's `FnDecl`: what it builds
    /// over type parameters and the marked generic functions it calls
    /// (design 842).
    pub(crate) noalloc: HashMap<u32, noalloc::Summary>,
    /// What each `@notrap` function does with a value of unknown type, in
    /// source order (design 938).
    pub(crate) notrap: Vec<notrap::Unknown>,
    /// Each callee the checker resolved through an interface rather than
    /// to one function: a bound, a union, an interface path, `T.f()`, or
    /// a built-in implementation (design 034).
    /// One whose `self_ty` is an interface's type is called through the
    /// value (decision IF-1).
    pub(crate) dispatch: HashMap<u32, Dispatch>,
    /// Each callee of a call that makes a value of an interface's type:
    /// that type, and the type of what it is made from (decision IF-2).
    pub(crate) iface_makes: HashMap<u32, (Ty, Ty)>,
    /// Each `+ - * < <= > >=` expression: its operands' type, a
    /// refinement as its base.
    pub(crate) ops: HashMap<u32, Ty>,
    /// Each `/` and prefix `-` expression: its operands' type, a
    /// refinement as its base (design 437). `+ - *` have theirs in `ops`
    /// alone: [`Facts::arith_ty`] reads both.
    pub(crate) arith: HashMap<u32, Ty>,
    /// Each of those whose result the interval rules prove fits its
    /// integer type's range, so it runs no check (design 437).
    pub(crate) fits: HashSet<u32>,
    /// The untainted interval of each integer `/` and `%` divisor and
    /// integer shift count that has one, so code generation drops the
    /// guards it rules out (design 716).
    pub(crate) known: HashMap<u32, (i128, i128)>,
    /// Each `f` literal placeholder: its type.
    pub(crate) show_tys: HashMap<u32, Ty>,
    /// Each `for` over a collection: the collection's type.
    pub(crate) loop_tys: HashMap<u32, Ty>,
    /// Each `is` pattern: the member type it names.
    pub(crate) is_pats: HashMap<u32, Ty>,
    /// Each constructor pattern that type-checked: the type owning its
    /// variant, and the type of the value it matches. On an error union
    /// the pattern matches only the owner's member (design 750).
    pub(crate) ctor_pats: HashMap<u32, (Ty, Ty)>,
    /// Each local binding's type by binding id, settled, for the compiled
    /// backend's frame types (design 707).
    pub(crate) bindings: HashMap<usize, Ty>,
    /// Each `find_cause` callee: the type searched, and the one sought.
    pub(crate) causes: HashMap<u32, (Ty, Ty)>,
    /// Each place a resource or task binding is given away through (a
    /// `take` argument, a constructor's argument, a `let`, a `return`):
    /// lowering moves it out (design 048).
    pub(crate) moves: HashSet<u32>,
    /// Each scoped literal that takes resources from its surroundings: the
    /// bindings it takes (design 048).
    pub(crate) lambda_takes: HashMap<u32, Vec<usize>>,
    /// The type, settled, of each `FieldExpr` in a literal written as the
    /// body of a std `update`, which captures the field and not the value
    /// that holds it (DOC-SPEC 5, "Closures"; design 999).
    pub(crate) captured_fields: HashMap<u32, Ty>,
    /// Each lambda's function type, settled, for the compiled backend
    /// (design 713).
    pub(crate) lambda_tys: HashMap<u32, Ty>,
    /// The function type of each node naming a std function or a
    /// constructor with fields, settled, for the compiled backend's value
    /// form (BK-63).
    pub(crate) value_tys: HashMap<u32, Ty>,
    /// What `agl query interval` found at [`Env::interval_at`], in its
    /// unit (design 633).
    pub(crate) interval: Option<crate::query::interval::Answer>,
    /// With [`Env::copies`], each change of a get, change, put back that
    /// `format-element-copy-redundant` reports (design 1000).
    pub(crate) item_changes: Vec<Span>,
    /// With [`Env::safeguards`], each direct call of a package function
    /// with a `requires` clause: the call, and the callee's unit and node
    /// (design 1092). `proved` has the clauses it proves.
    pub(crate) req_calls: Vec<(u32, (usize, u32))>,
}

impl Facts {
    /// The operands' type of arithmetic expression `n` (`+ - * /`, prefix
    /// `-`), a refinement as its base.
    pub(crate) fn arith_ty(&self, n: u32) -> Option<&Ty> {
        self.arith.get(&n).or_else(|| self.ops.get(&n))
    }

    /// Each callee of a call that makes a value of its type argument out of
    /// JSON or by drawing it: `json.decode<T>` and `t.forall<T>`. In no
    /// order.
    pub(crate) fn makers(&self) -> impl Iterator<Item = u32> {
        let decodes = (self.std.iter())
            .filter(|(_, f)| f.owner == "json" && f.name == "decode" && !f.method)
            .map(|(&n, _)| n);
        let draws = (self.test_methods.iter())
            .filter(|(_, m)| *m == "forall")
            .map(|(&n, _)| n);
        decodes.chain(draws)
    }

    /// Whether arithmetic expression `n` checks that its integer result
    /// fits its type: the one answer that lowering drops the check on and
    /// `@notrap` accepts (design 938). `root` brings a recorded type to the
    /// caller's view of it, its refinements stripped.
    pub(crate) fn overflow(&self, n: u32, root: impl Fn(&Ty) -> Ty) -> Overflow {
        let int = self
            .arith_ty(n)
            .is_some_and(|t| matches!(root(t), Ty::Prim(p) if p.is_int()));
        match (int, self.fits.contains(&n)) {
            (false, _) => Overflow::None,
            (true, false) => Overflow::Checked,
            (true, true) => Overflow::Proved,
        }
    }

    /// The member of an error union that constructor pattern `p` matches:
    /// the type owning its variant, when the value it matches is a union
    /// (design 750). `None` when that value is no union or `p` recorded no
    /// fact. `ty` brings a recorded type to the caller's view of it.
    pub(crate) fn ctor_member(&self, p: u32, ty: impl Fn(&Ty) -> Ty) -> Option<Ty> {
        let (owner, scrut) = self.ctor_pats.get(&p)?;
        matches!(ty(scrut), Ty::Union(_)).then(|| ty(owner))
    }
}

/// A call resolved through an interface (design 034): which impl runs is
/// decided once `self_ty` is known, per instance.
#[derive(Clone, Debug)]
pub(crate) struct Dispatch {
    pub(crate) iface: Def,
    pub(crate) member: String,
    pub(crate) self_ty: Ty,
    /// The member takes `self`, and the callee's base is the receiver.
    pub(crate) receiver: bool,
}

/// A std member, as its signature line names it.
#[derive(Clone, Debug)]
pub(crate) struct StdFact {
    pub(crate) owner: &'static str,
    pub(crate) name: String,
    /// A std constant, such as `math.pi`: read, not called.
    pub(crate) constant: bool,
    /// A method: the callee's base is its receiver.
    pub(crate) method: bool,
    /// Whether the interpreter runs it; the I/O std waits for build step 5.
    pub(crate) built: bool,
}

/// Whether std owner `owner` is a built-in integer type.
pub(crate) fn is_int_owner(owner: &str) -> bool {
    matches!(
        owner,
        "Int" | "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" | "UInt32" | "UInt64"
    )
}

/// Whether std member `owner.name` is an integer operation that can trap
/// `Overflow` (design 437, QY-3): each native that checks its result
/// against an integer range. These are the natives `abs`, `int_pow`, `gcd`
/// and `lcm` in `agl-interp`'s `natives/num.rs`; a native added there that
/// traps `Overflow` is listed here too, or `agl query overflow` misses it.
pub(crate) fn std_may_overflow(owner: &str, name: &str) -> bool {
    match name {
        "abs" | "pow" => is_int_owner(owner),
        "gcd" | "lcm" => owner == "math",
        _ => false,
    }
}

/// The refinement an `R.of` checks.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RefineOf {
    /// A package refinement: its declaration.
    Pkg { unit: usize, decl: u32 },
    /// `Natural`, `Positive` or `Byte`.
    Prelude(&'static str),
    /// A std module's refinement, `net.Port`: module, then type.
    Std(&'static str, &'static str),
}

fn is_expr(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::Literal
            | SyntaxKind::StringLit
            | SyntaxKind::NameExpr
            | SyntaxKind::TodoExpr
            | SyntaxKind::UnitExpr
            | SyntaxKind::ParenExpr
            | SyntaxKind::TupleExpr
            | SyntaxKind::ListExpr
            | SyntaxKind::IfExpr
            | SyntaxKind::MatchExpr
            | SyntaxKind::SelectExpr
            | SyntaxKind::Lambda
            | SyntaxKind::BinExpr
            | SyntaxKind::PrefixExpr
            | SyntaxKind::FieldExpr
            | SyntaxKind::CallExpr
            | SyntaxKind::TryExpr
            | SyntaxKind::Block
            | SyntaxKind::ErrorExpr
    )
}

fn is_pattern(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::WildcardPat
            | SyntaxKind::BindPat
            | SyntaxKind::LiteralPat
            | SyntaxKind::RangePat
            | SyntaxKind::CtorPat
            | SyntaxKind::TuplePat
            | SyntaxKind::IsPat
            | SyntaxKind::UnitPat
    )
}

/// `sql.Statement` (decision T-17).
fn statement() -> Ty {
    Ty::Named(Def::Std("sql", "Statement"), Vec::new())
}

fn is_statement(t: &Ty) -> bool {
    matches!(t, Ty::Named(Def::Std("sql", "Statement"), _))
}

fn has_type_params(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::FnDecl | SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl | SyntaxKind::FnSig
    )
}

impl Walk<'_, '_> {
    fn name_of(&self, t: &Ty) -> String {
        let env = self.env;
        let unit = self.unit;
        self.tab.display(t, &|d| env.def_name(unit, d))
    }

    fn error(&mut self, code: &'static str, span: Span, message: String) {
        self.out.push(Diagnostic::error(code, span, message));
    }

    /// `call-attribute-arguments-mismatch` for a `@budget` value `ty` of
    /// the wrong type: `time:` takes a `Duration`, the other labels an
    /// `Int` (DOC-SPEC 5 rule 3). An unlabeled or unknown argument is the
    /// parser's to report.
    fn budget_value(&mut self, arg: u32, ty: &Ty) {
        let Some(label) = self.ast.lower(arg) else {
            return;
        };
        let label = self.ast.text(label);
        let want = match label {
            "time" => Ty::Named(Def::Std("time", "Duration"), Vec::new()),
            "allocs" | "bytes" | "copied" => Ty::Prim(Prim::Int),
            _ => return,
        };
        if matches!(self.tab.shallow(ty), Ty::Unknown) || self.fits(ty, &want) {
            return;
        }
        let Some(value) = self.ast.nodes(arg).next() else {
            return;
        };
        let (w, f) = (self.name_of(&want), self.name_of(ty));
        self.error(
            "call-attribute-arguments-mismatch",
            self.ast.span(value),
            format!("the `@budget` value `{label}:` must be of type `{w}`, not `{f}`"),
        );
    }

    /// E0200 at expression `n`, of type `found` where `expected` is wanted.
    fn mismatch(&mut self, n: u32, expected: &Ty, found: &Ty) {
        let span = self.ast.span(n);
        if self.ambiguous_member(span, expected, found) {
            return;
        }
        // The E0200 is the root cause: no E0210 for what the value found
        // leaves open, as `xs.map(None)`'s `T` (decision T-9d).
        self.tab.free_vars(found, &mut self.quiet_vars);
        let (e, f) = (self.name_of(expected), self.name_of(found));
        let fix = self
            .char_fix(span, expected, found)
            .or_else(|| self.narrowing_fix(n, expected, found));
        let hint = self.iface_hint(span, expected, found);
        let found = match self.tab.shallow(found) {
            Ty::Var(v) if self.tab.origin(v) == Some(Origin::IntLit) => {
                "an integer literal".to_string()
            }
            Ty::Var(v) if self.tab.origin(v) == Some(Origin::FloatLit) => {
                "a float literal".to_string()
            }
            _ => format!("`{f}`"),
        };
        let mut d = Diagnostic::error(
            "type-value-mismatch",
            span,
            format!("expected `{e}`, found {found}{hint}"),
        );
        d.fixes.extend(fix);
        self.out.push(d);
    }

    /// E0210 in place of a mismatch when `found` fit two members of the
    /// union `expected` (DOC-SPEC 6 "Type arguments"; decision DI-5):
    /// neither the value nor a written type decides which it is.
    fn ambiguous_member(&mut self, span: Span, expected: &Ty, found: &Ty) -> bool {
        let Some((head, fits)) = self.ambiguous.take() else {
            return false;
        };
        let found = self.tab.resolve(found);
        let expected = self.tab.resolve(expected);
        let same_head = matches!(&found, Ty::Named(d, _) if *d == head);
        let members = expected.members();
        if !same_head || !fits.iter().all(|f| members.contains(f)) {
            return false;
        }
        // An error left the member open: an argument with an error at a
        // parameter that holds it, or a binding with its own E0210, whose
        // open variables became `Unknown` (decision DI-5b).
        let mut free = Vec::new();
        self.tab.free_vars(&found, &mut free);
        let root = |v: u32| self.tab.resolve(&Ty::Var(v));
        let fed: Vec<Ty> = self.err_fed.iter().map(|&v| root(v)).collect();
        if super::ty::has_unknown(&found, 0) || free.iter().any(|&v| fed.contains(&root(v))) {
            return true;
        }
        // This E0210 is the root cause: the calls that left `found` open
        // say nothing more (decision T-9d).
        self.quiet_vars.extend(free);
        let names: Vec<String> = fits.iter().map(|f| self.name_of(f)).collect();
        let hn = self.env.def_name(self.unit, &head);
        let first = names.first().cloned().unwrap_or_default();
        let fit = if names.len() == 2 {
            "both fit"
        } else {
            "all fit"
        };
        self.error(
            "type-union-member-ambiguous",
            span,
            format!(
                "cannot infer which member this `{hn}` value is: {} {fit}; write its type, as in `let v: {first} = …`",
                super::ty::join_names(&names)
            ),
        );
        true
    }

    /// Whether call `n`, `Pct(3)`, may become `Pct.of(3)` where `t` is
    /// expected: `t` is undecided, or an `Option` of `Pct` or of something
    /// undecided (design 013).
    fn takes_of(&self, n: u32, t: &Ty) -> bool {
        let name = self
            .ast
            .nodes(n)
            .next()
            .and_then(|callee| self.ast.tokens(callee).last())
            .map(|tok| self.ast.text(tok));
        match self.tab.shallow(t) {
            Ty::Unknown | Ty::Var(_) => true,
            Ty::Named(Def::Prelude("Option"), args) => {
                match args.first().map(|a| self.tab.shallow(a)) {
                    None | Some(Ty::Unknown | Ty::Var(_)) => true,
                    Some(Ty::Named(Def::Pkg { name: r, .. }, _)) => name == Some(r.as_ref()),
                    Some(_) => false,
                }
            }
            _ => false,
        }
    }

    fn punct(&self, n: u32) -> Option<Punct> {
        self.ast
            .tokens(n)
            .find_map(|t| match self.ast.token(t).map(|k| k.kind) {
                Some(TokenKind::Punct(p)) => Some(p),
                _ => None,
            })
    }

    fn parent_kind(&self) -> Option<SyntaxKind> {
        self.frames.last().and_then(|f| f.kind)
    }

    // ---- the walk ----

    fn enter(&mut self, n: u32) {
        if self.skip.is_some() {
            return;
        }
        let Some(kind) = self.ast.kind(n) else {
            // Kept in step with `leave`, which ends the skip here.
            self.skip = Some(n);
            return;
        };
        // A held lambda leaf is typed against its placeholder, not as its
        // parent's child: that frame is closed (design 523).
        let leaf = self
            .leaf_expect
            .get(&n)
            .cloned()
            .map(|v| self.leaf_type(&v));
        let expect = match leaf.map(Expect::Ty).or_else(|| self.child_expect(n, kind)) {
            Some(e) => self.held_first(kind, e),
            None => {
                self.skip = Some(n);
                return;
            }
        };
        if let Expect::Ty(t) = &expect
            && self.of_calls.contains(&n)
            && !self.takes_of(n, t)
        {
            self.of_drops.insert(n);
        }
        self.open_scope(n, kind);
        let mut frame = Frame {
            node: n,
            kind: Some(kind),
            expect: Some(expect),
            errs_at: self.out.len(),
            lits_at: self.lits.len(),
            ..Frame::default()
        };
        self.setup(&mut frame);
        self.hold_join(&mut frame);
        if kind == SyntaxKind::Lambda {
            self.lambdas.push(self.frames.len());
        }
        let bare = self.bare_join(&frame);
        self.frames.push(frame);
        if bare {
            self.plan_bare_join(n);
        }
    }

    fn leave(&mut self, n: u32) {
        if let Some(s) = self.skip {
            if s == n {
                self.skip = None;
            }
            return;
        }
        let Some(frame) = self.frames.pop() else {
            return;
        };
        if self.lambdas.last() == Some(&self.frames.len()) {
            self.lambdas.pop();
        }
        let kind = frame.kind;
        let node = frame.node;
        let tail = self.frames.last().is_some_and(|p| p.tail == Some(node));
        let errs_at = frame.errs_at;
        let lits_at = frame.lits_at;
        // A value checked against a type that holds `Unknown`, a
        // dependency's, may be handed to dependency code (decision TL-11p).
        // One that holds a variable is judged when it has settled.
        if let Some(Expect::Ty(x)) = &frame.expect
            && kind.is_some()
        {
            match self.tab.unknown_or_open(x) {
                (true, _) => self.escape_sites.push((node, true)),
                (false, true) => self.open_escapes.push((node, x.clone())),
                (false, false) => {}
            }
        }
        if kind == Some(SyntaxKind::ConstDecl)
            && let Some(ann) = &frame.ann
        {
            self.const_resource(node, ann);
        }
        let ty = self.synth(frame);
        if let Some(k) = kind {
            self.judge_rewrite(node, k);
        }
        self.release_join(node, &ty);
        if tail {
            self.missing_return(node, &ty, errs_at);
        }
        if let Some(k) = kind {
            self.close_scope(node, k);
            if let Some(parent) = self.parent_kind()
                && matches!(parent, SyntaxKind::Block | SyntaxKind::File)
            {
                // A block's final expression is its value, not a statement:
                // its literals stay open for the enclosing join (RC-8j).
                let value = self
                    .frames
                    .last()
                    .is_some_and(|p| p.last_expr == Some(node));
                if value {
                    self.resolve_deferred_paths();
                } else {
                    self.default_lits_in(lits_at, self.ast.span(node));
                }
            }
        }
        // A held lambda leaf fills its placeholder, not a child of the
        // argument list (design 523).
        if let Some(v) = self.leaf_expect.get(&node).cloned() {
            self.try_unify(&ty, &v);
            self.waiting.remove(&node);
            return;
        }
        self.child_done(node, kind, ty);
    }

    fn open_scope(&mut self, n: u32, kind: SyntaxKind) {
        let item = if kind == SyntaxKind::ImplDecl {
            Some(self.env.impl_scope(self.unit, n))
        } else {
            self.env.item_scope(self.unit, n)
        };
        if let Some(mut sc) = item {
            if has_type_params(kind) {
                sc.tparams.push((n, Env::tparam_names(&self.ast, n)));
            }
            let old = std::mem::replace(&mut self.scope, sc);
            self.saved_scopes.push((n, old));
        } else if kind == SyntaxKind::InterfaceDecl {
            // An interface's laws see `Self` as the interface's own
            // parameter, bounded by it (decision GN-10).
            let mut sc = self.scope.clone();
            sc.tparams.push((n, Env::tparam_names(&self.ast, n)));
            sc.self_ty = Some(Ty::Param(ParamId {
                unit: self.unit,
                owner: n,
                index: usize::MAX,
                name: std::rc::Rc::from("Self"),
            }));
            let old = std::mem::replace(&mut self.scope, sc);
            self.saved_scopes.push((n, old));
        } else if has_type_params(kind) {
            let names = Env::tparam_names(&self.ast, n);
            self.scope.tparams.push((n, names));
        }
    }

    fn close_scope(&mut self, n: u32, kind: SyntaxKind) {
        if self.saved_scopes.last().is_some_and(|(o, _)| *o == n) {
            if let Some((_, old)) = self.saved_scopes.pop() {
                self.scope = old;
            }
        } else if has_type_params(kind) && self.scope.tparams.last().is_some_and(|(o, _)| *o == n) {
            self.scope.tparams.pop();
        }
        if self.fns.last().is_some_and(|(o, _)| *o == n)
            && let Some((_, cx)) = self.fns.pop()
            && !matches!(cx, FnCx::Closure { .. })
        {
            if let FnCx::Fn(t) = cx {
                self.declared.push((n, t));
            }
            self.default_never_results(None);
            self.never_calls.clear();
        }
    }

    /// Binds to `()` each closure result in `never_results` still open
    /// (decision EL-3): every one when `within` is `None`, else those whose
    /// variable is in `within`. Returns whether it bound any.
    fn default_never_results(&mut self, within: Option<&[u32]>) -> bool {
        let mut bound = false;
        for v in std::mem::take(&mut self.never_results) {
            let Ty::Var(r) = self.tab.shallow(&Ty::Var(v)) else {
                continue;
            };
            if within.is_some_and(|w| !w.contains(&r)) {
                self.never_results.push(v);
                continue;
            }
            self.tab.bind(r, Ty::Unit);
            bound = true;
        }
        bound
    }

    /// The open frame's first live child ([`Self::live_kid`]), `None` when
    /// it has none. A child once dead stays dead, so the frame's `dead`
    /// count moves past each child once: linear over the frame's children.
    fn first_live_kid(&mut self) -> Option<(u32, Ty)> {
        let f = self.frames.last()?;
        let rest = f.kids.get(f.dead..).unwrap_or_default();
        let found = rest.iter().position(|(k, t)| self.live_kid(*k, t));
        let at = f.dead + found.unwrap_or(rest.len());
        let kid = f.kids.get(at).cloned();
        if let Some(f) = self.frames.last_mut() {
            f.dead = at;
        }
        kid
    }

    /// What the open parent expects of its child `n`; `None` skips `n`.
    fn child_expect(&mut self, n: u32, kind: SyntaxKind) -> Option<Expect> {
        let Some(parent) = self.frames.last() else {
            return Some(Expect::None);
        };
        let pk = parent.kind?;
        let index = parent.kids.len();
        let pexpect = parent.expect.clone().unwrap_or(Expect::None);
        let pnode = parent.node;
        let p_last = parent.last_expr;
        let p_ann = parent.ann.clone();
        let p_kid0 = parent.kids.first().map(|(_, t)| t.clone());
        let p_range = parent.range;
        let p_has_else = parent.has_else;
        let p_first = parent.first.clone();
        let p_first_node = parent.first_node;
        let p_op = parent.op;
        let p_pattern = parent.pattern;
        if kind.is_type() {
            // Annotations are lowered where they are read.
            if matches!(
                pk,
                SyntaxKind::LetStmt | SyntaxKind::VarStmt | SyntaxKind::ConstDecl
            ) {
                let t = self.env.lower(&self.scope, n);
                if let Some(f) = self.frames.last_mut() {
                    f.ann = Some(t);
                }
            }
            return None;
        }
        if is_pattern(kind) {
            match pk {
                SyntaxKind::MatchArm => {
                    let scrut = self
                        .frames
                        .iter()
                        .rev()
                        .nth(1)
                        .and_then(|m| m.kids.first())
                        .map(|(_, t)| t.clone())
                        .unwrap_or(Ty::Unknown);
                    let before = self.out.len();
                    let heads = self
                        .frames
                        .iter_mut()
                        .rev()
                        .nth(1)
                        .map(|m| std::mem::take(&mut m.wrong_heads))
                        .unwrap_or_default();
                    self.arm = Some((n, heads));
                    self.bind_pattern(n, scrut);
                    let heads = self.arm.take().map(|(_, h)| h).unwrap_or_default();
                    if let Some(m) = self.frames.iter_mut().rev().nth(1) {
                        m.wrong_heads = heads;
                        if self.out.len() > before {
                            m.pat_errs = true;
                        }
                    }
                }
                _ => {
                    if let Some(f) = self.frames.last_mut() {
                        f.pattern = Some(n);
                    }
                }
            }
            return None;
        }
        Some(match pk {
            SyntaxKind::File | SyntaxKind::InterfaceDecl => match kind {
                SyntaxKind::ImplDecl | SyntaxKind::InterfaceDecl if pk == SyntaxKind::File => {
                    Expect::None
                }
                SyntaxKind::TypeDecl if clause_of(&self.ast, n).is_some() => Expect::None,
                SyntaxKind::FnDecl
                | SyntaxKind::ConstDecl
                | SyntaxKind::BenchDecl
                | SyntaxKind::LawDecl => Expect::None,
                _ => return None,
            },
            SyntaxKind::FnDecl => match kind {
                SyntaxKind::Block => {
                    let has_result = result_type(&self.ast, pnode).is_some();
                    match self.fns.last() {
                        Some((_, FnCx::Fn(r))) if has_result => Expect::Ty(r.clone()),
                        _ => Expect::Discard,
                    }
                }
                SyntaxKind::Clause => Expect::None,
                _ => return None,
            },
            SyntaxKind::TypeDecl => match kind {
                SyntaxKind::Clause => Expect::None,
                _ => return None,
            },
            SyntaxKind::Clause => {
                if kind == SyntaxKind::FnPath {
                    return None;
                }
                Expect::Ty(Ty::Prim(Prim::Bool))
            }
            SyntaxKind::LawDecl => match kind {
                SyntaxKind::Block => Expect::Ty(Ty::Prim(Prim::Bool)),
                _ => return None,
            },
            SyntaxKind::BenchDecl => match kind {
                SyntaxKind::Block => Expect::Discard,
                // `@budget`'s values are typed with no expectation and
                // judged when their `AttrArg` closes (DOC-SPEC 5 rule 3).
                SyntaxKind::Attribute if self.ast.attribute(pnode, "budget") == Some(n) => {
                    Expect::None
                }
                _ => return None,
            },
            SyntaxKind::ConstDecl => Expect::Ty(p_ann.unwrap_or(Ty::Unknown)),
            SyntaxKind::Block => {
                if kind == SyntaxKind::ExprStmt && p_last == Some(n) {
                    pexpect
                } else if kind == SyntaxKind::ExprStmt {
                    Expect::Discard
                } else {
                    Expect::None
                }
            }
            SyntaxKind::ArgRest => match parent_arg_expect(&self.frames, pnode) {
                Some(t) => Expect::Ty(t),
                None => Expect::None,
            },
            SyntaxKind::ExprStmt | SyntaxKind::ParenExpr | SyntaxKind::Arg => {
                if pk == SyntaxKind::Arg {
                    if let Some(e) = self.stand_in_expect(pnode, n, kind) {
                        return Some(e);
                    }
                    if let Some(e) = self.arg_join_expect(pnode, n, kind) {
                        return Some(e);
                    }
                    match parent_arg_expect(&self.frames, pnode) {
                        Some(t) => Expect::Ty(t),
                        None => Expect::None,
                    }
                } else {
                    pexpect
                }
            }
            // A deferred call's value is dropped as a statement's is: an
            // unused `Result` is E0330, and `?` hands its `Err` on.
            SyntaxKind::DeferStmt => Expect::Discard,
            SyntaxKind::LetStmt | SyntaxKind::VarStmt => match p_ann {
                Some(t) => Expect::Ty(t),
                None => Expect::None,
            },
            SyntaxKind::AssignStmt => match p_kid0 {
                Some(t) if index == 1 => {
                    let place = self.frames.last().and_then(|f| f.kids.first());
                    let place = place.map(|(k, _)| *k);
                    Expect::Ty(self.inferred_expect(t, place))
                }
                _ => Expect::None,
            },
            SyntaxKind::ForStmt => {
                if kind == SyntaxKind::Block {
                    // Both bounds are typed by now.
                    if p_range && let Some(fs) = self.frames.last().map(|f| f.node) {
                        self.sequence_overlap(fs, capture::Seq::Range);
                    }
                    let elem = self.loop_element();
                    if let Some(p) = self.frames.last().and_then(|f| f.pattern) {
                        let before = self.out.len();
                        self.bind_pattern(p, elem);
                        if self.out.len() == before {
                            self.refutable_binding(pattern::Site::For, p);
                        }
                    }
                    Expect::Discard
                } else {
                    // Range bounds are typed together once both are known
                    // ([`Infer::range_bounds_ty`]).
                    Expect::None
                }
            }
            SyntaxKind::LoopStmt => Expect::Discard,
            SyntaxKind::WhileStmt => match kind {
                SyntaxKind::Block => Expect::Discard,
                _ => Expect::Ty(Ty::Prim(Prim::Bool)),
            },
            SyntaxKind::WhileLetStmt => match kind {
                SyntaxKind::Block => {
                    if let (Some(p), Some(v)) = (p_pattern, p_kid0) {
                        let invalid = self.loop_pattern(p);
                        let v = if invalid { Ty::Unknown } else { v };
                        self.bind_pattern(p, v);
                        if !invalid {
                            self.refutable_loop(p);
                        }
                    }
                    Expect::Discard
                }
                _ => Expect::None,
            },
            SyntaxKind::GuardStmt => match kind {
                SyntaxKind::GuardElse => {
                    let stmt = parent.node;
                    let v = p_kid0.unwrap_or(Ty::Unknown);
                    if let Some(p) = p_pattern {
                        // Any diagnostic from binding the pattern (shape,
                        // arity) is its root cause: no E0111 after it.
                        let before = self.out.len();
                        self.bind_pattern(p, v.clone());
                        if self.out.len() == before {
                            self.refutable_guard(p);
                        }
                    }
                    let err = match self.tab.shallow(&self.tab.resolve(&v)) {
                        Ty::Named(Def::Prelude("Result"), args) => {
                            args.get(1).cloned().unwrap_or(Ty::Unknown)
                        }
                        _ => Ty::Unknown,
                    };
                    for b in self.ast.nodes(n) {
                        if let Some(&id) = self.res.binds.get(&b) {
                            let t = self.tab.settle(&err);
                            self.bindings.insert(id, t);
                        } else if self.ast.kind(b) == Some(SyntaxKind::WildcardPat) {
                            self.lin.wilds.insert(b, err.clone());
                        }
                        self.guard_error(stmt, b, &err);
                    }
                    return None;
                }
                _ => Expect::None,
            },
            SyntaxKind::ReturnStmt => match self.fn_result() {
                Some(t) => Expect::Ty(t),
                None => Expect::None,
            },
            SyntaxKind::AssertStmt => match kind {
                SyntaxKind::StringLit => Expect::None,
                _ => Expect::Ty(Ty::Prim(Prim::Bool)),
            },
            SyntaxKind::IfExpr => {
                if index == 0 {
                    Expect::Ty(Ty::Prim(Prim::Bool))
                } else {
                    match pexpect {
                        Expect::Discard => Expect::Discard,
                        Expect::Ty(e) if p_has_else => Expect::Ty(e),
                        // A value `if` with no `else` is E0200 at the `if`.
                        Expect::Ty(_) => Expect::None,
                        Expect::None if !p_has_else => Expect::Discard,
                        Expect::None => match p_first {
                            Some(t) if index == 2 => {
                                self.join_later(n, p_first_node);
                                Expect::Ty(self.join_expect(p_first_node, &t))
                            }
                            _ => Expect::None,
                        },
                    }
                }
            }
            SyntaxKind::MatchExpr => match kind {
                SyntaxKind::MatchArm => match pexpect {
                    Expect::Discard => Expect::Discard,
                    Expect::Ty(e) => Expect::Ty(e),
                    Expect::None => match p_first {
                        Some(t) => {
                            self.join_later(n, p_first_node);
                            Expect::Ty(self.join_expect(p_first_node, &t))
                        }
                        None => Expect::None,
                    },
                },
                _ => Expect::None,
            },
            SyntaxKind::MatchArm => pexpect,
            SyntaxKind::SelectExpr => {
                let first = p_first.map(|t| self.inferred_expect(t, None));
                self.select_arm_expect(pexpect, first)
            }
            SyntaxKind::SelectArm => {
                let parts = select::arm_parts(&self.ast, pnode);
                if parts.body == Some(n) {
                    // The arm is classified, and its name typed, as its
                    // body opens: the channel expression is typed by now.
                    self.select_arm_body(parts);
                    pexpect
                } else {
                    Expect::None
                }
            }
            SyntaxKind::SelectGuard => Expect::Ty(Ty::Prim(Prim::Bool)),
            SyntaxKind::SelectElse => pexpect,
            SyntaxKind::TupleExpr => match pexpect {
                Expect::Ty(t) => match self.tab.shallow(&t) {
                    Ty::Tuple(ts) => match ts.get(index) {
                        Some(x) => Expect::Ty(x.clone()),
                        None => Expect::None,
                    },
                    _ => Expect::None,
                },
                _ => Expect::None,
            },
            SyntaxKind::ListExpr => {
                let elem = match pexpect {
                    Expect::Ty(t) => match self.tab.shallow(&t) {
                        Ty::Named(Def::Prelude("List"), a) => a.first().cloned(),
                        _ => None,
                    },
                    _ => None,
                };
                // Later elements join the first live one (DOC-SPEC 4,
                // rule 2).
                let live0 = if elem.is_none() {
                    self.first_live_kid()
                } else {
                    None
                };
                let joined = match (&elem, live0) {
                    (None, Some((first, t))) => {
                        self.join_later(n, Some(first));
                        Some(self.join_expect(Some(first), &t))
                    }
                    _ => None,
                };
                match elem.or(joined) {
                    Some(t) => Expect::Ty(t),
                    None => Expect::None,
                }
            }
            SyntaxKind::CallExpr => match kind {
                SyntaxKind::TypeArgs => {
                    self.explicit_type_args(n);
                    return None;
                }
                SyntaxKind::ArgList => {
                    self.match_args(n);
                    Expect::None
                }
                _ => Expect::None,
            },
            SyntaxKind::PrefixExpr => match p_op {
                Some(Punct::Bang) => Expect::Ty(Ty::Prim(Prim::Bool)),
                _ => match pexpect {
                    Expect::Ty(t) => self.numeric_root(&t),
                    _ => Expect::None,
                },
            },
            SyntaxKind::BinExpr => {
                let left = p_kid0.map(|t| self.inferred_expect(t, None));
                self.operand_expect(p_op, index, &pexpect, left)
            }
            SyntaxKind::Lambda => match kind {
                SyntaxKind::LamParamList => return None,
                _ => match self.fns.last() {
                    Some((_, FnCx::Closure { result, .. })) => Expect::Ty(result.clone()),
                    _ => Expect::None,
                },
            },
            SyntaxKind::TryExpr
            | SyntaxKind::FieldExpr
            | SyntaxKind::StringLit
            | SyntaxKind::Interp
            | SyntaxKind::ArgList => Expect::None,
            _ => Expect::None,
        })
    }

    /// Prepares a frame as it opens.
    fn setup(&mut self, f: &mut Frame) {
        let n = f.node;
        let Some(kind) = f.kind else { return };
        match kind {
            SyntaxKind::FnDecl => {
                // The scope already holds this function's type parameters.
                let mut outer = self.scope.clone();
                if outer.tparams.last().is_some_and(|(o, _)| *o == n) {
                    outer.tparams.pop();
                }
                let sig = self.env.sig(self.unit, n, Some(&outer));
                self.lin
                    .fns
                    .insert(n, (sig.receiver.clone(), sig.result != Ty::Unit));
                if let Some(list) = self.ast.node_of(n, SyntaxKind::ParamList) {
                    let mut params = sig.params.iter();
                    for p in self.ast.nodes(list) {
                        if self.ast.has_keyword(p, Keyword::SelfValue) {
                            continue;
                        }
                        let ty = params.next().map(|x| x.ty.clone()).unwrap_or(Ty::Unknown);
                        if let Some(&id) = self.res.binds.get(&p) {
                            self.bindings.insert(id, ty);
                        }
                    }
                }
                self.fns.push((n, FnCx::Fn(sig.result)));
            }
            SyntaxKind::LawDecl => {
                let mut law = super::LawInfo {
                    name: self
                        .ast
                        .lower(n)
                        .map_or("", |t| self.ast.text(t))
                        .to_string(),
                    params: Vec::new(),
                    self_eq: false,
                    flagged: false,
                };
                if let Some(list) = self.ast.node_of(n, SyntaxKind::ParamList) {
                    for p in self.ast.nodes(list) {
                        let written = self
                            .ast
                            .nodes(p)
                            .find(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type));
                        let ty = written
                            .map(|c| self.env.lower(&self.scope, c))
                            .unwrap_or(Ty::Unknown);
                        if let Some(c) = written {
                            self.law_param_data(c, &ty);
                            let span = self.ast.span(c);
                            law.flagged |= self
                                .out
                                .iter()
                                .any(|d| span.start <= d.span.start && d.span.end <= span.end);
                        }
                        let name = self.ast.lower(p).map_or("", |t| self.ast.text(t));
                        law.params
                            .push((name.to_string(), self.name_of(&ty), ty.clone()));
                        if let Some(&id) = self.res.binds.get(&p) {
                            self.bindings.insert(id, ty);
                        }
                    }
                }
                // The interface is `Self`'s one bound (decision GN-10).
                let iface = match &self.scope.self_ty {
                    Some(Ty::Param(s)) => self.env.bounds(s).into_iter().next(),
                    _ => None,
                };
                if let Some(b) = iface {
                    self.laws.push((b.iface, n, law));
                }
                self.fns.push((n, FnCx::Other));
            }
            // The clause of a type reads its fields (DOC-SPEC 12).
            SyntaxKind::TypeDecl => {
                if let Some(rec) = self.ast.node_of(n, SyntaxKind::RecordDef) {
                    for p in self.ast.nodes(rec) {
                        let written = self
                            .ast
                            .nodes(p)
                            .find(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type));
                        let ty = written.map_or(Ty::Unknown, |c| self.env.lower(&self.scope, c));
                        if let Some(&id) = self.res.binds.get(&p) {
                            self.bindings.insert(id, ty);
                        }
                    }
                }
                self.fns.push((n, FnCx::Other));
            }
            SyntaxKind::BenchDecl => self.fns.push((n, FnCx::Bench)),
            SyntaxKind::ConstDecl => self.fns.push((n, FnCx::Other)),
            SyntaxKind::Clause => {
                if self.fn_ensures(n) {
                    self.ensures += 1;
                }
            }
            SyntaxKind::Lambda => self.setup_lambda(f),
            SyntaxKind::Block => {
                f.last_expr = self
                    .ast
                    .nodes(n)
                    .last()
                    .filter(|&c| self.ast.kind(c) == Some(SyntaxKind::ExprStmt));
                let body = self.frames.last().is_some_and(|p| {
                    matches!(p.kind, Some(SyntaxKind::FnDecl | SyntaxKind::Lambda))
                });
                if body && self.has_statements(n) {
                    match &f.expect {
                        // A `()` result: the tail is a plain expression
                        // statement, and its value is discarded.
                        Some(Expect::Ty(r)) if matches!(self.tab.shallow(r), Ty::Unit) => {
                            f.last_expr = None;
                        }
                        Some(Expect::Ty(_)) => f.tail = f.last_expr,
                        _ => {}
                    }
                }
            }
            SyntaxKind::ForStmt => f.range = self.ast.loops_over_range(n),
            SyntaxKind::IfExpr => f.has_else = self.ast.nodes(n).count() >= 3,
            SyntaxKind::BinExpr | SyntaxKind::PrefixExpr => f.op = self.punct(n),
            SyntaxKind::ArgList => {
                if let Some((list, args)) = self.pending_args.take()
                    && list == n
                {
                    f.args = args;
                }
            }
            _ => {}
        }
    }

    /// Whether literal frame `f` has no expected type only because of an
    /// error reported elsewhere: an expected type that is `Unknown`, or a
    /// call argument whose callee did not resolve.
    fn lambda_expect_lost(&self, f: &Frame) -> bool {
        if let Some(Expect::Ty(t)) = &f.expect
            && matches!(self.tab.shallow(t), Ty::Unknown)
        {
            return true;
        }
        for p in self.frames.iter().rev() {
            match p.kind {
                Some(
                    SyntaxKind::Arg
                    | SyntaxKind::ArgRest
                    | SyntaxKind::ArgList
                    | SyntaxKind::ParenExpr,
                ) => {}
                Some(SyntaxKind::CallExpr) => return p.callee.is_none(),
                _ => return false,
            }
        }
        false
    }

    fn setup_lambda(&mut self, f: &mut Frame) {
        let n = f.node;
        let expected = match &f.expect {
            Some(Expect::Ty(t)) => match self.tab.shallow(t) {
                Ty::Fn(ps, r) => Some((ps, *r)),
                _ => None,
            },
            _ => None,
        };
        if let Some(parent) = self.frames.last()
            && parent.kind == Some(SyntaxKind::LetStmt)
            && let Some(pat) = parent.pattern
            && self.ast.kind(pat) == Some(SyntaxKind::BindPat)
            && let Some(&id) = self.res.binds.get(&pat)
        {
            self.let_lambdas.insert(id, n);
        }
        let sourceless = expected.is_none() && !self.lambda_expect_lost(f);
        let mut tys = Vec::new();
        let list = self.ast.node_of(n, SyntaxKind::LamParamList);
        // With another count than expected, which type a parameter should have
        // is a guess: the count is the error, and the body gets no other.
        let count = list.map_or(0, |l| self.ast.nodes(l).count());
        let miscounted = (expected.as_ref()).is_some_and(|(ps, _)| ps.len() != count);
        if let Some(list) = list {
            for (i, p) in self.ast.nodes(list).enumerate() {
                let ann = self
                    .ast
                    .nodes(p)
                    .find(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
                    .map(|c| self.env.lower(&self.scope, c));
                let slot = expected.as_ref().and_then(|(ps, _)| ps.get(i));
                let written = super::env::param_mode(&self.ast, p);
                if let Some(&(m, _)) = slot
                    && written == Mode::Read
                    && m != Mode::Read
                {
                    self.mode_misses.insert(p, m);
                }
                let from_expected = slot.map(|(_, t)| t.clone());
                let untyped = ann.is_none() && from_expected.is_none();
                let guessed = miscounted && ann.is_none();
                let ty = ann.or(from_expected).unwrap_or(Ty::Unknown);
                // A parameter too deep (E0254) is the closure's own: its
                // type, which holds the parameter's, reports it.
                let bound = if guessed || self.deep_chain(&ty) {
                    Ty::Unknown
                } else {
                    ty.clone()
                };
                if let Some(&id) = self.res.binds.get(&p) {
                    self.bindings.insert(id, bound.clone());
                    if untyped {
                        self.untyped_params.insert(id);
                    }
                }
                // A tuple pattern's parts are reported by the pattern's
                // own type: one diagnostic for the parameter.
                if untyped && sourceless {
                    self.untyped_lits.push((p, n, i));
                }
                if let Some(tp) = self.ast.node_of(p, SyntaxKind::TuplePat) {
                    let before = self.out.len();
                    self.bind_pattern(tp, bound);
                    if self.out.len() == before {
                        self.refutable_binding(pattern::Site::Param, tp);
                    }
                }
                tys.push((written, ty));
            }
        }
        let declared = result_type(&self.ast, n).map(|r| self.env.lower(&self.scope, r));
        let (result, inferred) = match (declared, expected) {
            (Some(t), _) => (t, false),
            (None, Some((_, r))) => (r, false),
            (None, None) => (self.tab.fresh(Origin::Param), true),
        };
        f.ann = Some(result.clone());
        f.params = tys;
        self.fns.push((
            n,
            FnCx::Closure {
                result,
                inferred,
                sites: Vec::new(),
                has_try: false,
            },
        ));
    }

    /// Records a typed child in its parent.
    fn child_done(&mut self, node: u32, kind: Option<SyntaxKind>, ty: Ty) {
        // A held leaf's placeholder is no head either (design 540); an
        // `if`'s `else` is its head only after one.
        let hole = self.value_placeholder(node);
        let then_hole = self
            .frames
            .last()
            .filter(|p| p.kind == Some(SyntaxKind::IfExpr) && p.first.is_none())
            .and_then(|p| p.kids.get(1).filter(|_| p.kids.len() == 2))
            .is_some_and(|(k, _)| self.value_placeholder(*k));
        let Some(parent) = self.frames.last_mut() else {
            return;
        };
        // A value `if` or `match` takes its type from its first branch that
        // is not `Never`.
        let dead = matches!(self.tab.shallow(&ty), Ty::Never) || hole;
        let first = match parent.kind {
            Some(SyntaxKind::IfExpr) => parent.kids.len() == 1 || then_hole,
            Some(SyntaxKind::MatchExpr) => {
                kind == Some(SyntaxKind::MatchArm) && parent.first.is_none()
            }
            Some(SyntaxKind::SelectExpr) => parent.first.is_none(),
            _ => false,
        };
        if first && !dead {
            parent.first = Some(ty.clone());
            parent.first_node = Some(node);
        }
        parent.kids.push((node, ty));
    }

    fn fn_result(&self) -> Option<Ty> {
        match self.fns.last() {
            Some((_, FnCx::Fn(t))) => Some(t.clone()),
            Some((_, FnCx::Closure { result, .. })) => Some(result.clone()),
            _ => None,
        }
    }

    /// The type `result` names in an `ensures` clause: the enclosing
    /// function's result, however many closures deep (spec section 12).
    fn clause_result(&self) -> Option<Ty> {
        for (_, cx) in self.fns.iter().rev() {
            match cx {
                FnCx::Fn(t) => return Some(t.clone()),
                FnCx::Closure { .. } => {}
                FnCx::Bench | FnCx::Other => return None,
            }
        }
        None
    }

    /// Whether the clause `n` whose frame opens or closes is a function's
    /// `ensures`, where `result` and `old` have a meaning: they have none
    /// in a type's.
    fn fn_ensures(&self, n: u32) -> bool {
        self.ast.has_keyword(n, Keyword::Ensures)
            && self
                .frames
                .last()
                .is_none_or(|f| f.kind != Some(SyntaxKind::TypeDecl))
    }

    /// `contract-clause-not-pure` at the first name in `requires` or
    /// `ensures` clause `c` that is a capability, a task or a resource
    /// (DOC-SPEC 12; decisions CP-1, CP-3). Called as the clause closes, so
    /// the frames end at its function. The `requires` of a method that an
    /// `impl` line relies on is `contract-impl-requires-forbidden`'s alone
    /// (CP-5).
    fn clause_purity(&mut self, c: u32) {
        let requires = self.ast.has_keyword(c, Keyword::Requires);
        if !requires && !self.ast.has_keyword(c, Keyword::Ensures) {
            return;
        }
        if requires {
            let relied = (self.frames.iter().rev())
                .find(|f| f.kind == Some(SyntaxKind::FnDecl))
                .is_some_and(|f| !self.env.relied.lines(self.unit, f.node).is_empty());
            if relied {
                return;
            }
        }
        let Some((n, t, what)) = self.first_impure_name(c, true) else {
            return;
        };
        let shown = self.shown_name(n);
        let tn = self.name_of(&t);
        let kw = if requires { "requires" } else { "ensures" };
        self.error(
            "contract-clause-not-pure",
            self.ast.span(n),
            format!(
                "this `{kw}` clause names `{shown}`, {what} (`{tn}`): a contract must be pure, so it may read only plain values and handles"
            ),
        );
    }

    fn operand_expect(
        &self,
        op: Option<Punct>,
        index: usize,
        pexpect: &Expect,
        left: Option<Ty>,
    ) -> Expect {
        let Some(op) = op else { return Expect::None };
        match op {
            Punct::AndAnd | Punct::OrOr => Expect::Ty(Ty::Prim(Prim::Bool)),
            Punct::Plus | Punct::Minus | Punct::Star | Punct::Slash | Punct::Percent => {
                if index == 0 {
                    match pexpect {
                        Expect::Ty(t) => self.numeric_root(t),
                        _ => Expect::None,
                    }
                } else if matches!(op, Punct::Plus | Punct::Percent) {
                    // Checked against the left in `bin_type`, so a `String`
                    // on either side is E0038 or E0042, not E0200.
                    Expect::None
                } else {
                    let left = left
                        .map(|t| self.env.root(&self.tab.shallow(&t)))
                        .unwrap_or(Ty::Unknown);
                    if self.is_numeric(&left)
                        || matches!(left, Ty::Named(Def::Pkg { .. }, _) | Ty::Param(_))
                    {
                        Expect::Ty(left)
                    } else {
                        Expect::None
                    }
                }
            }
            Punct::EqEq | Punct::NotEq | Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => {
                match left {
                    Some(t) if index == 1 => match self.tab.shallow(&t) {
                        Ty::Unknown => Expect::None,
                        // An unordered left operand is the comparison's one
                        // E0200; the right one is not held to it (#48).
                        t if !matches!(op, Punct::EqEq | Punct::NotEq) && !ordered(&t) => {
                            Expect::None
                        }
                        // An operand is read at the base type, a literal
                        // included (DOC-SPEC 3, Visibility; DOC-SPEC 12).
                        t if self.env.refinement_base(&t).is_some() => {
                            Expect::Ty(self.env.root(&t))
                        }
                        t => Expect::Ty(t),
                    },
                    _ => Expect::None,
                }
            }
            _ => Expect::None,
        }
    }

    fn is_numeric(&self, t: &Ty) -> bool {
        match self.tab.shallow(t) {
            Ty::Prim(p) => p.is_int() || p.is_float(),
            Ty::Var(v) => self.tab.is_literal(v),
            _ => false,
        }
    }

    /// `t`'s root as the expected type of an arithmetic operand, when that
    /// root is numeric.
    fn numeric_root(&self, t: &Ty) -> Expect {
        let root = self.env.root(t);
        if self.is_numeric(&root) {
            Expect::Ty(root)
        } else {
            Expect::None
        }
    }

    // ---- synthesis ----

    fn synth(&mut self, f: Frame) -> Ty {
        let Some(kind) = f.kind else {
            return Ty::Unknown;
        };
        let expect = f.expect.clone().unwrap_or(Expect::None);
        let n = f.node;
        let kid = |i: usize| f.kids.get(i).map(|(_, t)| t.clone()).unwrap_or(Ty::Unknown);
        if kind == SyntaxKind::AssignStmt {
            self.assignment_site(n);
        }
        let ty = match kind {
            SyntaxKind::Literal => self.literal(n),
            SyntaxKind::StringLit => {
                self.sequence_overlap(n, capture::Seq::Text);
                self.string_lit(n, &expect)
            }
            SyntaxKind::Interp => {
                if let Some((e, t)) = f.kids.first() {
                    self.interp_show(*e, t);
                }
                Ty::Unknown
            }
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr => {
                let want = match &expect {
                    Expect::Ty(x) => Some(x),
                    _ => None,
                };
                let t = if kind == SyntaxKind::NameExpr {
                    self.name_expr(n, want)
                } else {
                    self.field_expr(n, &f.kids, want)
                };
                // A constructor with no fields, as `None`, is a value, not
                // a call: a written expected type decides its type
                // arguments as it does a call's (decision FL-7), and so
                // does one written for the call it is an argument of
                // (`Some(None)` under `Option<Option<Io>>`), through that
                // call's parameter. An inferred one does not (`pick(io,
                // None)` keeps `pick`'s E0440).
                if self.facts.ctors.contains_key(&n) && !self.is_callee(n) {
                    let e = match &expect {
                        Expect::Ty(x) if self.argument_of_written_call() => {
                            Expect::Ty(self.tab.resolve(x))
                        }
                        other => other.clone(),
                    };
                    self.expected_second_class(&e, &[], &t);
                }
                t
            }
            SyntaxKind::TodoExpr => Ty::Never,
            SyntaxKind::UnitExpr => Ty::Unit,
            SyntaxKind::ErrorExpr => Ty::Unknown,
            SyntaxKind::Arg => {
                let t = kid(0);
                self.arg_reach(n, &t);
                if let Some((e, _)) = f.kids.first() {
                    self.stand_in_with(n, *e, &t);
                    self.ctor_arg(*e, &t);
                }
                self.error_fed(n, &t);
                t
            }
            // The base of an update is read, not given away.
            SyntaxKind::ArgRest => {
                let t = kid(0);
                self.arg_reach(n, &t);
                self.error_fed(n, &t);
                self.note_base(n, f.errs_at);
                t
            }
            SyntaxKind::ParenExpr | SyntaxKind::MatchArm => kid(0),
            SyntaxKind::TupleExpr => {
                self.sequence_overlap(n, capture::Seq::Tuple);
                for (e, t) in &f.kids {
                    self.implicit_give(*e, t);
                }
                self.element_second_class(kind, &f.kids, &expect);
                // Written where a tuple is expected, each element was checked
                // against its slot, so the tuple has the expected type: `(5,
                // 1)` at `(Pct, Int)` (decision RC-3).
                match &expect {
                    Expect::Ty(e) => match self.tab.shallow(e) {
                        Ty::Tuple(ts) if ts.len() == f.kids.len() => Ty::Tuple(ts),
                        _ => Ty::Tuple(f.kids.iter().map(|(_, t)| t.clone()).collect()),
                    },
                    _ => Ty::Tuple(f.kids.iter().map(|(_, t)| t.clone()).collect()),
                }
            }
            SyntaxKind::ListExpr => {
                self.sequence_overlap(n, capture::Seq::List);
                self.element_second_class(kind, &f.kids, &expect);
                match (&expect, f.kids.first()) {
                    // Written where a list is expected, each element was
                    // checked against the element type, so the list has the
                    // expected type: `[5]` at `List<Pct>` (decision RC-3).
                    (Expect::Ty(e), _)
                        if matches!(self.tab.shallow(e), Ty::Named(Def::Prelude("List"), _)) =>
                    {
                        e.clone()
                    }
                    (_, Some(_)) => {
                        let t = self
                            .site_join(n, kind, &f.kids, f.first.clone())
                            .unwrap_or(Ty::Unknown);
                        Ty::prelude("List", vec![t])
                    }
                    _ => {
                        let v = self.tab.fresh(Origin::EmptyList);
                        Ty::prelude("List", vec![v])
                    }
                }
            }
            SyntaxKind::IfExpr => self.if_type(&f, &expect),
            SyntaxKind::SelectExpr => self.select_type(&f, &expect),
            SyntaxKind::SelectArm => {
                let body = select::arm_parts(&self.ast, n).body;
                f.kids
                    .iter()
                    .find(|(k, _)| Some(*k) == body)
                    .map_or(Ty::Unknown, |(_, t)| t.clone())
            }
            SyntaxKind::SelectElse => kid(0),
            SyntaxKind::MatchExpr => {
                let scrut = kid(0);
                self.check_match(n, &scrut, f.pat_errs);
                let leaves = f.kids.len() > 1
                    && f.kids
                        .iter()
                        .skip(1)
                        .all(|(_, t)| matches!(self.tab.shallow(t), Ty::Never));
                match &expect {
                    // Every arm leaves: `Never` in a statement too, so a block
                    // that ends in it cannot fall through (E0112).
                    Expect::Discard if leaves => Ty::Never,
                    Expect::Discard => Ty::Unit,
                    // Every arm leaves: `Never`, as for an `if`.
                    Expect::Ty(_) if f.first.is_none() && f.kids.len() > 1 => Ty::Never,
                    Expect::Ty(e) => {
                        let e = e.clone();
                        self.narrow_join(n, f.kids.get(1..).unwrap_or_default(), &e)
                    }
                    Expect::None => match self.site_join(n, kind, &f.kids, f.first.clone()) {
                        Some(t) => t,
                        None if f.kids.len() <= 1 => Ty::Unknown,
                        None => Ty::Never,
                    },
                }
            }
            SyntaxKind::Block => self.block_type(&f, &expect),
            SyntaxKind::ExprStmt => self.expr_stmt(&f, &expect),
            SyntaxKind::CallExpr => {
                self.overlapping_mut(n);
                // Judged first, so a constructor's own arguments are E0501's
                // when they give one value away twice.
                for (e, t) in self.ctor_gives.remove(&n).unwrap_or_default() {
                    self.implicit_give(e, &t);
                }
                let update = self.updates.remove(&n);
                if let Some(c) = &f.callee {
                    let params: Vec<Ty> = match update {
                        Some(u) => u.fields,
                        None => c.params.iter().map(|p| p.ty.clone()).collect(),
                    };
                    self.expected_second_class(&expect, &params, &c.result);
                    self.lin.known_calls.insert(n);
                }
                if let Some((callee, _)) = f.kids.first() {
                    self.iface_args(*callee);
                }
                let t = match self.old_form(n, f.errs_at) {
                    Some(t) => t,
                    None => self.call_type(&f),
                };
                if let Some(c) = self.conversions.remove(&n) {
                    // A nested conversion's E0010 is its own root cause.
                    // Any error inside the call, the scope pass's included,
                    // is the report; a nested conversion's E0010 is its own.
                    let span = self.ast.span(n);
                    let inside = |s: &Span| span.start <= s.start && s.end <= span.end;
                    let first = self.earlier_errs.partition_point(|s| s.start < span.start);
                    let quiet = self
                        .earlier_errs
                        .iter()
                        .skip(first)
                        .take_while(|s| s.start < span.end)
                        .any(inside)
                        || self
                            .out
                            .iter()
                            .skip(f.errs_at)
                            .any(|d| !agl_syntax::codes::is_format(d.code) && inside(&d.span));
                    self.judge_conversion(n, c, quiet);
                }
                if matches!(self.tab.shallow(&t), Ty::Never) {
                    self.lin.never_calls.insert(n);
                }
                t
            }
            SyntaxKind::TryExpr => self.try_type(n, kid(0)),
            SyntaxKind::PrefixExpr => self.prefix_type(n, f.op, kid(0)),
            SyntaxKind::BinExpr => {
                self.sequence_overlap(n, capture::Seq::Operator);
                self.bin_type(n, f.op, &f.kids)
            }
            SyntaxKind::Lambda => {
                let declared = f.ann.clone().unwrap_or(Ty::Unknown);
                let body = f.kids.last().map(|(_, t)| t);
                let result = self.finish_closure(n, body).unwrap_or(declared);
                self.closures.push((n, result.clone()));
                // A parameter written `mut` or `take` keeps its mode in the
                // closure's type (`cell.with(io, fn(mut s) { … })`).
                let t = Ty::Fn(f.params.clone(), Box::new(result));
                self.facts.lambda_tys.insert(n, t.clone());
                t
            }
            SyntaxKind::LetStmt | SyntaxKind::VarStmt => {
                self.binding(&f);
                Ty::Unit
            }
            SyntaxKind::GuardStmt => {
                self.guard_else(&f);
                Ty::Unit
            }
            SyntaxKind::ReturnStmt => {
                if f.kids.is_empty()
                    && let Some(r) = self.fn_result()
                    && !self.fits(&Ty::Unit, &r)
                {
                    let rn = self.name_of(&r);
                    self.error(
                        "type-value-mismatch",
                        self.ast.span(n),
                        format!("`return` needs a value: this function returns `{rn}`"),
                    );
                }
                Ty::Never
            }
            SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => Ty::Never,
            // A loop with no condition that no `break` leaves (EL-1).
            SyntaxKind::LoopStmt | SyntaxKind::WhileStmt
                if (kind == SyntaxKind::LoopStmt || self.bare_true(n).is_some())
                    && !self.ast.parsed.loops.is_broken(n) =>
            {
                Ty::Never
            }
            SyntaxKind::AssertStmt => {
                let literal_false = self.ast.nodes(n).next().is_some_and(|c| {
                    self.ast.kind(c) == Some(SyntaxKind::Literal)
                        && self.ast.has_keyword(c, Keyword::False)
                });
                if literal_false { Ty::Never } else { Ty::Unit }
            }
            SyntaxKind::ArgList => {
                // Deferred lambdas were typed last (RC-8e); node numbers
                // are in source order.
                let sorted;
                let kids: &[(u32, Ty)] = if f.kids.is_sorted_by_key(|(k, _)| *k) {
                    &f.kids
                } else {
                    let mut k = f.kids.clone();
                    k.sort_by_key(|(k, _)| *k);
                    sorted = k;
                    &sorted
                };
                self.close_arg_joins(n, kids);
                self.close_call_site(n, kids);
                self.judge_args_depth(n);
                self.path_args(kids);
                self.conversion_args(kids);
                if let Some(call) = self.frames.last().map(|c| c.node) {
                    self.close_update(call, f.errs_at);
                }
                Ty::Unit
            }
            SyntaxKind::Clause => {
                self.clause_purity(n);
                if self.fn_ensures(n) {
                    self.ensures = self.ensures.saturating_sub(1);
                }
                self.default_lits();
                Ty::Unit
            }
            SyntaxKind::AttrArg => {
                self.budget_value(n, &kid(0));
                Ty::Unit
            }
            _ => Ty::Unit,
        };
        let ty = if is_expr(kind) {
            self.judge_depth(n, ty)
        } else {
            ty
        };
        if matches!(kind, SyntaxKind::NameExpr | SyntaxKind::FieldExpr) {
            self.lin.place_tys.insert(n, ty.clone());
        }
        if kind == SyntaxKind::CallExpr
            && let Some(l) = self.facts.update_body(&self.ast, n)
        {
            self.update_bodies.push(l);
        }
        if !is_expr(kind) {
            return ty;
        }
        self.node_ty_at.insert(n, self.node_tys.len());
        self.node_tys.push((n, ty.clone()));
        self.record_site(n, kind, &f.kids, f.has_else);
        match expect {
            Expect::Discard => self.discard(n, kind, &ty),
            Expect::Ty(e) => {
                if self.unknown_statement(n, &e, &ty) || self.no_caller(n, &e, &ty) {
                    e
                } else if self.fits(&ty, &e) {
                    // E0700 is not built: lowering checks the range of a
                    // value that enters a refinement (decision RC-1).
                    let head = self.tab.walk(&e);
                    if matches!(head, Ty::Var(_)) || self.env.refinement_base(head).is_some() {
                        let lit =
                            matches!(self.tab.shallow(&ty), Ty::Var(v) if self.tab.is_literal(v));
                        let read = self.operand();
                        self.refine_sites
                            .push((n, e.clone(), ty.clone(), lit, read));
                    }
                    ty
                } else {
                    let span = self.ast.span(n);
                    if kind == SyntaxKind::IfExpr && !f.has_else {
                        let en = self.name_of(&e);
                        self.error(
                            "type-value-mismatch",
                            span,
                            format!(
                                "expected `{en}`, found `()`: an `if` used as a value needs an `else`"
                            ),
                        );
                    } else if self.string_left_operand(&ty) {
                        // The operator sees the `String` and reports it as
                        // E0038 or E0042, the one report (TY-3).
                        return ty;
                    } else {
                        // An operator operand asks for no SQL (decision SQ-5).
                        let sql = !self.operand() && self.sql_mismatch(n, &e, &ty);
                        if !sql {
                            self.mismatch(n, &e, &ty);
                            self.value_mismatch = Some((span, ty.clone()));
                        }
                    }
                    e
                }
            }
            _ => ty,
        }
    }

    fn if_type(&mut self, f: &Frame, expect: &Expect) -> Ty {
        let leaves = f.has_else
            && f.kids
                .iter()
                .skip(1)
                .all(|(_, t)| matches!(self.tab.shallow(t), Ty::Never));
        match expect {
            // Every branch leaves: `Never` in a statement too, so a block
            // that ends in it cannot fall through (E0112).
            Expect::Discard if leaves => Ty::Never,
            Expect::Discard => Ty::Unit,
            _ if !f.has_else => Ty::Unit,
            // Every branch leaves: the `if` is `Never`, so a function body
            // that ends in it needs no `return` after it.
            Expect::Ty(_)
                if f.kids
                    .iter()
                    .skip(1)
                    .all(|(_, t)| matches!(self.tab.shallow(t), Ty::Never)) =>
            {
                Ty::Never
            }
            Expect::Ty(e) => self.narrow_join(f.node, f.kids.get(1..).unwrap_or_default(), e),
            Expect::None => self
                .site_join(f.node, SyntaxKind::IfExpr, &f.kids, f.first.clone())
                .unwrap_or(Ty::Unknown),
        }
    }

    /// The first level of `t`'s refinement chain that is another module's
    /// `pub opaque` refinement.
    fn opaque_level(&self, t: &Ty) -> Option<Ty> {
        self.refinement_chain(t)
            .into_iter()
            .find(|level| self.opaque_elsewhere(level))
    }

    /// The type of a join with no expected type, of values `vals` whose
    /// first that is not `Never` has type `first` (DOC-SPEC 4; decisions
    /// RC-8, RC-8c, RC-8d): [`Self::join_values`].
    fn join_of(&mut self, vals: &[(u32, Ty)], first: Ty) -> Ty {
        let joined = self.join_values(vals).unwrap_or(first);
        let r = self.tab.resolve(&joined);
        if matches!(r, Ty::Named(..) | Ty::Tuple(..)) {
            for (n, _) in vals {
                self.rerecord(*n, &r, 0);
            }
        }
        joined
    }

    /// The type of a join whose node `n` has the expected type `e`, of
    /// values `vals` each checked against `e`: `e`, or, when `n` is a
    /// later value of an outer join (`else if`, an `if` as an arm) and
    /// `e` is that join's base, the narrower type [`Self::join_of`] would
    /// give, so a nested join keeps its refinement and its E0197.
    fn narrow_join(&mut self, n: u32, vals: &[(u32, Ty)], e: &Ty) -> Ty {
        if !self.under_join(n) {
            return e.clone();
        }
        let base = self.tab.resolve(e);
        if self.env.refinement_base(&base).is_some() || matches!(base, Ty::Var(_)) {
            return e.clone();
        }
        // A value with its E0200 makes the nested join `Unknown`, as at the
        // top (#264).
        if vals.iter().any(|(v, _)| self.mismatched_at(*v)) {
            return Ty::Unknown;
        }
        let vals: Vec<(u32, Ty)> = vals
            .iter()
            .map(|(n, t)| (*n, self.tab.resolve(t)))
            .filter(|(_, t)| !matches!(t, Ty::Never | Ty::Unknown))
            .collect();
        if let Some(o) = self.join_opaque(&vals) {
            return o;
        }
        let Some((_, head)) = vals.first().cloned() else {
            return e.clone();
        };
        let t = match self.join_level(&vals, &head) {
            Some(level) if self.env.root(&level) == base => level,
            _ => e.clone(),
        };
        // An outer join's E0197 goes to each of these values.
        self.join_leaves.insert(n, vals);
        t
    }

    /// Whether value node `n` has an E0200 at its tail expression.
    fn mismatched_at(&self, n: u32) -> bool {
        let at = self.ast.span(self.tail_value(n));
        self.diag_ix.borrow_mut().e0200_at(self.out, at)
    }

    /// Whether node `n`, or a block, statement, parentheses or arm that
    /// passes `n`'s value on, is a later value of a join (`join_kids`).
    fn under_join(&self, n: u32) -> bool {
        if self.join_kids.contains(&n) {
            return true;
        }
        for f in self.frames.iter().rev() {
            if self.join_kids.contains(&f.node) {
                return true;
            }
            if !matches!(
                f.kind,
                Some(
                    SyntaxKind::Block
                        | SyntaxKind::ExprStmt
                        | SyntaxKind::ParenExpr
                        | SyntaxKind::MatchArm
                )
            ) {
                return false;
            }
        }
        false
    }

    /// The first level of `head`'s refinement chain that every value of
    /// `vals` lies in.
    fn join_level(&self, vals: &[(u32, Ty)], head: &Ty) -> Option<Ty> {
        self.refinement_chain(head).into_iter().find(|level| {
            vals.iter()
                .all(|(_, t)| self.refinement_chain_has(t, level))
        })
    }

    /// For a join one of whose values is at another module's `pub opaque`
    /// refinement: E0197 at each value that is not, at its tail expression,
    /// and that refinement as the join's type (DOC-SPEC 3, Visibility). Of
    /// two such refinements one of which refines the other, the more refined
    /// one is the join's. Two that are not on one chain report nothing here:
    /// the join is their common level, and E0197 falls where it is used at
    /// either (decision RC-12).
    fn join_opaque(&mut self, vals: &[(u32, Ty)]) -> Option<Ty> {
        let levels: Vec<Ty> = vals
            .iter()
            .filter_map(|(_, t)| self.opaque_level(t))
            .collect();
        let o = levels
            .iter()
            .max_by_key(|level| self.refinement_chain(level).len())?
            .clone();
        if !levels
            .iter()
            .all(|level| self.refinement_chain_has(&o, level))
        {
            return None;
        }
        let on = self.name_of(&o);
        let mut base_values = Vec::new();
        for (n, t) in vals {
            self.base_leaves(*n, t, &o, &mut base_values, 0);
        }
        for (at, t) in &base_values {
            let (at, t) = (*at, t);
            // A leaf an inner join reported is not reported again.
            let span = self.ast.span(at);
            if self.inside_mismatch(at) || self.e0197_at(span) {
                continue;
            }
            let lit = matches!(self.ast.kind(at), Some(SyntaxKind::Literal))
                || matches!(t, Ty::Var(v) if self.tab.is_literal(*v));
            let what = if lit {
                "a literal cannot be one here".to_string()
            } else {
                format!(
                    "this `{}` cannot be one here, even one that fits",
                    self.name_of(t)
                )
            };
            self.error(
                "type-opaque-construction-forbidden",
                self.ast.span(at),
                format!("`{on}` is `pub opaque`: only its own module makes its values, so {what}"),
            );
        }
        Some(o)
    }

    /// The values of `n` not in opaque refinement `o`, each at its tail
    /// expression, looking into a nested join (`join_leaves`) whose own
    /// values are all base values, so each gets its E0197.
    fn base_leaves(&self, n: u32, t: &Ty, o: &Ty, out: &mut Vec<(u32, Ty)>, depth: usize) {
        if self.refinement_chain_has(t, o) {
            return;
        }
        let at = self.tail_value(n);
        match self.join_leaves.get(&at) {
            Some(inner) if depth < MAX_DEPTH => {
                for (m, u) in inner {
                    self.base_leaves(*m, u, o, out, depth + 1);
                }
            }
            _ => out.push((at, t.clone())),
        }
    }

    /// The expression whose value node `n` passes on: a block's last
    /// expression, a match arm's body, the inside of parentheses.
    fn tail_value(&self, n: u32) -> u32 {
        let mut n = n;
        for _ in 0..MAX_DEPTH {
            let next = match self.ast.kind(n) {
                Some(SyntaxKind::Block | SyntaxKind::MatchArm) => {
                    self.ast.nodes(n).last().filter(|&c| {
                        self.ast
                            .kind(c)
                            .is_some_and(|k| k == SyntaxKind::ExprStmt || is_expr(k))
                    })
                }
                Some(
                    SyntaxKind::ParenExpr
                    | SyntaxKind::ExprStmt
                    | SyntaxKind::Arg
                    | SyntaxKind::ArgRest,
                ) => self.ast.nodes(n).next(),
                _ => None,
            };
            match next {
                Some(c) => n = c,
                None => return n,
            }
        }
        n
    }

    /// E0112: a guard's `else` block whose type is not `Never` can fall
    /// through (spec section 7). Reported at `else`.
    fn guard_else(&mut self, f: &Frame) {
        let Some((block, t)) = f.kids.last() else {
            return;
        };
        if self.ast.kind(*block) != Some(SyntaxKind::Block) {
            return;
        }
        match self.tab.shallow(&self.tab.resolve(t)) {
            Ty::Never => return,
            // An unknown tail is judged only when a std value made it so
            // (decision FL-2): otherwise it may be an error's recovery.
            Ty::Unknown | Ty::Var(_) => {
                let tail = self.ast.nodes(*block).last();
                if self.out.len() > f.errs_at || !tail.is_some_and(|n| self.std_value_in(n)) {
                    return;
                }
            }
            _ => {}
        }
        let Some(at) = self
            .ast
            .node_of(f.node, SyntaxKind::GuardElse)
            .and_then(|e| self.ast.tokens(e).next())
        else {
            return;
        };
        // No E0210 for what the tail leaves open (decision T-9d).
        self.tab.free_vars(t, &mut self.quiet_vars);
        self.error(
            "match-guard-not-diverging",
            self.ast.token_span(at),
            "this `else` block can fall through: it must leave with `return`, `break` or \
             `continue`, or trap with `todo` or `assert false`"
                .to_string(),
        );
    }

    fn block_type(&mut self, f: &Frame, expect: &Expect) -> Ty {
        if let Some(last) = f.last_expr {
            if matches!(expect, Expect::Discard) {
                return match f.kids.last() {
                    Some((_, t)) if matches!(self.tab.shallow(t), Ty::Never) => Ty::Never,
                    _ => Ty::Unit,
                };
            }
            return f
                .kids
                .iter()
                .find(|(c, _)| *c == last)
                .map(|(_, t)| t.clone())
                .unwrap_or(Ty::Unknown);
        }
        match f.kids.last() {
            Some((_, t)) if matches!(self.tab.shallow(t), Ty::Never) => Ty::Never,
            _ => Ty::Unit,
        }
    }

    /// Whether function body `n` contains a statement: two or more
    /// entries, or one that is not an expression (DOC-SPEC 7, decision
    /// RT-2). A lone `if` or `match` is one expression.
    fn has_statements(&self, n: u32) -> bool {
        let mut entries = self.ast.nodes(n);
        match (entries.next(), entries.next()) {
            (Some(only), None) => self.ast.kind(only) != Some(SyntaxKind::ExprStmt),
            (Some(_), Some(_)) => true,
            (None, _) => false,
        }
    }

    /// E0330 for the tail `stmt` of a function body with statements: it
    /// has a value of type `t`, which the body does not return. Only
    /// `Never` may end such a body, so a tail whose type is unknown (a std
    /// call) counts too, when the result is known not to be `()`. A tail
    /// that does not fit the result has its E0200 as well: two causes, and
    /// `return` still removes this one (decision RT-3).
    fn missing_return(&mut self, stmt: u32, t: &Ty, errs_at: usize) {
        let mut t = self.tab.resolve(t);
        if let Ty::Var(v) = t {
            t = self.tab.literal_default(v).unwrap_or(Ty::Unknown);
        }
        let known_result = self
            .fn_result()
            .map(|r| self.tab.resolve(&r))
            .is_some_and(|r| !matches!(r, Ty::Unknown | Ty::Var(_) | Ty::Unit));
        match t {
            Ty::Unit | Ty::Never | Ty::Var(_) => return,
            // Only an unknown that comes from std (T-2) is a value; one from
            // an error (an unknown name) has its own diagnostic.
            Ty::Unknown if !known_result || !self.std_value_in(stmt) => return,
            _ => {}
        }
        let span = self.ast.span(stmt);
        // Diagnostics inside the tail are its root cause, and `return`
        // would leave them (an unknown name, a bad `?`, an `if` with no
        // `else`). The one exception is the tail's own value not fitting
        // the result: E0200, after which the tail carries the result type.
        // A `format` spelling is no cause: `return` keeps it (#621). Nor is
        // a diagnostic with a safe fix: the fix clears it and the body
        // still needs `return` (design 860).
        // The read stops at the second cause, so a tail with many is not
        // scanned whole; the diagnostics the filter drops are passed over.
        let mut causes = self
            .out
            .get(errs_at..)
            .unwrap_or_default()
            .iter()
            .filter(|d| {
                !agl_syntax::codes::is_format(d.code)
                    && !d
                        .fixes
                        .iter()
                        .any(|f| f.applicability == Applicability::Safe)
            });
        let mismatched = match (causes.next(), causes.next()) {
            (None, _) => false,
            (Some(d), None) if agl_syntax::codes::TYPE_MISMATCH.contains(&d.code) => {
                let value = self.ast.nodes(stmt).next().map(|e| self.ast.span(e));
                match &self.value_mismatch {
                    Some((at, found))
                        if Some(*at) == value
                            && d.span == *at
                            && !matches!(self.tab.shallow(found), Ty::Unit) =>
                    {
                        true
                    }
                    _ => return,
                }
            }
            _ => return,
        };
        let what = match &t {
            _ if mismatched => "this value".to_string(),
            Ty::Unknown => "this value".to_string(),
            t => format!("this `{}`", self.name_of(t)),
        };
        let at = Span::new(span.start as usize, span.start as usize);
        self.out.push(
            Diagnostic::error(
                "call-return-missing",
                span,
                format!(
                    "{what} is never used: a body with statements returns its result with `return`"
                ),
            )
            .with_fix(
                "return it",
                Applicability::Safe,
                vec![Edit {
                    span: at,
                    replace: "return ".into(),
                }],
            ),
        );
    }

    /// Whether the expression under `n` uses an unmodelled std or prelude
    /// member, or a binding whose value came from one: its `Unknown` type
    /// stands for a value, not an error.
    fn std_value_in(&self, n: u32) -> bool {
        let mut stack = vec![n];
        while let Some(m) = stack.pop() {
            if self.std_unknown.contains(&m)
                || self
                    .res
                    .locals
                    .get(&m)
                    .is_some_and(|id| self.std_bindings.contains(id))
            {
                return true;
            }
            stack.extend(self.ast.nodes(m));
        }
        false
    }

    fn expr_stmt(&mut self, f: &Frame, expect: &Expect) -> Ty {
        let t = f.kids.first().map(|(_, t)| t.clone()).unwrap_or(Ty::Unit);
        match expect {
            Expect::Discard if matches!(self.tab.shallow(&t), Ty::Never) => Ty::Never,
            Expect::Discard => Ty::Unit,
            _ => t,
        }
    }

    /// E0330: a value in a discarding place that is neither `()` nor
    /// `Never`. An `if` or `match` there passes the discard to its
    /// branches, and a block to its final expression.
    fn discard(&mut self, n: u32, kind: SyntaxKind, t: &Ty) -> Ty {
        if matches!(
            kind,
            SyntaxKind::IfExpr | SyntaxKind::MatchExpr | SyntaxKind::Block
        ) {
            return t.clone();
        }
        // The statement decides its value's type here: a `Never` closure
        // result it still holds open is `()` (EL-3), before the check below.
        let mut free = Vec::new();
        self.tab.free_vars(t, &mut free);
        if !free.is_empty() {
            self.default_never_results(Some(&free));
        }
        let mut t = self.tab.resolve(t);
        if let Ty::Var(v) = t {
            t = match self.tab.literal_default(v) {
                Some(d) => d,
                // A generic call's result that is a bare `T` nothing decides:
                // E0210, as `let _ =` gives it, unless an error left it open
                // (SH-11b).
                None => {
                    if !self.quiet(&[v]) {
                        self.error(
                            "call-type-argument-missing",
                            self.ast.span(n),
                            "cannot infer the type of this value: nothing decides it; write the type argument, as in `f<Int>(…)`".to_string(),
                        );
                    }
                    self.tab.bind(v, Ty::Unknown);
                    Ty::Unknown
                }
            };
        }
        match t {
            Ty::Unit | Ty::Unknown | Ty::Var(_) | Ty::Never => t,
            // A deferred call's plain value is dropped; a `Result`, task
            // or resource is not (decision RS-18).
            other
                if self.env.risky(&other) != Tri::Yes
                    && self
                        .frames
                        .last()
                        .is_some_and(|p| p.kind == Some(SyntaxKind::DeferStmt)) =>
            {
                Ty::Unit
            }
            other => {
                // The E0330 is the root cause: no E0210 for what it leaves
                // open (decision T-9d).
                self.tab.free_vars(&other, &mut self.quiet_vars);
                let tn = self.name_of(&other);
                let span = self.ast.span(n);
                let risky = self.env.risky(&other);
                let advice = self.discard_advice(n);
                let message = if risky == Tri::Yes {
                    let deferred = self
                        .frames
                        .last()
                        .is_some_and(|p| p.kind == Some(SyntaxKind::DeferStmt));
                    let how = handle_advice(&other, deferred);
                    format!("this `{tn}` is never used; {how}")
                } else if let Some(how) = advice {
                    format!("the value of this `{tn}` expression is never used; {how}")
                } else {
                    format!("the value of this `{tn}` expression is never used")
                };
                let mut d = Diagnostic::error("call-value-unused", span, message);
                if risky == Tri::No && advice.is_none() {
                    d = d.with_fix(
                        "discard it with `let _ =`",
                        Applicability::Review,
                        vec![Edit {
                            span: Span::new(span.start as usize, span.start as usize),
                            replace: "let _ = ".into(),
                        }],
                    );
                }
                self.out.push(d);
                Ty::Unit
            }
        }
    }

    fn literal(&mut self, n: u32) -> Ty {
        let Some(tok) = self.ast.tokens(n).next() else {
            return Ty::Unknown;
        };
        let Some(token) = self.ast.token(tok) else {
            return Ty::Unknown;
        };
        // Parentheses change nothing: `-(128)` is `-128`, as `agl fmt`
        // writes it (#48).
        let negative = self
            .frames
            .iter()
            .rev()
            .find(|p| p.kind != Some(SyntaxKind::ParenExpr))
            .is_some_and(|p| p.kind == Some(SyntaxKind::PrefixExpr) && p.op == Some(Punct::Minus));
        match token.kind {
            TokenKind::Keyword(Keyword::True | Keyword::False) => Ty::Prim(Prim::Bool),
            TokenKind::Char => Ty::Prim(Prim::Char),
            TokenKind::Int => {
                let text = token.value.as_deref().unwrap_or_else(|| self.ast.text(tok));
                let v = self.tab.literal(Lit {
                    value: LitValue::Int(parse_int(text)),
                    negative,
                    span: self.ast.span(n),
                });
                self.lits.push((self.ast.span(n), v));
                self.facts.lits.insert(n, Ty::Var(v));
                Ty::Var(v)
            }
            TokenKind::Float => {
                let text = crate::lower::literal_text(&self.ast, tok).unwrap_or_default();
                let value = text.parse::<f64>().unwrap_or(f64::INFINITY);
                let narrow = text.parse::<f32>().unwrap_or(f32::INFINITY);
                let v = self.tab.literal(Lit {
                    value: LitValue::Float(value, narrow),
                    negative,
                    span: self.ast.span(n),
                });
                self.lits.push((self.ast.span(n), v));
                self.facts.lits.insert(n, Ty::Var(v));
                Ty::Var(v)
            }
            _ => Ty::Unknown,
        }
    }

    // ---- names and members ----

    fn is_callee(&self, n: u32) -> bool {
        self.frames.last().is_some_and(|p| {
            p.kind == Some(SyntaxKind::CallExpr) && p.kids.is_empty() && p.node != n
        })
    }

    /// Whether `n` is the base of a member access: a type path such as
    /// `Money.usd`, where the type's name is not a constructor value.
    fn is_member_base(&self, n: u32) -> bool {
        self.frames.last().is_some_and(|p| {
            p.kind == Some(SyntaxKind::FieldExpr) && p.kids.is_empty() && p.node != n
        })
    }

    /// The type of name `n`; `want`, its expected type, is what a
    /// constructor value adopts `take` slots from.
    fn name_expr(&mut self, n: u32, want: Option<&Ty>) -> Ty {
        if self.ast.has_keyword(n, Keyword::SelfValue) {
            self.name_sites
                .insert((capture::Root::SelfValue, self.ast.span(n).start, n));
            let t = self.scope.self_ty.clone().unwrap_or(Ty::Unknown);
            self.check_outer_capture(n, &t, capture::SELF_ID);
            return t;
        }
        if let Some(t) = self.ast.lower(n) {
            if self.res.shadowed.contains(&n) {
                return Ty::Unknown;
            }
            if let Some(&id) = self.res.locals.get(&n) {
                self.name_sites
                    .insert((capture::Root::Local(id), self.ast.span(n).start, n));
                let t = self.bindings.get(&id).cloned().unwrap_or(Ty::Unknown);
                self.check_capture(n, &t);
                return t;
            }
            let name = self.ast.text(t);
            if let Some(table) = self.env.table(self.module)
                && let Some(it) = table.lower.get(name).copied()
            {
                return self.item_value(n, name, &it);
            }
            if self.ensures > 0 && name == "result" {
                // `old_form` reports it there, alone (OL-1).
                if self.in_old_form() {
                    return Ty::Unknown;
                }
                self.facts.clause_results.insert(n);
                let Some(t) = self.clause_result() else {
                    return Ty::Unknown;
                };
                self.check_outer_capture(n, &t, capture::RESULT_ID);
                return t;
            }
            return Ty::Unknown;
        }
        if let Some(&to) = self.res.conversions.get(&n) {
            return self.conversion_callee(n, to);
        }
        if let Some(t) = self.ast.upper(n) {
            let name = self.ast.text(t).to_string();
            let ctor = self
                .env
                .table(self.module)
                .and_then(|tb| tb.ctors.get(&name))
                .and_then(|_| self.env.pkg_ctor(self.module, &name))
                .or_else(|| prelude_ctor(&name));
            if let Some(c) = ctor {
                return self.ctor_value(n, &name, c, want);
            }
            if let Some(d) = self.iface_named(self.module, &name) {
                return self.iface_ctor(n, d);
            }
        }
        Ty::Unknown
    }

    fn item_value(&mut self, n: u32, name: &str, it: &crate::items::Item) -> Ty {
        use crate::items::ItemKind;
        match it.kind {
            ItemKind::Fn | ItemKind::Foreign => {
                self.record_reach(n, it);
                self.note_requires(n, it, false);
                let sig = self.env.item_sig(it);
                self.sig_value(n, name.to_string(), &Rc::new(sig), None)
            }
            ItemKind::Const => {
                self.record_reach(n, it);
                self.env.const_type(it)
            }
            _ => Ty::Unknown,
        }
    }

    /// A function named other than as a callee is taken as a value, so a
    /// call through any function value may run it; so is an `R.of`.
    fn taken_functions(&mut self) {
        self.iface_make_reach();
        for (n, it) in std::mem::take(&mut self.fn_sites) {
            if !self.called.contains(&n) {
                let span = self.ast.span(n);
                match it {
                    Some(it) => self.push_reach(span, Reach::Taken(it)),
                    None => self.push_reach(span, Reach::TakenDependency),
                }
            }
        }
        for (n, unit, decl) in std::mem::take(&mut self.of_sites) {
            let taken = !self.called.contains(&n);
            self.reach
                .push((self.ast.span(n), Reach::Refine { unit, decl, taken }));
        }
        for (n, param, iface, member) in std::mem::take(&mut self.dispatch_sites) {
            let site = Reach::BoundDispatch {
                param,
                iface,
                member,
                taken: !self.called.contains(&n),
            };
            self.push_reach(self.ast.span(n), site);
        }
        for (n, iface, member) in std::mem::take(&mut self.method_sites) {
            let site = Reach::Method {
                iface,
                member,
                taken: !self.called.contains(&n),
            };
            self.push_reach(self.ast.span(n), site);
        }
        self.decode_reach();
        self.instance_reach();
    }

    /// Records that the body holding node `n` reaches function `it`.
    fn record_reach(&mut self, n: u32, it: &crate::items::Item) {
        self.facts.items.insert(n, *it);
        let span = self.ast.span(n);
        self.push_reach(span, Reach::Item(*it));
        self.item_reached.insert(n);
        if matches!(
            it.kind,
            crate::items::ItemKind::Fn | crate::items::ItemKind::Foreign
        ) {
            self.fn_sites.push((n, Some(*it)));
        }
    }

    /// Whether `t` is a built-in type: a primitive, a std type, or an
    /// integer or float literal not yet given its type.
    fn built_in(&self, t: &Ty) -> bool {
        match self.tab.shallow(t) {
            Ty::Prim(_) | Ty::Named(Def::Std(..), _) => true,
            Ty::Var(v) => self.tab.literal_default(v).is_some(),
            _ => false,
        }
    }

    /// Records the callee's open variables in the parameter type of
    /// argument `n`, of type `t`, when its type shows an error: it is
    /// `Unknown`, or holds a variable a failed call left open (decision
    /// DI-5b). The variables are the parameter's own, not what they are
    /// bound to: an enclosing `Err(…)` feeds none. An argument of a join
    /// feeds the join's variable.
    fn error_fed(&mut self, n: u32, t: &Ty) {
        let r = self.tab.resolve(t);
        if !super::ty::has_unknown(&r, 0) {
            let mut free = Vec::new();
            self.tab.free_vars(&r, &mut free);
            if free.is_empty() || !free.iter().any(|v| self.quiet(&[*v])) {
                return;
            }
        }
        let Some(mut e) = parent_arg_expect(&self.frames, n) else {
            return;
        };
        let list = self
            .frames
            .iter()
            .rev()
            .find(|f| f.kind == Some(SyntaxKind::ArgList))
            .map(|f| f.node);
        if let Some(j) = list
            .and_then(|l| self.arg_joins.get(&l))
            .and_then(|js| js.iter().find(|j| j.args.contains(&n)))
        {
            e = Ty::Var(j.var);
        }
        let mut own = Vec::new();
        capture::var_ids(&e, &mut own, 0);
        for v in own {
            if let Ty::Var(root) = self.tab.shallow(&Ty::Var(v)) {
                self.err_fed.push(root);
            }
        }
    }

    /// Keeps argument value `e` of a constructor call for
    /// [`Walk::implicit_give`], once the call itself is judged.
    fn ctor_arg(&mut self, e: u32, t: &Ty) {
        let call = self
            .frames
            .len()
            .checked_sub(2)
            .and_then(|i| self.frames.get(i))
            .filter(|f| f.kind == Some(SyntaxKind::CallExpr));
        if let Some(call) = call
            && call
                .kids
                .first()
                .is_some_and(|(c, _)| self.lin.ctor_callees.contains(c))
        {
            let node = call.node;
            self.ctor_gives
                .entry(node)
                .or_default()
                .push((e, t.clone()));
        }
    }

    /// An argument of a call whose callee has no signature may reach any
    /// package impl of the prelude interfaces. A std callee calls a
    /// function value it is given; a lambda's body already counts for the
    /// holder (decision TL-11k). A callee with no signature is judged at
    /// the end of the walk ([`Self::escapes`]).
    fn arg_reach(&mut self, n: u32, t: &Ty) {
        let call = self
            .frames
            .len()
            .checked_sub(2)
            .and_then(|i| self.frames.get(i));
        let Some(call) = call.filter(|f| f.kind == Some(SyntaxKind::CallExpr)) else {
            return;
        };
        let call_node = call.node;
        let callee = call.kids.first().cloned();
        // A callee with a signature calls package code only through its
        // bounds (recorded with them) or a function value; one with no
        // signature may call anything.
        let untyped = callee.as_ref().is_some_and(|(c, ct)| {
            !self.item_reached.contains(c) && matches!(self.tab.shallow(ct), Ty::Unknown)
        });
        if untyped {
            self.open_site(self.ast.span(n), t);
        }
        let Some(c) = callee.map(|(c, _)| c) else {
            return;
        };
        if self.std_callees.contains(&c) {
            let mut e = self.ast.nodes(n).next();
            while let Some(p) = e.filter(|&p| self.ast.kind(p) == Some(SyntaxKind::ParenExpr)) {
                e = self.ast.nodes(p).next();
            }
            let lambda = e.is_some_and(|e| self.ast.kind(e) == Some(SyntaxKind::Lambda));
            // Only the argument itself, by `shallow`; a dependency's rule
            // resolves it and looks inside ([`Self::hands_fn_value`]):
            // keep the two aligned.
            if !lambda && matches!(self.tab.shallow(t), Ty::Fn(..)) && self.std_callees.remove(&c) {
                self.push_reach(self.ast.span(call_node), Reach::ValueCall);
            }
        }
    }

    /// Whether the dependency module that qualifier `base` names is opaque:
    /// not loaded, so unchecked (N-11), and anything may run behind its
    /// members. Every dependency is today. This one test guards every
    /// guess about a dependency member (its reach, its being taken as a
    /// value, its calls judged for the escaped set), so once dependencies
    /// load (#62 step 2) it becomes `!loaded(module)` and nothing else
    /// changes (decision TL-11p). A value of an opaque dependency's type
    /// is `Unknown`, which the other escape sites test for.
    fn opaque_dependency(&self, _base: u32) -> bool {
        true
    }

    /// With every node typed, judges each call with no signature and
    /// collects the escaped set (decision TL-11p). Each such call puts its
    /// arguments and receiver in the escaped set, and may call the whole
    /// set when one of them has a type that holds `Unknown`, a function,
    /// or a type parameter not bounded by `Data`/`Json`: a value of any
    /// other type cannot carry a package function to it (INV-1). A
    /// constructor builds a value and calls nothing (decision TL-6). Runs
    /// before [`Self::taken_functions`], which drains the named functions.
    fn escapes(&mut self) {
        for (node, t) in std::mem::take(&mut self.open_escapes) {
            if super::ty::has_unknown(&self.tab.resolve(&t), 0) {
                self.escape_sites.push((node, true));
            }
        }
        self.generic_escapes();
        let mut judged = HashSet::new();
        for (call, c) in std::mem::take(&mut self.open_calls) {
            if !judged.insert(call) {
                continue;
            }
            // `dep_callees` holds only opaque dependencies' members.
            let dep = self.dep_callees.contains(&c);
            let mut parts: Vec<u32> = Vec::new();
            if !dep && self.ast.kind(c) == Some(SyntaxKind::FieldExpr) {
                parts.extend(self.ast.nodes(c).next());
            }
            parts.extend(self.call_args(call));
            // An argument of a dependency member named by path is handed
            // to dependency code whatever else is wrong in the package.
            self.escape_sites.extend(parts.iter().map(|&p| (p, !dep)));
            if self.names_upper(c) {
                continue;
            }
            let hands = self.hands_fn_value(parts.clone());
            let reaches = parts.iter().any(|&p| {
                self.resolved_ty_of(p)
                    .is_none_or(|t| super::ty::has_unknown(&t, 0) || self.fn_value_in(&t))
            });
            if reaches {
                let ungated = dep && hands;
                let span = self.ast.span(call);
                self.push_reach(span, Reach::EscapeCall { hands, ungated });
            }
        }
        self.escaped_set();
    }

    /// The argument expressions of call `call`, in order.
    fn call_args(&self, call: u32) -> Vec<u32> {
        let ast = self.ast;
        ast.nodes(call)
            .filter(|&l| ast.kind(l) == Some(SyntaxKind::ArgList))
            .flat_map(|l| ast.nodes(l).filter_map(|a| ast.nodes(a).next()))
            .collect()
    }

    /// Records what each escape site hands to dependency code: a package
    /// function named gives itself; a list, tuple, parenthesized
    /// expression or constructor call gives its parts'; a block, `if` or
    /// `match` its value's; a lambda gives the functions its body names as
    /// values; any other expression whose type
    /// may hold a package function value ([`Self::holds_fn_value`]) came
    /// through function-typed package flow, which is not followed, so it
    /// gives every function taken as a value; one whose type holds only
    /// `Unknown` gives nothing, its functions having joined where it was
    /// built (decision TL-11p).
    fn escaped_set(&mut self) {
        if self.escape_sites.is_empty() {
            return;
        }
        let named: HashMap<u32, crate::items::Item> = (self.fn_sites.iter())
            .filter_map(|&(n, it)| Some((n, it?)))
            .collect();
        // The functions named as values, by where they start, for a
        // lambda's body to find its own in one search.
        let mut values: Vec<(Span, crate::items::Item)> = (self.fn_sites.iter())
            .filter(|(n, _)| !self.called.contains(n))
            .filter_map(|&(n, it)| Some((self.ast.span(n), it?)))
            .collect();
        values.sort_by_key(|(s, _)| s.start);
        // Gated sites first on the stack, so the ungated ones are walked
        // first: a part both reach is found ungated.
        let mut sites = self.escape_sites.clone();
        sites.sort_by_key(|&(_, gated)| std::cmp::Reverse(gated));
        let work: Vec<((u32, bool), u32)> = sites.iter().map(|&(s, g)| ((s, g), s)).collect();
        let mut found: Vec<(Span, crate::items::Item, bool)> = Vec::new();
        let mut all: Option<(Span, bool)> = None;
        for ((site, gated), e) in self.value_leaves(work, &mut HashSet::new()) {
            let at = self.ast.span(site);
            if self.ast.kind(e) == Some(SyntaxKind::Lambda) {
                let body = self.ast.span(e);
                let from = values.partition_point(|(s, _)| s.start < body.start);
                found.extend(
                    (values.get(from..).unwrap_or_default().iter())
                        .take_while(|(s, _)| s.start < body.end)
                        .filter(|(s, _)| s.end <= body.end)
                        .map(|&(_, it)| (at, it, gated)),
                );
            } else if let Some(&it) = named.get(&e).filter(|_| !self.called.contains(&e)) {
                found.push((at, it, gated));
            } else if all.is_none_or(|(_, g)| g && !gated)
                && self.resolved_ty_of(e).is_some_and(|t| self.fn_value_in(&t))
            {
                all = Some((at, gated));
            }
        }
        for (at, item, gated) in found {
            self.push_reach(at, Reach::Escaped { item, gated });
        }
        if let Some((at, gated)) = all {
            self.push_reach(at, Reach::EscapedAll { gated });
        }
    }

    /// The leaves of the values `work` gives, each with its tag, walking
    /// each node once (`met`): a list, tuple, parenthesized expression,
    /// argument or constructor call gives its parts' leaves; a block, `if`
    /// or `match` its value's (its tail, branches or arms), the flow being
    /// in sight; anything else, a lambda included, is a leaf. What a value
    /// hands to dependency code is what its leaves hand (decision TL-11p).
    fn value_leaves<T: Copy>(
        &self,
        mut work: Vec<(T, u32)>,
        met: &mut HashSet<u32>,
    ) -> Vec<(T, u32)> {
        let mut leaves = Vec::new();
        while let Some((tag, e)) = work.pop() {
            if !met.insert(e) {
                continue;
            }
            match self.ast.kind(e) {
                Some(
                    SyntaxKind::Arg
                    | SyntaxKind::ArgRest
                    | SyntaxKind::ParenExpr
                    | SyntaxKind::TupleExpr
                    | SyntaxKind::ListExpr,
                ) => work.extend(self.ast.nodes(e).map(|k| (tag, k))),
                Some(SyntaxKind::Block | SyntaxKind::MatchArm) => {
                    let tail = self.ast.nodes(e).last();
                    work.extend(
                        tail.filter(|&t| self.ast.kind(t).is_some_and(is_expr))
                            .map(|t| (tag, t)),
                    );
                }
                Some(SyntaxKind::IfExpr) => {
                    work.extend(self.ast.nodes(e).skip(1).map(|k| (tag, k)))
                }
                Some(SyntaxKind::MatchExpr) => work.extend(
                    (self.ast.nodes(e))
                        .filter(|&k| self.ast.kind(k) == Some(SyntaxKind::MatchArm))
                        .map(|k| (tag, k)),
                ),
                Some(SyntaxKind::CallExpr) if self.ctor_call(e) => {
                    work.extend(self.call_args(e).into_iter().map(|k| (tag, k)));
                }
                _ => leaves.push((tag, e)),
            }
        }
        leaves
    }

    /// Whether call `e`'s callee is a constructor: a package one, or one
    /// with no signature named upper-case (decision TL-6).
    fn ctor_call(&self, e: u32) -> bool {
        self.ast
            .nodes(e)
            .next()
            .is_some_and(|c| self.facts.ctors.contains_key(&c) || self.untyped_ctor(c))
    }

    /// Whether callee `c`'s last name segment is upper-case: a constructor
    /// when the callee has no signature (`billing.Handler`, decision TL-6).
    fn names_upper(&self, c: u32) -> bool {
        (self.ast.tokens(c).last())
            .and_then(|t| self.ast.token(t))
            .map(|k| k.kind)
            == Some(TokenKind::Upper)
    }

    /// Whether one of expressions `parts`, the arguments and receiver of a
    /// callee with no signature, hands it a package function value by what
    /// it is: one of its leaves ([`Self::value_leaves`]) other than a
    /// lambda literal has a type that holds one ([`Self::holds_fn_value`];
    /// decisions TL-11l, TL-11m).
    fn hands_fn_value(&self, parts: Vec<u32>) -> bool {
        let work = parts.into_iter().map(|p| ((), p)).collect();
        self.value_leaves(work, &mut HashSet::new())
            .into_iter()
            .any(|((), e)| {
                self.ast.kind(e) != Some(SyntaxKind::Lambda)
                    && self.resolved_ty_of(e).is_some_and(|t| self.fn_value_in(&t))
            })
    }

    /// The type node `e` was given, resolved, if it was typed yet.
    fn resolved_ty_of(&self, e: u32) -> Option<Ty> {
        let t = (self.node_ty_at.get(&e)).and_then(|&i| self.node_tys.get(i));
        t.map(|(_, t)| self.tab.resolve(t))
    }

    /// [`Self::holds_fn_value`] on resolved type `t`, by a fresh walk; the
    /// answer for a package type with no type arguments depends on the
    /// type alone, so it is kept for the unit (#529).
    fn fn_value_in(&self, t: &Ty) -> bool {
        let head = match t {
            Ty::Named(Def::Pkg { module, name }, args) if args.is_empty() => {
                Some((*module, Rc::clone(name)))
            }
            _ => None,
        };
        if let Some(h) = &head
            && let Some(&held) = self.fn_value_heads.borrow().get(h)
        {
            return held;
        }
        let held = self.holds_fn_value(t, &mut HashSet::new());
        if let Some(h) = head {
            self.fn_value_heads.borrow_mut().insert(h, held);
        }
        held
    }

    /// Whether callee `c` has no signature and is a constructor by its
    /// name (`billing.Handler`): it runs nothing (decision TL-6).
    fn untyped_ctor(&self, c: u32) -> bool {
        let t = (self.node_ty_at.get(&c)).and_then(|&i| self.node_tys.get(i));
        !self.item_reached.contains(&c)
            && t.is_some_and(|(_, t)| matches!(self.tab.shallow(t), Ty::Unknown))
            && self.names_upper(c)
    }

    /// Whether a value of resolved type `t` may hold a package function
    /// value: a function, a type parameter not bounded by `Data`, or a
    /// package record or enum whose fields or payloads, substituted with
    /// its type arguments, hold one. A worklist, not recursion: each
    /// package type is opened once per walk (`seen`), so a recursive type
    /// or a long chain of types ends without a depth limit (decision
    /// TL-11m).
    fn holds_fn_value(&self, t: &Ty, seen: &mut HashSet<(usize, Rc<str>)>) -> bool {
        let mut work: Vec<Ty> = vec![t.clone()];
        while let Some(t) = work.pop() {
            match &t {
                Ty::Fn(..) => return true,
                Ty::Param(p) => {
                    if self.env.bounds_known(p) && !self.env.data_bounded(p) {
                        return true;
                    }
                }
                Ty::Tuple(a) | Ty::Union(a) => work.extend(a.iter().cloned()),
                Ty::Named(def, args) => {
                    work.extend(args.iter().cloned());
                    let Def::Pkg { module, name } = def else {
                        continue;
                    };
                    let head = (*module, Rc::clone(name));
                    if args.is_empty()
                        && let Some(&held) = self.fn_value_heads.borrow().get(&head)
                    {
                        if held {
                            return true;
                        }
                        continue;
                    }
                    if !seen.insert(head) {
                        continue;
                    }
                    match self.env.fields(&t).or_else(|| self.env.iface_fields(&t)) {
                        Some(fs) => work.extend(fs.into_iter().map(|(_, x)| x)),
                        None => work.extend(self.env.payloads(&t).unwrap_or_default()),
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Marks member or path `n` as a std or prelude callee when it is one.
    pub(super) fn std_callee(&mut self, n: u32) {
        if self.is_callee(n) {
            self.std_callees.insert(n);
        }
    }

    /// A call through a bound: `member` of every package impl of `iface`,
    /// and, since the type argument may be a dependency's, its code.
    fn reaches_bound(&mut self, n: u32, iface: &Def, member: &str) {
        self.reaches_method(n, iface, member);
        self.push_reach(self.ast.span(n), Reach::Open);
    }

    /// Records a good call at node `n` of `member` of `iface` through a
    /// bound on receiver type `recv`: when it is a bare type parameter,
    /// each instance of the holder picks the impl (decision TL-11j).
    /// Whether `n` is called is known only at the end of the walk
    /// ([`Self::taken_functions`]).
    fn dispatches_on(&mut self, n: u32, recv: &Ty, iface: &Def, member: &str) {
        if let Ty::Param(p) = self.tab.shallow(recv) {
            let site = (n, p.clone(), iface.clone(), member.to_string());
            self.dispatch_sites.push(site);
        }
    }

    /// Records that the body holding member access `n` reaches `member`
    /// of every package impl of `iface`: by a call, or, named as a value,
    /// through a call through a function value. Whether `n` is called is
    /// known only at the end of the walk ([`Self::taken_functions`]).
    fn reaches_method(&mut self, n: u32, iface: &Def, member: &str) {
        let site = (n, iface.clone(), member.to_string());
        self.method_sites.push(site);
    }

    /// Settles the types of design 034's facts once the file is walked.
    fn settle_dispatch_facts(&mut self) {
        let tab = &self.tab;
        let f = &mut self.facts;
        for vs in f.targs.values_mut() {
            for (_, t) in vs.iter_mut() {
                *t = tab.settle(t);
            }
        }
        for d in f.dispatch.values_mut() {
            d.self_ty = tab.settle(&d.self_ty);
        }
        for t in f
            .ops
            .values_mut()
            .chain(f.arith.values_mut())
            .chain(f.is_pats.values_mut())
        {
            *t = tab.settle(t);
        }
        for (e, want) in (f.causes.values_mut())
            .chain(f.ctor_pats.values_mut())
            .chain(f.iface_makes.values_mut())
        {
            *e = tab.settle(e);
            *want = tab.settle(want);
        }
    }

    /// Records each of a call's inferred type arguments for its bounds.
    /// `recv` is the call's receiver type and the type its method is
    /// declared on.
    fn record_bound_uses(
        &mut self,
        (n, callee): (u32, &str),
        vars: &[(ParamId, Ty)],
        wrapped: &dyn Fn(&ParamId) -> bool,
        (recv, built): (Option<(&Ty, &Ty)>, Option<&Ty>),
        decl: Declared,
    ) {
        if vars.is_empty() {
            return;
        }
        self.facts.targs.insert(n, vars.to_vec());
        let span = self.ast.span(n);
        self.bound_sites(span, vars);
        let of = Rc::new(GenericUse {
            node: n,
            span,
            callee: callee.to_string(),
            vars: vars.to_vec(),
            recv: recv.map(|(t, _)| t.clone()),
            on: recv.map(|(_, on)| on.clone()),
            built: built.cloned(),
            decl,
        });
        for (p, v) in vars {
            if is_caller(p) {
                if let Ty::Var(x) = v {
                    self.caller_vars.insert(*x, None);
                }
                continue;
            }
            self.bound_uses.push(BoundUse {
                var: v.clone(),
                param: p.clone(),
                wrapped: wrapped(p),
                of: Rc::clone(&of),
            });
        }
    }

    /// Records the variables of `vars` whose parameter is bounded by `Add`,
    /// `Sub` or `Mul` (decision IV-14).
    fn mark_arith(&mut self, vars: &[(ParamId, Ty)]) {
        for (p, v) in vars {
            if let Ty::Var(x) = v
                && self
                    .env
                    .bounds(p)
                    .iter()
                    .any(|b| super::bounds::is_arithmetic(&b.iface))
            {
                self.arith_vars.insert(*x);
            }
        }
    }

    /// Instantiates a signature; registers it when `n` is a callee.
    fn sig_value(&mut self, n: u32, name: String, sig: &Rc<Sig>, receiver: Option<&Ty>) -> Ty {
        let vars: Vec<(ParamId, Ty)> = sig
            .tparams
            .iter()
            .map(|p| (p.clone(), self.tab.fresh(Origin::Param)))
            .collect();
        self.mark_arith(&vars);
        let env = self.env;
        let map = |p: &ParamId| vars.iter().find(|(q, _)| q == p).map(|(_, v)| v.clone());
        let result = subst(&sig.result, &map, 0);
        let built = receiver.is_none().then_some(&result);
        self.record_bound_uses(
            (n, &name),
            &vars,
            &|p| capture::only_in_resources(env, sig, p),
            (
                receiver.map(|r| (r, sig.receiver.as_ref().map_or(r, |(_, on)| on))),
                built,
            ),
            Declared::Fn(Rc::clone(sig)),
        );
        let params: Vec<Param> = sig
            .params
            .iter()
            .map(|p| Param {
                ty: subst(&p.ty, &map, 0),
                ..p.clone()
            })
            .collect();
        if let (Some(recv), Some((_, rt))) = (receiver, &sig.receiver) {
            let rt = subst(rt, &map, 0);
            self.unify_level(recv, &rt);
        }
        let own: Vec<Ty> = vars
            .iter()
            .filter(|(p, _)| sig.tparams.last().is_some_and(|l| l.owner == p.owner))
            .filter(|(p, _)| !is_caller(p))
            .map(|(_, v)| v.clone())
            .collect();
        let ty = Ty::Fn(
            params.iter().map(|p| (p.mode, p.ty.clone())).collect(),
            Box::new(result.clone()),
        );
        // A method with no parameters of its own takes no written type
        // arguments: its owner's come from the receiver (decision GN-11).
        let from_receiver = receiver.is_some()
            && sig.receiver.as_ref().is_some_and(|(_, rt)| {
                sig.tparams.last().is_some_and(|l| {
                    super::ty::any_sub(
                        rt,
                        0,
                        &|t, _| matches!(t, Ty::Param(p) if p.owner == l.owner),
                    )
                })
            });
        let written = Some(if from_receiver {
            Vec::new()
        } else {
            own.clone()
        });
        self.sig_site(n, &name, sig, from_receiver);
        if self.is_callee(n) {
            self.callees.insert(
                n,
                Callee {
                    name,
                    params,
                    result,
                    written,
                    targs: own,
                    decl: sig.params.iter().map(|p| p.ty.clone()).collect(),
                },
            );
        }
        ty
    }

    /// The type of constructor `c` named at `n`, as a value or a callee;
    /// `want` is its expected type, whose `take` slots a value adopts.
    fn ctor_value(&mut self, n: u32, name: &str, c: Ctor, want: Option<&Ty>) -> Ty {
        let c = Rc::new(c);
        let vars: Vec<(ParamId, Ty)> = c
            .tparams
            .iter()
            .map(|p| {
                let origin = if name == "None" {
                    Origin::NoneValue
                } else {
                    Origin::Param
                };
                (p.clone(), self.tab.fresh(origin))
            })
            .collect();
        // A resource type's parameters are its fields (DOC-SPEC 10, rule
        // 6): `Wrap(r)` over a reader stores nothing.
        self.mark_arith(&vars);
        let resource = matches!(&c.owner, Ty::Named(d, _) if capture::resource_head(self.env, d));
        let map = |p: &ParamId| vars.iter().find(|(q, _)| q == p).map(|(_, v)| v.clone());
        let owner = subst(&c.owner, &map, 0);
        let built = resource.then_some(&owner);
        // A capability type takes its parts by label, one or more (DOC-SPEC
        // 8, "Capability types").
        let capability = self.env.capability_type(&c.owner);
        let labeled = c.fields.len() > 1 || capability;
        let decl = Declared::Ctor(Rc::clone(&c));
        self.record_bound_uses((n, name), &vars, &|_| resource, (None, built), decl);
        // `Box` of `Box.make(…)` names the type, not a value.
        if c.fields.is_empty() || !self.is_member_base(n) {
            self.targ_site(n, name, Vec::new(), Vec::new());
        }
        // Lowering builds a std constructor from its `std_ctors` fact.
        if !matches!(c.owner, Ty::Named(Def::Std(..), _)) {
            self.facts.ctors.insert(n, c.owner.clone());
        }
        if c.fields.is_empty() {
            return owner;
        }
        if labeled && !self.is_callee(n) && !self.is_member_base(n) {
            // The E0199 is the root cause: no E0210 for its type's
            // arguments (decision T-9d).
            for (_, v) in &vars {
                self.tab.free_vars(v, &mut self.quiet_vars);
            }
            self.ctor_not_value(n, &c);
            return Ty::Unknown;
        }
        let params: Vec<Param> = c
            .fields
            .iter()
            .map(|(l, t)| Param {
                node: 0,
                name: l.clone(),
                labeled,
                mode: Mode::Read,
                ty: subst(t, &map, 0),
            })
            .collect();
        let callee = self.is_callee(n);
        // A value stores its argument, so it takes it where its expected
        // type says `take`; `mut` is never adopted, nor `take` of a type
        // parameter judged at use that may not hold a resource (decisions
        // RS-27, MC-14): `S` of `Reader<S>` may, a bare `T` may not.
        let taken: Vec<bool> = match want.map(|x| self.tab.resolve(x)) {
            Some(Ty::Fn(xs, _)) if !callee && xs.len() == params.len() => (xs.iter())
                .map(|(m, x)| {
                    *m == Mode::Take
                        && (!self.env.take_judged_at_use(x) || self.holds_or_may(x, true))
                })
                .collect(),
            _ => Vec::new(),
        };
        let mode = |i: usize| match taken.get(i) {
            Some(true) => Mode::Take,
            _ => Mode::Read,
        };
        let ty = Ty::Fn(
            (params.iter().enumerate())
                .map(|(i, p)| (mode(i), p.ty.clone()))
                .collect(),
            Box::new(owner.clone()),
        );
        self.facts.value_tys.insert(n, ty.clone());
        // `Upper` of `Upper.over(…)` names the type, not a value.
        if !callee && !self.is_member_base(n) {
            self.ctor_values.push((n, name.to_string()));
        }
        if callee {
            self.lin.ctor_callees.insert(n);
            self.callees.insert(
                n,
                Callee {
                    name: name.to_string(),
                    params,
                    result: owner,
                    written: Some(vars.iter().map(|(_, v)| v.clone()).collect()),
                    targs: vars.into_iter().map(|(_, v)| v).collect(),
                    decl: Vec::new(),
                },
            );
        }
        ty
    }

    /// E0199 at `n`, a constructor of two or more fields used as a value
    /// (spec section 4): its fields are labeled, and a function value's
    /// arguments are not, so `make(h, w)` could swap them. The fix writes
    /// a lambda; it needs review, since a parameter named after a field
    /// may shadow a name in scope. A generic constructor's field types are
    /// not known at the use, so it gets the lambda in the message only.
    fn ctor_not_value(&mut self, n: u32, c: &Ctor) {
        let path = self.source(n);
        if self.env.capability_type(&c.owner) {
            self.error(
                "name-constructor-value-forbidden",
                self.ast.span(n),
                format!(
                    "the constructor `{path}` builds a capability, which no function value may return, so it is not a value: call it, as in `{path}(…)`"
                ),
            );
            return;
        }
        let labels: Vec<&str> = c.fields.iter().map(|(l, _)| l.as_str()).collect();
        let args: Vec<String> = labels.iter().map(|l| format!("{l}: {l}")).collect();
        let body = format!("{path}({})", args.join(", "));
        let lambda = format!("fn({}) {{ {body} }}", labels.join(", "));
        let span = self.ast.span(n);
        let mut d = Diagnostic::error(
            "name-constructor-value-forbidden",
            span,
            format!(
                "the constructor `{path}` has {} fields, so it is not a value: its fields are labeled, and a function value's arguments are not; write a lambda, such as `{lambda}`",
                c.fields.len()
            ),
        );
        // An unresolved field type has its own E0199 and cannot be written.
        let unknown = c.fields.iter().any(|(_, t)| super::ty::has_unknown(t, 0));
        if c.tparams.is_empty() && !unknown {
            let params: Vec<String> = c
                .fields
                .iter()
                .map(|(l, t)| format!("{l}: {}", self.name_of(t)))
                .collect();
            let typed = format!(
                "fn({}) -> {} {{ {body} }}",
                params.join(", "),
                self.name_of(&c.owner)
            );
            d = d.with_fix(
                "write a lambda",
                Applicability::Review,
                vec![Edit {
                    span,
                    replace: typed,
                }],
            );
        }
        self.out.push(d);
    }

    /// The import a base `NameExpr` names, when it is not a local or item.
    fn import_of(&self, base: u32) -> Option<Target> {
        if self.ast.kind(base) != Some(SyntaxKind::NameExpr) || self.res.locals.contains_key(&base)
        {
            return None;
        }
        let name = self.ast.text(self.ast.lower(base)?);
        if self
            .env
            .table(self.module)
            .is_some_and(|tb| tb.lower.contains_key(name))
        {
            return None;
        }
        self.env.import(self.unit, name)
    }

    /// The type parameter in scope that `NameExpr` `base` names.
    fn param_path(&self, base: u32) -> Option<ParamId> {
        if self.ast.kind(base)? != SyntaxKind::NameExpr {
            return None;
        }
        let name = self.ast.text(self.ast.upper(base)?);
        self.scope.tparams.iter().rev().find_map(|(owner, names)| {
            names.iter().position(|p| p == name).map(|index| ParamId {
                unit: self.unit,
                owner: *owner,
                index,
                name: name.into(),
            })
        })
    }

    /// The prelude type a type path `Int` names, when section 13 lists its
    /// members and no package type of that name shadows it (design 027):
    /// a package `type List` is E0196 already, and its own members serve;
    /// one dropped by that E0196 is not read as the prelude type either.
    fn prelude_type_path(&self, base: u32) -> Option<crate::types::std_sigs::Owner> {
        if self.ast.kind(base)? != SyntaxKind::NameExpr {
            return None;
        }
        let name = self.ast.text(self.ast.upper(base)?);
        if self
            .env
            .table(self.module)
            .is_some_and(|tb| tb.types.contains_key(name) || tb.dropped.contains(name))
        {
            return None;
        }
        crate::types::std_sigs::Owner::named(name)
    }

    /// The std type a type path `m.T` names, `rand.Seeded` in
    /// `rand.Seeded.from`, when `m` is an import of a std module that
    /// declares `T` (design 040).
    fn std_type_path(&self, base: u32) -> Option<crate::types::std_sigs::Owner> {
        if self.ast.kind(base)? != SyntaxKind::FieldExpr {
            return None;
        }
        let inner = self.ast.nodes(base).next()?;
        let t = self.ast.tokens(base).last()?;
        if self.ast.token(t)?.kind != TokenKind::Upper {
            return None;
        }
        let Some(Target::Std(sm)) = self.import_of(inner) else {
            return None;
        };
        let (m, name) = crate::types::std_sigs::std_type(sm.name, self.ast.text(t))?;
        Some(crate::types::std_sigs::Owner::Std(m, name))
    }

    /// The prelude refinement a type path names, `Natural` in
    /// `Natural.of`, when no package type of that name shadows it.
    fn prelude_refinement_path(&self, base: u32) -> Option<&'static str> {
        if self.ast.kind(base)? != SyntaxKind::NameExpr {
            return None;
        }
        let name = self.ast.text(self.ast.upper(base)?);
        if self
            .env
            .table(self.module)
            .is_some_and(|tb| tb.types.contains_key(name))
        {
            return None;
        }
        crate::std_lib::PRELUDE_REFINEMENTS
            .iter()
            .find(|r| **r == name)
            .copied()
    }

    /// A literal receiver of a std method is an `Int` or a `Float`
    /// (decision SL-10): `3.abs()`, `2.5.sqrt()`.
    fn literal_receiver(&mut self, bt: Ty, member: &str) -> Ty {
        let t = self.literal_type(bt.clone());
        if t == bt || self.env.std.member(&t, member).is_none() {
            return bt;
        }
        self.try_unify(&bt, &t);
        t
    }

    /// An undecided literal's type as `Int` or `Float`; any other type as
    /// it is.
    pub(super) fn literal_type(&self, t: Ty) -> Ty {
        let Ty::Var(v) = t else { return t };
        match self.tab.origin(v) {
            Some(Origin::IntLit) => Ty::Prim(Prim::Int),
            Some(Origin::FloatLit) => Ty::Prim(Prim::Float),
            _ => t,
        }
    }

    /// The package type a type path `T` or `m.T` names.
    fn type_path(&self, base: u32) -> Option<(usize, String)> {
        match self.ast.kind(base)? {
            SyntaxKind::NameExpr => {
                let t = self.ast.upper(base)?;
                let name = self.ast.text(t);
                self.env
                    .table(self.module)?
                    .types
                    .contains_key(name)
                    .then(|| (self.module, name.to_string()))
            }
            SyntaxKind::FieldExpr => {
                let inner = self.ast.nodes(base).next()?;
                let t = self.ast.tokens(base).last()?;
                if self.ast.token(t)?.kind != TokenKind::Upper {
                    return None;
                }
                let Some(Target::Module(m)) = self.import_of(inner) else {
                    return None;
                };
                let name = self.ast.text(t);
                self.env
                    .table(m)?
                    .types
                    .contains_key(name)
                    .then(|| (m, name.to_string()))
            }
            _ => None,
        }
    }

    /// The type of member expression `n`; `want` as for
    /// [`Self::name_expr`].
    fn field_expr(&mut self, n: u32, kids: &[(u32, Ty)], want: Option<&Ty>) -> Ty {
        let Some((base, bt)) = kids.first().cloned() else {
            return Ty::Unknown;
        };
        let Some(mt) = self.ast.tokens(n).last() else {
            return Ty::Unknown;
        };
        let member = self.ast.text(mt).to_string();
        let upper = self.ast.token(mt).map(|k| k.kind) == Some(TokenKind::Upper);
        if let Some(target) = self.import_of(base) {
            let Target::Module(m) = target else {
                if let Target::Std(sm) = target {
                    // A modelled std function or constant (designs 027 and
                    // 029); the rest of the std modules' members are not
                    // modelled yet.
                    if !upper
                        && let Some(sig) = self.env.std.function(sm.name, &member).map(Rc::clone)
                    {
                        self.std_fact(n, sm.name, &member);
                        self.std_callee(n);
                        let t = self.sig_value(n, format!("{}.{member}", sm.name), &sig, None);
                        self.facts.value_tys.insert(n, t.clone());
                        return t;
                    }
                    if !upper && let Some(t) = self.env.std.constant(sm.name, &member) {
                        self.std_fact(n, sm.name, &member);
                        if let Some(f) = self.facts.std.get_mut(&n) {
                            f.constant = true;
                        }
                        return t.clone();
                    }
                    // A std constructor: typed from its body (design 064),
                    // built by name at run time (design 037).
                    if upper && sm.ctors.iter().any(|(c, _)| *c == member) {
                        self.facts.std_ctors.insert(n, (sm.name, member.clone()));
                        if let Some(c) = self.env.std_ctor(sm.name, &member) {
                            return self.ctor_value(n, &member, c, want);
                        }
                    }
                    // A name a closed module lacks is E0199, not a value.
                    if !sm.closed {
                        self.std_unknown.insert(n);
                    }
                }
                if matches!(target, Target::Dependency) && self.opaque_dependency(base) {
                    self.push_reach(self.ast.span(n), Reach::Dependency);
                    self.fn_sites.push((n, None));
                    if self.is_callee(n) {
                        self.dep_callees.insert(n);
                    }
                }
                return Ty::Unknown;
            };
            // A member the module does not export is E0197; its use is
            // not typed further.
            let here = m == self.module;
            if upper {
                let has = self
                    .env
                    .table(m)
                    .and_then(|tb| tb.ctors.get(&member))
                    .is_some_and(|c| here || c.public);
                return match self.env.pkg_ctor(m, &member).filter(|_| has) {
                    Some(c) => self.ctor_value(n, &member, c, want),
                    None => match self.iface_named(m, &member) {
                        Some(d) => self.iface_ctor(n, d),
                        None => Ty::Unknown,
                    },
                };
            }
            let it = self
                .env
                .table(m)
                .and_then(|tb| tb.lower.get(&member))
                .filter(|it| here || it.public)
                .copied();
            return match it {
                Some(it) => self.item_value(n, &member, &it),
                None => Ty::Unknown,
            };
        }
        let span = self.ast.token_span(mt);
        if let Some(iface) = self.iface_path(base) {
            return match iface {
                Some(d) => self.iface_member_value(n, &d, &member, span),
                // A private interface: the scope walk's E0197.
                None => Ty::Unknown,
            };
        }
        if let Some((m, ty)) = self.type_path(base) {
            if upper {
                return self.type_upper_member(m, &ty, &member, span);
            }
            return self.type_member(n, m, &ty, &member, span);
        }
        if let Some(p) = self.param_path(base) {
            if upper {
                if self.env.bounds_known(&p) {
                    self.error(
                        "name-member-unknown",
                        span,
                        format!(
                            "type parameter `{}` has no variant or constant `{member}`: it has only what its bounds declare",
                            p.name
                        ),
                    );
                }
                return Ty::Unknown;
            }
            return self.param_member(n, &p, &member, span);
        }
        if let Some(r) = self.prelude_refinement_path(base) {
            if member == "of" {
                self.facts.refine_of.insert(n, RefineOf::Prelude(r));
                // `Natural.of(value: Int) -> Option<Natural>`, as a
                // package refinement's `.of` (DOC-SPEC 12).
                let t = Ty::prelude(r, Vec::new());
                let sig = member::of_sig(self.env.root(&t), t);
                return self.sig_value(n, format!("{r}.of"), &Rc::new(sig), None);
            } else {
                self.refinement_path_member(n, &Ty::prelude(r, Vec::new()), &member, span);
                return Ty::Unknown;
            }
        }
        if !upper
            && let Some(owner) = self
                .prelude_type_path(base)
                .or_else(|| self.std_type_path(base))
        {
            return self.std_type_member(n, owner, &member, span);
        }
        let bt = self.literal_receiver(self.tab.resolve(&bt), &member);
        let std_origin = matches!(bt, Ty::Unknown) && self.std_origin_of(base);
        self.value_member(n, &bt, &member, span, std_origin)
    }

    /// Whether expression `e`'s `Unknown` type came from an unmodelled
    /// prelude or std member, through calls, `?` and parentheses.
    fn std_origin_of(&self, e: u32) -> bool {
        let mut e = e;
        for _ in 0..MAX_DEPTH {
            if self.std_unknown.contains(&e) {
                return true;
            }
            if let Some(id) = self.res.locals.get(&e) {
                return self.std_bindings.contains(id);
            }
            match self.ast.kind(e) {
                Some(SyntaxKind::CallExpr | SyntaxKind::TryExpr | SyntaxKind::ParenExpr) => {
                    match self.ast.nodes(e).next() {
                        Some(c) => e = c,
                        None => return false,
                    }
                }
                _ => return false,
            }
        }
        false
    }

    // ---- calls ----

    /// Matches the arguments of the call whose `ArgList` is `list` against
    /// its callee, and stores what each argument expects.
    fn match_args(&mut self, list: u32) {
        let Some(call) = self.frames.last() else {
            return;
        };
        let call_expect = call.expect.clone();
        let call_node = call.node;
        let Some((callee_node, callee_ty)) = call.kids.first().cloned() else {
            return;
        };
        self.called.insert(callee_node);
        // A call through a function value (`f(x)`, `(o.run)(1)`), not
        // through a name, may run any function taken as a value.
        let through_value = match self.ast.kind(callee_node) {
            Some(SyntaxKind::NameExpr) => self.res.locals.contains_key(&callee_node),
            Some(SyntaxKind::FieldExpr) => false,
            _ => true,
        };
        if through_value && !self.item_reached.contains(&callee_node) {
            self.push_reach(self.ast.span(call_node), Reach::ValueCall);
        }
        // A callee with no signature may call what it is handed, judged
        // once every node is typed (decision TL-11p).
        if !self.item_reached.contains(&callee_node)
            && !self.std_callees.contains(&callee_node)
            && matches!(self.tab.shallow(&callee_ty), Ty::Unknown)
        {
            self.open_calls.push((call_node, callee_node));
        }
        let callee = match self.callees.remove(&callee_node) {
            Some(c) => Some(c),
            None => {
                match self.tab.shallow(&callee_ty) {
                    Ty::Fn(ps, r) => Some(Callee {
                        name: self.name_of(&callee_ty),
                        params: ps
                            .iter()
                            .map(|(m, t)| Param {
                                node: 0,
                                name: String::new(),
                                labeled: false,
                                mode: *m,
                                ty: t.clone(),
                            })
                            .collect(),
                        result: *r,
                        targs: Vec::new(),
                        written: None,
                        decl: Vec::new(),
                    }),
                    Ty::Unknown | Ty::Var(_) | Ty::Never => None,
                    other => {
                        let tn = self.name_of(&other);
                        self.error(
                        "call-value-not-callable",
                        self.ast.span(callee_node),
                        format!("this has type `{tn}`, which is not a function, so it cannot be called"),
                    );
                        None
                    }
                }
            }
        };
        let Some(callee) = callee else {
            if let Some(f) = self.frames.last_mut() {
                f.callee = None;
            }
            return;
        };
        // The expected type first: `Ok(1)` against `Result<Int32, E>`.
        if let Some(Expect::Ty(e)) = &call_expect {
            let e = self.arith_root(&callee.result, e);
            // An undecided literal expected beside this call (a join's
            // later value, an operand) takes the result's base: a literal
            // lies in no refinement (decision RC-8). So does a type
            // variable bounded by `Add`, `Sub` or `Mul` (IV-14).
            let r = self.tab.resolve(&callee.result);
            match self.tab.shallow(&e) {
                // A call that does not return leaves an open type to a later
                // arm; a closure that only ends so settles it (EL-3a).
                Ty::Var(w) if r == Ty::Never => self.never_calls.push(w),
                Ty::Var(w)
                    if (self.tab.is_literal(w) || self.arith_vars.contains(&w))
                        && self.env.refinement_base(&r).is_some() =>
                {
                    self.try_unify(&self.env.root(&r), &e);
                }
                _ => {
                    self.try_unify(&callee.result, &e);
                }
            }
        }
        let args: Vec<u32> = self.ast.nodes(list).collect();
        let mut expects = HashMap::new();
        // A conversion's argument expects nothing: its own type is judged
        // against the target once typed (design 050).
        let conversion = self.conversions.contains_key(&call_node);
        let req_callee = self.req_callees.remove(&callee_node);
        let (mut callee, shape) = self.call_shape((call_node, callee_node, list), callee, &args);
        if shape == update::ArgShape::Reported {
            // The base still decides the record's type arguments.
            for (a, p) in arg_params(&self.ast, &callee.params, &args) {
                if update::is_base(p) {
                    expects.insert(a, p.ty.clone());
                }
            }
        } else if shape == update::ArgShape::Fits {
            let mut req = req_callee.map(|(callee, recv)| {
                let receiver = recv
                    .then(|| self.ast.nodes(callee_node).next())
                    .flatten()
                    .map(|r| ("self".to_string(), r));
                interval::ReqSite {
                    call: call_node,
                    at: callee_node,
                    callee,
                    args: receiver.into_iter().collect(),
                }
            });
            for (a, p) in arg_params(&self.ast, &callee.params, &args) {
                if let (Some(r), Some(x)) = (req.as_mut(), self.ast.nodes(a).last()) {
                    r.args.push((p.name.clone(), x));
                }
                let mode = super::env::param_mode(&self.ast, a);
                if mode == Mode::Mut
                    && p.mode == Mode::Mut
                    && let Some(x) = self.ast.nodes(a).next()
                {
                    self.mut_arg_params.push((x, p.ty.clone()));
                }
                let span = self.ast.span(a);
                // A `mut` marker on a place that cannot be `mut` is E0400
                // already: one diagnostic for one marker. A path's receiver
                // is judged once the path resolves (design 015).
                if mode != p.mode && !self.res.bad_mut_args.contains(&a) && p.name != "self" {
                    let message = match p.mode {
                        Mode::Read => format!(
                            "this argument is marked `{}`, but the parameter takes it by read",
                            mode.marker().trim()
                        ),
                        // A function value's parameters have no names.
                        pm if p.name.is_empty() => format!(
                            "this parameter is `{}`: mark the argument `{}` at the call",
                            pm.marker().trim(),
                            pm.marker().trim()
                        ),
                        pm => format!(
                            "the parameter `{}` is `{}`: mark the argument `{}` at the call",
                            p.name,
                            pm.marker().trim(),
                            pm.marker().trim()
                        ),
                    };
                    self.error("call-mode-marker-mismatch", span, message);
                }
                let decl = callee
                    .params
                    .iter()
                    .position(|q| std::ptr::eq(q, p))
                    .and_then(|i| callee.decl.get(i));
                if let Some(lambda) = self
                    .res
                    .locals
                    .get(&callee_node)
                    .and_then(|id| self.let_lambdas.get(id))
                    && let Some(i) = callee.params.iter().position(|q| std::ptr::eq(q, p))
                {
                    self.lit_args.entry((*lambda, i)).or_default().push(a);
                }
                if let Some(d) = decl {
                    if mode == Mode::Take && p.mode == Mode::Take && self.env.take_judged_at_use(d)
                    {
                        self.take_sites.push((a, p.ty.clone()));
                    }
                    self.lambda_takes(a, d, &p.ty);
                }
                if !conversion {
                    expects.insert(a, p.ty.clone());
                }
            }
            self.req_sites.extend(req);
            self.note_generic_args(&callee, &args);
        } else {
            if let Some(pc) = self.path_calls.get_mut(&call_node) {
                pc.shape_ok = false;
            }
            let shape = shape_text(&callee, |t| self.name_of(t));
            let mut d = Diagnostic::error(
                "call-arguments-mismatch",
                self.ast.span(list),
                format!("this call does not match `{}{shape}`", callee.name),
            );
            if let Some(hint) = self.ctor_label_hint(callee_node, &callee, &args) {
                d.message.push_str(&hint);
            }
            if let Some(edit) = self.pop_of_one(callee_node, &args) {
                d.message.push_str("; `remove` takes out the one you name");
                // What `remove` gives instead has no second report.
                callee.result = Ty::Unknown;
                if let Some(edit) = edit {
                    d = d.with_fix("use `remove`", Applicability::Review, vec![edit]);
                }
            }
            let fix = match self.ctor_label_edits(callee_node, &callee, &args) {
                Some(edits) => Some((Applicability::Safe, edits)),
                None => self.param_label_edits(callee_node, &callee, &args),
            };
            // With its arguments labelled, an interface path that has no
            // receiver would be refused for the path: that is still to come,
            // so labels alone do not mend the call.
            let hides_path = (self.path_calls.get(&call_node)).is_some_and(|pc| pc.no_receiver());
            if let Some((applicability, edits)) = fix {
                if !hides_path {
                    d = d.with_fix("label the arguments", applicability, edits);
                }
                // Recovery: each argument expects its field's type, as the
                // labelled call will check it.
                if !conversion {
                    for (&a, p) in args.iter().zip(&callee.params) {
                        expects.insert(a, p.ty.clone());
                    }
                }
            }
            self.out.push(d);
            self.feed_failed_call(&callee);
        }
        self.plan_call_site((call_node, callee_node, list), &callee, &args, &expects);
        self.open_arg_joins(list, &callee, &args, &mut expects);
        if let Some(f) = self.frames.last_mut() {
            f.callee = Some(callee);
        }
        self.pending_args = Some((list, expects));
    }

    /// Whether a call with `args` that does not match is of the `pop` of a
    /// `List`, a `Map` or a `Set`, as Python removes one index or key; and
    /// when it has one plain argument, the edit that calls `remove` instead.
    fn pop_of_one(&self, callee_node: u32, args: &[u32]) -> Option<Option<Edit>> {
        self.facts
            .std
            .get(&callee_node)
            .filter(|f| f.method && f.name == "pop" && matches!(f.owner, "List" | "Map" | "Set"))?;
        let plain = |a: u32| {
            arg_label(&self.ast, a).is_none() && super::env::param_mode(&self.ast, a) == Mode::Read
        };
        let name = self.ast.tokens(callee_node).last()?;
        Some(matches!(args, [a] if plain(*a)).then(|| Edit {
            span: self.ast.token_span(name),
            replace: "remove".into(),
        }))
    }

    /// Whether `callee` is a constructor of two or more labelled fields.
    fn labelled_ctor(&self, callee_node: u32, callee: &Callee) -> bool {
        self.lin.ctor_callees.contains(&callee_node)
            && callee.params.len() > 1
            && callee.params.iter().all(|p| p.labeled)
    }

    /// For a constructor of two or more labelled fields called with an
    /// unlabelled argument, the suffix to the call's E0300 message saying it
    /// takes each field by label (design 660).
    fn ctor_label_hint(&self, callee_node: u32, callee: &Callee, args: &[u32]) -> Option<String> {
        if !self.labelled_ctor(callee_node, callee)
            || args.iter().all(|&a| arg_label(&self.ast, a).is_some())
        {
            return None;
        }
        let labels: Vec<String> = callee
            .params
            .iter()
            .map(|p| format!("{}: …", p.name))
            .collect();
        Some(format!(
            ": a constructor with two or more fields takes each one by label, in declaration order, as `{}({})`",
            callee.name,
            labels.join(", ")
        ))
    }

    /// The label fix for such a call when its arguments are all
    /// positional, one per field, with no swap (design 660).
    fn ctor_label_edits(
        &self,
        callee_node: u32,
        callee: &Callee,
        args: &[u32],
    ) -> Option<Vec<Edit>> {
        if !self.labelled_ctor(callee_node, callee)
            || args.iter().any(|&a| arg_label(&self.ast, a).is_some())
        {
            return None;
        }
        let parts: Vec<pattern::Part> = args
            .iter()
            .map(|&a| pattern::Part::argument(&self.ast, a))
            .collect();
        let fields: Vec<&str> = callee.params.iter().map(|p| p.name.as_str()).collect();
        pattern::label_edits(&fields, &parts, true)
    }

    /// The label fix for a call of a function with labelled parameters
    /// that passes one of them positionally (design 860): one argument per
    /// parameter, none labelled at a positional parameter, each labelled
    /// one at its own parameter. Review when a bare positional argument is
    /// another parameter's name, which reads as a swap (VL-2), or when an
    /// argument's mode marker differs from its parameter's mode.
    fn param_label_edits(
        &self,
        callee_node: u32,
        callee: &Callee,
        args: &[u32],
    ) -> Option<(Applicability, Vec<Edit>)> {
        let params = &callee.params;
        if self.lin.ctor_callees.contains(&callee_node)
            || args.len() != params.len()
            || !params.iter().any(|p| p.labeled)
        {
            return None;
        }
        let mut review = false;
        let mut edits = Vec::new();
        for (i, (&a, p)) in args.iter().zip(params).enumerate() {
            // The fix adds no marker, so applying it would bring up
            // `call-mode-marker-mismatch`: not safe.
            review |= super::env::param_mode(&self.ast, a) != p.mode;
            match (arg_label(&self.ast, a), p.labeled) {
                (Some(_), false) => return None,
                (Some(l), true) if l != p.name => return None,
                (Some(_), true) => {}
                (None, labeled) => {
                    let part = pattern::Part::argument(&self.ast, a);
                    review |= part.name.as_deref().is_some_and(|n| {
                        params
                            .iter()
                            .enumerate()
                            .any(|(j, q)| j != i && q.name == n)
                    });
                    if labeled {
                        edits.push(Edit {
                            span: Span::new(part.span.start as usize, part.span.start as usize),
                            replace: format!("{}: ", p.name),
                        });
                    }
                }
            }
        }
        // Defensive: with no edit every argument already fits its
        // parameter, so `shape_fits` held and no mismatch reached here.
        if edits.is_empty() {
            return None;
        }
        let applicability = if review {
            Applicability::Review
        } else {
            Applicability::Safe
        };
        Some((applicability, edits))
    }

    /// Records the arguments of a call of a generic signature with their
    /// parameters' declared types, for [`Self::generic_escapes`].
    fn note_generic_args(&mut self, callee: &Callee, args: &[u32]) {
        let generic = |t: &Ty| super::ty::find_param(t, 0, &|_| true).is_some();
        if !callee.decl.iter().any(generic) {
            return;
        }
        let pairs: Vec<(u32, Ty)> = arg_params(&self.ast, &callee.params, args)
            .into_iter()
            .filter_map(|(a, p)| {
                let i = callee.params.iter().position(|q| std::ptr::eq(q, p))?;
                Some((a, callee.decl.get(i)?.clone()))
            })
            .collect();
        self.generic_args.push(pairs);
    }

    /// The arguments of generic calls that are escape sites by their
    /// instantiated parameter type (decision TL-11p): where one argument's
    /// type holds `Unknown` at a type parameter of its parameter's declared
    /// type, that parameter stands for a type that holds `Unknown` in this
    /// call, and every argument whose parameter mentions it is checked
    /// against such a type (`put(mut handlers, step)` with
    /// `put<T>(xs: mut List<T>, x: T)`). The variable itself does not say
    /// so: `Unknown` binds nothing.
    fn generic_escapes(&mut self) {
        for pairs in std::mem::take(&mut self.generic_args) {
            let mut tainted: Vec<ParamId> = Vec::new();
            for (a, decl) in &pairs {
                // An `Arg` node is not typed; the expression in it is.
                let value = self.ast.nodes(*a).next();
                let Some(t) = value.and_then(|v| self.resolved_ty_of(v)) else {
                    continue;
                };
                let mut work: Vec<(&Ty, Ty, usize)> = vec![(decl, t, 0)];
                while let Some((d, t, depth)) = work.pop() {
                    if depth > MAX_DEPTH {
                        continue;
                    }
                    match (d, t) {
                        (Ty::Param(_), t) if !super::ty::has_unknown(&t, 0) => {}
                        (d, Ty::Unknown) | (d @ Ty::Param(_), _) => params_in(d, &mut tainted),
                        (Ty::Named(dd, ds), Ty::Named(td, ts)) if *dd == td => {
                            work.extend(ds.iter().zip(ts).map(|(d, t)| (d, t, depth + 1)));
                        }
                        (Ty::Tuple(ds), Ty::Tuple(ts)) => {
                            work.extend(ds.iter().zip(ts).map(|(d, t)| (d, t, depth + 1)));
                        }
                        (Ty::Fn(dps, dr), Ty::Fn(tps, tr)) => {
                            work.extend(
                                (dps.iter().zip(tps)).map(|((_, d), (_, t))| (d, t, depth + 1)),
                            );
                            work.push((dr, *tr, depth + 1));
                        }
                        _ => {}
                    }
                }
            }
            if tainted.is_empty() {
                continue;
            }
            for (a, decl) in pairs {
                if super::ty::find_param(&decl, 0, &|p| tainted.contains(p)).is_some() {
                    self.escape_sites.push((a, true));
                }
            }
        }
    }

    /// Opens a join for each of the call's own type variables still
    /// undecided, over its values at the arguments of the parameters that
    /// mention it ([`Self::open_arg_join`]; decisions RC-8b, RC-8h). Every
    /// deferred lambda of a call with a join, an argument or a leaf of one
    /// ([`Self::deferred_leaves`]), is typed after the rest, against the
    /// settled variables, in source order (decisions RC-8e, RC-8l).
    fn open_arg_joins(
        &mut self,
        list: u32,
        callee: &Callee,
        args: &[u32],
        expects: &mut HashMap<u32, Ty>,
    ) {
        // A literal's variable is already a value's type: an argument
        // typed against it gets the literal's range check.
        let vars: Vec<u32> = callee
            .targs
            .iter()
            .filter_map(|t| match self.tab.shallow(t) {
                Ty::Var(v) if !self.tab.is_literal(v) => Some(v),
                _ => None,
            })
            .collect();
        if vars.is_empty() {
            return;
        }
        let pairs: Vec<(u32, Ty)> = arg_params(&self.ast, &callee.params, args)
            .into_iter()
            .map(|(a, p)| (a, p.ty.clone()))
            .collect();
        let mut deferred: Vec<u32> = Vec::new();
        let mut leaves: Vec<u32> = Vec::new();
        for &a in args {
            match self.deferred_leaves(a) {
                join::Deferred::Whole => deferred.push(a),
                // A leaf an outer call's plan holds already stays there.
                join::Deferred::Leaves(l) => {
                    leaves.extend(l.into_iter().filter(|x| !self.held.contains(x)));
                }
                join::Deferred::None => {}
            }
        }
        let deferred_set: HashSet<u32> = deferred.iter().copied().collect();
        let joins: Vec<ArgJoin> = vars
            .into_iter()
            .filter_map(|var| self.open_arg_join(var, &pairs, &deferred_set, expects))
            .collect();
        if joins.is_empty() {
            return;
        }
        self.arg_joins.insert(list, joins);
        self.held.extend(leaves.iter().copied());
        deferred.extend(leaves);
        // Nodes are numbered in source order.
        deferred.sort_unstable();
        if !deferred.is_empty() {
            self.plans.insert(list, deferred);
        }
    }

    /// Puts a placeholder where held lambda leaf `n` goes in its parent,
    /// as [`drive`] reaches it (design 523): a variable bound to what the
    /// parent expects of it, `Unknown` when that is `Unknown` or lost to
    /// an error reported elsewhere, open when the parent expects nothing.
    /// It adds no value to a join ([`Self::placeholder`]); the leaf is
    /// typed against it after its call's joins settle. Under `skip`, no
    /// placeholder: the leaf is never entered.
    fn hold(&mut self, n: u32) {
        // Unreachable by construction (no skip covers a held leaf); kept
        // so a skipped subtree can never get a placeholder.
        if self.skip.is_some() {
            return;
        }
        // A held list's element: its own expected type, so the placeholder
        // takes the call's join as the list does.
        let held_elem = self
            .frames
            .last()
            .filter(|f| f.kind == Some(SyntaxKind::ListExpr))
            .and_then(|f| self.held_joins.get(&f.node))
            .map(|t| self.tab.resolve(t));
        let expect = match held_elem {
            Some(Ty::Named(Def::Prelude("List"), a)) => a.first().cloned().map(Expect::Ty),
            _ => {
                let joined = self.join_kids.contains(&n);
                let e = self.child_expect(n, SyntaxKind::Lambda);
                if !joined {
                    self.join_kids.remove(&n);
                }
                e
            }
        };
        let probe = Frame {
            node: n,
            kind: Some(SyntaxKind::Lambda),
            expect: expect.clone(),
            ..Frame::default()
        };
        let v = match expect {
            _ if self.lambda_expect_lost(&probe) => Ty::Unknown,
            Some(Expect::Ty(t)) => t,
            _ => self.tab.fresh(Origin::Param),
        };
        if let Ty::Var(x) = self.tab.shallow(&v) {
            self.placeholder_vars.insert(x);
        }
        self.leaf_expect.insert(n, v.clone());
        self.waiting.insert(n);
        self.child_done(n, Some(SyntaxKind::Lambda), v);
    }

    /// What a held lambda leaf with placeholder `v` is typed against once
    /// its owner's joins settle, the owner's frame on top: `v`, or, under
    /// a call, `Unknown` when `v` is still an open join variable and a
    /// `type-value-mismatch` in the arguments kept the join from reaching
    /// it (the one report). A bare join has bound `v` to `Unknown` itself where that
    /// is the joined type at its position ([`Self::site_join`]).
    fn leaf_type(&self, v: &Ty) -> Ty {
        let t = self.tab.resolve(v);
        let open = matches!(t, Ty::Var(x) if self.join_vars.contains(&x));
        let mismatch = || {
            self.frames
                .last()
                .filter(|f| f.kind == Some(SyntaxKind::ArgList))
                .and_then(|f| self.out.get(f.errs_at..))
                .is_some_and(|ds| {
                    ds.iter()
                        .any(|d| agl_syntax::codes::TYPE_MISMATCH.contains(&d.code))
                })
        };
        // Pinned by check/1316 `statement_branch` and `empty_branch`.
        if open && mismatch() { Ty::Unknown } else { t }
    }

    /// The plan of argument list or bare join `n`: what [`drive`] enters
    /// after its other values, `None` when it has none.
    fn later(&mut self, n: u32) -> Option<Vec<u32>> {
        if self.plans.is_empty() {
            return None;
        }
        self.plans.remove(&n)
    }

    /// Settles the joins of plan node `n` before its deferred values are
    /// entered: an argument list's or a bare join's.
    fn settle(&mut self, n: u32) {
        if self.ast.kind(n) == Some(SyntaxKind::ArgList) {
            self.settle_arg_joins(n);
        } else {
            self.settle_bare_join(n);
        }
    }

    /// Settles the argument joins of list `list` from the arguments typed
    /// so far, before its deferred lambdas are entered (decision RC-8e).
    fn settle_arg_joins(&mut self, list: u32) {
        if self.skip.is_some() {
            return;
        }
        let Some(kids) = self
            .frames
            .last()
            .filter(|f| f.node == list)
            .map(|f| f.kids.clone())
        else {
            return;
        };
        self.close_arg_joins(list, &kids);
    }

    /// What bare argument `arg`, whose expression `expr` is of kind `kind`,
    /// is typed against in an argument join, recording a later value in
    /// `join_kids`: after the join's head ([`Self::arg_head`]), the head's
    /// base; as the head, an `if` or `match` nothing, so it is the join of
    /// its own values, anything else a private variable (decisions RC-8b,
    /// RC-8i).
    fn arg_join_expect(&mut self, arg: u32, expr: u32, kind: SyntaxKind) -> Option<Expect> {
        let frame = self
            .frames
            .iter()
            .rev()
            .find(|f| f.kind == Some(SyntaxKind::ArgList))?;
        let j = self
            .arg_joins
            .get(&frame.node)?
            .iter()
            .find(|j| j.args.contains(&arg))?
            .clone();
        let kids = frame.kids.clone();
        let Some((head, head_ty)) = self.arg_head(&j, &kids, arg) else {
            if matches!(kind, SyntaxKind::IfExpr | SyntaxKind::MatchExpr) {
                return Some(Expect::None);
            }
            // The first bare argument has its private variable already.
            if j.args.first() == Some(&arg) {
                return None;
            }
            let fresh = self.tab.fresh(Origin::Param);
            if let Ty::Var(v) = fresh {
                self.join_vars.insert(v);
            }
            return Some(Expect::Ty(fresh));
        };
        self.join_later(expr, head);
        Some(Expect::Ty(self.join_expect(head, &head_ty)))
    }

    /// Records `later` as a later value of a join whose first value is
    /// `first`, when it has one.
    fn join_later(&mut self, later: u32, first: Option<u32>) {
        self.join_kids.insert(later);
        if let Some(first) = first {
            self.join_heads.push((later, first));
        }
    }

    /// Settles the argument joins of list `list` from its typed arguments
    /// `kids` ([`Self::close_arg_join`]).
    fn close_arg_joins(&mut self, list: u32, kids: &[(u32, Ty)]) {
        let Some(joins) = self.arg_joins.remove(&list) else {
            return;
        };
        for j in joins {
            self.close_arg_join(&j, kids);
        }
    }

    /// `e`, or its base when `e` is a refinement that settles a type
    /// variable `v` bounded by `Add`, `Sub` or `Mul`: a refinement does
    /// not implement them, so generic code computes at the base (DOC-SPEC
    /// 12, decision IV-14).
    fn arith_root(&self, v: &Ty, e: &Ty) -> Ty {
        match self.tab.shallow(v) {
            Ty::Var(x) if self.arith_vars.contains(&x) => {
                let r = self.tab.resolve(e);
                if self.env.refinement_base(&r).is_some() {
                    self.env.root(&r)
                } else {
                    e.clone()
                }
            }
            _ => e.clone(),
        }
    }

    /// Whether `args` match `callee`'s parameters in number, label and
    /// order. A base fits none of them: only an update takes one, which
    /// [`Self::call_shape`] judges.
    fn shape_fits(&self, callee: &Callee, args: &[u32]) -> bool {
        if args.iter().any(|&a| update::is_rest(&self.ast, a)) {
            return false;
        }
        let pos: Vec<&Param> = callee.params.iter().filter(|p| !p.labeled).collect();
        let lab: Vec<&Param> = callee.params.iter().filter(|p| p.labeled).collect();
        let mut seen_label = false;
        let mut n_pos = 0;
        let mut labels = Vec::new();
        for &a in args {
            match arg_label(&self.ast, a) {
                Some(l) => {
                    seen_label = true;
                    labels.push(l);
                }
                None if seen_label => return false,
                None => n_pos += 1,
            }
        }
        n_pos == pos.len()
            && labels.len() == lab.len()
            && labels.iter().zip(&lab).all(|(l, p)| *l == p.name)
    }

    fn explicit_type_args(&mut self, n: u32) {
        let Some(call) = self.frames.last() else {
            return;
        };
        let Some((callee_node, callee_ty)) = call.kids.first().cloned() else {
            return;
        };
        let tys: Vec<Ty> = self
            .ast
            .nodes(n)
            .filter(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
            .map(|c| self.env.lower(&self.scope, c))
            .collect();
        let call_node = call.node;
        if self.iface_path_list(call_node, self.ast.span(n), tys.len()) {
            return;
        }
        let found = match self.callees.get(&callee_node) {
            Some(c) => c
                .written
                .clone()
                .map(|w| (c.name.clone(), w, c.result.clone())),
            // A local binding of a function value is never generic.
            None if self.res.locals.contains_key(&callee_node) => {
                match self.tab.shallow(&callee_ty) {
                    Ty::Fn(_, r) => Some((
                        self.ast.one_line(self.ast.span(callee_node)),
                        Vec::new(),
                        *r,
                    )),
                    _ => None,
                }
            }
            None => None,
        };
        let Some((name, written, result)) = found else {
            return;
        };
        // No default type arguments (DOC-SPEC 6): a written list gives
        // every parameter or is E0200, as a written type's is (GN-7). The
        // call's open variables go quiet: the list is the root cause.
        if written.len() != tys.len() {
            if !self.caller_written(callee_node, written.len(), &tys) {
                let takes = match written.len() {
                    0 => "takes no type arguments".to_string(),
                    1 => "takes 1 type argument".to_string(),
                    k => format!("takes {k} type arguments"),
                };
                self.error(
                    "call-type-argument-mismatch",
                    self.ast.span(n),
                    format!("`{name}` {takes}, and this gives {}", tys.len()),
                );
            }
            for v in written.iter().chain(std::iter::once(&result)) {
                let r = self.tab.resolve(v);
                self.tab.free_vars(&r, &mut self.quiet_vars);
            }
            return;
        }
        for (v, t) in written.iter().zip(&tys) {
            self.try_unify(t, v);
        }
    }

    /// Whether the list `tys` of a call of `callee`, which takes `taken`
    /// type arguments, writes a std listing's `C` before them. The
    /// capability there has its `capability-storage-forbidden`.
    fn caller_written(&self, callee: u32, taken: usize, tys: &[Ty]) -> bool {
        let first = self.facts.targs.get(&callee).and_then(|vs| vs.first());
        tys.len() == taken + 1
            && first.is_some_and(|(p, _)| is_caller(p))
            && tys.first().is_some_and(|t| self.env.caller_type(t))
    }

    fn call_type(&mut self, f: &Frame) -> Ty {
        if let Some(mut pc) = self.path_calls.remove(&f.node) {
            pc.want = match &f.expect {
                Some(Expect::Ty(t)) => Some(t.clone()),
                Some(Expect::Discard) => Some(Ty::Unit),
                Some(Expect::None) | None => None,
            };
            return self.resolve_path(f.node, pc);
        }
        match &f.callee {
            // A call that reported a diagnostic, its arguments' included:
            // what its result leaves undecided gets no E0210 at a `let`
            // (`let ys = xs.map(3)`, SL-12). The result keeps its variables,
            // so an annotation can still decide them.
            Some(c) => {
                if self.out.len() > f.errs_at {
                    let r = self.tab.resolve(&c.result);
                    self.tab.free_vars(&r, &mut self.call_quiet);
                    self.feed_mismatched_args(f.node, c);
                }
                c.result.clone()
            }
            None => Ty::Unknown,
        }
    }

    /// `type-value-mismatch` at argument `n` of type `found` where a std
    /// function takes any capability with a scope (spec section 11), and
    /// `found` is none. Whether it was reported.
    fn no_caller(&mut self, n: u32, expected: &Ty, found: &Ty) -> bool {
        let Ty::Var(v) = *self.tab.walk(expected) else {
            return false;
        };
        let Some(argument) = self.caller_vars.get_mut(&v) else {
            return false;
        };
        let t = self.tab.resolve(found);
        let open = match &t {
            Ty::Unknown | Ty::Never => true,
            Ty::Var(x) => !self.tab.is_literal(*x),
            t => self.env.caller_type(t) || self.env.lost_param(t),
        };
        if open {
            *argument = Some(n);
            return false;
        }
        let name = match &t {
            Ty::Var(x) if self.tab.origin(*x) == Some(Origin::FloatLit) => {
                "a float literal".to_string()
            }
            Ty::Var(_) => "an integer literal".to_string(),
            t => format!("`{}`", self.name_of(t)),
        };
        self.tab.free_vars(&t, &mut self.quiet_vars);
        self.error(
            "type-value-mismatch",
            self.ast.span(n),
            caller_wanted(&name),
        );
        self.tab.bind(v, Ty::Unknown);
        true
    }

    /// [`Self::no_caller`]'s report for each of `sites` whose argument's
    /// type was not known when it was typed: at the argument, or at the
    /// function where it is a value.
    fn late_callers(&mut self, sites: &[(Span, u32)]) {
        for &(_, n) in sites {
            let caller = self.facts.targs.get(&n).and_then(|vs| vs.first());
            let Some((_, t)) = caller.filter(|(p, _)| is_caller(p)) else {
                continue;
            };
            let argument = match t {
                Ty::Var(v) => self.caller_vars.get(v).copied().flatten(),
                _ => None,
            };
            let n = argument.unwrap_or(n);
            let t = self.tab.settle(t);
            if !super::ty::has_unknown(&t, 0) && !self.env.caller_type(&t) {
                let name = format!("`{}`", self.name_of(&t));
                self.error(
                    "type-value-mismatch",
                    self.ast.span(n),
                    caller_wanted(&name),
                );
            }
        }
    }

    /// Marks the variables of each parameter of `callee` whose argument in
    /// call `call` has an E0200 at its value, or is `Unknown` for a
    /// too-deep chain (E0254), as fed by an error: what the mismatch
    /// leaves open (`t.forall(1)`'s `T`) gets no E0210 (decisions T-9c,
    /// SR-G2i). A variable only another parameter holds is not fed.
    fn feed_mismatched_args(&mut self, call: u32, callee: &Callee) {
        let Some(list) =
            (self.ast.nodes(call)).find(|&k| self.ast.kind(k) == Some(SyntaxKind::ArgList))
        else {
            return;
        };
        let args: Vec<u32> = self.ast.nodes(list).collect();
        let mut free = Vec::new();
        for (a, p) in arg_params(&self.ast, &callee.params, &args) {
            if self
                .ast
                .nodes(a)
                .last()
                .is_some_and(|x| self.mismatched_at(x) || self.deep_unknown.contains(&x))
            {
                let r = self.tab.resolve(&p.ty);
                self.tab.free_vars(&r, &mut free);
            }
        }
        self.err_fed.extend(free);
    }

    /// Marks every variable of `callee`'s signature as fed by an error: a
    /// call whose shape does not fit it has its E0200, so what it leaves
    /// open (`t.forall()`'s `T`) gets no E0210 (decision T-9c).
    fn feed_failed_call(&mut self, callee: &Callee) {
        let mut free = Vec::new();
        for t in callee.params.iter().map(|p| &p.ty).chain([&callee.result]) {
            let r = self.tab.resolve(t);
            self.tab.free_vars(&r, &mut free);
        }
        self.err_fed.extend(free);
    }

    // ---- operators ----

    fn prefix_type(&mut self, n: u32, op: Option<Punct>, t: Ty) -> Ty {
        match op {
            Some(Punct::Bang) => Ty::Prim(Prim::Bool),
            Some(Punct::Minus) => {
                let r = self.env.root(&self.tab.resolve(&t));
                match self.tab.shallow(&r) {
                    Ty::Unknown | Ty::Var(_) => {
                        self.facts.arith.insert(n, r.clone());
                        self.arith_sites.push(n);
                        r
                    }
                    x if self.is_numeric(&x) => {
                        self.facts.arith.insert(n, r.clone());
                        self.arith_sites.push(n);
                        r
                    }
                    other => {
                        let tn = self.name_of(&other);
                        self.error(
                            "type-operator-not-defined",
                            self.ast.span(n),
                            format!("unary `-` is not defined for `{tn}`"),
                        );
                        Ty::Unknown
                    }
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn bin_type(&mut self, n: u32, op: Option<Punct>, kids: &[(u32, Ty)]) -> Ty {
        let Some(op) = op else { return Ty::Unknown };
        let (Some((ln, _)), Some((rn, _))) = (kids.first(), kids.get(1)) else {
            return Ty::Unknown;
        };
        let bool_op = matches!(
            op,
            Punct::AndAnd
                | Punct::OrOr
                | Punct::EqEq
                | Punct::NotEq
                | Punct::Lt
                | Punct::Le
                | Punct::Gt
                | Punct::Ge
        );
        if self.op_errs.contains(ln) || self.op_errs.contains(rn) {
            self.op_errs.insert(n);
            return if bool_op {
                Ty::Prim(Prim::Bool)
            } else {
                Ty::Unknown
            };
        }
        let before = self.out.len();
        let t = self.bin_type_of(n, op, kids);
        if self.out.len() > before && !bool_op {
            self.op_errs.insert(n);
        }
        t
    }

    fn bin_type_of(&mut self, n: u32, op: Punct, kids: &[(u32, Ty)]) -> Ty {
        let (Some((ln, l)), Some((rn, r))) = (kids.first().cloned(), kids.get(1).cloned()) else {
            return Ty::Unknown;
        };
        let span = self.ast.span(n);
        let sym = op.as_str();
        if let Some(t) = self.poisoned_operator(op, &l, &r) {
            return t;
        }
        if matches!(op, Punct::Plus | Punct::Percent) {
            let string = |w: &Self, t: &Ty| matches!(w.tab.walk(t), Ty::Prim(Prim::String));
            // A chain after E0038 or E0042 says nothing more (SQ-3).
            if self.str_ops.contains(&ln) {
                self.str_ops.insert(n);
                return Ty::Prim(Prim::String);
            }
            if string(self, &l) || string(self, &r) {
                return self.string_operator(n, op);
            }
            // The right operand is read at the left's base type (DOC-SPEC
            // 12): `s + 1` at another module's opaque `s` is legal.
            let lb = match self.tab.shallow(&l) {
                t if self.env.refinement_base(&t).is_some() => self.env.root(&t),
                _ => l.clone(),
            };
            if !self.fits(&r, &lb) && !matches!(self.tab.walk(&l), Ty::Unknown) {
                let l = self.env.root(&self.tab.resolve(&l));
                // A std type or a `Char` with no `+` gets that one report,
                // not a second one for the other operand.
                let no_add = l == Ty::Prim(Prim::Char)
                    || matches!(l, Ty::Named(Def::Std(..), _))
                        && self.env.implements(&l, &Bound::bare(Def::Prelude("Add"))) == Tri::No;
                if !no_add && !self.fits(&r, &l) {
                    self.mismatch(rn, &l, &r);
                }
            }
        }
        // A std type's `-` and `*` take two operands of that type: the
        // other one is checked when the impl exists (decision SL-21).
        if let Some(iface) = match op {
            Punct::Minus => Some("Sub"),
            Punct::Star => Some("Mul"),
            _ => None,
        } {
            let lr = self.env.root(&self.tab.resolve(&l));
            if matches!(lr, Ty::Named(Def::Std(..), _))
                && self.env.implements(&lr, &Bound::bare(Def::Prelude(iface))) != Tri::No
                && !self.fits(&r, &lr)
            {
                self.mismatch(rn, &lr, &r);
            }
        }
        let l = self.env.root(&self.tab.resolve(&l));
        let r = self.env.root(&self.tab.resolve(&r));
        let t = match self.tab.shallow(&l) {
            Ty::Unknown => self.tab.shallow(&r),
            x => x,
        };
        // An operand with an error decides nothing of the other one, which
        // gets no E0210 (decision T-9d).
        for (a, b) in [(&l, &r), (&r, &l)] {
            if matches!(self.tab.walk(a), Ty::Unknown) {
                self.tab.free_vars(b, &mut self.quiet_vars);
            }
        }
        if matches!(
            op,
            Punct::Lt
                | Punct::Le
                | Punct::Gt
                | Punct::Ge
                | Punct::Plus
                | Punct::Minus
                | Punct::Star
        ) {
            self.facts.ops.insert(n, t.clone());
        }
        if matches!(op, Punct::Slash | Punct::Percent) {
            self.div_sites.push(n);
        }
        if matches!(op, Punct::Slash) {
            self.facts.arith.insert(n, t.clone());
        }
        if matches!(op, Punct::Plus | Punct::Minus | Punct::Star | Punct::Slash) {
            self.arith_sites.push(n);
        }
        // Both operands have one type, so a built-in one on either side
        // rules out a package impl.
        if matches!(
            op,
            Punct::Lt
                | Punct::Le
                | Punct::Gt
                | Punct::Ge
                | Punct::Plus
                | Punct::Minus
                | Punct::Star
        ) && !self.built_in(&l)
            && !self.built_in(&r)
        {
            let iface = match op {
                Punct::Plus => "Add",
                Punct::Minus => "Sub",
                Punct::Star => "Mul",
                _ => "Ord",
            };
            self.dispatch_site(span, &[iface], &t);
        }
        match op {
            Punct::AndAnd | Punct::OrOr => Ty::Prim(Prim::Bool),
            Punct::EqEq | Punct::NotEq => {
                self.data_operator(span, sym, &t);
                Ty::Prim(Prim::Bool)
            }
            Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => {
                // Built in for numbers, `String` and `Bytes`; through `Ord`
                // for package types and type parameters. No other built-in
                // type is ordered (decision T-23).
                // `through_iface` reports its own E0200.
                if matches!(
                    t,
                    Ty::Named(Def::Pkg { .. } | Def::Std(..), _) | Ty::Param(_)
                ) {
                    self.through_iface(span, sym, &t, "Ord");
                }
                if !ordered(&t) {
                    let tn = self.name_of(&t);
                    self.error(
                        "type-operator-not-defined",
                        span,
                        format!("`{sym}` is not defined for `{tn}`"),
                    );
                }
                Ty::Prim(Prim::Bool)
            }
            _ => {
                let iface = match op {
                    Punct::Plus => Some("Add"),
                    Punct::Minus => Some("Sub"),
                    Punct::Star => Some("Mul"),
                    _ => None,
                };
                let user = matches!(
                    t,
                    Ty::Named(Def::Pkg { .. } | Def::Std(..), _) | Ty::Param(_)
                );
                match (&t, iface) {
                    (Ty::Unknown | Ty::Var(_), _) => t,
                    _ if self.is_numeric(&t) => t,
                    (_, Some(i)) if user => {
                        if self.through_iface(span, sym, &t, i) {
                            t
                        } else {
                            Ty::Unknown
                        }
                    }
                    (Ty::Prim(Prim::Char), _) => {
                        self.char_arithmetic(n, sym, &[(ln, l), (rn, r)]);
                        Ty::Unknown
                    }
                    _ => {
                        let tn = self.name_of(&t);
                        self.error(
                            "type-operator-not-defined",
                            span,
                            format!("`{sym}` is not defined for `{tn}`"),
                        );
                        Ty::Unknown
                    }
                }
            }
        }
    }

    /// Whether operator `sym` is defined for package type or type
    /// parameter `t` through interface `iface` (decisions T-23, GN-2).
    /// Reports E0200 when it is not; `true` when the error is someone
    /// else's (an unresolved bound) or undecided.
    fn through_iface(&mut self, span: Span, sym: &str, t: &Ty, iface: &'static str) -> bool {
        if self.env.lost_param(t) {
            return true;
        }
        if self.env.implements(t, &Bound::bare(Def::Prelude(iface))) != Tri::No {
            return true;
        }
        let tn = self.name_of(t);
        if matches!(t, Ty::Named(Def::Std(..), _)) {
            // A std type's impls are its listing's; none can be added.
            self.error(
                "type-operator-not-defined",
                span,
                format!("`{sym}` is not defined for `{tn}`"),
            );
            return false;
        }
        let fix = match t {
            // An interface's `Self` takes no bound: a law sees only the
            // interface's own methods.
            _ if iface_self(t).is_some() => {
                "a law sees only its interface's methods on `Self`".to_string()
            }
            Ty::Param(_) => format!("add the bound `{tn}: {iface}`"),
            // A conditional `impl` whose bound fails: name the argument,
            // a refinement whose arithmetic is its base's included
            // (DOC-SPEC 6, 12).
            _ if let Some((arg, b)) = self.env.blocked_by(t, &Bound::bare(Def::Prelude(iface))) => {
                let an = self.name_of(&arg);
                let bn = self.env.show_ty(self.unit, &b.as_ty());
                if super::bounds::is_arithmetic(&b.iface)
                    && self.env.refinement_base(&arg).is_some()
                {
                    format!(
                        "its `impl {iface}` holds only where `{an}: {bn}`, and a refinement does not implement `{bn}`, only its base `{}` does",
                        self.name_of(&self.env.root(&arg))
                    )
                } else {
                    format!("its `impl {iface}` holds only where `{an}: {bn}`")
                }
            }
            _ if let Some(why) = self.env.iface_lacks(self.unit, t, iface) => why,
            _ => format!("it needs `impl {iface} for {tn}`"),
        };
        self.error(
            "type-operator-not-defined",
            span,
            format!("`{sym}` is not defined for `{tn}`: {fix}"),
        );
        false
    }

    /// E0250 at a law parameter's type `t`, written at node `n`, when no
    /// `Self` or interface argument makes it `Data` (DOC-SPEC 6 and 12,
    /// design 466): `Int` for each of them, then `is_data` is `No`. Not
    /// when that type already has a diagnostic of its own (`Test` in a
    /// shipped file, E0800; a name error; E0821): one root cause.
    fn law_param_data(&mut self, n: u32, t: &Ty) {
        let int = subst(t, &|_| Some(Ty::Prim(Prim::Int)), 0);
        if self.env.is_data(&int) != Tri::No {
            return;
        }
        let span = self.ast.span(n);
        if self
            .out
            .iter()
            .any(|d| span.start <= d.span.start && d.span.end <= span.end)
        {
            return;
        }
        let tn = self.name_of(t);
        let why = if self.env.second_class(&int) {
            format!("it is {}", capture::what(&int))
        } else {
            "it is or holds a function, a `Seq`, a resource or a handle".to_string()
        };
        self.error(
            "type-data-not-satisfied",
            span,
            format!(
                "a law's parameters are generated, so each must be `Data`, and `{tn}` is not: {why}"
            ),
        );
    }

    /// E0250 when `==` or `!=` compares values of a type that is not
    /// `Data` (spec section 4). An interface's `Self` is not reported here:
    /// its implementing types must be `Data` instead (decision GN-10).
    fn data_operator(&mut self, span: Span, sym: &str, t: &Ty) {
        // `Self` in a law, bare or inside: its implementing types must be
        // `Data` instead (decision GN-10).
        if iface_self(t).is_some() {
            let law = self
                .fns
                .iter()
                .rev()
                .map(|(n, _)| *n)
                .find(|&n| self.ast.kind(n) == Some(SyntaxKind::LawDecl));
            if let Some((_, _, l)) = self.laws.iter_mut().find(|(_, n, _)| Some(*n) == law) {
                l.self_eq = true;
            }
            return;
        }
        if self.env.lost_param(t) {
            return;
        }
        if self.env.is_data(t) != Tri::No {
            return;
        }
        let tn = self.name_of(t);
        let inner = first_param(t, 0)
            .filter(|p| self.env.is_data(&Ty::Param(p.clone())) == Tri::No)
            .map(|p| p.name.to_string());
        let why = match (t, inner) {
            (Ty::Param(_), _) => format!("add the bound `{tn}: Data`"),
            (_, Some(p)) => format!("`{p}` inside it is not: add the bound `{p}: Data`"),
            // A capability, a task or a value that holds a capability is
            // second-class (DOC-SPEC 8), not data.
            _ if self.env.second_class(t) => format!(
                "it is {}, which is second-class and has no equality",
                capture::what(t)
            ),
            _ => {
                "it is or holds a function, a `Seq`, a resource or a handle, which have no equality"
                    .to_string()
            }
        };
        self.error(
            "type-data-not-satisfied",
            span,
            format!("`{sym}` needs a `Data` type, and `{tn}` is not `Data`: {why}"),
        );
    }

    /// Whether the node being closed is an argument of a call whose own
    /// expected type is written and stores a second-class type, reported
    /// where it is written (decision FL-7).
    fn argument_of_written_call(&self) -> bool {
        let mut up = self.frames.iter().rev();
        let parent = up.next();
        let list = up.next();
        let call = up.next();
        parent.is_some_and(|f| matches!(f.kind, Some(SyntaxKind::Arg | SyntaxKind::ArgRest)))
            && list.is_some_and(|f| f.kind == Some(SyntaxKind::ArgList))
            && call.is_some_and(|f| {
                f.kind == Some(SyntaxKind::CallExpr)
                    && f.expect.as_ref().is_some_and(|e| self.reported(e))
            })
    }

    /// Whether the node being closed, of type `ty`, is a `String` left
    /// operand of `+` or `%`: the operator reports it as E0038 or E0042,
    /// so the numeric expectation it was handed is no second cause (TY-3).
    /// Only a direct operand: a parenthesized one (`(s) + 1`) keeps its
    /// E0200, and its operator then sees the expected type.
    fn string_left_operand(&self, ty: &Ty) -> bool {
        self.frames.last().is_some_and(|p| {
            p.kind == Some(SyntaxKind::BinExpr)
                && matches!(p.op, Some(Punct::Plus | Punct::Percent))
                && p.kids.is_empty()
        }) && matches!(self.tab.walk(ty), Ty::Prim(Prim::String))
    }

    /// E0038 or E0042 on a typed `String` operand, worded as the parser
    /// words the literal case; once per chain, at the operator.
    fn string_operator(&mut self, n: u32, op: Punct) -> Ty {
        {
            let at = self
                .ast
                .tokens(n)
                .find(|&t| self.ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(op)))
                .map(|t| self.ast.token_span(t))
                .unwrap_or_else(|| self.ast.span(n));
            let (code, message) = if op == Punct::Plus {
                (
                    "foreign-string-plus",
                    "`String` has no `+`: embed values with an `f` literal, as in `f\"{a}{b}\"`",
                )
            } else {
                (
                    "foreign-interpolation-syntax",
                    "there is no `%` formatting: embed values with an `f` literal, as in `f\"total: {n}\"`",
                )
            };
            self.error(code, at, message.into());
        }
        // The operator is the root cause: its value gets no E0910
        // (decision SQ-3).
        self.str_ops.insert(n);
        Ty::Prim(Prim::String)
    }

    /// Records each untyped `take x` of a function literal written as
    /// argument `a`, whose slot in the parameter's declared type `decl` is
    /// a type parameter judged at use; `pt` is that type instantiated.
    fn lambda_takes(&mut self, a: u32, decl: &Ty, pt: &Ty) {
        let (Ty::Fn(dps, _), Ty::Fn(ps, _)) = (decl, self.tab.shallow(pt)) else {
            return;
        };
        let Some(lambda) = self
            .ast
            .nodes(a)
            .find(|&c| self.ast.kind(c) == Some(SyntaxKind::Lambda))
        else {
            return;
        };
        let Some(list) = self.ast.node_of(lambda, SyntaxKind::LamParamList) else {
            return;
        };
        let lps: Vec<u32> = self.ast.nodes(list).collect();
        for ((lp, (m, d)), (_, t)) in lps.into_iter().zip(dps.iter()).zip(ps.iter()) {
            let untyped = !self
                .ast
                .nodes(lp)
                .any(|c| self.ast.kind(c).is_some_and(SyntaxKind::is_type));
            if *m == Mode::Take
                && untyped
                && self.ast.has_keyword(lp, Keyword::Take)
                && self.env.take_judged_at_use(d)
            {
                self.take_sites.push((lp, t.clone()));
            }
        }
    }

    /// E0210 at each function literal parameter with no type source
    /// (DOC-SPEC 5, "Closures"). When every call through the literal's
    /// `let` binding passes one settled type there, the fix writes it.
    fn report_untyped_lits(&mut self) {
        let lits = std::mem::take(&mut self.untyped_lits);
        if lits.is_empty() {
            return;
        }
        let tys: HashMap<u32, Ty> = self.node_tys.iter().cloned().collect();
        // A call that does not match (E0200) took the literal's expected
        // type with it: that is the root cause, reported already.
        let mismatched: Vec<Span> = self
            .out
            .iter()
            .filter(|d| agl_syntax::codes::TYPE_MISMATCH.contains(&d.code))
            .map(|d| d.span)
            .collect();
        for (p, lambda, i) in lits {
            let ls = self.ast.span(lambda);
            if mismatched
                .iter()
                .any(|m| m.start <= ls.start && ls.end <= m.end)
            {
                continue;
            }
            // A tuple-pattern parameter has no place for a type (DOC-SPEC
            // 3, `LamParam`): it is reported at the pattern, and the fix is
            // a named parameter taken apart in the body (#607).
            let tuple = self.ast.node_of(p, SyntaxKind::TuplePat);
            let (at, text) = match (tuple, self.ast.lower(p)) {
                (Some(tp), _) => {
                    let at = self.ast.span(tp);
                    (at, self.ast.one_line(at))
                }
                (None, Some(name)) => (self.ast.token_span(name), self.ast.text(name).to_string()),
                (None, None) => continue,
            };
            let mut seen: Option<Ty> = None;
            let mut one = true;
            for a in self.lit_args.get(&(lambda, i)).into_iter().flatten() {
                let v = self
                    .ast
                    .nodes(*a)
                    .find(|&k| !self.ast.kind(k).is_some_and(SyntaxKind::is_type));
                let mut t = v
                    .and_then(|v| tys.get(&v))
                    .map(|t| self.tab.settle(t))
                    .unwrap_or(Ty::Unknown);
                // A number literal argument takes its default type, as
                // `Int` or `Float` (decision T-4).
                if matches!(t, Ty::Unknown | Ty::Var(_))
                    && let Some(v) = v
                    && self.ast.kind(v) == Some(SyntaxKind::Literal)
                {
                    match self
                        .ast
                        .tokens(v)
                        .next()
                        .and_then(|k| self.ast.token(k))
                        .map(|k| k.kind)
                    {
                        Some(TokenKind::Int) => t = Ty::Prim(Prim::Int),
                        Some(TokenKind::Float) => t = Ty::Prim(Prim::Float),
                        _ => {}
                    }
                }
                let mut free = Vec::new();
                self.tab.free_vars(&t, &mut free);
                if !free.is_empty() || matches!(t, Ty::Unknown | Ty::Never) {
                    one = false;
                }
                match &seen {
                    Some(s) if *s != t => one = false,
                    _ => seen = Some(t),
                }
            }
            let fix = seen.as_ref().filter(|_| one).map(|t| self.name_of(t));
            let message = if let Some(tp) = tuple {
                // The calls' one type names the example only when it is a
                // tuple the pattern can take apart.
                let parts = self.ast.nodes(tp).count();
                let example = match &seen {
                    Some(Ty::Tuple(ts)) if one && ts.len() == parts => {
                        fix.as_deref().map(|tn| format!(", as in `pair: {tn}`"))
                    }
                    _ => None,
                }
                .unwrap_or_default();
                format!(
                    "cannot infer the type of `{text}`: a function literal's tuple-pattern parameter takes its type from the expected function type, and this one has none; name the parameter with its type{example}, and take it apart in the body"
                )
            } else {
                format!(
                    "cannot infer the type of `{text}`: a function literal's parameter takes its type from the expected function type or has it written out, and this one has neither; write it after the name, as in `{text}: Int`"
                )
            };
            let mut d = Diagnostic::error("closure-parameter-type-missing", at, message);
            if let Some(tn) = fix.filter(|_| tuple.is_none()) {
                d = d.with_fix(
                    format!("write its type `{tn}`"),
                    Applicability::Review,
                    vec![Edit {
                        span: Span::new(at.end as usize, at.end as usize),
                        replace: format!(": {tn}"),
                    }],
                );
            }
            self.out.push(d);
        }
    }

    /// `type-value-mismatch` at each constructor value whose settled type
    /// lends, at a `read` slot, a value that may hold a resource: it
    /// stores its argument, so it is `fn(take …)` (decision RS-27). One per
    /// value, whatever route gave it that type; none at a value whose type
    /// already has its own report. A constructor value first in a join
    /// whose later value does not fit it (a `take` function) has that
    /// mismatch as its one report: its type arguments are quiet.
    fn report_lending_ctor_values(&mut self) {
        let ctors: HashSet<u32> = self.ctor_values.iter().map(|(n, _)| *n).collect();
        let mut quieted = HashSet::new();
        for (later, first) in std::mem::take(&mut self.join_heads) {
            let c = self.tail_value(first);
            if !ctors.contains(&c) || !self.mismatched_at(later) {
                continue;
            }
            if let Some(t) = self.facts.value_tys.get(&c) {
                self.tab.free_vars(t, &mut self.quiet_vars);
            }
            quieted.insert(c);
        }
        for (n, name) in std::mem::take(&mut self.ctor_values) {
            if quieted.contains(&n) {
                continue;
            }
            let Some(t) = self.facts.value_tys.get(&n) else {
                continue;
            };
            let Ty::Fn(ps, ret) = self.tab.settle(t) else {
                continue;
            };
            let lends: Vec<bool> = (ps.iter())
                .map(|(m, p)| *m == Mode::Read && self.holds_or_may(p, true))
                .collect();
            if !lends.contains(&true) || self.mismatched_at(n) || self.inside_mismatch(n) {
                continue;
            }
            let taken = Ty::Fn(
                (ps.iter().zip(&lends))
                    .map(|((m, p), &l)| (if l { Mode::Take } else { *m }, p.clone()))
                    .collect(),
                ret.clone(),
            );
            let is = self.name_of(&taken);
            let lent = self.name_of(&Ty::Fn(ps, ret));
            self.error(
                "type-value-mismatch",
                self.ast.span(n),
                format!(
                    "`{name}` stores its argument, so as a value it takes it: it is `{is}`, not `{lent}`; write the parameter's type with `take`"
                ),
            );
        }
    }

    /// E0502 at each `take` in `take_sites` whose settled type holds no
    /// resource or task (spec section 5, Take row; decision MC-14). It has
    /// no fix: the parameter asks for the marker.
    fn report_take_sites(&mut self) {
        for (n, t) in std::mem::take(&mut self.take_sites) {
            let t = self.tab.settle(&t);
            let never = match &t {
                Ty::Param(p) => self.env.take_judged_at_use(&t) && self.never_resource(p),
                _ => false,
            };
            if !never && self.env.holds_resource(&t) != Tri::No {
                continue;
            }
            let Some(take) = self.ast.tokens(n).find(|&k| {
                self.ast
                    .token(k)
                    .is_some_and(|tok| tok.kind == TokenKind::Keyword(Keyword::Take))
            }) else {
                continue;
            };
            let tn = self.name_of(&t);
            let what = match self.ast.kind(n) {
                Some(SyntaxKind::LamParam) => self.ast.lower(n).map_or_else(
                    || "this parameter".to_string(),
                    |k| format!("`{}`", self.ast.text(k)),
                ),
                _ => "this argument".to_string(),
            };
            self.error(
                "resource-take-target-invalid",
                self.ast.token_span(take),
                format!(
                    "`{tn}` is not a resource type or a task, so {what} cannot be taken: the generic parameter that asks for `take` should be given a resource, or not take"
                ),
            );
        }
    }

    /// Whether type parameter `p` of a function never stands for a
    /// resource: its signature uses it outside every resource type's
    /// arguments, where a resource is E0422 at each call (DOC-SPEC 10,
    /// rule 6).
    fn never_resource(&self, p: &ParamId) -> bool {
        let Some(ast) = self.env.ast(p.unit) else {
            return false;
        };
        if ast.kind(p.owner) != Some(SyntaxKind::FnDecl) {
            return false;
        }
        let sig = self.env.sig(p.unit, p.owner, None);
        sig.params
            .iter()
            .map(|q| &q.ty)
            .chain(sig.receiver.as_ref().map(|(_, t)| t))
            .chain(std::iter::once(&sig.result))
            .any(|t| self.bare_use(t, p, 0))
    }

    /// Whether `t` holds `p` other than inside a resource type's arguments.
    fn bare_use(&self, t: &Ty, p: &ParamId, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match t {
            Ty::Param(q) => q == p,
            Ty::Named(d, _) if capture::resource_head(self.env, d) => false,
            Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
                a.iter().any(|x| self.bare_use(x, p, depth + 1))
            }
            Ty::Fn(ps, r) => {
                ps.iter().any(|(_, x)| self.bare_use(x, p, depth + 1))
                    || self.bare_use(r, p, depth + 1)
            }
            _ => false,
        }
    }

    /// E0610 when `task.locked`'s contents, or E0611 when `task.channel`'s
    /// message type, `t`, holds a function or a handle that could close a
    /// cycle of handles (spec section 10, "No cycles"). `node` is the
    /// callee: only the std functions are judged.
    fn report_cell_or_message(&mut self, node: u32, t: &Ty, span: Span) -> bool {
        let Some(fact) = self.facts.std.get(&node) else {
            return false;
        };
        if fact.method || fact.owner != "task" {
            return false;
        }
        let tn = self.name_of(t);
        // A type parameter without `Data` might be either (decision TK-24).
        let holds = if has_param(t, 0) {
            format!("`{tn}`, which has a type parameter without `Data`, so it may hold")
        } else {
            format!("`{tn}`, which is or holds")
        };
        let (code, message) = match fact.name.as_str() {
            "locked" if self.env.unlockable(t) == Tri::Yes => (
                "task-locked-contents-invalid",
                format!(
                    "the contents of a `Locked` would be {holds} a function or a handle: a cell holds plain data, so that handles cannot form a cycle"
                ),
            ),
            "channel" if self.env.unsendable(t) == Tri::Yes => (
                "task-message-type-invalid",
                format!(
                    "the message type would be {holds} a function or a `Receiver`: a message is plain data or a `Sender`, so that handles cannot form a cycle"
                ),
            ),
            _ => return false,
        };
        self.error(code, span, message);
        true
    }

    /// A string literal: `sql.Statement` when one is expected and it is
    /// plain (decision T-17), `String` otherwise.
    fn string_lit(&mut self, n: u32, expect: &Expect) -> Ty {
        let plain = matches!(self.ast.str_form(n), Some(StrForm::Plain | StrForm::Block));
        if plain
            && let Expect::Ty(e) = expect
            && is_statement(&self.tab.shallow(e))
        {
            self.statements.insert(n);
            return statement();
        }
        Ty::Prim(Prim::String)
    }

    /// E0240 (E0250 for `Data`, decision GN-3; E0253 for `Json`) for each inferred type
    /// argument that fails its parameter's bounds; once per (callee,
    /// parameter). An argument still undecided says nothing (GN-12).
    fn check_bound_uses(&mut self) {
        let uses = std::mem::take(&mut self.bound_uses);
        let mut seen: HashSet<(Span, ParamId)> = HashSet::new();
        // The types built by a call through an `impl` whose bound failed
        // (`stream.Reader.over(take 5)`), with that bound: a method called
        // on such a value fails the same bound for the same cause (decision
        // SL-D2). Another bound failing there is a cause of its own.
        let mut failed: HashSet<(Ty, Ty)> = HashSet::new();
        let [reported, given] = self.impl_params_to_ifaces(&uses);
        let stored = self.capability_uses(&uses);
        let mut excused: Vec<(u32, Vec<Ty>)> = Vec::new();
        for u in &uses {
            let BoundUse {
                var,
                param: p,
                wrapped,
                of,
            } = u;
            let GenericUse {
                node,
                span,
                callee,
                vars,
                recv,
                on,
                built,
                ..
            } = &**of;
            let (node, span) = (*node, *span);
            if seen.contains(&(span, p.clone())) || reported.contains(&(span, p.clone())) {
                continue;
            }
            let Some(t) = self.settled_use(var) else {
                continue;
            };
            let owner_kind = self.owner_kind(p);
            if self.report_cell_or_message(node, &t, span) {
                seen.insert((span, p.clone()));
                continue;
            }
            if self.handle_made(node, &t) {
                continue;
            }
            let built_ty = built.as_ref().map(|b| self.tab.resolve(b));
            // The capability is the one mistake, here or where it came
            // from: no bound is judged on it.
            let done = if self.env.second_class(&t) {
                if stored.contains(&(node, p.clone())) {
                    self.type_arg_second_class(&t, callee, p, span);
                }
                true
            } else {
                self.type_arg_held(
                    var,
                    &t,
                    (owner_kind, recv.is_some(), *wrapped),
                    callee,
                    p,
                    span,
                    built_ty.as_ref(),
                )
            };
            if done {
                seen.insert((span, p.clone()));
                self.targ_reported.entry(node).or_default().push(p.clone());
                continue;
            }
            let who = match owner_kind {
                Some(SyntaxKind::Owner) => {
                    let member = callee.rsplit('.').next().unwrap_or(callee);
                    let ty = match on {
                        Some(t) => self.name_of(t),
                        None => {
                            let own: Vec<&str> = vars
                                .iter()
                                .filter(|(q, _)| (q.unit, q.owner) == (p.unit, p.owner))
                                .map(|(q, _)| &*q.name)
                                .collect();
                            let head = callee.rsplit_once('.').map_or("", |(h, _)| h);
                            format!("{head}<{}>", own.join(", "))
                        }
                    };
                    format!("`{ty}.{member}` needs of `{}`", p.name)
                }
                _ => format!("`{callee}`'s parameter `{}` needs", p.name),
            };
            let map = |q: &ParamId| {
                vars.iter()
                    .find(|(x, _)| x == q)
                    .map(|(_, v)| self.tab.resolve(v))
            };
            for b in self.env.bounds(p) {
                // A bound naming a parameter given a resource has that E0422.
                let poisoned = b.args.iter().any(|a| {
                    super::ty::find_param(a, 0, &|q| given.contains(&(span, q.clone()))).is_some()
                });
                if poisoned {
                    continue;
                }
                let b = b.subst(&map);
                if self.env.implements_in(&t, &b, self.unit) == Tri::No {
                    seen.insert((span, p.clone()));
                    if self.poisoned_use(var, &t, &b) {
                        excused.extend(self.excused_met(var, built.as_ref()).map(|m| (node, m)));
                        continue;
                    }
                    if owner_kind == Some(SyntaxKind::Owner) {
                        let key = |r: &Ty| (self.tab.resolve(r), b.as_ty());
                        if recv.as_ref().is_some_and(|r| failed.contains(&key(r))) {
                            break;
                        }
                        if let Some(r) = built {
                            failed.insert(key(r));
                        }
                    }
                    let d = super::kinds::unmet(self.env, self.unit, span, &t, &b, &who);
                    self.out.push(d);
                    // The E0240 is the root cause: no E0210 for what the
                    // bound's arguments leave open (decision T-9d).
                    for a in &b.args {
                        self.tab.free_vars(a, &mut self.quiet_vars);
                    }
                    break;
                }
            }
        }
        self.excused_calls.extend(excused);
    }

    /// The kind of node that declares type parameter `p`, a std listing's
    /// included.
    fn owner_kind(&self, p: &ParamId) -> Option<SyntaxKind> {
        if self.env.std.is_owner_param(p) {
            Some(SyntaxKind::Owner)
        } else {
            self.env.ast(p.unit).and_then(|a| a.kind(p.owner))
        }
    }

    /// Whether type variable `var`, settled at `t`, fails bound `b` only
    /// because of a set-aside operator `impl` (decision OP-R2).
    fn poisoned_use(&self, var: &Ty, t: &Ty, b: &Bound) -> bool {
        let Ty::Var(x) = var else { return false };
        let Some(met) = self.var_args.get(x) else {
            return false;
        };
        let met: Vec<Ty> = met.iter().map(|a| self.tab.resolve(a)).collect();
        self.env.poisoned_args(&met, t, &b.iface)
    }

    /// For a call whose bound use of `var` was excused and which returns
    /// `var` itself (`built`): the refinements its arguments had, which
    /// its result is read at, the set-aside impl being the root cause
    /// (decision OP-R2c).
    fn excused_met(&self, var: &Ty, built: Option<&Ty>) -> Option<Vec<Ty>> {
        let Ty::Var(x) = var else { return None };
        if built != Some(var) {
            return None;
        }
        let met: Vec<Ty> = self
            .var_args
            .get(x)?
            .iter()
            .map(|a| self.tab.resolve(a))
            .filter(|a| !matches!(a, Ty::Never | Ty::Unknown | Ty::Var(_)))
            .collect();
        (!met.is_empty()).then_some(met)
    }

    /// The settled type a bound use's variable stands for, when it is
    /// judged at all: decided, and not a parameter lost to an error.
    fn settled_use(&self, var: &Ty) -> Option<Ty> {
        let t = self.tab.resolve(var);
        let mut free = Vec::new();
        self.tab.free_vars(&t, &mut free);
        (free.is_empty() && !self.env.lost_param(&t)).then_some(t)
    }

    /// E0422 at each call of a method whose owner's parameter, given to an
    /// interface, takes a resource (decision GN-27b), once per call.
    /// Returns the (call, parameter) pairs reported, and of those the ones
    /// given a resource: a bound naming one that then fails gives no
    /// E0240. A parameter that only may stand for a resource keeps its
    /// bounds' E0240: they fail whatever it stands for.
    fn impl_params_to_ifaces(&mut self, uses: &[BoundUse]) -> [HashSet<(Span, ParamId)>; 2] {
        let mut reported: HashSet<(Span, ParamId)> = HashSet::new();
        let mut given: HashSet<(Span, ParamId)> = HashSet::new();
        let mut calls: HashSet<Span> = HashSet::new();
        for u in uses {
            if calls.contains(&u.of.span) || self.owner_kind(&u.param) != Some(SyntaxKind::Owner) {
                continue;
            }
            let Some(t) = self.settled_use(&u.var) else {
                continue;
            };
            let params: Vec<ParamId> = u.of.vars.iter().map(|(q, _)| q.clone()).collect();
            let span = u.of.span;
            if let Some(resource) = self.impl_param_resource(&u.param, &t, &params, span) {
                calls.insert(span);
                reported.insert((span, u.param.clone()));
                if resource {
                    given.insert((span, u.param.clone()));
                }
            }
        }
        [reported, given]
    }

    /// Records that node `n` names std member `name` of `owner`.
    pub(super) fn std_fact(&mut self, n: u32, owner: &'static str, name: &str) {
        self.result_ok(n, owner, name);
        self.facts.std.insert(
            n,
            StdFact {
                owner,
                name: name.to_string(),
                constant: false,
                method: false,
                built: self.env.std.built(owner, name),
            },
        );
    }

    /// E0240 when `{e}` in an `f` literal has a type that does not
    /// implement `Show` (spec section 1; decision GN-8).
    fn interp_show(&mut self, e: u32, t: &Ty) {
        self.placeholders.push((e, t.clone()));
        self.dispatch_site(self.ast.span(e), &["Show"], t);
        let t = self.tab.resolve(t);
        // A type that stores a second-class one (`Box<Io>`) has its E0440
        // where it is written: that is the root cause.
        if self.env.lost_param(&t) || self.stores(&t) {
            return;
        }
        let show = Bound::bare(Def::Prelude("Show"));
        if self.env.implements(&t, &show) != Tri::No {
            return;
        }
        let tn = self.name_of(&t);
        // A union names its first member without `Show` (decision UN-11).
        if let Ty::Union(ms) = &t
            && let Some(m) = ms.iter().find(|m| self.env.implements(m, &show) == Tri::No)
        {
            let mn = self.name_of(m);
            self.error(
                "type-bound-not-satisfied",
                self.ast.span(e),
                format!("`{mn}` does not implement `Show`, so `{{…}}` cannot embed a `{tn}` holding it: write `impl Show for {mn}`, or `match` on the union"),
            );
            return;
        }
        let mut fixes = Vec::new();
        let fix = match &t {
            _ if iface_self(&t).is_some() => {
                "a law sees only its interface's methods on `Self`".to_string()
            }
            Ty::Param(_) => format!("add the bound `{tn}: Show`"),
            // A `Seq` is not `Data`: its items are, once collected.
            Ty::Named(Def::Prelude("Seq"), args) => {
                let src = self.placeholder_text(e);
                let text = match self.ast.kind(e) {
                    Some(
                        SyntaxKind::NameExpr
                        | SyntaxKind::CallExpr
                        | SyntaxKind::FieldExpr
                        | SyntaxKind::ParenExpr
                        | SyntaxKind::TryExpr
                        | SyntaxKind::TodoExpr,
                    ) => format!("{src}.to_list()"),
                    _ => format!("({src}).to_list()"),
                };
                let list = Ty::Named(Def::Prelude("List"), args.clone());
                fixes.extend(self.debug_wrap(e, &list, &text));
                format!("write `{{string.debug({text})}}`, with `import std.string`")
            }
            // A refinement of a container counts as its base.
            _ if super::bounds::debug_only(&self.env.root(&t)) => {
                let text = self.placeholder_text(e).to_string();
                fixes.extend(self.debug_wrap(e, &t, &text));
                format!("write `{{string.debug({text})}}`, with `import std.string`")
            }
            _ if let Some((arg, b)) = self.env.blocked_by(&t, &show) => {
                let an = self.name_of(&arg);
                let bn = self.env.show_ty(self.unit, &b.as_ty());
                format!("its `impl Show` holds only where `{an}: {bn}`")
            }
            _ if let Some(why) = self.env.iface_lacks(self.unit, &t, "Show") => why,
            Ty::Named(Def::Pkg { .. }, _) => {
                format!("write `impl Show for {tn}`, or embed a field that has it")
            }
            _ => "embed a value that has it".to_string(),
        };
        let mut d = Diagnostic::error(
            "type-bound-not-satisfied",
            self.ast.span(e),
            format!("`{tn}` does not implement `Show`, so `{{…}}` cannot embed it: {fix}"),
        );
        d.fixes = fixes;
        self.out.push(d);
    }

    /// The source text of placeholder `e`.
    fn placeholder_text(&self, e: u32) -> &str {
        let span = self.ast.span(e);
        self.ast
            .src
            .get(span.start as usize..span.end as usize)
            .unwrap_or("…")
    }

    /// E0240's safe fix for a placeholder of type `t` whose text is
    /// `string.debug`'s: `text` (the placeholder, collected when a `Seq`)
    /// wrapped in `string.debug`, with `import std.string` added when the
    /// file has none (decision GN-31). None where the call would not check
    /// as written: `t` not known to be `Data`, `string` bound to anything
    /// but `std.string` in the file, or a local named `string` visible at
    /// the placeholder.
    fn debug_wrap(&self, e: u32, t: &Ty, text: &str) -> Option<Fix> {
        let data = Bound::bare(Def::Prelude("Data"));
        if self.env.implements(t, &data) != Tri::Yes {
            return None;
        }
        let span = self.ast.span(e);
        if self.res.local_visible("string", span.start) {
            return None;
        }
        let imports = self.env.imports.get(self.unit)?;
        let table = self.env.table(self.module)?;
        if table.lower.contains_key("string") {
            return None;
        }
        let mut edits = vec![Edit {
            span,
            replace: format!("string.debug({text})"),
        }];
        let mut title = "wrap it in `string.debug`".to_string();
        match imports
            .by_name
            .get("string")
            .and_then(|&i| imports.list.get(i))
        {
            // The import as it stands, so a fix that would drop it as
            // unused overlaps this one and waits a pass.
            Some(imp) if imp.path == "std.string" => {
                let at = imp.span.start as usize..imp.span.end as usize;
                edits.push(Edit {
                    span: imp.span,
                    replace: self.ast.src.get(at)?.to_string(),
                });
            }
            Some(_) => return None,
            // An import of `std.string` that binds another name, or none.
            None if imports.list.iter().any(|imp| imp.path == "std.string") => return None,
            None => {
                edits.extend(crate::scope::import_edits(
                    &self.ast,
                    imports,
                    "std.string",
                    None,
                ));
                title.push_str(" and import `std.string`");
            }
        }
        Some(Fix {
            title,
            applicability: Applicability::Safe,
            edits,
        })
    }

    /// Whether an E0200 already covers node `n`: an enclosing mismatch is
    /// the root cause.
    fn inside_mismatch(&self, n: u32) -> bool {
        let span = self.ast.span(n);
        self.diag_ix.borrow_mut().e0200_over(self.out, span)
    }

    /// Whether an E0197 is out at `span`.
    fn e0197_at(&self, span: Span) -> bool {
        self.diag_ix.borrow_mut().e0197_at(self.out, span)
    }

    /// Whether the expression being typed is an operator operand, looking
    /// through the nodes that pass an expectation down (decision SQ-5).
    fn operand(&self) -> bool {
        let passes = |k| {
            matches!(
                k,
                SyntaxKind::ParenExpr
                    | SyntaxKind::Block
                    | SyntaxKind::ExprStmt
                    | SyntaxKind::IfExpr
                    | SyntaxKind::MatchArm
                    | SyntaxKind::MatchExpr
            )
        };
        self.frames
            .iter()
            .rev()
            .filter_map(|f| f.kind)
            .find(|&k| !passes(k))
            == Some(SyntaxKind::BinExpr)
    }

    /// E0910 for a value of an unmodelled std member where a
    /// `sql.Statement` is expected, as `sql.raw(…)` (decision SL-20): no
    /// std function is known to return a statement, and a statement is a
    /// plain literal or a value already typed `Statement`.
    fn unknown_statement(&mut self, n: u32, expected: &Ty, found: &Ty) -> bool {
        if !matches!(self.tab.walk(found), Ty::Unknown)
            || !is_statement(&self.tab.shallow(expected))
            || self.operand()
            || !self.std_origin_of(n)
        {
            return false;
        }
        // A member already reported in the callee (`sql.Statement(name)`,
        // E0197) is the root cause; an error in an argument is another one.
        let at = self.ast.span(n);
        let callee = match self.ast.kind(n) {
            Some(SyntaxKind::CallExpr) => self.ast.nodes(n).next().map(|c| self.ast.span(c)),
            _ => None,
        }
        .unwrap_or(at);
        if self
            .out
            .iter()
            .any(|d| d.span.start >= callee.start && d.span.end <= callee.end)
        {
            return true;
        }
        self.error(
            "type-sql-statement-invalid",
            at,
            "a SQL statement must be a plain literal written where the statement is expected; \
             this value comes from a standard library member the checker does not know to \
             return a `sql.Statement`"
                .into(),
        );
        true
    }

    /// E0910 for a `String` where a `sql.Statement` is expected; says
    /// whether the mismatch is settled (design 014). A `+` or `%` that has
    /// E0038 or E0042 is settled with nothing more (decision SQ-3).
    fn sql_mismatch(&mut self, n: u32, expected: &Ty, found: &Ty) -> bool {
        if !is_statement(&self.tab.shallow(expected))
            || !matches!(self.tab.walk(found), Ty::Prim(Prim::String))
        {
            return false;
        }
        if self.str_ops.contains(&n) {
            return true;
        }
        let f_lit = self.ast.kind(n) == Some(SyntaxKind::StringLit)
            && matches!(self.ast.str_form(n), Some(StrForm::F | StrForm::FBlock));
        let message = if f_lit {
            "a SQL statement must be a plain literal: an `f` literal would put values into the \
             SQL text; write the values as parameters"
        } else {
            "a SQL statement must be a plain literal written where the statement is expected, \
             not a `String` value; write the SQL in place and pass values as parameters, or give \
             a name bound to a literal the type, as `let q: sql.Statement = \"…\"`"
        };
        self.error(
            "type-sql-statement-invalid",
            self.ast.span(n),
            message.into(),
        );
        true
    }

    // ---- `?` ----

    fn try_type(&mut self, n: u32, t: Ty) -> Ty {
        if let Some((_, FnCx::Closure { has_try, .. })) = self.fns.last_mut() {
            *has_try = true;
        }
        let span = self.ast.span(n);
        let t = self.tab.resolve(&t);
        let (kind, inner) = match self.tab.shallow(&t) {
            Ty::Named(Def::Prelude("Option"), a) => {
                ("Option", a.first().cloned().unwrap_or(Ty::Unknown))
            }
            Ty::Named(Def::Prelude("Result"), a) => {
                ("Result", a.first().cloned().unwrap_or(Ty::Unknown))
            }
            Ty::Unknown | Ty::Var(_) => ("", Ty::Unknown),
            Ty::Never => return Ty::Never,
            other => {
                let tn = self.name_of(&other);
                self.error(
                    "call-propagate-operand-invalid",
                    span,
                    format!("`?` takes an `Option` or a `Result`, not a `{tn}`"),
                );
                return Ty::Unknown;
            }
        };
        let ctx = self.fns.last().map(|(_, c)| match c {
            FnCx::Fn(r) => Some(r.clone()),
            FnCx::Closure { result, .. } => Some(result.clone()),
            FnCx::Bench => None,
            FnCx::Other => Some(Ty::Never),
        });
        let Some(ctx) = ctx else { return inner };
        let Some(r) = ctx else { return inner };
        if let Some((
            _,
            FnCx::Closure {
                inferred: true,
                sites,
                ..
            },
        )) = self.fns.last_mut()
        {
            if !kind.is_empty() {
                sites.push((span, t.clone()));
            }
            return inner;
        }
        let r = self.tab.resolve(&r);
        // A closure whose result a generic call leaves open (`g.spawn(fn(t)
        // { … })`), or leaves with an open error set (`io.group(fn(g) {
        // … })`), keeps every site for its end, as an inferred one does
        // (IMP-11, #692, #785): the first `?` must not pin it.
        let open = matches!(self.tab.shallow(&r), Ty::Var(_))
            || (kind == "Result" && self.open_error_set(&r));
        if open
            && !kind.is_empty()
            && let Some((_, FnCx::Closure { sites, .. })) = self.fns.last_mut()
        {
            sites.push((span, t.clone()));
            return inner;
        }
        if self.check_site(span, &t, &r) {
            inner
        } else {
            Ty::Unknown
        }
    }

    /// What a `?` operand `t` is: `"Option"`, `"Result"` with its error,
    /// or `""` for anything else.
    fn site_kind(&self, t: &Ty) -> (&'static str, Option<Ty>) {
        match self.tab.shallow(t) {
            Ty::Named(Def::Prelude("Option"), _) => ("Option", None),
            Ty::Named(Def::Prelude("Result"), a) => {
                ("Result", Some(a.get(1).cloned().unwrap_or(Ty::Unknown)))
            }
            _ => ("", None),
        }
    }

    /// Checks a `?` site on `t` against the result `r` of the function it
    /// returns from (DOC-SPEC 7, Propagation). False when the kinds differ.
    fn check_site(&mut self, span: Span, t: &Ty, r: &Ty) -> bool {
        let (kind, err) = self.site_kind(t);
        let rk = match self.tab.shallow(r) {
            Ty::Named(Def::Prelude("Option"), _) => "Option",
            Ty::Named(Def::Prelude("Result"), _) => "Result",
            Ty::Unknown | Ty::Var(_) => return true,
            Ty::Never => {
                self.error(
                    "call-propagate-context-invalid",
                    span,
                    "`?` is allowed only in a function, a closure or a test".into(),
                );
                return false;
            }
            _ => "",
        };
        if kind.is_empty() {
            if rk.is_empty() {
                let rn = self.name_of(r);
                self.error(
                    "call-propagate-result-mismatch",
                    span,
                    format!("`?` needs a function that returns an `Option` or a `Result`; this one returns `{rn}`"),
                );
            }
            return true;
        }
        if kind != rk {
            let rn = self.name_of(r);
            let what = if kind == "Option" {
                "an `Option`"
            } else {
                "a `Result`"
            };
            self.error(
                "call-propagate-result-mismatch",
                span,
                format!(
                    "`?` on {what} needs a function that returns {what}; this one returns `{rn}`"
                ),
            );
            return false;
        }
        if let (Some(e), Ty::Named(_, ra)) = (err, self.tab.shallow(r)) {
            let fe = ra.get(1).cloned().unwrap_or(Ty::Unknown);
            self.propagated_error_fits(span, &e, &fe);
        }
        true
    }

    /// The members of `e` that fit no member of `set`.
    fn missing_members(&mut self, e: &Ty, set: &Ty) -> Vec<String> {
        let e = self.tab.resolve(e);
        let set = self.tab.resolve(set);
        if matches!(self.tab.shallow(&set), Ty::Var(_)) {
            self.try_unify(&e, &set);
            return Vec::new();
        }
        let mut out = Vec::new();
        for m in e.members() {
            if matches!(m, Ty::Unknown | Ty::Var(_) | Ty::Never) {
                continue;
            }
            let ok = self.member_fit(&m, &set.members());
            if !ok {
                out.push(self.name_of(&m));
            }
        }
        out
    }

    /// Settles an inferred closure result from its `?` sites (IMP-11):
    /// all `Option`, or all `Result` with the error set widened by every
    /// site's errors. With no `?` at all, a result left open by a `Never`
    /// `body` waits in `never_results` to default to `()` (EL-3). Returns
    /// the closure's result type.
    fn finish_closure(&mut self, n: u32, body: Option<&Ty>) -> Option<Ty> {
        let Some((
            owner,
            FnCx::Closure {
                result,
                inferred,
                sites,
                has_try,
            },
        )) = self.fns.last().map(|(o, c)| (*o, c))
        else {
            return None;
        };
        if owner != n {
            return None;
        }
        let (inferred, has_try) = (*inferred, *has_try);
        let result = result.clone();
        let sites = sites.clone();
        let never = body.is_some_and(|b| matches!(self.tab.shallow(b), Ty::Never));
        if never
            && let open @ Ty::Var(_) = self.tab.shallow(&result)
            && self
                .never_calls
                .iter()
                .any(|v| self.tab.shallow(&Ty::Var(*v)) == open)
        {
            self.try_unify(&Ty::Never, &result);
        }
        if sites.is_empty() {
            // The result is open whether inferred or expected from a
            // generic call (`g.spawn(fn(t) { for {} })`); an argument after
            // the closure may still decide it (`pick(fn() { for {} }, 5)`).
            // A `?` could return an error through `()`: no default then.
            if let (true, false, Ty::Var(v)) = (never, has_try, self.tab.shallow(&result)) {
                self.never_results.push(v);
            }
            return None;
        }
        // An expected result the closure decided (its value, a `return`)
        // checks the sites kept while it was open; one still open is
        // settled from them as an inferred one is (#692).
        if !inferred && !matches!(self.tab.shallow(&self.tab.resolve(&result)), Ty::Var(_)) {
            self.settle_expected(&result, &sites);
            return None;
        }
        let opt = |w: &Self, t: &Ty| matches!(w.tab.walk(t), Ty::Named(Def::Prelude("Option"), _));
        let first_opt = sites.first().is_some_and(|(_, t)| opt(self, t));
        if let Some((span, _)) = sites.iter().find(|(_, t)| opt(self, t) != first_opt) {
            self.error(
                "call-propagate-result-mismatch",
                *span,
                "this closure uses `?` on both an `Option` and a `Result`; they do not mix".into(),
            );
            return None;
        }
        let first_span = sites.first().map(|(s, _)| *s).unwrap_or_default();
        let r = self.tab.resolve(&result);
        if first_opt {
            let target = Ty::prelude("Option", vec![self.tab.fresh(Origin::Param)]);
            if !self.try_unify(&r, &target) {
                self.closure_not_either(first_span, &r);
            }
            return Some(self.tab.resolve(&result));
        }
        let mut errs: Vec<(Span, Ty)> = Vec::new();
        for (span, t) in &sites {
            if let Ty::Named(_, a) = self.tab.walk(t) {
                let e = self.tab.resolve(&a.get(1).cloned().unwrap_or(Ty::Unknown));
                errs.push((*span, e));
            }
        }
        match self.tab.shallow(&r) {
            Ty::Var(_) => {
                let set = self.joined_errors(&errs);
                let target = Ty::prelude("Result", vec![self.tab.fresh(Origin::Param), set]);
                self.try_unify(&r, &target);
                Some(self.tab.resolve(&result))
            }
            Ty::Named(Def::Prelude("Result"), a) => {
                let ok = a.first().cloned().unwrap_or(Ty::Unknown);
                let body = self.tab.resolve(&a.get(1).cloned().unwrap_or(Ty::Unknown));
                if let Ty::Var(v) = self.tab.walk(&body).clone() {
                    let set = self.joined_errors(&errs);
                    self.tab.bind(v, set);
                    return Some(self.tab.resolve(&result));
                }
                errs.push((first_span, body));
                Some(Ty::prelude("Result", vec![ok, self.joined_errors(&errs)]))
            }
            _ => {
                self.closure_not_either(first_span, &r);
                None
            }
        }
    }

    /// Whether `r` is a `Result` whose error set is still an open variable.
    fn open_error_set(&self, r: &Ty) -> bool {
        match self.tab.shallow(r) {
            Ty::Named(Def::Prelude("Result"), a) => a
                .get(1)
                .is_some_and(|e| matches!(self.tab.shallow(e), Ty::Var(_))),
            _ => false,
        }
    }

    /// Checks the `?` sites kept for a closure's expected result `result`,
    /// now decided (T-30): its error set, if still open, becomes the union
    /// of the `Result` sites' errors (T-29); otherwise each site is checked
    /// against it (T-10). A `Never` result (`return stop()`) can return no
    /// error, so each site is a mismatch.
    fn settle_expected(&mut self, result: &Ty, sites: &[(Span, Ty)]) {
        let r = self.tab.resolve(result);
        if matches!(self.tab.shallow(&r), Ty::Never) {
            for (span, _) in sites {
                self.closure_not_either(*span, &r);
            }
            return;
        }
        let set = match self.tab.shallow(&r) {
            Ty::Named(Def::Prelude("Result"), a) => a.get(1).map(|e| self.tab.resolve(e)),
            _ => None,
        };
        let Some(Ty::Var(v)) = set.as_ref().map(|e| self.tab.shallow(e)) else {
            for (span, t) in sites {
                self.check_site(*span, t, &r);
            }
            return;
        };
        let mut errs = Vec::new();
        for (span, t) in sites {
            match self.site_kind(t) {
                ("Result", Some(e)) => errs.push((*span, self.tab.resolve(&e))),
                _ => {
                    self.check_site(*span, t, &r);
                }
            }
        }
        let set = self.joined_errors(&errs);
        self.tab.bind(v, set);
    }

    /// Reports the members of a `?` site's error `e` that the error set
    /// `set` does not include.
    fn propagated_error_fits(&mut self, span: Span, e: &Ty, set: &Ty) {
        let missing = self.missing_members(e, set);
        if !missing.is_empty() {
            let fen = self.name_of(set);
            self.error(
                "call-propagate-error-mismatch",
                span,
                format!(
                    "`?` can return {}, which this function's error set `{fen}` does not include",
                    super::ty::join_names(&missing)
                ),
            );
        }
    }

    fn closure_not_either(&mut self, span: Span, r: &Ty) {
        let rn = self.name_of(r);
        self.error(
            "call-propagate-result-mismatch",
            span,
            format!("`?` needs the closure to return an `Option` or a `Result`; it returns `{rn}`"),
        );
    }

    // ---- bindings ----

    /// Whether every variable of `free` was left open by a call that has
    /// its diagnostic already (SL-12), or by an argument with an error
    /// (DI-5b): `id(nope)` gives the E0199 alone (SH-11).
    fn quiet(&self, free: &[u32]) -> bool {
        self.quiet_among(free, &[&self.quiet_vars, &self.err_fed, &self.call_quiet])
    }

    /// Whether every variable of `free` resolves to what a variable of
    /// one of `sets` resolves to.
    fn quiet_among(&self, free: &[u32], sets: &[&[u32]]) -> bool {
        if free.is_empty() {
            return true;
        }
        let root = |v: u32| self.tab.resolve(&Ty::Var(v));
        let roots: HashSet<Ty> = sets
            .iter()
            .flat_map(|s| s.iter())
            .map(|&q| root(q))
            .collect();
        free.iter().all(|&v| roots.contains(&root(v)))
    }

    fn binding(&mut self, f: &Frame) {
        self.default_lits_in(f.lits_at, self.ast.span(f.node));
        let value = f.kids.last().map(|(_, t)| t.clone()).unwrap_or(Ty::Unknown);
        let value_node = f.kids.last().map(|(n, _)| *n);
        // A `let` of one name gives the value away (FL-14, ruling #116).
        if f.kind == Some(SyntaxKind::LetStmt)
            && let (Some(p), Some(v)) = (f.pattern, value_node)
            && self.ast.kind(p) == Some(SyntaxKind::BindPat)
        {
            self.implicit_give(v, &value);
        }
        let ty = match &f.ann {
            Some(a) => a.clone(),
            None => self.tab.resolve(&value),
        };
        let target = match f.kind {
            Some(SyntaxKind::VarStmt) => Some(f.node),
            _ => f.pattern,
        };
        if f.kind == Some(SyntaxKind::VarStmt) {
            self.var_second_class(f.node, &ty);
        }
        if f.ann.is_none() {
            let mut free = Vec::new();
            self.tab.free_vars(&ty, &mut free);
            // The binding decides its type here: a `Never` closure result
            // still open is `()` (EL-3).
            if !free.is_empty() && self.default_never_results(Some(&free)) {
                free.retain(|&v| matches!(self.tab.shallow(&Ty::Var(v)), Ty::Var(_)));
            }
            if !free.is_empty() && self.quiet(&free) {
                for v in free {
                    self.tab.bind(v, Ty::Unknown);
                }
            } else if !free.is_empty() {
                let span = target.map(|t| self.ast.span(t)).unwrap_or_default();
                let span = match f.kind {
                    Some(SyntaxKind::VarStmt) => self
                        .ast
                        .lower(f.node)
                        .map(|t| self.ast.token_span(t))
                        .unwrap_or(span),
                    _ => span,
                };
                let tn = self.name_of(&ty);
                self.error(
                    "type-annotation-missing",
                    span,
                    format!(
                        "cannot infer the type of this binding: `{tn}` is not decided by its value; annotate it, as in `let xs: List<Int> = []`"
                    ),
                );
                for v in free {
                    self.tab.bind(v, Ty::Unknown);
                }
            }
        }
        let settled = self.tab.settle(&ty);
        if let Some(v) = value_node {
            self.values.insert(v, settled.clone());
        }
        if f.kind == Some(SyntaxKind::LetStmt)
            && let Some(p) = f.pattern
            && self.ast.kind(p) == Some(SyntaxKind::WildcardPat)
        {
            self.lin.let_wilds.insert(p);
            if let Some(v) = value_node {
                self.discarded_error(f.node, v);
            }
        }
        if f.kind == Some(SyntaxKind::LetStmt)
            && let Some(p) = f.pattern
            && self.ast.kind(p) == Some(SyntaxKind::WildcardPat)
            && self.env.risky(&settled) == Tri::Yes
        {
            let tn = self.name_of(&settled);
            let how = handle_advice(&self.tab.resolve(&settled), false);
            self.error(
                "call-discard-forbidden",
                self.ast.span(f.node),
                format!("`let _ =` discards this `{tn}`; {how}"),
            );
        }
        match f.kind {
            Some(SyntaxKind::VarStmt) => {
                if let Some(&id) = self.res.binds.get(&f.node) {
                    self.bindings.insert(id, settled);
                }
            }
            _ => {
                if let Some(p) = f.pattern {
                    // `let g = xs.get(0)` keeps the prelude origin of an
                    // `Unknown` for the idioms (decision MB-6).
                    if matches!(settled, Ty::Unknown)
                        && self.ast.kind(p) == Some(SyntaxKind::BindPat)
                        && value_node.is_some_and(|v| self.std_origin_of(v))
                        && let Some(&id) = self.res.binds.get(&p)
                    {
                        self.std_bindings.insert(id);
                    }
                    let before = self.out.len();
                    // A compound pattern takes the value's type
                    // unresolved, as a `match` arm does, so that a part
                    // past `MAX_DEPTH` from its top keeps its depth.
                    let compound = matches!(
                        self.ast.kind(p),
                        Some(SyntaxKind::TuplePat | SyntaxKind::CtorPat)
                    );
                    let given = match &f.ann {
                        _ if !compound => settled,
                        Some(a) => a.clone(),
                        None => value.clone(),
                    };
                    self.bind_pattern(p, given);
                    // Any diagnostic from binding the pattern (shape,
                    // arity) is its root cause: no E0109 after it.
                    if f.kind == Some(SyntaxKind::LetStmt) && self.out.len() == before {
                        self.refutable_binding(
                            pattern::Site::Let {
                                stmt: f.node,
                                value: value_node,
                                annotated: f.ann.is_some(),
                            },
                            p,
                        );
                    }
                }
            }
        }
    }

    /// The type of the two bounds of the `for` range in the innermost
    /// frame, both typed by now, and so of its loop name (DOC-SPEC 7,
    /// "Integer types in ranges"). A refinement is read at its base type;
    /// an integer literal, or a bound whose type is still open (`make()`
    /// with `fn make<T>() -> T`), takes the other bound's type (E0201 when
    /// a literal does not fit), and two of them give `Int` (RG-14). A
    /// bound that is not an integer is E0200 once, at that bound; bounds of
    /// two integer types are `type-range-bounds-mismatch`, and the loop
    /// name takes the first's.
    fn range_bounds_ty(&mut self) -> Ty {
        /// How a bound takes part in typing the range.
        enum Bound {
            /// A literal or an open type: it takes the other bound's.
            Free,
            /// An integer type, read at its base; `Unknown` when an error
            /// already stands for the bound.
            Int(Ty),
            /// Any other type.
            Other,
        }
        let Some(f) = self.frames.last() else {
            return Ty::Unknown;
        };
        let (Some((n0, t0)), Some((n1, t1))) = (f.kids.first().cloned(), f.kids.get(1).cloned())
        else {
            return Ty::Unknown;
        };
        let int = Ty::Prim(Prim::Int);
        let kind = |me: &Self, t: &Ty| -> Bound {
            let t = me.tab.resolve(t);
            if let Ty::Var(v) = me.tab.shallow(&t)
                && !matches!(
                    me.tab.origin(v),
                    Some(Origin::FloatLit | Origin::EmptyList | Origin::NoneValue)
                )
            {
                return Bound::Free;
            }
            match me.env.root(&t) {
                Ty::Prim(p) if p.is_int() => Bound::Int(Ty::Prim(p)),
                Ty::Unknown => Bound::Int(Ty::Unknown),
                _ => Bound::Other,
            }
        };
        // What a bound of another type is reported against: the other
        // bound's base, or `Int` when that says nothing.
        let want = |b: &Bound| match b {
            Bound::Int(t) if *t != Ty::Unknown => t.clone(),
            _ => int.clone(),
        };
        let (k0, k1) = (kind(self, &t0), kind(self, &t1));
        match (k0, k1) {
            (Bound::Free, Bound::Free) => {
                self.try_unify(&t0, &int);
                self.try_unify(&t1, &int);
                int
            }
            (Bound::Free, Bound::Int(b)) => {
                self.try_unify(&t0, if b == Ty::Unknown { &int } else { &b });
                b
            }
            (Bound::Int(b), Bound::Free) => {
                self.try_unify(&t1, if b == Ty::Unknown { &int } else { &b });
                b
            }
            (Bound::Free, Bound::Other) => {
                self.try_unify(&t0, &int);
                self.mismatch(n1, &int, &t1);
                Ty::Unknown
            }
            (Bound::Other, Bound::Free) => {
                self.try_unify(&t1, &int);
                self.mismatch(n0, &int, &t0);
                Ty::Unknown
            }
            (Bound::Int(a), Bound::Int(b)) => {
                if a == b || b == Ty::Unknown {
                    a
                } else if a == Ty::Unknown {
                    b
                } else {
                    let (w0, w1) = (self.tab.resolve(&t0), self.tab.resolve(&t1));
                    self.bounds_mismatch((n0, &a, &w0), (n1, &b, &w1));
                    a
                }
            }
            (Bound::Other, Bound::Other)
                if [&t0, &t1].map(|t| self.tab.resolve(t))
                    == [Ty::Prim(Prim::Char), Ty::Prim(Prim::Char)] =>
            {
                self.char_header(self.ast.span(n0), self.ast.span(n1));
                Ty::Unknown
            }
            (k0, k1) => {
                if matches!(k0, Bound::Other) {
                    self.mismatch(n0, &want(&k1), &t0);
                }
                if matches!(k1, Bound::Other) {
                    self.mismatch(n1, &want(&k0), &t1);
                }
                Ty::Unknown
            }
        }
    }

    /// `type-range-bounds-mismatch` at the second bound, whose base type
    /// `b` differs from the first's `a`; `w0` and `w1` are the bounds'
    /// types as written. The fix (review) converts the narrower bound when
    /// that is lossless (DOC-SPEC 4), a refinement counting by its range;
    /// none otherwise.
    fn bounds_mismatch(&mut self, (n0, a, w0): (u32, &Ty, &Ty), (n1, b, w1): (u32, &Ty, &Ty)) {
        let (an, bn) = (self.name_of(a), self.name_of(b));
        let (s0, s1) = (self.ast.span(n0), self.ast.span(n1));
        let mut d = Diagnostic::error(
            "type-range-bounds-mismatch",
            s1,
            format!(
                "the bounds of this range have two integer types, `{an}` and `{bn}`: both \
                 bounds have one type, which the loop name takes"
            ),
        );
        d.related.push(agl_syntax::diag::Related {
            span: s0,
            message: format!("the first bound is `{an}`"),
        });
        let fits = |w: &Ty, from: &Ty, to: &Ty| {
            let (Ty::Prim(from), Ty::Prim(to)) = (from, to) else {
                return false;
            };
            from.lossless_to(*to)
                || matches!(
                    (self.refined_range(w, 0), to.int_range()),
                    (Some((lo, hi)), Some((min, max))) if min <= lo && hi <= max
                )
        };
        let narrower = if fits(w0, a, b) {
            Some((s0, bn))
        } else if fits(w1, b, a) {
            Some((s1, an))
        } else {
            None
        };
        if let Some((s, to)) = narrower {
            d = d.with_fix(
                format!("convert the narrower bound with `{to}(…)`"),
                Applicability::Review,
                vec![
                    Edit {
                        span: Span::new(s.start as usize, s.start as usize),
                        replace: format!("{to}("),
                    },
                    Edit {
                        span: Span::new(s.end as usize, s.end as usize),
                        replace: ")".into(),
                    },
                ],
            );
        }
        self.out.push(d);
    }

    fn loop_element(&mut self) -> Ty {
        let Some(f) = self.frames.last() else {
            return Ty::Unknown;
        };
        if f.range {
            return self.range_bounds_ty();
        }
        let node = f.node;
        let Some((iter, t)) = f.kids.first().cloned() else {
            return Ty::Unknown;
        };
        // The iterable ends here, as a `let` value does: its literals take
        // their default type before the element is bound, or `settle`
        // would leave an element such as `[63, 64]`'s unknown (#424).
        // A compound pattern takes the element unresolved, as a `let` does,
        // so that a part past `MAX_DEPTH` from the iterable's top keeps its
        // depth for the inferred-chain check (decision SR-G2i).
        let compound = f.pattern.is_some_and(|p| {
            matches!(
                self.ast.kind(p),
                Some(SyntaxKind::TuplePat | SyntaxKind::CtorPat)
            )
        });
        self.default_lits_in(f.lits_at, self.ast.span(iter));
        let raw = self.tab.shallow(&t);
        let t = self.tab.resolve(&t);
        self.loops.push((node, t.clone()));
        // A refinement is walked as its root (DOC-SPEC 12); a chain with no
        // root has its own E0254.
        let written = self.tab.shallow(&t);
        let refined = self.env.refinement_base(&written).is_some();
        let walked = if refined {
            self.env.root(&written)
        } else {
            written.clone()
        };
        let raw_args = match raw {
            Ty::Named(_, a) if compound && !refined => Some(a),
            _ => None,
        };
        match walked {
            Ty::Named(Def::Prelude("List" | "Set" | "Seq"), a) => match raw_args {
                Some(r) => r.first().cloned().unwrap_or(Ty::Unknown),
                None => self.tab.settle(&a.first().cloned().unwrap_or(Ty::Unknown)),
            },
            Ty::Named(Def::Prelude("Map"), a) => match raw_args {
                Some(r) => Ty::Tuple(vec![
                    r.first().cloned().unwrap_or(Ty::Unknown),
                    r.get(1).cloned().unwrap_or(Ty::Unknown),
                ]),
                None => self.tab.settle(&Ty::Tuple(vec![
                    a.first().cloned().unwrap_or(Ty::Unknown),
                    a.get(1).cloned().unwrap_or(Ty::Unknown),
                ])),
            },
            Ty::Unknown | Ty::Var(_) => Ty::Unknown,
            _ => {
                self.not_iterable(iter, &written);
                Ty::Unknown
            }
        }
    }

    /// Types a pattern against the value it matches and binds its names.
    fn bind_pattern(&mut self, p: u32, ty: Ty) {
        let mut work = vec![(p, ty)];
        let mut steps = 0usize;
        while let Some((p, raw)) = work.pop() {
            steps += 1;
            if steps > 100_000 {
                return;
            }
            let ty = self.tab.resolve(&raw);
            match self.ast.kind(p) {
                Some(SyntaxKind::WildcardPat) => {
                    self.lin.wilds.insert(p, ty);
                }
                Some(SyntaxKind::BindPat) => {
                    if let Some(&id) = self.res.binds.get(&p) {
                        let t = if self.judge_binding_depth(p, &raw) {
                            Ty::Unknown
                        } else {
                            // Unsettled, as a plain parameter's: a part
                            // still a variable (a literal's, say) is
                            // decided later, and the binding follows it
                            // (#595).
                            ty
                        };
                        self.bindings.insert(id, t);
                    }
                }
                Some(SyntaxKind::IsPat) => {
                    let t = self
                        .ast
                        .nodes(p)
                        .find(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
                        .map(|c| self.is_type(c, &ty))
                        .unwrap_or(Ty::Unknown);
                    self.facts.is_pats.insert(p, t.clone());
                    if let Some(&id) = self.res.binds.get(&p) {
                        self.bindings.insert(id, t);
                    }
                }
                Some(SyntaxKind::TuplePat) => {
                    let kids: Vec<u32> = self.ast.nodes(p).collect();
                    // Unresolved parts, as for `CtorPat`.
                    match self.tab.shallow(&raw) {
                        Ty::Tuple(ts) if ts.len() == kids.len() => {
                            work.extend(kids.into_iter().zip(ts));
                        }
                        Ty::Unknown | Ty::Var(_) => {
                            work.extend(kids.into_iter().map(|k| (k, Ty::Unknown)));
                        }
                        _ => {
                            self.pattern_mismatch(p, &ty, "a tuple pattern");
                            work.extend(kids.into_iter().map(|k| (k, Ty::Unknown)));
                        }
                    }
                }
                Some(SyntaxKind::UnitPat) => {
                    if !self.fits(&Ty::Unit, &ty) {
                        self.pattern_mismatch(p, &ty, "`()`");
                    }
                }
                Some(SyntaxKind::LiteralPat) => self.literal_pattern(p, &ty),
                Some(SyntaxKind::RangePat) => self.range_pattern(p, &ty),
                // Unresolved, so that a field past `MAX_DEPTH` from the
                // top of the value keeps its depth for site 3.
                Some(SyntaxKind::CtorPat) => self.ctor_pattern(p, raw, &mut work),
                _ => {}
            }
        }
    }

    /// The type written at `c` in an `e is T` pattern on a value of type
    /// `of`. An interface is no member of a union, so it is reported, unless
    /// what left `of` unknown was, and `Unknown` (decision IF-10).
    fn is_type(&mut self, c: u32, of: &Ty) -> Ty {
        let t = self.env.lower(&self.scope, c);
        if !self.env.is_iface_type(&t) {
            return t;
        }
        if matches!(of, Ty::Unknown) {
            return Ty::Unknown;
        }
        let tn = self.name_of(&t);
        self.error(
            "type-union-member-invalid",
            self.ast.span(c),
            format!("`{tn}` is an interface, so it is no member of a union, and what a value of it was made from cannot be asked"),
        );
        Ty::Unknown
    }

    fn pattern_mismatch(&mut self, p: u32, ty: &Ty, what: &str) {
        let tn = self.name_of(ty);
        self.error(
            "match-pattern-mismatch",
            self.ast.span(p),
            format!("{what} cannot match a value of type `{tn}`"),
        );
    }

    fn ctor_pattern(&mut self, p: u32, ty: Ty, work: &mut Vec<(u32, Ty)>) {
        let unknown = |work: &mut Vec<(u32, Ty)>, ast: &Ast<'_>| {
            let subs = ast.node_of(p, SyntaxKind::SubPatList);
            work.extend(
                subs.into_iter()
                    .flat_map(|l| ast.nodes(l))
                    .filter_map(|s| pattern::untyped(ast, s)),
            );
        };
        let Some((name, c)) = self.pattern_ctor(p) else {
            unknown(work, &self.ast);
            return;
        };
        // A value with an error decides none of the parts: they are
        // `Unknown`, not variables nothing will bind (#595). The fields
        // are still checked against the pattern.
        let unknown_value = matches!(self.tab.shallow(&ty), Ty::Unknown);
        let vars: Vec<(ParamId, Ty)> = c
            .tparams
            .iter()
            .map(|q| {
                let v = if unknown_value {
                    Ty::Unknown
                } else {
                    self.tab.fresh(Origin::Param)
                };
                (q.clone(), v)
            })
            .collect();
        let map = |q: &ParamId| vars.iter().find(|(r, _)| r == q).map(|(_, v)| v.clone());
        let owner = subst(&c.owner, &map, 0);
        if !self.fits(&owner, &ty) {
            // Arms of one `match` written for one wrong type share a root
            // cause: the first arm reports it.
            if let (Some((arm, heads)), Ty::Named(head, _)) = (&mut self.arm, &owner)
                && *arm == p
            {
                if heads.contains(head) {
                    unknown(work, &self.ast);
                    return;
                }
                heads.push(head.clone());
            }
            let (on, tn) = (self.name_of(&owner), self.name_of(&ty));
            // The pattern's name as the file writes it (`json.Error`).
            let written = match self.ast.qualifier(p) {
                Some(q) => format!("{}.{name}", self.ast.text(q)),
                None => name,
            };
            self.error(
                "match-pattern-mismatch",
                self.ast.span(p),
                format!("the pattern `{written}` matches `{on}`, but the value has type `{tn}`"),
            );
            unknown(work, &self.ast);
            return;
        }
        self.facts.ctor_pats.insert(p, (owner, ty));
        let fields: Vec<(String, Ty)> = c
            .fields
            .iter()
            .map(|(l, t)| (l.clone(), self.tab.resolve(&subst(t, &map, 0))))
            .collect();
        let subs = self.sub_patterns(p, &name, &fields);
        if name == "Err" && matches!(c.owner, Ty::Named(Def::Prelude("Result"), _)) {
            (self.error_names).extend(subs.iter().filter_map(|(s, _)| self.res.binds.get(s)));
        }
        work.extend(subs);
    }

    fn literal_pattern(&mut self, p: u32, ty: &Ty) {
        let negative = self
            .ast
            .tokens(p)
            .any(|t| self.ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Minus)));
        let token = self
            .ast
            .tokens(p)
            .last()
            .and_then(|t| self.ast.token(t).map(|k| (t, k)));
        let found = match token.map(|(_, k)| k.kind).unwrap_or(TokenKind::Eof) {
            TokenKind::Int => {
                let Some((tok, token)) = token else { return };
                let text = token.value.as_deref().unwrap_or_else(|| self.ast.text(tok));
                let lit = Lit {
                    value: LitValue::Int(parse_int(text)),
                    negative,
                    span: self.ast.span(p),
                };
                self.int_pattern(p, ty, &[lit]);
                return;
            }
            TokenKind::Keyword(Keyword::True | Keyword::False) => Ty::Prim(Prim::Bool),
            TokenKind::Char => Ty::Prim(Prim::Char),
            _ if self.ast.node_of(p, SyntaxKind::StringLit).is_some() => Ty::Prim(Prim::String),
            _ => return,
        };
        if !self.fits(&found, ty) {
            let fname = self.name_of(&found);
            self.pattern_mismatch(p, ty, &format!("a `{fname}` pattern"));
        }
    }

    fn range_pattern(&mut self, p: u32, ty: &Ty) {
        if !self.ast.chars_of(p).is_empty() {
            self.char_range_pattern(p, ty);
            return;
        }
        let mut lits = Vec::new();
        let mut negative = false;
        for t in self.ast.tokens(p) {
            match self.ast.token(t).map(|k| (k.kind, k.value.clone())) {
                Some((TokenKind::Punct(Punct::Minus), _)) => negative = true,
                Some((TokenKind::Int, value)) => {
                    let text = value.unwrap_or_else(|| self.ast.text(t).to_string());
                    lits.push(Lit {
                        value: LitValue::Int(parse_int(&text)),
                        negative,
                        span: self.ast.token_span(t),
                    });
                    negative = false;
                }
                _ => {}
            }
        }
        self.int_pattern(p, ty, &lits);
    }

    fn int_pattern(&mut self, p: u32, ty: &Ty, lits: &[Lit]) {
        let root = self.env.root(&self.tab.resolve(ty));
        match self.tab.shallow(&root) {
            Ty::Unknown | Ty::Var(_) => {}
            Ty::Prim(pr) if pr.is_int() => {
                let errs = Self::range_errors(pr, lits);
                self.out.extend(errs);
            }
            other => self.pattern_mismatch(p, &other, "an integer pattern"),
        }
    }

    // ---- compatibility ----

    /// Whether `actual` fits `expected`, binding variables if it does.
    fn fits(&mut self, actual: &Ty, expected: &Ty) -> bool {
        self.attempt(|w| w.unify_top(actual, expected))
    }

    /// Whether `a` and `b` are the same type, binding variables if they
    /// are (no top-level relaxation).
    fn try_unify(&mut self, a: &Ty, b: &Ty) -> bool {
        self.attempt(|w| w.unify(a, b, 0))
    }

    /// Unifies receiver type `recv` with `on`, the type a method is declared
    /// on, at the nearest level of `recv`'s refinement chain that fits: the
    /// level that has the method decides its owner's parameters.
    fn unify_level(&mut self, recv: &Ty, on: &Ty) -> bool {
        if self.try_unify(recv, on) {
            return true;
        }
        let recv = self.tab.resolve(recv);
        self.env
            .levels(&recv)
            .skip(1)
            .any(|l| self.try_unify(&l, on))
    }

    /// Runs one unification: on success its range errors are reported,
    /// on failure every binding, merge and queued error it made is undone.
    fn attempt(&mut self, f: impl FnOnce(&mut Self) -> bool) -> bool {
        let mark = self.tab.mark();
        let errs = self.lit_errs.len();
        let flags = self.arith_log.len();
        if f(self) {
            let found: Vec<Diagnostic> = self.lit_errs.drain(errs..).collect();
            self.out.extend(found);
            true
        } else {
            self.tab.rollback(mark);
            self.lit_errs.truncate(errs);
            self.unflag(flags);
            false
        }
    }

    /// Takes back the `arith_vars` added since the log had `len` entries.
    fn unflag(&mut self, len: usize) {
        for w in self.arith_log.drain(len..) {
            self.arith_vars.remove(&w);
        }
    }

    /// Whether `f` succeeds without adding a literal error, undone either
    /// way.
    fn trial(&mut self, f: impl FnOnce(&mut Self) -> bool) -> bool {
        let mark = self.tab.mark();
        let errs = self.lit_errs.len();
        let flags = self.arith_log.len();
        let ok = f(self) && self.lit_errs.len() == errs;
        self.tab.rollback(mark);
        self.lit_errs.truncate(errs);
        self.unflag(flags);
        ok
    }

    /// Whether error type `m` is one of union members `ms` (DOC-SPEC 9),
    /// binding what it leaves open. A member of a generic type is matched
    /// with its arguments resolved: `Box(v: "s")` is `Box<String>` once
    /// its field is typed. Arguments still open, as an integer literal's,
    /// must fit exactly one member of that head; two that fit is no match
    /// (decision DI-5), so `Err(Bag([]))` needs a written type. A literal's
    /// range is checked after the file, so it does not narrow the choice
    /// (#143).
    fn member_fit(&mut self, m: &Ty, ms: &[Ty]) -> bool {
        // Only the latest match may stand for the mismatch it causes.
        self.ambiguous = None;
        let full = self.tab.resolve(m);
        if ms.iter().any(|x| *x == full || matches!(x, Ty::Unknown)) {
            return true;
        }
        let Ty::Named(head, _) = &full else {
            return false;
        };
        let fitting: Vec<&Ty> = ms
            .iter()
            .filter(|x| matches!(x, Ty::Named(d, _) if d == head))
            .filter(|x| self.trial(|w| w.unify(m, x, 0)))
            .collect();
        match fitting.as_slice() {
            [x] => self.unify(m, x, 0),
            [] => false,
            more => {
                let more: Vec<Ty> = more.iter().map(|x| (*x).clone()).collect();
                self.ambiguous = Some((head.clone(), more));
                false
            }
        }
    }

    /// The top level, where `Never`, refinements and union members relax
    /// the match (DOC-SPEC 4, subtyping).
    fn unify_top(&mut self, a: &Ty, e: &Ty) -> bool {
        if let Ty::Var(v) = e
            && !self.env.inert_ops.is_empty()
        {
            self.var_args.entry(*v).or_default().push(a.clone());
        }
        let a = self.tab.shallow(a);
        let e = self.tab.shallow(e);
        if matches!(a, Ty::Never) {
            return true;
        }
        if let Ty::Union(ms) = &e
            && !matches!(a, Ty::Union(_) | Ty::Var(_) | Ty::Unknown)
        {
            return self.member_fit(&a, ms);
        }
        // A `pub opaque` refinement of another module takes no literal:
        // only its module makes its values (decision VA-8).
        if let Ty::Var(v) = a
            && self.tab.is_literal(v)
            && let Ty::Named(d, _) = &e
            && self.opaque_elsewhere(&e)
        {
            let shown = self.env.def_name(self.unit, d);
            let errs: Vec<Diagnostic> = self
                .tab
                .lits(v)
                .iter()
                .map(|l| {
                    Diagnostic::error(
                        "type-opaque-construction-forbidden",
                        l.span,
                        format!(
                            "`{shown}` is `pub opaque`: only its own module makes its values, so a literal cannot be one here"
                        ),
                    )
                })
                .collect();
            self.lit_errs.extend(errs);
        }
        // The first value of an argument join keeps its refinement, as a
        // list's first element does (decision RC-8b).
        if let Ty::Var(j) = e
            && self.join_vars.contains(&j)
        {
            return self.unify(&a, &e, 0);
        }
        let (ra, re) = (self.env.refinement_base(&a), self.env.refinement_base(&e));
        if ra.is_some() || re.is_some() {
            let (ra, re) = (self.env.root(&a), self.env.root(&e));
            return self.unify(&ra, &re, 0);
        }
        self.unify(&a, &e, 0)
    }

    fn unify(&mut self, a: &Ty, e: &Ty, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return true;
        }
        let a = self.tab.shallow(a);
        let e = self.tab.shallow(e);
        match (&a, &e) {
            (Ty::Var(x), Ty::Var(y)) if x == y => true,
            // A variable meeting `Unknown` becomes `Unknown`, so it is not
            // later reported as undecided (E0210).
            (Ty::Var(x), _) => self.bind_var(*x, &e),
            (_, Ty::Var(y)) => self.bind_var(*y, &a),
            (Ty::Unknown, _) | (_, Ty::Unknown) => true,
            (Ty::Never, Ty::Never) | (Ty::Unit, Ty::Unit) => true,
            (Ty::Prim(p), Ty::Prim(q)) => p == q,
            (Ty::Param(p), Ty::Param(q)) => p == q,
            (Ty::Named(da, aa), Ty::Named(de, ae)) => {
                if da != de || aa.len() != ae.len() {
                    return false;
                }
                // DOC-SPEC 4, subtyping rule 3: an error set widens only
                // where the `Result` itself is the type compared, never
                // inside another type's arguments (decision DI-1).
                if *da == Def::Prelude("Result") && aa.len() == 2 && depth == 0 {
                    return match (aa.first(), ae.first(), aa.get(1), ae.get(1)) {
                        (Some(ta), Some(te), Some(ea), Some(ee)) => {
                            self.unify(ta, te, depth + 1) && self.errors_fit(ea, ee, depth + 1)
                        }
                        _ => false,
                    };
                }
                aa.iter().zip(ae).all(|(x, y)| self.unify(x, y, depth + 1))
            }
            (Ty::Tuple(xs), Ty::Tuple(ys)) => {
                xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.unify(x, y, depth + 1))
            }
            (Ty::Fn(pa, ra), Ty::Fn(pe, re)) => {
                pa.len() == pe.len()
                    && pa
                        .iter()
                        .zip(pe)
                        .all(|((ma, x), (me, y))| ma == me && self.unify(x, y, depth + 1))
                    && self.unify(ra, re, depth + 1)
            }
            (Ty::Union(xs), Ty::Union(ys)) => xs == ys,
            _ => false,
        }
    }

    /// Error set inclusion: every member of `a` is a member of `e`.
    fn errors_fit(&mut self, a: &Ty, e: &Ty, depth: usize) -> bool {
        let a = self.tab.shallow(a);
        let e = self.tab.shallow(e);
        if matches!(a, Ty::Var(_) | Ty::Unknown) || matches!(e, Ty::Var(_) | Ty::Unknown) {
            return self.unify(&a, &e, depth);
        }
        let em = e.members();
        a.members()
            .iter()
            .all(|m| matches!(m, Ty::Unknown) || self.member_fit(m, &em))
    }

    fn bind_var(&mut self, v: u32, t: &Ty) -> bool {
        let Some(origin) = self.tab.origin(v) else {
            return false;
        };
        let target = self.tab.shallow(t);
        if !origin.is_literal() {
            if occurs(&self.tab, v, &target, 0) {
                return false;
            }
            // The variable it now stands for keeps its `Add`, `Sub` or
            // `Mul` bound (decision IV-14).
            if let Ty::Var(w) = target
                && self.arith_vars.contains(&v)
                && self.arith_vars.insert(w)
            {
                self.arith_log.push(w);
            }
            self.tab.bind(v, target);
            return true;
        }
        match target {
            Ty::Var(w) => match self.tab.origin(w) {
                Some(o) if o == origin => {
                    self.tab.merge_literals(v, w);
                    true
                }
                Some(o) if o.is_literal() => false,
                _ => {
                    self.tab.bind(w, Ty::Var(v));
                    true
                }
            },
            Ty::Unknown => {
                self.tab.bind(v, Ty::Unknown);
                true
            }
            other => {
                let Ty::Prim(p) = self.env.root(&other) else {
                    return false;
                };
                let fits = if origin == Origin::IntLit {
                    p.is_int()
                } else {
                    p.is_float()
                };
                if !fits {
                    return false;
                }
                let errs = Self::range_errors(p, self.tab.lits(v));
                self.lit_errs.extend(errs);
                self.tab.bind(v, other);
                true
            }
        }
    }

    /// Whether `t` is a `pub opaque` refinement of another module.
    pub(super) fn opaque_elsewhere(&self, t: &Ty) -> bool {
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return false;
        };
        *module != self.module
            && self.env.table(*module).is_some_and(|tb| {
                matches!(
                    tb.shapes.get(&**name),
                    Some(Shape::Refinement { opaque: true, .. })
                )
            })
    }

    /// E0201 for each literal outside `p`'s range.
    fn range_errors(p: Prim, lits: &[Lit]) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        if p.is_float() {
            for l in lits {
                let LitValue::Float(value, narrow) = l.value else {
                    continue;
                };
                // A `Float32` literal is out of range when its text rounds
                // to an infinity as a `Float32`, as a bound's does (BK-90).
                let over = if p == Prim::Float32 {
                    narrow.is_infinite()
                } else {
                    value.is_infinite()
                };
                if over {
                    out.push(Diagnostic::error(
                        "type-literal-unrepresentable",
                        l.span,
                        format!("this literal is out of range for `{}`", p.name()),
                    ));
                }
            }
            return out;
        }
        let Some((lo, hi)) = p.int_range() else {
            return out;
        };
        for l in lits {
            let ok = l.signed().is_some_and(|v| lo <= v && v <= hi);
            if !ok {
                out.push(Diagnostic::error(
                    "type-literal-unrepresentable",
                    l.span,
                    format!(
                        "this literal is out of range for `{}`, which holds {lo} to {hi}",
                        p.name()
                    ),
                ));
            }
        }
        out
    }

    /// Judges every value that enters a refinement (design 058): another
    /// module's opaque refinement takes no base value (E0197); any other
    /// value must be proved to lie in the refinement by the interval rules
    /// (E0700). Then the `mut` write-backs, generic arithmetic at a
    /// refinement, the integer divisors (E0710) and the calls whose
    /// `requires` the arguments make false (E0701).
    fn settle_refine_sites(&mut self) {
        let mut reported: Vec<Span> = Vec::new();
        let mut proofs: Vec<(u32, Vec<Ty>)> = Vec::new();
        for (n, e, a, lit, read) in std::mem::take(&mut self.refine_sites) {
            // An operand held to the other operand's type (`s == n`) is
            // read as the base type (DOC-SPEC 12): it enters nothing.
            if read {
                continue;
            }
            let e = self.tab.settle(&e);
            let a = self.tab.settle(&a);
            if matches!(a, Ty::Never | Ty::Unknown) {
                continue;
            }
            let chain = self.refinement_chain(&e);
            // `a`'s own chain once, so the walk is linear in the two chains.
            let held = self.refinement_chain(&a);
            let holds = |level: &Ty| a == *level || held.contains(level);
            if chain.is_empty() || holds(&e) {
                continue;
            }
            // Another module's `pub opaque` refinement takes no value of its
            // base, proved or not: E0197 (DOC-SPEC 3, Visibility; decision
            // RC-10). A literal has its E0197 already.
            let opaque = chain
                .iter()
                .take_while(|level| !holds(level))
                .find(|level| self.opaque_elsewhere(level))
                .cloned();
            if let Some(o) = opaque {
                if !lit && !self.tail_reported(n, &reported) && !self.inside_mismatch(n) {
                    reported.push(self.ast.span(n));
                    let on = self.name_of(&o);
                    let an = self.name_of(&a);
                    self.error(
                        "type-opaque-construction-forbidden",
                        self.ast.span(n),
                        format!(
                            "`{on}` is `pub opaque`: only its own module makes its values, so this `{an}` cannot be one here, even one that fits"
                        ),
                    );
                }
                continue;
            }
            proofs.push((n, chain));
        }
        let mut found = Vec::new();
        // The callee of each integer `abs` call, whose result may be proved
        // to fit (design 437).
        let mut abs_callees: Vec<u32> = self
            .facts
            .std
            .iter()
            .filter(|(_, s)| s.method && s.name == "abs" && is_int_owner(s.owner))
            .map(|(&n, _)| n)
            .collect();
        abs_callees.sort_unstable();
        // The count of each integer shift, whose guard its interval may
        // rule out (design 716).
        let mut shift_callees: Vec<u32> = self
            .facts
            .std
            .iter()
            .filter(|(_, s)| {
                s.method
                    && matches!(s.name.as_str(), "shift_left" | "shift_right")
                    && is_int_owner(s.owner)
            })
            .map(|(&n, _)| n)
            .collect();
        shift_callees.sort_unstable();
        // `agl query interval` asks about a point of this file.
        let query = self
            .env
            .interval_at
            .and_then(|(u, at)| (u == self.unit).then_some(at));
        if self.env.safeguards {
            self.facts.req_calls = (self.req_sites.iter())
                .filter_map(|s| match s.callee {
                    interval::Callee::Fn(it) => Some((s.call, (it.unit, it.node))),
                    interval::Callee::Std(_) | interval::Callee::Record(..) => None,
                })
                .collect();
        }
        let sites = self.invariant_sites();
        let ensuring = self.ensuring_fns();
        // A file with nothing to prove builds no prover.
        if !proofs.is_empty()
            || !sites.is_empty()
            || !self.div_sites.is_empty()
            || !self.req_sites.is_empty()
            || !ensuring.is_empty()
            || !self.arith_sites.is_empty()
            || !abs_callees.is_empty()
            || !shift_callees.is_empty()
            || query.is_some()
        {
            let mut prover = interval::Prover::new(self);
            prover.sites(&proofs, &mut found);
            prover.divisors(&self.div_sites, &mut found);
            let (proved, all_proved) = prover.requires(&self.req_sites, &mut found);
            let invariants = prover.invariants(sites, &mut found);
            let fits = prover.fits(&self.arith_sites, &abs_callees);
            let operands = prover.guarded(&self.div_sites, &shift_callees);
            let known = prover.known(&operands);
            let ensures_proved = prover.ensures(&ensuring);
            let answer = query.map(|at| prover.query(at));
            self.facts.interval = answer;
            self.facts.proved.extend(proved);
            self.facts.ensures_proved = ensures_proved;
            self.facts.invariants = invariants;
            self.facts.fits.extend(fits);
            self.facts.known.extend(known);
            if self.env.api {
                for (at, callee) in all_proved {
                    let item = match callee {
                        interval::Callee::Fn(it) => Some(it),
                        interval::Callee::Std(_) | interval::Callee::Record(..) => None,
                    };
                    self.push_reach(self.ast.span(at), Reach::Proved(item));
                }
            }
        }
        self.out.append(&mut found);
        self.opaque_mut_args();
    }

    /// Whether node `n` only passes on a value that already has its E0197:
    /// `n` is a literal, an `if`, a `match`, a block or parentheses, and a value inside
    /// it, a literal (VA-8) or another site in `reported`, has one; or `n`
    /// is an operator whose literal operand has one. Any other node is a
    /// value of its own, a second cause (decision RC-10).
    fn tail_reported(&self, n: u32, reported: &[Span]) -> bool {
        // An operator's literal operand is read at the base type (rev 472),
        // so an operator whose literal operand still has an E0197 (one at a
        // refinement of its own module's type) passes it on.
        let operator = matches!(
            self.ast.kind(n),
            Some(SyntaxKind::BinExpr | SyntaxKind::PrefixExpr)
        );
        let passes = matches!(
            self.ast.kind(n),
            Some(
                SyntaxKind::IfExpr
                    | SyntaxKind::MatchExpr
                    | SyntaxKind::Block
                    | SyntaxKind::ParenExpr
                    | SyntaxKind::Literal
            )
        );
        if !operator && !passes {
            return false;
        }
        let span = self.ast.span(n);
        if passes
            && reported
                .iter()
                .any(|r| r.start >= span.start && r.end <= span.end)
        {
            return true;
        }
        let lits: Vec<Span> = if operator {
            self.ast
                .nodes(n)
                .filter(|&c| self.ast.kind(c) == Some(SyntaxKind::Literal))
                .map(|c| self.ast.span(c))
                .collect()
        } else {
            self.ast
                .tree()
                .preorder_from(n)
                .filter_map(|ev| match ev {
                    WalkEvent::Enter(c) if self.ast.kind(c) == Some(SyntaxKind::Literal) => {
                        Some(self.ast.span(c))
                    }
                    _ => None,
                })
                .collect()
        };
        lits.iter().any(|&s| self.e0197_at(s))
    }

    /// E0197 at each `mut` argument, and each receiver of a `mut self`
    /// method, whose place is another module's `pub opaque` refinement and
    /// whose parameter's or receiver's type is wider: the callee could
    /// write a base value into it (DOC-SPEC 3, Visibility; decision RC-11).
    fn opaque_mut_args(&mut self) {
        for (x, pt) in std::mem::take(&mut self.mut_arg_params) {
            let Some(t) = self.lin.place_tys.get(&x) else {
                continue;
            };
            let t = self.tab.settle(t);
            let pt = self.tab.settle(&pt);
            if matches!(pt, Ty::Never | Ty::Unknown) {
                continue;
            }
            let opaque = self.refinement_chain(&t).into_iter().find(|level| {
                self.opaque_elsewhere(level) && !self.refinement_chain_has(&pt, level)
            });
            if let Some(o) = opaque {
                let on = self.name_of(&o);
                let pn = self.name_of(&pt);
                self.error(
                    "type-opaque-mutation-forbidden",
                    self.ast.span(x),
                    format!(
                        "`{on}` is `pub opaque`: only its own module makes its values, so it cannot be passed as `mut {pn}`, which could write any `{pn}` into it"
                    ),
                );
            } else {
                let pn = self.name_of(&pt);
                self.written_back(
                    x,
                    &t,
                    &pt,
                    format!("passed as `mut {pn}`, so the call may write back any `{pn}`"),
                    false,
                );
            }
        }
        for (x, st, member) in std::mem::take(&mut self.mut_self_calls) {
            let Some(t) = self.lin.place_tys.get(&x) else {
                continue;
            };
            let t = self.tab.settle(t);
            let st = self.tab.settle(&st);
            if matches!(st, Ty::Never | Ty::Unknown) {
                continue;
            }
            let opaque = self.refinement_chain(&t).into_iter().find(|level| {
                self.opaque_elsewhere(level) && !self.refinement_chain_has(&st, level)
            });
            if let Some(o) = opaque {
                let on = self.name_of(&o);
                let bn = self.name_of(&self.env.root(&t));
                self.error(
                    "type-opaque-mutation-forbidden",
                    self.ast.span(x),
                    format!(
                        "`{on}` is `pub opaque`: only its own module makes its values, so `{member}`, a `mut self` method of `{bn}`, cannot change it: it could write any `{bn}` into it"
                    ),
                );
            } else {
                self.written_back(
                    x,
                    &t,
                    &st,
                    "the receiver of a method that takes `mut self` as its base, so the call may write back any value of the base".to_string(),
                    true,
                );
            }
        }
    }

    /// E0700 at place `x` of type `t` when a callee may write back any
    /// value of the wider type `wide` into it (decision IV-7), `receiver`
    /// when `x` is a `mut self` receiver; with what was known, needed and
    /// why when both have an integer range (IX-5).
    fn written_back(&mut self, x: u32, t: &Ty, wide: &Ty, how: String, receiver: bool) {
        if matches!(wide, Ty::Never | Ty::Unknown | Ty::Var(_) | Ty::Param(_)) {
            return;
        }
        let Some(level) = self.refinement_chain(t).into_iter().next() else {
            return;
        };
        if self.refinement_chain_has(wide, &level) || self.inside_mismatch(x) {
            return;
        }
        let ln = self.name_of(&level);
        let mut d = Diagnostic::error(
            "contract-refinement-not-proved",
            self.ast.span(x),
            format!("this `{ln}` place is {how}, which nothing proves lies in `{ln}`"),
        );
        d.interval = interval::written_back(self, x, &level, wide, receiver).map(Box::new);
        self.out.push(d);
    }

    /// `t` and each refinement it refines, while each is a refinement.
    fn refinement_chain(&self, t: &Ty) -> Vec<Ty> {
        let mut out = Vec::new();
        let mut t = t.clone();
        while out.len() < MAX_DEPTH {
            let Some(base) = self.env.refinement_base(&t) else {
                break;
            };
            out.push(std::mem::replace(&mut t, base));
        }
        out
    }

    /// Whether `want` is `t` or a refinement `t` refines.
    fn refinement_chain_has(&self, t: &Ty, want: &Ty) -> bool {
        t == want || self.refinement_chain(t).iter().any(|x| x == want)
    }

    /// Gives every literal left undecided at the end of a statement its
    /// default type: `Int` or `Float` (decision T-4).
    fn default_lits(&mut self) {
        self.default_lits_in(0, Span::new(0, usize::MAX));
    }

    /// [`Self::default_lits`] for the statement spanning `within` whose
    /// frame opened with `mark` literals pending: only the literals pushed
    /// since and inside it default (decision RC-8j).
    fn default_lits_in(&mut self, mark: usize, within: Span) {
        let tail = self.lits.split_off(mark.min(self.lits.len()));
        let (lits, open): (Vec<_>, Vec<_>) = tail
            .into_iter()
            .partition(|(at, _)| within.start <= at.start && at.end <= within.end);
        self.lits.extend(open);
        for (_, v) in lits {
            if let Ty::Var(w) = self.tab.shallow(&Ty::Var(v))
                && let Some(def) = self.tab.literal_default(w)
            {
                self.fits(&Ty::Var(w), &def);
            }
        }
        self.resolve_deferred_paths();
    }

    /// Resolves the path calls deferred inside the statement or block value
    /// that just closed: one in an earlier argument of an enclosing call
    /// waits for that call's statement, past any block in a later argument.
    fn resolve_deferred_paths(&mut self) {
        let depth = self.frames.len();
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.deferred_paths)
            .into_iter()
            .partition(|(d, _, _)| *d > depth);
        self.deferred_paths = later;
        for (_, call, pc) in now {
            self.resolve_path(call, pc);
        }
    }
}

fn occurs(tab: &Table, v: u32, t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match tab.walk(t) {
        Ty::Var(w) => *w == v,
        Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => {
            ts.iter().any(|x| occurs(tab, v, x, depth + 1))
        }
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, x)| occurs(tab, v, x, depth + 1)) || occurs(tab, v, r, depth + 1)
        }
        _ => false,
    }
}

/// An integer literal's magnitude: decimal, `0x` or `0b`, with `_` removed.
fn parse_int(text: &str) -> Option<u64> {
    let t = text.replace('_', "");
    if let Some(h) = t.strip_prefix("0x") {
        u64::from_str_radix(h, 16).ok()
    } else if let Some(b) = t.strip_prefix("0b") {
        u64::from_str_radix(b, 2).ok()
    } else {
        t.parse().ok()
    }
}

/// Each argument of `args` with the parameter of `params` it fills, for a
/// call whose shape fits: positional ones in order, labeled ones in order.
/// Adds each type parameter `t` mentions to `out`, once.
fn params_in(t: &Ty, out: &mut Vec<ParamId>) {
    let mut work: Vec<(&Ty, usize)> = vec![(t, 0)];
    while let Some((t, depth)) = work.pop() {
        match t {
            _ if depth > MAX_DEPTH => {}
            Ty::Param(p) if !out.contains(p) => out.push(p.clone()),
            Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
                work.extend(a.iter().map(|x| (x, depth + 1)));
            }
            Ty::Fn(ps, r) => {
                work.extend(ps.iter().map(|(_, x)| (x, depth + 1)));
                work.push((r, depth + 1));
            }
            _ => {}
        }
    }
}

/// Each argument of `args` with the parameter that takes it: an update's
/// base with the one made for it ([`update::is_base`]), the others in order.
fn arg_params<'p>(ast: &Ast<'_>, params: &'p [Param], args: &[u32]) -> Vec<(u32, &'p Param)> {
    let mut positional = (params.iter()).filter(|p| !p.labeled && !update::is_base(p));
    let mut labeled = params.iter().filter(|p| p.labeled);
    args.iter()
        .filter_map(|&a| {
            let p = if update::is_rest(ast, a) {
                params.iter().find(|p| update::is_base(p))
            } else if arg_label(ast, a).is_some() {
                labeled.next()
            } else {
                positional.next()
            };
            p.map(|p| (a, p))
        })
        .collect()
}

/// The message where a std function takes any capability with a scope.
fn caller_wanted(found: &str) -> String {
    format!("expected `Io`, `TaskScope` or a capability type, found {found}")
}

fn arg_label(ast: &Ast<'_>, a: u32) -> Option<String> {
    let mut toks = ast.tokens(a);
    let first = toks.next()?;
    let second = toks.next()?;
    let is_label = ast.token(first)?.kind == TokenKind::Lower
        && ast.token(second)?.kind == TokenKind::Punct(Punct::Colon);
    is_label.then(|| ast.text(first).to_string())
}

fn shape_text(c: &Callee, name: impl Fn(&Ty) -> String) -> String {
    let mut s = String::from("(");
    let pos: Vec<String> = c
        .params
        .iter()
        .filter(|p| !p.labeled)
        .map(|p| format!("{}{}", p.mode.marker(), name(&p.ty)))
        .collect();
    let lab: Vec<String> = c
        .params
        .iter()
        .filter(|p| p.labeled)
        .map(|p| format!("{}: {}{}", p.name, p.mode.marker(), name(&p.ty)))
        .collect();
    s.push_str(&pos.join(", "));
    if !lab.is_empty() {
        s.push_str("; ");
        s.push_str(&lab.join(", "));
    }
    s.push(')');
    s
}

/// Whether `<` and its kin may be defined for `t`: built in for numbers,
/// `String` and `Bytes`, through `Ord` for package and std types and type
/// parameters (decision T-23), and not known for an undecided type.
fn ordered(t: &Ty) -> bool {
    match t {
        Ty::Prim(p) => *p != Prim::Bool,
        Ty::Unknown | Ty::Var(_) | Ty::Never => true,
        Ty::Named(Def::Pkg { .. } | Def::Std(..), _) | Ty::Param(_) => true,
        _ => false,
    }
}

/// Walks the subtree of `tree` at `root` with `w` in preorder, with an
/// explicit stack, except that an argument list's deferred lambdas are
/// entered after its other arguments, once its joins settle (decision
/// RC-8e), and so are the lambda leaves of its nested arguments: where
/// one is reached it gets a placeholder ([`Walk::hold`]; design 523).
/// Typing order only: evaluation keeps source order (DOC-SPEC 6, Order).
fn drive(w: &mut Walk<'_, '_>, tree: &agl_syntax::Tree, root: u32) {
    enum Step {
        Enter(u32),
        /// A held lambda leaf, entered when it has a placeholder.
        Leaf(u32),
        Settle(u32),
        Leave(u32),
    }
    if tree.node(root).is_none() {
        return;
    }
    let mut stack = vec![Step::Enter(root)];
    while let Some(step) = stack.pop() {
        let n = match step {
            Step::Enter(n) if w.held.remove(&n) => {
                w.hold(n);
                continue;
            }
            Step::Enter(n) => n,
            Step::Leaf(n) if w.leaf_expect.contains_key(&n) => n,
            // Unreachable by construction: `hold` gives every leaf it
            // reaches a placeholder before its `Leaf` step pops.
            Step::Leaf(_) => continue,
            Step::Settle(n) => {
                w.settle(n);
                continue;
            }
            Step::Leave(n) => {
                w.leave(n);
                continue;
            }
        };
        w.enter(n);
        stack.push(Step::Leave(n));
        // Pushed in reverse: the top of the stack is entered first.
        let kids = tree.children(n).iter().rev().filter_map(|c| match c {
            agl_syntax::Child::Node(k) => Some(*k),
            agl_syntax::Child::Token(_) => None,
        });
        match w.later(n) {
            Some(later) => {
                stack.extend(later.iter().rev().map(|&k| {
                    if w.held.contains(&k) {
                        Step::Leaf(k)
                    } else {
                        Step::Enter(k)
                    }
                }));
                stack.push(Step::Settle(n));
                // A held leaf that is a child itself is entered for its
                // placeholder.
                let deferred: HashSet<u32> = later.iter().copied().collect();
                stack.extend(
                    kids.filter(|k| !deferred.contains(k) || w.held.contains(k))
                        .map(Step::Enter),
                );
            }
            None => stack.extend(kids.map(Step::Enter)),
        }
    }
}

fn parent_arg_expect(frames: &[Frame], arg: u32) -> Option<Ty> {
    frames
        .iter()
        .rev()
        .find(|f| f.kind == Some(SyntaxKind::ArgList))
        .and_then(|f| f.args.get(&arg).cloned())
}

/// The first type parameter inside `t`.
fn first_param(t: &Ty, depth: usize) -> Option<ParamId> {
    super::ty::find_param(t, depth, &|_| true)
}

/// An interface's `Self` inside `t`: only a law sees one.
fn iface_self(t: &Ty) -> Option<ParamId> {
    super::ty::find_param(t, 0, &|p| p.index == usize::MAX)
}

/// Whether `t` names a type parameter anywhere.
fn has_param(t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Param(_) => true,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => a.iter().any(|x| has_param(x, depth + 1)),
        Ty::Fn(ps, r) => ps.iter().any(|(_, x)| has_param(x, depth + 1)) || has_param(r, depth + 1),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Origin, Prim, Table, Ty};
    use std::cell::RefCell;

    thread_local! {
        /// The type of each `None`'s variable once the last file was typed.
        static NONES: RefCell<Vec<Ty>> = const { RefCell::new(Vec::new()) };
    }

    /// Records the type each `None`'s variable of `tab` took.
    pub(super) fn record_nones(tab: &Table) {
        let tys: Vec<Ty> = (0..)
            .map_while(|v| tab.origin(v).map(|o| (v, o)))
            .filter(|(_, o)| *o == Origin::NoneValue)
            .map(|(v, _)| tab.resolve(&Ty::Var(v)))
            .collect();
        NONES.with(|c| *c.borrow_mut() = tys);
    }

    /// Decision RC-8g, #471: a later value that leaves a position open
    /// has its own variable there bound to the join's type, in a list, an
    /// `if`, a `match` and a generic call's arguments alike.
    #[test]
    fn a_later_open_value_takes_the_join() {
        let src = "module app\n\nfn same<T>(a: T; other: T) -> T { a }\n\npub fn f(x: Int; c: Bool) -> Int {\n  let a = [Some(x), None]\n  let b = same(Some(x), other: None)\n  let d = if c { Some(x) } else { None }\n  let e = match x {\n    0 => Some(x),\n    _ => None,\n  }\n  let g = [Some(Some(x)), Some(None)]\n  return a.len() + [b, d, e].len() + g.len()\n}\n";
        let report = crate::check_package(crate::PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        let diags: Vec<_> = report
            .files
            .iter()
            .flat_map(|f| f.diagnostics.iter().map(|d| d.code))
            .collect();
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(
            NONES.with(|c| c.borrow().clone()),
            vec![Ty::Prim(Prim::Int); 5]
        );
    }
}
