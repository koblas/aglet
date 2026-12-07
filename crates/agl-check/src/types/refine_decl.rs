//! A refinement's base chain and literal bounds (spec section 12). A
//! cycle of bases is E0254, once per cycle (decision SR-G3b), and so is a
//! chain deeper than [`MAX_LEVELS`], once at each declaration past the
//! limit whose base is within it, and a base larger than
//! [`MAX_BASE_NODES`] in the declaration's own parameters, once at each
//! declaration whose base's declaration is within that. Each bound
//! is a value of the refinement's base type, so a literal of another type
//! is E0200 and one outside the base's values is E0201 (decision SR-G2).
//! A `matching` pattern outside the subset is E0702 (design 278). Runs
//! for every file before the type pass, and returns the declarations
//! whose range or pattern holds an error or whose chain has no root, so a
//! use of one reports nothing more (decisions IV-19, SR-G4).

use super::env::MAX_BASE_NODES;
use super::ty::any_sub;
use super::{Def, Env, Prim, Ty};
use crate::lower::{
    BoundLit, Fault, Folded, bound_literal, bound_root, folded_bound, is_matching, plain_string,
    range_ends, refine_base, refinement_of_type,
};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Severity, Span, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// What [`check`] finds, each refinement `TypeDecl` by unit and node.
pub(crate) struct Checked {
    /// Those whose range holds an error, or whose base chain has no root.
    pub(crate) bad: HashSet<(usize, u32)>,
    /// Those on a cycle of bases, deeper than [`MAX_LEVELS`], or too
    /// large.
    pub(crate) cyclic: HashSet<(usize, u32)>,
    /// Those whose base is too large ([`Env::base_too_large`]), or built
    /// on one.
    pub(crate) too_large: HashSet<(usize, u32)>,
    /// The bounds neither a literal nor folded, left for the type pass
    /// (decision SR-G2b).
    pub(crate) untyped: Vec<Untyped>,
}

/// A refinement bound that is neither a literal nor folds, of a rooted
/// declaration with no earlier error in its range: the type pass types
/// it at `root` (decision SR-G2b).
#[derive(Clone)]
pub(crate) struct Untyped {
    pub(crate) unit: usize,
    /// The `TypeDecl`.
    pub(crate) decl: u32,
    /// The bound's expression.
    pub(crate) node: u32,
    /// The root its values have: `Int` for a `len` bound.
    pub(crate) root: Ty,
}

/// How many levels deep a chain of refinement bases may be (DOC-SPEC
/// 12): [`Env::levels`] gives that many refinements and then the root,
/// and stops, so [`Env::meets_cycle`] sees a deeper chain as cut.
pub(crate) const MAX_LEVELS: usize = super::MAX_DEPTH;

/// A refinement `TypeDecl` by unit and node.
#[derive(Clone, Copy)]
struct Decl {
    unit: usize,
    decl: u32,
}

/// What a level's bounds measure.
#[derive(Clone, Copy)]
enum Kind {
    Int(Prim),
    Float,
    Len,
}

