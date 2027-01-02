//! The diagnostic registry (spec section 14, "Diagnostic names"). A diagnostic
//! is identified by its name: three or four words, area, subject, problem.
//! Names are stable once released, and a retired name is never used again.
//! docs/diagnostic-names.md maps each name to the numeric code it replaced.
//!
//! Names marked `provisional` cover a cause the spec does not assign; see
//! docs/decisions.md.

use serde_json::{Value, json};

/// `foreign-test-form`'s advice for a foreign test form, shared by the lexer (`#[test]`),
/// the parser's idioms and the checker's unknown names.
pub const TEST_ADVICE: &str = "a test is a function, `fn test_name(t: Test)`, in a `_test.agl` \
     file beside the module's files; check with `t.equal(got, want: w)`";

pub struct CodeInfo {
    /// The diagnostic's name, as `code` in the output and `agl explain <name>`.
    pub code: &'static str,
    pub summary: &'static str,
    /// The rule, an example and the fix, as `agl explain` prints them.
    pub explain: &'static str,
    pub provisional: bool,
}

impl CodeInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "code": self.code,
            "summary": self.summary,
            "explain": self.explain,
            "provisional": self.provisional,
        })
    }
}

macro_rules! codes {
    ($( $code:literal, $prov:literal, $summary:literal, $explain:literal; )*) => {
        pub const ALL: &[CodeInfo] = &[
            $( CodeInfo { code: $code, summary: $summary, explain: $explain, provisional: $prov }, )*
        ];
    };
}

