//! The `@deprecated` migration (DOC-SPEC 5, "Deprecation"; design 634): a
//! deprecated function whose body is one expression or one `return e` is
//! put in place of each call. `migration` reads the body once, where it is
//! declared; `texts` writes the items it names for one caller; `plan`
//! builds the edit at one call.

use crate::imports::{FileImports, Target};
use crate::items::ItemTable;
use crate::labels::{self, LabelRule};
use crate::modules::Package;
use crate::syntax::Ast;
use agl_syntax::diag::{Applicability, Edit};
use agl_syntax::{Child, Keyword, Punct, Span, SyntaxKind, TokenKind, WalkEvent};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Where an item the body names lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Home {
    /// A module of the package or of a dependency, by index.
    Module(usize),
    /// A std module, by name.
    Std(&'static str),
    /// A prelude name: every file can name it.
    Prelude,
}

/// A name the body uses that is not a parameter or one of its own binders.
#[derive(Clone, Debug)]
pub(crate) enum Ref {
    /// An item, written bare or through an import: rewritten for the caller.
    Item {
        home: Home,
        name: String,
        public: bool,
    },
    /// A field or method, by name: only its visibility matters.
    Member { name: String, visible_outside: bool },
}

impl Ref {
    /// Whether another module can name it.
    fn visible_outside(&self) -> bool {
        match self {
            Ref::Item { public, .. } => *public,
            Ref::Member {
                visible_outside, ..
            } => *visible_outside,
        }
    }
}

impl Migration {
    /// Whether a call from another module can be given a fix: the body
    /// can be inlined and names only what that module sees. `api.agli`
    /// shows the body then (DOC-SPEC 4, 5).
    pub(crate) fn shown_outside(&self) -> bool {
        !self.blocked
            && !self.params.iter().any(|p| p.moded)
            && self.refs.iter().all(Ref::visible_outside)
    }
}

/// What stands at one place of the body's text.
#[derive(Clone, Debug)]
enum Piece {
    Text(String),
    /// A parameter, by index. `wrap` when it is an operand, a receiver or
    /// a callee, where a non-atomic argument needs parens.
    Param {
        index: usize,
        wrap: bool,
    },
    /// An item, by its index in `refs`.
    Item(usize),
}

/// A parameter of the deprecated function, `self` included.
#[derive(Clone, Debug)]
struct Param {
    name: String,
    moded: bool,
    /// Declared after `;`: its argument carries the label.
    labeled: bool,
    /// How often the body names it.
    uses: usize,
    /// The body names it as a receiver or a callee, where a context-typed
    /// argument would not take the parameter's type (AT-11).
    recv: bool,
}

/// A deprecated function's body as a migration.
#[derive(Clone, Debug)]
pub(crate) struct Migration {
    /// The module the body is written in.
    pub(crate) home: usize,
    pieces: Vec<Piece>,
    params: Vec<Param>,
    pub(crate) refs: Vec<Ref>,
    /// Names the body binds itself: lambda parameters and patterns.
    binders: HashSet<String>,
    /// The body is a name, literal, call, field access or bracketed form.
    atomic: bool,
    /// The body holds a context-typed value (`context_typed`): inlined, it
    /// may take another type at the call site, so no fix is safe (AT-11b).
    context_typed: bool,
    /// The body holds a string literal.
    strings: bool,
    /// The text pieces lost the body's indentation: `plan` puts the call
    /// line's in its place.
    dedented: bool,
    /// Each parameter occurs once, in declared order, never under a
    /// lambda, match arm, branch or short-circuit right side (AT-5), and
    /// no call ends before the last occurrence starts (AT-17).
    once_in_order: bool,
    /// `?`, an inner `return`, or a type only the declaration can name
    /// (`Self`, a type parameter): inlined, it would not mean the same.
    blocked: bool,
}

/// What the migration reads besides the body's own tree.
pub(crate) struct BodyCx<'x> {
    pub(crate) module: usize,
    pub(crate) table: &'x ItemTable,
    pub(crate) imports: &'x FileImports,
    /// Fields and methods of the module that other modules cannot reach.
    pub(crate) hidden: &'x HashSet<String>,
    pub(crate) generic: &'x Generic,
    /// The package's argument-label rule (design 672).
    pub(crate) labels: Option<LabelRule>,
}