/// Checks every refinement's base chain and literal bounds into `extra`.
/// A declaration is bad when its range holds an error, one found here or
/// one an earlier pass reported for its file (an unknown name in a
/// bound), or when its base chain meets a cycle or is deeper than
/// [`MAX_LEVELS`]. Only the checks that need no base run for the latter:
/// there is no root to judge against.
pub(crate) fn check(env: &Env<'_>, extra: &mut [Vec<Diagnostic>]) -> Checked {
    let nodes = refinements(env);
    let (next, below) = bases(env, &nodes);
    let (cycles, on_cycle) = cycles(&next);
    let depth = depths(&next, &below, &on_cycle);
    let deep = |i: usize| depth.get(i).is_some_and(|&d| d > MAX_LEVELS);
    let large = sizes(env, &nodes, |i| {
        on_cycle.get(i).copied().unwrap_or_default() || deep(i)
    });
    let big = |i: usize| large.get(i).copied().unwrap_or_default();
    let rootless: HashSet<(usize, u32)> = nodes
        .iter()
        .enumerate()
        .filter(|&(i, _)| on_cycle.get(i).copied().unwrap_or_default() || deep(i) || big(i))
        .map(|(_, &k)| k)
        .collect();
    let mut bad = rootless.clone();
    let mut untyped = Vec::new();
    for (u, unit) in env.units.iter().enumerate() {
        let Some(ast) = unit.ast() else { continue };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        // An error inside a bound is its root cause; E0010 (not
        // canonical) may span the whole range and explains nothing.
        let mut errors: Vec<Span> = unit
            .diagnostics
            .iter()
            .chain(extra.get(u).into_iter().flatten())
            .filter(|d| d.severity == Severity::Error && d.code != "E0010")
            .map(|d| d.span)
            .collect();
        errors.sort_by_key(|e| e.start);
        let unknown = unknown_names(
            &ast,
            unit.diagnostics
                .iter()
                .chain(extra.get(u).into_iter().flatten()),
        );
        let mut found = Vec::new();
        for decl in ast.nodes(root) {
            if ast.kind(decl) != Some(SyntaxKind::TypeDecl) {
                continue;
            }
            let Some(def) = ast.node_of(decl, SyntaxKind::RefineDef) else {
                continue;
            };
            if is_matching(&ast, def) {
                // A pattern needs no base, so it is checked on a rootless
                // chain too.
                if let Err(d) = pattern(&ast, def) {
                    bad.insert((u, decl));
                    found.extend(d);
                }
                continue;
            }
            let Some(range) = ast.node_of(def, SyntaxKind::Range) else {
                continue;
            };
            let sp = ast.span(range);
            let from = errors.partition_point(|e| e.start < sp.start);
            let inside = errors
                .get(from..)
                .unwrap_or_default()
                .iter()
                .take_while(|e| e.start <= sp.end)
                .any(|e| e.end <= sp.end);
            if inside || names_unknown(&ast, range, &unknown) {
                bad.insert((u, decl));
                continue;
            }
            if rootless.contains(&(u, decl)) {
                rootless_bounds(&ast, def, range, &mut found);
                continue;
            }
            let before = found.len();
            let at = Decl { unit: u, decl };
            let misfit = bounds(env, &ast, at, def, range, &mut found, &mut untyped);
            if misfit || found.len() > before {
                bad.insert((u, decl));
            }
        }
        if let Some(out) = extra.get_mut(u) {
            out.extend(found);
        }
    }
    let mut cyclic = HashSet::new();
    for cycle in &cycles {
        let members: Vec<(usize, u32)> = cycle
            .iter()
            .filter_map(|&i| nodes.get(i).copied())
            .collect();
        cyclic.extend(members.iter().copied());
        if let Some(d) = base_cycle(env, &members)
            && let Some((u, _)) = members.first()
            && let Some(out) = extra.get_mut(*u)
        {
            out.push(d);
        }
    }
    for (i, &(u, decl)) in nodes.iter().enumerate() {
        if !deep(i) {
            continue;
        }
        cyclic.insert((u, decl));
        // Those built on a declaration past the limit are its cause's.
        if next.get(i).copied().flatten().is_some_and(deep) {
            continue;
        }
        let levels = depth.get(i).copied().unwrap_or_default();
        if let Some(d) = too_deep(env, (u, decl), levels)
            && let Some(out) = extra.get_mut(u)
        {
            out.push(d);
        }
    }
    let mut too_large = HashSet::new();
    for (i, &(u, decl)) in nodes.iter().enumerate() {
        if !big(i) {
            continue;
        }
        cyclic.insert((u, decl));
        too_large.insert((u, decl));
        if next.get(i).copied().flatten().is_some_and(big) {
            continue;
        }
        if let Some(d) = too_large_base(env, (u, decl))
            && let Some(out) = extra.get_mut(u)
        {
            out.push(d);
        }
    }
    Checked {
        bad,
        cyclic,
        too_large,
        untyped,
    }
}

/// Whether each of `nodes` has a base too large ([`Env::base_too_large`]),
/// in its own parameters. Those `skip` names have no root, and are not.
fn sizes(env: &Env<'_>, nodes: &[(usize, u32)], skip: impl Fn(usize) -> bool) -> Vec<bool> {
    nodes
        .iter()
        .enumerate()
        .map(|(i, &(u, decl))| {
            !skip(i)
                && env.ast(u).is_some_and(|ast| {
                    ast.node_of(decl, SyntaxKind::RefineDef)
                        .and_then(|def| refine_base(&ast, def))
                        .is_some_and(|base| {
                            env.base_too_large(&env.lower(&env.decl_scope(u, decl), base))
                        })
                })
        })
        .collect()
}

