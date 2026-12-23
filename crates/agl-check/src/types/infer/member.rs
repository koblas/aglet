//! Members of a value or a type (spec sections 3, 5 and 6, design 010):
//! E0199 for an unknown member of a closed type, E0220 for a method two
//! interfaces supply, E0197 for a member the use may not see, and the
//! method idioms E0028 and E0040.

use super::{Callee, Walk, arg_label};
use crate::imports::Target;
use crate::items::{Item, ItemKind};
use crate::types::env::param_mode;
use crate::types::env::{Found, IfaceMember, PRELUDE_IFACE_METHODS, Param, Sig, Wanted};
use crate::types::std_sigs::Owner;
use crate::types::ty::{
    Bound, Def, Mode, Origin, ParamId, Prim, Tri, Ty, args_match, has_unknown, subst,
};
use agl_syntax::diag::{Applicability, Edit, Related};
use agl_syntax::{Diagnostic, Span, SyntaxKind, TokenKind};
use std::rc::Rc;

/// A path called as a function, `I.m(…)` or `T.m(…)` for a method `m`,
/// waiting for its arguments' types (design 015).
pub(in crate::types) struct PathCall {
    member: String,
    /// The member token.
    span: Span,
    /// The `FieldExpr` of the path.
    callee: u32,
    /// The typed `Arg`s.
    args: Vec<(u32, Ty)>,
    /// The arguments match the interface's parameters in number and label.
    pub(super) shape_ok: bool,
    /// Resolved at the end of its statement, where a later argument of an
    /// enclosing call may have decided `Self` (decision IP-1).
    deferred: bool,
    /// The type argument list written at an interface path, and how many
    /// it gives: judged once the path resolves (decision GN-11b).
    list: Option<(Span, usize)>,
    /// How many refinement sites there were before its arguments were
    /// typed: those after are theirs.
    sites_from: usize,
    kind: PathKind,
}

enum PathKind {
    /// `I.m(…)`: the interface, the variable standing for `Self`, the
    /// receiver's mode (none for an associated function), the other
    /// parameters' and the result's types as instantiated.
    Iface {
        iface: Def,
        self_ty: Ty,
        receiver: Option<Mode>,
        params: Vec<Ty>,
        result: Ty,
    },
    /// `T.m(…)` for a method `item` of type `t`, of interface `iface`'s
    /// impl when it is one: always a second spelling.
    Type {
        t: Ty,
        item: Item,
        iface: Option<Def>,
    },
    /// `T.m(…)` for a std method `sig` of prelude type `t` (design 027):
    /// a second spelling too.
    Std { t: Ty, sig: Sig },
    /// `R.f(…)` for a function of a deeper level of refinement `R`
    /// (decisions SB-6b, IV-22m): E0199, its fix waiting for the arguments.
    Deeper(Deeper),
}

/// A refinement `r`'s type path to item `item` of its deeper level
/// `level`, of interface `iface`'s impl when it is one.
struct Deeper {
    r: Ty,
    level: Ty,
    item: Item,
    iface: Option<Def>,
}

/// Where a `Self`-bearing argument of an interface path with no receiver
/// puts its `Self` (decisions IV-22h, IV-22k).
#[derive(Clone, Copy, PartialEq, Eq)]
enum SelfFrom {
    /// The argument itself, at a plain `Self` parameter.
    Plain,
    /// A component built at the argument (`[lw]`, `Some(lw)`): it widens
    /// to the level whose impl runs.
    Built,
    /// A component typed by a value (`xs: List<LongWord>`): a type
    /// argument does not widen.
    Value,
}

/// An argument that settles `Self`, its type there and how, and its
/// parameter's type.
struct SelfArg {
    arg: u32,
    ty: Ty,
    from: SelfFrom,
    param: Ty,
}

/// What a method call's short form `x.m(…)` reaches, against the item a
/// type path `T.m(x, …)` names (DOC-SPEC 5, decision SB-6c).
#[derive(Clone, Copy)]
enum Reach {
    /// That item.
    Same,
    /// Another item.
    Other,
    /// Two interfaces' methods (E0220).
    Ambiguous,
}

/// `Self` of an interface path with no receiver, settled over all its
/// arguments (decision IV-22n).
enum Settled {
    /// This type; whether a component a value carries pinned it.
    At(Ty, bool),
    /// No argument holds it.
    None,
    /// A report elsewhere, or one made here, is the call's one: it settles
    /// nothing.
    Quiet,
}

/// What a nested `Self` parameter makes of its argument (decision IV-22k).
enum Settle {
    /// `Self` is this type, built at the argument or not.
    At(Ty, SelfFrom),
    /// Nothing there decides it yet (`[]`, `None`), or the argument has
    /// failed already.
    Open,
    /// The argument's shape differs from the parameter's: its E0200 is the
    /// one report.
    Mismatch,
}

/// Method names of other languages, their codes and advice (spec
/// section 14). The parser's table (`agl_syntax` `parser/idioms.rs`,
/// `advice`) holds the keyword one, `.take(`.
const METHOD_IDIOMS: &[(&str, &str, &str)] = &[
    (
        "unwrap",
        "foreign-unwrap-call",
        "there is no `.unwrap()`: use `match`, `?` or `.or(…)`",
    ),
    (
        "expect",
        "foreign-unwrap-call",
        "there is no `.expect(…)`: use `match`, `?` or `.or(…)`",
    ),
    (
        "iter",
        "foreign-iterator-method",
        "there is no `.iter()`: use `.seq()`",
    ),
    (
        "collect",
        "foreign-iterator-method",
        "there is no `.collect()`: use `.to_list()`",
    ),
];

/// The std and prelude functions whose DOC-SPEC 13 signature carries a
/// contract, so a call can trap with `Contract` (design 026).
const STD_CONTRACTS: &[&str] = &["rand.Secure.int", "rand.Seeded.int"];

/// The std functions whose DOC-SPEC 13 signature carries a `requires`,
/// judged for E0701 like a package function (decision RQ-8): each by its
/// `STD_CONTRACTS` name and the name a message shows. Each declares
/// `requires low <= high` over its labelled `low` and `high`, which
/// `interval::std_summary` reads.
const STD_REQUIRES: &[(&str, &str)] = &[
    ("rand.Secure.int", "Secure.int"),
    ("rand.Seeded.int", "Seeded.int"),
];

/// The most types one `json.decode` walk visits for its refinements.
const DECODE_WALK_LIMIT: usize = 4096;

impl Walk<'_, '_> {
    /// The type of `base.member` for a value `base` of type `bt`.
    /// `std_origin`: `bt` is an `Unknown` that came from an unmodelled
    /// prelude or std member (decision MB-6).
    pub(super) fn value_member(
        &mut self,
        n: u32,
        bt: &Ty,
        member: &str,
        span: Span,
        std_origin: bool,
    ) -> Ty {
        let Some(mt) = self.ast.tokens(n).last() else {
            return Ty::Unknown;
        };
        // `take` is a keyword; the parser reported it.
        if matches!(
            self.ast.token(mt).map(|k| k.kind),
            Some(TokenKind::Keyword(_))
        ) {
            return Ty::Unknown;
        }
        if member == "find_cause" && self.is_callee(n) {
            return self.find_cause(n, bt, span);
        }
        // A union has the interface methods its members share; `find_cause`
        // is built in (spec section 9).
        if let Ty::Union(ms) = bt
            && member != "find_cause"
        {
            return self.union_call(n, ms, bt, member, span);
        }
        let call = self.is_callee(n);
        if self.env.api
            && STD_CONTRACTS.contains(&format!("{}.{member}", self.head_name(bt)).as_str())
        {
            let at = self.ast.span(n);
            self.push_reach(at, super::Reach::StdContract);
        }
        match self.env.member(bt, member, call) {
            Found::Own(it) => {
                self.private_member(bt, member, &it, span);
                self.test_method(&it, member, span);
                self.facts.receivers.insert(n);
                self.receiver_call(n, bt, member, &it, span)
            }
            Found::Iface {
                item,
                iface,
                module,
            } => {
                self.iface_private(bt, member, iface.as_ref(), module, span);
                match item {
                    Some(it) => {
                        self.facts.receivers.insert(n);
                        self.receiver_call(n, bt, member, &it, span)
                    }
                    None => Ty::Unknown,
                }
            }
            Found::Field(t) => {
                match self.tab.shallow(bt) {
                    Ty::Named(Def::Pkg { .. }, _) => {
                        self.facts.fields.insert(n);
                    }
                    Ty::Named(Def::Prelude("Test"), _) => {
                        self.facts.test_methods.insert(n, member.to_string());
                    }
                    // A capability's accessor (`io.fs`, decision SL-15) or a
                    // prelude record's field (`trap.kind`): read by name at
                    // run time (design 037).
                    Ty::Named(Def::Prelude(_) | Def::Std(..), _) => {
                        self.facts.fields.insert(n);
                    }
                    _ => {}
                }
                if self.env.opaque(bt) && self.owner_module(bt) != Some(self.module) {
                    let tn = self.head_name(bt);
                    self.member_error(
                        bt,
                        member,
                        "name-opaque-fields-private",
                        span,
                        format!("the fields of `{tn}` are private: the type is `pub opaque`"),
                    );
                }
                t
            }
            Found::MethodValue(own) => {
                if let Some(it) = &own {
                    self.private_member(bt, member, it, span);
                }
                // A refinement's inherent member may be a base's: name the
                // level that declares it.
                let owner = own
                    .and_then(|it| {
                        self.env.levels(bt).find(|l| {
                            self.env
                                .method(l, member)
                                .is_some_and(|m| m.node == it.node)
                        })
                    })
                    .unwrap_or_else(|| bt.clone());
                let tn = self.head_name(&owner);
                let (code, msg) = if own.is_some_and(|it| it.kind == ItemKind::Const) {
                    (
                        "call-function-receiver-forbidden",
                        format!("`{member}` is a constant of type `{tn}`: write `{tn}.{member}`"),
                    )
                } else {
                    (
                        "name-method-value-forbidden",
                        format!(
                            "`{member}` is a method of `{tn}`, and a method is not a value: call it, `….{member}(…)`, or wrap the call in `fn(…) {{ … }}`"
                        ),
                    )
                };
                self.member_error(bt, member, code, span, msg);
                Ty::Unknown
            }
            Found::FieldCall(callable) => {
                let tn = self.head_name(bt);
                let msg = if callable {
                    format!(
                        "type `{tn}` has no method `{member}`; to call the field, write `(….{member})(…)`"
                    )
                } else {
                    format!(
                        "type `{tn}` has no method `{member}`; `{member}` is a field: drop the `(…)`"
                    )
                };
                self.member_error(bt, member, "name-member-unknown", span, msg);
                Ty::Unknown
            }
            Found::Ambiguous(ifaces) => {
                self.ambiguous(member, &ifaces, span);
                Ty::Unknown
            }
            Found::Bound(b) => self.bound_call(n, bt, member, &b, span),
            Found::Prelude(sig) => {
                let at = self.ast.span(n);
                self.method_site(at, member, bt);
                self.std_callee(n);
                // The real `Io` is for integration test files only.
                if member == "system" && !self.env.pkg.is_integration(self.unit) {
                    self.error(
                        "test-system-io-forbidden",
                        span,
                        "`t.system()` gives the real `Io`, which only integration tests in `spec/*.integration.agl` may use: use the simulated `t.io`".to_string(),
                    );
                }
                let name = format!("{}.{member}", self.head_name(bt));
                let test = matches!(self.tab.shallow(bt), Ty::Named(Def::Prelude("Test"), _));
                if test {
                    self.facts.test_methods.insert(n, member.to_string());
                }
                let t = self.sig_value(n, name, &sig, Some(bt));
                if test && member == "forall" {
                    self.forall_site(n);
                }
                t
            }
            Found::Std(sig) => self.std_call(n, bt, member, &sig, span),
            Found::Nothing => {
                // The set-aside operator `impl` is the root cause (OP-R2).
                if self.env.poisoned_member(&self.tab.resolve(bt), member) {
                    return Ty::Unknown;
                }
                if let Some(it) = self.fn_impl_method(bt, member) {
                    self.facts.receivers.insert(n);
                    return self.receiver_call(n, bt, member, &it, span);
                }
                if let Some(t) = self.builtin_method(n, bt, member) {
                    return t;
                }
                // `x.max_value`: an integer type's constant, reached
                // through a value (decision SB-2).
                if matches!(member, "min_value" | "max_value")
                    && let Ty::Prim(p) = self.literal_root(bt)
                    && p.int_range().is_some()
                {
                    let tn = p.name();
                    self.member_error(
                        bt,
                        member,
                        "call-function-receiver-forbidden",
                        span,
                        format!("`{member}` is a constant of type `{tn}`: write `{tn}.{member}`"),
                    );
                    return Ty::Unknown;
                }
                if !self.is_callee(n) && self.builtin_bound(bt, member).is_some() {
                    let tn = self.head_name(bt);
                    self.member_error(
                        bt,
                        member,
                        "name-method-value-forbidden",
                        span,
                        format!(
                            "`{member}` is a method of `{tn}`, and a method is not a value: call it, `….{member}(…)`, or wrap the call in `fn(…) {{ … }}`"
                        ),
                    );
                    return Ty::Unknown;
                }
                let at = self.ast.span(n);
                self.open_site(at, bt);
                self.no_member(n, bt, member, span, std_origin);
                // A field of a std record, whose body is not typed yet
                // (#149): read by name at run time (design 037, SM-1).
                let lower = !member.starts_with(|c: char| c.is_ascii_uppercase());
                let loose = matches!(
                    self.tab.shallow(bt),
                    Ty::Unknown | Ty::Named(Def::Std(..) | Def::Prelude("Trap"), _)
                );
                if lower && loose && !self.is_callee(n) {
                    self.facts.loose_fields.insert(n);
                }
                Ty::Unknown
            }
        }
    }

    /// Records that callee `n` runs `member` of `iface` for `self_ty`
    /// (design 034). `receiver`: the callee's base is the receiver.
    fn dispatch_fact(&mut self, n: u32, iface: &Def, member: &str, self_ty: &Ty, receiver: bool) {
        self.facts.dispatch.insert(
            n,
            super::Dispatch {
                iface: iface.clone(),
                member: member.to_string(),
                self_ty: self_ty.clone(),
                receiver,
            },
        );
    }

    /// The root of `bt`, with a literal whose type is not settled yet read
    /// as the number type it always settles to.
    fn literal_root(&self, bt: &Ty) -> Ty {
        match self.tab.shallow(bt) {
            Ty::Var(v) if self.tab.origin(v) == Some(Origin::IntLit) => Ty::Prim(Prim::Int),
            Ty::Var(v) if self.tab.origin(v) == Some(Origin::FloatLit) => Ty::Prim(Prim::Float),
            _ => self.env.root(&self.tab.resolve(bt)),
        }
    }

    /// The prelude interface whose built-in implementation for `bt` (a
    /// primitive, `()` or a std type) declares `member`: `Show` for `show`,
    /// `Ord` for `cmp`, … (DOC-SPEC 6). `None` when there is none.
    fn builtin_bound(&self, bt: &Ty, member: &str) -> Option<Bound> {
        let iface = match member {
            "cmp" => "Ord",
            "show" => "Show",
            "add" => "Add",
            "sub" => "Sub",
            "mul" => "Mul",
            _ => return None,
        };
        let iface = Def::Prelude(iface);
        let root = self.literal_root(bt);
        // A std type's impls are its listing's (decision SL-21).
        if !matches!(root, Ty::Prim(_) | Ty::Unit | Ty::Named(Def::Std(..), _)) {
            return None;
        }
        let b = Bound::bare(iface);
        (self.env.implements(&root, &b) == Tri::Yes).then_some(b)
    }

    /// The type of operator `op` on operands `l` and `r` when its
    /// interface is [`crate::types::Env::poisoned`] at either (OP-R2): the
    /// set-aside `impl` is the root cause, so `Bool` for a comparison and
    /// `Unknown` for arithmetic, with no diagnostic. `None` otherwise.
    pub(super) fn poisoned_operator(&self, op: agl_syntax::Punct, l: &Ty, r: &Ty) -> Option<Ty> {
        use agl_syntax::Punct;
        let (iface, t) = match op {
            Punct::Plus => ("Add", Ty::Unknown),
            Punct::Minus => ("Sub", Ty::Unknown),
            Punct::Star => ("Mul", Ty::Unknown),
            Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => ("Ord", Ty::Prim(Prim::Bool)),
            _ => return None,
        };
        let iface = Def::Prelude(iface);
        [l, r]
            .into_iter()
            .any(|x| self.env.poisoned(&self.tab.resolve(x), &iface))
            .then_some(t)
    }

    /// `x.cmp(y)`, `x.show()`, `x.add(y)`… on a type whose implementation
    /// of the prelude interface is built in (DOC-SPEC 6): typed from the
    /// interface's signature with `Self` read as `bt`. `None` when no
    /// built-in implementation declares `member`.
    fn builtin_method(&mut self, n: u32, bt: &Ty, member: &str) -> Option<Ty> {
        if !self.is_callee(n) {
            return None;
        }
        let b = self.builtin_bound(bt, member)?;
        // A refinement's `add`, `sub` and `mul` are its base's: `Self` is
        // the base, so the result is a base value (DOC-SPEC 12).
        let bt = &if super::super::bounds::is_arithmetic(&b.iface) {
            self.literal_root(bt)
        } else {
            bt.clone()
        };
        let sig = self.bound_sig(bt, member, &b)?;
        self.dispatch_fact(n, &b.iface, member, bt, true);
        if let Some(receiver) = self.ast.nodes(n).next() {
            self.lin.known_receivers.insert(receiver);
        }
        Some(self.sig_value(n, member.to_string(), &sig, Some(bt)))
    }

