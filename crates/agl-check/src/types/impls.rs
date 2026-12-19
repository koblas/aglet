//! Conformance and coherence of `impl Interface for Type` (spec section 6,
//! design 017).
//!
//! - E0231: an `impl` outside the module that defines its interface or
//!   its type; a second `impl` of one interface for a type an earlier
//!   one already covers, whatever the interface's arguments; and an `impl`
//!   on a refinement of an interface its base already implements.
//! - E0230: a member the interface declares that the `impl` lacks, one
//!   whose signature differs from the interface's, one the interface does
//!   not declare, and any `impl Data for T` or `impl Json for T`: the
//!   compiler implements both.
//! - E0250 at an `impl` whose type makes a law's parameter not `Data`
//!   ([`law_data`]).

use super::env::{Env, IfaceMember, ImplEntry, Sig, impls_overlap};
use super::ty::{Def, Mode, ParamId, Ty, has_unknown, subst, write_ty};
use crate::syntax::Ast;
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind};
use std::collections::HashSet;

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    inherent(env, unit, out);
    for (i, e) in env.impls.iter().enumerate() {
        if e.unit != unit {
            continue;
        }
        let Some(iface) = &e.iface else { continue };
        // A union target is a bare union: its E0200 is the one report
        // (decision UN-1).
        if matches!(e.target, Ty::Union(_)) {
            continue;
        }
        let c = Check {
            env,
            unit,
            e,
            iface,
        };
        // `Data` and `Json` are the compiler's: placement and members are moot.
        if super::is_marker(iface) {
            c.data(out);
            continue;
        }
        if is_misplaced(e) {
            c.misplaced(out);
        } else {
            c.unconstrained(out);
            // An earlier impl that covers this one (a blanket impl, say)
            // is reported first: a newtype would not escape it.
            let earlier = shadowed(env, i);
            match (earlier, &e.over_base) {
                (Some(f), _) => c.duplicate(f, out),
                (None, Some(base)) => c.over_base(base, out),
                (None, None) => {}
            }
            // An impl on a refinement must go, so its members are not
            // judged against the interface: one root cause.
            if e.over_base.is_some() {
                continue;
            }
            if earlier.is_none() {
                c.impure(out);
            }
        }
        c.conformance(out);
    }
}

/// The earlier impl of the same interface that overlaps impl `i`, when
/// there is one: a duplicate, or a blanket impl that covers it. Impl `i`
/// then has its E0231 there, and that is its one report. Misplaced
/// impls, impls on a refinement and unresolved targets shadow nothing.
pub(crate) fn shadowed<'e, 'a>(env: &'e Env<'a>, i: usize) -> Option<&'e ImplEntry<'a>> {
    let e = env.impls.get(i)?;
    if e.iface.is_none() || is_misplaced(e) || has_unknown(&e.target, 0) {
        return None;
    }
    env.impls.iter().take(i).find(|f| {
        f.iface == e.iface
            && f.over_base.is_none()
            && !is_misplaced(f)
            && !has_unknown(&f.target, 0)
            && impls_overlap(f, e)
    })
}

/// One `law` of an interface, as [`law_data`] reads it (design 485).
#[derive(Clone, Debug)]
pub(crate) struct LawInfo {
    pub(crate) name: String,
    /// Each parameter: its name, its type as written, and that type
    /// lowered with `Self` and the interface's type parameters free.
    pub(crate) params: Vec<(String, String, Ty)>,
    /// The body compares `Self` with `==` or `!=` (decision GN-10).
    pub(crate) self_eq: bool,
    /// A parameter type already has a diagnostic: the law is reported
    /// there, and at no impl.
    pub(crate) flagged: bool,
}

/// Each interface's laws, in declaration order.
pub(crate) type Laws = Vec<(Def, LawInfo)>;

