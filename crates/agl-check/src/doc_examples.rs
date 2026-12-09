//! Doc-comment examples (DOC-SPEC 2, the doc comment row; DOC-SPEC 12,
//! "Tests"; designs `037-doc-examples-and-forall.md` and
//! `428-doc-example-formatting.md`). What an example is comes from
//! [`agl_syntax::doc_examples`], shared with the formatter. Each is checked
//! as the body of a test function with `t: Test` in scope, and runs under
//! `agl test`.
//!
//! Each source file with examples gets a synthetic unit beside it: the same
//! path and module, a test file of the original's kind (else a unit test
//! file), whose text keeps the original's `module` and `import` lines and
//! each example line at its own line and column, every other line blank.
//! Its diagnostics on example lines are mapped back onto the original's
//! text and reported there; the rest repeat the original's and are dropped.

use crate::Unit;
use crate::modules::FileKind;
use crate::syntax::Ast;
use agl_syntax::diag::Edit;
use agl_syntax::doc_examples::{
    self, doc_groups, doc_lines, example_body, example_parses, fences, line_starts,
};
use agl_syntax::tree::WalkEvent;
use agl_syntax::{Diagnostic, Severity, SourceFile, Span, SyntaxKind, parse_file, parse_stmts};
use std::collections::{HashMap, HashSet};

/// What a synthetic unit holds the examples of.
#[derive(Debug)]
pub(crate) struct Synthetic {
    /// The unit whose examples these are.
    pub(crate) original: usize,
    pub(crate) kind: FileKind,
    /// The original is a shipped file: the examples see only what it sees
    /// (E0801 for its module's test-file items).
    pub(crate) from_shipped: bool,
    /// Each wrapper function's name, and what the runner prints for it
    /// after the module path (`double.example_1`).
    pub(crate) names: HashMap<String, String>,
    examples: Vec<Example>,
}

/// One example found in a doc comment.
#[derive(Clone, Debug)]
struct Example {
    /// The line (from 0) of the opening fence, which the wrapper's header
    /// takes.
    open: usize,
    /// The line the wrapper's `}` takes: the closing fence's, or the line
    /// after the comment for a fence left open.
    close: usize,
    /// Each body line, and the byte where its text starts, as
    /// [`example_body`] reads them: the formatter reads the same text.
    body: Vec<(usize, usize)>,
    /// The column every body line's text takes in the synthetic unit, so
    /// that its body is that text, each line shifted alike.
    col: usize,
    /// The documented declaration, in the original.
    item: Span,
    /// The runner's name for it after the module path.
    name: String,
}

/// The name of declaration `n` for a test name: `double`, `Pair`, or a
/// member's `Pair.total`, with `parent` each node's parent.
fn item_name(ast: &Ast<'_>, parent: &[u32], n: u32) -> String {
    let text = |t: Option<u32>| t.map(|t| ast.text(t).to_string());
    let own_name = |m: u32| match ast.kind(m) {
        Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl | SyntaxKind::Variant) => {
            text(ast.upper(m))
        }
        Some(SyntaxKind::ImplDecl) => {
            let ty = ast
                .nodes(m)
                .filter(|&p| ast.kind(p) == Some(SyntaxKind::PathType))
                .last();
            text(ty.and_then(|p| ast.upper(p)))
        }
        _ => text(ast.lower(m).or_else(|| ast.upper(m))),
    };
    let own = own_name(n).unwrap_or_else(|| "item".into());
    let mut at = parent.get(n as usize).copied();
    let owner = std::iter::from_fn(|| {
        let m = at?;
        at = parent.get(m as usize).copied();
        Some(m)
    })
    .find(|&m| {
        matches!(
            ast.kind(m),
            Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl | SyntaxKind::ImplDecl)
        )
    });
    match owner.and_then(own_name) {
        Some(o) => format!("{o}.{own}"),
        None => own,
    }
}