codes! {
    "lex-whitespace-forbidden", false,
        "tab or carriage return in source",
        "Source is UTF-8 with LF line endings and no tabs.\n\nExample: a file saved with CRLF line endings.\n\nFix: remove each carriage return (a lone one becomes LF). Replace each tab with two spaces, or with `\\t` inside text.";
    "lex-identifier-invalid", false,
        "identifier has the wrong shape",
        "Values, functions, fields, labels and modules are `[a-z_][a-z0-9_]*`. Types, variants, interfaces and type parameters are `[A-Z][A-Za-z0-9]*`. Identifiers are ASCII.\n\nExample: `userId` is written `user_id`; `Http_Server` is written `HttpServer`.";
    "lex-number-suffix-invalid", false,
        "letter directly after a number",
        "A number literal ends at its last digit. A letter glued to it is not a unit or a type marker: there are no unit suffixes, and a duration is a library value. The letters of a number's own spelling (`0x`, `0b`, hex digits, the exponent `e`) are not affected.\n\nExample: `800ms` is written `time.ms(800)`; `5kg` needs a type of its own.\n\nFix: for a time unit, call the `std.time` constructor (`time.ns`, `time.us`, `time.ms`, `time.seconds`, `time.minutes`, `time.hours`).";
    "lex-escape-invalid", false,
        "unknown or malformed escape in a string or character literal",
        "Escapes are the same in every string form: `\\n \\t \\r \\\\ \\\" \\{ \\} \\u{HEX}`. A character literal takes `\\n \\t \\r \\\\ \\' \\u{HEX}`: `\"`, `{` and `}` are written as themselves there. A backslash followed by any other character is an error, and so is a `\\u` that is not `\\u{HEX}` with one to six hex digits naming a Unicode scalar value.\n\nExample: `\"\\q\"`, `\"\\u12\"`, or `\"\\u{D800}\"`.\n\nFix: write one of the listed escapes, or `\\\\` for a literal backslash.";
    "lex-brace-not-escaped", false,
        "bare `}` in an `f` literal",
        "In an `f` literal `{` opens a placeholder, so a literal brace is written `\\{` or `\\}`. A `}` that closes no placeholder is an error.\n\nExample: `f\"set: }\"`.\n\nFix: escape the brace, `f\"set: \\}\"`. The safe fix does so.";
    "lex-string-not-closed", false,
        "line break in a one-line string literal",
        "A one-line literal ends on the line where it starts. The diagnostic points at the opening quote, so a missing quote is found where it happens.\n\nExample: `let s = \"total` with no closing quote.\n\nFix: close the literal on its line, or write a `\"\"\"` block for text over several lines.";
    "lex-placeholder-missing", false,
        "`f` literal with no placeholder",
        "Only an `f` literal embeds values, and one that embeds none has a plain spelling. Each string has one valid spelling.\n\nExample: `f\"total\"` is written `\"total\"`.\n\nFix: remove the `f` (safe).";
    "lex-placeholder-invalid", false,
        "placeholder is not a simple expression",
        "A placeholder `{expr}` holds one expression on one line, with no string or character literal, no brace and no comment inside. It is not empty, and it is not more than one expression. There are no format options.\n\nExample: `f\"{m.get(\"k\")}\"`, `f\"{}\"`, `f\"{if a { b } else { c }}\"`.\n\nFix: bind the value to a name first, then embed the name: `let v = m.get(\"k\")` and `f\"{v}\"`.";
    "lex-placeholder-not-closed", false,
        "placeholder is not closed on its line",
        "A placeholder `{expr}` opens and closes on the same line. In a block string it may not run on across more than a few lines either.\n\nExample: `f\"total: {n\"`.\n\nFix: close the placeholder with `}`, or bind the value to a name first and embed the name.";
    "lex-closing-delimiter-misplaced", false,
        "block closing delimiter not on the last content line",
        "A `\"\"\"` block's closing delimiter follows the last character of its content, on the same line, so the string visibly ends there. A closing delimiter on a line of its own would make the line break before it read as part of the string. A string that ends in a line break writes `\\n` before the delimiter.

Example: a block whose last line is `    \"\"\"`.

Fix: join the delimiter onto the last content line (safe).";
    "lex-source-oversized", true,
        "source file is too large",
        "A source file holds at most 4 GiB (2^32 - 1 bytes), so that positions fit in 32 bits.\n\nFix: split the module across several files.";
    "lex-literal-prefix-invalid", true,
        "unknown string literal prefix",
        "`f` is the only literal prefix, and it must touch the opening quote. There are no raw, byte or other prefixed strings, and no prefixed characters.\n\nExample: `r\"\\d+\"`, `b\"abc\"` or `b'a'`.\n\nFix: write a plain literal and escape what needs escaping (`\"\\\\d+\"`), or use `Bytes` functions for bytes. The code point of a character is `Int('a')`.";
    "lex-block-not-closed", true,
        "block string is not closed",
        "A `\"\"\"` block runs until the next `\"\"\"`. The input ended first, so the rest of the file was read as the block.\n\nFix: add the closing `\"\"\"` on its own line after the last content line.";
    "lex-opening-delimiter-misplaced", true,
        "block string's opening delimiter does not end its line",
        "The opening `\"\"\"` (or `f\"\"\"`) of a block ends its line, and the content starts on the next line. Text after it on the same line is an error.\n\nExample: `\"\"\"text` followed by more lines.\n\nFix: start the content on the line after the opening delimiter.";
    "lex-block-not-multiline", true,
        "block string written on one line",
        "A block always spans lines. A string whose opening and closing `\"\"\"` are on the same line is an error; a string on one line is written with single double quotes.\n\nExample: `\"\"\"one line\"\"\"`.\n\nFix: write the string as `\"one line\"`, or put the content on its own lines between the delimiters.";
    "lex-encoding-invalid", true,
        "source is not valid UTF-8",
        "Source files are UTF-8. The diagnostic points at the first byte that is not.\n\nFix: re-save the file as UTF-8.";
    "lex-character-invalid", true,
        "characters that do not begin any token",
        "Outside string literals and comments, source uses ASCII identifiers, numbers and the operators of spec section 1. Strings use double quotes. A character that starts none of these is an error, and a run of them is reported once.\n\nExample: `let x = 1 @ 2` has `@` where no token can start.\n\nFix: remove the characters, or write them inside a string literal or a comment.";
    "lex-bom-forbidden", true,
        "byte order mark at the start of the source",
        "A source file is UTF-8 without a byte order mark.\n\nExample: a file whose first character is U+FEFF.\n\nFix: remove the mark. The safe fix removes it.";
    "lex-single-quote-forbidden", false,
        "single quotes around no character or several",
        "Single quotes hold exactly one character, a `Char`: `'a'`, `'\\n'` or `'\\u{E9}'`. Text of any other length is a string, and strings use double quotes.\n\nExample: `x = 'ab'` is written `x = \"ab\"`, and `''` is written `\"\"`.\n\nFix: write the text between double quotes. The fix does so, unless the text has an escape that AGL does not have. It is a safe fix, or a review fix when a quote before it on the line is not closed. The character `'` itself is written `'\\''`.";
    "lex-char-not-closed", false,
        "character literal is not closed",
        "A `'` starts a character literal: one character or one escape, and then a closing `'` on the same line. The diagnostic points at the opening quote.\n\nExample: `let c = 'a`, or `['a, 'b']`, whose second quote starts a literal of its own.\n\nFix: close the literal after its character, as in `'a'`, or write text between double quotes.";
    "lex-number-invalid", true,
        "malformed number literal",
        "Int literals have no octal form, and the only radix prefixes are `0x` and `0b`. A prefix is followed by digits of its radix, and a binary literal has only `0` and `1`. Float literals need digits on both sides of the dot, so an exponent follows a fraction.\n\nExample: `0x`, `0b12`, or `1e9`.\n\nFix: write digits of the radix after the prefix. `1e9` is written `1.0e9`; the safe fix does so.";
    "lex-number-not-canonical", true,
        "number literal spelled in a non-canonical way",
        "An Int literal has no leading zeros, and `_` separates digits but cannot lead, trail or double. A literal spelled otherwise is read as written but reported.\n\nExample: `0755`, `1__000`, or `1_`.\n\nFix: write the canonical spelling: `755`, `1_000`, `1`. The fix for a stray `_` is safe; dropping a leading zero is a review fix, since `0755` may have been meant as octal, which does not exist.";
    "format-file-not-canonical", false,
        "not in canonical form",
        "Every file has one layout, the one `agl fmt` prints (spec section 14): two-space indent, 100 columns, imports sorted with `std` first, one blank line between items, a list on one line when it fits and otherwise one element per line with a trailing comma, no redundant parentheses. The diagnostic points at the first place the file differs.\n\nExample: `fn f(a:Int)->Int{a}`.\n\nFix: run `agl fmt`, or `agl fix`, which applies this diagnostic's safe fix.";
    "format-conversion-redundant", false,
        "conversion to the type the value already has",
        "A conversion `T(x)` whose argument already has type `T` converts nothing, and canonical form leaves it out.\n\nExample: `let n: Int = 1\\nlet m = Int(n)`.\n\nFix: remove the conversion, `let m = n`. `agl fix` applies this diagnostic's safe fix; `agl fmt` changes layout only.";
    "format-literal-conversion-redundant", false,
        "conversion of a literal; the type belongs on the binding",
        "A literal is not converted. Where a conversion only gives a literal its type, the type is written on the binding, or the context gives it.\n\nExample: `let x = Float(1)`.\n\nFix: write the type on the binding, `let x: Float = 1`. Where the conversion is the whole value of a binding, the safe fix does so; elsewhere let the context give the literal its type.";
    "format-loop-condition-redundant", false,
        "`while true` instead of `for`",
        "The loop with no condition is `for { }`. A `while` whose condition is the literal `true` says the same thing with a condition that is never false, and canonical form leaves it out.\n\nExample: `while true { … }`.\n\nFix: `for { … }`. `agl fix` applies this diagnostic's safe fix, which keeps a label; `agl fmt` changes layout only.";
    "format-return-redundant", false,
        "body that is only `return e`",
        "A function's or a closure's body that is only `return e` returns `e` without the keyword: the final expression of a body with no other statement is its result.\n\nExample: `fn double(n: Int) -> Int { return n * 2 }`.\n\nFix: `fn double(n: Int) -> Int { n * 2 }`. `agl fix` applies this diagnostic's safe fix; `agl fmt` changes layout only. A `return` inside an `if`, a `match` arm or a longer body stays.";
    "format-negated-test-redundant", false,
        "negated `Option` or `Result` test",
        "`Option` has `is_some` and `is_none`, and `Result` has `is_ok` and `is_err`, so a test is never negated with `!`: the other test says it directly.\n\nExample: `!x.is_some()`.\n\nFix: `x.is_none()`. `agl fix` applies this diagnostic's safe fix; `agl fmt` changes layout only. A type's own `is_some` is not one of these.";
    "format-element-copy-redundant", false,
        "item taken out of a collection, changed and put back",
        "`get` gives a copy of an item, so changing a collection in that copy and putting it back copies the collection whole each time. `update` changes the item where it sits. This is reported where the get, the changes and the put stand next to each other and name the same collection and key.\n\nExample: `var g = m.get(k)?`, `g.push(x)`, `m.insert(k, g)` on three lines.\n\nFix: `m.update(k, fn(mut g) { g.push(x) })?`. `update` gives `None` for a missing key or index, so a `get` with `.or([])` becomes `if !m.has(k) { m.insert(k, []) }` before it. `agl fix` applies the safe fix. It is a review fix when a trap between the get and the put could leave the collection in another state than before, or when the item can hold a handle or a function value.";
    "foreign-try-catch", false,
        "exceptions",
        "There are no exceptions: no `try`, `catch` or `throw`.\n\nExample: `try { f() } catch (e) { … }`.\n\nFix: return a `Result` and propagate errors with `?`.";
    "foreign-null-value", false,
        "`null`, `nil` or `undefined`",
        "There is no null value. A value that may be absent has type `Option<T>`, and is `Some(x)` or `None`.\n\nExample: `return null`.\n\nFix: return `None` from a function whose result is an `Option`.";
    "foreign-compound-assignment", false,
        "compound assignment or increment",
        "There is no compound assignment and no `++` or `--`.\n\nExample: `x += 1` is written `x = x + 1`.";
    "foreign-c-for-loop", false,
        "C-style loop",
        "There is no C-style `for` and no `range(n)`.\n\nExample: `for (i = 0; i < n; i = i + 1) { … }`.\n\nFix: `for i in 0..<n { … }`.";
    "foreign-let-mut", false,
        "`let mut`",
        "`let` bindings never change; a variable that changes is declared with `var`.\n\nExample: `let mut x = 0`.\n\nFix: `var x = 0`.";
    "foreign-class-inheritance", false,
        "class or inheritance",
        "There are no classes, no `this` and no inheritance.\n\nExample: `class Point extends Shape { … }`.\n\nFix: declare data with `type` and each method as a function that names the type, `fn Point.area(self)`, and refer to the receiver as `self`.";
    "foreign-ternary-operator", false,
        "ternary operator",
        "There is no `c ? a : b`; `if` is an expression.\n\nExample: `let m = a > b ? a : b`.\n\nFix: `let m = if a > b { a } else { b }`.";
    "foreign-async-await", false,
        "`async` or `await`",
        "There is no `async` and no `await`. Effects are capabilities passed as values.\n\nExample: `let r = await fetch(url)`.\n\nFix: call the function and pass it `Io`: `let r = fetch(io, url)`.";
    "foreign-unwrap-call", false,
        "`.unwrap()` or `.expect(…)`",
        "There is no `.unwrap()` and no `.expect(…)`: a value that may be absent or an error is taken apart, never assumed.\n\nExample: `let port = parse(text).unwrap()`.\n\nFix: `match` on it, propagate it with `?`, or give an `Option` a default with `.or(…)`.";
    "foreign-print-call", false,
        "macro or print call",
        "There are no macros, and printing goes through a capability.\n\nExample: `println!(\"hi\")`.\n\nFix: `io.console.print(\"hi\")`, or `io.log.info(\"hi\")`.";
    "foreign-from-import", false,
        "import form",
        "An import names a module, and its members are used through the module's qualifier. There is no selective import and no glob.\n\nExample: `from std import string`, `use std::string::*`.\n\nFix: `import std.string`, then write `string.name`.";
    "foreign-statement-semicolon", false,
        "semicolon",
        "A statement ends at the end of its line. There are no semicolons.\n\nExample: `let x = 1;`.\n\nFix: remove the `;`. Two statements on one line go on two lines.";
    "foreign-bracket-index", false,
        "indexing with brackets",
        "There is no `xs[i]`. Lookups that can fail return an `Option`.\n\nExample: `xs[i] = 5`.\n\nFix: `xs.get(i)` to read, and the collection's update method to change.";
    "foreign-switch-case", false,
        "`switch` or `case`",
        "There is no `switch` and no `case`.\n\nExample: `switch x { case 1: … }`.\n\nFix: `match x { 1 => …, _ => …, }`.";
    "foreign-new-operator", false,
        "`new` in an expression",
        "Values are built by calling the constructor; there is no `new`.\n\nExample: `new Point(x: 1, y: 2)`.\n\nFix: `Point(x: 1, y: 2)`.";
    "foreign-arrow-lambda", false,
        "foreign lambda syntax",
        "A function value is written `fn(x) { … }`. There is no `x => …`, `|x| …` or `lambda x:`.\n\nExample: `xs.map(x => x + 1)`.\n\nFix: `xs.map(fn(x) { x + 1 })`.";
    "foreign-function-keyword", false,
        "foreign function keyword",
        "Functions are declared with `fn`, not `func`, `def` or `function`.\n\nExample: `def area(r):`.\n\nFix: `fn area(r: Float) -> Float { … }`.";
    "foreign-reference-pointer", false,
        "reference or pointer syntax",
        "Values are not references, and there are no bitwise operators, so `&` alone is not an operator. To let a callee change a value, mark `mut` at the parameter and at the call: `fn bump(n: mut Int)` and `bump(mut count)`. Logical and is `&&`.";
    "foreign-string-plus", false,
        "string concatenation with `+`",
        "`String` has no `+`. Values are embedded with an `f` literal, and a list of strings is joined with `string.concat` or `string.join`.\n\nExample: `\"total: \" + n`.\n\nFix: `f\"total: {n}\"`.";
    "foreign-if-let", false,
        "`if let`",
        "There is no `if let`. An early exit uses `guard let`; anything else uses `match`.\n\nExample: `if let Some(x) = e { … }`.\n\nFix: `guard let Some(x) = e else { return … }`, or `match e { Some(x) => …, None => …, }`.";
    "foreign-iterator-method", false,
        "`.iter()`, `.collect()` or `.take(n)`",
        "There are no iterators. A lazy sequence is a `Seq`: `xs.seq()` starts one, `.to_list()` ends one, and `.limit(n)` keeps the first `n` values.\n\nExample: `xs.iter().take(3).collect()`.\n\nFix: `xs.seq().limit(3).to_list()`.";
    "foreign-yield-statement", false,
        "`yield`",
        "There are no generators and no `yield`.\n\nExample: `yield x`.\n\nFix: return a `Seq` built with `Seq.unfold`.";
    "foreign-interpolation-syntax", false,
        "foreign interpolation or format syntax",
        "Values are embedded with an `f` literal and `{expr}` placeholders. There is no `${x}`, `\\(x)`, `format!`, `%` formatting, and there are no backtick strings.\n\nExample: `` `cost ${price}` ``, `\"%d\" % n`, `format!(\"{}\", x)`.\n\nFix: `f\"cost {price}\"`.";
    "foreign-test-form", false,
        "foreign test form",
        "A test is an ordinary private function whose name starts with `test_` and whose only parameter has type `Test`, conventionally named `t`, in a test file: a `*_test.agl` file beside the module's other files, or a file under `spec/`. There is no `test` block, no `expect`, no `#[test]` attribute, no `assert_eq!` and no `func TestX(t *testing.T)`.\n\nExample: `test \"adds\" { expect add(1, 2) == 3 }`.\n\nFix: in `src/calc/calc_test.agl`, write `fn test_adds(t: Test) { t.equal(add(1, 2), want: 3) }`. `t.check(that: c, reason: \"…\")` checks what `equal` cannot say.";
    "foreign-endless-loop", false,
        "foreign endless loop",
        "The loop with no condition is `for { }`. It repeats until a `break` or a `return` leaves it. There is no `loop` keyword, no `while (true)` and no `for (;;)`, and `while true` is not canonical (`format-loop-condition-redundant`).\n\nExample: `loop { … }`.\n\nFix: `for { … }`.";
    "foreign-block-comment", true,
        "block comment",
        "There are no block comments. Comments are `//` to the end of the line; `///` documents the next item.\n\nExample: `/* note */` is written `// note`.";
    "syntax-token-unexpected", true,
        "unexpected token",
        "The parser met a token that the grammar of spec section 2 does not allow here. The message says what was expected.\n\nExample: `let x = )` has `)` where an expression must start.\n\nFix: write what the message says was expected, or remove the token.";
    "syntax-parser-stalled", true,
        "parser made no progress",
        "An internal guard: the parser stopped making progress at this point and the input after it was not parsed. It reports a defect in the compiler, not in the program.\n\nExample: none; no valid or invalid program is meant to reach it.\n\nFix: report the input that triggers it as a compiler bug. Fixing the other errors in the file may let the parse go on.";
    "syntax-rest-pattern-misplaced", true,
        "`..` in a constructor pattern or a record update is misplaced",
        "`..` stands for the remaining fields, in a constructor pattern and in a record update `Config(port: 8080, ..base)`. So it comes last, once, and at least one field comes before it.\n\nExample: `Point(.., y)` or `Point(..)` as a pattern, `Config(..base, port: 1)` or `Config(..base)` as a call.\n\nFix: move it to the end, `Point(y, ..)` and `Config(port: 1, ..base)`. When no field comes before it, drop it, name the fields, or use the base itself.";
    "syntax-tuple-element-missing", true,
        "tuple with one element",
        "A tuple has two or more elements. A single element in parentheses takes no trailing comma, and a tuple pattern with one element is written without parentheses.\n\nExample: `(x,)` as an expression, or `let (a) = pair` as a pattern.\n\nFix: write `(x)` or `x`; in a pattern, write the pattern without parentheses. Add the missing element if a tuple was meant.";
    "syntax-attribute-forbidden", false,
        "attribute where it cannot sit",
        "An attribute sits only on the declarations its table names: `@deprecated` on a function, a method or a type, `@noalloc` and `@notrap` on a function or a method, `@budget` on a bench, and `@trusted_pure` on a `foreign fn` whose signature has no `Foreign` and no foreign resource type. It never sits on a statement, an expression, a field, a variant, an interface member, an `impl`, an interface, a `let` constant or a foreign resource type, and a declaration carries each attribute once.\n\nExample: `@noalloc` above `type Pair = { a: Int }`, or `@deprecated` written twice above one function.\n\nFix: move the attribute to a declaration it fits, or remove it.";
    "syntax-attribute-spelling-stale", false,
        "old spelling of an attribute",
        "`deprecated use f`, a `noalloc` clause and `bench \"n\" budget(...)` are the earlier spellings of `@deprecated`, `@noalloc` and `@budget`.\n\nExample: `fn sum(xs: List<Int>) -> Int noalloc { … }`.\n\nFix: `@noalloc` on the line above the function, the clause removed (safe; `agl fix` applies it). `deprecated use f` becomes `@deprecated(\"use f\")` and the body is kept.";
    "syntax-closing-angle-ambiguous", true,
        "`>=` closes type arguments without a space",
        "The lexer reads the longest operator, so `>` followed directly by `=` after type arguments is read as `>=`. A `>` that closes type arguments or parameters needs a space before the `=`.\n\nExample: `let x: List<Int>= xs`.\n\nFix: write a space between `>` and `=`, `let x: List<Int> = xs`. The safe fix does so.";
    "syntax-range-value-forbidden", true,
        "range used as a value",
        "A range is not a value. Ranges appear only in `for` headers, patterns and refinements.\n\nExample: `let r = 0..<10`.\n\nFix: use the range where one is allowed, as in `for i in 0..<10 { ... }`, or build the values you need.";
    "syntax-literal-not-plain", true,
        "literal that must be plain embeds values",
        "Some strings are constants: a foreign symbol, a test or bench name, a literal pattern. They must be plain string literals and cannot embed values with an `f` literal placeholder.\n\nExample: `test f\"case {n}\" { ... }`.\n\nFix: write a plain string, `test \"case\" { ... }`.";
    "syntax-select-else-misplaced", true,
        "`else` arm of a `select` is not last, or is repeated",
        "The arms of a `select` other than `else` are tried in no order, so `else` is written last and only once; each `select` has one spelling.\n\nExample: a `select` with `else => a` followed by another arm, or with two `else` arms.\n\nFix: move the `else` arm to the end, and keep only one.";
    "syntax-string-prefix-detached", true,
        "`f` prefix separated from its quote",
        "The `f` prefix of a string literal touches its opening quote: `f\"...\"`. A space between them makes `f` a name and the string a separate token.\n\nExample: `f \"{x}\"`.\n\nFix: remove the space, `f\"{x}\"`. The fix is a review fix, since a function named `f` could have been meant.";
    "syntax-guard-error-missing", true,
        "`guard let Ok(...)` names no error after `else`",
        "A `guard let Ok(...)` has an error to handle, so its `else` names it: `else problem { ... }`, or `else _ { ... }` when the block leaves with another error.\n\nExample: `guard let Ok(v) = parse(s) else { return }`.\n\nFix: name the error and use it, `else problem { ... }`, or write `_` and return another error, `else _ { return Err(BadInput) }`. A `_` that drops the error is match-error-ignored. There is no automatic fix, since what to do with the error is the writer's decision.";
    "syntax-guard-error-forbidden", true,
        "`guard let Some(...)` names an error after `else`",
        "A `guard let Some(...)` has no error to name, so its `else` takes a block only.\n\nExample: `guard let Some(v) = find(k) else miss { return }`.\n\nFix: write `else { ... }`. The fix is a review fix, since the block may use the name.";
    "syntax-impl-block-forbidden", true,
        "`impl` with a block, or with no interface",
        "An `impl` is one line, `impl Interface for Type`: it says that the type has the interface, and holds no code. A method, an associated function or a constant of a type is a top-level item that names the type before the dot, `fn Money.usd(self)` or `let Money.zero: Money`. On a generic type the owner lists the parameters, `fn Pair<T: Show>.show(self)`.\n\nExample: `impl Show for Money { fn show(self) -> String { ... } }`, or `impl Money { ... }`.\n\nFix: `fn Money.show(self) -> String { ... }`, then `impl Show for Money` on its own line. The safe fix rewrites a block whose meaning stays the same; for any other the message says why it is left.";
    "syntax-delimiter-not-closed", true,
        "unclosed delimiter",
        "Every `(`, `[`, `{` and type-argument `<` is closed by its partner. The diagnostic points at the opener that is never closed: the input ended, an enclosing bracket closed first, or a line starting with an item or statement keyword began inside it.\n\nExample: `g(a` followed by a line `let b = 1`.\n\nFix: add the closer where the bracketed text ends: `g(a)`.";
    "syntax-comparison-chain-forbidden", true,
        "chained comparison",
        "Comparisons do not chain. `a < b < c` would compare a `Bool` with `c`. `a<b>(c)` is the same mistake when `b` is a value, since type arguments are types.\n\nExample: `lo < x < hi`.\n\nFix: compare each pair and join them, `lo < x && x < hi`. If a comparison really is an operand, parenthesise it: `(a < b) == c`.";
    "syntax-arm-comma-missing", true,
        "match arm missing its `,`",
        "Every match arm ends with `,`, the last one included. A line end does not end an arm, so `0 => a` followed by a line `-1 => b,` would otherwise read as `a - 1`.\n\nExample: `Some(v) => v` with no comma.\n\nFix: add `,` after the arm.";
    "syntax-module-line-missing", true,
        "`module` line missing or not first",
        "A source file starts with `module path`, then its imports, then its items.\n\nExample: a file that starts with `import std.string`.\n\nFix: add the file's `module` line before everything else.";
    "syntax-type-alias-forbidden", true,
        "type alias",
        "`type X = …` declares a new type: a record, a sum, a newtype (`new T`) or a refinement. There are no aliases, and a sum with one variant is written with its leading `|`.\n\nExample: `type Id = Int`, or `type Q = Priced(total: Money)`.\n\nFix: `type Id = new Int` for a distinct type, or `type Q = | Priced(total: Money)` for a one-variant sum.";
    "syntax-assignment-target-invalid", true,
        "assignment to something that is not a place",
        "The left side of `=` is a place: a variable or `self`, followed by any number of `.field`.\n\nExample: `f(x) = 1`, or `xs.get(0) = 1`.\n\nFix: assign to a variable or a field, or build a new value with a method.";
    "syntax-range-bound-missing", true,
        "range without both bounds",
        "Ranges in `for` headers and in patterns have both bounds. Only a refinement may leave one out: a lower bound before `..<` or `..=`, as in `Int in ..=100`, or an upper bound after a bare `..`, as in `Int in 0..`. `..<` and `..=` name an end, so they always have an upper bound.\n\nExample: `for i in 0.. { … }`, or `type A = Int in 0..<`.\n\nFix: give the missing bound: `for i in 0..<n { … }`; for a refinement with no upper bound, write `Int in 0..`.";
    "syntax-range-end-ambiguous", false,
        "bare `..` between two bounds",
        "A range between two bounds says whether it includes its end: `a..<b` stops before `b`, and `a..=b` includes it. This holds in a `for` header, a pattern and a refinement. A bare `..` is legal only where there is no upper bound, as in `Int in 0..`. The reason is that `..` leaves the end out in some languages and includes it in others, and the wrong guess is an off-by-one error that compiles.\n\nExample: `for i in 0..n { … }`, or `type Small = Int in 0..10`.\n\nFix: write `..<` to leave the end out, or `..=` to include it. The safe fix writes `..<`.";
    "syntax-nesting-excessive", true,
        "nesting deeper than 256 levels",
        "Brackets, blocks and type arguments may nest at most 256 levels deep. The parser stops at the first level past the limit and reports it once.\n\nFix: name an inner part with `let`, or split it into a function.";
    "syntax-doc-comment-unused", true,
        "doc comment with nothing to document",
        "A `///` line documents the item, member, variant or field that follows it. Before a `bench`, inside a block, or at the end of a file it documents nothing.\n\nExample: `/// measures parsing` above `bench \"parse\" budget(time: 1ms) { … }`.\n\nFix: make it a plain comment, `//`.";
    "syntax-enclosing-loop-missing", false,
        "`break` or `continue` outside a loop",
        "`break` and `continue` act on the innermost loop around them, or on the loop their label names, within their own function or lambda. A lambda is a function, so a `break` inside one cannot leave a loop around it, and a loop's header is not inside the loop.\n\nExample: `for x in xs { let stop = fn() { break } }`, or `break` in a function body with no loop.\n\nFix: move the jump into the loop body, or return a value that tells the loop to stop.";
    "syntax-loop-label-missing", false,
        "`break` or `continue` that needs a label",
        "A `break` or `continue` that leaves through a `match` or a `select`, or that acts on a loop other than the innermost, names its loop: `name: for … { … break name … }`. In AGL a jump never stops at a `match` or a `select`, but in Go a bare `break` leaves only a `select`, and in C, Java and Swift only a `switch`, so the code says which loop ends.\n\nExample: `for { select { m = rx.recv(io) => { guard let Some(n) = m else { break } }, }? }`.\n\nFix: label the loop and name it, `listen: for { … break listen … }`. The safe fix adds the label.";
    "syntax-loop-label-duplicate", false,
        "label repeats the label of an enclosing loop",
        "A label differs from the label of every loop it is inside, so that a jump names one loop only.\n\nExample: `each: for x in xs { each: for y in ys { break each } }`.\n\nFix: give the inner loop another label, or remove it.";
    "syntax-loop-label-unused", false,
        "loop label that no jump needs",
        "A label is written only where a jump needs it: a jump that leaves through a `match` or a `select`, or acts on an outer loop. If no `break` or `continue` needs the label, the loop takes none.\n\nExample: `each: for x in xs { if x > 1 { break } }`.\n\nFix: remove the label, and the names that jumps give it. The safe fix removes them.";
    "syntax-jump-label-redundant", false,
        "jump names a label where the bare form is required",
        "A jump that acts on its innermost loop and leaves through no `match` or `select` is written bare. Directly in a loop's body, or inside `if` and `guard`, the bare `break` or `continue` is the only form, even where another jump of the same loop needs the label.\n\nExample: `each: for x in xs { if x > 1 { break each } }` with another jump in the loop that needs the label `each`.\n\nFix: remove the name, `break`. The safe fix removes it.";
    "syntax-jump-label-unknown", false,
        "jump names a label that labels no enclosing loop",
        "A label is in scope only inside its loop, within one function or lambda. A `break` or `continue` that names a label labelling no loop around it is an error.\n\nExample: `break done` where no loop around it is labelled `done`.\n\nFix: write the label of an enclosing loop, or remove the name for the bare form. The safe fix removes the name only where the bare jump needs none.";
    "match-arms-not-exhaustive", false,
        "`match` does not cover every value",
        "The arms of a `match` together cover every value of the scrutinee's type: every variant of a sum, `true` and `false`, every member of an error union, the whole range of an integer type. There are no guards. A `String` or a `Float` needs a `_` or name arm.\n\nExample: `match status { Pending => 0, Shipped(eta) => eta }` where `Status` also has `Lost`.\n\nFix: add an arm for each missing case; the safe fix adds `Lost => todo,` for you to fill in.";
    "match-coverage-uncheckable", false,
        "`match` is too large to check for exhaustiveness",
        "A `match` whose patterns are too many or too nested for the checker to prove that every value is covered is reported, never accepted unchecked.\n\nExample: a `match` over a tuple of several large sums, with an arm for each combination.\n\nFix: split the `match` into smaller ones, such as an outer `match` on one part and an inner `match` on the rest.";
    "match-arm-unreachable", false,
        "`match` arm is never reached",
        "Arms are tried in order, so an arm whose values the arms above it already match never runs.\n\nExample: `match o { Some(n) => n, None => 0, Some(1) => 1 }`.\n\nFix: remove the arm, or move it above the arm that covers it.";
    "match-binding-pattern-refutable", false,
        "`let`, `for` or parameter pattern can fail to match",
        "The pattern of a `let`, a `for` loop or a lambda's tuple parameter must match every value of its type, as a name, `_`, a tuple pattern or a record pattern does. A pattern that can fail, such as `Some(x)`, a literal or a variant of a sum with two or more variants, is taken apart with `match`; `Some(p)` and `Ok(p)` also with `guard let`.\n\nExample: `let Some(x) = cache.get(key)`.\n\nFix: `guard let Some(x) = cache.get(key) else { todo }`, then write the `else` block; in a function that returns a `Result`, `let Ok(x) = r` is `let x = r?`; or a `match` over every case.";
    "match-loop-pattern-invalid", false,
        "`while let` pattern is not `Some(p)`",
        "`while let` evaluates an `Option` before each pass: `Some(p)` binds `p` and runs the body, and `None` ends the loop. No other pattern is allowed. A form that matched `Ok` would end the loop on an error and drop it.\n\nExample: `while let Ok(line) = read(io) { … }`.\n\nFix: loop over an `Option` (`while let Some(line) = read(io)? { … }`), or use `while` with a `match` in the body.";
    "match-loop-pattern-refutable", false,
        "pattern inside `while let Some(…)` can fail to match",
        "The pattern inside the `Some(…)` of a `while let` must match every value, so that the only way out of the loop is `None`. A pattern that can fail would end the loop on a value the program never looked at.\n\nExample: `while let Some(0) = xs.get(i) { … }`.\n\nFix: bind a name, `while let Some(x) = xs.get(i) { … }`, and use `match` in the body for the cases of `x`.";
    "match-guard-pattern-invalid", false,
        "`guard let` pattern is not `Some` or `Ok`",
        "`guard let` binds the success of an `Option` or a `Result`, or leaves the enclosing scope. Its pattern is `Some(p)` or `Ok(p)`. A value with more cases is taken apart with `match`.\n\nExample: `guard let Err(e) = r else { … }`, or `guard let None = x else { … }`.\n\nFix: `guard let Ok(v) = r else problem { … }`, or a `match` over every case.";
    "match-guard-pattern-refutable", false,
        "pattern inside a `guard let` wrapper can fail to match",
        "The pattern inside the `Some(…)` or `Ok(…)` of a `guard let` must match every value, since the only way past the `else` branch is the failure of the wrapper itself. A pattern that can fail would leave the scope on a value the program never looked at.\n\nExample: `guard let Some(0) = x else { … }`.\n\nFix: bind a name, `guard let Some(n) = x else { … }`, and use `match` for the cases of `n`, or use `match` over every case.";
    "match-guard-not-diverging", false,
        "`guard` `else` block can fall through",
        "The `else` block of a `guard let` has type `Never`: it ends in `return`, `break`, `continue` or a trap (`todo`, `assert false`), in a `for { }` that no `break` leaves, or in an `if` or `match` all of whose branches do. A block that can reach its end would run the code after the guard without the bound names.\n\nExample: `guard let Some(n) = o else { io.log.warn(\"none\") }`.\n\nFix: end the block with `return …`, `break`, `continue` or `todo`.";
    "match-error-ignored", false,
        "`_` drops an error without naming it",
        "A `_` that covers an `Err` may not turn it into a success: the error would be gone and nobody would know which. This holds for the `_` of `Err(_)`, for a wider `_` over the `Result` that is matched or that another arm opens, for a `..` that skips such a `Result`, and for the `else _` of a `guard let Ok(p)`. The `_` passes when every way out of its arm or block is another error: an `Err(…)` value, alone or in a tuple, a record or a variant, a `return` of one, an assignment of one, or a trap. It passes beside an `Err(p)` that names an error in the same pattern, and when the `Result` was matched by its name and is read again. It also passes when no error left for it has a name to write, as for a `String`. An error type that is a type parameter does not pass: return the error, or pass it on. Test files are exempt.\n\nExample: `match load(io) { Ok(c) => c, Err(_) => default }`.\n\nFix: name each error that is harmless, `Err(fs.NotFound(_)) => default`, and return the rest, `Err(e) => return Err(e)`; or give another error, `Err(_) => return Err(BadConfig)`.";
    "match-pattern-mismatch", false,
        "pattern cannot match the value's type",
        "Every pattern in a `match` or `let` is checked against the type of the value it takes apart. A constructor pattern names a variant of one sum type, and a literal or tuple pattern has a type of its own; if that type is not the value's, the pattern can never match. Arms written for one wrong type are reported once, at the first arm.\n\nExample: `match n { Some(x) => … }` where `n: Int`, or `Circle(r)` as an arm of a `match` on a `Result`.\n\nFix: write patterns of the value's own type, or match on the value you meant.";
    "match-field-count-mismatch", false,
        "constructor pattern has the wrong number of sub-patterns",
        "A constructor pattern gives one sub-pattern for each field of the variant. A variant with no fields is written alone, without parentheses; a variant with fields is written with a pattern list; a variant with one field takes exactly one pattern.\n\nExample: `Red(x)` where `Red` has no fields, `Circle` alone where `Circle` has a field, or `Wrapper(a, b)` where `Wrapper` has one field.\n\nFix: write the variant with a pattern for each of its fields, or alone when it has none.";
    "match-field-form-invalid", false,
        "sub-pattern is labeled where it should be positional, or the reverse",
        "A variant with one field takes its sub-pattern positionally, without a label: `Wrapper(x)`. A variant with several fields names each sub-pattern by its field, as `field` or `field: pattern`; a bare pattern with no field name does not say which field it is for.\n\nExample: `Wrapper(value: x)` where `Wrapper` has one field, or `Point(1, 2)` where `Point` has the fields `x` and `y`.\n\nFix: drop the label on a one-field variant (the fix removes it), and give each sub-pattern of a several-field variant its field name (when the sub-patterns are all positional, one per field, the fix labels them).";
    "match-field-unknown", false,
        "pattern names a field the variant does not have",
        "A labeled sub-pattern must name a field the variant declares. A name that is not one of its fields cannot be matched. With several fields, a bare name is the field's own name: `Rect(width, height)`.\n\nExample: `Point(z)` or `Point(z: 0)` where `Point` has the fields `x` and `y`.\n\nFix: use one of the variant's field names, or bind another name with `field: name`, as `Point(x: a, y: b)`. When the sub-patterns are all positional, one per field, the fix labels them.";
    "match-field-duplicate", false,
        "pattern names a field twice",
        "Each field of a variant appears at most once in one pattern. A second sub-pattern for the same field has no value left to match.\n\nExample: `Point(x, x: 0)` where `Point` has the fields `x` and `y`.\n\nFix: name each field once; bind the value under one name and test it afterwards if both are needed.";
    "match-field-order-invalid", false,
        "pattern fields are not in declaration order",
        "The fields of a pattern are written in the order the variant declares them, so a pattern reads the same way the variant is built.\n\nExample: `Point(y, x)` where `Point` declares `x` then `y`.\n\nFix: reorder the sub-patterns to follow the declaration.";
    "match-field-missing", false,
        "pattern leaves out fields without `..`",
        "A pattern names every field of its variant. To leave the rest out on purpose, end the list with `..`; without it, a field that is not named is an error rather than being ignored.\n\nExample: `Point(x)` where `Point` has the fields `x` and `y`.\n\nFix: name the missing fields, or end the list with `..`: `Point(x, ..)`.";
    "match-rest-unused", false,
        "`..` in a pattern that already names every field",
        "A `..` ends a field list to skip the fields not named before it. When every field is already named, the `..` skips nothing and is an error, so a later field added to the variant is not hidden by a `..` that looks harmless.\n\nExample: `Point(x, y, ..)` where `Point` has the fields `x` and `y`.\n\nFix: remove the `..` (the fix does), or leave a field unnamed so that it skips something.";
    "name-module-line-mismatch", false,
        "`module` line does not match the file's directory",
        "A module is a directory under `src/`, and its path is the package name followed by that directory path. A directory under `spec/` is a test module of its own, whose path keeps `spec`: `spec/quotes/` in package `shop` is `shop.spec.quotes`. Every file in the directory starts with that path.\n\nExample: `src/quotes/quote.agl` in package `shop` starting with `module shop.quote`.\n\nFix: `module shop.quotes` (safe).";
    "name-module-directory-invalid", false,
        "directory under `src/` is not a module name",
        "Each directory between `src/` (or `spec/`) and a file is a segment of the module path, so its name must be a module name: `[a-z_][a-z0-9_]*`, and not a reserved word. The file's `module` line cannot name such a directory.\n\nExample: `src/Quotes/quote.agl`, or `src/2024/report.agl`.\n\nFix: rename the directory to a module name, such as `src/quotes/`, and write the matching `module` line.";
    "name-spec-directory-forbidden", false,
        "`src/spec/` directory holds modules",
        "A directory under `spec/` is a test module of its own, whose path keeps `spec`: `spec/quotes/` in package `shop` is `shop.spec.quotes`. A directory `src/spec/` would give a module the path `shop.spec`, which `spec/` already has, so `src/` cannot hold one.\n\nExample: `src/spec/helpers.agl` in package `shop`.\n\nFix: rename the directory under `src/`.";
    "name-variant-duplicate", false,
        "variant name used twice in one module",
        "Variant names are unique within a module, across all of its types and files, so a bare variant always names one constructor.\n\nExample: `type Color = | Red | Blue` and `type Light = | Red | Green` in one module.\n\nFix: rename one of them, or move one type to another module.";
    "import-module-duplicate", false,
        "module imported twice in one file",
        "A file imports a module once, whatever the aliases. A second import of the same module binds nothing.\n\nExample: `import app.item` and, later in the same file, `import app.item as it`.\n\nFix: remove the second import. When it is written exactly like the first, the fix is safe.";
    "import-qualifier-duplicate", false,
        "import binds a qualifier already bound",
        "An import binds one qualifier: its alias, or else the last segment of its path. Two imports of different modules in one file cannot bind the same one, and an import cannot bind the name of an item of its own module: either would give one name two module-level meanings.\n\nExample: `import app.left.item` and `import app.right.item`; or `import std.math` in a module that declares `fn math()`.\n\nFix: give the import an alias, `import app.right.item as right_item`, or choose another alias if it already has one.";
    "import-cycle-forbidden", false,
        "import cycle",
        "The import graph of a package's modules is acyclic.\n\nExample: `app.a` imports `app.b`, and `app.b` imports `app.a`.\n\nFix: move what both need into a third module that neither imports, or merge the two.";
    "name-qualifier-invalid", false,
        "dotted qualifier at a use",
        "An import binds one qualifier, a single name, and every item of another module is written `qualifier.item`. A use never spells out the module path.\n\nExample: `ledger.accounts.post(entry)` after `import ledger.accounts`.\n\nFix: `accounts.post(entry)` (safe when the file imports the module; with an alias, the alias).";
    "package-handle-duplicate", false,
        "dependency handle declared twice",
        "A handle under `[dependencies]` in `agl.toml` is the package's name for a dependency, and the first segment of its imports. It is unique in the manifest, so each handle names one dependency.\n\nExample: `billing = { path = \"../billing\" }` and a second `billing = { path = \"../billing2\" }` under `[dependencies]`.\n\nFix: remove the repeat, or give the second dependency another handle.";
    "package-handle-invalid", false,
        "dependency handle is reserved or malformed",
        "A handle under `[dependencies]` in `agl.toml` is the package's name for a dependency, and the first segment of its imports. It is a lower-case name (`[a-z_][a-z0-9_]*`, not `_` and not a reserved word), and never `std` or the package's own name, since those segments already name the standard library and this package.\n\nExample: `std = { path = \"../mystd\" }` under `[dependencies]`.\n\nFix: choose another handle, such as `my_std`, and import through it.";
    "import-alias-redundant", false,
        "alias on an import that does not clash",
        "An alias is legal only where the plain import would clash: where another import of the same file ends in the same segment. Otherwise the module is written by its last segment everywhere.\n\nExample: `import std.string as s` with no other import ending in `string`.\n\nFix: remove the alias and write `string.` at each use (safe).";
    "import-alias-ambiguous", false,
        "one alias names two modules",
        "Across a package, an alias names at most one module, so an alias reads the same in every file that uses it.\n\nExample: `import left.item as it` in one file and `import right.item as it` in another.\n\nFix: choose another alias for one of the modules (no automatic fix).";
    "import-alias-duplicate", false,
        "one module imported under two aliases",
        "Across a package, a module has at most one alias, so it reads the same in every file that uses it. A plain qualifier, the module's last segment, is settled per file.\n\nExample: `import ledger.client as ledger_client` in one file and `import ledger.client as lc` in another.\n\nFix: use the existing alias, `ledger_client` (safe when the name is free in the file).";
    "import-item-forbidden", false,
        "import path names an item, not a module",
        "An import names a module. A path that names an item of a module, such as a function or a type, binds nothing.\n\nExample: `import std.string.join`, where `join` is a function of `std.string`.\n\nFix: import the module, `import std.string`, and write `string.join`.";
    "name-shadowing-forbidden", false,
        "name rebound in one block or bound twice, or a type parameter reusing a type's name",
        "A binding may shadow a name of an enclosing scope, but a name is reused where it must not be in three cases: a name already bound by a `let`, `var` or guard pattern earlier in the same block (a parameter belongs to the enclosing scope, so a function's top block may rebind it); one name bound twice in a single binding form (one pattern, or one parameter list, a signature's included); a type parameter named like a visible type or any prelude name.\n\nExample: `let x = 1` then `let x = x + 1` in one block, `let (a, a) = pair`, `fn add(a: Int, a: Int)`, or `fn pick<Some>(x: Some)`.\n\nFix: give each binding its own name, use a `var` and assign to it, or rename the type parameter.";
    "name-binding-unused", false,
        "unused binding",
        "A local binding that is never used is an error. Write `_` where a value is matched but not needed.\n\nExample: `let (a, b) = pair` where `b` is never read.\n\nFix: `let (a, _) = pair`. A field written in shorthand becomes `b: _`. An unused error, `Err(e)`, becomes `_` only where match-error-ignored allows it: otherwise name the error, or use it.";
    "name-change-unused", false,
        "change to a local that nothing reads",
        "A change to a `var` is an error when no path from it reaches a read of that variable. The program does the work and drops the result. A change is an assignment to the variable or to a field of it, or a call that changes it and nothing else, when the callee is pure and its result is `()` or is dropped with `let _ =`. The next pass of a loop is a path, but a `var` declared in the loop's body is a new variable on each pass. A closure reads what it captures where it is made, and a deferred call where it runs. A change does not read its own variable, so `n = n + 1` in a loop that never uses `n` is an error; it is a read when the operand has a `?`, a jump, an `assert`, a call that is not pure or a change to another variable. `let _ =` with no call in it reads nothing.\n\nThe rule is about the variable, not each value: an initial value, or one overwritten before it is read, is not an error. Nor is a change to a place whose type is not `Data`, such as a list of `Sender`s, which can close a channel, or a change in a `bench`.\n\nExample: `for row in rows { var r = row` then `r.push(0) }`, where `r` is a copy and `rows` keeps its values.\n\nFix: there is no automatic one. Change the original value; or use the changed one; or delete the change; or, when its operand calls something that acts, keep that call under `let _ =`.";
    "import-name-unused", false,
        "unused import",
        "An import whose module is never used is an error.\n\nExample: `import std.math` in a file that never writes `math.`.\n\nFix: remove the import (safe).";
    "name-plain-placeholder-forbidden", false,
        "`{name}` in a plain string literal",
        "A plain literal is a constant, so `{name}` in one is two braces and a word. When `name` is a binding in scope, this is almost always a missing `f`.\n\nExample: `\"hello {name}\"`.\n\nFix: `f\"hello {name}\"` to embed the value, or `\"hello \\{name}\"` to keep the braces.";
    "name-function-deprecated", false,
        "use of a deprecated function",
        "A function or method marked `@deprecated` may not be used, in its own package or in one that depends on it; test files are exempt. A function's body is its migration: when the body is one expression or one `return`, the fix puts it in place of the call, each argument where its parameter stood.\n\nExample: `pricing.lookup(io, source, sku)` where `lookup` is `@deprecated` and its body is `price_of(io, source, sku, currency: Currency.Usd)`.\n\nFix: `pricing.price_of(io, source, sku, currency: Currency.Usd)`, adding any import the file lacks; safe when nothing is evaluated twice, dropped or reordered and nothing inlined takes its type from context (a numeric literal, `[]`, `None`, a lambda), otherwise a review fix, which binds the arguments with `let` first when they would run out of order.";
    "name-type-deprecated", false,
        "use of a deprecated type",
        "A type marked `@deprecated` may not be used outside its own declaration and its own `impl`, in its own package or in one that depends on it; test files are exempt. There is no automatic fix: the language has no type aliases, so the old type and the new one cannot stand for each other.\n\nExample: `fn area(s: Shape) -> Int` where `Shape` is `@deprecated(\"use Figure\")`.\n\nFix: use the type the message names, `fn area(s: Figure) -> Int`.";
    "name-impl-deprecation-forbidden", false,
        "`@deprecated` on a method an `impl` line relies on",
        "A method or an associated function that an `impl Interface for Type` line relies on cannot carry `@deprecated`. Callers also reach it through the interface (operators, bounds, interpolation), where no migration applies. The error is at the attribute, or at the `impl` line when the method is another package's.\n\nExample: `@deprecated` on `fn Money.show(self) -> String` beside `impl Show for Money`.\n\nFix: remove the attribute, or deprecate a function that no `impl` relies on.";
    "name-attribute-unknown", false,
        "unknown attribute",
        "The attributes are a closed list: `@deprecated`, `@noalloc`, `@budget`, `@notrap` and `@trusted_pure`. A program or a library cannot add one, so a misspelled attribute is an error rather than ignored.\n\nExample: `@deprecate` or `@inline` above a function.\n\nFix: correct the name (the message names the nearest attribute when there is one), or remove the line.";
    "name-self-misplaced", false,
        "`self` outside a method's receiver",
        "A receiver, `self`, `mut self` or `take self`, is only the first parameter of a function that names its type, `fn Shape.area(self)`, or of a function in an interface. Anywhere else, in a free function or after another parameter, `self` names no value. The root module's `pub fn main` reports `type-main-signature-invalid` instead.\n\nExample: `pub fn area(self) -> Int` at the top of a module; `fn Point.scaled(by: Int, self) -> Point`.\n\nFix: give the value a name and a type, `pub fn area(shape: Shape) -> Int`, or name the type before the function and put `self` first, `fn Point.scaled(self, by: Int) -> Point`.";
    "type-main-signature-invalid", false,
        "entry point has the wrong shape",
        "The root module's `pub fn main` is the program's entry point, and the runtime calls it one way: `pub fn main(io: Io, args: List<String>) -> Result<(), E>`, where `E` implements `Show`. It takes no type parameters and no `self`; both parameters are positional, take no mode, and have exactly these types (their names are free); the result is a `Result` whose success type is `()`. Reported once, at the first part that differs.\n\nExample: `pub fn main(io: Io) -> Result<(), String>`, which lacks `args`.\n\nFix: `pub fn main(io: Io, args: List<String>) -> Result<(), String>`. A module that is a library has no `pub fn main`.";
    "name-item-duplicate", false,
        "item declared twice in a module",
        "Within one module, two functions or constants, or two types or interfaces, cannot share a name, across all of its files. A type and a constructor share a name only when the constructor is the type's own: its record, or its variant of the same name, as in `type Ping = | Ping`.\n\nExample: `fn total()` in `a.agl` and again in `b.agl` of the same module.\n\nFix: rename one of them.";
    "name-prelude-redefinition-forbidden", false,
        "item is named after a prelude name",
        "A prelude name (`Option`, `Some`, `Show`, …) cannot be redefined by an item of a module.\n\nExample: `type Option = | Nothing`.\n\nFix: choose another name.";
    "type-bound-duplicate", false,
        "interface named twice in one type parameter's bounds",
        "A type implements an interface once, so a type parameter's bounds name each interface once.\n\nExample: `fn show_all<T: Show + Show>(xs: List<T>)`.\n\nFix: remove the repeated bound.";
    "type-union-member-duplicate", false,
        "member repeated in a union type",
        "A union type lists each member once. A member that counts as the base of another member (a refinement and its base) is a repeat too.\n\nExample: `Int | String | Int`.\n\nFix: write each member once.";
    "name-member-private", false,
        "member of another module that it does not export",
        "An item is private to its module unless marked `pub`. A method is private unless marked `pub`, whatever interface it serves.\n\nExample: `quotes.helper()` where `helper` is declared without `pub` in `app.quotes`.\n\nFix: mark the item `pub` in its module, or use a function that module exports.";
    "name-constructor-private", false,
        "constructor that another module does not export",
        "A constructor is exported only with its type. A `pub opaque type` exports its name but not its constructor or variants, a private type exports nothing, and a type of the standard library that lists no constructor cannot be built by hand. Other modules can name the type and call its functions, but cannot build or match its values.\n\nExample: `quotes.Quote(amount: 1)` where `Quote` is a `pub opaque type` of `app.quotes`.\n\nFix: use a function that module exports to make the value, or make the type `pub` without `opaque` in its module.";
    "name-private-type-exposed", false,
        "private type shown by a `pub` signature",
        "A `pub` item shows its signature to modules that cannot name a private type. A private type must not appear in the parameters, the result or the fields of a `pub` item.\n\nExample: `pub fn open() -> Handle` where `Handle` is declared without `pub`.\n\nFix: mark the type `pub`, or make the item that shows it private.";
    "name-opaque-fields-private", false,
        "fields of a `pub opaque` type read outside its module",
        "A `pub opaque type` exports its name but keeps its fields private to its module. Another module cannot read a field of a value of the type.\n\nExample: `quote.amount` in a module other than the one that declares `pub opaque type Quote`.\n\nFix: read the field through a function the declaring module exports.";
    "type-opaque-construction-forbidden", false,
        "value of a `pub opaque` type made outside its module",
        "Only the module that declares a `pub opaque` type makes its values. Another module cannot turn a value into one, with a literal, a value that merely fits, or a join of branches, since that would skip the checks its own module makes.\n\nExample: `let q: Quote = 5` where `Quote` is a `pub opaque` refinement of `Int` declared in another module.\n\nFix: make the value through a function the declaring module exports, such as its checked constructor.";
    "type-opaque-mutation-forbidden", false,
        "value of a `pub opaque` type changed through `mut` outside its module",
        "Only the module that declares a `pub opaque` type makes its values. Another module cannot pass such a value as a `mut` argument, or call a `mut self` method on it, since the callee could write any value of the base type into it.\n\nExample: `bump(mut quote)` where `bump` takes `mut Int` and `Quote` is a `pub opaque` refinement of `Int` declared in another module.\n\nFix: change the value through a function the declaring module exports.";
    "test-call-forbidden", false,
        "call to a `test_` function",
        "In a test file, a function whose name starts with `test_` is a test: the runner runs it, and nothing else may call it, since a test's checks report into its own `t`.\n\nExample: `test_totals(t)` inside another test.\n\nFix: write the shared steps as a helper whose name does not start with `test_`, and call it from each test.";
    "import-module-unknown", false,
        "import of a module that does not exist",
        "The first segment of an import decides where it comes from: `std` is the standard library, the package's own name is this package (then its directory under `src/`), and any other first segment must be a handle declared under `[dependencies]` in `agl.toml`. The message lists the declared handles.\n\nExample: `import app.qoutes` where the directory is `src/quotes/`; `import ledgr.accounts` where the handle is `ledger`.\n\nFix: correct the path, or add the module or the dependency.";
    "name-value-unknown", false,
        "unknown lower-case name",
        "A lower-case name must resolve to a local, a parameter, an item of this module, or an imported module. A name from another module is written through that module, as `quotes.total`, and the module is imported in the same file.\n\nExample: `string.join(xs, separator: \",\")` in a file with no `import std.string`.\n\nFix: correct the spelling, declare the name, or add the import.";
    "name-type-unknown", false,
        "unknown type, variant or interface name",
        "An upper-case name must resolve to a type, variant or interface of this module, a type parameter, or a prelude name. A name from another module is written through that module, as `quotes.Priced`, and the module is imported in the same file. `Self` names a type only in a function or a constant that names its type, or in an interface; anywhere else, in a free function, a type declaration, a module constant or an `impl`, it is reported once per item, at its first `Self`.\n\nExample: `fn cost(p: Priced) -> Int` where `Priced` is declared in `app.quotes` and used without `quotes.`; `fn pick(a: Self; b: Self) -> Self` at the top of a module.\n\nFix: correct the spelling, declare the name, add the import, or write `quotes.Priced`. For `Self`, name the type, or make the function one of the type's, `fn Point.pick(…)`.";
    "name-member-unknown", false,
        "no such member of a module, type, interface or type parameter",
        "A member written after a dot must exist: `m.x` names an item that module `m` declares, and `v.f` names a field or a method of the type of `v`. A type parameter has only what its bounds declare, and a union has only the methods all its members share. On a type, the message lists the members with the closest names, and the nearest is offered as a review fix.\n\nExample: `quotes.totl` where `app.quotes` declares `total`, or `price.cents` where `Price` has no `cents` field.\n\nFix: correct the spelling, or declare the member.";
    "name-type-value-forbidden", false,
        "type used as a value",
        "A type name is not a value. It can be written where a type is expected, and its constructors and functions are reached through it, but it cannot stand where a value is.\n\nExample: `let x = Money`, where `Money` is a type.\n\nFix: write a value of the type, such as a constructor call, `Money(cents: 0)`.";
    "name-constructor-value-forbidden", false,
        "constructor with several fields, or an interface, used as a value",
        "A constructor with two or more fields is not a value, since its fields are labeled and a function value's arguments are not. An interface's name is not a value either: nothing would say which type goes in.\n\nExample: `let make = Size`, where `Size` has the fields `width` and `height`, or `pages.map(Handler)`, where `Handler` is an interface.\n\nFix: write a lambda in its place, `fn(w, h) { Size(width: w, height: h) }` or `fn(p: Page) { Handler(p) }`.";
    "name-method-value-forbidden", false,
        "method used as a value without a call",
        "A method is not a value: it is called on its receiver. Naming it without a call, to pass it or to store it, is not allowed.\n\nExample: `let f = items.len`, where `len` is a method of the type of `items`.\n\nFix: call it, `items.len()`, or wrap the call in a lambda, `fn() { items.len() }`.";
    "call-method-receiver-missing", false,
        "method reached through a type or interface instead of a value",
        "A method is called on a value, `x.method(…)`. Written through a type or an interface name, as `Money.add(…)`, it has no receiver. An associated function is called through its type, `Money.zero()`, not through an interface.\n\nExample: `Money.add(a, b)` where `add` is a method of `Money`, or `Show.show(m)`.\n\nFix: call it on a value, `a.add(b)`. The safe fix does so.";
    "call-function-receiver-forbidden", false,
        "associated function or constant reached through a value",
        "An associated function or constant belongs to its type, not to one of its values, and has no receiver. It is written through the type, `T.name`, and not through a value, `x.name`.\n\nExample: `price.zero()` where `zero` is an associated function of `Money`.\n\nFix: write it through the type, `Money.zero()`.";
    "type-interface-mismatch", false,
        "bound or `impl` names something that is not an interface",
        "A bound after a type parameter, and the first name of an `impl I for T` header, name an interface. A type, a variant or any other name there is not one.\n\nExample: `fn show_all<T: Money>(xs: List<T>)` where `Money` is a type, or `impl Money for Quote`.\n\nFix: name an interface; to give a type a method of its own, write `fn Money.half(self)`.";
    "type-interface-value-forbidden", false,
        "interface that cannot be the type of a value",
        "An interface of a package is the type of a value, made by `Handler(x)`, when it declares at least one function and each one takes the receiver `self`, names `Self` nowhere else, and returns no value that must stay in its scope. Any other interface only bounds a type parameter, and so does every interface of the prelude and the std. No `impl` is for an interface, and no method belongs to one from outside its declaration.\n\nExample: `fn show_it(x: Show) -> String`, or `fn area_of(s: Shape) -> Int` where `Shape` declares `fn scale(mut self; by: Int)`.\n\nFix: take a type parameter bounded by the interface, `fn show_it<T: Show>(x: T) -> String`. If the interface is yours, move the function that stops it to an interface of its own.";
    "type-value-mismatch", false,
        "value's type differs from the expected type",
        "A value has one static type, and it must be the type its place expects: an annotation, a parameter, a field, a function's result, a `Bool` condition, a bound of a refinement. Nothing converts implicitly; a refinement and its base are interchangeable here (its range is contract-refinement-not-proved's), and `Never` fits anywhere. A `return` without a value in a function that returns one, an `if` used as a value with no `else`, and a conversion `Float(x)` applied to something that is not a number are mismatches of the same kind. So is a capability passed where a narrower one is expected, an `Fs` for an `FsRead`: the fix adds the call that narrows it.\n\nExample: `let s: String = 1`, `takes(\"one\")` where `takes(n: Int)`, `if n { … }` with `n: Int`.\n\nFix: convert by name (`x.to_float()`, `n.to_int()`), or change the annotation.";
    "type-error-never-returned", false,
        "declared error that the function never returns",
        "A function that returns `Result<T, E>` returns each error type of `E` somewhere in its body: in an `Err(…)`, through a `?`, or as the result of a call. An error that never comes back makes each caller handle a failure that cannot happen. The rule judges whole types, not the variants of one. It does not hold for a method that an interface asks for, for `main`, for a type parameter, for a body with a `todo` or one that never returns, or in a test file.\n\nExample: `fn area(s: Shape) -> Result<Int, ParseError> { Ok(s.w * s.h) }`.\n\nFix: take the error out of the result; when none is left, return the value itself, `fn area(s: Shape) -> Int`. Where a function value must return a `Result`, wrap the call: `fn(s) { Ok(area(s)) }`.";
    "type-argument-count-mismatch", false,
        "wrong number of type arguments on a type",
        "A generic type is written with exactly as many type arguments as it declares; a type that declares none takes none. The same holds for the arguments an `impl` or a bound gives its interface.\n\nExample: `List<Int, String>`, `Map<String>`, or `Int<String>`.\n\nFix: give the type the number of arguments its declaration lists.";
    "call-type-argument-mismatch", false,
        "wrong number of type arguments at a call",
        "A call may write its type arguments, as in `f<Int>(…)`, and then it gives as many as the function declares. A function that declares none takes none, and `find_cause` takes exactly one: the type to look for.\n\nExample: `first<Int, String>(xs)` where `first` has one type parameter, or `find_cause()` with no type argument.\n\nFix: write the right number of type arguments, or leave them out and let them be inferred.";
    "call-arguments-mismatch", false,
        "arguments do not match the callee's parameters",
        "A call must match its function's parameters in number, label and position: each labeled parameter is named at the call, positional ones are given in order, and no argument is missing or extra. The diagnostic shows the signature the call is checked against.\n\nExample: `area(1, 2)` where `area(side: Int)`, or `area()` with the argument left out.\n\nFix: give one argument for each parameter, with its label if the parameter has one. A constructor with two or more fields takes each by label; when its arguments are all positional, one per field, the fix labels them. A record update `Config(port: 8080, ..base)` writes some fields of a record, by label and in declaration order; a function, a variant, a newtype and a resource type take no `..base`.";
    "call-update-rest-unused", true,
        "record update writes every field",
        "A record update `Config(port: 8080, ..base)` takes from `base` the fields that are not written. When every field is written there is nothing left to take, so the base has no use and the call is a plain constructor call. An update of a record with one field always writes every field.\n\nExample: `Config(port: 1, host: \"h\", ..base)` where `Config` has only the fields `port` and `host`.\n\nFix: remove `, ..base`; or remove the fields that should come from the base. The first is not applied by itself when the base is computed, because the computation may have an effect, or when the record is generic, because the base may decide its type arguments.";
    "call-attribute-arguments-mismatch", false,
        "wrong or missing attribute arguments",
        "Each attribute takes the arguments its table gives, as constants. `@deprecated` takes nothing or one plain string literal, its message. `@noalloc`, `@notrap` and `@trusted_pure` take nothing. `@budget` takes one or more of `time:` (a `Duration`), `allocs:`, `bytes:` and `copied:` (each an `Int`), each once, and a bench must have one. Empty parentheses are never written.\n\nExample: `@deprecated()`, `@budget(speed: 5)`, `@budget(time: 5)`, or a bench with no `@budget`.\n\nFix: write the arguments the attribute takes, as in `@budget(time: time.ms(5), allocs: 0)`.";
    "call-mode-marker-mismatch", false,
        "`mut` or `take` marker at a call differs from the parameter's mode",
        "A parameter is taken by read, by `mut` or by `take`, and the call repeats a non-read mode in front of the argument. The marker and the parameter's mode must agree: a marker on an argument for a read parameter, or no marker for a `mut` or `take` parameter, is an error. A method's receiver is written before the dot and takes no marker.\n\nExample: `bump(n)` where `bump(mut n: Int)`, `show(mut n)` where `show(n: Int)`, or `mut xs.push(1)`.\n\nFix: mark the argument as the parameter is declared (`bump(mut n)`), or drop a marker the parameter does not ask for.";
    "call-value-not-callable", false,
        "called value is not a function",
        "Only a function value can be called with `(…)`. Calling anything else, such as a number, a string or a record, has no function to run.\n\nExample: `let n = 3` then `n(1)`.\n\nFix: call a function, or drop the parentheses to use the value itself.";
    "type-operator-not-defined", false,
        "operator is not defined for the operand's type",
        "An operator works on a type only when the type implements the interface the operator stands for (`Add` for `+`, `Ord` for `<`, `Eq` for `==`, and so on), and a unary `-` needs a numeric type. A refinement does not implement an operator's interface itself, only its base does. A type parameter needs a bound that gives the operator.\n\nExample: `\"a\" - \"b\"`, `-flag` with `flag: Bool`, or `a < b` for a record with no `impl Ord`.\n\nFix: implement the interface for the type, add the bound to the type parameter (`T: Ord`), or use a type that has the operator.";
    "type-union-misplaced", false,
        "union type used other than as `Result`'s error argument",
        "A union `A | B` is a type only as the error argument of `Result`, where it is the set of errors a function can return. Anywhere else (a binding, a parameter, a field, a result) a union is not a type.\n\nExample: `let v: Int | String = 1`, or `fn f() -> Int | String`.\n\nFix: declare a sum type with a variant for each member, or return a `Result` whose error set is the union.";
    "type-union-member-invalid", false,
        "union member is not a declared type",
        "Each member of a union is a type declared with `type`. A built-in or structural type, such as `Int`, a tuple or a `List`, cannot be a member, because a value would not say which member it belongs to. Neither can an interface, also where `?` or a branch adds one to an error set that is inferred.\n\nExample: `Result<Int, Int | NotFound>`.\n\nFix: wrap the type in a declared type or in a variant of a sum type, and use that as the member.";
    "type-value-not-iterable", false,
        "`for` over a value that is not a collection",
        "A `for` loop runs over a `List`, a `Set`, a `Seq` or a `Map`. A value of any other type is not walked by itself, but its type may have a method that walks it: `seq()` on each collection of `std.collections`, such as a `Deque` or a `Heap`, and `chars()` on a `String`, which gives each character as a `Char`. A number has none.\n\nExample: `for x in q { … }` where `q: collections.Deque<Int>`, `for c in \"text\" { … }`, or `for x in 5 { … }`.\n\nFix: call the method that walks the value, `for x in q.seq() { … }`, which the safe fix does where the type has one. Otherwise loop over a collection or a range.";
    "type-range-bounds-mismatch", false,
        "range bounds of two types",
        "The two bounds of a range in a `for` header have one integer type, and the loop name has that type. A refinement is read at its base type, so a `Byte` bound and an `Int` bound agree. A literal bound takes the type of the other bound. The two bounds of a range pattern are both integers or both characters: `'a'..=122` is this error.\n\nExample: `for i in a..<b { … }` with `a: UInt8` and `b: Int32`.\n\nFix: convert one bound to the other's type, as in `Int32(a)..<b`. The fix (review) does so when the narrower bound converts without loss; `Int` and `UInt64` have no such direction, so there is no fix for them.";
    "type-literal-unrepresentable", false,
        "literal outside the range of its type",
        "A number literal takes its type from context, and its value must fit that type. A `-` written directly on the literal counts; `0xFF` is 255 whatever the type. The bounds of a refinement are held to the same rule: each lies within its base type, and a bound too large for any integer type is rejected.\n\nExample: `let b: Int8 = 128`, `let u: UInt8 = -1`, or `type Small = Int8 in 0..=200`.\n\nFix: use a wider type, or a value in range.";
    "type-refinement-range-empty", false,
        "refinement range holds no value",
        "A refinement's range must contain at least one value of its base. A range whose low end is past its high end, or whose open ends meet, leaves a type nothing can have.\n\nExample: `type Never = Int in 5..=1`.\n\nFix: correct the bounds so that the range holds a value.";
    "type-conversion-lossy", false,
        "conversion by type name that can lose information",
        "`T(value)` converts a number to the type `T` only when every value of its type is also a value of `T`: a signed integer to a wider signed one, an unsigned integer to a wider unsigned one or a strictly wider signed one, `Float32` to `Float`, a `Char` to `Int`, `UInt32`, `Int32` or `UInt64` by its code point, and a literal to any numeric type it fits. It cannot fail. Nothing converts to `Char` this way: `Char.of(n)` returns an `Option<Char>`. Every other conversion is named, so the code says what happens to a value that does not fit.\n\nExample: `Int8(n)` with `n: Int`, `UInt8(b)` with `b: Int8`, `Float(n)` with `n: Int`.\n\nFix: `Int8.of(n)` returns an `Option`, `None` when the value does not fit; `Int8.truncate(n)` keeps the low bits; `n.to_float()` gives the nearest float; `Float32.nearest(x)` narrows a float.";
    "call-type-argument-missing", false,
        "type argument of a call cannot be inferred",
        "A type argument is inferred from the call's arguments and the type its result is used at. When neither decides it, as for a generic function whose type parameter appears in no argument, or `t.forall`, the call must write it.\n\nExample: `let v = make()` where `make<T>() -> List<T>` and nothing says what `T` is.\n\nFix: write the type argument, as in `make<Int>()`, or give the result an annotation.";
    "type-annotation-missing", false,
        "type of a binding or conversion source cannot be inferred",
        "Types are inferred only inside a body, from the value and the expected type. When neither decides, as for `[]`, `None`, or `Ok(1)` with no error type, the binding needs an annotation. A conversion such as `Float(x)` needs to know the type of the value it converts.\n\nExample: `let xs = []`.\n\nFix: `let xs: List<Int> = []`; for a conversion, annotate its source or give a type argument.";
    "closure-parameter-type-missing", false,
        "function literal's parameter type cannot be inferred",
        "A parameter of a function literal takes its type from the function type expected at that place, or has it written out. A literal bound to a name with no expected type, and with an unannotated parameter, has neither.\n\nExample: `let inc = fn(n) { n + 1 }`.\n\nFix: write the parameter's type, as in `fn(n: Int)`, or pass the literal where a function type is expected. A tuple-pattern parameter, as in `fn((a, b))`, has no place for a type: name the parameter with its type, as in `fn(pair: (Int, Int))`, and take it apart in the body.";
    "type-union-member-ambiguous", false,
        "union member a value belongs to cannot be inferred",
        "A value that fits more than one member of a union, such as an integer literal bound where two members are number types, does not say which member it is. Neither the value nor a written type decides it, so it is not guessed.\n\nExample: a value that fits two members of `A | B` bound with `let v = …` and no annotation.\n\nFix: write the member's type, as in `let v: A = …`.";
    "call-method-ambiguous", false,
        "method declared by two bounds with different signatures",
        "A type parameter has the methods of its bounds. Two bounds that declare a method with one signature declare one method; when their signatures differ, the call does not say which one it means.\n\nExample: `x.name()` where `T: Named + Coded`, and `name` returns `String` in one and `Int` in the other.\n\nFix: rename one of the methods, or drop a bound.";
    "type-impl-member-missing", false,
        "type lacks a function that the interface of an `impl` declares",
        "An `impl Interface for Type` says that the type has each function the interface declares, as a method or an associated function of its own. A type that lacks one would leave a call through the interface with nothing to run. A function that is there only under a bound the `impl` does not state, or only in a test file, is missing too.\n\nExample: `impl Ord for Version` where no `fn Version.cmp` is declared, or `impl<T> Show for Pair<T>` beside `fn Pair<T: Show>.show(self)`.\n\nFix: add the function to the type, or the bound to the `impl`.";
    "type-impl-signature-mismatch", false,
        "type's method does not match the signature the interface declares",
        "The function that an `impl Interface for Type` relies on has the interface's signature: the same receiver and mode, the same parameters in number, side of `;`, mode and type (a label keeps its name; positional names are free), and the same result, with `Self` read as the type. A constant of the same name is not a function.\n\nExample: `impl Ord for Version` beside `fn Version.cmp(self, other: Int) -> Ordering`, where `Ord` declares `other: Self`.\n\nFix: give the function the interface's signature, as the message shows it, or remove the `impl`.";
    "type-json-impl-forbidden", false,
        "hand-written `impl Json` or `impl Data`",
        "`Json` and `Data` cannot be implemented by hand: the compiler implements `Data` for every type whose values hold no function, handle or resource, and `Json` for every `Data` type with a JSON codec.\n\nExample: `impl Json for Version`.\n\nFix: remove the `impl`; the compiler supplies it where the type allows.";
    "contract-impl-requires-forbidden", false,
        "`requires` on a method an `impl` line relies on",
        "A caller through an interface sees only what the interface declares. A method that an `impl Interface for Type` relies on and that has a `requires` clause would tighten the contract in a way such a caller cannot see. The error is at the clause, or at the `impl` line when the method is another package's.\n\nExample: `fn Row.get(self, i: Int) -> Int requires i >= 0` beside `impl Table for Row`, whose interface declares `get`.\n\nFix: check the condition in the function's body, or remove the `impl`.";
    "type-impl-member-private", false,
        "`impl` relies on a method that is not `pub`",
        "When an interface and a type are both `pub`, the methods that `impl Interface for Type` relies on are `pub` too: a caller that sees the type and the interface may call them. Where either is private, a private method is enough, but only in the module that defines the type.\n\nExample: `impl Show for Money` beside `fn Money.show(self) -> String`, where `Money` is `pub`.\n\nFix: mark the method `pub`. The safe fix does so when the method is in the same file.";
    "type-method-misplaced", false,
        "method on a type of another module",
        "A method, an associated function or a constant of a type, `fn Order.total(self)`, is declared in the module that defines the type. No other module adds to a type, and none adds to a type the language or the library defines.\n\nExample: `fn Int.double(self) -> Int`, or `fn shapes.Square.area(self) -> Int` outside `app.shapes`.\n\nFix: write a plain function, `fn double(n: Int) -> Int`, or wrap the value in a newtype of your own.";
    "type-method-duplicate", false,
        "second item of one name on a type",
        "A type has one method, associated function or constant of each name, in all the files of its module, whatever the bounds or the parameters. A refinement also has every method of its base, so it does not declare one of the same name, and it does not declare `of`, which every refinement has.\n\nExample: two `fn Box.get`, or `fn Low.clamp(self)` where `type Low = Int in 0..=9`.\n\nFix: give one of them another name; for behaviour of its own, declare a newtype, as in `type Low = new Int`.";
    "type-impl-misplaced", false,
        "`impl` outside the interface's or the type's module",
        "An `impl Interface for Type` lives in the module that defines the interface or the one that defines the type (the type's head: `List<Money>` is `List`'s). An `impl` that covers every type must be in the interface's module.\n\nExample: `impl Show for Int` in a package module.\n\nFix: move the `impl` to the interface's or the type's module, or define a type or an interface of your own.";
    "type-impl-duplicate", false,
        "second `impl` of one interface for one type",
        "A type implements an interface at most once, whatever the interface's arguments, so a second `impl` that covers the same type, a blanket one included, is an error. A refinement is its base with a constraint: an `impl` for a refinement of a type that already implements the interface is a second implementation, and so is one for an operator the base lacks, since an operand is read at its base type.\n\nExample: `impl Conv<Int> for Box` beside `impl Conv<String> for Box`, or `impl Add for Even` where `Even` refines `Int`.\n\nFix: remove the second `impl`; for behaviour of its own, declare a newtype, as in `type Even = new Int`.";
    "type-impl-parameter-unused", false,
        "`impl` type parameter that does not appear in the target type",
        "Every type parameter of an `impl` appears in the type the `impl` is for. One that does not would implement the interface once for every type.\n\nExample: `impl<T> Show for Box`.\n\nFix: remove the parameter, or use it in the target type.";
    "type-operator-not-pure", true,
        "operator method on a resource type",
        "The methods of the operator interfaces, `Ord`, `Add`, `Sub` and `Mul`, must be pure, and a function is pure only when none of its parameters, the receiver included, is a resource. An `impl` of one of them for a resource type gives a method whose receiver is that resource, so it cannot be pure.\n\nExample: `impl Add for Tally` where `Tally` is a `resource type`.\n\nFix: remove the `impl` and give the type a plain method instead, as in `fn Tally.plus(self, other: Tally) -> Tally`, called as `a.plus(b)`.";
    "type-bound-not-satisfied", false,
        "type does not implement the interface",
        "A type argument must implement every interface its bound names.\n\nExample: `stroll(3)` where `fn stroll<T: Walk>(x: T)` and nothing implements `Walk` for `Int`.\n\nFix: write `impl Walk for T` where the type has the interface's methods, or pass a value of a type that implements it.";
    "type-data-not-satisfied", false,
        "type is not `Data`",
        "`==` and `!=`, and anything that needs `Data` (a `T: Data` bound, `string.debug`), take a type that implements `Data`. The compiler implements it for a type whose fields and payloads all do: not for a function type, a `Seq`, a resource, a task, a capability or a handle. A type parameter is `Data` only under the bound `T: Data`.\n\nExample: `a == b` where `a: Holder` and `Holder = { run: fn(Int) -> Int }`.\n\nFix: compare the fields that are `Data`, or add the bound `T: Data`.";
    "type-instantiation-unbounded", false,
        "generic function or type needs a copy for ever larger types",
        "Each set of type arguments gets its own copy of a generic function or type, so the set of copies must be finite. A generic function that calls itself, directly or through other generic functions, with type arguments that grow on each round would need a copy for every size; the error is at the definition, at the call that closes the cycle. So would a generic type whose fields, directly or through other types, use the type itself with growing type arguments; the error is at its declaration, at the field that closes the cycle, whether or not the type is used.\n\nExample: `fn nest<T: Show>(x: T; depth: Int) -> String` that calls `nest(Wrap(x), depth: depth - 1)`, or `type P<T> = { a: Option<P<List<T>>>, d: T }`.\n\nFix: keep the type arguments the same on each round, for example by recursing on a sum type such as `type Tree = | Leaf(v: Int) | Node(inner: Tree)`, or by turning the value into one fixed type (`x.show()`) before the call.";
    "type-tag-field-forbidden", false,
        "variant field named `tag`",
        "`std.json` writes a sum as an object whose `\"tag\"` member names the variant, beside the variant's fields. A field named `tag` would collide with it, so no sum may have one, whether or not it is ever encoded. A record field named `tag` is fine.\n\nExample: `type Event = | Click(tag: String)`.\n\nFix: rename the field, for example to `label`.";
    "type-json-not-satisfied", false,
        "type has no JSON codec",
        "`json.encode`, `json.decode` and `http.json` take a type that implements `Json`, and so does a `T: Json` bound. The compiler implements `Json` for every `Data` type except one that holds an error union or an opaque type of another module; `time.Instant` and `time.Duration` have codecs, and an opaque type has one in its own module. Nobody implements `Json` by hand. A type parameter is `Json` only under the bound `T: Json`.\n\nExample: `json.encode(fetch())` where `fetch() -> Result<Int, NotFound | Denied>`.\n\nFix: convert the value to a type with a codec first, such as a sum that lists the errors, or add the bound `T: Json`.";
    "type-refinement-cycle-forbidden", false,
        "refinement base cycle",
        "A refinement is its base with a constraint, so its chain of bases must end at a type that is not a refinement. Refinements whose bases lead back to one of them have no values to constrain. The error is reported once per cycle, at the base of the declaration that comes last in the package and closes it; no use of a type in the cycle is checked further.\n\nExample: `type A = B in 0..=1` and `type B = A in 0..=1`, or `type Own = Own in 0..=1`.\n\nFix: give one of the refinements a base that is not a refinement, such as `Int`.";
    "type-refinement-chain-excessive", false,
        "refinement base chain deeper than 128 levels",
        "A chain of refinement bases may be at most 128 levels deep. A refinement past that limit, or a use of a type whose chain goes past it, is reported at the base of the declaration over the limit.\n\nExample: a refinement whose base is a refinement of a refinement, 129 levels down.\n\nFix: shorten the chain by giving a refinement in it a base that is not a refinement.";
    "type-refinement-base-oversized", false,
        "refinement base larger than 1024 types",
        "A refinement's base type, with each level's type arguments put in, may hold at most 1024 types, counting each occurrence. A base that grows past that, for example by nesting a generic refinement in its own argument, is reported at the base of the declaration.\n\nExample: a generic refinement whose base repeats its type argument at every level, so that it grows past 1024 types.\n\nFix: use a smaller base, or name an intermediate type to cut the nesting.";
    "type-constant-cycle-forbidden", false,
        "constant needs its own value",
        "A constant's initializer is evaluated at compile time, so it must not need the constant's own value, directly or through other constants.\n\nExample: `let ping: Int = pong` and `let pong: Int = ping + 1`.\n\nFix: give one of the constants a value that does not depend on the others, or compute the value in a function.";
    "type-constant-traps", false,
        "constant initializer traps",
        "A constant's initializer is evaluated at compile time. If evaluating it traps (an overflow, a failed `assert`, a `todo`, a false contract, or a resource limit), the constant has no value, and the program does not compile. The diagnostic names the kind of trap and, when it happens in a function the initializer calls, where.\n\nExample: `let too_big: UInt8 = 200 + 100`.\n\nFix: give the constant a value that fits its type, or compute it in a function that returns a `Result` or an `Option`.";
    "type-constant-unfinished", false,
        "constant initializer does not finish",
        "A constant's initializer is evaluated at compile time, within a budget of 100,000,000 evaluation steps: each expression evaluated, and each item a sequence yields, is one step. An initializer that has not finished when the budget runs out has no value, and the program does not compile. Running out of the budget is not a trap.\n\nExample: `let spin: Int = forever()`, where `forever` loops with `for {}` and never breaks.\n\nFix: make the computation end, or compute the value at run time in a function.";
    "type-constant-foreign-forbidden", false,
        "constant initializer calls foreign code",
        "A constant's initializer is evaluated at compile time, where no foreign code runs, so it must not reach a `foreign fn`, directly or through the bodies of the functions it calls. The check is static: a call on a branch evaluation would not take counts, and so does a call through an interface bound. A call through a function value is reported when evaluation meets it.\n\nExample: `let limit: Int = bound(3)`, where `@trusted_pure` sits above `foreign fn bound(size: Int) -> Int = \"ZSTD_compressBound\"`.\n\nFix: compute the value in a function and call it at run time, or write the constant's value out.";
    "call-positional-type-duplicate", false,
        "two positional parameters share a type",
        "Positional parameters are told apart by type, so two of them must not have the same declared type; a call could swap them unseen. The receiver does not count.\n\nExample: `fn span(start: Int, end: Int)`.\n\nFix: label one or both after `;`: `fn span(start: Int; end: Int)`, called `span(0, end: 9)`.";
    "call-bool-label-missing", false,
        "unlabeled `Bool` parameter",
        "A `Bool` argument says nothing at the call site, so a `Bool` parameter is labeled.\n\nExample: `fn render(page: Page, compact: Bool)` called `render(p, true)`.\n\nFix: `fn render(page: Page; compact: Bool)`, called `render(p, compact: true)`.";
    "call-propagate-operand-invalid", false,
        "`?` on a value that is not an `Option` or a `Result`",
        "`expr?` unwraps a `Result` and returns its `Err` from the enclosing function, or unwraps an `Option` and returns `None`. Its operand must be one of those two.\n\nExample: `let n = count(xs)?` where `count` returns `Int`.\n\nFix: drop the `?`, or make the operand an `Option` or a `Result`.";
    "call-propagate-context-invalid", false,
        "`?` outside a function, closure or test",
        "`?` returns early from the code around it, so it needs an enclosing function, closure or test. At the top of a file, or in a constant, there is nothing to return from.\n\nExample: `let v = lookup(k)?` as a top-level constant.\n\nFix: move the code into a function, or use `match` on the value.";
    "call-propagate-result-mismatch", false,
        "`?` does not fit the function's result",
        "`?` on a `Result` returns its `Err` and on an `Option` returns `None`, so the enclosing function or closure must return a `Result` or an `Option` respectively. The two do not mix, and a function that returns neither cannot use `?`. A closure that uses `?` on both is the same mistake.\n\nExample: `let v = lookup(k)?` where `lookup` returns an `Option` and the function returns a `Result`, or `?` in a function that returns `Int`.\n\nFix: `match` on the value, or convert it: `lookup(k).ok_or(NotFound)?`, or change the function's result.";
    "call-propagate-error-mismatch", false,
        "`?` can return an error the function's error set lacks",
        "`expr?` on a `Result` returns its `Err` from the enclosing function, whose error set must include every member of the error type. An error the set does not include has nowhere to go.\n\nExample: `parse(s)?` where `parse` can fail with `ParseError` and the function returns `Result<Int, IoError>`.\n\nFix: widen the function's error set to include the missing error, or handle it with `match`.";
    "call-value-unused", false,
        "value is computed and never used",
        "An expression statement must have type `()` or `Never`. A value that is computed and dropped is almost always a mistake, and a `Result` that is dropped is an error that goes unseen.\n\nExample: `count(xs)` on a line of its own.\n\nFix: use the value, or discard it on purpose with `let _ = count(xs)`. A `Result` must be handled with `?` or `match`.";
    "call-return-missing", false,
        "final expression of a statement body is never used",
        "The final expression of a function or closure body that contains any statement is an expression statement too: such a body returns with `return`, and only a body that is a single expression returns that expression.\n\nExample: `fn total(xs: List<Int>) -> Int { let n = sum(xs)` then `n }`.\n\nFix: write `return n` (the fix does).";
    "call-discard-forbidden", false,
        "`let _ =` discards a `Result`, error, resource or task",
        "`let _ = expr` discards a value on purpose, but not a `Result` (its error would vanish), a resource (it must be finished) or a task. Outside a test file it also may not discard the error that `Err(e)` or `else e` bound, or the answer of `is_ok` or `is_err`.\n\nExample: `let _ = save(io, doc)`.\n\nFix: `save(io, doc)?`, or `match` on the result and name the errors that may be dropped.";
    "call-result-ok-forbidden", false,
        "`Result.ok` outside a test file",
        "`r.ok()` turns every error into `None`, so a failure that matters looks like a value that is absent. Only a test file may call it.\n\nExample: `let port = read_port(io).ok()`.\n\nFix: pass the error on with `?`, or `match` on the result and name the errors that mean there is no value: `Err(fs.NotFound(_)) => None`.";
    "call-release-todo-forbidden", false,
        "`todo` in a release build",
        "`todo` stands for code not written yet. It type-checks anywhere, and `agl run` traps when it reaches one, but `agl build --release` rejects every `todo` in the package's files, also one that `main` never reaches, one in a test and one in a doc comment's example.\n\nExample: `None => todo` in a `match`, built with `agl build --release`.\n\nFix: write the code it stands for. Until then `agl run` runs the rest.";
    "call-cause-type-unreachable", false,
        "`find_cause` looks for a type that cannot occur",
        "`e.find_cause<T>()` returns the first value of type `T` inside `e`: `e` itself, then the fields of the variant or record it holds, depth first, through `Option` fields but not into collections. When no value of type `T` can occur inside `e`'s declared type, the search could never succeed.\n\nExample: `failure.find_cause<inventory.Error>()` where no variant of `failure`'s type holds an `inventory.Error`.\n\nFix: search for a type the error can carry, or carry the cause in a field of the error type.";
    "call-union-method-missing", false,
        "a union member lacks the interface of the called method",
        "A method of an interface may be called on a union value only when every member of the union implements that interface: the call is a `match` the compiler writes. A member's own method of the same name does not count without an `impl`.\n\nExample: `failure.retry_after()` where `failure: StockError | PriceError` and only `StockError` implements `Retryable`.\n\nFix: write `impl Retryable for PriceError`, or `match` on the union and handle each member yourself.";
    "call-union-signature-mismatch", false,
        "interface method's signature differs by union member",
        "A method called on a union must read the same for every member: it may take `Self` only as its receiver, and its signature must not change with the interface's type arguments each member implements it with.\n\nExample: `e.into()` where `e: Coin | Tag`, `Coin` implements `Into<Int>` and `Tag` implements `Into<String>`: it would return `Int` for one member and `String` for the other.\n\nFix: `match` on the union and call the method on each member yourself.";
    "name-binding-immutable", false,
        "assignment to, or `mut self` call on, an immutable binding",
        "A place that is assigned, passed as `mut`, or used as the receiver of a `mut self` method must start at a `var`, a `mut` parameter or `mut self`, and may then name fields. `let` bindings, pattern bindings, read parameters and constants never change. A name that a `for` over a collection binds is a copy taken from the element, so a change to it, or to a `var` made from it, never reaches the collection.\n\nExample: `let n = 0` then `n = 1`, or `for row in rows { row.push(0) }`.\n\nFix: declare it `var n = 0`, or take the parameter as `mut`. To change every item of a `List`, call `xs.update_all(fn(mut x) { x = x + 1 })`, and for every value of a `Map` `m.update_all(fn(key, mut v) { v = v + 1 })`. To change some, or to stop early, loop over the indexes or the keys and call `update`: `for i in 0..<xs.len() { let _ = xs.update(i, fn(mut x) { x = x + 1 }) }`. `xs` or `m` must itself be a `var` or a `mut` parameter. To change a `Set`, build a new one.";
    "name-temporary-immutable", false,
        "assignment to, or `mut self` call on, a temporary value",
        "A place that is assigned, passed as `mut`, or used as the receiver of a `mut self` method must start at a `var`, a `mut` parameter or `mut self`. A call's result, a literal or a constructor is a temporary with no place to change, so it cannot be assigned or changed.\n\nExample: `make().count = 1`, or `[1, 2].push(3)` where `push` takes `mut self`.\n\nFix: bind the value to a `var` first, as in `var xs = [1, 2]`, and change that.";
    "call-arguments-overlapping", false,
        "overlapping `mut` or `take` arguments",
        "A call may change or give away a variable through one argument only, and must not read it through another at the same time: the callee would see two names for one place. Overlap is judged by the root variable, so two fields of one variable overlap. A read argument counts only when it is itself a place: `f(mut xs, xs.len())` reads before the call. The receiver of a `mut self` or `take self` method counts as a `mut` or `take` argument. A sub-expression that changes a variable while it is evaluated, by passing it `mut` or `take` to a nested call, giving it away in any other way (into a constructor, a tuple or a `let`) or assigning it, must be the only one that uses that variable wherever sub-expressions run in sequence: a call's arguments, receiver or computed callee, an operator's operands, a list's or tuple's elements, an f-literal's placeholders, a `for` range's bounds. So no variable's value depends on the order they run in.\n\nExample: `swap(mut x, y: mut x)`, `bump(mut p.a, by: p.b)`, `v.merge(v)` where `merge` takes `mut self`, `pair(h, b: take h)`, `plus(c, bump(mut c))`, `g(bump(mut c), bump(mut c))`, `c.n + bump(mut c)` or `lend(h, b: Holder(h).done())`.\n\nFix: copy the value first, `let old = v` then `v.merge(old)`. A resource cannot be copied: pass it once. For a nested change, bind the inner call with `let` first: `let k = bump(mut c)` then `plus(c, k)`.";
    "closure-capture-immutable", false,
        "closure assigns to a captured variable",
        "A closure captures by value and works on its own copy, so assigning to a captured `var` or `mut` parameter, passing it as `mut`, or calling a `mut self` method on it would change nothing outside the closure.\n\nExample: `apply(fn(k) { seen = seen + k })`.\n\nFix: return the new value from the closure and assign it outside: `seen = seen + apply(fn(k) { k })`.";
    "closure-resource-capture-forbidden", false,
        "closure captures a resource",
        "A resource is linear: it is never copied, and a closure captures by value. Only a literal written directly as the argument of `group`, `within`, `shielded` or `spawn` may use a surrounding resource: the first three run it once, in the calling task, lending what it only uses and taking what it finishes or gives away; `spawn`'s task takes all it uses. Any other closure that needs a resource takes it as a parameter.\n\nExample: `apply(fn(k) { file.size() })` where `file: fs.File`, or `io.isolate(fn(i) { r.close() })`.\n\nFix: `with_file(file, fn(f) { f.size() })`.";
    "resource-storage-forbidden", false,
        "resource in a `var`, a constant, a collection, a message, a plain record field or a type argument",
        "A resource is linear: it has one owner, which is a parameter, a `let` binding, a function's result (alone or inside `Result` or `Option`), a tuple element, or a field of another resource type. A `var`, a constant, a collection element, a channel message, a field of a type that is not a resource type, and a type argument other than `Option` and `Result` would let it be copied or lost.\n\nExample: `var h = open(path)`, `let h: fs.File = …` at module level, `[h]`, a parameter `files: List<fs.File>`, `type Bag = { file: fs.File }`, or `dup(h)` where `fn dup<T>(x: T) -> (T, T)`.\n\nFix: bind it with `let`, declare the holding type `resource type`, and handle each resource on its own.";
    "resource-wrapped-call-forbidden", false,
        "method called on an `Option` or `Result` that holds a resource",
        "An `Option` or `Result` that holds a resource can only be matched or propagated with `?`. Calling a method on it would copy or drop the resource without the owner knowing.\n\nExample: `open(path).is_ok()` or `r.map(fn(f) { ... })` where `r: Result<fs.File, E>`.\n\nFix: take the resource out with `match` (or `?`) and call the method on the resource or the plain value.";
    "capability-storage-forbidden", false,
        "capability or task stored",
        "Capabilities (`Io`, `Clock`, `Fs`, …, `Test`) and tasks are second-class: they may be a parameter, a `let` binding, an argument, or the direct result of a named function, but not a field, a newtype, a tuple element, a collection element, a type argument, a `var`, a closure's result, or a channel message. This keeps every capability on the stack of the scope that created it; a closure outlives the call that made it.\n\nExample: `type Service = { io: Io }`, `type Key = new Net`, `List<Clock>`, `var c = clock`, `Some(io)`, `fn(i: Io) -> Io { i }`.\n\nFix: pass the capability as a parameter where it is needed.";
    "capability-part-invalid", false,
        "part of a capability type that is not a capability",
        "A capability type names the capabilities a function, a task or `main` receives in place of the whole `Io`. Each part has one capability as its type: `Clock`, `Log`, `Rand`, `Env`, `Proc`, `Fs`, `FsRead`, `FsAdd`, `Net`, `NetConnect`, `NetListen`, `Console`, `ConsolePrint` or `Foreign`. `Io`, `TaskScope`, a `Group`, a second capability type, and any type that is no capability are not parts.\n\nExample: `capability type Job = { io: Io, count: Int }`.\n\nFix: name the capabilities the code uses, as in `capability type Job = { files: FsRead, log: Log }`, and pass a plain value as a parameter of its own. Every capability type opens task groups and has `scope` without a part for it.";
    "closure-capability-capture-forbidden", false,
        "closure captures a capability or task",
        "A closure must not capture a capability or a task: it could carry the authority out of the scope that owns it. A closure that needs authority declares a parameter for it. The one exception: a function literal written directly as the argument of `within` or `shielded` runs once, in the calling task, and may capture a task, so `g.io.within(d, fn(w) { t.join() })` is a timed join.\n\nExample: `apply(fn(k) { tick(io.clock) })`.\n\nFix: `g.spawn(fn(t) { fetch(t, url) })`, taking the capability as the closure's parameter.";
    "resource-value-not-finished", false,
        "resource not finished",
        "A resource releases itself: at the end of its scope, unfinished, it runs its abandon action (a reader closes, a transaction rolls back). A type that could lose data that way declares `requires` and its finishing methods, as `stream.Writer` does with `requires finish`. A value of such a type, or one that holds such a value, must be finished on every path that falls off the end of its scope or returns: by a finishing method, a `defer` of one, returning it, or giving it away with `take`. A path that leaves through `?`, a trap or `todo` abandons it instead. A `_` pattern that matches one drops it unfinished.\n\nExample: `let out = files.create(path)?` on a path that returns without `out.finish()`.\n\nFix: `defer out.finish()?` where it is created, or finish it on that path, return it, or pass it on with `take out`.";
    "resource-value-consumed", false,
        "resource used after it was given away",
        "Passing a resource with `take`, calling a `take self` method on it, returning it, binding it or storing it gives it away: the old name is dead, and a resource has one owner.\n\nExample: `close(take h)` followed by `h.size()`.\n\nFix: use the value before giving it away, or keep it and pass it by read.";
    "resource-take-target-invalid", false,
        "`take self` on a type that is not a resource or task",
        "A receiver written `take self` consumes the value, which only a resource type or a task needs. Any other value is read with `self` or changed with `mut self`.\n\nExample: `fn Counter.finish(take self) -> Int`, where `Counter` is a plain record.\n\nFix: write `self`. A type implementing an interface whose method takes `take self` must itself be a resource or a task.";
    "resource-loan-consumed", false,
        "lent resource finished or given away",
        "A resource passed by read is lent: the caller still owns it, and finishes it. The callee may use it, but must not finish it (a `take self` method), give it away with `take`, bind it with `let` or return it. This holds for a read or `mut` parameter, a read or `mut` `self`, a part a pattern binds of one, and any resource field reached through one.\n\nExample: `fn shut(h: Handle) { h.close() }`, or `self.file.close()` in a method that takes `self`.\n\nFix: take the parameter with `take` (`h: take Handle`, `take self`), and pass it with `take` at each call.";
    "resource-requires-type-invalid", false,
        "`requires` on a type that is not a resource",
        "Only a resource type has `take self` methods that finish it, so only a resource type can declare `requires`. A plain type has nothing to finish.\n\nExample: `type Tx requires commit` (no `resource`).\n\nFix: declare the type a resource type, as in `resource type Tx requires commit`, or remove `requires`.";
    "resource-requires-method-duplicate", false,
        "`requires` names a method twice",
        "`requires` lists the methods that finish a resource type, and each name is listed once.\n\nExample: `resource type Tx requires commit | commit`.\n\nFix: remove the second name.";
    "resource-requires-method-unknown", false,
        "`requires` names a method the type does not have",
        "Each name after `requires` is a method of the type.\n\nExample: `resource type Tx requires commit | close` where `Tx` has no `close`.\n\nFix: declare the method on the type, or remove the name from `requires`.";
    "resource-requires-method-invalid", false,
        "`requires` names a method that does not take `take self`",
        "Each name after `requires` is a method that finishes the type, so it takes `take self`. A method that takes plain `self`, or an associated function with no `self`, does not finish the type.\n\nExample: `resource type Tx requires commit` where `commit` takes `self`.\n\nFix: give the method a `take self` receiver, or name a different method.";
    "resource-defer-target-invalid", false,
        "`defer` of something that is not a call",
        "`defer` states, where a resource is acquired, the one call that finishes it; the call runs when the enclosing block exits normally, in reverse order of the `defer`s. It takes exactly one call, optionally with a trailing `?`, which makes an `Err` from the call the function's result. A name, an operator, an `if`, a constructor such as `Some(x)` or a field read after the call is not a call.\n\nExample: `defer out`, `defer if ok { tx.commit() } else { tx.rollback() }`, `defer out.finish()?.size`.\n\nFix: write the finishing call itself, `defer out.finish()?`; for a choice between calls, make it at the end of the block instead of in a `defer`.";
    "resource-requires-missing", false,
        "resource type holds a field that requires finishing but declares no requires",
        "A value whose type declares `requires` must be finished, and so must anything that holds it. A resource type that has such a field, or a variant carrying one, declares `requires` itself, naming the `take self` methods that finish it, and each of those finishes the field. A tuple, `Option` or `Result` holding such a value carries the obligation with no declaration.\n\nExample: `resource type Upload = { out: stream.Writer<fs.File>, name: String }`.\n\nFix: `resource type Upload requires finish = { … }`, with `fn finish(take self)` finishing `out`.";
    "task-locked-contents-invalid", false,
        "`Locked` contents hold a handle or a function",
        "Values cannot form cycles, which is what lets reference counting free everything. A `Locked` cell can be shared between tasks, so if it could hold a handle (`Sender`, `Receiver`, `Locked`, `Reply`) or a function value, a cell could end up holding a handle to itself. Its contents must be plain data. A type parameter counts unless it is bounded by `Data`.\n\nExample: `task.locked(io, tx)` where `tx` is a `Sender<Int>`, or `task.locked(io, fn(n: Int) -> Int { n })`.\n\nFix: keep the handle outside the cell and lock only the data, or bound the type parameter with `Data`.";
    "task-locked-value-stale", false,
        "change to a `Locked` that rests on an earlier look at it",
        "Each call of `with` or `read` on a `Locked` has the cell to itself, and between two calls another task may change it. A `with` that changes the cell is an error when it rests on an earlier look at the same cell in the same body: it writes a value made from what was read, it is in a branch that what was read chose, or it follows an `if`, `match` or `guard` on what was read that can leave. A `with` whose literal changes nothing is a look, as a `read` is. Only the fields that were used count: a test of `now.enabled` and a change to `s.runs` do not meet.\n\nNo error is given when the `with` looks again and decides by that, when it returns what it found, or when the cell was made in the same body. A `with` that writes a value made from the old look must test against that look: `if sum != now { return false }`. Another test, such as `if sum >= max`, does not make the old value right.\n\nExample: `let now = total.read(io)?` then `total.with(io, fn(mut sum) { sum = now + n })?`. Two tasks that both read 1 both write 1 + n, and one change is lost.\n\nFix: look and change in one `with`: `total.with(io, fn(mut sum) { sum = sum + n })?`. When work that needs `io` comes between, test inside the second `with` that the value is still the one the work began from.";
    "task-locked-read-split", false,
        "`read` of a `Locked` right after a `with` that changed it",
        "Between a `with` and the `read` after it another task may change the cell, so the `read` may give that task's value and not the one this task wrote. It is an error in the same body when nothing between the two can wait for another task. A log line and `io.clock.now()` do not wait. A `read` after a call that may wait is a new look, and so is one in a loop that the `with` is not in; a `read` of a cell made in the same body is accepted.\n\nExample: `cell.with(io, fn(mut n) { n = n + 1 })?` then `return cell.read(io)`. Two tasks that call this can both get 2.\n\nFix: return the value from the `with`: end its literal with `return n`, and use what `cell.with(...)?` gives.";
    "task-message-type-invalid", false,
        "channel message holds a `Receiver` or a function",
        "Values cannot form cycles. A message that carried a `Receiver` or a function value could take a channel's own receiving end into its buffer, and the channel would keep itself alive. So a channel's message type holds no `Receiver` and no function value. A `Sender` may be sent. A type parameter counts unless it is bounded by `Data`.\n\nExample: `task.channel<Receiver<Int>>(io, capacity: 1)`, or `task.channel<fn(Int) -> Int>(io, capacity: 1)`.\n\nFix: send plain data or a `Sender`, and give the receiving task its `Receiver` when it is spawned.";
    "select-arm-invalid", false,
        "select arm is not a direct recv or send",
        "A `select` makes exactly one of the channel operations written in its arms, so each arm's expression must end in a direct call to `recv` on a `Receiver` or `send` on a `Sender`. A helper that calls `recv` inside it, a `?` after the call, or a method of the same name on another type is not one.\n\nExample: `x = inbox.recv(io)? => …`, `x = next(inbox, io) => …`, `x = items.first() => …`.\n\nFix: write the channel call itself as the arm's expression, `x = inbox.recv(io) => …`, and handle the value in the arm's body.";
    "select-else-missing", false,
        "`select` with every arm guarded has no `else` arm",
        "An `else` arm runs when every other arm of a `select` is off, which only a false guard does. So `else` is required when every arm has a guard, for the case that every guard is false.\n\nExample: `select { x = a.recv(io) if open => ... }`.\n\nFix: add `else => ...` to handle the case where every guard is false.";
    "select-else-unreachable", false,
        "`select` `else` arm can never run",
        "An `else` arm runs when every other arm of a `select` is off, which only a false guard does. When some arm has no guard it is always on, so the `else` arm could never run.\n\nExample: `select { x = a.recv(io) => ..., else => ... }`.\n\nFix: remove the `else` arm, or guard every other arm.";
    "select-channel-arm-missing", false,
        "`select` has no channel arm",
        "A `select` waits on channel operations and makes one of them, so it needs at least one arm that is a `recv` or a `send`. With none it would never make a call: `select {}` waits for nothing, and `select { else => x, }` is only `Ok(x)`.\n\nExample: `select {}`, `select { else => 0, }`.\n\nFix: add the channel arms the `select` waits on, or write the value without a `select`.";
    "select-guard-not-pure", false,
        "select guard is not pure",
        "A guard decides whether an arm is on before any channel operation is made, so it must be pure: it names no capability, no task and no resource. A guard that did I/O, or read a resource, would act even when its arm is not chosen.\n\nExample: `x = a.recv(io) if io.clock.now() > start => …`, or `x = a.recv(io) if ready(io) => …`.\n\nFix: compute the condition before the `select`, into a `Bool` local, and name that local in the guard.";
    "contract-clause-not-pure", false,
        "contract clause is not pure",
        "A `requires` or `ensures` clause states what holds before or after a call, so it must be pure: it names no capability, task or resource that it receives from outside, that is a parameter, `self` or `result`. It may read plain values and handles, call functions on them, and name `old(x)` and `result` when these are plain. A clause that did I/O, or read a resource it was given, would act on the world each time it is checked. A resource the clause makes itself from plain values is not judged, nor is a name the clause binds to one. The function itself may take a capability or a resource; only its clauses may not name one. A function literal in a clause is judged by the capture rules instead.\n\nExample: `fn after(io: Io, start: Instant) -> Bool requires io.clock.now() > start`, or `fn make(n: Int) -> Feed ensures result.id_of() == n` with `resource type Feed`.\n\nFix: compute the value the clause needs into a plain parameter and state the contract over that, or check the condition in the body.";
    "contract-refinement-not-proved", false,
        "value not proved to lie in its refinement",
        "A value accepted at a refined type must be proved to lie in its range, without a solver: the checker computes an interval for every integer expression (literals; parameters, fields and call results take their type's range; a `let` name takes its initializer's; `+ - * / %`, `-`, `min`, `max`, `abs` and `clamp` compute theirs) and narrows a name by the comparisons and patterns that guard it. A `Float`, `len` or `matching` refinement is proved for literals only.\n\nExample: `fn to_pct(x: Int) -> Pct { x }` with `type Pct = Int in 0..=100`, or `let p: Pct = n + 1` with `n: Pct`.\n\nFix: check the value with `Pct.of(x)`, which returns an `Option<Pct>`; clamp it into the range with `x.clamp(low: 0, high: 100)`; guard it, as in `if x >= 0 && x <= 100 { x } else { 0 }`; or, where only the caller's care makes it true, state it with `assert x >= 0 && x <= 100, \"…\"`, which narrows the rest of its block and traps when it is false.";
    "contract-requires-violated", false,
        "a call makes a `requires` clause certainly false",
        "At each call to a function of the package, the checker evaluates the callee's `requires` clauses under the interval rules, with each argument at its interval: a literal is one value, a parameter or call result has its type's range, and a comparison that guards a name, or that an `assert` before the call states, narrows it. A clause that no value the arguments can hold makes true is an error. A clause the rules cannot decide, or that its arithmetic makes trap, is checked at run time; so is every clause called through a function value.\n\nExample: `positive(0)` where `fn positive(n: Int) -> Int requires n > 0`, or `positive(n)` in the `else` of `if n > 0`.\n\nFix: guard the call, as in `if n > 0 { positive(n) } else { … }`, or pass a value the clause allows.";
    "contract-invariant-violated", false,
        "a record's `ensures` clause is certainly false where the value is made or changed",
        "A record type may state a fact about its fields, `type Span = { low: Int, high: Int } ensures low <= high`. It is checked wherever a value of the type is made or changed: a constructor call, a record update, an assignment to a field at any depth, and a call that took the value, or part of it, as `mut`. At each of these the checker evaluates the clause under the interval rules: a field just written has its value's interval, and any other field has its type's range. A clause that no value the fields can hold makes true is an error. A clause that is proved is not run; any other is checked at run time, and a false one is a `Contract` trap.\n\nExample: `Span(low: 5, high: 1)`, or `s.count = -1` where the type of `s` ends in `ensures count >= 0`.\n\nFix: pass values the clause allows, or guard the site, as in `if a <= 10 { Span(low: a, high: 10) } else { … }`. When two fields change together, write both at once, `s = Span(low: a, high: b)`, since each assignment is checked on its own.";
    "contract-matching-pattern-invalid", false,
        "`matching` pattern outside the subset",
        "A `matching` pattern must match the whole text. So that matching takes linear time, a pattern allows only literal characters, classes such as `[a-z]` and `[^0-9]`, `.`, groups `( )`, `|`, and the quantifiers `*`, `+`, `?`, `{m}` and `{m,n}` with `m < n`, each repetition with one spelling (`?`, not `{0,1}`). A pattern holds at most 10000 atoms (a literal character, a class or `.`), each repetition counting as many copies of its operand as its upper bound. Backreferences, lookaround, shorthand classes such as `\\d`, anchors and lazy or possessive quantifiers are outside it. Outside a class, each of `\\ . [ ] ( ) | * + ? { } ^ $` is written with a `\\` before it; inside one, each of `\\ ] [ - ^`. The pattern is the decoded string, so the escape `\\.` is written `\"\\\\.\"` in source. The message names the first construct outside the subset.\n\nExample: `type Code = String matching \"\\\\d{3}\"`, or `type Word = String matching \"^[a-z]+$\"`.\n\nFix: write the construct within the subset: `[0-9]{3}` for `\\d{3}`, and `[a-z]+` without the anchors.";
    "contract-divisor-zero", false,
        "integer divisor may be zero",
        "Integer `/` and `%` have no trap for a zero divisor: the divisor's interval must exclude zero. A parameter, field or call result has its type's range, so a `Positive` divisor is proved and an `Int` one is not. A comparison that guards a name narrows it, and a guard `b != 0`, an `assert` of it, or an exit on `b == 0`, proves a divisor nonzero when it is a `let`, a `var` or a parameter not taken `mut`, until an assignment or a `mut` pass changes it.\n\nExample: `fn ratio(a: Int, b: Natural) -> Int { a / b }`.\n\nFix: take the divisor as `Positive`, or guard it, as in `if b != 0 { a / b } else { 0 }`.";
    "contract-allocation-forbidden", false,
        "`@noalloc` function allocates",
        "A function or method marked `@noalloc` does not allocate, in its body or its `requires` and `ensures` clauses. These allocate: a list literal, the empty one included; an f-string with a placeholder; a closure that captures a binding; a value of a recursive sum type, as built (`Some(c)` allocates when `c`'s type holds an `Option` of itself); a call of a function or method not marked `@noalloc`, and a call through a function value, an interface or a bound; an operator that runs an `impl` method not marked; a `for` over a `Seq`; and a record made or changed where its `ensures` is not proved, when that clause does one of these. A call of a marked function allocates nothing here: its own body is checked. The library marks the reads that never allocate (`len`, `is_empty` and `get` on the collections and text, `abs`, `min`, `max` and `pow` on `Int` and `Float`, and `Option` and `Result` queries such as `is_some` and `or`); any other library call allocates. `todo` and an `assert`'s message are built only on the way to a trap, and are not checked.\n\nExample: `@noalloc fn total(xs: List<Int>) -> Int { xs.reverse().len() }`, or `@noalloc fn show(n: Int) -> String { f\"{n}\" }`.\n\nFix: compute the value without allocating, as with a `for` over the list, or remove `@noalloc`.";
    "contract-trap-forbidden", false,
        "`@notrap` function can trap",
        "A function or method marked `@notrap` cannot raise an `Assertion`, `Contract`, `Todo` or `Overflow` trap, in itself or in anything it calls. These are errors in it: an `assert`; a `todo`; a `+`, `-`, `*`, `/` or negation on integers whose result is not proved to fit its type; a `requires` clause of its own, or an `ensures` clause not proved; a record made or changed where its `ensures` is not proved; a call of a function or method not marked `@notrap`, and a call through a function value, an interface, a bound or a union; an operator or an f-string placeholder that runs an `impl` method not marked; a `for` over a `Seq`; and any use that may run code the compiler does not check, of a dependency that is not loaded or a library type it does not model. No library function is marked yet, so every library call is an error. A call of a marked function is accepted: its own body is checked. `OutOfMemory` and `StackOverflow` are outside the promise, so allocation and recursion are accepted.\n\nExample: `@notrap fn next(n: Int) -> Int { n + 1 }`.\n\nFix: give the parameters refined types, or guard the value, as in `if n < 1000 { n + 1 } else { n }`; mark the function called; or remove `@notrap`.";
    "test-type-forbidden", false,
        "`Test` named outside a test file",
        "`Test` is a capability that exists only in test files: the `*_test.agl` files beside a module's other files, and the files under `spec/`. A test, or a helper that checks something, takes `t: Test` as a parameter; ordinary code never names the type.\n\nExample: `fn check_total(t: Test)` in `src/quotes/quote.agl`.\n\nFix: move the function into `src/quotes/quote_test.agl`.";
    "test-bench-misplaced", false,
        "bench outside `spec/`",
        "A bench lives in a file under `spec/`, so that its budget is human-owned. A bench anywhere else, a `*_test.agl` file included, is an error; its body is still checked.\n\nExample: `bench \"sum\" budget(allocs: 0) { ... }` in `src/main.agl`.\n\nFix: move the bench into a file under `spec/`, such as `spec/perf.spec.agl`. That file is a module of its own (`module <package>.spec`): it must `import` the package and sees only its `pub` items.";
    "test-module-import-forbidden", false,
        "import of a module that holds only test files",
        "Test files are left out of builds. A module made only of test files therefore does not exist in a build, and no other module may import it.\n\nExample: `import quotes.fixtures` where the module `quotes.fixtures` has only `*_test.agl` files.\n\nFix: move what is shared into an ordinary module, or stop importing the test module from outside the tests.";
    "test-item-use-forbidden", false,
        "test-file item used by code outside the module's test files",
        "Test files are left out of builds, so nothing outside them may refer to an item a test file declares. The module's test files share its namespace and may use each other's items.\n\nExample: `src/quotes/quote.agl` calls `fake_deps()`, declared in `src/quotes/quote_test.agl`.\n\nFix: move the item into an ordinary file of the module, or stop using it outside the tests.";
    "test-shipped-impl-forbidden", false,
        "`impl` in a test file for a type and interface that ship",
        "An `impl` in a test file must be for a type or an interface declared in a test file: a test must not change which `impl` the shipped code sees.\n\nExample: `impl Show for Quote` in `quote_test.agl`, where `Quote` is declared in `quote.agl`.\n\nFix: move the `impl` beside its type, or wrap the type in one the test file declares.";
    "test-signature-invalid", false,
        "`test_` function with another signature",
        "A function whose name starts with `test_` is a test. A test is private, takes no type parameters, has exactly one parameter, of type `Test`, and returns nothing or a `Result<(), E>`. A `test_` function of any other shape is an error, so a test cannot be skipped by a signature slip.\n\nExample: `fn test_totals(t: Test, cart: Cart)`, or a `pub fn test_totals(t: Test)`.\n\nFix: give the test the signature `fn test_totals(t: Test)`. For other shapes, rename the function without the `test_` prefix.";
    "test-method-prefix-forbidden", false,
        "method named with the `test_` prefix",
        "A test is a top-level function. A method, a type's own or an interface's, must not have a name that starts with `test_`, since it would read as a test that the runner cannot run.\n\nExample: `fn Cart.test_total(self)`.\n\nFix: rename the method without the `test_` prefix, or make it a top-level `fn test_total(t: Test)`.";
    "test-helper-unused", false,
        "helper in a test file that nothing calls",
        "In a test file, every function whose name does not start with `test_` is a helper, and the runner never runs a helper. A helper that nothing calls is an error, so a test whose `test_` prefix was forgotten cannot go unrun in silence. A call from the helper's own body does not count.\n\nExample: `fn totals_match(t: Test) { … }` in `cart_test.agl`, called from nowhere.\n\nFix: if it is a test, name it `test_totals_match`; otherwise call it from a test, or remove it.";
    "test-simulation-forbidden", false,
        "`std.testing` used outside a test file",
        "The functions of `std.testing` set up the simulated world, and may be used only in test files: the `*_test.agl` files beside a module's other files, and the files under `spec/`. Each takes the simulated `Io` a test gets as `t.io`.\n\nExample: `testing.file(io, \"a.txt\", content: \"a\")` in `src/main.agl`.\n\nFix: move the call into a test in a `*_test.agl` file, passing `t.io`.";
    "test-integration-item-forbidden", false,
        "integration test item or impl reached from another file",
        "Only integration tests, in `spec/*.integration.agl` files, may use the real `Io`. For the same reason only an integration test file may use an item declared in one, such as a helper that calls `t.system()`, and an `impl` in an integration test file must be for a type declared in an integration test file.\n\nExample: `src/quotes/quote_test.agl` calls a helper declared in `spec/net.integration.agl`.\n\nFix: move the item into a file that may use it, or move the use into an integration test file.";
    "test-system-io-forbidden", false,
        "`t.system()` outside an integration test",
        "`t.system()` gives the real `Io`. Only integration tests, in `spec/*.integration.agl` files, may use it; they run only under `agl test --integration`. Every other test runs against the simulated `t.io`.\n\nExample: `let io = t.system()` in `src/quotes/quote_test.agl`.\n\nFix: use `t.io`, or move the test into a `spec/*.integration.agl` file.";
    "test-inputs-unsatisfiable", false,
        "inputs cannot be generated",
        "`agl test` checks the `ensures` of every pure function whose parameters are `Data`: it generates argument sets from the parameter types, keeps those that satisfy `requires`, and calls the function with 100 of them. When over 90% of the sets it generates fail `requires`, and over 90% of a second round nearer zero, the test fails with this code, at run time, naming the clause most often false: the types let in far more values than the function accepts. When the types hold at most 1,000 argument sets every one is tried, and the test fails only if `requires` refuses them all.\n\nExample: `fn hundreds(n: Int) -> Int requires n % 100 * 2 == 86 ensures result == n`.\n\nFix: give the parameter a refinement type that holds what `requires` checks: for `requires n >= 0 && n <= 100`, declare `type Pct = Int in 0..=100` and take `n: Pct`, so every generated value is one the function accepts.";
    "foreign-grant-missing", false,
        "foreign item in a package the manifest does not grant",
        "Foreign code sits outside every guarantee of the language, so it is off unless a human turns it on. A package may declare a `foreign fn` or a `foreign resource type` only when the root manifest lists it under `[grants] foreign`. The package is reported once, at its first foreign item. `agl.toml` is a protected path, so no tool adds the grant: a new grant shows in review.\n\nA dependency that declares foreign items is reported in the root's `agl.toml`, at the `[dependencies]` entry through which the package is reached. It is granted by listing the root's handle for it: the dependency's own package name grants nothing, and neither do its own `[grants]`. A package reached only through another dependency is granted by declaring it directly under the root's `[dependencies]`, at the same location, and listing that handle.\n\nExample: package `app` declares `foreign fn tick(native: Foreign) -> Int = \"tick\"`, and its `agl.toml` has no `[grants]` table.\n\nFix: if the foreign code is meant, add `[grants]` then `foreign = [\"app\"]` to `agl.toml`, or list the dependency's handle there; otherwise remove the foreign items.";
    "foreign-receiver-forbidden", false,
        "foreign function takes `self`",
        "A foreign function is not a method: it has no `self`. Its parameters map to C types, and a receiver has no C counterpart.\n\nExample: `foreign fn len(self) -> Int = \"len\"`.\n\nFix: take the value as a named parameter, as in `foreign fn len(native: Foreign, b: Bytes) -> Int = \"len\"`.";
    "foreign-capability-missing", false,
        "foreign function names no authority",
        "C can do anything the process can, so a `foreign fn` names the authority its caller must hold. It takes a `Foreign`, got from `io.native` and not passed to C; or it takes a foreign resource type, lent or with `take`, which is already the authority to act on that one thing; or it is marked `@trusted_pure`, its author's word that it only computes a result from its arguments. Making a resource is an act, so a function that only returns one takes a `Foreign`. The rule holds in every package, whether or not the manifest grants foreign code.\n\nExample: `foreign fn now_ms() -> Int = \"now_ms\"`.\n\nFix: take the capability, `foreign fn now_ms(native: Foreign) -> Int = \"now_ms\"`, and pass `io.native` at each call (`agl fix --review` adds the parameter). Write `@trusted_pure` above the function only when it reads nothing but its arguments and changes nothing but its `mut` ones.";
    "foreign-signature-type-invalid", false,
        "parameter or result type that cannot cross to C",
        "A foreign function's parameters and result map to C types, so only these may appear. A parameter is an integer type (`Int8` to `Int`, `UInt8` to `UInt64`, `c.Size`), `Float32`, `Float` or `Bool` by value; `Bytes`, `String` or `c.Str`, lent for the call; `mut Bytes`, which C fills; a foreign resource type of the package, lent or given away with `take`; or `Foreign`, which is not passed to C. No other capability may appear, `Io`, `TaskScope` and a capability type included, because nothing holds C to less than everything. The result is none, a by-value type, a foreign resource type, or `Option` of one, `None` when C returns `NULL`. Records, sums, collections, tuples, function values, other newtypes and refinements do not cross.\n\nExample: `foreign fn sum(xs: List<Int>) -> Int = \"sum\"`, or `foreign fn name() -> String = \"name\"`.\n\nFix: pass what C can read, such as `Bytes` and a count, take `Foreign` in place of any other capability, or write a small C shim that takes the plain values and builds the structure.";
    "foreign-symbol-invalid", false,
        "foreign symbol is not a C identifier",
        "The text after `=` in a `foreign fn` or a `foreign resource type` is the C symbol the item binds: the function to call, or the function that abandons a resource. It must be a C identifier, a letter or underscore followed by letters, digits or underscores, so a typo or a stray space is caught here and not by the linker.\n\nExample: `foreign fn bound(size: c.Size) -> c.Size = \"ZSTD compressBound\"`, or `foreign resource type Stream = \"\"`.\n\nFix: write the exact name the C library exports, as `\"ZSTD_compressBound\"`. For a C function whose name is not an identifier, or a macro, export a wrapper from the package's C shim and bind that.";
    "type-sql-statement-invalid", false,
        "SQL statement is not a plain literal",
        "A SQL statement has type `sql.Statement`, and only a plain string literal (one line or a `\"\"\"` block) becomes one, from context. An `f` literal or any other `String` would let values into the SQL text, which is how injection happens.\n\nExample: `run(f\"select * from users where id = {id}\")`, or `run(query)` with `query: String`.\n\nFix: write the SQL in place as a plain literal and pass the values as parameters; to name a statement, annotate it: `let q: sql.Statement = \"select 1\"`.";
    "package-interface-stale", false,
        "`api.agli` differs from what `agl api` would write",
        "Each module under `src/` has a committed `api.agli`, written by `agl api`: every `pub` item without its body, with its contracts and its derived `reaches`, `traps` and `foreign` lines. `agl api --check` reports a file that differs from what `agl api` would write. The file is a protected path, so a change to the public interface is visible in review.\n\nExample: a function gained a parameter, or a function it calls gained an `assert`, and `api.agli` was not regenerated.\n\nFix: run `agl api`, then review and commit the change.";
    "package-interface-missing", false,
        "module has no `api.agli`",
        "Each module under `src/` has a committed `api.agli`, written by `agl api`. `agl api --check` reports a module that has none.\n\nExample: a new module `src/quotes` with no `api.agli` beside its files.\n\nFix: run `agl api`, then review and commit the new file.";
    "package-interface-misplaced", false,
        "`api.agli` in a directory that is not a module",
        "An `api.agli` belongs beside the files of a module. `agl api --check` reports one left in a directory that is no longer a module.\n\nExample: a module's files were moved or deleted, and its `api.agli` stayed behind.\n\nFix: delete the stale `api.agli`, or restore the module it described.";
    "package-dependency-invalid", false,
        "a dependency does not check",
        "A build checks each dependency on its own, in its own directory, before the package that uses it. A dependency with any diagnostic in its own `agl.toml` or `src/` files does not load: the package reports it once, at the `[dependencies]` entry through which it is reached, naming the dependency, how many diagnostics it has and the first of them. The uses of its handle then check against nothing, so they give no second diagnostic. Formatting is not judged across packages.\n\nExample: `billing = { path = \"../billing\" }` where `../billing/src/main.agl` has a type mismatch.\n\nFix: run `agl check` in the dependency's directory and fix what it reports.";
    "package-manifest-missing", false,
        "no `agl.toml` at a dependency's `path`",
        "A path dependency names a directory that holds a package: its `agl.toml` and `src/`. A `path` is relative to the directory of the manifest that writes it. When there is no `agl.toml` there, the package cannot be loaded: it is reported once, at the `[dependencies]` entry through which it is reached, and the uses of its handle check against nothing.\n\nExample: `billing = { path = \"../billing\" }` with no `../billing/agl.toml`.\n\nFix: correct the `path`, or create the package there.";
    "package-cycle-forbidden", false,
        "packages depend on each other in a cycle",
        "Packages form a graph without cycles: no package may reach itself through `[dependencies]`, the package being checked included. The cycle is reported once, at the `[dependencies]` entry through which it is reached, and no package on it loads.\n\nExample: `app` depends on `billing = { path = \"../billing\" }`, and `billing` on `app = { path = \"../app\" }`.\n\nFix: move what both need into a third package that each depends on.";
    "package-revision-duplicate", false,
        "two manifests ask for different revisions of one package",
        "A build holds one revision of each package. Every manifest the build reads may ask for a git package at a `rev`; two `rev`s agree when one is a prefix of the other, as `4f2a9c1` and `4f2a9c1e6d`. When the `agl.toml` of the package being checked has an entry for it, that entry decides and the others are not compared; two such entries must agree with each other. Otherwise the first `rev` that disagrees with an earlier one is reported once, at the `[dependencies]` entry through which the manifest asking for it is reached, naming both manifests and both revisions. `agl.toml` is a protected file, so no fix is offered.\n\nExample: `a` asks for `x = { git = \"https://example.com/x.git\", rev = \"4f2a9c1\" }` and `b` for the same `git` at `rev = \"9e8d7c6\"`.\n\nFix: add an entry for the package to the root's `[dependencies]` with the revision the build should use, or make the dependencies agree.";
    "package-name-missing", false,
        "agl.toml has no `[package] name`",
        "A package's `agl.toml` must have a `[package]` table whose `name` is a module name (`[a-z_][a-z0-9_]*`, not a reserved word, not `std`).\n\nExample: an `agl.toml` with no `[package]` table.\n\nFix: add `[package]` with `name = \"my_service\"`.";
    "package-manifest-invalid", false,
        "agl.toml is not valid TOML or has the wrong shape",
        "A package's `agl.toml` is TOML with these top-level tables, each optional but `[package]`: `[package]`, whose `name` is a module name (`[a-z_][a-z0-9_]*`, not a reserved word, not `std`) and whose `version` and `edition` are strings; `[dependencies]`, one handle per package, each `{ path = \"...\" }` or `{ git = \"...\", rev = \"...\" }`; `[grants]`, whose `foreign` is a list of package names; `[protect]`, whose `paths` is a list of strings; `[foreign]`, whose `sources` lists the package's C files as paths of plain names joined by `/` and whose `link` lists library names, each plain name `[A-Za-z0-9_][A-Za-z0-9_.+-]*` and listed once; and the toolchain's `[bootstrap.limits]`, whose `calls`, `heap_mib`, `stack_mib` and `steps` are positive integers. Text that is not TOML, a table or value of the wrong shape, and any other top-level table are errors, reported at that value or table name, so a misspelled table is never ignored.\n\nExample: `name = \"my-service\"`, `[grants]` then `foreign = \"app\"`, `[foreign]` then `link = [\"-lzstd\"]`, or a table named `[foriegn]`.\n\nFix: `name = \"my_service\"`, `foreign = [\"app\"]`, `link = [\"zstd\"]`, `[foreign]`: write the shape the message names.";
}