/// E0250 at each `impl I for T` whose target, put for `Self` and its
/// interface arguments for `I`'s type parameters, makes a parameter of
/// one of `I`'s laws not `Data`, or whose laws compare `Self` with `==`
/// and `T` is not `Data` (DOC-SPEC 6 and 12, decisions GN-10, LT-2c).
/// One per impl, naming the first such parameter, laws in order. `laws`
/// holds each interface's laws in declaration order. Runs once every file
/// is typed: the laws and the impls may be in different files.
pub(crate) fn law_data(env: &Env<'_>, laws: &[(Def, LawInfo)], extra: &mut [Vec<Diagnostic>]) {
    let ord = [prelude_ord()];
    for (i, e) in env.impls.iter().enumerate() {
        let Some(iface) = &e.iface else { continue };
        let own: Vec<&LawInfo> = if *iface == Def::Prelude("Ord") {
            ord.iter().collect()
        } else {
            laws.iter()
                .filter(|(d, _)| d == iface)
                .map(|(_, l)| l)
                .collect()
        };
        // A bare union, a misplaced impl, one an earlier impl overlaps, an
        // impl on a refinement and the wrong number of interface arguments
        // have their own report (UN-1, E0231, E0200); an unresolved bound
        // has its E0199 (GN-20).
        if own.is_empty()
            || matches!(e.target, Ty::Union(_))
            || is_misplaced(e)
            || shadowed(env, i).is_some()
            || env.lost_param(&e.target)
            || e.over_base.is_some()
            || iface_arity(env, iface).is_some_and(|n| n != e.iface_args.len())
        {
            continue;
        }
        let (Some(ast), Some(out)) = (env.ast(e.unit), extra.get_mut(e.unit)) else {
            continue;
        };
        let types = header_types(&ast, e.node);
        let span = target_span(&ast, e.node);
        // A target or interface argument that already has a diagnostic (a
        // bound it breaks, a name error) is that one root cause, and so is
        // one on the interface path (E0220, say), but for a missing member
        // (E0230): the laws are judged whatever the members. An operator's
        // impl on a resource type has `type-operator-not-pure` there, pushed
        // by `check_file` before this runs (CP-10).
        let path = types.first().copied().filter(|_| types.len() > 1);
        let within = |s: Span, o: Span| o.start <= s.start && s.end <= o.end;
        if out.iter().any(|d| {
            within(d.span, span)
                || path.is_some_and(|p| {
                    within(d.span, p) && !agl_syntax::codes::IMPL_MISMATCH.contains(&d.code)
                })
        }) {
            continue;
        }
        let iname = env.def_name(e.unit, iface);
        let Some(message) = own
            .iter()
            .filter(|l| !l.flagged)
            .find_map(|l| law_hit(env, e, &iname, l))
        else {
            continue;
        };
        out.push(Diagnostic::error("type-data-not-satisfied", span, message));
    }
}

/// The spans of the types in `impl` `node`'s header: the interface path,
/// when there is one, then the target.
fn header_types(ast: &Ast<'_>, node: u32) -> Vec<Span> {
    ast.nodes(node)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .map(|c| ast.span(c))
        .collect()
}

/// The target type of `impl` `node`, or the whole `impl` when it has none.
fn target_span(ast: &Ast<'_>, node: u32) -> Span {
    header_types(ast, node)
        .last()
        .copied()
        .unwrap_or_else(|| ast.span(node))
}

/// Whether `t`'s head is a package type declared `resource` (decision
/// CP-10): its arguments and fields are not looked at.
fn resource_target(env: &Env<'_>, t: &Ty) -> bool {
    let Ty::Named(Def::Pkg { module, name }, _) = t else {
        return false;
    };
    let Some(it) = env.table(*module).and_then(|tb| tb.types.get(&**name)) else {
        return false;
    };
    env.ast(it.unit)
        .is_some_and(|ast| ast.has_keyword(it.node, Keyword::Resource))
}

