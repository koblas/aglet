//! Which loop each `break` and `continue` acts on (spec section 7, "Loop
//! labels"). The parser's label rules, the checker and lowering all read
//! this one resolver, so they agree.
//!
//! A jump acts on the innermost loop whose body holds it, or on the loop its
//! name labels, within its own function or lambda. A loop's header is not
//! inside the loop: a jump there acts on a loop outside it.

use crate::syntax_kind::SyntaxKind;
use crate::token::{Punct, Token, TokenKind};
use crate::tree::{Child, Tree, WalkEvent};
use std::collections::HashMap;

/// Whether the first two significant tokens of a loop statement, on its
/// line, are a label: `lower :` (decision LB-6). The parser, the formatter
/// and [`label_of`] all ask this one rule; a label is always these two
/// tokens.
pub fn is_label(name: TokenKind, colon: TokenKind) -> bool {
    name == TokenKind::Lower && colon == TokenKind::Punct(Punct::Colon)
}

/// Whether `k` is a loop statement.
pub fn is_loop(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::ForStmt
            | SyntaxKind::LoopStmt
            | SyntaxKind::WhileStmt
            | SyntaxKind::WhileLetStmt
    )
}

/// The first significant token among `n`'s own child tokens, up to its first
/// child node.
fn lead_tokens(tree: &Tree, tokens: &[Token], n: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for c in tree.children(n) {
        match c {
            Child::Token(t) => {
                let kind = tokens.get(*t as usize).map(|k| k.kind);
                if !matches!(
                    kind,
                    Some(TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment)
                ) {
                    out.push(*t);
                }
            }
            Child::Node(_) => break,
        }
    }
    out
}

/// A loop's label: the raw index of its name token, when the loop starts
/// `name :`.
pub fn label_of(tree: &Tree, tokens: &[Token], n: u32) -> Option<u32> {
    let lead = lead_tokens(tree, tokens, n);
    let kind = |t: u32| tokens.get(t as usize).map_or(TokenKind::Eof, |k| k.kind);
    match lead.as_slice() {
        [name, colon, ..] if is_label(kind(*name), kind(*colon)) => Some(*name),
        _ => None,
    }
}

/// A jump's name: the raw index of the `lower` after `break` or `continue`.
pub fn name_of(tree: &Tree, tokens: &[Token], n: u32) -> Option<u32> {
    tree.children(n).iter().find_map(|c| match c {
        Child::Token(t) if tokens.get(*t as usize).map(|k| k.kind) == Some(TokenKind::Lower) => {
            Some(*t)
        }
        _ => None,
    })
}

/// Where a jump goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    /// The loop node it acts on.
    pub node: u32,
    /// How many loops it leaves on the way, the target not counted.
    pub outer: u32,
    /// Whether it leaves through a `match` or a `select` inside the target's
    /// body.
    pub crossed: bool,
}

impl Target {
    /// Whether the jump must name its loop (E0062's rule).
    pub fn needs_name(self) -> bool {
        self.outer > 0 || self.crossed
    }
}

/// One `break` or `continue`.
#[derive(Clone, Copy, Debug)]
pub struct Jump {
    pub node: u32,
    pub is_break: bool,
    /// The raw index of its name token.
    pub name: Option<u32>,
    pub target: Option<Target>,
    /// Where the bare form of this jump would go: its innermost loop.
    pub bare: Option<Target>,
    /// A labelled loop holds it, a lambda's loops included.
    pub labelled_around: bool,
}

/// One loop.
#[derive(Clone, Debug)]
pub struct Loop {
    pub node: u32,
    /// The raw index of its label's name token.
    pub label: Option<u32>,
    /// Its label repeats the label of a loop it is inside.
    pub repeats: bool,
    /// A loop inside it repeats its label.
    pub shadowed: bool,
    /// The loops whose bodies hold it, within one function or lambda, as
    /// indices into [`Loops::loops`].
    pub enclosing: Vec<usize>,
    /// The jumps that act on it, as indices into [`Loops::jumps`].
    pub jumps: Vec<usize>,
    /// The named jumps inside it, a lambda's included, that act on no loop.
    pub strays: Vec<usize>,
    /// The labels of the loops it is inside, and of those inside it, within
    /// one function or lambda.
    pub nearby: Vec<String>,
}

/// Every loop and jump of a tree, in source order.
#[derive(Clone, Debug, Default)]
pub struct Loops {
    pub loops: Vec<Loop>,
    pub jumps: Vec<Jump>,
    by_jump: HashMap<u32, usize>,
    by_node: HashMap<u32, usize>,
}

impl Loops {
    /// The loop at node `n`, if `n` is one.
    fn by_node(&self, n: u32) -> Option<&Loop> {
        self.by_node.get(&n).and_then(|&i| self.loops.get(i))
    }