/// E0254 for refinement `decl`, whose base is too large while its base's
/// declaration's is not: at its base type.
fn too_large_base(env: &Env<'_>, (u, decl): (usize, u32)) -> Option<Diagnostic> {
    let ast = env.ast(u)?;
    let name = ast.text(ast.upper(decl)?);
    let base = refine_base(&ast, ast.node_of(decl, SyntaxKind::RefineDef)?)?;
    let span = ast.span(base);
    let written = ast.one_line(span);
    Some(Diagnostic::error(
        "E0254",
        span,
        format!(
            "`{name}` refines `{written}`, so `{name}`'s base type, with each level's type arguments put in, holds more than {MAX_BASE_NODES} types: a refinement's base type may hold at most {MAX_BASE_NODES}, counting each occurrence"
        ),
    ))
}

/// Checks the pattern of `matching` refinement `def`: `Err` when the
/// declaration is bad, with E0702 at the literal for a pattern outside
/// the subset (design 278).
fn pattern(ast: &crate::syntax::Ast<'_>, def: u32) -> Result<(), Option<Diagnostic>> {
    // A lexer or parser error inside the literal (E0004, an `f` literal's
    // E0050) stops this pass for the whole package (decision N-1).
    let Some(lit) = ast.node_of(def, SyntaxKind::StringLit) else {
        return Err(None);
    };
    let span = ast.span(lit);
    let text = plain_string(ast, lit).ok_or(None)?;
    match agl_ir::pattern::Pattern::parse(&text) {
        Ok(_) => Ok(()),
        Err(e) => Err(Some(Diagnostic::error("E0702", span, e.message))),
    }
}

/// The names an earlier pass reported unknown (E0199) in a file. It
/// reports each name once per file (decision N-17), so a later bound that
/// reuses one holds no diagnostic of its own (decision IV-19d).
fn unknown_names<'s, 'd>(
    ast: &crate::syntax::Ast<'s>,
    diags: impl Iterator<Item = &'d Diagnostic>,
) -> HashSet<&'s str> {
    diags
        .filter(|d| d.code == "E0199" && d.message.starts_with("unknown name `"))
        .filter_map(|d| ast.src.get(d.span.start as usize..d.span.end as usize))
        .collect()
}

/// Whether a name of `range` (a `NameExpr`, not a member after a `.`)
/// is in `unknown`.
fn names_unknown(ast: &crate::syntax::Ast<'_>, range: u32, unknown: &HashSet<&str>) -> bool {
    !unknown.is_empty()
        && ast.tree().preorder_from(range).any(|ev| match ev {
            WalkEvent::Enter(n) if ast.kind(n) == Some(SyntaxKind::NameExpr) => {
                ast.tokens(n).any(|t| unknown.contains(ast.text(t)))
            }
            _ => false,
        })
}

/// Every refinement `TypeDecl` of the package, by unit and node, in unit
/// order (files sorted by path) and source order.
fn refinements(env: &Env<'_>) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    for (u, unit) in env.units.iter().enumerate() {
        let Some(ast) = unit.ast() else { continue };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        out.extend(
            ast.nodes(root)
                .filter(|&d| {
                    ast.kind(d) == Some(SyntaxKind::TypeDecl)
                        && ast.node_of(d, SyntaxKind::RefineDef).is_some()
                })
                .map(|d| (u, d)),
        );
    }
    out
}

/// The index in `nodes` of each refinement's base, when that is one of
/// `nodes`; and, when it is not, how many levels of refinement the base
/// has (a std one's).
fn bases(env: &Env<'_>, nodes: &[(usize, u32)]) -> (Vec<Option<usize>>, Vec<usize>) {
    let index: HashMap<(usize, u32), usize> =
        nodes.iter().enumerate().map(|(i, &k)| (k, i)).collect();
    nodes
        .iter()
        .map(|&(u, decl)| {
            let Some(base) = env.ast(u).and_then(|ast| {
                let def = ast.node_of(decl, SyntaxKind::RefineDef)?;
                Some(env.lower(&env.decl_scope(u, decl), refine_base(&ast, def)?))
            }) else {
                return (None, 0);
            };
            if let Ty::Named(Def::Pkg { module, name }, _) = &base
                && let Some(i) = env
                    .type_decl(*module, name)
                    .and_then(|k| index.get(&k).copied())
            {
                return (Some(i), 0);
            }
            (None, env.levels(&base).count().saturating_sub(1))
        })
        .unzip()
}

