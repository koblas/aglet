//! Which `for` loops do the same with their body in `update_all` (spec
//! section 13, "Changing every item in place"). `update_all` takes a function
//! literal, whose body cannot leave the loop or its function, change a name
//! of the code around it, or use what a literal may not capture.
//!
//! What rules a loop out is kept as an offset: it rules out each loop around
//! it that starts there or later. A `break` gives the start of the loop it
//! leaves, a name that of the node that binds it, and a `return` that of the
//! function literal it ends, or 0.
//!
//! A proof is one thing more. What a test shows about the element holds for
//! the loop's name and not for a `mut` parameter (design 612, VN-5), so a
//! loop that tests its element and proves something of a name is out.

use super::capture::root_node;
use super::{Walk, is_expr};
use agl_syntax::{Keyword, Punct, SyntaxKind, TokenKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// A `for` loop whose body the walk is in.
struct Open {
    stmt: u32,
    body: u32,
    /// The least offset that something in the body gave.
    from: u32,
    /// Whether the body holds a name in a value that needs a proof.
    proves: bool,
}

impl Walk<'_, '_> {
    /// The `ForStmt`s of the file whose body does not mean the same in
    /// `update_all`, or may not: a value whose type is not known counts. One
    /// walk of the file, whatever number of loops it has.
    pub(super) fn bound_bodies(&self) -> HashSet<u32> {
        let ast = &self.ast;
        let mut found = HashSet::new();
        let Some(root) = ast.tree().root() else {
            return found;
        };
        // Each loop whose body is still to come, by that body.
        let mut bodies: HashMap<u32, u32> = HashMap::new();
        // The names of a loop's pattern other than its element, which are no
        // `mut` parameter of the literal, each with where the loop starts.
        let mut keys: HashMap<u32, u32> = HashMap::new();
        // Each name of a loop's pattern, with its loop.
        let mut names: HashMap<u32, u32> = HashMap::new();
        // The loops whose body changes a name of the pattern, and those
        // whose body tests one.
        let mut changes: HashSet<u32> = HashSet::new();
        let mut tests: HashSet<u32> = HashSet::new();
        let proofs = self.proof_values();
        let (mut proof, mut test) = (0_usize, 0_usize);
        let mut open: Vec<Open> = Vec::new();
        let mut literals: Vec<u32> = Vec::new();
        for e in ast.tree().preorder_from(root) {
            let n = match e {
                WalkEvent::Enter(n) => n,
                WalkEvent::Leave(n) => {
                    if ast.kind(n) == Some(SyntaxKind::Lambda) {
                        literals.pop();
                    }
                    proof -= usize::from(proofs.contains(&n));
                    test -= usize::from(self.is_test(n));
                    if let Some(done) = open.pop_if(|o| o.body == n) {
                        let unproved = done.proves && tests.contains(&done.stmt);
                        if ast.span(done.stmt).start >= done.from || unproved {
                            found.insert(done.stmt);
                        }
                        if let Some(outer) = open.last_mut() {
                            // To change its element is to change what it walks,
                            // for the loops around it.
                            if changes.contains(&done.stmt) {
                                outer.from = outer.from.min(self.walked_at(done.stmt));
                            }
                            outer.from = outer.from.min(done.from);
                            outer.proves |= done.proves;
                        }
                    }
                    continue;
                }
                WalkEvent::Token(_) => continue,
            };
            if let Some(stmt) = bodies.remove(&n) {
                open.push(Open {
                    stmt,
                    body: n,
                    from: u32::MAX,
                    proves: false,
                });
            }
            proof += usize::from(proofs.contains(&n));
            test += usize::from(self.is_test(n));
            match ast.kind(n) {
                Some(SyntaxKind::Lambda) => literals.push(ast.span(n).start),
                Some(SyntaxKind::ForStmt) => {
                    let start = ast.span(n).start;
                    bodies.extend(ast.nodes(n).last().map(|b| (b, n)));
                    let pattern = ast.nodes(n).next();
                    names.extend(
                        (pattern
                            .into_iter()
                            .flat_map(|p| ast.tree().preorder_from(p)))
                        .filter_map(|e| match e {
                            WalkEvent::Enter(k) => Some((k, n)),
                            _ => None,
                        }),
                    );
                    let key = pattern.and_then(|p| ast.nodes(p).next());
                    keys.extend(
                        (key.into_iter().flat_map(|k| ast.tree().preorder_from(k))).filter_map(
                            |e| match e {
                                WalkEvent::Enter(k) => Some((k, start)),
                                _ => None,
                            },
                        ),
                    );
                }
                _ => {}
            }
            if let Some(last) = open.last_mut() {
                let inner = ast.span(last.stmt).start;
                let changed = self.changed_by(n);
                let element = |root: u32| names.get(&self.binder_of(root)?).copied();
                changes.extend(changed.and_then(element));
                if ast.kind(n) == Some(SyntaxKind::NameExpr) && self.binder_of(n).is_some() {
                    last.proves |= proof > 0;
                    tests.extend((test > 0).then(|| element(n)).flatten());
                }
                let from = self.bound_at(n, changed, inner, &literals, &keys);
                last.from = last.from.min(from.unwrap_or(u32::MAX));
            }
        }
        found
    }

    /// The values that a refined type or a division takes only with a proof.
    fn proof_values(&self) -> HashSet<u32> {
        (self.refine_sites.iter().map(|s| s.0))
            .chain((self.div_sites.iter()).filter_map(|&n| self.ast.nodes(n).nth(1)))
            .collect()
    }

    /// Whether `n` is what can show something about a name in it: an operator
    /// that compares, or what a `match` looks at.
    fn is_test(&self, n: u32) -> bool {
        let ast = &self.ast;
        match ast.kind(n) {
            Some(SyntaxKind::BinExpr) => ast.tokens(n).any(|t| {
                ast.token(t).is_some_and(|k| {
                    matches!(
                        k.kind,
                        TokenKind::Punct(
                            Punct::EqEq
                                | Punct::NotEq
                                | Punct::Lt
                                | Punct::Le
                                | Punct::Gt
                                | Punct::Ge
                        )
                    )
                })
            }),
            Some(SyntaxKind::MatchExpr) => true,
            _ => false,
        }
    }

    /// Where the collection that loop `stmt` walks is bound, or 0.
    fn walked_at(&self, stmt: u32) -> u32 {
        let place = (self.ast.nodes(stmt).nth(1))
            .map(|iter| self.std_receiver(iter).map_or(iter, |(place, ..)| place));
        place
            .and_then(|p| self.binder_of(root_node(self.ast, p)))
            .map_or(0, |b| self.ast.span(b).start)
    }

    /// The name at the root of the place that node `n` changes, if any.
    fn changed_by(&self, n: u32) -> Option<u32> {
        let ast = &self.ast;
        // A receiver is a part of its call, so it is met on its own.
        let place = match ast.kind(n)? {
            SyntaxKind::AssignStmt => ast.nodes(n).next(),
            SyntaxKind::Arg if ast.has_keyword(n, Keyword::Mut) => ast.nodes(n).next(),
            _ => self.mut_receivers.contains(&n).then_some(n),
        };
        place
            .map(|place| root_node(self.ast, place))
            .filter(|&root| ast.kind(root) == Some(SyntaxKind::NameExpr))
    }

    /// The offset that node `n` itself gives, if any that rules a loop out:
    /// the name it changes is `changed`, the innermost loop starts at `inner`,
    /// and the function literals around `n` at `literals`.
    fn bound_at(
        &self,
        n: u32,
        changed: Option<u32>,
        inner: u32,
        literals: &[u32],
        keys: &HashMap<u32, u32>,
    ) -> Option<u32> {
        let ast = &self.ast;
        let kind = ast.kind(n)?;
        let changed = changed.map(|root| match self.binder_of(root) {
            Some(b) => keys.get(&b).copied().unwrap_or(ast.span(b).start),
            None => 0,
        });
        let used = match kind {
            SyntaxKind::ReturnStmt | SyntaxKind::TryExpr => {
                Some(literals.last().copied().unwrap_or(0))
            }
            SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {
                let target = ast.parsed.loops.target(n);
                Some(target.map_or(0, |t| ast.span(t.node).start))
            }
            SyntaxKind::Error | SyntaxKind::ErrorExpr => Some(0),
            _ if is_expr(kind) && self.unknown_at(n) && !self.is_qualifier(n) => Some(0),
            SyntaxKind::NameExpr if ast.has_keyword(n, Keyword::SelfValue) => {
                (!self.may_capture(n)).then_some(0)
            }
            SyntaxKind::NameExpr => (self.binder_of(n))
                .map(|b| ast.span(b).start)
                .filter(|&at| at < inner && !self.may_capture(n)),
            _ => None,
        };
        changed.into_iter().chain(used).min()
    }

    /// The node that binds the local that `NameExpr` `n` names.
    fn binder_of(&self, n: u32) -> Option<u32> {
        self.origins().binder(*self.res.locals.get(&n)?)
    }
}
