//! `@noalloc` bodies (DOC-SPEC 10, "Allocation contract"; design 638):
//! `contract-allocation-forbidden` at each place where a marked function's
//! body or contract clauses allocate.
//!
//! The walk is local (NA-1): a call to a marked function allocates nothing
//! here, since its own body is checked where it is declared. The sites,
//! each reported once at its own span:
//! - a list literal, the empty one included (NA-4);
//! - an f-string with a placeholder;
//! - a function literal that captures a binding from outside it, each
//!   nested one included;
//! - a constructor whose value, as built, is of a recursive sum type
//!   (NA-10);
//! - a call of anything but a function or method marked `@noalloc`: every
//!   library function not on the marked list (NA-2, NA-14), a function value (NA-3), an interface or a
//!   bound (NA-5); a dependency's marked function counts (NA-11);
//! - `+ - * < <= > >=` that runs a package `impl` method not marked, or
//!   goes through a bound (NA-5);
//! - a `for` over a `Seq` (NA-9);
//! - a record made or changed whose invariant is not proved there, when its
//!   clause has one of these ([`instances`], design 937).
//!
//! Not walked: `todo` and an `assert`'s message, built only on the way to
//! a trap (NA-8). Not reported: a value whose type is unknown, a call whose
//! callee did not resolve, and a literal already reported for what it
//! captures.
//!
//! A generic marked function's body is judged as written (NA-16); what it
//! builds over its type parameters is judged at each call in a marked body
//! that instantiates it, through the marked generic functions it reaches
//! ([`instances`], design 842, NA-18).

use super::super::env::Env;
use super::super::ty::{MAX_DEPTH, ParamId, find_param, has_unknown, subst};
use super::interval::clip;
use super::marker::{Runs, operator_method, report};
use super::{Facts, Walk, is_expr};
use crate::items::{Item, ItemKind};
use crate::types::invariant::{Proof, clause_of, site_span};
use crate::types::ty::{Def, Ty};
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const CODE: &str = "contract-allocation-forbidden";

const ATTR: &str = "noalloc";

/// How deep [`instances`] follows calls of marked generic functions.
const MAX_CALL_DEPTH: usize = 32;
/// How many type nodes [`instances`] builds, and passes on as type
/// arguments, for one call before it stops.
const MAX_NODES: usize = 4096;

/// What a marked function's body builds over type parameters and which
/// marked package functions it calls with type arguments (NA-18), for
/// [`instances`]; or the same of a record type's invariant, which runs in
/// each marked function with a site that does not prove it (design 937).
pub(crate) struct Summary {
    /// The function's name, or the clause as written, and the `@noalloc`
    /// attribute's span.
    name: String,
    attr: Span,
    /// Whether this is a clause.
    clause: bool,
    /// What the first allocation in a clause says, `it calls …`, and whether
    /// it is a call of what is not marked.
    allocates: Option<(String, bool)>,
    /// Each value's type, as built, that holds a type parameter and is not
    /// of a recursive sum type, in source order.
    builds: Vec<Ty>,
    /// Each call of a marked package function with type arguments, and each
    /// invariant that runs, in source order.
    calls: Vec<Inst>,
}

/// A call, in call position, of a marked generic package function, or a site
/// that runs the invariant of a record type.
struct Inst {
    /// The function, or the record type.
    callee: Item,
    /// What the site is, as its message names it: `this call`.
    this: String,
    /// What each of the callee's type parameters stands for, settled.
    targs: Vec<(ParamId, Ty)>,
    /// Where the call is reported.
    at: Span,
}

crate::cache::codec::record!(Summary {
    name,
    attr,
    clause,
    allocates,
    builds,
    calls,
});
crate::cache::codec::record!(Inst {
    callee,
    this,
    targs,
    at
});

/// The diagnostics that already report what a literal captures.
const CAPTURE_CODES: &[&str] = &[
    "closure-resource-capture-forbidden",
    "closure-capability-capture-forbidden",
];

