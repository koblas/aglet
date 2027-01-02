# 14. Toolchain

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

One binary, `agl`, holds every tool, and every command can answer in JSON. The tools are part of the language: an implementation without them does not conform.

| Command | Does |
| --- | --- |
| `agl check [path]` | Parses and checks. Reports every diagnostic it can, one per root cause |
| `agl fix [--review]` | Applies every `safe` fix. With `--review` it also applies `review` fixes |
| `agl fmt` | Rewrites files into canonical form |
| `agl test [filter]` | Runs the tests whose cache key changed. Flags: `--all`, `--seed n`, `--explore n`, `--integration`, `--copies` |
| `agl run [-- args]` | Runs `main` in the interpreter with the real `Io` |
| `agl build [--release]` | Compiles to native code through LLVM (Phase 2). Writes the executable to target/\<package name> under the package root; -o PATH writes it elsewhere |
| `agl api [--check] [--diff <rev>]` | Writes the `api.agli` files, verifies them, or labels the change since a revision as patch, minor or major |
| `agl oracle-diff <rev>` | Lists changes to protected paths and loosened safeguards since a revision (section 3) |
| agl lock | Fetches the packages the manifests name and writes agl.lock with their sources, revisions and content hashes |
| `agl query <kind> ...` | Answers a question about the code |
| `agl refactor <kind> ...` | Makes a semantic edit across the package |
| `agl explain <name>` | Prints the rule, an example and the fix for one diagnostic |
| `agl guide` | Prints a compact language reference sized for a model's context |
| `agl mutate [path]` | Runs mutation testing |
| `agl bench [filter]` | Runs benches and checks their budgets |

Exit status for tools: 0 for clean, 1 when diagnostics or failures were reported, 2 for a usage or internal error. A compiled program exits 0 on `Ok`, 1 when `main` returns `Err`, and 101 on a trap. When standard output is closed, a compiled program exits 2 with the message agl run gives, so the two match.

**Finding things with `agl query`.** A writer usually knows what it has and what it wants, and not what this language calls the function. `agl query` answers that from the code that is installed, so that neither a language server nor a text search is needed for the common questions. A model that guesses a name from another language spends a round on each wrong guess; a query costs one call, and only when the writer is unsure.

| Query | Answers |
| --- | --- |
| `agl query members <type>` | Every member the type offers: fields, methods, associated functions and the interfaces it implements |
| `agl query find "<shape>"` | Every function whose signature fits a shape, such as `"Option<T> -> Bool"` |
| `agl query def <name>` | Where a name is declared, with its signature and doc comment |
| `agl query refs <name>` | Every use of a name, by what it refers to and not by its spelling |
| `agl query callers <fn>` | Every call of a function |
| `agl query impls <name>` | The types that implement an interface, or the interfaces a type implements |
| `agl query interval <place>` | What the checker knows about an expression (section 12) |
| `agl query overflow`, `copies`, `wildcards`, `foreign` | The reports their own sections describe |

```text
$ agl query find "Option<T> -> Bool"
Option<T>
  fn is_some(self) -> Bool
  fn is_none(self) -> Bool

$ agl query find "String, String -> Int"
No exact match. Closest:
  String
    fn find(self, part: String) -> Option<Natural> // returns Option, not Int
    fn contains(self, part: String) -> Bool // returns Bool, not Int
    fn starts_with(self, prefix: String) -> Bool // returns Bool, not Int
    fn ends_with(self, suffix: String) -> Bool // returns Bool, not Int
    fn split(self, separator: String) -> List<String> // returns List<String>, not Int
    fn cmp(self, other: String) -> Ordering // returns Ordering, not Int
    fn len(self) -> Natural // lacks a parameter: String
```

A shape is a list of parameter types, an arrow and a result type. Six rules govern the match:

1. The order of parameters and their labels do not matter. A receiver counts as a parameter.
2. A single capital letter in the shape stands for any type, and a generic function matches the types that fit it.
3. A refinement matches its base type, so `Int` finds a `Natural` parameter or result.
4. A capability is a type like any other, so `"Fs, String -> ..."` finds what may read a file. A result of `...` matches anything.
5. When nothing fits exactly, the closest signatures are listed, each with a note on how it differs. Wrapping the result in `Option` or `Result` is the first difference tried.
6. The search covers the prelude, the standard library, the package and the public interface of each dependency. `--in <module>` narrows it.

