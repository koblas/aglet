//! Formatter stress tests (design 003, "Depth and size"): deep nesting on a
//! small stack, and output linear in the input for every left-recursive
//! chain.

use super::{FmtError, format_parsed};
use crate::parser::tests::{MAX_DEPTH, nests, small_stack};
use crate::{Root, parse_root};

fn fmt(src: &str, root: Root) -> Result<String, FmtError> {
    format_parsed(src, &parse_root(src, root), root)
}

/// Formats `src` and checks that the output is a fixed point.
fn stable(name: &str, src: &str, root: Root) -> String {
    let out = fmt(src, root).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let again = fmt(&out, root).unwrap_or_else(|e| panic!("{name}, again: {e:?}"));
    assert!(again == out, "{name}: not idempotent");
    out
}

#[test]
fn nesting_to_the_parser_limit_formats_on_a_small_stack() {
    small_stack(|| {
        for (name, src) in nests(MAX_DEPTH as usize - 1) {
            stable(name, &src, Root::Stmts);
        }
    });
}

#[test]
fn chains_format_in_linear_size() {
    small_stack(|| {
        let n = 20_000;
        let cases = [
            (
                "binary",
                format!("let x = a{}", " + a".repeat(n)),
                Root::Stmts,
            ),
            ("calls", format!("let x = f{}", "()".repeat(n)), Root::Stmts),
            (
                "fields",
                format!("let x = a{}", ".b".repeat(n)),
                Root::Stmts,
            ),
            (
                "methods",
                format!("let x = a{}", ".b(c)?".repeat(n)),
                Root::Stmts,
            ),
            (
                "else if",
                format!("if a {{ 1 }}{} else {{ 2 }}", " else if a { 1 }".repeat(n)),
                Root::Stmts,
            ),
            (
                "union",
                format!("let x: A{} = y", " | A".repeat(n)),
                Root::Stmts,
            ),
            ("sum", format!("type T ={}", " | A".repeat(n)), Root::Items),
            (
                "sum with fields",
                format!("type T = | B(x: Int){}", " | A".repeat(n)),
                Root::Items,
            ),
        ];
        for (name, src, root) in cases {
            let out = stable(name, &src, root);
            assert!(
                out.len() <= 4 * src.len(),
                "{name}: {} bytes of output for {} of input",
                out.len(),
                src.len()
            );
        }
    });
}

/// A call with many lambda arguments: deciding which is the trailing one
/// (F-20) costs O(1) per lambda, so this finishes quickly; the output is
/// stable and linear in the input.
#[test]
fn many_lambda_arguments_format_in_linear_size() {
    let n = 16_000;
    let src = format!("let x = f({})", "fn() { 1 }, ".repeat(n));
    let out = stable("lambdas", &src, Root::Stmts);
    assert!(
        out.len() <= 4 * src.len(),
        "{} bytes for {}",
        out.len(),
        src.len()
    );
}

/// An operand that holds a forced line break (phase B's open risk): the
/// layout is stable and passes the self-check.
#[test]
fn an_operand_with_a_hard_line_is_stable() {
    for src in [
        "let x = match a {\n  _ => b,\n} + 1",
        "let x = 1 + match a {\n  _ => b,\n}",
        "let x = f(match a {\n  _ => b,\n}, c)",
        "let x = (match a {\n  _ => b,\n}).f().g()",
    ] {
        let out = stable(src, src, Root::Stmts);
        eprintln!("{out}");
    }
}

#[test]
fn statement_roots_keep_one_blank_line() {
    let out = stable(
        "stmts",
        "let a = 1\n\n\n\nlet b = 2\nf(a, b)\n",
        Root::Stmts,
    );
    assert_eq!(out, "let a = 1\n\nlet b = 2\nf(a, b)\n");
}

/// A comment between an owner and its `.` keeps its place.
#[test]
fn a_comment_after_an_owner_is_stable() {
    let src = "fn Pair<T> // c\n  .show(self) -> Int { 1 }\n\nlet Money\n  .zero: Int = 1\n";
    let out = stable("owner", src, Root::Items);
    assert_eq!(
        out,
        "fn Pair<T> // c\n  .show(self)\n  -> Int\n{ 1 }\n\nlet Money.zero: Int = 1\n"
    );
}