/// The migration of function `decl`, when its body is one expression or
/// one `return e`.
pub(crate) fn migration(ast: &Ast<'_>, decl: u32, cx: &BodyCx<'_>) -> Option<Migration> {
    let tparams = type_params(ast, decl);
    let params = params(ast, decl, cx.labels);
    let block = ast.node_of(decl, SyntaxKind::Block)?;
    let mut stmts = ast.nodes(block);
    let stmt = stmts.next()?;
    if stmts.next().is_some() {
        return None;
    }
    let body = match ast.kind(stmt)? {
        SyntaxKind::ExprStmt | SyntaxKind::ReturnStmt => ast.nodes(stmt).next()?,
        _ => return None,
    };
    let mut m = Migration {
        home: cx.module,
        pieces: Vec::new(),
        params,
        refs: Vec::new(),
        binders: HashSet::new(),
        atomic: atomic(ast, body),
        context_typed: false,
        strings: false,
        dedented: false,
        once_in_order: true,
        blocked: false,
    };
    // (span, piece) for each place the text is replaced, in source order.
    let mut holes: Vec<(Span, Piece)> = Vec::new();
    // (parameter, conditional) per occurrence, in source order.
    let mut uses: Vec<(usize, bool)> = Vec::new();
    // The start of the last parameter occurrence, and where each call ends.
    let mut last_use = 0;
    let mut call_ends: Vec<u32> = Vec::new();
    let mut multiline_string = false;
    // (node, conditional, receiver or callee, operand slot)
    let mut stack = vec![(body, false, false, false)];
    while let Some((n, cond, recv, slot)) = stack.pop() {
        let Some(kind) = ast.kind(n) else { continue };
        m.context_typed |= context_typed(ast, n, cx.generic, cx.imports);
        match kind {
            SyntaxKind::TryExpr | SyntaxKind::ReturnStmt => m.blocked = true,
            SyntaxKind::StringLit => {
                m.strings = true;
                multiline_string |= ast
                    .src
                    .get(ast.span(n).range())
                    .is_some_and(|s| s.contains('\n'));
            }
            SyntaxKind::CallExpr => call_ends.push(ast.span(n).end),
            SyntaxKind::BindPat | SyntaxKind::FieldPat | SyntaxKind::LamParam => {
                if let Some(t) = ast.lower(n) {
                    m.binders.insert(ast.text(t).to_string());
                }
            }
            SyntaxKind::PathType | SyntaxKind::CtorPat => {
                match type_ref(ast, n, cx, &m, &tparams) {
                    TypeRef::Found(span, r) => {
                        holes.push((span, Piece::Item(m.refs.len())));
                        m.refs.push(r);
                    }
                    TypeRef::Blocked => m.blocked = true,
                    TypeRef::Skip => {}
                }
            }
            _ => {}
        }
        if kind == SyntaxKind::NameExpr {
            let span = ast.span(n);
            let name = if ast.has_keyword(n, Keyword::SelfValue) {
                Some("self")
            } else {
                ast.lower(n).or_else(|| ast.upper(n)).map(|t| ast.text(t))
            };
            let Some(name) = name else { continue };
            if let Some(i) = m.params.iter().position(|p| p.name == name) {
                if let Some(p) = m.params.get_mut(i) {
                    p.uses += 1;
                    p.recv |= recv;
                }
                holes.push((
                    span,
                    Piece::Param {
                        index: i,
                        wrap: slot,
                    },
                ));
                uses.push((i, cond));
                last_use = last_use.max(span.start);
            } else if name != "self" && !m.binders.contains(name) {
                let found = cx
                    .table
                    .lower
                    .get(name)
                    .or_else(|| cx.table.types.get(name))
                    .or_else(|| cx.table.ctors.get(name));
                let r = match found {
                    Some(it) => Ref::Item {
                        home: Home::Module(cx.module),
                        name: name.to_string(),
                        public: it.public,
                    },
                    None => Ref::Item {
                        home: Home::Prelude,
                        name: name.to_string(),
                        public: true,
                    },
                };
                holes.push((span, Piece::Item(m.refs.len())));
                m.refs.push(r);
            }
            continue;
        }
        if kind == SyntaxKind::FieldExpr
            && let Some(r) = qualified(ast, n, cx, &m)
        {
            holes.push((ast.span(n), Piece::Item(m.refs.len())));
            m.refs.push(r);
            continue;
        }
        if kind == SyntaxKind::FieldExpr
            && let Some(t) = ast
                .tokens(n)
                .filter(|&t| {
                    ast.token(t)
                        .is_some_and(|k| matches!(k.kind, TokenKind::Lower | TokenKind::Upper))
                })
                .last()
        {
            m.refs.push(Ref::Member {
                name: ast.text(t).to_string(),
                visible_outside: !cx.hidden.contains(ast.text(t)),
            });
        }
        let kids: Vec<u32> = ast.nodes(n).collect();
        let short = is_short_circuit(ast, n);
        for (i, &c) in kids.iter().enumerate().rev() {
            let c_cond =
                cond || matches!(
                    kind,
                    SyntaxKind::Lambda
                        | SyntaxKind::MatchArm
                        | SyntaxKind::SelectArm
                        | SyntaxKind::SelectElse
                ) || (kind == SyntaxKind::IfExpr && i > 0)
                    || (short && i > 0);
            let c_slot = match kind {
                SyntaxKind::BinExpr | SyntaxKind::PrefixExpr | SyntaxKind::TryExpr => true,
                SyntaxKind::FieldExpr | SyntaxKind::CallExpr => i == 0,
                _ => false,
            };
            let c_recv = matches!(kind, SyntaxKind::FieldExpr | SyntaxKind::CallExpr) && i == 0;
            stack.push((c, c_cond, c_recv, c_slot));
        }
    }
    if m.params.iter().any(|p| m.binders.contains(&p.name)) {
        return None;
    }
    // A body that names its own function would put the same call back.
    let own = ast.lower(decl).map(|t| ast.text(t));
    if m.refs.iter().any(|r| match r {
        Ref::Item {
            home: Home::Module(h),
            name,
            ..
        } => *h == cx.module && Some(name.as_str()) == own,
        Ref::Item { .. } => false,
        Ref::Member { name, .. } => Some(name.as_str()) == own,
    }) {
        return None;
    }
    let order: Vec<usize> = uses.iter().map(|&(i, _)| i).collect();
    m.once_in_order = uses.iter().all(|&(_, c)| !c)
        && order.iter().copied().eq(0..m.params.len())
        && !call_ends.iter().any(|&e| e <= last_use);
    let indent = line_indent(ast.src, ast.span(body).start as usize);
    m.dedented = !multiline_string;
    let piece = |from: usize, to: usize| {
        let s = ast.src.get(from..to).unwrap_or_default();
        Piece::Text(if multiline_string {
            s.to_string()
        } else {
            dedent(s, &indent)
        })
    };
    holes.sort_by_key(|(s, _)| s.start);
    let mut at = ast.span(body).start as usize;
    for (span, hole) in holes {
        m.pieces.push(piece(at, span.start as usize));
        m.pieces.push(hole);
        at = span.end as usize;
    }
    m.pieces.push(piece(at, ast.span(body).end as usize));
    Some(m)
}

/// What a type path or constructor pattern of the body names.
enum TypeRef {
    Found(Span, Ref),
    /// `Self` or a type parameter: the caller cannot name it.
    Blocked,
    /// Through something other than an import of the file: left as written.
    Skip,
}

/// The item a `PathType` or `CtorPat` names: the hole covers `q.Name` or
/// `Name`, never the type arguments.
fn type_ref(
    ast: &Ast<'_>,
    n: u32,
    cx: &BodyCx<'_>,
    m: &Migration,
    tparams: &HashSet<String>,
) -> TypeRef {
    if ast.self_type(n).is_some() {
        return TypeRef::Blocked;
    }
    let Some(u) = ast.upper(n) else {
        return TypeRef::Skip;
    };
    let name = ast.text(u);
    let end = ast.token_span(u).end;
    if let Some(q) = ast.qualifier(n) {
        let qn = ast.text(q);
        if m.params.iter().any(|p| p.name == qn) || m.binders.contains(qn) {
            return TypeRef::Skip;
        }
        let Some(home) = import_home(cx, qn) else {
            return TypeRef::Skip;
        };
        let r = Ref::Item {
            home,
            name: name.to_string(),
            public: true,
        };
        return TypeRef::Found(Span::new(ast.token_span(q).start as usize, end as usize), r);
    }
    if tparams.contains(name) {
        return TypeRef::Blocked;
    }
    let found = cx
        .table
        .types
        .get(name)
        .or_else(|| cx.table.ctors.get(name));
    let r = match found {
        Some(it) => Ref::Item {
            home: Home::Module(cx.module),
            name: name.to_string(),
            public: it.public,
        },
        None => Ref::Item {
            home: Home::Prelude,
            name: name.to_string(),
            public: true,
        },
    };
    TypeRef::Found(ast.token_span(u), r)
}

/// Where import `q` of the body's file leads, when it is a module.
fn import_home(cx: &BodyCx<'_>, q: &str) -> Option<Home> {
    let imp = cx
        .imports
        .by_name
        .get(q)
        .and_then(|&i| cx.imports.list.get(i))?;
    match imp.target {
        Target::Module(t) => Some(Home::Module(t)),
        Target::Std(sm) => Some(Home::Std(sm.name)),
        Target::Dependency | Target::Unknown => None,
    }
}

