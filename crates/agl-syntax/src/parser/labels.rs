//! When a loop label is written (spec section 7, "Loop labels"): E0062 for
//! a jump that must name its loop, E0063 for a label or a name that is not
//! needed or labels nothing. Runs on the finished tree of an error-free
//! parse, through the resolver in [`crate::loops`].

use crate::diag::{Applicability, Diagnostic, Edit};
use crate::loops::{Jump, Loop, Loops};
use crate::span::Span;
use crate::token::Token;
use crate::tree::Tree;

fn token_span(tokens: &[Token], t: u32) -> Span {
    tokens.get(t as usize).map(|k| k.span).unwrap_or_default()
}

fn word(src: &str, tokens: &[Token], t: u32) -> String {
    src.get(token_span(tokens, t).range())
        .unwrap_or("")
        .to_string()
}

/// The jump's keyword, `break` or `continue`.
fn keyword(j: &Jump) -> &'static str {
    if j.is_break { "break" } else { "continue" }
}

/// The span of the jump's keyword: the first token of its node.
fn keyword_span(tree: &Tree, j: &Jump) -> Span {
    tree.node(j.node)
        .map(|d| {
            let s = d.span.start as usize;
            Span::new(s, s + keyword(j).len())
        })
        .unwrap_or_default()
}

/// The edit that removes a jump's name, with the space before it.
fn drop_name(tree: &Tree, tokens: &[Token], j: &Jump) -> Option<Edit> {
    let name = j.name?;
    let from = keyword_span(tree, j).end as usize;
    let to = token_span(tokens, name).end as usize;
    Some(Edit {
        span: Span::new(from, to),
        replace: String::new(),
    })
}

/// The edit that removes a loop's label, `name: `.
fn drop_label(tree: &Tree, tokens: &[Token], l: &Loop) -> Option<Edit> {
    let name = l.label?;
    let from = token_span(tokens, name).start as usize;
    // The loop's keyword is the first token after `name :`.
    let kw = tree
        .children(l.node)
        .iter()
        .filter_map(|c| match c {
            crate::tree::Child::Token(t) if *t > name + 1 => Some(*t),
            _ => None,
        })
        .find(|t| {
            tokens
                .get(*t as usize)
                .is_some_and(|k| matches!(k.kind, crate::token::TokenKind::Keyword(_)))
        })?;
    let to = token_span(tokens, kw).start as usize;
    Some(Edit {
        span: Span::new(from, to),
        replace: String::new(),
    })
}

/// The label an E0062 fix gives a loop that has none: `run`, or `run2`, …,
/// the first that no loop around it or inside it uses, and that no fix
/// gives a loop around it. Not `loop`, which would read as the foreign
/// `loop { }` (E0044).
fn invented(l: &Loop, given: &[Option<String>]) -> String {
    let around: Vec<&String> = l
        .enclosing
        .iter()
        .filter_map(|&i| given.get(i).and_then(Option::as_ref))
        .collect();
    let mut n = 1;
    loop {
        let name = if n == 1 {
            "run".to_string()
        } else {
            format!("run{n}")
        };
        if !l.nearby.contains(&name) && !around.contains(&&name) {
            return name;
        }
        n += 1;
    }
}

pub(crate) fn check(
    tree: &Tree,
    tokens: &[Token],
    src: &str,
    all: &Loops,
    diags: &mut Vec<Diagnostic>,
) {
    let mut found = Vec::new();
    // The label each loop's E0062 fix uses; outer loops come first.
    let mut given: Vec<Option<String>> = Vec::with_capacity(all.loops.len());
    for l in &all.loops {
        loop_label(tree, tokens, src, all, l, &mut found);
        let name = needs_label(tree, tokens, src, all, l, &given, &mut found);
        given.push(name);
    }
    for j in &all.jumps {
        unknown_name(tree, tokens, src, j, &mut found);
    }
    diags.extend(found);
}

/// The jumps whose target is loop `l`.
fn jumps_to<'a>(all: &'a Loops, l: &'a Loop) -> impl Iterator<Item = &'a Jump> {
    l.jumps.iter().filter_map(|&i| all.jumps.get(i))
}