/// One allocation: where, and what the message says of it.
struct Site {
    span: Span,
    what: String,
    /// `what` names a call and the callee's missing marker; any other
    /// site's message adds the marked function's.
    call: bool,
}

impl Site {
    fn allocates(span: Span, what: String) -> Option<Site> {
        Some(Site {
            span,
            what,
            call: false,
        })
    }

    fn calls(span: Span, what: String) -> Option<Site> {
        Some(Site {
            span,
            what,
            call: true,
        })
    }
}

fn within(inner: Span, outer: Span) -> bool {
    inner.start >= outer.start && inner.end <= outer.end
}

impl Summary {
    /// Records a value's type, as built and not of a recursive sum type,
    /// when it holds a type parameter and nothing unresolved.
    fn built(&mut self, t: Ty) {
        if find_param(&t, 0, &|_| true).is_some()
            && !has_unknown(&t, 0)
            && !self.builds.contains(&t)
        {
            self.builds.push(t);
        }
    }
}

/// Reports each call, in a marked body, of a marked generic package
/// function whose type arguments make a value it builds, or one built by a
/// marked generic function it reaches, of a recursive sum type that it was
/// not before (NA-18): at most one report per call. A value already of one
/// was reported where it became so. Reports too each site that does not
/// prove an invariant whose clause allocates, or calls what is not marked,
/// unless its type is in `bad`, the record types whose clause has an error
/// (design 937). Runs once every file is typed; `facts` and `out` are by
/// unit, and a unit with no summaries (a dependency) adds nothing.
pub(crate) fn instances(
    env: &Env<'_>,
    facts: &[Facts],
    bad: &HashSet<(usize, u32)>,
    out: &mut [Vec<Diagnostic>],
) {
    for (u, f) in facts.iter().enumerate() {
        let mut fns: Vec<(&u32, &Summary)> = f.noalloc.iter().collect();
        fns.sort_by_key(|(n, _)| **n);
        for (_, s) in fns.into_iter().filter(|(_, s)| !s.clause) {
            for c in &s.calls {
                if bad.contains(&(c.callee.unit, c.callee.node)) {
                    continue;
                }
                let (this, caller) = (&c.this, &s.name);
                let what = if let Some((clause, says, call)) = clause_allocates(facts, c.callee) {
                    let of = env.ast(c.callee.unit).and_then(|a| {
                        let t = a.upper(c.callee.node)?;
                        Some(a.text(t).to_string())
                    });
                    let of = of.unwrap_or_default();
                    let end = if call {
                        String::new()
                    } else {
                        format!(", and `{caller}` is marked `@noalloc`")
                    };
                    format!(
                        "{this} runs the `{clause}` of `{of}`, which is not proved here: {says}{end}"
                    )
                } else {
                    if c.targs.iter().any(|(_, t)| has_unknown(t, 0)) {
                        continue;
                    }
                    let Some((by, t)) = first_recursive(env, facts, c) else {
                        continue;
                    };
                    let tn = env.show_ty(u, &t);
                    format!(
                        "{this} builds, in `{by}`, a value of the recursive type `{tn}`, \
                         which allocates, and `{caller}` is marked `@noalloc`"
                    )
                };
                let d = report(CODE, c.at, what, ATTR, (caller, s.attr));
                if let Some(o) = out.get_mut(u) {
                    o.push(d);
                }
            }
        }
    }
}

/// The first allocation in the clause of record type `it`, or in one that a
/// record made in it does not prove: `it`'s clause as a message shows it,
/// what allocates, and whether that is a call of what is not marked. `None`
/// for a function.
fn clause_allocates(facts: &[Facts], it: Item) -> Option<(String, String, bool)> {
    let root = summary(facts, &it).filter(|s| s.clause)?;
    let shown = |s: &Summary| clip(&s.name, 80);
    let mut seen: HashSet<(usize, u32)> = HashSet::from([(it.unit, it.node)]);
    let mut work = vec![root];
    while let Some(s) = work.pop() {
        if let Some((says, call)) = &s.allocates {
            let says = if std::ptr::eq(s, root) {
                says.clone()
            } else {
                format!("it runs `{}`, and there {says}", shown(s))
            };
            return Some((shown(root), says, *call));
        }
        for c in s.calls.iter().rev() {
            let next = summary(facts, &c.callee).filter(|s| s.clause);
            if let Some(next) = next.filter(|_| seen.insert((c.callee.unit, c.callee.node))) {
                work.push(next);
            }
        }
    }
    None
}