/// The E0250 message when law `law` of interface `iname`, put to `e`'s
/// target and interface arguments, takes a parameter that is not `Data`,
/// or compares a `Self` that is not (GN-10, only when no parameter is the
/// cause).
fn law_hit(env: &Env<'_>, e: &ImplEntry<'_>, iname: &str, law: &LawInfo) -> Option<String> {
    let put = |p: &ParamId| {
        if p.index == usize::MAX {
            Some(e.target.clone())
        } else {
            e.iface_args.get(p.index).cloned()
        }
    };
    for (name, written, t) in &law.params {
        let t = subst(t, &put, 0);
        if env.is_data(&t) == super::Tri::No {
            let shown = env.show_ty(e.unit, &t);
            let here = match lacks_data(env, &t) {
                Some(p) if t == Ty::Param(p.clone()) => {
                    format!("`{shown}`: add the bound `{}: Data`", p.name)
                }
                Some(p) => format!(
                    "`{shown}`, and `{}` inside it is not `Data`: add the bound `{}: Data`",
                    p.name, p.name
                ),
                None => format!("`{shown}`, which {HOLDS}"),
            };
            return Some(format!(
                "`{iname}.{}` takes `{name}: {written}`, and a law's parameters are generated, so each must be `Data`: here `{name}` is {here}",
                law.name
            ));
        }
    }
    (law.self_eq && env.is_data(&e.target) == super::Tri::No).then(|| {
        format!(
            "`{iname}`'s laws compare `Self` values, so a type implementing it must be `Data`, and `{}` is not: {}",
            env.show_ty(e.unit, &e.target),
            not_data_why(env, &e.target)
        )
    })
}

/// Why `t`, not `Data`, is not: an impl parameter that lacks the bound,
/// bare or inside, or what it holds.
fn not_data_why(env: &Env<'_>, t: &Ty) -> String {
    match lacks_data(env, t) {
        Some(p) if *t == Ty::Param(p.clone()) => format!("add the bound `{}: Data`", p.name),
        Some(p) => format!(
            "`{}` inside it is not: add the bound `{}: Data`",
            p.name, p.name
        ),
        None => format!("it {HOLDS}"),
    }
}

/// What a type that is not `Data` for no parameter's sake holds.
const HOLDS: &str = "holds a function, a `Seq`, a resource or a handle";

/// The impl parameter in `t`, bare or inside, that lacks the bound
/// `Data`.
fn lacks_data(env: &Env<'_>, t: &Ty) -> Option<ParamId> {
    super::ty::find_param(t, 0, &|p| {
        env.is_data(&Ty::Param(p.clone())) == super::Tri::No
    })
}

/// The laws of prelude `Ord` (DOC-SPEC 6, LT-3) as [`law_data`] reads
/// them: both take only `Self`, so one stands for the two. Keep in step
/// with `Law::OrdAntisymmetric` in `lower/laws.rs`, which runs them.
fn prelude_ord() -> LawInfo {
    let self_ty = Ty::Param(ParamId {
        unit: usize::MAX,
        owner: u32::MAX,
        index: usize::MAX,
        name: std::rc::Rc::from("Self"),
    });
    LawInfo {
        name: "antisymmetric".to_string(),
        params: vec![("a".to_string(), "Self".to_string(), self_ty)],
        self_eq: false,
        flagged: false,
    }
}

/// How many type parameters interface `iface` declares, when known.
fn iface_arity(env: &Env<'_>, iface: &Def) -> Option<usize> {
    match iface {
        Def::Pkg { module, name } => env
            .table(*module)
            .and_then(|tb| tb.types.get(&**name))
            .and_then(|it| {
                env.ast(it.unit)
                    .map(|a| Env::tparam_names(&a, it.node).len())
            }),
        _ => Some(0),
    }
}