    /// The method `member` of an `impl I for` a function type that `bt`
    /// is (DOC-SPEC 6): member lookup does not index those impls by key,
    /// so they are matched here by their target.
    fn fn_impl_method(&self, bt: &Ty, member: &str) -> Option<Item> {
        let t = self.tab.resolve(bt);
        if !matches!(t, Ty::Fn(..)) {
            return None;
        }
        self.env
            .fn_impls(&t)
            .find_map(|e| e.methods.get(member).cloned())
    }

    /// `x.member(…)` for a std member `sig` of `bt`'s type (design 027): a
    /// method as `receiver_call` types one, or E0199 for an associated
    /// function reached through a value (decision SL-7).
    fn std_call(&mut self, n: u32, bt: &Ty, member: &str, sig: &Sig, span: Span) -> Ty {
        let at = self.ast.span(n);
        self.method_site(at, member, bt);
        self.std_callee(n);
        if sig.receiver.is_none() {
            let tn = self.head_name(&self.env.root(bt));
            self.member_error(
                bt,
                member,
                "call-function-receiver-forbidden",
                span,
                format!(
                    "`{member}` is an associated function of type `{tn}`, not a method: write `{tn}.{member}`"
                ),
            );
            return Ty::Unknown;
        }
        if let Some(receiver) = self.ast.nodes(n).next() {
            self.lin.known_receivers.insert(receiver);
        }
        if let Some((Mode::Mut, _)) = &sig.receiver {
            self.facts.mut_receivers.insert(n);
            self.mut_receiver(n, member);
            self.mut_self_call(n, sig, member);
        }
        if self.is_callee(n) {
            let key = format!("{}.{member}", self.head_name(bt));
            if let Some(&(_, name)) = STD_REQUIRES.iter().find(|(k, _)| *k == key) {
                self.req_callees
                    .insert(n, (super::interval::Callee::Std(name), true));
            }
        }
        if let Some(owner) = Owner::of(&self.env.root(&self.tab.resolve(bt))) {
            // A literal written as the argument of these may use a
            // surrounding resource (spec section 10, rule 7).
            match (owner, member) {
                (Owner::Prelude("Io"), "group") => {
                    self.lin.scoped_callees.insert(n, false);
                }
                (Owner::Prelude("Io"), "within" | "shielded") => {
                    self.lin.scoped_callees.insert(n, false);
                    self.lin.task_callees.insert(n);
                }
                (Owner::Prelude("Group"), "spawn") => {
                    self.lin.scoped_callees.insert(n, true);
                }
                _ => {}
            }
            self.std_fact(n, owner.name(), member);
            if let Some(f) = self.facts.std.get_mut(&n) {
                f.method = true;
            }
            // Only a receiver that may hold a resource is judged later.
            if matches!(owner, Owner::Prelude("Option" | "Result"))
                && self.env.holds_linear(&self.tab.resolve(bt)) != Tri::No
            {
                self.wrapped_calls.push(super::wrapped::WrappedCall {
                    callee: n,
                    receiver: bt.clone(),
                    method: member.to_string(),
                });
            }
        }
        self.take_receiver(n, sig);
        self.sig_value(n, member.to_string(), sig, Some(bt))
    }

    /// The signature of `member` of bound `b`'s interface with `Self` read
    /// as `bt` and the interface's own parameters as the bound's arguments:
    /// under `T: Into<String>`, `x.into()` is a `String` (decision GN-1).
    /// `iface_member` puts `Self` last among a signature's type
    /// parameters, after the interface's own.
    fn bound_sig(&self, bt: &Ty, member: &str, b: &Bound) -> Option<Sig> {
        let IfaceMember::Fn(sig) = self.env.iface_member(&b.iface, member) else {
            return None;
        };
        let self_id = sig.tparams.last()?;
        let map = |p: &ParamId| {
            if p == self_id {
                return Some(bt.clone());
            }
            (p.owner == self_id.owner && p.unit == self_id.unit)
                .then(|| b.args.get(p.index).cloned().unwrap_or(Ty::Unknown))
        };
        Some(Sig {
            params: sig
                .params
                .iter()
                .map(|p| Param {
                    ty: subst(&p.ty, &map, 0),
                    ..p.clone()
                })
                .collect(),
            result: subst(&sig.result, &map, 0),
            tparams: Vec::new(),
            receiver: sig.receiver.as_ref().map(|(m, t)| (*m, subst(t, &map, 0))),
        })
    }

