//! Tests and helpers in test files (spec section 12). A test is a private
//! top-level function whose name starts with `test_`, with no type
//! parameters, one positional parameter of type `Test`, and no result or a
//! `Result<(), E>`. A `test_` function of another shape, and any use of a
//! test, is E0802. Every other top-level function of a test file is a
//! helper, and a helper that nothing calls is E0803: a use from its own
//! body, or from helpers it calls in turn, does not count, nor does a
//! dropped `let _ = f`. A bench outside `spec/` is E0800.

use crate::Unit;
use crate::items::ItemTable;
use crate::modules::{Package, in_reserved_tree};
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::TEST;
use agl_syntax::diag::{Applicability, Edit};
use agl_syntax::{Diagnostic, Keyword, Punct, SyntaxKind, TokenKind};
use std::collections::{HashMap, HashSet};

/// The prefix that names a test.
pub(crate) const PREFIX: &str = "test_";

/// Why a function is not shaped like a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Misfit {
    Public,
    Generic,
    Params,
    Result,
}

impl Misfit {
    fn reason(self) -> &'static str {
        match self {
            Misfit::Public => "it is `pub`, and a test is private",
            Misfit::Generic => "it has type parameters",
            Misfit::Params => "a test's only parameter is a plain `t: Test`",
            Misfit::Result => "a test returns nothing or a `Result<(), E>`",
        }
    }
}

/// Whether `FnDecl` `f` has a test's shape, and if not, why.
pub(crate) fn shape(ast: &Ast<'_>, f: u32) -> Result<(), Misfit> {
    if ast.has_keyword(f, Keyword::Pub) {
        return Err(Misfit::Public);
    }
    if ast.node_of(f, SyntaxKind::TypeParams).is_some() {
        return Err(Misfit::Generic);
    }
    let list = ast
        .node_of(f, SyntaxKind::ParamList)
        .ok_or(Misfit::Params)?;
    let labeled = ast.tokens(list).any(|t| {
        ast.token(t)
            .is_some_and(|k| k.kind == TokenKind::Punct(Punct::Semi))
    });
    let params: Vec<u32> = ast
        .nodes(list)
        .filter(|&p| ast.kind(p) == Some(SyntaxKind::Param))
        .collect();
    let [p] = params.as_slice() else {
        return Err(Misfit::Params);
    };
    let plain =
        !labeled && !ast.has_keyword(*p, Keyword::Mut) && !ast.has_keyword(*p, Keyword::Take);
    let is_test_type = ast
        .node_of(*p, SyntaxKind::PathType)
        .is_some_and(|t| plain_type(ast, t, TEST));
    if !plain || !is_test_type {
        return Err(Misfit::Params);
    }
    let result = ast
        .nodes(f)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .last();
    // `-> ()` is "returns nothing": `agl fmt` drops it (E0010 alone).
    let ok = result.is_none_or(|r| {
        ast.kind(r) == Some(SyntaxKind::UnitType)
            || plain_type(ast, r, "Result")
                && ast
                    .type_args(r)
                    .first()
                    .is_some_and(|&a| ast.kind(a) == Some(SyntaxKind::UnitType))
    });
    if ok { Ok(()) } else { Err(Misfit::Result) }
}

/// Whether type node `t` is the unqualified prelude type `name`. The
/// prelude names cannot be declared again (E0196), so the name decides.
pub(crate) fn plain_type(ast: &Ast<'_>, t: u32, name: &str) -> bool {
    ast.kind(t) == Some(SyntaxKind::PathType)
        && ast.qualifier(t).is_none()
        && ast.upper(t).is_some_and(|u| ast.text(u) == name)
}

/// Whether top-level `FnDecl` `f`, in a test file, is a test the runner
/// runs: named `test_…` and shaped like one.
pub(crate) fn is_test(ast: &Ast<'_>, f: u32) -> bool {
    ast.lower(f)
        .is_some_and(|t| ast.text(t).starts_with(PREFIX))
        && shape(ast, f).is_ok()
}

/// A top-level function of a test file.
struct Decl {
    unit: usize,
    node: u32,
    name: String,
    name_tok: u32,
    /// `None` for a test; `Some(shape)` for a helper.
    helper: Option<Result<(), Misfit>>,
}