/// Each node's parent; the root's is out of range.
fn parents(ast: &Ast<'_>) -> Vec<u32> {
    let mut parent = vec![u32::MAX; ast.tree().len()];
    let mut stack: Vec<u32> = Vec::new();
    for ev in ast.tree().preorder() {
        match ev {
            WalkEvent::Enter(n) => {
                if let (Some(&p), Some(slot)) = (stack.last(), parent.get_mut(n as usize)) {
                    *slot = p;
                }
                stack.push(n);
            }
            WalkEvent::Leave(_) => {
                stack.pop();
            }
            WalkEvent::Token(_) => {}
        }
    }
    parent
}

/// Every example of a parsed file, in source order.
fn examples_of(ast: &Ast<'_>, starts: &[usize]) -> Vec<Example> {
    let groups = doc_groups(ast.parsed);
    if groups.is_empty() {
        return Vec::new();
    }
    let parent = parents(ast);
    let originals: Vec<&str> = ast.src.split('\n').collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for (n, toks) in groups {
        let lines = doc_lines(ast.src, ast.parsed, starts, &toks);
        let fenced = fences(&lines);
        if fenced.is_empty() {
            continue;
        }
        let name = item_name(ast, &parent, n);
        let last = lines.last().map_or(0, |l| l.line);
        for (open, close, body) in fenced {
            let k = count.entry(name.clone()).or_insert(0);
            *k += 1;
            // A run with a block comment inside is left as written by the
            // formatter; its doc lines alone are its body.
            let body = example_body(&originals, open, close, &body).map_or(body, |(_, b)| b);
            let col = originals
                .get(open)
                .and_then(|l| l.find("///"))
                .map_or(4, |i| i + 4);
            out.push(Example {
                open,
                close: close.unwrap_or(last + 1),
                body,
                col,
                item: declaration(ast, n),
                name: format!("{name}.example_{k}"),
            });
        }
    }
    out
}

/// The span of declaration `n` whose errors silence its examples: a
/// function's up to its body, any other declaration whole.
fn declaration(ast: &Ast<'_>, n: u32) -> Span {
    let whole = ast.span(n);
    match (ast.kind(n), ast.node_of(n, SyntaxKind::Block)) {
        (Some(SyntaxKind::FnDecl), Some(body)) => Span {
            start: whole.start,
            end: ast.span(body).start.max(whole.start),
        },
        _ => whole,
    }
}

/// The text of a synthetic unit over the lines `originals` holding
/// `examples`: the `module` and `import` lines (`kept`), each example's
/// body lines at their own line, their text at the example's column, and,
/// when `wrap`, its opening fence line made the header of its wrapper and
/// its closing line a `}`; every other line empty.
fn synthetic_text(
    originals: &[&str],
    kept: &HashSet<usize>,
    examples: &[(&Example, String)],
    wrap: bool,
) -> String {
    let mut lines: Vec<String> = originals
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if kept.contains(&i) {
                l.to_string()
            } else {
                String::new()
            }
        })
        .collect();
    for (e, wrapper) in examples {
        if wrap && let Some(l) = lines.get_mut(e.open) {
            *l = format!("fn {wrapper}(t: Test) {{");
        }
        for &(line, at) in &e.body {
            if let (Some(l), Some(src)) = (lines.get_mut(line), originals.get(line)) {
                let text = src.get(at..).unwrap_or_default();
                *l = if text.is_empty() {
                    String::new()
                } else {
                    format!("{}{text}", " ".repeat(e.col))
                };
            }
        }
        while lines.len() <= e.close {
            lines.push(String::new());
        }
        if wrap && let Some(l) = lines.get_mut(e.close) {
            *l = "}".into();
        }
    }
    lines.join("\n")
}

/// Whether `parsed`, the parse of synthetic text `text`, holds exactly the
/// wrappers of `examples`, each from its opening line to its closing one:
/// the shared rule of [`agl_syntax::doc_examples::shaped`].
fn shaped(parsed: &agl_syntax::Parsed, text: &str, examples: &[(&Example, String)]) -> bool {
    let wrappers: Vec<(&str, usize, usize)> = examples
        .iter()
        .map(|(e, wrapper)| (wrapper.as_str(), e.open, e.close))
        .collect();
    doc_examples::shaped(parsed, text, &wrappers)
}