    /// `e.find_cause<T>()` (spec section 9, design 019): typed
    /// `fn() -> Option<T>`. E0200 without exactly one type argument (UN-6),
    /// E0250 when `e` is not plain data (UN-8), E0350 when no `T` can
    /// occur inside `e`'s type.
    fn find_cause(&mut self, n: u32, bt: &Ty, span: Span) -> Ty {
        let Some(call) = self.frames.last().map(|f| f.node) else {
            return Ty::Unknown;
        };
        let args: Vec<u32> = self
            .ast
            .node_of(call, SyntaxKind::TypeArgs)
            .map(|a| {
                self.ast
                    .nodes(a)
                    .filter(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
                    .collect()
            })
            .unwrap_or_default();
        let [arg] = args[..] else {
            self.error(
                "call-type-argument-mismatch",
                span,
                format!(
                    "`find_cause` takes 1 type argument, the type to look for, and this gives {}: write `find_cause<T>()`",
                    args.len()
                ),
            );
            return Ty::Unknown;
        };
        let want = self.env.lower(&self.scope, arg);
        let result = Ty::Fn(
            Vec::new(),
            Box::new(Ty::prelude("Option", vec![want.clone()])),
        );
        let e = self.tab.resolve(bt);
        self.facts.causes.insert(n, (bt.clone(), want.clone()));
        if self.env.lost_param(&e) {
            return result;
        }
        if self.env.is_data(&e) == Tri::No {
            let en = self.name_of(&e);
            let inner = super::first_param(&e, 0)
                .filter(|p| self.env.is_data(&Ty::Param(p.clone())) == Tri::No)
                .map(|p| p.name.to_string());
            let why = match (&e, inner) {
                (Ty::Param(_), _) => format!("add the bound `{en}: Data`"),
                (_, Some(p)) => format!("`{p}` inside it is not: add the bound `{p}: Data`"),
                _ => "it holds a function, a `Seq`, a resource or a handle".to_string(),
            };
            self.error(
                "type-data-not-satisfied",
                span,
                format!("`find_cause` searches plain data, and `{en}` is not `Data`: {why}"),
            );
            return result;
        }
        // A union argument is E0200 where it is written (decision UN-2).
        if matches!(want, Ty::Unknown | Ty::Union(_)) || self.env.lost_param(&want) {
            return result;
        }
        // The type looked for is plain data too (DOC-SPEC 9).
        if self.env.is_data(&want) == Tri::No {
            let wn = self.name_of(&want);
            self.error(
                "type-data-not-satisfied",
                self.ast.span(arg),
                format!("`find_cause` looks for plain data, and `{wn}` is not `Data`: look for a type without functions, `Seq`s, resources or handles"),
            );
            return result;
        }
        if self.env.cause_occurs(&e, &want) == Tri::No {
            let (en, wn) = (self.name_of(&e), self.name_of(&want));
            self.error(
                "call-cause-type-unreachable",
                self.ast.span(arg),
                format!("no `{wn}` can occur inside `{en}`, so `find_cause<{wn}>()` would always be `None`: look for a type the value carries, or carry it in a field"),
            );
        }
        result
    }

    /// `u.member(…)` on a union `u` of members `ms` (spec section 9, design
    /// 019): the interface method every member implements, called through
    /// a `match` the compiler writes. A member's inherent method does not
    /// count (decision UN-4).
    fn union_call(&mut self, n: u32, ms: &[Ty], bt: &Ty, member: &str, span: Span) -> Ty {
        if self.env.lost_param(bt) {
            return Ty::Unknown;
        }
        let (cands, common) = self.union_ifaces(ms, member);
        if common.len() > 1 {
            let named: Vec<Option<Def>> = common.into_iter().map(Some).collect();
            self.ambiguous(member, &named, span);
            return Ty::Unknown;
        }
        let first = common.into_iter().next().or_else(|| cands.first().cloned());
        let Some(iface) = first else {
            let closed = ms
                .iter()
                .all(|m| matches!(m, Ty::Named(Def::Pkg { .. }, _)) && self.env.closed(m));
            if closed {
                let tn = self.name_of(bt);
                self.member_error(
                    bt,
                    member,
                    "name-member-unknown",
                    span,
                    format!(
                        "`{tn}` has no method `{member}`: a union has only the interface methods all its members implement"
                    ),
                );
            }
            return Ty::Unknown;
        };
        self.reaches_method(n, &iface, member);
        if let Some((code, why)) = self.union_lacks(ms, &iface, member) {
            self.error(code, span, why);
            return Ty::Unknown;
        }
        let b = match self.union_args(ms, bt, &iface, member) {
            Ok(b) => b,
            Err(why) => {
                self.error("call-union-signature-mismatch", span, why);
                return Ty::Unknown;
            }
        };
        self.bound_call(n, bt, member, &b, span)
    }

    /// The arguments a union's call of generic `iface`'s `member` is typed
    /// by: the first member's, when the signature is the same for every
    /// member once each member's arguments are substituted (decision
    /// GN-28). This generalises UN-7, which `union_lacks` checks first: a
    /// signature that mentions the interface's type arguments may differ by
    /// member, and then cannot run per member. `Err` names the first
    /// member, in the union's sorted order, whose signature differs from an
    /// earlier member's; a member with no decided arguments, or an
    /// undecided part, leaves the call undecided.
    fn union_args(&self, ms: &[Ty], bt: &Ty, iface: &Def, member: &str) -> Result<Bound, String> {
        let undecided = self.env.any_args(iface);
        let Some(bs) = ms
            .iter()
            .map(|m| self.env.implemented_as(m, iface))
            .collect::<Option<Vec<Bound>>>()
        else {
            return Ok(undecided);
        };
        let Some(sigs) = bs
            .iter()
            .map(|b| self.bound_sig(bt, member, b))
            .collect::<Option<Vec<Sig>>>()
        else {
            return Ok(undecided);
        };
        // Each member against every earlier one, so a member whose
        // arguments are undecided hides no definite difference.
        let members: Vec<(&Ty, &Sig)> = ms.iter().zip(&sigs).collect();
        let mut decided = true;
        for (j, &b) in members.iter().enumerate() {
            for &a in members.iter().take(j) {
                match sig_match(a.1, b.1) {
                    Ok(Tri::Yes) => {}
                    Ok(_) => decided = false,
                    Err(at) => return Err(self.sig_differs(iface, member, a, b, at)),
                }
            }
        }
        let Some(b0) = bs.first() else {
            return Ok(undecided);
        };
        Ok(if decided { b0.clone() } else { undecided })
    }

    /// E0351's message for a union whose member `b.0` gets a different
    /// signature of `iface`'s `member` than an earlier member `a.0` does:
    /// `at` is the index of the parameter that differs, or `None`
    /// for the result.
    fn sig_differs(
        &self,
        iface: &Def,
        member: &str,
        a: (&Ty, &Sig),
        b: (&Ty, &Sig),
        at: Option<usize>,
    ) -> String {
        let iname = self.env.def_name(self.unit, iface);
        let (n0, n1) = (self.name_of(a.0), self.name_of(b.0));
        let show = |t: &Ty| self.env.show_ty(self.unit, t);
        let what = match at.and_then(|i| a.1.params.get(i).zip(b.1.params.get(i))) {
            Some((x, y)) => format!(
                "takes `{}: {}` for `{n1}` but `{}: {}` for `{n0}`",
                y.name,
                show(&y.ty),
                x.name,
                show(&x.ty)
            ),
            None => format!(
                "returns `{}` for `{n1}` but `{}` for `{n0}`",
                show(&b.1.result),
                show(&a.1.result)
            ),
        };
        format!(
            "`{iname}.{member}` {what}, so it cannot be called on a union holding both: `match` on the union and call it on each member"
        )
    }

    /// The interfaces declaring `member` that some member of the union
    /// implements, in order, and those every member implements. An
    /// inherent method does not hide an interface's here: a union's
    /// methods are interface methods only (decision UN-4).
    fn union_ifaces(&self, ms: &[Ty], member: &str) -> (Vec<Def>, Vec<Def>) {
        let mut cands: Vec<Def> = Vec::new();
        let mut add = |d: Def| {
            if !cands.contains(&d) {
                cands.push(d);
            }
        };
        for m in ms {
            match self.env.member(m, member, true) {
                Found::Iface { iface: Some(d), .. } => add(d),
                Found::Bound(b) => add(b.iface),
                Found::Ambiguous(ifs) => ifs.into_iter().flatten().for_each(&mut add),
                _ => {}
            }
        }
        // Whether each interface has `member` is asked once, not once per
        // impl: a program has many impls of few interfaces (#47).
        let mut has: std::collections::HashMap<&Def, bool> = Default::default();
        let ids = self.env.impl_ids_for(ms);
        for e in ids.iter().filter_map(|&i| self.env.impls.get(i)) {
            let Some(d) = &e.iface else { continue };
            let found = *has
                .entry(d)
                .or_insert_with(|| matches!(self.env.iface_member(d, member), IfaceMember::Fn(_)));
            if found && ms.iter().any(|m| self.env.impl_applies(e, m) != Tri::No) {
                add(d.clone());
            }
        }
        let common = cands
            .iter()
            .filter(|d| {
                let b = self.env.any_args(d);
                ms.iter().all(|m| self.env.implements(m, &b) != Tri::No)
            })
            .cloned()
            .collect();
        (cands, common)
    }

    /// Why a union of members `ms` cannot reach `iface`'s `member`: the
    /// function takes `Self` beyond its receiver (decision UN-7), or a
    /// member does not implement `iface` (decision UN-11).
    fn union_lacks(&self, ms: &[Ty], iface: &Def, member: &str) -> Option<(&'static str, String)> {
        let iname = self.env.def_name(self.unit, iface);
        if let IfaceMember::Fn(raw) = self.env.iface_member(iface, member)
            && !self_only_receiver(&raw)
        {
            return Some((
                "call-union-signature-mismatch",
                if raw.receiver.is_some() {
                    format!(
                        "`{iname}.{member}` takes `Self` beyond its receiver, so it cannot be called on a union: `match` on the union and call it on each member"
                    )
                } else {
                    format!(
                        "`{iname}.{member}` takes `Self` as a parameter, not as a receiver, so a union cannot be its `Self`: `match` on the union and pass each member to it"
                    )
                },
            ));
        }
        let b = self.env.any_args(iface);
        let lacking = ms.iter().find(|m| self.env.implements(m, &b) == Tri::No)?;
        let mn = self.name_of(lacking);
        let fix = if matches!(lacking, Ty::Param(_)) {
            format!("add the bound `{mn}: {iname}`")
        } else {
            format!("write `impl {iname} for {mn}`")
        };
        Some((
            "call-union-method-missing",
            format!(
                "`{mn}` does not implement `{iname}`, so `{member}` cannot be called on a union holding it: {fix}, or `match` on the union"
            ),
        ))
    }

    /// The type of `x.member(…)` for `x` of a type parameter whose bound
    /// `b` declares `member` (design 018).
    fn bound_call(&mut self, n: u32, bt: &Ty, member: &str, b: &Bound, span: Span) -> Ty {
        self.reaches_bound(n, &b.iface, member);
        let Some(sig) = self.bound_sig(bt, member, b) else {
            return Ty::Unknown;
        };
        self.dispatch_fact(n, &b.iface, member, bt, sig.receiver.is_some());
        if sig.receiver.is_none() {
            let tn = self.name_of(bt);
            self.member_error(
                bt,
                member,
                "call-function-receiver-forbidden",
                span,
                format!(
                    "`{member}` is an associated function of the bound `{}`, not a method: write `{tn}.{member}(…)`",
                    self.env.show_ty(self.unit, &b.as_ty())
                ),
            );
            return Ty::Unknown;
        }
        self.dispatches_on(n, bt, &b.iface, member);
        if let Some((Mode::Mut, _)) = &sig.receiver {
            self.facts.mut_receivers.insert(n);
            self.mut_receiver(n, member);
            self.mut_self_call(n, &sig, member);
        }
        self.take_receiver(n, &sig);
        self.sig_value(n, member.to_string(), &sig, Some(bt))
    }

    /// `T.member` for type parameter `p` (design 018): an associated
    /// function of a bound, typed with `Self := T`. A method reached this
    /// way is a second spelling of `x.member(…)` (MB-8), and a name no
    /// bound declares is E0199: a type parameter's members are closed.
    pub(super) fn param_member(&mut self, n: u32, p: &ParamId, member: &str, span: Span) -> Ty {
        if !self.env.bounds_known(p) {
            return Ty::Unknown;
        }
        let t = Ty::Param(p.clone());
        let tn = p.name.to_string();
        let b = match self.env.member(&t, member, true) {
            Found::Bound(b) => b,
            // A blanket impl's arguments, as it applies to `T`.
            Found::Iface { iface: Some(d), .. } => self
                .env
                .implemented_as(&t, &d)
                .unwrap_or_else(|| self.env.any_args(&d)),
            Found::Ambiguous(ifs) => {
                self.ambiguous(member, &ifs, span);
                return Ty::Unknown;
            }
            _ => {
                let msg = format!(
                    "type parameter `{tn}` has no associated function `{member}`: it has only what its bounds declare"
                );
                let wanted = Wanted::path(self.is_callee(n));
                let cands = self.env.member_names(&t, wanted, self.module);
                self.unknown_member(&t, member, span, msg, &cands);
                return Ty::Unknown;
            }
        };
        self.reaches_bound(n, &b.iface, member);
        let Some(sig) = self.bound_sig(&t, member, &b) else {
            return Ty::Unknown;
        };
        self.dispatch_fact(n, &b.iface, member, &t, sig.receiver.is_some());
        if sig.receiver.is_some() {
            self.member_error(
                &t,
                member,
                "call-method-receiver-missing",
                span,
                format!(
                    "`{member}` is a method of `{tn}`: call it on its receiver, `x.{member}(…)`"
                ),
            );
            return Ty::Unknown;
        }
        self.dispatches_on(n, &t, &b.iface, member);
        self.sig_value(n, format!("{tn}.{member}"), &sig, None)
    }

    /// Nothing called `member` on `bt`: an idiom code, E0199 on a closed
    /// type, or silence on an open one.
    fn no_member(&mut self, n: u32, bt: &Ty, member: &str, span: Span, std_origin: bool) {
        // Built in on every plain data value (spec section 9).
        if member == "find_cause" {
            return;
        }
        // A literal receiver (`3.nope()`) is judged as its number type;
        // one whose type has the member through a package impl
        // (`3.twice()`) stays untyped, as before the type was closed.
        let lit = match self.literal_root(bt) {
            t @ Ty::Prim(_) if matches!(self.tab.shallow(bt), Ty::Var(_)) => Some(t),
            _ => None,
        };
        if lit.as_ref().is_some_and(|t| {
            !matches!(
                self.env.member(t, member, self.is_callee(n)),
                Found::Nothing
            )
        }) {
            self.std_unknown.insert(n);
            return;
        }
        // A refinement chain is judged at its root; a cyclic one (root
        // `Unknown`) stays silent beside the cycle's E0254.
        let base = lit.clone().unwrap_or_else(|| self.env.root(bt));
        let prelude = matches!(
            base,
            Ty::Named(Def::Prelude(_) | Def::Std(..), _) | Ty::Prim(_)
        );
        if prelude || std_origin {
            // An unmodelled prelude or std member: its `Unknown` result
            // still counts for the idioms.
            self.std_unknown.insert(n);
        }
        let idiom = METHOD_IDIOMS
            .iter()
            .find(|(m, _, _)| *m == member)
            .filter(|_| self.is_callee(n));
        if let Some((_, code, msg)) = idiom
            && (prelude || std_origin || self.env.closed(bt))
        {
            // Each site is its own mistake, as in the parser.
            self.error(code, span, (*msg).to_string());
            // The mistake is the root cause: no E0210 for what the
            // receiver leaves open (decision T-9d).
            self.tab.free_vars(bt, &mut self.quiet_vars);
        } else if let Ty::Param(p) = bt {
            // A type parameter has only what its bounds declare (GN-4).
            if !self.env.bounds_known(p) {
                return;
            }
            let names: Vec<String> = self
                .env
                .bounds(p)
                .iter()
                .map(|b| format!("`{}`", self.env.show_ty(self.unit, &b.as_ty())))
                .collect();
            let has = if names.is_empty() {
                "it has no bounds".to_string()
            } else {
                format!("its bounds are {}", names.join(", "))
            };
            let msg = format!(
                "type parameter `{}` has no field or method `{member}`: it has only what its bounds declare, and {has}",
                p.name
            );
            let cands = self.value_cands(n, bt);
            self.unknown_member(bt, member, span, msg, &cands);
        } else if self.env.closed(bt) || (base != *bt && self.env.closed(&base)) {
            // A refinement has its base's members and no others.
            // With its arguments: whether an impl applies depends on them.
            let tn = self.name_of(lit.as_ref().unwrap_or(bt));
            let mut cands = Vec::new();
            let msg = if matches!(bt, Ty::Unit) {
                format!("`()` has no field or method `{member}`")
            } else if matches!(bt, Ty::Tuple(_)) {
                format!(
                    "type `{tn}` has no field or method `{member}`: take a tuple apart with a pattern"
                )
            } else {
                cands = self.value_cands(n, lit.as_ref().unwrap_or(bt));
                format!("type `{tn}` has no field or method `{member}`")
            };
            self.unknown_member(bt, member, span, msg, &cands);
            self.tab.free_vars(bt, &mut self.quiet_vars);
        }
    }

    /// The type of a method `it` reached through a value: its instance
    /// when it takes `self`, E0199 for an associated function.
    fn receiver_call(&mut self, n: u32, bt: &Ty, member: &str, it: &Item, span: Span) -> Ty {
        // An impl function that does not match its interface has its E0230.
        if self.env.mismatched.contains(&(it.unit, it.node)) {
            return Ty::Unknown;
        }
        self.record_reach(n, it);
        let sig = self.env.item_sig(it);
        if it.kind == ItemKind::Fn && sig.receiver.is_some() {
            if let Some(receiver) = self.ast.nodes(n).next() {
                self.lin.known_receivers.insert(receiver);
            }
            if let Some((Mode::Mut, _)) = &sig.receiver {
                self.facts.mut_receivers.insert(n);
                self.mut_receiver(n, member);
                self.mut_self_call(n, &sig, member);
            }
            self.take_receiver(n, &sig);
            self.deprecated_method(n, bt, it, member, span);
            self.note_requires(n, it, true);
            return self.sig_value(n, member.to_string(), &sig, Some(bt));
        }
        let tn = self.head_name(bt);
        let noun = if it.kind == ItemKind::Const {
            "a constant"
        } else {
            "an associated function"
        };
        self.member_error(
            bt,
            member,
            "call-function-receiver-forbidden",
            span,
            format!("`{member}` is {noun} of type `{tn}`, not a method: write `{tn}.{member}`"),
        );
        Ty::Unknown
    }

    /// Records `t.forall` callee `n`'s `T`, for [`Walk::undecided_foralls`].
    fn forall_site(&mut self, n: u32) {
        let called = self
            .frames
            .last()
            .is_some_and(|p| p.kind == Some(SyntaxKind::CallExpr) && p.node != n);
        if !called {
            return;
        }
        let t = self
            .facts
            .targs
            .get(&n)
            .and_then(|vs| vs.iter().find(|(p, _)| &*p.name == "T"))
            .map(|(_, t)| t.clone());
        if let Some(t) = t {
            self.forall_sites.push((n, t));
        }
    }

    /// E0210 at each `t.forall` whose `T` nothing decided, once the file
    /// is typed and its literals defaulted (decision T-9c): the generator
    /// needs `T` before the body runs. None when an error fed `T` (a call
    /// that does not match), or an earlier E0210 bound `T`'s variables to
    /// `Unknown` (a `let y = x`). `T` then becomes `Unknown`.
    pub(super) fn undecided_foralls(&mut self) {
        for (n, t) in std::mem::take(&mut self.forall_sites) {
            let mut free = Vec::new();
            self.tab.free_vars(&t, &mut free);
            if free.is_empty() {
                continue;
            }
            if !self.quiet(&free) {
                self.error(
                    "call-type-argument-missing",
                    self.ast.span(n),
                    "cannot infer the type `t.forall` generates: write it, as in `t.forall<Int>(…)`"
                        .to_string(),
                );
            }
            for v in free {
                self.tab.bind(v, Ty::Unknown);
            }
        }
    }

    /// E0801 or E0821 for a call of method `it`, declared in a test file
    /// (`Package::test_use`).
    fn test_method(&mut self, it: &Item, member: &str, span: Span) {
        if let Some(code) = self.env.pkg.test_use(self.unit, it.unit) {
            self.error(code, span, crate::scope::test_use_message(code, member));
        }
    }

    /// E0400 when the receiver of `….member(…)`, a `mut self` method,
    /// cannot change: its root name is frozen (the scope walk's reason),
    /// or it is a temporary (decision MC-1).
    fn mut_receiver(&mut self, n: u32, member: &str) {
        if let Some(receiver) = self.ast.nodes(n).next() {
            self.mut_receiver_at(receiver, member);
        }
    }

    /// Records the receiver of `….member(…)`, a `mut self` method, with the
    /// method's receiver type: E0197 at another module's opaque refinement
    /// (decision RC-11), else E0700 at a refined place (decision IV-7).
    fn mut_self_call(&mut self, n: u32, sig: &Sig, member: &str) {
        if let (Some((Mode::Mut, t)), Some(receiver)) = (&sig.receiver, self.ast.nodes(n).next()) {
            self.mut_self_calls
                .push((receiver, t.clone(), member.to_string()));
        }
    }

    /// Records the receiver of `….member(…)` when the method takes
    /// `take self` (for E0410).
    fn take_receiver(&mut self, n: u32, sig: &Sig) {
        if matches!(sig.receiver, Some((Mode::Take, _)))
            && let Some(receiver) = self.ast.nodes(n).next()
        {
            self.take_receivers.insert(receiver);
        }
    }

    /// [`Self::mut_receiver`] for receiver expression `receiver`.
    fn mut_receiver_at(&mut self, receiver: u32, member: &str) {
        self.mut_receivers.insert(receiver);
        let mut root = receiver;
        while matches!(
            self.ast.kind(root),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            let Some(c) = self.ast.nodes(root).next() else {
                return;
            };
            root = c;
        }
        if self.ast.kind(root) == Some(SyntaxKind::NameExpr) {
            if let Some(name) = self.res.captured_mut.get(&root) {
                self.error(
                    "closure-capture-immutable",
                    self.ast.span(root),
                    format!(
                        "`{name}` is captured by this closure, which works on its own copy, so `{member}`, which takes `mut self`, cannot change it: return the new value from the closure instead"
                    ),
                );
                return;
            }
            let Some(f) = self.res.frozen.get(&root) else {
                return;
            };
            // A resource has one owner, so its owner may change it (spec
            // section 10, rule 8): the linearity pass, which knows who owns
            // what, drops this E0400 when the root is owned there.
            let held = self.lin.place_tys.get(&receiver).is_some_and(|t| {
                let t = self.tab.resolve(t);
                self.env.holds_linear(&t) == Tri::Yes
            });
            let mut d = Diagnostic::error(
                "name-binding-immutable",
                self.ast.span(root),
                format!(
                    "`{}` cannot be changed by `{member}`, which takes `mut self`: {}; only a `var` or a `mut` parameter can",
                    f.name, f.why
                ),
            );
            if let Some(r) = f.related {
                d.related.push(Related {
                    span: r,
                    message: format!("`{}` is bound here", f.name),
                });
            }
            if held {
                self.lin.held_mut.insert(receiver, d);
            } else {
                self.out.push(d);
            }
            return;
        }
        self.error(
            "name-temporary-immutable",
            self.ast.span(receiver),
            format!(
                "`{member}` takes `mut self`, and this receiver is a temporary value whose change would be lost: bind it with `var` first"
            ),
        );
    }

    /// E0170 when method `it`, reached through a method call, is
    /// deprecated and its clause is usable; the safe fix renames the
    /// member (design 012).
    fn deprecated_method(&mut self, n: u32, t: &Ty, it: &Item, member: &str, span: Span) {
        let Some(Some(repl)) = self.env.deps.by_decl.get(&(it.unit, it.node)) else {
            return;
        };
        // Test files are exempt (DOC-SPEC 5).
        if self.env.pkg.is_test(self.unit) {
            return;
        }
        // A deprecated method's call to itself is not a use (AT-19).
        let (own, at) = (self.ast.span(it.node), self.ast.span(n));
        if self.unit == it.unit && own.start <= at.start && at.end <= own.end {
            return;
        }
        // A private method used from another module already has its E0197.
        if !it.public && self.env.module_of(it.unit) != Some(self.module) {
            return;
        }
        let tn = self.head_name(t);
        let written = format!("{tn}.{member}");
        let mut d = Diagnostic::error(
            "name-function-deprecated",
            span,
            crate::scope::deprecated_message(&written, repl.message.as_deref()),
        );
        if let Some((p, added)) = repl
            .migration
            .as_deref()
            .and_then(|mig| self.method_inline(n, mig))
        {
            let mut title = format!("replace the call with the body of `{written}`");
            for path in added {
                title = format!("{title} and import `{path}`");
            }
            d.fixes.push(agl_syntax::diag::Fix {
                title,
                applicability: p.applicability,
                edits: p.edits,
            });
        }
        self.out.push(d);
    }

    /// The inline fix of a deprecated method call at `n` (the call or its
    /// `x.m` callee), with the imports it adds, as the function path's
    /// (`scope.rs` `deprecated_use`) does. A name the body would import is
    /// checked against the file's imports and items, not against the
    /// unresolved names the scope walk saw.
    fn method_inline(
        &self,
        n: u32,
        mig: &crate::inline::Migration,
    ) -> Option<(crate::inline::Planned, Vec<String>)> {
        use crate::inline;
        let ast = &self.ast;
        let (call, field) = match ast.kind(n)? {
            SyntaxKind::CallExpr => (n, ast.nodes(n).next()?),
            SyntaxKind::FieldExpr => (*inline::ancestors(ast, n).last()?, n),
            _ => return None,
        };
        if ast.kind(call) != Some(SyntaxKind::CallExpr) || ast.nodes(call).next() != Some(field) {
            return None;
        }
        let receiver = ast.nodes(field).next()?;
        let imports = self.env.imports.get(self.unit)?;
        let table = self.env.table(self.module)?;
        let caller = inline::Caller {
            pkg: self.env.pkg,
            unit: self.unit,
            module: self.module,
            table,
            imports,
        };
        let names = &self.env.deps.names;
        let t = inline::texts(&caller, mig, |h| names.bound_at(ast, self.unit, call, h))?;
        let site = inline::Site {
            ast,
            unit: self.unit,
            module: self.module,
            call,
            receiver: Some(receiver),
            names,
            imports,
            generic: &self.env.deps.generic,
        };
        let mut planned = inline::plan(&site, mig, &t.texts)?;
        let mut added = Vec::new();
        for (path, seg) in &t.adds {
            if imports.by_name.contains_key(seg) || table.lower.contains_key(seg) {
                return None;
            }
            planned
                .edits
                .extend(crate::scope::import_edits(ast, imports, path, None));
            added.push(path.clone());
        }
        Some((planned, added))
    }

    /// The type of `T.member` for package type `ty` of module `m`.
    pub(super) fn type_member(
        &mut self,
        n: u32,
        m: usize,
        ty: &str,
        member: &str,
        span: Span,
    ) -> Ty {
        let t = Ty::Named(
            Def::Pkg {
                module: m,
                name: std::rc::Rc::from(ty),
            },
            Vec::new(),
        );
        // A user's own `of` in an inherent `impl` wins over the built-in.
        let own_of = self
            .env
            .table(m)
            .and_then(|tb| tb.methods.get(ty))
            .is_some_and(|ms| ms.contains_key("of"));
        if member == "of"
            && !own_of
            && let Some(of) = self.refinement_of(n, m, ty, &t)
        {
            return of;
        }
        // A refinement's type path reaches its own level's items first;
        // a deeper level's only as the second spelling of a method call
        // (decision SB-6b).
        let found = if member != "of" && self.env.refinement_base(&t).is_some() {
            match self.env.member_here(&t, member) {
                Found::Nothing => {
                    let found = self.env.member(&t, member, true);
                    if self.deeper_path_member(n, &t, &found, member, span) {
                        return Ty::Unknown;
                    }
                    found
                }
                found => found,
            }
        } else {
            self.env.member(&t, member, true)
        };
        let (it, iface) = match found {
            Found::Own(it) => {
                self.private_member(&t, member, &it, span);
                self.test_method(&it, member, span);
                (it, None)
            }
            Found::Iface {
                item,
                iface,
                module,
            } => {
                self.iface_private(&t, member, iface.as_ref(), module, span);
                let Some(it) = item else { return Ty::Unknown };
                (it, iface)
            }
            Found::Ambiguous(ifaces) => {
                // Two associated functions of one name are the second
                // `impl`'s E0220 (spec section 6, decision MB-9).
                let takes_self = ifaces.iter().flatten().next().is_some_and(|d| {
                    matches!(self.env.iface_member(d, member), IfaceMember::Fn(s) if s.receiver.is_some())
                });
                if takes_self {
                    self.ambiguous(member, &ifaces, span);
                }
                return Ty::Unknown;
            }
            _ => {
                // `of` of a generic refinement is not modelled yet: it
                // stays untyped.
                if self.env.refinement_base(&t).is_some() {
                    if member != "of" {
                        self.refinement_path_member(n, &t, member, span);
                    }
                } else if self.env.closed(&t) {
                    let tn = self.head_name(&t);
                    let msg =
                        format!("type `{tn}` has no associated function or constant `{member}`");
                    let wanted = Wanted::path(self.is_callee(n));
                    let cands = self.env.member_names(&t, wanted, self.module);
                    self.unknown_member(&t, member, span, msg, &cands);
                }
                return Ty::Unknown;
            }
        };
        if it.kind == ItemKind::Const {
            self.record_reach(n, &it);
            return self.env.const_type(&it);
        }
        if self.env.mismatched.contains(&(it.unit, it.node)) {
            return Ty::Unknown;
        }
        self.record_reach(n, &it);
        let sig = self.env.item_sig(&it);
        if sig.receiver.is_none() {
            self.note_requires(n, &it, false);
            let t = self.sig_value(n, format!("{ty}.{member}"), &sig, None);
            self.static_site(n, &sig, Some((it.unit, it.node)));
            return t;
        }
        // One spelling for a method call (decision MB-8). Called, the
        // fix waits for the receiver's type.
        if self.is_callee(n)
            && let Some(call) = self.frames.last().map(|f| f.node)
        {
            self.path_calls.insert(
                call,
                PathCall {
                    member: member.to_string(),
                    span,
                    callee: n,
                    args: Vec::new(),
                    shape_ok: true,
                    deferred: false,
                    list: None,
                    sites_from: self.refine_sites.len(),
                    kind: PathKind::Type { t, item: it, iface },
                },
            );
            return Ty::Unknown;
        }
        let tn = self.head_name(&t);
        self.member_error(
            &t,
            member,
            "call-method-receiver-missing",
            span,
            format!("`{member}` is a method of `{tn}`: call it on a value, `x.{member}(…)`"),
        );
        Ty::Unknown
    }

    /// E0197 for a method of interface `iface` that the use may not see.
    fn iface_private(
        &mut self,
        t: &Ty,
        member: &str,
        iface: Option<&Def>,
        module: usize,
        span: Span,
    ) {
        let Some(d) = iface else { return };
        if self.env.iface_visible(d, self.module) {
            return;
        }
        let iname = self.env.def_name(self.unit, d);
        let path = self.module_path(module);
        self.member_error(
            t,
            member,
            "name-interface-private",
            span,
            format!(
                "`{member}` comes from interface `{iname}`, which is private to module `{path}`"
            ),
        );
    }

    /// E0220: method `member` comes from two or more interfaces.
    fn ambiguous(&mut self, member: &str, ifaces: &[Option<Def>], span: Span) {
        // Entries whose interface does not lower share one `None`, so at
        // most one of them is here.
        let names: Vec<String> = ifaces
            .iter()
            .flatten()
            .map(|d| format!("`{}`", self.env.def_name(self.unit, d)))
            .collect();
        let first = ifaces
            .iter()
            .flatten()
            .next()
            .map(|d| self.env.def_name(self.unit, d))
            .unwrap_or_default();
        // Each call site needs its own rewrite.
        let msg = format!(
            "`{member}` is a method of {}: call it as `{first}.{member}(…)` to choose",
            listed(&names)
        );
        self.error("call-method-ambiguous", span, msg);
    }

    /// A type's name without its arguments.
    pub(super) fn head_name(&self, t: &Ty) -> String {
        match t {
            Ty::Named(d, _) => self.env.def_name(self.unit, d),
            other => self.name_of(other),
        }
    }

    /// `R.of` for package refinement `R`: `fn(value: B) -> Option<R>`,
    /// with `B` its base (DOC-SPEC 12, design 013). `None` when `t` is no
    /// refinement, or a generic one, whose `.of` stays open.
    fn refinement_of(&mut self, n: u32, m: usize, ty: &str, t: &Ty) -> Option<Ty> {
        // A `pub opaque` refinement's `.of` from another module has the
        // walk's E0197 (decision VA-8).
        if m != self.module && self.opaque_elsewhere(t) {
            return Some(Ty::Unknown);
        }
        let (unit, decl) = self.env.type_decl(m, ty)?;
        let ast = self.env.ast(unit)?;
        if ast.node_of(decl, SyntaxKind::TypeParams).is_some() {
            return None;
        }
        let base = self.of_param(t)?;
        self.facts
            .refine_of
            .insert(n, super::RefineOf::Pkg { unit, decl });
        self.of_sites.push((n, unit, decl));
        let sig = of_sig(base, t.clone());
        Some(self.sig_value(n, format!("{ty}.of"), &sig, None))
    }

    /// What refinement `t`'s `.of` takes (DOC-SPEC 12, decision SR-Gb): its
    /// root, since its check covers every level of the chain; or, walking
    /// down from `t`, the first level that is an opaque refinement of
    /// another module, whose values only its home module makes. `None`
    /// when `t` is no refinement.
    fn of_param(&self, t: &Ty) -> Option<Ty> {
        let mut level = self.env.refinement_base(t)?;
        for _ in 0..crate::types::MAX_DEPTH {
            if self.opaque_elsewhere(&level) {
                return Some(level);
            }
            match self.env.refinement_base(&level) {
                Some(below) => level = below,
                None => return Some(level),
            }
        }
        Some(level)
    }

    /// Each `json.decode<T>` call checks every package refinement `T`
    /// holds, through its fields, variants, bases and type arguments, as
    /// `R.of` does (DOC-SPEC 13): it reaches each, so a constant read in
    /// their bounds is E0260 when it reaches the call (decision TL-11d).
    /// A type parameter `T` holds is recorded too: each instance of the
    /// function decodes its type argument (decision TL-11e). It also runs
    /// the clause of each record type it holds, as `t.forall<T>` does
    /// (design 937).
    pub(super) fn decode_reach(&mut self) {
        let mut calls: Vec<u32> = self.facts.makers().collect();
        calls.sort_unstable();
        for n in calls {
            let Some(t) = self
                .facts
                .targs
                .get(&n)
                .and_then(|ps| ps.iter().find(|(p, _)| &*p.name == "T"))
                .map(|(_, t)| self.tab.settle(t))
            else {
                continue;
            };
            let span = self.ast.span(n);
            let held = decode_refines(self.env, t);
            for (unit, decl) in held.refines {
                let taken = false;
                self.reach
                    .push((span, super::Reach::Refine { unit, decl, taken }));
            }
            for inv in held.records.iter().filter_map(|t| self.env.invariant(t)) {
                let (unit, decl, how) = (inv.unit, inv.decl, super::How::Decoded);
                self.reach
                    .push((span, super::Reach::Record { unit, decl, how }));
            }
            for p in held.params {
                self.reach.push((span, super::Reach::DecodeParam(p)));
            }
        }
    }

    /// Each node naming a package generic function, called or named as a
    /// value: an instance, which decodes each type argument its function
    /// decodes a type parameter as (decision TL-11e).
    pub(super) fn instance_reach(&mut self) {
        let mut sites: Vec<u32> = self
            .facts
            .targs
            .keys()
            .copied()
            .filter(|n| {
                self.facts
                    .items
                    .get(n)
                    .is_some_and(|it| it.kind == ItemKind::Fn)
            })
            .collect();
        sites.sort_unstable();
        for n in sites {
            let (Some(&callee), Some(targs)) = (self.facts.items.get(&n), self.facts.targs.get(&n))
            else {
                continue;
            };
            let targs: Vec<(ParamId, Ty)> = targs
                .iter()
                .map(|(p, t)| (p.clone(), self.tab.settle(t)))
                .collect();
            let taken = !self.called.contains(&n);
            self.reach.push((
                self.ast.span(n),
                super::Reach::Instance {
                    callee,
                    targs,
                    taken,
                },
            ));
        }
    }
}

/// What a decoded type holds, through its fields, variants, bases and type
/// arguments: declarations by unit and node.
#[derive(Default)]
pub(crate) struct Held {
    /// The package refinements.
    pub(crate) refines: Vec<(usize, u32)>,
    /// The records with an invariant, one instance of each declaration.
    pub(crate) records: Vec<Ty>,
    /// The type parameters: each instance decodes their arguments too.
    pub(crate) params: Vec<ParamId>,
}

/// What a `json.decode` of `t` checks (DOC-SPEC 13).
pub(crate) fn decode_refines(env: &crate::types::Env<'_>, t: Ty) -> Held {
    let mut held = Held::default();
    // A package type is walked once per declaration: its type arguments
    // are walked on their own, and a type that nests itself at growing
    // arguments (`B<List<T>>` in `B<T>`) would otherwise never end.
    // `visited` is a backstop.
    let mut seen: std::collections::HashSet<Ty> = std::collections::HashSet::new();
    let mut decls: std::collections::HashSet<(usize, Rc<str>)> = std::collections::HashSet::new();
    let mut visited = 0usize;
    let mut work = vec![(t, 0)];
    while let Some((t, depth)) = work.pop() {
        let fresh = match &t {
            Ty::Named(Def::Pkg { module, name }, _) => decls.insert((*module, name.clone())),
            _ => seen.insert(t.clone()),
        };
        if depth > crate::types::MAX_DEPTH || visited >= DECODE_WALK_LIMIT || !fresh {
            continue;
        }
        visited += 1;
        let mut parts: Vec<Ty> = Vec::new();
        match &t {
            Ty::Named(Def::Pkg { module, name }, args) => {
                if let Some(base) = env.refinement_base(&t) {
                    held.refines.extend(env.type_decl(*module, name));
                    // A package refinement base is reached through this
                    // refinement's own edge to it.
                    let pkg = matches!(&base, Ty::Named(Def::Pkg { .. }, _))
                        && env.refinement_base(&base).is_some();
                    if !pkg {
                        parts.push(base);
                    }
                } else {
                    if env.invariant(&t).is_some() {
                        held.records.push(t.clone());
                    }
                    let fields = env.fields(&t).into_iter().flatten();
                    parts.extend(fields.map(|(_, ft)| ft));
                    parts.extend(env.payloads(&t).into_iter().flatten());
                }
                parts.extend(args.iter().cloned());
            }
            Ty::Named(_, args) | Ty::Tuple(args) => parts.extend(args.iter().cloned()),
            Ty::Param(p) => held.params.push(p.clone()),
            _ => {}
        }
        work.extend(parts.into_iter().map(|p| (p, depth + 1)));
    }
    held
}

impl Walk<'_, '_> {
    /// `T.Upper` for package type `ty` of module `m`: variants are
    /// written bare (or `m.Variant`), so this is E0199 on a closed type.
    pub(super) fn type_upper_member(&mut self, m: usize, ty: &str, member: &str, span: Span) -> Ty {
        let t = Ty::Named(
            Def::Pkg {
                module: m,
                name: std::rc::Rc::from(ty),
            },
            Vec::new(),
        );
        if !self.env.closed(&t) {
            return Ty::Unknown;
        }
        let tn = self.head_name(&t);
        let own = self
            .env
            .table(m)
            .and_then(|tb| tb.ctors.get(member))
            .is_some_and(|c| {
                self.env
                    .ast(c.unit)
                    .and_then(|a| a.upper(c.owner).map(|u| a.text(u) == ty))
                    .unwrap_or(false)
            });
        let msg = if own {
            format!("a variant is not a member of its type: write `{member}`, not `{tn}.{member}`")
        } else {
            format!("type `{tn}` has no member `{member}`")
        };
        self.member_error(&t, member, "name-member-unknown", span, msg);
        Ty::Unknown
    }