/// The first value that call `c`'s callee builds, itself or through the
/// marked generic functions it reaches, whose type is not of a recursive
/// sum type but is once `c`'s type arguments stand in: the name of the
/// function that builds it, and that type.
fn first_recursive<'f>(env: &Env<'_>, facts: &'f [Facts], c: &Inst) -> Option<(&'f str, Ty)> {
    open(facts, c.callee).into_iter().find_map(|(by, b)| {
        if env.recursive_sum(&b) {
            return None;
        }
        let t = subst(&b, &|p| lookup(&c.targs, p), 0);
        env.recursive_sum(&t).then_some((by, t))
    })
}

fn lookup(targs: &[(ParamId, Ty)], p: &ParamId) -> Option<Ty> {
    targs.iter().find(|(q, _)| q == p).map(|(_, t)| t.clone())
}

fn summary<'f>(facts: &'f [Facts], it: &Item) -> Option<&'f Summary> {
    facts.get(it.unit)?.noalloc.get(&it.node)
}

/// A marked function under the type arguments it is reached with, as
/// [`open`] keys it: the function's unit and node, and what each of its
/// type parameters that does not stand for itself stands for, by position.
type Reached = (usize, u32, Vec<(ParamId, Ty)>);

fn reached(it: &Item, map: &[(ParamId, Ty)]) -> Reached {
    let mut m: Vec<(ParamId, Ty)> = (map.iter())
        .filter(|(p, t)| !matches!(t, Ty::Param(q) if q == p))
        .cloned()
        .collect();
    m.sort_by_key(|(p, _)| (p.unit, p.owner, p.index));
    (it.unit, it.node, m)
}

/// Charges to `left` the nodes of `t` once `map` stands in for its type
/// parameters, without building it: whether that spends more than `left`.
/// A part nested past [`MAX_DEPTH`] spends it all.
fn over_budget(t: &Ty, map: &[(ParamId, Ty)], left: &mut usize, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    if let Ty::Param(p) = t
        && let Some((_, m)) = map.iter().find(|(q, _)| q == p)
    {
        return over_budget(m, &[], left, depth);
    }
    let Some(rest) = left.checked_sub(1) else {
        return true;
    };
    *left = rest;
    let mut o = |x: &Ty| over_budget(x, map, left, depth + 1);
    match t {
        Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => ts.iter().any(o),
        Ty::Fn(ps, r) => ps.iter().any(|(_, p)| o(p)) || o(r),
        _ => false,
    }
}