/// The numbers `n` of the `test_<n>_example` names `texts` already hold.
fn taken_numbers(texts: &[&str]) -> HashSet<usize> {
    let mut taken = HashSet::new();
    for t in texts {
        for (at, _) in t.match_indices("test_") {
            let rest = t.get(at + 5..).unwrap_or_default();
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            if rest
                .get(digits..)
                .is_some_and(|r| r.starts_with("_example"))
                && let Some(n) = rest.get(..digits).and_then(|d| d.parse().ok())
            {
                taken.insert(n);
            }
        }
    }
    taken
}

/// The lines (from 0) of `ast`'s `module` and `import` declarations.
fn header_lines(ast: &Ast<'_>, starts: &[usize]) -> HashSet<usize> {
    let line_of = |off: u32| {
        starts
            .partition_point(|&s| s <= off as usize)
            .saturating_sub(1)
    };
    let mut kept = HashSet::new();
    let Some(root) = ast.tree().root() else {
        return kept;
    };
    for n in ast.nodes(root) {
        if matches!(
            ast.kind(n),
            Some(SyntaxKind::ModuleDecl | SyntaxKind::ImportDecl)
        ) {
            let s = ast.span(n);
            kept.extend(line_of(s.start)..=line_of(s.end.saturating_sub(1).max(s.start)));
        }
    }
    kept
}

/// The identifiers in `text`.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
}

/// Adds a synthetic unit after each parsed unit with examples. Returns
/// the units, and the parse errors of examples, by original unit: such an
/// example is left out of its wrapper, so it cannot swallow the next.
pub(crate) fn add(units: Vec<Unit>) -> (Vec<Unit>, Vec<(usize, Diagnostic)>) {
    // Wrapper names are `test_<n>_example`, `n` counted over the package and
    // skipping any that a file already mentions.
    let taken = taken_numbers(&units.iter().map(|u| u.file.text()).collect::<Vec<_>>());
    let mut next = 0usize;
    let mut fresh = || loop {
        next += 1;
        if !taken.contains(&next) {
            return format!("test_{next}_example");
        }
    };
    let mut out = Vec::with_capacity(units.len());
    let mut broken = Vec::new();
    for mut u in units {
        let me = out.len();
        let mut unparsed = Vec::new();
        let synthetic = u.ast().and_then(|ast| {
            if !ast.parsed.diagnostics.is_empty() {
                return None;
            }
            let text = u.file.text();
            let originals: Vec<&str> = text.split('\n').collect();
            let starts = line_starts(text);
            let found = examples_of(&ast, &starts);
            if found.is_empty() {
                return None;
            }
            let kept = header_lines(&ast, &starts);
            let named: Vec<(&Example, String)> = found.iter().map(|e| (e, fresh())).collect();
            // Usually every example parses: one parse checks them all.
            let all = synthetic_text(&originals, &kept, &named, true);
            let parsed = parse_file(&all);
            let (all, parsed, clean) = if parsed.diagnostics.is_empty()
                && shaped(&parsed, &all, &named)
            {
                (all, parsed, named)
            } else {
                // Otherwise each example's body is parsed alone, as the
                // statements of a block, so a stray `}` or an unclosed `{`
                // is reported in it and it cannot close its wrapper or
                // swallow the next.
                let mut clean = Vec::new();
                for (e, wrapper) in named {
                    let one = [(e, wrapper)];
                    let body = synthetic_text(&originals, &HashSet::new(), &one, false);
                    if example_parses(&body) {
                        let [named] = one;
                        clean.push(named);
                        continue;
                    }
                    let mut diags = parse_stmts(&body).diagnostics;
                    let mut lines = Lines::new(&body, text, [e]);
                    if diags.is_empty() {
                        let alone = synthetic_text(&originals, &kept, &one, true);
                        diags = parse_file(&alone).diagnostics;
                        lines = Lines::new(&alone, text, [e]);
                    }
                    // The first error is the root cause: once a stray
                    // `}` or a bad token is met, the rest cascade.
                    agl_syntax::diag::sort(&mut diags);
                    broken.extend(
                        diags
                            .into_iter()
                            .take(1)
                            .map(|d| (me, lines.remap(d, e.open, e.open, e.close))),
                    );
                    for &(line, at) in &e.body {
                        let src = originals.get(line).copied().unwrap_or_default();
                        unparsed.extend(words(src.get(at..).unwrap_or_default()).map(String::from));
                    }
                }
                if clean.is_empty() {
                    return None;
                }
                let all = synthetic_text(&originals, &kept, &clean, true);
                let parsed = parse_file(&all);
                if !parsed.diagnostics.is_empty() || !shaped(&parsed, &all, &clean) {
                    // Each example parsed alone; together they must too.
                    let lines = Lines::new(&all, text, clean.iter().map(|(e, _)| *e));
                    let (first, last) = clean.iter().fold((usize::MAX, 0), |(a, b), (e, _)| {
                        (a.min(e.open), b.max(e.close))
                    });
                    for d in parsed.diagnostics {
                        broken.push((me, lines.remap(d, first, first, last)));
                    }
                    return None;
                }
                (all, parsed, clean)
            };
            let shipped = FileKind::of(u.file.name()) == FileKind::Shipped;
            let kind = match FileKind::of(u.file.name()) {
                FileKind::Shipped => FileKind::UnitTest,
                k => k,
            };
            Some(Unit {
                file: SourceFile::new(u.file.name(), all),
                parsed: Some(parsed),
                diagnostics: Vec::new(),
                package: u.package,
                synthetic: Some(Synthetic {
                    original: me,
                    kind,
                    from_shipped: shipped,
                    names: clean
                        .iter()
                        .map(|(e, w)| (w.clone(), e.name.clone()))
                        .collect(),
                    examples: clean.into_iter().map(|(e, _)| e.clone()).collect(),
                }),
                example_words: Vec::new(),
            })
        });
        u.example_words = unparsed;
        out.push(u);
        if let Some(s) = synthetic {
            out.push(s);
        }
    }
    (out, broken)
}

