//! The diagnostic code registry. Codes are stable once assigned (spec 14).
//!
//! Codes marked `provisional` were assigned by this implementation where the
//! spec leaves a gap; see docs/decisions.md.

use serde_json::{Value, json};

/// E0043's advice for a foreign test form, shared by the lexer (`#[test]`),
/// the parser's idioms and the checker's unknown names.
pub const TEST_ADVICE: &str = "a test is a function, `fn test_name(t: Test)`, in a `_test.agl` \
     file beside the module's files; check with `t.equal(got, want: w)`";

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
    "E0003", "letter-after-number", false,
        "letter directly after a number",
        "A number literal ends at its last digit. A letter glued to it is not a unit or a type marker: there are no unit suffixes, and a duration is a library value. The letters of a number's own spelling (`0x`, `0b`, hex digits, the exponent `e`) are not affected.\n\nExample: `800ms` is written `time.ms(800)`; `5kg` needs a type of its own.\n\nFix: for a time unit, call the `std.time` constructor (`time.ns`, `time.us`, `time.ms`, `time.seconds`, `time.minutes`, `time.hours`).";
    "E0004", "unknown-escape", false,
        "unknown escape in a string literal",
        "Escapes are the same in every string form: `\\n \\t \\r \\\\ \\\" \\{ \\} \\u{HEX}`. In an `f` literal a literal brace is written `\\{` or `\\}`, because `{` opens a placeholder.\n\nExample: `\"\\q\"`, or `f\"set: {}\"` where an empty brace pair was meant.";
    "E0005", "line-break-in-string", false,
        "line break in a one-line string literal",
        "A one-line literal ends on the line where it starts. The diagnostic points at the opening quote, so a missing quote is found where it happens.\n\nExample: `let s = \"total` with no closing quote.\n\nFix: close the literal on its line, or write a `\"\"\"` block for text over several lines.";
    "E0006", "f-without-placeholder", false,
        "`f` literal with no placeholder",
        "Only an `f` literal embeds values, and one that embeds none has a plain spelling. Each string has one valid spelling.\n\nExample: `f\"total\"` is written `\"total\"`.\n\nFix: remove the `f` (safe).";
    "E0007", "placeholder-not-simple", false,
        "placeholder is not a simple expression",
        "A placeholder `{expr}` holds one expression on one line, with no string literal, no brace and no comment inside. There are no format options.\n\nExample: `f\"{m.get(\"k\")}\"`, `f\"{}\"`, `f\"{if a { b } else { c }}\"`.\n\nFix: bind the value to a name first, then embed the name: `let v = m.get(\"k\")` and `f\"{v}\"`.";
    "E0008", "block-closing-delimiter", false,
        "block closing delimiter not on the last content line",
        "A `\"\"\"` block's closing delimiter follows the last character of its content, on the same line, so the string visibly ends there. A closing delimiter on a line of its own would make the line break before it read as part of the string. A string that ends in a line break writes `\\n` before the delimiter.

Example: a block whose last line is `    \"\"\"`.