/// How many levels deep each node's chain of refinement bases is, the
/// node included: one more than its base's, or than `below` at a node
/// whose base is not a node. A node `on_cycle` has none (0).
fn depths(next: &[Option<usize>], below: &[usize], on_cycle: &[bool]) -> Vec<usize> {
    let mut depth: Vec<Option<usize>> = vec![None; next.len()];
    for start in 0..next.len() {
        let mut path = Vec::new();
        let mut cur = Some(start);
        // The depth below the last node of `path`.
        let mut at = loop {
            let Some(c) = cur else {
                break path.last().and_then(|&l| below.get(l)).copied();
            };
            if on_cycle.get(c).copied().unwrap_or(true) {
                break None;
            }
            if let Some(d) = depth.get(c).copied().flatten() {
                break Some(d);
            }
            path.push(c);
            cur = next.get(c).copied().flatten();
        }
        .unwrap_or_default();
        for &p in path.iter().rev() {
            at += 1;
            if let Some(d) = depth.get_mut(p) {
                *d = Some(at);
            }
        }
    }
    depth.into_iter().map(Option::unwrap_or_default).collect()
}

/// E0254 for refinement `decl`, `levels` deep, past [`MAX_LEVELS`] while
/// its base is within it: at its base type.
fn too_deep(env: &Env<'_>, (u, decl): (usize, u32), levels: usize) -> Option<Diagnostic> {
    let ast = env.ast(u)?;
    let name = ast.text(ast.upper(decl)?);
    let base = refine_base(&ast, ast.node_of(decl, SyntaxKind::RefineDef)?)?;
    let span = ast.span(base);
    let written = ast.one_line(span);
    Some(Diagnostic::error(
        "E0254",
        span,
        format!(
            "`{name}` refines `{written}`, which is {} levels deep, so `{name}` is {levels}: a chain of refinement bases may be at most {MAX_LEVELS} levels deep",
            levels.saturating_sub(1)
        ),
    ))
}

/// The cycles of graph `next`, where each node has at most one successor,
/// each listed along its edges from its last node in index order (the one
/// that closes it, wherever a search starts); and whether each node's
/// path of successors meets a cycle.
fn cycles(next: &[Option<usize>]) -> (Vec<Vec<usize>>, Vec<bool>) {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        OnPath,
        Rooted,
        Rootless,
    }
    let mut mark = vec![Mark::New; next.len()];
    let mut pos = vec![0usize; next.len()];
    let mut out = Vec::new();
    for start in 0..next.len() {
        let mut path = Vec::new();
        let mut cur = Some(start);
        let end = loop {
            let Some(c) = cur else { break Mark::Rooted };
            match mark.get(c).copied() {
                Some(Mark::New) => {
                    if let (Some(m), Some(p)) = (mark.get_mut(c), pos.get_mut(c)) {
                        *m = Mark::OnPath;
                        *p = path.len();
                    }
                    path.push(c);
                    cur = next.get(c).copied().flatten();
                }
                Some(Mark::OnPath) => {
                    let from = pos.get(c).copied().unwrap_or_default();
                    let mut cycle = path.get(from..).unwrap_or_default().to_vec();
                    let last = cycle
                        .iter()
                        .enumerate()
                        .max_by_key(|&(_, &n)| n)
                        .map_or(0, |(i, _)| i);
                    cycle.rotate_left(last);
                    out.push(cycle);
                    break Mark::Rootless;
                }
                Some(done) => break done,
                None => break Mark::Rooted,
            }
        };
        for p in path {
            if let Some(m) = mark.get_mut(p) {
                *m = end;
            }
        }
    }
    let rootless = mark.into_iter().map(|m| m == Mark::Rootless).collect();
    (out, rootless)
}