/// The functions of every `impl I for T` whose signature differs from
/// `I`'s, for [`Env::mismatched`].
pub(crate) fn mismatched(env: &Env<'_>) -> HashSet<(usize, u32)> {
    let mut out = HashSet::new();
    for e in &env.impls {
        let Some(iface) = &e.iface else { continue };
        let c = Check {
            env,
            unit: e.unit,
            e,
            iface,
        };
        if !c.arity_ok() {
            continue;
        }
        for it in e.methods.values() {
            if let IfaceMember::Fn(sig) = env.iface_member(iface, c.name_of(it.node).as_str())
                && c.differs(it.node, &sig).is_some()
            {
                out.insert((e.unit, it.node));
            }
        }
    }
    out
}

/// E0231 for an inherent `impl T` outside the module that defines `T`
/// (spec section 5).
fn inherent(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let Some(root) = ast.tree().root() else {
        return;
    };
    let module = env.module_of(unit);
    for imp in ast.nodes(root) {
        if ast.kind(imp) != Some(SyntaxKind::ImplDecl) || ast.has_keyword(imp, Keyword::For) {
            continue;
        }
        let sc = env.impl_scope(unit, imp);
        if let Some(t) = &sc.self_ty {
            unused_params(&ast, imp, t, None, out);
        }
        let at = match &sc.self_ty {
            None | Some(Ty::Unknown) => continue,
            Some(Ty::Named(Def::Pkg { module: m, .. }, _)) if Some(*m) == module => continue,
            Some(Ty::Named(d, _)) => env.def_name(unit, d),
            Some(t) => {
                let mut s = String::new();
                write_ty(&mut s, t, &|_| None, &|d| env.def_name(unit, d), 0);
                s
            }
        };
        let span = ast
            .nodes(imp)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .last()
            .map_or_else(|| ast.span(imp), |c| ast.span(c));
        out.push(Diagnostic::error(
            "type-impl-misplaced",
            span,
            format!(
                "an inherent `impl {at}` must be in the module that defines `{at}`, and this module does not: declare a type of your own, or an interface"
            ),
        ));
    }
}

/// Where a definition lives, when it is the package's.
fn home(d: &Def) -> Option<usize> {
    match d {
        Def::Pkg { module, .. } => Some(*module),
        _ => None,
    }
}

/// Whether `e` is in neither the interface's module nor the module of its
/// target's head (decision IM-2). Unresolved parts are never misplaced.
pub(crate) fn is_misplaced(e: &ImplEntry<'_>) -> bool {
    let Some(iface) = &e.iface else { return false };
    let target = match &e.target {
        Ty::Unknown => return false,
        Ty::Named(d, _) => home(d),
        _ => None,
    };
    home(iface) != Some(e.module) && target != Some(e.module)
}

struct Check<'c, 'a> {
    env: &'c Env<'a>,
    unit: usize,
    e: &'c ImplEntry<'a>,
    iface: &'c Def,
}

impl Check<'_, '_> {
    fn show(&self, t: &Ty) -> String {
        let mut s = String::new();
        write_ty(
            &mut s,
            t,
            &|_| None,
            &|d| self.env.def_name(self.unit, d),
            0,
        );
        s
    }

    fn iname(&self) -> String {
        self.env.def_name(self.unit, self.iface)
    }

    /// The interface path in the `impl`'s header.
    fn header(&self) -> Span {
        let Some(ast) = self.env.ast(self.unit) else {
            return Span::default();
        };
        ast.nodes(self.e.node)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .map_or_else(|| ast.span(self.e.node), |c| ast.span(c))
    }

    /// The target's name without arguments: the type an `impl` is for.
    fn head(&self) -> String {
        match &self.e.target {
            Ty::Named(d, _) => self.env.def_name(self.unit, d),
            t => self.show(t),
        }
    }