pub fn lookup(code: &str) -> Option<&'static CodeInfo> {
    ALL.iter().find(|c| c.code == code)
}

/// The names a type mismatch is reported under: a value, an argument, an operator, a pattern
/// or a union whose type does not fit. Passes that treat one of them as the root cause of what
/// follows inside its span match on this list.
pub const TYPE_MISMATCH: &[&str] = &[
    "match-pattern-mismatch",
    "match-field-count-mismatch",
    "match-field-form-invalid",
    "match-field-unknown",
    "match-field-duplicate",
    "match-field-order-invalid",
    "match-field-missing",
    "match-rest-unused",
    "type-value-mismatch",
    "type-argument-count-mismatch",
    "call-type-argument-mismatch",
    "call-arguments-mismatch",
    "call-mode-marker-mismatch",
    "call-value-not-callable",
    "type-operator-not-defined",
    "type-union-misplaced",
    "type-union-member-invalid",
    "type-value-not-iterable",
    "type-range-bounds-mismatch",
];

/// The names of a use that the visibility rules forbid: a private member, constructor or
/// interface, or a `pub opaque` value made, read or changed outside its module.
pub const NOT_VISIBLE: &[&str] = &[
    "name-member-private",
    "name-constructor-private",
    "name-private-type-exposed",
    "name-opaque-fields-private",
    "type-opaque-construction-forbidden",
    "type-opaque-mutation-forbidden",
    "test-call-forbidden",
];

