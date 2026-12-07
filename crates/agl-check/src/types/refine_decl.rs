//! A refinement's literal bounds (spec section 12): each is a value of
//! the refinement's base type, so a literal of another type is E0200 and
//! one outside the base's values is E0201 (decision SR-G2). Runs for
//! every file before the type pass, and returns the declarations whose
//! range holds an error, so a use of one reports nothing more (decision
//! IV-19).

use super::{Env, Prim, Ty};
use crate::lower::{BoundLit, bound_literal, range_ends, refine_base, refinement_of_type};
use agl_syntax::{Diagnostic, Severity, Span, SyntaxKind};
use std::collections::HashSet;

/// What a level's bounds measure.
#[derive(Clone, Copy)]
enum Kind {
    Int(Prim),
    Float,
    Len,
}

/// Checks every refinement's literal bounds into `extra`, and returns
/// each refinement `TypeDecl`, by unit and node, whose range holds an
/// error: one found here, or one an earlier pass reported for its file
/// (an unknown name in a bound).
pub(crate) fn check(env: &Env<'_>, extra: &mut [Vec<Diagnostic>]) -> HashSet<(usize, u32)> {
    let mut bad = HashSet::new();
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
        let mut found = Vec::new();
        for decl in ast.nodes(root) {
            if ast.kind(decl) != Some(SyntaxKind::TypeDecl) {
                continue;
            }
            let Some(def) = ast.node_of(decl, SyntaxKind::RefineDef) else {
                continue;
            };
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
            if inside {
                bad.insert((u, decl));
                continue;
            }
            let before = found.len();
            bounds(env, &ast, u, decl, def, range, &mut found);
            if found.len() > before {
                bad.insert((u, decl));
            }
        }
        if let Some(out) = extra.get_mut(u) {
            out.extend(found);
        }
    }
    bad
}

/// Checks the bounds of `RefineDef` `def`, whose `Range` is `range`,
/// against its base.
fn bounds(
    env: &Env<'_>,
    ast: &crate::syntax::Ast<'_>,
    unit: usize,
    decl: u32,
    def: u32,
    range: u32,
    out: &mut Vec<Diagnostic>,
) {
    let Some(base_node) = refine_base(ast, def) else {
        return;
    };
    let base = env.lower(&env.decl_scope(unit, decl), base_node);
    let root = env.root(&base);
    let len = ast.tokens(def).any(|t| ast.text(t) == "len");
    // A form DOC-SPEC 12 does not list (`len` on a number, `in` on a
    // `String`) proves nothing (decision IV-9); its bounds are not read.
    let kind = match root {
        Ty::Prim(p) if len && !matches!(p, Prim::String | Prim::Bytes) => return,
        _ if len => Kind::Len,
        Ty::Prim(p) if p.is_int() => Kind::Int(p),
        Ty::Prim(p) if p.is_float() => Kind::Float,
        _ => return,
    };
    let bsp = ast.span(base_node);
    let base_name = ast
        .src
        .get(bsp.start as usize..bsp.end as usize)
        .unwrap_or("its base");
    let below = refinement_of_type(env, &base);
    let (low, high, inclusive) = range_ends(ast, range);
    let before = out.len();
    let mut ends: [Option<BoundLit>; 2] = [None, None];
    for (i, (node, exclusive_high)) in [(low, false), (high, !inclusive)].into_iter().enumerate() {
        let Some(n) = node else { continue };
        let Some(lit) = bound_literal(ast, n) else {
            named(env, ast, unit, n, kind, base_name, out);
            continue;
        };
        match judge(kind, &lit, exclusive_high, below, base_name) {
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
    if out.len() == before {
        let empty = match ends {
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
        };
        if empty {
            out.push(Diagnostic::error(
                "E0201",
                ast.span(range),
                "this range holds no value, so no value has this type".to_string(),
            ));
        }
    }
}

/// E0200 at bound `n` when it names a module constant whose type is not
/// the base's: a bound is a value of the base (decision SR-G2).
fn named(
    env: &Env<'_>,
    ast: &crate::syntax::Ast<'_>,
    unit: usize,
    n: u32,
    kind: Kind,
    base: &str,
    out: &mut Vec<Diagnostic>,
) {
    if ast.kind(n) != Some(SyntaxKind::NameExpr) {
        return;
    }
    let Some(it) = ast
        .lower(n)
        .and_then(|t| env.table(env.module_of(unit)?)?.lower.get(ast.text(t)))
        .filter(|it| it.kind == crate::items::ItemKind::Const)
    else {
        return;
    };
    let t = env.const_type(it);
    let fits = match (kind, env.root(&t)) {
        (_, Ty::Unknown) => true,
        (Kind::Int(p), Ty::Prim(q)) => p == q,
        (Kind::Len, Ty::Prim(q)) => q == Prim::Int,
        (Kind::Float, Ty::Prim(q)) => q.is_float(),
        _ => false,
    };
    if !fits {
        let want = match kind {
            Kind::Int(p) => format!("an `{}`", p.name()),
            Kind::Len => "an `Int`".to_string(),
            Kind::Float => "a `Float`".to_string(),
        };
        out.push(Diagnostic::error(
            "E0200",
            ast.span(n),
            format!(
                "a bound of a refinement of `{base}` is {want}, and `{}` is a `{}`",
                ast.lower(n).map_or("", |t| ast.text(t)),
                env.show_ty(unit, &t)
            ),
        ));
    }
}

/// Why bound `lit` is not a value of the base: E0200 for a literal of
/// another type, E0201 for one outside the base, with the message. An
/// exclusive high bound counts by its last value (`UInt8 in 0..256`).
fn judge(
    kind: Kind,
    lit: &BoundLit,
    exclusive_high: bool,
    below: Option<agl_ir::Refine>,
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
        (Kind::Len, &BoundLit::Int(v)) => {
            if v < 0 {
                return Some(("E0201", "a length is never negative".to_string()));
            }
            int_within(v, exclusive_high, below, base)
        }
        (Kind::Int(p), BoundLit::Huge(_)) => Some((
            "E0201",
            format!("this literal is not a value of `{}`", p.name()),
        )),
        (Kind::Len, &BoundLit::Huge(negative)) => Some((
            "E0201",
            if negative {
                "a length is never negative".to_string()
            } else {
                "this length is larger than any value can have".to_string()
            },
        )),
        (Kind::Float, BoundLit::Huge(_)) => wrong("Int", "a `Float`", String::new()),
        (Kind::Int(_) | Kind::Len, BoundLit::Float(_)) => {
            wrong("Float", "an integer", String::new())
        }
        (Kind::Int(_) | Kind::Len, BoundLit::Other(t)) => wrong(t, "an integer", String::new()),
        (Kind::Float, &BoundLit::Float(v)) => {
            let Some(agl_ir::Refine::Float {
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
    below: Option<agl_ir::Refine>,
    base: &str,
) -> Option<(&'static str, String)> {
    let (low, high) = match below? {
        agl_ir::Refine::Int { low, high } | agl_ir::Refine::Len { low, high } => (low, high),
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
