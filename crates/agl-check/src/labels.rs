//! The argument-label experiment (design 672, DOC-EVAL experiment 1): which
//! arguments of a call carry their parameter's label. A package opts in
//! with `[bootstrap.experiment] labels`, read only in a build with the
//! `experiment` cargo feature; without it every rule here is today's.

use crate::syntax::Ast;
use crate::types::{Prim, Ty};
use agl_syntax::SyntaxKind;

/// The rule `[bootstrap.experiment] labels` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LabelRule {
    /// `"today"`: the `;` decides, as DOC-SPEC 5 says.
    Today,
    /// `"always"`: every argument carries its label.
    Always,
    /// `"first"`: every argument but the first, and the first too when it
    /// is a `Bool` (ruling R-2).
    First,
}

impl LabelRule {
    /// The rule a `labels` value names.
    pub(crate) fn named(s: &str) -> Option<LabelRule> {
        match s {
            "today" => Some(LabelRule::Today),
            "always" => Some(LabelRule::Always),
            "first" => Some(LabelRule::First),
            _ => None,
        }
    }

    /// Whether the `;` of a declaration still means anything: the
    /// declaration checks (`sig::check_file`) run only then.
    pub(crate) fn reads_semicolon(rule: Option<LabelRule>) -> bool {
        matches!(rule, None | Some(LabelRule::Today))
    }
}

/// Whether a call writes the label of the parameter at `index` (the
/// receiver not counted), whose type is written `Bool` when `bool`, and
/// which its declaration puts on the labeled side when `declared`. The one
/// place the rule is decided; every signature's `Param` is built through
/// it. An `impl` member's parameters then take the interface's answer
/// (`Env::sig`).
pub(crate) fn labeled(rule: Option<LabelRule>, index: usize, bool: bool, declared: bool) -> bool {
    match rule {
        None | Some(LabelRule::Today) => declared,
        Some(LabelRule::Always) => true,
        Some(LabelRule::First) => index > 0 || bool,
    }
}

/// Whether parameter `param` of a source declaration has its type written
/// `Bool`: the rule judges the type as the signature writes it, so `Self`,
/// a type parameter and an alias of `Bool` are not `Bool` here. The
/// prelude's `Bool` cannot be shadowed.
pub(crate) fn written_bool(ast: &Ast<'_>, param: u32) -> bool {
    ast.nodes(param)
        .find(|&t| ast.kind(t).is_some_and(SyntaxKind::is_type))
        .is_some_and(|t| ast.one_line(ast.span(t)) == "Bool")
}

/// [`written_bool`] for a signature built by hand, whose types are the ones
/// it writes.
pub(crate) fn is_bool(ty: &Ty) -> bool {
    *ty == Ty::Prim(Prim::Bool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn each_rule_labels_its_arguments() {
        for rule in [None, Some(LabelRule::Today)] {
            assert!(!labeled(rule, 0, true, false));
            assert!(labeled(rule, 0, false, true));
        }
        assert!(labeled(Some(LabelRule::Always), 0, false, false));
        assert!(!labeled(Some(LabelRule::First), 0, false, true));
        assert!(labeled(Some(LabelRule::First), 0, true, false));
        assert!(labeled(Some(LabelRule::First), 1, false, false));
    }

    /// Every `Param` of a signature is built through [`labeled`] (design
    /// 672, "Where the rule is applied"): a `labeled:` field set any other
    /// way is one of the sites the rule leaves alone, counted here.
    #[test]
    fn every_param_site_goes_through_the_rule() {
        // (file, the field as written, how often): a call through a
        // function value, a constructor, and the receiver `I.m(x, y)`
        // passes as its first argument.
        let allowed: &[(&str, &str, usize)] = &[
            ("types/infer.rs", "labeled: false,", 1),
            ("types/infer.rs", "labeled,", 1),
            ("types/infer/member.rs", "labeled: false,", 2),
        ];
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src.clone()];
        let mut found: Vec<(String, String)> = Vec::new();
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).expect("src dir").flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs") || p.ends_with("labels.rs") {
                    continue;
                }
                let rel = p
                    .strip_prefix(&src)
                    .expect("under src")
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = std::fs::read_to_string(&p).expect("read source");
                for line in text.lines().map(str::trim) {
                    let field = line == "labeled,"
                        || (line.starts_with("labeled: ") && !line.starts_with("labeled: bool"));
                    if field && !line.contains("labels::labeled(") {
                        found.push((rel.clone(), line.to_string()));
                    }
                }
            }
        }
        for (file, line) in &found {
            let n = found.iter().filter(|(f, l)| f == file && l == line).count();
            assert!(
                allowed.contains(&(file.as_str(), line.as_str(), n)),
                "{file}: `{line}` x{n} builds a Param outside the rule (labels::labeled)"
            );
        }
        for &(file, line, n) in allowed {
            let have = found.iter().filter(|(f, l)| f == file && l == line).count();
            assert_eq!(have, n, "{file}: `{line}`");
        }
    }
}