    /// An operator's interface (the four of `env::is_operator_iface`, each
    /// with its method and a plain name to suggest; any other interface is
    /// not judged) on a resource type: its methods take the
    /// resource as receiver, and an operator method must be pure
    /// (DOC-SPEC 6, 8; decisions CP-9, CP-10). At the target, as
    /// [`law_data`] reports, which then leaves the impl alone.
    fn impure(&self, out: &mut Vec<Diagnostic>) {
        if !resource_target(self.env, &self.e.target) {
            return;
        }
        let Some(ast) = self.env.ast(self.unit) else {
            return;
        };
        let (i, h) = (self.iname(), self.head());
        let (method, plain) = match self.iface {
            Def::Prelude("Add") => ("add", "plus"),
            Def::Prelude("Sub") => ("sub", "minus"),
            Def::Prelude("Mul") => ("mul", "times"),
            Def::Prelude("Ord") => ("cmp", "compare"),
            _ => return,
        };
        out.push(Diagnostic::error(
            "type-operator-not-pure",
            target_span(&ast, self.e.node),
            format!(
                "`{h}` is a resource type, so the receiver of `{i}.{method}` is a resource and the method is not pure, as an operator method must be: give `{h}` a plain method instead, such as `fn {plain}`"
            ),
        ));
    }

    fn misplaced(&self, out: &mut Vec<Diagnostic>) {
        let (i, t) = (self.iname(), self.show(&self.e.target));
        let message = if matches!(self.e.target, Ty::Param(_)) {
            format!(
                "`impl {i} for {t}` covers every type, so it must be in the module that defines `{i}`, and this module does not"
            )
        } else {
            let h = self.head();
            format!(
                "`impl {i} for {t}` must be in the module that defines `{i}` or the one that defines `{h}`, and this module defines neither"
            )
        };
        out.push(Diagnostic::error(
            "type-impl-misplaced",
            self.header(),
            message,
        ));
    }

    fn duplicate(&self, first: &ImplEntry<'_>, out: &mut Vec<Diagnostic>) {
        let i = self.iname();
        let t = self.show(&self.e.target);
        let ft = self.show(&first.target);
        let what = if ft == t {
            format!("`{i}` is already implemented for `{t}`")
        } else {
            format!("`impl {i} for {t}` overlaps the earlier `impl {i} for {ft}`")
        };
        let mut d = Diagnostic::error(
            "type-impl-duplicate",
            self.header(),
            format!(
                "{what}: a type implements an interface at most once, whatever the interface's arguments"
            ),
        );
        if first.unit == self.unit
            && let Some(ast) = self.env.ast(self.unit)
        {
            d.related.push(Related {
                span: ast.span(first.node),
                message: format!("`{i}` is implemented here"),
            });
        }
        out.push(d);
    }

    /// E0231 for an `impl` on a refinement of an interface its base `base`
    /// already implements: a refinement is its base with a constraint. Or,
    /// for an operator's interface its root `base` lacks, an impl that
    /// would never run: an operand is read at its base type (DOC-SPEC 12).
    fn over_base(&self, base: &Ty, out: &mut Vec<Diagnostic>) {
        let (i, t, b) = (self.iname(), self.show(&self.e.target), self.show(base));
        // The newtype is declared where the refinement is, under its own
        // name.
        // A generic one keeps its parameters, as the impl names them.
        let own = match &self.e.target {
            Ty::Named(Def::Pkg { name, .. }, args)
                if !args.is_empty() && args.iter().all(|a| matches!(a, Ty::Param(_))) =>
            {
                let ps: Vec<String> = args.iter().map(|a| self.show(a)).collect();
                format!("{name}<{}>", ps.join(", "))
            }
            Ty::Named(Def::Pkg { name, .. }, _) => name.to_string(),
            _ => t.clone(),
        };
        let msg = if self.e.inert_op {
            format!(
                "`{t}` is a refinement of `{b}`, and an operand of an operator is always read at its base type, so an `impl` of `{i}` on a refinement would never run; for an operator of its own, declare a newtype in its place, as in `type {own} = new {b}`"
            )
        } else {
            format!(
                "`{t}` is a refinement of `{b}`, which already implements `{i}`: a refinement is its base with a constraint, so this is a second implementation; for behaviour of its own, declare a newtype in its place, as in `type {own} = new {b}`"
            )
        };
        out.push(Diagnostic::error("type-impl-duplicate", self.header(), msg));
    }