/// What marked function `root` builds over type parameters, itself or
/// through the marked generic functions it calls, written in `root`'s own
/// type parameters, each with the name of the function that builds it,
/// first seen first. The walk is depth-first in source order with an
/// explicit stack. It follows a function under given type arguments once,
/// unless it reaches it again less deep; goes at most [`MAX_CALL_DEPTH`]
/// functions deep; and stops once the types it builds, and the type
/// arguments it passes on, come to more than [`MAX_NODES`] nodes, each
/// counted before it is built.
fn open(facts: &[Facts], root: Item) -> Vec<(&str, Ty)> {
    struct Frame<'f> {
        sum: &'f Summary,
        /// What each of `sum`'s type parameters stands for, in `root`'s.
        map: Vec<(ParamId, Ty)>,
        /// How many functions deep `sum` is, `root` being 1.
        depth: usize,
    }
    let mut found = Vec::new();
    let Some(sum) = summary(facts, &root) else {
        return found;
    };
    let mut seen: HashSet<Ty> = HashSet::new();
    // Each function under its type arguments, with the least depth it was
    // reached at: its builds are in `found` once it is.
    let mut visited: HashMap<Reached, usize> = HashMap::new();
    visited.insert(reached(&root, &[]), 1);
    let mut budget = MAX_NODES;
    let mut stack = vec![Frame {
        sum,
        map: Vec::new(),
        depth: 1,
    }];
    while let Some(fr) = stack.pop() {
        for b in &fr.sum.builds {
            if over_budget(b, &fr.map, &mut budget, 0) {
                return found;
            }
            let t = subst(b, &|p| lookup(&fr.map, p), 0);
            if seen.insert(t.clone()) {
                found.push((fr.sum.name.as_str(), t));
            }
        }
        if fr.depth >= MAX_CALL_DEPTH {
            continue;
        }
        let depth = fr.depth + 1;
        for c in fr.sum.calls.iter().rev() {
            let Some(sum) = summary(facts, &c.callee) else {
                continue;
            };
            let mut map = Vec::with_capacity(c.targs.len());
            for (p, t) in &c.targs {
                if over_budget(t, &fr.map, &mut budget, 0) {
                    return found;
                }
                map.push((p.clone(), subst(t, &|q| lookup(&fr.map, q), 0)));
            }
            let key = reached(&c.callee, &map);
            if visited.get(&key).is_some_and(|d| *d <= depth) {
                continue;
            }
            visited.insert(key, depth);
            stack.push(Frame { sum, map, depth });
        }
    }
    found
}

impl Walk<'_, '_> {
    /// Reports each allocation site of every `@noalloc` function or method
    /// of the file. Runs once the file is typed.
    pub(super) fn noalloc(&mut self) {
        let marked = self.marked_fns(ATTR);
        let ast = self.ast;
        let clauses: Vec<(u32, u32)> = (ast.tree().root().into_iter())
            .flat_map(|root| ast.nodes(root))
            .filter_map(|d| Some((d, clause_of(&ast, d)?)))
            .collect();
        if marked.is_empty() && clauses.is_empty() {
            return;
        }
        let origins = Rc::clone(self.origins());
        let binders = &origins.binders;
        for (d, clause) in clauses {
            self.noalloc_clause(d, clause, binders);
        }
        for (f, attr) in marked {
            self.noalloc_fn(f, attr, binders);
        }
    }

    /// Records what `clause` of record type `d` allocates: a marked function
    /// of any file may run it.
    fn noalloc_clause(&mut self, d: u32, clause: u32, binders: &HashMap<usize, u32>) {
        let mut sum = Summary {
            name: self.ast.one_line(self.ast.span(clause)),
            attr: Span::default(),
            clause: true,
            allocates: None,
            builds: Vec::new(),
            calls: Vec::new(),
        };
        let first = self
            .alloc_sites(clause, binders, &mut sum)
            .into_iter()
            .next();
        sum.allocates = first.map(|s| {
            let does = s.what.strip_prefix("this ").unwrap_or(&s.what);
            let its = if does.starts_with("calls ") {
                "it"
            } else {
                "its"
            };
            (format!("{its} {does}"), s.call)
        });
        self.facts.noalloc.insert(d, sum);
    }

    /// Reports the sites of marked function `f`, whose attribute is `attr`.
    fn noalloc_fn(&mut self, f: u32, attr: u32, binders: &HashMap<usize, u32>) {
        let ast = self.ast;
        let name = ast.lower(f).map_or("", |t| ast.text(t)).to_string();
        let attr_span = ast.span(attr);
        let mut sum = Summary {
            name: name.clone(),
            attr: attr_span,
            clause: false,
            allocates: None,
            builds: Vec::new(),
            calls: Vec::new(),
        };
        let sites = self.alloc_sites(f, binders, &mut sum);
        self.facts.noalloc.insert(f, sum);
        for s in sites {
            let what = if s.call {
                s.what
            } else {
                format!("{}, and `{name}` is marked `@noalloc`", s.what)
            };
            self.out
                .push(report(CODE, s.span, what, ATTR, (&name, attr_span)));
        }
    }

