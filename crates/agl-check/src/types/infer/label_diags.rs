//! The argument-label experiment's call diagnostics (design 672): with
//! `[bootstrap.experiment] labels` set, a call whose labels do not fit its
//! callee gets one diagnostic per offending argument instead of one
//! `call-arguments-mismatch`, each with its own fix.

use super::{Callee, Walk};
use agl_syntax::diag::Edit;
use agl_syntax::{Applicability, Diagnostic, Span, TokenKind};

/// An argument's written label.
struct Label {
    name: String,
    /// The label token.
    at: Span,
    /// Where the argument's expression starts, when only line breaks lie
    /// between the label, its colon and the expression: then a fix may
    /// rewrite the label without losing a comment.
    expr_start: Option<u32>,
}

impl Walk<'_, '_> {
    /// The label diagnostics of a call whose shape does not fit `callee`,
    /// or none when the experiment is off, the callee is a constructor or
    /// a function value (both outside the rule), or the count is wrong
    /// (`call-arguments-mismatch` alone). A call that reorders its
    /// arguments or writes a label twice has that one root cause: one
    /// `call-label-mismatch`, at the first such label, and nothing else.
    pub(super) fn label_diagnostics(
        &self,
        callee_node: u32,
        through_value: bool,
        callee: &Callee,
        args: &[u32],
    ) -> Vec<Diagnostic> {
        if self.env.labels.is_none()
            || through_value
            || self.lin.ctor_callees.contains(&callee_node)
            || callee.params.iter().any(|p| p.name.is_empty())
            || args.len() != callee.params.len()
        {
            return Vec::new();
        }
        let labels: Vec<Option<Label>> = args.iter().map(|&a| self.written_label(a)).collect();
        if let Some(d) = misordered(callee, &labels) {
            return vec![d];
        }
        let mut out = Vec::new();
        for ((&a, p), l) in args.iter().zip(&callee.params).zip(labels) {
            let Some(l) = l else {
                if p.labeled {
                    let at = self.ast.span(a);
                    let d = Diagnostic::error(
                        "call-label-missing",
                        at,
                        format!("this argument is labeled: write `{}: `", p.name),
                    )
                    .with_fix(
                        format!("insert `{}: `", p.name),
                        Applicability::Safe,
                        vec![Edit {
                            span: Span {
                                start: at.start,
                                end: at.start,
                            },
                            replace: format!("{}: ", p.name),
                        }],
                    );
                    out.push(d);
                }
                continue;
            };
            if l.name == p.name && p.labeled {
                continue;
            }
            if p.labeled {
                let mut d = Diagnostic::error(
                    "call-label-unknown",
                    l.at,
                    format!(
                        "`{}` has no parameter `{}`: this argument is `{}`",
                        callee.name, l.name, p.name
                    ),
                );
                if l.expr_start.is_some() {
                    d = d.with_fix(
                        format!("rename the label to `{}`", p.name),
                        Applicability::Safe,
                        vec![Edit {
                            span: l.at,
                            replace: p.name.clone(),
                        }],
                    );
                }
                out.push(d);
            } else {
                let mut d = Diagnostic::error(
                    "call-label-forbidden",
                    l.at,
                    format!("this argument is positional: remove the label `{}`", l.name),
                );
                if let Some(end) = l.expr_start {
                    d = d.with_fix(
                        "remove the label",
                        Applicability::Safe,
                        vec![Edit {
                            span: Span {
                                start: l.at.start,
                                end,
                            },
                            replace: String::new(),
                        }],
                    );
                }
                out.push(d);
            }
        }
        out
    }

    /// The label argument `a` is written with, if any.
    fn written_label(&self, a: u32) -> Option<Label> {
        let ast = &self.ast;
        let label = ast.arg_label(a)?;
        // The raw token stream holds the comments `tokens` skips; the
        // label's colon is the first token past it that is neither.
        let mut commented = false;
        let mut colon = false;
        let mut expr_start = None;
        for t in label + 1.. {
            let Some(tok) = ast.token(t) else {
                break;
            };
            match tok.kind {
                TokenKind::Comment | TokenKind::DocComment => commented = true,
                TokenKind::Newline => {}
                _ if !colon => colon = true,
                _ => {
                    expr_start = Some(tok.span.start);
                    break;
                }
            }
        }
        Some(Label {
            name: ast.text(label).to_string(),
            at: ast.token_span(label),
            expr_start: expr_start.filter(|_| !commented),
        })
    }
}

/// The one `call-label-mismatch` of a call whose written labels reorder its
/// arguments or repeat a label, at the first label that does: any other
/// label diagnostic, and any fix, would rewrite the call toward a shape
/// nobody wrote (`f(c: 1, a: 2)` renamed to `f(a: 1, a: 2)`).
fn misordered(callee: &Callee, labels: &[Option<Label>]) -> Option<Diagnostic> {
    let mut seen: Vec<&str> = Vec::new();
    for (l, p) in labels.iter().zip(&callee.params) {
        let Some(l) = l else {
            continue;
        };
        if seen.contains(&l.name.as_str()) {
            return Some(Diagnostic::error(
                "call-label-mismatch",
                l.at,
                format!(
                    "the label `{}` is written twice: each parameter of `{}` takes one argument",
                    l.name, callee.name
                ),
            ));
        }
        if l.name != p.name && callee.params.iter().any(|q| q.name == l.name) {
            return Some(Diagnostic::error(
                "call-label-mismatch",
                l.at,
                format!(
                    "`{}` is not the parameter at this position, `{}` is: give the arguments in the order `{}` declares them",
                    l.name, p.name, callee.name
                ),
            ));
        }
        seen.push(&l.name);
    }
    None
}