    /// The names of the interface's functions, in declaration order, or
    /// `None` when they are not known.
    fn declared(&self) -> Option<Vec<String>> {
        match self.iface {
            Def::Prelude(n) => super::env::PRELUDE_IFACE_METHODS
                .iter()
                .find(|(i, _)| i == n)
                .map(|(_, ms)| ms.iter().map(|m| (*m).to_string()).collect()),
            Def::Pkg { module, name } => self.env.iface_methods(*module, name),
            Def::Std(m, n) => Some(self.env.std_iface_methods(m, n)),
        }
    }

    fn conformance(&self, out: &mut Vec<Diagnostic>) {
        let Some(ast) = self.env.ast(self.unit) else {
            return;
        };
        let iname = self.iname();
        let arity_ok = self.arity_ok();
        let Some(declared) = self.declared() else {
            return;
        };
        // A `let` of a declared name is reported where it stands, below.
        let consts: Vec<String> = ast
            .nodes(self.e.node)
            .filter(|&f| ast.kind(f) == Some(SyntaxKind::ConstDecl))
            .filter_map(|f| ast.lower(f).map(|t| ast.text(t).to_string()))
            .collect();
        let missing: Vec<&String> = declared
            .iter()
            .filter(|m| !self.e.methods.contains_key(m.as_str()) && !consts.contains(m))
            .collect();
        if !missing.is_empty() {
            let names: Vec<String> = missing.iter().map(|m| format!("`{m}`")).collect();
            out.push(Diagnostic::error(
                "type-impl-member-missing",
                self.header(),
                format!(
                    "`impl {iname} for {}` lacks {} that `{iname}` declares",
                    self.show(&self.e.target),
                    super::infer::listed(&names)
                ),
            ));
        }
        for f in ast.nodes(self.e.node) {
            let kind = ast.kind(f);
            if !matches!(kind, Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl)) {
                continue;
            }
            let Some(t) = ast.lower(f) else { continue };
            let name = ast.text(t);
            let span = ast.token_span(t);
            // A second member of one name has its E0196.
            if kind == Some(SyntaxKind::FnDecl)
                && self.e.methods.get(name).is_some_and(|it| it.node != f)
            {
                continue;
            }
            match self.env.iface_member(self.iface, name) {
                IfaceMember::Fn(sig) if kind == Some(SyntaxKind::FnDecl) => {
                    self.requires(f, name, out);
                    // A wrong argument count is reported where the header's
                    // type arguments are checked (design 018).
                    if !arity_ok {
                        continue;
                    }
                    if let Some(why) = self.differs(f, &sig) {
                        let mut d = Diagnostic::error(
                            "type-impl-signature-mismatch",
                            span,
                            format!("`{name}` does not match `{iname}.{name}`: {why}"),
                        );
                        self.relate(&mut d, name);
                        out.push(d);
                    }
                }
                IfaceMember::Fn(_) => out.push(Diagnostic::error(
                    "type-impl-signature-mismatch",
                    span,
                    format!(
                        "`{iname}.{name}` is a function, and this `let` is a constant: write `fn {name}` with `{iname}`'s signature"
                    ),
                )),
                IfaceMember::Law => out.push(Diagnostic::error(
                    "type-impl-law-forbidden",
                    span,
                    format!(
                        "`{name}` is a law of `{iname}`, which the test runner checks; an `impl` gives only the functions `{iname}` declares: remove `{name}`"
                    ),
                )),
                _ => out.push(Diagnostic::error(
                    "type-impl-member-unknown",
                    span,
                    format!(
                        "`{iname}` declares no function `{name}`; an `impl {iname} for …` holds only those it declares: move `{name}` to an inherent `impl`"
                    ),
                )),
            }
        }
    }

    fn data(&self, out: &mut Vec<Diagnostic>) {
        out.push(Diagnostic::error(
            "type-json-impl-forbidden",
            self.header(),
            match self.iface {
                Def::Prelude("Json") => "`Json` is implemented by the compiler for every `Data` type with a JSON codec; it cannot be implemented by hand: remove this `impl`",
                _ => "`Data` is implemented by the compiler for every type whose values hold no function, handle or resource; it cannot be implemented by hand: remove this `impl`",
            }
            .to_string(),
        ));
    }

    /// The name of `FnDecl` `f`.
    fn name_of(&self, f: u32) -> String {
        self.env
            .ast(self.unit)
            .and_then(|ast| ast.lower(f).map(|t| ast.text(t).to_string()))
            .unwrap_or_default()
    }

    /// Whether the header gives the interface as many type arguments as
    /// it declares parameters.
    fn arity_ok(&self) -> bool {
        iface_arity(self.env, self.iface).is_none_or(|n| n == self.e.iface_args.len())
    }

    /// E0230 on a `requires` clause of an impl function: the interface's
    /// signature takes no clause, so a caller through it could not see the
    /// precondition (decision IM-10).
    fn requires(&self, f: u32, name: &str, out: &mut Vec<Diagnostic>) {
        let Some(ast) = self.env.ast(self.unit) else {
            return;
        };
        for c in ast.nodes(f) {
            if ast.kind(c) == Some(SyntaxKind::Clause) && ast.has_keyword(c, Keyword::Requires) {
                let iname = self.iname();
                out.push(Diagnostic::error(
                    "contract-impl-requires-forbidden",
                    ast.span(c),
                    format!(
                        "`{name}` adds a `requires` clause that `{iname}.{name}` does not have, and a caller through `{iname}` cannot see it: check the condition in the body"
                    ),
                ));
            }
        }
    }

    /// E0231 on a type parameter of the `impl` that its target does not
    /// use: the `impl` would implement the interface once per argument
    /// (decision IM-12).
    fn unconstrained(&self, out: &mut Vec<Diagnostic>) {
        if let Some(ast) = self.env.ast(self.unit) {
            unused_params(&ast, self.e.node, &self.e.target, Some(&self.iname()), out);
        }
    }

    /// The interface's declaration of `name`, as related information.
    fn relate(&self, d: &mut Diagnostic, name: &str) {
        let Def::Pkg {
            module,
            name: iname,
        } = self.iface
        else {
            return;
        };
        let Some(it) = self
            .env
            .table(*module)
            .and_then(|tb| tb.types.get(&**iname))
        else {
            return;
        };
        if it.unit != self.unit {
            return;
        }
        let Some(ast) = self.env.ast(it.unit) else {
            return;
        };
        let sig = ast.nodes(it.node).find(|&f| {
            ast.kind(f) == Some(SyntaxKind::FnSig)
                && ast.lower(f).is_some_and(|t| ast.text(t) == name)
        });
        if let Some(f) = sig {
            d.related.push(Related {
                span: ast.span(f),
                message: format!("`{name}` is declared here"),
            });
        }
    }

    /// The first way impl function `f` differs from the interface's `want`
    /// (decision IM-4), or `None` when it conforms or a type is unknown.
    fn differs(&self, f: u32, want: &Sig) -> Option<String> {
        let ast = self.env.ast(self.unit)?;
        if ast.node_of(f, SyntaxKind::TypeParams).is_some() {
            return Some(
                "it declares type parameters, and an interface's functions take none".to_string(),
            );
        }
        let have = self
            .env
            .item_sig(self.e.methods.get(ast.text(ast.lower(f)?))?);
        // `Self` is last of the interface's parameters; the others are the
        // interface's own, given by the `impl`'s arguments.
        let (self_id, own) = want.tparams.split_last()?;
        let args = &self.e.iface_args;
        let map = |p: &ParamId| {
            if p == self_id {
                return Some(self.e.target.clone());
            }
            own.iter()
                .position(|q| q == p)
                .and_then(|i| args.get(i).cloned())
        };
        let want_ty = |t: &Ty| subst(t, &map, 0);
        match (&want.receiver, &have.receiver) {
            // `take self` on a non-resource where the interface reads is
            // E0502's, whose fix writes the interface's `self`.
            (Some((Mode::Read, _)), Some((Mode::Take, _)))
                if self.env.holds_resource(&self.e.target) == super::ty::Tri::No => {}
            (Some((wm, _)), Some((hm, _))) if wm != hm => {
                return Some(format!(
                    "its receiver is `{}self`, and `{}self` is declared",
                    hm.marker(),
                    wm.marker()
                ));
            }
            (Some(_), None) => {
                return Some("it takes no receiver, and `self` is declared".to_string());
            }
            (None, Some(_)) => {
                return Some("it takes a receiver, and the interface's takes none".to_string());
            }
            _ => {}
        }
        if want.params.len() != have.params.len() {
            return Some(format!(
                "it takes {} parameters besides the receiver, and {} are declared",
                have.params.len(),
                want.params.len()
            ));
        }
        for (w, h) in want.params.iter().zip(&have.params) {
            let wt = want_ty(&w.ty);
            if has_unknown(&wt, 0) || has_unknown(&h.ty, 0) {
                return None;
            }
            let side = |p: &super::env::Param| if p.labeled { "labeled" } else { "positional" };
            if w.labeled != h.labeled {
                return Some(format!(
                    "`{}` is {} here, and `{}` is declared {}",
                    h.name,
                    side(h),
                    w.name,
                    side(w)
                ));
            }
            if w.labeled && w.name != h.name {
                return Some(format!(
                    "the label `{}` is declared `{}`, and a label is part of the call",
                    h.name, w.name
                ));
            }
            if w.mode != h.mode || wt != h.ty {
                return Some(format!(
                    "`{}` is `{}{}`, and `{}{}` is declared",
                    h.name,
                    marker(h.mode),
                    self.show(&h.ty),
                    marker(w.mode),
                    self.show(&wt)
                ));
            }
        }
        let wr = want_ty(&want.result);
        if has_unknown(&wr, 0) || has_unknown(&have.result, 0) {
            return None;
        }
        if wr != have.result {
            return Some(format!(
                "it returns `{}`, and `{}` is declared",
                self.show(&have.result),
                self.show(&wr)
            ));
        }
        None
    }
}

