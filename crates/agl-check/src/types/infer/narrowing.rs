//! A capability where a narrower one is expected: the fix that writes the
//! narrowing call (DOC-SPEC 8, "Narrowing", rule 3; design 1094).

use super::Walk;
use crate::std_lib::narrowing_call;
use crate::types::ty::{Def, Ty};
use agl_syntax::diag::{Edit, Fix};
use agl_syntax::{Applicability, Span, SyntaxKind};

impl Walk<'_, '_> {
    /// The fix of a mismatch at expression `n` whose type `found` has a
    /// call that gives `expected`. Only after a name, a field or a call,
    /// where the call applies to the whole value. It is safe: nothing that
    /// compiled passes a capability as a narrower one.
    pub(super) fn narrowing_fix(&self, n: u32, expected: &Ty, found: &Ty) -> Option<Fix> {
        let (Ty::Named(Def::Prelude(narrow), _), Ty::Named(Def::Prelude(wide), _)) =
            (self.tab.shallow(expected), self.tab.shallow(found))
        else {
            return None;
        };
        let call = narrowing_call(wide, narrow)?;
        if !matches!(
            self.ast.kind(n),
            Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr | SyntaxKind::CallExpr)
        ) {
            return None;
        }
        let end = self.ast.span(n).end as usize;
        Some(Fix {
            title: format!("narrow it with `.{call}()`"),
            applicability: Applicability::Safe,
            edits: vec![Edit {
                span: Span::new(end, end),
                replace: format!(".{call}()"),
            }],
        })
    }
}