    /// E0197 for an inherent method or constant that is not `pub`, used
    /// outside its module.
    /// Whether item `it` is visible here: public, or this module's own.
    fn visible(&self, it: &Item) -> bool {
        it.public || self.env.module_of(it.unit) == Some(self.module)
    }

    fn private_member(&mut self, t: &Ty, member: &str, it: &Item, span: Span) {
        if self.visible(it) {
            return;
        }
        let home = self.env.module_of(it.unit);
        let tn = self.head_name(t);
        let path = home.map(|m| self.module_path(m)).unwrap_or_default();
        let noun = match it.kind {
            ItemKind::Fn => "method",
            k => k.noun(),
        };
        self.member_error(
            t,
            member,
            "name-member-private",
            span,
            format!(
                "`{tn}.{member}` is private to module `{path}`; mark the {noun} `pub` there to use it here"
            ),
        );
    }

    fn owner_module(&self, t: &Ty) -> Option<usize> {
        match t {
            Ty::Named(Def::Pkg { module, .. }, _) => Some(*module),
            _ => None,
        }
    }

    fn module_path(&self, m: usize) -> String {
        self.env
            .pkg
            .modules
            .get(m)
            .map(|x| x.path.clone())
            .unwrap_or_default()
    }

    /// Reports one member diagnostic per (type, member, message) per
    /// file: the same mistake about one member is one root cause.
    fn member_error(&mut self, t: &Ty, member: &str, code: &'static str, span: Span, msg: String) {
        let head = self.head_name(t);
        if self
            .member_seen
            .insert((head, member.to_string(), msg.clone()))
        {
            self.error(code, span, msg);
        } else {
            self.member_repeats.push(span);
        }
    }

    /// `name-member-unknown` with `msg` at the member name `span`, listing
    /// the names in `cands` closest to `member` and offering the nearest
    /// as a review fix (decisions NM-1, NM-3). One with the fix is at every
    /// site (NM-4); one without folds through [`Self::member_error`].
    fn unknown_member(&mut self, t: &Ty, member: &str, span: Span, msg: String, cands: &[String]) {
        let near = crate::closest::closest(member, cands.iter().map(String::as_str));
        let Some(first) = near.first().cloned() else {
            self.member_error(t, member, "name-member-unknown", span, msg);
            return;
        };
        let names: Vec<String> = near.iter().map(|n| format!("`{n}`")).collect();
        let msg = match names.as_slice() {
            [one] => format!("{msg}; the closest member is {one}"),
            [init @ .., last] => {
                format!(
                    "{msg}; the closest members are {} and {last}",
                    init.join(", ")
                )
            }
            [] => msg,
        };
        let edit = Edit {
            span,
            replace: first.clone(),
        };
        let d = Diagnostic::error("name-member-unknown", span, msg).with_fix(
            format!("use `{first}`"),
            Applicability::Review,
            vec![edit],
        );
        self.out.push(d);
    }

    /// The names a use of `member` at node `n` on a value of type `t`
    /// could have meant: methods in a call, fields otherwise (NM-2).
    fn value_cands(&self, n: u32, t: &Ty) -> Vec<String> {
        let wanted = if self.is_callee(n) {
            Wanted::Methods
        } else {
            Wanted::Fields
        };
        self.env.member_names(t, wanted, self.module)
    }
}

/// `a`, `both a and b`, or `a, b and c`.
pub(in crate::types) fn listed(names: &[String]) -> String {
    match names {
        [a, b] => format!("both {a} and {b}"),
        [init @ .., last] if !init.is_empty() => format!("{} and {last}", init.join(", ")),
        _ => names.join(""),
    }
}

/// Interface paths and the MB-8 fix (design 015).
impl Walk<'_, '_> {
    /// The interface a path base names: `Some(None)` for a private one
    /// of another module, which has the scope walk's E0197.
    pub(super) fn iface_path(&self, base: u32) -> Option<Option<Def>> {
        match self.ast.kind(base)? {
            SyntaxKind::NameExpr => {
                let name = self.ast.text(self.ast.upper(base)?);
                if let Some(it) = self.env.table(self.module)?.types.get(name) {
                    return (it.kind == ItemKind::Interface).then(|| {
                        Some(Def::Pkg {
                            module: self.module,
                            name: Rc::from(name),
                        })
                    });
                }
                let param = self
                    .scope
                    .tparams
                    .iter()
                    .any(|(_, ps)| ps.iter().any(|p| p == name));
                if param {
                    return None;
                }
                let (i, _) = PRELUDE_IFACE_METHODS.iter().find(|(i, _)| *i == name)?;
                Some(Some(Def::Prelude(i)))
            }
            SyntaxKind::FieldExpr => {
                let inner = self.ast.nodes(base).next()?;
                let t = self.ast.tokens(base).last()?;
                if self.ast.token(t)?.kind != TokenKind::Upper {
                    return None;
                }
                let name = self.ast.text(t);
                let m = match self.import_of(inner) {
                    Some(Target::Module(m)) => m,
                    // `stream.Source.fill(…)` (decision SL-28).
                    Some(Target::Std(sm)) => {
                        let (m, n) = crate::std_lib::STD_INTERFACES
                            .iter()
                            .find(|(m, n)| *m == sm.name && *n == name)?;
                        return Some(Some(Def::Std(m, n)));
                    }
                    _ => return None,
                };
                let it = self.env.table(m)?.types.get(name)?;
                if it.kind != ItemKind::Interface {
                    return None;
                }
                let visible = m == self.module || it.public;
                Some(visible.then(|| Def::Pkg {
                    module: m,
                    name: Rc::from(name),
                }))
            }
            _ => None,
        }
    }

    /// The type of `I.member`: a function whose parameter 0 is the
    /// receiver, with `Self` and the interface's parameters free, settled
    /// by [`Self::resolve_path`] once the arguments are typed.
    pub(super) fn iface_member_value(&mut self, n: u32, d: &Def, member: &str, span: Span) -> Ty {
        let iname = self.env.def_name(self.unit, d);
        let ity = Ty::Named(d.clone(), Vec::new());
        let sig = match self.env.iface_member(d, member) {
            IfaceMember::Fn(sig) => sig,
            IfaceMember::Law => {
                let msg = format!(
                    "`{member}` is a law of `{iname}`: the test runner checks it, and nothing calls it"
                );
                self.member_error(&ity, member, "name-member-unknown", span, msg);
                return Ty::Unknown;
            }
            IfaceMember::Nothing => {
                let msg = format!("interface `{iname}` has no method `{member}`");
                let cands = self.env.iface_fn_names(d);
                self.unknown_member(&ity, member, span, msg, &cands);
                return Ty::Unknown;
            }
        };
        let call = self.frames.last().map(|f| f.node);
        let (true, Some(call)) = (self.is_callee(n), call) else {
            let (code, msg) = if sig.receiver.is_some() {
                (
                    "name-method-value-forbidden",
                    format!(
                        "`{member}` is a method of interface `{iname}`, and a method is not a value: call it on a value, or wrap the call in `fn(…) {{ … }}`"
                    ),
                )
            } else {
                (
                    "call-method-receiver-missing",
                    format!(
                        "`{iname}.{member}` needs the type that implements `{iname}`: write `T.{member}`"
                    ),
                )
            };
            self.member_error(&ity, member, code, span, msg);
            return Ty::Unknown;
        };
        let vars: Vec<(ParamId, Ty)> = sig
            .tparams
            .iter()
            .map(|p| (p.clone(), self.tab.fresh(Origin::Param)))
            .collect();
        let map = |p: &ParamId| vars.iter().find(|(q, _)| q == p).map(|(_, v)| v.clone());
        let self_ty = vars.last().map_or(Ty::Unknown, |(_, v)| v.clone());
        // `Add.add(p, q)` at a refinement computes at its base (DOC-SPEC 12).
        if let Ty::Var(x) = self_ty
            && super::super::bounds::is_arithmetic(d)
        {
            self.arith_vars.insert(x);
        }
        self.dispatch_fact(n, d, member, &self_ty, false);
        self.facts.targs.insert(n, vars.clone());
        self.targ_site(n, &format!("{iname}.{member}"), Vec::new(), Vec::new());
        let mut params: Vec<Param> = Vec::new();
        if let Some((mode, rt)) = &sig.receiver {
            params.push(Param {
                node: 0,
                name: "self".to_string(),
                labeled: false,
                mode: *mode,
                ty: subst(rt, &map, 0),
            });
        }
        let receiver = sig.receiver.as_ref().map(|(m, _)| *m);
        params.extend(sig.params.iter().map(|p| Param {
            ty: subst(&p.ty, &map, 0),
            ..p.clone()
        }));
        let result = subst(&sig.result, &map, 0);
        let ty = Ty::Fn(
            params.iter().map(|p| (p.mode, p.ty.clone())).collect(),
            Box::new(result.clone()),
        );
        let rest = params
            .iter()
            .skip(usize::from(receiver.is_some()))
            .map(|p| p.ty.clone())
            .collect();
        self.callees.insert(
            n,
            Callee {
                name: format!("{iname}.{member}"),
                params,
                result: result.clone(),
                // With no receiver, `Self` joins its values at the
                // arguments as a function's type parameter does (RC-8b), so
                // `Mix.mix(lw, xs)` meets `xs: List<Word>` (IV-22k).
                targs: if receiver.is_none() {
                    vec![self_ty.clone()]
                } else {
                    Vec::new()
                },
                written: None,
                decl: Vec::new(),
            },
        );
        self.path_calls.insert(
            call,
            PathCall {
                member: member.to_string(),
                span,
                callee: n,
                args: Vec::new(),
                shape_ok: true,
                deferred: false,
                list: None,
                sites_from: self.refine_sites.len(),
                kind: PathKind::Iface {
                    iface: d.clone(),
                    self_ty,
                    receiver,
                    params: rest,
                    result,
                },
            },
        );
        ty
    }