/// Counts each import a synthetic unit's examples use, or an example that
/// did not parse names, as a use of its original's import, so E0162 fires
/// only for an import nothing uses. The synthetic unit's import lines are
/// the original's, in order.
pub(crate) fn share_imports(units: &[Unit], imports: &mut [crate::imports::FileImports]) {
    for (i, u) in units.iter().enumerate() {
        if let Some(s) = &u.synthetic {
            let used: Vec<bool> = imports
                .get(i)
                .map(|fi| fi.list.iter().map(|imp| imp.used).collect())
                .unwrap_or_default();
            if let Some(orig) = imports.get_mut(s.original) {
                for (imp, used) in orig.list.iter_mut().zip(used) {
                    imp.used |= used;
                }
            }
        }
        if !u.example_words.is_empty()
            && let Some(fi) = imports.get_mut(i)
        {
            for imp in &mut fi.list {
                if u.example_words.contains(&imp.name) {
                    imp.used = true;
                }
            }
        }
    }
}

/// Takes the synthetic units out of `units` (and their slots out of
/// `rewrites`), reporting the diagnostics of their example lines on their
/// originals, mapped onto the original text, with `broken`, the examples'
/// parse errors; their typed rewrites (design 050) join the originals'
/// likewise. An example of a declaration that has its own errors reports
/// nothing and rewrites nothing: those errors are the root cause.
pub(crate) fn fold(
    units: Vec<Unit>,
    mut rewrites: Vec<Vec<Vec<Edit>>>,
    broken: Vec<(usize, Diagnostic)>,
) -> (Vec<Unit>, Vec<Vec<Vec<Edit>>>) {
    let mut moved: Vec<(usize, Diagnostic)> = Vec::new();
    let mut moved_rewrites: Vec<(usize, Vec<Edit>)> = Vec::new();
    for (i, u) in units.iter().enumerate() {
        let Some(s) = &u.synthetic else { continue };
        let Some(orig) = units.get(s.original) else {
            continue;
        };
        let lines = Lines::new(u.file.text(), orig.file.text(), &s.examples);
        // The example on synthetic offset `off`, unless its declaration
        // has errors of its own.
        let checked = |off: u32| {
            let line = lines.synth_line(off);
            let e = s
                .examples
                .iter()
                .find(|e| e.open <= line && line <= e.close)?;
            let faulty = orig.diagnostics.iter().any(|o| {
                o.severity == Severity::Error
                    && !agl_syntax::codes::is_format(o.code)
                    && e.item.start <= o.span.start
                    && o.span.end <= e.item.end
            });
            (!faulty).then_some(e)
        };
        for d in &u.diagnostics {
            if let Some(e) = checked(d.span.start) {
                moved.push((s.original, lines.remap(d.clone(), e.open, e.open, e.close)));
            }
        }
        for r in rewrites.get_mut(i).map(std::mem::take).unwrap_or_default() {
            let Some(e) = r.first().and_then(|first| checked(first.span.start)) else {
                continue;
            };
            let mapped = r
                .into_iter()
                .map(|mut edit| {
                    edit.span = lines.span(edit.span, e.open, e.open, e.close);
                    edit
                })
                .collect();
            moved_rewrites.push((s.original, mapped));
        }
    }
    moved.extend(broken);
    let mut kept_units = Vec::with_capacity(units.len());
    let mut kept_rewrites = Vec::with_capacity(units.len());
    // Originals come before their synthetic units, so indexes below `i`
    // are final when unit `i` is kept.
    let mut new_index = vec![usize::MAX; units.len()];
    for (i, (u, r)) in units.into_iter().zip(rewrites).enumerate() {
        if u.synthetic.is_some() {
            continue;
        }
        if let Some(slot) = new_index.get_mut(i) {
            *slot = kept_units.len();
        }
        kept_units.push(u);
        kept_rewrites.push(r);
    }
    for (orig, d) in moved {
        if let Some(u) = new_index.get(orig).and_then(|&k| kept_units.get_mut(k)) {
            u.diagnostics.push(d);
        }
    }
    for (orig, r) in moved_rewrites {
        if let Some(slot) = new_index.get(orig).and_then(|&k| kept_rewrites.get_mut(k)) {
            slot.push(r);
        }
    }
    (kept_units, kept_rewrites)
}