/// E0063 for a loop's label: it repeats an enclosing loop's label, no jump
/// needs it, or (when some jump does) a jump names it where the bare form is
/// the only form.
fn loop_label(
    tree: &Tree,
    tokens: &[Token],
    src: &str,
    all: &Loops,
    l: &Loop,
    found: &mut Vec<Diagnostic>,
) {
    let Some(label) = l.label else { return };
    let name = word(src, tokens, label);
    let at = token_span(tokens, label);
    if l.repeats {
        found.push(Diagnostic::error(
            "syntax-loop-label-duplicate",
            at,
            format!(
                "`{name}` already labels a loop around this one; a label must differ from \
                 the label of every loop it is inside"
            ),
        ));
        return;
    }
    // The repeat is the cause; E0063 at the inner label reports it.
    if l.shadowed {
        return;
    }
    let named: Vec<&Jump> = jumps_to(all, l).filter(|j| j.name.is_some()).collect();
    // A bare jump that must name the loop needs the label too (E0062).
    let needed = jumps_to(all, l).any(|j| j.target.is_some_and(|t| t.needs_name()));
    if needed {
        for j in named {
            if j.target.is_some_and(|t| !t.needs_name())
                && let (Some(n), Some(edit)) = (j.name, drop_name(tree, tokens, j))
            {
                found.push(
                    Diagnostic::error(
                        "syntax-jump-label-redundant",
                        token_span(tokens, n),
                        format!(
                            "this `{}` acts on its innermost loop and leaves through no \
                             `match` or `select`, so it is written bare",
                            keyword(j)
                        ),
                    )
                    .with_fix(
                        "remove the name",
                        Applicability::Safe,
                        vec![edit],
                    ),
                );
            }
        }
        return;
    }
    // A jump inside this loop whose name labels nothing, a lambda's
    // included, is the one cause: it may be a misspelt or unreachable use of
    // this label, and E0063 at that jump reports it (LB-10, LB-14).
    if !l.strays.is_empty() {
        return;
    }
    let mut edits: Vec<Edit> = drop_label(tree, tokens, l).into_iter().collect();
    edits.extend(named.iter().filter_map(|j| drop_name(tree, tokens, j)));
    let message = if named.is_empty() {
        format!("no `break` or `continue` names `{name}`, so the loop takes no label")
    } else {
        format!(
            "no jump needs the label `{name}`: each acts on its innermost loop and leaves \
             through no `match` or `select`, so each is written bare"
        )
    };
    let mut d = Diagnostic::error("syntax-loop-label-unused", at, message);
    if !edits.is_empty() {
        d = d.with_fix("remove the label", Applicability::Safe, edits);
    }
    found.push(d);
}

/// E0062 for each bare jump to `l` that leaves through a `match` or a
/// `select`. Every diagnostic of one loop carries the same whole fix, which
/// names each such jump and, when the loop has no label, adds one. Returns
/// the label that fix adds, if it adds one.
fn needs_label(
    tree: &Tree,
    tokens: &[Token],
    src: &str,
    all: &Loops,
    l: &Loop,
    given: &[Option<String>],
    found: &mut Vec<Diagnostic>,
) -> Option<String> {
    if l.repeats {
        return None;
    }
    let bare: Vec<&Jump> = jumps_to(all, l)
        .filter(|j| j.name.is_none() && j.target.is_some_and(|t| t.needs_name()))
        .collect();
    if bare.is_empty() {
        return None;
    }
    let name = match l.label {
        Some(t) => word(src, tokens, t),
        None => invented(l, given),
    };
    let mut edits: Vec<Edit> = bare
        .iter()
        .map(|j| {
            let at = keyword_span(tree, j).end as usize;
            Edit {
                span: Span::new(at, at),
                replace: format!(" {name}"),
            }
        })
        .collect();
    if l.label.is_none()
        && let Some(d) = tree.node(l.node)
    {
        let at = d.span.start as usize;
        edits.push(Edit {
            span: Span::new(at, at),
            replace: format!("{name}: "),
        });
    }
    for j in bare {
        let d = Diagnostic::error(
            "syntax-loop-label-missing",
            keyword_span(tree, j),
            format!(
                "this `{kw}` leaves through a `match` or a `select`, so it names the loop it \
                 acts on: `{kw} {name}`. A `{kw}` never stops at a `match` or a `select`",
                kw = keyword(j)
            ),
        )
        .with_fix("name the loop", Applicability::Safe, edits.clone());
        found.push(d);
    }
    l.label.is_none().then_some(name)
}

/// E0063 for a jump whose name labels no loop around it. The safe fix
/// removes the name where the bare jump needs none; where it does (inside a
/// `match` or `select`), which loop was meant is the writer's call, so there
/// is no fix.
fn unknown_name(tree: &Tree, tokens: &[Token], src: &str, j: &Jump, found: &mut Vec<Diagnostic>) {
    let (Some(n), None, Some(bare)) = (j.name, j.target, j.bare) else {
        return;
    };
    let mut d = Diagnostic::error(
        "syntax-jump-label-unknown",
        token_span(tokens, n),
        format!(
            "`{}` labels no loop around this `{}`: a label is in scope only inside its \
             loop, within one function or lambda",
            word(src, tokens, n),
            keyword(j)
        ),
    );
    // Inside a labelled loop the name may be a misspelt label: removing it
    // would make the jump act on another loop, so which name was meant is
    // the writer's call, and there is no fix (LB-14).
    if !bare.needs_name()
        && !j.labelled_around
        && let Some(edit) = drop_name(tree, tokens, j)
    {
        d = d.with_fix("remove the name", Applicability::Safe, vec![edit]);
    }
    found.push(d);
}