/// The names of a name or member that does not resolve to what its place needs.
pub const UNRESOLVED: &[&str] = &[
    "name-value-unknown",
    "name-type-unknown",
    "name-member-unknown",
    "name-type-value-forbidden",
    "name-constructor-value-forbidden",
    "name-method-value-forbidden",
    "call-method-receiver-missing",
    "call-function-receiver-forbidden",
    "type-interface-mismatch",
    "type-interface-value-forbidden",
];

/// The names of a token the grammar does not accept where it stands.
pub const UNEXPECTED_TOKEN: &[&str] = &[
    "syntax-token-unexpected",
    "syntax-parser-stalled",
    "syntax-rest-pattern-misplaced",
    "syntax-tuple-element-missing",
    "syntax-attribute-forbidden",
    "syntax-attribute-spelling-stale",
    "syntax-closing-angle-ambiguous",
    "syntax-range-value-forbidden",
    "syntax-range-end-ambiguous",
    "syntax-literal-not-plain",
    "syntax-select-else-misplaced",
    "syntax-string-prefix-detached",
    "syntax-guard-error-missing",
    "syntax-guard-error-forbidden",
    "syntax-impl-block-forbidden",
];

/// The names of an `impl` that does not match its interface.
pub const IMPL_MISMATCH: &[&str] = &[
    "type-impl-member-missing",
    "type-impl-signature-mismatch",
    "type-impl-member-private",
    "type-json-impl-forbidden",
    "contract-impl-requires-forbidden",
];