/// E0802 and E0803 over every test file, after the scope walk.
pub(crate) fn check(
    pkg: &Package,
    tables: &[ItemTable],
    units: &[Unit],
    resolved: &[Option<Resolved>],
    out: &mut [Vec<Diagnostic>],
) {
    let decls = declarations(pkg, tables, units, out);
    if decls.is_empty() {
        return;
    }
    let index: HashMap<(usize, u32), usize> = decls
        .iter()
        .enumerate()
        .map(|(i, d)| ((d.unit, d.node), i))
        .collect();
    // Helper-to-helper calls, and the helpers some other code calls.
    let mut calls: Vec<Vec<usize>> = vec![Vec::new(); decls.len()];
    let mut outside = vec![false; decls.len()];
    let mut any_use = vec![false; decls.len()];
    for (unit, res) in resolved.iter().enumerate() {
        let Some(res) = res else { continue };
        // A shipped file's examples may not reach a helper (E0801), so
        // their uses leave it unused (TN-12).
        if pkg.shipped_examples.get(unit) == Some(&true) {
            continue;
        }
        for u in &res.fn_uses {
            let Some(&i) = index.get(&(u.unit, u.node)) else {
                continue;
            };
            let Some(d) = decls.get(i) else { continue };
            if let Some(seen) = any_use.get_mut(i) {
                *seen = true;
            }
            if d.helper.is_none() {
                if !u.reported
                    && let Some(o) = out.get_mut(unit)
                {
                    o.push(Diagnostic::error(
                        "test-call-forbidden",
                        u.span,
                        format!(
                            "`{}` is a test, and only the test runner calls a test; move the \
                             shared steps into a helper whose name does not start with `test_`",
                            d.name
                        ),
                    ));
                }
                continue;
            }
            if u.discard {
                continue;
            }
            let caller = u
                .from
                .and_then(|f| index.get(&(unit, f)))
                .filter(|&&c| decls.get(c).is_some_and(|c| c.helper.is_some()));
            match caller {
                Some(&c) => {
                    if let Some(v) = calls.get_mut(c) {
                        v.push(i);
                    }
                }
                None => {
                    if let Some(o) = outside.get_mut(i) {
                        *o = true;
                    }
                }
            }
        }
    }
    let called = called(&calls, &outside);
    // A misspelt call leaves its helper unused: E0199 is the one report.
    let unsure: HashSet<usize> = resolved
        .iter()
        .enumerate()
        .filter(|(unit, r)| pkg.is_test(*unit) && r.as_ref().is_some_and(|r| r.unresolved))
        .filter_map(|(unit, _)| pkg.module_of.get(unit).copied())
        .collect();
    for (i, d) in decls.iter().enumerate() {
        let Some(shaped) = d.helper else { continue };
        let module = pkg.module_of.get(d.unit).copied();
        if called.get(i).copied().unwrap_or(true) || module.is_some_and(|m| unsure.contains(&m)) {
            continue;
        }
        let (Some(u), Some(o)) = (units.get(d.unit), out.get_mut(d.unit)) else {
            continue;
        };
        let Some(ast) = u.ast() else { continue };
        let span = ast.token_span(d.name_tok);
        let renamed = format!("{PREFIX}{}", d.name);
        // Name the prefix only where it would make a test: on another
        // shape the rename gives E0802.
        let message = if shaped.is_ok() {
            format!(
                "`{}` is a helper that nothing calls; a test's name starts with `test_`, as in \
                 `{renamed}`",
                d.name
            )
        } else {
            format!(
                "`{}` is a helper that nothing calls; call it from a test, or remove it",
                d.name
            )
        };
        let mut diag = Diagnostic::error("test-helper-unused", span, message);
        // The rename leaves the file clean only when nothing names the
        // helper, the module has no item of the new name, and no file of
        // the module spells it (a local would clash, E0160).
        let unused = !any_use.get(i).copied().unwrap_or(true);
        let free = |m: usize| {
            tables
                .get(m)
                .is_some_and(|t| !t.lower.contains_key(&renamed))
                && !spelt(pkg, units, m, &renamed)
        };
        if shaped.is_ok() && unused && module.is_some_and(free) {
            diag = diag.with_fix(
                format!("rename to `{renamed}`"),
                Applicability::Review,
                vec![Edit {
                    span,
                    replace: renamed,
                }],
            );
        }
        o.push(diag);
    }
}