    /// The allocation sites in node `root`, in source order. What a later
    /// call may make allocate, and each invariant that runs, goes in `sum`.
    fn alloc_sites(
        &self,
        root: u32,
        binders: &HashMap<usize, u32>,
        sum: &mut Summary,
    ) -> Vec<Site> {
        let ast = self.ast;
        let mut sites: Vec<Site> = Vec::new();
        let mut parents: Vec<u32> = Vec::new();
        let mut skipped: Option<u32> = None;
        for e in ast.tree().preorder_from(root) {
            match e {
                WalkEvent::Enter(n) => {
                    let parent = parents.last().copied();
                    parents.push(n);
                    if skipped.is_some() {
                        continue;
                    }
                    if self.not_walked(n, parent) {
                        skipped = Some(n);
                        continue;
                    }
                    // A call that allocates is one site, whatever it changes.
                    match self.alloc_site(n, parent, binders, sum) {
                        Some(site) => sites.push(site),
                        None => self.clause_runs(n, sum),
                    }
                }
                WalkEvent::Leave(n) => {
                    parents.pop();
                    if skipped == Some(n) {
                        skipped = None;
                    }
                }
                WalkEvent::Token(_) => {}
            }
        }
        sites
    }

    /// Adds to `sum` each invariant that runs at site `n`, not proved there.
    fn clause_runs(&self, n: u32, sum: &mut Summary) {
        let ast = self.ast;
        for r in (self.facts.invariants.get(&n).into_iter())
            .flat_map(|c| &c.records)
            .filter(|r| r.proof == Proof::Checked)
        {
            let (Some(inv), Ty::Named(_, args)) = (self.env.invariant(&r.ty), &r.ty) else {
                continue;
            };
            let Some(decl) = self.env.ast(inv.unit) else {
                continue;
            };
            let params = (self.env.module_of(inv.unit))
                .map(|m| self.env.decl_type(m, inv.unit, inv.decl).1)
                .unwrap_or_default();
            let at = site_span(&ast, n);
            let this = match (r.place, ast.kind(n)) {
                (None, _) => format!("this `{}(…)`", ast.one_line(at)),
                (_, Some(SyntaxKind::AssignStmt)) => "this assignment".to_string(),
                _ => "this call".to_string(),
            };
            sum.calls.push(Inst {
                callee: Item {
                    unit: inv.unit,
                    span: (decl.upper(inv.decl)).map_or(Span::default(), |t| decl.token_span(t)),
                    kind: ItemKind::Type,
                    public: false,
                    node: inv.decl,
                    fields: 0,
                    owner: inv.decl,
                },
                this,
                targs: params.into_iter().zip(args.iter().cloned()).collect(),
                at,
            });
        }
    }

    /// Whether node `n`, a child of `parent`, is left out of the walk with
    /// everything in it: the attribute, `todo`, and an `assert`'s message
    /// (NA-8).
    fn not_walked(&self, n: u32, parent: Option<u32>) -> bool {
        let ast = self.ast;
        match ast.kind(n) {
            Some(SyntaxKind::Attribute | SyntaxKind::TodoExpr) => true,
            Some(k) if is_expr(k) => parent.is_some_and(|p| {
                ast.kind(p) == Some(SyntaxKind::AssertStmt)
                    && ast.nodes(p).find(|&c| ast.kind(c).is_some_and(is_expr)) != Some(n)
            }),
            _ => false,
        }
    }

