//! Diagnostics in the shape of spec section 14.
//!
//! Spans are byte ranges internally; [`Diagnostic::to_json`] and
//! [`Diagnostic::render`] turn them into 1-based lines and scalar columns.

use crate::codes;
use crate::span::{SourceFile, Span};
use serde_json::{Value, json};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Note,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Note => "note",
        }
    }
}

/// `safe` fixes cannot change the meaning of code that already compiled;
/// `review` fixes change behavior or guess intent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applicability {
    Safe,
    Review,
}

impl Applicability {
    pub fn as_str(self) -> &'static str {
        match self {
            Applicability::Safe => "safe",
            Applicability::Review => "review",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub span: Span,
    pub replace: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    pub applicability: Applicability,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Related {
    pub span: Span,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub span: Span,
    pub related: Vec<Related>,
    pub fixes: Vec<Fix>,
}

impl Diagnostic {
    pub fn error(code: &'static str, span: Span, message: impl Into<String>) -> Self {
        debug_assert!(codes::lookup(code).is_some(), "unregistered code {code}");
        Diagnostic {
            code,
            severity: Severity::Error,
            message: message.into(),
            span,
            related: Vec::new(),
            fixes: Vec::new(),
        }
    }

    pub fn with_fix(
        mut self,
        title: impl Into<String>,
        applicability: Applicability,
        edits: Vec<Edit>,
    ) -> Self {
        self.fixes.push(Fix {
            title: title.into(),
            applicability,
            edits,
        });
        self
    }

    /// A fix that replaces exactly this diagnostic's span.
    pub fn with_replacement(
        self,
        title: impl Into<String>,
        applicability: Applicability,
        replace: impl Into<String>,
    ) -> Self {
        let span = self.span;
        self.with_fix(
            title,
            applicability,
            vec![Edit {
                span,
                replace: replace.into(),
            }],
        )
    }

    pub fn rule(&self) -> &'static str {
        codes::lookup(self.code).map_or("unknown", |c| c.rule)
    }

    pub fn to_json(&self, file: &SourceFile) -> Value {
        json!({
            "code": self.code,
            "severity": self.severity.as_str(),
            "rule": self.rule(),
            "message": self.message,
            "span": span_json(file, self.span),
            "related": self.related.iter().map(|r| json!({
                "span": span_json(file, r.span),
                "message": r.message,
            })).collect::<Vec<_>>(),
            "fixes": self.fixes.iter().map(|f| json!({
                "title": f.title,
                "applicability": f.applicability.as_str(),
                "edits": f.edits.iter().map(|e| json!({
                    "span": span_json(file, e.span),
                    "replace": e.replace,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "docs": format!("agl explain {}", self.code),
        })
    }

    /// Text form. Carries the same fields as the JSON form.
    pub fn render(&self, file: &SourceFile) -> String {
        let mut out = format!(
            "{}:{}: {}[{}] {} ({})\n",
            file.name(),
            range_text(file, self.span),
            self.severity.as_str(),
            self.code,
            self.message,
            self.rule(),
        );
        for r in &self.related {
            let _ = writeln!(out, "  related {}: {}", range_text(file, r.span), r.message);
        }
        for f in &self.fixes {
            let _ = writeln!(out, "  fix ({}): {}", f.applicability.as_str(), f.title);
            for e in &f.edits {
                let _ = writeln!(out, "    {} -> {:?}", range_text(file, e.span), e.replace);
            }
        }
        let _ = writeln!(out, "  docs: agl explain {}", self.code);
        out
    }
}

/// `line:col-line:col`, both 1-based.
fn range_text(file: &SourceFile, span: Span) -> String {
    let a = file.line_col(span.start);
    let b = file.line_col(span.end);
    format!("{}:{}-{}:{}", a.line, a.col, b.line, b.col)
}

fn span_json(file: &SourceFile, span: Span) -> Value {
    json!({
        "file": file.name(),
        "start": file.line_col(span.start),
        "end": file.line_col(span.end),
    })
}

/// Sorts by position, then code, so output is the same on every run.
pub fn sort(diags: &mut [Diagnostic]) {
    diags.sort_by(|a, b| (a.span, a.code).cmp(&(b.span, b.code)));
}