Every query reads the checked form of the code and not its text, so it is not misled by a comment, a string or a shadowed name. It answers from every file that parses, even when another file has errors. The output order is fixed, and `--json` gives each result its span.

**Diagnostics.** With `--json`, a command prints one object per line in this shape:

```text
{
  "code": "match-arms-not-exhaustive",
  "severity": "error",
  "message": "match does not cover Backordered",
  "span": { "file": "src/quotes/quote.agl",
            "start": { "line": 41, "col": 3 }, "end": { "line": 44, "col": 4 } },
  "related": [ { "span": { ... }, "message": "variant declared here" } ],
  "fixes": [
    { "title": "add arm Backordered(_) => todo",
      "applicability": "safe",
      "edits": [ { "span": { ... }, "replace": "    Backordered(_) => todo,\n" } ] }
  ],
  "docs": "agl explain match-arms-not-exhaustive"
}
```

- `severity` is `error` or `note`. There are no warnings and no way to silence a diagnostic.
- Lines and columns start at 1. Columns count scalar values.
- A `safe` fix removes its diagnostic and cannot change the meaning of code that already compiled. A `review` fix changes behavior or guesses intent.
- Output order is by file, then position, and is the same on every run.
- Text output carries the same fields.

**Diagnostic names.** Every diagnostic is identified by a name, such as `match-arms-not-exhaustive` or `import-name-unused`. The name is the `code` field of the output, the argument of `agl explain`, and what the conformance suite asserts. There are no numeric codes. A name has three or four words in a fixed order: area, subject, problem.

- **Area.** The first word says which part of the language the diagnostic belongs to. It comes from a closed list: `lex`, `format`, `syntax`, `match`, `name`, `import`, `type`, `call`, `closure`, `capability`, `resource`, `task`, `select`, `contract`, `test`, `package` and `foreign`. Names in one area share a prefix, so they group and sort together. Adding an area is a change to this specification.
- **Subject.** The thing that is wrong. It is one word, or two when one word cannot name it, as in `call-type-argument-missing`.
- **Problem.** The last word says what is wrong with the subject. Where one fits, it comes from a small vocabulary: `missing`, `unused`, `duplicate`, `mismatch`, `invalid`, `unreachable`, `forbidden`, `stale`, `ambiguous`. A problem may be negated with `not`, as in `match-arms-not-exhaustive`.
- **Three or four words.** A name has four words only when the subject has two words or the problem is negated, and never both. A four-word name therefore reads one way: if its third word is `not`, the problem is negated; otherwise the second and third words are the subject.
- **Each word** is lowercase letters and digits, and the words are joined by hyphens. The name says what is wrong, not how to fix it.
- **One name, one cause.** A diagnostic that covers several causes is split, so that counting a name counts one mistake and `agl explain` has one thing to explain.
- **Foreign idioms** are the one exception to the order. The area is `foreign`, and the remaining two or three words name the construct that was written, as in `foreign-try-catch`.
- **Stability.** A name is stable once released. Renaming one is a breaking change to the toolchain, and a retired name is never used again. The wording of a message may change freely.
- **Checked.** The conformance suite checks every name against this shape.

A name explains itself to a person, and to a model that has never seen this language. A number such as E0240 means nothing until it is looked up, because no model has met it in training. The identifier still does the jobs a number did: it is a stable key for tools, for tests and for counting which mistakes are made most.

**Every name.** The table lists every diagnostic by area. A rule in this document cites the name it produces, and `agl explain <name>` prints the cause, an example and the fix. Earlier drafts cited numbers such as E0240. Each number was replaced on 9 December 2026 by the name the implementation prints, and a number that covered several causes was split into one name for each. The implementation's `docs/diagnostic-names.md` keeps the map from each old number to its names.