    /// The span and message of the allocation at node `n`, a child of
    /// `parent`, if it is one. What a later call may make allocate goes in
    /// `sum`.
    fn alloc_site(
        &self,
        n: u32,
        parent: Option<u32>,
        binders: &HashMap<usize, u32>,
        sum: &mut Summary,
    ) -> Option<Site> {
        let ast = self.ast;
        match ast.kind(n)? {
            SyntaxKind::ListExpr => {
                Site::allocates(ast.span(n), "this list literal allocates".into())
            }
            SyntaxKind::StringLit if ast.node_of(n, SyntaxKind::Interp).is_some() => {
                Site::allocates(ast.span(n), "this f-string allocates".into())
            }
            SyntaxKind::Lambda => self.capture_site(n, binders),
            SyntaxKind::CallExpr => self.call_site(n, sum),
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr => {
                // A constructor's callee and a member's base are judged
                // with their call or member.
                let first = parent.and_then(|p| {
                    matches!(
                        ast.kind(p),
                        Some(SyntaxKind::CallExpr | SyntaxKind::FieldExpr)
                    )
                    .then(|| ast.nodes(p).next())
                    .flatten()
                });
                if first == Some(n) {
                    return None;
                }
                self.ctor_site(n, n, sum)
            }
            SyntaxKind::BinExpr => self.operator_site(n),
            SyntaxKind::ForStmt => self.seq_for_site(n),
            _ => None,
        }
    }

    /// A function literal that captures a binding from outside it, unless
    /// a capture diagnostic already reports it.
    fn capture_site(&self, lambda: u32, binders: &HashMap<usize, u32>) -> Option<Site> {
        let ast = self.ast;
        let span = ast.span(lambda);
        let captured = ast.tree().preorder_from(lambda).find_map(|e| match e {
            // A literal binds no `self`: one inside it is the method's.
            WalkEvent::Enter(m)
                if ast.kind(m) == Some(SyntaxKind::NameExpr)
                    && ast.has_keyword(m, Keyword::SelfValue) =>
            {
                Some(m)
            }
            WalkEvent::Enter(m) => {
                let id = self.res.locals.get(&m)?;
                let b = binders.get(id)?;
                (!within(ast.span(*b), span)).then_some(m)
            }
            _ => None,
        })?;
        let reported = self
            .out
            .iter()
            .any(|d| CAPTURE_CODES.contains(&d.code) && within(d.span, span));
        if reported {
            return None;
        }
        let at = ast
            .tokens(lambda)
            .next()
            .map_or(span, |t| ast.token_span(t));
        let name = ast.one_line(ast.span(captured));
        Site::allocates(
            at,
            format!("this closure captures `{name}`, so it allocates"),
        )
    }

    /// Call `call`: a constructor's value, or a call of anything but a
    /// marked function. A marked function called with type arguments goes
    /// in `sum`.
    fn call_site(&self, call: u32, sum: &mut Summary) -> Option<Site> {
        let ast = self.ast;
        let callee = ast.nodes(call).next()?;
        let f = &self.facts;
        if f.ctors.contains_key(&callee) || f.std_ctors.contains_key(&callee) {
            return self.ctor_site(callee, call, sum);
        }
        if let Some((made, _)) = f.iface_makes.get(&callee) {
            let tn = self.name_of(made);
            return Site::allocates(
                self.callee_span(callee),
                format!("this makes a value of the interface `{tn}`, which allocates"),
            );
        }
        if f.conversions.contains_key(&callee) || f.refine_of.contains_key(&callee) {
            return None;
        }
        let name = if let Some(it) = f.items.get(&callee) {
            if self.marked(it, ATTR) {
                if let Some(targs) = f.targs.get(&callee).filter(|t| !t.is_empty()) {
                    sum.calls.push(Inst {
                        callee: *it,
                        this: "this call".into(),
                        targs: targs.clone(),
                        at: self.callee_span(callee),
                    });
                }
                return None;
            }
            ast.one_line(ast.span(callee))
        } else if let Some(s) = f.std.get(&callee) {
            if self.env.std.noalloc(s.owner, &s.name) {
                return self.marked_std_site(s.owner, &s.name, callee, call, sum);
            }
            format!("{}.{}", s.owner, s.name)
        } else if let Some(d) = f.dispatch.get(&callee) {
            let iface = self.name_of(&Ty::Named(d.iface.clone(), Vec::new()));
            format!("{iface}.{}", d.member)
        } else if self.fn_value(callee) {
            ast.one_line(ast.span(callee))
        } else {
            return None;
        };
        Site::calls(
            self.callee_span(callee),
            format!("this calls `{name}`, which is not marked `@noalloc`"),
        )
    }

