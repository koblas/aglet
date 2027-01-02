//! Record invariants under the interval rules (DOC-SPEC 12, "Type
//! invariants" rule 3; design 937): the clause is read as a `requires`
//! clause over the record's fields, a field the site does not write at its
//! type's interval. No interval is taken from an invariant (decision TI-1).

use super::why::shown;
use super::{ALL, Callee, Iv, Prover, Summary, Touch, clip, show};
use crate::types::infer::Walk;
use crate::types::infer::invariant::Site;
use crate::types::invariant::{Checks, Invariant, Proof, Record};
use agl_syntax::diag::{IntervalWhy, Known, Needed, Want};
use agl_syntax::{Diagnostic, Span, SyntaxKind};
use std::collections::HashMap;

impl Prover<'_, '_, '_> {
    /// Judges each record of `sites`, and reports into `out` each clause
    /// that is false for every value the fields can hold
    /// (`contract-invariant-violated`), once per record and site. A record
    /// the judge skips, as [`Prover::requires`] skips a call, is left out
    /// of the site's checks: another report is the root cause.
    pub(in crate::types::infer) fn invariants(
        &mut self,
        sites: Vec<Site>,
        out: &mut Vec<Diagnostic>,
    ) -> HashMap<u32, Checks> {
        let causes = self.causes(out);
        let mut summaries: HashMap<(usize, u32), Option<Summary>> = HashMap::new();
        let mut checks = HashMap::new();
        for site in sites {
            let mut records = Vec::new();
            for r in site.records {
                let Callee::Record(inv, how) = r.req.callee else {
                    continue;
                };
                if self.skips(&r.req, &causes) {
                    continue;
                }
                let summary = summaries
                    .entry((inv.unit, inv.decl))
                    .or_insert_with(|| self.w.record_summary(inv));
                let mut proof = Proof::Checked;
                if let Some(summary) = summary {
                    let judged = self.judge_clauses(&r.req, summary);
                    if judged.refuted.is_some() {
                        proof = Proof::False;
                        // The whole call, or the place assigned.
                        let span = match how {
                            Touch::Assigned => {
                                crate::types::invariant::site_span(&self.w.ast, site.node)
                            }
                            Touch::Made | Touch::Passed => self.w.ast.span(site.node),
                        };
                        out.push(self.violated(span, how, summary, &judged.args, &judged.nodes));
                    } else if judged.proved == [true] {
                        proof = Proof::Proved;
                    }
                }
                records.push(Record {
                    place: r.place,
                    ty: r.ty,
                    proof,
                });
            }
            if !records.is_empty() {
                checks.insert(
                    site.node,
                    Checks {
                        result: site.result,
                        records,
                    },
                );
            }
        }
        checks
    }

    /// The report at `span` for a clause that is false there, naming each
    /// field it reads with its interval, `args` by field, and where the
    /// site writes the field, `nodes`.
    fn violated(
        &mut self,
        span: Span,
        how: Touch,
        summary: &Summary,
        args: &[Option<Iv>],
        nodes: &[Option<u32>],
    ) -> Diagnostic {
        let this = match how {
            Touch::Made => "this value",
            Touch::Assigned => "this assignment",
            Touch::Passed => "this call",
        };
        let name = &summary.name;
        let (text, read) =
            (summary.clauses.first()).map_or(("", &[][..]), |(t, r, _)| (t.as_str(), r.as_slice()));
        let clause = clip(text, 80);
        let mut fields = Vec::new();
        let mut known = Vec::new();
        let mut because = Vec::new();
        for &i in read {
            let (Some((field, root)), Some(v)) =
                (summary.params.get(i), args.get(i).copied().flatten())
            else {
                continue;
            };
            let root = root.unwrap_or(ALL);
            fields.push(format!("`{field}` is {}", show(v, root)));
            let node = nodes.get(i).copied().flatten();
            let (expr, root_name) = match node {
                Some(n) => (self.quote(n), self.root_of(self.ty(n).cloned().as_ref()).1),
                None => (
                    field.clone(),
                    self.root_of(summary.declared.get(i).map(|(_, t)| t)).1,
                ),
            };
            known.push(Known {
                expr,
                range: shown(v, root),
                root: root_name,
            });
            if let Some(n) = node {
                because.extend(self.explain(n));
            }
        }
        let message = if fields.is_empty() {
            format!("`{clause}` of `{name}` is false for every value; fix the clause")
        } else {
            format!(
                "{this} makes `{clause}` of `{name}` false: {} here; guard it, or write values the clause allows",
                fields.join(" and ")
            )
        };
        let mut d = Diagnostic::error("contract-invariant-violated", span, message);
        let needed = text.strip_prefix("ensures ").unwrap_or(text);
        d.interval = Some(Box::new(IntervalWhy {
            known,
            needed: Needed {
                what: Want::Clause(clip(needed, 80)),
                by: format!("the `ensures` of `{name}`"),
            },
            because,
        }));
        d
    }
}

impl Walk<'_, '_> {
    /// The clause of `inv` over the fields of its record, in the order they
    /// are declared.
    fn record_summary(&self, inv: Invariant) -> Option<Summary> {
        let ast = self.env.ast(inv.unit)?;
        let module = self.env.module_of(inv.unit)?;
        let (ty, _) = self.env.decl_type(module, inv.unit, inv.decl);
        let fields = self.env.fields(&ty)?;
        let name = ast.text(ast.upper(inv.decl)?).to_string();
        debug_assert_eq!(ast.kind(inv.clause), Some(SyntaxKind::Clause));
        let params = fields.iter().map(|(n, t)| (n.clone(), t)).collect();
        let mut summary = self.read_clauses(ast, name, params, None, &[inv.clause]);
        summary.declared = (fields.iter())
            .map(|(_, t)| (self.declared_range(t), t.clone()))
            .collect();
        Some(summary)
    }
}