    /// Whether some `break` acts on the loop at node `n`: a bare one in its
    /// own body, or a labelled one from a loop inside it.
    pub fn is_broken(&self, n: u32) -> bool {
        self.by_node(n).is_some_and(|l| {
            l.jumps
                .iter()
                .any(|&j| self.jumps.get(j).is_some_and(|j| j.is_break))
        })
    }

    /// The loop the jump at node `n` acts on, if any.
    pub fn target(&self, n: u32) -> Option<Target> {
        self.by_jump
            .get(&n)
            .and_then(|&i| self.jumps.get(i))
            .and_then(|j| j.target)
    }
}

enum Frame {
    /// A loop; `body` once its body block is entered.
    Loop {
        node: u32,
        label: Option<String>,
        index: usize,
        body: bool,
    },
    /// A `match` or `select`.
    Crossing,
    /// A function or lambda: no jump sees past it.
    Barrier,
    Other,
}

fn text<'a>(src: &'a str, tokens: &[Token], t: u32) -> &'a str {
    tokens
        .get(t as usize)
        .and_then(|k| src.get(k.span.range()))
        .unwrap_or("")
}

/// Resolves every jump of the tree.
pub fn resolve(tree: &Tree, tokens: &[Token], src: &str) -> Loops {
    let mut out = Loops::default();
    let mut stack: Vec<Frame> = Vec::new();
    for ev in tree.preorder() {
        match ev {
            WalkEvent::Enter(n) => {
                let kind = tree.kind(n).unwrap_or(SyntaxKind::Error);
                let frame = match kind {
                    k if is_loop(k) => {
                        let label = label_of(tree, tokens, n);
                        let name = label.map(|t| text(src, tokens, t).to_string());
                        let enclosing = enclosing_labels(&stack);
                        let outside = enclosing_loops(&stack);
                        let repeats = name.as_ref().is_some_and(|l| enclosing.contains(l));
                        // Record this label as nearby for the loops it is in,
                        // and mark the one it repeats.
                        if let Some(l) = &name {
                            for f in stack.iter().rev() {
                                match f {
                                    Frame::Barrier => break,
                                    Frame::Loop {
                                        index, label, body, ..
                                    } => {
                                        if let Some(lp) = out.loops.get_mut(*index) {
                                            lp.nearby.push(l.clone());
                                            if *body && label.as_ref() == Some(l) {
                                                lp.shadowed = true;
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        out.loops.push(Loop {
                            node: n,
                            label,
                            repeats,
                            shadowed: false,
                            enclosing: outside,
                            jumps: Vec::new(),
                            strays: Vec::new(),
                            nearby: enclosing,
                        });
                        out.by_node.insert(n, out.loops.len() - 1);
                        Frame::Loop {
                            node: n,
                            label: name,
                            index: out.loops.len() - 1,
                            body: false,
                        }
                    }
                    SyntaxKind::Block => {
                        // A loop's only direct `Block` child is its body: its
                        // header holds no bare block.
                        if let Some(Frame::Loop { body, .. }) = stack.last_mut() {
                            *body = true;
                        }
                        Frame::Other
                    }
                    SyntaxKind::MatchExpr | SyntaxKind::SelectExpr => Frame::Crossing,
                    SyntaxKind::Lambda | SyntaxKind::FnDecl => Frame::Barrier,
                    SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {
                        let name = name_of(tree, tokens, n);
                        let want = name.map(|t| text(src, tokens, t));
                        let target = find(&stack, want);
                        let index = out.jumps.len();
                        for f in stack.iter().rev() {
                            let Frame::Loop {
                                node, index: li, ..
                            } = f
                            else {
                                continue;
                            };
                            let Some(lp) = out.loops.get_mut(*li) else {
                                continue;
                            };
                            if target.is_some_and(|t| t.node == *node) {
                                lp.jumps.push(index);
                                break;
                            }
                            if target.is_none() && name.is_some() {
                                lp.strays.push(index);
                            }
                        }
                        out.jumps.push(Jump {
                            node: n,
                            is_break: kind == SyntaxKind::BreakStmt,
                            name,
                            target,
                            bare: find(&stack, None),
                            labelled_around: stack
                                .iter()
                                .any(|f| matches!(f, Frame::Loop { label: Some(_), .. })),
                        });
                        out.by_jump.insert(n, index);
                        Frame::Other
                    }
                    _ => Frame::Other,
                };
                stack.push(frame);
            }
            WalkEvent::Leave(_) => {
                stack.pop();
            }
            WalkEvent::Token(_) => {}
        }
    }
    out
}

/// The labels of the loops whose bodies enclose the top of `stack`.
fn enclosing_labels(stack: &[Frame]) -> Vec<String> {
    let mut out = Vec::new();
    for f in stack.iter().rev() {
        match f {
            Frame::Barrier => break,
            Frame::Loop {
                label: Some(l),
                body: true,
                ..
            } => out.push(l.clone()),
            _ => {}
        }
    }
    out
}

/// The indices of the loops whose bodies enclose the top of `stack`.
fn enclosing_loops(stack: &[Frame]) -> Vec<usize> {
    let mut out = Vec::new();
    for f in stack.iter().rev() {
        match f {
            Frame::Barrier => break,
            Frame::Loop {
                index, body: true, ..
            } => out.push(*index),
            _ => {}
        }
    }
    out
}

/// The loop a jump named `want` (or bare) at the top of `stack` acts on.
fn find(stack: &[Frame], want: Option<&str>) -> Option<Target> {
    let mut outer = 0;
    let mut crossed = false;
    for f in stack.iter().rev() {
        match f {
            Frame::Barrier => return None,
            Frame::Crossing => crossed = true,
            Frame::Loop {
                node, label, body, ..
            } if *body => {
                if want.is_none() || want == label.as_deref() {
                    return Some(Target {
                        node: *node,
                        outer,
                        crossed,
                    });
                }
                outer += 1;
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::Target;
    use crate::syntax_kind::SyntaxKind;
    use crate::{WalkEvent, parse_file};

    /// The target of each jump in `body`, in source order, as (the loop's
    /// line, outer, crossed). Lines count from the body's first line, 1.
    fn targets(body: &str) -> Vec<Option<(usize, u32, bool)>> {
        let src = format!("module m\n\nfn f(xs: List<Int>, c: Bool) {{\n{body}\n}}\n");
        let parsed = parse_file(&src);
        let line = |n: u32| {
            let at = parsed.tree.node(n).map_or(0, |d| d.span.start as usize);
            src.get(..at).map_or(0, |s| s.matches('\n').count()) - 2
        };
        let mut out = Vec::new();
        for ev in parsed.tree.preorder() {
            if let WalkEvent::Enter(n) = ev
                && matches!(
                    parsed.tree.kind(n),
                    Some(SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt)
                )
            {
                out.push(parsed.loops.target(n).map(
                    |Target {
                         node,
                         outer,
                         crossed,
                     }| (line(node), outer, crossed),
                ));
            }
        }
        out
    }

    #[test]
    fn test_nested_loops_and_names() {
        let got =
            targets("  a: for x in xs {\n    for {\n      break\n      continue a\n    }\n  }");
        assert_eq!(got, vec![Some((2, 0, false)), Some((1, 1, false))]);
    }

    #[test]
    fn test_a_match_or_select_is_crossed_not_counted() {
        let got = targets(
            "  for x in xs {\n    match x {\n      _ => break,\n    }\n    select {\n      \
             m = rx.recv(io) => continue,\n    }?\n  }",
        );
        assert_eq!(got, vec![Some((1, 0, true)), Some((1, 0, true))]);
    }

    #[test]
    fn test_a_header_jump_acts_on_the_loop_outside() {
        let got = targets(
            "  a: for {\n    while (if c { break } else { true }) {\n      continue a\n    }\n  }",
        );
        assert_eq!(got, vec![Some((1, 0, false)), Some((1, 1, false))]);
    }

    /// Whether each loop in `body` is left by a `break`, in source order.
    fn broken(body: &str) -> Vec<bool> {
        let src = format!("module m\n\nfn f(xs: List<Int>, c: Bool) {{\n{body}\n}}\n");
        let parsed = parse_file(&src);
        parsed
            .loops
            .loops
            .iter()
            .map(|l| parsed.loops.is_broken(l.node))
            .collect()
    }

    #[test]
    fn test_only_a_break_acting_on_a_loop_breaks_it() {
        // An inner bare `break` and a `continue` leave the outer loop whole.
        let got = broken("  for {\n    for x in xs {\n      break\n    }\n    continue\n  }");
        assert_eq!(got, vec![false, true]);
        // A labelled `break` from inside breaks the loop it names.
        let got = broken("  a: for {\n    for x in xs {\n      break a\n    }\n  }");
        assert_eq!(got, vec![true, false]);
        // A lambda's `break` acts on no loop around it.
        let got = broken("  for {\n    let g = fn() {\n      break\n    }\n  }");
        assert_eq!(got, vec![false]);
    }

    #[test]
    fn test_a_lambda_sees_no_loop_around_it() {
        let got = targets(
            "  a: for x in xs {\n    let g = fn() {\n      for {\n        break a\n      }\n      \
             break\n    }\n  }",
        );
        assert_eq!(got, vec![None, None]);
    }
}
