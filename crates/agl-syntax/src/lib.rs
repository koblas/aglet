//! Front end for AGL, the bootstrap implementation.
//!
//! The language is specified in "A language for agent-authored code: design
//! brief", tab "Language specification" (DOC-SPEC). Section numbers in
//! comments refer to that tab.

pub mod codes;
pub mod diag;
pub mod lexer;
pub mod span;
pub mod token;

pub use diag::{Applicability, Diagnostic, Severity};
pub use lexer::{Lexed, lex};
pub use span::{LineCol, SourceFile, Span};
pub use token::{Keyword, Punct, Token, TokenKind};

use serde_json::{Value, json};

/// The token dump used by `agl lex --json` and `conformance/lex/*/tokens.json`.
/// One object per token: kind, the source text, its start position, and the
/// cooked value where it differs from the text.
pub fn tokens_json(file: &SourceFile, tokens: &[Token]) -> Value {
    Value::Array(
        tokens
            .iter()
            .map(|t| {
                let at = file.line_col(t.span.start);
                let mut o = json!({
                    "kind": t.kind.name(),
                    "text": file.slice(t.span),
                    "at": format!("{}:{}", at.line, at.col),
                });
                if let Some(v) = &t.value
                    && v != file.slice(t.span)
                {
                    o["value"] = json!(v);
                }
                o
            })
            .collect(),
    )
}
