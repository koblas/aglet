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

/// Applies `edits` to `src` and returns the result. Total: an edit whose
/// span is out of range, not on char boundaries, or overlaps one already
/// applied is skipped. Edits are applied from the end of the text backward,
/// so their spans all refer to `src`.
pub fn apply_edits(src: &str, edits: &[Edit]) -> String {
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse((e.span.start, e.span.end)));
    let mut out = src.to_string();
    // Start of the lowest edit applied so far; later edits must end before it.
    let mut limit = src.len();
    let mut last: Option<&Edit> = None;
    for e in sorted {
        // Two fixes may carry the same edit, as two renames that each add
        // one import; applied together, it is made once.
        if last == Some(e) {
            continue;
        }
        last = Some(e);
        let (start, end) = (e.span.start as usize, e.span.end as usize);
        if start > end || end > limit || !src.is_char_boundary(start) || !src.is_char_boundary(end)
        {
            continue;
        }
        out.replace_range(start..end, &e.replace);
        limit = start;
    }
    out
}

/// Applies several fixes, each one whole or not at all: a fix with an edit
/// that overlaps an edit of a fix applied before it is skipped. A fix of
/// two edits (design 015's receiver fix) is wrong when only half of it
/// lands.
pub fn apply_fixes(src: &str, fixes: &[&[Edit]]) -> String {
    let mut taken: Vec<(u32, u32)> = Vec::new();
    let mut edits: Vec<Edit> = Vec::new();
    for fix in fixes {
        let clash = fix.iter().any(|e| {
            taken.iter().any(|&(s, t)| {
                e.span.start < t && s < e.span.end || (e.span.start == s && e.span.end == t)
            })
        });
        if clash {
            continue;
        }
        for e in *fix {
            taken.push((e.span.start, e.span.end));
            edits.push(e.clone());
        }
    }
    apply_edits(src, &edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(start: usize, end: usize, replace: &str) -> Edit {
        Edit {
            span: Span::new(start, end),
            replace: replace.to_string(),
        }
    }

    #[test]
    fn apply_edits_in_any_order() {
        let got = apply_edits("abcdef", &[edit(0, 1, "X"), edit(4, 6, "")]);
        assert_eq!(got, "Xbcd");
    }

    #[test]
    fn apply_edits_makes_a_repeated_edit_once() {
        let got = apply_edits("ab", &[edit(1, 1, "X"), edit(0, 0, "Y"), edit(1, 1, "X")]);
        assert_eq!(got, "YaXb");
    }

    #[test]
    fn apply_fixes_skips_a_whole_fix_that_overlaps() {
        // `R.m(id(R.n(a)), a)`: the outer fix rewrites the callee and deletes
        // the receiver; the inner one sits inside that receiver.
        let src = "R.m(id(R.n(a)), a)";
        let outer = [edit(0, 3, "id(R.n(a)).m"), edit(4, 16, "")];
        let inner = [edit(7, 10, "a.n"), edit(11, 12, "")];
        assert_eq!(apply_fixes(src, &[&outer, &inner]), "id(R.n(a)).m(a)");
        assert_eq!(apply_fixes(src, &[&inner, &outer]), "R.m(id(a.n()), a)");
    }

    #[test]
    fn apply_edits_skips_bad_spans() {
        let got = apply_edits(
            "aé",
            &[
                edit(2, 3, "x"),
                edit(9, 10, "y"),
                edit(1, 3, "e"),
                edit(0, 2, "z"),
            ],
        );
        // (2, 3) splits `é`, (9, 10) is out of range, (0, 2) overlaps (1, 3).
        assert_eq!(got, "ae");
    }
}
