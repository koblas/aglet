# Deliberate omissions

AGL leaves things out on purpose. Each absence removes a second way to write
the same thing, or a place where an effect or a failure could hide. This page
collects them from the
[language specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
which is normative.

## Foreign idioms

The specification, section 14. Models write what they have seen most. The parser and the checker
recognize common constructs from other languages and answer with a
diagnostic that names the local form. This is the starter catalog, meant to
grow from what models actually write.

| Name | Written | Write instead | In aglet |
| --- | --- | --- | --- |
| [`foreign-try-catch`](../toolchain/diagnostics/foreign.md#foreign-try-catch) | `try`, `catch`, `throw` | Return a `Result` and propagate with `?` | Built |
| [`foreign-null-value`](../toolchain/diagnostics/foreign.md#foreign-null-value) | `null`, `nil`, `undefined` | `Option` | Built |
| [`foreign-compound-assignment`](../toolchain/diagnostics/foreign.md#foreign-compound-assignment) | `x += 1`, `x++` | `x = x + 1` | Built |
| [`foreign-c-for-loop`](../toolchain/diagnostics/foreign.md#foreign-c-for-loop) | `for (i = 0; ...)`, `range(n)` | `for i in 0..<n` | Built |
| [`foreign-let-mut`](../toolchain/diagnostics/foreign.md#foreign-let-mut) | `let mut x` | `var x` | Built |
| [`foreign-class-inheritance`](../toolchain/diagnostics/foreign.md#foreign-class-inheritance) | `class`, `this`, `extends` | `type`, `fn Type.name(self)` and `impl`. There is no inheritance | Built |
| [`foreign-ternary-operator`](../toolchain/diagnostics/foreign.md#foreign-ternary-operator) | `c ? a : b` | `if c { a } else { b }` | Built |
| [`foreign-async-await`](../toolchain/diagnostics/foreign.md#foreign-async-await) | `async`, `await` | A plain call that passes `Io` | Built |
| [`foreign-unwrap-call`](../toolchain/diagnostics/foreign.md#foreign-unwrap-call) | `.unwrap()`, `.expect("...")` | `match`, `?` or `.or(...)` | Built |
| [`foreign-print-call`](../toolchain/diagnostics/foreign.md#foreign-print-call) | `print(...)`, `println!`, `console.log` | `io.console.print` or `io.log.info` | Built |
| [`foreign-from-import`](../toolchain/diagnostics/foreign.md#foreign-from-import) | `from x import y`, `use x::*` | `import x`, then `x.name` | Built |
| [`foreign-statement-semicolon`](../toolchain/diagnostics/foreign.md#foreign-statement-semicolon) | `;` at the end of a statement | Remove it | Built |
| [`foreign-bracket-index`](../toolchain/diagnostics/foreign.md#foreign-bracket-index) | `xs[i]` | `xs.get(i)` | Built |
| [`foreign-switch-case`](../toolchain/diagnostics/foreign.md#foreign-switch-case) | `switch`, `case` | `match` | Built |
| [`foreign-new-operator`](../toolchain/diagnostics/foreign.md#foreign-new-operator) | `new Foo(...)` | `Foo(...)` | Built |
| [`foreign-arrow-lambda`](../toolchain/diagnostics/foreign.md#foreign-arrow-lambda) | `x => ...`, `\|x\| ...`, `lambda x:` | `fn(x) { ... }` | Built |
| [`foreign-function-keyword`](../toolchain/diagnostics/foreign.md#foreign-function-keyword) | `func`, `def`, `function` | `fn` | Built |
| [`foreign-reference-pointer`](../toolchain/diagnostics/foreign.md#foreign-reference-pointer) | `&x`, `*p`, `&mut x` | Values are not references. Mark `mut` at the parameter and the call | Built |
| [`foreign-string-plus`](../toolchain/diagnostics/foreign.md#foreign-string-plus) | `"a" + b` | An `f` literal, `f"{a}{b}"` | Built |
| [`foreign-if-let`](../toolchain/diagnostics/foreign.md#foreign-if-let) | `if let Some(x) = e` | `guard let` or `match` | Built |
| [`foreign-iterator-method`](../toolchain/diagnostics/foreign.md#foreign-iterator-method) | `.iter()`, `.collect()`, `.take(n)` | `.seq()`, `.to_list()`, `.limit(n)` | Built |
| [`foreign-yield-statement`](../toolchain/diagnostics/foreign.md#foreign-yield-statement) | `yield` | Return a `Seq` built with `Seq.unfold` | Built |
| [`foreign-interpolation-syntax`](../toolchain/diagnostics/foreign.md#foreign-interpolation-syntax) | `${x}`, `\(x)`, `format!(...)`, `"%d" % n`, backtick strings | An `f` literal, `f"{x}"` | Built |
| [`foreign-test-form`](../toolchain/diagnostics/foreign.md#foreign-test-form) | `test name { }`, `expect`, `#[test]`, `assert_eq!`, `func TestX(t *testing.T)` | `fn test_name(t: Test)` in a `_test.agl` file, with `t.equal(got, want: w)` | Built |
| [`foreign-endless-loop`](../toolchain/diagnostics/foreign.md#foreign-endless-loop) | `loop { }`, `while (true)`, `for (;;)` | `for { }`; `while true` is not canonical ([`format-loop-condition-redundant`](../toolchain/diagnostics/format.md#format-loop-condition-redundant), which `agl fix` rewrites) | Built |

Each state in the last column was observed by writing the foreign form in a
package and running `agl check`. `${x}` is `foreign-interpolation-syntax` in
an `f` literal; in a plain literal, `"${x}"` with `x` in scope is
[`name-plain-placeholder-forbidden`](../toolchain/diagnostics/name.md#name-plain-placeholder-forbidden).
Block comments, `/* ... */`, which the specification, section 1, rules out,
are [`foreign-block-comment`](../toolchain/diagnostics/foreign.md#foreign-block-comment),
a provisional name, and built.

## Absent by design

These have no diagnostic of their own: the construct does not exist.

| Absent | Instead | Specification |
| --- | --- | --- |
| Truthiness | `Bool` only | section 4 |
| Implicit numeric conversions | `x.to_float()`, `f.round()`, `f.floor()`, `f.trunc()` | section 4 |
| Silent integer overflow | `Int` is 64-bit and overflow traps | section 4 |
| Type aliases | A newtype, `type UserId = new Int` | section 4 |
| Higher-kinded and associated types | Plain generics with interface bounds | section 4 |
| Overridable `==` | Structural equality on every `Data` type | section 4 |
| Two positional parameters of the same type, unlabelled `Bool` parameters | Labelled parameters after `;` ([`call-positional-type-duplicate`](../toolchain/diagnostics/call.md#call-positional-type-duplicate), [`call-bool-label-missing`](../toolchain/diagnostics/call.md#call-bool-label-missing)) | section 5 |
| Globals and ambient I/O | Capabilities passed as parameters | section 8 |
| Match guards | Nested `match` or `if` | section 16 |
| An iterator interface | A lazy `Seq<T>` value; `while let Some(...)` for effectful sources | section 16 |
| Warnings, and ways to silence a diagnostic | Every diagnostic is an error or a note | section 14 |

## Not in version 0.1

The specification, section 0, lists what 0.1 leaves for later: macros, reflection,
type aliases, default arguments, a package registry and a proof tier. It lists
interface-typed values too, and `agl` has them in a limited form:
[Interface values](interfaces.md#interface-values).