| Area | Names |
| --- | --- |
| `lex` | `lex-block-not-closed`, `lex-block-not-multiline`, `lex-bom-forbidden`, `lex-brace-not-escaped`, `lex-char-not-closed`, `lex-character-invalid`, `lex-closing-delimiter-misplaced`, `lex-encoding-invalid`, `lex-escape-invalid`, `lex-identifier-invalid`, `lex-literal-prefix-invalid`, `lex-number-invalid`, `lex-number-not-canonical`, `lex-number-suffix-invalid`, `lex-opening-delimiter-misplaced`, `lex-placeholder-invalid`, `lex-placeholder-missing`, `lex-placeholder-not-closed`, `lex-single-quote-forbidden`, `lex-source-oversized`, `lex-string-not-closed`, `lex-whitespace-forbidden` |
| `format` | `format-conversion-redundant`, `format-element-copy-redundant`, `format-file-not-canonical`, `format-literal-conversion-redundant`, `format-loop-condition-redundant`, `format-negated-test-redundant`, `format-return-redundant` |
| `syntax` | `syntax-arm-comma-missing`, `syntax-assignment-target-invalid`, `syntax-attribute-forbidden`, `syntax-attribute-spelling-stale`, `syntax-closing-angle-ambiguous`, `syntax-comparison-chain-forbidden`, `syntax-delimiter-not-closed`, `syntax-doc-comment-unused`, `syntax-enclosing-loop-missing`, `syntax-guard-error-forbidden`, `syntax-guard-error-missing`, `syntax-jump-label-redundant`, `syntax-jump-label-unknown`, `syntax-literal-not-plain`, `syntax-loop-label-duplicate`, `syntax-loop-label-missing`, `syntax-loop-label-unused`, `syntax-module-line-missing`, `syntax-nesting-excessive`, `syntax-parser-stalled`, `syntax-range-bound-missing`, `syntax-range-end-ambiguous`, `syntax-range-value-forbidden`, `syntax-rest-pattern-misplaced`, `syntax-select-else-misplaced`, `syntax-string-prefix-detached`, `syntax-token-unexpected`, `syntax-tuple-element-missing`, `syntax-type-alias-forbidden` |
| `match` | `match-arm-unreachable`, `match-arms-not-exhaustive`, `match-binding-pattern-refutable`, `match-coverage-uncheckable`, `match-error-ignored, match-field-count-mismatch`, `match-field-duplicate`, `match-field-form-invalid`, `match-field-missing`, `match-field-order-invalid`, `match-field-unknown`, `match-guard-not-diverging`, `match-guard-pattern-invalid`, `match-guard-pattern-refutable`, `match-loop-pattern-invalid`, `match-loop-pattern-refutable`, `match-pattern-mismatch`, `match-rest-unused` |
| `name` | `name-attribute-unknown`, `name-binding-immutable`, `name-binding-unused`, `name-change-unused`, `name-constructor-private`, `name-constructor-value-forbidden`, `name-function-deprecated`, `name-impl-deprecation-forbidden`, `name-interface-private`, `name-item-duplicate`, `name-member-private`, `name-member-unknown`, `name-method-value-forbidden`, `name-module-directory-invalid`, `name-module-line-mismatch`, `name-opaque-fields-private`, `name-plain-placeholder-forbidden`, `name-prelude-redefinition-forbidden`, `name-private-type-exposed`, `name-qualifier-invalid`, `name-self-misplaced`, `name-shadowing-forbidden`, `name-spec-directory-forbidden`, `name-temporary-immutable`, `name-type-deprecated`, `name-type-unknown`, `name-type-value-forbidden`, `name-value-unknown`, `name-variant-duplicate` |
| `import` | `import-alias-ambiguous`, `import-alias-duplicate`, `import-alias-redundant`, `import-cycle-forbidden`, `import-item-forbidden`, `import-module-duplicate`, `import-module-unknown`, `import-name-unused`, `import-qualifier-duplicate` |
| `type` | `type-annotation-missing`, `type-argument-count-mismatch`, `type-associated-function-ambiguous`, `type-bound-duplicate`, `type-bound-not-satisfied`, `type-constant-cycle-forbidden`, `type-constant-foreign-forbidden`, `type-constant-traps`, `type-constant-unfinished`, `type-conversion-lossy`, `type-data-not-satisfied`, `type-error-never-returned, type-impl-duplicate`, `type-impl-law-forbidden`, `type-impl-member-missing`, `type-impl-member-unknown`, `type-impl-misplaced`, `type-impl-parameter-unused`, `type-impl-pub-forbidden`, `type-impl-signature-mismatch`, `type-instantiation-unbounded`, `type-interface-mismatch`, `type-interface-value-forbidden`, `type-json-impl-forbidden`, `type-json-not-satisfied`, `type-literal-unrepresentable`, `type-main-signature-invalid`, `type-opaque-construction-forbidden`, `type-opaque-mutation-forbidden`, `type-operator-not-defined`, `type-range-bounds-mismatch`, `type-refinement-base-oversized`, `type-refinement-chain-excessive`, `type-refinement-cycle-forbidden`, `type-refinement-range-empty`, `type-sql-statement-invalid`, `type-tag-field-forbidden`, `type-union-member-ambiguous`, `type-union-member-duplicate`, `type-union-member-invalid`, `type-union-misplaced`, `type-value-mismatch`, `type-value-not-iterable` |
| `call` | `call-arguments-mismatch`, `call-arguments-overlapping`, `call-attribute-arguments-mismatch`, `call-bool-label-missing`, `call-cause-type-unreachable`, `call-discard-forbidden`, `call-function-receiver-forbidden`, `call-method-ambiguous`, `call-method-receiver-missing`, `call-mode-marker-mismatch`, `call-positional-type-duplicate`, `call-propagate-context-invalid`, `call-propagate-error-mismatch`, `call-propagate-operand-invalid`, `call-propagate-result-mismatch`, `call-release-todo-forbidden`, `call-result-ok-forbidden, call-return-missing`, `call-type-argument-mismatch`, `call-type-argument-missing`, `call-union-method-missing`, `call-union-signature-mismatch`, `call-value-not-callable`, `call-value-unused` |
| `closure` | `closure-capability-capture-forbidden`, `closure-capture-immutable`, `closure-parameter-type-missing`, `closure-resource-capture-forbidden` |
| `capability` | `capability-part-invalid`, `capability-storage-forbidden` |
| `resource` | `resource-defer-target-invalid`, `resource-loan-consumed`, `resource-requires-method-duplicate`, `resource-requires-method-invalid`, `resource-requires-method-unknown`, `resource-requires-missing`, `resource-requires-type-invalid`, `resource-storage-forbidden`, `resource-take-target-invalid`, `resource-value-consumed`, `resource-value-not-finished`, `resource-wrapped-call-forbidden` |
| `task` | `task-locked-contents-invalid`, `task-locked-read-split`, `task-locked-value-stale`, `task-message-type-invalid` |
| `select` | `select-arm-invalid`, `select-channel-arm-missing`, `select-else-missing`, `select-else-unreachable`, `select-guard-not-pure` |
| `contract` | `contract-allocation-forbidden`, `contract-clause-not-pure`, `contract-divisor-zero`, `contract-impl-requires-forbidden`, `contract-matching-pattern-invalid`, `contract-refinement-not-proved`, `contract-requires-violated` |
| `test` | `test-bench-misplaced`, `test-call-forbidden`, `test-helper-unused`, `test-inputs-unsatisfiable`, `test-integration-item-forbidden`, `test-item-use-forbidden`, `test-method-prefix-forbidden`, `test-module-import-forbidden`, `test-shipped-impl-forbidden`, `test-signature-invalid`, `test-simulation-forbidden`, `test-system-io-forbidden`, `test-type-forbidden` |
| `package` | `package-cycle-forbidden`, `package-dependency-invalid`, `package-handle-duplicate`, `package-handle-invalid`, `package-hash-mismatch`, `package-interface-misplaced`, `package-interface-missing`, `package-interface-stale`, `package-lock-missing`, `package-lock-stale`, `package-manifest-invalid`, `package-manifest-missing`, `package-name-missing`, `package-path-dependency-forbidden`, `package-revision-duplicate` |
| `foreign` | The foreign idioms in the table below, and `foreign-block-comment`, `foreign-capability-missing, foreign-grant-missing`, `foreign-receiver-forbidden`, `foreign-signature-type-invalid`, `foreign-symbol-invalid` |