/// The top-level functions of every test file, with E0802 for a `test_`
/// function that is not shaped like a test and for a `test_` method. A
/// function the item table does not hold (a repeated name, E0196) is left
/// out: no use can reach it.
fn declarations(
    pkg: &Package,
    tables: &[ItemTable],
    units: &[Unit],
    out: &mut [Vec<Diagnostic>],
) -> Vec<Decl> {
    let mut decls: Vec<Decl> = Vec::new();
    for (unit, u) in units.iter().enumerate() {
        if !pkg.is_test(unit) {
            continue;
        }
        let (Some(ast), Some(o)) = (u.ast(), out.get_mut(unit)) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        let table = pkg.module_of.get(unit).and_then(|&m| tables.get(m));
        for n in ast.nodes(root) {
            match ast.kind(n) {
                // An `impl I for T` method takes its name from `I`, so
                // only inherent methods and interface members are named
                // here.
                Some(k @ (SyntaxKind::ImplDecl | SyntaxKind::InterfaceDecl)) => {
                    if k == SyntaxKind::ImplDecl && ast.has_keyword(n, Keyword::For) {
                        continue;
                    }
                    for f in ast.nodes(n) {
                        let member =
                            matches!(ast.kind(f), Some(SyntaxKind::FnDecl | SyntaxKind::FnSig));
                        let Some(t) = ast.lower(f).filter(|_| member) else {
                            continue;
                        };
                        let name = ast.text(t);
                        if name.starts_with(PREFIX) {
                            o.push(Diagnostic::error(
                                "test-method-prefix-forbidden",
                                ast.token_span(t),
                                format!(
                                    "`{name}` is named as a test, but it is a method; a test is \
                                     a top-level `fn {name}(t: Test)`, and a method's name does \
                                     not start with `test_`"
                                ),
                            ));
                        }
                    }
                }
                Some(SyntaxKind::FnDecl) => {
                    let Some(name_tok) = ast.lower(n) else {
                        continue;
                    };
                    let name = ast.text(name_tok).to_string();
                    let own = table
                        .and_then(|t| t.lower.get(&name))
                        .is_some_and(|it| it.unit == unit && it.node == n);
                    if !own {
                        continue;
                    }
                    let shaped = shape(&ast, n);
                    let helper = if name.starts_with(PREFIX) {
                        if let Err(m) = shaped {
                            o.push(Diagnostic::error(
                                "test-signature-invalid",
                                ast.token_span(name_tok),
                                format!(
                                    "`{name}` is named as a test, but {}; a test is \
                                     `fn {name}(t: Test)`, and a helper's name does not start \
                                     with `test_`",
                                    m.reason()
                                ),
                            ));
                            continue;
                        }
                        None
                    } else {
                        Some(shaped)
                    };
                    decls.push(Decl {
                        unit,
                        node: n,
                        name,
                        name_tok,
                        helper,
                    });
                }
                _ => {}
            }
        }
    }
    decls
}

/// Which helpers are called. Helpers that call each other in a cycle
/// share one fate: they are called when some member is used from outside
/// every helper, or by a helper outside the cycle. So a call from a
/// helper's own body, or from a cycle nothing else enters, does not count,
/// while a helper called only by an uncalled helper is still called: one
/// forgotten test is one report.
fn called(calls: &[Vec<usize>], outside: &[bool]) -> Vec<bool> {
    let comp = components(calls);
    let cycle = |i: usize| comp.get(i).copied();
    // A cycle is entered by a use from outside every helper, or by a call
    // from a helper in another cycle.
    let mut entered = vec![false; calls.len()];
    for (i, &o) in outside.iter().enumerate() {
        if o && let Some(slot) = cycle(i).and_then(|c| entered.get_mut(c)) {
            *slot = true;
        }
    }
    for (c, callees) in calls.iter().enumerate() {
        for &i in callees {
            if cycle(c) != cycle(i)
                && let Some(slot) = cycle(i).and_then(|k| entered.get_mut(k))
            {
                *slot = true;
            }
        }
    }
    (0..calls.len())
        .map(|i| cycle(i).and_then(|c| entered.get(c)).copied() == Some(true))
        .collect()
}

