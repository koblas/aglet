//! Which `ensures` clauses the interval rules prove (DOC-SPEC 12, "How a
//! contract is backed"; design 1092): the clause is read as a `requires`
//! clause is, over the parameters and `result`, and judged at every exit of
//! its function. A clause that is false at an exit is not reported.

use super::{Iv, Prover, Summary, decide};
use crate::types::Ty;
use crate::types::infer::Walk;
use agl_syntax::{Keyword, SyntaxKind, WalkEvent};
use std::collections::HashSet;

impl Prover<'_, '_, '_> {
    /// The `ensures` clauses of functions `fns` that hold wherever the
    /// function returns, whatever it was given, and that cannot trap
    /// ([`decide`]). None of a function that never returns (OD-2).
    pub(in crate::types::infer) fn ensures(&mut self, fns: &[u32]) -> HashSet<u32> {
        let mut out = HashSet::new();
        for &f in fns {
            self.ensures_of(f, &mut out);
        }
        out
    }

    fn ensures_of(&mut self, f: u32, out: &mut HashSet<u32>) {
        let w = self.w;
        let Some(body) = w.ast.node_of(f, SyntaxKind::Block) else {
            return;
        };
        let sig = (w.env).sig(w.unit, f, w.env.item_scope(w.unit, f).as_ref());
        let own = sig.receiver.iter().map(|(_, t)| ("self".to_string(), t));
        let params: Vec<(String, &Ty)> = own
            .chain(sig.params.iter().map(|p| (p.name.clone(), &p.ty)))
            .collect();
        // A parameter is worth its declared range at an exit: it may have
        // changed since any guard (OD-1). A bound with an error proves
        // nothing (decision IV-19b).
        let mut known: Vec<Option<Iv>> = Vec::with_capacity(params.len() + 1);
        for (_, t) in &params {
            known.push(if self.bad_chain(t) {
                None
            } else {
                w.declared_range(t)
            });
        }
        let clauses: Vec<u32> = (w.ast.nodes(f))
            .filter(|&c| is_ensures(w, c) && w.ast.nodes(c).next().is_some())
            .collect();
        let summary = w.read_clauses(w.ast, String::new(), params, Some(&sig.result), &clauses);
        let exits = self.exits(body, &sig.result);
        if exits.is_empty() {
            return;
        }
        let mut open: Vec<bool> = summary.clauses.iter().map(|_| true).collect();
        for result in exits {
            known.push(result);
            judge(&summary, &known, &mut open);
            known.pop();
        }
        out.extend((clauses.iter().zip(open)).filter_map(|(&c, held)| held.then_some(c)));
    }

    /// What a function with body `body` returns at each place it returns:
    /// `result`'s interval, `None` when it has none or one that proves
    /// nothing. Empty when it may never return.
    fn exits(&mut self, body: u32, result: &Ty) -> Vec<Option<Iv>> {
        let w = self.w;
        let range = if self.bad_chain(result) {
            None
        } else {
            w.declared_range(result)
        };
        let mut values = self.leaves(body);
        let mut out = Vec::new();
        // A body of no value returns at its end, unless that is not reached.
        if *result == Ty::Unit && !self.is_never(body) {
            out.push(None);
        }
        let mut lambda: Option<u32> = None;
        for ev in w.ast.tree().preorder_from(body) {
            match ev {
                WalkEvent::Enter(n) if lambda.is_none() => match self.kind(n) {
                    Some(SyntaxKind::Lambda) => lambda = Some(n),
                    Some(SyntaxKind::ReturnStmt) => match w.ast.nodes(n).next() {
                        Some(e) => values.extend(self.leaves(e)),
                        None => out.push(None),
                    },
                    _ => {}
                },
                WalkEvent::Leave(n) if lambda == Some(n) => lambda = None,
                _ => {}
            }
        }
        for v in values {
            // A value of unknown type may never come (`todo("…")`).
            if matches!(self.ty(v), None | Some(Ty::Unknown)) {
                return Vec::new();
            }
            let (iv, tainted) = self.ivt(v);
            out.push(match (iv, range) {
                (Some(iv), Some(range)) if !tainted => Some(iv.meet(range)),
                _ => None,
            });
        }
        out
    }
}

/// Clears `held` for each clause of `summary` not shown true when the
/// parameters and the result hold `known`. An empty interval is a
/// contradiction, and proves nothing (decision RQ-5).
fn judge(summary: &Summary, known: &[Option<Iv>], held: &mut [bool]) {
    for ((_, read, clause), held) in summary.clauses.iter().zip(held) {
        let empty =
            (read.iter()).any(|&i| known.get(i).copied().flatten().is_some_and(Iv::is_empty));
        *held &= !empty && decide(clause, known) == Some(true);
    }
}

/// Whether node `c` of the file is an `ensures` clause.
fn is_ensures(w: &Walk<'_, '_>, c: u32) -> bool {
    w.ast.kind(c) == Some(SyntaxKind::Clause) && w.ast.has_keyword(c, Keyword::Ensures)
}

impl Walk<'_, '_> {
    /// The functions and methods of the file with a body and an `ensures`
    /// clause, in source order.
    pub(in crate::types::infer) fn ensuring_fns(&self) -> Vec<u32> {
        let Some(root) = self.ast.tree().root() else {
            return Vec::new();
        };
        (self.ast.tree().preorder_from(root))
            .filter_map(|e| match e {
                WalkEvent::Enter(n) if self.ast.kind(n) == Some(SyntaxKind::FnDecl) => Some(n),
                _ => None,
            })
            .filter(|&f| {
                self.ast.node_of(f, SyntaxKind::Block).is_some()
                    && self.ast.nodes(f).any(|c| is_ensures(self, c))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    /// The text of each `ensures` clause of `src` that is still checked.
    fn checked(src: &str) -> Vec<String> {
        let (report, program) = crate::lower_package(crate::PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        assert!(report.is_clean(), "{:?}", report.files);
        (program.iter().flat_map(|p| &p.funcs))
            .filter_map(|f| f.contract.as_ref())
            .flat_map(|c| &c.ensures)
            .map(|c| c.text.clone())
            .collect()
    }

    #[test]
    fn every_exit_counts() {
        let src = "module app\n\npub fn f(n: Int) -> Int\n  ensures result >= 1\n  ensures result <= 5\n{\n  if n > 3 {\n    return 9\n  }\n  return 5\n}\n";
        assert_eq!(checked(src), ["ensures result <= 5"]);
    }

    /// A unit function may return at its end, or nowhere at all.
    #[test]
    fn a_unit_body_returns_at_its_end() {
        let src = "module app\n\npub fn f(n: Natural)\n  ensures n >= 0\n{\n  if n > 3 {\n    todo\n  }\n}\n\npub fn g(n: Natural)\n  ensures n + 0 >= 0\n{\n  let _ = n\n  todo\n}\n\npub fn h(n: Natural)\n  ensures n >= 0 - 2\n{\n  for {\n    let _ = n\n  }\n}\n\npub fn i(n: Natural)\n  ensures n >= 0 - 1\n{\n  todo(\"i\")\n}\n";
        assert_eq!(
            checked(src),
            [
                "ensures n + 0 >= 0",
                "ensures n >= 0 - 2",
                "ensures n >= 0 - 1"
            ]
        );
    }

    /// `result` is the value returned only where the program has no
    /// `result` of its own.
    #[test]
    fn a_constant_named_result_is_not_the_result() {
        let src = "module app\n\nlet result: Int = -4\n\npub fn f() -> Int\n  ensures result >= 0\n{ 1 }\n";
        assert_eq!(checked(src), ["ensures result >= 0"]);
    }
}