/// `q.name` where `q` is an import of the body's file: the item it names.
fn qualified(ast: &Ast<'_>, n: u32, cx: &BodyCx<'_>, m: &Migration) -> Option<Ref> {
    let base = ast.nodes(n).next()?;
    if ast.kind(base) != Some(SyntaxKind::NameExpr) {
        return None;
    }
    let q = ast.text(ast.lower(base)?);
    if m.params.iter().any(|p| p.name == q) || m.binders.contains(q) {
        return None;
    }
    let home = import_home(cx, q)?;
    let name = ast.text(
        ast.tokens(n)
            .filter(|&t| {
                ast.token(t)
                    .is_some_and(|k| matches!(k.kind, TokenKind::Lower | TokenKind::Upper))
            })
            .last()?,
    );
    Some(Ref::Item {
        home,
        name: name.to_string(),
        // A non-`pub` item of another module is already an error in the body.
        public: true,
    })
}

/// The parameters of `decl`, `self` included, in declared order.
fn params(ast: &Ast<'_>, decl: u32, rule: Option<LabelRule>) -> Vec<Param> {
    let Some(list) = ast.node_of(decl, SyntaxKind::ParamList) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut labeled = false;
    // The parameters before this one, the receiver not counted.
    let mut index = 0;
    for c in ast.tree().children(list) {
        match *c {
            Child::Token(t) => {
                labeled |= ast
                    .token(t)
                    .is_some_and(|k| k.kind == TokenKind::Punct(Punct::Semi));
            }
            Child::Node(p) if ast.kind(p) == Some(SyntaxKind::Param) => {
                let receiver = ast.has_keyword(p, Keyword::SelfValue);
                let bool_ty = labels::written_bool(ast, p);
                out.push(Param {
                    name: if receiver {
                        "self".to_string()
                    } else {
                        ast.lower(p)
                            .map(|t| ast.text(t).to_string())
                            .unwrap_or_default()
                    },
                    moded: ast.has_keyword(p, Keyword::Mut) || ast.has_keyword(p, Keyword::Take),
                    labeled: !receiver && labels::labeled(rule, index, bool_ty, labeled),
                    uses: 0,
                    recv: false,
                });
                index += usize::from(!receiver);
            }
            Child::Node(_) => {}
        }
    }
    out
}

/// The type parameters `decl` and its `impl` declare.
fn type_params(ast: &Ast<'_>, decl: u32) -> HashSet<String> {
    let mut out = HashSet::new();
    let owners = ancestors(ast, decl)
        .into_iter()
        .filter(|&a| ast.kind(a) == Some(SyntaxKind::ImplDecl))
        .chain([decl]);
    for o in owners {
        if let Some(list) = ast.node_of(o, SyntaxKind::TypeParams) {
            out.extend(
                ast.nodes(list)
                    .filter_map(|tp| ast.upper(tp))
                    .map(|t| ast.text(t).to_string()),
            );
        }
    }
    out
}

/// Whether expression `n` needs no parens wherever it is put.
fn atomic(ast: &Ast<'_>, n: u32) -> bool {
    matches!(
        ast.kind(n),
        Some(
            SyntaxKind::NameExpr
                | SyntaxKind::Literal
                | SyntaxKind::StringLit
                | SyntaxKind::CallExpr
                | SyntaxKind::FieldExpr
                | SyntaxKind::ParenExpr
                | SyntaxKind::TupleExpr
                | SyntaxKind::ListExpr
                | SyntaxKind::UnitExpr
        )
    )
}

/// Whether evaluating `n` has no effect and gives the same value each
/// time (decision AT-4): a literal, a name, or a field access on one.
fn pure(ast: &Ast<'_>, n: u32) -> bool {
    match ast.kind(n) {
        Some(SyntaxKind::Literal | SyntaxKind::NameExpr | SyntaxKind::UnitExpr) => true,
        Some(SyntaxKind::StringLit) => ast.node_of(n, SyntaxKind::Interp).is_none(),
        Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr) => {
            ast.nodes(n).next().is_some_and(|b| pure(ast, b))
        }
        Some(SyntaxKind::PrefixExpr) => ast
            .nodes(n)
            .next()
            .is_some_and(|b| ast.kind(b) == Some(SyntaxKind::Literal)),
        _ => false,
    }
}

/// Whether `n` is a literal: a number, a string without placeholders, or
/// a negated literal (AT-18: the only argument a fix may drop).
fn literal(ast: &Ast<'_>, n: u32) -> bool {
    match ast.kind(n) {
        Some(SyntaxKind::Literal) => true,
        Some(SyntaxKind::StringLit) => ast.node_of(n, SyntaxKind::Interp).is_none(),
        Some(SyntaxKind::PrefixExpr) => ast
            .nodes(n)
            .next()
            .is_some_and(|b| ast.kind(b) == Some(SyntaxKind::Literal)),
        _ => false,
    }
}

/// The names whose values take their type from where they stand, by name
/// alone, so that one only ever makes a fix review (decision AT-11).
#[derive(Default)]
pub(crate) struct Generic {
    /// The variants of every generic sum type of the program.
    pub(crate) variants: HashSet<String>,
    /// The free functions of the build's packages that declare a type
    /// parameter their parameter list does not fix (`fn blank<T>() ->
    /// List<T>`).
    pub(crate) fns: HashSet<String>,
    /// The same of the std modules, by module.
    pub(crate) std_fns: HashMap<&'static str, HashSet<String>>,
    /// The associated functions (no `self`) of package, prelude and std
    /// types whose parameters do not fix a type parameter of theirs or of
    /// their `impl` (`Seq.empty`), by type name alone.
    pub(crate) assoc: HashMap<String, HashSet<String>>,
}

impl Generic {
    /// Whether associated function `name` of a type named `ty` is one of
    /// [`Self::assoc`].
    fn is_assoc(&self, ty: &str, name: &str) -> bool {
        self.assoc.get(ty).is_some_and(|s| s.contains(name))
    }
}

