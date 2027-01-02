<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `syntax` diagnostics

The `syntax` area covers the grammar: delimiters, ranges, loop labels, declarations. It has 30 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `syntax-token-unexpected` { #syntax-token-unexpected }

unexpected token

The parser met a token that the grammar of spec section 2 does not allow here. The message says what was expected.

**Example.** `let x = )` has `)` where an expression must start.

**Fix.** write what the message says was expected, or remove the token.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-token-unexpected`

## `syntax-parser-stalled` { #syntax-parser-stalled }

parser made no progress

An internal guard: the parser stopped making progress at this point and the input after it was not parsed. It reports a defect in the compiler, not in the program.

**Example.** none; no valid or invalid program is meant to reach it.

**Fix.** report the input that triggers it as a compiler bug. Fixing the other errors in the file may let the parse go on.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-parser-stalled`

## `syntax-rest-pattern-misplaced` { #syntax-rest-pattern-misplaced }

`..` in a constructor pattern or a record update is misplaced

`..` stands for the remaining fields, in a constructor pattern and in a record update `Config(port: 8080, ..base)`. So it comes last, once, and at least one field comes before it.

**Example.** `Point(.., y)` or `Point(..)` as a pattern, `Config(..base, port: 1)` or `Config(..base)` as a call.

**Fix.** move it to the end, `Point(y, ..)` and `Config(port: 1, ..base)`. When no field comes before it, drop it, name the fields, or use the base itself.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-rest-pattern-misplaced`

## `syntax-tuple-element-missing` { #syntax-tuple-element-missing }

tuple with one element

A tuple has two or more elements. A single element in parentheses takes no trailing comma, and a tuple pattern with one element is written without parentheses.

**Example.** `(x,)` as an expression, or `let (a) = pair` as a pattern.

**Fix.** write `(x)` or `x`; in a pattern, write the pattern without parentheses. Add the missing element if a tuple was meant.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-tuple-element-missing`

## `syntax-attribute-forbidden` { #syntax-attribute-forbidden }

attribute where it cannot sit

An attribute sits only on the declarations its table names: `@deprecated` on a function, a method or a type, `@noalloc` and `@notrap` on a function or a method, `@budget` on a bench, and `@trusted_pure` on a `foreign fn` whose signature has no `Foreign` and no foreign resource type. It never sits on a statement, an expression, a field, a variant, an interface member, an `impl`, an interface, a `let` constant or a foreign resource type, and a declaration carries each attribute once.

**Example.** `@noalloc` above `type Pair = { a: Int }`, or `@deprecated` written twice above one function.

**Fix.** move the attribute to a declaration it fits, or remove it.

**Look it up.** `agl explain syntax-attribute-forbidden`

## `syntax-attribute-spelling-stale` { #syntax-attribute-spelling-stale }

old spelling of an attribute

`deprecated use f`, a `noalloc` clause and `bench "n" budget(...)` are the earlier spellings of `@deprecated`, `@noalloc` and `@budget`.

**Example.** `fn sum(xs: List<Int>) -> Int noalloc { … }`.

**Fix.** `@noalloc` on the line above the function, the clause removed (safe; `agl fix` applies it). `deprecated use f` becomes `@deprecated("use f")` and the body is kept.

**Look it up.** `agl explain syntax-attribute-spelling-stale`

## `syntax-closing-angle-ambiguous` { #syntax-closing-angle-ambiguous }

`>=` closes type arguments without a space

The lexer reads the longest operator, so `>` followed directly by `=` after type arguments is read as `>=`. A `>` that closes type arguments or parameters needs a space before the `=`.

**Example.** `let x: List<Int>= xs`.

**Fix.** write a space between `>` and `=`, `let x: List<Int> = xs`. The safe fix does so.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-closing-angle-ambiguous`

## `syntax-range-value-forbidden` { #syntax-range-value-forbidden }

range used as a value

A range is not a value. Ranges appear only in `for` headers, patterns and refinements.

**Example.** `let r = 0..<10`.

**Fix.** use the range where one is allowed, as in `for i in 0..<10 { ... }`, or build the values you need.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-range-value-forbidden`

## `syntax-literal-not-plain` { #syntax-literal-not-plain }

literal that must be plain embeds values

Some strings are constants: a foreign symbol, a test or bench name, a literal pattern. They must be plain string literals and cannot embed values with an `f` literal placeholder.

**Example.** `test f"case {n}" { ... }`.

**Fix.** write a plain string, `test "case" { ... }`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-literal-not-plain`

## `syntax-select-else-misplaced` { #syntax-select-else-misplaced }

`else` arm of a `select` is not last, or is repeated

The arms of a `select` other than `else` are tried in no order, so `else` is written last and only once; each `select` has one spelling.

**Example.** a `select` with `else => a` followed by another arm, or with two `else` arms.

**Fix.** move the `else` arm to the end, and keep only one.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-select-else-misplaced`

## `syntax-string-prefix-detached` { #syntax-string-prefix-detached }

`f` prefix separated from its quote

The `f` prefix of a string literal touches its opening quote: `f"..."`. A space between them makes `f` a name and the string a separate token.

**Example.** `f "{x}"`.

**Fix.** remove the space, `f"{x}"`. The fix is a review fix, since a function named `f` could have been meant.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-string-prefix-detached`

## `syntax-guard-error-missing` { #syntax-guard-error-missing }

`guard let Ok(...)` names no error after `else`

A `guard let Ok(...)` has an error to handle, so its `else` names it: `else problem { ... }`, or `else _ { ... }` when the block leaves with another error.

**Example.** `guard let Ok(v) = parse(s) else { return }`.

**Fix.** name the error and use it, `else problem { ... }`, or write `_` and return another error, `else _ { return Err(BadInput) }`. A `_` that drops the error is match-error-ignored. There is no automatic fix, since what to do with the error is the writer's decision.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-guard-error-missing`

## `syntax-guard-error-forbidden` { #syntax-guard-error-forbidden }

`guard let Some(...)` names an error after `else`

A `guard let Some(...)` has no error to name, so its `else` takes a block only.

**Example.** `guard let Some(v) = find(k) else miss { return }`.

**Fix.** write `else { ... }`. The fix is a review fix, since the block may use the name.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-guard-error-forbidden`

## `syntax-impl-block-forbidden` { #syntax-impl-block-forbidden }

`impl` with a block, or with no interface

An `impl` is one line, `impl Interface for Type`: it says that the type has the interface, and holds no code. A method, an associated function or a constant of a type is a top-level item that names the type before the dot, `fn Money.usd(self)` or `let Money.zero: Money`. On a generic type the owner lists the parameters, `fn Pair<T: Show>.show(self)`.

**Example.** `impl Show for Money { fn show(self) -> String { ... } }`, or `impl Money { ... }`.

**Fix.** `fn Money.show(self) -> String { ... }`, then `impl Show for Money` on its own line. The safe fix rewrites a block whose meaning stays the same; for any other the message says why it is left.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-impl-block-forbidden`

## `syntax-delimiter-not-closed` { #syntax-delimiter-not-closed }

unclosed delimiter

Every `(`, `[`, `{` and type-argument `<` is closed by its partner. The diagnostic points at the opener that is never closed: the input ended, an enclosing bracket closed first, or a line starting with an item or statement keyword began inside it.

**Example.** `g(a` followed by a line `let b = 1`.

**Fix.** add the closer where the bracketed text ends: `g(a)`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-delimiter-not-closed`

## `syntax-comparison-chain-forbidden` { #syntax-comparison-chain-forbidden }

chained comparison

Comparisons do not chain. `a < b < c` would compare a `Bool` with `c`. `a<b>(c)` is the same mistake when `b` is a value, since type arguments are types.

**Example.** `lo < x < hi`.

**Fix.** compare each pair and join them, `lo < x && x < hi`. If a comparison really is an operand, parenthesise it: `(a < b) == c`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-comparison-chain-forbidden`

## `syntax-arm-comma-missing` { #syntax-arm-comma-missing }

match arm missing its `,`

Every match arm ends with `,`, the last one included. A line end does not end an arm, so `0 => a` followed by a line `-1 => b,` would otherwise read as `a - 1`.

**Example.** `Some(v) => v` with no comma.

**Fix.** add `,` after the arm.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-arm-comma-missing`

## `syntax-module-line-missing` { #syntax-module-line-missing }

`module` line missing or not first

A source file starts with `module path`, then its imports, then its items.

**Example.** a file that starts with `import std.string`.

**Fix.** add the file's `module` line before everything else.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-module-line-missing`

## `syntax-type-alias-forbidden` { #syntax-type-alias-forbidden }

type alias

`type X = …` declares a new type: a record, a sum, a newtype (`new T`) or a refinement. There are no aliases, and a sum with one variant is written with its leading `|`.

**Example.** `type Id = Int`, or `type Q = Priced(total: Money)`.

**Fix.** `type Id = new Int` for a distinct type, or `type Q = | Priced(total: Money)` for a one-variant sum.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-type-alias-forbidden`

## `syntax-assignment-target-invalid` { #syntax-assignment-target-invalid }

assignment to something that is not a place

The left side of `=` is a place: a variable or `self`, followed by any number of `.field`.

**Example.** `f(x) = 1`, or `xs.get(0) = 1`.

**Fix.** assign to a variable or a field, or build a new value with a method.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-assignment-target-invalid`

## `syntax-range-bound-missing` { #syntax-range-bound-missing }

range without both bounds

Ranges in `for` headers and in patterns have both bounds. Only a refinement may leave one out: a lower bound before `..<` or `..=`, as in `Int in ..=100`, or an upper bound after a bare `..`, as in `Int in 0..`. `..<` and `..=` name an end, so they always have an upper bound.

**Example.** `for i in 0.. { … }`, or `type A = Int in 0..<`.

**Fix.** give the missing bound: `for i in 0..<n { … }`; for a refinement with no upper bound, write `Int in 0..`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-range-bound-missing`

## `syntax-range-end-ambiguous` { #syntax-range-end-ambiguous }

bare `..` between two bounds

A range between two bounds says whether it includes its end: `a..<b` stops before `b`, and `a..=b` includes it. This holds in a `for` header, a pattern and a refinement. A bare `..` is legal only where there is no upper bound, as in `Int in 0..`. The reason is that `..` leaves the end out in some languages and includes it in others, and the wrong guess is an off-by-one error that compiles.

**Example.** `for i in 0..n { … }`, or `type Small = Int in 0..10`.

**Fix.** write `..<` to leave the end out, or `..=` to include it. The safe fix writes `..<`.

**Look it up.** `agl explain syntax-range-end-ambiguous`

## `syntax-nesting-excessive` { #syntax-nesting-excessive }

nesting deeper than 256 levels

Brackets, blocks and type arguments may nest at most 256 levels deep. The parser stops at the first level past the limit and reports it once.

**Fix.** name an inner part with `let`, or split it into a function.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-nesting-excessive`

## `syntax-doc-comment-unused` { #syntax-doc-comment-unused }

doc comment with nothing to document

A `///` line documents the item, member, variant or field that follows it. Before a `bench`, inside a block, or at the end of a file it documents nothing.

**Example.** `/// measures parsing` above `bench "parse" budget(time: 1ms) { … }`.

**Fix.** make it a plain comment, `//`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain syntax-doc-comment-unused`

## `syntax-enclosing-loop-missing` { #syntax-enclosing-loop-missing }

`break` or `continue` outside a loop

`break` and `continue` act on the innermost loop around them, or on the loop their label names, within their own function or lambda. A lambda is a function, so a `break` inside one cannot leave a loop around it, and a loop's header is not inside the loop.

**Example.** `for x in xs { let stop = fn() { break } }`, or `break` in a function body with no loop.

**Fix.** move the jump into the loop body, or return a value that tells the loop to stop.

**Look it up.** `agl explain syntax-enclosing-loop-missing`

## `syntax-loop-label-missing` { #syntax-loop-label-missing }

`break` or `continue` that needs a label

A `break` or `continue` that leaves through a `match` or a `select`, or that acts on a loop other than the innermost, names its loop: `name: for … { … break name … }`. In AGL a jump never stops at a `match` or a `select`, but in Go a bare `break` leaves only a `select`, and in C, Java and Swift only a `switch`, so the code says which loop ends.

**Example.** `for { select { m = rx.recv(io) => { guard let Some(n) = m else { break } }, }? }`.

**Fix.** label the loop and name it, `listen: for { … break listen … }`. The safe fix adds the label.

**Look it up.** `agl explain syntax-loop-label-missing`

## `syntax-loop-label-duplicate` { #syntax-loop-label-duplicate }

label repeats the label of an enclosing loop

A label differs from the label of every loop it is inside, so that a jump names one loop only.

**Example.** `each: for x in xs { each: for y in ys { break each } }`.

**Fix.** give the inner loop another label, or remove it.

**Look it up.** `agl explain syntax-loop-label-duplicate`

## `syntax-loop-label-unused` { #syntax-loop-label-unused }

loop label that no jump needs

A label is written only where a jump needs it: a jump that leaves through a `match` or a `select`, or acts on an outer loop. If no `break` or `continue` needs the label, the loop takes none.

**Example.** `each: for x in xs { if x > 1 { break } }`.

**Fix.** remove the label, and the names that jumps give it. The safe fix removes them.

**Look it up.** `agl explain syntax-loop-label-unused`

## `syntax-jump-label-redundant` { #syntax-jump-label-redundant }

jump names a label where the bare form is required

A jump that acts on its innermost loop and leaves through no `match` or `select` is written bare. Directly in a loop's body, or inside `if` and `guard`, the bare `break` or `continue` is the only form, even where another jump of the same loop needs the label.

**Example.** `each: for x in xs { if x > 1 { break each } }` with another jump in the loop that needs the label `each`.

**Fix.** remove the name, `break`. The safe fix removes it.

**Look it up.** `agl explain syntax-jump-label-redundant`

## `syntax-jump-label-unknown` { #syntax-jump-label-unknown }

jump names a label that labels no enclosing loop

A label is in scope only inside its loop, within one function or lambda. A `break` or `continue` that names a label labelling no loop around it is an error.

**Example.** `break done` where no loop around it is labelled `done`.

**Fix.** write the label of an enclosing loop, or remove the name for the bare form. The safe fix removes the name only where the bare jump needs none.

**Look it up.** `agl explain syntax-jump-label-unknown`