/// The names the pattern, name, import and type checks report. The proof passes treat each as
/// the root cause of a value inside its span.
pub const NAME_AND_TYPE: &[&str] = &[
    "match-arms-not-exhaustive",
    "match-coverage-uncheckable",
    "match-arm-unreachable",
    "match-binding-pattern-refutable",
    "match-loop-pattern-invalid",
    "match-loop-pattern-refutable",
    "match-guard-pattern-invalid",
    "match-guard-pattern-refutable",
    "match-guard-not-diverging",
    "match-error-ignored",
    "name-module-line-mismatch",
    "name-module-directory-invalid",
    "name-spec-directory-forbidden",
    "name-variant-duplicate",
    "import-module-duplicate",
    "import-qualifier-duplicate",
    "import-cycle-forbidden",
    "name-qualifier-invalid",
    "package-handle-duplicate",
    "package-handle-invalid",
    "import-alias-redundant",
    "import-alias-ambiguous",
    "import-alias-duplicate",
    "import-item-forbidden",
    "name-shadowing-forbidden",
    "name-binding-unused",
    "name-change-unused",
    "import-name-unused",
    "name-plain-placeholder-forbidden",
    "name-function-deprecated",
    "name-type-deprecated",
    "name-impl-deprecation-forbidden",
    "name-attribute-unknown",
    "name-self-misplaced",
    "type-main-signature-invalid",
    "name-item-duplicate",
    "name-prelude-redefinition-forbidden",
    "type-bound-duplicate",
    "type-union-member-duplicate",
    "name-member-private",
    "name-constructor-private",
    "name-private-type-exposed",
    "name-opaque-fields-private",
    "type-opaque-construction-forbidden",
    "type-opaque-mutation-forbidden",
    "test-call-forbidden",
    "import-module-unknown",
    "name-value-unknown",
    "name-type-unknown",
    "name-member-unknown",
    "name-type-value-forbidden",
    "name-constructor-value-forbidden",
    "name-method-value-forbidden",
    "call-method-receiver-missing",
    "call-function-receiver-forbidden",
    "type-interface-mismatch",
    "type-interface-value-forbidden",
    "match-pattern-mismatch",
    "match-field-count-mismatch",
    "match-field-form-invalid",
    "match-field-unknown",
    "match-field-duplicate",
    "match-field-order-invalid",
    "match-field-missing",
    "match-rest-unused",
    "type-value-mismatch",
    "type-argument-count-mismatch",
    "call-type-argument-mismatch",
    "call-arguments-mismatch",
    "call-update-rest-unused",
    "call-mode-marker-mismatch",
    "call-value-not-callable",
    "type-operator-not-defined",
    "type-union-misplaced",
    "type-union-member-invalid",
    "type-value-not-iterable",
    "type-range-bounds-mismatch",
    "type-error-never-returned",
    "type-literal-unrepresentable",
    "type-refinement-range-empty",
    "type-conversion-lossy",
    "call-type-argument-missing",
    "type-annotation-missing",
    "closure-parameter-type-missing",
    "type-union-member-ambiguous",
    "call-method-ambiguous",
    "type-impl-member-missing",
    "type-impl-signature-mismatch",
    "type-impl-member-private",
    "type-method-misplaced",
    "type-method-duplicate",
    "type-json-impl-forbidden",
    "contract-impl-requires-forbidden",
    "type-impl-misplaced",
    "type-impl-duplicate",
    "type-impl-parameter-unused",
    "type-operator-not-pure",
    "type-bound-not-satisfied",
    "type-data-not-satisfied",
    "type-instantiation-unbounded",
    "type-tag-field-forbidden",
    "type-json-not-satisfied",
    "type-refinement-cycle-forbidden",
    "type-refinement-chain-excessive",
    "type-refinement-base-oversized",
    "type-constant-cycle-forbidden",
    "type-constant-traps",
    "type-constant-unfinished",
    "type-constant-foreign-forbidden",
];

