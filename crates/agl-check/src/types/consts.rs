//! E0260: a constant whose initializer needs its own value, directly or
//! through other constants (spec section 5, "Constants"; design 029).
//!
//! One node per constant of the package, module-level and `impl` ones
//! alike; an edge for each constant an initializer names, as the type pass
//! recorded it. A path through a function body is not followed (decision
//! CN-1). Each strongly connected set of constants that holds a cycle gets
//! one E0260, at the constant whose initializer closes the first cycle a
//! search in unit and source order meets (decision CN-2).

use super::Reach;
use crate::Unit;
use crate::items::ItemKind;
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Span, SyntaxKind, WalkEvent};
use std::collections::HashMap;

/// At most this many constants are named in the message's path.
const PATH_NAMES: usize = 4;

struct Const {
    unit: usize,
    /// The constant's `ConstDecl` node.
    decl: u32,
    /// The whole declaration, to find which constant a reference is in.
    whole: Span,
    /// The constant's name token.
    at: Span,
    name: String,
}

/// Finds the cycles and pushes one E0260 per cyclic set into `out[unit]`.
/// `reach[u]` is what the type pass recorded for unit `u`.
pub(crate) fn check(units: &[Unit], reach: &[Vec<(Span, Reach)>], out: &mut [Vec<Diagnostic>]) {
    let mut consts: Vec<Const> = Vec::new();
    for (u, unit) in units.iter().enumerate() {
        let Some(ast) = unit.ast() else { continue };
        // The `impl` being walked and its type's name: an `impl`
        // constant is named `Grid.side`. Impls do not nest.
        let mut owner: Option<(u32, &str)> = None;
        for ev in ast.tree().preorder() {
            let n = match ev {
                WalkEvent::Enter(n) => n,
                WalkEvent::Leave(n) => {
                    if owner.is_some_and(|(o, _)| o == n) {
                        owner = None;
                    }
                    continue;
                }
                _ => continue,
            };
            match ast.kind(n) {
                Some(SyntaxKind::ImplDecl) => {
                    // The type is the last one written: `impl I for T`.
                    let ty = ast
                        .nodes(n)
                        .filter(|&c| ast.kind(c) == Some(SyntaxKind::PathType))
                        .last()
                        .and_then(|t| ast.upper(t))
                        .map_or("", |t| ast.text(t));
                    owner = Some((n, ty));
                }
                Some(SyntaxKind::ConstDecl) => {
                    let Some(t) = ast.lower(n) else { continue };
                    let name = match owner {
                        Some((_, ty)) if !ty.is_empty() => format!("{ty}.{}", ast.text(t)),
                        _ => ast.text(t).to_string(),
                    };
                    consts.push(Const {
                        unit: u,
                        decl: n,
                        whole: ast.span(n),
                        at: ast.token_span(t),
                        name,
                    });
                }
                _ => {}
            }
        }
    }
    if consts.is_empty() {
        return;
    }
    let index: HashMap<(usize, u32), usize> = consts
        .iter()
        .enumerate()
        .map(|(i, c)| ((c.unit, c.decl), i))
        .collect();
    // Each constant's edges, in source order: the named constant and the
    // reference's span.
    let mut edges: Vec<Vec<(usize, Span)>> = consts.iter().map(|_| Vec::new()).collect();
    for (u, sites) in reach.iter().enumerate() {
        for (span, r) in sites {
            let Reach::Item(it) = r else { continue };
            if it.kind != ItemKind::Const {
                continue;
            }
            let Some(&to) = index.get(&(it.unit, it.node)) else {
                continue;
            };
            if let Some(from) = holder(&consts, u, *span)
                && let Some(es) = edges.get_mut(from)
            {
                es.push((to, *span));
            }
        }
    }
    for es in &mut edges {
        es.sort_by_key(|(_, s)| s.start);
    }
    let comp = components(&edges);
    let mut reported = vec![false; consts.len()];
    // A depth-first search with an explicit stack: each frame is a node
    // and the index of its next edge.
    let mut state = vec![State::New; consts.len()];
    let mut path: Vec<usize> = Vec::new();
    for root in 0..consts.len() {
        if state.get(root) != Some(&State::New) {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
        if let Some(s) = state.get_mut(root) {
            *s = State::Open;
        }
        path.push(root);
        while let Some(&(node, next)) = stack.last() {
            let Some(&(to, span)) = edges.get(node).and_then(|es| es.get(next)) else {
                if let Some(s) = state.get_mut(node) {
                    *s = State::Done;
                }
                stack.pop();
                path.pop();
                continue;
            };
            if let Some(top) = stack.last_mut() {
                top.1 += 1;
            }
            match state.get(to) {
                Some(State::New) => {
                    if let Some(s) = state.get_mut(to) {
                        *s = State::Open;
                    }
                    stack.push((to, 0));
                    path.push(to);
                }
                Some(State::Open) => {
                    let c = comp.get(node).copied().unwrap_or(node);
                    if reported.get(c) == Some(&false) {
                        if let Some(r) = reported.get_mut(c) {
                            *r = true;
                        }
                        let from = path.iter().position(|&p| p == to).unwrap_or(0);
                        let cycle = path.get(from..).unwrap_or_default();
                        report(&consts, cycle, node, span, out);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The constant of unit `u` whose declaration holds `span`. `consts` is
/// in unit and source order, and declarations do not nest.
fn holder(consts: &[Const], u: usize, span: Span) -> Option<usize> {
    let i = consts.partition_point(|c| (c.unit, c.whole.start) <= (u, span.start));
    let i = i.checked_sub(1)?;
    let c = consts.get(i)?;
    (c.unit == u && span.end <= c.whole.end).then_some(i)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    New,
    Open,
    Done,
}

/// The diagnostic at `closer`, whose initializer reads `cycle[0]` at
/// `span`; `cycle` runs from that constant to `closer` along the search.
fn report(
    consts: &[Const],
    cycle: &[usize],
    closer: usize,
    span: Span,
    out: &mut [Vec<Diagnostic>],
) {
    let Some(c) = consts.get(closer) else { return };
    let name = |i: &usize| consts.get(*i).map_or("?", |c| c.name.as_str());
    let message = match cycle {
        [only] if *only == closer => format!(
            "the constant `{}` needs its own value: its initializer reads `{}` itself",
            c.name, c.name
        ),
        _ => {
            // `cycle` ends at `closer`, which the message names last.
            let before = cycle.len().saturating_sub(1);
            let links: Vec<String> = cycle
                .iter()
                .take(before.min(PATH_NAMES))
                .map(|i| format!("`{}`", name(i)))
                .collect();
            let more = if before > PATH_NAMES { ", …" } else { "" };
            format!(
                "the constant `{}` needs its own value: its initializer reads {}{more}, which reads `{}`",
                c.name,
                links.join(", which reads "),
                c.name
            )
        }
    };
    let mut d = Diagnostic::error("E0260", c.at, message);
    d.related.push(Related {
        span,
        message: "the reference that closes the cycle".to_string(),
    });
    if let Some(v) = out.get_mut(c.unit) {
        v.push(d);
    }
}

/// The strongly connected component of each node, by Tarjan's algorithm
/// with an explicit stack: `comp[i]` is the lowest-numbered root found.
pub(crate) fn components<T>(edges: &[Vec<(usize, T)>]) -> Vec<usize> {
    let n = edges.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0; n];
    let mut on = vec![false; n];
    let mut comp: Vec<usize> = (0..n).collect();
    let mut stack: Vec<usize> = Vec::new();
    let mut counter = 0;
    for root in 0..n {
        if index.get(root) != Some(&usize::MAX) {
            continue;
        }
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&(v, e)) = work.last() {
            if e == 0 && index.get(v) == Some(&usize::MAX) {
                if let (Some(i), Some(l)) = (index.get_mut(v), low.get_mut(v)) {
                    *i = counter;
                    *l = counter;
                }
                counter += 1;
                stack.push(v);
                if let Some(o) = on.get_mut(v) {
                    *o = true;
                }
            }
            if let Some(&(w, _)) = edges.get(v).and_then(|es| es.get(e)) {
                if let Some(top) = work.last_mut() {
                    top.1 += 1;
                }
                if index.get(w) == Some(&usize::MAX) {
                    work.push((w, 0));
                } else if on.get(w) == Some(&true) {
                    let iw = index.get(w).copied().unwrap_or(0);
                    if let Some(l) = low.get_mut(v) {
                        *l = (*l).min(iw);
                    }
                }
                continue;
            }
            work.pop();
            let lv = low.get(v).copied().unwrap_or(0);
            if let Some(&(p, _)) = work.last()
                && let Some(lp) = low.get_mut(p)
            {
                *lp = (*lp).min(lv);
            }
            if Some(&lv) == index.get(v) {
                while let Some(w) = stack.pop() {
                    if let Some(o) = on.get_mut(w) {
                        *o = false;
                    }
                    if let Some(c) = comp.get_mut(w) {
                        *c = v;
                    }
                    if w == v {
                        break;
                    }
                }
            }
        }
    }
    comp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(es: &[&[usize]]) -> Vec<Vec<(usize, Span)>> {
        es.iter()
            .map(|tos| tos.iter().map(|&t| (t, Span::default())).collect())
            .collect()
    }

    #[test]
    fn components_group_cycles() {
        // 0 <-> 1, 1 -> 2 <-> 3, 3 -> 0: all one; 4 alone; 5 -> 5.
        let c = components(&graph(&[&[1], &[0, 2], &[3], &[2, 0], &[0], &[5]]));
        assert!(c[0] == c[1] && c[1] == c[2] && c[2] == c[3]);
        assert_ne!(c[4], c[0]);
        assert_ne!(c[5], c[4]);
    }

    #[test]
    fn a_long_chain_does_not_overflow() {
        let n = 200_000;
        let es: Vec<Vec<(usize, Span)>> = (0..n)
            .map(|i| vec![((i + 1) % n, Span::default())])
            .collect();
        let c = components(&es);
        assert!(c.iter().all(|&x| x == c[0]));
    }
}