/// E0254 for the cycle `members`, listed along its edges from the one
/// that closes it, at that one's base type, with each other member in its
/// file as a related span.
fn base_cycle(env: &Env<'_>, members: &[(usize, u32)]) -> Option<Diagnostic> {
    let &(unit, _) = members.first()?;
    let at = |(u, decl): (usize, u32)| {
        let ast = env.ast(u)?;
        let name = ast.text(ast.upper(decl)?).to_string();
        let base = refine_base(&ast, ast.node_of(decl, SyntaxKind::RefineDef)?)?;
        Some((name, ast.span(base)))
    };
    let named: Vec<(usize, String, Span)> = members
        .iter()
        .map(|&m| at(m).map(|(n, s)| (m.0, n, s)))
        .collect::<Option<_>>()?;
    let (_, closer, span) = named.first()?;
    let message = if let [_] = named.as_slice() {
        format!(
            "`{closer}` is its own base, so it has no root: a chain of refinement bases must end at a type that is not a refinement"
        )
    } else {
        let file = |u: usize| {
            if u == unit {
                String::new()
            } else {
                env.units
                    .get(u)
                    .map_or(String::new(), |f| format!(" in {}", f.file.name()))
            }
        };
        let rest: Vec<String> = named
            .iter()
            .skip(1)
            .map(|(u, n, _)| format!("`{n}`{}", file(*u)))
            .collect();
        format!(
            "the bases of `{closer}` lead back to it, so it has no root: it refines {}, which refines `{closer}`; a chain of refinement bases must end at a type that is not a refinement",
            rest.join(", which refines ")
        )
    };
    let mut d = Diagnostic::error("E0254", *span, message);
    let len = named.len();
    for (i, (u, n, s)) in named.iter().enumerate().skip(1) {
        if *u != unit {
            continue;
        }
        let base = named.get((i + 1) % len).map_or("", |(_, b, _)| b.as_str());
        d.related.push(Related {
            span: *s,
            message: format!("`{n}` refines `{base}` here"),
        });
    }
    Some(d)
}

/// The checks of `RefineDef` `def`'s `Range` `range` that need no base: a
/// negative `len` bound, a literal too large for any integer type, and
/// bounds that hold no value between them.
fn rootless_bounds(ast: &crate::syntax::Ast<'_>, def: u32, range: u32, out: &mut Vec<Diagnostic>) {
    let len = ast.tokens(def).any(|t| ast.text(t) == "len");
    let (low, high, inclusive) = range_ends(ast, range);
    let before = out.len();
    let mut ends: [Option<BoundLit>; 2] = [None, None];
    for (i, node) in [low, high].into_iter().enumerate() {
        let Some(n) = node else { continue };
        let Some(lit) = bound_literal(ast, n) else {
            continue;
        };
        let problem = match lit {
            _ if len => len_fault(&lit),
            BoundLit::Huge(_) => Some("this literal is not a value of any integer type"),
            _ => None,
        };
        match problem {
            Some(m) => out.push(Diagnostic::error("E0201", ast.span(n), m.to_string())),
            None => {
                if let Some(slot) = ends.get_mut(i) {
                    *slot = Some(lit);
                }
            }
        }
    }
    if out.len() == before && holds_none(&ends, inclusive) {
        out.push(empty_range(ast, range));
    }
}

/// Why integer literal `lit` is no length, whatever the base: it is
/// negative, or larger than any value can have.
fn len_fault(lit: &BoundLit) -> Option<&'static str> {
    match lit {
        BoundLit::Int(v) if *v < 0 => Some("a length is never negative"),
        BoundLit::Huge(true) => Some("a length is never negative"),
        BoundLit::Huge(false) => Some("this length is larger than any value can have"),
        _ => None,
    }
}

/// Whether bounds `ends`, each a value of the base, hold no value between
/// them (decision SR-G2).
fn holds_none(ends: &[Option<BoundLit>; 2], inclusive: bool) -> bool {
    match ends {
        [Some(BoundLit::Int(lo)), Some(BoundLit::Int(hi))] => {
            if inclusive {
                lo > hi
            } else {
                lo >= hi
            }
        }
        [Some(BoundLit::Float(lo)), Some(BoundLit::Float(hi))] => {
            if inclusive {
                lo > hi
            } else {
                lo >= hi
            }
        }
        _ => false,
    }
}

fn empty_range(ast: &crate::syntax::Ast<'_>, range: u32) -> Diagnostic {
    Diagnostic::error(
        "E0201",
        ast.span(range),
        "this range holds no value, so no value has this type".to_string(),
    )
}