    /// Keeps type argument list `at`, of `given` types, written at pending
    /// interface path call `call`; false when `call` is not one.
    pub(super) fn iface_path_list(&mut self, call: u32, at: Span, given: usize) -> bool {
        match self.path_calls.get_mut(&call) {
            Some(pc) if matches!(pc.kind, PathKind::Iface { .. }) => {
                pc.list = Some((at, given));
                true
            }
            _ => false,
        }
    }

    /// Keeps the typed arguments of a pending path call; `kids` are the
    /// `ArgList`'s, whose `CallExpr` is the open frame.
    pub(super) fn path_args(&mut self, kids: &[(u32, Ty)]) {
        let call = self.frames.last().map(|f| f.node);
        if let Some(pc) = call.and_then(|c| self.path_calls.get_mut(&c)) {
            pc.args = kids.to_vec();
        }
    }

    /// The type of a path call `call` now that its arguments are typed.
    pub(super) fn resolve_path(&mut self, call: u32, pc: PathCall) -> Ty {
        match pc.kind {
            PathKind::Type {
                ref t,
                item,
                ref iface,
            } => {
                let m = pc.member.as_str();
                let tn = self.head_name(t);
                let first = self
                    .positional_first(&pc.args)
                    .map(|(a, at)| (a, self.tab.resolve(&at)));
                let reach = first
                    .as_ref()
                    .and_then(|(_, at)| self.short_form_reaches(at, m, &item));
                let fits = first.as_ref().is_some_and(|(_, at)| {
                    !self.deprecated(&item) && self.args_fit(&item, at, &pc.args)
                });
                // The short form reaches another method, or none for sure:
                // the interface path is the call's spelling (SB-6c).
                if let (Some(Reach::Other | Reach::Ambiguous), Some(d)) = (reach, iface) {
                    let iname = self.env.def_name(self.unit, d);
                    // `I.m(x)` takes a receiver below `T` as `T`'s impl.
                    let level = match (t, &first) {
                        (Ty::Named(h, _), Some((_, at))) => self.env.level_at(at, h),
                        _ => None,
                    };
                    let fits = level.is_some_and(|l| {
                        !self.deprecated(&item) && self.args_fit(&item, &l, &pc.args)
                    });
                    // `I.m(x)` settles `Self` at `x`'s type, which must
                    // take the interface (DOC-SPEC 12).
                    let takes = first.as_ref().is_none_or(|(_, at)| self.takes_iface(at, d));
                    let fix = (fits && takes)
                        .then(|| self.iface_fix(pc.callee, d, m))
                        .flatten();
                    let msg = if takes {
                        format!(
                            "`{m}` is a method of `{tn}` from `{iname}`, and `x.{m}(…)` does not reach it: call it as `{iname}.{m}(x)`"
                        )
                    } else {
                        format!(
                            "`{m}` is a method of `{tn}` from `{iname}`, and `x.{m}(…)` does not reach it"
                        )
                    };
                    self.path_error(t, m, pc.span, msg, fix);
                    return Ty::Unknown;
                }
                let fix = match (reach, first) {
                    (Some(Reach::Same), Some((a, _))) if fits => self
                        .receiver_fix(call, pc.callee, a, m, &pc.args)
                        .map(|e| (format!("call `{m}` on its receiver"), e)),
                    _ => None,
                };
                let msg =
                    format!("`{m}` is a method of `{tn}`: call it on its receiver, `x.{m}(…)`");
                self.path_error(t, m, pc.span, msg, fix);
                Ty::Unknown
            }
            PathKind::Deeper(ref d) => {
                self.deeper_report(pc.callee, d, &pc.member, pc.span, Some(&pc.args));
                Ty::Unknown
            }
            PathKind::Std { ref t, ref sig } => {
                let fix = self.positional_first(&pc.args).and_then(|(a, at)| {
                    let at = self.literal_type(self.env.root(&self.tab.resolve(&at)));
                    let same = Owner::of(&at).is_some() && Owner::of(&at) == Owner::of(t);
                    (same && self.sig_fits(sig, &at, &pc.args))
                        .then(|| self.receiver_fix(call, pc.callee, a, &pc.member, &pc.args))
                        .flatten()
                });
                let tn = self.head_name(t);
                let msg = format!(
                    "`{}` is a method of `{tn}`: call it on its receiver, `x.{}(…)`",
                    pc.member, pc.member
                );
                let label = format!("call `{}` on its receiver", pc.member);
                self.path_error(t, &pc.member, pc.span, msg, fix.map(|e| (label, e)));
                Ty::Unknown
            }
            PathKind::Iface { .. } => {
                // A path call with a diagnostic leaves its type arguments
                // open without a second one (decision T-9d).
                let (before, callee) = (self.out.len(), pc.callee);
                let t = self.resolve_iface(call, pc);
                if self.out.len() > before
                    && let Some(vs) = self.facts.targs.get(&callee)
                {
                    for (_, v) in vs {
                        self.tab.free_vars(v, &mut self.quiet_vars);
                    }
                }
                t
            }
        }
    }

    /// `T.member` for a prelude type `T` whose members section 13 lists
    /// (design 027): an associated function is typed from its signature; a
    /// method is a second spelling (E0199, with a fix once the call's
    /// arguments are typed); a name the listing lacks stays `Unknown`.
    /// E0199 for `R.member`, through the type path of refinement `r`, when
    /// neither `R.of` nor an item of `R`'s own `impl`s is `member`: a
    /// refinement's path reaches nothing of its base, whose functions make
    /// base values (decision SB-6). When the base's path has the member,
    /// the message names it. A base that is not closed says nothing. `n`
    /// is the path node.
    pub(super) fn refinement_path_member(&mut self, n: u32, r: &Ty, member: &str, span: Span) {
        let root = self.env.root(r);
        if !self.env.closed(&root) {
            return;
        }
        let int_const = matches!(&root, Ty::Prim(p) if p.int_range().is_some())
            && matches!(member, "min_value" | "max_value");
        let base_has = int_const
            || self
                .env
                .std
                .member(&root, member)
                .is_some_and(|s| s.receiver.is_none())
            || match self.env.member(&root, member, true) {
                Found::Own(it) => {
                    it.kind == ItemKind::Const || self.env.item_sig(&it).receiver.is_none()
                }
                _ => false,
            };
        let rn = self.head_name(r);
        let bn = self.head_name(&root);
        if base_has {
            let message = format!(
                "type `{rn}` has no associated function or constant `{member}`: a refinement's type path reaches only `of` and its own items, and `{bn}.{member}` is its base's"
            );
            self.member_error(r, member, "name-member-unknown", span, message);
        } else {
            let message = format!("type `{rn}` has no associated function or constant `{member}`");
            let wanted = Wanted::path(self.is_callee(n));
            let mut cands = self.env.member_names(r, wanted, self.module);
            // A refinement's path always reaches `of` (DOC-SPEC 12).
            cands.push("of".to_string());
            self.unknown_member(r, member, span, message, &cands);
        }
    }

    /// E0199 at `R.member`, path node `n`, when the chain lookup `found`
    /// is a constant or an associated function of a deeper level of
    /// refinement `r` (decision SB-6b); whether it reported. The safe fix
    /// writes that level's type path where it takes the same arguments: a
    /// package type this file names, not generic, whose function has
    /// `Self` only as a plain parameter's type. On a generic level, whose
    /// type path does not reach its interface impls (IP-6), the same
    /// condition gives the interface path instead (IV-22m).
    fn deeper_path_member(
        &mut self,
        n: u32,
        r: &Ty,
        found: &Found,
        member: &str,
        span: Span,
    ) -> bool {
        let (it, iface) = match found {
            Found::Own(it) => (*it, None),
            Found::Iface {
                item: Some(it),
                iface,
                ..
            } => (*it, iface.clone()),
            _ => return false,
        };
        if it.kind != ItemKind::Const && self.env.item_sig(&it).receiver.is_some() {
            return false;
        }
        let Some(level) = self
            .env
            .levels(r)
            .skip(1)
            .find(|l| same_item(&self.env.member_here(l, member), &it))
        else {
            return false;
        };
        let deeper = Deeper {
            r: r.clone(),
            level,
            item: it,
            iface,
        };
        // Called, the fix waits for the arguments' types.
        if it.kind != ItemKind::Const
            && self.is_callee(n)
            && let Some(call) = self.frames.last().map(|f| f.node)
        {
            self.path_calls.insert(
                call,
                PathCall {
                    member: member.to_string(),
                    span,
                    callee: n,
                    args: Vec::new(),
                    shape_ok: true,
                    deferred: false,
                    list: None,
                    sites_from: self.refine_sites.len(),
                    kind: PathKind::Deeper(deeper),
                },
            );
            return true;
        }
        self.deeper_report(n, &deeper, member, span, None);
        true
    }

    /// [`Self::deeper_path_member`]'s E0199 at path `n`, once the call's
    /// typed `args` are known (none for a path that is not called). A call
    /// gets the fix only when its arguments fit the deeper level's function,
    /// each `Self` argument lying at or below that level; the interface path
    /// is fix or advice only when the type it settles at takes the interface
    /// (DOC-SPEC 12).
    fn deeper_report(
        &mut self,
        n: u32,
        d: &Deeper,
        member: &str,
        span: Span,
        args: Option<&[(u32, Ty)]>,
    ) {
        let (r, level, it, iface) = (&d.r, &d.level, d.item, d.iface.as_ref());
        let decl = iface.and_then(|d| match self.env.iface_member(d, member) {
            IfaceMember::Fn(s) => Some(s),
            _ => None,
        });
        let uses = decl.as_ref().map(self_use).unwrap_or_default();
        let plain = !uses.nested_param && !uses.in_result;
        let fits = args.is_none_or(|args| self.deeper_fits(&it, level, decl.as_ref(), args));
        // `I.f(x)` settles `Self` at the first argument's type.
        let settles = args
            .and_then(|a| self.positional_first(a))
            .map_or_else(|| r.clone(), |(_, t)| self.tab.resolve(&t));
        let takes = iface.is_some_and(|d| self.takes_iface(&settles, d));
        // A private item of another module gets no fix: its path there is
        // E0197 (the E0199 stays the one report).
        let fix = match level {
            _ if !fits => None,
            Ty::Named(Def::Pkg { module, name }, args)
                if args.is_empty() && plain && self.visible(&it) =>
            {
                let shown = if *module == self.module {
                    Some(name.to_string())
                } else {
                    self.env
                        .qualifier_in(self.unit, *module)
                        .map(|seg| format!("{seg}.{name}"))
                };
                shown.map(|s| {
                    (
                        format!("write `{s}.{member}`"),
                        vec![Edit {
                            span: self.ast.span(n),
                            replace: format!("{s}.{member}"),
                        }],
                    )
                })
            }
            // A generic level's type path does not reach its interface
            // impl (IP-6): the interface path is the one spelling there
            // (IV-22m).
            Ty::Named(Def::Pkg { .. }, args)
                if !args.is_empty() && plain && uses.in_params && takes && self.visible(&it) =>
            {
                iface.and_then(|d| self.iface_fix(n, d, member))
            }
            _ => None,
        };
        let (rn, ln) = (self.head_name(r), self.head_name(level));
        let mut msg = format!(
            "type `{rn}` has no associated function or constant `{member}`: a refinement's type path reaches only `of` and its own items, and `{member}` is `{ln}`'s"
        );
        let generic = matches!(level, Ty::Named(_, args) if !args.is_empty());
        // The advice names `I.f` only where it would take the arguments:
        // the type the first plain `Self` argument settles at implements
        // `I` (an argument off the level does not).
        let advise = match (args, decl.as_ref(), iface) {
            (Some(args), Some(sig), Some(d)) => match self.plain_self_arg(sig, args) {
                Some(t) => {
                    self.env.implements(&t, &self.env.any_args(d)) != Tri::No
                        && self.takes_iface(&t, d)
                }
                None => takes,
            },
            _ => takes,
        };
        if (fix.is_none() || generic)
            && uses.in_params
            && advise
            && let Some(d) = iface
        {
            let iname = self.env.def_name(self.unit, d);
            msg.push_str(&format!("; call it as `{iname}.{member}`"));
        }
        self.path_error_as("name-member-unknown", r, member, span, msg, fix);
    }

    /// Whether a call of `it`, the function of refinement level `level`,
    /// with typed `args` would type-check: shape, modes and types, each
    /// argument at a plain `Self` parameter of interface signature `decl`
    /// lying at or below `level`. Binds nothing.
    fn deeper_fits(
        &mut self,
        it: &Item,
        level: &Ty,
        decl: Option<&Sig>,
        args: &[(u32, Ty)],
    ) -> bool {
        let Ty::Named(head, _) = level else {
            return false;
        };
        let sig = self.env.item_sig(it);
        let id = decl.and_then(|d| d.tparams.last());
        let mark = self.tab.mark();
        let errs = self.lit_errs.len();
        let vars: Vec<(ParamId, Ty)> = sig
            .tparams
            .iter()
            .map(|p| (p.clone(), self.tab.fresh(Origin::Param)))
            .collect();
        let map = |p: &ParamId| vars.iter().find(|(q, _)| q == p).map(|(_, v)| v.clone());
        let params: Vec<Param> = sig
            .params
            .iter()
            .map(|p| Param {
                ty: subst(&p.ty, &map, 0),
                ..p.clone()
            })
            .collect();
        let callee = Callee {
            name: String::new(),
            params,
            result: Ty::Unknown,
            targs: Vec::new(),
            written: None,
            decl: Vec::new(),
        };
        let nodes: Vec<u32> = args.iter().map(|(a, _)| *a).collect();
        let mut ok = self.shape_fits(&callee, &nodes);
        for (i, ((a, at), p)) in args.iter().zip(&callee.params).enumerate() {
            let at_self = decl
                .and_then(|d| d.params.get(i))
                .is_some_and(|q| matches!(&q.ty, Ty::Param(x) if Some(x) == id));
            let at = self.tab.resolve(at);
            ok = ok
                && param_mode(&self.ast, *a) == p.mode
                && if at_self {
                    let l = self.env.level_at(&at, head);
                    l.is_some_and(|l| self.unify(&l, &p.ty, 0))
                } else {
                    self.unify_top(&at, &p.ty)
                };
        }
        self.tab.rollback(mark);
        self.lit_errs.truncate(errs);
        ok
    }

    /// The resolved type of the argument at the first plain `Self`
    /// parameter of interface signature `sig`, matched by position as
    /// [`Self::deeper_fits`] does; `None` when `Self` sits only inside
    /// parameter types or no argument is there. An undecided literal is
    /// its default type.
    fn plain_self_arg(&self, sig: &Sig, args: &[(u32, Ty)]) -> Option<Ty> {
        let id = sig.tparams.last()?;
        let i = sig
            .params
            .iter()
            .position(|p| matches!(&p.ty, Ty::Param(x) if x == id))?;
        args.get(i)
            .map(|(_, t)| self.literal_type(self.tab.resolve(t)))
    }

    /// Whether `I.f(…)` whose `Self` settles at `t` can take it: an
    /// interface a refinement does not take from its base needs `t`'s own
    /// impl (DOC-SPEC 12).
    fn takes_iface(&self, t: &Ty, iface: &Def) -> bool {
        self.env.refinement_lack(iface).is_none()
            || self.env.implements(t, &self.env.any_args(iface)) == Tri::Yes
    }

