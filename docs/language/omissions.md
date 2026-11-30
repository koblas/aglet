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
| E0020 | `try`, `catch`, `throw` | Return a `Result` and propagate with `?` | Not yet |
| E0021 | `null`, `nil`, `undefined` | `Option` | Not yet |
| E0022 | `x += 1`, `x++` | `x = x + 1` | Built |
| E0023 | `for (i = 0; ...)`, `range(n)` | `for i in 0..n` | Not yet |
| E0024 | `let mut x` | `var x` | Not yet |
| E0025 | `class`, `this`, `extends` | `type`, `impl` and `self`. There is no inheritance | Not yet |
| E0026 | `c ? a : b` | `if c { a } else { b }` | Not yet |
| E0027 | `async`, `await` | A plain call that passes `Io` | Not yet |
| E0028 | `.unwrap()`, `.expect("...")` | `match`, `?` or `.or(...)` | Not yet |
| E0029 | `print(...)`, `println!`, `console.log` | `io.console.print` or `io.log.info` | Not yet |
| E0030 | `import x as y`, `from x import y`, `use x::*` | `import x`, then `x.name` | Not yet |
| E0031 | `;` at the end of a statement | Remove it | Not yet |
| E0032 | `xs[i]` | `xs.get(i)` | Not yet |
| E0033 | `switch`, `case` | `match` | Not yet |
| E0034 | `new Foo(...)` | `Foo(...)` | Not yet |
| E0035 | `x => ...`, `\|x\| ...`, `lambda x:` | `fn(x) { ... }` | Not yet |
| E0036 | `func`, `def`, `function` | `fn` | Not yet |
| E0037 | `&x`, `*p`, `&mut x` | Values are not references. Mark `mut` at the parameter and the call | Partly: `&` |
| E0038 | `"a" + b` | Interpolation, `"{a}{b}"` | Not yet |
| E0039 | `if let Some(x) = e` | `match` | Not yet |
| E0040 | `.iter()`, `.collect()`, `.take(n)` | `.seq()`, `.to_list()`, `.limit(n)` | Not yet |
| E0041 | `yield` | Return a `Seq` built with `Seq.unfold` | Not yet |
| E0042 | `/* ... */` | `//` line comments | Built |

E0042 is aglet's provisional code for block comments, which DOC-SPEC 1 rules
out; the specification does not assign it yet. The rest of the catalog needs
the parser's error recovery, which is the next slice.

## Absent by design

These have no diagnostic of their own: the construct simply does not exist.

| Absent | Instead | Where |
| --- | --- | --- |
| Truthiness | `Bool` only | DOC-SPEC 4 |
| Implicit numeric conversions | `x.to_float()`, `f.round()`, `f.floor()`, `f.trunc()` | DOC-SPEC 4 |
| Integer overflow | `Int` has arbitrary precision | DOC-SPEC 4 |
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
interface-typed values, type aliases, default arguments, multi-line text
literals, a package registry and a proof tier.
