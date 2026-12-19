//! Parameter rules of spec section 5: two positional parameters must not
//! share a declared type (E0310), and a `Bool` parameter is labeled
//! (E0311). Types are compared after resolution and before instantiation
//! (IMP-9). The receiver is exempt, and so are laws and closures. The
//! functions of an `impl I for T` are exempt too: the interface fixes
//! their signatures, so its own signature carries the diagnostic.

use super::env::{Env, Param, Scope};
use super::ty::{Prim, Ty, plain};
use crate::syntax::Ast;
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{Applicability, Child, Diagnostic, Keyword, Punct, SyntaxKind, TokenKind};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let Some(root) = ast.tree().root() else {
        return;
    };
    for item in ast.nodes(root) {
        match ast.kind(item) {
            Some(SyntaxKind::FnDecl) => check(env, unit, item, None, out),
            Some(SyntaxKind::ForeignDecl) if ast.has_keyword(item, Keyword::Fn) => {
                check(env, unit, item, None, out);
            }
            Some(SyntaxKind::ImplDecl) if !ast.has_keyword(item, Keyword::For) => {
                let sc = env.impl_scope(unit, item);
                for f in ast.nodes(item) {
                    if ast.kind(f) == Some(SyntaxKind::FnDecl) {
                        check(env, unit, f, Some(&sc), out);
                    }
                }
            }
            Some(SyntaxKind::InterfaceDecl) => {
                let sc = Scope {
                    unit,
                    tparams: vec![(item, Env::tparam_names(&ast, item))],
                    self_ty: Some(Ty::Unknown),
                };
                for f in ast.nodes(item) {
                    if ast.kind(f) == Some(SyntaxKind::FnSig) {
                        check(env, unit, f, Some(&sc), out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn check(env: &Env<'_>, unit: usize, f: u32, outer: Option<&Scope>, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let sig = env.sig(unit, f, outer);
    let mut seen: Vec<(String, Ty, u32)> = Vec::new();
    let mut dups: Vec<Diagnostic> = Vec::new();
    // Per positional parameter: whether it must move after `;`.
    let mut moved: Vec<(&Param, bool)> = Vec::new();
    for p in sig.params.iter().filter(|p| !p.labeled) {
        // `seen` holds no `Unknown` and no `Bool`: neither finds a prior.
        let prior = seen.iter().find(|(_, t, _)| *t == p.ty);
        moved.push((p, prior.is_some() || p.ty == Ty::Prim(Prim::Bool)));
        let span = ast
            .lower(p.node)
            .map(|t| ast.token_span(t))
            .unwrap_or_default();
        if p.ty == Ty::Prim(Prim::Bool) {
            out.push(Diagnostic::error(
                "call-bool-label-missing",
                span,
                format!(
                    "`{}` is a positional `Bool` parameter; a `Bool` is labeled: move it after `;`",
                    p.name
                ),
            ));
            continue;
        }
        if p.ty == Ty::Unknown {
            continue;
        }
        if let Some((first, _, node)) = prior {
            let mut d = Diagnostic::error(
                "call-positional-type-duplicate",
                span,
                format!(
                    "`{}` has the same type as `{first}`, `{}`; two positional parameters must not share a type: label one after `;`",
                    p.name,
                    plain(&p.ty)
                ),
            );
            d.related.push(Related {
                span: ast
                    .lower(*node)
                    .map(|t| ast.token_span(t))
                    .unwrap_or_default(),
                message: format!("`{first}` is declared here"),
            });
            dups.push(d);
            continue;
        }
        seen.push((p.name.clone(), p.ty.clone(), p.node));
    }
    let fix = (!dups.is_empty() && ast.kind(f) != Some(SyntaxKind::FnSig))
        .then(|| move_fix(&ast, f, &moved))
        .flatten();
    for mut d in dups {
        if let Some((title, edits)) = &fix {
            d = d.with_fix(title.clone(), Applicability::Review, edits.clone());
        }
        out.push(d);
    }
}

/// The most parameter names a declaration fix's title lists.
const TITLE_NAMES: usize = 3;

/// The declaration fix of design 860: the title and edits that move the
/// marked positional parameters of `f` after `;`, or `None` unless they
/// form the tail of the positional list. The `,` before the first becomes
/// `;`; an existing `;` becomes `,`, or goes when a `,` precedes it.
fn move_fix(ast: &Ast<'_>, f: u32, moved: &[(&Param, bool)]) -> Option<(String, Vec<Edit>)> {
    let first = moved.iter().position(|(_, m)| *m)?;
    if moved.get(first..)?.iter().any(|(_, m)| !m) {
        return None;
    }
    let list = ast.node_of(f, SyntaxKind::ParamList)?;
    // The list's children past trivia: a node as `None`, a token as its index.
    let items: Vec<(Option<u32>, Option<u32>)> = ast
        .children(list)
        .iter()
        .filter_map(|c| match *c {
            Child::Node(n) => Some((Some(n), None)),
            Child::Token(t) => ast
                .token(t)
                .filter(|tok| {
                    !matches!(
                        tok.kind,
                        TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                    )
                })
                .map(|_| (None, Some(t))),
        })
        .collect();
    let punct = |t: Option<u32>, p: Punct| {
        t.and_then(|t| ast.token(t))
            .is_some_and(|tok| tok.kind == TokenKind::Punct(p))
    };
    let head = moved.get(first)?.0.node;
    let at = items.iter().position(|(n, _)| *n == Some(head))?;
    // The head follows an earlier positional parameter (a fix needs a
    // duplicate, and a duplicate an earlier type), and the parser puts a
    // `,` between two positional parameters. The checker sees no list
    // with two `;`: that is a syntax error.
    let (_, comma) = *items.get(at.checked_sub(1)?)?;
    let mut edits = vec![Edit {
        span: ast.token_span(comma?),
        replace: ";".to_string(),
    }];
    let semis =
        (0..items.len()).filter(|&i| punct(items.get(i).and_then(|(_, t)| *t), Punct::Semi));
    for i in semis {
        let before = i
            .checked_sub(1)
            .and_then(|j| items.get(j))
            .and_then(|(_, t)| *t);
        let semi = items.get(i).and_then(|(_, t)| *t)?;
        edits.push(Edit {
            span: ast.token_span(semi),
            replace: if punct(before, Punct::Comma) { "" } else { "," }.to_string(),
        });
    }
    let names: Vec<&str> = moved
        .get(first..)?
        .iter()
        .map(|(p, _)| p.name.as_str())
        .collect();
    // Every duplicate carries this title: three names at most keep k
    // diagnostics from growing as k².
    let quoted = |suffix: &str| {
        let mut parts: Vec<String> = names
            .iter()
            .take(TITLE_NAMES)
            .map(|n| format!("`{n}{suffix}`"))
            .collect();
        if names.len() > TITLE_NAMES {
            parts.push("…".to_string());
        }
        parts.join(", ")
    };
    let mut title = format!("label {} after `;`", quoted(""));
    if ast.has_keyword(f, Keyword::Pub) {
        title.push_str(&format!(
            "; callers in other packages must write {}",
            quoted(":")
        ));
    }
    Some((title, edits))
}