**Foreign idioms.** The parser and the checker recognize common constructs from other languages and names the local form. This is the starter catalog; grow it from what models actually write.

| Code | Written | Write instead |
| --- | --- | --- |
| `foreign-try-catch` | `try`, `catch`, `throw` | Return a `Result` and propagate with `?` |
| `foreign-null-value` | `null`, `nil`, `undefined` | `Option` |
| `foreign-compound-assignment` | `x += 1`, `x++` | `x = x + 1` |
| `foreign-c-for-loop` | `for (i = 0; ...)`, `range(n)` | `for i in 0..<n` |
| `foreign-let-mut` | `let mut x` | `var x` |
| `foreign-class-inheritance` | `class`, `this`, `extends` | `type`, `impl` and `self`. There is no inheritance |
| `foreign-ternary-operator` | `c ? a : b` | `if c { a } else { b }` |
| `foreign-async-await` | `async`, `await` | A plain call that passes `Io` |
| `foreign-unwrap-call` | `.unwrap()`, `.expect("...")` | `match`, `?` or `.or(...) on an Option` |
| `foreign-print-call` | `print(...)`, `println!`, `console.log` | `io.console.print` or `io.log.info` |
| `foreign-from-import` | `from x import y`, `use x::*` | `import x`, then `x.name` |
| `foreign-statement-semicolon` | `;` at the end of a statement | Remove it |
| `foreign-bracket-index` | `xs[i]` | `xs.get(i)` |
| `foreign-switch-case` | `switch`, `case` | `match` |
| `foreign-new-operator` | `new Foo(...)` | `Foo(...)` |
| `foreign-arrow-lambda` | `x => ...`, `\|x\| ...`, `lambda x:` | `fn(x) { ... }` |
| `foreign-function-keyword` | `func`, `def`, `function` | `fn` |
| `foreign-reference-pointer` | `&x`, `*p`, `&mut x` | Values are not references. Mark `mut` at the parameter and the call |
| `foreign-string-plus` | `"a" + b` | Interpolation, f`"{a}{b}"` |
| `foreign-if-let` | `if let Some(x) = e` | guard let, or `match` |
| `foreign-iterator-method` | `.iter()`, `.collect()`, `.take(n)` | `.seq()`, `.to_list()`, `.limit(n)` |
| `foreign-yield-statement` | `yield` | Return a `Seq` built with `Seq.unfold` |
| `foreign-interpolation-syntax` | ${x}, \\(x), format!(...), "%d" % n, and backtick strings | f"...{x}..." |
| `foreign-test-form` | test name { }, expect, #\[test\], assert\_eq!, func TestX(t \*testing.T) | fn test\_name(t: Test) in a \_test.agl file, with t.equal(got, want: w) |
| `foreign-endless-loop` | `loop { }, while (true), for (;;)` | `for { }` |

