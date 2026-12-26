//! What `agl build --release` asks of a package beyond a check: no `todo`
//! is left in it (DOC-SPEC 7, decision BK-140).

use crate::syntax::Ast;
use crate::{Report, Unit, doc_examples};
use agl_syntax::{Diagnostic, SyntaxKind, diag, parse_file};

impl Report {
    /// Adds a `call-release-todo-forbidden` for each `todo` in the package's
    /// files, whether or not `main` reaches it: in tests, and in the
    /// doc-comment examples that `agl test` runs, too. For the report of a
    /// clean check: the source files follow `agl.toml`.
    pub fn refuse_todo(&mut self) {
        for f in self.files.iter_mut().skip(1) {
            if !f.file.text().contains("todo") {
                continue;
            }
            let own = Unit {
                file: f.file.clone(),
                parsed: Some(parse_file(f.file.text())),
                diagnostics: Vec::new(),
                synthetic: None,
                example_words: Vec::new(),
                package: 0,
            };
            // After a clean check every example parses.
            let (mut units, broken) = doc_examples::add(vec![own]);
            // The file's own go to the report: on its unit, one in a
            // declaration would silence that declaration's examples.
            for u in &mut units {
                let left = todos(u);
                if u.synthetic.is_some() {
                    u.diagnostics.extend(left);
                } else {
                    f.diagnostics.extend(left);
                }
            }
            let folded = doc_examples::fold(units, broken);
            f.diagnostics
                .extend(folded.into_iter().flat_map(|u| u.diagnostics));
            diag::sort(&mut f.diagnostics);
        }
    }
}

/// A diagnostic for each `todo` in the code of `u`.
fn todos(u: &Unit) -> Vec<Diagnostic> {
    let Some(ast) = u.ast() else {
        return Vec::new();
    };
    (0u32..)
        .take(ast.tree().len())
        .filter(|&n| ast.kind(n) == Some(SyntaxKind::TodoExpr))
        .map(|n| refusal(&ast, n))
        .collect()
}

fn refusal(ast: &Ast<'_>, n: u32) -> Diagnostic {
    Diagnostic::error(
        "call-release-todo-forbidden",
        ast.span(n),
        "`agl build --release` rejects a `todo`; write the code it stands for",
    )
}