/// Checks the bounds of `RefineDef` `def`, whose `Range` is `range`,
/// against its base. Returns whether a bound reads a constant whose own
/// initializer has the error ([`Folded::Misfit`]): the level is bad, with
/// no diagnostic here. A bound that neither is a literal nor folds goes
/// to `untyped`.
fn bounds(
    env: &Env<'_>,
    ast: &crate::syntax::Ast<'_>,
    Decl { unit, decl }: Decl,
    def: u32,
    range: u32,
    out: &mut Vec<Diagnostic>,
    untyped: &mut Vec<Untyped>,
) -> bool {
    let Some(base_node) = refine_base(ast, def) else {
        return false;
    };
    let base = env.lower(&env.decl_scope(unit, decl), base_node);
    // A level over a generic refinement has its root in this
    // declaration's own parameters, or the instance's arguments.
    let root = env.root(&base);
    let len = ast.tokens(def).any(|t| ast.text(t) == "len");
    let Some(want) = bound_root(&root, len) else {
        unlisted_bounds(ast, Decl { unit, decl }, range, &root, len, out, untyped);
        return false;
    };
    let kind = match want {
        _ if len => Kind::Len,
        p if p.is_float() => Kind::Float,
        p => Kind::Int(p),
    };
    let bsp = ast.span(base_node);
    let base_name = ast
        .src
        .get(bsp.start as usize..bsp.end as usize)
        .unwrap_or("its base");
    let below = refinement_of_type(env, &base);
    let (low, high, inclusive) = range_ends(ast, range);
    let before = out.len();
    let mut misfit = false;
    let mut ends: [Option<BoundLit>; 2] = [None, None];
    for (i, (node, exclusive_high)) in [(low, false), (high, !inclusive)].into_iter().enumerate() {
        let Some(n) = node else { continue };
        let lit = match bound_literal(ast, n) {
            Some(lit) => lit,
            // Any other bound is read as the literal it folds to
            // (decisions TL-11b, TL-11f), typed as DOC-SPEC 4 types it.
            None => match folded_bound(env, unit, n, want) {
                Folded::Lit(lit) => lit,
                Folded::Bad(fault) => {
                    out.push(fault_diagnostic(env, unit, fault, kind, base_name));
                    continue;
                }
                Folded::Misfit => {
                    misfit = true;
                    continue;
                }
                Folded::Unknown => {
                    untyped.push(Untyped {
                        unit,
                        decl,
                        node: n,
                        root: Ty::Prim(want),
                    });
                    continue;
                }
            },
        };
        match judge(kind, &lit, exclusive_high, below.as_ref(), base_name) {
            Some((code, message)) => out.push(Diagnostic::error(code, ast.span(n), message)),
            None => {
                if let Some(slot) = ends.get_mut(i) {
                    *slot = Some(lit);
                }
            }
        }
    }
    // Bounds that are each a value of the base, but hold none between
    // them: the type has no value (decision SR-G2).
    if out.len() == before && holds_none(&ends, inclusive) {
        out.push(empty_range(ast, range));
    }
    misfit
}

/// The bounds of a form DOC-SPEC 12 does not list (`len` on a number, `in`
/// on a `String`), over `root`: the form proves nothing (decision IV-9),
/// so no range is judged, but each bound goes to `untyped`, typed at the
/// root for `in` and at `Int` for `len` (decision SR-G2c). A literal
/// `len` bound that is no length is E0201 into `out` instead, as is a
/// pair of literal lengths that holds none. The root is taken whatever
/// its kind (decision SR-G2d), the declaration's type parameters rigid
/// in it (SR-G2e); one that holds an `Unknown` (no root, or a part that
/// did not resolve) leaves the bounds unread.
fn unlisted_bounds(
    ast: &crate::syntax::Ast<'_>,
    Decl { unit, decl }: Decl,
    range: u32,
    root: &Ty,
    len: bool,
    out: &mut Vec<Diagnostic>,
    untyped: &mut Vec<Untyped>,
) {
    if any_sub(root, 0, &|t, _| matches!(t, Ty::Unknown)) {
        return;
    }
    let want = if len {
        Ty::Prim(Prim::Int)
    } else {
        root.clone()
    };
    let (low, high, inclusive) = range_ends(ast, range);
    let before = out.len();
    let mut ends: [Option<BoundLit>; 2] = [None, None];
    for (i, node) in [low, high].into_iter().enumerate() {
        let Some(n) = node else { continue };
        let lit = bound_literal(ast, n).filter(|_| len);
        match lit.as_ref().and_then(len_fault) {
            Some(m) => out.push(Diagnostic::error("E0201", ast.span(n), m.to_string())),
            None => {
                untyped.push(Untyped {
                    unit,
                    decl,
                    node: n,
                    root: want.clone(),
                });
                // Only an integer is a length: another literal is the type
                // pass's E0200, and not an empty range too.
                if let Some(slot) = ends.get_mut(i) {
                    *slot = lit.filter(|l| matches!(l, BoundLit::Int(_)));
                }
            }
        }
    }
    // Literal lengths that hold none between them: the type has no value.
    if len && out.len() == before && holds_none(&ends, inclusive) {
        out.push(empty_range(ast, range));
    }
}

