//! The diagnostic code registry. Codes are stable once assigned (spec 14).
//!
//! Codes marked `provisional` were assigned by this implementation where the
//! spec leaves a gap; see docs/decisions.md.

pub struct CodeInfo {
    pub code: &'static str,
    pub rule: &'static str,
    pub summary: &'static str,
    pub explain: &'static str,
    pub provisional: bool,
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
        "Source is UTF-8 with LF line endings and no tabs.\n\nFix: replace each tab with two spaces (or `\\t` inside text), and remove each carriage return.";
    "E0002", "identifier-shape", false,
        "identifier has the wrong shape",
        "Values, functions, fields, labels and modules are `[a-z_][a-z0-9_]*`. Types, variants, interfaces and type parameters are `[A-Z][A-Za-z0-9]*`.\n\nExample: `userId` is written `user_id`; `Http_Server` is written `HttpServer`.";
    "E0003", "unterminated-text", true,
        "text literal is not closed on its line",
        "A text literal is one line. Close it with `\"` before the end of the line. There are no multi-line text literals in 0.1.";
    "E0004", "invalid-text-escape", true,
        "invalid escape or brace in a text literal",
        "Escapes are `\\n \\t \\r \\\\ \\\" \\{ \\} \\u{HEX}`. A literal `{` or `}` is written `\\{` or `\\}`, because `{expr}` interpolates.";
    "E0005", "malformed-number", true,
        "malformed number literal",
        "Int literals have no leading zeros and no octal; `_` separates digits but cannot lead, trail or double. Float literals need digits on both sides of the dot, as in `1.0e9`.";
    "E0006", "unknown-literal-suffix", true,
        "unknown suffix on a number literal",
        "A Duration literal is an Int literal followed at once by `ns`, `us`, `ms`, `s`, `min` or `h`. Minutes are `min`: write `5min`, not `5m`.";
    "E0007", "unexpected-character", true,
        "character not allowed here",
        "This character does not begin any token. Outside text literals and comments, source uses ASCII identifiers, numbers and the operators listed in spec section 1.";
    "E0022", "foreign-compound-assignment", false,
        "compound assignment or increment",
        "There is no compound assignment and no `++`/`--`.\n\nWrite `x = x + 1`.";
    "E0037", "foreign-reference", false,
        "reference or pointer syntax",
        "Values are not references. To let a callee change a value, mark `mut` at the parameter and at the call: `fn bump(n: mut Int)` and `bump(mut count)`.";
}

pub fn lookup(code: &str) -> Option<&'static CodeInfo> {
    ALL.iter().find(|c| c.code == code)
}