/// Whether function `decl`, declared in `imp` when it is an `impl`'s,
/// declares a type parameter (its own or the `impl`'s) that no parameter's
/// type names, so a call without type arguments takes it from the expected
/// type (DOC-SPEC 6). The std side decides the same from lowered
/// signatures, in `std_sigs::unfixed`; keep the two in step.
pub(crate) fn unfixed_type_param(ast: &Ast<'_>, decl: u32, imp: Option<u32>) -> bool {
    let declared: Vec<u32> = imp
        .into_iter()
        .chain([decl])
        .filter_map(|o| ast.node_of(o, SyntaxKind::TypeParams))
        .flat_map(|list| ast.nodes(list).filter_map(|tp| ast.upper(tp)))
        .collect();
    if declared.is_empty() {
        return false;
    }
    let named: HashSet<&str> = ast
        .node_of(decl, SyntaxKind::ParamList)
        .map(|ps| {
            ast.tree()
                .preorder_from(ps)
                .filter_map(|ev| match ev {
                    WalkEvent::Token(t)
                        if ast.token(t).is_some_and(|k| k.kind == TokenKind::Upper) =>
                    {
                        Some(ast.text(t))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    declared.iter().any(|&t| !named.contains(ast.text(t)))
}

/// Whether `n` itself takes its type from where it stands (decisions
/// AT-11, AT-11b): a numeric literal, `[]`, `None` or another variant of a
/// generic sum type, a lambda, a call of a variant constructor of a generic
/// sum type (`Some`, `Ok`, `Err`, or one of `generic`), or, without type
/// arguments, a call by name or through a module import (`imports`) of a
/// function of `generic`, a call `T.f()` of an associated function of
/// `generic` (`Seq.empty()`), or a call into a dependency that did not load,
/// whose signature is unknown. A name that only might be one counts; a
/// method call does not.
fn context_typed(ast: &Ast<'_>, n: u32, generic: &Generic, imports: &FileImports) -> bool {
    let variant = |t: u32| {
        let name = ast.text(t);
        matches!(name, "None" | "Some" | "Ok" | "Err") || generic.variants.contains(name)
    };
    match ast.kind(n) {
        Some(SyntaxKind::Literal) => ast.tokens(n).any(|t| {
            ast.token(t)
                .is_some_and(|k| matches!(k.kind, TokenKind::Int | TokenKind::Float))
        }),
        Some(SyntaxKind::ListExpr) => ast.nodes(n).next().is_none(),
        Some(SyntaxKind::NameExpr) => ast.upper(n).is_some_and(variant),
        Some(SyntaxKind::FieldExpr) => ast
            .tokens(n)
            .filter(|&t| ast.token(t).is_some_and(|k| k.kind == TokenKind::Upper))
            .last()
            .is_some_and(variant),
        Some(SyntaxKind::Lambda) => true,
        Some(SyntaxKind::CallExpr) => {
            let Some(callee) = ast.nodes(n).next() else {
                return false;
            };
            if ast.node_of(n, SyntaxKind::TypeArgs).is_some() {
                return false;
            }
            let base = ast.nodes(callee).next();
            match ast.kind(callee) {
                Some(SyntaxKind::NameExpr) => ast
                    .lower(callee)
                    .is_some_and(|t| generic.fns.contains(ast.text(t))),
                Some(SyntaxKind::FieldExpr) => {
                    let Some(name) = ast.lower(callee).map(|t| ast.text(t)) else {
                        return false;
                    };
                    // `T.f()` or `m.T.f()`: the type is the base's last
                    // segment.
                    if let Some(ty) = base.and_then(|b| ast.upper(b)) {
                        return generic.is_assoc(ast.text(ty), name);
                    }
                    let target = base
                        .filter(|&b| ast.kind(b) == Some(SyntaxKind::NameExpr))
                        .and_then(|b| ast.lower(b))
                        .and_then(|q| imports.by_name.get(ast.text(q)))
                        .and_then(|&i| imports.list.get(i))
                        .map(|imp| &imp.target);
                    match target {
                        Some(Target::Module(_)) => generic.fns.contains(name),
                        Some(Target::Std(sm)) => generic
                            .std_fns
                            .get(sm.name)
                            .is_some_and(|s| s.contains(name)),
                        Some(Target::Dependency) => true,
                        _ => false,
                    }
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether `n` or anything under it is `context_typed`.
fn holds_context_typed(ast: &Ast<'_>, n: u32, generic: &Generic, imports: &FileImports) -> bool {
    ast.tree()
        .preorder_from(n)
        .any(|ev| matches!(ev, WalkEvent::Enter(s) if context_typed(ast, s, generic, imports)))
}

/// Whether `n` is `a && b` or `a || b`, whose right side may not run.
fn is_short_circuit(ast: &Ast<'_>, n: u32) -> bool {
    ast.kind(n) == Some(SyntaxKind::BinExpr)
        && ast.tokens(n).any(|t| {
            ast.token(t).is_some_and(|k| {
                matches!(
                    k.kind,
                    TokenKind::Punct(Punct::AndAnd) | TokenKind::Punct(Punct::OrOr)
                )
            })
        })
}

/// The spaces that start the line holding byte `at`.
fn line_indent(src: &str, at: usize) -> String {
    let line = src
        .get(..at)
        .and_then(|s| s.rfind('\n'))
        .map_or(0, |i| i + 1);
    src.get(line..)
        .unwrap_or_default()
        .chars()
        .take_while(|&c| c == ' ')
        .collect()
}

/// `s` with `indent` taken off the start of each line after the first.
fn dedent(s: &str, indent: &str) -> String {
    let mut lines = s.split('\n');
    let mut out = lines.next().unwrap_or_default().to_string();
    for l in lines {
        out.push('\n');
        out.push_str(l.strip_prefix(indent).unwrap_or(l));
    }
    out
}

/// `s` with `indent` put before each non-empty line after the first.
fn reindent(s: &str, indent: &str) -> String {
    let mut lines = s.split('\n');
    let mut out = lines.next().unwrap_or_default().to_string();
    for l in lines {
        out.push('\n');
        if !l.is_empty() {
            out.push_str(indent);
        }
        out.push_str(l);
    }
    out
}

/// The nodes from the root down to `target`'s parent, outermost first.
pub(crate) fn ancestors(ast: &Ast<'_>, target: u32) -> Vec<u32> {
    let mut path = Vec::new();
    let Some(mut n) = ast.tree().root() else {
        return path;
    };
    let want = ast.span(target);
    while n != target {
        path.push(n);
        let next = ast.nodes(n).find(|&c| {
            let s = ast.span(c);
            c == target || (s.start <= want.start && want.end <= s.end && s != Span::default())
        });
        match next {
            Some(c) => n = c,
            None => return Vec::new(),
        }
    }
    path
}

/// What one function (or the file, outside any) writes and binds, read
/// once, and the `let` names fixes in it have taken (decision AT-6).
struct FnNames {
    /// Every lower-case name written in it, with how often.
    written: HashMap<String, usize>,
    /// Its parameters, patterns and lambda parameters.
    binders: HashSet<String>,
    claimed: HashSet<String>,
}

impl FnNames {
    fn of(ast: &Ast<'_>, scope: u32) -> FnNames {
        let mut f = FnNames {
            written: HashMap::new(),
            binders: HashSet::new(),
            claimed: HashSet::new(),
        };
        for ev in ast.tree().preorder_from(scope) {
            match ev {
                WalkEvent::Token(t) if ast.token(t).is_some_and(|k| k.kind == TokenKind::Lower) => {
                    *f.written.entry(ast.text(t).to_string()).or_default() += 1;
                }
                WalkEvent::Enter(n)
                    if matches!(
                        ast.kind(n),
                        Some(
                            SyntaxKind::Param
                                | SyntaxKind::BindPat
                                | SyntaxKind::FieldPat
                                | SyntaxKind::LamParam
                        )
                    ) =>
                {
                    if let Some(t) = ast.lower(n) {
                        f.binders.insert(ast.text(t).to_string());
                    }
                }
                _ => {}
            }
        }
        f
    }
}

/// The names of each function that holds a deprecated call, by (unit,
/// function node), shared by the scope walk and the type pass so two fixes
/// in one function never pick the same `let` name.
#[derive(Default)]
pub(crate) struct Names {
    by_fn: RefCell<HashMap<(usize, u32), FnNames>>,
}

impl Names {
    fn with<R>(
        &self,
        ast: &Ast<'_>,
        unit: usize,
        scope: u32,
        f: impl FnOnce(&mut FnNames) -> R,
    ) -> Option<R> {
        let mut map = self.by_fn.try_borrow_mut().ok()?;
        let entry = map
            .entry((unit, scope))
            .or_insert_with(|| FnNames::of(ast, scope));
        Some(f(entry))
    }

    /// Whether `name` is bound anywhere in the function that holds `call`.
    pub(crate) fn bound_at(&self, ast: &Ast<'_>, unit: usize, call: u32, name: &str) -> bool {
        let path = ancestors(ast, call);
        scope_of(ast, &path)
            .and_then(|s| self.with(ast, unit, s, |f| f.binders.contains(name)))
            .unwrap_or(true)
    }
}

/// The file that calls a migration: how its items are written there.
pub(crate) struct Caller<'c> {
    pub(crate) pkg: &'c Package,
    pub(crate) unit: usize,
    pub(crate) module: usize,
    pub(crate) table: &'c ItemTable,
    pub(crate) imports: &'c FileImports,
}

/// How a file reaches an item a migration names.
enum Via {
    /// By its bare name: the same module, or the prelude.
    Here,
    /// Through an import of the file, by its bound name.
    Import(String),
    /// Through a new import: its path and the name it binds.
    Add(String, String),
}

/// The text of each of a migration's `refs` at one caller, and the imports
/// that text needs.
pub(crate) struct Texts {
    /// Per ref, in order; empty for a member.
    pub(crate) texts: Vec<String>,
    /// The imports the fix adds: (path, name it binds).
    pub(crate) adds: Vec<(String, String)>,
    /// The imports of the file the text goes through.
    pub(crate) through: Vec<String>,
}

/// How caller `c` writes each item `mig` names. `None` when one cannot be
/// written there, or `local(head)` says a local of the call site would take
/// the text's first segment (decision AT-9).
pub(crate) fn texts(
    c: &Caller<'_>,
    mig: &Migration,
    local: impl Fn(&str) -> bool,
) -> Option<Texts> {
    let mut out = Texts {
        texts: Vec::new(),
        adds: Vec::new(),
        through: Vec::new(),
    };
    for r in &mig.refs {
        let text = match r {
            Ref::Member { .. } => String::new(),
            Ref::Item { home, name, .. } => {
                let (text, via) = ref_text(c, home, name, mig.home)?;
                match via {
                    Via::Here => {}
                    Via::Import(seg) => out.through.push(seg),
                    Via::Add(path, seg) => {
                        if !out.adds.iter().any(|(p, _)| *p == path) {
                            out.adds.push((path, seg));
                        }
                    }
                }
                text
            }
        };
        let head = text.split('.').next().unwrap_or_default();
        if !head.is_empty() && local(head) {
            return None;
        }
        out.texts.push(text);
    }
    Some(out)
}

/// How caller `c` writes item `name` of `home`, which a migration written
/// in module `from` names, and how it reaches it. `None` when a name of
/// the caller's module would take a prelude name.
fn ref_text(c: &Caller<'_>, home: &Home, name: &str, from: usize) -> Option<(String, Via)> {
    let path = match home {
        Home::Prelude => {
            let taken = c.table.lower.contains_key(name)
                || c.table.types.contains_key(name)
                || c.table.ctors.contains_key(name);
            return (from == c.module || !taken).then(|| (name.to_string(), Via::Here));
        }
        Home::Module(m) if *m == c.module => return Some((name.to_string(), Via::Here)),
        Home::Module(m) => c.pkg.written_path(c.pkg.package_of(c.unit), *m),
        Home::Std(s) => format!("std.{s}"),
    };
    // In source order, so the choice never depends on hashing.
    let found = c.imports.list.iter().find(|imp| {
        imp.binds
            && match (home, imp.target) {
                (Home::Module(m), Target::Module(t)) => *m == t,
                (Home::Std(a), Target::Std(sm)) => *a == sm.name,
                _ => false,
            }
    });
    let via = match found {
        Some(imp) => Via::Import(imp.name.clone()),
        None => {
            let seg = path.rsplit('.').next().unwrap_or_default().to_string();
            Via::Add(path, seg)
        }
    };
    let seg = match &via {
        Via::Import(s) | Via::Add(_, s) => s.clone(),
        Via::Here => String::new(),
    };
    Some((format!("{seg}.{name}"), via))
}

/// One call to put the body in place of.
pub(crate) struct Site<'s, 'a> {
    pub(crate) ast: &'s Ast<'a>,
    pub(crate) unit: usize,
    pub(crate) module: usize,
    pub(crate) call: u32,
    /// The receiver of a method call, which stands for `self`.
    pub(crate) receiver: Option<u32>,
    pub(crate) names: &'s Names,
    /// The caller's file's imports, through which an argument may call a
    /// generic function (AT-11b).
    pub(crate) imports: &'s FileImports,
    pub(crate) generic: &'s Generic,
}

/// The edits of an inline fix and how sure it is.
pub(crate) struct Planned {
    pub(crate) edits: Vec<Edit>,
    pub(crate) applicability: Applicability,
}

/// The argument of each parameter of `mig` at `site`, with its place in
/// written order, when the call's shape fits the declaration as the type
/// pass's `shape_fits` judges it: positional arguments fill the positional
/// parameters, then labeled ones name the labeled parameters in order.
fn bind_args(site: &Site<'_, '_>, mig: &Migration) -> Option<Vec<(u32, usize)>> {
    let ast = site.ast;
    let mut args: Vec<Option<(u32, usize)>> = vec![None; mig.params.len()];
    let mut written = 0;
    if let Some(r) = site.receiver {
        let i = mig.params.iter().position(|p| p.name == "self")?;
        *args.get_mut(i)? = Some((r, written));
        written += 1;
    }
    let by = |labeled: bool| {
        mig.params
            .iter()
            .enumerate()
            .filter(move |(_, p)| p.labeled == labeled && p.name != "self")
            .map(|(i, _)| i)
    };
    let (mut positional, mut labeled) = (by(false), by(true));
    let mut seen_label = false;
    let list = ast.node_of(site.call, SyntaxKind::ArgList)?;
    for arg in ast
        .nodes(list)
        .filter(|&a| ast.kind(a) == Some(SyntaxKind::Arg))
    {
        if ast.has_keyword(arg, Keyword::Mut) || ast.has_keyword(arg, Keyword::Take) {
            return None;
        }
        let expr = ast.nodes(arg).last()?;
        let i = match ast.arg_label(arg) {
            Some(label) => {
                seen_label = true;
                let i = labeled.next()?;
                if mig.params.get(i)?.name != ast.text(label) {
                    return None;
                }
                i
            }
            None if seen_label => return None,
            None => positional.next()?,
        };
        *args.get_mut(i)? = Some((expr, written));
        written += 1;
    }
    if positional.next().is_some() || labeled.next().is_some() {
        return None;
    }
    args.into_iter().collect()
}

/// The fix at `site`, given the text each `Ref::Item` of `mig` takes at
/// the caller (empty for a member), already checked against the caller's
/// locals. `None` when no fix is offered (AT-7, AT-9, AT-11, AT-18,
/// condition 1).
pub(crate) fn plan(site: &Site<'_, '_>, mig: &Migration, texts: &[String]) -> Option<Planned> {
    let ast = site.ast;
    if mig.blocked || mig.params.iter().any(|p| p.moded) {
        return None;
    }
    if site.module != mig.home && !mig.refs.iter().all(Ref::visible_outside) {
        return None;
    }
    let args = bind_args(site, mig)?;
    let mut context = mig.context_typed;
    for (i, &(a, _)) in args.iter().enumerate() {
        let p = mig.params.get(i)?;
        // A dropped argument other than a literal would leave its names
        // unused (AT-18).
        if p.uses == 0 {
            if !literal(ast, a) {
                return None;
            }
            continue;
        }
        // Inlined, a context-typed argument takes its type from where it
        // lands, not from its parameter (AT-11b).
        if !context {
            context = holds_context_typed(ast, a, site.generic, site.imports);
        }
    }
    let path = ancestors(ast, site.call);
    // An argument's free name would be taken by a binder of the body.
    for &(a, _) in &args {
        for ev in ast.tree().preorder_from(a) {
            if let WalkEvent::Token(t) = ev
                && ast.token(t).is_some_and(|k| k.kind == TokenKind::Lower)
                && mig.binders.contains(ast.text(t))
            {
                return None;
            }
        }
    }
    let text_of = |n: u32| ast.src.get(ast.span(n).range()).unwrap_or_default();
    // A placeholder holds no string literal, brace or line break (IMP-7).
    let has_string = |n: u32| {
        ast.tree().preorder_from(n).any(
            |ev| matches!(ev, WalkEvent::Enter(s) if ast.kind(s) == Some(SyntaxKind::StringLit)),
        )
    };
    let unfit = |s: &str| s.contains(['{', '}', '\n']);
    if path
        .iter()
        .any(|&p| ast.kind(p) == Some(SyntaxKind::Interp))
        && (mig.strings
            || mig
                .pieces
                .iter()
                .any(|p| matches!(p, Piece::Text(s) if unfit(s)))
            || args
                .iter()
                .any(|&(a, _)| has_string(a) || unfit(text_of(a))))
    {
        return None;
    }
    let in_order = args.iter().enumerate().all(|(i, &(_, w))| i == w);
    let safe = args.iter().all(|&(a, _)| pure(ast, a)) || (mig.once_in_order && in_order);
    let mut values: Vec<(String, bool)> = args
        .iter()
        .map(|&(a, _)| (text_of(a).to_string(), atomic(ast, a)))
        .collect();
    let mut edits = Vec::new();
    if !safe {
        let (at, indent) = statement_start(ast, &path)?;
        let scope = scope_of(ast, &path)?;
        let list = ast.node_of(site.call, SyntaxKind::ArgList)?;
        // The call's own labels go with it.
        let labels: Vec<&str> = ast
            .nodes(list)
            .filter_map(|a| ast.arg_label(a))
            .map(|t| ast.text(t))
            .collect();
        let heads: Vec<&str> = texts
            .iter()
            .map(|t| t.split('.').next().unwrap_or_default())
            .collect();
        let mut order: Vec<usize> = (0..args.len()).collect();
        order.sort_by_key(|&i| args.get(i).map_or(0, |a| a.1));
        let lets = site.names.with(ast, site.unit, scope, |f| {
            let taken = |f: &FnNames, name: &str| {
                f.claimed.contains(name)
                    || mig.binders.contains(name)
                    || heads.contains(&name)
                    || f.written.get(name).copied().unwrap_or(0)
                        > labels.iter().filter(|&&l| l == name).count()
            };
            let mut lets = String::new();
            for i in order {
                let (Some(&(a, _)), Some(p)) = (args.get(i), mig.params.get(i)) else {
                    continue;
                };
                if pure(ast, a) {
                    continue;
                }
                let base = if p.name == "self" {
                    "receiver"
                } else {
                    &p.name
                };
                let mut name = base.to_string();
                let mut k = 2;
                while taken(f, &name) {
                    name = format!("{base}_{k}");
                    k += 1;
                }
                f.claimed.insert(name.clone());
                lets.push_str(&format!("{indent}let {name} = {}\n", text_of(a)));
                if let Some(v) = values.get_mut(i) {
                    *v = (name, true);
                }
            }
            lets
        })?;
        if !lets.is_empty() {
            edits.push(Edit {
                span: Span::new(at, at),
                replace: lets,
            });
        }
    }
    let site_indent = line_indent(ast.src, ast.span(site.call).start as usize);
    let mut text = String::new();
    for piece in &mig.pieces {
        match piece {
            Piece::Text(s) if mig.dedented => text.push_str(&reindent(s, &site_indent)),
            Piece::Text(s) => text.push_str(s),
            Piece::Item(i) => text.push_str(texts.get(*i).map_or("", String::as_str)),
            Piece::Param { index, wrap, .. } => {
                let (v, atom) = values.get(*index)?;
                if *wrap && !atom {
                    text.push_str(&format!("({v})"));
                } else {
                    text.push_str(v);
                }
            }
        }
    }
    let operand = path.last().is_some_and(|&p| match ast.kind(p) {
        Some(SyntaxKind::BinExpr | SyntaxKind::PrefixExpr | SyntaxKind::TryExpr) => true,
        Some(SyntaxKind::FieldExpr | SyntaxKind::CallExpr) => {
            ast.nodes(p).next() == Some(site.call)
        }
        _ => false,
    });
    if operand && !mig.atomic {
        text = format!("({text})");
    }
    edits.push(Edit {
        span: ast.span(site.call),
        replace: text,
    });
    // A context-typed value labels the fix review at every site, but does
    // not choose its edits: a safe-shaped call inlines in place (AT-20).
    Some(Planned {
        edits,
        applicability: if safe && !context {
            Applicability::Safe
        } else {
            Applicability::Review
        },
    })
}

/// Where `let` lines go for a call under `path` (outermost first): the
/// start of the line of the block statement that holds the call, and that
/// line's indentation. `None` when the call is evaluated apart from that
/// statement's own order: under a lambda, a match or select arm, a loop
/// condition, a later `else if` condition or a short-circuit right side,
/// or outside any block (AT-7).
fn statement_start(ast: &Ast<'_>, path: &[u32]) -> Option<(usize, String)> {
    let mut child = None;
    for &n in path.iter().rev() {
        match ast.kind(n)? {
            SyntaxKind::Block => {
                let stmt = child?;
                let start = ast.span(stmt).start as usize;
                let line = ast.src.get(..start)?.rfind('\n').map_or(0, |i| i + 1);
                let indent = ast.src.get(line..start)?;
                if !indent.chars().all(|c| c == ' ') {
                    return None;
                }
                return Some((line, indent.to_string()));
            }
            SyntaxKind::Lambda
            | SyntaxKind::MatchArm
            | SyntaxKind::SelectArm
            | SyntaxKind::SelectElse
            | SyntaxKind::WhileStmt
            | SyntaxKind::WhileLetStmt => return None,
            SyntaxKind::IfExpr if ast.nodes(n).next() != child => return None,
            SyntaxKind::BinExpr if is_short_circuit(ast, n) && ast.nodes(n).next() != child => {
                return None;
            }
            _ => {}
        }
        child = Some(n);
    }
    None
}

/// The function that holds the call under `path`, or the file.
fn scope_of(ast: &Ast<'_>, path: &[u32]) -> Option<u32> {
    path.iter()
        .rev()
        .find(|&&n| ast.kind(n) == Some(SyntaxKind::FnDecl))
        .or(path.first())
        .copied()
}

#[cfg(test)]
mod tests {
    use crate::{PackageSource, check_package};
    use agl_syntax::diag::{Applicability, Edit};

    const HEAD: &str =
        "module app\n\npub fn g() -> Int {\n  3\n}\n\npub fn c() -> Bool {\n  true\n}\n\n";

    /// Per `name-function-deprecated` of `HEAD` + `body`, in source order:
    /// its first fix applied alone, and how sure it is.
    fn fixes(body: &str) -> Vec<Option<(Applicability, String)>> {
        let src = format!("{HEAD}{body}");
        let report = check_package(PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        report
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            .filter(|d| d.code == "name-function-deprecated")
            .map(|d| {
                d.fixes.first().map(|f| {
                    let text = apply(&src, &f.edits);
                    (
                        f.applicability,
                        text.strip_prefix(HEAD).unwrap().to_string(),
                    )
                })
            })
            .collect()
    }

    fn apply(src: &str, edits: &[Edit]) -> String {
        let mut out = src.to_string();
        let mut sorted: Vec<&Edit> = edits.iter().collect();
        sorted.sort_by_key(|e| std::cmp::Reverse(e.span.start));
        for e in sorted {
            out.replace_range(e.span.range(), &e.replace);
        }
        out
    }

    const TWICE: &str = "@deprecated\npub fn twice(v: Int) -> Int {\n  v + v\n}\n\n";

    #[test]
    fn a_call_whose_shape_does_not_fit_gets_no_fix() {
        let pair = "@deprecated\npub fn pair(a: Int; b: Int) -> Int {\n  a + b\n}\n\n";
        for call in [
            "pair(g(), b: g(), b: g())",
            "pair(g(), z: g())",
            "pair(g(), g())",
            "pair(g(), b: g(), g())",
            "pair(b: g())",
        ] {
            let got = fixes(&format!("{pair}pub fn run() -> Int {{\n  {call}\n}}\n"));
            assert_eq!(got, vec![None], "{call}");
        }
    }

    #[test]
    fn the_calls_own_label_is_free_for_a_let_name() {
        let pair = "@deprecated\npub fn pair(a: Int; b: Int) -> Int {\n  b + a\n}\n\n";
        let got = fixes(&format!(
            "{pair}pub fn run() -> Int {{\n  pair(g(), b: g())\n}}\n"
        ));
        let want =
            format!("{pair}pub fn run() -> Int {{\n  let a = g()\n  let b = g()\n  b + a\n}}\n");
        assert_eq!(got, vec![Some((Applicability::Review, want))]);
        // Written elsewhere in the function, the label's name is taken.
        let got = fixes(&format!(
            "{pair}pub fn run(b: Int) -> Int {{\n  pair(g(), b: g()) + b\n}}\n"
        ));
        let want = format!(
            "{pair}pub fn run(b: Int) -> Int {{\n  let a = g()\n  let b_2 = g()\n  (b_2 + a) + b\n}}\n"
        );
        assert_eq!(got, vec![Some((Applicability::Review, want))]);
    }

    #[test]
    fn two_review_fixes_in_one_function_take_distinct_names() {
        let got = fixes(&format!(
            "{TWICE}pub fn run() -> Int {{\n  let a = twice(g())\n  a + twice(g())\n}}\n"
        ));
        let names: Vec<bool> = got
            .iter()
            .map(|f| f.as_ref().is_some_and(|(_, t)| t.contains("let v_2 = g()")))
            .collect();
        assert_eq!(names, vec![false, true]);
    }

    #[test]
    fn no_review_fix_where_let_lines_would_run_out_of_order() {
        for (wrap, close) in [
            ("[g()].map(fn(x) { x + ", " })"),
            ("c() && 1 < ", ""),
            ("if c() { 1 } else if ", " > 1 { 2 } else { 3 }"),
            ("match g() {\n    0 => 1,\n    _ => ", ",\n  }"),
        ] {
            let got = fixes(&format!(
                "{TWICE}pub fn run() -> Int {{\n  {wrap}twice(g()){close}\n}}\n"
            ));
            assert_eq!(got, vec![None], "{wrap}");
        }
        // The first condition of an `if` runs first: the lets go before it.
        let got = fixes(&format!(
            "{TWICE}pub fn run() -> Int {{\n  if twice(g()) > 1 {{ 1 }} else {{ 2 }}\n}}\n"
        ));
        let want = format!(
            "{TWICE}pub fn run() -> Int {{\n  let v = g()\n  if (v + v) > 1 {{ 1 }} else {{ 2 }}\n}}\n"
        );
        assert_eq!(got, vec![Some((Applicability::Review, want))]);
    }

    #[test]
    fn an_occurrence_under_a_branch_or_after_a_call_makes_the_fix_review() {
        let one = "@deprecated\npub fn one(a: Int) -> Int {\n  if c() { a } else { g() }\n}\n\n";
        let got = fixes(&format!("{one}pub fn run() -> Int {{\n  one(g())\n}}\n"));
        assert!(
            matches!(got.as_slice(), [Some((Applicability::Review, _))]),
            "{got:?}"
        );
        let late = "@deprecated\npub fn late(a: Int) -> Int {\n  g() + a\n}\n\n";
        let got = fixes(&format!("{late}pub fn run() -> Int {{\n  late(g())\n}}\n"));
        assert!(
            matches!(got.as_slice(), [Some((Applicability::Review, _))]),
            "{got:?}"
        );
        let early = "@deprecated\npub fn early(a: Int) -> Int {\n  a + g()\n}\n\n";
        let got = fixes(&format!(
            "{early}pub fn run() -> Int {{\n  early(g())\n}}\n"
        ));
        assert!(
            matches!(got.as_slice(), [Some((Applicability::Safe, _))]),
            "{got:?}"
        );
    }

    #[test]
    fn an_operand_body_and_an_operand_argument_get_parens() {
        let neg = "@deprecated\npub fn neg(v: Int) -> Int {\n  -v\n}\n\n";
        let got = fixes(&format!(
            "{neg}pub fn run(x: Int, y: Int) -> Int {{\n  neg(x + y)\n}}\n"
        ));
        let want = format!("{neg}pub fn run(x: Int, y: Int) -> Int {{\n  -(x + y)\n}}\n");
        assert_eq!(got, vec![Some((Applicability::Safe, want))]);
        let got = fixes(&format!(
            "{TWICE}pub fn run(x: Int) -> Int {{\n  twice(x) * x\n}}\n"
        ));
        let want = format!("{TWICE}pub fn run(x: Int) -> Int {{\n  (x + x) * x\n}}\n");
        assert_eq!(got, vec![Some((Applicability::Safe, want))]);
    }

    #[test]
    fn a_context_typed_safe_shaped_call_gets_an_inline_review_fix() {
        // A literal in the body, under a lambda where no `let` line can go.
        let bump = "@deprecated\npub fn bump(v: Int) -> Int {\n  v + 1\n}\n\n";
        let got = fixes(&format!(
            "{bump}pub fn run(xs: List<Int>) -> List<Int> {{\n  xs.map(fn(x) {{ bump(x) }})\n}}\n"
        ));
        let want = format!(
            "{bump}pub fn run(xs: List<Int>) -> List<Int> {{\n  xs.map(fn(x) {{ x + 1 }})\n}}\n"
        );
        assert_eq!(got, vec![Some((Applicability::Review, want))]);
        // An argument calling a generic function whose type argument comes
        // from context.
        let keep = "@deprecated\npub fn keep(xs: List<Int>) -> List<Int> {\n  xs\n}\n\n\
                    pub fn blank<T>() -> List<T> {\n  []\n}\n\n";
        let got = fixes(&format!(
            "{keep}pub fn run() -> List<Int> {{\n  keep(blank())\n}}\n"
        ));
        let want = format!("{keep}pub fn run() -> List<Int> {{\n  blank()\n}}\n");
        assert_eq!(got, vec![Some((Applicability::Review, want))]);
    }

    #[test]
    fn an_associated_function_an_impl_parameter_leaves_unfixed_is_context_typed() {
        let keep = "@deprecated\npub fn keep(s: Seq<Int>) -> Seq<Int> {\n  s\n}\n\n";
        // A prelude one, as the argument.
        let got = fixes(&format!(
            "{keep}pub fn run() -> Seq<Int> {{\n  keep(Seq.empty())\n}}\n"
        ));
        let want = format!("{keep}pub fn run() -> Seq<Int> {{\n  Seq.empty()\n}}\n");
        assert_eq!(got, vec![Some((Applicability::Review, want))]);
        // In the body.
        let none = "@deprecated\npub fn none() -> Seq<Int> {\n  Seq.empty()\n}\n\n";
        let got = fixes(&format!(
            "{none}pub fn run() -> Seq<Int> {{\n  none()\n}}\n"
        ));
        let want = format!("{none}pub fn run() -> Seq<Int> {{\n  Seq.empty()\n}}\n");
        assert_eq!(got, vec![Some((Applicability::Review, want))]);
        // A package one, of `impl<T>`; one whose parameter fixes `T` is not.
        let boxed = "pub type Box<T> = { items: List<T> }\n\n\
                     impl<T> Box<T> {\n  pub fn make() -> Box<T> {\n    Box([])\n  }\n\n  \
                     pub fn of(xs: List<T>) -> Box<T> {\n    Box(xs)\n  }\n}\n\n\
                     @deprecated\npub fn hold(b: Box<Int>) -> Box<Int> {\n  b\n}\n\n";
        for (arg, kind) in [
            ("Box.make()", Applicability::Review),
            ("Box.of(xs)", Applicability::Safe),
        ] {
            let got = fixes(&format!(
                "{boxed}pub fn run(xs: List<Int>) -> Box<Int> {{\n  hold({arg})\n}}\n"
            ));
            let want = format!("{boxed}pub fn run(xs: List<Int>) -> Box<Int> {{\n  {arg}\n}}\n");
            assert_eq!(got, vec![Some((kind, want))], "{arg}");
        }
    }

    /// The package side (`unfixed_type_param`, from syntax) and the std
    /// side (`std_sigs::unfixed`, from signatures) give the same answer for
    /// the same signature.
    #[test]
    fn std_and_package_agree_on_unfixed() {
        use crate::syntax::Ast;
        use agl_syntax::SyntaxKind;
        let std = crate::types::std_sigs::StdSigs::load();
        let fns = std.unfixed_fns();
        for (name, sig) in [
            (
                "decode",
                "pub fn decode<T: Json>(text: String) -> Result<T, Error>",
            ),
            ("encode", "pub fn encode<T: Json>(value: T) -> String"),
        ] {
            let src = format!("{sig}\n");
            let parsed = agl_syntax::parse_interface(&src);
            let ast = Ast {
                src: &src,
                parsed: &parsed,
            };
            let root = ast.tree().root().unwrap();
            let decl = ast
                .nodes(root)
                .find(|&n| ast.kind(n) == Some(SyntaxKind::FnDecl))
                .unwrap();
            let std_side = fns.get("json").is_some_and(|s| s.contains(name));
            assert_eq!(
                super::unfixed_type_param(&ast, decl, None),
                std_side,
                "{name}"
            );
        }
        assert!(fns.get("json").is_some_and(|s| s.contains("decode")));
    }
}