/// The diagnostic for `fault`, a type error in a bound of a refinement of
/// `base` declared in `unit` (decisions SR-G2, TL-11f): a bound is a
/// value of the base.
fn fault_diagnostic(
    env: &Env<'_>,
    unit: usize,
    fault: Fault,
    kind: Kind,
    base: &str,
) -> Diagnostic {
    match fault {
        Fault::Huge(span) => Diagnostic::error(
            "E0201",
            span,
            "this literal is not a value of any integer type".to_string(),
        ),
        Fault::Mismatch(span, found, hint) => {
            let want = match kind {
                Kind::Int(_) | Kind::Len => "an integer",
                Kind::Float => "a `Float`",
            };
            Diagnostic::error(
                "E0200",
                span,
                format!(
                    "a bound of a refinement of `{base}` is {want}, and this literal is of type `{found}`{hint}"
                ),
            )
        }
        Fault::Named(span, text, t) => {
            let want = match kind {
                Kind::Int(p) => a_type(p.name()),
                Kind::Len => a_type("Int"),
                Kind::Float => a_type("Float"),
            };
            Diagnostic::error(
                "E0200",
                span,
                format!(
                    "a bound of a refinement of `{base}` is {want}, and `{text}` is {}",
                    a_type(&env.show_ty(unit, &t))
                ),
            )
        }
        Fault::ZeroDivisor(span) => Diagnostic::error(
            "E0710",
            span,
            "this divisor is zero, so the bound has no value".to_string(),
        ),
        Fault::Overflow(span) => Diagnostic::error(
            "E0201",
            span,
            "this bound lies past every integer type".to_string(),
        ),
    }
}

/// Type name `name` in backticks after its article: "an `Int8`", "a
/// `UInt8`" (read "you-int").
fn a_type(name: &str) -> String {
    let an = name
        .chars()
        .next()
        .is_some_and(|c| matches!(c.to_ascii_uppercase(), 'A' | 'E' | 'I' | 'O'));
    format!("{} `{name}`", if an { "an" } else { "a" })
}

/// Why bound `lit` is not a value of the base: E0200 for a literal of
/// another type, E0201 for one outside the base, with the message. An
/// exclusive high bound counts by its last value (`UInt8 in 0..256`).
fn judge(
    kind: Kind,
    lit: &BoundLit,
    exclusive_high: bool,
    below: Option<&agl_ir::Refine>,
    base: &str,
) -> Option<(&'static str, String)> {
    let wrong = |what: &str, want: &str, hint: String| {
        Some((
            "E0200",
            format!(
                "a bound of a refinement of `{base}` is {want}, and this literal is of type `{what}`{hint}"
            ),
        ))
    };
    match (kind, lit) {
        (Kind::Int(p), &BoundLit::Int(v)) => {
            let (lo, hi) = p.int_range()?;
            let last = if exclusive_high { v - 1 } else { v };
            if last < lo || last > hi {
                let root = if base == p.name() {
                    String::new()
                } else {
                    format!(", the root of `{base}`")
                };
                return Some((
                    "E0201",
                    format!(
                        "`{}` lies outside `{}`{root}",
                        written(v, exclusive_high),
                        p.name()
                    ),
                ));
            }
            int_within(v, exclusive_high, below, base)
        }
        (Kind::Len, &BoundLit::Int(v)) => match len_fault(lit) {
            Some(m) => Some(("E0201", m.to_string())),
            None => int_within(v, exclusive_high, below, base),
        },
        (Kind::Int(p), BoundLit::Huge(_)) => Some((
            "E0201",
            format!("this literal is not a value of `{}`", p.name()),
        )),
        (Kind::Len, BoundLit::Huge(_)) => len_fault(lit).map(|m| ("E0201", m.to_string())),
        (Kind::Float, BoundLit::Huge(_)) => wrong("Int", "a `Float`", String::new()),
        (Kind::Int(_) | Kind::Len, BoundLit::Float(_)) => {
            wrong("Float", "an integer", String::new())
        }
        (Kind::Int(_) | Kind::Len, BoundLit::Other(t)) => wrong(t, "an integer", String::new()),
        (Kind::Float, &BoundLit::Float(v)) => {
            let Some(&agl_ir::Refine::Float {
                low,
                high,
                high_inclusive,
            }) = below
            else {
                return None;
            };
            // An exclusive high bound may equal the base's.
            let above =
                high.is_some_and(|h| v > h || (v == h && !high_inclusive && !exclusive_high));
            (low.is_some_and(|l| v < l) || above).then(|| {
                (
                    "E0201",
                    format!(
                        "`{}` lies outside `{base}`",
                        written_float(v, exclusive_high)
                    ),
                )
            })
        }
        (Kind::Float, BoundLit::Int(v)) => wrong("Int", "a `Float`", format!(": write `{v}.0`")),
        (Kind::Float, BoundLit::Other(t)) => wrong(t, "a `Float`", String::new()),
    }
}

