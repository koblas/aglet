//! What a function literal written as the body of a std `update` or
//! `update_all` captures (DOC-SPEC 5, "Closures"; design 999): each field
//! path it names, and a whole variable only where it uses the whole. A
//! capture of the variable that holds the collection would be a second
//! owner, and each call would copy the collection. Below, `update` stands
//! for both.
//!
//! Lowering binds each path to a slot of its own around the literal, which
//! then captures that slot as it does any other.

use super::Body;
use agl_ir::{Arg, Expr, Pat, Stmt};
use agl_syntax::{Keyword, SyntaxKind};

/// The variable a field path starts at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Receiver,
    /// The binding of this id.
    Local(usize),
}

/// A field path, `self.inner.width`.
#[derive(PartialEq, Eq)]
struct Path {
    root: Root,
    fields: Vec<String>,
}

/// A path the body of an `update` captures: where its value is.
pub(super) struct Captured {
    path: Path,
    /// The frame the `update` is called in, as [`Body::carry`] counts
    /// them, and the path's slot there.
    frame: usize,
    slot: u32,
}

impl Body<'_, '_> {
    /// The arguments `args` of a std `update`, whose body is literal
    /// `body`.
    pub(super) fn update_args(&mut self, args: &[u32], body: u32) -> Vec<Arg> {
        args.iter()
            .map(|&a| {
                let is_body = self.exprs(a).first() == Some(&body);
                Arg::Value(if is_body {
                    self.update_literal(body)
                } else {
                    self.arg_value(a)
                })
            })
            .collect()
    }

    /// Literal `l`, the body of a std `update`: a block that binds the
    /// fields it captures, then makes it.
    fn update_literal(&mut self, l: u32) -> Expr {
        let outer = self.captured.len();
        let mut stmts = Vec::new();
        for n in self.fields_from_outside(l) {
            let Some(path) = self.field_path(n) else {
                continue;
            };
            if self.captured.iter().any(|c| c.path == path) {
                continue;
            }
            let Some(t) = self.facts().and_then(|f| f.captured_fields.get(&n)) else {
                continue;
            };
            let t = self.ty(t);
            let value = self.expr(n);
            let slot = self.fresh();
            match self.open.last_mut() {
                Some(o) => o.slot_tys.insert(slot, t),
                None => self.slot_tys.insert(slot, t),
            };
            stmts.push(Stmt::Let(Pat::Bind(slot), value));
            let frame = self.open.len();
            self.captured.push(Captured { path, frame, slot });
        }
        let made = self.lambda(l);
        self.captured.truncate(outer);
        if stmts.is_empty() {
            return made;
        }
        Expr::Block {
            stmts,
            tail: Some(Box::new(made)),
        }
    }

    /// The value of field `n`, when an `update` body around it captured
    /// the field. The argument of an `old` is evaluated outside every
    /// literal, so it reads none.
    pub(super) fn captured_field(&mut self, n: u32) -> Option<Expr> {
        if self.captured.is_empty() || self.in_old {
            return None;
        }
        let path = self.field_path(n)?;
        let c = self.captured.iter().find(|c| c.path == path)?;
        let (frame, slot) = (c.frame, c.slot);
        Some(Expr::Local(self.carry(frame, slot)))
    }

    /// The longest field paths in literal `l` that start at a variable
    /// bound outside it, in source order.
    fn fields_from_outside(&self, l: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut todo = vec![l];
        while let Some(n) = todo.pop() {
            if self.field_path(n).is_some_and(|p| self.is_outside(p.root)) {
                out.push(n);
                continue;
            }
            let at = todo.len();
            todo.extend(self.ast().nodes(n));
            if let Some(kids) = todo.get_mut(at..) {
                kids.reverse();
            }
        }
        out
    }

    /// Whether the variable `root` names has a slot already: one that a
    /// literal not lowered yet binds has none.
    fn is_outside(&self, root: Root) -> bool {
        match root {
            Root::Receiver => self.self_slot.is_some(),
            Root::Local(id) => self.find(id).is_some(),
        }
    }

    /// The path field expression `n` reads; `None` when it is no field of a
    /// variable.
    fn field_path(&self, n: u32) -> Option<Path> {
        let facts = self.facts()?;
        let mut fields = Vec::new();
        let mut cur = n;
        loop {
            match self.ast().kind(cur)? {
                SyntaxKind::FieldExpr if facts.fields.contains(&cur) => {
                    fields.push(self.member_name(cur));
                    cur = self.exprs(cur).first().copied()?;
                }
                SyntaxKind::ParenExpr if !fields.is_empty() => {
                    cur = self.exprs(cur).first().copied()?;
                }
                SyntaxKind::NameExpr if !fields.is_empty() => {
                    let root = if self.ast().has_keyword(cur, Keyword::SelfValue) {
                        Root::Receiver
                    } else {
                        Root::Local(self.cx.res?.locals.get(&cur).copied()?)
                    };
                    return Some(Path { root, fields });
                }
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{PackageSource, lower_package};

    /// The functions of a package whose `update` body reads `path`, which
    /// must lower, without the columns they are at.
    fn lowered(path: &str) -> String {
        let src = format!(
            "module app

type Part = {{ n: Int }}

resource type Lease = {{ part: Part, rows: List<Int> }}

fn Lease.add(mut self) {{
  let _ = self.rows.update(0, fn(mut x) {{ x = x + {path} }})
}}

fn main() {{}}
"
        );
        let (report, program) = lower_package(PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".into(), src.into_bytes())],
        });
        let program = program.unwrap_or_else(|| panic!("{path}: {report:?}"));
        let text = format!("{:?}", program.funcs);
        (text.split("col: "))
            .map(|s| s.trim_start_matches(|c: char| c.is_ascii_digit()))
            .collect()
    }

    /// Parentheses inside a path change nothing it captures. No
    /// conformance case can hold them: `agl fmt` removes them.
    #[test]
    fn a_path_through_parentheses_is_captured_alone() {
        let plain = lowered("self.part.n");
        assert_eq!(lowered("(self.part).n"), plain);
        assert_eq!(lowered("(self).part.n"), plain);
        assert_ne!(lowered("self.rows.len()"), plain);
    }
}