/// Each helper's strongly connected component of the call graph, by
/// Tarjan's algorithm, iterative so a long chain of helpers cannot
/// overflow the stack. O(n + e).
fn components(calls: &[Vec<usize>]) -> Vec<usize> {
    const UNSEEN: usize = usize::MAX;
    let n = calls.len();
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut comp = vec![UNSEEN; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut count = 0;
    for root in 0..n {
        if index.get(root) != Some(&UNSEEN) {
            continue;
        }
        // (node, position in its callee list)
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&mut (v, ref mut at)) = work.last_mut() {
            if *at == 0 && index.get(v) == Some(&UNSEEN) {
                if let (Some(iv), Some(lv), Some(sv)) =
                    (index.get_mut(v), low.get_mut(v), on_stack.get_mut(v))
                {
                    (*iv, *lv, *sv) = (next, next, true);
                }
                next += 1;
                stack.push(v);
            }
            let callee = calls.get(v).and_then(|c| c.get(*at)).copied();
            *at += 1;
            match callee {
                Some(w) if index.get(w) == Some(&UNSEEN) => work.push((w, 0)),
                Some(w) => {
                    if on_stack.get(w) == Some(&true) {
                        let iw = index.get(w).copied().unwrap_or(UNSEEN);
                        if let Some(lv) = low.get_mut(v) {
                            *lv = (*lv).min(iw);
                        }
                    }
                }
                None => {
                    work.pop();
                    let lv = low.get(v).copied().unwrap_or(0);
                    if let Some(&(parent, _)) = work.last()
                        && let Some(lp) = low.get_mut(parent)
                    {
                        *lp = (*lp).min(lv);
                    }
                    if index.get(v) == Some(&lv) {
                        while let Some(w) = stack.pop() {
                            if let Some(s) = on_stack.get_mut(w) {
                                *s = false;
                            }
                            if let Some(c) = comp.get_mut(w) {
                                *c = count;
                            }
                            if w == v {
                                break;
                            }
                        }
                        count += 1;
                    }
                }
            }
        }
    }
    comp
}

/// E0800 at the `bench` keyword of each bench in a file outside `spec/`,
/// a unit test file included: budgets are human-owned (spec section 12).
/// The bench's body is type-checked all the same, but a `Test` E0800
/// inside it is dropped: moving the bench clears both. A file in the
/// reserved `src/spec/` tree is skipped: its E0150 is the root cause
/// (decision TS-O4).
pub(crate) fn benches(pkg: &Package, units: &[Unit], out: &mut [Vec<Diagnostic>]) {
    for (unit, u) in units.iter().enumerate() {
        if pkg.kind.get(unit).is_some_and(|k| k.holds_bench()) || in_reserved_tree(u.file.name()) {
            continue;
        }
        let (Some(ast), Some(o)) = (u.ast(), out.get_mut(unit)) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        for n in ast.nodes(root) {
            if ast.kind(n) != Some(SyntaxKind::BenchDecl) {
                continue;
            }
            let Some(t) = ast.tokens(n).find(|&t| {
                ast.token(t)
                    .is_some_and(|tok| tok.kind == TokenKind::Keyword(Keyword::Bench))
            }) else {
                continue;
            };
            let body = ast.span(n);
            o.retain(|d| {
                !(d.code == "test-type-forbidden"
                    && body.start <= d.span.start
                    && d.span.end <= body.end)
            });
            o.push(Diagnostic::error(
                "test-bench-misplaced",
                ast.token_span(t),
                "a bench belongs in a file under `spec/`, so that its budget is human-owned",
            ));
        }
    }
}

/// Whether any file of module `m` spells the word `word`: the module's
/// items are in scope in its shipped files too, so a local there clashes.
fn spelt(pkg: &Package, units: &[Unit], m: usize, word: &str) -> bool {
    units.iter().enumerate().any(|(unit, u)| {
        pkg.module_of.get(unit) == Some(&m)
            && u.file.text().match_indices(word).any(|(at, _)| {
                let text = u.file.text().as_bytes();
                let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
                let before = at.checked_sub(1).and_then(|b| text.get(b)).copied();
                let after = text.get(at + word.len()).copied();
                !before.is_some_and(ident) && !after.is_some_and(ident)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::called;

    #[test]
    fn a_chain_reports_only_its_head() {
        // 0 calls 1; nothing calls 0.
        assert_eq!(called(&[vec![1], vec![]], &[false, false]), [false, true]);
    }

    #[test]
    fn a_self_call_does_not_count() {
        assert_eq!(called(&[vec![0]], &[false]), [false]);
    }

    #[test]
    fn a_cycle_shares_one_fate() {
        let calls = [vec![1], vec![0]];
        assert_eq!(called(&calls, &[false, false]), [false, false]);
        assert_eq!(called(&calls, &[true, false]), [true, true]);
    }

    #[test]
    fn a_cycle_entered_from_an_uncalled_helper_is_called() {
        // 2 calls 0; 0 and 1 call each other; nothing calls 2.
        let calls = [vec![1], vec![0], vec![0]];
        assert_eq!(called(&calls, &[false; 3]), [true, true, false]);
    }

    #[test]
    fn a_long_chain_is_walked_without_recursion() {
        let n = 100_000;
        let calls: Vec<Vec<usize>> = (0..n)
            .map(|i| if i + 1 < n { vec![i + 1] } else { vec![] })
            .collect();
        let mut outside = vec![false; n];
        outside[0] = true;
        assert!(called(&calls, &outside).iter().all(|&c| c));
    }
}