/// Bound `v` as written: `..v` for an exclusive high bound.
fn written(v: i128, exclusive_high: bool) -> String {
    if exclusive_high {
        format!("..{v}")
    } else {
        v.to_string()
    }
}

fn written_float(v: f64, exclusive_high: bool) -> String {
    if exclusive_high {
        format!("..{v}")
    } else {
        v.to_string()
    }
}

/// Whether integer bound `v` (the last value is `v - 1` for an exclusive
/// high bound) lies within the base's check `below`.
fn int_within(
    v: i128,
    exclusive_high: bool,
    below: Option<&agl_ir::Refine>,
    base: &str,
) -> Option<(&'static str, String)> {
    let (low, high) = match *below? {
        agl_ir::Refine::Int { low, high }
        | agl_ir::Refine::Len { low, high }
        | agl_ir::Refine::Matching { low, high, .. } => (low, high),
        agl_ir::Refine::Float { .. } => return None,
    };
    let last = if exclusive_high { v - 1 } else { v };
    let outside = low.is_some_and(|l| last < l) || high.is_some_and(|h| last > h);
    outside.then(|| {
        let shown = match (low, high) {
            (Some(l), Some(h)) => format!("{l}..={h}"),
            (Some(l), None) => format!("{l}.."),
            (None, Some(h)) => format!("..={h}"),
            (None, None) => "any value".to_string(),
        };
        (
            "E0201",
            format!(
                "`{base}` takes {shown}, so `{}` lies outside it",
                written(v, exclusive_high)
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{MAX_LEVELS, cycles, depths};

    #[test]
    fn a_chain_counts_its_levels_from_the_root() {
        // 2 -> 1 -> 0 on a base one level deep; 3 is on a cycle; 4 -> 2.
        let next = [None, Some(0), Some(1), Some(3), Some(2)];
        let depth = depths(&next, &[1, 0, 0, 0, 0], &[false, false, false, true, false]);
        assert_eq!(depth, vec![2, 3, 4, 0, 5]);
    }

    #[test]
    fn a_chain_past_the_limit_is_deeper_than_it() {
        // Node `i` refines node `i - 1`, met top first.
        let n = MAX_LEVELS + 2;
        let next: Vec<_> = (0..n).map(|i| i.checked_sub(1)).collect();
        let rev: Vec<_> = next.iter().rev().map(|b| b.map(|b| n - 1 - b)).collect();
        let depth = depths(&rev, &vec![0; n], &vec![false; n]);
        assert_eq!(depth.first(), Some(&(MAX_LEVELS + 2)));
        assert_eq!(depth.get(1), Some(&(MAX_LEVELS + 1)));
        assert_eq!(depth.last(), Some(&1));
    }

    #[test]
    fn each_cycle_is_closed_by_its_last_node() {
        // 0 leads into the cycle 1 -> 2 -> 1; 3 is its own base; 4 -> 5 is rooted.
        let next = [Some(1), Some(2), Some(1), Some(3), Some(5), None];
        let (found, rootless) = cycles(&next);
        assert_eq!(found, vec![vec![2, 1], vec![3]]);
        assert_eq!(rootless, vec![true, true, true, true, false, false]);
    }

    #[test]
    fn the_closer_does_not_depend_on_where_the_search_starts() {
        // A three-cycle met first from node 0 and from node 2.
        let (a, _) = cycles(&[Some(1), Some(2), Some(0)]);
        let (b, _) = cycles(&[Some(2), Some(0), Some(1)]);
        assert_eq!(a, vec![vec![2, 0, 1]]);
        assert_eq!(b, vec![vec![2, 1, 0]]);
    }
}