    pub(super) fn std_type_member(&mut self, n: u32, owner: Owner, member: &str, span: Span) -> Ty {
        let t = owner.ty();
        // `R.of(value: Base) -> Option<R>` of a std module's refinement,
        // as a package refinement's `.of` (DOC-SPEC 12). A std refinement's
        // base is a primitive, so its own base is the chain's root.
        if member == "of"
            && let Owner::Std(m, name) = owner
            && let Some(base) = self.env.std.refinement_base(m, name).cloned()
        {
            self.facts
                .refine_of
                .insert(n, super::RefineOf::Std(m, name));
            let sig = of_sig(base, t);
            return self.sig_value(n, format!("{m}.{name}.of"), &sig, None);
        }
        // `T.min_value` and `T.max_value` of an integer type (DOC-SPEC 4).
        if let Owner::Prim(p) = owner
            && let Some((low, high)) = p.int_range()
            && let Some(v) = match member {
                "min_value" => Some(low),
                "max_value" => Some(high),
                _ => None,
            }
        {
            self.facts.int_consts.insert(n, (v, p));
            return Ty::Prim(p);
        }
        // A built-in interface method through its type (`Int.show(x)`) is
        // a method, so it gets MB-8's fix like a listed one.
        let builtin = || {
            let b = self.builtin_bound(&t, member)?;
            self.bound_sig(&t, member, &b)
        };
        let listed = self.env.std.member(&t, member).map(|s| Sig::clone(s));
        let Some(sig) = listed.or_else(builtin) else {
            // A closed type's listing is all it has (SL-24, SB-1): E0199.
            // A package impl's function through the type (`Int.make()`)
            // stays untyped, as before the type was closed.
            let in_impl = !matches!(self.env.member(&t, member, true), Found::Nothing);
            if self.env.closed(&t) && !in_impl {
                let tn = self.head_name(&t);
                let msg = format!("type `{tn}` has no associated function or constant `{member}`");
                let wanted = Wanted::path(self.is_callee(n));
                let cands = self.env.member_names(&t, wanted, self.module);
                self.unknown_member(&t, member, span, msg, &cands);
            } else {
                self.std_unknown.insert(n);
            }
            return Ty::Unknown;
        };
        let tn = self.head_name(&t);
        self.std_callee(n);
        if sig.receiver.is_none() {
            self.std_fact(n, owner.name(), member);
            let t = self.sig_value(n, format!("{tn}.{member}"), &sig, None);
            self.facts.value_tys.insert(n, t.clone());
            self.static_site(n, &sig, None);
            return t;
        }
        if self.is_callee(n)
            && let Some(call) = self.frames.last().map(|f| f.node)
        {
            self.path_calls.insert(
                call,
                PathCall {
                    member: member.to_string(),
                    span,
                    callee: n,
                    args: Vec::new(),
                    shape_ok: true,
                    deferred: false,
                    list: None,
                    sites_from: self.refine_sites.len(),
                    kind: PathKind::Std { t, sig },
                },
            );
            return Ty::Unknown;
        }
        self.member_error(
            &t,
            member,
            "call-method-receiver-missing",
            span,
            format!("`{member}` is a method of `{tn}`: call it on a value, `x.{member}(…)`"),
        );
        Ty::Unknown
    }

    /// Whether `x.m(rest…)`, for method `it` and a receiver of type `r`,
    /// would type-check: the arguments match its parameters in number,
    /// label and type, and a `mut self` receiver can change. Binds nothing.
    fn args_fit(&mut self, it: &Item, r: &Ty, args: &[(u32, Ty)]) -> bool {
        let sig = self.env.item_sig(it);
        self.sig_fits(&sig, r, args)
    }

    /// [`Self::args_fit`] for a signature.
    fn sig_fits(&mut self, sig: &Sig, r: &Ty, args: &[(u32, Ty)]) -> bool {
        let Some((mode, rt)) = sig.receiver.clone() else {
            return false;
        };
        if mode == Mode::Mut && !self.receiver_can_change(args) {
            return false;
        }
        let mark = self.tab.mark();
        let errs = self.lit_errs.len();
        let vars: Vec<(ParamId, Ty)> = sig
            .tparams
            .iter()
            .map(|p| (p.clone(), self.tab.fresh(Origin::Param)))
            .collect();
        let map = |p: &ParamId| vars.iter().find(|(q, _)| q == p).map(|(_, v)| v.clone());
        let self_ty = subst(&rt, &map, 0);
        let mut params = vec![Param {
            node: 0,
            name: "self".to_string(),
            labeled: false,
            mode: Mode::Read,
            ty: self_ty.clone(),
        }];
        params.extend(sig.params.iter().map(|p| Param {
            ty: subst(&p.ty, &map, 0),
            ..p.clone()
        }));
        let callee = Callee {
            name: String::new(),
            params,
            result: Ty::Unknown,
            targs: Vec::new(),
            written: None,
            decl: Vec::new(),
        };
        let nodes: Vec<u32> = args.iter().map(|(a, _)| *a).collect();
        let mut ok = self.shape_fits(&callee, &nodes) && self.unify(r, &self_ty, 0);
        let rest = callee.params.iter().skip(1);
        for ((a, at), p) in args.iter().skip(1).zip(rest) {
            ok = ok && param_mode(&self.ast, *a) == p.mode && self.unify_top(at, &p.ty);
        }
        self.tab.rollback(mark);
        self.lit_errs.truncate(errs);
        ok
    }

    /// Whether the receiver argument of a path call is a place a `mut self`
    /// method may change: a name that is not frozen, or a field of one.
    fn receiver_can_change(&self, args: &[(u32, Ty)]) -> bool {
        let Some(mut root) = args.first().and_then(|(a, _)| self.ast.nodes(*a).next()) else {
            return false;
        };
        while matches!(
            self.ast.kind(root),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            match self.ast.nodes(root).next() {
                Some(c) => root = c,
                None => return false,
            }
        }
        self.ast.kind(root) == Some(SyntaxKind::NameExpr) && !self.res.frozen.contains_key(&root)
    }

    /// The first argument, when it is positional, and its type.
    fn positional_first(&self, args: &[(u32, Ty)]) -> Option<(u32, Ty)> {
        args.first()
            .filter(|(a, _)| arg_label(&self.ast, *a).is_none())
            .cloned()
    }

    /// [`Self::resolve_iface_route`], then E0200 for a type argument list
    /// written at the path: an interface member has no type parameters of
    /// its own, and `Self` decides the interface's (decision GN-11b). A
    /// path that is E0199 is the root: its fix drops the list too.
    fn resolve_iface(&mut self, call: u32, pc: PathCall) -> Ty {
        let Some((at, given)) = pc.list else {
            return self.resolve_iface_route(call, pc);
        };
        let PathKind::Iface { iface, result, .. } = &pc.kind else {
            return Ty::Unknown;
        };
        let name = format!("{}.{}", self.env.def_name(self.unit, iface), pc.member);
        let result = result.clone();
        let (before, waiting) = (self.out.len(), self.deferred_paths.len());
        let t = self.resolve_iface_route(call, pc);
        if self.deferred_paths.len() > waiting {
            return t;
        }
        let spelled = self
            .out
            .get_mut(before..)
            .into_iter()
            .flatten()
            .find(|d| agl_syntax::codes::UNRESOLVED.contains(&d.code));
        if let Some(d) = spelled {
            for f in &mut d.fixes {
                f.edits.push(Edit {
                    span: at,
                    replace: String::new(),
                });
            }
            return t;
        }
        self.error(
            "call-type-argument-mismatch",
            at,
            format!("`{name}` takes no type arguments, and this gives {given}"),
        );
        let r = self.tab.resolve(&result);
        self.tab.free_vars(&r, &mut self.quiet_vars);
        t
    }

    /// Where variable `self_ty`, nested in parameter type `p`, settles in
    /// an argument of type `t` written at node `a` (decision IV-22k): the
    /// argument side at the first position where `p` is `self_ty`, walking
    /// type arguments and tuple elements together, not function types. A
    /// list, tuple or container call built at the argument gives its
    /// elements' own types, joined, since unifying it with `p` may have
    /// stripped a refinement; such a component is `Built`, one read from
    /// a value's type is `Value` (`from` says which `t` is). A refined
    /// container (`Few<LongWord>`) is walked down its levels until its
    /// head meets `p`'s, and is a value. A position whose argument side is
    /// still an undecided variable settles nothing; an argument whose
    /// shape differs from `p` is a `Mismatch`.
    fn nested_self(
        &self,
        p: &Ty,
        self_ty: &Ty,
        a: Option<u32>,
        (t, from): (&Ty, SelfFrom),
        depth: usize,
    ) -> Settle {
        if depth > crate::types::ty::MAX_DEPTH {
            return Settle::Open;
        }
        let have = self.tab.resolve(t);
        if p == self_ty {
            return match &have {
                Ty::Var(v) if self.tab.literal_default(*v).is_none() => Settle::Open,
                _ => Settle::At(have, from),
            };
        }
        // An argument that failed already has its own report: quiet `Self`.
        if matches!(have, Ty::Unknown) {
            return Settle::Mismatch;
        }
        if matches!(have, Ty::Var(_) | Ty::Never) {
            return Settle::Open;
        }
        let (Ty::Named(_, ps) | Ty::Tuple(ps)) = p else {
            return Settle::Open;
        };
        let (xs, built) = match (p, &have) {
            (Ty::Named(d, _), Ty::Named(e, xs)) if d == e => (xs.clone(), true),
            (Ty::Named(d, _), Ty::Named(..)) => match self.env.level_at(&have, d) {
                Some(Ty::Named(_, xs)) => (xs, false),
                _ => return Settle::Mismatch,
            },
            (Ty::Tuple(_), Ty::Tuple(xs)) => (xs.clone(), true),
            _ => return Settle::Mismatch,
        };
        if xs.len() != ps.len() {
            return Settle::Mismatch;
        }
        let parts = a
            .filter(|_| built)
            .and_then(|a| self.parts(a, 0))
            .filter(|s| s.len() == ps.len());
        for (i, (pp, x)) in ps.iter().zip(&xs).enumerate() {
            if pp != self_ty && !holds_self(pp, self_ty, 0) {
                continue;
            }
            let got = match parts.as_ref().and_then(|s| s.get(i)) {
                Some(kids) => {
                    let mut vals: Vec<(u32, Ty)> = Vec::new();
                    let mut how = SelfFrom::Built;
                    for (k, kt) in kids {
                        match self.nested_self(
                            pp,
                            self_ty,
                            Some(*k),
                            (kt, SelfFrom::Built),
                            depth + 1,
                        ) {
                            Settle::Mismatch => return Settle::Mismatch,
                            Settle::At(Ty::Never, _) | Settle::Open => {}
                            Settle::At(s, f) => {
                                if f == SelfFrom::Value {
                                    how = SelfFrom::Value;
                                }
                                vals.push((*k, s));
                            }
                        }
                    }
                    match vals.as_slice() {
                        [] => None,
                        [(_, one)] => Some(Settle::At(one.clone(), how)),
                        [(_, head), ..] => self.join_level(&vals, head).map(|j| Settle::At(j, how)),
                    }
                }
                None => {
                    match self.nested_self(pp, self_ty, None, (x, SelfFrom::Value), depth + 1) {
                        Settle::Open => None,
                        s => Some(s),
                    }
                }
            };
            if let Some(s) = got {
                return s;
            }
        }
        Settle::Open
    }

    /// `Self` of an interface path with no receiver, settled over the
    /// arguments `selves` that hold it, of the call's `args` (decision
    /// IV-22n). An argument with its own E0200 or E0197 (the argument join
    /// reports first), or one whose chain meets a cycle (E0254), is the
    /// one report. A component a value carries pins `Self`: the first, in
    /// source order; a later one that differs is E0200 at it. With no pin,
    /// `Self` is the first level of the first non-literal plain or built
    /// argument's chain that every other lies at or below; literals settle
    /// it only alone. Another module's opaque refinement beside its base
    /// is E0197 at the base value (RC-12); no common level is E0200 at the
    /// first argument whose root differs.
    fn settle_self(&mut self, selves: &[SelfArg], self_ty: &Ty, args: &[(u32, Ty)]) -> Settled {
        let Some(first) = selves.first() else {
            return Settled::None;
        };
        let reported = selves.iter().any(|s| {
            let tail = self.ast.span(self.tail_value(s.arg));
            self.mismatched_at(s.arg) || self.inside_mismatch(s.arg) || self.e0197_at(tail) || {
                // A built component's own E0200 or E0197.
                let span = self.ast.span(s.arg);
                s.from == SelfFrom::Built
                    && self.out.iter().any(|d| {
                        (agl_syntax::codes::TYPE_MISMATCH.contains(&d.code)
                            || d.code == "type-opaque-construction-forbidden")
                            && span.start <= d.span.start
                            && d.span.end <= span.end
                    })
            }
        });
        let tys: Vec<Ty> = selves.iter().map(|s| self.tab.resolve(&s.ty)).collect();
        // An argument of unknown type has its own report.
        if reported
            || tys
                .iter()
                .any(|t| has_unknown(t, 0) || self.env.meets_cycle(t))
        {
            return Settled::Quiet;
        }
        let mut values = selves
            .iter()
            .zip(&tys)
            .filter(|(s, _)| s.from == SelfFrom::Value);
        if let Some((_, pin)) = values.next() {
            let pin = pin.clone();
            for (s, t) in values {
                if *t == pin {
                    continue;
                }
                let want = self.tab.resolve(&put_self(&s.param, self_ty, &pin, 0));
                let have = args
                    .iter()
                    .find(|(a, _)| *a == s.arg)
                    .map_or(Ty::Unknown, |(_, t)| self.tab.resolve(t));
                let at = self.ast.span(self.tail_value(s.arg));
                self.mismatch(at, &want, &have);
                return Settled::Quiet;
            }
            return Settled::At(pin, true);
        }
        let joined: Vec<(u32, Ty)> = selves
            .iter()
            .zip(&tys)
            .filter(|(s, t)| self.joins(s, t))
            .map(|(s, t)| (s.arg, t.clone()))
            .collect();
        let Some((_, head)) = joined.first().cloned() else {
            let alone = tys.iter().find(|t| **t != Ty::Never).or(tys.first());
            return Settled::At(alone.cloned().unwrap_or_else(|| first.ty.clone()), false);
        };
        if let Some(o) = self.join_opaque(&joined)
            && !joined.iter().all(|(_, t)| self.refinement_chain_has(t, &o))
        {
            return Settled::Quiet;
        }
        let levels: Vec<Vec<Ty>> = joined
            .iter()
            .map(|(_, t)| self.env.levels(t).collect())
            .collect();
        if let Some(s) = self
            .env
            .levels(&head)
            .find(|l| levels.iter().all(|ls| ls.contains(l)))
        {
            return Settled::At(s, false);
        }
        let root = self.env.root(&head);
        if let Some((a, t)) = joined.iter().find(|(_, t)| self.env.root(t) != root) {
            let at = self.ast.span(self.tail_value(*a));
            self.mismatch(at, &root, t);
        }
        Settled::Quiet
    }

    /// Moves to level `to` each refinement site inside a plain or built
    /// `Self` argument of `selves` whose expected type is one of `from`:
    /// such an argument is checked at the level whose impl runs (IV-22n).
    /// With no `to` the sites go: the call settled nothing. Whether a
    /// site was found, per argument. Only the sites from index `start` on,
    /// those the call's arguments made, are scanned.
    fn self_sites(
        &mut self,
        selves: &[SelfArg],
        from: &[Ty],
        to: Option<&Ty>,
        start: usize,
    ) -> Vec<bool> {
        let mut found = vec![false; selves.len()];
        if selves.iter().all(|s| s.from == SelfFrom::Value) {
            return found;
        }
        let spans: Vec<Option<Span>> = selves
            .iter()
            .map(|s| (s.from != SelfFrom::Value).then(|| self.ast.span(s.arg)))
            .collect();
        let tail = self
            .refine_sites
            .split_off(start.min(self.refine_sites.len()));
        let mut keep = std::mem::take(&mut self.refine_sites);
        for mut site in tail {
            let at = self.ast.span(site.0);
            let e = self.tab.resolve(&site.1);
            let mine = spans.iter().position(|s| {
                s.is_some_and(|s| s.start <= at.start && at.end <= s.end) && from.contains(&e)
            });
            match (mine, to) {
                (Some(i), Some(l)) => {
                    if let Some(f) = found.get_mut(i) {
                        *f = true;
                    }
                    site.1 = l.clone();
                    keep.push(site);
                }
                (Some(_), None) => {}
                (None, _) => keep.push(site),
            }
        }
        self.refine_sites = keep;
        found
    }

    /// Where E0240 goes when no level of the settled `Self` implements
    /// `iface` (IV-22n): the first argument of `selves`, in source order,
    /// that does not lie at or below the level of the first one's chain
    /// that does; the first itself when none of its levels does.
    fn no_impl_site(&self, selves: &[SelfArg], iface: &Def) -> u32 {
        let all: Vec<(&SelfArg, Ty)> = selves
            .iter()
            .map(|s| (s, self.tab.resolve(&s.ty)))
            .collect();
        // A literal or a `Never` value takes no part beside another.
        let joining: Vec<&(&SelfArg, Ty)> = all.iter().filter(|(s, t)| self.joins(s, t)).collect();
        let tys: Vec<&(&SelfArg, Ty)> = if joining.is_empty() {
            all.iter().collect()
        } else {
            joining
        };
        let first = tys.first().map_or(0, |(s, _)| s.arg);
        let Some(level) = tys.first().and_then(|(_, t)| {
            self.env
                .levels(t)
                .find(|l| self.env.impl_here(l, iface).is_some())
        }) else {
            return first;
        };
        tys.iter()
            .find(|(_, t)| !self.env.levels(t).any(|l| l == level))
            .map_or(first, |(s, _)| s.arg)
    }

    /// Whether `Self` argument `s`, of resolved type `t`, takes part in the
    /// join that settles `Self` beside others (IV-22n): not a literal,
    /// numeric or string, which is checked at the settled level, and not a
    /// `Never` value, which lies below every type (DOC-SPEC 4).
    fn joins(&self, s: &SelfArg, t: &Ty) -> bool {
        let lit = matches!(s.ty, Ty::Var(v) if self.tab.is_literal(v))
            || (s.from == SelfFrom::Plain
                && matches!(
                    self.ast.kind(self.tail_value(s.arg)),
                    Some(SyntaxKind::Literal | SyntaxKind::StringLit)
                ));
        !lit && *t != Ty::Never
    }