/// The areas a name may start with (spec section 14). Adding one is a change to the spec.
/// Whether `code` is one of the formatter's diagnostics (spec section 14 area `format`): a file
/// not in canonical form. Passes that look for a real error in a file skip these.
pub fn is_format(code: &str) -> bool {
    code.starts_with("format-")
}

pub const AREAS: &[&str] = &[
    "lex",
    "format",
    "syntax",
    "match",
    "name",
    "import",
    "type",
    "call",
    "closure",
    "capability",
    "resource",
    "task",
    "select",
    "contract",
    "test",
    "package",
    "foreign",
];

/// Whether `name` has the shape spec section 14 gives a diagnostic name: three or four
/// lowercase words joined by hyphens, area first. Four words only when the subject has two
/// words or the problem is negated with `not` (third word), never both. A `foreign` name may
/// instead name a foreign idiom's construct in its two or three remaining words.
pub fn well_formed(name: &str) -> bool {
    let words: Vec<&str> = name.split('-').collect();
    let shaped = words.iter().all(|w| {
        !w.is_empty()
            && w.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    let Some(&area) = words.first() else {
        return false;
    };
    if !shaped || !(3..=4).contains(&words.len()) || !AREAS.contains(&area) {
        return false;
    }
    if area == "foreign" {
        return true;
    }
    let nots: Vec<usize> = words
        .iter()
        .enumerate()
        .filter(|&(_, w)| *w == "not")
        .map(|(i, _)| i)
        .collect();
    nots.is_empty() || (words.len() == 4 && nots == [2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_name_is_well_formed_and_unique() {
        let mut seen = HashSet::new();
        for c in ALL {
            assert!(well_formed(c.code), "{} breaks the name rule", c.code);
            assert!(seen.insert(c.code), "{} is registered twice", c.code);
        }
    }

    #[test]
    fn the_shape_rule_rejects_what_it_should() {
        for bad in [
            "lex-two",
            "lex-a-b-c-d",
            "build-thing-invalid",
            "type-not-ok",
            "type-a-b-not",
            "type-Bad-name",
            "type--invalid",
        ] {
            assert!(!well_formed(bad), "{bad}");
        }
        for good in [
            "match-arms-not-exhaustive",
            "call-type-argument-missing",
            "foreign-try-catch",
        ] {
            assert!(well_formed(good), "{good}");
        }
    }

    #[test]
    fn every_grouped_name_is_registered() {
        for group in [
            TYPE_MISMATCH,
            NOT_VISIBLE,
            UNRESOLVED,
            UNEXPECTED_TOKEN,
            IMPL_MISMATCH,
            NAME_AND_TYPE,
        ] {
            let mut seen = HashSet::new();
            for name in group {
                assert!(lookup(name).is_some(), "{name} is not registered");
                assert!(seen.insert(name), "{name} is listed twice in one group");
            }
        }
    }

    /// `NAME_AND_TYPE` stands for every name-or-type error, so each narrower group of such
    /// errors must be inside it.
    #[test]
    fn the_name_and_type_group_holds_every_narrower_group() {
        for group in [TYPE_MISMATCH, NOT_VISIBLE, UNRESOLVED, IMPL_MISMATCH] {
            for name in group {
                assert!(
                    NAME_AND_TYPE.contains(name),
                    "{name} is missing from NAME_AND_TYPE"
                );
            }
        }
    }

    #[test]
    fn only_the_formatter_names_count_as_format() {
        let format: Vec<_> = ALL
            .iter()
            .map(|c| c.code)
            .filter(|c| is_format(c))
            .collect();
        assert_eq!(
            format,
            [
                "format-file-not-canonical",
                "format-conversion-redundant",
                "format-literal-conversion-redundant",
                "format-loop-condition-redundant",
                "format-return-redundant",
                "format-negated-test-redundant",
                "format-element-copy-redundant",
            ],
        );
    }
}
