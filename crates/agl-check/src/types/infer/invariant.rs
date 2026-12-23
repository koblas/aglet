//! The sites of record invariants (DOC-SPEC 12, "Type invariants" rules 2
//! and 3; design 937): each place where a file makes or changes a value of
//! a record type that has one, found once the file is typed.
//!
//! A record is judged by its type as the function writes it: a place whose
//! type is a type parameter is judged by the caller that knows the type
//! (decision TI-6). A site with an error in it is not judged: the error is
//! the root cause.

use super::interval::{Callee, ReqSite, Touch};
use super::{How, Keyword, Reach, SyntaxKind, Ty, Walk, arg_label, is_expr, update};
use crate::types::invariant::{Invariant, Proof};
use agl_syntax::Span;
use agl_syntax::diag::Severity;

/// One site, and each record it checks in the order the checks run.
pub(super) struct Site {
    pub(super) node: u32,
    pub(super) result: Ty,
    pub(super) records: Vec<SiteRecord>,
}

/// One record a site makes or changes.
pub(super) struct SiteRecord {
    pub(super) place: Option<u32>,
    pub(super) ty: Ty,
    /// The site as the interval judge reads it.
    pub(super) req: ReqSite,
}

impl Walk<'_, '_> {
    /// Every site of the file, in node order.
    pub(super) fn invariant_sites(&self) -> Vec<Site> {
        let ast = self.ast;
        let len = u32::try_from(ast.tree().len()).unwrap_or(u32::MAX);
        let mut sites: Vec<Site> = (0..len)
            .filter_map(|n| match ast.kind(n)? {
                SyntaxKind::CallExpr => self.changing_call(n),
                SyntaxKind::AssignStmt => self.assign_site(n),
                _ => None,
            })
            .collect();
        if sites.is_empty() {
            return sites;
        }
        let mut errors: Vec<Span> = (self.out.iter())
            .filter(|d| d.severity == Severity::Error && !d.code.starts_with("format-"))
            .map(|d| d.span)
            .collect();
        errors.sort_unstable();
        sites.retain(|s| {
            let at = ast.span(s.node);
            let from = errors.partition_point(|e| e.start < at.start);
            !(errors.iter().skip(from))
                .take_while(|e| e.start <= at.end)
                .any(|e| e.end <= at.end)
        });
        sites
    }

    /// Records that a body reaches the clause of each record it makes or
    /// changes where the clause is not proved, and of each whose constructor
    /// it names as a value. A proved site runs nothing.
    pub(super) fn invariant_reach(&mut self) {
        let mut reached: Vec<(u32, Invariant, How)> = Vec::new();
        for (&n, checks) in &self.facts.invariants {
            let ran = checks.records.iter().filter(|r| r.proof == Proof::Checked);
            let invs = ran.filter_map(|r| self.env.invariant(&r.ty));
            reached.extend(invs.map(|i| (n, i, How::Checked)));
        }
        for (&n, owner) in &self.facts.ctors {
            if !self.called.contains(&n)
                && let Some(inv) = self.env.invariant(owner)
            {
                reached.push((n, inv, How::Taken));
                self.facts.ctor_values.insert(n);
            }
        }
        reached.sort_by_key(|(n, i, _)| (*n, i.unit, i.decl));
        for (n, inv, how) in reached {
            let (unit, decl) = (inv.unit, inv.decl);
            self.push_reach(self.ast.span(n), Reach::Record { unit, decl, how });
        }
    }

    fn changing_call(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        let callee = ast.nodes(n).next()?;
        let args: Vec<u32> = (ast.node_of(n, SyntaxKind::ArgList))
            .map(|l| ast.nodes(l).collect())
            .unwrap_or_default();
        let result = || Some(self.tab.settle(&self.resolved_ty_of(n)?));
        if self.facts.ctors.contains_key(&callee) {
            let ty = result()?;
            let inv = self.env.invariant(&ty)?;
            let fields = self.env.fields(&ty)?;
            let written = (args.iter())
                .filter(|&&a| !update::is_rest(&ast, a))
                .enumerate()
                .filter_map(|(i, &a)| {
                    let name = arg_label(&ast, a).or_else(|| Some(fields.get(i)?.0.clone()))?;
                    Some((name, ast.nodes(a).last()?))
                })
                .collect();
            let record = SiteRecord {
                place: None,
                ty: ty.clone(),
                req: req(n, inv, Touch::Made, written),
            };
            return Some(Site {
                node: n,
                result: ty,
                records: vec![record],
            });
        }
        let receiver = (self.facts.mut_receivers.contains(&callee))
            .then(|| ast.nodes(callee).next())
            .flatten();
        let passed = (args.iter())
            .filter(|&&a| ast.has_keyword(a, Keyword::Mut))
            .filter_map(|&a| ast.nodes(a).next());
        let mut records = Vec::new();
        for place in receiver.into_iter().chain(passed) {
            self.records_of(place, None, Touch::Passed, &mut records);
        }
        if records.is_empty() {
            return None;
        }
        let result = result()?;
        // A call that does not return leaves nothing to judge.
        (result != Ty::Never).then_some(Site {
            node: n,
            result,
            records,
        })
    }

    fn assign_site(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        let mut kids = ast.nodes(n).filter(|&c| ast.kind(c).is_some_and(is_expr));
        let (mut place, value) = (kids.next()?, kids.next()?);
        while ast.kind(place) == Some(SyntaxKind::ParenExpr) {
            place = ast.nodes(place).next()?;
        }
        if ast.kind(place) != Some(SyntaxKind::FieldExpr) {
            return None;
        }
        let field = ast.text(ast.lower(place)?).to_string();
        let base = ast.nodes(place).next()?;
        let mut records = Vec::new();
        self.records_of(base, Some((field, value)), Touch::Assigned, &mut records);
        (!records.is_empty()).then_some(Site {
            node: n,
            result: Ty::Unit,
            records,
        })
    }

    /// Adds each record with an invariant on the path from place `at` to its
    /// root, `at` first. `written` is the field of `at` itself that the site
    /// just gave a value.
    fn records_of(
        &self,
        at: u32,
        mut written: Option<(String, u32)>,
        how: Touch,
        out: &mut Vec<SiteRecord>,
    ) {
        let ast = self.ast;
        let mut cur = Some(at);
        while let Some(p) = cur {
            cur = match ast.kind(p) {
                Some(SyntaxKind::ParenExpr) => {
                    cur = ast.nodes(p).next();
                    continue;
                }
                Some(SyntaxKind::FieldExpr) => ast.nodes(p).next(),
                _ => None,
            };
            let args: Vec<_> = written.take().into_iter().collect();
            let Some(ty) = self.lin.place_tys.get(&p).map(|t| self.tab.settle(t)) else {
                continue;
            };
            if let Some(inv) = self.env.invariant(&ty) {
                out.push(SiteRecord {
                    place: Some(p),
                    ty,
                    req: req(p, inv, how, args),
                });
            }
        }
    }
}

/// The judge's view of a record at node `call`: a callee whose parameters
/// are the record's fields, `args` those the site writes.
fn req(call: u32, inv: Invariant, how: Touch, args: Vec<(String, u32)>) -> ReqSite {
    ReqSite {
        call,
        at: call,
        callee: Callee::Record(inv, how),
        args,
    }
}
