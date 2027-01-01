//! A place: a variable, or a field path that starts at one, as the passes
//! over a typed body compare them.

use super::Walk;
use super::linear::path_names;
use agl_syntax::Keyword;

/// What a place starts from.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Root {
    SelfValue,
    /// The local with this binding id.
    Local(usize),
}

/// A name or a field path that starts at a variable.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Place<'a> {
    pub(super) root: Root,
    /// Outermost field first.
    pub(super) fields: Vec<&'a str>,
}

/// Whether one of two field paths is the other or holds it.
pub(super) fn meet(a: &[&str], b: &[&str]) -> bool {
    a.iter().zip(b).all(|(x, y)| x == y)
}

impl Place<'_> {
    /// Whether one of the two holds the other.
    pub(super) fn meets(&self, other: &Place<'_>) -> bool {
        self.root == other.root && meet(&self.fields, &other.fields)
    }

    /// Whether `self` is `other` or holds it.
    pub(super) fn holds(&self, other: &Place<'_>) -> bool {
        self.fields.len() <= other.fields.len() && self.meets(other)
    }
}

impl<'a> Walk<'_, 'a> {
    /// The place expression `e` names, when it starts at a variable.
    pub(super) fn place(&self, e: u32) -> Option<Place<'a>> {
        let (root, fields) = path_names(self.ast, e)?;
        Some(Place {
            root: self.root_at(root)?,
            fields,
        })
    }

    /// The variable that `NameExpr` `n` names.
    pub(super) fn root_at(&self, n: u32) -> Option<Root> {
        if self.ast.has_keyword(n, Keyword::SelfValue) {
            return Some(Root::SelfValue);
        }
        self.res.locals.get(&n).map(|&id| Root::Local(id))
    }
}