    /// Call `call` of library member `owner.name`, marked `@noalloc`
    /// (NA-14): a site only when its `Option` result, as built, is of a
    /// recursive sum type (NA-16), or when it looks up a key whose ordering
    /// runs a `cmp` not marked (NA-17). An `Option` result over a type
    /// parameter goes in `sum`.
    fn marked_std_site(
        &self,
        owner: &str,
        name: &str,
        callee: u32,
        call: u32,
        sum: &mut Summary,
    ) -> Option<Site> {
        let at = self.callee_span(callee);
        if let Some(t) = self.resolved_ty_of(call) {
            let t = self.tab.settle(&t);
            let option = matches!(self.env.root(&t), Ty::Named(Def::Prelude("Option"), _));
            if option && self.env.recursive_sum(&t) {
                let tn = self.name_of(&t);
                let what = format!(
                    "this `{owner}.{name}` builds a value of the recursive type `{tn}`, which allocates"
                );
                return Site::allocates(at, what);
            }
            if option {
                sum.built(t);
            }
        }
        if !matches!(
            (owner, name),
            ("SortedMap", "get" | "has") | ("SortedSet", "has")
        ) {
            return None;
        }
        let base = self.ast.nodes(callee).next()?;
        let t = self.tab.settle(&self.resolved_ty_of(base)?);
        let Ty::Named(Def::Std("collections", "SortedMap" | "SortedSet"), args) = self.env.root(&t)
        else {
            return None;
        };
        let Runs::Unmarked(by) = self.runs(args.first()?, &Def::Prelude("Ord"), "cmp", ATTR) else {
            return None;
        };
        Site::calls(
            at,
            format!(
                "this `{owner}.{name}` compares keys with {by}, which is not marked `@noalloc`"
            ),
        )
    }

    /// Constructor `ctor`, whose value is node `value`'s: a site when that
    /// value is of a recursive sum type as built. One over a type
    /// parameter goes in `sum`.
    fn ctor_site(&self, ctor: u32, value: u32, sum: &mut Summary) -> Option<Site> {
        let f = &self.facts;
        if !f.ctors.contains_key(&ctor) && !f.std_ctors.contains_key(&ctor) {
            return None;
        }
        let t = self.tab.settle(&self.resolved_ty_of(value)?);
        if !self.env.recursive_sum(&t) {
            sum.built(t);
            return None;
        }
        let ast = self.ast;
        let name = ast.one_line(ast.span(ctor));
        let tn = self.name_of(&t);
        Site::allocates(
            self.callee_span(ctor),
            format!("this `{name}` builds a value of the recursive type `{tn}`, which allocates"),
        )
    }

    /// Operator expression `n` when it runs a package `impl` method not
    /// marked or a library type's method, or goes through a bound (NA-5).
    fn operator_site(&self, n: u32) -> Option<Site> {
        let t = self.facts.ops.get(&n)?;
        let op = self.punct(n)?;
        let (iface, member) = operator_method(op)?;
        let at = self.operator_span(n);
        let sym = self.ast.one_line(at);
        let Runs::Unmarked(name) = self.runs(t, &Def::Prelude(iface), member, ATTR) else {
            return None;
        };
        Site::calls(
            at,
            format!("this `{sym}` calls {name}, which is not marked `@noalloc`"),
        )
    }

    /// `for` statement `n` when it iterates a `Seq` (NA-9).
    fn seq_for_site(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        let iter = ast.nodes(n).find(|&c| ast.kind(c).is_some_and(is_expr))?;
        if !self.is_seq(iter) {
            return None;
        }
        Site::allocates(
            self.first_token_span(n),
            "this `for` over a `Seq` allocates".into(),
        )
    }
}
