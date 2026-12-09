# Deliberate omissions

AGL leaves things out on purpose. Each absence removes a second way to write
the same thing, or a place where an effect or a failure could hide. This page
collects them from the
[language specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
which is normative.

## Foreign idioms

DOC-SPEC 14. Models write what they have seen most. The parser and the checker
recognize common constructs from other languages and answer with a
diagnostic that names the local form. This is the starter catalog, meant to
grow from what models actually write.

| Name | Written | Write instead | In aglet |
| --- | --- | --- | --- |
| `foreign-try-catch` | `try`, `catch`, `throw` | Return a `Result` and propagate with `?` | Built |
| `foreign-null-value` | `null`, `nil`, `undefined` | `Option` | Not yet |
| `foreign-compound-assignment` | `x += 1`, `x++` | `x = x + 1` | Built |
| `foreign-c-for-loop` | `for (i = 0; ...)`, `range(n)` | `for i in 0..<n` | Built |
| `foreign-let-mut` | `let mut x` | `var x` | Built |
| `foreign-class-inheritance` | `class`, `this`, `extends` | `type`, `impl` and `self`. There is no inheritance | Built |
| `foreign-ternary-operator` | `c ? a : b` | `if c { a } else { b }` | Built |
| `foreign-async-await` | `async`, `await` | A plain call that passes `Io` | Built |
| `foreign-unwrap-call` | `.unwrap()`, `.expect("...")` | `match`, `?` or `.or(...)` | Built |
| `foreign-print-call` | `print(...)`, `println!`, `console.log` | `io.console.print` or `io.log.info` | Built |
| `foreign-from-import` | `from x import y`, `use x::*` | `import x`, then `x.name` | Built |
| `foreign-statement-semicolon` | `;` at the end of a statement | Remove it | Built |
| `foreign-bracket-index` | `xs[i]` | `xs.get(i)` | Built |
| `foreign-switch-case` | `switch`, `case` | `match` | Built |
| `foreign-new-operator` | `new Foo(...)` | `Foo(...)` | Built |
| `foreign-arrow-lambda` | `x => ...`, `\|x\| ...`, `lambda x:` | `fn(x) { ... }` | Built |
| `foreign-function-keyword` | `func`, `def`, `function` | `fn` | Built |
| `foreign-reference-pointer` | `&x`, `*p`, `&mut x` | Values are not references. Mark `mut` at the parameter and the call | Partly: `&` |
| `foreign-string-plus` | `"a" + b` | An `f` literal, `f"{a}{b}"` | Built |
| `foreign-if-let` | `if let Some(x) = e` | `guard let` or `match` | Built |
| `foreign-iterator-method` | `.iter()`, `.collect()`, `.take(n)` | `.seq()`, `.to_list()`, `.limit(n)` | Built |
| `foreign-yield-statement` | `yield` | Return a `Seq` built with `Seq.unfold` | Built |
| `foreign-interpolation-syntax` | `${x}`, `\(x)`, `format!(...)`, `"%d" % n`, backtick strings | An `f` literal, `f"{x}"` | Built |
| `foreign-test-form` | `test name { }`, `expect`, `#[test]`, `assert_eq!`, `func TestX(t *testing.T)` | `fn test_name(t: Test)` in a `_test.agl` file, with `t.equal(got, want: w)` | Built |
| `foreign-endless-loop` | `loop { }`, `while (true)`, `for (;;)` | `for { }`; `while true` is not canonical (`format-loop-condition-redundant`, which `agl fix` rewrites) | Built |

`foreign-interpolation-syntax` is foreign string interpolation. Block comments, `/* ... */`, which
DOC-SPEC 1 rules out, are `foreign-block-comment`, a provisional name; aglet builds that one.
`foreign-null-value` is not built yet.

## Absent by design

These have no diagnostic of their own: the construct simply does not exist.

| Absent | Instead | Where |
| --- | --- | --- |
| Truthiness | `Bool` only | DOC-SPEC 4 |
| Implicit numeric conversions | `x.to_float()`, `f.round()`, `f.floor()`, `f.trunc()` | DOC-SPEC 4 |
| Silent integer overflow | `Int` is 64-bit and overflow traps | DOC-SPEC 4 |
| Type aliases | A newtype, `type UserId = new Int` | DOC-SPEC 4 |
| Higher-kinded and associated types | Plain generics with interface bounds | DOC-SPEC 4 |
| Overridable `==` | Structural equality on every `Data` type | DOC-SPEC 4 |
| Two positional parameters of the same type, unlabeled `Bool` parameters | Labeled parameters after `;` (`call-positional-type-duplicate`, `call-bool-label-missing`) | DOC-SPEC 5 |
| Globals and ambient I/O | Capabilities passed as parameters | DOC-SPEC 8 |
| Match guards | Nested `match` or `if` | DOC-SPEC 16 |
| `select` over channels | One channel carrying a sum-typed message | DOC-SPEC 16 |
| An iterator interface | A lazy `Seq<T>` value; `while let Some(...)` for effectful sources | DOC-SPEC 16 |
| Warnings, and ways to silence a diagnostic | Every diagnostic is an error or a note | DOC-SPEC 14 |

## Not in version 0.1

DOC-SPEC 0 lists what 0.1 leaves for later: macros, reflection,
interface-typed values, type aliases, default arguments, a package
registry and a proof tier.