    /// Design 015's resolution table for `I.m(…)`.
    fn resolve_iface_route(&mut self, call: u32, pc: PathCall) -> Ty {
        let PathKind::Iface {
            iface,
            self_ty,
            receiver,
            params,
            result,
        } = &pc.kind
        else {
            return Ty::Unknown;
        };
        let member = pc.member.as_str();
        // A path resolved at the end of its statement may follow an
        // enclosing call that dropped earlier sites: it scans them all.
        let sites_from = if pc.deferred { 0 } else { pc.sites_from };
        self.calls_method(call, iface, member);
        // With no receiver, a call of the wrong shape settles nothing: its
        // E0200 is the one report (decision IP-6c).
        if receiver.is_none() && !pc.shape_ok {
            for t in [self_ty, result] {
                let t = self.tab.resolve(t);
                self.tab.free_vars(&t, &mut self.quiet_vars);
            }
            return Ty::Unknown;
        }
        let iname = self.env.def_name(self.unit, iface);
        // A method's `Self` is its receiver's own type: unifying it with
        // the parameter may have stripped a refinement. With no receiver,
        // the arguments that hold it settle it together (IV-22n): each at
        // a plain `Self` parameter (decision IV-22h), or the matching
        // component of one whose parameter type holds `Self` (IV-22k). An
        // argument whose shape differs from such a parameter settles
        // nothing: its E0200 is the one report.
        let mut selves: Vec<SelfArg> = Vec::new();
        if receiver.is_none() {
            for (p, (a, t)) in params.iter().zip(&pc.args) {
                if p == self_ty {
                    selves.push(SelfArg {
                        arg: *a,
                        ty: t.clone(),
                        from: SelfFrom::Plain,
                        param: p.clone(),
                    });
                } else if holds_self(p, self_ty, 0) {
                    // A mismatched argument is typed as its parameter.
                    let settle = if self.inside_mismatch(*a) {
                        Settle::Mismatch
                    } else {
                        self.nested_self(p, self_ty, Some(*a), (t, SelfFrom::Value), 0)
                    };
                    match settle {
                        Settle::At(ty, from) => selves.push(SelfArg {
                            arg: *a,
                            ty,
                            from,
                            param: p.clone(),
                        }),
                        Settle::Open => {}
                        Settle::Mismatch => {
                            for t in [self_ty, result] {
                                let t = self.tab.resolve(t);
                                self.tab.free_vars(&t, &mut self.quiet_vars);
                            }
                            return Ty::Unknown;
                        }
                    }
                }
            }
        }
        let (settled, by_value) = match self.settle_self(&selves, self_ty, &pc.args) {
            Settled::At(s, pinned) => (Some(s), pinned),
            Settled::None => (None, false),
            Settled::Quiet => {
                let from = [self.tab.resolve(self_ty)];
                self.self_sites(&selves, &from, None, sites_from);
                for t in [self_ty, result] {
                    let t = self.tab.resolve(t);
                    self.tab.free_vars(&t, &mut self.quiet_vars);
                }
                return Ty::Unknown;
            }
        };
        // The site of a report about `Self` is the first argument whose
        // type is the settled one, else the first.
        let first = match (receiver, settled) {
            (Some(_), _) => pc.args.first().cloned(),
            (None, s) => s.map(|s| {
                let arg = selves
                    .iter()
                    .find(|x| self.tab.resolve(&x.ty) == s)
                    .or(selves.first())
                    .map_or(pc.callee, |x| x.arg);
                (arg, s)
            }),
        };
        // A type that cannot be `Self` is reported at the value that
        // settled it, or at the path when none did.
        let at = self.ast.span(first.as_ref().map_or(pc.callee, |(a, _)| *a));
        let rt = match (receiver, &first) {
            (_, Some((_, t))) => t.clone(),
            (Some(_), None) => Ty::Unknown,
            (None, None) => self_ty.clone(),
        };
        let mut r = self.tab.resolve(&rt);
        if let Ty::Var(v) = self.tab.shallow(&r)
            && let Some(d) = self.tab.literal_default(v)
        {
            r = d;
        }
        // A join over a refined container (`f: Few<LongWord>` at
        // `List<Self>`) leaves `Self` open; the component settled it.
        if receiver.is_none()
            && first.is_some()
            && matches!(self.tab.shallow(self_ty), Ty::Var(_))
            && !matches!(self.tab.shallow(&r), Ty::Var(_))
        {
            self.try_unify(self_ty, &r);
        }
        let open = |w: &mut Self| {
            let t = w.tab.resolve(result);
            if has_var(&t, 0) { Ty::Unknown } else { t }
        };
        // A type parameter's members are closed: its bounds and the
        // blanket impls that apply (decisions MB-2, GN-4).
        if let Ty::Param(p) = self.tab.shallow(&r) {
            if !self.env.bounds_known(&p) {
                return open(self);
            }
            if self.env.implements(&r, &self.env.any_args(iface)) == Tri::No {
                let rn = self.name_of(&r);
                self.error(
                    "type-bound-not-satisfied",
                    at,
                    format!(
                        "`{rn}` does not implement `{iname}`, so `{iname}.{member}` cannot take it: add the bound `{rn}: {iname}`"
                    ),
                );
                return Ty::Unknown;
            }
            let reached = match self.env.member(&r, member, true) {
                Found::Bound(b) => b.iface == *iface,
                Found::Iface { iface: Some(d), .. } => d == *iface,
                _ => false,
            };
            if !reached {
                // Where E0220 forces the path, the bound naming `iface`
                // gives its arguments (decision GN-1).
                if let Some(b) = self.env.bounds(&p).into_iter().find(|b| b.iface == *iface)
                    && let Some(sig) = self.bound_sig(&r, member, &b)
                {
                    for (want, have) in params.iter().zip(&sig.params) {
                        if !self.try_unify(want, &have.ty) {
                            self.mismatch(pc.span, want, &have.ty);
                        }
                    }
                    if !self.try_unify(result, &sig.result) {
                        self.mismatch(pc.span, result, &sig.result);
                    }
                }
                return open(self);
            }
            // `I.f()` whose `Self` is `T` is `T.f()` (decision IP-6).
            if receiver.is_none() {
                let tn = p.name.to_string();
                let fix = Some((
                    format!("write `{tn}.{member}`"),
                    vec![Edit {
                        span: self.ast.span(pc.callee),
                        replace: format!("{tn}.{member}"),
                    }],
                ));
                let msg = format!(
                    "`{iname}.{member}` here is `{tn}.{member}`: write it through the type parameter"
                );
                self.path_error(&r, member, pc.span, msg, fix);
                return Ty::Unknown;
            }
            let mutable = receiver != &Some(Mode::Mut) || self.receiver_can_change(&pc.args);
            let fix = (pc.shape_ok && mutable)
                .then(|| self.positional_first(&pc.args))
                .flatten()
                .and_then(|(a, _)| {
                    self.receiver_fix(call, pc.callee, a, member, &pc.args)
                        .map(|e| (format!("call `{member}` on its receiver"), e))
                });
            let rn = self.name_of(&r);
            let msg = format!(
                "`{member}` is a method of `{rn}` through its bound `{iname}`: call it on its receiver, `x.{member}(…)`"
            );
            self.path_error(&r, member, pc.span, msg, fix);
            return Ty::Unknown;
        }
        match self.tab.shallow(&r) {
            Ty::Unknown | Ty::Never => return open(self),
            Ty::Var(_) => {
                // A later argument of an enclosing call may still decide an
                // associated function's `Self`.
                let nested = self
                    .frames
                    .iter()
                    .any(|f| f.kind == Some(SyntaxKind::ArgList));
                if receiver.is_none() && nested && !pc.deferred {
                    let t = self.tab.resolve(result);
                    let depth = self.frames.len();
                    self.deferred_paths.push((
                        depth,
                        call,
                        PathCall {
                            deferred: true,
                            ..pc
                        },
                    ));
                    return t;
                }
                // This E0210, or the written list's error, is the root
                // cause: no second E0210 where the receiver came from
                // (decisions GN-11b, T-9d).
                self.tab.free_vars(&r, &mut self.quiet_vars);
                // A written list is the root (decision GN-11b).
                if pc.list.is_some() {
                    return Ty::Unknown;
                }
                let msg = if receiver.is_some() {
                    format!(
                        "cannot infer which type's `{member}` this calls: the receiver's type is undecided"
                    )
                } else {
                    format!(
                        "cannot infer which type's `{member}` this calls: write it through the type, as `T.{member}(…)`"
                    )
                };
                self.error("call-type-argument-missing", self.ast.span(pc.callee), msg);
                return Ty::Unknown;
            }
            _ => {}
        }
        // A union takes the interface path when every member implements
        // the interface (DOC-SPEC 9): the way out of an E0220 on it.
        if let Ty::Union(ms) = self.tab.shallow(&r) {
            if self.env.lost_param(&r) {
                return open(self);
            }
            if let Some((code, why)) = self.union_lacks(&ms, iface, member) {
                self.error(code, at, why);
                return Ty::Unknown;
            }
            // A signature that differs by member, however the call is
            // spelled (decision GN-28).
            if let Err(why) = self.union_args(&ms, &r, iface, member) {
                self.error("call-union-signature-mismatch", at, why);
                return Ty::Unknown;
            }
            // `I.m(e)` is a second spelling where `e.m()` reaches the same
            // interface; only two common interfaces force it (MB-8).
            if receiver.is_some() && self.union_ifaces(&ms, member).1 == [iface.clone()] {
                let mutable = receiver != &Some(Mode::Mut) || self.receiver_can_change(&pc.args);
                let fix = if pc.shape_ok && mutable {
                    self.positional_first(&pc.args).and_then(|(a, _)| {
                        self.receiver_fix(call, pc.callee, a, member, &pc.args)
                            .map(|e| (format!("call `{member}` on its receiver"), e))
                    })
                } else {
                    None
                };
                let rn = self.name_of(&r);
                let msg = format!(
                    "`{member}` is a method of `{rn}`: call it on its receiver, `x.{member}(…)`"
                );
                self.path_error(&r, member, pc.span, msg, fix);
                return Ty::Unknown;
            }
            return open(self);
        }
        // A refinement does not implement an interface that hands back or
        // writes back `Self`; only its base does (DOC-SPEC 12, IV-14). `Add`,
        // `Sub` and `Mul` settle `Self` at the base instead.
        if self.env.refinement_base(&r).is_some()
            && let Some((m, why)) = self.env.refinement_lack(iface)
            && !super::super::bounds::is_arithmetic(iface)
            && self.env.implements(&r, &self.env.any_args(iface)) != Tri::Yes
        {
            let rn = self.name_of(&r);
            self.error(
                "type-bound-not-satisfied",
                at,
                format!(
                    "`{rn}` does not implement `{iname}`, so `{iname}.{member}` cannot take it: a refinement does not take `{iname}` from its base, as its member `{m}` {why}"
                ),
            );
            return Ty::Unknown;
        }
        let base = self.env.refinement_base(&r).unwrap_or_else(|| r.clone());
        let pkg = |t: &Ty, w: &Self| matches!(t, Ty::Named(Def::Pkg { .. }, _)) && w.env.closed(t);
        let complete = matches!(iface, Def::Pkg { .. }) || pkg(&base, self);
        // A chain on a cycle has its own E0254.
        // The `Self` sites, which the argument join typed at the settled
        // type or at the call's variable.
        let self_from = [r.clone(), self.tab.resolve(self_ty)];
        if complete && self.env.impl_for(&r, iface).is_none() && !self.env.meets_cycle(&r) {
            let rn = self.name_of(&r);
            let msg = if first.is_some() {
                format!("`{rn}` does not implement `{iname}`, so `{iname}.{member}` cannot take it")
            } else {
                format!(
                    "`{rn}` does not implement `{iname}`, so `{iname}.{member}` cannot make one"
                )
            };
            let at = match receiver {
                None if !selves.is_empty() => self
                    .ast
                    .span(self.tail_value(self.no_impl_site(&selves, iface))),
                _ => at,
            };
            self.self_sites(&selves, &self_from, None, sites_from);
            self.error("type-bound-not-satisfied", at, msg);
            return Ty::Unknown;
        }
        self.iface_path_resource(&r, iface, self.ast.span(pc.callee));
        // The call runs the impl of the nearest level of the value that
        // settles `Self` (decision IV-22b), which unifying `Self` with the
        // parameter stripped: the fact records that value's own type.
        if first.is_some()
            && self.env.refinement_base(&r).is_some()
            && !super::super::bounds::is_arithmetic(iface)
            && self.env.impl_for(&r, iface).is_some()
            && let Some(d) = self.facts.dispatch.get_mut(&pc.callee)
        {
            d.self_ty = r.clone();
        }
        // The level of `r`'s chain whose impl the call runs (IV-22b).
        let runs = self
            .env
            .levels(&r)
            .find(|l| self.env.impl_here(l, iface).is_some());
        // The plain and built `Self` arguments enter that level, as a
        // receiver's do, whatever their order (E0700, IV-22n): the argument
        // join typed them at the settled type, but the impl that takes them
        // is `l`'s. A value component is the settled type itself.
        if let Some(l) = &runs
            && !super::super::bounds::is_arithmetic(iface)
        {
            let refined = self.env.refinement_base(l).is_some();
            let found = self.self_sites(&selves, &self_from, Some(l), sites_from);
            for (s, had) in selves.iter().zip(found) {
                if had || !refined || s.from == SelfFrom::Value {
                    continue;
                }
                let Some(x) = self.ast.nodes(s.arg).next() else {
                    continue;
                };
                let lit = matches!(s.ty, Ty::Var(v) if self.tab.is_literal(v));
                self.refine_sites
                    .push((x, l.clone(), s.ty.clone(), lit, false));
            }
        }
        // A std type and a std interface (`stream.Source.fill(mut r, …)`):
        // its impl lines are its whole list (SL-21, SL-28), so the path is
        // a second spelling of `r.fill(…)` or names a type that is not one.
        if matches!(iface, Def::Std(..)) && matches!(base, Ty::Named(Def::Std(..), _)) {
            if self.env.implements(&r, &self.env.any_args(iface)) != Tri::Yes {
                let rn = self.name_of(&r);
                self.error(
                    "type-bound-not-satisfied",
                    at,
                    format!(
                        "`{rn}` does not implement `{iname}`, so `{iname}.{member}` cannot take it"
                    ),
                );
                return Ty::Unknown;
            }
            let mutable = receiver != &Some(Mode::Mut) || self.receiver_can_change(&pc.args);
            let fix = (receiver.is_some() && pc.shape_ok && mutable)
                .then(|| self.positional_first(&pc.args))
                .flatten()
                .and_then(|(a, _)| {
                    self.receiver_fix(call, pc.callee, a, member, &pc.args)
                        .map(|e| (format!("call `{member}` on its receiver"), e))
                });
            let rn = self.head_name(&r);
            let msg = format!(
                "`{member}` is a method of `{rn}`: call it on its receiver, `x.{member}(…)`"
            );
            self.path_error(&r, member, pc.span, msg, fix);
            return Ty::Unknown;
        }
        // An open member set: whether `a.m(…)` reaches the same function
        // cannot be told (decision IP-4). A tuple and `()` have no members
        // of their own, but maybe unmodelled prelude impls.
        let prelude_name = PRELUDE_IFACE_METHODS
            .iter()
            .any(|(_, ms)| ms.contains(&member));
        // A package refinement is closed through its known root (SB-1b),
        // unless its root has `member` from a prelude interface it may
        // implement, whose built-in impls are not modelled. A chain on a
        // cycle or past the cap has no root: its E0254 is the report.
        let refined = matches!(r, Ty::Named(Def::Pkg { .. }, _))
            && self.env.refinement_base(&r).is_some()
            && {
                let root = self.env.root(&r);
                !matches!(root, Ty::Unknown)
                    && !PRELUDE_IFACE_METHODS.iter().any(|(i, ms)| {
                        ms.contains(&member)
                            && self
                                .env
                                .implements(&root, &self.env.any_args(&Def::Prelude(i)))
                                != Tri::No
                    })
            };
        let closed =
            pkg(&r, self) || (matches!(r, Ty::Tuple(_) | Ty::Unit) && !prelude_name) || refined;
        if !closed {
            return open(self);
        }
        // A type argument does not widen: a nested `Self` that a value
        // settled nearer than the level whose impl runs leaves that level's
        // type path unable to take the argument, so `I.f` is the one
        // spelling (decisions IP-6, IV-22k). A component built at the
        // argument widens to that level, so its path is a second spelling.
        if by_value && runs.as_ref().is_some_and(|l| *l != r) {
            return open(self);
        }
        // With no receiver, a refinement's `I.f` is judged at the level whose
        // impl runs: a nearer level's other `f` does not stop `R.f` from
        // reaching it (DOC-SPEC 5, IV-22h).
        let judged = match (receiver, &runs) {
            (None, Some(l)) if self.env.refinement_base(&r).is_some() => l.clone(),
            _ => r.clone(),
        };
        match self.env.member(&judged, member, true) {
            Found::Ambiguous(ifs) if ifs.contains(&Some(iface.clone())) => {
                if receiver.is_none() {
                    // The second `impl`'s E0220 (decision MB-9).
                    return Ty::Unknown;
                }
                self.forced(call, &pc, &r, iface, params, result)
            }
            Found::Iface {
                iface: Some(d),
                item,
                ..
            } if d == *iface => {
                // `I.f` is a second spelling only where `R.f` reaches the
                // same impl; where it does not, `I.f` is the one spelling
                // (decision IP-6). On a refinement `R` is the level whose
                // impl runs: a package level's type path reaches it, an open
                // root's does not (IP-4, IV-22h).
                let r = judged;
                if receiver.is_none() && !self.reaches(&r, iface, member) {
                    return open(self);
                }
                let rn = self.head_name(&r);
                if receiver.is_some() {
                    self.quiet_receiver(&pc.args);
                }
                // The fix only where the rewritten call checks: an impl
                // method cannot be deprecated (MD-1), so only the shape and
                // a `mut self` receiver can stop it.
                let mutable = receiver != &Some(Mode::Mut) || self.receiver_can_change(&pc.args);
                let fix = match receiver {
                    _ if !pc.shape_ok || item.is_none() => None,
                    Some(_) if !mutable => None,
                    Some(_) => self.positional_first(&pc.args).and_then(|(a, _)| {
                        self.receiver_fix(call, pc.callee, a, member, &pc.args)
                            .map(|e| (format!("call `{member}` on its receiver"), e))
                    }),
                    None => self.type_fix(pc.callee, &r, iface, member),
                };
                let msg = if receiver.is_some() {
                    format!(
                        "`{member}` is a method of `{rn}`: call it on its receiver, `x.{member}(…)`"
                    )
                } else {
                    format!("`{iname}.{member}` here is `{rn}.{member}`: write it through the type")
                };
                self.path_error(&r, member, pc.span, msg, fix);
                Ty::Unknown
            }
            // `R`'s own `member` hides the interface's, so the interface
            // path is its one spelling (DOC-SPEC 5).
            Found::Own(_) => self.forced(call, &pc, &r, iface, params, result),
            _ => open(self),
        }
    }