**Formatter.** The canonical form is a function of the token stream, and formatting twice changes nothing.

**Layout and rewrites.** `agl fmt` changes layout only: spacing, line breaks, indentation, and the order of imports and attributes, and it drops syntax that says nothing: redundant parentheses, `-> ()`, a trailing bare `return` or `return ()`, and `total: total` written for `total`. It never changes what the code means. A change to the code itself is a fix, applied by `agl fix` and never by `agl fmt`, as in Go, because it transforms the program and not only how its syntax tree is printed. Six rewrites of this kind exist, each reported with a safe fix except as said below the table: a redundant return around a body's only expression (section 7, format-return-redundant), and the five below:

| Written | Diagnostic | `agl fix` writes |
| --- | --- | --- |
| A conversion to the type the value already has | `format-conversion-redundant` | The value alone |
| A conversion of a literal, as in `let x = Int32(3)` | `format-literal-conversion-redundant` | `let x: Int32 = 3` |
| `while true { }` | `format-loop-condition-redundant` | `for { }` |
| `!x.is_some()`, and the same for `is_none`, `is_ok` and `is_err` | `format-negated-test-redundant` | `x.is_none()` |
| `var s = m.get(k)?`, a change to a collection in `s`, `m.insert(k, s)` | `format-element-copy-redundant` | `m.update(k, fn(mut s) { ... })?` |

