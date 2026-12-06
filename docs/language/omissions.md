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

| Code | Written | Write instead | In aglet |
| --- | --- | --- | --- |
| E0020 | `try`, `catch`, `throw` | Return a `Result` and propagate with `?` | Built |
| E0021 | `null`, `nil`, `undefined` | `Option` | Not yet |
| E0022 | `x += 1`, `x++` | `x = x + 1` | Built |
| E0023 | `for (i = 0; ...)`, `range(n)` | `for i in 0..n` | Built |
| E0024 | `let mut x` | `var x` | Built |
| E0025 | `class`, `this`, `extends` | `type`, `impl` and `self`. There is no inheritance | Built |
| E0026 | `c ? a : b` | `if c { a } else { b }` | Built |
| E0027 | `async`, `await` | A plain call that passes `Io` | Built |
| E0028 | `.unwrap()`, `.expect("...")` | `match`, `?` or `.or(...)` | Built |
| E0029 | `print(...)`, `println!`, `console.log` | `io.console.print` or `io.log.info` | Built |
| E0030 | `from x import y`, `use x::*` | `import x`, then `x.name` | Built |
| E0031 | `;` at the end of a statement | Remove it | Built |
| E0032 | `xs[i]` | `xs.get(i)` | Built |
| E0033 | `switch`, `case` | `match` | Built |
| E0034 | `new Foo(...)` | `Foo(...)` | Built |
| E0035 | `x => ...`, `\|x\| ...`, `lambda x:` | `fn(x) { ... }` | Built |
| E0036 | `func`, `def`, `function` | `fn` | Built |
| E0037 | `&x`, `*p`, `&mut x` | Values are not references. Mark `mut` at the parameter and the call | Partly: `&` |
| E0038 | `"a" + b` | An `f` literal, `f"{a}{b}"` | Built |
| E0039 | `if let Some(x) = e` | `guard let` or `match` | Built |
| E0040 | `.iter()`, `.collect()`, `.take(n)` | `.seq()`, `.to_list()`, `.limit(n)` | Built |
| E0041 | `yield` | Return a `Seq` built with `Seq.unfold` | Built |
| E0042 | `${x}`, `\(x)`, `format!(...)`, `"%d" % n`, backtick strings | An `f` literal, `f"{x}"` | Built |
| E0043 | `test name { }`, `expect`, `#[test]`, `assert_eq!`, `func TestX(t *testing.T)` | `fn test_name(t: Test)` in a `_test.agl` file, with `t.equal(got, want: w)` | Built |
| E0044 | `loop { }`, `while (true)`, `for (;;)` | `for { }`; `while true` is not canonical (E0010) | Built |

E0042 is foreign string interpolation. Block comments, `/* ... */`, which
DOC-SPEC 1 rules out, have the provisional code E0049; aglet builds that one. E0021 is not
built yet.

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
| Two positional parameters of the same type, unlabeled `Bool` parameters | Labeled parameters after `;` (E0310, E0311) | DOC-SPEC 5 |
| Globals and ambient I/O | Capabilities passed as parameters | DOC-SPEC 8 |
| Match guards | Nested `match` or `if` | DOC-SPEC 16 |
| `select` over channels | One channel carrying a sum-typed message | DOC-SPEC 16 |
| An iterator interface | A lazy `Seq<T>` value; `while let Some(...)` for effectful sources | DOC-SPEC 16 |
| Warnings, and ways to silence a diagnostic | Every diagnostic is an error or a note | DOC-SPEC 14 |

## Not in version 0.1

DOC-SPEC 0 lists what 0.1 leaves for later: macros, reflection,
interface-typed values, type aliases, default arguments, a package
registry and a proof tier.