fn marker(m: Mode) -> &'static str {
    m.marker()
}

/// E0231 on each type parameter of `impl` node `imp` that its target `t`
/// does not use (decision IM-12): under an interface it would implement
/// it once per argument; in an inherent `impl` nothing decides it.
fn unused_params(
    ast: &crate::syntax::Ast<'_>,
    imp: u32,
    t: &Ty,
    iface: Option<&str>,
    out: &mut Vec<Diagnostic>,
) {
    if has_unknown(t, 0) {
        return;
    }
    let Some(tp) = ast.node_of(imp, SyntaxKind::TypeParams) else {
        return;
    };
    for (index, p) in ast.nodes(tp).enumerate() {
        let Some(tok) = ast.upper(p) else { continue };
        if mentions(t, imp, index, 0) {
            continue;
        }
        let name = ast.text(tok);
        let why = match iface {
            Some(i) => format!(
                "so it would implement `{i}` once for every `{name}`: a type implements an interface at most once"
            ),
            None => format!(
                "so nothing decides what `{name}` is: declare it on the functions that need it"
            ),
        };
        out.push(Diagnostic::error(
            "type-impl-parameter-unused",
            ast.token_span(tok),
            format!("`{name}` does not appear in the type this `impl` is for, {why}"),
        ));
    }
}

/// Whether `t` mentions parameter `index` of `impl` node `owner`.
fn mentions(t: &Ty, owner: u32, index: usize, depth: usize) -> bool {
    if depth > super::ty::MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Param(p) => p.owner == owner && p.index == index,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().any(|x| mentions(x, owner, index, depth + 1))
        }
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, x)| mentions(x, owner, index, depth + 1))
                || mentions(r, owner, index, depth + 1)
        }
        _ => false,
    }
}