`format-element-copy-redundant` is reported only when the get, the changes and the put stand next to each other and name the same collection and key. Its fix is a review fix when a trap between the get and the put could leave the collection in another state than before, or when the item can hold a handle or a function value.

**Where canonical form is checked.** Layout and these rewrites are validation of the text. They are not part of the program. Only `agl check` reports them, as the `format` area. `agl test`, `agl run` and `agl build` read a file in any layout and never report a `format` diagnostic. They still stop on every other diagnostic. A file is therefore expected to be canonical when it is committed, not while it is being written.

- Two-space indent and a 100-column limit.
- Imports sorted, `std` first. One blank line between items.
- A run of blank lines collapses to one. A single blank line the author wrote is kept between statements, between match arms, between comments, between a comment and what it leads, and between the elements of a list or record that prints broken. There is none after `{`, before `}`, between imports, between the variants of a broken sum, or in a list that fits on one line.
- A list that fits on one line stays on one line. Otherwise it has one element per line and a trailing comma. The exception is a call whose last argument is a lambda: the other arguments stay on the call line, and only the lambda's body breaks, inside its braces.
- An `if` used as a statement always breaks, its `else` chain included. Only an `if` used as a value may stay on one line, when every branch is small and it fits. A match arm written with braces and a `guard let` block always break. A sum with any variant that carries fields puts one `| Variant` per line, even when it would fit.
- Redundant parentheses are removed. A field pattern `total: total` becomes `total`.
- Comments are kept in place and are never reflowed. The one exception is an example body inside a /// doc comment: its code is formatted like any other code, while the prose around it is never reflowed. A // line inside the example run gets no exemption; it is formatted as /// //, and check reports format-file-not-canonical until the file is formatted.

**Interface files.** An `api.agli` entry looks like this:

```text
module my_service.quotes

pub type Percent = Int in 0..=100

pub fn discounted(price: Money, pct: Percent) -> Money
  ensures result <= price
  traps Contract

pub fn quote(io: Io, deps: Deps, sku_text: String)
  -> Result<Quote, inventory.Error | pricing.Error>
  reaches Io
```

`traps` lists the kinds a function can raise through `assert`, `todo` or a contract not proved statically, in itself or in anything it calls. `OutOfMemory` and `StackOverflow` are never listed. Overflow is not listed either, because most arithmetic could raise it. A foreign line appears when the function can reach foreign code. Owning a value of a foreign resource type counts, through a `take` parameter or receiver or a call that returns one, because its abandon action is a C call that a trap, a cancellation or `?` can run; a lent value does not count.

**Queries and refactors.**

| Command | Answers or does |
| --- | --- |
| `query def <name>`, `query refs <name>` | Where a name is declared and used |
| `query type-at <file:line:col>` | The type of the expression there |
| `query callers <fn>`, `query callees <fn>` | The call graph around a function |
| `query impls <name>` | Implementations of an interface, or interfaces of a type |
| `query reaches <Capability>` | Public functions that can reach it, as a part of a capability type too |
| `query errors <fn>` | The error set, with the origin of each member |
| `query tests <fn>`, `query untested` | Tests that reach a function; public functions no test reaches |
| `query contracts [fn]` | Each contract clause and how it is backed: proved, every input, sampled or unchecked (section 12) |
| `query wildcards`, `query todos` | Catch-all arms; `todo` sites |
| `query copies [fn]` | With a function, every site in it where a buffer can be copied, with the cause. Without one, the copies found in loops (section 10) |
| query overflow \<fn> | Every integer operation in a function that keeps its overflow check (section 4) |
| query package \<handle> | Where a dependency comes from: its source, revision and hash, and which manifests require it |
| `query foreign [fn]` | Every foreign function in the build, or those one function can reach |
| `refactor rename <name> <new>` | Renames across the package |
| `refactor move <item> <module>` | Moves an item and fixes imports |
| `refactor add-variant <Type> <Variant>` | Adds the variant and a `todo` arm to every `match` on the type |
| `refactor add-param <fn> <param> <expr>` | Adds a parameter and passes `expr` at every call |
| `refactor extract-fn <span> <name>` | Lifts a span into a function |