    /// E0422 at `I.m(…)` when the package `impl` of `iface` it runs at `r`
    /// gives one of its parameters to an interface and `r` gives that
    /// parameter a resource (decision GN-27b).
    fn iface_path_resource(&mut self, r: &Ty, iface: &Def, span: Span) {
        let Some(e) = self.env.impl_for(r, iface) else {
            return;
        };
        let (unit, owner) = (e.unit, e.node);
        // The impl's parameters are bound at the level it was found for.
        let Some(binds) = self.env.levels(r).find_map(|l| {
            let mut binds = Vec::new();
            crate::types::env::fit(&e.target, owner, &l, 0, &mut binds).then_some(binds)
        }) else {
            return;
        };
        let params: Vec<ParamId> = self
            .env
            .ast(unit)
            .map(|a| crate::types::env::Env::tparam_names(&a, owner))
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(index, name)| ParamId {
                unit,
                owner,
                index,
                name: Rc::from(name),
            })
            .collect();
        for (i, t) in binds {
            if let Some(p) = params.get(i)
                && self.impl_param_resource(p, &t, &params, span).is_some()
            {
                return;
            }
        }
    }

    /// An `I.m(a, …)` that E0220 or an inherent `m` forces: typed from the impl's own
    /// signature, whose arguments the impl fixes (DOC-SPEC 6).
    fn forced(
        &mut self,
        call: u32,
        pc: &PathCall,
        r: &Ty,
        iface: &Def,
        params: &[Ty],
        result: &Ty,
    ) -> Ty {
        let member = pc.member.as_str();
        let item = self
            .env
            .impl_for(r, iface)
            .and_then(|e| e.methods.get(member).copied());
        // An impl that lacks the method is E0230's (slice 009).
        let Some(it) = item.filter(|it| !self.env.mismatched.contains(&(it.unit, it.node))) else {
            return Ty::Unknown;
        };
        let sig = self.env.item_sig(&it);
        let vars: Vec<(ParamId, Ty)> = sig
            .tparams
            .iter()
            .map(|p| (p.clone(), self.tab.fresh(Origin::Param)))
            .collect();
        let map = |p: &ParamId| vars.iter().find(|(q, _)| q == p).map(|(_, v)| v.clone());
        if let Some((_, rt)) = &sig.receiver {
            let rt = subst(rt, &map, 0);
            self.try_unify(r, &rt);
        }
        let span = self.ast.span(call);
        // With no receiver and a refinement `r`, `Self` was settled at the
        // argument's own level, which unifying stripped, and the other `Self`
        // arguments are checked at the level whose impl runs (E0700): the
        // impl's parameter naming that level is not unified again (IV-22h).
        let settled = match &pc.kind {
            PathKind::Iface {
                self_ty,
                receiver: None,
                ..
            } if self.env.refinement_base(r).is_some() => Some(self_ty),
            _ => None,
        };
        for (ip, p) in params.iter().zip(&sig.params) {
            if settled == Some(ip) {
                continue;
            }
            let pt = subst(&p.ty, &map, 0);
            if !self.try_unify(ip, &pt) {
                self.mismatch(span, ip, &pt);
                return Ty::Unknown;
            }
        }
        let own = subst(&sig.result, &map, 0);
        if !self.try_unify(result, &own) {
            self.mismatch(span, result, &own);
            return Ty::Unknown;
        }
        // The receiver takes no marker (decision IP-2); a marker on a place
        // that cannot change is E0400 alone (T-22).
        if let Some(&(a, _)) = pc.args.first().filter(|_| sig.receiver.is_some()) {
            let marked = param_mode(&self.ast, a) != Mode::Read;
            let bad = self.res.bad_mut_args.contains(&a);
            if marked && !bad {
                self.error(
                    "call-mode-marker-mismatch",
                    self.ast.span(a),
                    "the receiver takes no marker at the call".to_string(),
                );
            }
            if matches!(sig.receiver, Some((Mode::Mut, _)))
                && !bad
                && let Some(e) = self.ast.nodes(a).next()
            {
                self.mut_receiver_at(e, member);
            }
        }
        self.tab.resolve(&own)
    }

    /// The edits of `X.m(a, rest…)` → `a.m(rest…)`; `None` when the
    /// source does not have that shape.
    fn receiver_fix(
        &self,
        call: u32,
        callee: u32,
        a: u32,
        member: &str,
        args: &[(u32, Ty)],
    ) -> Option<Vec<Edit>> {
        let expr = self.ast.nodes(a).next()?;
        // A path call inside the receiver whose `Self` this call's other
        // arguments decide would lose it: `Rank.zero().cmp(b)`.
        let inside = self.ast.span(expr);
        let waiting = self.deferred_paths.iter().any(|(_, c, _)| {
            let s = self.ast.span(*c);
            inside.start <= s.start && s.end <= inside.end
        });
        if waiting {
            return None;
        }
        let text = self.ast.src.get(self.ast.span(expr).range())?;
        // What `agl fmt` keeps: a postfix binds tighter than an operator,
        // and applies to a whole `if`, `match` or closure.
        let recv = match self.ast.kind(expr)? {
            SyntaxKind::BinExpr | SyntaxKind::PrefixExpr => format!("({text})"),
            SyntaxKind::ErrorExpr => return None,
            _ => text.to_string(),
        };
        let start = self.ast.span(a).start;
        let expr_end = self.ast.span(expr).end;
        let end = match args.get(1) {
            Some((b, _)) => self.ast.span(*b).start,
            None => {
                let list = self.ast.node_of(call, SyntaxKind::ArgList)?;
                let close = self.ast.span(list).end.checked_sub(1)?;
                let closes = self.ast.src.as_bytes().get(close as usize) == Some(&b')');
                if !closes {
                    return None;
                }
                close
            }
        };
        // Only on one line, with nothing but `,` and spaces after the
        // receiver: a comment there would be lost, and a receiver copied
        // from a multi-line call would keep its old indentation.
        let whole = self
            .ast
            .src
            .get(self.ast.span(callee).start as usize..end as usize)?;
        let gap = self.ast.src.get(expr_end as usize..end as usize)?;
        if whole.contains('\n') || !gap.chars().all(|c| c == ',' || c == ' ') {
            return None;
        }
        Some(vec![
            Edit {
                span: self.ast.span(callee),
                replace: format!("{recv}.{member}"),
            },
            Edit {
                span: Span { start, end },
                replace: String::new(),
            },
        ])
    }

    /// What `x.member(…)` reaches for a receiver of type `at`, against
    /// `item` (ordinary method lookup, IV-22f order); `None` when it
    /// reaches no method.
    fn short_form_reaches(&self, at: &Ty, member: &str, item: &Item) -> Option<Reach> {
        match self.env.member(at, member, true) {
            f if same_item(&f, item) => Some(Reach::Same),
            Found::Ambiguous(_) => Some(Reach::Ambiguous),
            Found::Own(_) | Found::Iface { item: Some(_), .. } => Some(Reach::Other),
            _ => None,
        }
    }

    /// Whether method `it` has a `deprecated use` clause.
    fn deprecated(&self, it: &Item) -> bool {
        self.env.deps.by_decl.contains_key(&(it.unit, it.node))
    }

    /// Whether `R.f`, which names the type without its arguments, reaches
    /// the impl of `iface` that `I.f` reaches on `r`. A refinement's type
    /// path does not reach a base's impl, so for one the impl must be on
    /// its own level.
    fn reaches(&self, r: &Ty, iface: &Def, member: &str) -> bool {
        let Ty::Named(d @ Def::Pkg { .. }, _) = r else {
            return false;
        };
        let head = Ty::Named(d.clone(), Vec::new());
        let own_level =
            self.env.refinement_base(&head).is_none() || self.env.impl_here(&head, iface).is_some();
        own_level
            && matches!(
                self.env.member(&head, member, true),
                Found::Iface { iface: Some(e), .. } if e == *iface
            )
    }

    /// The fix rewriting callee path `callee` to interface path `I.f`, when
    /// interface `iface` is visible here and this file can name it
    /// (decisions SB-6c, IV-22m).
    fn iface_fix(&self, callee: u32, iface: &Def, member: &str) -> Option<(String, Vec<Edit>)> {
        if !self.env.iface_visible(iface, self.module) {
            return None;
        }
        let shown = match iface {
            Def::Prelude(n) => (*n).to_string(),
            Def::Std(m, n) => format!("{}.{n}", self.env.std_qualifier_in(self.unit, m)?),
            Def::Pkg { module, name } if *module == self.module => name.to_string(),
            Def::Pkg { module, name } => {
                format!("{}.{name}", self.env.qualifier_in(self.unit, *module)?)
            }
        };
        Some((
            format!("write `{shown}.{member}`"),
            vec![Edit {
                span: self.ast.span(callee),
                replace: format!("{shown}.{member}"),
            }],
        ))
    }

    /// The fix of `I.f(…)` → `R.f(…)`, when this file can name `R`.
    fn type_fix(
        &self,
        callee: u32,
        r: &Ty,
        iface: &Def,
        member: &str,
    ) -> Option<(String, Vec<Edit>)> {
        let Ty::Named(Def::Pkg { module, name }, _) = r else {
            return None;
        };
        if !self.reaches(r, iface, member) {
            return None;
        }
        let shown = if *module == self.module {
            name.to_string()
        } else {
            let seg = self.env.qualifier_in(self.unit, *module)?;
            format!("{seg}.{name}")
        };
        Some((
            format!("write `{shown}.{member}`"),
            vec![Edit {
                span: self.ast.span(callee),
                replace: format!("{shown}.{member}"),
            }],
        ))
    }

    /// A receiver path that is E0199 is its call's one report: the `mut`
    /// receiver's write-back is not judged as well (E0700, E0197).
    fn quiet_receiver(&mut self, args: &[(u32, Ty)]) {
        let Some(x) = args.first().and_then(|(a, _)| self.ast.nodes(*a).next()) else {
            return;
        };
        self.mut_arg_params.retain(|(y, _)| *y != x);
    }

    /// E0199 for a second spelling: each fix is its own rewrite, so one
    /// with a fix is reported at every site (decision MB-15).
    fn path_error(
        &mut self,
        t: &Ty,
        member: &str,
        span: Span,
        msg: String,
        fix: Option<(String, Vec<Edit>)>,
    ) {
        self.path_error_as("call-method-receiver-missing", t, member, span, msg, fix);
    }

    /// `path_error` under `code`.
    fn path_error_as(
        &mut self,
        code: &'static str,
        t: &Ty,
        member: &str,
        span: Span,
        msg: String,
        fix: Option<(String, Vec<Edit>)>,
    ) {
        match fix {
            Some((label, edits)) => {
                let d =
                    Diagnostic::error(code, span, msg).with_fix(label, Applicability::Safe, edits);
                self.out.push(d);
            }
            None => self.member_error(t, member, code, span, msg),
        }
    }
}

/// Whether a lookup found `item` itself.
fn same_item(found: &Found, item: &Item) -> bool {
    let it = match found {
        Found::Own(it) => it,
        Found::Iface { item: Some(it), .. } => it,
        _ => return false,
    };
    it.unit == item.unit && it.node == item.node
}

/// Whether `t` still holds an inference variable.
fn has_var(t: &Ty, depth: usize) -> bool {
    if depth > crate::types::ty::MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Var(_) => true,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => a.iter().any(|x| has_var(x, depth + 1)),
        Ty::Fn(ps, r) => ps.iter().any(|(_, x)| has_var(x, depth + 1)) || has_var(r, depth + 1),
        _ => false,
    }
}

/// Whether variable `s` sits in `t` through type arguments and tuple
/// elements, where a nested `Self` settles (decision IV-22k).
fn holds_self(t: &Ty, s: &Ty, depth: usize) -> bool {
    if depth > crate::types::ty::MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Named(_, a) | Ty::Tuple(a) => a.iter().any(|x| x == s || holds_self(x, s, depth + 1)),
        _ => false,
    }
}

/// `t` with variable `s` put as `level` through type arguments and tuple
/// elements, where [`holds_self`] finds it.
fn put_self(t: &Ty, s: &Ty, level: &Ty, depth: usize) -> Ty {
    if t == s {
        return level.clone();
    }
    if depth > crate::types::ty::MAX_DEPTH {
        return t.clone();
    }
    let put = |a: &Vec<Ty>| a.iter().map(|x| put_self(x, s, level, depth + 1)).collect();
    match t {
        Ty::Named(d, a) => Ty::Named(d.clone(), put(a)),
        Ty::Tuple(a) => Ty::Tuple(put(a)),
        _ => t.clone(),
    }
}

/// Whether two signatures of one interface method agree (decision GN-28):
/// `Ok` with `Yes`, or `Unknown` where an undecided part could still make
/// them equal; `Err` with the first parameter that differs, or `None` for
/// the result.
fn sig_match(a: &Sig, b: &Sig) -> Result<Tri, Option<usize>> {
    let mut acc = Tri::Yes;
    let all = a
        .params
        .iter()
        .zip(&b.params)
        .map(|(x, y)| (&x.ty, &y.ty))
        .enumerate()
        .map(|(i, p)| (Some(i), p))
        .chain([(None, (&a.result, &b.result))]);
    for (at, (x, y)) in all {
        match args_match(std::slice::from_ref(x), std::slice::from_ref(y)) {
            Tri::No => return Err(at),
            Tri::Unknown => acc = Tri::Unknown,
            Tri::Yes => {}
        }
    }
    Ok(acc)
}

/// Whether `Self`, the last type parameter of interface signature `sig`,
/// appears only as its receiver: what a union can be called with, and
/// what a union meeting the bound needs (decision UN-7).
pub(in crate::types) fn self_only_receiver(sig: &Sig) -> bool {
    let uses = self_use(sig);
    sig.tparams.last().is_some() && sig.receiver.is_some() && !uses.in_params && !uses.in_result
}

/// Where `Self` appears in a signature, outside its receiver.
#[derive(Default)]
struct SelfUse {
    /// In some parameter's type.
    in_params: bool,
    /// Inside some parameter's type, not as the whole of it (`List<Self>`).
    nested_param: bool,
    /// In the result type.
    in_result: bool,
}

/// Where `Self`, the last type parameter of interface signature `sig`,
/// appears; nowhere when `sig` has no type parameter.
fn self_use(sig: &Sig) -> SelfUse {
    let Some(id) = sig.tparams.last() else {
        return SelfUse::default();
    };
    let mentioned = |t: &Ty| mentions_id(t, id, 0);
    SelfUse {
        in_params: sig.params.iter().any(|p| mentioned(&p.ty)),
        nested_param: sig
            .params
            .iter()
            .any(|p| !matches!(&p.ty, Ty::Param(q) if q == id) && mentioned(&p.ty)),
        in_result: mentioned(&sig.result),
    }
}

fn mentions_id(t: &Ty, id: &ParamId, depth: usize) -> bool {
    if depth > super::super::ty::MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Param(p) => p == id,
        Ty::Named(_, args) | Ty::Tuple(args) | Ty::Union(args) => {
            args.iter().any(|a| mentions_id(a, id, depth + 1))
        }
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, a)| mentions_id(a, id, depth + 1)) || mentions_id(r, id, depth + 1)
        }
        _ => false,
    }
}

/// `R.of(value: Base) -> Option<R>`, the signature of refinement `r`'s
/// `.of` (DOC-SPEC 12).
pub(super) fn of_sig(base: Ty, r: Ty) -> Sig {
    Sig {
        params: vec![Param {
            node: 0,
            name: "value".to_string(),
            labeled: false,
            mode: Mode::Read,
            ty: base,
        }],
        result: Ty::prelude("Option", vec![r]),
        tparams: Vec::new(),
        receiver: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{STD_CONTRACTS, STD_REQUIRES};

    #[test]
    fn std_requires_names_the_std_contracts() {
        let mut judged: Vec<&str> = STD_REQUIRES.iter().map(|(k, _)| *k).collect();
        let mut contracts = STD_CONTRACTS.to_vec();
        judged.sort_unstable();
        contracts.sort_unstable();
        assert_eq!(judged, contracts);
        for (key, shown) in STD_REQUIRES {
            assert!(key.ends_with(shown), "{key} shows as {shown}");
        }
    }
}
