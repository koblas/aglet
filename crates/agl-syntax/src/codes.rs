//! The diagnostic code registry. Codes are stable once assigned (spec 14).
//!
//! Codes marked `provisional` were assigned by this implementation where the
//! spec leaves a gap; see docs/decisions.md.

use serde_json::{Value, json};

pub struct CodeInfo {
    pub code: &'static str,
    pub rule: &'static str,
    pub summary: &'static str,
    /// The rule, an example and the fix, as `agl explain` prints them.
    pub explain: &'static str,
    pub provisional: bool,
}

impl CodeInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "code": self.code,
            "rule": self.rule,
            "summary": self.summary,
            "explain": self.explain,
            "provisional": self.provisional,
        })
    }
}

macro_rules! codes {
    ($( $code:literal, $rule:literal, $prov:literal, $summary:literal, $explain:literal; )*) => {
        pub const ALL: &[CodeInfo] = &[
            $( CodeInfo { code: $code, rule: $rule, summary: $summary, explain: $explain, provisional: $prov }, )*
        ];
    };
}

codes! {
    "E0001", "tab-or-carriage-return", false,
        "tab or carriage return in source",
        "Source is UTF-8 with LF line endings and no tabs.\n\nExample: a file saved with CRLF line endings.\n\nFix: remove each carriage return (a lone one becomes LF). Replace each tab with two spaces, or with `\\t` inside text.";
    "E0002", "identifier-shape", false,
        "identifier has the wrong shape",
        "Values, functions, fields, labels and modules are `[a-z_][a-z0-9_]*`. Types, variants, interfaces and type parameters are `[A-Z][A-Za-z0-9]*`. Identifiers are ASCII.\n\nExample: `userId` is written `user_id`; `Http_Server` is written `HttpServer`.";
    "E0003", "unterminated-text", true,
        "text literal or interpolation is not closed on its line",
        "A text literal is one line, and so is each `{expr}` inside one. There are no multi-line text literals in 0.1.\n\nExample: `let s = \"total: {n` ends the line with both the `{` and the `\"` open.\n\nFix: close what is open, innermost first: `let s = \"total: {n}\"`.";
    "E0004", "invalid-text-escape", true,
        "invalid escape or brace in a text literal",
        "Escapes are `\\n \\t \\r \\\\ \\\" \\{ \\} \\u{HEX}`. A literal `{` or `}` is written `\\{` or `\\}`, because `{expr}` interpolates.\n\nExample: `\"set: {}\"` is written `\"set: \\{\\}\"`.";
    "E0005", "malformed-number", true,
        "malformed number literal",
        "Int literals have no leading zeros and no octal. The only radix prefixes are `0x` and `0b`. `_` separates digits but cannot lead, trail or double. Float literals need digits on both sides of the dot.\n\nExample: `1e9` is written `1.0e9`; `0o17` is written `0xF` or `15`.";
    "E0006", "unknown-literal-suffix", true,
        "unknown suffix on a number literal",
        "A Duration literal is a decimal Int literal followed at once by `ns`, `us`, `ms`, `s`, `min` or `h`. No other literal takes a suffix.\n\nExample: `5m` is written `5min`.";
    "E0007", "unexpected-character", true,
        "characters that do not begin any token",
        "Outside text literals and comments, source uses ASCII identifiers, numbers and the operators of spec section 1. Text uses double quotes. A file has no byte order mark.\n\nExample: `x = 'a'` is written `x = \"a\"`.\n\nFix: remove the characters, or write them inside a text literal or a comment.";
    "E0008", "not-utf8", true,
        "source is not valid UTF-8",
        "Source files are UTF-8. The diagnostic points at the first byte that is not.\n\nFix: re-save the file as UTF-8.";
    "E0009", "source-too-large", true,
        "source file is too large",
        "A source file holds at most 4 GiB (2^32 - 1 bytes), so that positions fit in 32 bits.\n\nFix: split the module across several files.";
    "E0050", "unexpected-token", true,
        "unexpected token",
        "The parser met a token that the grammar of spec section 2 does not allow here. The message says what was expected.\n\nExample: `let x = )` has `)` where an expression must start.";
    "E0059", "nesting-too-deep", true,
        "nesting deeper than 256 levels",
        "Brackets, blocks and type arguments may nest at most 256 levels deep. The parser stops at the first level past the limit and reports it once.\n\nFix: name an inner part with `let`, or split it into a function.";
    "E0022", "foreign-compound-assignment", false,
        "compound assignment or increment",
        "There is no compound assignment and no `++` or `--`.\n\nExample: `x += 1` is written `x = x + 1`.";
    "E0037", "foreign-reference", false,
        "reference or pointer syntax",
        "Values are not references, and there are no bitwise operators, so `&` alone is not an operator. To let a callee change a value, mark `mut` at the parameter and at the call: `fn bump(n: mut Int)` and `bump(mut count)`. Logical and is `&&`.";
    "E0042", "foreign-block-comment", true,
        "block comment",
        "There are no block comments. Comments are `//` to the end of the line; `///` documents the next item.\n\nExample: `/* note */` is written `// note`.";
}

pub fn lookup(code: &str) -> Option<&'static CodeInfo> {
    ALL.iter().find(|c| c.code == code)
}
