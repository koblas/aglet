//! Front end for AGL, the bootstrap implementation.
//!
//! The language is specified in "A language for agent-authored code: design
//! brief", tab "Language specification" (DOC-SPEC). Section numbers in
//! comments refer to that tab.

pub mod attrs;
pub mod codes;
pub mod diag;
pub mod doc_examples;
pub mod fmt;
pub mod lexer;
pub mod loops;
mod parser;
pub mod span;
pub mod syntax_kind;
pub mod token;
pub mod tree;

pub use diag::{Applicability, Diagnostic, Severity};
pub use lexer::{Lexed, MAX_SOURCE_LEN, lex};
pub use parser::MAX_DEPTH;
pub use span::{LineCol, SourceFile, Span};
pub use syntax_kind::SyntaxKind;
pub use token::{Keyword, Punct, StrForm, Token, TokenKind};
pub use tree::{Child, Tree, WalkEvent};

use serde_json::{Map, Value, json};

/// Turns raw file bytes into a `SourceFile`. When the bytes are not UTF-8
/// (E0017) or are too large (E0009), the diagnostic comes back beside a
/// lossy copy of the file, and the caller must not lex it.
pub fn load_source(name: &str, bytes: Vec<u8>) -> (SourceFile, Option<Diagnostic>) {
    if bytes.len() > MAX_SOURCE_LEN {
        let d = lexer::too_large(bytes.len());
        return (SourceFile::new(name, String::new()), Some(d));
    }
    match String::from_utf8(bytes) {
        Ok(text) => (SourceFile::new(name, text), None),
        Err(e) => {
            let at = e.utf8_error().valid_up_to();
            let text = String::from_utf8_lossy(e.as_bytes()).into_owned();
            let d = Diagnostic::error(
                "lex-encoding-invalid",
                Span::new(at, at + char::REPLACEMENT_CHARACTER.len_utf8()),
                format!("byte {at} is not valid UTF-8; source files are UTF-8"),
            );
            // The lossy copy matches the original up to `at`, where the first
            // replacement character stands for the bad bytes.
            (SourceFile::new(name, text), Some(d))
        }
    }
}

/// The token dump used by `agl lex --json` and `conformance/lex/*/tokens.json`.
/// One object per token: kind, the source text, its start position, and the
/// cooked value where it differs from the text.
pub fn tokens_json(file: &SourceFile, tokens: &[Token]) -> Value {
    Value::Array(
        tokens
            .iter()
            .map(|t| {
                let at = file.line_col(t.span.start);
                let text = file.slice(t.span);
                let mut o = Map::new();
                o.insert("kind".into(), json!(t.kind.name()));
                o.insert("text".into(), json!(text));
                o.insert("at".into(), json!(format!("{}:{}", at.line, at.col)));
                if let Some(v) = &t.value
                    && v != text
                {
                    o.insert("value".into(), json!(v));
                }
                Value::Object(o)
            })
            .collect(),
    )
}

/// The result of a parse: every token, the tree over them, and the lexer's
/// and the parser's diagnostics together.
#[derive(Debug)]
pub struct Parsed {
    pub tokens: Vec<Token>,
    pub tree: Tree,
    pub diagnostics: Vec<Diagnostic>,
    /// Which loop each `break` and `continue` acts on.
    pub loops: loops::Loops,
}

/// Which production a source text is parsed as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    /// A whole source file: `module`, imports, then items.
    File,
    /// A list of items with no `module` line.
    Items,
    /// A list of statements, as in a block body.
    Stmts,
    /// An interface file in the `api.agli` notation (DOC-SPEC 13, 14): an
    /// optional `module` line, then items whose functions have no body,
    /// `impl` header lines, and `Owner.name(…)` lines.
    Interface,
}

/// Parses `src` as `root`. Total: every input gives a tree and diagnostics.
pub fn parse_root(src: &str, root: Root) -> Parsed {
    let entry = match root {
        Root::File => parser::Entry::File,
        Root::Items => parser::Entry::Items,
        Root::Stmts => parser::Entry::Stmts,
        Root::Interface => parser::Entry::Interface,
    };
    let lexed = lex(src);
    let view = parser::view(src, &lexed.tokens);
    let text_errors = lexed
        .diagnostics
        .iter()
        // A backtick string (E0042) that holds a `}` hides it from the brace
        // pass, as a broken text literal may (note 328).
        .filter(|d| {
            matches!(
                d.code,
                "lex-escape-invalid" | "lex-brace-not-escaped" | "lex-string-not-closed"
            ) || d.code == "foreign-interpolation-syntax"
                && src
                    .get(d.span.start as usize..d.span.end as usize)
                    .is_some_and(|t| t.contains('}'))
        })
        .map(|d| d.span.start)
        .collect();
    let rest_is_string = lexed
        .diagnostics
        .iter()
        .any(|d| d.code == "lex-block-not-closed");
    let (tree, parse_diags) =
        parser::Parser::new(src, &view, text_errors, rest_is_string).parse(entry);
    let mut diagnostics = lexed.diagnostics;
    diagnostics.extend(parse_diags);
    attrs::check(&tree, &lexed.tokens, src, &mut diagnostics);
    let loops = loops::resolve(&tree, &lexed.tokens, src);
    // The label rules judge whole loops, so a broken parse gets none.
    if !diagnostics.iter().any(|d| d.severity == Severity::Error) {
        parser::labels(&tree, &lexed.tokens, src, &loops, &mut diagnostics);
    }
    diag::sort(&mut diagnostics);
    Parsed {
        tokens: lexed.tokens,
        tree,
        diagnostics,
        loops,
    }
}

/// Parses a whole source file: `module`, imports, then items (section 2).
pub fn parse_file(src: &str) -> Parsed {
    parse_root(src, Root::File)
}

/// Parses a list of items with no `module` line.
pub fn parse_items(src: &str) -> Parsed {
    parse_root(src, Root::Items)
}

/// Parses a list of statements, as in a block body.
pub fn parse_stmts(src: &str) -> Parsed {
    parse_root(src, Root::Stmts)
}

/// Parses an interface file, as the std signatures are written.
pub fn parse_interface(src: &str) -> Parsed {
    parse_root(src, Root::Interface)
}
