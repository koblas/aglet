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
    "E0010", "not-canonical", false,
        "not in canonical form",
        "Every file has one layout, the one `agl fmt` prints (spec section 14): two-space indent, 100 columns, imports sorted with `std` first, one blank line between items, a list on one line when it fits and otherwise one element per line with a trailing comma, no redundant parentheses. The diagnostic points at the first place the file differs.\n\nExample: `fn f(a:Int)->Int{a}`.\n\nFix: run `agl fmt`, or `agl fix`, which applies this diagnostic's safe fix.";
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
    "E0051", "unclosed-delimiter", true,
        "unclosed delimiter",
        "Every `(`, `[`, `{` and type-argument `<` is closed by its partner. The diagnostic points at the opener that is never closed: the input ended, an enclosing bracket closed first, or a line starting with an item or statement keyword began inside it.\n\nExample: `g(a` followed by a line `let b = 1`.\n\nFix: add the closer where the bracketed text ends: `g(a)`.";
    "E0052", "chained-comparison", true,
        "chained comparison",
        "Comparisons do not chain. `a < b < c` would compare a `Bool` with `c`. `a<b>(c)` is the same mistake when `b` is a value, since type arguments are types.\n\nExample: `lo < x < hi`.\n\nFix: compare each pair and join them, `lo < x && x < hi`. If a comparison really is an operand, parenthesise it: `(a < b) == c`.";
    "E0053", "match-arm-comma", true,
        "match arm missing its `,`",
        "Every match arm ends with `,`, the last one included. A line end does not end an arm, so `0 => a` followed by a line `-1 => b,` would otherwise read as `a - 1`.\n\nExample: `Some(v) => v` with no comma.\n\nFix: add `,` after the arm.";
    "E0054", "module-line", true,
        "`module` line missing or not first",
        "A source file starts with `module path`, then its imports, then its items.\n\nExample: a file that starts with `import std.text`.\n\nFix: add the file's `module` line before everything else.";
    "E0055", "expect-outside-test", true,
        "`expect` or `forall` outside a test",
        "`expect` and `forall` state what a test or a law checks. They appear only in the body of a `test` or a `law`. Ordinary code checks with `assert` or a contract.\n\nExample: `expect x > 0` inside a `fn`.\n\nFix: use `assert x > 0, \"why\"`, or a `requires` clause, or move the check into a test.";
    "E0056", "type-alias", true,
        "type alias",
        "`type X = …` declares a new type: a record, a sum, a newtype (`new T`) or a refinement. There are no aliases, and a sum with one variant is written with its leading `|`.\n\nExample: `type Id = Int`, or `type Q = Priced(total: Money)`.\n\nFix: `type Id = new Int` for a distinct type, or `type Q = | Priced(total: Money)` for a one-variant sum.";
    "E0057", "assign-to-non-place", true,
        "assignment to something that is not a place",
        "The left side of `=` is a place: a variable or `self`, followed by any number of `.field`.\n\nExample: `f(x) = 1`, or `xs.get(0) = 1`.\n\nFix: assign to a variable or a field, or build a new value with a method.";
    "E0058", "range-bound-missing", true,
        "range without both bounds",
        "Ranges in `for` headers and in patterns have both bounds. Only a refinement may leave one out, as in `Int in 0..`.\n\nExample: `for i in 0.. { … }`.\n\nFix: give the missing bound: `for i in 0..n { … }`.";
    "E0059", "nesting-too-deep", true,
        "nesting deeper than 256 levels",
        "Brackets, blocks and type arguments may nest at most 256 levels deep. The parser stops at the first level past the limit and reports it once.\n\nFix: name an inner part with `let`, or split it into a function.";
    "E0060", "stray-doc-comment", true,
        "doc comment with nothing to document",
        "A `///` line documents the item, member, variant or field that follows it. Before a `test` or a `bench`, inside a block, or at the end of a file it documents nothing.\n\nExample: `/// checks parsing` above `test parse_ok { … }`.\n\nFix: make it a plain comment, `//`.";
    "E0020", "foreign-exceptions", false,
        "exceptions",
        "There are no exceptions: no `try`, `catch` or `throw`.\n\nExample: `try { f() } catch (e) { … }`.\n\nFix: return a `Result` and propagate errors with `?`.";
    "E0023", "foreign-c-for", false,
        "C-style loop",
        "There is no C-style `for` and no `range(n)`.\n\nExample: `for (i = 0; i < n; i = i + 1) { … }`.\n\nFix: `for i in 0..n { … }`.";
    "E0024", "foreign-let-mut", false,
        "`let mut`",
        "`let` bindings never change; a variable that changes is declared with `var`.\n\nExample: `let mut x = 0`.\n\nFix: `var x = 0`.";
    "E0025", "foreign-class", false,
        "class or inheritance",
        "There are no classes, no `this` and no inheritance.\n\nExample: `class Point extends Shape { … }`.\n\nFix: declare data with `type`, methods with `impl`, and refer to the receiver as `self`.";
    "E0026", "foreign-ternary", false,
        "ternary operator",
        "There is no `c ? a : b`; `if` is an expression.\n\nExample: `let m = a > b ? a : b`.\n\nFix: `let m = if a > b { a } else { b }`.";
    "E0027", "foreign-async", false,
        "`async` or `await`",
        "There is no `async` and no `await`. Effects are capabilities passed as values.\n\nExample: `let r = await fetch(url)`.\n\nFix: call the function and pass it `Io`: `let r = fetch(io, url)`.";
    "E0029", "foreign-print", false,
        "macro or print call",
        "There are no macros, and printing goes through a capability.\n\nExample: `println!(\"hi\")`.\n\nFix: `io.console.print(\"hi\")`, or `io.log.info(\"hi\")`.";
    "E0030", "foreign-import", false,
        "import form",
        "An import names a module, and its members are used through the module name. There is no renaming, no selective import and no glob.\n\nExample: `import std.text as t`, `from std import text`, `use std::text::*`.\n\nFix: `import std.text`, then write `text.name`.";
    "E0031", "foreign-semicolon", false,
        "semicolon",
        "A statement ends at the end of its line. There are no semicolons.\n\nExample: `let x = 1;`.\n\nFix: remove the `;`. Two statements on one line go on two lines.";
    "E0032", "foreign-index", false,
        "indexing with brackets",
        "There is no `xs[i]`. Lookups that can fail return an `Option`.\n\nExample: `xs[i] = 5`.\n\nFix: `xs.get(i)` to read, and the collection's update method to change.";
    "E0033", "foreign-switch", false,
        "`switch` or `case`",
        "There is no `switch` and no `case`.\n\nExample: `switch x { case 1: … }`.\n\nFix: `match x { 1 => …, _ => …, }`.";
    "E0034", "foreign-new", false,
        "`new` in an expression",
        "Values are built by calling the constructor; there is no `new`.\n\nExample: `new Point(x: 1, y: 2)`.\n\nFix: `Point(x: 1, y: 2)`.";
    "E0035", "foreign-lambda", false,
        "foreign lambda syntax",
        "A function value is written `fn(x) { … }`. There is no `x => …`, `|x| …` or `lambda x:`.\n\nExample: `xs.map(x => x + 1)`.\n\nFix: `xs.map(fn(x) { x + 1 })`.";
    "E0036", "foreign-fn-keyword", false,
        "foreign function keyword",
        "Functions are declared with `fn`, not `func`, `def` or `function`.\n\nExample: `def area(r):`.\n\nFix: `fn area(r: Float) -> Float { … }`.";
    "E0039", "foreign-if-let", false,
        "`if let`",
        "There is no `if let`; matching is done with `match`.\n\nExample: `if let Some(x) = e { … }`.\n\nFix: `match e { Some(x) => …, None => …, }`.";
    "E0041", "foreign-yield", false,
        "`yield`",
        "There are no generators and no `yield`.\n\nExample: `yield x`.\n\nFix: return a `Seq` built with `Seq.unfold`.";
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