/// The line starts of a synthetic text and of its original, which agree
/// line for line, and column for column on example lines.
struct Lines {
    synth: Vec<usize>,
    orig: Vec<usize>,
    orig_len: usize,
    /// On each body line of an example: the column its text takes in the
    /// synthetic text, and the byte it starts at in the original's line.
    shift: Vec<Option<(usize, usize)>>,
}

impl Lines {
    fn new<'e>(synth: &str, orig: &str, examples: impl IntoIterator<Item = &'e Example>) -> Lines {
        let synth = line_starts(synth);
        let mut shift = vec![None; synth.len()];
        for e in examples {
            for &(line, at) in &e.body {
                if let Some(s) = shift.get_mut(line) {
                    *s = Some((e.col, at));
                }
            }
        }
        Lines {
            synth,
            orig: line_starts(orig),
            orig_len: orig.len(),
            shift,
        }
    }

    fn synth_line(&self, off: u32) -> usize {
        self.synth
            .partition_point(|&s| s <= off as usize)
            .saturating_sub(1)
    }

    /// Offset `off` of the synthetic text in the original, its line kept
    /// within `low..=high`: on the header line `header`, or outside the
    /// range, the start of that line.
    fn offset(&self, off: u32, header: usize, low: usize, high: usize) -> u32 {
        let line = self.synth_line(off);
        let clamped = line.clamp(low, high.max(low));
        let start = self.orig.get(clamped).copied().unwrap_or(self.orig_len);
        let end = self
            .orig
            .get(clamped + 1)
            .map_or(self.orig_len, |&n| n.saturating_sub(1));
        let at = if clamped != line || line == header {
            start
        } else {
            let col = (off as usize).saturating_sub(self.synth.get(line).copied().unwrap_or(0));
            let col = match self.shift.get(line).copied().flatten() {
                Some((synth_col, orig_at)) => orig_at + col.saturating_sub(synth_col),
                None => col,
            };
            (start + col).min(end)
        };
        u32::try_from(at).unwrap_or(u32::MAX)
    }

    fn span(&self, s: Span, header: usize, low: usize, high: usize) -> Span {
        let start = self.offset(s.start, header, low, high);
        let end = self.offset(s.end, header, low, high).max(start);
        Span { start, end }
    }

    /// `d` with every span mapped onto the original.
    fn remap(&self, mut d: Diagnostic, header: usize, low: usize, high: usize) -> Diagnostic {
        d.span = self.span(d.span, header, low, high);
        for r in &mut d.related {
            r.span = self.span(r.span, header, low, high);
        }
        for r in d.interval.iter_mut().flat_map(|w| &mut w.because) {
            r.span = self.span(r.span, header, low, high);
        }
        for f in &mut d.fixes {
            for e in &mut f.edits {
                e.span = self.span(e.span, header, low, high);
            }
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_lines_keep_their_columns() {
        let text = "module app\n\n/// ```\n/// let x = 1\n/// ```\nfn f() {}\n";
        let e = Example {
            open: 2,
            close: 4,
            body: vec![(3, 4)],
            col: 4,
            item: Span::default(),
            name: "f.example_1".into(),
        };
        let kept: HashSet<usize> = [0].into_iter().collect();
        let lines: Vec<&str> = text.split('\n').collect();
        let named = [(&e, "test_1_example".to_string())];
        let got = synthetic_text(&lines, &kept, &named, true);
        let parsed = parse_file(&got);
        assert!(parsed.diagnostics.is_empty());
        assert!(shaped(&parsed, &got, &named));
        assert_eq!(
            got,
            "module app\n\nfn test_1_example(t: Test) {\n    let x = 1\n}\n\n"
        );
        // `x` is at the same byte of its line in both texts.
        let lines = Lines::new(&got, text, [&e]);
        let x = u32::try_from(got.find("x =").unwrap()).unwrap();
        let want = u32::try_from(text.find("x =").unwrap()).unwrap();
        assert_eq!(lines.offset(x, 2, 2, 4), want);
        // The header maps to the fence line's start.
        assert_eq!(lines.offset(15, 2, 2, 4), 12);
    }

    #[test]
    fn an_example_that_closes_its_wrapper_is_not_shaped() {
        let text = "module app\n\n/// ```\n/// }\n/// fn test_x(t: Test) {\n/// ```\nfn f() {}\n";
        let e = Example {
            open: 2,
            close: 5,
            body: vec![(3, 4), (4, 4)],
            col: 4,
            item: Span::default(),
            name: "f.example_1".into(),
        };
        let lines: Vec<&str> = text.split('\n').collect();
        let kept: HashSet<usize> = [0].into_iter().collect();
        let named = [(&e, "test_1_example".to_string())];
        let got = synthetic_text(&lines, &kept, &named, true);
        let parsed = parse_file(&got);
        assert!(parsed.diagnostics.is_empty());
        assert!(!shaped(&parsed, &got, &named));
        // Its body alone, as statements, reports the stray `}`.
        let body = synthetic_text(&lines, &HashSet::new(), &named, false);
        assert!(!parse_stmts(&body).diagnostics.is_empty());
    }

    #[test]
    fn a_body_line_at_another_column_maps_back_to_its_own_text() {
        // `///x` starts its text a column early; `// c` is a body line.
        let text = "module app\n\n/// ```\n///let x = 1\n  // c\n/// ```\nfn f() {}\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let (_, body) = example_body(&lines, 2, Some(5), &[(3, 3)]).expect("a body");
        assert_eq!(body, vec![(3, 3), (4, 2)]);
        let e = Example {
            open: 2,
            close: 5,
            body,
            col: 4,
            item: Span::default(),
            name: "f.example_1".into(),
        };
        let named = [(&e, "test_1_example".to_string())];
        let got = synthetic_text(&lines, &[0].into_iter().collect(), &named, true);
        assert!(got.contains("{\n    let x = 1\n    // c\n}"), "{got:?}");
        let map = Lines::new(&got, text, [&e]);
        let x = u32::try_from(got.find("x =").unwrap()).unwrap();
        let want = u32::try_from(text.find("x =").unwrap()).unwrap();
        assert_eq!(map.offset(x, 2, 2, 5), want);
    }

    #[test]
    fn taken_wrapper_numbers_are_skipped() {
        let got = taken_numbers(&["fn test_2_example() {}", "test_x_example test_10_examples"]);
        assert_eq!(got, [2, 10].into_iter().collect());
    }
}