Fix: join the delimiter onto the last content line (safe).";
    "E0009", "source-too-large", true,
        "source file is too large",
        "A source file holds at most 4 GiB (2^32 - 1 bytes), so that positions fit in 32 bits.\n\nFix: split the module across several files.";
    "E0014", "unknown-literal-prefix", true,
        "unknown string literal prefix",
        "`f` is the only literal prefix, and it must touch the opening quote. There are no raw, byte or other prefixed strings.\n\nExample: `r\"\\d+\"` or `b\"abc\"`.\n\nFix: write a plain literal and escape what needs escaping (`\"\\\\d+\"`), or use `Bytes` functions for bytes.";
    "E0015", "block-not-closed", true,
        "block string is not closed",
        "A `\"\"\"` block runs until the next `\"\"\"`. The input ended first, so the rest of the file was read as the block.\n\nFix: add the closing `\"\"\"` on its own line after the last content line.";
    "E0016", "block-delimiter-misplaced", true,
        "block delimiter in the wrong place",
        "The opening `\"\"\"` (or `f\"\"\"`) ends its line, and a block always spans lines. A closing delimiter alone on its own line is E0008.\n\nExample: `\"\"\"text`, or `\"\"\"one line\"\"\"`.\n\nFix: start the content on the line after the opening delimiter. A string on one line is `\"…\"`.";
    "E0017", "not-utf8", true,
        "source is not valid UTF-8",
        "Source files are UTF-8. The diagnostic points at the first byte that is not.\n\nFix: re-save the file as UTF-8.";
    "E0018", "unexpected-character", true,
        "characters that do not begin any token",
        "Outside string literals and comments, source uses ASCII identifiers, numbers and the operators of spec section 1. Strings use double quotes. A file has no byte order mark.\n\nExample: `x = 'a'` is written `x = \"a\"`.\n\nFix: remove the characters, or write them inside a string literal or a comment.";
    "E0019", "malformed-number", true,
        "malformed number literal",
        "Int literals have no leading zeros and no octal. The only radix prefixes are `0x` and `0b`. `_` separates digits but cannot lead, trail or double. Float literals need digits on both sides of the dot.\n\nExample: `1e9` is written `1.0e9`; `0755` is written `755`.";
    "E0107", "match-not-exhaustive", false,
        "`match` does not cover every value, or is too large to check",
        "The arms of a `match` together cover every value of the scrutinee's type: every variant of a sum, `true` and `false`, every member of an error union, the whole range of an integer type. There are no guards. A `String` or a `Float` needs a `_` or name arm. A match too large to check is reported too, never accepted unchecked: split it.\n\nExample: `match status { Pending => 0, Shipped(eta) => eta }` where `Status` also has `Lost`.\n\nFix: add an arm for each missing case; the safe fix adds `Lost => todo,` for you to fill in.";
    "E0108", "unreachable-arm", false,
        "`match` arm is never reached",
        "Arms are tried in order, so an arm whose values the arms above it already match never runs.\n\nExample: `match o { Some(n) => n, None => 0, Some(1) => 1 }`.\n\nFix: remove the arm, or move it above the arm that covers it.";
    "E0109", "refutable-let", false,
        "`let`, `for` or parameter pattern can fail to match",
        "The pattern of a `let`, a `for` loop or a lambda's tuple parameter must match every value of its type, as a name, `_`, a tuple pattern or a record pattern does. A pattern that can fail, such as `Some(x)`, a literal or a variant of a sum with two or more variants, is taken apart with `match`; `Some(p)` and `Ok(p)` also with `guard let`.\n\nExample: `let Some(x) = cache.get(key)`.\n\nFix: `guard let Some(x) = cache.get(key) else { todo }`, then write the `else` block; in a function that returns a `Result`, `let Ok(x) = r` is `let x = r?`; or a `match` over every case.";
    "E0110", "loop-pattern", false,
        "`while let` pattern is not `Some(p)`",
        "`while let` evaluates an `Option` before each pass: `Some(p)` binds `p` and runs the body, and `None` ends the loop. No other pattern is allowed, and `p` cannot fail to match. A form that matched `Ok` would end the loop on an error and drop it.\n\nExample: `while let Ok(line) = read(io) { … }`, or `while let Some(0) = xs.get(i) { … }`.\n\nFix: loop over an `Option` (`while let Some(line) = read(io)? { … }`), or use `while` with a `match` in the body.";
    "E0111", "guard-pattern", false,
        "guard pattern is not `Some` or `Ok`",
        "`guard let` binds the success of an `Option` or a `Result`, or leaves the enclosing scope. Its pattern is `Some(p)` or `Ok(p)`, where `p` cannot fail to match. A value with more cases is taken apart with `match`.\n\nExample: `guard let Err(e) = r else { … }`, or `guard let None = x else { … }`.\n\nFix: `guard let Ok(v) = r else problem { … }`, or a `match` over every case.";
    "E0112", "guard-falls-through", false,
        "`guard` `else` block can fall through",
        "The `else` block of a `guard let` has type `Never`: it ends in `return`, `break`, `continue` or a trap (`todo`, `assert false`), or in an `if` or `match` all of whose branches do. A block that can reach its end would run the code after the guard without the bound names.\n\nExample: `guard let Some(n) = o else { io.log.warn(\"none\") }`.\n\nFix: end the block with `return …`, `break`, `continue` or `todo`.";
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
        "A source file starts with `module path`, then its imports, then its items.\n\nExample: a file that starts with `import std.string`.\n\nFix: add the file's `module` line before everything else.";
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
        "A `///` line documents the item, member, variant or field that follows it. Before a `bench`, inside a block, or at the end of a file it documents nothing.\n\nExample: `/// measures parsing` above `bench \"parse\" budget(time: 1ms) { … }`.\n\nFix: make it a plain comment, `//`.";
    "E0061", "stray-jump", false,
        "`break` or `continue` outside a loop",
        "`break` and `continue` act on the innermost loop around them, or on the loop their label names, within their own function or lambda. A lambda is a function, so a `break` inside one cannot leave a loop around it, and a loop's header is not inside the loop.\n\nExample: `for x in xs { let stop = fn() { break } }`, or `break` in a function body with no loop.\n\nFix: move the jump into the loop body, or return a value that tells the loop to stop.";
    "E0062", "label-needed", false,
        "`break` or `continue` that needs a label",
        "A `break` or `continue` that leaves through a `match` or a `select`, or that acts on a loop other than the innermost, names its loop: `name: for … { … break name … }`. In AGL a jump never stops at a `match` or a `select`, but in Go a bare `break` leaves only a `select`, and in C, Java and Swift only a `switch`, so the code says which loop ends.\n\nExample: `for { select { m = rx.recv(io) => { guard let Some(n) = m else { break } }, }? }`.\n\nFix: label the loop and name it, `listen: for { … break listen … }`. The safe fix adds the label.";
    "E0063", "label-not-needed", false,
        "label not needed or not found",
        "A label is written only where a jump needs it: a jump that leaves through a `match` or a `select`, or acts on an outer loop. Directly in a loop's body, or inside `if` and `guard`, the bare `break` or `continue` is the only form. A label is in scope only inside its loop, and differs from the label of every loop it is inside.\n\nExample: `each: for x in xs { if x > 1 { break each } }`, or `break done` where no loop around it is labelled `done`.\n\nFix: remove the label and the names, `for x in xs { if x > 1 { break } }`. The safe fix removes them.";
    "E0020", "foreign-exceptions", false,
        "exceptions",
        "There are no exceptions: no `try`, `catch` or `throw`.\n\nExample: `try { f() } catch (e) { … }`.\n\nFix: return a `Result` and propagate errors with `?`.";
    "E0028", "foreign-unwrap", false,
        "`.unwrap()` or `.expect(…)`",
        "There is no `.unwrap()` and no `.expect(…)`: a value that may be absent or an error is taken apart, never assumed.\n\nExample: `let port = parse(text).unwrap()`.\n\nFix: `match` on it, propagate it with `?`, or give a default with `.or(…)`.";
    "E0040", "foreign-iterator", false,
        "`.iter()`, `.collect()` or `.take(n)`",
        "There are no iterators. A lazy sequence is a `Seq`: `xs.seq()` starts one, `.to_list()` ends one, and `.limit(n)` keeps the first `n` values.\n\nExample: `xs.iter().take(3).collect()`.\n\nFix: `xs.seq().limit(3).to_list()`.";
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
        "An import names a module, and its members are used through the module's qualifier. There is no selective import and no glob.\n\nExample: `from std import string`, `use std::string::*`.\n\nFix: `import std.string`, then write `string.name`.";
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
    "E0038", "foreign-string-concat", false,
        "string concatenation with `+`",
        "`String` has no `+`. Values are embedded with an `f` literal, and a list of strings is joined with `string.concat` or `string.join`.\n\nExample: `\"total: \" + n`.\n\nFix: `f\"total: {n}\"`.";
    "E0039", "foreign-if-let", false,
        "`if let`",
        "There is no `if let`. An early exit uses `guard let`; anything else uses `match`.\n\nExample: `if let Some(x) = e { … }`.\n\nFix: `guard let Some(x) = e else { return … }`, or `match e { Some(x) => …, None => …, }`.";
    "E0041", "foreign-yield", false,
        "`yield`",
        "There are no generators and no `yield`.\n\nExample: `yield x`.\n\nFix: return a `Seq` built with `Seq.unfold`.";
    "E0022", "foreign-compound-assignment", false,
        "compound assignment or increment",
        "There is no compound assignment and no `++` or `--`.\n\nExample: `x += 1` is written `x = x + 1`.";
    "E0037", "foreign-reference", false,
        "reference or pointer syntax",
        "Values are not references, and there are no bitwise operators, so `&` alone is not an operator. To let a callee change a value, mark `mut` at the parameter and at the call: `fn bump(n: mut Int)` and `bump(mut count)`. Logical and is `&&`.";
    "E0042", "foreign-interpolation", false,
        "foreign interpolation or format syntax",
        "Values are embedded with an `f` literal and `{expr}` placeholders. There is no `${x}`, `\\(x)`, `format!`, `%` formatting, and there are no backtick strings.\n\nExample: `` `cost ${price}` ``, `\"%d\" % n`, `format!(\"{}\", x)`.\n\nFix: `f\"cost {price}\"`.";
    "E0043", "foreign-test", false,
        "foreign test form",
        "A test is an ordinary private function whose name starts with `test_` and whose only parameter has type `Test`, conventionally named `t`, in a test file: a `*_test.agl` file beside the module's other files, or a file under `spec/`. There is no `test` block, no `expect`, no `#[test]` attribute, no `assert_eq!` and no `func TestX(t *testing.T)`.\n\nExample: `test \"adds\" { expect add(1, 2) == 3 }`.\n\nFix: in `src/calc/calc_test.agl`, write `fn test_adds(t: Test) { t.equal(add(1, 2), want: 3) }`. `t.check(that: c, reason: \"…\")` checks what `equal` cannot say.";
    "E0049", "foreign-block-comment", true,
        "block comment",
        "There are no block comments. Comments are `//` to the end of the line; `///` documents the next item.\n\nExample: `/* note */` is written `// note`.";
    "E0044", "foreign-loop", false,
        "foreign endless loop",
        "The loop with no condition is `for { }`. It repeats until a `break` or a `return` leaves it. There is no `loop` keyword, no `while (true)` and no `for (;;)`, and `while true` is not canonical (E0010).\n\nExample: `loop { … }`.\n\nFix: `for { … }`.";
    "E0021", "foreign-null", false,
        "`null`, `nil` or `undefined`",
        "There is no null value. A value that may be absent has type `Option<T>`, and is `Some(x)` or `None`.\n\nExample: `return null`.\n\nFix: return `None` from a function whose result is an `Option`.";
    "E0150", "module-path", false,
        "`module` line does not match the file's directory",
        "A module is a directory under `src/`, and its path is the package name followed by that directory path. A directory under `spec/` is a test module of its own, whose path keeps `spec`: `spec/quotes/` in package `shop` is `shop.spec.quotes`, and must not also be a directory under `src/`. Every file in the directory starts with that path.\n\nExample: `src/quotes/quote.agl` in package `shop` starting with `module shop.quote`.\n\nFix: `module shop.quotes` (safe). A directory whose name is not a module name (`[a-z_][a-z0-9_]*`, not a reserved word) must be renamed.";
    "E0152", "duplicate-variant", false,
        "variant name used twice in one module",
        "Variant names are unique within a module, across all of its types and files, so a bare variant always names one constructor.\n\nExample: `type Color = | Red | Blue` and `type Light = | Red | Green` in one module.\n\nFix: rename one of them, or move one type to another module.";
    "E0153", "import-clash", false,
        "two imports bind the same qualifier",
        "An import binds one qualifier: its alias, or else the last segment of its path. Two imports in one file cannot bind the same one.\n\nExample: `import app.left.item` and `import app.right.item`.\n\nFix: give one an alias, `import app.right.item as right_item`. When both name the same module, removing the second is safe.";
    "E0154", "import-cycle", false,
        "import cycle",
        "The import graph of a package's modules is acyclic.\n\nExample: `app.a` imports `app.b`, and `app.b` imports `app.a`.\n\nFix: move what both need into a third module that neither imports, or merge the two.";
    "E0155", "dotted-qualifier", false,
        "dotted qualifier at a use",
        "An import binds one qualifier, a single name, and every item of another module is written `qualifier.item`. A use never spells out the module path.\n\nExample: `ledger.accounts.post(entry)` after `import ledger.accounts`.\n\nFix: `accounts.post(entry)` (safe when the file imports the module; with an alias, the alias).";
    "E0157", "bad-handle", false,
        "reserved, repeated or malformed dependency handle",
        "A handle under `[dependencies]` in `agl.toml` is the package's name for a dependency, and the first segment of its imports. It is a lower-case name, unique in the manifest, and never `std` or the package's own name, since those segments already name the standard library and this package.\n\nExample: `std = { path = \"../mystd\" }` under `[dependencies]`.\n\nFix: choose another handle, such as `my_std`, and import through it.";
    "E0158", "alias-without-clash", false,
        "alias on an import that does not clash",
        "An alias is legal only where the plain import would clash: where another import of the same file ends in the same segment. Otherwise the module is written by its last segment everywhere.\n\nExample: `import std.string as s` with no other import ending in `string`.\n\nFix: remove the alias and write `string.` at each use (safe).";
    "E0159", "second-alias", false,
        "one module under two aliases or one alias for two modules",
        "Across a package, a module has at most one alias and an alias names at most one module, so an alias reads the same in every file that uses it. A plain qualifier, the module's last segment, is settled per file.\n\nExample: `import ledger.client as ledger_client` in one file and `import ledger.client as lc` in another; or `import left.item as it` in one file and `import right.item as it` in another.\n\nFix: for a second alias, use the existing one, `ledger_client` (safe when the name is free in the file). For an alias that already names another module, choose another alias (no automatic fix).";
    "E0160", "shadowing", false,
        "binding reuses a visible name",
        "There is no shadowing. A binding must not reuse a name visible at that point: a local, a parameter, a module item or an imported module. This covers `let`, `var`, pattern bindings and closure parameters.\n\nExample: `let x = 1` and later, inside a block, `let x = 2`.\n\nFix: give the new binding its own name, or assign with `var` if the value was meant to change.";
    "E0161", "unused-binding", false,
        "unused binding",
        "A local binding that is never used is an error. Write `_` where a value is matched but not needed.\n\nExample: `let (a, b) = pair` where `b` is never read.\n\nFix: `let (a, _) = pair`. A field written in shorthand becomes `b: _`.";
    "E0162", "unused-import", false,
        "unused import",
        "An import whose module is never used is an error.\n\nExample: `import std.math` in a file that never writes `math.`.\n\nFix: remove the import (safe).";
    "E0163", "placeholder-in-plain-literal", false,
        "`{name}` in a plain string literal",
        "A plain literal is a constant, so `{name}` in one is two braces and a word. When `name` is a binding in scope, this is almost always a missing `f`.\n\nExample: `\"hello {name}\"`.\n\nFix: `f\"hello {name}\"` to embed the value, or `\"hello \\{name}\"` to keep the braces.";
    "E0170", "deprecated-use", false,
        "use of a deprecated function",
        "A function retired with a `deprecated use` clause may not be used. The clause names its replacement, which has the same signature.\n\nExample: `pricing.lookup(io, source, sku)` where `lookup` declares `deprecated use price_of`.\n\nFix: `pricing.price_of(io, source, sku)` (safe), adding the replacement's import when the file lacks it. The inline test of the deprecated function may still use it.";
    "E0171", "invalid-replacement", false,
        "invalid replacement in a deprecated clause",
        "The replacement a `deprecated use` clause names must be a function with the same parameters (names, labels, modes and types) and the same result type, visible wherever the deprecated function is, and not itself deprecated.\n\nExample: `pub fn lookup(sku: Sku) -> Money deprecated use price_of` where `price_of` is not `pub`.\n\nFix: mark the replacement `pub`, or name a replacement that matches.";
    "E0194", "self-outside-receiver", false,
        "`self` outside a method's receiver",
        "A receiver, `self`, `mut self` or `take self`, is only the first parameter of a function in an `impl` or an interface. Anywhere else, in a free function or after another parameter, `self` names no value. The root module's `pub fn main` reports E0195 instead.\n\nExample: `pub fn area(self) -> Int` at the top of a module; `fn scaled(by: Int, self) -> Point` in an `impl`.\n\nFix: give the value a name and a type, `pub fn area(shape: Shape) -> Int`, or move the function into the type's `impl` with `self` first, `fn scaled(self, by: Int) -> Point`.";
    "E0195", "main-shape", false,
        "entry point has the wrong shape",
        "The root module's `pub fn main` is the program's entry point, and the runtime calls it one way: `pub fn main(io: Io, args: List<String>) -> Result<(), E>`, where `E` implements `Show`. It takes no type parameters and no `self`; both parameters are positional, take no mode, and have exactly these types (their names are free); the result is a `Result` whose success type is `()`. Reported once, at the first part that differs.\n\nExample: `pub fn main(io: Io) -> Result<(), String>`, which lacks `args`.\n\nFix: `pub fn main(io: Io, args: List<String>) -> Result<(), String>`. A module that is a library has no `pub fn main`.";
    "E0196", "duplicate-item", false,
        "item declared twice, or named after a prelude name",
        "Within one module, two functions or constants, two types or interfaces, or two functions of one type's `impl` blocks cannot share a name, across all of its files. A type and a constructor share a name only when the constructor is the type's own: its record, or its variant of the same name, as in `type Ping = | Ping`. A prelude name (`Option`, `Some`, `Show`, …) cannot be redefined.\n\nExample: `fn total()` in `a.agl` and again in `b.agl` of the same module.\n\nFix: rename one of them.";
    "E0220", "ambiguous-method", false,
        "method supplied by two interfaces, or clashing associated functions",
        "Method lookup tries the type's own methods first, then the methods of the interfaces implemented for it. When two of those interfaces declare the method, the call does not say which one it means. Two interfaces implemented for one type must not both declare an associated function (one without `self`) of the same name: no call could choose between them, so the second `impl` is the error.\n\nExample: `a.cmp(b)` where the type implements both `Ord` and `Rank`, each with `cmp`; `impl Named for Sheep` and `impl Titled for Sheep`, each with `fn named(name: String) -> Self`.\n\nFix: call a method through the interface, `Ord.cmp(a, b)`; rename one of the associated functions.";
    "E0197", "private-member", false,
        "member of another module that is not exported",
        "An item is private to its module unless marked `pub`. A `pub opaque type` exports its name but not its constructor or variants, so other modules can name the type and call its functions, but cannot build or match its values or read its fields. A method is private unless marked `pub`; a method of `impl I for T` is visible wherever the interface `I` is.\n\nExample: `quotes.helper()` where `helper` is declared without `pub` in `app.quotes`.\n\nFix: mark the item `pub` in its module, or use a function that module exports.";
    "E0198", "unknown-module", false,
        "import of a module that does not exist",
        "The first segment of an import decides where it comes from: `std` is the standard library, the package's own name is this package (then its directory under `src/`), and any other first segment must be a handle declared under `[dependencies]` in `agl.toml`. The message lists the declared handles.\n\nExample: `import app.qoutes` where the directory is `src/quotes/`; `import ledgr.accounts` where the handle is `ledger`.\n\nFix: correct the path, or add the module or the dependency.";
    "E0199", "unknown-name", false,
        "unknown name",
        "A name must resolve: a lower-case name to a local, a parameter, an item of this module, or an imported module; an upper-case name to a type, variant or interface of this module, a type parameter, or a prelude name; `m.x` to an item that module `m` declares. A name from another module is written through that module, as `quotes.Priced`, and the module is imported in the same file. A constructor with two or more fields is not a value, since its fields are labeled: `let make = Size` is this error, and a lambda takes its place.\n\nExample: `string.join(xs, separator: \",\")` in a file with no `import std.string`.\n\nFix: correct the spelling, declare the name, or add the import; for a constructor, write `fn(w, h) { Size(width: w, height: h) }`.";
    "E0200", "type-mismatch", false,
        "type mismatch",
        "A value has one static type, and it must be the type its place expects: an annotation, a parameter, a field, a function's result, a `Bool` condition. Nothing converts implicitly; a refinement and its base are interchangeable here (its range is E0700's), and `Never` fits anywhere. A call must match its function's parameters in number, label and mode.\n\nExample: `let s: String = 1`, `takes(\"one\")` where `takes(n: Int)`, `if n { … }` with `n: Int`.\n\nFix: convert by name (`x.to_float()`, `n.to_int()`), or change the annotation.";
    "E0201", "literal-out-of-range", false,
        "literal out of range",
        "A number literal takes its type from context, and its value must fit that type. A `-` written directly on the literal counts; `0xFF` is 255 whatever the type.\n\nExample: `let b: Int8 = 128`, `let u: UInt8 = -1`.\n\nFix: use a wider type, or a value in range.";
    "E0202", "lossy-conversion", false,
        "conversion by type name that can lose information",
        "`T(value)` converts a number to the type `T` only when every value of its type is also a value of `T`: a signed integer to a wider signed one, an unsigned integer to a wider unsigned one or a strictly wider signed one, `Float32` to `Float`, and a literal to any numeric type it fits. It cannot fail. Every other conversion is named, so the code says what happens to a value that does not fit.\n\nExample: `Int8(n)` with `n: Int`, `UInt8(b)` with `b: Int8`, `Float(n)` with `n: Int`.\n\nFix: `Int8.of(n)` returns an `Option`, `None` when the value does not fit; `Int8.truncate(n)` keeps the low bits; `n.to_float()` gives the nearest float; `Float32.nearest(x)` narrows a float.";
    "E0210", "cannot-infer", false,
        "type cannot be inferred",
        "Types are inferred only inside a body, from the value and the expected type. When neither decides, as for `[]`, `None`, or `Ok(1)` with no error type, the binding needs an annotation.\n\nExample: `let xs = []`.\n\nFix: `let xs: List<Int> = []`.";
    "E0230", "incomplete-impl", false,
        "`impl` does not match its interface",
        "An `impl Interface for Type` gives exactly the functions the interface declares, each with the interface's signature: the same receiver and mode, the same parameters in number, side of `;`, mode and type (a label keeps its name; positional names are free), and the same result, with `Self` read as the type. It declares no other member and no type parameters of its own. `Data` cannot be implemented by hand: the compiler implements it.\n\nExample: `impl Ord for Version {}`, or `fn cmp(self, other: Int) -> Ordering` where `Ord` declares `other: Self`.\n\nFix: add the missing functions, give each the interface's signature, and move other members to an inherent `impl`.";
    "E0231", "misplaced-impl", false,
        "`impl` outside the interface's or the type's module, or a second `impl`",
        "An `impl Interface for Type` lives in the module that defines the interface or the one that defines the type (the type's head: `List<Money>` is `List`'s). A type implements an interface at most once, whatever the interface's arguments, so a second `impl` that covers the same type, a blanket one included, is an error.\n\nExample: `impl Show for Int` in a package module; `impl Conv<Int> for Box` beside `impl Conv<String> for Box`.\n\nFix: move the `impl` to the interface's or the type's module, or define a type of your own; remove the second `impl`.";
    "E0232", "pub-in-impl", false,
        "`pub` on a member of an `impl Interface for Type`",
        "The interface decides the visibility of the members of `impl Interface for Type`: they are visible wherever the interface and the type both are. A `pub` there would be a second spelling of that.\n\nExample: `impl Show for Money { pub fn show(self) -> String { … } }`.\n\nFix: remove `pub`. To make the method visible, make the interface `pub`.";
    "E0240", "bound-not-met", false,
        "type does not implement the interface",
        "A type argument must implement every interface its bound names. Through an interface path, `I.m(a)`, the type of `Self` (the receiver's, or the one the arguments and the expected type decide) must implement `I`.\n\nExample: `Walk.walk(\"s\")` where nothing implements `Walk` for `String`.\n\nFix: write `impl Walk for String` in the interface's module, or pass a value of a type that implements it.";
    "E0250", "not-data", false,
        "type is not `Data`",
        "`==` and `!=`, and anything that needs `Data` (a `T: Data` bound, `string.debug`), take a type that implements `Data`. The compiler implements it for a type whose fields and payloads all do: not for a function type, a `Seq`, a resource, a task, a capability or a handle. A type parameter is `Data` only under the bound `T: Data`.\n\nExample: `a == b` where `a: Holder` and `Holder = { run: fn(Int) -> Int }`.\n\nFix: compare the fields that are `Data`, or add the bound `T: Data`.";
    "E0251", "instantiation-cycle", false,
        "generic function or type needs a copy for ever larger types",
        "Each set of type arguments gets its own copy of a generic function or type, so the set of copies must be finite. A generic function that calls itself, directly or through other generic functions, with type arguments that grow on each round would need a copy for every size; the error is at the definition, at the call that closes the cycle. So would a generic type whose fields, directly or through other types, use the type itself with growing type arguments; the error is at its declaration, at the field that closes the cycle, whether or not the type is used.\n\nExample: `fn nest<T: Show>(x: T; depth: Int) -> String` that calls `nest(Wrap(x), depth: depth - 1)`, or `type P<T> = { a: Option<P<List<T>>>, d: T }`.\n\nFix: keep the type arguments the same on each round, for example by recursing on a sum type such as `type Tree = | Leaf(v: Int) | Node(inner: Tree)`, or by turning the value into one fixed type (`x.show()`) before the call.";
    "E0252", "variant-field-tag", false,
        "variant field named `tag`",
        "`std.json` writes a sum as an object whose `\"tag\"` member names the variant, beside the variant's fields. A field named `tag` would collide with it, so no sum may have one, whether or not it is ever encoded. A record field named `tag` is fine.\n\nExample: `type Event = | Click(tag: String)`.\n\nFix: rename the field, for example to `label`.";
    "E0253", "not-json", false,
        "type has no JSON codec",
        "`json.encode`, `json.decode` and `http.json` take a type that implements `Json`, and so does a `T: Json` bound. The compiler implements `Json` for every `Data` type except one that holds an error union or an opaque type of another module; `time.Instant` and `time.Duration` have codecs, and an opaque type has one in its own module. Nobody implements `Json` by hand. A type parameter is `Json` only under the bound `T: Json`.\n\nExample: `json.encode(fetch())` where `fetch() -> Result<Int, NotFound | Denied>`.\n\nFix: convert the value to a type with a codec first, such as a sum that lists the errors, or add the bound `T: Json`.";
    "E0254", "refinement-base-cycle", false,
        "refinement base cycle, chain deeper than 128 levels, or base larger than 1024 types",
        "A refinement is its base with a constraint, so its chain of bases must end at a type that is not a refinement. Refinements whose bases lead back to one of them have no values to constrain. The error is reported once per cycle, at the base of the declaration that comes last in the package and closes it; no use of a type in the cycle is checked further. A chain deeper than 128 levels is reported the same way, at the base of the declaration past the limit, and so is a base that, with each level's type arguments put in, holds more than 1024 types, counting each occurrence.\n\nExample: `type A = B in 0..=1` and `type B = A in 0..=1`, or `type Own = Own in 0..=1`.\n\nFix: give one of the refinements a base that is not a refinement, such as `Int`.";
    "E0260", "cyclic-constant", false,
        "constant needs its own value",
        "A constant's initializer is evaluated at compile time, so it must not need the constant's own value, directly or through other constants.\n\nExample: `let ping: Int = pong` and `let pong: Int = ping + 1`.\n\nFix: give one of the constants a value that does not depend on the others, or compute the value in a function.";
    "E0261", "trapping-constant", false,
        "constant initializer traps",
        "A constant's initializer is evaluated at compile time. If evaluating it traps (an overflow, a failed `assert`, a `todo`, a false contract, or a resource limit), the constant has no value, and the program does not compile. The diagnostic names the kind of trap and, when it happens in a function the initializer calls, where.\n\nExample: `let too_big: UInt8 = 200 + 100`.\n\nFix: give the constant a value that fits its type, or compute it in a function that returns a `Result` or an `Option`.";
    "E0262", "unfinished-constant", false,
        "constant initializer does not finish",
        "A constant's initializer is evaluated at compile time, within a budget of 100,000,000 evaluation steps: each expression evaluated, and each item a sequence yields, is one step. An initializer that has not finished when the budget runs out has no value, and the program does not compile. Running out of the budget is not a trap.\n\nExample: `let spin: Int = forever()`, where `forever` loops with `for {}` and never breaks.\n\nFix: make the computation end, or compute the value at run time in a function.";
    "E0263", "foreign-constant", false,
        "constant initializer calls foreign code",
        "A constant's initializer is evaluated at compile time, where no foreign code runs, so it must not reach a `foreign fn`, directly or through the bodies of the functions it calls. The check is static: a call on a branch evaluation would not take counts, and so does a call through an interface bound. A call through a function value is reported when evaluation meets it.\n\nExample: `let limit: Int = bound(3)`, where `foreign fn bound(size: Int) -> Int = \"ZSTD_compressBound\"`.\n\nFix: compute the value in a function and call it at run time, or write the constant's value out.";
    "E0310", "positional-same-type", false,
        "two positional parameters share a type",
        "Positional parameters are told apart by type, so two of them must not have the same declared type; a call could swap them unseen. The receiver does not count.\n\nExample: `fn span(start: Int, end: Int)`.\n\nFix: label one or both after `;`: `fn span(start: Int; end: Int)`, called `span(0, end: 9)`.";
    "E0311", "unlabeled-bool", false,
        "unlabeled `Bool` parameter",
        "A `Bool` argument says nothing at the call site, so a `Bool` parameter is labeled.\n\nExample: `fn render(page: Page, compact: Bool)` called `render(p, true)`.\n\nFix: `fn render(page: Page; compact: Bool)`, called `render(p, compact: true)`.";
    "E0320", "try-mismatch", false,
        "`?` does not fit the function",
        "`expr?` on a `Result` returns its `Err` from the enclosing function, whose error set must include every member of the error type. On an `Option` it returns `None`. The two do not mix, and `?` needs an enclosing function, closure or test that returns one of them.\n\nExample: `let v = lookup(k)?` where `lookup` returns an `Option` and the function returns a `Result`.\n\nFix: `match` on the value, or convert it: `lookup(k).ok_or(NotFound)?`, or widen the function's error set.";
    "E0330", "unused-value", false,
        "value never used",
        "An expression statement must have type `()` or `Never`. A value that is computed and dropped is almost always a mistake. The final expression of a function or closure body that contains any statement is an expression statement too: such a body returns with `return`, and only a body that is a single expression returns that expression.\n\nExample: `count(xs)` on a line of its own, or `fn total(xs: List<Int>) -> Int { let n = sum(xs)` then `n }`.\n\nFix: use the value, or discard it on purpose with `let _ = count(xs)`. A `Result` must be handled with `?` or `match`. For a final value the safe fix writes `return n`.";
    "E0331", "discarded-result", false,
        "`let _ =` discards a `Result`, resource or task",
        "`let _ = expr` discards a value on purpose, but not a `Result` (its error would vanish), a resource (it must be finished) or a task.\n\nExample: `let _ = save(io, doc)`.\n\nFix: `save(io, doc)?`, or `match` on the result.";
    "E0350", "cause-cannot-occur", false,
        "`find_cause` looks for a type that cannot occur",
        "`e.find_cause<T>()` returns the first value of type `T` inside `e`: `e` itself, then the fields of the variant or record it holds, depth first, through `Option` fields but not into collections. When no value of type `T` can occur inside `e`'s declared type, the search could never succeed.\n\nExample: `failure.find_cause<inventory.Error>()` where no variant of `failure`'s type holds an `inventory.Error`.\n\nFix: search for a type the error can carry, or carry the cause in a field of the error type.";
    "E0351", "union-lacks-interface", false,
        "an interface method cannot be called on this union",
        "A method of an interface may be called on a union value only when every member of the union implements that interface: the call is a `match` the compiler writes. A member's inherent method of the same name does not count. The method must also read the same for every member: it may take `Self` only as its receiver, and its signature must not change with the interface's type arguments each member implements it with.\n\nExample: `failure.retry_after()` where `failure: StockError | PriceError` and only `StockError` implements `Retryable`. Or `e.into()` where `e: Coin | Tag`, `Coin` implements `Into<Int>` and `Tag` implements `Into<String>`: it would return `Int` for one member and `String` for the other.\n\nFix: write `impl Retryable for PriceError`, or `match` on the union and handle each member yourself.";
    "E0400", "immutable-place", false,
        "assignment to an immutable place",
        "A place that is assigned, or passed as `mut`, starts at a `var`, a `mut` parameter or `mut self`, and may then name fields. `let` bindings, pattern bindings, read parameters and constants never change.\n\nExample: `let n = 0` then `n = 1`.\n\nFix: declare it `var n = 0`, or take the parameter as `mut`.";
    "E0410", "overlapping-mut", false,
        "overlapping `mut` or `take` arguments",
        "A call may change or give away a variable through one argument only, and must not read it through another at the same time: the callee would see two names for one place. Overlap is judged by the root variable, so two fields of one variable overlap. A read argument counts only when it is itself a place: `f(mut xs, xs.len())` reads before the call. The receiver of a `mut self` or `take self` method counts as a `mut` or `take` argument. A sub-expression that changes a variable while it is evaluated, by passing it `mut` or `take` to a nested call, giving it away in any other way (into a constructor, a tuple or a `let`) or assigning it, must be the only one that uses that variable wherever sub-expressions run in sequence: a call's arguments, receiver or computed callee, an operator's operands, a list's or tuple's elements, an f-literal's placeholders, a `for` range's bounds. So no variable's value depends on the order they run in.\n\nExample: `swap(mut x, y: mut x)`, `bump(mut p.a, by: p.b)`, `v.merge(v)` where `merge` takes `mut self`, `pair(h, b: take h)`, `plus(c, bump(mut c))`, `g(bump(mut c), bump(mut c))`, `c.n + bump(mut c)` or `lend(h, b: Holder(h).done())`.\n\nFix: copy the value first, `let old = v` then `v.merge(old)`. A resource cannot be copied: pass it once. For a nested change, bind the inner call with `let` first: `let k = bump(mut c)` then `plus(c, k)`.";
    "E0420", "captured-assignment", false,
        "closure assigns to a captured variable",
        "A closure captures by value and works on its own copy, so assigning to a captured `var` or `mut` parameter, passing it as `mut`, or calling a `mut self` method on it would change nothing outside the closure.\n\nExample: `apply(fn(k) { seen = seen + k })`.\n\nFix: return the new value from the closure and assign it outside: `seen = seen + apply(fn(k) { k })`.";
    "E0421", "closure-captures-resource", false,
        "closure captures a resource",
        "A resource is linear: it is never copied, and a closure captures by value. Only a literal written directly as the argument of `group`, `within`, `shielded` or `spawn` may use a surrounding resource: the first three run it once, in the calling task, lending what it only uses and taking what it finishes or gives away; `spawn`'s task takes all it uses. Any other closure that needs a resource takes it as a parameter.\n\nExample: `apply(fn(k) { file.size() })` where `file: fs.File`, or `io.isolate(fn(i) { r.close() })`.\n\nFix: `with_file(file, fn(f) { f.size() })`.";
    "E0422", "resource-stored", false,
        "resource in a `var`, a collection, a message, a plain record field or a type argument",
        "A resource is linear: it has one owner, which is a parameter, a `let` binding, a function's result (alone or inside `Result` or `Option`), a tuple element, or a field of another resource type. A `var`, a collection element, a channel message, a field of a type that is not a resource type, and a type argument other than `Option` and `Result` would let it be copied or lost.\n\nExample: `var h = open(path)`, `[h]`, a parameter `files: List<fs.File>`, `type Bag = { file: fs.File }`, or `dup(h)` where `fn dup<T>(x: T) -> (T, T)`.\n\nFix: bind it with `let`, declare the holding type `resource type`, and handle each resource on its own.";
    "E0440", "second-class-stored", false,
        "capability or task stored",
        "Capabilities (`Io`, `Clock`, `Fs`, …, `Test`) and tasks are second-class: they may be a parameter, a `let` binding, an argument, or the direct result of a named function, but not a field, a tuple element, a collection element, a type argument, a `var`, a closure's result, or a channel message. This keeps every capability on the stack of the scope that created it; a closure outlives the call that made it.\n\nExample: `type Service = { io: Io }`, `List<Clock>`, `var c = clock`, `Some(io)`, `fn(i: Io) -> Io { i }`.\n\nFix: pass the capability as a parameter where it is needed.";
    "E0441", "second-class-captured", false,
        "closure captures a capability or task",
        "A closure must not capture a capability or a task: it could carry the authority out of the scope that owns it. A closure that needs authority declares a parameter for it.\n\nExample: `apply(fn(k) { tick(io.clock) })`.\n\nFix: `g.spawn(fn(t) { fetch(t, url) })`, taking the capability as the closure's parameter.";
    "E0500", "resource-not-finished", false,
        "resource not finished",
        "A resource releases itself: at the end of its scope, unfinished, it runs its abandon action (a reader closes, a transaction rolls back). A type that could lose data that way declares `requires` and its finishing methods, as `stream.Writer` does with `requires finish`. A value of such a type, or one that holds such a value, must be finished on every path that falls off the end of its scope or returns: by a finishing method, a `defer` of one, returning it, or giving it away with `take`. A path that leaves through `?`, a trap or `todo` abandons it instead. A `_` pattern that matches one drops it unfinished.\n\nExample: `let out = files.create(path)?` on a path that returns without `out.finish()`.\n\nFix: `defer out.finish()?` where it is created, or finish it on that path, return it, or pass it on with `take out`.";
    "E0501", "used-after-take", false,
        "resource used after it was given away",
        "Passing a resource with `take`, calling a `take self` method on it, returning it, binding it or storing it gives it away: the old name is dead, and a resource has one owner.\n\nExample: `close(take h)` followed by `h.size()`.\n\nFix: use the value before giving it away, or keep it and pass it by read.";
    "E0502", "take-not-resource", false,
        "`take self` on a type that is not a resource or task",
        "A receiver written `take self` consumes the value, which only a resource type or a task needs. Any other value is read with `self` or changed with `mut self`.\n\nExample: `impl Counter { fn finish(take self) -> Int { … } }`, where `Counter` is a plain record.\n\nFix: write `self`. A type implementing an interface whose method takes `take self` must itself be a resource or a task.";
    "E0503", "lent-resource-given-away", false,
        "lent resource finished or given away",
        "A resource passed by read is lent: the caller still owns it, and finishes it. The callee may use it, but must not finish it (a `take self` method), give it away with `take`, bind it with `let` or return it. This holds for a read or `mut` parameter, a read or `mut` `self`, a part a pattern binds of one, and any resource field reached through one.\n\nExample: `fn shut(h: Handle) { h.close() }`, or `self.file.close()` in a method that takes `self`.\n\nFix: take the parameter with `take` (`h: take Handle`, `take self`), and pass it with `take` at each call.";
    "E0504", "requires-not-finishing", false,
        "`requires` names a method that does not finish the type",
        "`requires` lists the methods that finish a resource type, the ones E0500 waits for. Each must be a method of the type that takes `take self`. Only a resource type can have one, so a plain type cannot declare `requires`, and each name is listed once.\n\nExample: `resource type Tx requires commit | close` where `Tx` has no `close`, or whose `commit` takes `self`.\n\nFix: name the type's `take self` methods, or give the method a `take self` receiver.";
    "E0505", "defer-not-call", false,
        "`defer` of something that is not a call",
        "`defer` states, where a resource is acquired, the one call that finishes it; the call runs when the enclosing block exits normally, in reverse order of the `defer`s. It takes exactly one call, optionally with a trailing `?`, which makes an `Err` from the call the function's result. A name, an operator, an `if`, a constructor such as `Some(x)` or a field read after the call is not a call.\n\nExample: `defer out`, `defer if ok { tx.commit() } else { tx.rollback() }`, `defer out.finish()?.size`.\n\nFix: write the finishing call itself, `defer out.finish()?`; for a choice between calls, make it at the end of the block instead of in a `defer`.";
    "E0506", "requires-not-declared", false,
        "resource type holds a field that requires finishing but declares no requires",
        "A value whose type declares `requires` must be finished, and so must anything that holds it. A resource type that has such a field, or a variant carrying one, declares `requires` itself, naming the `take self` methods that finish it, and each of those finishes the field. A tuple, `Option` or `Result` holding such a value carries the obligation with no declaration.\n\nExample: `resource type Upload = { out: stream.Writer<fs.File>, name: String }`.\n\nFix: `resource type Upload requires finish = { … }`, with `fn finish(take self)` finishing `out`.";
    "E0610", "locked-contents", false,
        "`Locked` contents hold a handle or a function",
        "Values cannot form cycles, which is what lets reference counting free everything. A `Locked` cell can be shared between tasks, so if it could hold a handle (`Sender`, `Receiver`, `Locked`, `Reply`) or a function value, a cell could end up holding a handle to itself. Its contents must be plain data. A type parameter counts unless it is bounded by `Data`.\n\nExample: `task.locked(io, tx)` where `tx` is a `Sender<Int>`, or `task.locked(io, fn(n: Int) -> Int { n })`.\n\nFix: keep the handle outside the cell and lock only the data, or bound the type parameter with `Data`.";
    "E0611", "message-type", false,
        "channel message holds a `Receiver` or a function",
        "Values cannot form cycles. A message that carried a `Receiver` or a function value could take a channel's own receiving end into its buffer, and the channel would keep itself alive. So a channel's message type holds no `Receiver` and no function value. A `Sender` may be sent. A type parameter counts unless it is bounded by `Data`.\n\nExample: `task.channel<Receiver<Int>>(io, capacity: 1)`, or `task.channel<fn(Int) -> Int>(io, capacity: 1)`.\n\nFix: send plain data or a `Sender`, and give the receiving task its `Receiver` when it is spawned.";
    "E0620", "select-arm-not-channel-op", false,
        "select arm is not a direct recv or send",
        "A `select` makes exactly one of the channel operations written in its arms, so each arm's expression must end in a direct call to `recv` on a `Receiver` or `send` on a `Sender`. A helper that calls `recv` inside it, a `?` after the call, or a method of the same name on another type is not one.\n\nExample: `x = inbox.recv(io)? => …`, `x = next(inbox, io) => …`, `x = items.first() => …`.\n\nFix: write the channel call itself as the arm's expression, `x = inbox.recv(io) => …`, and handle the value in the arm's body.";
    "E0622", "select-else", false,
        "`else` arm missing or unreachable",
        "An `else` arm runs when every other arm of a `select` is off, which only a false guard does. So `else` is required when every arm has a guard, and an error when some arm has none, because then it could never run.\n\nExample: `select { x = a.recv(io) if open => … }`, or `select { x = a.recv(io) => …, else => … }`.\n\nFix: add `else => …` when every arm is guarded; otherwise remove the `else` arm.";
    "E0623", "select-no-channel-arm", false,
        "`select` has no channel arm",
        "A `select` waits on channel operations and makes one of them, so it needs at least one arm that is a `recv` or a `send`. With none it would never make a call: `select {}` waits for nothing, and `select { else => x, }` is only `Ok(x)`.\n\nExample: `select {}`, `select { else => 0, }`.\n\nFix: add the channel arms the `select` waits on, or write the value without a `select`.";
    "E0624", "select-guard-impure", false,
        "select guard is not pure",
        "A guard decides whether an arm is on before any channel operation is made, so it must be pure: it names no capability, no task and no resource. A guard that did I/O, or read a resource, would act even when its arm is not chosen.\n\nExample: `x = a.recv(io) if io.clock.now() > start => …`, or `x = a.recv(io) if ready(io) => …`.\n\nFix: compute the condition before the `select`, into a `Bool` local, and name that local in the guard.";
    "E0700", "refinement-not-proved", false,
        "value not proved to lie in its refinement",
        "A value accepted at a refined type must be proved to lie in its range, without a solver: the checker computes an interval for every integer expression (literals; parameters, fields and call results take their type's range; a `let` name takes its initializer's; `+ - * / %`, `-`, `min`, `max`, `abs` and `clamp` compute theirs) and narrows a name by the comparisons and patterns that guard it. A `Float`, `len` or `matching` refinement is proved for literals only.\n\nExample: `fn to_pct(x: Int) -> Pct { x }` with `type Pct = Int in 0..=100`, or `let p: Pct = n + 1` with `n: Pct`.\n\nFix: check the value with `Pct.of(x)`, which returns an `Option<Pct>`; clamp it into the range with `x.clamp(low: 0, high: 100)`; or guard it, as in `if x >= 0 && x <= 100 { x } else { 0 }`.";
    "E0701", "requires-certainly-false", false,
        "a call makes a `requires` clause certainly false",
        "At each call to a function of the package, the checker evaluates the callee's `requires` clauses under the interval rules, with each argument at its interval: a literal is one value, a parameter or call result has its type's range, and a comparison that guards a name narrows it. A clause that no value the arguments can hold makes true is an error. A clause the rules cannot decide, or that its arithmetic makes trap, is checked at run time; so is every clause called through a function value.\n\nExample: `positive(0)` where `fn positive(n: Int) -> Int requires n > 0`, or `positive(n)` in the `else` of `if n > 0`.\n\nFix: guard the call, as in `if n > 0 { positive(n) } else { … }`, or pass a value the clause allows.";
    "E0702", "matching-pattern-outside-subset", false,
        "`matching` pattern outside the subset",
        "A `matching` pattern must match the whole text. So that matching takes linear time, a pattern allows only literal characters, classes such as `[a-z]` and `[^0-9]`, `.`, groups `( )`, `|`, and the quantifiers `*`, `+`, `?`, `{m}` and `{m,n}` with `m < n`, each repetition with one spelling (`?`, not `{0,1}`). A pattern holds at most 10000 atoms (a literal character, a class or `.`), each repetition counting as many copies of its operand as its upper bound. Backreferences, lookaround, shorthand classes such as `\\d`, anchors and lazy or possessive quantifiers are outside it. Outside a class, each of `\\ . [ ] ( ) | * + ? { } ^ $` is written with a `\\` before it; inside one, each of `\\ ] [ - ^`. The pattern is the decoded string, so the escape `\\.` is written `\"\\\\.\"` in source. The message names the first construct outside the subset.\n\nExample: `type Code = String matching \"\\\\d{3}\"`, or `type Word = String matching \"^[a-z]+$\"`.\n\nFix: write the construct within the subset: `[0-9]{3}` for `\\d{3}`, and `[a-z]+` without the anchors.";
    "E0710", "divisor-may-be-zero", false,
        "integer divisor may be zero",
        "Integer `/` and `%` have no trap for a zero divisor: the divisor's interval must exclude zero. A parameter, field or call result has its type's range, so a `Positive` divisor is proved and an `Int` one is not; a comparison that guards a name narrows it.\n\nExample: `fn ratio(a: Int, b: Natural) -> Int { a / b }`.\n\nFix: take the divisor as `Positive`, or guard it, as in `if b > 0 { a / b } else { 0 }`.";
    "E0800", "test-outside-test-file", false,
        "`Test` parameter outside a test file, or a bench outside `spec/`",
        "`Test` is a capability that exists only in test files: the `*_test.agl` files beside a module's other files, and the files under `spec/`. A test, or a helper that checks something, takes `t: Test` as a parameter; ordinary code never names the type.\n\nExample: `fn check_total(t: Test)` in `src/quotes/quote.agl`.\n\nFix: move the function into `src/quotes/quote_test.agl`.\n\nA bench lives in a file under `spec/`, so that its budget is human-owned. A bench anywhere else, a `*_test.agl` file included, is an error; its body is still checked.\n\nExample: `bench \"sum\" budget(allocs: 0) { … }` in `src/main.agl`.\n\nFix: move the bench into a file under `spec/`, such as `spec/perf.spec.agl`. That file is a module of its own (`module <package>.spec`): it must `import` the package and sees only its `pub` items.";
    "E0801", "test-item-used", false,
        "test-file item used by other code, or an `impl` in a test file for shipped code",
        "Test files are left out of builds, so nothing outside them may refer to an item a test file declares. The module's test files share its namespace and may use each other's items. For the same reason an `impl` in a test file must be for a type or an interface declared in a test file: a test must not change which `impl` the shipped code sees.\n\nExample: `src/quotes/quote.agl` calls `fake_deps()`, declared in `src/quotes/quote_test.agl`. Or `impl Show for Quote` in `quote_test.agl`, where `Quote` is declared in `quote.agl`.\n\nFix: move the item into an ordinary file of the module, or stop using it outside the tests. Move such an `impl` beside its type, or wrap the type in one the test file declares.";
    "E0802", "test-signature", false,
        "`test_` function with another signature, or a call to one",
        "In a test file, a function whose name starts with `test_` is a test: the runner runs it, and nothing else may call it. A test is private, takes no type parameters, has exactly one parameter, of type `Test`, and returns nothing or a `Result<(), E>`. A `test_` function of any other shape is an error, so a test cannot be skipped by a signature slip; so is any use of a test, since a test's checks report into its own `t`.\n\nExample: `fn test_totals(t: Test, cart: Cart)`, or `test_totals(t)` inside another test.\n\nFix: give the test the signature `fn test_totals(t: Test)`. For shared steps, write a helper without the prefix and call it from each test.";
    "E0803", "helper-never-called", false,
        "helper in a test file that nothing calls",
        "In a test file, every function whose name does not start with `test_` is a helper, and the runner never runs a helper. A helper that nothing calls is an error, so a test whose `test_` prefix was forgotten cannot go unrun in silence. A call from the helper's own body does not count.\n\nExample: `fn totals_match(t: Test) { … }` in `cart_test.agl`, called from nowhere.\n\nFix: if it is a test, name it `test_totals_match`; otherwise call it from a test, or remove it.";
    "E0820", "testing-outside-test-file", false,
        "`std.testing` used outside a test file",
        "The functions of `std.testing` set up the simulated world, and may be used only in test files: the `*_test.agl` files beside a module's other files, and the files under `spec/`. Each takes the simulated `Io` a test gets as `t.io`.\n\nExample: `testing.file(io, \"a.txt\", content: \"a\")` in `src/main.agl`.\n\nFix: move the call into a test in a `*_test.agl` file, passing `t.io`.";
    "E0821", "system-io-outside-integration", false,
        "integration test item or impl reached from another file, or system `Io` outside an integration test",
        "`t.system()` gives the real `Io`. Only integration tests, in `spec/*.integration.agl` files, may use it; they run only under `agl test --integration`. Every other test runs against the simulated `t.io`. For the same reason only an integration test file may use an item declared in one, such as a helper that calls `t.system()`.\n\nExample: `let io = t.system()` in `src/quotes/quote_test.agl`.\n\nFix: use `t.io`, or move the test into a `spec/*.integration.agl` file.";
    "E0830", "inputs-cannot-generate", false,
        "inputs cannot be generated",
        "`agl test` checks the `ensures` of every pure function whose parameters are `Data`: it generates argument sets from the parameter types, keeps those that satisfy `requires`, and calls the function with 100 of them. When over 90% of the sets it generates fail `requires`, the test fails with this code, at run time, naming the clause most often false: the types let in far more values than the function accepts.\n\nExample: `fn only_seven(n: Int) -> Int requires n == 7 ensures result == 7`.\n\nFix: give the parameter a refinement type that holds what `requires` checks: for `requires n >= 0 && n <= 100`, declare `type Pct = Int in 0..=100` and take `n: Pct`, so every generated value is one the function accepts.";
    "E0900", "foreign-without-grant", false,
        "foreign item in a package the manifest does not grant",
        "Foreign code sits outside every guarantee of the language, so it is off unless a human turns it on. A package may declare a `foreign fn` or a `foreign resource type` only when the root manifest lists it under `[grants] foreign`. The package is reported once, at its first foreign item. `agl.toml` is a protected path, so no tool adds the grant: a new grant shows in review.\n\nExample: package `app` declares `foreign fn tick() -> Int = \"tick\"`, and its `agl.toml` has no `[grants]` table.\n\nFix: if the foreign code is meant, add `[grants]` then `foreign = [\"app\"]` to `agl.toml`; otherwise remove the foreign items.";
    "E0901", "foreign-signature-type", false,
        "type that cannot cross to C in a foreign signature",
        "A foreign function's parameters and result map to C types, so only these may appear. A parameter is an integer type (`Int8` to `Int`, `UInt8` to `UInt64`, `c.Size`), `Float32`, `Float` or `Bool` by value; `Bytes`, `String` or `c.Str`, lent for the call; `mut Bytes`, which C fills; a foreign resource type of the package, lent or given away with `take`; or a capability (`Io`, `Clock`, `Net`, `Fs`, `Rand`, `Env`, `Proc`, `Console`, `Log`, `Group`), which is not passed to C. The result is none, a by-value type, a foreign resource type, or `Option` of one, `None` when C returns `NULL`. Records, sums, collections, tuples, function values, other newtypes and refinements do not cross, and a foreign function has no `self`.\n\nExample: `foreign fn sum(xs: List<Int>) -> Int = \"sum\"`, or `foreign fn name() -> String = \"name\"`.\n\nFix: pass what C can read, such as `Bytes` and a count, or write a small C shim that takes the plain values and builds the structure.";
    "E0902", "foreign-symbol", false,
        "foreign symbol is not a C identifier",
        "The text after `=` in a `foreign fn` or a `foreign resource type` is the C symbol the item binds: the function to call, or the function that abandons a resource. It must be a C identifier, a letter or underscore followed by letters, digits or underscores, so a typo or a stray space is caught here and not by the linker.\n\nExample: `foreign fn bound(size: c.Size) -> c.Size = \"ZSTD compressBound\"`, or `foreign resource type Stream = \"\"`.\n\nFix: write the exact name the C library exports, as `\"ZSTD_compressBound\"`. For a C function whose name is not an identifier, or a macro, export a wrapper from the package's C shim and bind that.";
    "E0910", "sql-not-literal", false,
        "SQL statement is not a plain literal",
        "A SQL statement has type `sql.Statement`, and only a plain string literal (one line or a `\"\"\"` block) becomes one, from context. An `f` literal or any other `String` would let values into the SQL text, which is how injection happens.\n\nExample: `run(f\"select * from users where id = {id}\")`, or `run(query)` with `query: String`.\n\nFix: write the SQL in place as a plain literal and pass the values as parameters; to name a statement, annotate it: `let q: sql.Statement = \"select 1\"`.";
    "E0930", "api-stale", false,
        "api.agli stale, missing or not in a module",
        "Each module under `src/` has a committed `api.agli`, written by `agl api`: every `pub` item without its body, with its contracts and its derived `reaches`, `traps` and `foreign` lines. `agl api --check` writes nothing and reports a file that differs from what `agl api` would write, a module that has none, and one left in a directory that is no longer a module. The file is a protected path, so a change to the public interface is visible in review.\n\nExample: a function gained a parameter, or a function it calls gained an `assert`, and `api.agli` was not regenerated.\n\nFix: run `agl api`, then review and commit the change.";
    "E0940", "bad-manifest", false,
        "agl.toml has the wrong shape",
        "A package's `agl.toml` is TOML with these top-level tables, each optional but the first: `[package]`, whose `name` is a module name (`[a-z_][a-z0-9_]*`, not a reserved word, not `std`) and whose `version` and `edition` are strings; `[dependencies]`, one handle per package, each `{ path = \"…\" }` or `{ git = \"…\", rev = \"…\" }`; `[grants]`, whose `foreign` is a list of package names; `[protect]`, whose `paths` is a list of strings; `[foreign]`, whose `sources` lists the package's C files as paths of plain names joined by `/` and whose `link` lists library names, each plain name `[A-Za-z0-9_][A-Za-z0-9_.+-]*` and listed once; and the toolchain's `[bootstrap.limits]`, whose `calls`, `heap_mib`, `stack_mib` and `steps` are positive integers. Text that is not TOML, a table or value of the wrong shape, and any other top-level table are errors, reported at that value or table name, so a misspelled table is never ignored.\n\nExample: `name = \"my-service\"`, `[grants]` then `foreign = \"app\"`, `[foreign]` then `link = [\"-lzstd\"]`, or a table named `[foriegn]`.\n\nFix: `name = \"my_service\"`, `foreign = [\"app\"]`, `link = [\"zstd\"]`, `[foreign]`: write the shape the message names.";
}

pub fn lookup(code: &str) -> Option<&'static CodeInfo> {
    ALL.iter().find(|c| c.code == code)
}
