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
    /// What an interval diagnostic knew, needed and why (DOC-SPEC 12,
    /// design 633); `None` for every other diagnostic.
    pub interval: Option<Box<IntervalWhy>>,
}

/// An integer interval as a diagnostic shows it, each bound `None` where
/// it is its root type's own.
pub type Range = (Option<i128>, Option<i128>);

/// The three parts of an interval diagnostic (DOC-SPEC 12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntervalWhy {
    pub known: Vec<Known>,
    pub needed: Needed,
    pub because: Vec<Related>,
}

/// The interval the checker computed for one expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub expr: String,
    pub range: Range,
    /// The root type's name, which the text form shows for an unbounded
    /// range (`any Int`).
    pub root: String,
}

/// What the position requires, and what requires it (`by`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needed {
    pub what: Want,
    pub by: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Want {
    Range(Range),
    /// A condition, as written: `!= 0`, or a `requires` clause.
    Clause(String),
}

/// `r` in AGL range syntax: `0..=9`, `0..`, `..=9`, `..`.
pub fn range_syntax(r: Range) -> String {
    match r {
        (Some(a), Some(b)) => format!("{a}..={b}"),
        (Some(a), None) => format!("{a}.."),
        (None, Some(b)) => format!("..={b}"),
        (None, None) => "..".to_string(),
    }
}

/// `r` in words: `5`, `1 to 9`, `0 or more`, `at most 9`, or `any Int` for
/// root type `root`.
pub fn range_words(r: Range, root: &str) -> String {
    match r {
        (Some(a), Some(b)) if a == b => format!("{a}"),
        (Some(a), Some(b)) => format!("{a} to {b}"),
        (Some(a), None) => format!("{a} or more"),
        (None, Some(b)) => format!("at most {b}"),
        (None, None) => format!("any {root}"),
    }
}

impl Known {
    fn words(&self) -> String {
        range_words(self.range, &self.root)
    }
}

impl Needed {
    fn words(&self) -> String {
        let what = match &self.what {
            Want::Range(r) => range_words(*r, "value"),
            Want::Clause(c) => format!("`{c}`"),
        };
        format!("{what}, for {}", self.by)
    }
}

impl IntervalWhy {
    /// The JSON fields `known`, `needed` and `because`, added to `obj`.
    fn add_json(&self, file: &SourceFile, obj: &mut serde_json::Map<String, Value>) {
        let known: Vec<Value> = self
            .known
            .iter()
            .map(|k| json!({ "expr": k.expr, "range": range_syntax(k.range) }))
            .collect();
        let needed = match &self.needed.what {
            Want::Range(r) => json!({ "range": range_syntax(*r), "for": self.needed.by }),
            Want::Clause(c) => json!({ "clause": c, "for": self.needed.by }),
        };
        obj.insert("known".into(), Value::Array(known));
        obj.insert("needed".into(), needed);
        obj.insert("because".into(), related_json(file, &self.because));
    }

    /// The text lines, each indented under its label.
    fn render(&self, out: &mut String) {
        match self.known.as_slice() {
            [] => {}
            [k] => {
                let _ = writeln!(out, "  known:    {}", k.words());
            }
            all => {
                for (i, k) in all.iter().enumerate() {
                    let label = if i == 0 { "known:" } else { "" };
                    let _ = writeln!(out, "  {label:<9} `{}` is {}", k.expr, k.words());
                }
            }
        }
        let _ = writeln!(out, "  needed:   {}", self.needed.words());
        render_causes(&self.because, out);
    }
}

/// `because` lines: each cause's message, the first labelled.
pub fn render_causes(because: &[Related], out: &mut String) {
    for (i, r) in because.iter().enumerate() {
        let label = if i == 0 { "because:" } else { "" };
        let _ = writeln!(out, "  {label:<9} {}", r.message);
    }
}

/// `agl query interval`'s answer as one JSON object (design 633, IX-6):
/// the expression's `span` and text, its `known` interval (one entry, as
/// in a diagnostic) and `because`.
pub fn interval_json(file: &SourceFile, span: Span, known: &Known, because: &[Related]) -> Value {
    json!({
        "span": span_json(file, span),
        "expr": known.expr,
        "known": [{ "expr": known.expr, "range": range_syntax(known.range) }],
        "because": related_json(file, because),
    })
}

/// Spans and messages as JSON objects.
pub fn related_json(file: &SourceFile, rs: &[Related]) -> Value {
    Value::Array(
        rs.iter()
            .map(|r| json!({ "span": span_json(file, r.span), "message": r.message }))
            .collect(),
    )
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
            interval: None,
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

    pub fn to_json(&self, file: &SourceFile) -> Value {
        let mut v = self.json_core(file);
        if let (Some(why), Value::Object(obj)) = (&self.interval, &mut v) {
            why.add_json(file, obj);
        }
        v
    }

    fn json_core(&self, file: &SourceFile) -> Value {
        json!({
            "code": self.code,
            "severity": self.severity.as_str(),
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
            "{}:{}: {}[{}] {}\n",
            file.name(),
            range_text(file, self.span),
            self.severity.as_str(),
            self.code,
            self.message,
        );
        if let Some(why) = &self.interval {
            why.render(&mut out);
        }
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

pub fn span_json(file: &SourceFile, span: Span) -> Value {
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
